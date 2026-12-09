//! The palette's 16×16 slot faces (SPEC §2.5, #596): every tool, material,
//! plant, creature, device and ornament as the HUD palette shows it.
//!
//! Tools, the Settings cog and the automatic-stocking arrows are hand-drawn
//! glyphs in the house pixel style (an outline in a dark shade of the local
//! colour, a lit side and a shaded side). Creatures, devices and ornaments
//! are their own art: drawn as is when it fits, else scaled down with an
//! outline redrawn in a dark shade of each edge pixel's colour, so they keep
//! their silhouette. Plants are a thumbnail of the species card's sprite
//! ([`crate::plant_sprite`]), so each species shows its own form and colour.
//! Materials are swatches with the texture the tank gives them: grains,
//! pebbles, strata, wood grain, bubbles or scattered food.
//!
//! A face is built once per slot when the palette image is rebuilt (on a
//! selection or tab change), never per frame.

use desktank_sim::ornament::OrnamentArt;
use desktank_sim::tools::{PaletteItem, Tool};
use desktank_sim::{
    DeviceKinds, Material, MaterialTable, PlantSpeciesTable, SpeciesId, SpeciesTable, World,
};

use crate::palette::GroundStyle;

/// Face side in palette pixels.
pub(crate) const SIDE: usize = 16;

/// A slot's face: `SIDE × SIDE` sRGB pixels, row-major from the top left.
pub(crate) type Face = [[u8; 3]; SIDE * SIDE];

/// The face's background, behind art that doesn't fill it.
pub(crate) const BG: [u8; 3] = crate::hud::ICON_BG;

