// The cell grid drawn as pixel art: each fragment finds its cell (integer
// scale, nearest by construction), looks up (material, variant) in the
// palette, darkens water with depth and tints by the time of day. Plant
// cells (T6b, T6d) are drawn from their species instead, at two texels per
// cell side like the sprites, or four at scales divisible by four: the
// cell's state bytes are its plant id (a rigid cell's are its sub-cell
// outline mask instead, see `outline_of`), whose texel in the plant texture
// holds its health, colouration and species id; the species texture holds
// the colour ramps, part shapes and colouration colour. A plant shifts
// towards its colouration colour (strong light, lean water), pales,
// yellows and then browns and turns translucent as its health falls. The interact overlay (palette and brush
// outline) is drawn on top. Creature sprites are instanced quads
// drawn after the grid (vs_sprite / fs_sprite), two atlas texels per cell
// side, or four from the fine frames at scales divisible by four.
// 2.5D depth (D21): sprites come back to front, and a sprite fragment over
// a covered texel of a plant cell in a nearer band is discarded, so the
// plant the grid drew there stays in front; plant cells behind it are
// simply drawn over. Creatures and plant cells fade a little towards the
// water colour with depth.
// Advanced building: with a band active (view.building), plant and rigid
// cells and sprites in bands in front of it are drawn at a reduced opacity or
// not at all, and no longer hide what is behind them. Off, it is one uniform
// compare per cell and sprite.
// Night glow (the blinker): a glowing creature's instance carries its glow
// colour and strength; fs_sprite adds it after the daylight tint, scaled
// by the darkness (view.daylight.w), weighted per texel (outline most, eye
// whites less, body faintly, pupils not at all), and at night its quad
// grows by HALO texels for a soft halo blended over the water.
// WebGL2-safe: textureLoad on 8-bit unorm textures, one uniform buffer, a
// per-instance vertex buffer, no storage buffers.

struct View {
    // Grid size in cells.
    grid: vec2<f32>,
    // Top-left of the grid in target pixels.
    offset: vec2<f32>,
    // Target pixels per cell.
    scale: f32,
    // Top water row; depth is measured from here to the floor.
    surface_row: f32,
    // Darkening of tinted materials at the floor (0 = none).
    depth_dim: f32,
    // 1 if the target is sRGB (it encodes on write, so the shader, which
    // shades sRGB-encoded palette values, outputs linear); 0 if not.
    srgb_target: f32,
    // Letterbox colour (rgb, sRGB-encoded) and overlay water opacity (a, -1 for opaque).
    backdrop: vec4<f32>,
    // Palette: top-left in target pixels, target pixels per palette pixel,
    // and 1 if shown.
    hud: vec4<f32>,
    // Palette image size in palette pixels (xy), the field overlay (z: 0 none,
    // 1 nutrient, 2 CO2, 3 light, 4 flow), and the normalized surface-current
    // ripple speed threshold (w: > 0 when strong surface current is active).
    hud_size: vec4<f32>,
    // Species card: top-left in target pixels, target pixels per card pixel,
    // and 1 if shown.
    card: vec4<f32>,
    // Card image size in card pixels (xy) and its HUD texture origin (zw).
    card_size: vec4<f32>,
    // In-tank inspect card: as `card` and `card_size`, for its own region.
    inspect: vec4<f32>,
    inspect_size: vec4<f32>,
    // Brush outline: centre cell, radius in cells, and 1 if shown.
    cursor: vec4<f32>,
    // Day and night: a colour multiplier for the tank (rgb; 1 by day), and
    // how dark it is (w: 0 by day, 1 at night) for glowing creatures.
    daylight: vec4<f32>,
    // Target size in pixels (xy), sway phase in seconds (z), and flags (w:
    // bit 0 when sway is active, bit 1 when any rosette's broad blades are
    // drawn, see `wing_source`).
    target_size: vec4<f32>,
    // Material ids of the plant parts root (x), stem (y) and leaf (z), and
    // of water (w); -1 if missing.
    plant_parts: vec4<f32>,
    // Material ids of the runner (x), floating leaf (y), rhizome (z) and
    // air (w); -1 if missing.
    plant_parts2: vec4<f32>,
    // Circular magnifier lens in target pixels: centre (xy), inner radius (z),
    // and bezel/handle pixel-art block size (w); z = 0 outside the lens pass.
    lens: vec4<f32>,
    // Nonempty coat (x), rear or side glass (y), front film on opaque water (z),
    // and OLED mode (w: 1 when the tank is opaque and its background is true
    // black, 0 otherwise; see `oled`).
    algae: vec4<f32>,
    // Centimetre ruler (`ruler.rs`): art pixel size in target pixels (x; 0
    // when off), target pixels per cm (y), label step in cm (z) and the
    // smallest tick step in cm (w).
    ruler: vec4<f32>,
    // Advanced building (`building_front`): the active band plus one (x; 0
    // when off, so nothing is in front) and the opacity the bands in front
    // of it keep (y; 0 hides them).
    building: vec4<f32>,
    // Active HOB waterfall spillway ripple zones (MAX_DEVICES = 16):
    // (x0, x1_exclusive, spillway_y, flow_strength); w <= 0 terminates the list.
    ripples: array<vec4<f32>, 16>,
    // Bounds (x0, y0, x1, y1) of up to four groups of epiphyte plants, with
    // room for blade edges and sway; unused boxes are empty.
    epiphyte_boxes: array<vec4<f32>, 4>,
    // Direction light travels in cell coordinates (xy); lightmap UV per cell (zw).
    // Off uses (1, 1) for the original painted bevels.
    light_dir: vec4<f32>,
    // Caustics: strength (x; 0 hides them) and the pattern's phase in steps (y).
    caustics: vec4<f32>,
};

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var cells: texture_2d<f32>;
@group(0) @binding(2) var palette: texture_2d<f32>;
@group(0) @binding(3) var hud: texture_2d<f32>;
// Nutrient, CO2, light and current speed per 8x8-cell field cell, for the overlay.
@group(0) @binding(4) var fields: texture_2d<f32>;
// Creature sprite frames (sRGB-encoded RGBA; alpha 0 is transparent).
@group(0) @binding(5) var atlas: texture_2d<f32>;
// Per plant id (id & 255 across, id >> 8 down): health (r), colouration
// (g) and species id (a).
@group(0) @binding(6) var plant_tints: texture_2d<f32>;
// Per species id (down): RAMP shades each for root, stem and leaf, then the
// shapes texel (leaf, stem, root) and the sizes texel (stem height, root
// depth, leaf length; blade length, root depth, blade length for rosettes
// and carpets) and the colouration texel (colour, a = 1 if it colours), as
// bytes (plants.rs).
@group(0) @binding(7) var plant_species: texture_2d<f32>;
// R: physical band (tagged for terrain and loose powder). GBA: visual bed
// material, grain variant and tagged depth. A is zero without cover.
// Bytes are divided by 255.
@group(0) @binding(8) var bands: texture_2d<f32>;
// Per 8x8-cell field cell (128/255 = 0): the 2D flow vector (rg), for the
// overlay and surface ripples, and the sway lean (b; renderer.rs `sway_lean`).
@group(0) @binding(9) var flow: texture_2d<f32>;
// Algae's variety (high nibble) and density (low nibble) per grid cell.
@group(0) @binding(10) var coat: texture_2d<f32>;
// Front, back, left and right glass film per 8x8-cell field block, each a
// variety (high nibble) and density (low nibble); read by texel, not filtered.
@group(0) @binding(11) var glass: texture_2d<f32>;
// Baked spot and slime patterns (at 2 and 4 texels per cell) and variety
// colours (algae.rs).
@group(0) @binding(12) var look_atlas: texture_2d<f32>;
// Row 0: inverse body poses by pose slot (slot 0: none). Row 1: per material
// the art image's (start texel, width, height, 1) in `ornament_art`.
@group(0) @binding(13) var ornaments: texture_2d<f32>;
// The quarter-cell art images (Rgba8Unorm, alpha 1 where opaque), 256 texels wide.
@group(0) @binding(14) var ornament_art: texture_2d<f32>;
// RGB is ambient plus direct illumination, A is direct visibility.
@group(0) @binding(15) var lightmap: texture_2d<f32>;
@group(0) @binding(16) var light_sampler: sampler;

// The back band (DEPTH_BANDS - 1; renderer.rs checks it).
const BACK_BAND: f32 = 7.0;
const RIGID_BAND_TAG: f32 = BACK_BAND + 1.0;
const SUBSTRATE_BAND_TAG: f32 = 2.0 * RIGID_BAND_TAG;
const POWDER_BAND_TAG: f32 = 3.0 * RIGID_BAND_TAG;
// Depth cue at the back band: how far colours fade towards HAZE and how
// much darker they get (none at the front glass).
const HAZE_MIX: f32 = 0.22;
const HAZE_DIM: f32 = 0.1;
// Haze colour, sRGB-encoded: a deep water blue.
const HAZE: vec3<f32> = vec3<f32>(0.11, 0.27, 0.42);

// OLED mode (opaque tanks only; the host clears it for the overlay): water,
// air and the letterbox are exactly black, and the depth haze fades to black
// instead of blue, so only creatures, plants, ground, devices, bubbles and
// ripples light pixels.
fn oled() -> bool {
    return view.algae.w > 0.5;
}

fn haze() -> vec3<f32> {
    return select(HAZE, vec3<f32>(0.0), oled());
}

// Ground styles stored in palette.a (palette.rs GroundStyle; renderer.rs checks them).
const STYLE_DEFAULT: i32 = 0;
const STYLE_WATER: i32 = 1;
const STYLE_AIR: i32 = 2;
const STYLE_FERTILISER: i32 = 3;
const STYLE_SAND: i32 = 4;
const STYLE_GRAVEL: i32 = 5;
const STYLE_AQUASOIL: i32 = 6;
const STYLE_ROCK: i32 = 7;
const STYLE_DRIFTWOOD: i32 = 8;
const STYLE_BUBBLE: i32 = 9;
const STYLE_DETRITUS: i32 = 11;
const STYLE_DEVICE: i32 = 12;
const STYLE_DRAGON_STONE: i32 = 13;
const STYLE_SEIRYU: i32 = 14;
const STYLE_ORNAMENT: i32 = 15;

// Plant parts (desktank_sim::Part).
const PART_ROOT: i32 = 0;
const PART_STEM: i32 = 1;
const PART_LEAF: i32 = 2;
const PART_RUNNER: i32 = 3;
const PART_FLOAT: i32 = 4;
const PART_RHIZOME: i32 = 5;
// Species texture layout (plants.rs).
const RAMP: i32 = 8;
const SHAPES_COLUMN: i32 = 24;
const SIZES_COLUMN: i32 = 25;
const COLOUR_COLUMN: i32 = 26;
// Health (T6b, T6d): untinted at and above VIGOROUS, paling to YELLOW by
// YELLOW_AT (where leaves start to drop), then browning to DEAD_BROWN at 0,
// each shade keeping its lightness; below FADE_AT it turns translucent,
// down to MIN_OPACITY.
const VIGOROUS: f32 = 0.8;
const YELLOW_AT: f32 = 0.5;
const YELLOW: vec3<f32> = vec3<f32>(1.0, 0.92, 0.55);
const DEAD_BROWN: vec3<f32> = vec3<f32>(0.5, 0.36, 0.2);
const FADE_AT: f32 = 0.3;
const MIN_OPACITY: f32 = 0.35;
// Colouration (T6d): how much of a plant's colouration its darkest (vs
// lightest, newest) shades take, its stems' share of its leaves', and how
// far ahead of the colouration the shift runs.
const COLOUR_DARK: f32 = 0.5;
const COLOUR_STEM: f32 = 0.5;
const COLOUR_GAIN: f32 = 1.6;
// The colouration a stem plant's tips always show, of the full amount: a hint
// of the species' tip colour (the sprite's) in fertilised water; the light
// colours it fully.
const TIP_TINT: f32 = 0.25;
// Shapes (desktank_sim::plants::{LeafShape, StemShape, RootShape}).
// A broad stem leaf's upper cell has its row cell's position plus this
// (desktank_sim::plants::LEAF_UPPER).
const LEAF_UPPER: i32 = 32;
// A whorled feather leaf (cabomba), drawn as a disc of rays (internal).
const LEAF_WHORL: i32 = 100;
const LEAF_LANCEOLATE: i32 = 0;
const LEAF_NEEDLE: i32 = 1;
const LEAF_ROUND: i32 = 2;
const LEAF_FEATHER: i32 = 3;
// Set in a rosette species' shapes texel's w (the arrangement, 0 for
// rosettes): its sword blades are drawn broad (`wide_blade_cover`; an
// epiphyte's, java fern's, keep their own art). Ribbons are always the thin
// strap.
const ROSETTE_FLAG: i32 = 128;
// Set in a carpet species' shapes texel's w: its grass tufts and pads draw
// their own art (`carpet_cover`).
const CARPET_FLAG: i32 = 32;
const LEAF_RIBBON: i32 = 4;
const LEAF_SWORD: i32 = 5;
const LEAF_GRASS: i32 = 6;
const LEAF_PAD: i32 = 7;
const LEAF_LENS: i32 = 8;
const LEAF_DISC: i32 = 9;
const LEAF_LOTUS: i32 = 10;
const STEM_STALK: i32 = 0;
const STEM_THICK: i32 = 1;
const STEM_FUZZ: i32 = 2;
const STEM_FROND: i32 = 3;
const STEM_VELVET: i32 = 4;
const ROOT_STRAND: i32 = 0;
const ROOT_THICK: i32 = 1;

// The fields at `cell`, interpolated between field-cell centres.
fn field_at(cell: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(fields));
    let f = (cell + 0.5) / 8.0 - 0.5;
    let base = floor(f);
    let t = f - base;
    let lo = clamp(vec2<i32>(base), vec2<i32>(0), size - 1);
    let hi = clamp(vec2<i32>(base) + 1, vec2<i32>(0), size - 1);
    let a = textureLoad(fields, vec2<i32>(lo.x, lo.y), 0);
    let b = textureLoad(fields, vec2<i32>(hi.x, lo.y), 0);
    let c = textureLoad(fields, vec2<i32>(lo.x, hi.y), 0);
    let d = textureLoad(fields, vec2<i32>(hi.x, hi.y), 0);
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

// The 2D flow vector for one 8x8-cell field block, in [-1, 1] per axis.
fn flow_block(block: vec2<i32>) -> vec2<f32> {
    let size = vec2<i32>(textureDimensions(flow));
    let b = clamp(block, vec2<i32>(0), size - 1);
    let raw = textureLoad(flow, b, 0).rg;
    return (raw * 255.0 - 128.0) / 127.0;
}

// The sway lean at grid position `g` (in cells), in [-1, 1], interpolated
// between field-cell centres so swaying plants bend smoothly.
fn sway_lean_at(g: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(flow));
    let f = g / 8.0 - 0.5;
    let base = floor(f);
    let t = f - base;
    let lo = clamp(vec2<i32>(base), vec2<i32>(0), size - 1);
    let hi = clamp(vec2<i32>(base) + 1, vec2<i32>(0), size - 1);
    let a = textureLoad(flow, vec2<i32>(lo.x, lo.y), 0).b;
    let b = textureLoad(flow, vec2<i32>(hi.x, lo.y), 0).b;
    let c = textureLoad(flow, vec2<i32>(lo.x, hi.y), 0).b;
    let d = textureLoad(flow, vec2<i32>(hi.x, hi.y), 0).b;
    return (mix(mix(a, b, t.x), mix(c, d, t.x), t.y) * 255.0 - 128.0) / 127.0;
}

// Whether `cell` is inside the brush disc (the same test as World::paint).
fn in_brush(cell: vec2<f32>) -> bool {
    let d = cell - view.cursor.xy;
    let r = view.cursor.z;
    return dot(d, d) <= r * r + r;
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle covering the target.
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Where a grid fragment's plant art comes from: its own cell, or a swaying
// neighbour's leaf drawn over it (`from_sway`); `swayed_away` when its own
// swaying leaf moved off it, revealing what is behind. `part` is -1 when no
// plant is drawn here.
struct GridSource {
    at: vec2<i32>,
    texel: vec4<f32>,
    part: i32,
    quarter: vec2<i32>,
    from_sway: bool,
    swayed_away: bool,
};

// A selected plant texel. Epiphytes compute cover while choosing which
// blade is visible; other plants calculate it in their regular shape code.
struct PlantArt {
    src: GridSource,
    cover: vec2<i32>,
};

// The HUD pixel at `pos` if the species card, the palette or the inspect
// card is shown and covers it (alpha above 0.5), else alpha 0; the species
// card is on top, then the palette, then the inspect card. Every pass
// that must leave the HUD alone (grid, plants, sprites, the lens frame)
// asks this, so they can't disagree about what it covers.
fn hud_at(pos: vec2<f32>) -> vec4<f32> {
    if view.card.w > 0.5 {
        let p = floor((pos - view.card.xy) / view.card.z);
        if all(p >= vec2<f32>(0.0)) && all(p < view.card_size.xy) {
            return textureLoad(hud, vec2<i32>(p) + vec2<i32>(view.card_size.zw), 0);
        }
    }
    if view.hud.w > 0.5 {
        let p = floor((pos - view.hud.xy) / view.hud.z);
        if all(p >= vec2<f32>(0.0)) && all(p < view.hud_size.xy) {
            return textureLoad(hud, vec2<i32>(p), 0);
        }
    }
    if view.inspect.w > 0.5 {
        let p = floor((pos - view.inspect.xy) / view.inspect.z);
        if all(p >= vec2<f32>(0.0)) && all(p < view.inspect_size.xy) {
            return textureLoad(hud, vec2<i32>(p) + vec2<i32>(view.inspect_size.zw), 0);
        }
    }
    return vec4<f32>(0.0);
}

// The quarter of its cell that grid position `g` falls in.
fn quarter_of(g: vec2<f32>, cell: vec2<f32>) -> vec2<i32> {
    return clamp(vec2<i32>(floor((g - cell) * 4.0)), vec2<i32>(0), vec2<i32>(3));
}

// Rosette blades (sword and ribbon) are broader than their one-cell path: a
// water pixel beside a blade cell draws that blade's wing, so a blade's
// texels reach a cell either side of its own. The result is that blade cell
// (xy) and the texel's quarter in it (zw, with z unclamped: below 0 left of
// the cell, above 3 right of it), or w = -1 for none. The nearer side is
// tried first, then the other: two cell reads, and none where no rosette is
// in the tank. (A vec4, not a GridSource: it keeps SwiftShader's registers
// down.)
fn wing_source(g: vec2<f32>) -> vec4<i32> {
    let cell = vec2<i32>(floor(g));
    let right = fract(g.x) >= 0.5;
    for (var i = 0; i < 2; i++) {
        let nb = cell + vec2<i32>(select(-1, 1, right == (i == 0)), 0);
        if inside(nb) {
            let t = textureLoad(cells, nb, 0);
            if round(t.r * 255.0) == view.plant_parts.z {
                let shape = textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, i32(round(plant_of(t).a * 255.0))), 0) * 255.0;
                if abs(shape.x - 4.5) < 1.0 && shape.w > f32(ROSETTE_FLAG) - 0.5 {
                    let q = (g - vec2<f32>(nb)) * 4.0;
                    return vec4<i32>(nb, i32(floor(q.x)), clamp(i32(floor(q.y)), 0, 3));
                }
            }
        }
    }
    return vec4<i32>(0, 0, 0, -1);
}

fn grid_source(grid_pos: vec2<f32>, at: vec2<i32>, texel: vec4<f32>, quarter: vec2<i32>) -> GridSource {
    let part = part_of(texel);
    var src = GridSource(at, texel, part, quarter, false, false);
    let sway_on = (i32(view.target_size.w + 0.5) & 1) != 0;
    let wings = view.target_size.w > 1.5 && view.scale >= 2.0;
    let self_sways = sway_on && part >= 0 && is_swaying_part(part, texel);
    let sway_here = sway_on && (part < 0 || self_sways);
    let s_grid = vec2<f32>(grid_pos.x - sway_dx(grid_pos), grid_pos.y);
    let s_cell = floor(s_grid);
    let s_at = vec2<i32>(s_cell);
    var s_sways = false;
    var s_texel = vec4<f32>(0.0);
    var s_part = -1;
    if sway_here && inside(s_at) {
        s_texel = textureLoad(cells, s_at, 0);
        s_part = part_of(s_texel);
        s_sways = s_part >= 0 && is_swaying_part(s_part, s_texel);
    }
    // Whether this is a water cell (read only where it matters: one call
    // site, since every call site of an inlined function costs Chromium 68's
    // SwiftShader its own registers).
    let water = part < 0 && (wings || (sway_here && s_sways))
        && effective_style(at, style_of(texel)) == STYLE_WATER;
    // Whether to look for a blade's wing, and where (also one call).
    var want_wing = false;
    var wing_at = grid_pos;
    var wing_sways = false;
    if sway_here {
        if s_sways && (self_sways || water) {
            src = GridSource(s_at, s_texel, s_part, quarter_of(s_grid, s_cell), !self_sways, false);
        } else {
            // No blade in the swayed cell: perhaps the wing of one beside it,
            // else (for a blade swayed away) what is behind.
            want_wing = wings && s_part < 0 && (water || self_sways);
            wing_at = s_grid;
            wing_sways = self_sways;
            if self_sways {
                src.part = -1;
                src.swayed_away = true;
            }
        }
    } else if wings && water {
        want_wing = true;
    }
    if want_wing {
        let wing = wing_source(wing_at);
        if wing.w >= 0 {
            // A swayed-away blade's cell showing a wing still shows what is
            // behind where the wing's texel is empty.
            src = GridSource(wing.xy, textureLoad(cells, wing.xy, 0), PART_LEAF, wing.zw, !wing_sways, wing_sways);
        }
    }
    return src;
}

// Allow neighbouring plant art over a banded particle by looking for its
// source as if the destination were water. The split ground passes still
// use grid_source directly: the powder is their background either way.
fn plant_destination(texel: vec4<f32>, band_r: f32) -> vec4<f32> {
    let powder = band_r * 255.0 > POWDER_BAND_TAG - 0.5;
    return vec4<f32>(select(texel.r, view.plant_parts.w / 255.0, powder), texel.gba);
}

fn tank_light(cell: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(lightmap, light_sampler, (cell + 0.5) * view.light_dir.zw, 0.0).rgb
        * view.daylight.rgb;
}

// The water carries a softer shadow than objects in the same cell. This
// multiplier still preserves OLED black and the overlay's existing alpha.
fn medium_light(light: vec3<f32>) -> vec3<f32> {
    return mix(view.daylight.rgb, light, 0.45);
}

fn is_medium(texel: vec4<f32>) -> bool {
    let mat = round(texel.r * 255.0);
    return mat == view.plant_parts.w || mat == view.plant_parts2.w;
}

// What every grid colour gets last: directional light and daylight, the field overlay and
// the brush outline. The overlays are affine in the lit colour, so they
// commute with blending a plant over the ground (the split grid relies on this).
fn grid_post(rgb_in: vec3<f32>, cell: vec2<f32>, light: vec3<f32>) -> vec3<f32> {
    var rgb = rgb_in * light;
    // Debug overlay: tint by a field's value.
    let mode = view.hud_size.z;
    if mode > 0.5 {
        let f = field_at(cell);
        if mode < 1.5 {
            rgb = mix(rgb, vec3<f32>(0.35, 1.0, 0.3), 0.75 * f.r);
        } else if mode < 2.5 {
            rgb = mix(rgb, vec3<f32>(0.85, 0.5, 1.0), 0.75 * f.g);
        } else if mode < 3.5 {
            rgb = rgb * mix(0.15, 1.0, f.b);
        } else {
            let tint = mix(vec3<f32>(0.05, 0.8, 0.85), vec3<f32>(1.0, 0.94, 0.35), f.a);
            rgb = mix(rgb, tint, 0.55 * f.a);
            let block = floor(cell / 8.0);
            let bv = flow_block(vec2<i32>(block));
            let speed = length(bv);
            if speed > 0.03 {
                let dir = bv / speed;
                let perp = vec2<f32>(-dir.y, dir.x);
                let p = cell - (block * 8.0 + 3.5);
                let along = dot(p, dir);
                let across = abs(dot(p, perp));
                let shaft = along >= -2.5 && along <= 2.2 && across <= 0.55;
                let head = along >= 0.3 && along <= 2.8 && across <= (2.8 - along) * 0.85;
                if shaft || head {
                    let alpha = 0.85 * smoothstep(0.03, 0.25, speed);
                    rgb = mix(rgb, vec3<f32>(0.95, 1.0, 1.0), alpha);
                }
            }
        }
    }
    // Brush outline: disc cells with a 4-neighbour outside the disc.
    if view.cursor.w > 0.5 && in_brush(cell) {
        let edge = !(in_brush(cell + vec2<f32>(1.0, 0.0)) && in_brush(cell - vec2<f32>(1.0, 0.0))
            && in_brush(cell + vec2<f32>(0.0, 1.0)) && in_brush(cell - vec2<f32>(0.0, 1.0)));
        if edge {
            rgb = mix(rgb, vec3<f32>(1.0), 0.6);
        }
    }
    return rgb;
}

// True during the magnifier pass when `pos` lies outside the circular glass
// lens (snapped to the bezel's pixel-art grid so the rim meets the glass
// cleanly with no gaps). Always false in the main pass (`view.lens.z == 0`).
fn outside_lens(pos: vec2<f32>) -> bool {
    if view.lens.z <= 0.0 {
        return false;
    }
    let step = max(view.lens.w, 1.0);
    let p = floor((pos - view.lens.xy) / step) + 0.5;
    let r = view.lens.z / step;
    return dot(p, p) > r * r;
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) {
        discard;
    }
    let h = hud_at(pos.xy);
    if h.a > 0.5 {
        return out(h.rgb);
    }
    let grid_pos = (pos.xy - view.offset) / view.scale;
    let cell = floor(grid_pos);
    if any(cell < vec2<f32>(0.0)) || any(cell >= view.grid) {
        return layer_out(view.backdrop.rgb, air_opacity());
    }
    let light = tank_light(cell);
    let at = vec2<i32>(cell);
    let texel = textureLoad(cells, at, 0);
    let quarter = quarter_of(grid_pos, cell);
    var rgb = vec3<f32>(0.0);
    var alpha = 1.0;
    var ground_at = at;
    var open_behind = false;
    var water_behind = false;
    var need_ground = true;
    var plant_rgb = vec3<f32>(0.0);
    var plant_alpha = 0.0;
    let packed = textureLoad(bands, at, 0);
    let plain = grid_source(grid_pos, at, plant_destination(texel, packed.r), quarter);
    let art = epiphyte_art(grid_pos, plain);
    var src = art.src;
    var band = 0.0;
    if src.part >= 0 {
        band = art_band(art);
        if src.from_sway && powder_in_front_of(round(packed.r * 255.0), band)
            && powder_covers(at, texel, quarter) {
            src.part = -1;
        }
    }
    if src.part >= 0 {
        let pt = plant_texel(art, band);
        let fade = building_fade(band);
        if pt.a >= 0.999 && fade >= 1.0 {
            rgb = pt.rgb;
            need_ground = false;
        } else {
            plant_rgb = pt.rgb;
            plant_alpha = pt.a * fade;
            if fade < 1.0 {
                // Advanced building: a plant in front of the active band
                // fades over what is behind it.
                let behind = building_behind_source(plain, at, quarter);
                if behind.x < 0 {
                    open_behind = true;
                } else {
                    ground_at = behind;
                }
            } else if art.cover.x >= 0 && src.from_sway {
                // An epiphyte blade drawn from another cell shows what the
                // split ground pass shows behind the pixel's own plant
                // source, not that cell's flat colour.
                let behind = behind_source(plain, at, quarter);
                if behind.x < 0 {
                    water_behind = true;
                } else {
                    ground_at = behind;
                }
                if plain.part == PART_RHIZOME {
                    // The rhizome under the blade, which the split grid's
                    // stem pass draws before the epiphyte pass.
                    let rband = band_at(plain.at);
                    let plant = plant_of(plain.texel);
                    let cover = rhizome_art_cover(plain.at, plain.texel, plain.quarter, plant);
                    var under = plant_colour(plant, PART_RHIZOME, cover, rband);
                    // The rhizome's own cell is also the fallback when
                    // behind_source finds no neighbouring ground.
                    if under.a < 0.999 && !overlay_enabled() && !plain.from_sway && !plain.swayed_away
                        && all(behind == at) && packed.a == 0.0 {
                        under = vec4<f32>(mix(plant_shadow_of(plain.texel, PART_RHIZOME, rband), under.rgb, under.a), 1.0);
                    }
                    let total = pt.a + under.a * (1.0 - pt.a);
                    plant_rgb = (pt.rgb * pt.a + under.rgb * under.a * (1.0 - pt.a)) / max(total, 1e-5);
                    plant_alpha = total;
                }
            } else if !src.from_sway {
                let nbr = behind_cell(at, quarter);
                if nbr.x >= 0 {
                    ground_at = nbr;
                } else if overlay_enabled() || src.swayed_away || stem_leaf_cell(src.texel, src.part) {
                    water_behind = true;
                } else {
                    let shadow = plant_shadow_of(src.texel, src.part, band);
                    rgb = mix(shadow, pt.rgb, pt.a);
                    need_ground = false;
                }
            }
        }
    } else if src.swayed_away {
        // The swaying leaf moved away from `at`, revealing what is behind.
        let nbr = behind_cell(at, quarter);
        if nbr.x >= 0 {
            ground_at = nbr;
        } else {
            water_behind = true;
        }
    }
    if need_ground {
        var bg = GROUND_HOLE;
        var ground_texel = texel;
        var depth = 0.0;
        var buried = false;
        var medium = true;
        if !water_behind {
            // All plant paths choose the source first, then fetch it here.
            var ground_packed = packed;
            if open_behind {
                ground_texel = open_texel(at);
            } else if any(ground_at != at) {
                ground_texel = textureLoad(cells, ground_at, 0);
                ground_packed = textureLoad(bands, ground_at, 0);
            }
            buried = ground_packed.a > 0.0;
            depth = visual_ground_depth(ground_packed);
            ground_texel = visual_ground_texel(ground_texel, ground_packed);
            medium = is_medium(ground_texel);
            let style = style_of(ground_texel);
            if view.scale >= 2.0 && has_ground_detail(style) {
                bg = ground_detail(at, depth, ground_texel, quarter, style);
            } else {
                bg = ground(at, depth, ground_texel, quarter);
            }
        }
        if bg.a < 0.0 {
            bg = vec4<f32>(water_bg(at, quarter, fine_scale()), water_opacity());
            medium = true;
        }
        let open_light = medium_light(light);
        bg = vec4<f32>(bg.rgb * select(light, open_light, medium), bg.a);
        var fade = 1.0;
        if !water_behind {
            // Advanced building: terrain in front of the active band
            // (also one behind a plant) fades towards the water.
            fade = terrain_fade(at, depth, ground_texel, quarter);
            if fade < 1.0 {
                let open = open_bg(at, quarter, true);
                bg = vec4<f32>(mix(open.rgb * open_light, bg.rgb, fade), mix(open.a, bg.a, fade));
            }
        }
        var under = 1.0;
        let film = ground_film(at, ground_at, ground_texel, quarter, water_behind, buried, fade, &under);
        bg = vec4<f32>(mix(bg.rgb, film.rgb * light, film.a), bg.a);
        // Caustics fall on this pixel's own ground cell, as the split grid's
        // pass puts them: over whatever the ground shows here, under the
        // plant art and the front film.
        if view.caustics.x > 0.0 {
            let caustic = caustic_light(at, grid_pos, texel, packed);
            let caustic_fade = terrain_fade(at, visual_ground_depth(packed), texel, quarter);
            bg = vec4<f32>(mix(bg.rgb, caustic.rgb, caustic.a * caustic_fade), bg.a);
        }
        if overlay_enabled() && plant_alpha > 0.0 {
            // Match the split passes: blend in the attachment's colour space.
            let under = layer_out(grid_post(bg.rgb, cell, vec3<f32>(1.0)), bg.a);
            let plant = out(grid_post(plant_rgb, cell, light)).rgb;
            return vec4<f32>(mix(under.rgb, plant, plant_alpha), mix(bg.a, 1.0, plant_alpha));
        }
        rgb = mix(bg.rgb, plant_rgb * light, plant_alpha);
        alpha = bg.a;
    } else {
        rgb = rgb * light;
    }
    return layer_out(grid_post(front_over(rgb, grid_pos), cell, vec3<f32>(1.0)), alpha);
}

// The split grid (`GpuOptions::split_grid`, for GPUs that can't compile
// fs_main in one piece, such as Chrome 68's SwiftShader with its 4096
// temporary registers): fs_ground draws everything but the plant art, then
// fs_stems and fs_leaves blend the plant cells over it. Together they draw what fs_main
// draws. In opaque mode, blending in the attachment instead of before
// grid_post and colour conversion can differ for translucent plant texels.

// The split ground passes use the same source cell behind swaying plants.
fn split_ground_source(grid_pos: vec2<f32>, at: vec2<i32>, texel: vec4<f32>, quarter: vec2<i32>) -> vec2<i32> {
    return behind_source(grid_source(grid_pos, at, texel, quarter), at, quarter);
}

// The cell whose ground shows behind the plant source `src` of cell `at`
// (itself where the plant's own texel stays; (-1, -1) for water).
fn behind_source(src: GridSource, at: vec2<i32>, quarter: vec2<i32>) -> vec2<i32> {
    if (src.part >= 0 && !src.from_sway) || src.swayed_away {
        let nbr = behind_cell(at, quarter);
        if nbr.x >= 0 || src.swayed_away || overlay_enabled() || stem_leaf_cell(src.texel, src.part) {
            return nbr;
        }
    }
    return at;
}

// The same under advanced building: a plant in front of the active band is
// see-through or gone, so what is behind it shows, whatever the plant fills.
fn building_behind_source(src: GridSource, at: vec2<i32>, quarter: vec2<i32>) -> vec2<i32> {
    if src.part >= 0 && !src.from_sway && building_front(band_at(src.at)) {
        return behind_cell(at, quarter);
    }
    return behind_source(src, at, quarter);
}

