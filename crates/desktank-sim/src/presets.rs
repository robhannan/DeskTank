//! New Tank configuration shared by every host: the starter presets, the
//! tank's physical size in centimetres and the initial settings.
//!
//! A [`NewTankConfig`] builds a [`World`] deterministically from its seed, so
//! the desktop app, the web build and the Android Dream make the same tank
//! for the same choices. Presets only lay out materials, hardscape and
//! devices, and the planted ones whole plants (`planted.rs`); they hold no OS
//! or GPU code (SPEC §2.1).

mod planted;

use std::ops::Range;

use rand_core::Rng;
use rand_pcg::Pcg32;

use crate::material::MaterialId;
use crate::rng::splitmix64;
use crate::species::CELLS_PER_CM;
use crate::{
    Brush, DEFAULT_CREATURE_CAP, DEFAULT_TIME_RATIO, DEPTH_BANDS, DeviceKind, MaterialTable,
    Placeable, Rect, World, WorldConfig, WorldError,
};

/// A starter layout for a new tank.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TankPreset {
    /// Water and air only.
    #[default]
    Empty,
    /// A Nature aquascape: a sloped aquasoil bed, a driftwood and rock focal
    /// point, stems, rosettes, a carpet or sand, epiphytes and moss.
    Nature,
    /// An Iwagumi: one main stone and a few smaller ones of the same kind
    /// on sloped aquasoil, over a low carpet.
    Iwagumi,
    /// A Dutch aquascape: a terraced bed planted edge to edge with dense,
    /// contrasting streets of one species each and no hardscape.
    Dutch,
    /// A contoured gravel bed with rock accents, one random ornament and,
    /// optionally, starter equipment: no plants or creatures.
    Artificial,
}

impl TankPreset {
    /// Every preset, in the order a picker lists them.
    pub const ALL: &'static [Self] = &[
        Self::Empty,
        Self::Nature,
        Self::Iwagumi,
        Self::Dutch,
        Self::Artificial,
    ];

    /// Its stable slug, for settings, command lines and URLs.
    #[must_use]
    pub fn id(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Nature => "nature",
            Self::Iwagumi => "iwagumi",
            Self::Dutch => "dutch",
            Self::Artificial => "artificial",
        }
    }

    /// Its display name.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Empty => "Empty",
            Self::Nature => "Nature",
            Self::Iwagumi => "Iwagumi",
            Self::Dutch => "Dutch",
            Self::Artificial => "Artificial",
        }
    }

    /// One line saying what the preset makes.
    #[must_use]
    pub fn description(&self) -> &'static str {
        match self {
            Self::Empty => "A tank of clean water and nothing else: build it from scratch.",
            Self::Nature => {
                "Driftwood and rock on sloped aquasoil, with stems, rosettes, moss and ferns."
            }
            Self::Iwagumi => {
                "A main stone and its companions on sloped aquasoil over a low carpet."
            }
            Self::Dutch => {
                "Terraced aquasoil planted edge to edge with streets of contrasting plants."
            }
            Self::Artificial => {
                "A coloured gravel bed with a few rocks, a random ornament, a filter and a bubbler. No plants."
            }
        }
    }

    /// The preset whose [`id`](Self::id) is `id`, ignoring ASCII case.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|p| p.id().eq_ignore_ascii_case(id))
    }
}

/// A tank of `width` × `height` cells in centimetres, at
/// [`CELLS_PER_CM`] cells per centimetre.
#[must_use]
#[allow(clippy::cast_precision_loss)] // Tank sides are at most 8192 cells.
pub fn dimensions_cm(width: usize, height: usize) -> (f32, f32) {
    (width as f32 / CELLS_PER_CM, height as f32 / CELLS_PER_CM)
}