/// A hand-drawn glyph: `SIDE` rows of `SIDE` characters, `.` bare, `o` an
/// outline in a dark shade of the ink beside it, any other character the
/// colour `inks` gives it.
struct Glyph {
    rows: [&'static str; SIDE],
    inks: &'static [(u8, [u8; 3])],
}

/// Metal: lit, mid and shaded.
const METAL: [(u8, [u8; 3]); 3] = [
    (b'h', [0xe6, 0xee, 0xf6]),
    (b'm', [0xa9, 0xb4, 0xc2]),
    (b'd', [0x6e, 0x7a, 0x8a]),
];

/// Erase: a metal scoop heaped with sand, on a wooden handle.
const SCOOP: Glyph = Glyph {
    rows: [
        "................",
        "......sss.......",
        "....sssssSs.....",
        "..osssssssSSo...",
        ".ohhhhhhhhhhhmo.",
        ".ohmmmmmmmmmmdo.",
        "..ommmmmmmmmdo..",
        "..odmmmmmmmmdo..",
        "...oddmmmmddo...",
        "....ooddddoo....",
        "......WlwW......",
        "......WlwW......",
        "......WlwW......",
        "......WlwW......",
        "......WwwW......",
        ".......WW.......",
    ],
    inks: &[
        METAL[0],
        METAL[1],
        METAL[2],
        (b's', [0xe4, 0xcc, 0x94]),
        (b'S', [0xb8, 0x9c, 0x64]),
        (b'W', [0x4e, 0x32, 0x19]),
        (b'w', [0x9a, 0x6a, 0x3a]),
        (b'l', [0xc8, 0x90, 0x58]),
    ],
};

/// No tool: a red no-entry sign (🚫), a ring with a slash from top left to
/// bottom right, so a touch does nothing to the tank.
const NO_TOOL: Glyph = Glyph {
    rows: [
        ".....oooooo.....",
        "...oohhhhhroo...",
        "..ohhhhrrrrrro..",
        ".ohhhrrrrrrrrro.",
        ".ohhrrooooorrro.",
        "ohhrdrro...orddo",
        "ohhrodrro..odddo",
        "ohrroodrro.odddo",
        "ohrro.odrroodddo",
        "ohrro..odrrodddo",
        "orrro...odrrdddo",
        ".orrroooooddddo.",
        ".orrrrddddddddo.",
        "..orrddddddddo..",
        "...ooddddddoo...",
        ".....oooooo.....",
    ],
    inks: &[
        (b'h', [0xff, 0x7a, 0x6e]),
        (b'r', [0xe0, 0x2a, 0x2a]),
        (b'd', [0xa8, 0x16, 0x20]),
    ],
};

/// Move a creature: a fish net, green mesh on a wire frame, red grip.
const NET: Glyph = Glyph {
    rows: [
        "..mmmmmmmmmmmm..",
        "..mnNnNnNnNnNm..",
        "..mNnNnNnNnNnm..",
        "..mnNnNnNnNnNm..",
        "..mNnNnNnNnNnm..",
        "...mNnNnNnNnm...",
        "....mnNnNnNm....",
        ".....mmmmmm.....",
        ".......dm.......",
        ".......dm.......",
        ".......dm.......",
        "......orro......",
        "......oRro......",
        "......oRro......",
        "......oRro......",
        ".......oo.......",
    ],
    inks: &[
        (b'm', [0xd0, 0xd8, 0xe0]),
        (b'd', [0x6e, 0x7a, 0x8a]),
        (b'n', [0x6a, 0xc8, 0x84]),
        (b'N', [0x2f, 0x7a, 0x48]),
        (b'r', [0xe0, 0x60, 0x48]),
        (b'R', [0xa8, 0x3c, 0x2c]),
    ],
};

/// Inspect: an info card with an "i" badge.
const INSPECT: Glyph = Glyph {
    rows: [
        "................",
        ".oooooooooooo...",
        ".occcccccccco...",
        ".ocLLLLLLLcco...",
        ".occcccccccco...",
        ".ocLLLLLcccco...",
        ".occcccccccco...",
        ".ocLLLLLLLcco...",
        ".occcccccccco...",
        ".ocLLLLccccBBB..",
        ".occcccccccBbwbB",
        ".occcccccBbbbbbB",
        ".occcccccBbbwbbB",
        ".ooooooooBbbwbbB",
        "..........BbwbB.",
        "...........BBB..",
    ],
    inks: &[
        (b'c', [0xf4, 0xe9, 0xc8]),
        (b'L', [0xa8, 0x98, 0x70]),
        (b'B', [0x2e, 0x5f, 0x86]),
        (b'b', [0x6f, 0xb3, 0xe0]),
        (b'w', [0xff, 0xff, 0xff]),
    ],
};

/// Glue: a white bottle with an orange nozzle and an amber drop.
const GLUE: Glyph = Glyph {
    rows: [
        "..........A.....",
        ".........AaA....",
        ".........AaA....",
        "........AaaaA...",
        ".......AAAAAAA..",
        ".......GwwwwgG..",
        "......GwwwwwggG.",
        "......GwwwwwwgG.",
        "......GyyyyyyYG.",
        "..D...GyYYYYyYG.",
        ".DdD..GyyyyyyYG.",
        "DddhD.GwwwwwwgG.",
        "DdddD.GwwwwwwgG.",
        ".DDD..GwwwwwggG.",
        ".......GGGGGGG..",
        "................",
    ],
    inks: &[
        (b'A', [0x7a, 0x42, 0x10]),
        (b'a', [0xe0, 0x8a, 0x2c]),
        (b'G', [0x5a, 0x68, 0x78]),
        (b'w', [0xe8, 0xee, 0xf4]),
        (b'g', [0xb4, 0xc0, 0xcc]),
        (b'y', [0xf2, 0xb8, 0x4a]),
        (b'Y', [0xb0, 0x78, 0x20]),
        (b'D', [0x8a, 0x60, 0x18]),
        (b'd', [0xe0, 0xa8, 0x40]),
        (b'h', [0xf8, 0xdc, 0x90]),
    ],
};

/// Magnify: a magnifying glass, blue lens with a glint, wooden handle.
const MAGNIFY: Glyph = Glyph {
    rows: [
        "...RRRRR........",
        ".RRgggggRR......",
        ".RwwgggggR......",
        "RgwggggggGR.....",
        "RgwggggggGR.....",
        "RggggggggGR.....",
        "RggggggggGR.....",
        "RgggggggGGR.....",
        ".RgggggGGRR.....",
        ".RRGGGGGRRKK....",
        "...RRRRRKKlkK...",
        ".........KlkkK..",
        "..........KlkkK.",
        "...........KlkkK",
        "............KlkK",
        ".............KK.",
    ],
    inks: &[
        (b'R', [0x2e, 0x4a, 0x62]),
        (b'g', [0x8c, 0xc8, 0xe8]),
        (b'G', [0x5a, 0x98, 0xc0]),
        (b'w', [0xf0, 0xf8, 0xff]),
        (b'K', [0x4a, 0x2c, 0x14]),
        (b'l', [0xc0, 0x88, 0x50]),
        (b'k', [0x8a, 0x5a, 0x2c]),
    ],
};

/// The Settings slot: a metal cog.
const GEAR: Glyph = Glyph {
    rows: [
        "......oooo......",
        "......ohmo......",
        "..ooo.ohmo.ooo..",
        "..ohhoohmmoomo..",
        "..ohhhhhmmmmmo..",
        "..ohhoooooommo..",
        "ooohho....oddooo",
        "ohhhho....oddddo",
        "ohhmmo....oddddo",
        "ooommo....oddooo",
        "..ommooooooddo..",
        "..ommmmddddddo..",
        "..ommoomddoodo..",
        "..ooo.omdo.ooo..",
        "......omdo......",
        "......oooo......",
    ],
    inks: &METAL,
};

/// The automatic-stocking slot: two arrows chasing round.
const CYCLE: Glyph = Glyph {
    rows: [
        "................",
        ".....oooooo.....",
        "....oaaaaaao....",
        "...oaaooooaao...",
        "..oaao....oaao..",
        "..ooo.....oaao..",
        "...o.....oaaaaao",
        "..obo.....oaaao.",
        ".obbbo.....oao..",
        "obbbbbo.....o...",
        "..obbo.....ooo..",
        "..obbo....obbo..",
        "...obboooobbo...",
        "....obbbbbbo....",
        ".....oooooo.....",
        "................",
    ],
    inks: &[(b'a', [0xf4, 0xe9, 0xc8]), (b'b', [0x7f, 0xd6, 0xb0])],
};

/// The size row's first slot: a minus.
const MINUS: Glyph = Glyph {
    rows: [
        "................",
        "................",
        "................",
        "................",
        "................",
        "................",
        "..oooooooooooo..",
        "..oaaaaaaaaaao..",
        "..oaaaaaaaaaao..",
        "..oooooooooooo..",
        "................",
        "................",
        "................",
        "................",
        "................",
        "................",
    ],
    inks: &[(b'a', [0xf4, 0xe9, 0xc8])],
};

/// The size row's last slot: a plus.
const PLUS: Glyph = Glyph {
    rows: [
        "................",
        "................",
        "......oooo......",
        "......oaao......",
        "......oaao......",
        "......oaao......",
        "..oooooaaooooo..",
        "..oaaaaaaaaaao..",
        "..oaaaaaaaaaao..",
        "..oooooaaooooo..",
        "......oaao......",
        "......oaao......",
        "......oaao......",
        "......oooo......",
        "................",
        "................",
    ],
    inks: &[(b'a', [0xf4, 0xe9, 0xc8])],
};

/// `c` scaled by `k`/256, saturating.
fn scale(c: [u8; 3], k: u32) -> [u8; 3] {
    c.map(|v| u8::try_from(u32::from(v) * k / 256).unwrap_or(u8::MAX))
}

/// A dark shade of `c`: the house outline.
fn outline(c: [u8; 3]) -> [u8; 3] {
    scale(c, 128)
}

/// `a` mixed towards `b` by `k`/256.
fn mix(a: [u8; 3], b: [u8; 3], k: u32) -> [u8; 3] {
    let mut out = a;
    for (o, (x, y)) in out.iter_mut().zip(a.into_iter().zip(b)) {
        let v = (u32::from(x) * (256 - k) + u32::from(y) * k) / 256;
        *o = u8::try_from(v).unwrap_or(u8::MAX);
    }
    out
}

fn luma(c: [u8; 3]) -> u32 {
    (299 * u32::from(c[0]) + 587 * u32::from(c[1]) + 114 * u32::from(c[2])) / 1000
}

/// A small hash of a pixel and a seed, for textures.
fn hash(x: usize, y: usize, seed: u32) -> u32 {
    #[allow(clippy::cast_possible_truncation)] // x, y < SIDE
    let mut h = seed ^ (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca6b);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// A glyph's face.
fn glyph(g: &Glyph) -> Face {
    let ch = |x: usize, y: usize| g.rows[y].as_bytes().get(x).copied().unwrap_or(b'.');
    let ink = |c: u8| g.inks.iter().find(|(k, _)| *k == c).map(|&(_, rgb)| rgb);
    let mut face = [BG; SIDE * SIDE];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let c = ch(x, y);
            face[y * SIDE + x] = match c {
                b'.' | b' ' => BG,
                // A dark shade of the lightest ink beside it.
                b'o' => {
                    let near = [
                        (0, 1),
                        (2, 1),
                        (1, 0),
                        (1, 2),
                        (0, 0),
                        (2, 2),
                        (0, 2),
                        (2, 0),
                    ]
                    .into_iter()
                    .filter_map(|(dx, dy)| {
                        let (nx, ny) = ((x + dx).checked_sub(1)?, (y + dy).checked_sub(1)?);
                        (nx < SIDE && ny < SIDE).then(|| ink(ch(nx, ny)))?
                    })
                    .max_by_key(|&c| luma(c));
                    near.map_or(ICON_INK, outline)
                }
                _ => ink(c).unwrap_or(ICON_INK),
            };
        }
    }
    face
}