// Pass 1: the palette, the letterbox, and the ground or water each pixel
// shows behind any plant art (or anything, where a plant pass draws opaque).
@fragment
fn fs_ground(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) {
        discard;
    }
    let h = hud_at(pos.xy);
    if h.a > 0.5 {
        return out(h.rgb);
    }
    let grid_pos = (pos.xy - view.offset) / view.scale;
    let cell = floor(grid_pos);
    if any(cell < vec2<f32>(0.0)) || any(cell >= view.grid) {
        return layer_out(view.backdrop.rgb, air_opacity());
    }
    let at = vec2<i32>(cell);
    let texel = textureLoad(cells, at, 0);
    let quarter = quarter_of(grid_pos, cell);
    let source = split_ground_source(grid_pos, at, texel, quarter);
    var bg = GROUND_HOLE;
    var medium = true;
    if source.x >= 0 {
        let packed = textureLoad(bands, source, 0);
        let ground_texel = visual_ground_texel(textureLoad(cells, source, 0), packed);
        medium = is_medium(ground_texel);
        bg = ground(at, visual_ground_depth(packed), ground_texel, quarter);
    }
    if bg.a < 0.0 {
        bg = vec4<f32>(water_bg(at, quarter, fine_scale()), water_opacity());
        medium = true;
    }
    let light = tank_light(cell);
    return layer_out(grid_post(bg.rgb, cell, select(light, medium_light(light), medium)), bg.a);
}

// Draw procedural hardscape and gravel before algae and plant art. The
// split grid keeps these looks out of its main ground shader for SwiftShader.
@fragment
fn fs_ground_detail(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) || hud_at(pos.xy).a > 0.5 {
        discard;
    }
    let grid_pos = (pos.xy - view.offset) / view.scale;
    let cell = floor(grid_pos);
    let at = vec2<i32>(cell);
    if !inside(at) {
        discard;
    }
    let texel = textureLoad(cells, at, 0);
    let quarter = quarter_of(grid_pos, cell);
    let source = split_ground_source(grid_pos, at, texel, quarter);
    if source.x < 0 {
        discard;
    }
    let packed = textureLoad(bands, source, 0);
    let ground_texel = visual_ground_texel(textureLoad(cells, source, 0), packed);
    let style = style_of(ground_texel);
    if !has_ground_detail(style) {
        discard;
    }
    var bg = ground_detail(at, visual_ground_depth(packed), ground_texel, quarter, style);
    let hole = bg.a < 0.0;
    if hole {
        bg = vec4<f32>(water_bg(at, quarter, fine_scale()), water_opacity());
    }
    let light = tank_light(cell);
    return layer_out(grid_post(bg.rgb, cell, select(light, medium_light(light), hole)), bg.a);
}

// Advanced building on the split grid, drawn only while a band is active and
// after fs_ground and fs_ground_detail: over the ground they drew, the open
// water behind terrain in front of the active band (`terrain_fade`, also
// one behind a plant), by what the body does not keep, and the water outright
// where a see-through plant fills every cell it could show behind. fs_ground
// has no registers to spare for any of it. Premultiplied, so its alpha is
// the share of the ground replaced.
@fragment
fn fs_building_ground(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) || hud_at(pos.xy).a > 0.5 {
        discard;
    }
    let grid_pos = (pos.xy - view.offset) / view.scale;
    let cell = floor(grid_pos);
    if any(cell < vec2<f32>(0.0)) || any(cell >= view.grid) {
        discard;
    }
    let at = vec2<i32>(cell);
    let quarter = quarter_of(grid_pos, cell);
    let source = building_behind_source(grid_source(grid_pos, at, textureLoad(cells, at, 0), quarter), at, quarter);
    var share = 1.0;
    if source.x >= 0 {
        let packed = textureLoad(bands, source, 0);
        let ground_texel = visual_ground_texel(textureLoad(cells, source, 0), packed);
        share = 1.0 - terrain_fade(at, visual_ground_depth(packed), ground_texel, quarter);
        if share <= 0.0 {
            discard;
        }
    }
    let open = open_bg(at, quarter, source.x >= 0);
    return layer_out(grid_post(open.rgb, cell, medium_light(tank_light(cell))), open.a) * share;
}

// Pass 2, drawn only while a coat shows: the algae over what fs_ground drew
// (ground_film). It would take fs_ground past Chrome 68's register limit.
// The blend keeps the water's alpha.
@fragment
fn fs_ground_film(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if (view.algae.x <= 0.0 && view.algae.y <= 0.0) || outside_lens(pos.xy) || hud_at(pos.xy).a > 0.5 {
        discard;
    }
    let grid_pos = (pos.xy - view.offset) / view.scale;
    let cell = floor(grid_pos);
    if any(cell < vec2<f32>(0.0)) || any(cell >= view.grid) {
        discard;
    }
    let at = vec2<i32>(cell);
    let texel = textureLoad(cells, at, 0);
    let quarter = quarter_of(grid_pos, cell);
    var ground_texel = texel;
    var ground_at = at;
    var water_behind = false;
    let src = grid_source(grid_pos, at, texel, quarter);
    if (src.part >= 0 && !src.from_sway) || src.swayed_away {
        let nbr = behind_cell(at, quarter);
        if nbr.x >= 0 {
            ground_texel = textureLoad(cells, nbr, 0);
            ground_at = nbr;
        } else if src.swayed_away || overlay_enabled() || stem_leaf_cell(src.texel, src.part)
            || building_front(band_at(src.at)) {
            water_behind = true;
        } else {
            discard;
        }
    }
    let packed = textureLoad(bands, ground_at, 0);
    let buried = !water_behind && packed.a > 0.0;
    let depth = visual_ground_depth(packed);
    ground_texel = visual_ground_texel(ground_texel, packed);
    var under = 1.0;
    let fade = select(terrain_fade(at, depth, ground_texel, quarter), 1.0, water_behind);
    let film = ground_film(at, ground_at, ground_texel, quarter, water_behind, buried, fade, &under);
    if film.a <= 0.0 {
        discard;
    }
    return vec4<f32>(out(grid_post(film.rgb, cell, tank_light(cell))).rgb * under, film.a);
}

// Passes 2 and 3: plant art in the others (fs_stems) and leafy parts
// (fs_leaves), each with its coverage as alpha, blended over fs_ground's
// colour. A fragment shows one part, so at most one of them draws it; the
// rest are discarded.
@fragment
fn fs_leaves(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) {
        discard;
    }
    let src = plant_source(pos.xy);
    if src.part < 0 || !is_leafy(src.part) || carpet_leaf(src)
        || epiphyte_grid_pixel((pos.xy - view.offset) / view.scale, src) {
        discard;
    }
    let band = band_at(src.at);
    return plant_pass_colour(pos.xy, src, plain_leaf_texel(src, band), band);
}

// Pass 4 (also only with carpets): their blades and pads, which fs_leaves
// leaves out. A carpet leaf is drawn in its own cell, so this is the
// one-pass grid's art for those pixels.
@fragment
fn fs_carpets(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) {
        discard;
    }
    let src = plant_source(pos.xy);
    if !carpet_leaf(src) {
        discard;
    }
    let band = band_at(src.at);
    let plant = plant_of(src.texel);
    return plant_pass_colour(
        pos.xy, src, plant_colour(plant, PART_LEAF, carpet_cover(src.at, src.texel, src.quarter, plant), band), band,
    );
}

// Pass 4, only with epiphytes: their blades over everything the plant
// passes drew, with the layers in front and behind the main row. Split from
// fs_leaves so Chrome 68's SwiftShader doesn't compile their shapes with the
// other leaf shapes.
@fragment
fn fs_epiphytes(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) {
        discard;
    }
    let grid_pos = (pos.xy - view.offset) / view.scale;
    let src = plant_source(pos.xy);
    if src.at.x < 0 || !epiphyte_grid_pixel(grid_pos, src) {
        discard;
    }
    let art = epiphyte_art(grid_pos, src);
    if art.cover.x < 0 {
        discard;
    }
    let band = art_band(art);
    return plant_pass_colour(
        pos.xy, art.src, plant_colour(plant_of(art.src.texel), PART_LEAF, art.cover, band), band,
    );
}

@fragment
fn fs_stems(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) {
        discard;
    }
    let src = plant_source(pos.xy);
    if src.part < 0 || is_leafy(src.part) {
        discard;
    }
    let band = band_at(src.at);
    return plant_pass_colour(pos.xy, src, stem_texel(src.at, src.texel, src.part, src.quarter, band), band);
}

// The plant art the grid shows at pixel `pos`, as fs_main finds it; part -1
// where there is none (or the palette or letterbox is there).
fn plant_source(pos: vec2<f32>) -> GridSource {
    if hud_at(pos).a > 0.5 {
        return no_plant_source();
    }
    return grid_plant_source((pos - view.offset) / view.scale);
}

fn no_plant_source() -> GridSource {
    return GridSource(vec2<i32>(-1), vec4<f32>(0.0), -1, vec2<i32>(0), false, false);
}

fn grid_plant_source(grid_pos: vec2<f32>) -> GridSource {
    let cell = floor(grid_pos);
    if any(cell < vec2<f32>(0.0)) || any(cell >= view.grid) {
        return no_plant_source();
    }
    let at = vec2<i32>(cell);
    let destination = plant_destination(textureLoad(cells, at, 0), textureLoad(bands, at, 0).r);
    return grid_source(grid_pos, at, destination, quarter_of(grid_pos, cell));
}

fn leaf_art(pos: vec2<f32>) -> PlantArt {
    let src = plant_source(pos);
    if src.at.x < 0 {
        return PlantArt(src, vec2<i32>(-1, 0));
    }
    return epiphyte_art((pos - view.offset) / view.scale, src);
}

// Plant texel `pt` from `src` as the plant passes blend it: opaque where
// fs_main draws it opaque (including the shadow fallback in opaque mode), else
// with its alpha over the ground. Transparent fragments are discarded.
fn plant_pass_colour(pos: vec2<f32>, src: GridSource, pt: vec4<f32>, band: f32) -> vec4<f32> {
    let grid_pos = (pos - view.offset) / view.scale;
    let cell = floor(grid_pos);
    let at = vec2<i32>(cell);
    if src.from_sway && powder_in_front_of(band_at(at), band)
        && powder_covers(at, textureLoad(cells, at, 0), quarter_of(grid_pos, cell)) {
        discard;
    }
    var rgb = pt.rgb;
    var alpha = pt.a;
    let fade = building_fade(band);
    if fade < 1.0 {
        // Advanced building: fade over the ground drawn behind the plant.
        alpha = pt.a * fade;
    } else if pt.a >= 0.999 {
        alpha = 1.0;
    } else if !overlay_enabled() && !src.from_sway && !src.swayed_away && behind_cell(vec2<i32>(cell), quarter_of(grid_pos, cell)).x < 0
        && !stem_leaf_cell(src.texel, src.part) {
        rgb = mix(plant_shadow_of(src.texel, src.part, band), pt.rgb, pt.a);
        alpha = 1.0;
    }
    if alpha <= 0.0 {
        discard;
    }
    return vec4<f32>(out(grid_post(rgb, cell, tank_light(cell))).rgb, alpha);
}

// Palette alpha holds the ground style in the low seven bits and rigidity in bit 7.
fn material_flags(t: vec4<f32>) -> i32 {
    return material_flags_at(i32(round(t.r * 255.0)));
}

fn material_flags_at(mat: i32) -> i32 {
    return i32(round(textureLoad(palette, vec2<i32>(mat, 0), 0).a * 255.0));
}

fn style_of(t: vec4<f32>) -> i32 {
    return material_flags(t) & 127;
}

// Resolves STYLE_DEVICE to STYLE_AIR above the water line and STYLE_WATER at
// or below it (D27, DV5).
fn effective_style(at: vec2<i32>, s: i32) -> i32 {
    if s == STYLE_DEVICE {
        return select(STYLE_WATER, STYLE_AIR, f32(at.y) < view.surface_row);
    }
    return s;
}

// Ground style of the cell at `at`, or STYLE_DEFAULT outside the grid.
fn style_at(at: vec2<i32>) -> i32 {
    if !inside(at) {
        return STYLE_DEFAULT;
    }
    return effective_style(at, style_of(textureLoad(cells, at, 0)));
}

// Whether `at` holds the same material id as `mat`.
fn same_mat(at: vec2<i32>, mat: i32) -> bool {
    return inside(at) && i32(round(textureLoad(cells, at, 0).r * 255.0)) == mat;
}

// Whether `at` is an open fluid (water, air, liquid fertiliser, bubble or
// device backdrop), so light reaches an adjacent substrate or hardscape face.
// Skips the palette read when the neighbour holds the caller's own non-fluid
// material `self_mat`.
fn is_open_fluid(at: vec2<i32>, self_mat: i32) -> bool {
    if !inside(at) {
        return false;
    }
    let mat = i32(round(textureLoad(cells, at, 0).r * 255.0));
    if mat == self_mat {
        return false;
    }
    let style = u32(round(textureLoad(palette, vec2<i32>(mat, 0), 0).a * 255.0)) & 127u;
    return ((OPEN_STYLES >> style) & 1u) != 0u;
}

const OPEN_STYLES = (1u << u32(STYLE_WATER)) | (1u << u32(STYLE_AIR))
    | (1u << u32(STYLE_FERTILISER)) | (1u << u32(STYLE_BUBBLE)) | (1u << u32(STYLE_DEVICE));

// Per-texel hash mixed with a cell's variant byte so moving powders carry
// their grain pattern while settled cells stay static.
fn hash_grain(p: vec2<i32>, v: u32) -> u32 {
    let ox = i32((v & 15u) * 7u);
    let oy = i32(((v >> 4u) & 15u) * 11u);
    return hash(p + vec2<i32>(ox, oy)) ^ (v * 0x9e3779b1u);
}

// Two sizes of static grain give the film uneven coverage and olive-green specks.
fn film_mottle(p: vec2<i32>) -> vec2<f32> {
    let grain = hash(p);
    let cluster = hash(p / 3);
    return vec2<f32>(
        0.43 + f32(grain & 15u) * 0.020 + f32(cluster & 7u) * 0.039,
        f32((grain >> 4u) & 7u) / 7.0,
    );
}

// Algae varieties (D28, #369) are drawn from the baked look atlas (algae.rs):
// two pattern tiles (at two and four texels per cell) followed by two colour
// columns indexed by variety id (dark shade + style, light shade + strength).
const ALGAE_FILM: u32 = 0u;
const ALGAE_SLIME: u32 = 1u;
const ALGAE_SPOTS: u32 = 2u;
const ALGAE_DUST: u32 = 3u;

// Texels per cell side: two, or four at fine scales.
fn texel_density() -> i32 {
    return select(2, 4, fine_scale());
}

// The spot and slime patterns repeat every LOOK_TILE texels (algae.rs
// `TILE`), which their lattices divide at both texel densities.
const LOOK_TILE: i32 = 240;

fn look_wrap(p: vec2<i32>, n: vec2<i32>) -> vec2<i32> {
    return ((p % n) + n) % n;
}

fn look_dark(id: u32) -> vec4<f32> {
    let dark = textureLoad(look_atlas, vec2<i32>(2 * LOOK_TILE, i32(id & 15u)), 0);
    return vec4<f32>(dark.rgb, dark.a * 255.0);
}

fn look_light(id: u32) -> vec4<f32> {
    return textureLoad(look_atlas, vec2<i32>(2 * LOOK_TILE + 1, i32(id & 15u)), 0);
}

fn look_texel(p: vec2<i32>) -> vec4<f32> {
    let fine = select(0, LOOK_TILE, texel_density() == 4);
    return textureLoad(look_atlas, look_wrap(p, vec2<i32>(LOOK_TILE)) + vec2<i32>(fine, 0), 0);
}

// The chance (r) and the rim shade (low 7 bits of g) and highlight (top bit).
fn spot_texel(p: vec2<i32>) -> vec3<f32> {
    let t = look_texel(p);
    let shade = u32(round(t.g * 255.0));
    return vec3<f32>(t.r, f32(shade & 127u) / 127.0, f32(shade >> 7u));
}

// The threshold (b) and the darkening, offset and scaled into 0..1 (a).
fn slime_texel(p: vec2<i32>) -> vec2<f32> {
    let t = look_texel(p);
    return vec2<f32>(t.b, (t.a - 0.5) * 1.22);
}

// `look_dark(id).w` is the style id, `look_light(id).w` the strength.
fn look_style(id: u32) -> u32 {
    return u32(look_dark(id).w + 0.5);
}

fn unit_hash(p: vec2<i32>) -> f32 {
    return f32(hash(p) & 1023u) / 1023.0;
}

// A coat cell's density (x, 0..1) and variety id (y).
fn coat_at(at: vec2<i32>) -> vec2<f32> {
    if !inside(at) {
        return vec2<f32>(0.0);
    }
    let packed = u32(round(textureLoad(coat, at, 0).r * 255.0));
    return vec2<f32>(f32(packed & 15u) / 15.0, f32(packed >> 4u));
}

// `film` with `source`'s density scaled by `k` if that is more, and its variety.
fn spread_coat(film: vec2<f32>, source: vec2<f32>, k: f32) -> vec2<f32> {
    return select(film, vec2<f32>(source.x * k, source.y), source.x * k > film.x);
}

// Crisp round spots, at most one in each square of a loose lattice (a little
// over two cells across), with a chance that rises with the density, a random
// size and a random centre that keeps it inside its square (`spot_texel`).
// The rim is the dark shade, the middle the light one, with a bright pixel at
// the top left. Alpha 1 inside a spot, else 0.
fn algae_spots(p: vec2<i32>, density: f32, dark: vec3<f32>, light: vec3<f32>) -> vec4<f32> {
    let spot = spot_texel(p);
    if spot.x >= density * 0.8 {
        return vec4<f32>(0.0);
    }
    var rgb = mix(light, dark, spot.y);
    if spot.z > 0.5 {
        rgb = min(rgb * 1.25 + vec3<f32>(0.04), vec3<f32>(1.0));
    }
    return vec4<f32>(rgb, 1.0);
}

// A fine speckle of single texels over a faint haze. Alpha is the speckle's
// at most `peak` over the haze's at most `haze`.
fn algae_dust(p: vec2<i32>, density: f32, dark: vec3<f32>, light: vec3<f32>, peak: f32, haze: f32) -> vec4<f32> {
    let h = hash(p + vec2<i32>(3, 19));
    let tone = f32((h >> 10u) & 7u) / 7.0;
    let rgb = mix(dark, light, tone);
    let speck = f32(h & 255u) / 255.0 < density * 0.8;
    let veil = haze * density * (0.7 + 0.6 * unit_hash(p / 3 + vec2<i32>(5, 2)));
    return vec4<f32>(rgb, select(veil, max(veil, peak * (0.55 + 0.45 * tone)), speck));
}

// A smooth slimy sheen in broad patches and tall streaks (`slime_texel`),
// nearly continuous once the coat is moderate and darker where it is thick.
fn algae_slime(p: vec2<i32>, density: f32, dark: vec3<f32>, light: vec3<f32>) -> vec4<f32> {
    let slime = slime_texel(p);
    let cover = smoothstep(slime.x * 0.75 - 0.1, slime.x * 0.75 + 0.14, density * 1.3);
    let thick = clamp(density * 0.55 + slime.y, 0.0, 1.0);
    return vec4<f32>(mix(light, dark, thick), cover);
}

// Patchy coverage on a host: patches of clean stone, wood or grain stay open
// where the coat is thin, and join up as its density rises.
fn host_coat(at: vec2<i32>, source: vec2<i32>, p: vec2<i32>, rigid: bool, loose: bool) -> vec4<f32> {
    if view.algae.x <= 0.0 {
        return vec4<f32>(0.0);
    }
    var film = coat_at(at);
    if loose {
        if style_at(at + vec2<i32>(0, -1)) == style_at(at) {
            // Thin film creeps a little into the grains beneath the surface.
            film = spread_coat(film, coat_at(at + vec2<i32>(0, -1)), 0.45);
        }
    } else if film.x < 1.0 {
        // The film spreads thinly over the face of a body from its coated edge.
        for (var i = 0; i < 4; i += 1) {
            let d = select(vec2<i32>(0, select(-1, 1, i == 3)), vec2<i32>(select(-1, 1, i == 1), 0), i < 2);
            film = spread_coat(film, coat_at(at + d), 0.6);
            film = spread_coat(film, coat_at(at + d * 2), 0.3);
        }
    }
    let density = film.x;
    if density <= 0.0 {
        return vec4<f32>(0.0);
    }
    let id = u32(film.y);
    let dark = look_dark(id);
    let light = look_light(id);
    let depth = select(max(0.0, band_at(source) - SUBSTRATE_BAND_TAG), band_at(at) - RIGID_BAND_TAG, rigid);
    let style = look_style(id);
    if style == ALGAE_SPOTS {
        // Spots keep to the rigid face itself, a little thinner on loose grains.
        let spot = algae_spots(p, density, dark.rgb, light.rgb);
        return vec4<f32>(depth_cue(spot.rgb, depth), spot.a * light.w * select(1.0, 0.8, loose));
    }
    if style == ALGAE_DUST {
        let dust = algae_dust(p, density, dark.rgb, light.rgb, light.w * 0.8, light.w * 0.22);
        return vec4<f32>(depth_cue(dust.rgb, depth), dust.a);
    }
    if style == ALGAE_SLIME {
        let slime = algae_slime(p, density, dark.rgb, light.rgb);
        let strength = light.w * select(0.55 + 0.45 * density, 0.35 + 0.65 * density, loose);
        return vec4<f32>(depth_cue(slime.rgb, depth), slime.a * strength);
    }
    let grain = hash(p);
    let blob = f32(hash(p / 5 + vec2<i32>(17, 3)) & 255u) / 255.0;
    let clump = f32(hash(p / 2 + vec2<i32>(5, 41)) & 255u) / 255.0;
    let noise = blob * 0.55 + clump * 0.3 + f32(grain & 255u) / 255.0 * 0.15;
    let reach = select(density * 1.15, density * 1.5, loose);
    let cover = smoothstep(noise - 0.08, noise + 0.08, reach);
    let speck = f32((grain >> 8u) & 7u) / 7.0;
    let strength = light.w / 0.7 * select(0.2 + 0.2 * density, 0.35 + 0.35 * density, loose);
    return vec4<f32>(depth_cue(mix(dark.rgb, light.rgb, speck), depth), cover * strength);
}

// A few strands reach into the outermost art texel of the adjacent water.
// Pass a sprite's depth to put only the fringe of a nearer rigid face over it.
// Returns the density (x), the depth band (y) and the variety id (z).
fn fringe_density(at: vec2<i32>, depth: f32) -> vec3<f32> {
    let film = coat_at(at);
    // Spots and dust are crisp: they have no strands.
    if film.x <= 0.0 || look_style(u32(film.y)) >= ALGAE_SPOTS {
        return vec3<f32>(0.0);
    }
    let t = textureLoad(cells, at, 0);
    let rigid = (material_flags(t) & 128) != 0;
    let band = select(0.0, band_at(at) - RIGID_BAND_TAG, rigid);
    if depth >= 0.0 && (!rigid || depth < band - 0.5) {
        return vec3<f32>(0.0);
    }
    return vec3<f32>(film.x, band, film.y);
}

fn coat_fringe(at: vec2<i32>, quarter: vec2<i32>, fine: bool, depth: f32) -> vec4<f32> {
    if view.algae.x <= 0.0 || view.scale < 2.0 {
        return vec4<f32>(0.0);
    }
    let q = select(quarter / 2, quarter, fine);
    let far = select(1, 3, fine);
    let p = at * (far + 1) + q;
    let grain = hash(p);
    if (grain & 3u) != 0u {
        return vec4<f32>(0.0);
    }
    var film = vec3<f32>(0.0);
    if q.x == 0 || q.x == far {
        film = fringe_density(at + vec2<i32>(select(-1, 1, q.x == far), 0), depth);
    }
    if q.y == 0 || q.y == far {
        let vertical = fringe_density(at + vec2<i32>(0, select(-1, 1, q.y == far)), depth);
        if vertical.x > film.x {
            film = vertical;
        }
    }
    let id = u32(film.z);
    let colour = mix(look_dark(id).rgb, look_light(id).rgb, f32((grain >> 2u) & 7u) / 7.0);
    return vec4<f32>(depth_cue(colour, film.y), film.x * 0.23);
}

// `top` blended over `bottom` as one layer (straight alpha).
fn film_over(top: vec4<f32>, bottom: vec4<f32>) -> vec4<f32> {
    let a = top.a + bottom.a * (1.0 - top.a);
    if a <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>((top.rgb * top.a + bottom.rgb * bottom.a * (1.0 - top.a)) / a, a);
}

// The algae over what ground() draws for texel `t` at `(at, quarter)`: the
// rear glass film wherever water shows (but not behind bubbles), the coat
// where a host's surface shows (as ground() trims sand, gravel, aquasoil,
// detritus, stone and wood) and its strands over water. fs_main blends it
// over ground(); the split grid draws it in fs_ground_film, since fs_ground
// has no registers to spare. `under` gets the opacity of what it lies over.
// `fade` is the opacity advanced building leaves a terrain cell (`terrain_fade`):
// its coat fades with it.
fn ground_film(
    at: vec2<i32>,
    source: vec2<i32>,
    t: vec4<f32>,
    quarter: vec2<i32>,
    water_behind: bool,
    buried: bool,
    fade: f32,
    under: ptr<function, f32>,
) -> vec4<f32> {
    *under = 1.0;
    if view.algae.x <= 0.0 && view.algae.y <= 0.0 {
        return vec4<f32>(0.0);
    }
    var mat = i32(round(t.r * 255.0));
    let v = u32(round(t.g * 255.0));
    let flags = material_flags(t);
    let raw_style = flags & 127;
    if raw_style == STYLE_DEVICE {
        mat = max(i32(round(select(view.plant_parts.w, view.plant_parts2.w, f32(at.y) < view.surface_row))), 0);
    }
    let rigid = (flags & 128) != 0;
    let host = rigid || is_substrate(raw_style);
    let coarse_1x = !water_behind && view.scale < 2.0;
    let fine = fine_scale();
    let sub = quarter / 2;
    let p = select(select(at * 2 + sub, at * 4 + quarter, fine), at, coarse_1x);
    let rear_pos = select(vec2<f32>(at) + (vec2<f32>(quarter) + 0.5) * 0.25, vec2<f32>(at) + 0.5, coarse_1x);
    var style = 0;
    var want_rear = false;
    var want_fringe = false;
    if water_behind {
        *under = water_opacity();
        want_rear = true;
    } else {
        style = i32(round(textureLoad(palette, vec2<i32>(mat, i32(select(v & 1u, v, coarse_1x))), 0).a * 255.0)) & 127;
        if style == STYLE_WATER || style == STYLE_FERTILISER {
            *under = ground_opacity(style);
            want_rear = true;
            want_fringe = !coarse_1x && style == STYLE_WATER;
        } else if !coarse_1x {
            var shows = true;
            if is_substrate(style) {
                shows = substrate_drawn(at, mat, quarter);
            } else if is_stone(style) || style == STYLE_DRIFTWOOD {
                let own = outline_of(t);
                shows = own == 0xffffu || rigid_drawn(at, mat, own, quarter, fine);
            } else if style == STYLE_ORNAMENT && fine {
                shows = ornament_face(at, t, quarter).a != 0.0;
            } else if style == STYLE_DETRITUS {
                shows = detritus_drawn(at, mat, quarter);
            } else {
                return vec4<f32>(0.0);
            }
            if !shows {
                *under = water_opacity();
                want_rear = true;
            }
        }
    }
    if want_rear {
        let rear = rear_film_at(at, p, rear_pos);
        if want_fringe {
            return film_over(coat_fringe(at, quarter, fine, -1.0), rear);
        }
        return rear;
    }
    if !host || buried || (!coarse_1x && style == STYLE_DETRITUS) {
        return vec4<f32>(0.0);
    }
    let coat = host_coat(at, source, p, rigid, !rigid);
    return vec4<f32>(coat.rgb, coat.a * fade);
}

// The glass film of one field block (8x8 cells): the front, back, left and
// right planes' packed variety (high nibble) and density (low nibble).
fn glass_bytes(block: vec2<i32>) -> vec4<u32> {
    let size = vec2<i32>(ceil(view.grid / 8.0));
    let c = clamp(block, vec2<i32>(0), size - vec2<i32>(1));
    return vec4<u32>(round(textureLoad(glass, c, 0) * 255.0));
}

struct GlassFilm {
    // Densities (0..1) of the front, back, left and right planes at the point.
    density: vec4<f32>,
    // Their variety ids: the block the point lies in decides.
    kind: vec4<u32>,
};

// Block densities blend bilinearly between block centres, but only between
// blocks of the same variety, so neighbouring varieties meet at a clean edge.
fn glass_film(grid_pos: vec2<f32>) -> GlassFilm {
    let f = grid_pos / 8.0 - 0.5;
    let base = vec2<i32>(floor(f));
    let t = f - floor(f);
    let kind = glass_bytes(vec2<i32>(floor(grid_pos / 8.0))) >> vec4<u32>(4u);
    var density = vec4<f32>(0.0);
    for (var i = 0; i < 4; i += 1) {
        let d = vec2<i32>(i & 1, i >> 1);
        let w = select(1.0 - t.x, t.x, d.x == 1) * select(1.0 - t.y, t.y, d.y == 1);
        let b = glass_bytes(base + d);
        let own = vec4<f32>(b & vec4<u32>(15u)) / 15.0;
        density += w * select(vec4<f32>(0.0), own, (b >> vec4<u32>(4u)) == kind);
    }
    return GlassFilm(density, kind);
}

// A glass film of variety `id` and `density` at texel `p`. Alpha is capped at
// `cap` so the pane over the tank stays readable.
fn glass_look(id: u32, density: f32, p: vec2<i32>, grid_pos: vec2<f32>, cap: f32) -> vec4<f32> {
    let dark = look_dark(id);
    let light = look_light(id);
    let style = look_style(id);
    if style == ALGAE_SPOTS {
        let spot = algae_spots(p, density, dark.rgb, light.rgb);
        return vec4<f32>(spot.rgb, spot.a * min(light.w * 0.6, cap));
    }
    if style == ALGAE_DUST {
        let dust = algae_dust(p, density, dark.rgb, light.rgb, min(light.w * 0.6, cap), cap * 0.25);
        return dust;
    }
    if style == ALGAE_SLIME {
        let slime = algae_slime(p, density, dark.rgb, light.rgb);
        return vec4<f32>(slime.rgb, slime.a * min(density * 0.8, 1.0) * cap);
    }
    let m = film_mottle(p);
    return vec4<f32>(mix(dark.rgb, light.rgb, m.y), min(density * 0.75 * m.x, cap));
}

fn front_film_at(grid_pos: vec2<f32>) -> vec4<f32> {
    let at = vec2<i32>(floor(grid_pos));
    if f32(at.y) < view.surface_row || !inside(at) {
        return vec4<f32>(0.0);
    }
    let g = glass_film(grid_pos);
    let density = g.density.r;
    if density <= 0.0 || round(textureLoad(cells, at, 0).r * 255.0) == view.plant_parts2.w {
        return vec4<f32>(0.0);
    }
    let p = vec2<i32>(floor(grid_pos * f32(texel_density())));
    return glass_look(g.kind.r, density, p, grid_pos, 0.25);
}

// The front film's colour transform commutes with compositing opaque scenes.
// Apply it before encoding into sRGB attachments, whose hardware blending
// would otherwise be linear. The separate pass handles encoded attachments
// and the desktop overlay's transparent water.
override FRONT_IN_LAYERS: bool = false;

fn front_over(rgb: vec3<f32>, grid_pos: vec2<f32>) -> vec3<f32> {
    if !FRONT_IN_LAYERS || view.algae.z <= 0.0 {
        return rgb;
    }
    let film = front_film_at(grid_pos);
    // The film is on the pane, in front of the tank's shadows.
    return mix(rgb, film.rgb * view.daylight.rgb, film.a);
}

fn rear_film_at(at: vec2<i32>, p: vec2<i32>, grid_pos: vec2<f32>) -> vec4<f32> {
    if view.algae.y <= 0.0 || f32(at.y) < view.surface_row {
        return vec4<f32>(0.0);
    }
    let g = glass_film(grid_pos);
    let left = g.density.b * clamp(1.0 - grid_pos.x * 0.5, 0.0, 1.0);
    let right = g.density.a * clamp(1.0 - (view.grid.x - grid_pos.x) * 0.5, 0.0, 1.0);
    let edge = max(left, right);
    let back = g.density.g;
    let weight = back * 0.34 + edge * 0.36;
    if weight <= 0.0 {
        return vec4<f32>(0.0);
    }
    // The plane that contributes most names the variety.
    let side_kind = select(g.kind.a, g.kind.b, left >= right);
    let id = select(g.kind.g, side_kind, edge * 0.36 > back * 0.34);
    let dark = look_dark(id);
    let light = look_light(id);
    let shade = depth_factor(grid_pos.y);
    let style = look_style(id);
    if style == ALGAE_FILM {
        let m = film_mottle(p);
        let green = mix(dark.rgb, light.rgb, m.y) * shade;
        return vec4<f32>(depth_cue(green, BACK_BAND), m.x * weight);
    }
    // The sparse styles read as if on a pane, so their density scales from
    // the weight back to a whole (0.36 is a fully coated side wall).
    let look = glass_look(id, min(weight / 0.36, 1.0), p, grid_pos, 0.6);
    return vec4<f32>(depth_cue(look.rgb * shade, BACK_BAND), look.a);
}

// Depth darkening multiplier for water/fertiliser at vertical position `y`.
fn depth_factor(y: f32) -> f32 {
    let depth = clamp((y - view.surface_row) / max(view.grid.y - view.surface_row, 1.0), 0.0, 1.0);
    return 1.0 - view.depth_dim * depth;
}

// Sub-cell background water colour at `(at, quarter)` (used behind bubbles,
// hardscape silhouettes and detritus edges).
fn water_bg(at: vec2<i32>, quarter: vec2<i32>, fine: bool) -> vec3<f32> {
    if oled() {
        return vec3<f32>(0.0);
    }
    let mat = max(i32(round(view.plant_parts.w)), 0);
    let base = textureLoad(palette, vec2<i32>(mat, 0), 0).rgb;
    let sub = quarter / 2;
    let p = select(at * 2 + sub, at * 4 + quarter, fine);
    let sub_y = select((f32(sub.y) + 0.5) * 0.5, (f32(quarter.y) + 0.5) * 0.25, fine);
    let h = hash(vec2<i32>(p.x / 2, p.y));
    let shimmer = 1.0 + (f32(h & 7u) - 3.5) * 0.006;
    return base * depth_factor(f32(at.y) + sub_y) * shimmer;
}