/// Everything a host chooses when it makes a new tank.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NewTankConfig {
    /// Size, seed and water level.
    pub world: WorldConfig,
    /// The starter layout.
    pub preset: TankPreset,
    /// Whether the preset places its starter devices (presets with none
    /// ignore it).
    pub include_devices: bool,
    /// Whether the preset lays its scape out in deliberate depth bands
    /// (advanced building, #188): background stems and tall plants towards
    /// the back, hardscape and rosettes in the midground, carpets and
    /// foreground plants in front, and devices against the back glass. The
    /// substrate slopes across the bands too (D31): a low band-0 front at
    /// the glass rising band by band towards the back, with the bed taller
    /// where the scape is, and a Dutch tank adds foreground and midground
    /// plant layers. The bands are drawn from their own stream, and a tank
    /// built with this off is exactly as it always was.
    pub layered: bool,
    /// Easy mode: only old age kills (D4).
    pub easy_mode: bool,
    /// The most creatures the tank holds (clamped like
    /// [`World::set_creature_cap`]).
    pub population_cap: u16,
    /// The life-time multiplier (clamped like [`World::set_time_ratio`]).
    pub time_ratio: f32,
}

impl Default for NewTankConfig {
    fn default() -> Self {
        Self {
            world: WorldConfig::default(),
            preset: TankPreset::Empty,
            include_devices: true,
            layered: false,
            easy_mode: false,
            population_cap: u16::try_from(DEFAULT_CREATURE_CAP).unwrap_or(u16::MAX),
            time_ratio: DEFAULT_TIME_RATIO,
        }
    }
}

impl NewTankConfig {
    /// The tank's width and height in centimetres.
    #[must_use]
    pub fn dimensions_cm(&self) -> (f32, f32) {
        dimensions_cm(self.world.width, self.world.height)
    }

    /// Builds the tank with the built-in materials.
    ///
    /// # Errors
    ///
    /// Returns an error if the built-in materials are invalid or the size or
    /// water level is out of range.
    pub fn build(&self) -> Result<World, WorldError> {
        let materials =
            MaterialTable::builtin().map_err(|e| WorldError::Materials(e.to_string()))?;
        self.build_with_materials(materials)
    }

    /// Builds the tank with `materials`.
    ///
    /// # Errors
    ///
    /// Returns an error if the size or water level is out of range or the
    /// table lacks a material the preset uses.
    pub fn build_with_materials(&self, materials: MaterialTable) -> Result<World, WorldError> {
        let mut world = World::new(self.world, materials)?;
        let plan = Plan {
            seed: self.world.seed,
            include_devices: self.include_devices,
            layered: self.layered,
            bed_cap: crate::world::water_rows(
                self.world.width.min(self.world.height),
                self.world.water_level,
            ) / 3,
        };
        match self.preset {
            TankPreset::Empty => {}
            TankPreset::Nature => planted::nature(&mut world, plan)?,
            TankPreset::Iwagumi => planted::iwagumi(&mut world, plan)?,
            TankPreset::Dutch => planted::dutch(&mut world, plan)?,
            TankPreset::Artificial => artificial(&mut world, plan)?,
        }
        // Presets build in a band only while placing; never leave one set.
        world.set_build_band(None);
        world.set_easy_mode(self.easy_mode);
        world.set_creature_cap(usize::from(self.population_cap));
        world.set_time_ratio(self.time_ratio);
        Ok(world)
    }
}

impl World {
    /// A world made from a [`NewTankConfig`] with the built-in materials
    /// (see [`NewTankConfig::build`]).
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`NewTankConfig::build`].
    pub fn from_new_tank(config: &NewTankConfig) -> Result<World, WorldError> {
        config.build()
    }
}

/// Mixed into the seed so the layout stream differs from the world's own.
const LAYOUT_SALT: u64 = 0xA27F_1C0D_5EED_7A4B;
/// Mixed in again for the band stream, which a layered preset draws its
/// depth bands from so the layout stream is the same with or without them.
const BAND_SALT: u64 = 0x0DE9_7B4A_D5C1_B00D;

/// What a preset is built from: the seed and the host's choices.
#[derive(Clone, Copy)]
struct Plan {
    seed: u64,
    include_devices: bool,
    /// Lay out depth bands ([`NewTankConfig::layered`]).
    layered: bool,
    /// A third of the water rows at the equivalent landscape height.
    bed_cap: usize,
}

