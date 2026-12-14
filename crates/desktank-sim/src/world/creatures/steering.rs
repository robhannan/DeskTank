//! Species-specific steering in cell space, including curious fish approaching
//! the host cursor. None of these probes edits the grid.

use rand_pcg::Pcg32;

use super::activity::Steer;
use super::quirks::Quirks;

use super::{
    BITE, Creature, DEPTH_BANDS, FEET, Kind, ONE, Pane, REACHED, SEARCH_EVERY, TICKS_PER_SECOND,
    World, Zone, body, centre_of, clamp_target, dist, extent, school, to_i64, z_of, zone,
};
use crate::field::FIELD_SCALE;
use crate::rng::splitmix64;

/// How far a hungry shrimp senses a grazeable sponge filter, in cells (DV4).
const SPONGE_GRAZE_SENSE: i64 = 96;
/// Ticks a grazing shrimp keeps one perch spot on the sponge before shifting
/// along the foam (10 world seconds).
const SPONGE_PERCH_TICKS: u64 = 200;
/// Salt for deterministic sponge-perch selection.
const SPONGE_PERCH_SALT: u64 = 0x7370_6f6e_6765;

/// Each shrimp has its own schedule for browsing surfaces and returning to
/// ordinary bottom foraging. The phase is derived from the seed and id.
const SHRIMP_BROWSE_PERIOD: u64 = 60 * TICKS_PER_SECOND as u64;
const SHRIMP_BROWSE_TICKS: u64 = 42 * TICKS_PER_SECOND as u64;
const SHRIMP_BROWSE_SALT: u64 = 0x6272_6f77_7365;
const SHRIMP_SWIM_REACH: i64 = 16 * ONE as i64;

const CURSOR_SENSE_LENGTHS: i64 = 6;
const CURSOR_INTEREST_TICKS: u64 = 20 * TICKS_PER_SECOND as u64;
const CURSOR_COOLDOWN_TICKS: u64 = 30 * TICKS_PER_SECOND as u64;
/// The approach eases in and holds within a fraction of a cell of its target.
const CURSOR_ARRIVAL: i64 = ONE as i64 / 8;

/// Salt for a curious fish's interest rhythm, and for its pour linger draw.
const CURSOR_INTEREST_SALT: u64 = 0x6375_7269_6f75;
pub(super) const POUR_SALT: u64 = 0x706f_7572;

/// Whether a curious fish is interested in the cursor this tick: for
/// [`CURSOR_INTEREST_TICKS`] of every interest-and-cool-down cycle, at a
/// phase of its own. It is worked out from the tick, not kept, so a saved
/// and reloaded tank watches and loses interest exactly as before.
pub(super) fn interested(seed: u64, id: super::CreatureId, tick: u64) -> bool {
    let period = CURSOR_INTEREST_TICKS + CURSOR_COOLDOWN_TICKS;
    let phase = splitmix64(seed ^ CURSOR_INTEREST_SALT ^ u64::from(id.0).wrapping_mul(0x9e37_79b9))
        % period;
    (tick + phase) % period < CURSOR_INTEREST_TICKS
}

impl World {
    /// One pixel step at the species' cruising speed. Trace the contour
    /// with solid material against the foot, including inside/outside corners.
    /// A scooped support or a net drop into open water lets the snail sink.
    /// After the step it turns its foot onto the face it holds.
    pub(super) fn crawl(&self, k: &Kind, c: &mut Creature, target: Option<(i32, i32)>) {
        let interval = u64::try_from((ONE + k.cruise / 2) / k.cruise).unwrap_or(1);
        if !(self.tick + u64::from(c.id.0)).is_multiple_of(interval) {
            return;
        }
        self.crawl_step(k, c, target);
    }

    fn crawl_step(&self, k: &Kind, c: &mut Creature, target: Option<(i32, i32)>) {
        // Landed from a swim: back onto whole cells, heading along a face.
        self.settle(k, c);
        let (turn, band) = (c.turn, c.band());
        let free = |dx, dy| self.fits(k, turn, c.x + dx * ONE, c.y + dy * ONE, band);
        let face = self.support_face(k, turn, c.x, c.y, band);
        // A swimmer can drop from an overhang towards a target below it.
        // The first step clears the ceiling so the crawler can sink on
        // subsequent steps, even where it still has diagonal support.
        if k.swim_every > 0
            && face == Some((0, -1))
            && target.is_some_and(|(_, y)| {
                let reach = i32::try_from(k.reach).unwrap_or(0) * ONE;
                y - c.y > extent(k, turn).1 * ONE / 2 + reach
            })
            && self.fits(k, 0, c.x, c.y + ONE, band)
        {
            (c.y, c.turn, c.vx, c.vy) = (c.y + ONE, 0, 0, 0);
            return;
        }
        let heading = if (c.vx, c.vy) != (0, 0)
            && (face.is_some() || self.at_corner(k, turn, c.x, c.y, band))
        {
            (c.vx.signum(), c.vy.signum())
        } else if let Some((x, y)) = face {
            (y, -x)
        } else {
            if free(0, 1) {
                c.y += ONE;
            }
            (c.vx, c.vy) = (0, 0);
            return;
        };
        let (dx, dy) = heading;
        let right = (-dy, dx);
        let left = (dy, -dx);
        // Targeted crawlers can travel around a contour in either direction.
        // Keep their foot on the same side as they round a corner.
        let (inside, outside) = if k.needs.is_some() && FEET[usize::from(turn)] == left {
            (left, right)
        } else {
            (right, left)
        };
        let direct = target.zip(face).and_then(|((x, y), (fx, fy))| {
            let (dx, dy) = (x - c.x, y - c.y);
            let (w, h) = extent(k, turn);
            let reach =
                (w * fx.abs() + h * fy.abs()) * ONE / 2 + i32::try_from(k.reach).unwrap_or(0) * ONE;
            // A target beyond this face is around the contour. Turning back
            // towards it here would undo the climb on the next tick.
            let along = dx * fy - dy * fx;
            if dx * fx + dy * fy > reach || along.abs() < ONE {
                return None;
            }
            let (sx, sy) = (fy * along.signum(), -fx * along.signum());
            (free(sx, sy)
                && self.supported(k, turn, c.x + (sx + fx) * ONE, c.y + (sy + fy) * ONE, band))
            .then_some((sx, sy))
        });
        if let Some((x, y)) = direct.or_else(|| {
            [inside, heading, outside, (-dx, -dy)]
                .into_iter()
                .find(|&(x, y)| {
                    free(x, y) && self.on_surface(k, turn, c.x + x * ONE, c.y + y * ONE, band)
                })
        }) {
            c.x += x * ONE;
            c.y += y * ONE;
            (c.vx, c.vy) = (x * k.cruise, y * k.cruise);
        }
        // Only diagonal support (an outside corner): keep the turn until a
        // face is found, so it doesn't flicker.
        if let Some(face) = self.support_face(k, c.turn, c.x, c.y, band) {
            self.attach(k, c, face);
        }
        c.face_along(c.vx, c.vy);
    }