/// Ink for a glyph character with no colour (none of the shipped ones).
const ICON_INK: [u8; 3] = crate::hud::ICON_FG;

/// The Settings slot's face.
pub(crate) fn gear() -> Face {
    glyph(&GEAR)
}

/// A size-row slot's face: slot 0 a minus, slot 2 a plus, slot 1 a disc
/// as wide as a brush of `radius` cells, scaled down to fit (a one-cell
/// brush is a dot, the largest nearly fills the face).
pub(crate) fn size(slot: usize, radius: u32) -> Face {
    match slot {
        0 => glyph(&MINUS),
        1 => disc(radius),
        _ => glyph(&PLUS),
    }
}

/// The disc of a brush `radius` cells wide on the size row's middle slot.
fn disc(radius: u32) -> Face {
    // Radius 0..=MAX_RADIUS maps to a diameter of 2..=14 pixels.
    let radius = radius.min(desktank_sim::tools::MAX_RADIUS);
    let diameter = 2 + 12 * radius / desktank_sim::tools::MAX_RADIUS;
    let reach = f64::from(diameter) / 2.0;
    let fill = crate::hud::OPEN;
    let mut face = [BG; SIDE * SIDE];
    // The face's centre lies between its two middle pixels.
    let centre = 7.5;
    for (i, px) in face.iter_mut().enumerate() {
        let (x, y) = (
            f64::from(u8::try_from(i % SIDE).unwrap_or(0)) - centre,
            f64::from(u8::try_from(i / SIDE).unwrap_or(0)) - centre,
        );
        let d = x.hypot(y);
        if d <= reach {
            // A dot has no room for a rim.
            *px = if diameter >= 6 && d > reach - 1.0 {
                outline(fill)
            } else {
                fill
            };
        }
    }
    face
}

/// A morph-row slot's face: `morph`'s look of species `id`, or the
/// automatic-stocking arrows for `None`.
pub(crate) fn morph(species: &SpeciesTable, id: SpeciesId, morph: Option<u8>) -> Face {
    match morph {
        Some(m) => creature(species, id, Some(m)),
        None => glyph(&CYCLE),
    }
}

/// A palette item's face.
pub(crate) fn item(
    item: PaletteItem,
    materials: &MaterialTable,
    species: &SpeciesTable,
    plants: &PlantSpeciesTable,
    devices: &DeviceKinds,
) -> Face {
    match item {
        PaletteItem::Tool(Tool::Plant(s)) => plants.get(s).map_or([BG; SIDE * SIDE], plant),
        PaletteItem::Tool(Tool::AddCreature(s)) => creature(species, s, None),
        PaletteItem::Material(id) => materials
            .get(id)
            .map_or([[0xff, 0, 0xff]; SIDE * SIDE], swatch),
        PaletteItem::Tool(Tool::Place(p)) => {
            // A device's own sprite is mostly dark casing at this size: its
            // hand-drawn icon (D27), doubled, reads better.
            if let Some(kind) = p.device() {
                let icon = &devices.get(kind).sprite.icon;
                return fit(icon.width, icon.height, &icon.pixels, Fit::Centred);
            }
            materials
                .id(p.material_name())
                .and_then(|id| materials.get(id))
                .and_then(|m| m.ornament.as_ref())
                .map_or([BG; SIDE * SIDE], ornament)
        }
        PaletteItem::Tool(t) => glyph(match t {
            Tool::Hand => &NO_TOOL,
            Tool::Net => &NET,
            Tool::Inspect => &INSPECT,
            Tool::Glue => &GLUE,
            Tool::Magnify => &MAGNIFY,
            Tool::Scoop | Tool::Pour | Tool::Place(_) | Tool::AddCreature(_) | Tool::Plant(_) => {
                &SCOOP
            }
        }),
    }
}

/// A creature's face: its first frame in `morph` (the palette morph if
/// `None`).
fn creature(species: &SpeciesTable, id: SpeciesId, morph: Option<u8>) -> Face {
    let Some(sp) = species.get(id) else {
        return [BG; SIDE * SIDE];
    };
    let morph = morph.unwrap_or(sp.palette_morph);
    let look = sp.looks.get(sp.look(morph, false, false));
    let (w, h) = look.map_or((sp.sprite.width, sp.sprite.height), |l| l.size);
    frames(
        (w, h),
        look.map_or(&sp.sprite.frames, |l| &l.frames)
            .first()
            .map(Vec::as_slice),
        look.map_or(&sp.sprite.fine_frames, |l| &l.fine_frames)
            .first()
            .map(Vec::as_slice),
    )
}