/// A depth band range, inclusive, from the front glass (0) to the back
/// (`DEPTH_BANDS` − 1) a layered preset picks a band from.
type Depth = (u8, u8);

/// Carpets and foreground plants: the front bands.
const FRONT: Depth = (0, 2);
/// Rosettes, crypts and the like: the midground.
const MID: Depth = (2, 5);
/// Background stems and tall plants: the back bands.
const BACK: Depth = (5, 7);
/// Hardscape's front band: the focal piece takes the nearer of these and
/// its companions sit a band or two behind it.
const HARDSCAPE: Depth = (2, 5);

/// The band stream of a layered preset: it picks bands, and nothing when
/// the preset isn't layered.
struct Bands(Option<Pcg32>);

impl Bands {
    fn new(plan: Plan, salt: u64) -> Self {
        Self(plan.layered.then(|| {
            Pcg32::new(
                splitmix64(plan.seed ^ LAYOUT_SALT ^ BAND_SALT ^ salt),
                0xba2d,
            )
        }))
    }

    /// A band in `lo..=hi`, or `None` when not layered.
    fn pick(&mut self, (lo, hi): Depth) -> Option<u8> {
        let rng = self.0.as_mut()?;
        let band = between(rng, usize::from(lo), usize::from(hi));
        u8::try_from(band).ok()
    }

    /// The front band of a focal piece of hardscape, and a way to pick its
    /// companions' (a band or two behind it, within [`HARDSCAPE`]).
    fn focal(&mut self) -> Option<u8> {
        self.pick((HARDSCAPE.0, HARDSCAPE.0 + 1))
    }

    fn companion(&mut self, focal: Option<u8>) -> Option<u8> {
        let f = focal?;
        self.pick((f + 1, (f + 2).min(HARDSCAPE.1)))
    }
}

/// The fewest bed rows a depth band of a layered substrate slope spans, so
/// the front glass always shows a couple of band-0 rows.
const MIN_ROWS_PER_BAND: usize = 2;

/// How a layered bed's substrate steps through the depth bands: the grain
/// `row` rows above the floor sits in band `row / per_band`, never past
/// `top`. A band depends only on the height above the floor, so a settled
/// column's bands never decrease going up and a grain never sits diagonally
/// above a band that would let it fall through (D31): the bed stays put
/// when ticked. The bands a column reaches follow its height: low at the
/// front glass in band 0, rising towards the back where the bed is taller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layering {
    per_band: usize,
    top: u8,
}

impl Layering {
    /// Bands for a bed with column heights `profile`, reaching band `top`
    /// (at most the last band) at its tallest column.
    fn new(profile: &[usize], top: u8) -> Self {
        let top = top.min(DEPTH_BANDS - 1);
        let tallest = profile.iter().copied().max().unwrap_or(0);
        Self {
            per_band: tallest
                .div_ceil(usize::from(top) + 1)
                .max(MIN_ROWS_PER_BAND),
            top,
        }
    }

    /// Number of rows accessible from the floor through this band.
    fn rows_through(self, band: u8) -> usize {
        (usize::from(band) + 1) * self.per_band
    }

    /// The band of the grain `row` rows above the floor.
    fn band(self, row: usize) -> u8 {
        u8::try_from((row / self.per_band).min(usize::from(self.top))).unwrap_or(self.top)
    }

    /// The band of the topmost grain of a column `height` rows tall: the
    /// nearest band a plant can root in there.
    fn top_band(self, height: usize) -> u8 {
        self.band(height.saturating_sub(1))
    }
}

/// Fills columns `x0..x1`, rows `rows` above the floor, with `material`.
/// Layered, it fills each run of rows in its own depth band; otherwise it is
/// one plain fill.
fn fill_banded(
    world: &mut World,
    (x0, x1): (usize, usize),
    rows: Range<usize>,
    material: MaterialId,
    brush: Brush,
    layering: Option<Layering>,
) -> Result<(), WorldError> {
    let h = world.height();
    let (lo, hi) = (rows.start, rows.end.min(h));
    let Some(layers) = layering else {
        if lo < hi {
            world.fill_rect(rect(x0, h - hi, x1, h - lo), material, brush)?;
        }
        return Ok(());
    };
    let mut row = lo;
    while row < hi {
        let band = layers.band(row);
        let mut end = row + 1;
        while end < hi && layers.band(end) == band {
            end += 1;
        }
        world.set_build_band(Some(band));
        let filled = world.fill_rect(rect(x0, h - end, x1, h - row), material, brush);
        world.set_build_band(None);
        filled?;
        row = end;
    }
    Ok(())
}