    /// Look for cover along the connected contour in either direction.
    /// A second look follows the steering target itself, which can take a
    /// different route at a junction. Offer only a target it can reach.
    pub(super) fn find_crawl_cover(
        &self,
        k: &Kind,
        c: &Creature,
        sense: i32,
    ) -> Option<(i32, i32, u8)> {
        let band = c.band();
        if c.pane != Pane::Off || !self.on_surface(k, c.turn, c.x, c.y, band) {
            return None;
        }
        let (fx, fy) = self
            .support_face(k, c.turn, c.x, c.y, band)
            .unwrap_or(FEET[usize::from(c.turn)]);
        [(fy, -fx), (-fy, fx)]
            .into_iter()
            .filter_map(|(dx, dy)| {
                let mut probe = c.clone();
                (probe.vx, probe.vy) = (dx * k.cruise, dy * k.cruise);
                for _ in 0..sense {
                    let before = (probe.x, probe.y, probe.turn);
                    self.crawl_step(k, &mut probe, None);
                    if (probe.x, probe.y, probe.turn) == before
                        || !self.on_surface(k, probe.turn, probe.x, probe.y, band)
                    {
                        break;
                    }
                    let (w, h) = extent(k, probe.turn);
                    if self.in_cover(w, h, probe.x, probe.y, band) {
                        let target = (probe.x, probe.y);
                        let steps = self.crawl_cover_steps(k, c, target, sense)?;
                        return Some((steps, target));
                    }
                }
                None
            })
            .min_by_key(|&(steps, _)| steps)
            .map(|(_, (x, y))| (x, y, band))
    }

    fn crawl_cover_steps(
        &self,
        k: &Kind,
        c: &Creature,
        target: (i32, i32),
        sense: i32,
    ) -> Option<i32> {
        let mut probe = c.clone();
        (probe.tx, probe.ty) = target;
        for step in 1..=sense {
            let before = (probe.x, probe.y, probe.turn);
            self.crawl_step(k, &mut probe, Some(target));
            if self.cover_target(k, &probe).2 == 0 {
                return Some(step);
            }
            if (probe.x, probe.y, probe.turn) == before
                || !self.on_surface(k, probe.turn, probe.x, probe.y, probe.band())
            {
                break;
            }
        }
        None
    }

    /// A crawler scores food, company and cover before moving. The result biases
    /// steps along a face or the direction of a scheduled swim.
    pub(super) fn surface_need_target(
        &self,
        k: &Kind,
        c: &mut Creature,
        hungry: bool,
        rng: &mut Pcg32,
    ) -> Option<(i32, i32)> {
        let weights = k.needs?;
        self.observe_shelter(k, c);
        self.observe_breeding(k, c);
        if c.fear > 0 {
            c.needs.interrupt();
            return None;
        }
        self.choose_food(k, c, hungry);
        let food = c.food.map(|i| self.food_steering_target(k, c, i));
        let shoal = (k.shoaling && weights.social > 0 && c.needs.wants_company(food.is_some()))
            .then(|| self.shoal_company(k, c));
        match self.choose_need_action(k, c, food, shoal.as_ref(), None, rng) {
            super::needs::Action::Forage => food.map(|(x, y, _)| (x, y)),
            super::needs::Action::School => shoal?.approach.map(|(_, x, y)| (x, y)),
            super::needs::Action::Cover => Some((c.tx, c.ty)),
            super::needs::Action::Court => {
                let (x, y, _) = self.court_target(k, c);
                Some((x, y))
            }
            _ => None,
        }
    }

    /// Turns `c` so its foot rests on `face`. The new box keeps the old
    /// box's edge on that face and slides along it, nearest first and ahead
    /// before behind, by up to the difference in its sides; if no spot fits
    /// and touches the face, `c` keeps its turn.
    fn attach(&self, k: &Kind, c: &mut Creature, face: (i32, i32)) {
        let Some(turn) = FEET.iter().position(|&f| f == face) else {
            return;
        };
        let turn = u8::try_from(turn).unwrap_or(0);
        if turn == c.turn {
            return;
        }
        let ((ow, oh), (nw, nh)) = (extent(k, c.turn), extent(k, turn));
        let (fx, fy) = face;
        let (x, y) = (
            c.x + fx * (ow - nw) * ONE / 2,
            c.y + fy * (oh - nh) * ONE / 2,
        );
        // Along the face, signed so positive is the way it was going.
        let (ax, ay) = (fy.abs(), fx.abs());
        let ahead = if c.vx * ax + c.vy * ay < 0 { -1 } else { 1 };
        let slide = (k.w - k.h).abs();
        for s in std::iter::once(0).chain((1..=slide).flat_map(|s| [s, -s])) {
            let (nx, ny) = (x + ax * ahead * s * ONE, y + ay * ahead * s * ONE);
            let band = c.band();
            if self.fits(k, turn, nx, ny, band)
                && self.supported(k, turn, nx + fx * ONE, ny + fy * ONE, band)
            {
                (c.x, c.y, c.turn) = (nx, ny, turn);
                return;
            }
        }
    }

    /// Whether a body in `band` at `(x, y)` overlaps something it can hold:
    /// the tank glass, or a cell that blocks it other than air (a plant
    /// only in reach of its band).
    pub(super) fn supported(&self, k: &Kind, turn: u8, x: i32, y: i32, band: u8) -> bool {
        let Some(b) = body(k, turn, x, y, self.width, self.height) else {
            return true; // tank glass
        };
        (b.y0..b.y1).any(|y| {
            (y * self.width + b.x0..y * self.width + b.x1)
                .any(|i| self.cells[i].material != self.creatures.air && self.blocks(i, Some(band)))
        })
    }

    /// The side a body turned `turn` at `(x, y)` holds on to: the face under
    /// its foot if there is one, so a crawler in an inside corner keeps its
    /// turn, then down, right, left and up.
    fn support_face(&self, k: &Kind, turn: u8, x: i32, y: i32, band: u8) -> Option<(i32, i32)> {
        std::iter::once(FEET[usize::from(turn)])
            .chain([(0, 1), (1, 0), (-1, 0), (0, -1)])
            .find(|&(dx, dy)| self.supported(k, turn, x + dx * ONE, y + dy * ONE, band))
    }

    fn at_corner(&self, k: &Kind, turn: u8, x: i32, y: i32, band: u8) -> bool {
        [(1, 1), (-1, 1), (1, -1), (-1, -1)]
            .into_iter()
            .any(|(dx, dy)| self.supported(k, turn, x + dx * ONE, y + dy * ONE, band))
    }

    pub(super) fn on_surface(&self, k: &Kind, turn: u8, x: i32, y: i32, band: u8) -> bool {
        self.support_face(k, turn, x, y, band).is_some() || self.at_corner(k, turn, x, y, band)
    }