/// Thinnest a creature is drawn, in face pixels: a longer one is cropped
/// to its front (head and body) rather than shrunk to a line.
const MIN_THICKNESS: usize = 8;

/// The face of a pose drawn coarse (`size`) and fine (twice the size),
/// facing right: the fine frame if it fits, else the coarse one, else the
/// fine one scaled down (cropped to its front if it would be thinner than
/// [`MIN_THICKNESS`]).
fn frames(size: (usize, usize), coarse: Option<&[[u8; 4]]>, fine: Option<&[[u8; 4]]>) -> Face {
    let (w, h) = size;
    match (coarse, fine) {
        (_, Some(f)) if 2 * w <= SIDE && 2 * h <= SIDE => fit(2 * w, 2 * h, f, Fit::Centred),
        (Some(c), _) if w <= SIDE && h <= SIDE => fit(w, h, c, Fit::Centred),
        (_, Some(f)) => {
            let (w, h) = (2 * w, 2 * h);
            // Source texels per face pixel to fit it whole, and to keep it
            // MIN_THICKNESS thick.
            let whole = w.max(h).div_ceil(SIDE);
            // At least halved, like every other large creature, so a crop
            // keeps most of the body rather than a slice of its middle.
            let thick = (h / MIN_THICKNESS).max(2);
            if thick >= whole {
                return fit(w, h, f, Fit::Centred);
            }
            // The window holding most of the body (the head end on a tie):
            // not a feeler or a tail fin.
            let cw = (thick * SIDE).min(w);
            let filled = |x: usize| (0..h).filter(|&y| f[y * w + x][3] > 0).count();
            let columns: Vec<_> = (0..w).map(filled).collect();
            let x0 = (0..=w - cw)
                .max_by_key(|&x| columns[x..x + cw].iter().sum::<usize>())
                .unwrap_or(0);
            let (cut, ch) = crop(w, h, f, (x0, 0), (cw, h));
            fit(cw, ch, &cut, Fit::Centred)
        }
        (Some(c), None) => fit(w, h, c, Fit::Centred),
        (None, None) => [BG; SIDE * SIDE],
    }
}

/// The `size` window at `at` of a `w × h` image.
fn crop(
    w: usize,
    h: usize,
    px: &[[u8; 4]],
    at: (usize, usize),
    size: (usize, usize),
) -> (Vec<[u8; 4]>, usize) {
    let mut out = Vec::with_capacity(size.0 * size.1);
    for y in at.1..(at.1 + size.1).min(h) {
        out.extend_from_slice(&px[y * w + at.0..y * w + (at.0 + size.0).min(w)]);
    }
    let rows = out.len() / size.0.max(1);
    (out, rows)
}

/// A plant's face: the species card's sprite of a grown plant, scaled at
/// most by half so its leaves keep their shape, and cropped to what shows
/// the species best: a stem plant's crown, a floater's pads and roots, the
/// rest from the base up.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // small sizes
fn plant(sp: &desktank_sim::plants::PlantSpecies) -> Face {
    use desktank_sim::plants::Form;
    let ((w, h), px) = crate::plant_sprite::build(sp);
    if w == 0 || h == 0 {
        return [BG; SIDE * SIDE];
    }
    // A rosette fits whole (its crown and base both matter); the rest scale
    // so the shorter side fills the face. Never more than 2.25 texels per
    // pixel, so leaves keep their shape.
    let side = if matches!(sp.form, Form::Rosette(_)) {
        w.max(h)
    } else {
        w.min(h)
    };
    let k = (side as f32 / SIDE as f32).clamp(1.0, 2.25);
    let side = (SIDE as f32 * k).round() as usize;
    let (cw, ch) = (w.min(side), h.min(side));
    let top = matches!(sp.form, Form::Stem(_) | Form::Floater(_));
    let at = ((w - cw) / 2, if top { 0 } else { h - ch });
    let (cut, ch) = crop(w, h, &px, at, (cw, ch));
    fit(cw, ch, &cut, if top { Fit::Top } else { Fit::Bottom })
}

/// An ornament's face from its rest-pose art.
fn ornament(art: &OrnamentArt) -> Face {
    let (w, h) = art.size();
    let mut px = vec![[0u8; 4]; w * h];
    for (x, y, v) in art.pixels() {
        if let Some([r, g, b]) = art.colour(v) {
            px[y * w + x] = [r, g, b, 255];
        }
    }
    fit(w, h, &px, Fit::Centred)
}

/// How [`fit`] places art in the face, centred across.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// Centred, its scaled-down edge redrawn as a dark outline: creatures,
    /// devices and ornaments.
    Centred,
    /// Standing on the bottom row: rooted plants.
    Bottom,
    /// Hanging from the top row: a stem plant's crown, a floater.
    Top,
}

/// Whether texel `(x, y)` of a `w × h` image is opaque.
fn opaque(px: &[[u8; 4]], w: usize, h: usize, x: isize, y: isize) -> bool {
    let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
        return false;
    };
    x < w && y < h && px.get(y * w + x).is_some_and(|p| p[3] > 0)
}

