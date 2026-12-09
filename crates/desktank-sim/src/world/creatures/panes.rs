//! Crawling the front and back panes (#371).
//!
//! A surface crawler or bottom shrimp with pane art spends part of its
//! time on the front or back glass. In its trip window it shifts to the
//! nearer pane's band (the front band, 0, or the back band) and takes
//! hold there, from the bed or a top face, or from a face a shrimp is
//! already climbing. On a pane it wanders the water in four
//! headings, its body the pane view's box turned to the heading, and
//! grazes as it goes. When its trip is over it heads down until it is
//! stopped (the bed, a rock, a plant in its band) and steps off. A fright
//! also sends it off, and a shrimp can let go and drift down.
//!
//! The front pane shows its underside, the back pane its top; the
//! renderer picks the look from [`Creature::pane`].

use rand_core::Rng as _;
use rand_pcg::Pcg32;

use super::TICKS_PER_SECOND;
use super::{Creature, DEPTH_BANDS, Kind, ONE, World, Zone, needs::Action, z_of};
use crate::save::SaveError;

/// Seconds between the starts of a crawler's pane trips.
const TRIP_EVERY: u64 = 150;
/// Seconds of each trip it may spend on a pane.
const TRIP_SECONDS: u64 = 60;
/// Shrimp make shorter, more frequent trips between their other browses.
const SHRIMP_TRIP_EVERY: u64 = 100;
const SHRIMP_TRIP_SECONDS: u64 = 20;
/// Seconds into a tank before any shrimp sets off for a pane, so one in a
/// new tank settles on the bed first. After it, each shrimp keeps its own
/// (id-staggered) trip window.
const SHRIMP_FIRST_TRIP: u64 = 60;
/// Cells a crawler taking hold of a pane may shift to fit its pane box.
const HOLD_RADIUS: i32 = 3;
/// Ticks it keeps one wander target on a pane, at most.
const WANDER_TICKS: u32 = 20 * TICKS_PER_SECOND;

/// Which pane a creature is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pane {
    /// None: it is on the bed, the side glass, hardscape or plants, or
    /// swimming.
    Off,
    /// The front glass: seen from below.
    Front,
    /// The back glass: seen from above.
    Back,
}

impl Pane {
    /// The saved byte (0 off, 1 front, 2 back).
    pub(in crate::world) fn code(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Front => 1,
            Self::Back => 2,
        }
    }

    /// The pane for a saved byte.
    pub(in crate::world) fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Off),
            1 => Some(Self::Front),
            2 => Some(Self::Back),
            _ => None,
        }
    }

    /// Its depth band.
    fn band(self) -> u8 {
        if self == Self::Back {
            DEPTH_BANDS - 1
        } else {
            0
        }
    }
}

impl Creature {
    /// The pane it is on (#371).
    #[must_use]
    pub fn pane(&self) -> Pane {
        self.pane
    }
}

/// The quarter turn and mirroring that head a pane crawler along `(dx,
/// dy)`: its sprite faces right, turned clockwise (down is one turn).
fn heading(dx: i32, dy: i32) -> (u8, bool) {
    match (dx.signum(), dy.signum()) {
        (-1, _) => (0, true),
        (0, 1) => (1, false),
        (0, -1) => (3, false),
        _ => (0, false),
    }
}

impl World {
    /// Whether `c`'s pane trip window is open, staggered by its id.
    fn pane_time(&self, k: &Kind, c: &Creature) -> bool {
        let (every, seconds) = if k.is_bottom_shrimp {
            (SHRIMP_TRIP_EVERY, SHRIMP_TRIP_SECONDS)
        } else {
            (TRIP_EVERY, TRIP_SECONDS)
        };
        let ticks = u64::from(TICKS_PER_SECOND);
        (self.tick + u64::from(c.id.0) * 7_919) % (every * ticks) < seconds * ticks
    }

