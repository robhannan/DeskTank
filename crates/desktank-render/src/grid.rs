//! The cell grid on the GPU: an `Rgba8Unorm` texture of (material,
//! variant, state low byte, state high byte), updated from the world's
//! dirty rectangles. The state bytes give the shader a plant cell's plant
//! id (T6b, SPEC §2.7), which it looks up in the per-plant tint texture.

use desktank_sim::{CHUNK_SIZE, Cell, DEPTH_BANDS, Rect, World};

/// Dirty rectangles collected across simulation ticks until the next frame
/// uploads them, merged per chunk so a busy chunk is one upload.
#[derive(Clone, Debug)]
pub struct DirtyRects {
    chunks_x: usize,
    rects: Vec<Rect>,
    /// Upload the whole grid instead (first frame, new texture).
    full: bool,
}

impl DirtyRects {
    /// Tracking for a `width`×`height` grid, starting with a full upload.
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        let chunks_x = width.div_ceil(CHUNK_SIZE);
        Self {
            chunks_x,
            rects: vec![Rect::EMPTY; chunks_x * height.div_ceil(CHUNK_SIZE)],
            full: true,
        }
    }

    /// Adds a rectangle that lies within one chunk (as
    /// `World::dirty_rects` yields them).
    pub fn add(&mut self, r: Rect) {
        let i = (r.y0 / CHUNK_SIZE) * self.chunks_x + r.x0 / CHUNK_SIZE;
        if let Some(slot) = self.rects.get_mut(i) {
            *slot = slot.union(r);
        }
    }

    /// Requests a full upload.
    pub fn mark_all(&mut self) {
        self.full = true;
    }

    /// Whether anything is waiting.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.full && self.rects.iter().all(Rect::is_empty)
    }

    /// Hands out what to upload (`None` = the whole grid) and clears.
    pub fn take(&mut self, mut f: impl FnMut(Option<Rect>)) {
        if self.full {
            f(None);
        } else {
            for r in self.rects.iter().filter(|r| !r.is_empty()) {
                f(Some(*r));
            }
        }
        self.full = false;
        self.rects.fill(Rect::EMPTY);
    }
}

/// Bytes per cell texel.
pub const TEXEL_BYTES: usize = 4;

/// Maximum vertical distance to a bed shoulder beside a rigid run.
const SHOULDER_REACH: usize = 32;
/// An irregular flank can bulge outward before it meets the bed.
const SHOULDER_EDGE_REACH: usize = 8;

/// A bed edit can affect a rigid run beside it in this row or nearby rows.
/// Include every affected run, even when it crosses a chunk boundary.
pub fn band_rect(world: &World, mut r: Rect) -> Rect {
    if world.bodies().next().is_none() {
        return r;
    }
    let Rect { x0, x1, y0, y1 } = r;
    let width = world.width();
    let probe =
        x0.saturating_sub(SHOULDER_EDGE_REACH + 1)..(x1 + SHOULDER_EDGE_REACH + 1).min(width);
    for y in y0.saturating_sub(SHOULDER_REACH)..(y1 + SHOULDER_REACH).min(world.height()) {
        let row = y * width;
        let (left, right) = if (y0..y1).contains(&y) {
            (x0, x1)
        } else {
            let mut rigid = probe
                .clone()
                .filter(|&x| world.rigid_bands(row + x).is_some());
            let Some(first) = rigid.next() else { continue };
            (first, rigid.next_back().unwrap_or(first) + 1)
        };
        r.y0 = r.y0.min(y);
        r.y1 = r.y1.max(y + 1);
        r.x0 = r.x0.min(run_left(world, row, left));
        r.x1 = r.x1.max(run_right(world, row, right));
    }
    r
}

fn run_left(world: &World, row: usize, mut x: usize) -> usize {
    while x > 0 && world.rigid_bands(row + x - 1).is_some() {
        x -= 1;
    }
    x
}

fn run_right(world: &World, row: usize, mut x: usize) -> usize {
    while x < world.width() && world.rigid_bands(row + x).is_some() {
        x += 1;
    }
    x
}

#[derive(Clone, Copy)]
struct Shoulder {
    x: usize,
    y: usize,
    material: u8,
    band: u8,
}

fn bed_at(world: &World, x: usize, y: usize) -> Option<Shoulder> {
    let i = y * world.width() + x;
    Some(Shoulder {
        x,
        y,
        material: world.cells()[i].material.0,
        band: world.substrate_front_band(i)?,
    })
}

