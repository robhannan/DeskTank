//! The planted presets (#474): Nature, Iwagumi and Dutch aquascapes laid
//! out from the seed with real hardscape bodies and whole plants
//! ([`World::place_plant`]).
//!
//! The tank is seen from the side, so the depth of a real aquascape becomes
//! height across the glass: each layout has a high side (the "back corner")
//! where the bed and the tallest plants are, falling to an open low side.
//! Hardscape is painted as glued rigid bodies, kept apart from each other
//! and from the devices; plants are placed after it, each rooted in the bed
//! or clinging to wood and stone, at the larger stage that stays under the
//! surface. Everything is integer maths over the layout stream, so every
//! platform makes the same tank. A layered tank (advanced building, #188)
//! puts each piece in a depth band by what it is, from a stream of its own:
//! stems at the back, hardscape and rosettes in the middle, carpets in front.
//! Its bed slopes across the bands too (D31): band 0 at the front glass,
//! rising band by band where the bed is taller. Dutch plants use the soil
//! exposed at their own depth, so lower plants can stand in front of the
//! deeper bank.

mod tall;

use rand_core::Rng;
use rand_pcg::Pcg32;

use super::{
    BACK, Bands, Depth, FRONT, LAYOUT_SALT, Layering, MID, Plan, bed_profile, bed_range, between,
    device_y, fill_banded,
};
use crate::field::FIELD_SCALE;
use crate::material::MaterialId;
use crate::plants::{PlantSpeciesId, PlantStage};
use crate::rng::splitmix64;
use crate::{BodyId, Brush, DeviceKind, Rect, World, WorldError};

/// Mixed into the layout seed so each planted style has its own stream.
const NATURE_SALT: u64 = 0x4E41_5455_5245_0001;
const IWAGUMI_SALT: u64 = 0x4957_4147_554D_0002;
const DUTCH_SALT: u64 = 0x4455_5443_4800_0003;

/// The background stems a Nature or Dutch layout picks from.
const STEMS: [&str; 5] = ["rotala", "ludwigia", "bacopa", "hygrophila", "cabomba"];

/// About how many rows a mature background stem stands: hardscape that
/// plants grow around is sized to it, not only to the tank, so a big tank's
/// wood doesn't dwarf its plants.
const STEM_ROWS: usize = 48;

/// How many times a species' lowest light the bed must receive before a
/// preset plants it there: leaves shade one another and the bed's own
/// hardscape and moss shade the rest.
const LIGHT_MARGIN: f32 = 2.0;

/// The highest top band where Nature plants its midground.
const MIDGROUND_TOP: u8 = 4;

/// The smallest tank (columns, water rows) a planted layout scapes; smaller
/// tanks get only the bed.
const MIN_SCAPE: (usize, usize) = (24, 16);

/// One painted dab of hardscape: centre and radius.
#[derive(Clone, Copy, Debug)]
struct Dab {
    x: i64,
    y: i64,
    r: i64,
}

fn int(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX / 4)
}

fn uint(v: i64) -> usize {
    usize::try_from(v.max(0)).unwrap_or(0)
}

/// `from` eased to `to` by smoothstep at `along` of `span` (integers, so
/// every platform agrees).
fn ease(from: usize, to: usize, along: usize, span: usize) -> usize {
    let sp = int(span.max(1));
    let a = int(along.min(span));
    let unit = sp * sp * sp;
    let step = a * a * (3 * sp - 2 * a);
    let (f, t) = (int(from), int(to));
    uint((f * unit + (t - f) * step + unit / 2) / unit)
}

/// The layout of one planted tank as it is built.
struct Site {
    rng: Pcg32,
    w: usize,
    h: usize,
    surface: usize,
    /// The bed's height above the floor in each column.
    profile: Vec<usize>,
    /// Maximum depth of any column in the bed.
    bed_cap: usize,
    /// Whether the high side (bed, tall plants) is on the left.
    high_left: bool,
    /// Device footprints hardscape keeps clear of.
    keep_clear: Vec<Rect>,
    /// Every hardscape dab painted so far, so new pieces keep apart.
    dabs: Vec<Dab>,
    /// Picks the depth bands of a layered tank.
    bands: Bands,
    /// Whether this is a layered tank (advanced building).
    layered: bool,
    /// How a layered bed steps through the depth bands, once it is shaped
    /// ([`Site::layer`]).
    layering: Option<Layering>,
}

impl Site {
    fn new(world: &World, plan: Plan, salt: u64) -> Self {
        let seed = plan.seed;
        let mut rng = Pcg32::new(splitmix64(seed ^ LAYOUT_SALT ^ salt), 0x91a7);
        let high_left = rng.next_u32() & 1 == 0;
        Self {
            rng,
            w: world.width(),
            h: world.height(),
            surface: world.surface_row(),
            profile: vec![0; world.width()],
            bed_cap: plan.bed_cap,
            high_left,
            keep_clear: Vec::new(),
            dabs: Vec::new(),
            bands: Bands::new(plan, salt),
            layered: plan.layered,
            layering: None,
        }
    }

    fn water_rows(&self) -> usize {
        self.h - self.surface
    }

    fn tall(&self) -> bool {
        self.h > self.w
    }

    /// The light that reaches the top of the bed in column `x`, worked out
    /// like the light field from the water, hardscape and plants painted
    /// above it so far (not what grows later): the light from the top, down
    /// the column, plus the light from each side pane, along the row of the
    /// bed's top grain, up to the surface light. A deep portrait tank is dim
    /// at the bottom, so its presets plant what that light can keep alive.
    fn bed_light(&self, world: &World, x: usize) -> f32 {
        let cfg = world.ecology().light;
        let water = world.materials().id("water");
        let fx = x / FIELD_SCALE;
        // The field cell holding the bed's top grain sees the light left by
        // the whole field cells above it.
        let fy = self.bed_top(x).saturating_sub(1) / FIELD_SCALE;
        let mut top = cfg.surface;
        for above in 0..fy {
            top *= self.field_cell_clear(world, water, fx, above);
        }
        let columns = self.w.div_ceil(FIELD_SCALE);
        let (mut left, mut right) = (cfg.side, cfg.side);
        for beside in 0..fx {
            left *= self.field_cell_clear(world, water, beside, fy);
        }
        for beside in (fx + 1..columns).rev() {
            right *= self.field_cell_clear(world, water, beside, fy);
        }
        (top + (left + right)).min(cfg.surface)
    }