// Sub-cell background air colour at `(at, quarter)` (used by air cells,
// above-water device cells and HOB surface wave troughs).
fn air_bg(at: vec2<i32>, quarter: vec2<i32>, fine: bool) -> vec3<f32> {
    if oled() {
        return vec3<f32>(0.0);
    }
    let mat = max(i32(round(view.plant_parts2.w)), 0);
    let base = textureLoad(palette, vec2<i32>(mat, 0), 0).rgb;
    let sub = quarter / 2;
    let p = select(at * 2 + sub, at * 4 + quarter, fine);
    let sub_y = select((f32(sub.y) + 0.5) * 0.5, (f32(quarter.y) + 0.5) * 0.25, fine);
    let t_sky = clamp((f32(at.y) + sub_y) / max(view.surface_row, 1.0), 0.0, 1.0);
    let lift = mix(1.03, 0.97, t_sky);
    let h = hash(p);
    let grain = 1.0 + (f32(h & 7u) - 3.5) * 0.004;
    return clamp(base * lift * grain, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Water-surface ripples from HOB waterfall spillways (D27, DV5) and strong 2D
// current at the surface (#165). Runs only when at least one HOB is placed
// (`view.ripples[0].w > 0`) or strong surface current exceeds threshold
// (`view.hud_size.w > 0`), and only on air/water cells near the surface or a
// waterfall column; zero cost when calm or idle.
fn surface_ripple(
    rgb_in: vec3<f32>,
    at: vec2<i32>,
    quarter: vec2<i32>,
    fine: bool,
    in_air: bool,
) -> vec3<f32> {
    let has_hob = view.ripples[0].w > 0.0;
    let has_cur = view.hud_size.w > 0.0;
    if !has_hob && !has_cur {
        return rgb_in;
    }
    let sub = quarter / 2;
    let sub_x = select((f32(sub.x) + 0.5) * 0.5, (f32(quarter.x) + 0.5) * 0.25, fine);
    let sub_y = select((f32(sub.y) + 0.5) * 0.5, (f32(quarter.y) + 0.5) * 0.25, fine);
    let pos = vec2<f32>(f32(at.x) + sub_x, f32(at.y) + sub_y);
    let phase = view.target_size.z;
    let p = select(at * 2 + sub, at * 4 + quarter, fine);

    // Quick vertical reject: only rows near the water surface (or a HOB
    // waterfall plunge) can show ripples.
    let near_surface = abs(pos.y - view.surface_row) <= 2.6;
    if !near_surface && (!has_hob || (!in_air && pos.y > view.surface_row + 10.0)) {
        return rgb_in;
    }

    var rgb = rgb_in;
    var best_wave = 0.0;
    var best_env = 0.0;
    var best_impact = 0.0;
    var has_ripple = false;

    for (var ri = 0u; ri < 16u; ri = ri + 1u) {
        let r = view.ripples[ri];
        if r.w <= 0.0 {
            break;
        }
        let x0 = r.x;
        let x1 = r.y;
        let spill_y = r.z;
        let strength = r.w;
        let dist_x = max(max(x0 - pos.x, pos.x - x1), 0.0);

        // 1. Falling frothy waterfall curtain in air between the spillway lip
        // and the water surface when the water sits below the lip.
        if in_air && view.surface_row > spill_y + 0.75 && pos.y >= spill_y + 0.75 && pos.y < view.surface_row {
            let inset = (1.0 - strength) * 1.4;
            if pos.x >= x0 + inset && pos.x <= x1 - inset {
                let edge_d = min(pos.x - (x0 + inset), (x1 - inset) - pos.x);
                let scroll = i32(floor(phase * 14.0));
                let sy = p.y - scroll;
                let stream_h = hash(vec2<i32>(p.x, sy / 3));
                let foam_h = hash(vec2<i32>(p.x, sy));
                let is_edge = edge_d < 0.55;
                let is_white = !is_edge && ((stream_h & 7u) < 3u || (foam_h & 15u) < 2u);
                let curtain = select(
                    select(vec3<f32>(0.64, 0.87, 0.96), vec3<f32>(0.91, 0.98, 1.0), is_white),
                    vec3<f32>(0.42, 0.73, 0.88),
                    is_edge,
                );
                let alpha = select(0.86, 0.68, is_edge) * (0.65 + 0.35 * strength);
                rgb = mix(rgb, curtain, alpha);
            }
        }

        // 2. Subsurface aerated waterfall plume directly beneath the spillway
        // lip when the water line is at or above the lip (e.g. high water level).
        if !in_air && dist_x < 1.2 && pos.y >= spill_y + 0.8 && pos.y <= max(view.surface_row, spill_y + 1.0) + 2.2 {
            let depth_below = pos.y - max(view.surface_row, spill_y + 0.8);
            if depth_below >= 0.0 && depth_below < 2.2 {
                let fade = (1.0 - depth_below / 2.2) * (1.0 - dist_x / 1.2) * strength;
                let scroll = i32(floor(phase * 12.0));
                let fh = hash(vec2<i32>(p.x, p.y - scroll));
                let froth = select(0.28, 0.68, (fh & 3u) == 0u) * fade;
                rgb = mix(rgb, vec3<f32>(0.88, 0.97, 1.0), clamp(froth, 0.0, 0.85));
            }
        }

        // 3. Undulating water-surface ripples radiating out from the spillway.
        if near_surface && dist_x < 24.0 {
            let env = pow(1.0 - dist_x / 24.0, 1.45) * strength;
            let w1 = sin(dist_x * 1.45 - phase * 5.2);
            let w2 = sin(dist_x * 2.85 - phase * 7.8 + 1.2) * 0.42;
            let chop = sin(pos.x * 2.3 + phase * 6.4) * 0.55 + cos(pos.x * 3.6 - phase * 8.1) * 0.35;
            let impact = clamp(1.0 - dist_x * 0.45, 0.0, 1.0);
            let wave = mix(w1 + w2, chop, impact) * env;
            if !has_ripple || env > best_env {
                best_wave = wave;
                best_env = env;
                best_impact = impact * strength;
                has_ripple = true;
            }
        }
    }

    // 4. Current-driven surface ripples where the 2D flow at the surface
    // exceeds the activation threshold (`view.hud_size.w`), blended seamlessly
    // with any HOB spillway ripples.
    if has_cur && near_surface && view.surface_row > 0.0 {
        let sy = i32(floor(view.surface_row / 8.0));
        let fx = pos.x / 8.0 - 0.5;
        let fx0 = i32(floor(fx));
        let ft = fx - floor(fx);
        let fv = mix(flow_block(vec2<i32>(fx0, sy)), flow_block(vec2<i32>(fx0 + 1, sy)), ft);
        let speed = length(fv);
        let thresh = view.hud_size.w;
        if speed > thresh {
            let ag = clamp((speed - thresh) / max(1.0 - thresh, 0.001), 0.0, 1.0);
            let c_env = smoothstep(0.0, 0.18, ag) * (0.30 + 0.70 * ag);
            let dir_x = clamp(fv.x / speed, -1.0, 1.0);
            let vert = abs(fv.y) / speed;
            let dir_t = dir_x * 0.5 + 0.5;
            let cw1 = mix(
                sin(pos.x * 0.95 + phase * 4.2),
                sin(pos.x * 0.95 - phase * 4.2),
                dir_t,
            );
            let cw2 = mix(
                sin(pos.x * 1.9 + phase * 6.6 + 1.1),
                sin(pos.x * 1.9 - phase * 6.6 + 1.1),
                dir_t,
            ) * 0.45;
            let c_chop = sin(pos.x * 2.1 + phase * 5.8) * 0.55 + cos(pos.x * 3.3 - phase * 7.4) * 0.35;
            let c_wave = mix(cw1 + cw2, c_chop, vert * 0.65) * c_env * 0.85;
            let c_impact = c_env * (0.18 + 0.52 * vert);
            if !has_ripple {
                best_wave = c_wave;
                best_env = c_env;
                best_impact = c_impact;
                has_ripple = true;
            } else {
                best_wave = clamp(best_wave + c_wave * (1.0 - best_env * 0.65), -1.4, 1.4);
                best_env = max(best_env, c_env);
                best_impact = max(best_impact, c_impact);
            }
        }
    }

    if !has_ripple {
        return rgb;
    }

    // Displaced surface row: positive `best_wave` lifts crests into `surface_row - 1`,
    // negative dips troughs slightly into `surface_row`.
    let surf_y = view.surface_row - best_wave * 0.58;
    let foam_tint = vec3<f32>(0.92, 0.98, 1.0);
    let crest_tint = vec3<f32>(0.74, 0.92, 0.99);

    if in_air {
        // Rising water wave crest protruding above the flat water line (only
        // over open water so crests do not float above dry rocks or walls).
        if pos.y >= surf_y && pos.y < view.surface_row
            && style_at(vec2<i32>(at.x, i32(view.surface_row))) == STYLE_WATER
        {
            let wcol = water_bg(at, quarter, fine);
            let dy = pos.y - surf_y;
            let crest_k = clamp(0.45 + 0.45 * best_impact - dy * 0.4, 0.25, 0.92);
            let tint = mix(crest_tint, foam_tint, clamp(best_impact * 1.1, 0.0, 1.0));
            return clamp(mix(wcol, tint, crest_k), vec3<f32>(0.0), vec3<f32>(1.0));
        }
        return rgb;
    }

    // Below-surface water cell: trough exposes sky at the very top, while the
    // displaced wave skin gets bright crest & splash-foam highlights.
    if pos.y < surf_y && pos.y >= view.surface_row && best_env > 0.12 {
        return air_bg(at, quarter, fine);
    }
    let dy = pos.y - surf_y;
    if dy >= 0.0 && dy < 1.35 {
        let fh = hash(vec2<i32>(p.x / 2 + i32(floor(phase * 6.0)), p.y));
        let sparkle = select(0.0, 0.18, (fh & 3u) == 0u);
        let band_k = clamp((1.0 - dy / 1.35) * (0.38 * best_env + 0.48 * best_impact + sparkle), 0.0, 0.9);
        let tint = mix(crest_tint, foam_tint, clamp(best_impact * 1.2 + sparkle, 0.0, 1.0));
        rgb = mix(rgb, tint, band_k);
    }
    return clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Sub-cell rows trimmed off the top of an exposed loose-material cell (sand,
// gravel, aquasoil, detritus) so 4x cells form 1-texel slopes and soft crests
// instead of 4x4 stair-steps (2x: 1-sub-cell bevels). In quarter rows when
// `fine`, else in 2x sub rows; 0 when the cell is buried. Callers pass the
// open-fluid flags they already read above, left and right, so no
// neighbour is read twice.
fn loose_top(open_up: bool, open_l: bool, open_r: bool, at: vec2<i32>, quarter: vec2<i32>, fine: bool) -> i32 {
    if !open_up {
        return 0;
    }
    let sub = quarter / 2;
    if fine {
        let px = at.x * 4 + quarter.x;
        let ripple = i32((hash(vec2<i32>(px, at.y)) & 3u) == 0u);
        if open_l && open_r {
            // Peak or stray grain: low rounded mound.
            let dist = select(1 - quarter.x, quarter.x - 2, quarter.x >= 2);
            return 1 + dist + ripple;
        } else if open_l {
            return 3 - quarter.x;
        } else if open_r {
            return quarter.x;
        }
        // Flat top: subtle 1-texel ripple.
        return ripple;
    }
    if open_l && open_r {
        return 1;
    } else if open_l {
        return 1 - sub.x;
    } else if open_r {
        return sub.x;
    }
    return 0;
}

// `loose_top` for a cell whose caller only read the cell above: the side
// neighbours are read only when it is open.
fn loose_top_at(at: vec2<i32>, mat: i32, open_up: bool, quarter: vec2<i32>, fine: bool) -> i32 {
    if !open_up {
        return 0;
    }
    let open_l = is_open_fluid(at + vec2<i32>(-1, 0), mat);
    let open_r = is_open_fluid(at + vec2<i32>(1, 0), mat);
    return loose_top(true, open_l, open_r, at, quarter, fine);
}

// A rigid cell's (rock, driftwood) sub-cell outline: bit `qy * 4 + qx` per
// quarter, 0xffff when whole. The renderer packs it into the state bytes in
// place of the body id (grid.rs `pack`, the sim's `world::hardscape`).
fn outline_of(t: vec4<f32>) -> u32 {
    return u32(round(t.b * 255.0)) | (u32(round(t.a * 255.0)) << 8u);
}

// The outline of neighbour `at` if it holds rigid material `mat`, else 0.
fn outline_at(at: vec2<i32>, mat: i32) -> u32 {
    if !inside(at) {
        return 0u;
    }
    let t = textureLoad(cells, at, 0);
    if i32(round(t.r * 255.0)) != mat {
        return 0u;
    }
    return outline_of(t);
}

fn quarter_set(m: u32, q: vec2<i32>) -> bool {
    return ((m >> u32(q.y * 4 + q.x)) & 1u) != 0u;
}

// Bits set in a 16-bit mask (portable: GLSL ES 3.00 lacks bitCount).
fn ones16(m: u32) -> i32 {
    var v = m - ((m >> 1u) & 0x5555u);
    v = (v & 0x3333u) + ((v >> 2u) & 0x3333u);
    v = (v + (v >> 4u)) & 0x0f0fu;
    return i32((v + (v >> 8u)) & 0x1fu);
}

// Whether the rigid texel at `quarter` of a partial cell (outline `own`) is
// drawn: its quarter is covered (at 2x, at least two of its sub-cell's four),
// or the side(s) the outline is cut back from face no open fluid (so a round
// stone bedded in sand stays square against the sand rather than showing
// water). The cut faces the half of the cell with fewer covered quarters,
// up or down and left or right; a balanced axis checks the texel's own half.
fn rigid_drawn(at: vec2<i32>, mat: i32, own: u32, quarter: vec2<i32>, fine: bool) -> bool {
    var covered = quarter_set(own, quarter);
    if !fine {
        let b = (quarter / 2) * 2;
        // Shift the 2x2 block to bits 0, 1, 4 and 5 and count both rows.
        let block = own >> u32(b.y * 4 + b.x);
        let rows = (block & 0x11u) + ((block >> 1u) & 0x11u);
        covered = ((rows & 3u) + (rows >> 4u)) >= 2u;
    }
    if covered {
        return true;
    }
    let tb = ones16(own & 0x00ffu) - ones16(own & 0xff00u);
    let lr = ones16(own & 0x3333u) - ones16(own & 0xccccu);
    let sy = select(select(1, -1, tb < 0), select(1, -1, quarter.y < 2), tb == 0);
    let sx = select(select(1, -1, lr < 0), select(1, -1, quarter.x < 2), lr == 0);
    return !is_open_fluid(at + vec2<i32>(sx, 0), mat) && !is_open_fluid(at + vec2<i32>(0, sy), mat);
}

// Whether quarter `q` (up to two quarters outside the cell on one axis) is
// covered, given the cell's outline `own` and those of the neighbours above,
// below, left and right (only the ones `q` can reach are read).
fn rigid_cover(own: u32, n: vec4<u32>, q: vec2<i32>) -> bool {
    if q.y < 0 {
        return quarter_set(n.x, q + vec2<i32>(0, 4));
    }
    if q.y > 3 {
        return quarter_set(n.y, q - vec2<i32>(0, 4));
    }
    if q.x < 0 {
        return quarter_set(n.z, q + vec2<i32>(4, 0));
    }
    if q.x > 3 {
        return quarter_set(n.w, q - vec2<i32>(4, 0));
    }
    return quarter_set(own, q);
}

// At 4x, how far the texel at `q` is from the rigid outline's edge above,
// below, left and right: 1 on the edge, 2 one texel in, 3 farther. Reads at
// most the neighbour above or below and the one to the side at the cell's
// edge, as the cell-edge bevels did.
fn rigid_edges(at: vec2<i32>, mat: i32, own: u32, q: vec2<i32>) -> vec4<i32> {
    var n = vec4<u32>(0xffffu);
    if q.y < 2 {
        n.x = outline_at(at + vec2<i32>(0, -1), mat);
    } else {
        n.y = outline_at(at + vec2<i32>(0, 1), mat);
    }
    if q.x < 2 {
        n.z = outline_at(at + vec2<i32>(-1, 0), mat);
    } else {
        n.w = outline_at(at + vec2<i32>(1, 0), mat);
    }
    let up = select(select(3, 2, !rigid_cover(own, n, q + vec2<i32>(0, -2))), 1, !rigid_cover(own, n, q + vec2<i32>(0, -1)));
    let down = select(select(3, 2, !rigid_cover(own, n, q + vec2<i32>(0, 2))), 1, !rigid_cover(own, n, q + vec2<i32>(0, 1)));
    let left = select(select(3, 2, !rigid_cover(own, n, q + vec2<i32>(-2, 0))), 1, !rigid_cover(own, n, q + vec2<i32>(-1, 0)));
    let right = select(select(3, 2, !rigid_cover(own, n, q + vec2<i32>(2, 0))), 1, !rigid_cover(own, n, q + vec2<i32>(1, 0)));
    return vec4<i32>(up, down, left, right);
}

// The stone styles: plain rock and the varieties drawn like it (own texture,
// shared outline and bevels).
fn is_stone(style: i32) -> bool {
    return style == STYLE_ROCK || is_stone_variety(style);
}

fn is_stone_variety(style: i32) -> bool {
    return style == STYLE_DRAGON_STONE || style == STYLE_SEIRYU;
}

// A stone texel's centre in cells, so a texture keeps its size at 2x and 4x.
fn stone_cell(p: vec2<i32>, fine: bool) -> vec2<f32> {
    return (vec2<f32>(p) + 0.5) / select(2.0, 4.0, fine);
}

// A hashed value in [0, 1) at a lattice point.
fn lattice(i: vec2<i32>) -> f32 {
    return f32(hash(i) & 1023u) / 1024.0;
}

// Smooth value noise in [0, 1): one lattice step per unit of `x`.
fn vnoise(x: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(x));
    let f = fract(x);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(lattice(i), lattice(i + vec2<i32>(1, 0)), u.x);
    let b = mix(lattice(i + vec2<i32>(0, 1)), lattice(i + vec2<i32>(1, 1)), u.x);
    return mix(a, b, u.y);
}

// Dragon stone's dominant ridge direction, in cells: strata, slots and
// ledges all run along it, leaning a little (going up drifts right). The
// sim's layered outline (`world/weathering.rs`) uses the same direction.
const DRAGON_ALONG: vec2<f32> = vec2<f32>(0.287, -0.958);
const DRAGON_ACROSS: vec2<f32> = vec2<f32>(0.958, 0.287);

// One lattice of gouges for dragon stone, in ridge coordinates (`a` across,
// `b` along): columns `wid` cells wide, each shifted along by its own
// offset and cut into segments `seg` long, a segment holding a slot with
// probability `dens`. A slot's size, position and length vary (some are
// long), and its edge is wobbled. Returns the slot measure (<1 inside, big
// when none) and the texel's place along it (1 at the screen-top end, -1 at
// the bottom).
fn dragon_slot(a: f32, b: f32, wid: f32, seg: f32, salt: i32, dens: f32) -> vec2<f32> {
    let col = i32(floor(a / wid));
    let hc = hash(vec2<i32>(col, salt));
    let bo = b + f32(hc & 255u) / 255.0 * seg;
    let row = i32(floor(bo / seg));
    let h = hash(vec2<i32>(col, row) + vec2<i32>(salt * 7, salt + 3));
    if f32(h & 255u) / 255.0 >= dens {
        return vec2<f32>(9.0, 0.0);
    }
    let hw = (0.17 + f32((h >> 8u) & 7u) / 7.0 * 0.17) * wid;
    var hl = (0.13 + f32((h >> 11u) & 7u) / 7.0 * 0.19) * seg;
    if ((h >> 14u) & 7u) == 0u {
        hl = hl * 1.6;
    }
    hl = min(hl, seg * 0.46);
    let ca = hw + (wid - 2.0 * hw) * (f32((h >> 17u) & 15u) / 15.0);
    let cb = hl + (seg - 2.0 * hl) * (f32((h >> 21u) & 15u) / 15.0);
    var d = vec2<f32>((a - f32(col) * wid - ca) / hw, (bo - f32(row) * seg - cb) / hl);
    // A ragged, tapering edge: slots pinch toward their ends.
    d.x = d.x + (vnoise(vec2<f32>(a, b) * vec2<f32>(1.3, 0.6) + f32(salt)) - 0.5) * 0.8;
    d.y = d.y + (vnoise(vec2<f32>(a, b) * vec2<f32>(0.7, 1.1) + f32(salt) + 31.0) - 0.5) * 0.4;
    d.x = d.x / max(1.0 - 0.45 * d.y * d.y, 0.3);
    return vec2<f32>(d.x * d.x + pow(abs(d.y), 2.4), d.y);
}

// Dragon stone at `w` (cells): muted khaki-grey strata, small patches of
// desaturated ochre, and deep irregular slots clustered along the ridge
// direction, dark inside with a lit lip above. `grain` is the texel's hash
// and `base` the material colour.
fn dragon_stone_colour(w: vec2<f32>, grain: u32, base: vec3<f32>) -> vec3<f32> {
    let g = f32(grain & 255u) / 255.0 - 0.5;
    let a = dot(w, DRAGON_ACROSS);
    let b = dot(w, DRAGON_ALONG);
    let warp = vnoise(vec2<f32>(a * 0.25, b * 0.12) + 71.0) * 5.0;
    let tone = vnoise(vec2<f32>(a * 0.30, b * 0.10) + 3.1);
    var k = 0.80 + tone * 0.34 + g * 0.06;
    // Layered ridges: a lit crest and a dark crevice beneath, wandering.
    let ridge = fract((a + warp) * 0.21 + vnoise(vec2<f32>(a * 0.05, b * 0.05)) * 0.6);
    if vnoise(vec2<f32>(a * 0.16, b * 0.08) + 5.0) > 0.40 {
        if ridge < 0.08 {
            k = k * 0.80;
        } else if ridge < 0.20 {
            k = k * 1.10;
        }
    }
    // Greyer, cooler khaki in the hollows, a little warmer on the lit faces,
    // pulled toward grey overall.
    var col = base * k * mix(vec3<f32>(0.90, 0.94, 1.0), vec3<f32>(1.03, 1.0, 0.94), tone);
    col = mix(col, vec3<f32>(dot(col, vec3<f32>(0.30, 0.59, 0.11))), 0.20);
    // Ochre: small, patchy and muted, streaked along the ridge, with soft
    // broken edges.
    let o = vnoise(vec2<f32>(a * 0.55, b * 0.14) + 29.0) * 0.65 + vnoise(vec2<f32>(a * 1.4, b * 0.40) + 3.0) * 0.35 + g * 0.06;
    col = mix(col, col * vec3<f32>(1.10, 0.93, 0.72), smoothstep(0.64, 0.76, o) * 0.85);
    // Slots, clustered where the density noise is high and in two sizes:
    // the big gouges first, small pits in what is left.
    let dens = smoothstep(0.30, 0.70, vnoise(vec2<f32>(a * 0.10, b * 0.07) + 5.0));
    let big = dragon_slot(a, b, 3.3, 9.5, 211, dens * 0.65);
    let small = dragon_slot(a, b, 1.7, 4.6, 57, dens * 0.40 + 0.03);
    let slot = select(small, big, big.x < 1.8);
    let in_big = big.x < 1.8;
    if slot.x < 1.0 {
        // Darkest under the top lip, lighter on the floor of the slot.
        let floor_lit = clamp(0.5 - 0.5 * slot.y, 0.0, 1.0);
        let depth = select(0.0, 0.10, !in_big);
        col = base * vec3<f32>(0.80, 0.66, 0.50) * (0.34 + depth + 0.20 * floor_lit * floor_lit) * (1.0 + g * 0.3);
    } else if slot.x < 1.7 {
        // Lit lip above the slot, shadowed rim below it.
        col = col * select(0.86, 1.16, slot.y > 0.0);
    }
    return col;
}

// A rough pit for Seiryu: a jittered lattice square of `size` cells holds one
// with probability `rate`, its outline wobbled by a domain warp so none is a
// neat oval, its two radii (in `rad`, scaled and varied) independent. Returns
// the pit's ellipse measure (<1 inside, big when none) and the texel's height
// within it (-1 top to 1 bottom).
fn rough_pit(w: vec2<f32>, size: f32, salt: i32, rate: f32, rad: vec2<f32>) -> vec2<f32> {
    let wp = w + (vec2<f32>(vnoise(w * 1.9 + f32(salt)), vnoise(w * 1.9 + f32(salt) + 40.0)) - 0.5) * 0.7;
    let li = vec2<i32>(floor(wp / size));
    let h = hash(li + vec2<i32>(salt, salt * 3 + 1));
    if f32(h & 255u) / 255.0 >= rate {
        return vec2<f32>(9.0, 0.0);
    }
    let rx = rad.x + f32((h >> 16u) & 7u) / 7.0 * (rad.y - rad.x);
    let ry = rx * (0.7 + f32((h >> 19u) & 7u) / 7.0 * 1.4);
    let c = vec2<f32>(rx, ry) + (vec2<f32>(size) - vec2<f32>(rx, ry) * 2.0) * vec2<f32>(f32((h >> 8u) & 15u) / 15.0, f32((h >> 12u) & 15u) / 15.0);
    let d = (wp - vec2<f32>(li) * size - c) / vec2<f32>(rx, ry);
    return vec2<f32>(dot(d, d), d.y);
}

// The noise whose mid-line Seiryu's veins follow.
fn seiryu_vein(w: vec2<f32>) -> f32 {
    return vnoise(w * 0.16 + 41.0) * 0.8 + vnoise(w * 0.45 + 8.0) * 0.2;
}

// Seiryu at `w` (cells): mid-to-dark grey limestone, roughly pitted in
// clusters, streaked with dark crevices running down, with pale worn faces
// that fade in softly and thin tan-rust veins.
fn seiryu_colour(w: vec2<f32>, grain: u32, base: vec3<f32>, at: vec2<i32>, mat: i32) -> vec3<f32> {
    let g = f32(grain & 255u) / 255.0 - 0.5;
    // Broad faces of different brightness (a facet per few cells, sheared),
    // cool and dark in the hollows, warmer where lit.
    let mott = vnoise(w * vec2<f32>(0.45, 0.30) + 7.0);
    let broad = vnoise(w * vec2<f32>(0.12, 0.07) + 19.0);
    let face = hash(vec2<i32>(floor(vec2<f32>(w.x * 0.10 + w.y * 0.04, w.y * 0.075) + 3.0)));
    let tone = clamp(broad * 0.65 + mott * 0.35 + (f32(face & 15u) / 15.0 - 0.5) * 0.30, 0.0, 1.0);
    var col = base * mix(0.66, 1.34, smoothstep(0.15, 0.85, tone)) * (1.0 + g * 0.09);
    col = col * mix(vec3<f32>(0.93, 0.97, 1.06), vec3<f32>(1.02, 1.01, 0.98), tone);
    // Dark crevices and streaks running down, leaning a little: thin across,
    // long along.
    let sw = vec2<f32>(w.x - w.y * 0.10, w.y);
    let streak = vnoise(vec2<f32>(sw.x * 1.1, sw.y * 0.10) + 17.0);
    let reach = vnoise(vec2<f32>(sw.x * 0.40, sw.y * 0.06) + 61.0);
    col = col * mix(1.0, 0.60, smoothstep(0.36, 0.24, streak) * smoothstep(0.38, 0.58, reach));
    // Worn pale faces: a soft blend, broken up by the grain so the pitting
    // still shows through, never a flat white patch.
    let c = vnoise(w * vec2<f32>(0.20, 0.14) + 13.0) * 0.75 + vnoise(w * 0.55 + 2.0) * 0.25;
    let pale = smoothstep(0.56, 0.84, c) * (0.80 + g * 0.5);
    col = mix(col, vec3<f32>(0.80, 0.80, 0.77) * (0.94 + mott * 0.12), pale * 0.50);
    // Pits in clusters, three sizes: the big first, then medium and small in
    // what is left. Fewer on the pale faces.
    let cluster = smoothstep(0.22, 0.72, vnoise(w * 0.13 + 9.0));
    let calm = 1.0 - pale * 0.6;
    let pb = rough_pit(w, 6.2, 131, 0.34 * cluster * calm, vec2<f32>(0.55, 1.2));
    let pm = rough_pit(w, 3.1, 53, 0.50 * (0.25 + cluster) * calm, vec2<f32>(0.28, 0.62));
    let ps = rough_pit(w, 1.9, 87, 0.50 * (0.20 + cluster) * calm, vec2<f32>(0.16, 0.32));
    var pit = ps;
    if pm.x < 1.8 {
        pit = pm;
    }
    if pb.x < 1.8 {
        pit = pb;
    }
    if pit.x < 1.0 {
        col = col * (0.46 + 0.14 * clamp(pit.y * 0.5 + 0.5, 0.0, 1.0));
    } else if pit.x < 1.7 {
        col = col * select(0.92, 1.10, pit.y > 0.0);
    }
    // Rough grain: single dark flecks, thickest in the clusters.
    if f32((grain >> 8u) & 255u) / 255.0 < 0.05 + 0.10 * cluster {
        col = col * 0.80;
    }
    // Thin, sparse, greyish tan veins running across the faces, in some
    // places only: the distance to two of the noise's contours from its
    // gradient, so every vein is the same width (about a texel and a half at
    // 2x) wherever the noise is steep or flat. They are strongest in some
    // patches and faint elsewhere, and thin out toward the outline (none
    // within a cell of an edge, under half strength within two), so a thin
    // spire carries none and no vein reads as an orange edge stripe.
    let v0 = seiryu_vein(w);
    let grad = length(vec2<f32>(seiryu_vein(w + vec2<f32>(0.2, 0.0)) - v0, seiryu_vein(w + vec2<f32>(0.0, 0.2)) - v0)) / 0.2 + 0.001;
    let vein_zone = 0.55 + 0.45 * smoothstep(0.20, 0.55, vnoise(w * 0.09 + 23.0));
    if min(abs(v0 - 0.5), abs(v0 - 0.34)) / grad < 0.28 {
        let near = same_mat(at + vec2<i32>(1, 0), mat) && same_mat(at + vec2<i32>(-1, 0), mat)
            && same_mat(at + vec2<i32>(0, 1), mat) && same_mat(at + vec2<i32>(0, -1), mat)
            && same_mat(at + vec2<i32>(1, 1), mat) && same_mat(at + vec2<i32>(-1, -1), mat)
            && same_mat(at + vec2<i32>(1, -1), mat) && same_mat(at + vec2<i32>(-1, 1), mat);
        if near {
            let far = same_mat(at + vec2<i32>(2, 0), mat) && same_mat(at + vec2<i32>(-2, 0), mat)
                && same_mat(at + vec2<i32>(0, 2), mat) && same_mat(at + vec2<i32>(0, -2), mat);
            // A warm tint of the local grey, not a flat colour, so a vein
            // stays a faint rust shift on light and dark faces alike.
            col = mix(col, col * vec3<f32>(1.20, 1.0, 0.80), vein_zone * select(0.40, 0.85, far));
        }
    }
    return col;
}

// Crisp bevels on the exposed faces of the stone's sub-cell outline.
fn stone_bevel(at: vec2<i32>, mat: i32, own: u32, quarter: vec2<i32>, fine: bool, shade: f32) -> f32 {
    let sub = quarter / 2;
    let dir = view.light_dir.xy;
    let painted = dir.x == 1.0;
    let side = dir.x * 0.40;
    let inner = select(0.42, 0.0, painted);
    var k = shade;
    if fine {
        // Bevels along the outline: lit top, shadowed underside.
        let e = rigid_edges(at, mat, own, quarter);
        if e.x <= 2 {
            k = k * (1.0 + dir.y * select(0.06, 0.15, e.x == 1));
        }
        if e.z <= 2 {
            k = k * (1.0 + select(side, 0.08, painted) * select(inner, 1.0, e.z == 1));
        }
        if e.y <= 2 {
            k = k * (1.0 + dir.y * select(-0.08, -0.18, e.y == 1));
        }
        if e.w <= 2 {
            k = k * (1.0 - select(side, 0.12, painted) * select(inner, 1.0, e.w == 1));
        }
    } else {
        if sub.y == 0 && !same_mat(at + vec2<i32>(0, -1), mat) {
            k = k * (1.0 + 0.12 * dir.y);
        }
        if sub.x == 0 && !same_mat(at + vec2<i32>(-1, 0), mat) {
            k = k * (1.0 + select(side, 0.06, painted));
        }
        if sub.y == 1 && !same_mat(at + vec2<i32>(0, 1), mat) {
            k = k * (1.0 - 0.14 * dir.y);
        }
        if sub.x == 1 && !same_mat(at + vec2<i32>(1, 0), mat) {
            k = k * (1.0 - select(side, 0.10, painted));
        }
    }
    return k;
}

fn stone_variety(at: vec2<i32>, t: vec4<f32>, quarter: vec2<i32>, style: i32) -> vec4<f32> {
    let mat = i32(round(t.r * 255.0));
    let v = u32(round(t.g * 255.0));
    let fine = fine_scale();
    let own = outline_of(t);
    if own != 0xffffu && !rigid_drawn(at, mat, own, quarter, fine) {
        return GROUND_HOLE;
    }
    let base = textureLoad(palette, vec2<i32>(mat, i32(v & 1u)), 0).rgb;
    let p = select(at * 2 + quarter / 2, at * 4 + quarter, fine);
    let w = stone_cell(p, fine);
    let grain = hash(p);
    let facet = hash(vec2<i32>((p.x + p.y / 2) / 3, (p.y - p.x / 4) / 3));
    let cell_n = (f32((v >> 2u) & 3u) - 1.5) * 0.018;
    var stone: vec3<f32>;
    var k: f32;
    if style == STYLE_DRAGON_STONE {
        stone = dragon_stone_colour(w, grain, base);
        k = 1.0 + (f32(facet & 7u) - 3.5) * 0.012 + cell_n;
    } else {
        stone = seiryu_colour(w, grain, base, at, mat);
        k = 1.0 + (f32(facet & 7u) - 3.5) * 0.018 + cell_n;
    }
    let rgb = clamp(stone * stone_bevel(at, mat, own, quarter, fine, k), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(rgb, 1.0);
}

// Alpha -1 means there is no fine art, so callers keep the cell palette.
fn ornament_sample(mat: i32, local: vec2<i32>) -> vec4<f32> {
    let info = textureLoad(ornaments, vec2<i32>(mat, 1), 0);
    let image = vec3<i32>(info.xyz);
    if info.w == 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, -1.0);
    }
    if any(local < vec2<i32>(0)) || any(local >= image.yz) {
        return vec4<f32>(0.0);
    }
    let pixel = image.x + local.y * image.y + local.x;
    return textureLoad(ornament_art, vec2<i32>(pixel % 256, pixel / 256), 0);
}

fn ornament_face(at: vec2<i32>, t: vec4<f32>, quarter: vec2<i32>) -> vec4<f32> {
    // The cell's state bytes hold its pose slot (0: no pose).
    let pose = textureLoad(ornaments, vec2<i32>(i32(round(t.b * 255.0)), 0), 0);
    if all(pose.zw == vec2<f32>(0.0)) {
        return vec4<f32>(0.0, 0.0, 0.0, -1.0);
    }
    let p = vec2<f32>(at) + (vec2<f32>(quarter) + 0.5) * 0.25;
    let local = pose.xy + vec2<f32>(dot(p, pose.zw), dot(p, vec2<f32>(-pose.w, pose.z)));
    return ornament_sample(i32(round(t.r * 255.0)), vec2<i32>(floor(local * 4.0)));
}

// A hole in the ground art: let the caller shade the exposed water at one
// call site. SwiftShader would otherwise inline water_bg for each material.
const GROUND_HOLE: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, -1.0);

fn has_ground_detail(style: i32) -> bool {
    return is_stone_variety(style) || style == STYLE_DRIFTWOOD || style == STYLE_GRAVEL;
}

fn ground_detail(at: vec2<i32>, depth_tag: f32, t: vec4<f32>, quarter: vec2<i32>, style: i32) -> vec4<f32> {
    if is_stone_variety(style) {
        return stone_variety(at, t, quarter, style);
    }
    let fine = fine_scale();
    let sub = quarter / 2;
    let p = select(at * 2 + sub, at * 4 + quarter, fine);
    let mat = i32(round(t.r * 255.0));
    let v = u32(round(t.g * 255.0));
    if style == STYLE_DRIFTWOOD {
        let own = outline_of(t);
        if own != 0xffffu && !rigid_drawn(at, mat, own, quarter, fine) {
            return GROUND_HOLE;
        }
        // Driftwood encodes per-cell waterlogging in variant >> 1 (and glue in bit 0).
        let wood_base = textureLoad(palette, vec2<i32>(mat, i32(v)), 0).rgb;
        // Flowing horizontal wood grain fibres with gentle organic wave.
        let wave = i32(hash(vec2<i32>(p.x / 6, p.y / 5)) & 3u) - 1;
        let row = u32(p.y + wave + 1024);
        let stripe = row % 4u;
        var k = 1.0;
        if stripe == 0u {
            k = 0.86;
        } else if stripe == 1u {
            k = 1.08;
        } else if stripe == 2u {
            k = 0.98;
        } else {
            k = 1.03;
        }
        let fibre = hash(vec2<i32>(p.x / 2, p.y));
        k = k * (1.0 + (f32(fibre & 7u) - 3.5) * 0.015);
        // Keep the painted ends in flat lighting; otherwise the end that
        // faces the source catches the light.
        let dir = view.light_dir.xy;
        let painted = dir.x == 1.0;
        let side = 0.40 * dir.x;
        let inner = select(0.42, 0.0, painted);
        if fine {
            let e = rigid_edges(at, mat, own, quarter);
            if e.x <= 2 {
                k = k * (1.0 + dir.y * select(0.05, 0.14, e.x == 1));
            }
            if e.y <= 2 {
                k = k * (1.0 - dir.y * select(0.10, 0.22, e.y == 1));
            }
            let edge = min(e.z, e.w);
            if edge <= 2 {
                let end = select(-side, side, e.z <= e.w);
                k = k * (1.0 + select(end, -0.12, painted) * select(inner, 1.0, edge == 1));
            }
        } else {
            if sub.y == 0 && !same_mat(at + vec2<i32>(0, -1), mat) {
                k = k * (1.0 + 0.10 * dir.y);
            }
            if sub.y == 1 && !same_mat(at + vec2<i32>(0, 1), mat) {
                k = k * (1.0 - 0.18 * dir.y);
            }
            if sub.x == 0 && !same_mat(at + vec2<i32>(-1, 0), mat) {
                k = k * (1.0 + select(side, -0.10, painted));
            } else if sub.x == 1 && !same_mat(at + vec2<i32>(1, 0), mat) {
                k = k * (1.0 - select(side, 0.10, painted));
            }
        }
        let rgb = clamp(wood_base * k, vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(rgb, 1.0);
    }

    let open_up = is_open_fluid(at + vec2<i32>(0, -1), mat);
    let open_l = is_open_fluid(at + vec2<i32>(-1, 0), mat);
    let open_r = is_open_fluid(at + vec2<i32>(1, 0), mat);
    let q = select(sub, quarter, fine);
    let top_row = loose_top(open_up, open_l, open_r, at, quarter, fine);
    if q.y < top_row {
        return GROUND_HOLE;
    }
    let base = textureLoad(palette, vec2<i32>(mat, i32(v & 1u)), 0).rgb;
    let dir = view.light_dir.xy;
    // Whole rounded river pebbles laid out per cell from its variant (so
    // moving gravel carries them): mostly one stone filling the cell, else
    // a stone beside a dark gap row or column, flipped at random so gaps
    // don't line up. Each stone's top follows the trimmed contour
    // (`loose_top`), so a sloped or rippled surface shows lit, rounded
    // stones rather than sliced ones.
    // Cell-constant layout bits (glue bit dropped so gluing keeps the look).
    let cv = hash(vec2<i32>(i32(v >> 1u), 0x4b1d));
    let cell_n = (f32((v >> 3u) & 3u) - 1.5) * 0.025;
    let spek = (hash_grain(p, v) & 7u) == 0u;
    var k: f32;
    var warm: vec3<f32>;
    if fine {
        let flip = ((cv >> 8u) & 1u) != 0u;
        let fx = select(q.x, 3 - q.x, flip);
        // Stone box (x0, y0, x1, y1) within the cell, or none (gap).
        var b = vec4<i32>(0, 0, 3, 3);
        switch cv & 7u {
            case 4u: {
                // A wide stone over a gap row.
                b = vec4<i32>(0, 0, 3, 2);
            }
            case 5u: {
                // A tall stone beside a gap column.
                b = vec4<i32>(0, 0, 2, 3);
            }
            case 6u: {
                // A wide stone under a gap row.
                b = vec4<i32>(0, 1, 3, 3);
            }
            default: {
                // One stone filling the cell.
            }
        }
        let inside_b = fx >= b.x && fx <= b.z && q.y >= b.y && q.y <= b.w;
        // The stone's visible top in this column: its own top or the
        // trimmed contour, whichever is lower.
        let top = max(b.y, top_row);
        if !inside_b {
            // Dark grit between stones.
            k = select(0.64, 0.70, spek) + cell_n;
            warm = vec3<f32>(0.97, 0.98, 1.02);
        } else {
            let ph = hash(vec2<i32>(i32(cv >> 3u), 1));
            k = 0.92 + f32(ph & 7u) * 0.04 + cell_n;
            let tone = (ph >> 3u) & 3u;
            warm = vec3<f32>(0.96, 0.99, 1.04);
            if tone == 1u {
                warm = vec3<f32>(1.06, 1.00, 0.91);
            } else if tone == 2u {
                warm = vec3<f32>(1.02, 1.00, 0.97);
            }
            let reverse = select((dir.x < 0.0) != flip, false, dir.x == 1.0);
            let lit_x = select(fx, b.x + b.z - fx, reverse);
            let left = lit_x == b.x;
            let right = lit_x == b.z;
            let crown = q.y == top;
            let bottom = q.y == b.w;
            if right && bottom {
                k = k * 0.62;
            } else if (left || right) && (crown || bottom) {
                // Rounded corners, nearly as dark as the gaps.
                k = k * select(0.68, 0.74, crown);
            } else if bottom || right {
                k = k * 0.86;
            } else if crown && lit_x == b.x + 1 {
                // Specular glint near the top-left.
                k = k * 1.18;
            } else if (crown && lit_x == b.x + 2) || (q.y == top + 1 && lit_x == b.x + 1) {
                k = k * 1.08;
            } else if spek {
                k = k * (1.0 - 0.05 * dir.y);
            }
            if crown && open_up {
                // Lit by the water above along the exposed contour.
                k = k * (1.0 + 0.06 * dir.y);
            }
        }
    } else {
        // 2x: one stone per cell, lit top-left and shadowed bottom-right;
        // one cell in four leaves its bottom-right as a dark gap.
        let ph = hash(vec2<i32>(i32(cv >> 3u), 0));
        k = 0.88 + f32(ph & 7u) * 0.032 + cell_n;
        warm = select(
            vec3<f32>(0.96, 0.99, 1.04),
            vec3<f32>(1.05, 1.00, 0.93),
            ((ph >> 3u) & 1u) != 0u,
        );
        let flip = (cv & 4u) != 0u;
        // The flip places the gap, as the 4x stones' layout does; the light
        // picks the lit column (the flip too, with lighting off).
        let lit_col = select(select(0, 1, dir.x < 0.0), select(0, 1, flip), dir.x == 1.0);
        let gap_col = select(1, 0, flip);
        if q.y == top_row {
            k = k * select(1.0 + 0.08 * dir.y, 1.0 + 0.08 * dir.y + 0.06 * abs(dir.x), open_up && q.x == lit_col);
        } else if q.x == gap_col && q.y == 1 {
            k = k * select(0.84, 0.66, (cv & 3u) == 0u);
        }
    }
    if !open_up {
        k = k * 0.96;
    }
    var pebble_base = base;
    if max(base.r, max(base.g, base.b)) - min(base.r, min(base.g, base.b)) > 0.4 {
        pebble_base = textureLoad(palette, vec2<i32>(mat, i32(v)), 0).rgb;
    }
    var rgb = clamp(pebble_base * warm * k, vec3<f32>(0.0), vec3<f32>(1.0));
    let band = depth_tag - select(SUBSTRATE_BAND_TAG, POWDER_BAND_TAG, depth_tag >= POWDER_BAND_TAG);
    if band > 0.0 {
        rgb = depth_cue(rgb, band);
    }
    return vec4<f32>(rgb, 1.0);
}

// The colour of a non-plant cell: at scale 1 a flat palette lookup with
// whole-cell depth darkening; at scale >= 2 (2x2) and fine scales (4x4),
// sub-cell background gradients, sand/gravel/aquasoil grains, stone/wood
// textures, bubbles, surface films and detritus (before the daylight tint).
fn ground(at: vec2<i32>, depth_tag: f32, t: vec4<f32>, quarter: vec2<i32>) -> vec4<f32> {
    var mat = i32(round(t.r * 255.0));
    let v = u32(round(t.g * 255.0));
    let flags = material_flags(t);
    let raw_style = flags & 127;
    if raw_style == STYLE_DEVICE {
        // Draw device footprint cells as air above the water line and water at
        // or below it; the device sprite draws on top (D27, DV5).
        mat = max(i32(round(select(view.plant_parts.w, view.plant_parts2.w, f32(at.y) < view.surface_row))), 0);
    }
    if raw_style == STYLE_ORNAMENT {
        if fine_scale() {
            let art = ornament_face(at, t, quarter);
            if art.a == 0.0 {
                if f32(at.y) < view.surface_row {
                    return vec4<f32>(air_bg(at, quarter, true), ground_opacity(STYLE_AIR));
                }
                return GROUND_HOLE;
            }
            if art.a > 0.0 {
                return art;
            }
        }
        return vec4<f32>(textureLoad(palette, vec2<i32>(mat, i32(v)), 0).rgb, 1.0);
    }
    let flat = view.scale < 2.0;
    let fine = fine_scale();
    let sub = quarter / 2;
    let p = select(at * 2 + sub, at * 4 + quarter, fine);
    // Variant 0 is unglued base shade 0; variant 1 is glued base shade 0.
    // At 1x the palette supplies the complete colour directly.
    let base_v = i32(select(v & 1u, v, flat));
    let base_texel = textureLoad(palette, vec2<i32>(mat, base_v), 0);
    let base = base_texel.rgb;
    let style = i32(round(base_texel.a * 255.0)) & 127;
    let air = style == STYLE_AIR;
    let water = style == STYLE_WATER;
    if flat || air || water || style == STYLE_FERTILISER {
        var rgb: vec3<f32>;
        if flat {
            let depth = depth_factor(f32(at.y));
            rgb = base * select(1.0, depth, water || style == STYLE_FERTILISER);
            if oled() && (water || air) {
                rgb = vec3<f32>(0.0);
            }
        } else if air {
            rgb = air_bg(at, quarter, fine);
        } else {
            let sub_y = select((f32(sub.y) + 0.5) * 0.5, (f32(quarter.y) + 0.5) * 0.25, fine);
            let d = depth_factor(f32(at.y) + sub_y);
            if style == STYLE_WATER {
                // Subtle horizontal-biased pixel-art water grain.
                let h1 = hash(vec2<i32>(i32(u32(p.x) >> 1u), p.y));
                let h2 = hash(p);
                let grain = 1.0 + (f32(h1 & 7u) - 3.5) * 0.005 + (f32(h2 & 3u) - 1.5) * 0.004;
                rgb = select(base * d * grain, vec3<f32>(0.0), oled());
            } else {
                // Liquid fertiliser: wispy plume variation driven by cell variant.
                let h = hash_grain(vec2<i32>(i32(u32(p.x) >> 1u), p.y), v);
                let plume = 1.0 + (f32(h & 15u) - 7.5) * 0.008;
                rgb = base * d * plume;
            }
            // Crisp water-surface highlight where water meets air. Only cells near
            // the water surface can touch air above, so skip the neighbour read
            // everywhere else in the water column.
            if at.y > 0 && abs(f32(at.y) - view.surface_row) <= 8.0 && (!fine || quarter.y < 3)
                && !(oled() && style == STYLE_WATER)
            {
                let above_at = at + vec2<i32>(0, -1);
                let above = textureLoad(cells, above_at, 0);
                if i32(round(above.r * 255.0)) != mat && effective_style(above_at, style_of(above)) == STYLE_AIR {
                    let ripple = hash(vec2<i32>(p.x / 2, at.y)) & 3u;
                    let surface_tint = vec3<f32>(0.72, 0.90, 0.98);
                    if fine {
                        if quarter.y == 0 {
                            let k = select(0.32, 0.42, ripple == 0u);
                            rgb = mix(rgb, surface_tint, k);
                        } else if quarter.y == 1 {
                            let k = select(0.10, 0.16, ripple < 2u);
                            rgb = mix(rgb, surface_tint, k);
                        } else if quarter.y == 2 {
                            rgb = mix(rgb, surface_tint, 0.04);
                        }
                    } else {
                        if sub.y == 0 {
                            let k = select(0.24, 0.34, ripple == 0u);
                            rgb = mix(rgb, surface_tint, k);
                        } else {
                            rgb = mix(rgb, surface_tint, 0.06);
                        }
                    }
                }
            }
        }
        // Use a single call site for the ripple shader: SwiftShader inlines
        // the entire effect into every material branch that calls it.
        if water || air {
            rgb = surface_ripple(rgb, at, select(quarter, vec2<i32>(1, 1), flat), fine, air);
        }
        if flat {
            let band = depth_tag - select(SUBSTRATE_BAND_TAG, POWDER_BAND_TAG, depth_tag >= POWDER_BAND_TAG);
            if band > 0.0 {
                rgb = depth_cue(rgb, band);
            }
        } else if !air {
            rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        }
        return vec4<f32>(rgb, ground_opacity(style));
    }

    if has_ground_detail(style) {
        // Both grids resolve these looks outside the main ground shader.
        discard;
    }

    if style == STYLE_ROCK {
        let own = outline_of(t);
        if own != 0xffffu && !rigid_drawn(at, mat, own, quarter, fine) {
            return GROUND_HOLE;
        }
        // World-space faceted stone strata and fine mineral grain.
        let facet = hash(vec2<i32>((p.x + p.y / 2) / 3, (p.y - p.x / 4) / 3));
        let grain = hash(p);
        let cell_n = (f32((v >> 2u) & 3u) - 1.5) * 0.018;
        var k = 1.0 + (f32(facet & 7u) - 3.5) * 0.028 + (f32(grain & 7u) - 3.5) * 0.012 + cell_n;
        // Occasional dark micro-crack along a facet seam.
        if ((facet >> 4u) & 15u) == 0u && ((grain >> 3u) & 3u) == 0u {
            k = k * 0.86;
        }
        let rgb = clamp(base * stone_bevel(at, mat, own, quarter, fine, k), vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(rgb, 1.0);
    }

    if style == STYLE_BUBBLE {
        let same_u = style_at(at + vec2<i32>(0, -1)) == STYLE_BUBBLE;
        let same_d = style_at(at + vec2<i32>(0, 1)) == STYLE_BUBBLE;
        let same_l = style_at(at + vec2<i32>(-1, 0)) == STYLE_BUBBLE;
        let same_r = style_at(at + vec2<i32>(1, 0)) == STYLE_BUBBLE;
        let isolated = !same_u && !same_d && !same_l && !same_r;
        let bg = water_bg(at, quarter, fine);
        let wa = water_opacity();
        if isolated {
            if fine {
                let corner = (quarter.x == 0 || quarter.x == 3) && (quarter.y == 0 || quarter.y == 3);
                if corner {
                    return vec4<f32>(bg, wa);
                }
                if quarter.x == 1 && quarter.y == 1 {
                    return vec4<f32>(mix(base, vec3<f32>(1.0), 0.65), 1.0);
                }
                let rim = quarter.x == 0 || quarter.x == 3 || quarter.y == 0 || quarter.y == 3;
                if rim {
                    let lit = quarter.x == 0 || quarter.y == 0;
                    let fg = base * select(0.82, 1.05, lit);
                    let k = select(0.55, 0.80, lit);
                    let a = mix(wa, 1.0, k);
                    return vec4<f32>(mix(bg * wa, fg, k) / max(a, 1e-5), a);
                }
                // Translucent interior showing water behind.
                let a = mix(wa, 1.0, 0.35);
                return vec4<f32>(mix(bg * wa, base, 0.35) / max(a, 1e-5), a);
            } else {
                if sub.x == 0 && sub.y == 0 {
                    return vec4<f32>(mix(base, vec3<f32>(1.0), 0.55), 1.0);
                }
                if sub.x == 1 && sub.y == 1 {
                    let a = mix(wa, 1.0, 0.50);
                    return vec4<f32>(mix(bg * wa, base * 0.80, 0.50) / max(a, 1e-5), a);
                }
                let a = mix(wa, 1.0, 0.68);
                return vec4<f32>(mix(bg * wa, base, 0.68) / max(a, 1e-5), a);
            }
        }
        // Multi-cell bubble: round outer convex corners and add a glossy rim.
        if fine {
            let cut_tl = !same_u && !same_l && quarter.x == 0 && quarter.y == 0;
            let cut_tr = !same_u && !same_r && quarter.x == 3 && quarter.y == 0;
            let cut_bl = !same_d && !same_l && quarter.x == 0 && quarter.y == 3;
            let cut_br = !same_d && !same_r && quarter.x == 3 && quarter.y == 3;
            if cut_tl || cut_tr || cut_bl || cut_br {
                return vec4<f32>(bg, wa);
            }
            let top_rim = (!same_u && quarter.y == 0) || (!same_l && quarter.x == 0);
            let bot_rim = (!same_d && quarter.y == 3) || (!same_r && quarter.x == 3);
            if top_rim {
                return vec4<f32>(mix(base, vec3<f32>(1.0), 0.55), 1.0);
            }
            if bot_rim {
                let a = mix(wa, 1.0, 0.72);
                return vec4<f32>(mix(bg * wa, base * 0.84, 0.72) / max(a, 1e-5), a);
            }
            let a = mix(wa, 1.0, 0.72);
            return vec4<f32>(mix(bg * wa, base, 0.72) / max(a, 1e-5), a);
        }
        let top_rim = (!same_u && sub.y == 0) || (!same_l && sub.x == 0);
        let bot_rim = (!same_d && sub.y == 1) || (!same_r && sub.x == 1);
        if top_rim {
            return vec4<f32>(mix(base, vec3<f32>(1.0), 0.45), 1.0);
        }
        if bot_rim {
            let a = mix(wa, 1.0, 0.75);
            return vec4<f32>(mix(bg * wa, base * 0.85, 0.75) / max(a, 1e-5), a);
        }
        let a = mix(wa, 1.0, 0.78);
        return vec4<f32>(mix(bg * wa, base, 0.78) / max(a, 1e-5), a);
    }

    // Loose grains share one depth-cue call site for SwiftShader.
    var rgb: vec3<f32>;
    if is_substrate(style) {
        let open_up = is_open_fluid(at + vec2<i32>(0, -1), mat);
        let open_l = is_open_fluid(at + vec2<i32>(-1, 0), mat);
        let open_r = is_open_fluid(at + vec2<i32>(1, 0), mat);
        let q = select(sub, quarter, fine);
        let top_row = loose_top(open_up, open_l, open_r, at, quarter, fine);
        if q.y < top_row {
            return GROUND_HOLE;
        }
        let dir = view.light_dir.xy;
        if style == STYLE_SAND {
            let h = hash_grain(p, v);
            let r = h & 31u;

            // Multi-grain quartz palette: warm base, soft tan shadow, bright glint,
            // pale quartz sparkle and occasional dark mineral fleck.
            var k = 1.0;
            var tint = vec3<f32>(1.0);
            if r < 2u {
                k = 0.80;
                tint = vec3<f32>(0.95, 0.93, 0.90);
            } else if r < 9u {
                k = 0.91;
            } else if r < 15u {
                k = 1.08;
            } else if r < 18u {
                k = 1.13;
                tint = vec3<f32>(1.02, 1.02, 1.00);
            }
            // Subtle horizontal bedding strata.
            let band = (u32(p.y) >> 1u) & 3u;
            k = k * select(1.0, 0.975, band == 0u);
            // Top-edge water lighting along the actual exposed contour.
            if open_up {
                if fine {
                    let dy = quarter.y - top_row;
                    if dy == 0 {
                        k = k * (1.0 + 0.13 * dir.y);
                    } else if dy == 1 {
                        k = k * (1.0 + 0.04 * dir.y);
                    } else if quarter.y == 3 {
                        k = k * (1.0 - 0.05 * dir.y);
                    }
                } else {
                    k = k * select(1.0 - 0.04 * dir.y, 1.0 + 0.10 * dir.y, sub.y == top_row);
                }
            } else {
                k = k * 0.96;
            }
            if select(sub.x == 0, quarter.x == 0, fine) && open_l {
                k = k * (1.0 + 0.07 * dir.x);
            } else if select(sub.x == 1, quarter.x == 3, fine) && open_r {
                k = k * (1.0 - 0.07 * dir.x);
            }
            rgb = base * tint * k;
        } else {
            // Staggered dark rounded matte soil pellets (3x3 texels at 4x,
            // offset 2x2 at 2x): smaller than gravel pebbles, breaking the cell grid.
            var k: f32;
            if fine {
                let ry = p.y / 3;
                let shift = (ry & 1) + ((ry / 2) & 1);
                let sx = p.x + shift;
                let rx = sx / 3;
                let lx = sx - rx * 3;
                let ly = p.y - ry * 3;
                let ph = hash(vec2<i32>(rx, ry));
                let cell_n = (f32((v >> 3u) & 3u) - 1.5) * 0.02;
                k = 0.90 + f32(ph & 7u) * 0.028 + cell_n;
                if lx == 2 && ly == 2 {
                    k = k * 0.74;
                } else if lx == 0 && ly == 0 {
                    k = k * 1.15;
                } else if (lx == 1 && ly == 0) || (lx == 0 && ly == 1) {
                    k = k * 1.06;
                } else if lx == 2 || ly == 2 {
                    k = k * 0.85;
                }
                if open_up && quarter.y == top_row {
                    k = k * 1.15;
                }
            } else {
                let ry = p.y / 2;
                let sx = p.x + (ry & 1);
                let rx = sx / 2;
                let lx = sx - rx * 2;
                let ly = p.y - ry * 2;
                let ph = hash(vec2<i32>(rx, ry));
                let cell_n = (f32((v >> 3u) & 3u) - 1.5) * 0.02;
                k = 0.91 + f32(ph & 7u) * 0.026 + cell_n;
                let tl = lx == 0 && ly == 0;
                let br = lx == 1 && ly == 1;
                k = k * select(select(0.99, 0.82, br), 1.11, tl);
                if open_up && sub.y == top_row {
                    k = k * 1.11;
                }
            }
            if !open_up {
                k = k * 0.95;
            }
            rgb = base * k;
        }
    } else {
        let h = hash_grain(p, v);
        var k: f32;
        if style == STYLE_DETRITUS {
            let open_up = is_open_fluid(at + vec2<i32>(0, -1), mat);
            // Detritus trims only under water (in air it is a resting heap).
            if is_water(at + vec2<i32>(0, -1))
                && select(sub.y, quarter.y, fine) < loose_top_at(at, mat, open_up, quarter, fine) {
                return GROUND_HOLE;
            }
            k = 0.84 + f32((h >> 2u) & 7u) * 0.042 + select(0.0, 0.06, open_up && sub.y == 0);
        } else {
            // STYLE_DEFAULT: clean sub-cell grain with gentle top/bottom edge cues.
            k = 1.0 + (f32(h & 7u) - 3.5) * 0.015;
            if select(sub.y == 0, quarter.y == 0, fine) && is_open_fluid(at + vec2<i32>(0, -1), mat) {
                k = k * 1.07;
            } else if select(sub.y == 1, quarter.y == 3, fine) && is_open_fluid(at + vec2<i32>(0, 1), mat) {
                k = k * 0.93;
            }
        }
        rgb = base * k;
    }
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let band = depth_tag - select(SUBSTRATE_BAND_TAG, POWDER_BAND_TAG, depth_tag >= POWDER_BAND_TAG);
    if band > 0.0 {
        rgb = depth_cue(rgb, band);
    }
    return vec4<f32>(rgb, 1.0);
}

// A plant cell's band (D21), or the tagged band of terrain or loose powder.
fn band_at(at: vec2<i32>) -> f32 {
    return round(textureLoad(bands, at, 0).r * 255.0);
}

// Ground art can show substrate over a rigid cell or behind a plant. The
// physical grid and the red depth channel still drive plants and occlusion.
fn visual_ground_texel(physical: vec4<f32>, packed: vec4<f32>) -> vec4<f32> {
    return select(physical, vec4<f32>(packed.gb, 0.0, 0.0), packed.a > 0.0);
}

fn visual_ground_depth(packed: vec4<f32>) -> f32 {
    return round(select(packed.r, packed.a, packed.a > 0.0) * 255.0);
}

// Whether a thing in `band` is in front of the band being built in (always
// false with advanced building off: view.building.x is 0).
fn building_front(band: f32) -> bool {
    return band + 0.5 < view.building.x - 1.0;
}

// The opacity of a thing in `band` under advanced building: 1 unless it is in
// front of the active band, then the ghost opacity (0 when hidden).
fn building_fade(band: f32) -> f32 {
    return select(1.0, view.building.y, building_front(band));
}

fn is_substrate(style: i32) -> bool {
    return style >= STYLE_SAND && style <= STYLE_AQUASOIL;
}

// The opacity advanced building leaves terrain or banded loose powder.
fn terrain_fade(at: vec2<i32>, depth_tag: f32, t: vec4<f32>, quarter: vec2<i32>) -> f32 {
    if view.building.x < 0.5 {
        return 1.0;
    }
    let flags = material_flags(t);
    let style = flags & 127;
    if depth_tag >= POWDER_BAND_TAG {
        let fade = building_fade(depth_tag - POWDER_BAND_TAG);
        if fade < 1.0 && !powder_drawn(at, i32(round(t.r * 255.0)), style, quarter) {
            return 1.0;
        }
        return fade;
    }
    let rigid = (flags & 128) != 0;
    if !rigid && !is_substrate(style) {
        return 1.0;
    }
    let fade = building_fade(depth_tag - select(SUBSTRATE_BAND_TAG, RIGID_BAND_TAG, rigid));
    if fade < 1.0 && !rigid && view.scale >= 2.0
        && !substrate_drawn(at, i32(round(t.r * 255.0)), quarter) {
        return 1.0;
    }
    return fade;
}

// What shows in an empty cell at `at`: water below the surface, air above.
fn open_texel(at: vec2<i32>) -> vec4<f32> {
    let mat = max(select(view.plant_parts.w, view.plant_parts2.w, f32(at.y) < view.surface_row), 0.0);
    return vec4<f32>(mat / 255.0, 0.0, 0.0, 0.0);
}

// The cheap background of an empty cell: what faded terrain shows over
// (water at any height where `air_above` is false).
fn open_bg(at: vec2<i32>, quarter: vec2<i32>, air_above: bool) -> vec4<f32> {
    if air_above && f32(at.y) < view.surface_row {
        return vec4<f32>(air_bg(at, quarter, fine_scale()), air_opacity());
    }
    return vec4<f32>(water_bg(at, quarter, fine_scale()), water_opacity());
}

// Whether a plant cell or rigid body in `band` hides a sprite at `depth`.
fn occludes(band: f32, depth: f32) -> bool {
    return band + 0.5 < depth && !building_front(band);
}

// Plant art from another cell can extend over loose powder, just as it
// extends over water. A nearer, opaque grain covers the overlapping art.
fn powder_in_front_of(tag: f32, plant_band: f32) -> bool {
    return tag >= POWDER_BAND_TAG && occludes(tag - POWDER_BAND_TAG, plant_band);
}

fn powder_covers(at: vec2<i32>, texel: vec4<f32>, quarter: vec2<i32>) -> bool {
    return powder_drawn(at, i32(round(texel.r * 255.0)), style_of(texel), quarter);
}

// The band of the plant art `art` shows: epiphyte blades drawn behind the
// row sit further back and those in front further forward.
fn art_band(art: PlantArt) -> f32 {
    let layer = art.cover.x >> 2u;
    return band_at(art.src.at) + select(select(0.0, -1.0, layer == 2), 1.5, layer == 1);
}

// `rgb` seen through `depth` bands of water (D21): faded towards the haze
// and dimmed a little, more towards the back, unchanged at the front.
fn depth_cue(rgb: vec3<f32>, depth: f32) -> vec3<f32> {
    let t = clamp(depth / BACK_BAND, 0.0, 1.0);
    return mix(rgb, haze(), HAZE_MIX * t) * (1.0 - HAZE_DIM * t);
}

fn inside(at: vec2<i32>) -> bool {
    return all(at >= vec2<i32>(0)) && all(vec2<f32>(at) < view.grid);
}

// The plant part of a cell texel, or -1 if it isn't one.
fn part_of(t: vec4<f32>) -> i32 {
    let m = round(t.r * 255.0);
    if m == view.plant_parts.x {
        return PART_ROOT;
    }
    if m == view.plant_parts.y {
        return PART_STEM;
    }
    if m == view.plant_parts.z {
        return PART_LEAF;
    }
    if m == view.plant_parts2.x {
        return PART_RUNNER;
    }
    if m == view.plant_parts2.y {
        return PART_FLOAT;
    }
    if m == view.plant_parts2.z {
        return PART_RHIZOME;
    }
    return -1;
}

// Whether a plant part cell sways when optional sway is active (T6d):
// leaves and upper stems sway; roots, runners, rhizomes, floaters, crowns
// (pos 0) and mats (pos 0..3) stay anchored.
fn is_swaying_part(part: i32, t: vec4<f32>) -> bool {
    return part == PART_LEAF || (part == PART_STEM && position_of(t) >= 4);
}

// How far swaying plants lean at full lean, in cells, past the gentle
// wave's ±0.5.
const SWAY_LEAN: f32 = 1.25;

// Horizontal sway offset in cells: a smooth wave of grid position and sway
// phase (view.target_size.z, ±0.5 cell), leaned downstream by up to
// SWAY_LEAN cells by the current (`sway_lean_at`: built up from the floor,
// so tops above a jet stay bent). Stronger lean halves the wave, as the
// current holds the leaves; still water keeps the plain wave. Anchored
// lower stems (pos < 4) stay put.
fn sway_dx(grid_pos: vec2<f32>) -> f32 {
    let phase = view.target_size.z;
    let w = sin(phase * 1.6 + grid_pos.y * 0.14 + grid_pos.x * 0.05) * 0.65
        + sin(phase * 0.9 - grid_pos.y * 0.08 + grid_pos.x * 0.11) * 0.35;
    // Square-root response, so moderate currents still lean visibly.
    let l = clamp(sway_lean_at(grid_pos), -1.0, 1.0);
    let lean = sign(l) * sqrt(abs(l));
    return w * 0.5 * (1.0 - 0.5 * abs(lean)) + lean * SWAY_LEAN;
}

// A plant cell's part-local position (the variant's low 6 bits).
fn position_of(t: vec4<f32>) -> i32 {
    return i32(round(t.g * 255.0)) & 63;
}

// A plant cell's colour noise (the variant's top 2 bits) as a ramp step:
// mostly 0, sometimes one darker or lighter.
fn noise_step(t: vec4<f32>) -> i32 {
    let n = i32(round(t.g * 255.0)) >> 6u;
    return select(select(1, -1, n == 2), 0, n < 2);
}

// The neighbour at `at + d` if it is a part of the same plant as `me`:
// (part, position), or (-1, 0).
fn kin(at: vec2<i32>, d: vec2<i32>, me: vec4<f32>) -> vec2<i32> {
    let c = at + d;
    if !inside(c) {
        return vec2<i32>(-1, 0);
    }
    let t = textureLoad(cells, c, 0);
    let part = part_of(t);
    if part < 0 || any(abs(t.ba - me.ba) > vec2<f32>(0.5 / 255.0)) {
        return vec2<i32>(-1, 0);
    }
    return vec2<i32>(part, position_of(t));
}

// How many cells of the same plant as `me` follow on from `at` along `d`,
// up to 16 (`2 * MAX_BALL_RADIUS`), so for any valid ball species half the
// difference of the runs on opposite ways is its offset from the ball's
// centre. The loop breaks at the ball's rim, so a radius-4 marimo stops
// within 8 steps as before; only marimo cells pay this.
fn ball_run(at: vec2<i32>, d: vec2<i32>, me: vec4<f32>) -> i32 {
    var n = 0;
    for (var k = 1; k <= 16; k++) {
        if kin(at, d * k, me).x < 0 {
            break;
        }
        n = k;
    }
    return n;
}

// Whether the cell at `at` is water (what a mat's fringe frays into).
fn is_water(at: vec2<i32>) -> bool {
    return inside(at) && round(textureLoad(cells, at, 0).r * 255.0) == view.plant_parts.w;
}

// A static per-texel hash (texel coordinates in the grid's 2x or 4x texel space).
fn hash(p: vec2<i32>) -> u32 {
    var h = (u32(p.x) * 0x8da6b343u) ^ (u32(p.y) * 0xd8163841u);
    h = (h ^ (h >> 13u)) * 0x5bd1e995u;
    return h ^ (h >> 15u);
}

// Whether plant cell `me` is part of a stem plant's stalk or leaf (its leaf
// is one of the four stem shapes and its stem a stalk). Its empty texels show
// water even where the plant fills the cells around it: the gaps between
// leaf tiers aren't shaded.
fn stem_leaf_cell(me: vec4<f32>, part: i32) -> bool {
    if part != PART_LEAF && part != PART_STEM {
        return false;
    }
    let species = i32(round(plant_of(me).a * 255.0));
    let shapes = vec4<i32>(round(textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0) * 255.0));
    // So do a rosette ribbon's straps and a lotus's petioles and pads, thin
    // lines between which the water shows.
    if part == PART_LEAF && (shapes.x == LEAF_RIBBON || shapes.x == LEAF_LOTUS) {
        return true;
    }
    return shapes.x < LEAF_RIBBON && shapes.y < STEM_FUZZ;
}

// Use the rear grain in this cell when present. Otherwise look across,
// vertically, then diagonally for the first non-plant neighbour.
fn behind_cell(at: vec2<i32>, quarter: vec2<i32>) -> vec2<i32> {
    if textureLoad(bands, at, 0).a > 0.0 {
        return at;
    }
    let sub = quarter / 2;
    let d = sub * 2 - 1;
    let a = at + vec2<i32>(d.x, 0);
    if inside(a) && part_of(textureLoad(cells, a, 0)) < 0 {
        return a;
    }
    let b = at + vec2<i32>(0, d.y);
    if inside(b) && part_of(textureLoad(cells, b, 0)) < 0 {
        return b;
    }
    let c = at + d;
    if inside(c) && part_of(textureLoad(cells, c, 0)) < 0 {
        return c;
    }
    return vec2<i32>(-1, -1);
}

// Quarter-cell art is shown only when each texel covers whole screen pixels.
fn fine_scale() -> bool {
    return u32(view.scale) % 4u == 0u;
}

// A plant cell's colour (T6d), in band `band` (D21): its species' shape
// decides whether the texel is covered, and a shade from the part's ramp by
// position along the plant and within the shape; the plant's health tint
// multiplies it, and the depth cue fades it. Uncovered texels show what is
// behind. Scale 1 fills every texel. Alpha is 1 where the texel is
// covered, 0 where it shows what is behind (fs_sprite draws a creature
// there even when the plant cell is in front of it).
fn plant_texel(art: PlantArt, band: f32) -> vec4<f32> {
    let src = art.src;
    if is_leafy(src.part) {
        return leaf_texel(art, band);
    }
    return stem_texel(src.at, src.texel, src.part, src.quarter, band);
}

// The split grid's plant passes draw leafy and other parts separately, each
// reaching only its own shape code (fs_leaves, fs_stems).
fn leaf_texel(art: PlantArt, band: f32) -> vec4<f32> {
    let src = art.src;
    let plant = plant_of(src.texel);
    return plant_colour(plant, src.part, leaf_art_cover(art, plant), band);
}

fn leaf_art_cover(art: PlantArt, plant: vec4<f32>) -> vec2<i32> {
    if art.cover.x >= 0 {
        return art.cover;
    }
    let src = art.src;
    if src.part == PART_LEAF && carpet_species(plant) {
        return carpet_cover(src.at, src.texel, src.quarter, plant);
    }
    let species = i32(round(plant.a * 255.0));
    return leaf_cover(src, species, plant_shapes(species));
}

// A carpet leaf's art is drawn by its own split passes (`fs_carpets`,
// `fs_sprite_carpets`), so Chrome 68's SwiftShader doesn't compile it with
// the other leaf shapes.
fn carpet_species(plant: vec4<f32>) -> bool {
    let species = i32(round(plant.a * 255.0));
    return (i32(round(textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0).a * 255.0)) & CARPET_FLAG) != 0;
}

fn carpet_leaf(src: GridSource) -> bool {
    return src.part == PART_LEAF && carpet_species(plant_of(src.texel));
}

// Leaves without the carpets' art (the split grid's `fs_leaves`).
fn plain_leaf_texel(src: GridSource, band: f32) -> vec4<f32> {
    let plant = plant_of(src.texel);
    let species = i32(round(plant.a * 255.0));
    return plant_colour(plant, src.part, leaf_cover(src, species, plant_shapes(species)), band);
}

fn stem_texel(at: vec2<i32>, me: vec4<f32>, part: i32, quarter: vec2<i32>, band: f32) -> vec4<f32> {
    let plant = plant_of(me);
    return plant_colour(plant, part, stem_art_cover(at, me, part, quarter, plant), band);
}

// Whether the plant texel `plant_texel` etc. would give is opaque enough
// (alpha above 0.5) to hide a sprite behind it: its alpha alone (`plant_colour`'s
// opacity where covered), without the colour work, which costs Chromium 68's
// SwiftShader registers the sprite passes need.
fn texel_hides(plant: vec4<f32>, cover: vec2<i32>) -> bool {
    return (cover.x != 0 || view.scale < 2.0) && plant_opacity(plant.r) > 0.5;
}

// `texel_hides` for the plant art `art` (epiphyte art brings its own cover).
fn art_hides(art: PlantArt) -> bool {
    let src = art.src;
    let plant = plant_of(src.texel);
    if is_leafy(src.part) {
        return texel_hides(plant, leaf_art_cover(art, plant));
    }
    return texel_hides(plant, stem_art_cover(src.at, src.texel, src.part, src.quarter, plant));
}

fn stem_hides(at: vec2<i32>, me: vec4<f32>, part: i32, quarter: vec2<i32>) -> bool {
    let plant = plant_of(me);
    if part == PART_RHIZOME {
        // The epiphyte sprite pass handles rhizome art at scale 2 and up.
        return plant_opacity(plant.r) > 0.5;
    }
    return texel_hides(plant, stem_cover(at, me, part, quarter, plant));
}

// The plant texture's texel for plant cell `me`: health (r), colouration
// (g) and species id (a).
fn plant_of(me: vec4<f32>) -> vec4<f32> {
    return textureLoad(plant_tints, vec2<i32>(round(me.ba * 255.0)), 0);
}

// Leaves and floating leaves, drawn from the leaf ramp.
fn is_leafy(part: i32) -> bool {
    return part == PART_LEAF || part == PART_FLOAT;
}

// Whether a stem leaf's blade covers fine row `r` at place `a` along it (`t`:
// 0 at its stem end to 1 at its tip). Rows count from the leaf's own cell row:
// 0 to 3 are the four quarter rows of its row cells, -2 and -1 the lower two
// rows of an upper cell (the upper cell's top two rows stay empty, a gap
// before the next node's leaf), so a leaf with an upper cell is six rows
// thick at most.
fn blade_shape(shape: i32, a: i32, t: f32, rf: f32, hh: f32) -> bool {
    // A texel at scale 2 is two fine rows tall (`hh` 1, `rf` its centre), a
    // quarter at scale 4 one (`hh` 0.5).
    let fat = (hh - 0.5) * 0.5;
    let r = i32(floor(rf));
    if shape >= LEAF_WHORL {
        // A disc of fine leaf segments round the stem, seen from the side: an
        // ellipse as wide as the leaf is long and as tall as the cells give
        // (shape LEAF_WHORL: the rows of a node's cell and its upper cell;
        // one more: the node's cell alone), a solid rib through it and lacy
        // segments in it. A texel is two fine units; `a` counts from the stem's
        // side, a stem half-width from the disc's centre.
        let scale = select(1.0, 2.0, hh > 0.75);
        let tall = shape == LEAF_WHORL;
        let cy = select(1.5, 0.5, tall) ;
        let ry = select(2.3, 3.0, tall);
        let dx = (f32(a) + 0.5) * scale + 1.5;
        let reach = (f32(a) + 0.5) * scale / max(t, 0.05) + 1.5;
        let dy = rf - cy;
        if abs(dy) < hh * 0.99 {
            return true;
        }
        let inside = (dx / reach) * (dx / reach) + (dy / ry) * (dy / ry) <= 1.0;
        return inside && ((a + i32(floor(rf / scale))) & 1) == 0;
    }
    if shape == LEAF_FEATHER || shape == LEAF_FEATHER + 10 {
        // A fan on a short petiole that rises out from the stem: a half-disc of
        // thin filaments radiating from the petiole's end, up and out, water
        // between them (shape + 10: no upper cell, so a fan with fewer rows).
        let scale = select(1.0, 2.0, hh > 0.75);
        let low = shape != LEAF_FEATHER;
        let x = (f32(a) + 0.5) * scale;
        let span = x / max(t, 0.05);
        let ax = span * 0.3;
        let ay = select(1.0, 2.0, low);
        let petiole_y = 2.5 + (ay - 2.5) * min(x / ax, 1.0);
        if x <= ax && abs(rf - petiole_y) < hh * 0.75 + 0.15 {
            return true;
        }
        let reach = span - ax;
        let up_room = ay - select(-2.4, -0.4, low);
        let stretch = reach / max(up_room, 1.0);
        let dxr = x - ax;
        let upv = (ay - rf) * stretch;
        let r = sqrt(dxr * dxr + upv * upv);
        let th = atan2(upv, dxr);
        if r > reach || th < -0.35 || th > 2.0 || r < 0.5 {
            return false;
        }
        let k = round(th / 0.36);
        let off = r * abs(sin(th - k * 0.36));
        let tol = hh * 0.5 * (1.0 + (stretch - 1.0) * abs(sin(th)) * 0.5);
        return r < 2.5 * scale || off < tol;
    }
    if shape == LEAF_ROUND {
        // A short petiole into a full, blunt oval.
        let t0 = 0.14;
        if t < t0 {
            return abs(rf - 2.0) < hh;
        }
        let tb = (t - t0) / (1.0 - t0);
        let hw = 3.0 * sqrt(max(4.0 * tb * (1.0 - tb), 0.0));
        return abs(rf - 0.5) <= hw + 0.2 + fat || (abs(rf - 2.0) < hh && tb < 0.2);
    }
    // Lanceolate: a petiole, a blade widest at 42% of its length, swept up
    // to a pointed tip.
    let c = 2.2 - 2.7 * pow(t, 1.25);
    let hw = 3.0 * select(
        pow(max((1.0 - t) / 0.58, 0.0), 0.9),
        pow(t / 0.42, 0.7),
        t < 0.42,
    );
    return abs(rf - c) <= hw + 0.3 + fat;
}

// Whether the blade covers the texel `a` along a leaf of `span` texels (or
// quarters), at row `r`: a quarter row at scale 4, a texel row (two fine rows)
// at scale 2.
fn blade_px(shape: i32, a: i32, span: i32, r: i32, coarse: bool) -> bool {
    if a < 0 || a >= span {
        return false;
    }
    let t = (f32(a) + 0.5) / f32(span);
    if coarse {
        return blade_shape(shape, a, t, f32(2 * r) + 0.5, 1.0);
    }
    return blade_shape(shape, a, t, f32(r), 0.5);
}

// How far a blade's path is shifted sideways at this texel (in quarters of a
// cell, positive to the right) where the sim steps it a cell sideways: the
// step cell (the one whose next is beside it, not above it) and the cell it
// steps to share one row, and the blade's path runs diagonally across the
// pair, a texel a texel-row, instead of jogging a whole cell. Cells whose
// next (or previous) cell is beside them but past `limit` (a petiole's tip
// and the pad it spreads) don't step. `up`, `down`, `left` and `right` are
// the cell's `kin` neighbours (read once by the caller: every call site
// costs Chromium 68's SwiftShader its own registers).
fn lean_shift(
    pos: i32,
    quarter: vec2<i32>,
    limit: i32,
    up: vec2<i32>,
    down: vec2<i32>,
    left: vec2<i32>,
    right: vec2<i32>,
) -> f32 {
    let rises = up.x == PART_LEAF && up.y == pos + 1;
    let rose = down.x == PART_LEAF && down.y == pos - 1;
    // Texel rows up from the cell's bottom, plus one, in quarters.
    let fine = fine_scale();
    let climb = f32(select(2 - quarter.y / 2, 4 - quarter.y, fine)) * select(2.0, 1.0, fine);
    var shift = 0.0;
    if right.x == PART_LEAF && right.y == pos + 1 && pos < limit && !rises {
        shift = climb;
    } else if left.x == PART_LEAF && left.y == pos + 1 && pos < limit && !rises {
        shift = -climb;
    } else if left.x == PART_LEAF && left.y == pos - 1 && pos <= limit && !rose {
        shift = climb - 4.0;
    } else if right.x == PART_LEAF && right.y == pos - 1 && pos <= limit && !rose {
        shift = 4.0 - climb;
    }
    return shift;
}

// A sword or ribbon blade's texel (cover x: 1 or 0, shade y), drawn as a
// swept profile across the cell and a cell either side of it
// (`wing_source`): `quarter.x` is below 0 or above 3 for a wing texel. The
// profile is measured from the cell's centre in quarters (`dx`), shifted
// along a diagonal where the blade steps a cell sideways (`lean_shift`): a
// sword is a petiole flaring to a broad lanceolate blade with a pale midrib,
// lateral veins and a darker rim, pointed at its tip; a ribbon is a straight
// strap two quarters wide (a texel at scale 2), paler on its left, that
// arcs sideways only near its tip.
fn wide_blade_cover(
    at: vec2<i32>,
    me: vec4<f32>,
    quarter: vec2<i32>,
    shape: i32,
    len: f32,
    tip: bool,
    shift: f32,
    beside: vec2<i32>,
) -> vec2<i32> {
    let fine = fine_scale();
    let pos = position_of(me);
    let t = clamp(f32(pos) / max(len, 1.0), 0.0, 1.0);
    // The texel's centre across the cell (quarters from the cell's centre),
    // the width of a texel, and how far down the cell it is (0 top, 1 bottom).
    var dx = f32((quarter.x >> 1u) * 2) - 1.0;
    var px = 2.0;
    var row = f32(quarter.y / 2);
    if fine {
        dx = f32(quarter.x) - 1.5;
        px = 1.0;
        row = f32(quarter.y) / 3.0;
    }
    dx -= shift;
    let night = view.daylight.w;
    let noise = noise_step(me);
    let phase = f32(hash(vec2<i32>(at.x, i32(round(me.b * 255.0)))) & 255u) * (6.2831853 / 255.0);
    var half = 1.01;
    var step = 1;
    if shape == LEAF_SWORD {
        let hmax = clamp(3.2 + 0.07 * len, 3.6, 5.6) * (1.0 - 0.4 * night);
        let s = clamp((t - 0.14) / 0.86, 0.0, 1.0);
        let lance = pow(max(sin(3.1415927 * pow(s, 0.8)), 0.0), 0.8);
        if pos > 2 {
            half = max(hmax * lance, 1.01);
            if len < 20.0 {
                // A crinkled margin.
                half = max(half + 0.7 * sin(f32(pos) * 2.0 + phase), 1.01);
            }
        }
        if tip {
            if row < 0.5 {
                // A point: only the texel left of the midrib.
                half = 0.0;
            } else {
                half = min(half, 2.1);
            }
        }
        let covered = (tip && row < 0.5 && dx < 0.0 && dx > -px - 0.01) || abs(dx) < half;
        if !covered {
            return vec2<i32>(0, 0);
        }
        step = 1 + i32(round(t * 3.0)) + noise;
        let rim = abs(dx) > half - px - 0.01 && half > 2.5;
        let rib = dx < 0.0 && dx > -px - 0.01 && pos > 2;
        let vein = pos % 3 == 0 && abs(dx) > px + 0.01 && (row < 0.5) == (abs(dx) > 3.5 * px);
        step += select(0, 1, dx < 0.0) - select(0, 1, rim) + select(0, 2, rib) + select(0, 1, vein && !rib)
            + select(0, 1, tip);
        return vec2<i32>(1, step);
    }
    // Ribbon: straight, left of the cell's centre at scale 2 (so a texel
    // covers exactly its width) and centred at scale 4; over its last
    // quarter it arcs away from a blade beside it (or by chance), a little
    // further each row.
    let ahead = (f32(pos) + 1.0 - row) / max(len, 1.0);
    let bend_t = clamp((ahead - 0.78) / 0.22, 0.0, 1.0);
    var side = select(-1.0, 1.0, (hash(vec2<i32>(i32(round(me.b * 255.0)), 5)) & 1u) == 0u);
    if beside.y >= 0 && beside.x < 0 {
        side = -1.0;
    } else if beside.x >= 0 && beside.y < 0 {
        side = 1.0;
    }
    let centre = select(-1.0, 0.0, fine) + side * 2.5 * bend_t * bend_t;
    let d = dx - centre;
    if abs(d) >= half {
        return vec2<i32>(0, 0);
    }
    step = 1 + i32(round(t * 3.5)) + noise;
    step += select(0, 1, d < 0.01 && !(fine && d > 0.0)) + select(0, 1, tip);
    return vec2<i32>(1, step);
}

// A carpet leaf cell's texel (cover x: 1 or 0, shade y), from the pane
// sprite's look. Grass is a tuft of fine blades: a tall one, and a short one
// beside it that leans a texel out per cell, dark at the base and pale at the
// tips. Pads are a low mat of round leaves, lit on top and shaded beneath,
// on thin stalks. A cell is `n` texels square (2 at scale 2, 4 at scale 4):
// `c` and `r` are the texel's column and row from the top, `hq` its height
// in texels above the crown.
fn carpet_cover(at: vec2<i32>, me: vec4<f32>, quarter: vec2<i32>, plant: vec4<f32>) -> vec2<i32> {
    let species = i32(round(plant.a * 255.0));
    let pad = i32(round(textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0).x * 255.0)) == LEAF_PAD;
    let len = max(textureLoad(plant_species, vec2<i32>(SIZES_COLUMN, species), 0).z * 255.0, 1.0);
    let pos = position_of(me);
    let fine = fine_scale();
    let noise = noise_step(me);
    // The blade's tip: no cell of the plant follows it up or beside.
    let next = pos + 1;
    let up = kin(at, vec2<i32>(0, -1), me);
    let left = kin(at, vec2<i32>(-1, 0), me);
    let right = kin(at, vec2<i32>(1, 0), me);
    let tip = !((up.x == PART_LEAF && up.y == next) || (left.x == PART_LEAF && left.y == next)
        || (right.x == PART_LEAF && right.y == next));
    let n = select(2, 4, fine);
    let c = select(quarter.x / 2, quarter.x, fine);
    let r = select(quarter.y / 2, quarter.y, fine);
    let h = hash(vec2<i32>(at.x, 17));
    let a = i32(h & 1u);
    let night = view.daylight.w;
    if pad {
        // The mat's cells alternate sides: a pad over a stalk.
        let o = a;
        let stalk_c = select(1 - o, 1 + o, fine);
        var cover = 0;
        var step = noise;
        if tip {
            // The leaf's crown: lit, rounded, dark beneath.
            let lit = r == 0;
            if fine {
                cover = select(0, 1, (lit && c >= 1 && c <= 2) || r == 1 || r == 2);
                if r == 3 && c == stalk_c {
                    return vec2<i32>(3 + 4 * LAYER_BARE, 2);
                }
                step += select(select(4, 6, r == 1), 7, lit) + select(0, 1, r == 1 && c == 1 + o);
            } else {
                cover = 1;
                step += select(4, 7, lit);
            }
            if night >= 0.6 && c == n - 1 {
                cover = 0;
            }
        } else if fine {
            // Pads overlap down the mat: a lit rim, a body, a dark underside
            // and a gap where the stalk shows.
            if r == 3 {
                if c == stalk_c && view.scale >= 2.0 {
                    return vec2<i32>(3 + 4 * LAYER_BARE, 3);
                }
                cover = select(0, 1, (c + o) % 2 == 1);
                step += 2;
            } else {
                cover = select(0, 1, r >= 1 || (c >= 1 + o - 1 && c <= o + 2));
                step += select(select(5, 4, r == 1), 3, r == 2) + select(0, 1, r == 0);
            }
        } else {
            if r == 1 && c == stalk_c && view.scale >= 2.0 {
                return vec2<i32>(3 + 4 * LAYER_BARE, 3);
            }
            cover = select(0, 1, r == 0 || c == o);
            step += select(2, 5, r == 0);
        }
        return vec2<i32>(cover, step);
    }
    // Grass: a tall blade at `cc` and a short one at `cl`, which leans one
    // texel further out each cell (and leaves the cell after one or two).
    let cc = a + (n - 2) / 2;
    let cl = n - 1 - cc;
    let dir = select(-1, 1, cl > cc);
    let hq = pos * n + (n - 1 - r);
    let lean = cl + dir * max((hq - n) / n, 0);
    // The tall blade's top varies from column to column.
    let top = select(0, i32((h >> 2u) & 3u) % n, tip);
    let body = c == cc && r >= top;
    let splay = c == lean && night < 0.75 && (!tip || r > top);
    let base = pos == 1 && r >= n - 2 && (c == cc || c == cl);
    let t = f32(hq) / (len * f32(n));
    let end = tip && r == top;
    let step = 2 + i32(round(5.0 * t)) + noise + select(0, 1, end) - select(0, 1, splay && !body)
        - select(0, 2, base && !body);
    return vec2<i32>(select(0, 1, body || splay || base), step);
}