    pub(super) fn shrimp_browses(&self, k: &Kind, c: &Creature) -> bool {
        k.is_bottom_shrimp
            && c.fear == 0
            && c.satiety >= BITE
            && !matches!(
                c.needs.action,
                super::needs::Action::Cover | super::needs::Action::Court
            )
            && (self.tick
                + splitmix64(self.seed ^ u64::from(c.id.0) ^ SHRIMP_BROWSE_SALT)
                    % SHRIMP_BROWSE_PERIOD)
                % SHRIMP_BROWSE_PERIOD
                < SHRIMP_BROWSE_TICKS
    }

    /// During a browse, prefer surface film and hold it while it is reachable.
    /// Search on the usual food cadence, with ordinary food as a fallback.
    pub(super) fn choose_surface_film(&self, k: &Kind, c: &mut Creature, hungry: bool) -> bool {
        let head = (c.y - k.h * ONE / 2).div_euclid(ONE);
        let film_above = i64::from(head) - 1;
        if let Some(food) = c.food.filter(|&i| self.edible_coat(k, i as usize)) {
            let (_, fy) = self.food_centre(food);
            let reachable = c.turn != 0 || self.reachable_browse_film(k, c, food);
            if !reachable && i64::from(fy.div_euclid(ONE)) < film_above {
                c.food = None;
            } else if reachable
                && (c.turn != 0 || fy <= c.y || self.fits(k, 0, c.x, c.y + ONE, c.band()))
            {
                return true;
            }
        }
        if c.turn == 0
            && (self.tick + u64::from(c.id.0)).is_multiple_of(SEARCH_EVERY)
            && self.algae.any_coat_where(|v| k.graze[usize::from(v)] != 0)
        {
            let (food, surface_food) = self.search_food(k, c, Some(film_above), hungry);
            c.food = food;
            return surface_food;
        }
        self.choose_food(k, c, hungry);
        false
    }

    /// Farther film needs an exposed face that comes down to the shrimp's
    /// height. Check just the climbing column, within the food search radius.
    pub(super) fn reachable_browse_film(&self, k: &Kind, c: &Creature, food: u32) -> bool {
        let (fx, fy) = self.food_centre(food);
        if dist(fx - c.x, fy - c.y) <= SHRIMP_SWIM_REACH {
            return true;
        }
        let Some((x, band)) = self.food_climb_spot(k, c, food) else {
            return false;
        };
        let index = food as usize;
        let column = index % self.width;
        let head = (c.y - k.h * ONE / 2).div_euclid(ONE);
        let Ok(head) = usize::try_from(head) else {
            return false;
        };
        let bottom = head * self.width + column;
        self.blocks(bottom, Some(band))
            && self.algae_water(index).any(|water| {
                water / self.width == index / self.width
                    && (water % self.width < column) == (x < fx)
            })
            && (index..=bottom)
                .step_by(self.width)
                .all(|i| self.blocks(i, Some(band)))
    }

    /// Take hold of the face beside an upright shrimp whose food is above
    /// its body. It turns onto the face like a crawler.
    fn start_climb(&self, k: &Kind, c: &mut Creature) -> bool {
        if c.fear > 0 {
            return false;
        }
        let Some((fx, fy)) = c.food.map(|i| self.food_centre(i)) else {
            return false;
        };
        // Beyond the reach of its head: food it can eat from the bed (or
        // with a step up) isn't worth a climb.
        if fy >= c.y - extent(k, 0).1 * ONE / 2 - ONE {
            return false;
        }
        // Into the band of the face that holds the food, to reach it.
        if let Some((_, _, b)) = c.food.and_then(|i| self.food_face(k, c, i))
            && b != c.band()
        {
            c.tz = z_of(b);
        }
        let band = c.band();
        let sides = match fx.cmp(&c.x) {
            std::cmp::Ordering::Greater => [1, 1],
            std::cmp::Ordering::Less => [-1, -1],
            std::cmp::Ordering::Equal => [1, -1],
        };
        // Against the face, or at the spot beside it it walked to: a face
        // above its head (a film over a bare foot of rock) is held turned.
        let at_spot = self
            .climb_spot(k, c)
            .is_some_and(|x| (x - c.x).abs() <= ONE);
        for side in sides {
            if at_spot || self.supported(k, 0, c.x + side * ONE, c.y, band) {
                self.attach(k, c, (side, 0));
                if c.turn != 0 {
                    (c.vx, c.vy) = (0, -k.cruise);
                    c.face_along(0, -1);
                    return true;
                }
            }
        }
        false
    }

    fn approach_film(&self, k: &Kind, c: &mut Creature) -> bool {
        let Some(food) = c.food else {
            return false;
        };
        let x = self
            .climb_spot(k, c)
            .unwrap_or_else(|| self.food_centre(food).0);
        if self.step_toward(k, c, (x, c.y, k.top).into(), true, false) == super::Move::Blocked {
            c.ignore = c.food.take();
            return false;
        }
        c.pitch = 0;
        c.face_along(c.vx, 0);
        true
    }

    /// Take hold of a plant the shrimp has swum to or approach nearby
    /// side glass with edible film above it.
    fn browse_nearby_surface(&self, k: &Kind, c: &mut Creature, surface_food: bool) -> bool {
        let Some(body) = body(k, 0, c.x, c.y, self.width, self.height) else {
            return false;
        };
        let sides = [
            (body.x0.checked_sub(1), body.x0, -1, 0),
            (
                (body.x1 < self.width).then_some(body.x1),
                self.width - body.x1,
                1,
                1,
            ),
        ];
        let band = c.band();
        for (column, gap, face, side) in sides {
            let plant = column.is_some_and(|x| {
                self.plant_count() != 0
                    && (body.y0..body.y1).any(|y| {
                        let i = y * self.width + x;
                        self.plants.part(self.cells[i].material).is_some()
                            && self.blocks(i, Some(band))
                    })
                    // Wait until it lifts off so it can still walk through planted terraces.
                    && self.fits(k, 0, c.x, c.y + ONE, band)
            });
            let glass = gap <= 4
                && (!surface_food || gap == 0)
                && self.side_glass_algae()
                    [body.y0.saturating_sub(12) / FIELD_SCALE..body.y0 / FIELD_SCALE]
                    .iter()
                    .any(|coat| coat[side] != 0 && k.graze[usize::from(coat[side] >> 4)] > 0);
            if !(plant || glass) {
                continue;
            }
            self.attach(k, c, (face, 0));
            if c.turn != 0 {
                (c.vx, c.vy) = (0, -k.cruise);
                c.face_along(0, -1);
                return true;
            }
            let half_width = k.w * ONE / 2;
            let wall_x = if face < 0 {
                half_width
            } else {
                i32::try_from(self.width).unwrap_or(0) * ONE - half_width
            };
            if glass
                && self.step_toward(k, c, (wall_x, c.y, k.cruise).into(), true, false)
                    == super::Move::Moved
            {
                c.pitch = 0;
                c.face_along(c.vx, 0);
                return true;
            }
        }
        false
    }

