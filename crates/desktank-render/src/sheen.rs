//! Renderer-only glimmer on a fish's painted highlights. One pose and
//! optional flash per reflective creature, advanced only when sprites draw.

use std::collections::BTreeMap;

use desktank_sim::species::Sheen;
use desktank_sim::{Creature, CreatureId, TICKS_PER_SECOND, World};

use crate::lighting::{Lightmap, Sun};

/// Four tenths of a world second, including one tick of attack.
const FLASH_TICKS: u64 = TICKS_PER_SECOND as u64 * 2 / 5;
/// Ignore small corrections but let several steps of eased pitch add up.
const PITCH_THRESHOLD: u8 = 12;
/// Below this direct-light visibility the fish is in shadow.
const SHADOW: f32 = 0.35;
/// The most channel headroom the shader fills at the peak.
const MAX_BLEND: f32 = 0.46;

pub(crate) fn sunlight(sun: Option<Sun>, daylight: f32, oled: bool, overlay: bool) -> f32 {
    if oled || overlay {
        0.0
    } else {
        sun.map_or(0.0, |sun| sun.daylight_strength(daylight))
    }
}

#[derive(Debug, Default)]
pub(crate) struct History(BTreeMap<CreatureId, Sample>);

impl History {
    pub(crate) fn clear(&mut self) {
        self.0.clear();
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
        self.0.retain(|id, _| world.creature(*id).is_some());
        Some(Frame {
            history: self,
            lightmap,
            direction,
            sunlight,
            tick: world.tick_count(),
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
        let sample = self
            .history
            .0
            .entry(fish.id())
            .or_insert_with(|| Sample::new(pose, self.tick));
        sample.observe(pose, self.tick, self.direction);
        let Some((glint, phase)) = sample.flash.and_then(|flash| flash.at(self.tick)) else {
            return [0.0; 4];
        };
        let visibility = self.lightmap.visibility_at(centre);
        let blend = blend(glint, self.sunlight, visibility, sheen.strength);
        if blend <= 0.0 {
            return [0.0; 4];
        }
        let [r, g, b] = sheen
            .tint
            .map(|channel| f32::from(channel) * (blend / 255.0));
        [r, g, b, phase]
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
    last_pitch: i8,
    last_tick: u64,
    flash: Option<Flash>,
}

impl Sample {
    fn new(anchor: Pose, last_tick: u64) -> Self {
        Self {
            anchor,
            last_pitch: anchor.pitch,
            last_tick,
            flash: None,
        }
    }

    fn observe(&mut self, pose: Pose, tick: u64, direction: [f32; 2]) {
        if tick
            .checked_sub(self.last_tick)
            .is_none_or(|gap| gap >= FLASH_TICKS)
        {
            // First visible pose after a skipped stretch is a fresh baseline.
            *self = Self::new(pose, tick);
            return;
        }
        self.last_tick = tick;
        let pitch_changed = std::mem::replace(&mut self.last_pitch, pose.pitch) != pose.pitch;
        if self.flash.is_some_and(|flash| flash.at(tick).is_none()) {
            self.flash = None;
        }
        if self.anchor.left != pose.left || self.anchor.turn != pose.turn {
            // A reversal briefly exposes a reflective flank even when its
            // starting and ending silhouettes are both level.
            let alignment = pose
                .alignment(direction)
                .max(self.anchor.alignment(direction));
            self.flash = Some(Flash {
                tick,
                strength: 0.55 + 0.45 * alignment,
            });
            self.anchor = pose;
        } else if pitch_changed && self.anchor.pitch.abs_diff(pose.pitch) >= PITCH_THRESHOLD {
            let change = (pose.alignment(direction) - self.anchor.alignment(direction)).abs();
            if change > 0.08 || self.flash.is_some() {
                if self.flash.is_none() {
                    self.flash = Some(Flash {
                        tick,
                        strength: (change * 1.6).min(0.55),
                    });
                }
                self.anchor = pose;
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Flash {
    tick: u64,
    strength: f32,
}

impl Flash {
    /// A one-tick attack followed by a soft falloff, sweeping from tail to
    /// nose. Repeated draws at the same world tick give the same values.
    #[allow(clippy::cast_precision_loss)] // bounded by FLASH_TICKS
    fn at(self, tick: u64) -> Option<(f32, f32)> {
        let age = tick.checked_sub(self.tick)?;
        if age >= FLASH_TICKS {
            return None;
        }
        let envelope = if age == 0 {
            0.55
        } else {
            (1.0 - (age - 1) as f32 / (FLASH_TICKS - 1) as f32).powi(2)
        };
        let phase = -0.1 + 1.2 * (age + 1) as f32 / FLASH_TICKS as f32;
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
        sample.observe(LEVEL, 21, OVERHEAD);
        assert!(sample.flash.is_none());
        let left = Pose {
            left: true,
            ..LEVEL
        };
        sample.observe(left, 22, OVERHEAD);
        let flash = sample.flash.unwrap();
        let start = flash.at(22).unwrap();
        let peak = flash.at(23).unwrap();
        assert!(peak.0 > start.0);
        assert!(peak.1 > start.1);
        assert_eq!(peak.0.to_bits(), 1.0_f32.to_bits());
        let mut previous = peak;
        for tick in 24..22 + FLASH_TICKS {
            sample.observe(left, tick, OVERHEAD);
            let next = sample.flash.unwrap().at(tick).unwrap();
            assert!(next.0 < previous.0 && next.1 > previous.1);
            previous = next;
        }
        sample.observe(left, 22 + FLASH_TICKS, OVERHEAD);
        assert!(sample.flash.is_none());
    }

    #[test]
    fn pitch_steps_accumulate_and_the_light_angle_changes_the_flash() {
        let replay = |direction| {
            let mut sample = Sample::new(LEVEL, 0);
            for step in 1..=6 {
                let pose = Pose {
                    pitch: 4 * step,
                    ..LEVEL
                };
                let tick = u64::try_from(step).unwrap();
                sample.observe(pose, tick, direction);
                if step < 3 {
                    assert!(sample.flash.is_none());
                }
            }
            let flash = sample.flash.unwrap();
            let once = flash.at(6).unwrap();
            sample.observe(Pose { pitch: 24, ..LEVEL }, 6, direction);
            assert_eq!(
                (once.0.to_bits(), once.1.to_bits()),
                sample
                    .flash
                    .unwrap()
                    .at(6)
                    .map(|(a, p)| (a.to_bits(), p.to_bits()))
                    .unwrap()
            );
            (flash.tick, flash.strength)
        };
        let (side_tick, side) = replay([0.6, 0.8]);
        let (top_tick, top) = replay(OVERHEAD);
        assert!(side_tick < top_tick && side > top && top > 0.0 && side < 0.55);
    }

    #[test]
    fn old_poses_do_not_flash_after_a_gap_or_a_clock_reset() {
        let left = Pose {
            left: true,
            ..LEVEL
        };
        let mut sample = Sample::new(LEVEL, 1);
        sample.observe(left, 1 + FLASH_TICKS, OVERHEAD);
        assert!(sample.flash.is_none());
        sample.observe(LEVEL, 0, OVERHEAD);
        assert!(sample.flash.is_none());
    }

    #[test]
    fn a_light_direction_change_does_not_flash_a_held_pose() {
        let mut sample = Sample::new(LEVEL, 0);
        let tilted = Pose { pitch: 12, ..LEVEL };
        sample.observe(tilted, 1, OVERHEAD);
        sample.observe(tilted, 2, [0.6, 0.8]);
        assert!(sample.flash.is_none());
    }

    #[test]
    fn history_drops_removed_fish_and_clears_in_the_dark() {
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
        let kept = world.add_creature(tetra, 60, 40).unwrap();
        let gone = world.add_creature(tetra, 100, 40).unwrap();
        let lightmap = Lightmap::new((40, 23));
        let sheen = world.species().get(tetra).unwrap().sheen.unwrap();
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
        assert_eq!(history.0.len(), 2);
        assert!(world.remove_creature(gone));
        see(&mut history, &world);
        assert_eq!(history.0.keys().copied().collect::<Vec<_>>(), [kept]);
        assert!(history.frame(&world, &lightmap, OVERHEAD, 0.0).is_none());
        assert!(history.0.is_empty());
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