// Whether a leafy part's texel is covered (x: 1 or 0) and its ramp shade
// before clamping (y), from the species' leaf shape.
fn leaf_cover(src: GridSource, species: i32, shapes: vec4<i32>) -> vec2<i32> {
    let at = src.at;
    let me = src.texel;
    let part = src.part;
    let quarter = src.quarter;
    let sub = quarter / 2;
    let sizes = round(textureLoad(plant_species, vec2<i32>(SIZES_COLUMN, species), 0) * 255.0);
    let pos = position_of(me);
    let fine = fine_scale();
    let top = sub.y == 0;
    var covered = true;
    var step = noise_step(me);
    if part == PART_LEAF && shapes.x >= LEAF_RIBBON {
        // A rosette's or carpet's blade (T6c), growing up from the crown and
        // stepping sideways where it leans: lighter towards its tip.
        let up = kin(at, vec2<i32>(0, -1), me);
        let left = kin(at, vec2<i32>(-1, 0), me);
        let right = kin(at, vec2<i32>(1, 0), me);
        let next = pos + 1;
        let tip = !((up.x == PART_LEAF && up.y == next) || (left.x == PART_LEAF && left.y == next)
            || (right.x == PART_LEAF && right.y == next));
        step += 1 + i32(round(f32(pos) / max(sizes.z, 1.0) * 4.0)) + select(0, 1, top);
        let shape = shapes.x;
        // A rosette's (not an epiphyte's) sword, ribbon and lotus petiole
        // step diagonally where they lean a cell sideways (the petiole's
        // length is `sizes.x`; one shared call).
        let broad = shape == LEAF_RIBBON || (shape == LEAF_SWORD && shapes.w >= ROSETTE_FLAG);
        let down = kin(at, vec2<i32>(0, 1), me);
        var shift = 0.0;
        if broad || shape == LEAF_LOTUS {
            shift = lean_shift(pos, quarter, select(255, i32(sizes.x), shape == LEAF_LOTUS), up, down, left, right);
        }
        if broad {
            return wide_blade_cover(at, me, quarter, shape, sizes.z, tip, shift, vec2<i32>(left.x, right.x));
        }
        if shape == LEAF_PAD {
            // A short stalk to a round pad, its lower rim darker.
            if tip {
                covered = true;
                step += select(-1, 1, top);
            } else {
                covered = sub.x == 0;
                step -= 1;
            }
            if fine {
                if tip {
                    // A round pad: a lit crown and highlight, a dark rim
                    // below and the stalk's notch at the bottom.
                    let edge_x = quarter.x == 0 || quarter.x == 3;
                    let edge_y = quarter.y == 0 || quarter.y == 3;
                    covered = !(edge_x && edge_y) && !(quarter.y == 3 && quarter.x == 2);
                    step += select(0, 1, all(quarter == vec2<i32>(1, 1)))
                        - select(0, 1, quarter.y == 3)
                        - select(0, 1, quarter.x == 3);
                } else {
                    // A thread-thin stalk.
                    covered = quarter.x == 1;
                }
            }
        } else if shape == LEAF_LOTUS {
            // A thin petiole up to a broad leaf pad spread sideways from its
            // tip (sizes.x is the petiole length, sizes.w the pad width;
            // pad cells sit past the length, a narrower upper row at
            // length + width + 1): green mottled with maroon blotches, lit
            // along its upper edge, darker beneath, rounded at its ends.
            let len = i32(sizes.x);
            let pad_l = left.x >= 0 && left.y > len;
            let pad_r = right.x >= 0 && right.y > len;
            let pad_u = up.x >= 0 && up.y > len;
            if pos > len || pad_l || pad_r || pad_u {
                let upper = pos == len + i32(sizes.w) + 1;
                let open_l = left.x < 0;
                let open_r = right.x < 0;
                let open_u = up.x < 0;
                let open_d = down.x < 0;
                let blotch = (hash(at * 2 + sub) & 7u) < 2u || (hash(at) & 7u) == 0u;
                let corner = (top && open_u) || (!top && open_d && !upper);
                covered = !(corner && ((open_l && sub.x == 0) || (open_r && sub.x == 1)));
                step = 5 + select(0, 1, top && open_u) - select(0, 1, !top && open_d)
                    + noise_step(me);
                if blotch {
                    step = 1 + i32(hash(at * 2 + sub) >> 9u) % 2;
                }
                if fine {
                    // Quarter detail: rounded ends, a lit rim along the
                    // top and a dark rim under the lower row.
                    let end = (open_l && (quarter.x == 0)) || (open_r && (quarter.x == 3));
                    let rim_u = open_u && quarter.y == 0;
                    let rim_d = open_d && quarter.y == 3;
                    covered = !(end && (rim_u || rim_d));
                    step = 5 + select(0, 2, rim_u) - select(0, 2, rim_d) + noise_step(me);
                    if blotch {
                        step = 1 + i32(rim_u) + i32(hash(at) >> 9u) % 2;
                    }
                }
            } else {
                // The petiole: a thin bronze stalk (a texel at scale 2, two
                // quarters at scale 4, drawn from the stem ramp so the
                // colouration leaves it brown), shifted along a diagonal
                // where it steps a cell sideways (`lean_shift`).
                let c = select(-1.0, 0.0, fine) + shift;
                let dx = select(f32((quarter.x >> 1u) * 2) - 1.0, f32(quarter.x) - 1.5, fine);
                let along = i32(round(f32(pos) / max(sizes.x, 1.0) * 3.0));
                return vec2<i32>(select(0, 3 + 4 * LAYER_BARE, abs(dx - c) < 1.01), 1 + along + select(0, 1, dx < c));
            }
        } else if shape == LEAF_SWORD {
            // Java fern at the single-pixel scales, where only the shade
            // matters (the epiphyte pass draws it from scale 2 up, a rosette's
            // sword is `wide_blade_cover`): a narrow stalk, then a broad blade
            // with a pale midrib, tapering to a point.
            if pos <= 2 && !tip {
                covered = sub.x == 0;
                step -= 1;
            } else if tip {
                covered = !top || sub.x == 0;
            } else {
                step += select(-1, 1, sub.x == 0);
            }
        }
        // Night folding on carpet and epiphyte blades (T6d; a rosette's sword
        // narrows in wide_blade_cover): broad blades and pads tuck narrower at
        // night (view.daylight.w: 0 day, 1 night).
        let night = view.daylight.w;
        if night > 0.01 {
            if fine {
                if shape == LEAF_PAD && night >= 0.6 && tip && (quarter.x == 3 || quarter.y == 3) {
                    covered = false;
                }
            } else {
                if shape == LEAF_SWORD && night >= 0.75 && pos > 2 && sub.x == 1 {
                    covered = false;
                } else if shape == LEAF_PAD && night >= 0.75 && tip && sub.x == 1 && !top {
                    covered = false;
                }
            }
        }
    } else if part == PART_FLOAT {
        // A floating leaf (T6c part 2) lying on the water line, lit on top,
        // rounded where the row of leaves ends.
        // A tiger lotus type's floating pad joins its petiole's tip.
        let lotus = shapes.x == LEAF_LOTUS;
        let kl = kin(at, vec2<i32>(-1, 0), me).x;
        let kr = kin(at, vec2<i32>(1, 0), me).x;
        let left = kl == PART_FLOAT || (lotus && kl >= 0);
        let right = kr == PART_FLOAT || (lotus && kr >= 0);
        let end = select(!right, !left, sub.x == 0);
        let disc = shapes.x == LEAF_DISC || lotus;
        step += 2 + select(-1, 1, top) + select(0, 1, (hash(at) & 3u) == 0u);
        if lotus {
            // Green, mottled maroon.
            step = select(4, 6, top);
        }
        if disc {
            // A round pad over a dark, spongy underside.
            covered = !(top && end);
            step -= select(0, 2, !top);
        } else {
            // A small flat frond, its lower edge rounded at the ends.
            covered = top || !end;
        }
        if fine {
            let edge = (quarter.x == 0 && !left) || (quarter.x == 3 && !right);
            if disc {
                // A glossy pad: a lit rim, a pale vein, a dark spongy
                // underside, rounded at both ends.
                covered = !(edge && (quarter.y == 0 || quarter.y == 3));
                step = step + select(0, 1, quarter.y == 0) - select(0, 3, quarter.y == 3)
                    + select(0, 2, quarter.y == 1 && quarter.x == 1 && !lotus);
            } else {
                // A flat oval frond three quarters thick, tapered at its
                // ends, the water showing under it but for the root's
                // stalk.
                let stalk = quarter.y == 3 && (quarter.x == 1 || quarter.x == 2)
                    && kin(at, vec2<i32>(0, 1), me).x == PART_ROOT;
                covered = (quarter.y <= 2 && !(edge && quarter.y != 1)) || stalk;
                step += select(0, 1, quarter.y == 0) - select(0, 1, quarter.y == 2) - select(0, 2, stalk);
            }
        }
        if lotus && ((hash(at * 2 + sub) & 7u) < 2u || (hash(at) & 7u) == 0u) {
            step = 1 + i32(top) + i32(hash(at) >> 9u) % 2;
        }
    } else {
        let left = kin(at, vec2<i32>(-1, 0), me);
        let right = kin(at, vec2<i32>(1, 0), me);
        // Leaves grow sideways from a stem node; the side it grows from
        // holds the stem or this leaf's previous cell.
        // A broad leaf's widest cells carry a second one stacked above them
        // (an upper cell, at LEAF_UPPER plus the position of the cell under
        // it): the blade two cells thick, filling the row above the node.
        let upper = pos >= LEAF_UPPER;
        let p = select(pos, pos - LEAF_UPPER, upper);
        let from_left = select(
            left.x == PART_STEM || (left.x == PART_LEAF && left.y == pos - 1),
            // (an upper cell finds its stem through the row cell under it: a
            // leaning shoot's stem is a cell off in its own row)
            kin(at, vec2<i32>(-p, 1), me).x == PART_STEM,
            upper,
        );
        let dir = select(-1, 1, from_left);
        let outer = select(left, right, from_left);
        let tip = !(outer.x == PART_LEAF && outer.y == pos + 1);
        let base = p <= 1;
        // 0: the texel nearer the stem, 1: the outer one.
        let u = select(1 - sub.x, sub.x, from_left);
        let above = kin(at, vec2<i32>(0, -1), me);
        let has_up = above.x == PART_LEAF && above.y == pos + LEAF_UPPER;
        // Higher leaves are newer: lighter (or redder, by the ramp), and
        // each blade lightens towards its tip and its upper edge.
        let node = kin(at, vec2<i32>(-dir * p, select(0, 1, upper)), me);
        let h = select(0.5, f32(node.y) / max(sizes.x, 1.0), node.x == PART_STEM);
        // The leaf's length as grown, counted along its row (an upper cell's
        // is the row cell's under it): leaves shorten towards the stem's tip,
        // and the blade is drawn whole at whatever length it has reached.
        var leaf_len = p;
        for (var k = 1; k <= 4; k++) {
            let next = kin(at + vec2<i32>(dir * k, select(0, 1, upper)), vec2<i32>(0), me);
            if next.x != PART_LEAF || next.y != p + k {
                break;
            }
            leaf_len = p + k;
        }
        // At the nodes whose pair is turned to the viewer (the narrow ones; the
        // front leaf is drawn over their stem) the side leaves are seen at an
        // angle: a texel shorter.
        let turned = shapes.w == 0 && node.x == PART_STEM && (node.y / max(i32(sizes.w), 1)) % 2 == 0;
        step += 1 + i32(round(h * 5.0)) + select(0, 1, top) + select(0, 1, tip && u == 1)
            + ((p - 1) * 2 + u) / 3 + select(0, 2, upper);
        let shape = shapes.x;
        if shape == LEAF_NEEDLE {
            // One texel thick, rising from the stem to the tip.
            let rising = (u == 0 && !top) || (u == 1 && top);
            if base && !tip {
                covered = !top;
            } else if tip && !base {
                covered = top;
            } else {
                covered = rising;
            }
            if fine {
                // A slim needle rising a quarter-cell at a time from the
                // node to its tip, lit above, with a darker underside short of the tip.
                let along = (pos - 1) * 4 + select(3 - quarter.x, quarter.x, from_left);
                let span = 4 * leaf_len;
                let line = 3 - along * 4 / span;
                let under = quarter.y == line + 1 && along > 0 && along < span - 2;
                covered = quarter.y == line || under;
                step += select(0, 1, quarter.y == line) - select(0, 2, under);
            }
        } else {
            // A round, feathered or lanceolate blade, drawn from its
            // profile. Its reach is in texel (half-cell) steps from its
            // depth below the stem's tip, so the outline narrows smoothly
            // though the cells step: the outer cell is a texel short.
            var tipw = 2;
            if p == leaf_len {
                // The outer cell is a full cell only once the stem reaches
                // `dstar` cells above the node (see `StemForm::leaf_taper`:
                // the leaf's reach in texels is round(2 L d / half) at depth d
                // below the tip, to `half` the stem's height): one cell to
                // look at, up the column. (A leaning shoot's column bends, so
                // its first nodes read a texel short; a bare leaf block with no
                // positions is a full cell.)
                let half = max(i32(sizes.x) / 2, 1);
                let l = max(i32(sizes.z), 1);
                let dstar = (2 * half * (2 * leaf_len + select(0, 1, turned)) - half + 4 * l - 1) / (4 * l);
                let node_at = at + vec2<i32>(-dir * p, select(0, 1, upper));
                let full = dstar <= half && kin(node_at + vec2<i32>(0, -dstar), vec2<i32>(0), me).x == PART_STEM;
                tipw = select(1, 2, full || leaf_len < 1);
            }
            let coarse = !fine;
            let cell_w = select(2, 4, fine);
            let a_in = select(u, select(3 - quarter.x, quarter.x, from_left), fine);
            let a = (max(p, 1) - 1) * cell_w + a_in;
            let span = (leaf_len - 1) * cell_w + tipw * select(1, 2, fine);
            let row = select(sub.y, quarter.y, fine);
            let r = select(row, row - select(2, 4, fine), upper);
            let first_row = select(-1, -2, fine);
            let last_row = select(1, 3, fine);
            let bshape = select(
                select(shape, shape + 10, shape == LEAF_FEATHER && !(has_up || upper)),
                LEAF_WHORL + select(1, 0, has_up || upper),
                shape == LEAF_FEATHER && shapes.w == 1,
            );
            covered = blade_px(bshape, a, span, r, coarse);
            if node.x != PART_STEM {
                // A leaf with no stem under it (its plant was cut, or a bare
                // leaf block) is a plain blade.
                covered = true;
            }
            let above = (r >= 1 || ((has_up || upper) && r - 1 >= first_row)) && blade_px(bshape, a, span, r - 1, coarse);
            let below = r + 1 <= last_row && blade_px(bshape, a, span, r + 1, coarse);
            let t = (f32(a) + 0.5) / f32(span);
            step = i32(round(h * 4.0)) + i32(t * 3.0) + select(0, 1, !above) - select(0, 1, !below)
                + select(0, 1, upper) + select(0, 1, shape == LEAF_FEATHER) + noise_step(me);
        }
        // Night folding on stem leaves (T6d): leaves tuck inward toward the
        // stem and fold upward as darkness rises (view.daylight.w: 0 day, 1 night).
        let night = view.daylight.w;
        if night > 0.01 {
            if upper && night >= 0.5 {
                // The upper half of a broad leaf folds flat first.
                covered = false;
            }
            if fine {
                let x = select(3 - quarter.x, quarter.x, from_left);
                let along = (p - 1) * 4 + x;
                let span = leaf_len * 4;
                if tip && !base {
                    let tuck = i32(round(night * 2.0));
                    if x >= 4 - tuck {
                        covered = false;
                    }
                } else if tip && base && night >= 0.75 && x == 3 {
                    covered = false;
                }
                if quarter.y == 3 && night >= 0.5 && along >= 2 {
                    covered = false;
                }
                if quarter.y == 2 && night >= 0.8 && along >= span / 2 {
                    covered = false;
                }
            } else {
                if tip && !base {
                    if (night >= 0.75 && u == 1) || (night >= 0.5 && u == 1 && !top) {
                        covered = false;
                    }
                } else if night >= 0.75 && u == 1 && !top {
                    covered = false;
                }
            }
        }
    }
    return vec2<i32>(select(0, 1, covered), step);
}