/// A `w × h` RGBA image (alpha 0 or 255) in a face: as is if it fits, else
/// scaled down keeping its outline.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::many_single_char_names
)] // small sizes; pixel maths
fn fit(w: usize, h: usize, px: &[[u8; 4]], how: Fit) -> Face {
    let mut face = [BG; SIDE * SIDE];
    if w == 0 || h == 0 || px.len() < w * h {
        return face;
    }
    // Output size and texels per face pixel.
    let k = (w.max(h) as f32 / SIDE as f32).max(1.0);
    let (ow, oh) = (
        ((w as f32 / k).round() as usize).clamp(1, SIDE),
        ((h as f32 / k).round() as usize).clamp(1, SIDE),
    );
    let place = |ow: usize, oh: usize| {
        let oy = match how {
            Fit::Centred => (SIDE - oh) / 2,
            Fit::Bottom => SIDE - oh,
            Fit::Top => 0,
        };
        ((SIDE - ow) / 2, oy)
    };
    if k <= 1.0 {
        // Small art is enlarged a whole number of times.
        let n = SIDE / w.max(h);
        let (ox, oy) = place(w * n, h * n);
        for y in 0..h * n {
            for x in 0..w * n {
                let p = px[y / n * w + x / n];
                if p[3] > 0 {
                    face[(oy + y) * SIDE + ox + x] = [p[0], p[1], p[2]];
                }
            }
        }
        return face;
    }
    let (ox, oy) = place(ow, oh);
    // The art's own outline: opaque texels beside a bare one.
    let edge = |x: usize, y: usize| {
        let (x, y) = (x as isize, y as isize);
        [(-1, 0), (1, 0), (0, -1), (0, 1)]
            .into_iter()
            .any(|(dx, dy)| !opaque(px, w, h, x + dx, y + dy))
    };
    let mut cells: Vec<Option<[u8; 3]>> = vec![None; ow * oh];
    for cy in 0..oh {
        for cx in 0..ow {
            let x0 = (cx as f32 * k) as usize;
            let y0 = (cy as f32 * k) as usize;
            let x1 = (((cx + 1) as f32 * k).ceil() as usize).clamp(x0 + 1, w);
            let y1 = (((cy + 1) as f32 * k).ceil() as usize).clamp(y0 + 1, h);
            let mut inner: Vec<([u8; 3], u32)> = Vec::new();
            let mut all: Vec<([u8; 3], u32)> = Vec::new();
            let mut darkest: Option<[u8; 3]> = None;
            let (mut filled, mut total) = (0, 0);
            for y in y0..y1 {
                for x in x0..x1 {
                    total += 1;
                    let p = px[y * w + x];
                    if p[3] == 0 {
                        continue;
                    }
                    filled += 1;
                    let c = [p[0], p[1], p[2]];
                    count(&mut all, c);
                    if !edge(x, y) {
                        count(&mut inner, c);
                        if darkest.is_none_or(|d| luma(c) < luma(d)) {
                            darkest = Some(c);
                        }
                    }
                }
            }
            // Thin parts (fins, feelers, leaves) keep a pixel down to a
            // third covered.
            if filled * 3 < total {
                continue;
            }
            let base = mode(&inner).or_else(|| mode(&all));
            // A small dark mark inside (an eye, a stripe) stays.
            let c = match (base, darkest) {
                (Some(b), Some(d)) if luma(d) + 70 < luma(b) && luma(d) < 60 => Some(d),
                (b, _) => b,
            };
            cells[cy * ow + cx] = c;
        }
    }
    let at = |x: isize, y: isize| {
        (x >= 0 && y >= 0 && (x as usize) < ow && (y as usize) < oh)
            .then(|| cells[y as usize * ow + x as usize])
            .flatten()
    };
    for cy in 0..oh {
        for cx in 0..ow {
            let Some(c) = cells[cy * ow + cx] else {
                continue;
            };
            let (x, y) = (cx as isize, cy as isize);
            let rim = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .into_iter()
                .any(|(dx, dy)| at(x + dx, y + dy).is_none());
            // The silhouette's edge: a dark shade of its own colour.
            let c = if rim && how == Fit::Centred {
                outline(c)
            } else {
                c
            };
            face[(oy + cy) * SIDE + ox + cx] = c;
        }
    }
    face
}

fn count(tally: &mut Vec<([u8; 3], u32)>, c: [u8; 3]) {
    match tally.iter_mut().find(|(k, _)| *k == c) {
        Some((_, n)) => *n += 1,
        None => tally.push((c, 1)),
    }
}

/// The commonest colour (the first on a tie).
fn mode(tally: &[([u8; 3], u32)]) -> Option<[u8; 3]> {
    let mut best: Option<([u8; 3], u32)> = None;
    for &(c, n) in tally {
        if best.is_none_or(|(_, b)| n > b) {
            best = Some((c, n));
        }
    }
    best.map(|(c, _)| c)
}

/// Shades of a material, as the tank's palette has them (`palette.rs`).
const SHADES: [u32; 4] = [256, 240, 274, 225];

/// The tank's water, behind bubbles and food.
const WATER: [u8; 3] = [0x1f, 0x4e, 0x79];

/// Colours of clown vomit gravel's stones, as the tank draws them.
const NEON: [[u8; 3]; 6] = [
    [0xff, 0x2a, 0x9d],
    [0x00, 0x88, 0xff],
    [0x52, 0xf2, 0x18],
    [0xff, 0xde, 0x00],
    [0x9b, 0x26, 0xff],
    [0xff, 0x66, 0x00],
];