    /// A crawler in its trip window heads for the nearer pane and takes
    /// hold where its pane box fits nearby. Returns whether it took hold
    /// or, for a shrimp, used this tick to move towards the pane.
    pub(super) fn seek_pane(&self, k: &Kind, c: &mut Creature) -> bool {
        let Some(size) = k.pane else {
            return false;
        };
        if c.fear > 0 || !self.pane_time(k, c) {
            return false;
        }
        // No shrimp sets off for a pane in a tank's first minute.
        if k.is_bottom_shrimp && self.tick < SHRIMP_FIRST_TRIP * u64::from(TICKS_PER_SECOND) {
            return false;
        }
        let has_footing = if k.is_bottom_shrimp && c.turn != 0 {
            self.on_surface(k, c.turn, c.x, c.y, c.band())
        } else {
            c.turn == 0 && self.supported(k, 0, c.x, c.y + ONE, c.band())
        };
        if !has_footing {
            return false;
        }
        if k.is_bottom_shrimp && c.hungry() {
            // Finish a meal it already found. A hungry shrimp also
            // forages elsewhere if the glass is bare and other food is
            // available.
            let edible = |v: u8| k.graze[usize::from(v)] != 0;
            if c.food.is_some_and(|i| self.edible_cell(k, i as usize))
                || (!self.algae.any_glass_where(edible) && self.anything_to_eat(k))
            {
                return false;
            }
        }
        let pane = if c.z * 2 < z_of(DEPTH_BANDS - 1) {
            Pane::Front
        } else {
            Pane::Back
        };
        let band = pane.band();
        if !(k.bands.0..=k.bands.1).contains(&band) {
            return false;
        }
        if c.band() != band || c.z != z_of(band) {
            if k.is_bottom_shrimp {
                // It eases across the bands itself, a step a tick, but sets
                // off only if its footing lets it cross into the next one
                // (a stepped bed may not); otherwise it carries on browsing
                // rather than sitting at the edge of the band.
                let next = match band.cmp(&c.band()) {
                    std::cmp::Ordering::Less => c.band() - 1,
                    std::cmp::Ordering::Equal => band,
                    std::cmp::Ordering::Greater => c.band() + 1,
                };
                if next != c.band()
                    && !(self.fits(k, c.turn, c.x, c.y, next) && self.walker_may_shift(k, c, next)
                        || self.walker_climb(k, c, next).is_some())
                {
                    return false;
                }
                c.tz = z_of(band);
                let depth = c.z;
                self.shift_depth(k, c);
                if c.z != depth && c.tz == z_of(band) {
                    (c.vx, c.vy, c.pitch) = (0, 0, 0);
                    return true;
                }
                return false;
            }
            c.tz = z_of(band);
            return false;
        }
        let pk = k.sized(size);
        let hold = if k.is_bottom_shrimp && self.fits(&pk, 3, c.x, c.y, band) {
            Some((c.x, c.y))
        } else {
            self.nearest_fit(&pk, 3, c.x, c.y, band, HOLD_RADIUS)
        };
        let Some((x, y)) = hold else {
            return false;
        };
        (c.x, c.y, c.turn, c.facing_left, c.pane) = (x, y, 3, false, pane);
        (c.vx, c.vy) = (0, -k.cruise);
        (c.tz, c.retarget, c.pitch, c.dodging) = (c.z, 0, 0, 0);
        if k.is_bottom_shrimp {
            c.food = None;
        }
        true
    }

    /// Let pane travel take over from other shrimp browsing while the
    /// shrimp is heading for or holding the glass.
    pub(super) fn step_shrimp_panes(
        &mut self,
        k: &Kind,
        c: &mut Creature,
        hungry: bool,
        rng: &mut Pcg32,
    ) -> bool {
        self.pursue(k, c);
        self.startle(k, c);
        if c.pane == Pane::Off {
            return !matches!(c.needs.action, Action::Cover | Action::Court)
                && self.seek_pane(k, c);
        }
        if c.fear > 0 {
            self.step_off(k, c);
            if c.pane == Pane::Off {
                return true;
            }
        }
        self.pane_step(k, c, rng);
        if hungry
            && c.pane != Pane::Off
            && k.grazes_algae
            && self.algae.glass > 0
            && let Some(reach) = self.feeding_reach(k, c)
        {
            self.graze_glass(k, reach, c);
        }
        true
    }