/// The bed is this share (percent) of the shorter side at its lowest and
/// highest.
const BED_LOW_PCT: usize = 8;
const BED_HIGH_PCT: usize = 12;

fn bed_range(side: usize, cap: usize, lo: usize, hi: usize) -> (usize, usize) {
    let low = (side * lo / 100).max(2).min(cap);
    let high = (side * hi / 100).clamp(low, cap);
    (low, high)
}

/// Portrait tanks hang the filter near the surface. Bed mounts still get
/// the midpoint so they can drop onto the bed using normal placement.
fn device_y(world: &World, kind: DeviceKind) -> i64 {
    let surface = world.surface_row();
    let rows = world.height() - surface;
    let down = if world.height() > world.width() && kind == DeviceKind::InternalFilter {
        rows * 3 / 10
    } else {
        rows / 2
    };
    i64::try_from(surface + down).unwrap_or(0)
}

/// A uniform value in `lo..=hi` (`hi` raised to `lo` if smaller).
fn between(rng: &mut Pcg32, lo: usize, hi: usize) -> usize {
    let span = u64::try_from(hi.max(lo) - lo).map_or(1, |d| d.saturating_add(1));
    lo + usize::try_from(u64::from(rng.next_u32()) % span).unwrap_or(0)
}

fn rect(x0: usize, y0: usize, x1: usize, y1: usize) -> Rect {
    Rect { x0, y0, x1, y1 }
}

/// The bed's height above the floor in each column: seeded control points
/// joined by smoothstep ramps, integer-only so every platform agrees.
fn bed_profile(rng: &mut Pcg32, width: usize, low: usize, high: usize) -> Vec<usize> {
    let spacing = (width / 6).max(8);
    let points: Vec<usize> = (0..=width / spacing + 1)
        .map(|_| between(rng, low, high))
        .collect();
    let sp = i64::try_from(spacing).unwrap_or(8);
    let unit = sp * sp * sp;
    (0..width)
        .map(|x| {
            let seg = x / spacing;
            let along = i64::try_from(x % spacing).unwrap_or(0);
            let to_i = |v: usize| i64::try_from(v).unwrap_or(0);
            let from = to_i(points[seg]);
            let to = to_i(points[seg + 1]);
            // Smoothstep 3t² − 2t³ over 0..=spacing, scaled by spacing³.
            let step = along * along * (3 * sp - 2 * along);
            let v = (from * unit + (to - from) * step + unit / 2) / unit;
            usize::try_from(v).unwrap_or(0)
        })
        .collect()
}