    /// Swim a short distance through water to the exposed face of a film.
    /// At the landing point it touches the support and tries to turn onto it.
    fn swim_to_film(&self, k: &Kind, c: &mut Creature) -> bool {
        let Some(food) = c.food else {
            return false;
        };
        let index = food as usize;
        let (fx, fy) = self.food_centre(food);
        let band = c.band();
        if !self.edible_coat(k, index)
            || dist(fx - c.x, fy - c.y) > SHRIMP_SWIM_REACH
            || !self.blocks(index, Some(band))
        {
            return false;
        }
        let landing = self
            .algae_water(index)
            .filter_map(|water| {
                let (wx, wy) = self.food_centre(u32::try_from(water).ok()?);
                let (dx, dy) = ((wx - fx).signum(), (wy - fy).signum());
                let x = fx + dx * (k.w + 1) * ONE / 2;
                let y = fy + dy * (k.h + 1) * ONE / 2;
                self.fits(k, 0, x, y, band).then_some((x, y, (-dx, -dy)))
            })
            .min_by_key(|&(x, y, _)| dist(x - c.x, y - c.y));
        let Some((x, y, face)) = landing else {
            return false;
        };
        let before = (c.x, c.y, c.turn, c.vx, c.vy);
        let here = dist(x - c.x, y - c.y);
        if c.turn != 0 {
            // A nearby spot on the current face is a crawl away.
            if here <= i64::from(k.w * ONE) {
                return false;
            }
            self.let_go(k, c);
            if c.turn != 0 {
                return false;
            }
        }
        if dist(x - c.x, y - c.y) <= i64::from(k.top) {
            (c.x, c.y) = (x, y);
            self.attach(k, c, face);
            let (dx, dy) = face;
            if FEET[usize::from(c.turn)] != face
                || !self.supported(k, c.turn, c.x + dx * ONE, c.y + dy * ONE, band)
            {
                (c.x, c.y, c.turn, c.vx, c.vy) = before;
                return false;
            }
            (c.vx, c.vy, c.pitch) = (0, 0, 0);
            c.tz = z_of(band);
            return true;
        }
        let old_velocity = (c.vx, c.vy);
        if face == (0, 1) && c.y > y && !self.fits(k, 0, c.x + (x - c.x).signum() * ONE, c.y, band)
        {
            // Clear the lip vertically before trying to cross it.
            (c.vx, c.vy) = (0, (y - c.y).max(-k.top));
        } else {
            super::steer(k, c, x, y, k.top, true);
        }
        self.apply_current(c, false);
        // Slide up the lip of the destination if the direct approach hits
        // it. A depth dodge around it would leave the perch unreachable.
        let moved = self.try_move_with_slide(k, c, false, false);
        if moved == super::Move::Moved && dist(x - c.x, y - c.y) < here {
            c.tz = z_of(band);
            self.update_swim_heading(k, c, old_velocity, super::TURN_SPEED);
            true
        } else {
            (c.x, c.y, c.turn, c.vx, c.vy) = before;
            false
        }
    }

    /// Browse a surface or climb to food above the bed (#370).
    /// Returns whether the shrimp used its tick swimming or on a face.
    pub(super) fn forage_climb(
        &mut self,
        k: &Kind,
        c: &mut Creature,
        hungry: bool,
        browsing: bool,
        surface_food: bool,
    ) -> bool {
        if !k.is_bottom_shrimp {
            return false;
        }
        if c.turn == 0 {
            if surface_food && self.swim_to_film(k, c) {
                return true;
            }
            let started_browsing = ((hungry || surface_food) && self.start_climb(k, c))
                || (browsing && self.browse_nearby_surface(k, c, surface_food));
            if !started_browsing {
                return surface_food && self.approach_film(k, c);
            }
            if c.turn == 0 {
                return true;
            }
        }
        c.pitch = 0;
        if hungry && self.anything_to_eat(k) && self.eat(k, c) {
            c.food = None;
        }
        self.climb(k, c, browsing)
    }

    /// Step closer to food along a face. Browsing shrimp keep exploring
    /// the contour when they have eaten or cannot get closer. A shrimp
    /// gives up the face when frightened, unsupported or done foraging.
    fn climb(&self, k: &Kind, c: &mut Creature, browsing: bool) -> bool {
        if c.fear > 0
            || (!browsing && !c.hungry())
            || !self.on_surface(k, c.turn, c.x, c.y, c.band())
        {
            self.let_go(k, c);
            return c.turn != 0;
        }
        if c.food.is_none() && c.hungry() && !browsing {
            c.food = self.nearest_food(k, c);
        }
        if c.food.is_none() && !browsing {
            self.let_go(k, c);
            return c.turn != 0;
        }
        let interval = u64::try_from((ONE + k.cruise / 2) / k.cruise).unwrap_or(1);
        if !(self.tick + u64::from(c.id.0)).is_multiple_of(interval) {
            return true;
        }
        let Some((fx, fy)) = c.food.map(|i| self.food_centre(i)) else {
            return self.browse_contour(k, c);
        };
        let (turn, band) = (c.turn, c.band());
        let here = dist(fx - c.x, fy - c.y);
        let step = [(0, -1), (1, 0), (-1, 0), (0, 1)]
            .into_iter()
            .map(|(dx, dy)| (dx, dy, dist(fx - c.x - dx * ONE, fy - c.y - dy * ONE)))
            .filter(|&(dx, dy, d)| {
                let (x, y) = (c.x + dx * ONE, c.y + dy * ONE);
                d < here && self.fits(k, turn, x, y, band) && self.on_surface(k, turn, x, y, band)
            })
            .min_by_key(|&(_, _, d)| d);
        let Some((dx, dy, _)) = step else {
            if browsing {
                return self.swim_to_film(k, c) || self.browse_contour(k, c);
            }
            c.ignore = c.food.take();
            self.let_go(k, c);
            return c.turn != 0;
        };
        c.x += dx * ONE;
        c.y += dy * ONE;
        (c.vx, c.vy) = (dx * k.cruise, dy * k.cruise);
        if let Some(face) = self.support_face(k, c.turn, c.x, c.y, band) {
            self.attach(k, c, face);
        }
        // Pressed to the face: where a bite or a step left a gap under its
        // foot, it closes it, by half a cell where a box with an even side
        // sits off the cell grid.
        let (fx, fy) = FEET[usize::from(c.turn)];
        if c.turn != 0
            && let Some(d) = [ONE, ONE / 2]
                .into_iter()
                .find(|&d| self.fits(k, c.turn, c.x + fx * d, c.y + fy * d, band))
        {
            c.x += fx * d;
            c.y += fy * d;
        }
        c.face_along(c.vx, c.vy);
        true
    }

