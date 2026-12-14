//! Breathing air (SPEC §2.4): air-breathers (frogs, labyrinth fish) take
//! a breath at the surface when due. The interval is 80–125% of the
//! species' `breath_interval_seconds` (20 s by default), by individual.
//!
//! - **A breath** is taken whenever one is due and there is air right
//!   above the body's top row. It then skims the surface for a few seconds
//!   before diving again.
//! - **Finding air.** While a breath is due the breather rises straight
//!   up if the water above is clear to the surface in its own band (a
//!   floating plant in another band is no obstacle). Otherwise it follows
//!   a coarse route towards a reachable gap, swimming down or changing
//!   depth bands if necessary. Searchers in the same body size class,
//!   zone and band range share a distance field. It follows the obstacles
//!   and nominal waterline, with air, water and bubbles all treated as open.
//!   A fish checks each step and the final approach against the live tank.
//!   If there is no route, it tries nearby gaps, preferring a clear [`SHAFT`].
//!   The cache is released after three seconds without a route search.
////! - **Giving up.** A search lasts [`SEEK`] of every [`RETRY`] after the
//!   breath fell due; in between, and while there is no gap at all, it
//!   wanders and feeds as usual, so it never freezes under a mat.
//! - **Suffocation.** Once a breath is [`GRACE`] overdue (time to rise
//!   through a tall tank), it builds up stress each second, towards
//!   [`STRESS_LIMIT`] over its species' `air_tolerance_seconds`, and dies
//!   of suffocation there. Frogs last minutes, labyrinth fish far longer.
//!   A breath lets the stress recover as it does in good water.
//!
//! - **The Air need** (#437). A species that weights Air shows the breath
//!   timer as a bar and weighs surfacing against its other needs (see
//!   `needs`): full at a breath, half-way when the next falls due, then
//!   draining over the grace and the species' `air_tolerance_seconds`
//!   towards empty at suffocation. Surfacing is then a choice, so a fish
//!   with air to spare finishes a meal or a drive-off first, but once a
//!   breath is [`URGENT`] overdue it goes up regardless: the emergency
//!   surfacing that keeps air-breathers from drowning in normal tanks. A
//!   species without the need surfaces as soon as a breath is due.
//! - **Gulpers** (`gulps_air`, the axolotl) breathe through their gills
//!   and only swim up now and then. Their Air observation, saved in the
//!   needs state, rises by a point every [`GULP_DRAIN`] (a few minutes from
//!   fresh to stale) and a gulp at the surface clears it. A stale
//!   observation only makes the trip more urgent: it never harms the
//!   gulper, which can't suffocate. A trip is a new choice only once it
//!   scores more than wandering does with its jitter (see `needs`), and
//!   one it has set out on carries on to the gulp past its search window,
//!   for up to [`CARRY`]. A gulper's windows come every [`GULP_RETRY`], so a
//!   surface it can't reach costs a bounded trip and a break, as a frog's.
//!
//! An obligate breather adds no state: the phases and the Air bar follow
//! from the saved `next_breath`.

use super::activity::Steer;
use super::needs::{Action, PERCENT};
use super::quirks::salt;
use super::{Creature, Kind, ONE, TICKS_PER_SECOND, World, centre_of, to_i64};
use crate::STRESS_LIMIT;

mod routes;
pub(super) use routes::Cache as Routes;

/// A centre and speed, with current compensation on a precise approach.
#[derive(Clone, Copy)]
pub(super) struct Target {
    pub(super) motion: (i32, i32, i32),
    pub(super) precise: bool,
}

impl From<(i32, i32, i32)> for Target {
    fn from(motion: (i32, i32, i32)) -> Self {
        Self {
            motion,
            precise: false,
        }
    }
}