/// Sets one random ornament on a levelled patch of the bed, clear of
/// `keep_clear` columns, and glues it. Tries the chosen ornament first and
/// then the others, so a tank places one whenever any of them fits. Returns
/// the columns it covers.
fn place_ornament(
    world: &mut World,
    rng: &mut Pcg32,
    profile: &mut [usize],
    keep_clear: &[(usize, usize)],
    band: Option<u8>,
    layering: Option<Layering>,
) -> Result<Option<(usize, usize)>, WorldError> {
    let w = world.width();
    let ornaments: Vec<Placeable> = Placeable::ALL
        .into_iter()
        .filter(|p| p.device().is_none())
        .collect();
    let first = between(rng, 0, ornaments.len().saturating_sub(1));
    let slots = (0..ornaments.len()).map(|i| ornaments[(first + i) % ornaments.len()]);
    for what in slots {
        let Some(material) = world.materials().id(what.material_name()) else {
            continue;
        };
        let Some((ow, oh)) = world
            .materials()
            .get(material)
            .and_then(|m| m.ornament.as_ref())
            .map(crate::ornament::OrnamentArt::size)
        else {
            continue;
        };
        if ow + 2 > w {
            continue;
        }
        for _ in 0..24 {
            let x0 = between(rng, 1, w - ow - 1);
            let span = (x0, x0 + ow);
            // Level the bed under it to its highest column, so the ornament
            // sits on gravel without overlapping any.
            let level = profile[span.0..span.1].iter().copied().max().unwrap_or(0);
            let top = world.height().saturating_sub(level + oh);
            if keep_clear
                .iter()
                .any(|&(a, b)| span.0 < b + 2 && a < span.1 + 2)
                || top < world.surface_row() + 2
                || level + oh > world.height()
            {
                continue;
            }
            // `place` centres on the cell, rounding the same way it clamps.
            let (cx, cy) = (x0 + ow / 2, top + oh / 2);
            let at = |v: usize| i64::try_from(v).unwrap_or(0);
            world.set_build_band(band);
            let placed = world.place(what, at(cx), at(cy));
            world.set_build_band(None);
            if placed? == 0 {
                continue;
            }
            let gravel = crate::scene::material(world, "clown_vomit_gravel")?;
            // Raise the bed to the ornament's base; pouring leaves it alone.
            // A layered bed pours each new row in its depth band, so the
            // columns under the ornament stay sorted.
            fill_banded(world, span, 0..level, gravel, Brush::Pour, layering)?;
            profile[span.0..span.1].fill(level);
            let body = world.bodies().find(|b| b.material == material);
            if let Some(body) = body {
                world.set_anchored(body.id, true);
            }
            return Ok(Some(span));
        }
    }
    Ok(None)
}

/// The Artificial preset: gravel bed, (optionally) devices, one ornament,
/// then rocks.
fn artificial(world: &mut World, plan: Plan) -> Result<(), WorldError> {
    let include_devices = plan.include_devices;
    let mut bands = Bands::new(plan, 0);
    let (w, h) = (world.width(), world.height());
    let gravel = crate::scene::material(world, "clown_vomit_gravel")?;
    let rock = crate::scene::material(world, "rock")?;
    let mut rng = Pcg32::new(splitmix64(plan.seed ^ LAYOUT_SALT), 0x5ced);

    // A gentle bed, never more than a third of the water so small tanks
    // keep room above it.
    let surface = world.surface_row();
    let side = w.min(h);
    let (low, high) = bed_range(side, plan.bed_cap, BED_LOW_PCT, BED_HIGH_PCT);
    let mut profile = bed_profile(&mut rng, w, low, high);
    // A layered gravel bed slopes gently from band 0 at the front glass to
    // band 3 where it is tallest.
    let layering = plan.layered.then(|| Layering::new(&profile, 3));
    if low > 0 {
        for (x, &height) in profile.iter().enumerate() {
            fill_banded(
                world,
                (x, x + 1),
                0..height,
                gravel,
                Brush::Replace,
                layering,
            )?;
        }
    }

    // Devices go in first so the rocks can keep clear of where they landed.
    let mut keep_clear: Vec<(usize, usize)> = Vec::new();
    // Devices keep their default depth, against the back glass.
    world.set_build_band(None);
    let filter_left = include_devices && rng.next_u32() & 1 == 0;
    if include_devices {
        let w_i = i64::try_from(w).unwrap_or(0);
        let filter_x = if filter_left { 0 } else { w_i - 1 };
        let bubbler_pct = if filter_left { 55..=80 } else { 20..=45 };
        let bubbler_x = i64::try_from(between(
            &mut rng,
            w * bubbler_pct.start() / 100,
            w * bubbler_pct.end() / 100,
        ))
        .unwrap_or(0);
        for (kind, x) in [
            (DeviceKind::InternalFilter, filter_x),
            (DeviceKind::Bubbler, bubbler_x),
        ] {
            if let Some(id) = world.add_device(kind, x, device_y(world, kind), false)?
                && let Some(d) = world.device(id)
            {
                let width = world.device_kinds().get(kind).size.0;
                keep_clear.push((d.x, d.x + width));
            }
        }
    }

    // On a portrait grid build vertically before reserving a spot for the
    // smaller ornament. The tower and the bubbler occupy opposite sides.
    let focal = bands.focal();
    let tower = if h > w {
        artificial_tower(world, &profile, rock, bands.companion(focal), filter_left)?
    } else {
        None
    };
    keep_clear.extend(tower);
    let ornament = place_ornament(world, &mut rng, &mut profile, &keep_clear, focal, layering)?;
    keep_clear.extend(ornament);
    if tower.is_some() {
        return Ok(());
    }

    // Two to four rocks sitting in the bed, glued so they never shift.
    let count = between(&mut rng, 2, 4);
    let max_r = (side / 14).min(w / 20).max(2);
    let min_r = (side / 28).clamp(1, max_r);
    let mut rocks: Vec<(usize, usize)> = Vec::new(); // (cx, r)
    for _ in 0..count {
        for _ in 0..24 {
            let r = between(&mut rng, min_r, max_r);
            let cx = between(&mut rng, r + 1, w.saturating_sub(r + 2).max(r + 1));
            let clear = |(a, b): (usize, usize)| cx + r + 2 <= a || b + r + 2 <= cx;
            let apart = |(ox, or): (usize, usize)| cx.abs_diff(ox) > r + or + 2;
            if cx + r >= w
                || !keep_clear.iter().copied().all(clear)
                || !rocks.iter().copied().all(apart)
            {
                continue;
            }
            // Centre half a radius above the bed, so the rock is half sunk
            // and its top stays well under the surface.
            let top = h - profile[cx];
            let cy = top.saturating_sub(r / 2);
            if cy < surface + r + 2 || cy + r >= h {
                continue;
            }
            let (px, py) = (
                i64::try_from(cx).unwrap_or(0),
                i64::try_from(cy).unwrap_or(0),
            );
            world.set_build_band(bands.companion(focal));
            let painted = world.paint(px, py, u32::try_from(r).unwrap_or(1), rock, Brush::Replace);
            world.set_build_band(None);
            painted?;
            if let Some(body) = world.body_at(cx, cy) {
                world.set_anchored(body, true);
            }
            rocks.push((cx, r));
            break;
        }
    }
    Ok(())
}