    /// One tick of a crawler on a pane (`k` its pane kind): a step a cell
    /// at its cruising pace towards its wander target, along the axis
    /// furthest off first, turned to the step. Its trip over (or
    /// frightened) it heads down instead, and steps off where it is
    /// stopped.
    pub(super) fn pane_step(&self, k: &Kind, c: &mut Creature, rng: &mut Pcg32) {
        let interval = u64::try_from((ONE + k.cruise / 2) / k.cruise).unwrap_or(1);
        if !(self.tick + u64::from(c.id.0)).is_multiple_of(interval) {
            return;
        }
        let leaving = c.fear > 0 || !self.pane_time(k, c);
        let band = c.pane.band();
        if leaving {
            (c.tx, c.ty) = (c.x, i32::try_from(self.height).unwrap_or(i32::MAX) * ONE);
        } else if c.retarget == 0 || (c.tx - c.x).abs() < ONE && (c.ty - c.y).abs() < ONE {
            self.pane_target(k, c, rng);
        } else {
            c.retarget = c
                .retarget
                .saturating_sub(u32::try_from(interval).unwrap_or(1));
        }
        let (dx, dy) = ((c.tx - c.x) / ONE, (c.ty - c.y) / ONE);
        let along = |v: i32| if v == 0 { None } else { Some(v.signum()) };
        let mut moves = [along(dx).map(|s| (s, 0)), along(dy).map(|s| (0, s))];
        if dy.abs() > dx.abs() {
            moves.swap(0, 1);
        }
        for (sx, sy) in moves.into_iter().flatten() {
            let (turn, left) = heading(sx, sy);
            let (x, y) = (c.x + sx * ONE, c.y + sy * ONE);
            if self.fits(k, turn, x, y, band) {
                (c.x, c.y, c.turn, c.facing_left) = (x, y, turn, left);
                (c.vx, c.vy) = (sx * k.cruise, sy * k.cruise);
                return;
            }
        }
        (c.vx, c.vy) = (0, 0);
        if leaving || !k.is_bottom_shrimp && dy > 0 && dx == 0 {
            self.step_off(k, c);
        } else {
            c.retarget = 0;
        }
    }

    /// A new wander target in the water on `c`'s pane, kept for at most
    /// [`WANDER_TICKS`].
    fn pane_target(&self, k: &Kind, c: &mut Creature, rng: &mut Pcg32) {
        let (width, height) = (
            i32::try_from(self.width).unwrap_or(i32::MAX),
            i32::try_from(self.height).unwrap_or(i32::MAX),
        );
        let top = i32::try_from(self.surface_row).unwrap_or(0) + 1;
        let half = k.w.max(k.h) / 2 + 1;
        let span = |lo: i32, hi: i32, rng: &mut Pcg32| {
            let count = u32::try_from((hi - lo).max(1)).unwrap_or(1);
            lo + i32::try_from(rng.next_u32() % count).unwrap_or(0)
        };
        c.tx = span(half, width - half, rng) * ONE + ONE / 2;
        c.ty = span(top + half, height - half, rng) * ONE + ONE / 2;
        c.retarget = WANDER_TICKS;
    }