/// A material's swatch: its colour with the texture the tank gives it.
#[allow(clippy::too_many_lines)] // one short texture per ground style
fn swatch(m: &Material) -> Face {
    let c = m.colour;
    let mut face = [c; SIDE * SIDE];
    let mut put = |x: usize, y: usize, v: [u8; 3]| {
        if x < SIDE && y < SIDE {
            face[y * SIDE + x] = v;
        }
    };
    let seed = u32::from(m.id.0);
    match GroundStyle::for_material(m) {
        GroundStyle::Sand => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let k = match hash(x, y, seed) % 16 {
                        0 | 1 => 210,
                        2..=4 => SHADES[1],
                        5 | 6 => 286,
                        _ => SHADES[0],
                    };
                    put(x, y, scale(c, k));
                }
            }
        }
        GroundStyle::Gravel => {
            let neon = m.name == "clown_vomit_gravel";
            pebbles(&mut put, 4, |col, row| {
                let h = hash(col, row, seed);
                if neon {
                    NEON[(h % 6) as usize]
                } else {
                    scale(c, SHADES[(h % 4) as usize])
                }
            });
        }
        GroundStyle::Aquasoil => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let shift = (y / 3 % 2) * 2;
                    let (lx, ly) = ((x + shift) % 3, y % 3);
                    let tone = SHADES[(hash((x + shift) / 3, y / 3, seed) % 4) as usize];
                    let k = match (lx, ly) {
                        (2, _) | (_, 2) => 140,
                        (0, 0) => tone + 90,
                        (1, 1) => tone - 30,
                        _ => tone,
                    };
                    put(x, y, scale(c, k));
                }
            }
        }
        GroundStyle::Rock => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let s = y + x / 4;
                    let band = s / 4;
                    let k = match s % 4 {
                        0 => 300,
                        3 => 180,
                        _ => SHADES[(hash(band, x / 5, seed) % 4) as usize],
                    };
                    let grain = if hash(x, y, seed).is_multiple_of(9) {
                        24
                    } else {
                        0
                    };
                    put(x, y, scale(c, k - grain));
                }
            }
        }
        GroundStyle::DragonStone => {
            let ochre = [0xc0, 0x8a, 0x3a];
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let wave = (x / 3) % 2;
                    let ridge = (y + wave) % 5;
                    let mut v = match ridge {
                        0 => scale(c, 290),
                        4 => scale(c, 170),
                        _ => scale(c, SHADES[(hash(x / 2, y, seed) % 4) as usize]),
                    };
                    // Dark slots along a ridge and ochre patches.
                    if ridge == 4 && hash(x / 3, y / 5, seed).is_multiple_of(3) {
                        v = scale(c, 90);
                    } else if hash(x / 4, y / 4, seed ^ 7).is_multiple_of(4) && ridge != 0 {
                        v = mix(v, ochre, 110);
                    }
                    put(x, y, v);
                }
            }
        }
        GroundStyle::Seiryu => {
            let tan = [0xc8, 0xb0, 0x88];
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let mut v = scale(c, SHADES[(hash(x, y, seed) % 4) as usize]);
                    if (x + 16 - y) % 7 == 0 && !hash(x / 3, y / 3, seed).is_multiple_of(3) {
                        v = scale(c, 140); // dark streak
                    } else if (x + 2 * y) % 11 == 0 {
                        v = tan; // vein
                    } else if (x + y) % 6 == 1 && hash(x, y / 2, seed).is_multiple_of(2) {
                        v = scale(c, 300); // pale face
                    } else if hash(x, y, seed ^ 3).is_multiple_of(13) {
                        v = scale(c, 110); // pit
                    }
                    put(x, y, v);
                }
            }
        }
        GroundStyle::Driftwood => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    // Fibres that wave along the grain, round a knot.
                    let (dx, dy) = (x.abs_diff(10), y.abs_diff(7));
                    let knot = dx * dx + 2 * dy * dy;
                    let k = if knot <= 2 {
                        130
                    } else if knot <= 6 {
                        200
                    } else {
                        let f = (y * 2 + [0, 0, 1, 1, 1, 0, 0, 0][x % 8]) % 5;
                        [300, 256, 210, 256, 170][f]
                    };
                    put(x, y, scale(c, k));
                }
            }
        }
        GroundStyle::Water => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    #[allow(clippy::cast_possible_truncation)] // y < SIDE
                    let mut v = scale(c, 320 - 6 * y as u32);
                    // Shimmer: short lit dashes.
                    if (y == 3 && (2..6).contains(&x))
                        || (y == 7 && (9..14).contains(&x))
                        || (y == 11 && (4..7).contains(&x))
                    {
                        v = mix(v, [0xff; 3], 90);
                    }
                    put(x, y, v);
                }
            }
        }
        GroundStyle::Fertiliser => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let wisp = (x + [0, 1, 2, 2, 1, 0, 0, 1][y % 8] + y / 2) % 6;
                    let k = [310, 280, 256, 230, 220, 240][wisp];
                    put(x, y, scale(mix(WATER, c, 200), k));
                }
            }
        }
        GroundStyle::Bubble => {
            face.fill(WATER);
            let air = m.name == "air_bubble";
            let bubbles: &[(usize, usize, usize)] = if air {
                &[(5, 10, 3), (11, 4, 2), (12, 12, 1), (3, 3, 1)]
            } else {
                &[
                    (4, 4, 1),
                    (10, 3, 1),
                    (7, 8, 2),
                    (12, 11, 1),
                    (3, 12, 1),
                    (13, 7, 0),
                ]
            };
            for &(bx, by, r) in bubbles {
                bubble(&mut face, c, bx, by, r);
            }
        }
        GroundStyle::Detritus => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let h = hash(x, y, seed);
                    let k = match h % 7 {
                        0 => 170,
                        1 => 330,
                        2 => 210,
                        _ => SHADES[(h / 7 % 4) as usize],
                    };
                    put(x, y, scale(c, k));
                }
            }
            if m.name == "waste" {
                // Strands.
                for &(sx, sy) in &[(2, 3), (8, 6), (4, 11), (11, 12)] {
                    for i in 0..4 {
                        put(sx + i, sy + usize::from(i == 2), scale(c, 150));
                        put(sx + i, sy + usize::from(i == 2) - 1, scale(c, 330));
                    }
                }
            }
        }
        GroundStyle::Default | GroundStyle::Air | GroundStyle::Device | GroundStyle::Ornament => {
            food(&mut face, m);
        }
    }
    face
}

/// Pebbles `size` texels a side (the last row and column a crevice) in a
/// running bond, each in `colour(col, row)`, lit from the top left.
fn pebbles(
    put: &mut impl FnMut(usize, usize, [u8; 3]),
    size: usize,
    colour: impl Fn(usize, usize) -> [u8; 3],
) {
    for y in 0..SIDE {
        for x in 0..SIDE {
            let row = y / size;
            // Each row starts at its own offset, so the stones don't line up.
            let shift = (row * 3 + row / 2) % size;
            let col = (x + shift) / size;
            let (lx, ly) = ((x + shift) % size, y % size);
            let c = colour(col, row);
            let last = size - 1;
            let v = if lx == last || ly == last {
                scale(c, 90)
            } else if (lx == 0 || lx == last - 1) && (ly == 0 || ly == last - 1) && lx + ly > 0 {
                // Rounded corners.
                scale(c, 170)
            } else if lx + ly == 0 || (lx + ly == 1) {
                mix(c, [0xff; 3], 90)
            } else {
                c
            };
            put(x, y, v);
        }
    }
}