    fn browse_contour(&self, k: &Kind, c: &mut Creature) -> bool {
        let before = (c.x, c.y, c.turn);
        self.crawl_step(k, c, None);
        if (c.x, c.y, c.turn) != before {
            return true;
        }
        if let Some(food) = c.food.take() {
            c.ignore = Some(food);
        }
        self.let_go(k, c);
        c.turn != 0
    }

    /// Turns a shrimp on a face upright where it is, shifted off the face
    /// as far as it must to fit, to drift back down to the bed. It holds on
    /// if there is no room to turn.
    pub(super) fn let_go(&self, k: &Kind, c: &mut Creature) {
        if c.turn == 0 {
            return;
        }
        let (fx, fy) = FEET[usize::from(c.turn)];
        let slide = (k.w - k.h).abs() / 2 + 1;
        if let Some((x, y)) = (0..=slide)
            .map(|s| (c.x - fx * s * ONE, c.y - fy * s * ONE))
            .find(|&(x, y)| self.fits(k, 0, x, y, c.band()))
        {
            (c.x, c.y, c.turn) = (x, y, 0);
            (c.vx, c.vy) = (0, k.cruise);
        }
    }

    /// The face that holds food cell `i`, for a shrimp to climb to it: the
    /// side of the food a blocking cell is on, `(dx, dy)`, and the band
    /// nearest `c`'s, within its species' bands, that cell blocks in.
    /// `None` if nothing but more food beside it blocks in any of those
    /// bands.
    fn food_face(&self, k: &Kind, c: &Creature, food: u32) -> Option<(i32, i32, u8)> {
        let (cell, width) = (food as usize, self.width);
        let (col, row) = (cell % width, cell / width);
        let beside = [
            (col + 1 < width).then(|| (1, 0, cell + 1)),
            (col > 0).then(|| (-1, 0, cell - 1)),
            (row + 1 < self.height).then(|| (0, 1, cell + width)),
            (row > 0).then(|| (0, -1, cell - width)),
        ];
        let (band, (lo, hi)) = (c.band(), k.bands);
        (0..DEPTH_BANDS)
            .flat_map(|d| [band.checked_sub(d), band.checked_add(d)])
            .flatten()
            .filter(|b| (lo..=hi).contains(b))
            .find_map(|b| {
                beside.iter().flatten().find_map(|&(dx, dy, j)| {
                    // More of a film is food, not the face it grows on.
                    (self.cells[j].material != self.creatures.air
                        && !self.edible_cell(k, j)
                        && self.blocks(j, Some(b)))
                    .then_some((dx, dy, b))
                })
            })
    }

    /// Where a hungry upright shrimp heads for food it would climb to
    /// (see [`World::start_climb`]): beside the face that holds it, its
    /// body's edge against the face, so it takes hold in the face's band.
    /// `None` for food it can reach from the bed, or on a top or under face.
    pub(super) fn climb_spot(&self, k: &Kind, c: &Creature) -> Option<i32> {
        self.food_climb_spot(k, c, c.food?).map(|(x, _)| x)
    }

    fn food_climb_spot(&self, k: &Kind, c: &Creature, i: u32) -> Option<(i32, u8)> {
        let (_, fy) = self.food_centre(i);
        if !k.is_bottom_shrimp || c.turn != 0 || fy >= c.y - extent(k, 0).1 * ONE / 2 - ONE {
            return None;
        }
        let (dx, _, band) = self.food_face(k, c, i).filter(|&(dx, _, _)| dx != 0)?;
        // A film is held where it grows, and loose food by what it lies on.
        let col = to_i64(i as usize % self.width);
        let col = if self.blocks(i as usize, Some(band)) {
            col
        } else {
            col + i64::from(dx)
        };
        Some((centre_of(col) - dx * ONE / 2 - dx * k.w * ONE / 2, band))
    }

    /// The centre of food cell `i`, fixed point.
    fn food_centre(&self, i: u32) -> (i32, i32) {
        let i = i as usize;
        (
            centre_of(to_i64(i % self.width)),
            centre_of(to_i64(i / self.width)),
        )
    }

    /// A graze perch `(tx, ty, device_mid_x)` on the nearest accessible
    /// shrimp-grazeable device (sponge filter, DV4), if `c` is a hungry shrimp
    /// with no closer loose food cell. Returns `None` in O(1) when there is no
    /// grazeable device.
    #[allow(clippy::many_single_char_names)] // fixed-point cell maths
    pub(super) fn sponge_graze_target(
        &self,
        k: &Kind,
        c: &Creature,
        hungry: bool,
    ) -> Option<(i32, i32, i32)> {
        if !k.is_bottom_shrimp || !hungry || c.fear > 0 || !self.has_grazeable_device() {
            return None;
        }
        let (cx, cy) = (i64::from(c.x >> 8), i64::from(c.y >> 8));
        // If loose food is already targeted, only prefer a sponge that is closer.
        let mut best_d2 = SPONGE_GRAZE_SENSE * SPONGE_GRAZE_SENSE;
        if let Some(fi) = c.food {
            let fx = to_i64(fi as usize % self.width);
            let fy = to_i64(fi as usize / self.width);
            let food_d2 = (fx - cx).pow(2) + (fy - cy).pow(2);
            best_d2 = best_d2.min(food_d2);
        }
        let top_limit = i32::try_from(self.surface_row + 2).unwrap_or(i32::MAX) * ONE;
        let band = c.band();
        let mut best: Option<(i64, (i32, i32, i32))> = None;

        for d in self.devices.values() {
            let art = self.devices.kinds().for_device(d);
            let Some((gy0, gy1)) = d.graze_band(art) else {
                continue;
            };
            let (x0, x1) = (d.x, d.x + art.size.0);
            let (y0, y1) = (gy0, gy1 + 1);
            let mid_x = to_i64(usize::midpoint(x0, x1));
            let mid_y = to_i64(usize::midpoint(y0, y1));
            let d2 = (mid_x - cx).pow(2) + (mid_y - cy).pow(2);
            if d2 > best_d2 {
                continue;
            }
            let h = splitmix64(
                self.seed
                    ^ u64::from(c.id.0).wrapping_mul(SPONGE_PERCH_SALT)
                    ^ (u64::from(d.id.0) << 16)
                    ^ (self.tick / SPONGE_PERCH_TICKS),
            );
            let fh = (y1 - y0).max(1);
            let fy_cell = y0 + usize::try_from(h % fh as u64).unwrap_or(0);
            let fy = centre_of(to_i64(fy_cell));
            let low_y = centre_of(to_i64(y1.saturating_sub(2).max(y0)));
            let lx = i32::try_from(x0).unwrap_or(0) * ONE - k.w * ONE / 2;
            let rx = i32::try_from(x1).unwrap_or(0) * ONE + k.w * ONE / 2;
            let sy = i32::try_from(y0).unwrap_or(0) * ONE - k.h * ONE / 2;
            let slx = centre_of(to_i64((x0 + 2).min(x1.saturating_sub(1))));
            let srx = centre_of(to_i64(x1.saturating_sub(3).max(x0)));
            let near_left = c.x < centre_of(mid_x);
            let prefer_shoulder = (h >> 12).is_multiple_of(4);
            let candidates = match (near_left, prefer_shoulder) {
                (true, false) => [(lx, fy), (lx, low_y), (slx, sy), (rx, fy), (srx, sy)],
                (true, true) => [(slx, sy), (lx, fy), (lx, low_y), (srx, sy), (rx, fy)],
                (false, false) => [(rx, fy), (rx, low_y), (srx, sy), (lx, fy), (slx, sy)],
                (false, true) => [(srx, sy), (rx, fy), (rx, low_y), (slx, sy), (lx, fy)],
            };
            let Some((tx, ty)) = candidates
                .into_iter()
                .find(|&(tx, ty)| ty >= top_limit && self.fits(k, 0, tx, ty, band))
            else {
                continue;
            };
            let target = (tx, ty, centre_of(mid_x));
            if best.is_none_or(|(bd, _)| d2 < bd) {
                best = Some((d2, target));
                best_d2 = d2;
            }
        }
        best.map(|(_, t)| t)
    }

