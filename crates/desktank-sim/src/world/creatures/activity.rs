//! What a creature is doing right now, in plain words (SPEC §2.5: the
//! inspect card's Activity row).
//!
//! [`World::creature_activity`] reads state the update already keeps and a
//! few bounded checks (a body's top row, a binary search, a hash): it
//! scans no grid and no shoal, and never changes the simulation. It looks
//! at the states that outrank a creature's own choice first (held in the
//! net, out of air, buried in the bed, asleep, afraid, on its way to the
//! surface for a breath, in a chase, skimming the surface, at a bite),
//! then at what its needs chose (`needs::Action`), and falls back on how it
//! moves (a swimmer swims, a crawler crawls, one that isn't moving rests)
//! for species without needs and for a creature whose needs chose nothing.
//! The air, chase and skim labels follow the branch of steering that
//! actually set the creature's target this tick, not a guess from the timers
//! (a frog held off the surface by the cursor isn't going up for air).
//!
//! What it can't read it is told: a creature keeps a [`Doing`], the tick of
//! its last bite, whether it is in the bed and which branch of steering set
//! its target, which the update sets and nothing in the simulation reads
//! (it is neither saved, hashed nor compared).

use super::needs::Action;
use super::{Creature, Kind, ONE, TICKS_PER_SECOND, World, Zone};

/// Ticks a bite still shows as eating (or grazing): longer than the
/// inspect card's hold on a change, so a creature that was fed shows it.
const BITE_WINDOW: u64 = 2 * TICKS_PER_SECOND as u64;

/// How a creature took a bite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bite {
    /// Food, a corpse or live food.
    Eat,
    /// Algae or biofilm, off a surface or a sponge.
    Graze,
}

/// The branch of steering that set a creature's target this tick, for the
/// branches that change what it is doing; everything else is `Other`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Steer {
    /// Steering didn't set a target (yet) this tick.
    #[default]
    None,
    /// Steering away from the cursor.
    Cursor,
    /// Swimming to a gap in the surface for a breath.
    Rise,
    /// Skimming the surface for floating food after a breath.
    Skim,
    /// Heading for a quarry (prey or an intruder).
    Chase,
    /// Any other branch.
    Other,
}

/// What a creature last did, only to word its Activity. It is display-only:
/// nothing in the simulation reads it, it is not saved or hashed, and two
/// creatures are equal whatever they were doing.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Doing {
    /// The tick of its last bite, and how it took it.
    pub(super) bite: Option<(u64, Bite)>,
    /// In the bed (see `bottom`), as of its last update; `None` when not
    /// known (new, loaded or carried by the net), when the card works it
    /// out from the creature's place.
    pub(super) buried: Option<bool>,
    /// Which branch of steering set its target this tick.
    pub(super) steer: Steer,
}

impl PartialEq for Doing {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Doing {}

impl Doing {
    /// Notes a bite taken at `tick`.
    pub(super) fn bitten(&mut self, tick: u64, bite: Bite) {
        self.bite = Some((tick, bite));
    }
}

/// What a creature is doing, as the inspect card words it ([`Self::label`]).
/// Ordered by precedence, not by anything a host should rely on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Activity {
    /// Held in the net.
    Held,
    /// Out of air past its grace, and suffocating.
    Suffocating,
    /// Dug into the bed.
    Burrowing,
    /// Asleep for the night.
    Sleeping,
    /// Afraid and running, to cover or away.
    Fleeing,
    /// Chasing prey.
    Hunting,
    /// Chasing an intruder out of its territory.
    ChasingRival,
    /// Skimming the surface just after a breath.
    BreathingAtSurface,
    /// Swimming up for a breath of air.
    GoingUpForAir,
    /// Just bit food.
    Eating,
    /// Heading for food.
    LookingForFood,
    /// Keeping with its school.
    Schooling,
    /// Heading for plant cover, or holding still in it.
    Hiding,
    /// Patrolling its claim.
    Guarding,
    /// Walking back to its home.
    HeadingHome,
    /// On a long trip to somewhere new.
    Exploring,
    /// Swimming to a mate.
    Courting,
    /// Swimming about.
    Swimming,
    /// Walking the bed.
    Walking,
    /// Crawling a face (the glass, a plant, wood).
    Crawling,
    /// Just grazed algae or biofilm.
    Grazing,
    /// Holding still.
    Resting,
}