/// A cairn of overlapping cobbles on the filter side, below the device.
fn artificial_tower(
    world: &mut World,
    profile: &[usize],
    rock: MaterialId,
    band: Option<u8>,
    left: bool,
) -> Result<Option<(usize, usize)>, WorldError> {
    let (width, height) = (world.width(), world.height());
    let radius = width * 14 / 100;
    let water = height - world.surface_row();
    if radius < 3 || water < 16 {
        return Ok(None);
    }
    let x = if left {
        width / 4
    } else {
        width - 1 - width / 4
    };
    let bed = height - profile[x];
    let rise = (water * 43 / 100).min(bed.saturating_sub(world.surface_row() + 2) / 2);
    if rise < 5 {
        return Ok(None);
    }
    let peak = bed - rise;
    let int = |v| i64::try_from(v).unwrap_or(0);
    let mut body = None;
    let mut y = bed + radius / 4;
    let mut stagger = false;
    let mut bounds = (x, x + 1);
    world.set_build_band(band);
    let result = loop {
        let r = radius.midpoint(radius * y.saturating_sub(peak).min(rise) / rise);
        let cx = if stagger { x - r / 4 } else { x + r / 4 };
        let cy = y.max(peak + r);
        match world.paint_into(
            int(cx),
            int(cy),
            u32::try_from(r).unwrap_or(1),
            rock,
            Brush::Pour,
            body,
        ) {
            Ok((_, next)) => body = next,
            Err(err) => break Err(err),
        }
        bounds.0 = bounds.0.min(cx - r);
        bounds.1 = bounds.1.max(cx + r + 1);
        if cy == peak + r {
            break Ok(());
        }
        y = cy - r;
        stagger = !stagger;
    };
    world.set_build_band(None);
    result?;
    if let Some(body) = body {
        world.set_anchored(body, true);
    }
    Ok(body.map(|_| bounds))
}