    /// Target centre and speed. Zero speed means hovering in place.
    pub(super) fn steering_target(
        &self,
        k: &Kind,
        c: &mut Creature,
        sponge: &mut Option<(i32, i32, i32)>,
        rng: &mut Pcg32,
    ) -> super::breathing::Target {
        self.observe_shelter(k, c);
        self.observe_air(k, c);
        self.observe_home(k, c);
        self.observe_space(k, c);
        self.observe_breeding(k, c);
        let intruder = self.observe_territory(k, c);
        if let Some(target) = super::pursuit::flee_target(k, c) {
            c.needs.interrupt();
            return target.into();
        }
        // A fish committed to cover keeps its spot: it holds there rather
        // than wandering off on arrival. One walking home follows the home
        // column, not a wander target, so it draws none either (which would
        // pick it a band at random, too).
        let holding = matches!(
            c.needs.action,
            super::needs::Action::Cover
                | super::needs::Action::ReturnHome
                | super::needs::Action::Roam
                | super::needs::Action::Court
        );
        if !holding && (c.retarget == 0 || dist(c.tx - c.x, c.ty - c.y) <= REACHED) {
            self.pick_target(k, c, rng);
        } else if c.needs.action != super::needs::Action::ReturnHome {
            // A walk home keeps its patience in the countdown, which only
            // being blocked wears down (see `World::blocked_steering`).
            c.retarget = c.retarget.saturating_sub(1);
            super::needs::tire_roam(k, c);
        }

        if !k.curious
            && let Some((px, py)) = self.creatures.cursor
        {
            let (mut dx, dy) = (c.x - px, c.y - py);
            if dist(dx, dy) < cursor_reach(k) {
                if dx == 0 && (dy == 0 || k.zone == Zone::Bottom) {
                    dx = if c.facing_left { -ONE } else { ONE };
                }
                c.needs.interrupt();
                c.doing.steer = Steer::Cursor;
                return (c.x + dx * 8, c.y + dy * 8, k.top).into();
            }
        }

        // A due breath goes up at once, or, for a species with the Air
        // need, once it is overdue enough that nothing else outweighs it.
        // Until then surfacing is a choice among its needs.
        if k.breathes_air
            && let Some(target) = self.air_target(
                k,
                c,
                intruder.is_some() && c.pursuit == 0,
                self.must_surface(k, c),
            )
        {
            if c.needs.action == super::needs::Action::Patrol {
                c.needs.interrupt();
            }
            return target;
        }
        // A sponge perch is a place to graze. A species with needs weighs it
        // as a Forage target below; any other goes straight to it.
        let graze = sponge.map(|(gx, gy, _)| {
            let speed = if dist(gx - c.x, gy - c.y) > i64::from(6 * ONE) {
                k.top
            } else {
                k.cruise
            };
            (gx, gy, speed)
        });
        if k.needs.is_none()
            && let Some(target) = graze
        {
            return target.into();
        }
        // The foot of a climb is the route to the food above it. Scoring
        // it as Forage also lets a shrimp give up a blocked approach.
        let food = graze.or_else(|| {
            c.food.map(|i| match self.climb_spot(k, c) {
                Some(x) => (x, c.y, k.top),
                None => self.food_steering_target(k, c, i),
            })
        });
        if k.needs.is_some() {
            if let Some(target) =
                self.need_target(k, c, (food, graze.is_some()), sponge, intruder, rng)
            {
                return target;
            }
        } else {
            // A chase (a betta driving off a rival) comes before the cursor.
            if let Some(target) = food {
                c.doing.steer = Steer::Other;
                return target.into();
            }
            if let Some(target) = self.chase_target(k, c) {
                c.doing.steer = Steer::Chase;
                return target.into();
            }
        }
        if k.curious
            && let Some(target) = self.curious_cursor_target(k, c)
        {
            return target.into();
        }
        if k.needs.is_none() && k.schooling {
            if c.stray > 0 {
                c.stray -= 1;
            } else if let Some(target) = self.school_target(k, c) {
                return target.into();
            }
        }
        self.wander_target(k, c).into()
    }