impl Activity {
    /// A short phrase for the card: `Looking for food`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Held => "Being held",
            Self::Suffocating => "Suffocating",
            Self::Burrowing => "Burrowing",
            Self::Sleeping => "Sleeping",
            Self::Fleeing => "Fleeing",
            Self::Hunting => "Hunting",
            Self::ChasingRival => "Chasing off a rival",
            Self::BreathingAtSurface => "Breathing at the surface",
            Self::GoingUpForAir => "Going up for air",
            Self::Eating => "Eating",
            Self::LookingForFood => "Looking for food",
            Self::Schooling => "Schooling",
            Self::Hiding => "Hiding",
            Self::Guarding => "Guarding its patch",
            Self::HeadingHome => "Heading home",
            Self::Exploring => "Exploring",
            Self::Courting => "Courting",
            Self::Swimming => "Swimming",
            Self::Walking => "Walking",
            Self::Crawling => "Crawling",
            Self::Grazing => "Grazing",
            Self::Resting => "Resting",
        }
    }
}

/// How a creature gets about, for the words of its plain movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gait {
    Swim,
    Walk,
    Crawl,
}

/// Which chase a creature is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chase {
    Prey,
    Rival,
}

/// What [`World::creature_activity`] reads, apart from the rules.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent facts
struct Facts {
    held: bool,
    suffocating: bool,
    burrowed: bool,
    asleep: bool,
    afraid: bool,
    chase: Option<Chase>,
    /// Steering took it to a gap in the surface for a breath.
    rising: bool,
    /// Steering has it skimming the surface, with its body at it.
    skimming: bool,
    /// Its last bite, if lately.
    bite: Option<Bite>,
    /// What its needs chose (always `Idle` for a species without needs; a
    /// trip to the surface with no gap to rise through is a wander).
    action: Action,
    /// It has no needs: its only commitments are food and its school.
    needless: bool,
    heading_for_food: bool,
    schooling: bool,
    swimming_walker: bool,
    gait: Gait,
    moving: bool,
}

/// The activity `facts` add up to, strongest first.
fn resolve(f: Facts) -> Activity {
    if f.held {
        return Activity::Held;
    }
    if f.suffocating {
        return Activity::Suffocating;
    }
    if f.burrowed {
        return Activity::Burrowing;
    }
    if f.asleep {
        return Activity::Sleeping;
    }
    if f.afraid {
        return Activity::Fleeing;
    }
    // Steering takes the way up before a chase, which it leaves running.
    if f.rising {
        return Activity::GoingUpForAir;
    }
    match f.chase {
        Some(Chase::Prey) => return Activity::Hunting,
        Some(Chase::Rival) => return Activity::ChasingRival,
        None => {}
    }
    // A bite outranks the optional skim: a fish that took a flake at the
    // surface is eating, not just breathing.
    match f.bite {
        Some(Bite::Eat) => return Activity::Eating,
        Some(Bite::Graze) => return Activity::Grazing,
        None => {}
    }
    if f.skimming {
        return Activity::BreathingAtSurface;
    }
    match f.action {
        Action::Surface => Activity::GoingUpForAir,
        Action::Forage => Activity::LookingForFood,
        Action::School => Activity::Schooling,
        Action::Cover => Activity::Hiding,
        Action::Patrol => Activity::Guarding,
        Action::ReturnHome => Activity::HeadingHome,
        Action::Roam => Activity::Exploring,
        Action::Court => Activity::Courting,
        // Not decided (or a species with no needs to decide): what it is
        // heading for, then how it moves.
        Action::Idle | Action::Wander => {
            if f.needless && f.heading_for_food {
                Activity::LookingForFood
            } else if f.needless && f.schooling {
                Activity::Schooling
            } else {
                movement(f)
            }
        }
    }
}