// A creeping rhizome hugging rock or wood, stout for Anubias and slender for
// Java fern, its small grips in shadow: whether texel `quarter` of cell `at`
// is covered (x, 0 or 1) and its shade step (y). Shared by `stem_art_cover` and
// the epiphyte sprite pass, which hides creatures behind it.
fn rhizome_cover(at: vec2<i32>, me: vec4<f32>, quarter: vec2<i32>, thick: bool) -> vec2<i32> {
    let sub = quarter / 2;
    let top = sub.y == 0;
    let up = kin(at, vec2<i32>(0, -1), me).x >= 0;
    let down = kin(at, vec2<i32>(0, 1), me).x == PART_RHIZOME;
    let left = kin(at, vec2<i32>(-1, 0), me).x == PART_RHIZOME;
    let right = kin(at, vec2<i32>(1, 0), me).x == PART_RHIZOME;
    let end_l = !left && !up && !down;
    let end_r = !right && !up && !down;
    let end = (end_l && sub.x == 0) || (end_r && sub.x == 1);
    var covered = (top || thick || down) && !(end && top && thick);
    var step = 2 + i32(top) + i32(up);
    if fine_scale() {
        let rootlet = !down && ((hash(at) & 3u) == 0u) && quarter.y == 3 && quarter.x == 1;
        let body = (quarter.y >= 1 && quarter.y <= select(2, 3, thick))
            || (up && quarter.y == 0 && (quarter.x == 1 || quarter.x == 2))
            || (down && quarter.y == 3 && (quarter.x == 1 || quarter.x == 2));
        covered = body || rootlet;
        step += i32(quarter.y == 1) - select(0, 3, rootlet);
    }
    return vec2<i32>(i32(covered), step);
}