    /// The fraction of light that gets through field cell `(fx, fy)`: what
    /// its water and its opaque cells leave.
    fn field_cell_clear(
        &self,
        world: &World,
        water: Option<MaterialId>,
        fx: usize,
        fy: usize,
    ) -> f32 {
        let cfg = world.ecology().light;
        let (x0, y0) = (fx * FIELD_SCALE, fy * FIELD_SCALE);
        let (mut opaque, mut watery, mut area) = (0.0, 0.0, 0.0);
        for cell in (y0..y0 + FIELD_SCALE).flat_map(|y| {
            (x0..(x0 + FIELD_SCALE).min(self.w)).filter_map(move |x| world.cell(x, y))
        }) {
            area += 1.0;
            watery += f32::from(u8::from(Some(cell.material) == water));
            opaque += world
                .materials()
                .get(cell.material)
                .map_or(1.0, |m| m.opacity);
        }
        (1.0 - cfg.opaque * opaque / area) * (1.0 - cfg.water * watery / area)
    }

    /// The first of `names` whose lowest light is a safe margin under the
    /// light at the bed in column `x`, if any.
    fn thrives(
        &self,
        world: &World,
        x: usize,
        names: &[&str],
    ) -> Result<Option<PlantSpeciesId>, WorldError> {
        let light = self.bed_light(world, x);
        for name in names {
            let id = species(world, name)?;
            let min = world
                .plant_species()
                .get(id)
                .map_or(0.0, |s| s.prefer.light.min);
            if light >= min * LIGHT_MARGIN {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    fn shorter_side(&self) -> usize {
        self.w.min(self.h)
    }

    /// Whether the tank is big enough to scape at all.
    fn scapable(&self) -> bool {
        self.w >= MIN_SCAPE.0 && self.water_rows() >= MIN_SCAPE.1
    }

    /// The column `u` columns in from the high side.
    fn col(&self, u: usize) -> usize {
        let u = u.min(self.w - 1);
        if self.high_left { u } else { self.w - 1 - u }
    }

    /// `pct` percent of the way across from the high side, as a distance.
    fn across(&self, pct: usize) -> usize {
        self.w * pct / 100
    }

    fn pct_between(&mut self, lo: usize, hi: usize) -> usize {
        let p = between(&mut self.rng, lo, hi);
        self.across(p)
    }

    fn coin(&mut self) -> bool {
        self.rng.next_u32() & 1 == 0
    }

    /// The bed's lowest and highest heights for `lo`..`hi` percent of the
    /// shorter side, up to the landscape bed cap.
    fn bed_range(&self, lo: usize, hi: usize) -> (usize, usize) {
        bed_range(self.shorter_side(), self.bed_cap, lo, hi)
    }

    /// The first bed row of column `x` (the floor row if there is no bed).
    fn bed_top(&self, x: usize) -> usize {
        self.h - self.profile[x].min(self.h)
    }

    /// A bed falling from `high` at the high side to `low` at the low side
    /// with a gentle seeded wobble of up to `wobble` rows on top.
    fn slope(&mut self, low: usize, high: usize, wobble: usize) {
        let cap = self.bed_cap;
        let ripple = bed_profile(&mut self.rng, self.w, 0, wobble);
        let span = self.w.saturating_sub(1).max(1);
        for x in 0..self.w {
            let u = if self.high_left { x } else { self.w - 1 - x };
            let v = ease(high, low, u, span) + ripple[x];
            self.profile[x] = v.min(cap.max(low));
        }
    }

    /// Gives a layered bed its depth bands, reaching band `top` at its
    /// tallest column; the profile must be final. Does nothing otherwise.
    fn layer(&mut self, top: u8) {
        if self.layered {
            self.layering = Some(Layering::new(&self.profile, top));
        }
    }

    /// The band of the bed's top grain in column `x`: the nearest band a
    /// plant can root there (0 on a bed with no bands).
    fn top_band(&self, x: usize) -> u8 {
        self.layering.map_or(0, |l| l.top_band(self.profile[x]))
    }

    /// `depth` raised to the bands a plant in column `x` can root in.
    fn depth_over(&self, x: usize, (lo, hi): Depth) -> Depth {
        let top = self.top_band(x);
        (lo.max(top), hi.max(top))
    }

    /// Fills the bed of `material` under the profile.
    fn lay_bed(&self, world: &mut World, material: MaterialId) -> Result<(), WorldError> {
        for (x, &height) in self.profile.iter().enumerate() {
            fill_banded(
                world,
                (x, x + 1),
                0..height,
                material,
                Brush::Replace,
                self.layering,
            )?;
        }
        Ok(())
    }

    /// The starter devices: an internal filter on the low side's glass
    /// (over the short plants, so it doesn't stunt the tall ones) and, if
    /// `bubbler`, an air stone in the given part of the bed. Their footprints
    /// go in `keep_clear`.
    fn devices(
        &mut self,
        world: &mut World,
        bubbler: bool,
        (lo, hi): (usize, usize),
    ) -> Result<(), WorldError> {
        // Devices keep their default place against the back glass.
        world.set_build_band(None);
        let filter_x = int(self.col(self.w - 1));
        let bubbler_u = self.pct_between(lo, hi);
        let bubbler_x = int(self.col(bubbler_u));
        let mut kinds = vec![(DeviceKind::InternalFilter, filter_x)];
        if bubbler {
            kinds.push((DeviceKind::Bubbler, bubbler_x));
        }
        for (kind, x) in kinds {
            if let Some(id) = world.add_device(kind, x, device_y(world, kind), false)?
                && let Some(d) = world.device(id)
            {
                let width = world.device_kinds().get(kind).size.0;
                self.keep_clear
                    .push(super::rect(d.x, d.y, d.x + width, d.y + d.height));
            }
        }
        Ok(())
    }

    /// Whether a piece of hardscape made of `dabs` lies inside the tank,
    /// under the water with room above, clear of the devices and `gap`
    /// cells apart from every piece already painted.
    fn fits(&self, dabs: &[Dab], gap: i64) -> bool {
        dabs.iter().all(|d| {
            self.fits_tank_and_devices(d)
                && self.dabs.iter().all(|o| {
                    let (dx, dy) = (d.x - o.x, d.y - o.y);
                    let reach = d.r + o.r + gap;
                    dx * dx + dy * dy > reach * reach
                })
        })
    }

    fn fits_tank_and_devices(&self, d: &Dab) -> bool {
        let (w, h, top) = (int(self.w), int(self.h), int(self.surface) + 2);
        let inside = d.x - d.r >= 1 && d.x + d.r <= w - 2 && d.y - d.r >= top && d.y < h;
        inside
            && self.keep_clear.iter().all(|dev| {
                d.x + d.r + 2 <= int(dev.x0)
                    || int(dev.x1) + d.r + 2 <= d.x
                    || (self.tall() && (d.y + d.r < int(dev.y0) || int(dev.y1) + d.r <= d.y))
            })
    }

    /// Paints `dabs` of `material` as one glued body, built in `band` if
    /// layered, and remembers them.
    fn paint(
        &mut self,
        world: &mut World,
        material: MaterialId,
        dabs: &[Dab],
        band: Option<u8>,
        brush: Brush,
    ) -> Result<Option<BodyId>, WorldError> {
        let mut body = None;
        world.set_build_band(band);
        for d in dabs {
            let r = u32::try_from(d.r.max(1)).unwrap_or(1);
            let into = world.paint_into(d.x, d.y, r, material, brush, body);
            if let Ok((_, into)) = into {
                body = into.or(body);
            } else {
                world.set_build_band(None);
                into?;
            }
        }
        world.set_build_band(None);
        if let Some(b) = body {
            world.set_anchored(b, true);
        }
        self.dabs.extend_from_slice(dabs);
        Ok(body)
    }

    /// The top cell of `material` in column `x`, below the surface.
    fn top_of(&self, world: &World, x: usize, material: MaterialId) -> Option<usize> {
        (self.surface..self.h).find(|&y| world.cell(x, y).is_some_and(|c| c.material == material))
    }
}

/// Dabs along a line from `(x0, y0)` to `(x1, y1)`, the radius going from
/// `r0` to `r1`, close enough to read as one solid piece.
fn line(from: (i64, i64, i64), to: (i64, i64, i64)) -> Vec<Dab> {
    let len = (to.0 - from.0).abs().max((to.1 - from.1).abs());
    let step = from.2.min(to.2).max(1);
    spread(from, to, (len / step).max(1))
}

/// `n + 1` dabs evenly from `from` to `to` (each `(x, y, radius)`).
fn spread(from: (i64, i64, i64), to: (i64, i64, i64), n: i64) -> Vec<Dab> {
    let ((x0, y0, r0), (x1, y1, r1)) = (from, to);
    let n = n.max(1);
    (0..=n)
        .map(|i| Dab {
            x: x0 + (x1 - x0) * i / n,
            y: y0 + (y1 - y0) * i / n,
            r: (r0 + (r1 - r0) * i / n).max(1),
        })
        .collect()
}

/// A standing stone `height` rows tall rooted at `(x, top)` on the bed: a
/// close stack of dabs (overlapping well, so a weathered stone reads as one
/// rock, not a cairn) narrowing to a peak that leans `lean` columns, its
/// base a third sunk.
fn stone(x: usize, top: usize, height: usize, width: usize, lean: i64) -> Vec<Dab> {
    let r0 = int(width / 2).max(1);
    let r1 = (r0 * 3 / 5).max(1);
    let base = (int(x), int(top) + r0 / 3, r0);
    let peak = (int(x) + lean, int(top) - int(height) + r1, r1);
    if peak.1 >= base.1 {
        return vec![Dab {
            x: base.0,
            y: base.1,
            r: r0,
        }];
    }
    let rise = (peak.0 - base.0).abs().max(base.1 - peak.1);
    spread(base, peak, rise / (r1 / 3).max(1))
}

fn species(world: &World, name: &str) -> Result<PlantSpeciesId, WorldError> {
    world
        .plant_species()
        .id(name)
        .ok_or_else(|| WorldError::PlantSpecies(format!("missing {name}")))
}

/// Places a plant of `species` pointed at `(x, y)` at the largest stage
/// allowed (`mature` or only juvenile) whose top stays a couple of rows
/// under the surface. Returns whether one went in.
fn place(
    world: &mut World,
    species: PlantSpeciesId,
    (x, y): (usize, usize),
    mature: bool,
    flip: bool,
) -> Result<bool, WorldError> {
    let headroom = world.surface_row() + 2;
    let stages: &[PlantStage] = if mature {
        &[PlantStage::Mature, PlantStage::Juvenile]
    } else {
        &[PlantStage::Juvenile]
    };
    let (px, py) = (int(x), int(y));
    for &stage in stages {
        let Some(g) = world.plant_placement(species, stage, px, py, flip) else {
            return Ok(false);
        };
        let top = g.cells.iter().map(|c| c.y).min().unwrap_or(0);
        if g.fits && top >= headroom {
            return Ok(world.place_plant(species, stage, px, py, flip)?.is_some());
        }
    }
    Ok(false)
}

/// Places a rooted plant in the bed of column `x`.
fn root(
    world: &mut World,
    site: &mut Site,
    species: PlantSpeciesId,
    x: usize,
    mature: bool,
    depth: Depth,
) -> Result<bool, WorldError> {
    let flip = site.coin();
    let y = site.bed_top(x).saturating_sub(1);
    // A layered bed's grains cover the bands behind their own: root no
    // nearer than the column's top grain.
    let depth = site.depth_over(x, depth);
    world.set_build_band(site.bands.pick(depth));
    let placed = place(world, species, (x, y), mature, flip);
    world.set_build_band(None);
    placed
}

/// Places plants clinging to the top of `material` at up to `count` spots
/// spread across columns `x0..x1`, each `species[i % len]`.
fn cling(
    world: &mut World,
    site: &mut Site,
    material: MaterialId,
    (x0, x1): (usize, usize),
    species: &[(PlantSpeciesId, bool)],
    count: usize,
    band: Option<u8>,
) -> Result<(), WorldError> {
    if x1 <= x0 || species.is_empty() || count == 0 {
        return Ok(());
    }
    let span = x1 - x0;
    let mut placed = 0;
    for slot in 0..count * 3 {
        if placed >= count {
            break;
        }
        let jitter = between(&mut site.rng, 0, span / (count * 2 + 1));
        let x = x0 + (span * (2 * (slot % count) + 1) / (2 * count) + jitter).min(span - 1);
        let Some(y) = site.top_of(world, x, material) else {
            continue;
        };
        if y <= site.surface + 2 {
            continue;
        }
        let (sp, mature) = species[placed % species.len()];
        if cling_at(world, site, (x, y - 1), (sp, mature), band)? {
            placed += 1;
        }
    }
    Ok(())
}

fn cling_at(
    world: &mut World,
    site: &mut Site,
    at: (usize, usize),
    (species, mature): (PlantSpeciesId, bool),
    band: Option<u8>,
) -> Result<bool, WorldError> {
    let flip = site.coin();
    world.set_build_band(band);
    let put = place(world, species, at, mature, flip);
    world.set_build_band(None);
    put
}

/// Shuffles `items` with the layout stream.
fn shuffle<T>(rng: &mut Pcg32, items: &mut [T]) {
    for i in (1..items.len()).rev() {
        let j = between(rng, 0, i);
        items.swap(i, j);
    }
}

/// The Nature preset: a sloped aquasoil bed (a sand beach on some seeds), a
/// driftwood and rock focal point, stems at the high side, rosettes in the
/// middle, a carpet or open sand at the low side, epiphytes and moss on the
/// wood and devices if asked.
pub(super) fn nature(world: &mut World, plan: Plan) -> Result<(), WorldError> {
    let soil = crate::scene::material(world, "aquasoil")?;
    let sand = crate::scene::material(world, "sand")?;
    let wood = crate::scene::material(world, "driftwood")?;
    let include_devices = plan.include_devices;
    let mut site = Site::new(world, plan, NATURE_SALT);
    let stone_name = ["rock", "seiryu_stone", "dragon_stone"][between(&mut site.rng, 0, 2)];
    let stone_mat = crate::scene::material(world, stone_name)?;

    let (low, high) = site.bed_range(6, 17);
    let wobble = (site.shorter_side() / 45).max(1);
    site.slope(low, high, wobble);
    // The soil climbs the bands to the stems at the high side: band 5 there.
    site.layer(5);
    site.lay_bed(world, soil)?;
    if !site.scapable() {
        return Ok(());
    }
    // A sand beach over the low side's soil on some seeds.
    let beach = site.coin();
    let beach_from = if site.tall() {
        site.pct_between(80, 88)
    } else {
        site.pct_between(68, 76)
    };
    if beach {
        let depth = (site.shorter_side() / 50).max(2);
        let fade = (site.w / 24).max(2);
        for u in beach_from..site.w {
            let x = site.col(u);
            let d = (depth * (u - beach_from + 1) / fade).clamp(1, depth);
            let height = site.profile[x];
            let rows = height - d.min(height)..height;
            fill_banded(world, (x, x + 1), rows, sand, Brush::Replace, site.layering)?;
        }
    }
    if include_devices {
        let bubbler = site.coin();
        let columns = if site.tall() { (78, 88) } else { (58, 82) };
        site.devices(world, bubbler, columns)?;
    }

    let focal_pct = between(&mut site.rng, 32, 42);
    let beach = beach.then_some(beach_from).ok_or(beach_from);
    if site.tall() {
        return tall::nature(world, &mut site, focal_pct, wood, stone_mat, beach);
    }
    let focal = site.across(focal_pct);
    let (wood_span, rock_spans) = nature_hardscape(world, &mut site, focal, wood, stone_mat)?;
    let stems_end = nature_plants(world, &mut site, focal, beach)?;

    // Epiphytes and moss on the wood, anubias on the rocks.
    let fern = species(world, "java_fern")?;
    let anubias = species(world, "anubias")?;
    let moss = species(
        world,
        if site.coin() {
            "java_moss"
        } else {
            "christmas_moss"
        },
    )?;
    if let Some((span, band)) = wood_span {
        let n = 2 + site.w / 160;
        cling(
            world,
            &mut site,
            wood,
            span,
            &[(fern, true), (moss, false), (anubias, true), (moss, false)],
            n,
            band,
        )?;
    }
    for (span, band) in rock_spans {
        if site.coin() {
            cling(
                world,
                &mut site,
                stone_mat,
                span,
                &[(anubias, false)],
                1,
                band,
            )?;
        }
    }
    if site.layered {
        nature_midground(world, &mut site, stems_end)?;
    }
    Ok(())
}

/// A layered Nature tank's secondary midground layer: juvenile crypts
/// tucked in front of the background stems and about the wood, from the high
/// side to column `reach`, wherever the soil there has dropped to band 4 or
/// less and there is room.
fn nature_midground(world: &mut World, site: &mut Site, reach: usize) -> Result<(), WorldError> {
    let crypt = species(world, "cryptocoryne")?;
    let gap = between(&mut site.rng, 4, 6);
    let first = between(&mut site.rng, 1, 3);
    let end = (reach + site.w / 10).min(site.w.saturating_sub(1));
    for u in (first..end).step_by(gap) {
        let x = site.col(u);
        if site.top_band(x) <= MIDGROUND_TOP {
            root(world, site, crypt, x, false, MID)?;
        }
    }
    Ok(())
}

/// The columns and (if layered) front band of a piece of hardscape.
type Span = ((usize, usize), Option<u8>);

/// The driftwood (if any) and each stone.
type Spans = (Option<Span>, Vec<Span>);

/// The Nature hardscape: driftwood rising from the bed at column `focal`
/// in from the high side (about the golden section), leaning, with
/// branches and a buried root flare, and two or three stones of `stone` at
/// its foot. Returns the columns the wood spans, if it fit, and each
/// stone's.
fn nature_hardscape(
    world: &mut World,
    site: &mut Site,
    focal: usize,
    wood: MaterialId,
    stone_mat: MaterialId,
) -> Result<Spans, WorldError> {
    // The driftwood: a trunk rising from the bed at about the golden
    // section, leaning, with one or two branches and a buried root flare.
    let fx = site.col(focal);
    let above = site.bed_top(fx).saturating_sub(site.surface);
    let mut height = (above * between(&mut site.rng, 42, 58) / 100)
        .min(STEM_ROWS * between(&mut site.rng, 140, 180) / 100);
    let toward_low: i64 = if site.high_left { 1 } else { -1 };
    let lean_dir = if site.coin() { toward_low } else { -toward_low };
    let mut wood_span = None;
    // The wood is the focal piece; the stones sit a band or two behind it.
    let focal_band = site.bands.focal();
    while height >= 8 {
        let dabs = driftwood(site, fx, height, lean_dir);
        if site.fits(&dabs, 1) {
            let x0 = dabs.iter().map(|d| d.x - d.r).min().unwrap_or(0);
            let x1 = dabs.iter().map(|d| d.x + d.r).max().unwrap_or(0);
            site.paint(world, wood, &dabs, focal_band, Brush::Replace)?;
            wood_span = Some(((uint(x0), uint(x1) + 1), focal_band));
            break;
        }
        height = height * 4 / 5;
    }

    // Two or three rocks at the foot of the wood (or the focal point).
    let count = between(&mut site.rng, 2, 3);
    let max_r = (site.h / 18).min(site.w / 24).clamp(2, STEM_ROWS / 4);
    let min_r = (site.h / 36).clamp(1, max_r);
    let mut rock_spans = Vec::new();
    for i in 0..count {
        for _ in 0..16 {
            let r = between(&mut site.rng, min_r, max_r);
            let reach = int(site.w / 6).max(4);
            let way = if i % 2 == 0 { toward_low } else { -toward_low };
            let off = int(between(&mut site.rng, 0, uint(reach)));
            let cx = int(fx) + way * (off + int(r));
            if cx < 1 || cx >= int(site.w) {
                continue;
            }
            let top = site.bed_top(uint(cx));
            let hgt = 2 * r * between(&mut site.rng, 55, 90) / 100;
            let lean = way * int(hgt * between(&mut site.rng, 0, 25) / 100);
            let dabs = stone(uint(cx), top, hgt, 2 * r, lean);
            if site.fits(&dabs, 1) {
                let band = site.bands.companion(focal_band);
                site.paint(world, stone_mat, &dabs, band, Brush::Replace)?;
                rock_spans.push(((uint(cx - int(r)), uint(cx + int(r)) + 1), band));
                break;
            }
        }
    }

    Ok((wood_span, rock_spans))
}

/// The Nature planting: stems in groups of two or three species from the
/// high side to just behind the wood at `focal`, rosettes in the middle and,
/// on the low side from the beach (`Ok(column)`) or its would-be edge
/// (`Err(column)`), a few crypts on open sand or a carpet. Returns the
/// column (in from the high side) the stems end at.
fn nature_plants(
    world: &mut World,
    site: &mut Site,
    focal: usize,
    beach: Result<usize, usize>,
) -> Result<usize, WorldError> {
    let beach_from = beach.unwrap_or_else(|edge| edge);
    // Stems in groups of two or three species from the high side to just
    // behind the wood.
    let mut stems = STEMS;
    shuffle(&mut site.rng, &mut stems);
    let groups = between(&mut site.rng, 2, 3);
    let stem_end = (focal + site.pct_between(4, 10)).min(site.w);
    let spacing = between(&mut site.rng, 3, 4);
    for u in (1..stem_end).step_by(spacing) {
        let g = (u * groups / stem_end.max(1)).min(groups - 1);
        let sp = species(world, stems[g])?;
        // The group nearest the focal point stays shorter, and the odd
        // stem anywhere is younger, so the tops don't make a hedge.
        let mature = (g + 1 < groups || site.coin()) && !site.rng.next_u32().is_multiple_of(5);
        let x = site.col(u);
        root(world, site, sp, x, mature, BACK)?;
    }

    // Rosettes in the middle: an Amazon sword on some seeds, then crypts.
    let mid_end = beach_from.max(stem_end + 1).min(site.w);
    if site.coin() && mid_end > stem_end + 4 {
        let u = between(&mut site.rng, stem_end, mid_end - 1);
        let sp = species(world, "amazon_sword")?;
        let x = site.col(u);
        root(world, site, sp, x, true, MID)?;
    }
    let crypt = species(world, "cryptocoryne")?;
    let crypt_gap = between(&mut site.rng, 4, 6);
    for u in (stem_end.saturating_sub(site.w / 20)..mid_end).step_by(crypt_gap) {
        let mature = site.coin() || u < mid_end * 9 / 10;
        let x = site.col(u);
        root(world, site, crypt, x, mature, MID)?;
    }

    // The low side: open sand with a few small crypts, or a carpet.
    if beach.is_ok() {
        let tufts = between(&mut site.rng, 1, 2 + site.w / 200);
        for _ in 0..tufts {
            let u = between(&mut site.rng, beach_from, site.w - 2);
            let x = site.col(u);
            root(world, site, crypt, x, false, FRONT)?;
        }
    }
    if beach.is_err() {
        let name = if site.coin() {
            "dwarf_hairgrass"
        } else {
            "monte_carlo"
        };
        let carpet = species(world, name)?;
        for u in (mid_end.saturating_sub(2)..site.w - 1).step_by(2) {
            let x = site.col(u);
            // A layered bed too high here for the front bands grades into
            // the carpet with juvenile crypts instead.
            if site.top_band(x) > FRONT.1 {
                root(world, site, crypt, x, false, MID)?;
            } else {
                root(world, site, carpet, x, true, FRONT)?;
            }
        }
    }

    Ok(stem_end)
}

/// Unit vectors ×100 for limb angles every 15° from straight up
/// (index 0) to 75° off it: (sideways, up).
const ANGLES: [(i64, i64); 6] = [(0, 100), (26, 97), (50, 87), (71, 71), (87, 50), (97, 26)];

/// Dabs of a limb from `from` at `angle` steps of 15° off vertical
/// (negative leans left), `len` long, tapering from `r0` to `r1`; and its
/// far end.
fn limb(from: (i64, i64), angle: i64, len: i64, r0: i64, r1: i64) -> (Vec<Dab>, (i64, i64)) {
    let (sx, up) = ANGLES[uint(angle.abs().min(5))];
    let dx = if angle < 0 { -sx } else { sx };
    let to = (from.0 + dx * len / 100, from.1 - up * len / 100);
    (line((from.0, from.1, r0), (to.0, to.1, r1)), to)
}

/// The dabs of a driftwood piece rooted at column `fx`: a crooked trunk
/// about `height` rows tall leaning `dir`, two or three tapering branches
/// with the odd twig, and a root flare buried in the bed.
fn driftwood(site: &mut Site, fx: usize, height: usize, dir: i64) -> Vec<Dab> {
    let hgt = int(height);
    let base = (int(fx), int(site.bed_top(fx)) + 1);
    let r0 = (hgt / 15).clamp(1, 5);
    let r_mid = (r0 * 3 / 4).max(1);
    let r_tip = (r0 / 2).max(1);
    let lean = dir * int(between(&mut site.rng, 2, 3));
    let bend = lean + if site.coin() { dir } else { -dir };
    let low_len = hgt * int(between(&mut site.rng, 45, 60)) / 100;
    let (mut dabs, kink) = limb(base, lean, low_len, r0, r_mid);
    let (upper, top) = limb(kink, bend, hgt - low_len, r_mid, r_tip);
    dabs.extend(upper);
    // Branches: one back over the trunk from the kink, one or two from
    // the top, each with a twig on some seeds.
    let mut forks = vec![(kink, -dir * int(between(&mut site.rng, 2, 4)), r_mid)];
    forks.push((top, bend + dir * int(between(&mut site.rng, 1, 2)), r_tip));
    if site.coin() {
        forks.push((top, bend - dir * int(between(&mut site.rng, 1, 3)), r_tip));
    }
    for (from, angle, r) in forks {
        let reach = hgt * int(between(&mut site.rng, 25, 45)) / 100;
        let (branch, end) = limb(from, angle.clamp(-5, 5), reach, r, 1);
        dabs.extend(branch);
        if site.coin() {
            let twig = angle + if angle > 0 { -2 } else { 2 };
            let (t, _) = limb(end, twig.clamp(-5, 5), reach / 2, 1, 1);
            dabs.extend(t);
        }
    }
    // A root flare along the bed, half buried.
    let flare = hgt * int(between(&mut site.rng, 25, 40)) / 100;
    dabs.extend(line(
        (base.0, base.1, r0),
        (base.0 - dir * flare, base.1 + r_tip, r_tip),
    ));
    dabs
}

/// The Iwagumi preset: aquasoil sloping up to the high side, one large main
/// stone (Oyaishi) with two to four smaller stones of the same kind, a
/// carpet of dwarf hairgrass or Monte Carlo and devices if asked.
pub(super) fn iwagumi(world: &mut World, plan: Plan) -> Result<(), WorldError> {
    let soil = crate::scene::material(world, "aquasoil")?;
    let include_devices = plan.include_devices;
    let mut site = Site::new(world, plan, IWAGUMI_SALT);
    let stone_name = if site.coin() {
        "seiryu_stone"
    } else {
        "dragon_stone"
    };
    let stone_mat = crate::scene::material(world, stone_name)?;

    let (low, high) = site.bed_range(5, 22);
    let wobble = (site.shorter_side() / 60).max(1);
    site.slope(low, high, wobble);
    // The soil rises from band 0 at the glass to band 2 at the stones, so the
    // whole carpet roots in the front bands and nearer soil wraps the stones.
    site.layer(FRONT.1);
    site.lay_bed(world, soil)?;
    if !site.scapable() {
        return Ok(());
    }
    if include_devices {
        let bubbler = site.coin();
        let columns = if site.tall() { (46, 52) } else { (58, 82) };
        site.devices(world, bubbler, columns)?;
    }

    if site.tall() {
        return tall::iwagumi(world, &mut site, stone_mat);
    }

    // The stones lean the same way, with the flow toward the low side.
    let toward_low: i64 = if site.high_left { 1 } else { -1 };
    let main_u = site.pct_between(28, 40);
    let mx = site.col(main_u);
    let above = site.bed_top(mx).saturating_sub(site.surface);
    let mut main_h = (above * between(&mut site.rng, 42, 56) / 100)
        .min(STEM_ROWS * between(&mut site.rng, 18, 24) / 10);
    let mut main = None;
    // The main stone is the focal piece; the others sit behind it.
    let focal_band = site.bands.focal();
    while main_h >= 6 {
        let width = (main_h * between(&mut site.rng, 75, 100) / 100).min(site.w / 4);
        let lean = toward_low * int(main_h * between(&mut site.rng, 10, 30) / 100);
        let dabs = stone(mx, site.bed_top(mx), main_h, width, lean);
        if site.fits(&dabs, 1) {
            site.paint(world, stone_mat, &dabs, focal_band, Brush::Replace)?;
            main = Some((main_h, width));
            break;
        }
        main_h = main_h * 5 / 6;
    }
    let Some((main_h, main_w)) = main else {
        return carpet(world, &mut site);
    };

    // Then the secondary stones: Fukuishi beside it toward the low side,
    // Soeishi on its other side and zero to two small Suteishi out in the
    // open, each tried a few times at shrinking sizes.
    let extra = between(&mut site.rng, 0, 2);
    let mut plan: Vec<(usize, i64, usize, usize)> = vec![
        // (share of the main height in %, side, nearest and farthest gap
        // from the main stone in % of the tank)
        (between(&mut site.rng, 55, 70), toward_low, 0, 3),
        (between(&mut site.rng, 28, 40), -toward_low, 0, 2),
    ];
    for _ in 0..extra {
        plan.push((between(&mut site.rng, 16, 26), toward_low, 14, 40));
    }
    for (share, side, near, far) in plan {
        for attempt in 0..12 {
            let hgt = (main_h * share / 100) * (12 - attempt / 3) / 12;
            if hgt < 3 {
                break;
            }
            let width = (hgt * between(&mut site.rng, 85, 120) / 100).max(3);
            let gap = site.pct_between(near, far);
            let off = int(main_w / 2 + width / 2 + gap + 2);
            let x = int(mx) + side * off;
            if x < 1 || x >= int(site.w) - 1 {
                continue;
            }
            let x = uint(x);
            let lean = toward_low * int(hgt * between(&mut site.rng, 5, 30) / 100);
            let dabs = stone(x, site.bed_top(x), hgt, width, lean);
            if site.fits(&dabs, 1) {
                let band = site.bands.companion(focal_band);
                site.paint(world, stone_mat, &dabs, band, Brush::Replace)?;
                break;
            }
        }
    }
    carpet(world, &mut site)
}

/// An Iwagumi carpet over every open column of the bed.
fn carpet(world: &mut World, site: &mut Site) -> Result<(), WorldError> {
    let name = if site.coin() {
        "dwarf_hairgrass"
    } else {
        "monte_carlo"
    };
    let sp = species(world, name)?;
    for x in (1..site.w.saturating_sub(1)).step_by(2) {
        root(world, site, sp, x, true, FRONT)?;
    }
    Ok(())
}

/// What a Dutch street is planted with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Street {
    /// A dense row of one stem species, tall or trimmed short.
    Stems(&'static str, bool),
    /// Rosettes of one species, `gap` columns apart.
    Rosettes(&'static str, usize),
}

/// The Dutch preset: a terraced aquasoil bed planted edge to edge with
/// dense, contrasting streets of one species each (stems tall and trimmed,
/// rosettes, a tall background of vallisneria on some seeds), no hardscape
/// and devices if asked.
pub(super) fn dutch(world: &mut World, plan: Plan) -> Result<(), WorldError> {
    let soil = crate::scene::material(world, "aquasoil")?;
    let include_devices = plan.include_devices;
    let mut site = Site::new(world, plan, DUTCH_SALT);

    if site.layered {
        return layered_dutch(world, &mut site, soil, include_devices);
    }

    let (low, high) = site.bed_range(6, 16);
    terraces(&mut site, low, high);
    site.lay_bed(world, soil)?;
    if !site.scapable() {
        return Ok(());
    }
    if include_devices {
        let bubbler = site.coin();
        site.devices(world, bubbler, (58, 82))?;
    }

    if site.tall() {
        return tall::dutch(world, &mut site);
    }

    // Street widths: about a seventh of the tank each, narrower in big
    // tanks so there are more of them.
    let target = (site.w / 7).clamp(10, 56);
    let mut stems = STEMS;
    shuffle(&mut site.rng, &mut stems);
    let mut streets: Vec<(Street, usize)> = Vec::new();
    let mut u = 0;
    let mut since_rosette = 1;
    let mut stem_i = 0;
    if site.coin() {
        // A tall vallisneria backdrop against the high side's glass.
        let width = target * between(&mut site.rng, 50, 80) / 100;
        streets.push((Street::Rosettes("vallisneria", 3), width));
        u += width;
    }
    while u < site.w {
        let width = (target * between(&mut site.rng, 70, 130) / 100).max(6);
        let street = if since_rosette >= 2 && site.rng.next_u32().is_multiple_of(3) {
            since_rosette = 0;
            match between(&mut site.rng, 0, 3) {
                0 => Street::Rosettes("amazon_sword", 16),
                1 => Street::Rosettes("tiger_lotus", 18),
                _ => Street::Rosettes("cryptocoryne", 5),
            }
        } else {
            since_rosette += 1;
            let name = stems[stem_i % stems.len()];
            stem_i += 1;
            // Trimmed short now and then, never twice running.
            let tall = !matches!(streets.last(), Some((Street::Stems(_, true), _)))
                || !site.rng.next_u32().is_multiple_of(3);
            Street::Stems(name, tall)
        };
        streets.push((street, width));
        u += width + 1;
    }

    let mut u = 1;
    for (street, width) in streets {
        let end = (u + width).min(site.w.saturating_sub(1));
        match street {
            Street::Stems(name, tall) => {
                let sp = species(world, name)?;
                let gap = between(&mut site.rng, 2, 3);
                for v in (u..end).step_by(gap) {
                    let x = site.col(v);
                    let depth = if tall { BACK } else { (3, 4) };
                    root(world, &mut site, sp, x, tall, depth)?;
                }
            }
            Street::Rosettes(name, gap) => {
                let sp = species(world, name)?;
                let first = u + (width % gap) / 2 + gap / 3;
                // The vallisneria backdrop is the farthest street.
                let depth = if name == "vallisneria" { (6, 7) } else { MID };
                for v in (first..end.max(first + 1)).step_by(gap.max(1)) {
                    let x = site.col(v.min(site.w - 1));
                    root(world, &mut site, sp, x, true, depth)?;
                }
            }
        }
        u = end + 1;
        if u >= site.w {
            break;
        }
    }
    Ok(())
}

/// A Dutch bank stretches across the whole tank at all three planting
/// depths. Keep even the shortest terrace above the midground shelf.
fn layered_dutch(
    world: &mut World,
    site: &mut Site,
    soil: MaterialId,
    include_devices: bool,
) -> Result<(), WorldError> {
    const BANK_TOP: u8 = 6;
    const CARPET_BAND: u8 = 1;
    const MIDDLE_BAND: u8 = 3;
    let (_, cap) = site.bed_range(6, 22);
    // Round down to complete bands so small banks still climb into the
    // back bands. Very shallow tanks keep what height they have.
    let band_count = usize::from(BANK_TOP) + 1;
    let high = cap - cap % band_count;
    let high = if high >= 2 * band_count { high } else { cap };
    let layers = Layering::new(&[high], BANK_TOP);
    let low = (layers.rows_through(MIDDLE_BAND) + 1).min(high);
    terraces(site, low, high);
    site.layering = Some(layers);
    site.lay_bed(world, soil)?;
    if !site.scapable() {
        return Ok(());
    }
    if include_devices {
        let bubbler = site.coin();
        site.devices(world, bubbler, (58, 82))?;
    }

    if site.tall() {
        return tall::dutch(world, site);
    }

    // Set the carpet first so the taller plants cannot crowd it out.
    let carpet = species(world, "monte_carlo")?;
    for v in (1..site.w - 1).step_by(2) {
        dutch_root(world, site, carpet, v, CARPET_BAND, true)?;
    }

    let mut stems = STEMS;
    shuffle(&mut site.rng, &mut stems);
    let target = (site.w / 7).clamp(10, 56);
    let mut start = 1;
    let mut street = 0;
    // Give the middle groups room to fill out between rear stems.
    // Compact tanks keep the rear streets closer together.
    let rear_gap = if site.water_rows() < 90 { 5 } else { 6 };
    while start < site.w - 1 {
        let width = (target * between(&mut site.rng, 75, 125) / 100).max(6);
        let end = (start + width).min(site.w - 1);
        let name = if street == 0 && site.water_rows() >= 90 && site.coin() {
            "vallisneria"
        } else {
            stems[street % stems.len()]
        };
        let sp = species(world, name)?;
        let depth = if name == "vallisneria" { (6, 7) } else { BACK };
        let mut v = start;
        while v < end {
            let x = site.col(v);
            let planted = root(world, site, sp, x, true, depth)?;
            v += if planted { rear_gap } else { 1 };
        }
        start = end + 1;
        street += 1;
    }

    let mut middle = ["cryptocoryne", "ludwigia", "bacopa"];
    shuffle(&mut site.rng, &mut middle);
    let grass = species(world, "dwarf_hairgrass")?;
    let mut start = 1;
    let mut group = 0;
    while start < site.w - 1 {
        let width = (target * between(&mut site.rng, 75, 125) / 100).max(6);
        let end = (start + width).min(site.w - 1);
        let name = middle[group % middle.len()];
        let sp = species(world, name)?;
        let gap = if name == "cryptocoryne" { 4 } else { 3 };
        let mut v = start;
        while v < end {
            let planted = dutch_root(world, site, sp, v, MIDDLE_BAND, name == "cryptocoryne")?;
            v += if planted { gap } else { 1 };
        }
        // A few taller tufts at the back of each carpet section soften
        // the edge of the lower carpet and leave gaps between the groups.
        let tufts = (end - start) / 2;
        for v in (start..start + tufts).step_by(2) {
            dutch_root(world, site, grass, v, CARPET_BAND + 1, true)?;
        }
        start = end + 1;
        group += 1;
    }

    Ok(())
}

/// Root at the highest grain accessible in this band. Taller grains
/// behind the plant can share its shoot cells (#539).
fn dutch_root(
    world: &mut World,
    site: &mut Site,
    species: PlantSpeciesId,
    v: usize,
    band: u8,
    mature: bool,
) -> Result<bool, WorldError> {
    let x = site.col(v);
    let shelf = site.layering.map_or(site.profile[x], |l| {
        l.rows_through(band).min(site.profile[x])
    });
    let y = site.h - shelf - 1;
    world.set_build_band(Some(band));
    let planted = place(world, species, (x, y), mature, site.coin());
    world.set_build_band(None);
    planted
}

/// A terraced bed: two to five level steps between `low` and `high`, joined
/// by ramps gentle enough for the soil to hold.
fn terraces(site: &mut Site, low: usize, high: usize) {
    let mut steps = (site.w / 90).clamp(1, 3) + between(&mut site.rng, 1, 2);
    let mut levels: Vec<usize> = Vec::with_capacity(steps);
    if site.layered {
        // A bank rising to the back: at least three steps falling from the
        // high side to the low front, each nudged a little but never past
        // its neighbours.
        steps = steps.max(3);
        let gap = (high - low) / (steps - 1);
        let nudge = gap / 4;
        for i in 0..steps {
            let base = high - (high - low) * i / (steps - 1);
            let step = if i == 0 || i + 1 == steps {
                base
            } else {
                (base + between(&mut site.rng, 0, nudge * 2)).saturating_sub(nudge)
            };
            levels.push(step.clamp(low, high));
        }
    } else {
        let rise = ((high - low) / 3).max(1);
        for i in 0..steps {
            let mut v = between(&mut site.rng, low, high);
            if let Some(&prev) = levels.last()
                && v.abs_diff(prev) < rise
            {
                v = if prev + rise <= high && (i % 2 == 0 || prev < low + rise) {
                    prev + rise
                } else {
                    prev.saturating_sub(rise).max(low)
                };
            }
            levels.push(v);
        }
        // The highest step goes to the high side.
        if levels.first() < levels.last() {
            levels.reverse();
        }
    }
    let span = site.w / steps.max(1);
    let wobble = (site.shorter_side() / 90).max(1);
    let wobble = bed_profile(&mut site.rng, site.w, 0, wobble);
    // Never more than a third of the water, wobble included, like `slope`.
    let cap = if site.layered {
        high
    } else {
        site.bed_cap.max(low)
    };
    for x in 0..site.w {
        let u = if site.high_left { x } else { site.w - 1 - x };
        let i = (u / span.max(1)).min(steps - 1);
        let mut v = levels[i];
        if i + 1 < steps {
            let next = levels[i + 1];
            let ramp = (v.abs_diff(next) * 3).max(4).min(span);
            let start = (i + 1) * span - ramp / 2;
            if u >= start {
                v = ease(v, next, u - start, ramp);
            }
        }
        if i > 0 {
            let prev = levels[i - 1];
            let ramp = (prev.abs_diff(levels[i]) * 3).max(4).min(span);
            let end = i * span + ramp / 2;
            if u < end {
                v = ease(prev, levels[i], u + ramp / 2 - i * span, ramp);
            }
        }
        site.profile[x] = (v + wobble[x]).min(cap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FieldKind, MaterialTable, WorldConfig};

    /// The bed light a preset plants against is the light the field gives
    /// the cell above the bed, side light and all.
    #[test]
    fn bed_light_matches_the_light_field() {
        let (w, h) = (160, 128);
        let mut world = World::new(
            WorldConfig {
                width: w,
                height: h,
                seed: 1,
                water_level: 1.0,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let plan = Plan {
            seed: 1,
            include_devices: false,
            layered: false,
            bed_cap: h,
        };
        let mut site = Site::new(&world, plan, NATURE_SALT);
        // A low bed on the left, a high one on the right, so the row beside
        // the left bed is shaded by the right one.
        for (x, height) in site.profile.iter_mut().enumerate() {
            *height = if x < w / 2 { 24 } else { 40 };
        }
        let soil = crate::scene::material(&world, "aquasoil").unwrap();
        site.lay_bed(&mut world, soil).unwrap();
        for _ in 0..8 {
            world.tick();
        }
        let eco = world.ecology().light;
        for x in [0, 3, 40, 79, 80, 100, 150, 159] {
            let at_bed = site.bed_light(&world, x);
            let field = world
                .field(FieldKind::Light)
                .at_cell(x, site.bed_top(x) - 1);
            assert!(
                (at_bed - field).abs() < 1e-3,
                "column {x}: bed light {at_bed}, field {field}"
            );
            assert!(at_bed <= eco.surface);
        }
        // The side light is in play: beside the glass the bed is lit well
        // beyond what the water above it alone leaves.
        let top_only = eco.surface * (1.0 - eco.water).powi(12);
        assert!(site.bed_light(&world, 3) > top_only + 0.2);
    }
}