/// How it is moving, in a word.
fn movement(f: Facts) -> Activity {
    if f.swimming_walker {
        return Activity::Swimming;
    }
    match f.gait {
        Gait::Swim if f.action == Action::Idle && !f.moving => Activity::Resting,
        Gait::Swim => Activity::Swimming,
        _ if !f.moving => Activity::Resting,
        Gait::Walk => Activity::Walking,
        Gait::Crawl => Activity::Crawling,
    }
}

impl World {
    /// What `c` is doing right now (see [`Activity`]), read from the state
    /// the simulation already keeps: a few bounded checks, no scans. A
    /// creature of an unknown species is resting.
    #[must_use]
    pub fn creature_activity(&self, c: &Creature) -> Activity {
        let Some(k) = self.grown_kind(c) else {
            return Activity::Resting;
        };
        resolve(self.activity_facts(&k, c))
    }

    fn activity_facts(&self, k: &Kind, c: &Creature) -> Facts {
        let gait = match k.zone {
            Zone::Surface | Zone::Mid => Gait::Swim,
            Zone::Bottom => Gait::Walk,
            Zone::Surfaces => Gait::Crawl,
        };
        let heading_for_food = c.food.is_some();
        // A trip to the surface needs a gap to rise through, as steering does.
        let action = match c.needs.action {
            Action::Surface if self.creatures.gaps.is_empty() => Action::Wander,
            action => action,
        };
        // 0 means free (not held up to the first tick).
        let held = c.held_until != 0 && c.held_until >= self.tick;
        let suffocating = self.out_of_air(k, c);
        // Unknown (just loaded, or carried by the net): a burrower is in the
        // bed if substrate covers its body or its body is dug in below the
        // ground beside it.
        let burrowed = k.burrow_every > 0
            && c.doing
                .buried
                .unwrap_or_else(|| self.covered(k, c) == Some(true) || self.sunk_depth(c) >= ONE);
        let (asleep, afraid) = (c.asleep, c.fear > 0);
        // What outranks the rest is settled first: the rest isn't worked out
        // for a creature that one of these decides.
        let overridden = held || suffocating || burrowed || asleep || afraid;
        let steer = c.doing.steer;
        Facts {
            held,
            suffocating,
            burrowed,
            asleep,
            afraid,
            // What steering did this tick: it takes a due breath before a
            // chase, and the cursor before either.
            rising: !overridden && steer == Steer::Rise,
            chase: if overridden || steer != Steer::Chase {
                None
            } else {
                self.chasing_prey(k, c)
                    .map(|prey| if prey { Chase::Prey } else { Chase::Rival })
            },
            skimming: !overridden && steer == Steer::Skim && self.at_air(c),
            bite: c
                .doing
                .bite
                .filter(|&(tick, _)| self.tick.saturating_sub(tick) <= BITE_WINDOW)
                .map(|(_, bite)| bite),
            action,
            needless: k.needs.is_none(),
            heading_for_food,
            schooling: k.schooling && c.stray == 0,
            swimming_walker: !overridden
                && gait != Gait::Swim
                && !heading_for_food
                && self.swim_window(k, c),
            gait,
            moving: (c.vx, c.vy) != (0, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A swimmer with nothing going on.
    const CALM: Facts = Facts {
        held: false,
        suffocating: false,
        burrowed: false,
        asleep: false,
        afraid: false,
        chase: None,
        rising: false,
        skimming: false,
        bite: None,
        action: Action::Idle,
        needless: false,
        heading_for_food: false,
        schooling: false,
        swimming_walker: false,
        gait: Gait::Swim,
        moving: true,
    };

    /// A change to the facts, and what the creature is then doing.
    type Step = (fn(&mut Facts), Activity);

    fn with(f: impl FnOnce(&mut Facts)) -> Activity {
        let mut facts = CALM;
        f(&mut facts);
        resolve(facts)
    }

    #[test]
    fn each_needs_action_has_its_words() {
        for (action, want) in [
            (Action::Forage, "Looking for food"),
            (Action::School, "Schooling"),
            (Action::Wander, "Swimming"),
            (Action::Cover, "Hiding"),
            (Action::Patrol, "Guarding its patch"),
            (Action::Surface, "Going up for air"),
            (Action::ReturnHome, "Heading home"),
            (Action::Roam, "Exploring"),
            (Action::Court, "Courting"),
        ] {
            assert_eq!(with(|f| f.action = action).label(), want, "{action:?}");
        }
    }

    #[test]
    fn a_choice_less_swimmer_rests_when_still_and_swims_when_not() {
        assert_eq!(with(|f| f.moving = false), Activity::Resting);
        assert_eq!(with(|_| {}), Activity::Swimming);
        // A wander that has stopped on its target is still a swim.
        assert_eq!(
            with(|f| {
                f.action = Action::Wander;
                f.moving = false;
            }),
            Activity::Swimming
        );
    }

    #[test]
    fn walkers_and_crawlers_are_named_by_how_they_move() {
        for (gait, moving, want) in [
            (Gait::Walk, true, Activity::Walking),
            (Gait::Crawl, true, Activity::Crawling),
            (Gait::Walk, false, Activity::Resting),
            (Gait::Crawl, false, Activity::Resting),
        ] {
            let got = with(|f| {
                f.needless = true;
                f.gait = gait;
                f.moving = moving;
            });
            assert_eq!(got, want, "{gait:?} moving {moving}");
        }
        // Just bitten algae: grazing, still or not.
        for moving in [true, false] {
            let got = with(|f| {
                f.needless = true;
                f.gait = Gait::Crawl;
                f.bite = Some(Bite::Graze);
                f.moving = moving;
            });
            assert_eq!(got, Activity::Grazing);
        }
        // A walker in its swim window swims.
        let got = with(|f| {
            f.gait = Gait::Walk;
            f.swimming_walker = true;
        });
        assert_eq!(got, Activity::Swimming);
    }

    #[test]
    fn a_species_without_needs_looks_for_food_and_schools_by_its_commitments() {
        assert_eq!(
            with(|f| {
                f.needless = true;
                f.heading_for_food = true;
                f.schooling = true;
            }),
            Activity::LookingForFood
        );
        assert_eq!(
            with(|f| {
                f.needless = true;
                f.schooling = true;
            }),
            Activity::Schooling
        );
        // With needs, only its chosen action says so.
        assert_eq!(
            with(|f| {
                f.heading_for_food = true;
                f.schooling = true;
            }),
            Activity::Swimming
        );
    }

    #[test]
    fn states_that_outrank_a_choice_win_in_order() {
        let busy = |f: &mut Facts| {
            f.action = Action::Forage;
            f.bite = Some(Bite::Eat);
            f.rising = true;
            f.skimming = true;
            f.chase = Some(Chase::Prey);
            f.afraid = true;
            f.asleep = true;
            f.burrowed = true;
            f.suffocating = true;
            f.held = true;
        };
        let order: [Step; 10] = [
            (|f| f.held = false, Activity::Suffocating),
            (|f| f.suffocating = false, Activity::Burrowing),
            (|f| f.burrowed = false, Activity::Sleeping),
            (|f| f.asleep = false, Activity::Fleeing),
            // An urgent rise for air overrides a chase (steering leaves its
            // quarry set), which outranks a bite, which outranks the
            // optional skim.
            (|f| f.afraid = false, Activity::GoingUpForAir),
            (|f| f.rising = false, Activity::Hunting),
            (|f| f.chase = Some(Chase::Rival), Activity::ChasingRival),
            (|f| f.chase = None, Activity::Eating),
            (|f| f.bite = None, Activity::BreathingAtSurface),
            (|f| f.skimming = false, Activity::LookingForFood),
        ];
        let mut facts = CALM;
        busy(&mut facts);
        assert_eq!(resolve(facts), Activity::Held);
        // Each step clears the one that was winning, so the next shows.
        for (clear, want) in order {
            clear(&mut facts);
            assert_eq!(resolve(facts), want);
        }
    }

    #[test]
    fn every_activity_has_a_distinct_nonempty_label() {
        let all = [
            Activity::Held,
            Activity::Suffocating,
            Activity::Burrowing,
            Activity::Sleeping,
            Activity::Fleeing,
            Activity::Hunting,
            Activity::ChasingRival,
            Activity::BreathingAtSurface,
            Activity::GoingUpForAir,
            Activity::Eating,
            Activity::LookingForFood,
            Activity::Schooling,
            Activity::Hiding,
            Activity::Guarding,
            Activity::HeadingHome,
            Activity::Exploring,
            Activity::Courting,
            Activity::Swimming,
            Activity::Walking,
            Activity::Crawling,
            Activity::Grazing,
            Activity::Resting,
        ];
        let mut labels: Vec<_> = all.iter().map(|a| a.label()).collect();
        assert!(labels.iter().all(|l| !l.is_empty()));
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), all.len());
    }

    mod in_a_world {
        use super::super::super::breathing::URGENT;
        use super::super::super::{CreatureId, Creatures, FULL};
        use super::*;
        use crate::grid::Rect;
        use crate::{MaterialTable, SpeciesTable, WorldConfig};

        fn tank(sources: &[&str]) -> World {
            let mut world = World::new(
                WorldConfig {
                    width: 200,
                    height: 100,
                    seed: 11,
                    water_level: 0.95,
                },
                MaterialTable::builtin().unwrap(),
            )
            .unwrap();
            if !sources.is_empty() {
                let species = SpeciesTable::from_toml_sources(sources, &world.materials).unwrap();
                world.creatures = Creatures::new(
                    species,
                    &world.materials,
                    world.life.eco.algae.as_deref(),
                    world.creatures.water,
                    world.creatures.air,
                );
            }
            world
        }

        fn add(world: &mut World, name: &str, x: i64, y: i64) -> CreatureId {
            let species = world.species().id(name).unwrap();
            world.add_creature(species, x, y).unwrap()
        }

        fn activity(world: &World, id: CreatureId) -> Activity {
            world.creature_activity(world.creature(id).unwrap())
        }

        fn edit(world: &mut World, id: CreatureId, f: impl FnOnce(&mut Creature)) {
            f(world.creature_mut(id).unwrap());
        }

        #[test]
        fn what_its_needs_chose_is_what_it_is_doing() {
            let mut world = tank(&[]);
            let id = add(&mut world, "neon_tetra", 100, 40);
            // The water has a gap at the top, for a trip to the surface.
            let mut gaps = Vec::new();
            world.surface_gaps(&mut gaps);
            assert_ne!(gaps.len(), 0, "the water has a gap at the top");
            world.creatures.gaps = gaps;
            for (action, want) in [
                (Action::Forage, Activity::LookingForFood),
                (Action::School, Activity::Schooling),
                (Action::Cover, Activity::Hiding),
                (Action::Patrol, Activity::Guarding),
                (Action::Surface, Activity::GoingUpForAir),
                (Action::ReturnHome, Activity::HeadingHome),
                (Action::Roam, Activity::Exploring),
                (Action::Court, Activity::Courting),
                (Action::Wander, Activity::Swimming),
            ] {
                edit(&mut world, id, |c| c.needs.action = action);
                assert_eq!(activity(&world, id), want, "{action:?}");
            }
        }

        #[test]
        fn sleep_fright_and_the_net_outrank_what_it_chose() {
            let mut world = tank(&[]);
            let id = add(&mut world, "neon_tetra", 100, 40);
            edit(&mut world, id, |c| c.needs.action = Action::Forage);
            edit(&mut world, id, |c| c.fear = 10);
            assert_eq!(activity(&world, id), Activity::Fleeing);
            edit(&mut world, id, |c| c.asleep = true);
            assert_eq!(activity(&world, id), Activity::Sleeping);
            let until = world.tick + 100;
            edit(&mut world, id, |c| c.held_until = until);
            assert_eq!(activity(&world, id), Activity::Held);
            // Once the net lets go, the rest shows again.
            edit(&mut world, id, |c| c.held_until = 0);
            edit(&mut world, id, |c| c.asleep = false);
            edit(&mut world, id, |c| c.fear = 0);
            assert_eq!(activity(&world, id), Activity::LookingForFood);
        }

        /// Makes `id`'s breath overdue by `late` ticks and ticks once, so the
        /// surface gaps are refreshed as the update does for a searcher.
        fn overdue(world: &mut World, id: CreatureId, late: u64) {
            world.tick = 1_000_000;
            let due = world.tick - late;
            edit(world, id, |c| c.next_breath = due);
            world.tick();
        }

        #[test]
        fn a_breather_skims_with_its_body_at_the_surface_goes_up_when_overdue_and_suffocates() {
            let mut world = tank(&[]);
            let id = add(&mut world, "betta", 100, 6);
            // A new air-breather has just breathed, and its body is at the air
            // (steering has it skimming from its first tick).
            world.tick();
            assert!(world.at_air(world.creature(id).unwrap()));
            assert_eq!(activity(&world, id), Activity::BreathingAtSurface);
            // Well after its skim, with its breath not yet due.
            let later = world.tick + 100;
            edit(&mut world, id, |c| c.next_breath = later);
            world.tick();
            assert!(matches!(
                activity(&world, id),
                Activity::Swimming | Activity::Resting
            ));
            // Long overdue: it goes up whatever else it is doing (it is
            // not at the air, so it has to rise).
            let mut world = tank(&[]);
            let id = add(&mut world, "betta", 100, 40);
            overdue(&mut world, id, URGENT);
            assert_eq!(activity(&world, id), Activity::GoingUpForAir);
            // And past its grace it is suffocating.
            let gone = world.tick - 2 * URGENT;
            edit(&mut world, id, |c| c.next_breath = gone);
            assert_eq!(activity(&world, id), Activity::Suffocating);
        }

        #[test]
        fn a_submerged_fresh_spawn_is_not_breathing_at_the_surface() {
            let mut world = tank(&[]);
            let id = add(&mut world, "betta", 100, 40);
            // Its first breath falls in the skim window, but it is not at the air.
            let c = world.creature(id).unwrap();
            let k = world.grown_kind(c).unwrap();
            assert!(world.skimming(&k, c));
            assert!(!world.at_air(c));
            assert!(matches!(
                activity(&world, id),
                Activity::Swimming | Activity::Resting
            ));
        }

        #[test]
        fn with_the_surface_covered_it_does_not_say_it_is_going_up() {
            let mut world = tank(&[]);
            let id = add(&mut world, "betta", 100, 40);
            // A solid lid just under the surface: no gap to rise through.
            let rock = world.materials.id("rock").unwrap();
            let lid = Rect {
                x0: 0,
                y0: world.surface_row,
                x1: world.width,
                y1: world.surface_row + 3,
            };
            world.fill_rect(lid, rock, crate::Brush::Replace).unwrap();
            overdue(&mut world, id, URGENT);
            assert_eq!(world.creatures.gaps.len(), 0, "no gap to rise through");
            assert!(!matches!(
                activity(&world, id),
                Activity::GoingUpForAir | Activity::Suffocating
            ));
            // Nor when its needs chose a trip that has nowhere to go.
            edit(&mut world, id, |c| c.needs.action = Action::Surface);
            assert_ne!(activity(&world, id), Activity::GoingUpForAir);
        }

        #[test]
        fn an_urgent_rise_for_air_outranks_a_chase_it_leaves_running() {
            let mut world = tank(&[]);
            let id = add(&mut world, "betta", 100, 40);
            let rival = add(&mut world, "betta", 112, 40);
            overdue(&mut world, id, URGENT);
            edit(&mut world, id, |c| c.quarry = Some(rival));
            assert_eq!(activity(&world, id), Activity::GoingUpForAir);
            // With its breath not due, steering takes the chase instead.
            let later = world.tick + 100;
            edit(&mut world, id, |c| {
                c.next_breath = later;
                c.doing.steer = Steer::Chase;
            });
            assert_eq!(activity(&world, id), Activity::ChasingRival);
        }

        #[test]
        fn an_overdue_frog_the_cursor_holds_off_is_not_going_up_for_air() {
            let mut world = tank(&[]);
            let id = add(&mut world, "african_dwarf_frog", 100, 90);
            overdue(&mut world, id, URGENT);
            assert_eq!(activity(&world, id), Activity::GoingUpForAir);
            // The cursor held just above it: steering avoids it before it
            // surfaces, so the frog stays on the floor.
            let (x, y) = {
                let c = world.creature(id).unwrap();
                (c.x, c.y)
            };
            world.creatures.cursor = Some((x, y - 4 * ONE));
            for _ in 0..40 {
                world.tick();
                assert_ne!(activity(&world, id), Activity::GoingUpForAir);
                assert_ne!(activity(&world, id), Activity::BreathingAtSurface);
            }
            assert!(world.creature(id).unwrap().y >= y - 6 * crate::world::creatures::ONE);
            // Once the cursor is gone it goes up again.
            world.creatures.cursor = None;
            world.tick();
            assert_eq!(activity(&world, id), Activity::GoingUpForAir);
        }

        #[test]
        fn a_bite_at_the_surface_is_eating_not_just_breathing() {
            let mut world = tank(&[]);
            let id = add(&mut world, "betta", 100, 6);
            world.tick();
            assert_eq!(activity(&world, id), Activity::BreathingAtSurface);
            let now = world.tick;
            edit(&mut world, id, |c| c.doing.bitten(now, Bite::Eat));
            assert_eq!(activity(&world, id), Activity::Eating);
            // Once the bite is over, the skim shows again.
            let tick = world.tick + BITE_WINDOW + 1;
            world.tick = tick;
            let later = tick + 100;
            edit(&mut world, id, |c| c.next_breath = later);
            assert_ne!(activity(&world, id), Activity::Eating);
        }

        #[test]
        fn a_creature_carried_out_of_the_bed_is_no_longer_burrowing() {
            let mut world = tank(&[]);
            let id = add(&mut world, "kuhli_loach", 100, 90);
            edit(&mut world, id, |c| c.doing.buried = Some(true));
            assert_eq!(activity(&world, id), Activity::Burrowing);
            assert!(world.hold_creature(id));
            assert!(world.move_creature(id, 100, 40));
            world.release_creature(id);
            assert_ne!(activity(&world, id), Activity::Burrowing);
        }

        #[test]
        fn hunting_live_food_reads_as_hunting() {
            let mut world = tank(&[]);
            let id = add(&mut world, "neon_tetra", 100, 40);
            let shrimp = add(&mut world, "live_brine_shrimp", 108, 40);
            edit(&mut world, id, |c| c.satiety = 0);
            // The pursuit sets its quarry on a sensing tick.
            let mut seen = false;
            for _ in 0..60 {
                world.tick();
                if world.creature(id).unwrap().quarry == Some(shrimp) {
                    seen = true;
                    assert_eq!(activity(&world, id), Activity::Hunting);
                    break;
                }
            }
            assert!(seen, "the tetra never went after the brine shrimp");
            // It catches and swallows it: that is a bite too.
            for _ in 0..(20 * TICKS_PER_SECOND) {
                if world.creature(shrimp).is_none() {
                    break;
                }
                world.tick();
            }
            assert!(world.creature(shrimp).is_none(), "it ate the shrimp");
            assert_eq!(activity(&world, id), Activity::Eating);
            // A quarry it can no longer sense is no chase.
            edit(&mut world, id, |c| c.quarry = Some(CreatureId(u32::MAX)));
            assert!(!matches!(
                activity(&world, id),
                Activity::Hunting | Activity::ChasingRival
            ));
        }

        #[test]
        fn a_creature_that_bit_food_is_eating_for_a_moment() {
            let mut world = tank(&[]);
            let id = add(&mut world, "neon_tetra", 100, 50);
            edit(&mut world, id, |c| c.satiety = 0);
            // A flake right at its mouth, as the update would find it.
            let flake = world.materials.id("flake_food").unwrap();
            let c = world.creature(id).unwrap();
            let (x, y) = (
                usize::try_from(c.x >> 8).unwrap(),
                usize::try_from(c.y >> 8).unwrap(),
            );
            world.write_cell(x, y, flake, &mut None);
            let mut ate = None;
            for t in 0..30 {
                world.tick();
                if world.creature(id).unwrap().eaten() > 0 {
                    ate = Some(t);
                    break;
                }
            }
            assert!(ate.is_some(), "it never ate the flake");
            assert_eq!(activity(&world, id), Activity::Eating);
            // The bite doesn't last: a while after it, it is on to something else.
            for _ in 0..(3 * BITE_WINDOW) {
                world.tick();
            }
            assert_ne!(activity(&world, id), Activity::Eating);
        }

        #[test]
        fn every_way_of_biting_is_noted() {
            let mut world = tank(&[]);
            let id = add(&mut world, "neon_tetra", 100, 50);
            let k = *world.kind(world.creature(id).unwrap().species).unwrap();
            let mut c = world.creature(id).unwrap().clone();
            c.satiety = 0;
            let reach = world.feeding_reach(&k, &c).unwrap();
            // Nothing to bite: nothing noted.
            assert!(!world.eat(&k, &mut c));
            assert_eq!(c.doing.bite, None);
            // A flake within reach is a bite.
            let flake = world.materials.id("flake_food").unwrap();
            world.write_cell(reach.x0, reach.y0, flake, &mut None);
            assert!(world.eat(&k, &mut c));
            assert_eq!(c.doing.bite, Some((world.tick, Bite::Eat)));
            assert_eq!(world.creature_activity(&c), Activity::Eating);
        }

        #[test]
        fn a_grazer_that_grazed_is_grazing_and_a_hungry_one_with_no_film_is_not() {
            let mut world = tank(&[]);
            let rock = world.materials.id("rock").unwrap();
            let ledge = Rect {
                x0: 8,
                y0: 70,
                x1: 16,
                y1: 74,
            };
            world.fill_rect(ledge, rock, crate::Brush::Replace).unwrap();
            let id = add(&mut world, "nerite", 12, 68);
            let k = *world.kind(world.creature(id).unwrap().species).unwrap();
            let mut c = world.creature(id).unwrap().clone();
            c.satiety = 0;
            c.vx = 0;
            // Hungry in a clean tank: it isn't grazing anything.
            assert_ne!(world.creature_activity(&c), Activity::Grazing);
            // A film on its ledge: the bite it takes is a graze.
            let diatoms = world.algae_variety("diatoms").unwrap();
            let reach = world.feeding_reach(&k, &c).unwrap();
            assert!(world.set_algae_variety(reach.x0, reach.y1 - 1, diatoms, 12));
            assert!(world.eat(&k, &mut c));
            assert_eq!(world.creature_activity(&c), Activity::Grazing);
            // And it is a moment, not a state.
            world.tick = world.tick + BITE_WINDOW + 1;
            assert_ne!(world.creature_activity(&c), Activity::Grazing);
        }

        #[test]
        fn a_burrower_in_the_bed_is_burrowing_and_one_out_of_it_is_not() {
            let mut world = tank(&[]);
            let id = add(&mut world, "kuhli_loach", 100, 90);
            edit(&mut world, id, |c| c.doing.buried = Some(true));
            assert_eq!(activity(&world, id), Activity::Burrowing);
            edit(&mut world, id, |c| c.doing.buried = Some(false));
            assert_ne!(activity(&world, id), Activity::Burrowing);
        }

        #[test]
        fn a_species_without_needs_is_named_by_how_it_moves() {
            let snail = include_str!("../../../../../assets/species/mystery_snail.toml")
                // A Windows checkout may have CRLF line endings.
                .replace("\r\n", "\n")
                .replace("[needs]\nhunger = 165", "");
            let mut world = tank(&[&snail]);
            let id = add(&mut world, "mystery_snail", 100, 90);
            assert!(
                world
                    .kind(world.creature(id).unwrap().species)
                    .unwrap()
                    .needs
                    .is_none()
            );
            // Fed, it rests when still and crawls when not.
            edit(&mut world, id, |c| {
                c.satiety = FULL;
                (c.vx, c.vy) = (0, 0);
            });
            assert_eq!(activity(&world, id), Activity::Resting);
            edit(&mut world, id, |c| c.vx = 40);
            assert_eq!(activity(&world, id), Activity::Crawling);
        }

        #[test]
        fn it_reads_state_only_and_leaves_the_world_as_it_was() {
            let mut world = tank(&[]);
            let id = add(&mut world, "neon_tetra", 100, 40);
            for _ in 0..50 {
                world.tick();
            }
            let hash = world.state_hash();
            let c = world.creature(id).unwrap().clone();
            let first = world.creature_activity(&c);
            for _ in 0..3 {
                assert_eq!(world.creature_activity(&c), first);
            }
            assert_eq!(world.state_hash(), hash);
        }
    }
}