fn rhizome_art_cover(at: vec2<i32>, me: vec4<f32>, quarter: vec2<i32>, plant: vec4<f32>) -> vec2<i32> {
    let species = i32(round(plant.a * 255.0));
    let thick = plant_shapes(species).y == STEM_THICK;
    return rhizome_cover(at, me, quarter, thick);
}

fn stem_art_cover(at: vec2<i32>, me: vec4<f32>, part: i32, quarter: vec2<i32>, plant: vec4<f32>) -> vec2<i32> {
    if part == PART_RHIZOME {
        return rhizome_art_cover(at, me, quarter, plant);
    }
    return stem_cover(at, me, part, quarter, plant);
}

// Whether a stem's, runner's or root's texel is covered (x: 1 or 0) and
// its ramp shade before clamping (y), as leaf_cover.
fn stem_cover(at: vec2<i32>, me: vec4<f32>, part: i32, quarter: vec2<i32>, plant: vec4<f32>) -> vec2<i32> {
    let sub = quarter / 2;
    let species = i32(round(plant.a * 255.0));
    let shapes = vec4<i32>(round(textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0) * 255.0));
    let sizes = round(textureLoad(plant_species, vec2<i32>(SIZES_COLUMN, species), 0) * 255.0);
    let pos = position_of(me);
    let fine = fine_scale();
    let top = sub.y == 0;
    var covered = true;
    var bud = false;
    var step = noise_step(me);
    if part == PART_RUNNER {
        // A stolon along the top of its cell, joining runner cells above or
        // below where it climbs or drops, lighter where it pokes out.
        let up = kin(at, vec2<i32>(0, -1), me).x == PART_RUNNER;
        let down = kin(at, vec2<i32>(0, 1), me).x == PART_RUNNER;
        covered = top || (sub.x == 0 && (up || down));
        step += 2 + select(0, 1, is_water(at + vec2<i32>(0, -1)));
        if fine {
            // A rounded stolon, lit along its top, dropping a thin link to
            // the runner below; every few cells a node puts out a root hair.
            let hair = !down && (hash(at) & 3u) == 0u && quarter.x == 2 && quarter.y == 2;
            covered = quarter.y <= 1 || (quarter.x == 1 && down) || hair;
            step += select(0, 1, quarter.y == 0) - select(0, 2, hair);
        }
        if (shapes.w & CARPET_FLAG) != 0 {
            // A carpet's runner is pale like its pane sprite's (the root
            // ramp, `plant_colour`), not the leaf-green stem's.
            return vec2<i32>(select(0, 1 + 4 * LAYER_BARE, covered || view.scale < 2.0), 5 + step - noise_step(me));
        }
    } else if part == PART_STEM {
        let shape = shapes.y;
        if shape == STEM_FUZZ || shape == STEM_FROND {
            // A mat: texels facing water fray, and growing tips are lighter.
            let d = sub * 2 - 1;
            let water_x = is_water(at + vec2<i32>(d.x, 0));
            let water_y = is_water(at + vec2<i32>(0, d.y));
            let exposed = water_x || water_y;
            var h = hash(at * 2 + sub);
            // How far into the cell a quarter lies from the water it faces
            // (0 outermost, 1 next; 2 when not exposed).
            let depth_x = select(2, select(3 - quarter.x, quarter.x, d.x < 0), water_x);
            let depth_y = select(2, select(3 - quarter.y, quarter.y, d.y < 0), water_y);
            let depth = min(depth_x, depth_y);
            if fine {
                h = hash(at * 4 + quarter);
            }
            if shape == STEM_FUZZ {
                covered = !exposed || (h & 7u) < 5u;
                step = 1 + i32((h >> 3u) % 4u) + select(0, 3, exposed);
                if fine {
                    // Tangled strands thin out towards the water: sparse
                    // lit wisps on the outer quarter, denser just inside.
                    let keep = select(select(8u, 6u, depth == 1), 4u, depth == 0);
                    covered = (h & 7u) < keep;
                    step = 2 + i32((h >> 3u) % 4u) + select(0, 3, depth < 2) + select(0, 1, depth == 0);
                }
            } else {
                // Layered fronds: exposed edges break into regular tiers (a
                // gap every third texel along the edge), each tier's first
                // texel the lightest, over a dark inner row, where java moss's
                // fuzz frays at random.
                let t = at * 2 + sub;
                let k = select(t.x, t.y, water_x && !water_y) % 3;
                covered = !exposed || k != 2;
                step = i32((h >> 3u) & 1u) + select(0, 3, exposed) + select(0, 3, exposed && k == 0);
                if fine {
                    // Tiered fronds: along the edge each four-quarter tier
                    // tapers to a pale tip on the outer quarter, with a gap
                    // between tiers; inside, side branches angle off a
                    // darker axis.
                    let f = at * 4 + quarter;
                    let m = select(f.x, f.y, water_x && !water_y) % 4;
                    covered = select(select(true, m != 3, depth == 1), m == 1, depth == 0);
                    let branch = (f.x + f.y) % 4 == 0;
                    step = i32((h >> 3u) & 1u) + select(0, 3, depth < 2) + select(0, 3, depth == 0)
                        + select(0, 2, depth == 2 && branch) + select(0, 2, depth == 1 && m == 0);
                }
            }
        } else if shape == STEM_VELVET {
            // A ball (marimo): a dense velvet pile shaded as a sphere lit
            // from above and a little to the left, by how far the ball
            // runs on each way from the cell, its rim softly fuzzed and its
            // corners rounded where it meets the water.
            let du = ball_run(at, vec2<i32>(0, -1), me);
            let dd = ball_run(at, vec2<i32>(0, 1), me);
            let dl = ball_run(at, vec2<i32>(-1, 0), me);
            let dr = ball_run(at, vec2<i32>(1, 0), me);
            let open_u = du == 0;
            let open_d = dd == 0;
            let open_l = dl == 0;
            let open_r = dr == 0;
            let rim = (top && open_u) || (!top && open_d) || (sub.x == 0 && open_l)
                || (sub.x == 1 && open_r);
            // The sphere's lighting only looks 3 cells out, as tuned.
            let du3 = min(du, 3);
            let dd3 = min(dd, 3);
            let dl3 = min(dl, 3);
            let dr3 = min(dr, 3);
            // The pile (grain, rim tufts and the cell-scale mottling) is
            // fixed to the ball and turns with its roll angle, clockwise as
            // it rolls right; the lighting stays put.
            let centre_off = vec2<f32>(f32(dl - dr), f32(du - dd)) * 0.5;
            let angle = plant.b * (255.0 / 256.0) * 6.2831853;
            let ca = cos(angle);
            let sa = sin(angle);
            let pid = i32(round(me.b * 255.0)) + i32(round(me.a * 255.0)) * 256;
            let seed_off = vec2<i32>(pid * 17, pid * 31);
            let sub_p = centre_off + (vec2<f32>(sub) - 0.5) * 0.5;
            let sub_local = vec2<f32>(sub_p.x * ca + sub_p.y * sa, -sub_p.x * sa + sub_p.y * ca);
            var h = hash(vec2<i32>(floor(sub_local * 2.0 + 32.0)) + seed_off);
            var mottle_h = hash(vec2<i32>(floor(sub_local + 16.0)) + seed_off);
            var mottle_n = (mottle_h >> 5u) & 3u;
            var mottle = select(select(1, -1, mottle_n == 2u), 0, mottle_n < 2u);
            let lit = 3.6 + f32(dd3 - du3) * 0.75 + f32(dr3 - dl3) * 0.3
                - select(0.0, 0.6, min(dl, dr) == 0);
            step = i32(round(lit + select(-0.3, 0.3, top) + select(-0.15, 0.15, sub.x == 0)))
                + i32((h >> 3u) & 1u) - 1 + mottle;
            // Corners open on both sides are rounded off.
            let corner = select(open_d, open_u, top) && select(open_r, open_l, sub.x == 0);
            covered = (!rim || (h & 3u) != 0u) && !corner;
            if fine {
                // Fine pile: the outer quarter facing the water is a
                // sparse fringe of lit tufts; the corners round off.
                let fine_p = centre_off + (vec2<f32>(quarter) - 1.5) * 0.25;
                let fine_local = vec2<f32>(fine_p.x * ca + fine_p.y * sa, -fine_p.x * sa + fine_p.y * ca);
                h = hash(vec2<i32>(floor(fine_local * 4.0 + 64.0)) + seed_off);
                mottle_h = hash(vec2<i32>(floor(fine_local + 16.0)) + seed_off);
                mottle_n = (mottle_h >> 5u) & 3u;
                mottle = select(select(1, -1, mottle_n == 2u), 0, mottle_n < 2u);
                let fringe = (quarter.y == 0 && open_u) || (quarter.y == 3 && open_d)
                    || (quarter.x == 0 && open_l) || (quarter.x == 3 && open_r);
                let cx = select(select(-1, 3, open_r), 0, open_l);
                let cy = select(select(-1, 3, open_d), 0, open_u);
                let near = abs(quarter.x - cx) + abs(quarter.y - cy) <= 1 && cx >= 0 && cy >= 0;
                covered = (!fringe || (h & 3u) == 0u) && !near;
                let q = vec2<f32>(quarter) - 1.5;
                step = i32(round(lit - q.y * 0.25 - q.x * 0.1)) + i32((h >> 3u) & 1u) - 1
                    + mottle + select(0, 1, fringe);
            }
        } else {
            let left = kin(at, vec2<i32>(-1, 0), me);
            let right = kin(at, vec2<i32>(1, 0), me);
            let up_stem = kin(at, vec2<i32>(0, -1), me).x == PART_STEM;
            let down_stem = kin(at, vec2<i32>(0, 1), me).x == PART_STEM;
            let horiz = (left.x == PART_STEM || right.x == PART_STEM) && !up_stem && !down_stem;
            // A node: a leaf's first cell beside it that grows from this cell
            // (not the end of another stem's leaf).
            let node = (left.x == PART_LEAF && left.y == 1 && kin(at, vec2<i32>(-2, 0), me).x != PART_STEM)
                || (right.x == PART_LEAF && right.y == 1 && kin(at, vec2<i32>(2, 0), me).x != PART_STEM);
            // A side shoot's stalk leans a column every two rows: cells that
            // stepped out diagonally (d) alternate with cells that rose
            // straight to the next step (v), and the stalk is drawn on a
            // slope through them.
            let ul = kin(at, vec2<i32>(-1, -1), me).x == PART_STEM;
            let ur = kin(at, vec2<i32>(1, -1), me).x == PART_STEM;
            let dl = kin(at, vec2<i32>(-1, 1), me).x == PART_STEM;
            let dr = kin(at, vec2<i32>(1, 1), me).x == PART_STEM;
            let slope_v = down_stem && !up_stem && (ul || ur);
            let slope_d = !down_stem && !horiz && (dl || dr);
            let flip = select(dr, ul, slope_v);
            let tip = !up_stem && !ul && !ur && (!horiz || (left.x == PART_STEM && right.x != PART_STEM) || (right.x == PART_STEM && left.x != PART_STEM));
            step += 1 + i32(round(f32(pos) / max(sizes.x, 1.0) * 5.0)) - select(0, 1, node) + select(0, 2, tip);
            if slope_v || slope_d {
                // A d cell's stalk hugs its inner side, a v cell's its outer
                // (one texel across the cell, or a quarter every other row);
                // the ends meet diagonally at the cell edges.
                if fine {
                    let qx = select(quarter.x, 3 - quarter.x, flip);
                    let low = (3 - quarter.y) / 2 + select(0, 2, slope_v);
                    covered = qx >= low && qx <= low + 1;
                    step += select(0, 1, quarter.y < 2);
                } else {
                    covered = select(sub.x, 1 - sub.x, flip) == select(0, 1, slope_v);
                }
            } else if shape == STEM_THICK {
                if horiz {
                    if fine {
                        let shoulder = tip && (quarter.y == 0 || quarter.y == 3)
                            && ((left.x == PART_STEM && quarter.x == 3)
                                || (right.x == PART_STEM && quarter.x == 0));
                        covered = !shoulder;
                        step += select(0, 1, quarter.y == 1) - select(0, 1, quarter.y == 3);
                    } else {
                        step -= select(0, 1, !top);
                    }
                } else if fine {
                    // A round stem, brightest left of centre and darkest on
                    // the right, a dark joint line at each node and a
                    // rounded growing tip.
                    let shoulder = tip && quarter.y == 0 && (quarter.x == 0 || quarter.x == 3);
                    covered = !shoulder;
                    step += select(0, 1, quarter.x == 1) - select(0, 1, quarter.x == 3)
                        - select(0, 1, node && quarter.y == 3);
                } else {
                    step -= select(0, 1, sub.x == 1);
                }
            } else if horiz {
                // Horizontal branch arm or surface-trailing stem.
                covered = top;
                if fine {
                    covered = quarter.y == 1 || quarter.y == 2;
                    step += select(-1, 2, quarter.y == 1);
                }
            } else {
                // Stalk: one texel wide, full at nodes and the growing tip,
                // reaching out to a side shoot's stub.
                // A side shoot leaves a node on the diagonal: the node's
                // top corner on that side joins its first cell.
                let stub_r = ur && right.x != PART_STEM && !horiz;
                let stub_l = ul && left.x != PART_STEM && !horiz;
                covered = node || tip || sub.x == 0 || (stub_r && top && sub.x == 1);
                if fine {
                    // A lit stalk with a flared collar joining each leaf pair.
                    let collar = node && quarter.y == 2;
                    let reach = ((stub_r && quarter.x == 3) || (stub_l && quarter.x == 0)) && quarter.y == 0;
                    covered = quarter.x == 1 || quarter.x == 2 || collar || reach
                        || (tip && quarter.y >= 2 && quarter.x == 0);
                    step += select(-1, 2, quarter.x == 1) + select(0, 1, collar);
                }
            }
            // Leaves round the stem, not only to its sides: at every other node
            // an opposite-leaved plant carries a pair turned towards and away
            // from the viewer (the front leaf is drawn over the stem there,
            // over the node's cell and the internode cell above it), and a
            // whorled plant (cabomba) a burst of fan leaves at every node.
            let m = max(i32(sizes.w), 1);
            if shapes.x < LEAF_RIBBON && !horiz && !slope_v && !slope_d && !(tip && !node) {
                let above_node = !node && pos > m && (pos - 1) % m == 0
                    && ((kin(at, vec2<i32>(-1, 1), me).x == PART_LEAF && kin(at, vec2<i32>(-1, 1), me).y == 1)
                        || (kin(at, vec2<i32>(1, 1), me).x == PART_LEAF && kin(at, vec2<i32>(1, 1), me).y == 1));
                let own_node = node && pos % m == 0;
                let q = (pos - select(0, 1, above_node)) / m;
                let hf = f32(pos) / max(sizes.x, 1.0);
                let whorl = shapes.w == 1;
                if whorl && own_node {
                    // A burst of fan leaves across the stem: a knob at scale 2,
                    // diagonal fronds at scale 4.
                    let diag = quarter.x == quarter.y || quarter.x + quarter.y == 3;
                    let arms = (quarter.x == 0 || quarter.x == 3) && (quarter.y == 1 || quarter.y == 2);
                    if select(true, diag || arms, fine) {
                        covered = true;
                        bud = true;
                        step = 3 + i32(round(hf * 4.0)) + select(0, 1, top);
                    }
                } else if !whorl && (own_node || above_node) && q % 2 == 0 {
                    // The front leaf: an oval over the stem (a needle's a
                    // small tuft), lit above and darker beneath.
                    let needle = shapes.x == LEAF_NEEDLE;
                    // 0..5 down from the top of the oval (the internode cell's
                    // last two rows, then the node cell's four).
                    let row = select(quarter.y - 2, quarter.y + 2, own_node);
                    var in_leaf = false;
                    if fine {
                        let wide = row >= 1 && row <= 4 && !(needle && (row == 1 || row == 4));
                        in_leaf = (quarter.x >= 1 && quarter.x <= 2 && row >= 0 && row <= 5 && !(needle && (row == 0 || row == 5)))
                            || (wide && (quarter.x == 0 || quarter.x == 3));
                        if shapes.x == LEAF_FEATHER {
                            // A fan seen face-on: filaments radiating up from
                            // the stem.
                            let dyf = 5.5 - f32(row);
                            in_leaf = row >= 0 && row <= 5 && dyf > 0.3 && abs(f32(quarter.x) - 1.5) <= dyf * 0.8 + 0.6
                                && ((quarter.x + row) & 1) == 0;
                        }
                        if above_node && quarter.y < 2 {
                            in_leaf = false;
                        }
                    } else if above_node {
                        in_leaf = !needle && sub.y == 1;
                    } else {
                        in_leaf = !needle || sub.y == 1;
                    }
                    if in_leaf {
                        covered = true;
                        bud = true;
                        step = 2 + i32(round(hf * 4.0)) + select(0, 1, row <= 1 || (!fine && (above_node || sub.y == 0)))
                            - select(0, 1, row == 5) + select(0, 1, fine && quarter.x == 1);
                    }
                }
            }
            // The top of a stem plant's stalk is a small bud of the leaf
            // ramp's brightest shade (the sprite's), over a bare stalk.
            if shapes.x < LEAF_RIBBON && !horiz && !up_stem && !ul && !ur {
                let in_bud = select(top, quarter.y == 1 || (quarter.y == 0 && (quarter.x == 1 || quarter.x == 2)), fine);
                if in_bud {
                    covered = true;
                    bud = true;
                    step = RAMP - 1;
                } else if !fine {
                    covered = sub.x == 0;
                }
            }
        }
    } else {
        // Roots are subdued: the ramp's darker half, paler only towards the
        // tips, so they don't glare against the substrate.
        step += i32(round(f32(pos) / max(sizes.y, 1.0) * 2.0)) - 1;
        if shapes.z == ROOT_STRAND {
            // A strand one texel wide through a texel picked per cell,
            // reaching towards each neighbouring root or stem.
            let k = hash(at);
            let col = i32(k & 1u);
            let row = i32((k >> 1u) & 1u);
            let up = kin(at, vec2<i32>(0, -1), me).x >= 0;
            let down = kin(at, vec2<i32>(0, 1), me).x >= 0;
            let left = kin(at, vec2<i32>(-1, 0), me).x >= 0;
            let right = kin(at, vec2<i32>(1, 0), me).x >= 0;
            let vertical = sub.x == col && select(down, up, top);
            let across = sub.y == row && select(right, left, sub.x == 0);
            covered = vertical || across || (sub.x == col && sub.y == row);
            if fine {
                // Each root meets its neighbours at their shared edge centre.
                // The junction wanders a quarter-cell, leaving fine root hairs.
                let joint = vec2<i32>(1 + col, 1 + row);
                let dx = abs(quarter.x - joint.x);
                let dy = abs(quarter.y - joint.y);
                let edge_x = select(joint.x, 1, quarter.y == 0 || quarter.y == 3);
                let edge_y = select(joint.y, 2, quarter.x == 0 || quarter.x == 3);
                covered = all(quarter == joint)
                    || (quarter.x == edge_x && select(down, up, quarter.y < joint.y))
                    || (quarter.y == edge_y && select(right, left, quarter.x < joint.x))
                    || (dx == 1 && dy == 1 && quarter.x == 0 && row == 1);
                step += select(-1, 1, dx == 0);
            }
        } else if fine {
            // Thick roots: rounded where they end or bend, fibrous along
            // their free edges, with a pale core along their run.
            let up = kin(at, vec2<i32>(0, -1), me).x >= 0;
            let down = kin(at, vec2<i32>(0, 1), me).x >= 0;
            let left = kin(at, vec2<i32>(-1, 0), me).x >= 0;
            let right = kin(at, vec2<i32>(1, 0), me).x >= 0;
            let free_y = (quarter.y == 0 && !up) || (quarter.y == 3 && !down);
            let free_x = (quarter.x == 0 && !left) || (quarter.x == 3 && !right);
            let fibre = (hash(at * 4 + quarter) & 3u) != 0u;
            covered = !(free_x && free_y) && (!(free_x || free_y) || fibre);
            let core = select(quarter.y == 1, quarter.x == 1, up || down);
            step += select(0, 1, core) - select(0, 1, free_x || free_y);
        }
    }
    // 2: a bud, drawn from the leaf ramp.
    return vec2<i32>(select(select(0, 1, covered), 2, covered && bud), step);
}

const EPIPHYTE: i32 = 64;

// Epiphyte blades are drawn in three layers from the same leaf cells: the
// main blades, a shorter, shadowed set behind them (shifted into the gaps)
// and a shorter set in front, lower and at another angle. Layers are render
// only, they occupy no cells. A layer is stored in the cover's `x` above its
// ramp kind (1 blade, 3 petiole): `kind + 4 * layer`.
const LAYER_BACK: i32 = 1;
const LAYER_FRONT: i32 = 2;
// A rosette lotus's petiole: a plain bronze stalk, left out of the colouration.
const LAYER_BARE: i32 = 3;

fn epiphyte_shape(shapes: vec4<i32>) -> bool {
    return (shapes.w & EPIPHYTE) != 0 && (shapes.x == LEAF_PAD || shapes.x == LEAF_SWORD);
}

fn in_epiphyte_box(grid_pos: vec2<f32>, box: vec4<f32>) -> bool {
    return all(grid_pos >= box.xy) && all(grid_pos < box.zw);
}

fn in_epiphyte_area(grid_pos: vec2<f32>) -> bool {
    return view.scale >= 2.0
        && (in_epiphyte_box(grid_pos, view.epiphyte_boxes[0])
            || in_epiphyte_box(grid_pos, view.epiphyte_boxes[1])
            || in_epiphyte_box(grid_pos, view.epiphyte_boxes[2])
            || in_epiphyte_box(grid_pos, view.epiphyte_boxes[3]));
}

// The chain around a blade cell: which way the chain enters it and leaves it
// sideways (-1 left, 0 straight, 1 right), and whether it ends here.
fn epiphyte_links(at: vec2<i32>, me: vec4<f32>, pos: i32) -> vec3<i32> {
    let previous = vec2<i32>(PART_LEAF, pos - 1);
    let following = vec2<i32>(PART_LEAF, pos + 1);
    let up = kin(at, vec2<i32>(0, -1), me);
    let left = kin(at, vec2<i32>(-1, 0), me);
    let right = kin(at, vec2<i32>(1, 0), me);
    let end = !(all(up == following) || all(left == following) || all(right == following));
    return vec3<i32>(
        i32(all(right == previous)) - i32(all(left == previous)),
        i32(all(right == following)) - i32(all(left == following)),
        i32(end),
    );
}

// A blade cell's texel centre in cell units from its middle. Quarters
// outside 0..3 belong to water beside the blade.
fn epiphyte_pixel(quarter: vec2<i32>) -> vec2<f32> {
    return select(
        vec2<f32>(quarter >> vec2<u32>(1)) * 0.5 + 0.25,
        (vec2<f32>(quarter) + 0.5) * 0.25,
        fine_scale(),
    ) - vec2<f32>(0.43, 0.5);
}

// A leaf cell's predecessor and successor form a chord across it. Drawing
// a profile along that chord joins the upright runs through sideways steps.
// Layer 0 is the cell's own blade; the others redraw the chain moved by
// `roll` (plus or minus one, per plant) as the layers above describe.
// `vary` is the cell's hash: an Anubias oval is drawn from one cell, so its
// size, and which leaves have a leaf in front or behind, vary by blade.
fn epiphyte_cover(
    link: vec3<i32>, pos: i32, row: i32, pixel_in: vec2<f32>, shape: i32, length_in: f32,
    layer: i32, roll: f32, vary: u32,
) -> vec2<i32> {
    var pixel = pixel_in;
    var length = length_in;
    var tip = link.z != 0;
    var bias = 0;
    var oval = tip && pos > 1;
    let behind = layer == LAYER_BACK;
    let front = layer == LAYER_FRONT;
    let night = view.daylight.w;
    var drop = 0.0;
    var size = 0.9 + 0.1 * f32(vary & 3u) / 3.0;
    let blade_roll = select(1.0, -1.0, (vary & 4u) == 0u);
    if shape == LEAF_PAD {
        if behind {
            pixel.x -= blade_roll * 1.5;
            drop = 0.1;
            size = 0.88;
            bias = -2;
        } else if front {
            pixel.x += blade_roll * 1.0;
            drop = 1.0;
            size = 0.8;
            bias = 1;
            oval = pos == 2 && !tip && (vary & 8u) != 0u;
            if !oval {
                return vec2<i32>(0, 0);
            }
        }
    } else if behind {
        pixel.x -= roll * 1.25;
        length *= 0.85;
        bias = -2;
    } else if front {
        pixel += vec2<f32>(roll * (0.5 + 0.09 * f32(pos)), -1.0);
        length *= 0.55;
        bias = 1;
        if abs(pixel.y) > 0.5 {
            return vec2<i32>(0, 0);
        }
    }
    if layer != 0 && shape == LEAF_SWORD {
        let cut = i32(round(length));
        if pos > cut {
            return vec2<i32>(0, 0);
        }
        tip = tip || pos == cut;
    }
    if shape == LEAF_PAD && oval {
        // A waxy oval with a small point, light along its rib and darker
        // around the edge. Short, newly grown blades are smaller.
        let young = mix(0.55, 1.0, min(f32(pos) / max(length, 1.0), 1.0));
        let shape_size = vec2<f32>(1.97 * (1.0 - 0.43 * night), 1.60) * select(young, 1.0, front) * size;
        let o = vec2<f32>(pixel.x - 0.07, pixel.y + 0.48 - drop) / shape_size;
        let edge = dot(o, o);
        let point = o.y < -0.85 && o.y > -1.03 && abs(o.x) < 0.15;
        let rib = abs(o.x + 0.04) < 0.15;
        let step = 5 - i32(round(o.y * 1.4 + o.x * 0.6))
            - select(0, 2, edge > 0.66) + select(0, 2, rib) + bias;
        return vec2<i32>(i32(edge <= 1.0 || point) * (1 + 4 * layer), step);
    }

    let entry = vec2<f32>(f32(link.x), 0.0);
    let exit = vec2<f32>(f32(link.y), 0.0);
    let start = select(vec2<f32>(0.0, 0.5), entry * 0.5, link.x != 0);
    let end = select(vec2<f32>(0.0, -0.5), exit * 0.5, link.y != 0);
    let chord = end - start;
    let along = clamp(dot(pixel - start, chord) / max(dot(chord, chord), 0.25), 0.0, 1.0);
    let off = pixel - mix(start, end, along);
    let distance = dot(off, off);
    let petiole = shape == LEAF_PAD || (pos <= 2 && !front);
    if petiole {
        return vec2<i32>(
            select(0, 3 + 4 * layer, distance < 0.28 * 0.28),
            3 + i32(off.x <= 0.0) + bias,
        );
    }

    // Java fern: a lanceolate sweep, sharpened at a growing tip, with a
    // pale rib, fine lateral veins and a shadow on the far edge.
    let t = clamp((f32(pos) + along - 2.5) / max(length - 2.0, 1.0), 0.0, 1.0);
    let lance = sin(3.1415927 * t);
    // Blades in the layers stay at least a texel wide, so they don't break
    // into specks.
    let lane = select(0.24, 0.32, layer != 0);
    var half = max(lane, lance * select(0.93, 1.05, behind) * (1.0 - 0.45 * night));
    if tip {
        half = mix(half, select(0.08, 0.2, layer != 0), along);
    }
    let rib = distance < 0.22 * 0.22;
    let rim = distance > half * half * 0.62;
    let vein = layer == 0 && !rim && pos % 3 == 0 && row % 3 == 0;
    let step = 2 + i32(round(t * 3.0)) + i32(off.x <= 0.0)
        + select(0, 2, rib) - select(0, 1, rim) + select(0, 1, vein) + bias;
    return vec2<i32>(i32(distance <= half * half) * (1 + 4 * layer), step);
}

// Find blade texels over the leaf itself, nearby water or the rhizome.
// Either blade can reach a horizontal neighbour. Anubias ovals can also
// reach two cells across or above and one below their leaf tip. The
// layers share each candidate's reads: the front layer wins, then the main
// blades, then the layer behind. Rhizome pixels take only the front layer.
fn epiphyte_art(grid_pos: vec2<f32>, src: GridSource) -> PlantArt {
    var art = PlantArt(src, vec2<i32>(-1, 0));
    // Only the pixels the split passes leave to the epiphyte pass: another
    // species' leaf cell is never painted over.
    if !epiphyte_grid_pixel(grid_pos, src) {
        return art;
    }
    let rhizome = src.part == PART_RHIZOME;
    var g = grid_pos;
    if (i32(view.target_size.w) & 1) != 0 {
        g.x -= sway_dx(grid_pos);
    }
    let cell = vec2<i32>(floor(g));
    let side = select(-1, 1, fract(g.x) >= 0.5);
    // Each layer's best blade so far: its cell, cover and shade. A main
    // blade's own cell shows water where its blade doesn't reach.
    var body = vec4<i32>(-1, 0, 0, 0);
    var behind = vec4<i32>(-1, 0, 0, 0);
    var front = vec4<i32>(-1, 0, 0, 0);
    var own = false;
    // A uniform loop with no early exits keeps per-pixel blade selection
    // intact on Chrome 68's SwiftShader.
    for (var i = 0; i < 16; i++) {
        var blade = no_plant_source();
        if i == 0 {
            blade = src;
        } else {
            blade = epiphyte_neighbour(g, cell, side, i, src.swayed_away);
        }
        if blade.part == PART_LEAF {
            let species = i32(round(plant_of(blade.texel).a * 255.0));
            let shapes = vec4<i32>(round(textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0) * 255.0));
            if epiphyte_shape(shapes) {
                own = own || i == 0;
                let size = round(textureLoad(plant_species, vec2<i32>(SIZES_COLUMN, species), 0).z * 255.0);
                let pos = position_of(blade.texel);
                let link = epiphyte_links(blade.at, blade.texel, pos);
                let pixel = epiphyte_pixel(blade.quarter);
                let d = blade.at - cell;
                let bit = (hash(vec2<i32>(round(blade.texel.ba * 255.0))) >> 7u) & 1u;
                let roll = select(1.0, -1.0, bit == 0u);
                let vary = hash(blade.at) >> 11u;
                let pad = shapes.x == LEAF_PAD;
                let reach = i == 0 || pad || (d.y == 0 && abs(d.x) <= 1);
                if reach && !rhizome {
                    let c = epiphyte_cover(link, pos, blade.quarter.y, pixel, shapes.x, size, 0, roll, vary);
                    if c.x != 0 && (body.x < 0 || (body.z == 3 && c.x == 1)) {
                        body = vec4<i32>(blade.at, c);
                    }
                    let b = epiphyte_cover(link, pos, blade.quarter.y, pixel, shapes.x, size, LAYER_BACK, roll, vary);
                    if b.x != 0 && behind.x < 0 {
                        behind = vec4<i32>(blade.at, b);
                    }
                }
                let f = epiphyte_cover(link, pos, blade.quarter.y, pixel, shapes.x, size, LAYER_FRONT, roll, vary);
                if f.x != 0 && front.x < 0 {
                    front = vec4<i32>(blade.at, f);
                }
            }
        }
    }
    var pick = vec4<i32>(-1, 0, 0, 0);
    if front.x >= 0 {
        pick = front;
    } else if body.x >= 0 {
        pick = body;
    } else if behind.x >= 0 {
        pick = behind;
    }
    if pick.x >= 0 {
        let at = pick.xy;
        art = PlantArt(
            GridSource(at, textureLoad(cells, at, 0), PART_LEAF, vec2<i32>(0), src.from_sway || any(at != src.at), false),
            pick.zw,
        );
    } else if own {
        art.cover = vec2<i32>(0, 0);
    }
    return art;
}