/// Ticks it skims the surface for floating food after a breath.
const SKIM: u64 = 3 * TICKS_PER_SECOND as u64;
/// Ticks of each [`RETRY`] cycle, from the breath falling due, that it
/// spends looking for air.
const SEEK: u64 = 60 * TICKS_PER_SECOND as u64;
/// Ticks between the starts of searches while a breath is overdue.
const RETRY: u64 = 90 * TICKS_PER_SECOND as u64;
/// Ticks past the end of its [`SEEK`] window that a gulper which has set
/// out keeps rising: long enough to finish the rise through a tall tank
/// from the last moment of the window, but a bound, so a surface it can't
/// reach (walled off, or lidded where it is) costs it a trip and no more.
const CARRY: u64 = 40 * TICKS_PER_SECOND as u64;
/// Ticks between the starts of a gulper's search windows: its [`SEEK`] and
/// [`CARRY`] and a break in which it wanders and feeds.
const GULP_RETRY: u64 = 150 * TICKS_PER_SECOND as u64;
/// Ticks a breath may be overdue before it suffocates: long enough to
/// rise through the tallest water column.
pub(super) const GRACE: u64 = 45 * TICKS_PER_SECOND as u64;
/// Ticks a breath may be overdue before an air-breather with the Air need
/// stops weighing surfacing against its other needs and goes up. Well short
/// of [`GRACE`], so a fish held up by a meal still has the time to rise.
pub(super) const URGENT: u64 = 30 * TICKS_PER_SECOND as u64;
/// What an obligate breather's Air bar reads when a breath falls due.
const DUE_SATISFACTION: u8 = PERCENT / 2;
/// Ticks between the points a gulper's Air observation rises by (3 s, so
/// five minutes from a gulp to a wholly stale observation), before its own
/// pace scales it.
const GULP_DRAIN: u64 = 3 * TICKS_PER_SECOND as u64;
/// Staleness a gulper puts up with before it wants a gulp, before its own
/// patience scales it.
const GULP_TOLERANCE: u64 = 40;
/// Most gaps it weighs per tick, nearest first, when none near it has a
/// clear shaft: bounds the cost under a mat broken into many small gaps.
const MAX_GAPS: usize = 8;
/// Rows of open water a gap needs straight below it to be swum up into
/// from below whatever hangs from the surface around it (roots).
const SHAFT: i32 = 20;

/// Open water at the surface: columns `x0..x1` whose first cell below the
/// air is open water, in `row` or, where the surface ripples, higher.
#[derive(Clone, Copy, Debug)]
pub(super) struct Gap {
    x0: usize,
    x1: usize,
    row: usize,
}

impl Gap {
    /// Its width in cells.
    pub(super) fn width(&self) -> usize {
        self.x1 - self.x0
    }
}

/// Stress per second for a species that lasts `seconds` without air.
pub(super) fn air_stress(seconds: u32) -> u32 {
    if seconds == 0 {
        0
    } else {
        STRESS_LIMIT.div_ceil(seconds)
    }
}

impl World {
    /// `c`'s own time between breaths: 80–125% of the species' interval.
    pub(super) fn between_breaths(&self, k: &Kind, c: &Creature) -> u64 {
        self.quirks(c)
            .scale(salt::BREATH, 80, 125, k.breath_interval)
    }

    /// When a new air-breather's first breath falls due: a whole time
    /// between breaths away, as after a breath, so its Air bar starts full
    /// (new creatures start comfortable) and it surfaces in its own time.
    pub(super) fn first_breath(&self, k: &Kind, c: &Creature) -> u64 {
        self.tick + self.between_breaths(k, c)
    }

    /// Whether `c` is searching for air this tick (see [`SEEK`]). A gulper
    /// that wants a gulp sets out in the same sort of window, at a phase of
    /// its own, every [`GULP_RETRY`]. A rise it has set out on carries on
    /// past the window's end to the gulp, for up to [`CARRY`]: the window is
    /// when it sets out, not when it must turn back, but a surface it can't
    /// reach costs it one bounded trip and a break, as a frog's does. The
    /// phase doesn't depend on when the rise began, so it needs no state.
    pub(super) fn seeking_air(&self, k: &Kind, c: &Creature) -> bool {
        if k.gulps_air {
            let phase = (self.tick + u64::from(c.id.0)) % GULP_RETRY;
            return self.gulp_wanted(c) > 0
                && (phase < SEEK || (phase < SEEK + CARRY && c.needs.action == Action::Surface));
        }
        k.breathes_air
            && self
                .tick
                .checked_sub(c.next_breath)
                .is_some_and(|late| late % RETRY < SEEK)
    }

    /// Whether a breath is overdue enough that `c` goes up whatever else
    /// it wants: always for a species without the Air need.
    pub(super) fn must_surface(&self, k: &Kind, c: &Creature) -> bool {
        k.needs.is_none_or(|w| w.air == 0) || self.tick >= c.next_breath.saturating_add(URGENT)
    }

    /// How stale `c`'s gulp is past the staleness it puts up with.
    pub(super) fn gulp_wanted(&self, c: &Creature) -> u64 {
        let tolerance = self
            .quirks(c)
            .scale(salt::GULP_TOLERANCE, 70, 130, GULP_TOLERANCE);
        u64::from(c.needs.air).saturating_sub(tolerance)
    }