    /// Off the pane where `c` is, upright with its edge box (it takes hold
    /// of the face under or beside it on its next crawl); it holds on if
    /// that box doesn't fit nearby, unless it is a shrimp and another band
    /// has room for it where it is.
    pub(super) fn step_off(&self, k: &Kind, c: &mut Creature) {
        let ek = k.sized(k.side);
        let band = c.band();
        if let Some((x, mut y)) = self.nearest_fit(&ek, 0, c.x, c.y, band, HOLD_RADIUS) {
            // Down onto what stopped it: the edge box is shorter.
            for _ in 0..2 * HOLD_RADIUS {
                if !self.fits(&ek, 0, x, y + ONE / 2, band) {
                    break;
                }
                y += ONE / 2;
            }
            (c.x, c.y, c.turn, c.pane) = (x, y, 0, Pane::Off);
            (c.vx, c.vy) = (0, 0);
            c.retarget = 0;
        } else if k.is_bottom_shrimp
            && let Some((x, y, b)) = self.other_band_fit(&ek, c.x, c.y, band)
        {
            // No room to stand upright beside the glass in its band (a gap
            // too narrow for its edge box): it lets go and drifts to the
            // nearest band with room for it, rather than clinging there
            // for good.
            (c.x, c.y, c.z, c.tz) = (x, y, z_of(b), z_of(b));
            (c.turn, c.pane) = (0, Pane::Off);
            (c.vx, c.vy) = (0, 0);
            c.retarget = 0;
        }
    }

    /// Where a shrimp on a pane at `(x, y)` in `band` would stand upright if
    /// it let go: there, or the nearest spot in its band, or the nearest
    /// band's, as `(x, y, band)`. `None` if its edge box fits nowhere near.
    pub(super) fn off_pane_spot(
        &self,
        k: &Kind,
        x: i32,
        y: i32,
        band: u8,
    ) -> Option<(i32, i32, u8)> {
        let ek = k.sized(k.side);
        self.nearest_fit_or_here(&ek, x, y, band)
            .map(|(nx, ny)| (nx, ny, band))
            .or_else(|| self.other_band_fit(&ek, x, y, band))
    }

    /// The nearest other band (front first) in `k`'s range where its upright
    /// body fits within [`HOLD_RADIUS`] of `(x, y)`, as `(x, y, band)`.
    fn other_band_fit(&self, k: &Kind, x: i32, y: i32, band: u8) -> Option<(i32, i32, u8)> {
        (1..DEPTH_BANDS)
            .flat_map(|d| [band.checked_sub(d), band.checked_add(d)])
            .flatten()
            .filter(|b| (k.bands.0..=k.bands.1).contains(b))
            .find_map(|b| {
                self.nearest_fit_or_here(k, x, y, b)
                    .map(|(nx, ny)| (nx, ny, b))
            })
    }

    /// Where `k`'s upright body fits in `band` at or near `(x, y)`.
    fn nearest_fit_or_here(&self, k: &Kind, x: i32, y: i32, band: u8) -> Option<(i32, i32)> {
        if self.fits(k, 0, x, y, band) {
            Some((x, y))
        } else {
            self.nearest_fit(k, 0, x, y, band, HOLD_RADIUS)
        }
    }
}

impl World {
    /// Each creature's pane for a save.
    pub(in crate::world) fn save_panes(&self) -> Vec<u8> {
        self.creatures.list.iter().map(|c| c.pane.code()).collect()
    }

    /// Restores each creature's pane from a save. A crawler or bottom
    /// shrimp with pane art can hold a pane in its matching band.
    pub(in crate::world) fn load_panes(&mut self, saved: &[u8]) -> Result<(), SaveError> {
        if saved.len() != self.creatures.list.len() {
            return Err(SaveError::Invalid(format!(
                "{} creature panes for {} creatures",
                saved.len(),
                self.creatures.list.len()
            )));
        }
        let mut creatures = std::mem::take(&mut self.creatures.list);
        for (c, &code) in creatures.iter_mut().zip(saved) {
            c.pane = Pane::from_code(code)
                .filter(|&p| {
                    p == Pane::Off
                        || (c.band() == p.band()
                            && self.grown_kind(c).is_some_and(|k| {
                                (k.zone == Zone::Surfaces || k.is_bottom_shrimp) && k.pane.is_some()
                            }))
                })
                .ok_or_else(|| {
                    SaveError::Invalid(format!("creature {}: pane out of range", c.id.0))
                })?;
        }
        self.creatures.list = creatures;
        Ok(())
    }