/// A bubble of radius `r` at `(bx, by)` over water: a rim in `c`, a
/// see-through body and a glint.
fn bubble(face: &mut Face, c: [u8; 3], bx: usize, by: usize, r: usize) {
    #[allow(clippy::cast_possible_wrap)] // small
    let (bx, by, r) = (bx as isize, by as isize, r as isize);
    for y in by - r - 1..=by + r + 1 {
        for x in bx - r - 1..=bx + r + 1 {
            let (Ok(ux), Ok(uy)) = (usize::try_from(x), usize::try_from(y)) else {
                continue;
            };
            if ux >= SIDE || uy >= SIDE {
                continue;
            }
            let d2 = (x - bx).pow(2) + (y - by).pow(2);
            let i = uy * SIDE + ux;
            if r == 0 {
                if d2 == 0 {
                    face[i] = c;
                }
            } else if d2 <= r * r {
                face[i] = mix(face[i], c, 90);
            } else if d2 < (r + 1) * (r + 1) {
                face[i] = mix(face[i], c, 200);
            }
        }
    }
    if r > 0 {
        let (gx, gy) = (bx - r / 2 - 1 + r % 2, by - r / 2 - 1 + r % 2);
        if let (Ok(gx), Ok(gy)) = (usize::try_from(gx), usize::try_from(gy))
            && gx < SIDE
            && gy < SIDE
        {
            face[gy * SIDE + gx] = [0xff; 3];
        }
    }
}

/// Food and other loose things: pieces of the material scattered over
/// water, each drawn as what it is.
fn food(face: &mut Face, m: &Material) {
    for v in face.iter_mut() {
        *v = WATER;
    }
    let c = m.colour;
    let mut put = |x: usize, y: usize, v: [u8; 3]| {
        if x < SIDE && y < SIDE {
            face[y * SIDE + x] = v;
        }
    };
    // Pieces as small bitmaps: `#` the colour, `+` lit, `-` shaded,
    // `o` outline.
    let mut piece = |x0: usize, y0: usize, art: &[&str]| {
        for (y, row) in art.iter().enumerate() {
            for (x, ch) in row.bytes().enumerate() {
                let v = match ch {
                    b'#' => c,
                    b'+' => mix(c, [0xff; 3], 100),
                    b'-' => scale(c, 190),
                    b'o' => outline(c),
                    _ => continue,
                };
                put(x0 + x, y0 + y, v);
            }
        }
    };
    match m.name.as_str() {
        "flake_food" => {
            piece(1, 1, &["o+#o", "o##-o", ".o-o"]);
            piece(9, 3, &[".o+o", "o+##o", "o#-o"]);
            piece(3, 8, &["o+o.", "o##oo", ".o#-o", "..oo"]);
            piece(10, 10, &["o+#o", ".o-#o", "..oo"]);
        }
        "sinking_pellet" => {
            for &(x, y) in &[(1, 2), (9, 1), (5, 7), (11, 9), (2, 12), (8, 13)] {
                piece(x, y, &[".oo.", "o+#o", "o#-o", ".oo."]);
            }
        }
        "bloodworm" => {
            piece(
                1,
                2,
                &[
                    "o##o......",
                    ".o-#o..o#o",
                    "..o##oo#-o",
                    "...o-##-o.",
                    "....oooo..",
                ],
            );
            piece(
                4,
                9,
                &[
                    "..o##o....",
                    ".o#--#o...",
                    "o#o..o#o.o",
                    "oo....o##o",
                    "......ooo.",
                ],
            );
        }
        "algae_wafer" => {
            piece(
                2,
                2,
                &[
                    "...oooooo...",
                    ".oo+#+###oo.",
                    "o++#-##+##-o",
                    "o+#####-###o",
                    "o#-#+###+#-o",
                    "o###-#+####o",
                    "o#+####-##-o",
                    "o-##+#-###-o",
                    ".oo#---#-oo.",
                    "...oooooo...",
                ],
            );
        }
        "brine_shrimp" => {
            for &(x, y) in &[(1, 2), (8, 1), (4, 6), (11, 6), (2, 11), (9, 11), (12, 14)] {
                piece(x, y, &["o##+", ".o-o"]);
            }
        }
        "root_tab" => {
            piece(1, 3, &[".oooooo.", "o++##--o", "o#####-o", ".oooooo."]);
            piece(6, 9, &[".oooooo.", "o++##--o", "o#####-o", ".oooooo."]);
        }
        _ => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    if hash(x, y, u32::from(m.id.0)).is_multiple_of(5) {
                        put(x, y, scale(c, SHADES[(hash(y, x, 1) % 4) as usize]));
                    }
                }
            }
        }
    }
}

/// Side of a palette face in pixels, for hosts that draw the palette
/// themselves (the web's buttons).
#[allow(clippy::cast_possible_truncation)] // 16
pub const FACE_SIDE: u32 = SIDE as u32;

/// `face` as opaque sRGB RGBA8, row-major from the top left.
fn rgba(face: &Face) -> Vec<u8> {
    face.iter().flat_map(|&[r, g, b]| [r, g, b, 0xff]).collect()
}

/// Palette item `item`'s face in `world`, as the HUD palette draws it:
/// [`FACE_SIDE`]² opaque sRGB RGBA8 pixels, row-major. For hosts that draw
/// the palette themselves.
#[must_use]
pub fn palette_face(world: &World, item: PaletteItem) -> Vec<u8> {
    rgba(&self::item(
        item,
        world.materials(),
        world.species(),
        world.plant_species(),
        world.device_kinds(),
    ))
}