    /// How much `c` wants a breath now, from 0 (not at all) up: the Air
    /// deficit once a breath is due, or the stale part of a gulper's last
    /// gulp. Zero for a species without the need.
    pub(super) fn air_wanted(&self, k: &Kind, c: &Creature) -> u64 {
        if k.gulps_air {
            self.gulp_wanted(c)
        } else if k.breathes_air && self.tick >= c.next_breath {
            u64::from(PERCENT - self.air_satisfaction(k, c))
        } else {
            0
        }
    }

    /// Whether surfacing is a choice for `c` now: it wants a breath, is in
    /// a search window and the water has a gap to rise through.
    pub(super) fn surface_available(&self, k: &Kind, c: &Creature) -> bool {
        k.needs.is_some_and(|w| w.air > 0)
            && self.air_wanted(k, c) > 0
            && self.seeking_air(k, c)
            && !self.creatures.gaps.is_empty()
    }

    /// The Air bar: how well `c` is breathing, 0 to 100.
    ///
    /// An obligate breather reads its breath timer. It is full at a breath
    /// and falls evenly to [`DUE_SATISFACTION`] when the next falls due
    /// (its own 80–125% of the time between breaths), then evenly to empty
    /// over the grace and its tolerance, where it would die of suffocation.
    /// A gulper reads its saved observation.
    pub(super) fn air_satisfaction(&self, k: &Kind, c: &Creature) -> u8 {
        if k.gulps_air {
            return PERCENT.saturating_sub(c.needs.air);
        }
        let to_due = c.next_breath.saturating_sub(self.tick);
        let drop = u64::from(PERCENT - DUE_SATISFACTION);
        let lost = if to_due > 0 {
            let between = self.between_breaths(k, c).max(1);
            between.saturating_sub(to_due) * drop / between
        } else {
            let late = self.tick - c.next_breath;
            drop + late.min(GRACE + k.air_tolerance) * u64::from(DUE_SATISFACTION)
                / (GRACE + k.air_tolerance).max(1)
        };
        PERCENT.saturating_sub(u8::try_from(lost).unwrap_or(PERCENT))
    }

    /// A gulper's observation rises a point every [`GULP_DRAIN`], at a pace
    /// of its own (80–125%), and `c` takes a gulp at the surface when it
    /// wants one. A gulper never needs the water to be clear above it.
    pub(super) fn observe_air(&self, k: &Kind, c: &mut Creature) {
        if !k.gulps_air {
            return;
        }
        let every = self
            .quirks(c)
            .scale(salt::GULP_RATE, 80, 125, GULP_DRAIN)
            .max(1);
        if (self.tick + u64::from(c.id.0)).is_multiple_of(every) {
            c.needs.air = c.needs.air.saturating_add(1).min(PERCENT);
        }
        if self.gulp_wanted(c) > 0 {
            self.breathe(k, c);
        }
    }

    /// Whether `c` has gone [`GRACE`] past a breath (it suffocates).
    pub(super) fn out_of_air(&self, k: &Kind, c: &Creature) -> bool {
        k.air_stress > 0 && self.tick >= c.next_breath.saturating_add(GRACE)
    }

    /// Refreshes the surface gaps if any of `list` is searching for air,
    /// else clears them.
    pub(super) fn refresh_air_gaps(&mut self, list: &[Creature]) {
        let mut gaps = core::mem::take(&mut self.creatures.gaps);
        gaps.clear();
        if list
            .iter()
            .any(|c| self.kind(c.species).is_some_and(|k| self.seeking_air(k, c)))
        {
            self.surface_gaps(&mut gaps);
        }
        self.creatures.gaps = gaps;
        let mut routes = core::mem::take(&mut self.creatures.air_routes);
        self.refresh_air_routes(list, &mut routes);
        self.creatures.air_routes = routes;
    }

    fn refresh_air_routes(&self, list: &[Creature], routes: &mut Routes) {
        routes.start_tick(self.tick);
        if self.creatures.gaps.is_empty() {
            return;
        }
        let mut keys = [routes::Body::EMPTY; routes::MAX_FIELDS];
        let mut len = 0;
        // The creature list gives a stable priority if more distinct classes
        // are blocked than the cache can hold.
        for c in list {
            if c.held_until >= self.tick
                || !self.kind(c.species).is_some_and(|k| self.seeking_air(k, c))
            {
                continue;
            }
            let Some(k) = self.grown_kind(c) else {
                continue;
            };
            let body = routes::Body::of(&k, c);
            let key = body.bucket(self);
            if !keys[..len].contains(&key) && !self.clear_rise(routes, body, c) {
                keys[len] = key;
                len += 1;
                if len == keys.len() {
                    break;
                }
            }
        }
        routes.refresh(self, &keys[..len]);
    }