    /// Recover a pane shrimp saved while a tank edit overlapped its body.
    /// This runs after the save's terrain and depth bands are restored.
    pub(crate) fn settle_loaded_shrimp_panes(&mut self) {
        let mut creatures = std::mem::take(&mut self.creatures.list);
        for c in &mut creatures {
            if c.pane != Pane::Off
                && let Some(k) = self.grown_kind(c)
                && k.is_bottom_shrimp
            {
                self.unstick(&k, c);
            }
        }
        self.creatures.list = creatures;
    }
}

impl Kind {
    /// This kind with a `(w, h)` body.
    pub(super) fn sized(&self, (w, h): (i32, i32)) -> Self {
        let mut k = *self;
        (k.w, k.h) = (w, h);
        k
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CreatureId, MaterialTable, WorldConfig};

    #[test]
    fn a_shrimp_steps_onto_the_pane_from_a_face_and_lets_go_when_frightened() {
        let mut world = World::new(
            WorldConfig {
                width: 64,
                height: 48,
                seed: 5,
                water_level: 0.95,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let cherry = world.species().id("cherry_shrimp").unwrap();
        let id = world.add_creature(cherry, 10, 25).unwrap();
        let mut c = world.creature(id).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        // Its foot is on the left side of the tank, in the front band.
        (c.x, c.z, c.tz, c.turn) = (k.h * ONE / 2, 0, 0, 1);
        assert!(world.fits(&k, c.turn, c.x, c.y, c.band()));
        assert!(world.on_surface(&k, c.turn, c.x, c.y, c.band()));
        // A trip window is open at some tick of every period, wherever the
        // shrimp's phase puts it. Before the first minute it still stays put;
        // from the first window after that it sets off.
        let ticks = u64::from(TICKS_PER_SECOND);
        let first = SHRIMP_FIRST_TRIP * ticks;
        // Moves the clock to the first tick at or after `from` in its window.
        let open_at = |world: &mut World, c: &Creature, from: u64| {
            world.tick = (from..from + SHRIMP_TRIP_EVERY * ticks)
                .find(|&t| {
                    world.tick = t;
                    world.pane_time(&k, c)
                })
                .unwrap();
            world.tick
        };
        assert!(
            open_at(&mut world, &c, 0) < first,
            "it opens in the first minute"
        );
        let mut held = c.clone();
        assert!(!world.seek_pane(&k, &mut held), "no trip before the floor");
        assert_eq!(held.pane, Pane::Off);
        open_at(&mut world, &c, first);
        assert!(world.seek_pane(&k, &mut c), "a trip once the floor passes");
        assert_eq!(c.pane, Pane::Front);

        c.fear = 10;
        let k = world.grown_kind(&c).unwrap();
        let mut rng = Pcg32::new(u64::from(id.0), world.tick);
        assert!(world.step_shrimp_panes(&k, &mut c, false, &mut rng));
        assert_eq!((c.pane, c.turn), (Pane::Off, 0));
        assert!(world.fits(&k.sized(k.side), c.turn, c.x, c.y, c.band()));
    }

    /// A 64x48 tank walled (from the front band back) to a `gap`-cell shaft
    /// down to the tank floor around x 30, and a cherry shrimp on the front
    /// glass at the bottom of it, heading down: a hatchling if `young`.
    fn shrimp_in_a_shaft(gap: usize, young: bool) -> (World, CreatureId) {
        let mut world = World::new(
            WorldConfig {
                width: 64,
                height: 48,
                seed: 5,
                water_level: 0.95,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let cherry = world.species().id("cherry_shrimp").unwrap();
        let id = world.add_creature(cherry, 10, 25).unwrap();
        let rock = world.materials().id("rock").unwrap();
        world.set_build_band(Some(0));
        for (x0, x1) in [(0, 30 - gap / 2), (30 - gap / 2 + gap, 64)] {
            let rect = crate::Rect {
                x0,
                y0: 30,
                x1,
                y1: 48,
            };
            world.fill_rect(rect, rock, crate::Brush::Replace).unwrap();
            let body = world.body_at(x0, 40).unwrap();
            world.set_anchored(body, true);
        }
        let mut c = world.creature(id).unwrap().clone();
        (c.x, c.y, c.z, c.tz, c.turn, c.pane) = (30 * ONE, 44 * ONE, 0, 0, 1, Pane::Front);
        if young {
            c.growth = 0;
        }
        let k = world.grown_kind(&c).unwrap();
        assert!(world.fits(&k, c.turn, c.x, c.y, 0), "{:?}", (k.w, k.h));
        // Its edge body does not fit a narrow gap (an adult's, anyway).
        assert!(young || gap > 5 || !world.fits(&k.sized(k.side), 0, c.x, c.y, 0));
        *world.creature_mut(id).unwrap() = c;
        (world, id)
    }

    #[test]
    fn a_shrimp_that_cannot_step_off_still_lets_go_of_the_glass() {
        let (mut world, id) = shrimp_in_a_shaft(4, false);
        // Its trip window is shut until tick 2000, so it is heading down.
        world.tick = 1_000;
        for _ in 0..800 {
            world.tick();
            if world.creature(id).unwrap().pane == Pane::Off {
                break;
            }
        }
        let c = world.creature(id).unwrap();
        assert_eq!((c.pane, c.turn), (Pane::Off, 0), "it let go of the glass");
        assert!(c.band() > 0, "in a band where its body fits");
        let k = world.grown_kind(c).unwrap();
        assert!(world.fits(&k, c.turn, c.x, c.y, c.band()));
    }

    #[test]
    fn a_shrimp_that_matures_on_the_glass_is_never_left_in_a_solid() {
        // A hatchling's pane body fits a gap its grown one does not.
        let (mut world, id) = shrimp_in_a_shaft(2, true);
        let maturity = world
            .kind(world.creature(id).unwrap().species)
            .unwrap()
            .maturity;
        world.creature_mut(id).unwrap().growth = maturity;
        let c = world.creature(id).unwrap();
        let k = world.grown_kind(c).unwrap();
        assert!(
            !world.fits(&k, c.turn, c.x, c.y, c.band()),
            "it outgrew the gap"
        );
        for _ in 0..5 {
            world.tick();
            let c = world.creature(id).unwrap();
            let k = world.grown_kind(c).unwrap();
            assert!(
                world.fits(&k, c.turn, c.x, c.y, c.band()),
                "in a solid, {:?} turn {} {:?}",
                (c.x / ONE, c.y / ONE),
                c.turn,
                c.pane
            );
        }
    }

    #[test]
    fn a_shrimp_dying_on_the_glass_leaves_a_corpse_clear_of_solids() {
        // Wide enough for its pane body (3 across, turned) but not for the
        // 6-wide body it has off the glass, and in open water above it.
        for gap in [4, 40] {
            let (mut world, id) = shrimp_in_a_shaft(gap, false);
            let (x, y) = {
                let c = world.creature(id).unwrap();
                (c.x, c.y)
            };
            assert!(world.set_creature_age(id, u32::MAX));
            world.tick();
            assert!(world.creature(id).is_none(), "gap {gap}: it died");
            let corpse = &world.corpses()[0];
            assert!(
                world.fits_box(
                    i32::from(corpse.w),
                    i32::from(corpse.h),
                    corpse.x,
                    corpse.y,
                    Some(corpse.band),
                    true
                ),
                "gap {gap}: corpse {:?} in a solid, died at {:?}",
                (corpse.x / ONE, corpse.y / ONE, corpse.w, corpse.h),
                (x / ONE, y / ONE)
            );
        }
    }
}