    /// Target for a species with needs: what its decision (see
    /// [`World::choose_need_action`]) says to do, or `None` to wander. A
    /// sponge perch competes as a Forage target like any food; when another
    /// need wins, `sponge` is cleared so the caller moves and faces as for
    /// any other target.
    fn need_target(
        &self,
        k: &Kind,
        c: &mut Creature,
        (food, grazing): (Option<(i32, i32, i32)>, bool),
        sponge: &mut Option<(i32, i32, i32)>,
        intruder: Option<super::pursuit::Intruder>,
        rng: &mut Pcg32,
    ) -> Option<super::breathing::Target> {
        let weights = k.needs?;
        let chase = if food.is_some() || (weights.territory > 0 && self.driving_intruder(k, c)) {
            None
        } else {
            self.chase_target(k, c)
        };
        let chasing = chase.is_some();
        let food = food.or(chase);
        // Only a decision, or keeping up with mates, needs the company: a
        // shoaler busy with something else skips the scan of its mates.
        let shoal = (k.shoaling && weights.social > 0 && c.needs.wants_company(food.is_some()))
            .then(|| self.shoal_company(k, c));
        let action = self.choose_need_action(k, c, food, shoal.as_ref(), intruder, rng);
        let straying = c.stray > 0;
        c.stray = c.stray.saturating_sub(1);
        if action != super::needs::Action::Forage {
            // Not grazing: the caller walks and faces as for any target.
            *sponge = None;
        }
        if action == super::needs::Action::Surface {
            return self.gap_target(k, c);
        }
        let motion = match action {
            super::needs::Action::Forage => {
                if c.food.is_none() && !grazing {
                    self.steer_to_quarry_band(k, c);
                }
                if chasing {
                    c.doing.steer = Steer::Chase;
                }
                food
            }
            super::needs::Action::School if !straying => match shoal {
                Some(shoal) => shoal.approach.map(|(_, x, y)| {
                    let (x, y) = self.clamp_to_swim_zone(k, c, x, y);
                    (x, y, k.cruise)
                }),
                None => self.school_target(k, c),
            },
            super::needs::Action::Cover => Some(self.cover_target(k, c)),
            super::needs::Action::ReturnHome => super::needs::home_target(k, c),
            // A roam keeps a curious fish's interest in the cursor, like a
            // rival-free patrol, but is not given up for it.
            // A claim holder keeps to its claim as on a patrol.
            super::needs::Action::Roam => self
                .curious_cursor_target(k, c)
                .filter(|_| k.curious)
                .map(|target| self.cursor_within_claim(k, c, target))
                .or_else(|| Some(self.wander_target(k, c))),
            super::needs::Action::Court => Some(self.court_target(k, c)),
            super::needs::Action::Patrol => {
                if let Some(target) = self.chase_target(k, c) {
                    self.steer_to_quarry_band(k, c);
                    c.doing.steer = Steer::Chase;
                    Some(target)
                } else if k.curious
                    && let Some((x, y, speed)) = self.curious_cursor_target(k, c)
                {
                    // A rival-free patrol keeps a curious fish's interest in
                    // the cursor, though it does not follow it out of the claim.
                    Some(self.cursor_within_claim(k, c, (x, y, speed)))
                } else {
                    Some(self.patrol_target(k, c))
                }
            }
            _ => None,
        };
        motion.map(Into::into)
    }

    /// Use the usual wander target, keeping the aim inside the radius of
    /// the claim when a draw in its bounding rectangle lands outside it.
    fn patrol_target(&self, k: &Kind, c: &mut Creature) -> (i32, i32, i32) {
        (c.tx, c.ty) = self.within_claim(k, c, c.tx, c.ty);
        self.wander_target(k, c)
    }

    /// The cursor target `(x, y, speed)` kept inside the radius of `c`'s
    /// claim. A fish outside its claim doesn't hover where it is: it swims
    /// back to the nearest point inside, at cruise.
    fn cursor_within_claim(
        &self,
        k: &Kind,
        c: &Creature,
        (x, y, speed): (i32, i32, i32),
    ) -> (i32, i32, i32) {
        let (cx, cy) = self.within_claim(k, c, x, y);
        (cx, cy, if (cx, cy) == (x, y) { speed } else { k.cruise })
    }

    /// The point nearest `(x, y)` inside the radius of `c`'s claim, or
    /// `(x, y)` itself when it is inside already or there is no claim.
    pub(super) fn within_claim(&self, k: &Kind, c: &Creature, x: i32, y: i32) -> (i32, i32) {
        // A home owner without a territory (a crab) has no claim to keep to.
        let Some((hx, hy)) = c.home.filter(|_| k.territory > 0) else {
            return (x, y);
        };
        let (hx, hy) = (centre_of(i64::from(hx)), centre_of(i64::from(hy)));
        let (dx, dy) = (i64::from(x - hx), i64::from(y - hy));
        let distance = dist(x - hx, y - hy);
        let radius = i64::from(k.territory * ONE);
        if distance <= radius {
            return (x, y);
        }
        let x = hx + i32::try_from(dx * radius / distance).unwrap_or_default();
        let y = hy + i32::try_from(dy * radius / distance).unwrap_or_default();
        let (x, y) = self.clamp_to_swim_zone(k, c, x, y);
        if dist(x - hx, y - hy) > radius {
            self.clamp_to_swim_zone(k, c, hx, hy)
        } else {
            (x, y)
        }
    }

    /// Heading for the wander target: a live-food swimmer at its own pace,
    /// a bottom walker staying on its row.
    fn wander_target(&self, k: &Kind, c: &Creature) -> (i32, i32, i32) {
        let speed = if k.live && k.zone == Zone::Mid {
            super::live::swim_pace(k, c.id, self.tick)
        } else {
            k.cruise
        };
        (c.tx, if k.zone == Zone::Bottom { c.y } else { c.ty }, speed)
    }

    pub(super) fn food_steering_target(
        &self,
        k: &Kind,
        c: &Creature,
        index: u32,
    ) -> (i32, i32, i32) {
        let (x, mut y) = self.food_centre(index);
        if k.zone != Zone::Bottom && self.is_floating_leaf(index) {
            // Bite from below, where a body can reach a surface leaf.
            let reach = i32::try_from(k.reach).unwrap_or(0);
            y += extent(k, c.turn).1 * ONE / 2 + reach * ONE;
        }
        (x, y, k.top)
    }

    /// Aim along the line from the cursor to the fish, one and a half
    /// grown body lengths away from the cursor.
    fn curious_cursor_target(&self, k: &Kind, c: &mut Creature) -> Option<(i32, i32, i32)> {
        let (px, py) = self.creatures.cursor?;
        let (dx, dy) = (c.x - px, c.y - py);
        let distance = dist(dx, dy);
        let length = i64::from(k.w * ONE);
        if distance > CURSOR_SENSE_LENGTHS * length || !interested(self.seed, c.id, self.tick) {
            return None;
        }
        let stop = 3 * length / 2;
        if distance > stop {
            let offset = |axis| i32::try_from(i64::from(axis) * stop / distance).unwrap_or(0);
            let (tx, ty) = self.clamp_to_swim_zone(k, c, px + offset(dx), py + offset(dy));
            if dist(tx - c.x, ty - c.y) > CURSOR_ARRIVAL {
                return Some((tx, ty, k.cruise));
            }
        }
        c.face_along(-dx, -dy);
        Some((c.x, c.y, 0))
    }

    /// Body centres inside the depth zone and glass, using the wander bounds.
    pub(super) fn clamp_to_swim_zone(&self, k: &Kind, c: &Creature, x: i32, y: i32) -> (i32, i32) {
        let (top, bottom) = zone(k, self.surface_row, self.height);
        let (hw, hh) = (i64::from(k.w / 2 + 1), i64::from(k.h / 2));
        let x = clamp_target(x, hw, to_i64(self.width) - hw);
        let y = if k.zone == Zone::Bottom {
            c.y
        } else {
            clamp_target(y, to_i64(top) + hh, to_i64(bottom) - hh)
        };
        (x, y)
    }

