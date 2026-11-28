//! Fine ornament art lives in two small nearest-texel textures (see
//! `MAX_BYTES`: a texture of about 1 MiB made the Android TV emulator fault).
//! The `Rgba32Float` info texture is `WIDTH` wide: row 0 holds one inverse
//! pose per pose slot (slot 0 means no pose) and row 1 indexes rest-pose
//! images by material id as (start texel, width, height, 1). The `Rgba8Unorm`
//! art texture holds the images, packed in linear texel order (alpha 255
//! where the art is opaque, 0 where it is open).

use std::collections::BTreeMap;

use desktank_sim::World;

pub const WIDTH: usize = 256;
/// Rows of the info texture: the pose slots, then the image index.
pub const INFO_ROWS: usize = 2;
/// Bytes per info texel (`Rgba32Float`).
pub const INFO_TEXEL_BYTES: usize = 16;
/// Bytes per art texel (`Rgba8Unorm`).
pub const ART_TEXEL_BYTES: usize = 4;
/// Pose slots: slot 0 is "no pose", so bodies get slots 1 to 255.
pub const SLOTS: usize = WIDTH - 1;

/// The info texels and the art texels of `world`'s ornament materials.
pub struct Baked {
    pub info: Vec<[f32; 4]>,
    pub art: Vec<[u8; 4]>,
}

pub fn bake(world: &World, max_height: usize) -> Baked {
    let mut info = vec![[0.0; 4]; WIDTH * INFO_ROWS];
    let mut texels: Vec<[u8; 4]> = Vec::new();
    for material in world.materials().iter() {
        let Some(art) = &material.ornament else {
            continue;
        };
        let (width, height) = art.size();
        let (width, height) = (width * 4, height * 4);
        let start = texels.len();
        if start.saturating_add(width * height) > WIDTH * max_height {
            continue;
        }
        let is_castle = matches!(material.name.as_str(), "stone_castle" | "pastel_castle");
        let is_volcano = material.name == "volcano_bubbler";
        #[allow(clippy::cast_precision_loss)] // Texture addresses fit in 24 bits.
        let image = [start as f32, width as f32, height as f32, 1.0];
        info[WIDTH + usize::from(material.id.0)] = image;
        texels.resize(start + width * height, [0; 4]);
        let pixels: BTreeMap<_, _> = art.pixels().map(|(x, y, v)| ((x, y), v)).collect();
        for (&(x, y), &variant) in &pixels {
            let Some(colour) = art.colour(variant) else {
                continue;
            };
            for qy in 0..4 {
                for qx in 0..4 {
                    let q = (x * 4 + qx, y * 4 + qy);
                    let (dx, dy) = (qx.min(3 - qx), qy.min(3 - qy));
                    let side = if qx < 2 { x.wrapping_sub(1) } else { x + 1 };
                    let row = if qy < 2 { y.wrapping_sub(1) } else { y + 1 };
                    let open_x = !pixels.contains_key(&(side, y));
                    let open_y = !pixels.contains_key(&(x, row));
                    // Step the convex corners down to the same quarter-cell grid as
                    // creatures and hardscape, while keeping the authored openings.
                    if dx + dy < 2 && open_x && open_y {
                        continue;
                    }
                    let edge = (dx == 0 && open_x) || (dy == 0 && open_y);
                    let tone = tone(q, variant >> 1, is_castle, is_volcano, edge);
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    // Clamped to a byte.
                    let [r, g, b] = colour.map(|c| (f32::from(c) * tone).round().min(255.0) as u8);
                    texels[start + q.1 * width + q.0] = [r, g, b, 255];
                }
            }
        }
    }
    texels.resize(texels.len().next_multiple_of(WIDTH).max(WIDTH), [0; 4]);
    Baked { info, art: texels }
}

/// Roof courses, staggered masonry and arch trim for the castles. The
/// volcano gets narrow highlights in its hot flows and broken basalt facets.
fn tone((x, y): (usize, usize), key: u8, castle: bool, volcano: bool, edge: bool) -> f32 {
    let grain = (x * 13 + y * 23 + x * y * 7) % 19;
    let variation = match grain {
        0..=2 => 0.12,
        3..=5 => -0.10,
        _ => 0.0,
    };
    let shade = match (castle, volcano, key) {
        (true, _, b'b' | b'r' | b't') => {
            if y % 4 == 3 {
                0.72
            } else if y % 4 == 0 {
                1.23
            } else {
                1.0
            }
        }
        (true, _, b'k' | b'd' | b'm' | b's' | b'h') => {
            let joint = (x + y / 5 % 2 * 4) % 8;
            if edge {
                // A bevel follows the open arch as well as the outer walls.
                1.26
            } else if y % 5 == 4 || joint == 0 {
                0.68
            } else if y % 5 == 0 || joint == 1 {
                1.20
            } else {
                1.0
            }
        }
        (_, true, b'r' | b's' | b'h' | b't') => match (x + y / 3 + (y / 9) % 2) % 6 {
            0 => 0.75,
            1 => 1.35,
            2 => 1.16,
            _ => 0.98,
        },
        (_, true, _) => match (x / 3 + y / 2 + x / 9) % 5 {
            0 => 0.74,
            1 => 1.23,
            _ => 1.0,
        },
        _ if edge => 0.87,
        _ => 1.0,
    };
    shade + variation
}

pub fn has_image(info: &[[f32; 4]], material: usize) -> bool {
    info[WIDTH + material][3] > 0.0
}

pub fn info_bytes(texels: &[[f32; 4]]) -> Vec<u8> {
    texels
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

pub fn art_bytes(texels: &[[u8; 4]]) -> Vec<u8> {
    texels.iter().flatten().copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fine_art_trims_edges_and_shades_each_builtin_ornament() {
        let world = World::new(
            desktank_sim::WorldConfig::default(),
            desktank_sim::MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let Baked { info, art: texels } = bake(&world, 2048);
        for name in ["stone_castle", "pastel_castle", "volcano_bubbler"] {
            let id = world.materials().id(name).unwrap();
            let art = world
                .materials()
                .get(id)
                .unwrap()
                .ornament
                .as_ref()
                .unwrap();
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let [start, width, ..] = info[WIDTH + usize::from(id.0)].map(|v| v as usize);
            let mut trimmed = false;
            let mut shaded = false;
            for (x, y, _) in art.pixels() {
                let cell: Vec<_> = (0..4)
                    .flat_map(|dy| {
                        let row = start + (y * 4 + dy) * width + x * 4;
                        &texels[row..row + 4]
                    })
                    .collect();
                assert!(cell.iter().any(|t| t[3] > 0), "{name} ({x}, {y})");
                trimmed |= cell.iter().any(|t| t[3] == 0);
                shaded |= cell[0][3] > 0
                    && cell
                        .iter()
                        .any(|t| t[3] > 0 && t[0].abs_diff(cell[0][0]) > 2);
            }
            assert!(trimmed && shaded, "{name}");
        }
    }

    /// Largest total size of the two textures. The Android TV emulator
    /// (Vulkan over gfxstream and `SwiftShader`) segfaulted in a later texture
    /// upload's staging copy once one ornament texture reached 1 MiB.
    pub const MAX_BYTES: usize = 256 * 1024;

    #[test]
    fn textures_stay_far_below_the_emulator_staging_fault() {
        let world = World::new(
            desktank_sim::WorldConfig::default(),
            desktank_sim::MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let Baked { info, art } = bake(&world, 8192);
        let total = info.len() * INFO_TEXEL_BYTES + art.len() * ART_TEXEL_BYTES;
        assert!(total <= MAX_BYTES, "{total} bytes");
    }
}