/// Find the exposed surface of a shoulder when only one side of a run
/// meets the bed in this row. Follow small outward steps in the lower
/// flank so a bulge in the shape does not interrupt the bed line.
fn sloping_shoulders(
    world: &World,
    mut high: Shoulder,
    low_x: usize,
) -> Option<(Shoulder, Shoulder)> {
    let min_y = high.y.saturating_sub(SHOULDER_REACH);
    let max_y = (high.y + SHOULDER_REACH).min(world.height() - 1);
    let mut low = None;
    let mut x = low_x;
    for y in high.y..=max_y {
        let row = y * world.width();
        if world.rigid_bands(row + x).is_some() {
            let edge = if low_x < high.x {
                run_left(world, row, x).checked_sub(1)?
            } else {
                run_right(world, row, x)
            };
            if edge >= world.width() || edge.abs_diff(low_x) > SHOULDER_EDGE_REACH {
                return None;
            }
            x = edge;
        }
        if let Some(bed) = bed_at(world, x, y) {
            low = Some(bed);
            break;
        }
    }
    let low = low?;
    while high.y > min_y && bed_at(world, high.x, high.y - 1).is_some_and(|b| b.band <= high.band) {
        high.y -= 1;
    }
    Some((high, low))
}

/// R stores the physical depth tag. GBA store the resolved visual bed's
/// material, grain variant and depth tag (zero when there is no cover).
pub fn pack_bands(world: &World, r: Rect, depths: &mut Vec<u8>, out: &mut Vec<u8>) {
    let has_depth = world.render_bands(r, depths);
    out.clear();
    if !has_depth {
        out.resize(depths.len() * TEXEL_BYTES, 0);
        return;
    }
    out.reserve(depths.len() * TEXEL_BYTES);
    for &depth in depths.iter() {
        out.extend_from_slice(&[depth, 0, 0, 0]);
    }
    let span = r.x1 - r.x0;
    let rigid = |tag| (DEPTH_BANDS..2 * DEPTH_BANDS).contains(&tag);
    for (y, tags) in (r.y0..r.y1).zip(depths.chunks_exact(span)) {
        let row = y * world.width();
        let mut x = r.x0;
        while x < r.x1 {
            let start = x;
            while x < r.x1 && rigid(tags[x - r.x0]) {
                x += 1;
            }
            if start == x {
                x += 1;
                continue;
            }

            // Plant-depth uploads can cut through a run.
            let left = run_left(world, row, start).checked_sub(1);
            let right = run_right(world, row, x);
            let right = (right < world.width()).then_some(right);
            let near = left.and_then(|col| bed_at(world, col, y));
            let far = right.and_then(|col| bed_at(world, col, y));
            let (a, b) = match (near, far) {
                (Some(a), Some(b)) => (a, b),
                (Some(bed), None) | (None, Some(bed)) => {
                    let other = if near.is_some() { right } else { left };
                    if let Some(col) = other {
                        let Some(shoulders) = sloping_shoulders(world, bed, col) else {
                            continue;
                        };
                        shoulders
                    } else {
                        (bed, bed)
                    }
                }
                (None, None) => continue,
            };
            for col in start..x {
                let da = col.abs_diff(a.x);
                let db = col.abs_diff(b.x);
                let distance = da + db;
                // Continue the exposed profile between the two cell centres.
                if y * distance < a.y * db + b.y * da {
                    continue;
                }
                // SplitMix64's finaliser decorrelates neighbouring grain positions.
                let mut grain = (row + col) as u64 ^ 0x9e37_79b9_7f4a_7c15;
                grain = (grain ^ (grain >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                grain = (grain ^ (grain >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                let [variant, lo, hi, ..] = (grain ^ (grain >> 31)).to_le_bytes();
                // The lower shoulder contributes its depth only once the
                // bed reaches that row. Matching bands can blend materials.
                let source = if a.band == b.band && a.material != b.material {
                    if usize::from(u16::from_le_bytes([lo, hi])) % distance < db {
                        a
                    } else {
                        b
                    }
                } else if y < b.y || a.band <= b.band {
                    a
                } else {
                    b
                };
                if source.band < tags[col - r.x0] - DEPTH_BANDS {
                    let offset = ((y - r.y0) * span + col - r.x0) * TEXEL_BYTES;
                    out[offset + 1..offset + 4].copy_from_slice(&[
                        source.material,
                        variant,
                        2 * DEPTH_BANDS + source.band,
                    ]);
                }
            }
        }
    }
}

/// Packs the cells of `r` (row-major, `width` cells per grid row) as
/// (material, variant, state low, state high) texels into `out`, replacing
/// its contents. A rigid cell (`mask` gives its sub-cell outline, see
/// `World::rigid_mask`) sends its outline mask in place of its state (its
/// body id, which the shader never reads), so outlines cost no texture of
/// their own. An ornament cell sends its pose slot instead (not its body
/// id; 0 means no pose) to select its artwork pose.
pub fn pack(
    cells: &[Cell],
    width: usize,
    r: Rect,
    mask: impl Fn(usize) -> Option<u16>,
    out: &mut Vec<u8>,
) {
    out.clear();
    out.reserve(r.area() * TEXEL_BYTES);
    for y in r.y0..r.y1 {
        let row = y * width;
        for (x, c) in (r.x0..r.x1).zip(&cells[row + r.x0..row + r.x1]) {
            let state = mask(row + x).unwrap_or(c.state);
            let [lo, hi] = state.to_le_bytes();
            out.extend_from_slice(&[c.material.0, c.variant, lo, hi]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktank_sim::MaterialId;

    fn rect(x0: usize, y0: usize, x1: usize, y1: usize) -> Rect {
        Rect { x0, y0, x1, y1 }
    }

    fn collect(d: &mut DirtyRects) -> Vec<Option<Rect>> {
        let mut v = Vec::new();
        d.take(|r| v.push(r));
        v
    }

    #[test]
    fn burial_cover_reaches_a_wall_and_refreshes_after_a_flank_edit() {
        use desktank_sim::{Brush, MaterialTable, WorldConfig};
        let mut world = World::new(
            WorldConfig {
                width: 300,
                height: 1,
                seed: 7,
                water_level: 1.0,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let id = |name| world.materials().id(name).unwrap();
        let (sand, rock, water) = (id("sand"), id("rock"), id("water"));
        let flank = rect(270, 0, 271, 1);
        world.set_cell(270, 0, sand).unwrap();
        world.set_build_band(Some(3));
        world
            .fill_rect(rect(0, 0, 270, 1), rock, Brush::Replace)
            .unwrap();
        let mut depths = Vec::new();
        let mut packed = Vec::new();
        let update = band_rect(&world, flank);
        assert_eq!(update, rect(0, 0, 271, 1));
        pack_bands(&world, update, &mut depths, &mut packed);
        assert_eq!(packed[0], DEPTH_BANDS + 3);
        assert_eq!(packed[1], sand.0);
        assert_eq!(packed[3], 2 * DEPTH_BANDS);

        world.set_cell(270, 0, water).unwrap();
        pack_bands(&world, band_rect(&world, flank), &mut depths, &mut packed);
        assert_eq!(&packed[..4], &[DEPTH_BANDS + 3, 0, 0, 0]);
    }

    #[test]
    fn a_lower_shoulder_edit_repacks_the_slope_in_rows_above_it() {
        use desktank_sim::{Brush, MaterialTable, WorldConfig};
        let mut world = World::new(
            WorldConfig {
                width: 180,
                height: 64,
                seed: 7,
                water_level: 1.0,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let id = |name| world.materials().id(name).unwrap();
        let (sand, rock, water) = (id("sand"), id("rock"), id("water"));
        world.set_build_band(Some(3));
        world
            .fill_rect(rect(60, 20, 120, 55), rock, Brush::Replace)
            .unwrap();
        // A bulge at the lower edge pushes the shoulder probe out one column.
        world.set_cell(59, 41, rock).unwrap();
        world.set_build_band(Some(1));
        for bounds in [rect(0, 42, 60, 64), rect(120, 30, 180, 64)] {
            world.fill_rect(bounds, sand, Brush::Replace).unwrap();
        }
        let target = rect(105, 33, 106, 34);
        let mut depths = Vec::new();
        let mut packed = Vec::new();
        pack_bands(&world, target, &mut depths, &mut packed);
        assert_eq!(packed[3], 2 * DEPTH_BANDS + 1);

        let edit = rect(58, 42, 59, 43);
        world.set_cell(edit.x0, edit.y0, water).unwrap();
        let upload = band_rect(&world, edit);
        assert_eq!(upload.intersect(target), target);
        pack_bands(&world, upload, &mut depths, &mut packed);
        let index = (target.y0 - upload.y0) * (upload.x1 - upload.x0) + target.x0 - upload.x0;
        assert_eq!(packed[index * TEXEL_BYTES + 3], 0);
    }

    #[test]
    fn starts_with_a_full_upload_then_tracks_rects() {
        let mut d = DirtyRects::new(200, 100);
        assert!(!d.is_empty());
        assert_eq!(collect(&mut d), vec![None]);
        assert!(d.is_empty());
        d.add(rect(1, 1, 2, 2));
        d.add(rect(5, 9, 6, 10));
        d.add(rect(70, 0, 71, 1));
        assert_eq!(
            collect(&mut d),
            vec![Some(rect(1, 1, 6, 10)), Some(rect(70, 0, 71, 1))]
        );
        assert!(d.is_empty());
        assert_eq!(collect(&mut d), Vec::new());
    }

    #[test]
    fn packs_material_variant_and_state() {
        let w = 3;
        let cells: Vec<Cell> = (0..9u8)
            .map(|i| Cell {
                state: u16::from(i) * 0x101,
                ..Cell::new(MaterialId(i), 100 + i)
            })
            .collect();
        let mut out = Vec::new();
        pack(&cells, w, rect(1, 1, 3, 3), |_| None, &mut out);
        assert_eq!(
            out,
            [4, 104, 4, 4, 5, 105, 5, 5, 7, 107, 7, 7, 8, 108, 8, 8]
        );
        // Rigid cells send their outline mask instead of their state.
        pack(
            &cells,
            w,
            rect(1, 1, 3, 2),
            |i| (i == 5).then_some(0x0ff0),
            &mut out,
        );
        assert_eq!(out, [4, 104, 4, 4, 5, 105, 0xf0, 0x0f]);
    }
}