    /// The school's heads wander (its lead, and a sub-lead while it is
    /// split); the others swim loosely around their head (see
    /// [`school`](super::school) for why the school stays irregular and out
    /// of step, and how it splits and rejoins). All sample the same tick
    /// snapshot.
    fn school_target(&self, k: &Kind, c: &Creature) -> Option<(i32, i32, i32)> {
        let all = &self.creatures.school[usize::from(c.species.0)];
        let lead = all.first()?;
        let find = |id| {
            all.binary_search_by_key(&id, |m| m.id)
                .ok()
                .map(|i| &all[i])
        };
        let head = find(c.id).and_then(|m| find(m.head)).unwrap_or(lead);
        let quirks = Quirks::of(self.seed, c.id, self.tick);
        if c.id == head.id {
            let ty = if k.zone == Zone::Bottom { c.y } else { c.ty };
            return Some((c.tx, ty, school::lead_pace(quirks, k)));
        }
        // Places are laid out in the full-grown length, so young fish
        // spread through the school too; personal space is their own.
        let grown = self.kind(c.species).map_or(k.w, |g| g.size_of(c.female).0) * ONE;
        let shape = school::shape(Quirks::of(self.seed, head.id, self.tick));
        let (along, across) = school::slot(quirks, grown, shape);
        let (hx, hy) = school::axis(k, head);
        let mut tx = head.x + 8 * head.vx + (along * hx - across * hy) / ONE;
        let mut ty = head.y + 8 * head.vy + (along * hy + across * hx) / ONE;
        let len = k.w * ONE;
        let spacing = school::spacing(quirks, len);
        let (mut px, mut py) = (0, 0);
        // The mean heading of the group's mates close by.
        let (mut ax, mut ay, mut near) = (0, 0, 0);
        let reach = school::align_reach(grown);
        for m in all.iter().filter(|m| m.id != c.id) {
            if m.head == head.id && dist(c.x - m.x, c.y - m.y) <= reach {
                (ax, ay, near) = (ax + m.vx, ay + m.vy, near + 1);
            }
            // Personal space is a body long and half as tall, like the
            // fish, so close neighbours stack loosely rather than in a disc.
            let (mut dx, dy) = (c.x - m.x, 2 * (c.y - m.y));
            if dx.abs() >= spacing || dy.abs() >= spacing {
                continue;
            }
            if (dx, dy) == (0, 0) {
                dx = if c.id > m.id { ONE } else { -ONE };
            }
            let d = i32::try_from(dist(dx, dy)).unwrap_or(spacing).max(1);
            let push = (spacing - d).max(0) * 3;
            px += dx * push / d;
            py += dy * push / d;
        }
        // However crowded it is, the push is at most its personal space:
        // summed over a packed clump it used to shove every fish round it
        // out to one radius, a ring.
        let p = dist(px, py);
        if p > i64::from(spacing) {
            // In i64: a big body in a packed clump can push past i32 here.
            let scale =
                |v: i32| i32::try_from(i64::from(v) * i64::from(spacing) / p).unwrap_or(spacing);
            (px, py) = (scale(px), scale(py));
        }
        tx += px;
        ty += py;
        if near > 0 {
            tx += ax / near * school::ALIGN_TICKS;
            ty += ay / near * school::ALIGN_TICKS;
        }
        // A slot reaches 3.5 lengths from its head: keep it to the rows
        // that hold the whole body in the species' zone and the columns
        // that hold it inside the side walls, as a wander target is, so a
        // follower near an edge isn't led out of its band or the tank. A
        // place beyond a side wall folds back off it (see
        // `school::fold_to_walls`) rather than pinning there.
        tx = school::fold_to_walls(tx, k.w, self.width);
        let (top, bottom) = zone(k, self.surface_row, self.height);
        let hh = i64::from(k.h / 2);
        let (y0, y1) = (to_i64(top) + hh, to_i64(bottom) - hh - 1);
        if y0 <= y1 {
            ty = ty.clamp(centre_of(y0), centre_of(y1));
        }
        let far = dist(tx - c.x, ty - c.y) > i64::from(school::CATCH_UP * grown);
        Some((tx, ty, school::pace(quirks, k, far)))
    }
}

/// Distance at which an avoided cursor disturbs a creature, in fixed point.
pub(super) fn cursor_reach(k: &Kind) -> i64 {
    let lengths = if k.shy { 5 } else { 3 };
    i64::from(lengths * k.w * ONE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Brush, MaterialTable, Rect, WorldConfig};

    #[test]
    fn browsing_shrimp_skips_high_film_on_a_floating_ledge() {
        let mut w = World::new(
            WorldConfig {
                width: 96,
                height: 160,
                ..WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let rock = w.materials().id("rock").unwrap();
        let sand = w.materials().id("sand").unwrap();
        let detritus = w.materials().id("detritus").unwrap();
        w.fill_rect(
            Rect {
                x0: 0,
                y0: 154,
                x1: 96,
                y1: 160,
            },
            sand,
            Brush::Replace,
        )
        .unwrap();
        w.fill_rect(
            Rect {
                x0: 49,
                y0: 50,
                x1: 75,
                y1: 55,
            },
            rock,
            Brush::Replace,
        )
        .unwrap();
        w.set_anchored(w.body_at(60, 52).unwrap(), true);
        assert!(w.set_algae_coat(49, 52, 4));
        let species = w.species().id("cherry_shrimp").unwrap();
        let id = w.add_creature(species, 39, 152).unwrap();
        let mut shrimp = w.creature(id).unwrap().clone();
        let k = w.grown_kind(&shrimp).unwrap();
        w.tick = SEARCH_EVERY - u64::from(id.0);

        let film = 52 * 96 + 49;
        assert_eq!(w.nearest_food(&k, &shrimp), Some(film));
        assert!(!w.choose_surface_film(&k, &mut shrimp, true));
        assert_eq!(shrimp.food, None);
        assert_eq!(shrimp.ignore, None);

        // A miss still picks ordinary food for a hungry browser in that tick.
        w.set_cell(57, 153, detritus).unwrap();
        w.tick(); // Register the food cell.
        w.tick = SEARCH_EVERY - u64::from(id.0);
        assert!(!w.choose_surface_film(&k, &mut shrimp, true));
        assert_eq!(shrimp.food, Some(153 * 96 + 57));
    }

    #[test]
    fn curious_interest_lasts_twenty_seconds_in_every_fifty_at_each_fishs_own_phase() {
        let period = CURSOR_INTEREST_TICKS + CURSOR_COOLDOWN_TICKS;
        let mut starts = std::collections::BTreeSet::new();
        for id in 1..20 {
            let id = crate::world::creatures::CreatureId(id);
            let on = (0..period).filter(|&t| interested(7, id, t)).count();
            assert_eq!(on as u64, CURSOR_INTEREST_TICKS);
            let start =
                (0..period).find(|&t| interested(7, id, t) && !interested(7, id, t + period - 1));
            starts.insert(start);
        }
        // The fish don't all lose interest at once.
        assert!(starts.len() > 10, "{starts:?}");
    }
}