/// A morph-row face as [`palette_face`] gives it: `morph`'s look of
/// creature species `id`, or the automatic-stocking arrows for `None`.
#[must_use]
pub fn morph_face(world: &World, id: SpeciesId, morph: Option<u8>) -> Vec<u8> {
    rgba(&self::morph(world.species(), id, morph))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_has_a_face_of_its_own_in_its_sub_category() {
        let mats = MaterialTable::builtin().unwrap();
        let w =
            desktank_sim::World::new(desktank_sim::WorldConfig::default(), mats.clone()).unwrap();
        let species = SpeciesTable::builtin_for(&mats).unwrap();
        let plants = PlantSpeciesTable::builtin_for(&mats).unwrap();
        let devices = DeviceKinds::builtin().unwrap();
        let mut all_plants = Vec::new();
        for tab in desktank_sim::tools::Tools::palette_tree(&w) {
            for sub in &tab.subs {
                // Touch hosts add the hand ("no tool") to the tools.
                let hand = (sub.path.holds() == desktank_sim::tools::Holds::Tools)
                    .then_some(PaletteItem::Tool(Tool::Hand));
                let faces: Vec<_> = hand
                    .iter()
                    .chain(&sub.items)
                    .map(|&i| (i, item(i, &mats, &species, &plants, &devices)))
                    .collect();
                for (n, (a, fa)) in faces.iter().enumerate() {
                    let drawn = fa.iter().filter(|&&p| p != BG).count();
                    assert!(drawn >= 16, "{a:?} draws only {drawn} pixels");
                    for (b, fb) in &faces[n + 1..] {
                        assert_ne!(fa, fb, "{a:?} and {b:?} look the same");
                    }
                    if let PaletteItem::Tool(Tool::Plant(_)) = a {
                        all_plants.push(*fa);
                    }
                }
            }
        }
        // No two plants look alike, whatever their sub-category.
        assert_eq!(all_plants.len(), plants.iter().count());
        for (n, a) in all_plants.iter().enumerate() {
            assert!(all_plants[n + 1..].iter().all(|b| a != b));
        }
    }

    #[test]
    fn a_scaled_down_creature_keeps_a_dark_outline() {
        let mats = MaterialTable::builtin().unwrap();
        let species = SpeciesTable::builtin_for(&mats).unwrap();
        for name in ["betta", "common_goldfish", "honey_gourami"] {
            let id = species.id(name).unwrap();
            let face = creature(&species, id, None);
            let at = |x: usize, y: usize| (x < SIDE && y < SIDE).then(|| face[y * SIDE + x]);
            // The silhouette's edge (beside a bare pixel) is darker on
            // average than its inside.
            let (mut edge, mut inside) = (Vec::new(), Vec::new());
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let Some(c) = at(x, y).filter(|&c| c != BG) else {
                        continue;
                    };
                    let bare = [(1, 0), (0, 1), (2, 1), (1, 2)]
                        .into_iter()
                        .any(|(dx, dy)| {
                            let (Some(nx), Some(ny)) =
                                ((x + dx).checked_sub(1), (y + dy).checked_sub(1))
                            else {
                                return true;
                            };
                            at(nx, ny).is_none_or(|n| n == BG)
                        });
                    if bare { &mut edge } else { &mut inside }.push(luma(c));
                }
            }
            let mean = |v: &[u32]| v.iter().sum::<u32>() / u32::try_from(v.len().max(1)).unwrap();
            assert!(edge.len() >= 8 && inside.len() >= 8, "{name}");
            assert!(mean(&edge) * 3 < mean(&inside) * 2, "{name}");
        }
    }

    #[test]
    fn small_art_is_enlarged_and_large_art_fits() {
        let px = vec![[0x80, 0x40, 0x20, 255]; 8 * 4];
        let face = fit(8, 4, &px, Fit::Centred);
        assert_eq!(face.iter().filter(|&&p| p != BG).count(), 16 * 8);
        // 40 × 20 is drawn 16 × 8: on the bottom row for a plant (no
        // outline), centred with a dark rim for a creature.
        let big = vec![[0x80, 0x40, 0x20, 255]; 40 * 20];
        let plant = fit(40, 20, &big, Fit::Bottom);
        assert_eq!(plant[SIDE * SIDE - 1], [0x80, 0x40, 0x20]);
        assert_eq!(plant.iter().filter(|&&p| p != BG).count(), 16 * 8);
        let creature = fit(40, 20, &big, Fit::Centred);
        assert_eq!(creature[4 * SIDE], outline([0x80, 0x40, 0x20]));
        assert_eq!(creature[8 * SIDE + 8], [0x80, 0x40, 0x20]);
    }

    #[test]
    fn the_size_disc_grows_with_the_radius_and_stays_inside_its_face() {
        use desktank_sim::tools::{MAX_RADIUS, MIN_RADIUS};
        let ink = |radius| size(1, radius).iter().filter(|&&p| p != BG).count();
        let mut last = 0;
        for radius in MIN_RADIUS..=MAX_RADIUS {
            let drawn = ink(radius);
            assert!(drawn >= last, "radius {radius}");
            last = drawn;
        }
        assert!(ink(MIN_RADIUS) >= 1, "the smallest brush is still a dot");
        assert!(ink(MAX_RADIUS) > 100, "the largest nearly fills the face");
        assert_eq!(size(1, 1000), size(1, MAX_RADIUS), "past the limit");
        assert!(size(0, 5).iter().filter(|&&p| p != BG).count() > 10);
        assert_ne!(size(0, 5), size(2, 5), "minus and plus differ");
    }

    #[test]
    fn glyphs_are_sixteen_square_and_use_only_their_inks() {
        for g in [
            &SCOOP, &NO_TOOL, &NET, &INSPECT, &GLUE, &MAGNIFY, &GEAR, &CYCLE, &MINUS, &PLUS,
        ] {
            for row in g.rows {
                assert_eq!(row.len(), SIDE, "{row}");
                for c in row.bytes() {
                    assert!(
                        matches!(c, b'.' | b'o') || g.inks.iter().any(|(k, _)| *k == c),
                        "{row}: {}",
                        c as char
                    );
                }
            }
        }
    }
}