    /// Every gap at the surface, left to right.
    pub(super) fn surface_gaps(&self, out: &mut Vec<Gap>) {
        for x in 0..self.width {
            let Some(row) = self.interface(x) else {
                continue;
            };
            let open =
                self.creatures.swim[usize::from(self.cells[row * self.width + x].material.0)];
            match out.last_mut() {
                // Ripples: the run's lowest interface, where a body's top
                // row is in water all along and has air above somewhere.
                Some(g) if open && g.x1 == x => {
                    g.x1 += 1;
                    g.row = g.row.max(row);
                }
                _ if open => out.push(Gap {
                    x0: x,
                    x1: x + 1,
                    row,
                }),
                _ => {}
            }
        }
    }

    /// The first row below the air in column `x`, followed from the
    /// surface row (the water level drifts a little from it), if it has
    /// air above.
    fn interface(&self, x: usize) -> Option<usize> {
        let air = |y: usize| self.cells[y * self.width + x].material == self.creatures.air;
        let mut y = self.surface_row.min(self.height.checked_sub(1)?);
        if air(y) {
            while y + 1 < self.height && air(y) {
                y += 1;
            }
            (!air(y)).then_some(y)
        } else {
            while y > 0 && !air(y - 1) {
                y -= 1;
            }
            (y > 0).then_some(y)
        }
    }

    /// Whether there is air just above `c`'s body: its top row is the water's
    /// top row.
    pub(super) fn at_air(&self, c: &Creature) -> bool {
        let b = self.creature_body(c);
        b.y0 > 0
            && (b.x0..b.x1)
                .any(|x| self.cells[(b.y0 - 1) * self.width + x].material == self.creatures.air)
    }

    /// Takes a breath if there is air just above `c`'s body (the next is
    /// due in its own time between breaths; a gulper's observation is
    /// cleared instead). Returns whether it did.
    pub(super) fn breathe(&self, k: &Kind, c: &mut Creature) -> bool {
        let at_air = self.at_air(c);
        if at_air {
            if k.gulps_air {
                c.needs.air = 0;
            } else {
                c.next_breath = self.tick + self.between_breaths(k, c);
            }
        }
        at_air
    }

    /// Whether `c` is within its skim of the surface just after a breath,
    /// looking for floating food (a chase breaks it off).
    pub(super) fn skimming(&self, k: &Kind, c: &Creature) -> bool {
        // Its own rhythm: 80–125% of the time between breaths, and a skim
        // of 2–4 s.
        let between = self.between_breaths(k, c);
        let skim = self.quirks(c).scale(salt::SKIM, 67, 133, SKIM);
        k.breathes_air
            && c.quarry.is_none()
            && c.next_breath.saturating_sub(self.tick) > between - skim
    }

    /// Takes a breath if one is due and there is air above `c`; otherwise,
    /// while searching and if `seek` (see [`World::must_surface`]; else the
    /// needs choice sends it), where to swim for one. Just after a breath,
    /// it skims the surface for floating food.
    pub(super) fn air_target(
        &self,
        k: &Kind,
        c: &mut Creature,
        skip_skim: bool,
        seek: bool,
    ) -> Option<Target> {
        if self.tick >= c.next_breath && !self.breathe(k, c) {
            let target = if seek && self.seeking_air(k, c) {
                self.gap_target(k, c)
            } else {
                None
            };
            if target.is_some() {
                c.doing.steer = Steer::Rise;
            }
            return target;
        }
        // A skim is optional: a chase (an intruder to drive off, prey)
        // breaks it off.
        if !skip_skim && self.skimming(k, c) {
            let tx = c
                .food
                .map_or(c.tx, |i| centre_of(to_i64(i as usize % self.width)));
            c.doing.steer = Steer::Skim;
            return Some((tx, c.y - ONE, k.top).into());
        }
        None
    }