// The leaf cell around `cell` that candidate `i` looks at.
fn epiphyte_neighbour(g: vec2<f32>, cell: vec2<i32>, side: i32, i: i32, sway_away: bool) -> GridSource {
    let row = i / 4;
    let col = i % 4;
    // Check the current row, then one below, one above and two below.
    let dy = select(row, -1, row == 2) - i32(row == 3);
    // Within each row, check the centre, both neighbours and then two
    // cells towards the nearer side of the pixel.
    let dx = select(0, select(select(2 * side, -side, col == 2), side, col == 1), col > 0);
    let at = cell + vec2<i32>(dx, dy);
    if !inside(at) || (dy == 2 && fract(g.y) < 0.375) {
        return no_plant_source();
    }
    let t = textureLoad(cells, at, 0);
    if round(t.r * 255.0) != view.plant_parts.z {
        return no_plant_source();
    }
    let q = vec2<i32>(floor((g - vec2<f32>(at)) * 4.0));
    return GridSource(at, t, PART_LEAF, q, !sway_away, sway_away);
}

// A plant texel's colour from its coverage and shade (`cover`, see
// leaf_cover), or alpha 0 where uncovered. Cover 2 uses the leaf ramp for
// a bud, and cover 3 uses the stem ramp for an epiphyte petiole.
fn plant_colour(plant: vec4<f32>, part: i32, cover: vec2<i32>, band: f32) -> vec4<f32> {
    let species = i32(round(plant.a * 255.0));
    let covered = cover.x != 0;
    let step = cover.y;
    // Runners and rhizomes are drawn from the stem's ramp, floating leaves
    // from the leaf's.
    // A lotus petiole (cover kind 3, layer `LAYER_BARE`) is a bare bronze
    // stalk, drawn from the stem's ramp and left out of the colouration.
    let kind = cover.x & 3;
    let layer = cover.x >> 2u;
    let ramp = select(
        select(
            select(part, PART_STEM, part == PART_RUNNER || part == PART_RHIZOME || kind == 3),
            PART_ROOT,
            cover.x == 1 + 4 * LAYER_BARE,
        ),
        PART_LEAF,
        part == PART_FLOAT || kind == 2,
    );
    let health = plant.r;
    if covered || view.scale < 2.0 {
        let shade = clamp(step, 0, RAMP - 1);
        let base = textureLoad(plant_species, vec2<i32>(ramp * RAMP + shade, species), 0).rgb;
        // A stem plant's upper and newest leaves, and its bud, lean towards
        // the species' colouration colour (the sprite's tip ramp) even
        // before the light colours the plant.
        var amount = select(plant.g, 0.0, cover.x == 3 + 4 * LAYER_BARE);
        if ramp == PART_LEAF && part != PART_FLOAT
            && textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0).x * 255.0 < f32(LEAF_RIBBON) - 0.5 {
            amount = max(amount, TIP_TINT * clamp((f32(shade) - 3.0) / 4.0, 0.0, 1.0));
        }
        var rgb = depth_cue(health_tint(coloured(base, shade, ramp, amount, species), health), band);
        if part == PART_ROOT {
            // Subdued: roots sit back from the plant above them.
            rgb = rgb * 0.82;
        }
        if layer == LAYER_BACK {
            // Epiphyte blades behind the row: duller and in shadow.
            rgb = mix(rgb, vec3<f32>(luma(rgb)), 0.35) * 0.88;
        } else if layer == LAYER_FRONT {
            rgb = min(rgb * 1.07, vec3<f32>(1.0));
        }
        // Subtle night dimming on folded leaves (T6d).
        if view.daylight.w > 0.01 && (part == PART_LEAF || part == PART_FLOAT) {
            let dim = select(
                mix(1.0, 0.84, view.daylight.w),
                mix(1.0, 0.90, view.daylight.w),
                part == PART_FLOAT,
            );
            rgb = rgb * dim;
        }
        return vec4<f32>(rgb, plant_opacity(health));
    }
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}

fn plant_opacity(health: f32) -> f32 {
    return select(mix(MIN_OPACITY, 1.0, health / FADE_AT), 1.0, health >= FADE_AT);
}

// What shows through a plant cell's empty or translucent texel where the
// plant fills all three neighbours: the ramp's darkest shade, darkened.
fn plant_shadow_of(me: vec4<f32>, part: i32, band: f32) -> vec3<f32> {
    let plant = textureLoad(plant_tints, vec2<i32>(round(me.ba * 255.0)), 0);
    let species = i32(round(plant.a * 255.0));
    // A carpet's runner is drawn from the root ramp (`stem_cover`).
    let carpet_runner = part == PART_RUNNER
        && (i32(round(textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0).a * 255.0)) & CARPET_FLAG) != 0;
    let ramp = select(
        select(select(part, PART_STEM, part == PART_RUNNER || part == PART_RHIZOME), PART_ROOT, carpet_runner),
        PART_LEAF,
        part == PART_FLOAT,
    );
    let rgb = textureLoad(plant_species, vec2<i32>(ramp * RAMP, species), 0).rgb;
    return depth_cue(health_tint(coloured(rgb, 0, ramp, plant.g, species), plant.r) * 0.6, band);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

// `rgb` (ramp `ramp`'s shade `shade`) shifted towards the species'
// colouration colour by `amount` (the plant's colouration, 0-1): the
// lighter, newer shades most, stems half as much, roots not at all. The
// colour keeps the shade's lightness.
fn coloured(rgb: vec3<f32>, shade: i32, ramp: i32, amount: f32, species: i32) -> vec3<f32> {
    if amount <= 0.0 || ramp == PART_ROOT {
        return rgb;
    }
    let c = textureLoad(plant_species, vec2<i32>(COLOUR_COLUMN, species), 0);
    if c.a < 0.5 {
        return rgb;
    }
    let shifted = min(c.rgb * (luma(rgb) / max(luma(c.rgb), 0.05)), vec3<f32>(1.0));
    let lift = mix(COLOUR_DARK, 1.0, f32(shade) / f32(RAMP - 1));
    // Complementary greens and reds mix to a dull tan halfway, so the
    // shift runs ahead of the colouration and saturates.
    let k = amount * lift * select(1.0, COLOUR_STEM, ramp == PART_STEM) * COLOUR_GAIN;
    return mix(rgb, shifted, min(k, 1.0));
}

// `rgb` tinted for a plant of `health` (0-1): untinted while vigorous,
// paling to yellow as health falls to YELLOW_AT, then browning as it dies.
fn health_tint(rgb: vec3<f32>, health: f32) -> vec3<f32> {
    if health >= VIGOROUS {
        return rgb;
    }
    let pale = rgb * mix(vec3<f32>(1.0), YELLOW, clamp((VIGOROUS - health) / (VIGOROUS - YELLOW_AT), 0.0, 1.0));
    if health >= YELLOW_AT {
        return pale;
    }
    let brown = DEAD_BROWN * (0.6 + 0.9 * luma(rgb));
    return mix(pale, brown, (YELLOW_AT - health) / YELLOW_AT);
}

// An sRGB-encoded colour as the target expects it. Shading happens in
// encoded space on every target, so captures, windows and the web agree.
fn out(c: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(select(c, srgb_to_linear(c), view.srgb_target > 0.5), 1.0);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn overlay_enabled() -> bool {
    return view.backdrop.a >= 0.0;
}

fn water_opacity() -> f32 {
    return select(1.0, view.backdrop.a, overlay_enabled());
}

fn air_opacity() -> f32 {
    return select(1.0, 0.0, overlay_enabled());
}

fn ground_opacity(style: i32) -> f32 {
    if style == STYLE_AIR {
        return air_opacity();
    }
    return select(1.0, water_opacity(), style == STYLE_WATER);
}

// Grid base passes replace the attachment, so their output is premultiplied.
fn layer_out(rgb: vec3<f32>, alpha: f32) -> vec4<f32> {
    return vec4<f32>(out(rgb).rgb * alpha, alpha);
}

struct SpriteOut {
    @builtin(position) pos: vec4<f32>,
    // Texel coordinate interpolated across the quad. For pitched sprites
    // this is in destination texels relative to the centre.
    @location(0) local: vec2<f32>,
    // 0 alive, 1 elder, 2 dead, 3 a device ghost, 4 a plant ghost cell,
    // 5 an ornament ghost cell; how far a corpse has rotted (0..1), or 1
    // for a ghost that doesn't fit.
    @location(1) @interpolate(flat) look: vec2<f32>,
    // Depth in bands from the front glass (D21).
    @location(2) @interpolate(flat) depth: f32,
    // The band advanced building compares with the active one (the depth for
    // a creature, a device's front band).
    @location(6) @interpolate(flat) band: f32,
    // The sampled frame: its top-left atlas texel (xy) and size in texels
    // (zw).
    @location(3) @interpolate(flat) frame: vec4<f32>,
    // Glow colour (rgb, sRGB-encoded) and strength times the darkness (w;
    // 0 for none).
    @location(4) @interpolate(flat) glow: vec4<f32>,
    // Rows of the mapping from destination to frame texels, including
    // inverse pitch and mirroring. Zero for sprites without pitch.
    @location(5) @interpolate(flat) unpitch: vec4<f32>,
    // Premultiplied sheen tint (rgb) and the texel column and blend (w).
    @location(7) @interpolate(flat) sheen: vec4<f32>,
};

// Glow halo radius past the sprite's opaque texels, in texels.
const HALO: f32 = 3.0;
// At 1° the sine is about 0.017. Even scaled by the smallest ratio of
// coarse texel steps on a growing fish (1/32), it exceeds this margin.
// Chromium 68's SwiftShader can compare negative zero as unequal to zero.
const PITCH_EPSILON: f32 = 1e-4;
// Atlas alphas marking a glowing species' eye whites and unlit texels
// (sprites.rs ALPHA_EYE and ALPHA_UNLIT; renderer.rs checks them).
const ALPHA_EYE: f32 = 254.0;
const ALPHA_UNLIT: f32 = 253.0;

// One creature's quad: two triangles over its sprite, the top-left snapped
// to a target pixel and each texel half a cell wide (a quarter from the fine
// frames).
@vertex
fn vs_sprite(
    @builtin(vertex_index) i: u32,
    // Top-left in cells (fractional), on-screen size in cells (the frame's
    // size, swapped when turned a quarter), the frame's top-left texel in
    // the atlas, and orient: x > 0.5 to mirror (facing left in its own
    // frame), y the quarter turns clockwise applied after the mirror; the
    // frame's size in texels (a growing creature's body is drawn smaller
    // than it), the look (see SpriteOut) and the fine frame's top-left texel
    // (the same pose at twice the size; negative for a body drawn smaller
    // than its frame, which keeps the coarser art); its depth in bands; its
    // night glow colour and strength (0 for none); pitch cosine, sine and
    // upright body size. For pitched sprites, the cosine and sine include
    // the quarter turn and size is the rotated bounds.
    @location(0) cell: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) origin: vec2<f32>,
    @location(3) orient: vec2<f32>,
    @location(4) frame_size: vec2<f32>,
    @location(5) look: vec2<f32>,
    @location(6) fine_origin: vec2<f32>,
    @location(7) depth: f32,
    @location(8) glow: vec4<f32>,
    @location(9) pitch: vec4<f32>,
    @location(10) band: f32,
    @location(11) sheen: vec4<f32>,
) -> SpriteOut {
    // Corners (0,0) (1,0) (0,1) | (0,1) (1,0) (1,1).
    let corner = vec2<f32>(
        select(0.0, 1.0, i == 1u || i == 4u || i == 5u),
        select(0.0, 1.0, i == 2u || i == 3u || i == 5u),
    );
    let fine = fine_origin.x >= 0.0 && fine_scale();
    let frame = frame_size * select(1.0, 2.0, fine);
    let turn = u32(round(orient.y)) % 4u;
    // A glow's halo, at night only: the quad grows by HALO texels a side
    // (in cells: HALO times the cells per texel along each screen axis).
    let k = glow.w * view.daylight.w;
    let halo = select(0.0, HALO, k > 0.0);
    var o: SpriteOut;
    var px: vec2<f32>;
    if abs(pitch.y) > PITCH_EPSILON {
        let halo_cells = halo * pitch.zw / frame;
        let axes = abs(pitch.xy);
        let margin = vec2<f32>(dot(axes, halo_cells), dot(axes.yx, halo_cells));
        // Use whole, screen-aligned texels no coarser than the art: a full
        // body's are one art texel (half or a quarter cell), and a growing
        // body drawn smaller than its frame has them finer, down to a
        // screen pixel as the upright path samples, so it keeps its detail.
        // Round the bounds out to cover every destination texel we sample.
        let texel_px = max(1.0, view.scale * min(pitch.z / frame.x, pitch.w / frame.y));
        let half_texels = ceil((size * 0.5 + margin) * view.scale / texel_px);
        let centre = round(view.offset + (cell + size * 0.5) * view.scale);
        o.local = (corner * 2.0 - 1.0) * half_texels;
        px = centre + o.local * texel_px;
        let step = texel_px / view.scale * frame / pitch.zw;
        let mirror = select(1.0, -1.0, orient.x > 0.5);
        o.unpitch = vec4<f32>(
            pitch.xy * (step.x * mirror),
            vec2<f32>(-pitch.y, pitch.x) * step.y,
        );
    } else {
        let margin = halo * size / select(frame, frame.yx, turn % 2u == 1u);
        let top_left = round(view.offset + cell * view.scale) - margin * view.scale;
        px = top_left + corner * (size + 2.0 * margin) * view.scale;
        // Undo the turn: the frame point (0..1) this screen corner shows.
        // One clockwise turn takes frame (a, b) to screen (1 - b, a).
        var q = corner;
        if turn == 1u {
            q = vec2<f32>(corner.y, 1.0 - corner.x);
        } else if turn == 2u {
            q = vec2<f32>(1.0 - corner.x, 1.0 - corner.y);
        } else if turn == 3u {
            q = vec2<f32>(1.0 - corner.y, corner.x);
        }
        if orient.x > 0.5 {
            q.x = 1.0 - q.x;
        }
        o.local = q * (frame + 2.0 * halo) - halo;
        o.unpitch = vec4<f32>(0.0);
    }
    let ndc = vec2<f32>(px.x / view.target_size.x * 2.0 - 1.0, 1.0 - px.y / view.target_size.y * 2.0);
    o.pos = vec4<f32>(ndc, 0.0, 1.0);
    o.frame = vec4<f32>(select(origin, fine_origin, fine), frame);
    o.look = look;
    o.depth = depth;
    o.band = band;
    o.glow = vec4<f32>(glow.rgb, k);
    // Decode the normalized sweep position once, against the actual frame
    // width (coarse or fine). Keep the blend in the fractional part.
    o.sheen = vec4<f32>(sheen.rgb, floor(floor(sheen.w) * (frame.x / 256.0)) + fract(sheen.w));
    return o;
}

fn sprite_texel(v: SpriteOut) -> vec2<f32> {
    if abs(v.unpitch.y) > PITCH_EPSILON {
        // Sample at the centre of each screen-aligned texel, then undo
        // pitch and mirror around the body centre and sample nearest.
        let local = floor(v.local) + 0.5;
        let frame = vec2<f32>(dot(v.unpitch.xy, local), dot(v.unpitch.zw, local));
        return floor(frame + v.frame.zw * 0.5);
    }
    return floor(v.local);
}

// Whether a plant cell in a band nearer the glass than `depth` covers the
// pixel at `pos` (D21): the grid already drew the plant there, so a sprite
// fragment behind it is dropped. Texels the plant's shape leaves open, and
// plant cells level with or behind the creature, don't hide it.
fn hidden_by_plant(pos: vec2<f32>, depth: f32) -> bool {
    let art = leaf_art(pos);
    let src = art.src;
    if src.part < 0 {
        return false;
    }
    let band = art_band(art);
    return occludes(band, depth) && art_hides(art);
}

// Assign each pixel that might show epiphyte art to its own split sprite
// pass, so Chrome 68 doesn't compile both sets of leaf shapes into one
// sprite shader. Every sprite (including ghosts) uses the same partition.
fn epiphyte_sprite_pixel(grid_pos: vec2<f32>, src: GridSource) -> bool {
    if src.at.x < 0 || !in_epiphyte_area(grid_pos) {
        return false;
    }
    if src.part == PART_LEAF {
        let species = i32(round(plant_of(src.texel).a * 255.0));
        let shapes = plant_shapes(species);
        return epiphyte_shape(shapes);
    }
    return epiphyte_gap_pixel(src);
}

// plant_destination has already substituted water at a banded particle.
fn epiphyte_gap_pixel(src: GridSource) -> bool {
    return src.part < 0 && (src.swayed_away || round(src.texel.r * 255.0) == view.plant_parts.w);
}

fn plant_shapes(species: i32) -> vec4<i32> {
    return vec4<i32>(round(textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0) * 255.0));
}

// The grid pixels the epiphyte pass draws: the sprite pixels, and the
// rhizome, which front leaves overlap.
fn epiphyte_grid_pixel(grid_pos: vec2<f32>, src: GridSource) -> bool {
    return epiphyte_sprite_pixel(grid_pos, src) || epiphyte_rhizome_pixel(src);
}

// A rhizome pixel the epiphyte passes draw front leaves over. Its sprite
// pixels belong to the epiphyte sprite pass too (not `fs_sprite_stems`), so
// a creature behind a front leaf is hidden as in the one-pass grid.
fn epiphyte_rhizome_pixel(src: GridSource) -> bool {
    // A rhizome cell is always inside its plant's bounds, so inside a box.
    return src.part == PART_RHIZOME && src.at.x >= 0 && view.scale >= 2.0;
}

// Leave carpet and epiphyte art to their own sprite passes. The leaf pass
// uses the same plant and species reads to sort pixels and test coverage.
fn hidden_by_split_leaf(grid_pos: vec2<f32>, src: GridSource, depth: f32, check_cover: bool) -> bool {
    let leafy = is_leafy(src.part);
    var plant = vec4<f32>(0.0);
    var species = 0;
    var shapes = vec4<i32>(0);
    var epiphyte = epiphyte_gap_pixel(src);
    if leafy {
        plant = plant_of(src.texel);
        species = i32(round(plant.a * 255.0));
        shapes = plant_shapes(species);
        if src.part == PART_LEAF && (shapes.w & CARPET_FLAG) != 0 {
            discard;
        }
        epiphyte = src.part == PART_LEAF && epiphyte_shape(shapes);
    }
    if src.at.x >= 0 && epiphyte && in_epiphyte_area(grid_pos) {
        discard;
    }
    if !check_cover || src.part < 0 {
        return false;
    }
    if !leafy {
        discard;
    }
    let band = band_at(src.at);
    return occludes(band, depth) && texel_hides(plant, leaf_cover(src, species, shapes));
}

fn hidden_by_stem(src: GridSource, depth: f32) -> bool {
    if src.part < 0 || is_leafy(src.part) {
        discard;
    }
    let band = band_at(src.at);
    return occludes(band, depth) && stem_hides(src.at, src.texel, src.part, src.quarter);
}

// A rigid cell occludes by its own band even where bed art covers it.
fn rigid_cell(packed: vec4<f32>) -> bool {
    let tag = round(packed.r * 255.0);
    return tag >= RIGID_BAND_TAG && tag < SUBSTRATE_BAND_TAG;
}

// A sprite in front of a loose grain is visible, as are sprites showing
// through trimmed rows and through foreground grains faded by building.
fn loose_grain_hides(at: vec2<i32>, quarter: vec2<i32>, mat: i32, band: f32, powder: bool, burrowing: bool) -> bool {
    // Band-zero beds keep their existing burrower clipping.
    if !powder && band < 0.5 && !burrowing {
        return false;
    }
    if (powder && (material_flags_at(mat) & 127) != STYLE_DETRITUS)
        || (view.scale < 2.0 && (powder || band > 0.5)) {
        return true;
    }
    return loose_grain_drawn(at, mat, quarter, powder);
}

// The tag is shared by the checks for loose grains and rigid outlines.
fn terrain_cell_hides(at: vec2<i32>, quarter: vec2<i32>, physical: vec4<f32>, packed: vec4<f32>, depth: f32, burrowing: bool) -> bool {
    let rear = packed.r * 255.0 < RIGID_BAND_TAG - 0.5 && packed.a > 0.0;
    let tag = round(select(packed.r, packed.a, rear) * 255.0);
    if tag < RIGID_BAND_TAG {
        return false;
    }
    let powder = tag >= POWDER_BAND_TAG;
    let band = f32(u32(tag) & u32(BACK_BAND));
    if select(depth < band - 0.5, depth <= band + 0.5, powder) || building_front(band) {
        return false;
    }
    let mat = i32(round(select(physical.r, packed.g, rear) * 255.0));
    if tag >= SUBSTRATE_BAND_TAG {
        return loose_grain_hides(at, quarter, mat, band, powder, burrowing);
    }
    let style = material_flags_at(mat) & 127;
    let own = outline_of(physical);
    return view.scale < 2.0 || own == 0xffffu || (!is_stone(style) && style != STYLE_DRIFTWOOD)
        || rigid_drawn(at, mat, own, quarter, fine_scale());
}

// Leaf, carpet and epiphyte pixels cannot extend over rigid cells.
fn loose_cell_hides(at: vec2<i32>, quarter: vec2<i32>, physical: vec4<f32>, packed: vec4<f32>, depth: f32, burrowing: bool) -> bool {
    let rear = packed.a > 0.0;
    let tag = round(select(packed.r, packed.a, rear) * 255.0);
    if tag < SUBSTRATE_BAND_TAG {
        return false;
    }
    let powder = tag >= POWDER_BAND_TAG;
    let band = tag - select(SUBSTRATE_BAND_TAG, POWDER_BAND_TAG, powder);
    if select(depth < band - 0.5, depth <= band + 0.5, powder) || building_front(band) {
        return false;
    }
    let mat = i32(round(select(physical.r, packed.g, rear) * 255.0));
    return loose_grain_hides(at, quarter, mat, band, powder, burrowing);
}

fn substrate_drawn(at: vec2<i32>, mat: i32, quarter: vec2<i32>) -> bool {
    return loose_grain_drawn(at, mat, quarter, false);
}

// Substrate trims next to any open fluid, detritus only next to water.
fn loose_grain_drawn(at: vec2<i32>, mat: i32, quarter: vec2<i32>, water_only: bool) -> bool {
    let fine = fine_scale();
    let above = at - vec2<i32>(0, 1);
    var open_up = false;
    if inside(above) {
        let above_mat = i32(round(textureLoad(cells, above, 0).r * 255.0));
        let style = u32(material_flags_at(above_mat)) & 127u;
        open_up = above_mat != mat && select(((OPEN_STYLES >> style) & 1u) != 0u, f32(above_mat) == view.plant_parts.w, water_only);
    }
    let trim = loose_top_at(at, mat, open_up, quarter, fine);
    return select(quarter.y / 2, quarter.y, fine) >= trim;
}

fn powder_drawn(at: vec2<i32>, mat: i32, style: i32, quarter: vec2<i32>) -> bool {
    return style != STYLE_DETRITUS || detritus_drawn(at, mat, quarter);
}

// Detritus trims only under water (in air it is a resting heap).
fn detritus_drawn(at: vec2<i32>, mat: i32, quarter: vec2<i32>) -> bool {
    if view.scale < 2.0 || !is_water(at + vec2<i32>(0, -1)) {
        return true;
    }
    let fine = fine_scale();
    return select(quarter.y / 2, quarter.y, fine) >= loose_top_at(at, mat, true, quarter, fine);
}

// The atlas texel at `p` within `frame` (transparent outside it).
fn frame_texel(frame: vec4<f32>, p: vec2<f32>) -> vec4<f32> {
    if any(p < vec2<f32>(0.0)) || any(p >= frame.zw) {
        return vec4<f32>(0.0);
    }
    return textureLoad(atlas, vec2<i32>(frame.xy + p), 0);
}

// The glow halo over transparent texel `p`: alpha by the rounded distance
// to the nearest opaque texel within HALO (1, 2, 3: 0.42, 0.24, 0.11,
// the faintest ring checker-dithered), times the glow; 0 past it.
fn halo_alpha(frame: vec4<f32>, p: vec2<f32>, k: f32) -> f32 {
    var best = 99;
    for (var dy = -3; dy <= 3; dy++) {
        for (var dx = -3; dx <= 3; dx++) {
            let d2 = dx * dx + dy * dy;
            if d2 < best && d2 <= 9 && frame_texel(frame, p + vec2<f32>(f32(dx), f32(dy))).a > 0.5 {
                best = d2;
            }
        }
    }
    if best > 9 {
        return 0.0;
    }
    let ring = round(sqrt(f32(best)));
    var a = select(select(0.11, 0.24, ring < 2.5), 0.42, ring < 1.5);
    let cell = vec2<i32>(p);
    if ring > 2.5 && ((cell.x + cell.y) & 1) == 0 {
        a = a * 0.4;
    }
    return min(1.0, a * k * 2.2);
}

// How strongly opaque texel `p` (atlas texel `t`) glows: none for an unlit
// texel (a pupil), 0.45 for an eye white, 0.4 on the outline (a 4-neighbour
// is transparent) and 0.07 for the rest of the body.
fn glow_weight(frame: vec4<f32>, p: vec2<f32>, t: vec4<f32>) -> f32 {
    let a = round(t.a * 255.0);
    if a == ALPHA_UNLIT {
        return 0.0;
    }
    if a == ALPHA_EYE {
        return 0.45;
    }
    // Rotate through the four neighbours with one atlas lookup site.
    var dir = vec2<f32>(1.0, 0.0);
    for (var i = 0; i < 4; i += 1) {
        if frame_texel(frame, p + dir).a < 0.5 {
            return 0.4;
        }
        dir = vec2<f32>(-dir.y, dir.x);
    }
    return 0.07;
}

@fragment
fn fs_sprite(v: SpriteOut) -> @location(0) vec4<f32> {
    let p = sprite_texel(v);
    let grid_pos = (v.pos.xy - view.offset) / view.scale;
    let at = vec2<i32>(floor(grid_pos));
    let within = inside(at);
    if sprite_skipped(v, within) {
        discard;
    }
    let quarter = quarter_of(grid_pos, vec2<f32>(at));
    let c = sprite_colour(v, p, at, quarter, within, hidden_by_plant(v.pos.xy, v.depth));
    return sprite_out(c.rgb, c.a, v.pos.xy);
}

@fragment
fn fs_sprite_leaves(v: SpriteOut) -> @location(0) vec4<f32> {
    let p = sprite_texel(v);
    let grid_pos = (v.pos.xy - view.offset) / view.scale;
    let at = vec2<i32>(floor(grid_pos));
    let within = inside(at);
    if sprite_skipped(v, within) {
        discard;
    }
    let t = sprite_cell(at, within);
    let packed = textureLoad(bands, at, 0);
    // The stem pass draws sprites over rigid bodies so this pass only
    // needs the overlapping leaf and loose grain shapes.
    if within && rigid_cell(packed) {
        discard;
    }
    let quarter = quarter_of(grid_pos, vec2<f32>(at));
    let src = sprite_plant_source(grid_pos, at, quarter, within, t, packed.r);
    // A plant ghost's cells show over the plants they stand among.
    let hidden = hidden_by_split_leaf(grid_pos, src, v.depth, v.look.x < 3.5);
    let c = sprite_colour_without_art(v, p, at, quarter, within, t, packed, hidden);
    return vec4<f32>(out(c.rgb).rgb, c.a);
}

// Sprites over the carpets' pixels, hidden by their blades and pads
// (`fs_sprite_leaves` leaves them out).
@fragment
fn fs_sprite_carpets(v: SpriteOut) -> @location(0) vec4<f32> {
    let p = sprite_texel(v);
    let grid_pos = (v.pos.xy - view.offset) / view.scale;
    let at = vec2<i32>(floor(grid_pos));
    let within = inside(at);
    if sprite_skipped(v, within) {
        discard;
    }
    let t = sprite_cell(at, within);
    let packed = textureLoad(bands, at, 0);
    let quarter = quarter_of(grid_pos, vec2<f32>(at));
    let src = sprite_plant_source(grid_pos, at, quarter, within, t, packed.r);
    if !carpet_leaf(src) {
        discard;
    }
    var hidden = false;
    if v.look.x < 3.5 {
        let plant = plant_of(src.texel);
        hidden = occludes(band_at(src.at), v.depth)
            && texel_hides(plant, carpet_cover(src.at, src.texel, src.quarter, plant));
    }
    let c = sprite_colour_without_art(v, p, at, quarter, within, t, packed, hidden);
    return vec4<f32>(out(c.rgb).rgb, c.a);
}

@fragment
fn fs_sprite_epiphytes(v: SpriteOut) -> @location(0) vec4<f32> {
    let p = sprite_texel(v);
    let grid_pos = (v.pos.xy - view.offset) / view.scale;
    let at = vec2<i32>(floor(grid_pos));
    let within = inside(at);
    if sprite_skipped(v, within) {
        discard;
    }
    let t = sprite_cell(at, within);
    let packed = textureLoad(bands, at, 0);
    let quarter = quarter_of(grid_pos, vec2<f32>(at));
    let src = sprite_plant_source(grid_pos, at, quarter, within, t, packed.r);
    // Rhizome pixels too, for creatures (the stem sprite pass leaves them).
    if !(epiphyte_sprite_pixel(grid_pos, src) || (v.look.x <= 2.5 && epiphyte_rhizome_pixel(src))) {
        discard;
    }
    var hidden = false;
    if v.look.x < 3.5 {
        let art = epiphyte_art(grid_pos, src);
        if art.cover.x >= 0 {
            hidden = art.cover.x > 0 && occludes(art_band(art), v.depth)
                && plant_opacity(plant_of(art.src.texel).r) > 0.5;
        } else if art.src.part == PART_RHIZOME {
            // No leaf over the rhizome: its own texels hide a creature
            // behind it (`hidden_by_stem`).
            let plant = plant_of(src.texel);
            let species = i32(round(plant.a * 255.0));
            let thick = i32(round(textureLoad(plant_species, vec2<i32>(SHAPES_COLUMN, species), 0).y * 255.0)) == STEM_THICK;
            hidden = occludes(band_at(src.at), v.depth) && rhizome_cover(src.at, src.texel, src.quarter, thick).x != 0
                && plant_opacity(plant.r) > 0.5;
        }
    }
    let c = sprite_colour_without_art(v, p, at, quarter, within, t, packed, hidden);
    return vec4<f32>(out(c.rgb).rgb, c.a);
}

// The split grid's ornament placement ghost, with its fine art: the other
// sprite passes have no registers for the art (`sprite_colour_without_art`
// discards these cells), so this pass draws only them, over everything.
@fragment
fn fs_sprite_ornament_ghost(v: SpriteOut) -> @location(0) vec4<f32> {
    if v.look.x < 4.5 || sprite_skipped(v, inside(vec2<i32>(floor((v.pos.xy - view.offset) / view.scale)))) {
        discard;
    }
    let c = cell_ghost(v, ornament_ghost_rgb(v));
    return vec4<f32>(out(c.rgb).rgb, c.a);
}

@fragment
fn fs_sprite_stems(v: SpriteOut) -> @location(0) vec4<f32> {
    let p = sprite_texel(v);
    let grid_pos = (v.pos.xy - view.offset) / view.scale;
    let at = vec2<i32>(floor(grid_pos));
    let within = inside(at);
    if sprite_skipped(v, within) {
        discard;
    }
    // sprite_skipped already checked the HUD, as in the other sprite passes.
    let t = sprite_cell(at, within);
    let packed = textureLoad(bands, at, 0);
    let rigid = within && rigid_cell(packed);
    // The leaves pass draws ghosts everywhere except over a rigid cell,
    // where this pass keeps them in sprite order with the other instances.
    if v.look.x > 2.5 && (!rigid || v.look.x > 4.5) {
        discard;
    }
    if v.look.x > 3.5 {
        let c = cell_ghost(v, v.glow.rgb);
        return vec4<f32>(out(c.rgb).rgb, c.a);
    }
    let quarter = quarter_of(grid_pos, vec2<f32>(at));
    var hidden = false;
    if !rigid {
        let src = sprite_plant_source(grid_pos, at, quarter, within, t, packed.r);
        if epiphyte_rhizome_pixel(src) {
            discard;
        }
        hidden = hidden_by_stem(src, v.depth);
    }
    let texel = frame_texel(v.frame, p);
    let covered = hidden || (v.look.x < 2.5 && within
        && terrain_cell_hides(at, quarter, t, packed, v.depth, sprite_burrowing(v, texel)));
    let c = sprite_texel_colour(v, p, at, quarter, within, t, texel, covered);
    return vec4<f32>(out(c.rgb).rgb, c.a);
}

