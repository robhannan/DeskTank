//! Renderer-only glimmer on a fish's painted highlights. One pose and
//! optional flash per reflective creature, advanced only when sprites draw.

use std::collections::BTreeMap;

use desktank_sim::species::Sheen;
use desktank_sim::{Creature, CreatureId, TICKS_PER_SECOND, World};

use crate::lighting::{Lightmap, Sun};

/// Four tenths of a world second, including one tick of attack.
const FLASH_TICKS: u64 = TICKS_PER_SECOND as u64 * 2 / 5;
/// Keep reversals in a school from producing overlapping flashes.
const TANK_COOLDOWN_TICKS: u64 = TICKS_PER_SECOND as u64 * 2;
/// A single restless fish takes longer to recover.
const FISH_COOLDOWN_TICKS: u64 = TICKS_PER_SECOND as u64 * 3;
/// Measure a deliberate tilt from the last facing change or large tilt.
const PITCH_THRESHOLD: u8 = 30;
/// Below this direct-light visibility the fish is in shadow.
const SHADOW: f32 = 0.35;
/// The closest a bright texel gets to the sheen tint.
const MAX_BLEND: f32 = 0.9;
/// The integer part of the instance's fourth component carries the sweep
/// position on this scale; the fractional part carries the tint blend.
const SWEEP_STEPS: f32 = 256.0;

pub(crate) fn sunlight(sun: Option<Sun>, daylight: f32, oled: bool, overlay: bool) -> f32 {
    if oled || overlay {
        0.0
    } else {
        sun.map_or(0.0, |sun| sun.daylight_strength(daylight))
    }
}

#[derive(Debug, Default)]
pub(crate) struct History {
    samples: BTreeMap<CreatureId, Sample>,
    last_flash_tick: Option<u64>,
}

impl History {
    pub(crate) fn clear(&mut self) {
        self.samples.clear();
        self.last_flash_tick = None;
    }

    pub(crate) fn frame<'a>(
        &'a mut self,
        world: &World,
        lightmap: &'a Lightmap,
        direction: [f32; 2],
        sunlight: f32,
    ) -> Option<Frame<'a>> {
        if sunlight <= 0.0 {
            self.clear();
            return None;
        }
        let tick = world.tick_count();
        if self.last_flash_tick.is_some_and(|last| tick < last) {
            self.clear();
        }
        self.samples.retain(|id, _| world.creature(*id).is_some());
        Some(Frame {
            history: self,
            lightmap,
            direction,
            sunlight,
            tick,
        })
    }
}

pub(crate) struct Frame<'a> {
    history: &'a mut History,
    lightmap: &'a Lightmap,
    direction: [f32; 2],
    sunlight: f32,
    tick: u64,
}

impl Frame<'_> {
    pub(crate) fn instance(
        &mut self,
        fish: &Creature,
        centre: (f32, f32),
        pitch: i8,
        sheen: Sheen,
    ) -> [f32; 4] {
        let pose = Pose {
            left: fish.facing_left(),
            turn: fish.turn(),
            pitch,
        };
        let tank_ready = self
            .history
            .last_flash_tick
            .is_none_or(|last| self.tick - last >= TANK_COOLDOWN_TICKS);
        let mut visibility = None;
        let direct_light = || self.lightmap.visibility_at(centre);
        let sample = self
            .history
            .samples
            .entry(fish.id())
            .or_insert_with(|| Sample::new(pose, self.tick));
        sample.observe(pose, self.tick, self.direction, || {
            tank_ready && sheen.strength > 0.0 && *visibility.insert(direct_light()) > SHADOW
        });
        let Some(flash) = sample.flash else {
            return [0.0; 4];
        };
        let Some((glint, phase)) = flash.at(self.tick) else {
            return [0.0; 4];
        };
        let visibility = visibility.unwrap_or_else(direct_light);
        let blend = blend(glint, self.sunlight, visibility, sheen.strength);
        if blend <= 0.0 {
            return [0.0; 4];
        }
        if flash.tick == self.tick {
            self.history.last_flash_tick = Some(self.tick);
        }
        let [r, g, b] = sheen
            .tint
            .map(|channel| f32::from(channel) * (blend / 255.0));
        [r, g, b, (phase * SWEEP_STEPS).round() + blend]
    }
}

#[derive(Clone, Copy, Debug)]
struct Pose {
    left: bool,
    turn: u8,
    pitch: i8,
}