    /// Where to swim for air: directly up or along the shared field first.
    /// As a fallback, the nearest spot in a gap where `c`'s body
    /// sits with its top row in the water's top row. A gap with a clear
    /// shaft [`SHAFT`] rows down below it comes first: it swims across
    /// below the shaft (clear of hanging roots), then straight up. Else the
    /// nearest gap its body fits in at the top, else the nearest at all,
    /// swum to directly. `None` with no gap: the surface is covered.
    pub(super) fn gap_target(&self, k: &Kind, c: &mut Creature) -> Option<Target> {
        if self.clear_rise(&self.creatures.air_routes, routes::Body::of(k, c), c) {
            return Some(self.rise(k, c).into());
        }
        let gaps = &self.creatures.gaps;
        if gaps.is_empty() {
            return None;
        }
        if let Some(target) = self.creatures.air_routes.target(self, k, c) {
            return Some(target);
        }
        let (half_w, half_h) = (k.w * ONE / 2, k.h * ONE / 2);
        let spot = |g: &Gap| {
            // Half a cell in from each edge where the gap allows, so a
            // body easing to a stop on arrival still lies wholly inside.
            let (lo, hi) = (cell_fixed(g.x0) + half_w, cell_fixed(g.x1) - half_w);
            let margin = ((hi - lo) / 2).clamp(0, ONE / 2);
            let (lo, hi) = (lo + margin, hi - margin);
            // A gap narrower than the body: its middle.
            let x = if lo <= hi {
                c.x.clamp(lo, hi)
            } else {
                i32::midpoint(lo, hi)
            };
            (x, cell_fixed(g.row) + half_h)
        };
        let far = |&(x, y): &(i32, i32)| super::dist(x - c.x, y - c.y);
        let fits = |x: i32, y: i32| {
            self.fits(k, c.turn, x, y, c.band())
                || self.free_band(k, c.turn, x, y, c.band()).is_some()
        };
        let shaft = |(x, y): (i32, i32)| {
            let bottom = y + SHAFT * ONE;
            let mut at = y;
            while at < bottom {
                if !fits(x, at) {
                    return false;
                }
                at += k.h.max(1) * ONE;
            }
            fits(x, bottom)
        };
        let cell = usize::try_from(c.x.div_euclid(ONE)).unwrap_or(0);
        // Else nearest first, walking out both ways from the gaps around it.
        let split = gaps.partition_point(|g| g.x1 <= cell);
        let mut left = gaps[..split].iter().rev().map(spot).peekable();
        let mut right = gaps[split..].iter().map(spot).peekable();
        let (mut fitting, mut nearest) = (None, None);
        let mut weighed = 0;
        let direct = loop {
            if weighed == MAX_GAPS {
                break fitting.or(nearest)?;
            }
            weighed += 1;
            let next = match (left.peek(), right.peek()) {
                (Some(l), Some(r)) if far(l) <= far(r) => left.next(),
                (Some(_) | None, Some(_)) => right.next(),
                (Some(_), None) => left.next(),
                (None, None) => break fitting.or(nearest)?,
            }?;
            if shaft(next) {
                let (x, y) = next;
                // Across to the shaft, below it while not yet under it
                // (clear of hanging roots), then up it to the spot.
                let depth = if (x - c.x).abs() > half_w {
                    c.y.max(y + SHAFT * ONE)
                } else {
                    y
                };
                return Some((x, depth, k.top).into());
            }
            nearest = nearest.or(Some(next));
            if fitting.is_none() && fits(next.0, next.1) {
                fitting = Some(next);
            }
        };
        let (tx, ty) = direct;
        let target = if (tx - c.x).abs() < ONE {
            self.rise(k, c)
        } else {
            (tx, ty, k.top)
        };
        Some(target.into())
    }

    /// Consecutive boxes touch, covering every row from the body to the air.
    fn clear_rise(&self, routes: &Routes, body: routes::Body, c: &Creature) -> bool {
        let cell = usize::try_from(c.x.div_euclid(ONE)).unwrap_or(0);
        let Some(row) = self.interface(cell.min(self.width - 1)) else {
            return false;
        };
        let tall = body.tall * ONE;
        let top = cell_fixed(row) + tall / 2;
        let at = (c.y - tall).max(top);
        body.sweep(self, (c.x, at), (c.x, top))
            .is_some_and(|rect| routes.clear_rise(self, rect, body, c.band()))
    }

    /// Straight up for air, sliding along a ledge overhead towards the
    /// wander target until the way up is clear.
    fn rise(&self, k: &Kind, c: &Creature) -> (i32, i32, i32) {
        let tx = if self.fits(k, c.turn, c.x, c.y - ONE, c.band()) {
            c.x
        } else {
            c.tx
        };
        (tx, c.y - 8 * ONE, k.top)
    }
}

/// The fixed-point left or top edge of cell `v`.
fn cell_fixed(v: usize) -> i32 {
    i32::try_from(v)
        .unwrap_or(i32::MAX / ONE)
        .saturating_mul(ONE)
}