// Sprite fragments drawn without looking at plants: under the palette or
// the species card (they stay on top; creatures show beside its shorter row).
// (Open texels without a glow's halo are discarded in `sprite_texel_colour`,
// which has read the texel anyway.) `within` is whether the pixel's grid cell
// is inside the grid.
fn sprite_skipped(v: SpriteOut, within: bool) -> bool {
    if outside_lens(v.pos.xy) {
        return true;
    }
    // The drawn silhouette can reach past the upright collision box.
    if abs(v.unpitch.y) > PITCH_EPSILON && !within {
        return true;
    }
    if hud_at(v.pos.xy).a > 0.5 {
        return true;
    }
    return false;
}

// A sprite fragment's colour that sprite_skipped kept, `hidden` if a nearer
// plant covers it, before the front film and encoding (straight alpha).
fn sprite_colour(v: SpriteOut, p: vec2<f32>, at: vec2<i32>, quarter: vec2<i32>, within: bool, hidden: bool) -> vec4<f32> {
    if v.look.x > 3.5 {
        return cell_ghost(v, ornament_ghost_rgb(v));
    }
    var t = vec4<f32>(0.0);
    if within {
        t = textureLoad(cells, at, 0);
    }
    let packed = textureLoad(bands, at, 0);
    let opening = within && fine_scale() && style_of(t) == STYLE_ORNAMENT
        && abs(ornament_face(at, t, quarter).a) < 0.5;
    let texel = frame_texel(v.frame, p);
    let covered = hidden || (within && !opening && v.look.x < 2.5
        && terrain_cell_hides(at, quarter, t, packed, v.depth, sprite_burrowing(v, texel)));
    return sprite_texel_colour(v, p, at, quarter, within, t, texel, covered);
}

// `sprite_colour` without the fine ornament art, for the split grid's sprite
// passes: Chromium 68's SwiftShader has no registers left there for it
// (notes: web-and-webos). Creatures behind an ornament are hidden by whole
// cells, and an ornament's ghost is discarded here: `fs_sprite_ornament_ghost`
// draws it with its art.
fn sprite_colour_without_art(
    v: SpriteOut,
    p: vec2<f32>,
    at: vec2<i32>,
    quarter: vec2<i32>,
    within: bool,
    t: vec4<f32>,
    packed: vec4<f32>,
    hidden: bool,
) -> vec4<f32> {
    if v.look.x > 3.5 {
        if v.look.x > 4.5 {
            discard;
        }
        return cell_ghost(v, v.glow.rgb);
    }
    let texel = frame_texel(v.frame, p);
    let covered = hidden || (within && v.look.x < 2.5
        && loose_cell_hides(at, quarter, t, packed, v.depth, sprite_burrowing(v, texel)));
    return sprite_texel_colour(v, p, at, quarter, within, t, texel, covered);
}

fn sprite_burrowing(v: SpriteOut, texel: vec4<f32>) -> bool {
    return texel.a >= 0.5 && v.look.x < 1.5 && v.look.y > 0.5;
}

// Split sprite passes share the screen cell between plant and terrain tests.
fn sprite_cell(at: vec2<i32>, within: bool) -> vec4<f32> {
    if within {
        return textureLoad(cells, at, 0);
    }
    return vec4<f32>(0.0);
}

fn sprite_plant_source(grid_pos: vec2<f32>, at: vec2<i32>, quarter: vec2<i32>, within: bool, texel: vec4<f32>, band_r: f32) -> GridSource {
    if !within {
        return no_plant_source();
    }
    return grid_source(grid_pos, at, plant_destination(texel, band_r), quarter);
}

// One cell of a placement ghost: see-through over everything and red where
// it doesn't fit.
fn cell_ghost(v: SpriteOut, rgb: vec3<f32>) -> vec4<f32> {
    let tint = select(vec3<f32>(1.0), vec3<f32>(1.0, 0.35, 0.3), v.look.y > 0.5);
    return vec4<f32>(min(rgb * 1.4 + 0.08, vec3<f32>(1.0)) * tint, 0.55);
}

// A ghost cell's colour: the glow slot carries the cell's palette colour, and
// an ornament's ghost at fine scales shows (and is cut to) its art.
fn ornament_ghost_rgb(v: SpriteOut) -> vec3<f32> {
    if v.look.x > 4.5 && fine_scale() {
        let quarter = vec2<i32>(clamp(floor(v.local * 4.0 / v.frame.zw), vec2<f32>(0.0), vec2<f32>(3.0)));
        let art = ornament_sample(i32(v.depth), vec2<i32>(v.frame.xy) * 4 + quarter);
        if art.a == 0.0 {
            discard;
        }
        if art.a > 0.0 {
            return art.rgb;
        }
    }
    return v.glow.rgb;
}

// A creature's or device's colour, `covered` if a plant or rigid body is in
// front of it.
fn sprite_texel_colour(
    v: SpriteOut,
    p: vec2<f32>,
    at: vec2<i32>,
    quarter: vec2<i32>,
    within: bool,
    cell_texel: vec4<f32>,
    t: vec4<f32>,
    covered: bool,
) -> vec4<f32> {
    let texel = vec2<i32>(v.frame.xy + p);
    let k = v.glow.w;
    // Advanced building: in front of the active band, a creature is a ghost
    // or gone. (A placement ghost, looks 3 and up, never is.) One call:
    // the sprite passes have no registers to spare for a second.
    let fade = select(1.0, building_fade(v.band), v.look.x < 2.5);
    if fade <= 0.0 {
        discard;
    }
    if t.a < 0.5 {
        // Only a glowing creature at night draws past its texels: the halo.
        if k <= 0.0 || covered {
            discard;
        }
        let a = halo_alpha(v.frame, p, k);
        if a <= 0.0 {
            discard;
        }
        return vec4<f32>(v.glow.rgb, a * fade);
    }
    if v.look.x > 2.5 {
        // A device's placement ghost (D27): see-through over everything,
        // red where it doesn't fit.
        let tint = select(vec3<f32>(1.0), vec3<f32>(1.0, 0.35, 0.3), v.look.y > 0.5);
        return vec4<f32>(min(t.rgb * 1.4 + 0.08, vec3<f32>(1.0)) * tint, 0.55);
    }
    if covered {
        discard;
    }
    var rgb = t.rgb;
    let grey = vec3<f32>(dot(rgb, vec3<f32>(0.299, 0.587, 0.114)));
    if v.look.x > 1.5 {
        // A corpse: pale and brownish, losing texels as it rots.
        if f32(hash(texel) & 1023u) < v.look.y * 1024.0 {
            discard;
        }
        rgb = mix(rgb, grey * vec3<f32>(0.85, 0.8, 0.7), 0.7);
    } else if v.look.x > 0.5 {
        // An elder: a little greyer.
        rgb = mix(rgb, grey, 0.3);
    }
    let light = tank_light(vec2<f32>(at));
    var lit = depth_cue(rgb, v.depth) * light;
    if v.sheen.w > 0.0 && abs(p.x + 0.5 - floor(v.sheen.w)) < 1.0 {
        // Two snapped columns of painted highlights. The tint is already
        // premultiplied by the blend so dark texels keep their original art.
        let highlight = saturate((grey.x - 0.34) * 5.0);
        lit += (v.sheen.rgb - lit * fract(v.sheen.w)) * highlight;
    }
    if k > 0.0 {
        // Emissive, after the tint: greener than the glow colour itself.
        let e = glow_weight(v.frame, p, t) * k * 1.6;
        lit = min(lit + v.glow.rgb * e * vec3<f32>(0.55, 1.0, 0.55), vec3<f32>(1.0));
    }
    if view.algae.x > 0.0 {
        if within && round(cell_texel.r * 255.0) == view.plant_parts.w {
            let fringe = coat_fringe(at, quarter, fine_scale(), v.depth);
            lit = mix(lit, fringe.rgb * light, fringe.a);
        }
    }
    // Advanced building: in front of the active band, a ghost.
    return vec4<f32>(lit, fade);
}

fn sprite_out(rgb: vec3<f32>, alpha: f32, pos: vec2<f32>) -> vec4<f32> {
    let grid_pos = (pos - view.offset) / view.scale;
    return vec4<f32>(out(front_over(rgb, grid_pos)).rgb, alpha);
}

// The front pane overlays submerged contents while leaving HUD and air clear.
@fragment
fn fs_front_film(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if outside_lens(pos.xy) {
        discard;
    }
    let grid_pos = (pos.xy - view.offset) / view.scale;
    let film = front_film_at(grid_pos);
    if film.a <= 0.0 || hud_at(pos.xy).a > 0.5 {
        discard;
    }
    let cell = floor(grid_pos);
    return vec4<f32>(out(grid_post(film.rgb, cell, view.daylight.rgb)).rgb, film.a);
}

// The camera's screen-space overlay (D29), drawn over its post pass with
// `view.offset` and `view.scale` set to where the view puts the grid (the
// scale is fractional): the palette and cards, and the brush outline (drawn
// as `grid_post` does, as a translucent white over its cells).
@fragment
fn fs_hud(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let h = hud_at(pos.xy);
    if h.a > 0.5 {
        return out(h.rgb);
    }
    let cell = floor((pos.xy - view.offset) / view.scale);
    if view.cursor.w > 0.5 && all(cell >= vec2<f32>(0.0)) && all(cell < view.grid) && in_brush(cell) {
        let edge = !(in_brush(cell + vec2<f32>(1.0, 0.0)) && in_brush(cell - vec2<f32>(1.0, 0.0))
            && in_brush(cell + vec2<f32>(0.0, 1.0)) && in_brush(cell - vec2<f32>(0.0, 1.0)));
        if edge {
            return vec4<f32>(out(vec3<f32>(1.0)).rgb, 0.6);
        }
    }
    discard;
    // HLSL FXC requires a return statement on all control paths even after discard.
    return vec4<f32>(0.0);
}

// Pixel-art magnifying glass overlay: circular metallic bezel, subtle glass
// glint, 4-tick centre reticle, and a 45-degree diagonal handle extending from
// the bottom-right of the rim. Drawn after the circular magnified grid and
// sprites, staying behind the palette strip when the two overlap.
@fragment
fn fs_lens_frame(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if hud_at(pos.xy).a > 0.5 {
        discard;
    }
    let step = max(view.lens.w, 1.0);
    let p = floor((pos.xy - view.lens.xy) / step) + 0.5;
    let r = view.lens.z / step;
    let dist = length(p);

    // Inside the circular glass: subtle edge tint, upper-left curved glass
    // glint, and a 4-tick centre reticle leaving the centred cell clear.
    if dist < r {
        let rel = floor(pos.xy) - view.lens.xy;
        let dc = abs(rel);
        let gap = min(max(3.0, view.lens.z - 5.0), max(3.0, floor(view.scale * 0.5) + 2.0));
        let tick = gap + 4.0;
        let on_x = dc.y < 0.5 && dc.x >= gap && dc.x < tick;
        let on_y = dc.x < 0.5 && dc.y >= gap && dc.y < tick;
        if on_x || on_y {
            return vec4<f32>(out(vec3<f32>(0.957, 0.914, 0.784)).rgb, 0.52);
        }
        // Upper-left curved glass glint (primary crescent + small specular dot).
        let glint_band = dist >= r - 4.8 && dist <= r - 2.6;
        let main_arc = glint_band && p.x < -0.18 * r && p.y < -0.18 * r && abs(p.x - p.y) < r * 0.48;
        let spec_dot = dist >= r - 4.6 && dist <= r - 3.0 && p.x < -0.58 * r && p.y > -0.22 * r && p.y < -0.06 * r;
        if main_arc || spec_dot {
            return vec4<f32>(out(vec3<f32>(0.92, 0.97, 1.0)).rgb, select(0.32, 0.42, spec_dot));
        }
        // Subtle cool inner rim sheen right inside the bezel.
        if dist >= r - 1.0 {
            return vec4<f32>(out(vec3<f32>(0.76, 0.91, 1.0)).rgb, 0.16);
        }
        discard;
    }

    // Circular metallic bezel (4 art pixels thick: dark inner lip, 2-px
    // top-left lit metallic ring, dark outer outline).
    if dist <= r + 4.0 {
        let light = -(p.x + p.y) / max(dist * 1.4142135, 1.0);
        var rgb = vec3<f32>(0.043, 0.071, 0.110); // dark outline (#0b121c)
        if dist < r + 1.0 {
            // Inner recessed lip: darker bottom-right, subtle highlight top-left.
            rgb = select(vec3<f32>(0.075, 0.125, 0.188), vec3<f32>(0.24, 0.34, 0.45), light > 0.35);
        } else if dist < r + 3.0 {
            // Brushed silver-steel bezel with warm ivory top-left highlight.
            if light > 0.38 {
                rgb = vec3<f32>(0.957, 0.914, 0.784);
            } else if light > -0.15 {
                rgb = vec3<f32>(0.580, 0.678, 0.765);
            } else {
                rgb = vec3<f32>(0.235, 0.310, 0.404);
            }
        }
        return vec4<f32>(out(rgb).rgb, 1.0);
    }

    // 45-degree diagonal handle extending down-right from the rim: metallic
    // ferrule collar + shaded walnut grip + metallic pommel ring.
    let along = (p.x + p.y) * 0.70710678;
    let across = (p.x - p.y) * 0.70710678;
    let handle_len = clamp(r * 0.72, 14.0, 44.0);
    let collar_end = r + 7.5;
    let handle_end = r + 3.5 + handle_len;
    let cap_centre = handle_end - 3.6;
    if along >= r + 2.5 && along <= handle_end + 1.0 {
        let in_collar = along < collar_end;
        let half_w = select(3.6, 2.6, in_collar);
        let a_abs = abs(across);
        let in_body = select(
            a_abs <= half_w,
            length(vec2<f32>(along - cap_centre, across)) <= half_w,
            along > cap_centre,
        );
        if in_body {
            let on_edge = select(
                a_abs > half_w - 1.05,
                length(vec2<f32>(along - cap_centre, across)) > half_w - 1.05,
                along > cap_centre,
            );
            var rgb = vec3<f32>(0.043, 0.071, 0.110); // dark outline
            if !on_edge {
                let pommel = along > cap_centre - 1.8 && along < cap_centre + 0.4;
                if in_collar || pommel {
                    // Metallic collar / pommel band matching the bezel.
                    if across > 0.6 {
                        rgb = vec3<f32>(0.92, 0.88, 0.76);
                    } else if across > -0.8 {
                        rgb = vec3<f32>(0.56, 0.66, 0.75);
                    } else {
                        rgb = vec3<f32>(0.24, 0.31, 0.40);
                    }
                } else {
                    // Warm dark walnut grip, lit along upper-right edge.
                    if across > 0.9 {
                        rgb = vec3<f32>(0.58, 0.38, 0.25);
                    } else if across > -1.0 {
                        rgb = vec3<f32>(0.38, 0.23, 0.15);
                    } else {
                        rgb = vec3<f32>(0.22, 0.13, 0.08);
                    }
                }
            }
            return vec4<f32>(out(rgb).rgb, 1.0);
        }
        // Soft drop shadow along the lower-left underside of the handle.
        let in_shadow = across < -half_w && across >= -(half_w + 1.6) && along < handle_end;
        if in_shadow {
            return vec4<f32>(out(vec3<f32>(0.02, 0.04, 0.07)).rgb, 0.42);
        }
    }

    // Soft drop shadow hugging the bottom-right outer rim of the bezel.
    if dist <= r + 5.6 && (p.x + p.y) > 0.0 {
        return vec4<f32>(out(vec3<f32>(0.02, 0.04, 0.07)).rgb, 0.42);
    }

    discard;
    // HLSL FXC requires a return statement on all control paths even after discard.
    return vec4<f32>(0.0);
}

// Centimetre ruler along the bottom and left edges, 0 cm at the bottom-left
// corner. Everything sits on a grid of art pixels (`view.ruler.x` target
// pixels a side) anchored there. The bottom strip is RULER_BOTTOM art rows
// tall, the left strip RULER_LEFT columns wide above it; `ruler.rs` has the
// same sizes and the draw's scissor rectangles.
const RULER_BOTTOM: f32 = 12.0;
const RULER_LEFT: f32 = 19.0;
// First art row of the "cm" unit label on the left strip (5 rows), and the
// first row a numeric label may start on above it.
const RULER_UNIT_ROW: f32 = 13.0;
const RULER_LABEL_ROW: f32 = 18.0;

// 3x5 glyph bitmaps from `font.rs`, one bit per pixel, row-major from the
// top-left: digits 0 to 9, then 10 = c and 11 = m (checked by a test).
fn ruler_glyph(g: u32) -> u32 {
    switch g {
        case 0u: { return 0x7b6fu; }
        case 1u: { return 0x749au; }
        case 2u: { return 0x73e7u; }
        case 3u: { return 0x79e7u; }
        case 4u: { return 0x49edu; }
        case 5u: { return 0x79cfu; }
        case 6u: { return 0x7bcfu; }
        case 7u: { return 0x2527u; }
        case 8u: { return 0x7befu; }
        case 9u: { return 0x79efu; }
        case 10u: { return 0x6270u; }
        case 11u: { return 0x5fc0u; }
        default: { return 0u; }
    }
}

fn ruler_bit(g: u32, col: i32, row: i32) -> bool {
    if col < 0 || col > 2 || row < 0 || row > 4 {
        return false;
    }
    return ((ruler_glyph(g) >> u32(row * 3 + col)) & 1u) == 1u;
}

// `a` modulo `b` for whole numbers held in floats.
fn ruler_mod(a: f32, b: f32) -> f32 {
    return a - b * floor(a / b);
}

// Whether the whole number `n` (under 10000) has ink at column `col`, row
// `row` (0 at the top) of its label: 3x5 digits one column apart.
fn ruler_number_ink(n: i32, col: i32, row: i32) -> bool {
    let digits = 1 + i32(n >= 10) + i32(n >= 100) + i32(n >= 1000);
    if col < 0 || col >= digits * 4 - 1 || (col % 4) == 3 {
        return false;
    }
    let place = digits - 1 - col / 4;
    var divisor = 1;
    if place == 1 {
        divisor = 10;
    } else if place == 2 {
        divisor = 100;
    } else if place == 3 {
        divisor = 1000;
    }
    return ruler_bit(u32((n / divisor) % 10), col % 4, row);
}

fn ruler_number_width(n: f32) -> f32 {
    return 4.0 * (1.0 + f32(n >= 10.0) + f32(n >= 100.0) + f32(n >= 1000.0)) - 1.0;
}

// The art column or row holding the tick of `n` cm.
fn ruler_at(n: f32) -> f32 {
    return floor(n * view.ruler.y / view.ruler.x);
}

// The cm whose tick falls in art column or row `a`, or -1.
fn ruler_tick_cm(a: f32) -> f32 {
    let n = ceil((a * view.ruler.x - 0.001) / view.ruler.y);
    let into = n * view.ruler.y - a * view.ruler.x;
    if into < view.ruler.x - 0.001 && ruler_mod(n, view.ruler.w) == 0.0 {
        return n;
    }
    return -1.0;
}

// Tick length in art pixels: long on labels and every 10 cm, medium every 5.
fn ruler_tick_len(n: f32) -> f32 {
    if ruler_mod(n, 10.0) == 0.0 || ruler_mod(n, view.ruler.z) == 0.0 {
        return 5.0;
    }
    if ruler_mod(n, 5.0) == 0.0 {
        return 3.0;
    }
    return 2.0;
}

// The largest label multiple (in cm) whose tick is at or before `edge` art
// pixels (exclusive of ones that start at `edge` itself).
fn ruler_label_before(edge: f32) -> f32 {
    let step = view.ruler.z;
    return step * (ceil(edge * view.ruler.x / (step * view.ruler.y)) - 1.0);
}

// Ink on the bottom strip: ticks hang up from the edge, labels sit above them
// to the right of their tick.
fn ruler_bottom_ink(art: vec2<f32>, tank_art_w: f32) -> bool {
    let tick = ruler_tick_cm(art.x);
    if tick >= 0.0 && art.y < ruler_tick_len(tick) {
        return true;
    }
    let c = art.x - 2.0;
    if art.y >= 6.0 && art.y < 11.0 && c >= 0.0 {
        let n = ruler_label_before(c + 1.0);
        let start = ruler_at(n);
        if n >= 0.0 && n < 10000.0 && start + 2.0 + ruler_number_width(n) <= tank_art_w {
            return ruler_number_ink(i32(n), i32(c - start), i32(10.0 - art.y));
        }
    }
    return false;
}

// Ink on the left strip: ticks run right from the edge, labels sit just above
// their tick, and "cm" sits above the bottom strip.
fn ruler_left_ink(art: vec2<f32>, tank_art_h: f32) -> bool {
    let tick = ruler_tick_cm(art.y);
    if tick >= 0.0 && art.x < ruler_tick_len(tick) {
        return true;
    }
    let col = i32(art.x) - 6;
    if art.y >= RULER_UNIT_ROW && art.y < RULER_UNIT_ROW + 5.0 && col >= 0 && col < 7 {
        let row = i32(RULER_UNIT_ROW + 4.0 - art.y);
        if col < 3 {
            return ruler_bit(10u, col, row);
        }
        return col >= 4 && ruler_bit(11u, col - 4, row);
    }
    let n = ruler_label_before(art.y);
    let at = ruler_at(n);
    if n >= 1.0 && n < 10000.0 && at >= RULER_LABEL_ROW && at + 6.0 <= tank_art_h {
        let row = art.y - (at + 1.0);
        if row >= 0.0 && row < 5.0 {
            return ruler_number_ink(i32(n), col, i32(4.0 - row));
        }
    }
    return false;
}

// The centimetre ruler: a translucent backing strip along the bottom and left
// edges with pale pixel-art ticks and numbers on it. The palette and cards stay
// on top.
@fragment
fn fs_ruler(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = view.ruler.x;
    let tank = view.grid * view.scale;
    // Whole pixels from the tank's left and bottom edges.
    let rel = vec2<f32>(floor(pos.x - view.offset.x), floor(view.offset.y + tank.y - pos.y));
    let art = floor(rel / px);
    let in_bottom = art.y < RULER_BOTTOM;
    if px <= 0.0 || any(rel < vec2<f32>(0.0)) || any(rel >= tank) || !(in_bottom || art.x < RULER_LEFT)
        || hud_at(pos.xy).a > 0.5 {
        discard;
    }
    var ink = false;
    if in_bottom {
        ink = ruler_bottom_ink(art, floor(tank.x / px));
        if !ink && art.x < RULER_LEFT {
            let v_tick = ruler_tick_cm(art.y);
            if v_tick >= 1.0 {
                let len = ruler_tick_len(v_tick);
                // Keep a 1-art-px gutter beside the corner "0" label (art.y 6..11, art.x 2..4).
                let max_x = select(len, min(len, 1.0), art.y >= 6.0 && art.y < 11.0);
                ink = art.x < max_x;
            }
        }
    } else {
        ink = ruler_left_ink(art, floor(tank.y / px));
    }
    if ink {
        return vec4<f32>(out(vec3<f32>(0.957, 0.914, 0.784)).rgb, 1.0);
    }
    // The backing is black in OLED mode so the tank stays true black.
    let backing = select(vec3<f32>(0.043, 0.071, 0.110), vec3<f32>(0.0), view.algae.w > 0.5);
    return vec4<f32>(out(backing).rgb, 0.62);
}

// Occasional shafts, one-art-texel motes and surface glints, with their own
// additive draw. Position and light are quantized in tank space, including
// in the lens. Motes and glints are one-texel quads: a glint is flagged in
// `light.w` and moved by `light.x` texels sideways and `shape.z` up or down.
struct LightBeamVertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) shape: vec4<f32>,
    @location(1) @interpolate(flat) light: vec4<f32>,
};

// Typical encoded colour of lit open water, where the shafts show.
const LIGHT_BEAM_WATER = vec3<f32>(0.10, 0.26, 0.41);

fn beam_texels_per_cell() -> f32 {
    return select(select(1.0, 2.0, u32(view.scale) % 2u == 0u), 4.0, fine_scale());
}

@vertex
fn vs_light_beams(
    @builtin(vertex_index) vertex: u32,
    @location(0) shape: vec4<f32>,
    @location(1) light: vec4<f32>,
) -> LightBeamVertex {
    let uv = vec2<f32>(
        select(0.0, 1.0, vertex == 1u || vertex == 4u || vertex == 5u),
        select(0.0, 1.0, vertex == 2u || vertex == 3u || vertex == 5u),
    );
    let texels = beam_texels_per_cell();
    var cell = (floor(shape.xy * texels) + uv + select(vec2<f32>(0.0), vec2<f32>(light.x, shape.z), light.w > 0.5)) / texels;
    if light.z < 0.5 {
        let depth = uv.y * shape.w;
        let width = light.x * (1.0 + 0.45 * uv.y) + 1.0 / texels;
        cell = shape.xy + vec2<f32>(shape.z * depth + (uv.x * 2.0 - 1.0) * width, depth);
    }
    let screen = (view.offset + cell * view.scale) / view.target_size.xy;
    var result: LightBeamVertex;
    result.pos = vec4<f32>(screen * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    result.shape = shape;
    result.light = light;
    return result;
}

@fragment
fn fs_light_beams(v: LightBeamVertex) -> @location(0) vec4<f32> {
    let texels = beam_texels_per_cell();
    let cell = (floor((v.pos.xy - view.offset) / view.scale * texels) + 0.5) / texels;
    // A glint's arm may reach a texel above the surface; nothing else may.
    let reach = select(0.0, 1.0 / texels, v.light.w > 0.5);
    if cell.y < view.surface_row - reach || any(cell < vec2<f32>(0.0)) || any(cell >= view.grid)
        || outside_lens(v.pos.xy) || hud_at(v.pos.xy).a > 0.5 {
        discard;
    }
    var strength = 0.42;
    var colour = vec3<f32>(1.0, 0.91, 0.71);
    if v.light.w > 0.5 {
        // A glint: a brighter, whiter point on the surface texel row.
        strength = 0.85;
        colour = vec3<f32>(1.0, 0.97, 0.88);
    }
    if v.light.z < 0.5 {
        let depth = cell.y - v.shape.y;
        let fraction = clamp(depth / v.shape.w, 0.0, 1.0);
        let width = v.light.x * (1.0 + 0.45 * fraction);
        let across = abs(cell.x - v.shape.x - v.shape.z * depth) / width;
        let edges = 1.0 - smoothstep(0.09, 1.0, across);
        strength = 0.105 * edges * (1.0 - smoothstep(0.05, 1.0, fraction));
    }
    // Same UVs as tank_light, using the direct visibility channel. Dim
    // penumbras stay soft and an opaque caster cuts the shaft off below it.
    let visibility = textureSampleLevel(lightmap, light_sampler, cell * view.light_dir.zw, 0.0).a;
    let gain = strength * v.light.y * smoothstep(0.10, 0.90, visibility);
    // `strength` is the lift in encoded space, as on the web canvas. An sRGB
    // target adds in linear light, so give it the linear amount that lifts
    // the encoded value over open water the same distance.
    let encoded = colour * tint_hue() * gain;
    let linear = srgb_to_linear(LIGHT_BEAM_WATER + encoded) - srgb_to_linear(LIGHT_BEAM_WATER);
    return vec4<f32>(select(encoded, linear, view.srgb_target > 0.5), 0.0);
}

const CAUSTIC_DEPTH: i32 = 4;

// The ground that sunlight ripples on: the substrates, hardscape and wood.
fn caustic_ground(style: i32) -> bool {
    return (style >= STYLE_SAND && style <= STYLE_DRIFTWOOD)
        || style == STYLE_DRAGON_STONE || style == STYLE_SEIRYU;
}

// Dappled ripple light, in cell units `q`: thin, broken filaments (x: 0, 0.5
// or 1) where two slow waves cancel, and the slightly dimmer patches between
// the drifting low-frequency gate's lit parts (y: 0 to 1, soft), so the filaments
// read on pale sand as well as dark rock. `t` only changes with the phase
// step, so a settled tank holds one pattern between redraws.
fn caustic_level(q: vec2<f32>, t: f32) -> vec2<f32> {
    let a = sin(q.x * 1.7 + t * 0.9 + 1.5 * sin(q.y * 1.1 - t * 0.5));
    let b = sin(q.y * 2.3 - t * 0.7 + 1.2 * sin(q.x * 0.9 + t * 0.6));
    let core = smoothstep(0.80, 0.95, 1.0 - abs(a + b) * 0.5);
    let gate = sin(q.x * 0.55 + t * 0.3 + sin(q.y * 0.7)) * sin(q.y * 0.9 - t * 0.25 + q.x * 0.2);
    let strength = core * smoothstep(-0.3, 0.3, gate);
    return vec2<f32>((step(0.12, strength) + step(0.5, strength)) * 0.5, smoothstep(0.1, -0.6, gate));
}

// The daylight tint's hue at full brightness. The scalar daylight is already
// in an effect's own fade, so only the colour should come from the tint.
fn tint_hue() -> vec3<f32> {
    return view.daylight.rgb / max(max(view.daylight.r, view.daylight.g), max(view.daylight.b, 1e-3));
}

// Typical ground behind a caustic, to match a blend in linear light to one in
// encoded space (see `caustic_alpha`).
const CAUSTIC_GROUND = vec3<f32>(0.55, 0.50, 0.40);

// An sRGB target blends in linear light, the web canvas and other targets in
// encoded space. Give the linear blend the alpha that moves the encoded
// ground colour as far as the encoded blend does, as the beams do for water.
fn caustic_alpha(alpha: f32, colour: vec3<f32>) -> f32 {
    if view.srgb_target < 0.5 {
        return alpha;
    }
    let linear_ground = srgb_to_linear(CAUSTIC_GROUND);
    let moved = srgb_to_linear(mix(CAUSTIC_GROUND, colour, alpha)).g - linear_ground.g;
    let span = srgb_to_linear(colour).g - linear_ground.g;
    return select(alpha, clamp(moved / span, 0.0, 1.0), abs(span) > 1e-4);
}

// The caustic light on the ground texel `texel` (with bands `packed`) at
// `grid_pos`: an encoded colour and the alpha to blend it over the ground, or
// zero alpha where none falls. The lightmap's direct visibility keeps shadowed
// tops plain, and `view.caustics.x` is zero when the sun is down or lighting
// is off. Advanced building's fade multiplies the alpha in the caller.
fn caustic_light(at: vec2<i32>, grid_pos: vec2<f32>, texel: vec4<f32>, packed: vec4<f32>) -> vec4<f32> {
    let none = vec4<f32>(0.0);
    if view.caustics.x <= 0.0 || oled() || overlay_enabled() || f32(at.y) < view.surface_row
        || packed.a > 0.0 {
        return none;
    }
    let flags = material_flags(texel);
    if !caustic_ground(flags & 127) {
        return none;
    }
    // Only the texels the ground is drawn in: a round stone's cell and a
    // substrate's trimmed top are partly water.
    let mat = i32(round(texel.r * 255.0));
    let quarter = quarter_of(grid_pos, floor(grid_pos));
    if select(!substrate_drawn(at, mat, quarter),
        !rigid_drawn(at, mat, outline_of(texel), quarter, fine_scale()), (flags & 128) != 0) {
        return none;
    }
    // How far below open water this cell is, up to CAUSTIC_DEPTH cells: the
    // light dapples the top of a bed or rock and fades as it goes down.
    var below = 0.0;
    for (var k = 1; k <= CAUSTIC_DEPTH; k++) {
        if is_open_fluid(at - vec2<i32>(0, k), -1) {
            below = f32(k);
            break;
        }
    }
    if below < 0.5 {
        return none;
    }
    // Light ripples on flat upward faces: a bed's top or a flat stone, not
    // the shoulder of a round one. Each of the two neighbours either side
    // counts when it is the same material with open water above it, as the
    // topmost cell is.
    let top = at - vec2<i32>(0, i32(below) - 1);
    var flat_face = 0.0;
    for (var side = -1; side <= 1; side += 2) {
        for (var reach = 1; reach <= 2; reach++) {
            let beside = top + vec2<i32>(reach * side, 0);
            if same_mat(beside, mat) && !same_mat(beside - vec2<i32>(0, 1), mat) {
                flat_face += 0.25;
            }
        }
    }
    let flatness = 0.16 + 0.84 * smoothstep(0.2, 0.7, flat_face);
    let texels = beam_texels_per_cell();
    let q = (floor(grid_pos * texels) + 0.5) / texels;
    let level = caustic_level(q, view.caustics.y * 0.45);
    // The light reaching the open cell above the face, fading down the cell
    // and softer at the bed's depth.
    let visibility = textureSampleLevel(lightmap, light_sampler, (q - vec2<f32>(0.0, below)) * view.light_dir.zw, 0.0).a;
    let face = 1.0 - 0.9 * (below - 1.0 + fract(grid_pos.y)) / f32(CAUSTIC_DEPTH);
    let softer = mix(1.0, 0.7, clamp((q.y - view.surface_row) / max(view.grid.y - view.surface_row, 1.0), 0.0, 1.0));
    // A low-contrast blend: warm light along the filaments and a faint dim
    // in the patches between them.
    let amount = view.caustics.x * face * softer * flatness * smoothstep(0.10, 0.90, visibility);
    let bright = level.x > 0.0;
    let colour = select(vec3<f32>(0.04, 0.10, 0.18), vec3<f32>(1.0, 0.95, 0.80) * tint_hue(), bright);
    let alpha = amount * select(0.07 * level.y, 0.40 + 0.35 * level.x, bright);
    return vec4<f32>(colour, alpha);
}

// The split grid's caustics, blended over the ground pass and before the
// plant passes, the sprites and the front film, which cover them. The
// one-pass grid blends `caustic_light` into the ground inside `fs_main`.
@fragment
fn fs_caustics(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let grid_pos = (pos.xy - view.offset) / view.scale;
    let at = vec2<i32>(floor(grid_pos));
    if outside_lens(pos.xy) || !inside(at) || hud_at(pos.xy).a > 0.5 {
        discard;
    }
    let texel = textureLoad(cells, at, 0);
    let packed = textureLoad(bands, at, 0);
    let light = caustic_light(at, grid_pos, texel, packed);
    if light.a <= 0.0 {
        discard;
    }
    // Advanced building hides or ghosts the ground and its caustics with it.
    let fade = terrain_fade(at, visual_ground_depth(packed), texel, quarter_of(grid_pos, floor(grid_pos)));
    let alpha = light.a * fade;
    if alpha <= 0.002 {
        discard;
    }
    // The ground pass already carries the debug tint and brush outline, which
    // are affine in the colour, so tint the caustic colour the same way and
    // the blend commutes with them.
    let tinted = grid_post(light.rgb, floor(grid_pos), vec3<f32>(1.0));
    return vec4<f32>(out(tinted).rgb, caustic_alpha(alpha, tinted));
}