impl Pose {
    /// Project the flank across the incoming light using the normal to the
    /// painted body's long axis. Mirroring reverses the pitch on screen.
    fn alignment(self, [x, y]: [f32; 2]) -> f32 {
        let pitch = f32::from(self.pitch) * if self.left { -1.0 } else { 1.0 };
        let angle = (f32::from(self.turn) * 90.0 + pitch).to_radians();
        let (sin, cos) = angle.sin_cos();
        (y * cos - x * sin).abs()
    }
}

#[derive(Debug)]
struct Sample {
    /// Facing and the pitch from which we measure the next distinct tilt.
    anchor: Pose,
    last_tick: u64,
    flash: Option<Flash>,
    next_flash_tick: u64,
}

impl Sample {
    fn new(anchor: Pose, last_tick: u64) -> Self {
        Self {
            anchor,
            last_tick,
            flash: None,
            next_flash_tick: last_tick,
        }
    }

    fn observe(
        &mut self,
        pose: Pose,
        tick: u64,
        direction: [f32; 2],
        can_flash: impl FnOnce() -> bool,
    ) {
        let Some(gap) = tick.checked_sub(self.last_tick) else {
            *self = Self::new(pose, tick);
            return;
        };
        self.last_tick = tick;
        if gap >= FLASH_TICKS {
            // First visible pose after a skipped stretch is a fresh baseline.
            self.anchor = pose;
            self.flash = None;
            return;
        }
        if self
            .flash
            .is_some_and(|flash| tick - flash.tick >= FLASH_TICKS)
        {
            self.flash = None;
        }
        let reversal = self.anchor.left != pose.left || self.anchor.turn != pose.turn;
        let tilt = self.anchor.pitch.abs_diff(pose.pitch) >= PITCH_THRESHOLD;
        if !reversal && !tilt {
            return;
        }
        let previous = std::mem::replace(&mut self.anchor, pose);
        if tick < self.next_flash_tick || !can_flash() {
            return;
        }

        let before = previous.alignment(direction);
        let after = pose.alignment(direction);
        let strength = if reversal {
            // A reversal briefly exposes a reflective flank even when its
            // starting and ending silhouettes are both level.
            0.55 + 0.45 * before.max(after)
        } else {
            0.65 + 0.35 * (after - before).abs()
        };
        self.flash = Some(Flash { tick, strength });
        self.next_flash_tick = tick.saturating_add(FISH_COOLDOWN_TICKS);
    }
}

#[derive(Clone, Copy, Debug)]
struct Flash {
    tick: u64,
    strength: f32,
}

impl Flash {
    /// A one-tick attack followed by a soft falloff, sweeping from nose to
    /// tail. Repeated draws at the same world tick give the same values.
    #[allow(clippy::cast_precision_loss)] // bounded by FLASH_TICKS
    fn at(self, tick: u64) -> Option<(f32, f32)> {
        let age = tick.checked_sub(self.tick)?;
        if age >= FLASH_TICKS {
            return None;
        }
        let envelope = if age == 0 {
            0.65
        } else {
            1.0 - ((age - 1) as f32 / (FLASH_TICKS - 1) as f32).powi(2)
        };
        let phase = 1.0 - (age + 1) as f32 / (FLASH_TICKS + 1) as f32;
        Some((self.strength * envelope, phase))
    }
}

fn blend(glint: f32, sunlight: f32, visibility: f32, strength: f32) -> f32 {
    let direct = ((visibility - SHADOW) / (1.0 - SHADOW)).clamp(0.0, 1.0);
    glint * sunlight * direct * strength * MAX_BLEND
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::Lighting;
    use desktank_sim::daylight::DaylightSchedule;

    const LEVEL: Pose = Pose {
        left: false,
        turn: 0,
        pitch: 0,
    };
    const OVERHEAD: [f32; 2] = [0.0, 1.0];

    #[test]
    fn a_facing_flip_attacks_then_decays_and_sweeps() {
        let mut sample = Sample::new(LEVEL, 20);
        sample.observe(LEVEL, 21, OVERHEAD, || true);
        assert!(sample.flash.is_none());
        let left = Pose {
            left: true,
            ..LEVEL
        };
        sample.observe(left, 22, OVERHEAD, || true);
        let flash = sample.flash.unwrap();
        let start = flash.at(22).unwrap();
        let peak = flash.at(23).unwrap();
        assert!(peak.0 > start.0);
        assert!(peak.1 < start.1);
        assert_eq!(peak.0.to_bits(), 1.0_f32.to_bits());
        let mut previous = peak;
        for tick in 24..22 + FLASH_TICKS {
            sample.observe(left, tick, OVERHEAD, || true);
            let next = sample.flash.unwrap().at(tick).unwrap();
            assert!(next.0 < previous.0 && next.1 < previous.1);
            previous = next;
        }
        sample.observe(left, 22 + FLASH_TICKS, OVERHEAD, || true);
        assert!(sample.flash.is_none());
    }

    #[test]
    fn small_pitch_changes_hold_and_a_large_tilt_flashes_with_the_light_angle() {
        let replay = |direction| {
            let mut sample = Sample::new(LEVEL, 0);
            for step in 1..=6 {
                let pose = Pose {
                    pitch: 5 * step,
                    ..LEVEL
                };
                let tick = u64::try_from(step).unwrap();
                sample.observe(pose, tick, direction, || true);
                if step < 6 {
                    assert!(sample.flash.is_none());
                }
            }
            let flash = sample.flash.unwrap();
            assert_eq!(flash.tick, 6);
            let once = flash.at(6).unwrap();
            sample.observe(Pose { pitch: 30, ..LEVEL }, 6, direction, || true);
            assert_eq!(
                (once.0.to_bits(), once.1.to_bits()),
                sample
                    .flash
                    .unwrap()
                    .at(6)
                    .map(|(a, p)| (a.to_bits(), p.to_bits()))
                    .unwrap()
            );
            flash.strength
        };
        let side = replay([0.6, 0.8]);
        let top = replay(OVERHEAD);
        assert!(side > top && top > 0.65 && side < 1.0);
    }

    #[test]
    fn a_quarter_turn_triggers_and_repeated_reversals_respect_the_cooldown() {
        let mut sample = Sample::new(LEVEL, 0);
        for tick in 1..=FISH_COOLDOWN_TICKS + 1 {
            let pose = Pose {
                turn: u8::from(tick % 2 != 0),
                ..LEVEL
            };
            sample.observe(pose, tick, OVERHEAD, || true);
            let expected_start = match tick {
                1..=FLASH_TICKS => Some(1),
                tick if tick == FISH_COOLDOWN_TICKS + 1 => Some(tick),
                _ => None,
            };
            assert_eq!(sample.flash.map(|flash| flash.tick), expected_start);
        }
    }

    #[test]
    fn a_gap_resets_the_pose_but_preserves_the_cooldown() {
        let mut sample = Sample::new(LEVEL, 0);
        let left = Pose {
            left: true,
            ..LEVEL
        };
        sample.observe(left, 1, OVERHEAD, || true);
        assert!(sample.flash.is_some());
        sample.observe(LEVEL, 1 + FLASH_TICKS, OVERHEAD, || true);
        sample.observe(left, 2 + FLASH_TICKS, OVERHEAD, || true);
        assert!(sample.flash.is_none());
    }

    #[test]
    fn old_poses_do_not_flash_after_a_gap_or_a_clock_reset() {
        let left = Pose {
            left: true,
            ..LEVEL
        };
        let mut sample = Sample::new(LEVEL, 1);
        sample.observe(left, 1 + FLASH_TICKS, OVERHEAD, || true);
        assert!(sample.flash.is_none());
        sample.observe(LEVEL, 0, OVERHEAD, || true);
        assert!(sample.flash.is_none());
    }

    #[test]
    fn a_light_direction_change_does_not_flash_a_held_pose() {
        let mut sample = Sample::new(LEVEL, 0);
        let tilted = Pose { pitch: 12, ..LEVEL };
        sample.observe(tilted, 1, OVERHEAD, || true);
        sample.observe(tilted, 2, [0.6, 0.8], || true);
        assert!(sample.flash.is_none());
    }

    fn two_tetras() -> (World, [CreatureId; 2], Sheen) {
        use desktank_sim::{MaterialTable, WorldConfig};
        let mut world = World::new(
            WorldConfig {
                width: 160,
                height: 90,
                seed: 3,
                water_level: 0.9,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let tetra = world.species().id("neon_tetra").unwrap();
        let ids = [60, 100].map(|x| world.add_creature(tetra, x, 40).unwrap());
        let sheen = world.species().get(tetra).unwrap().sheen.unwrap();
        (world, ids, sheen)
    }

    #[test]
    fn a_school_spaces_out_flashes_from_different_fish() {
        let (mut world, ids, sheen) = two_tetras();
        let lightmap = Lightmap::new((40, 23));
        let mut history = History::default();
        let draw = |history: &mut History, world: &World, pitches: [i8; 2]| {
            let mut frame = history.frame(world, &lightmap, OVERHEAD, 1.0).unwrap();
            std::array::from_fn(|i| {
                let fish = world.creature(ids[i]).unwrap();
                frame.instance(fish, fish.centre(), pitches[i], sheen)[3] > 0.0
            })
        };
        assert_eq!(draw(&mut history, &world, [0, 0]), [false, false]);
        world.tick();
        assert_eq!(draw(&mut history, &world, [30, 30]), [true, false]);
        for _ in 1..TANK_COOLDOWN_TICKS {
            world.tick();
        }
        // Seed a fresh pose for the second fish after the skipped frames.
        assert_eq!(draw(&mut history, &world, [0, 0]), [false, false]);
        world.tick();
        assert_eq!(draw(&mut history, &world, [30, 30]), [false, true]);
    }

    #[test]
    fn a_flash_packs_its_sweep_and_blend_and_a_new_clock_clears_the_tank_wait() {
        let (mut world, [first, _], sheen) = two_tetras();
        let lightmap = Lightmap::new((40, 23));
        let mut history = History::default();
        let fish = |world: &World| world.creature(first).unwrap().clone();
        let draw = |history: &mut History, world: &World, pitch| {
            let fish = fish(world);
            let mut frame = history.frame(world, &lightmap, OVERHEAD, 1.0).unwrap();
            frame.instance(&fish, fish.centre(), pitch, sheen)
        };
        for _ in 0..5 {
            world.tick();
        }
        assert_eq!(draw(&mut history, &world, 0), [0.0; 4]);
        world.tick();
        let [r, g, b, w] = draw(&mut history, &world, 30);
        let blend = w.fract();
        assert!(blend > 0.0 && blend <= MAX_BLEND);
        assert!((0.0..=SWEEP_STEPS).contains(&w.floor()));
        let tint = sheen.tint.map(|c| f32::from(c) * blend / 255.0);
        // The packed fraction loses a few low bits beside the sweep.
        for (got, want) in [r, g, b].into_iter().zip(tint) {
            assert!((got - want).abs() < 1e-4, "{got} vs {want}");
        }
        assert_eq!(history.last_flash_tick, Some(world.tick_count()));
        // A replaced world restarts its clock: the old tank wait must not
        // hold back (or underflow against) the new one.
        let (fresh, _, _) = two_tetras();
        assert!(history.frame(&fresh, &lightmap, OVERHEAD, 1.0).is_some());
        assert_eq!(history.last_flash_tick, None);
    }

    #[test]
    fn history_drops_removed_fish_and_clears_in_the_dark() {
        let (mut world, [kept, gone], sheen) = two_tetras();
        let lightmap = Lightmap::new((40, 23));
        let see = |history: &mut History, world: &World| {
            let mut frame = history.frame(world, &lightmap, OVERHEAD, 1.0).unwrap();
            for id in [kept, gone] {
                if let Some(fish) = world.creature(id) {
                    // A steady fish seen for the first time never glints.
                    assert_eq!(frame.instance(fish, (60.0, 40.0), 0, sheen), [0.0; 4]);
                }
            }
        };
        let mut history = History::default();
        see(&mut history, &world);
        assert_eq!(history.samples.len(), 2);
        assert!(world.remove_creature(gone));
        see(&mut history, &world);
        assert_eq!(history.samples.keys().copied().collect::<Vec<_>>(), [kept]);
        assert!(history.frame(&world, &lightmap, OVERHEAD, 0.0).is_none());
        assert!(history.samples.is_empty());
    }

    #[test]
    fn gated_lighting_and_shadow_produce_no_sheen() {
        let schedule = DaylightSchedule::FIXED;
        let noon = Sun::at(Lighting::Solar, 720, schedule);
        let midnight = Sun::at(Lighting::Solar, 0, schedule);
        let fixed = Sun::at(Lighting::Fixed, 720, schedule);
        assert!(sunlight(noon, 1.0, false, false) > sunlight(fixed, 1.0, false, false));
        for dark in [
            sunlight(None, 1.0, false, false),
            sunlight(midnight, 1.0, false, false),
            sunlight(noon, 0.0, false, false),
            sunlight(noon, 1.0, true, false),
            sunlight(noon, 1.0, false, true),
            blend(1.0, 1.0, SHADOW, 1.0),
            blend(1.0, 1.0, 0.0, 1.0),
        ] {
            assert_eq!(dark.to_bits(), 0);
        }
        assert!(blend(1.0, 1.0, 0.6, 1.0) < blend(1.0, 1.0, 1.0, 1.0));
    }
}
