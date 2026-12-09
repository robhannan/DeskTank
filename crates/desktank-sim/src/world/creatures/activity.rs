//! What a creature is doing right now, in plain words (SPEC §2.5: the
//! inspect card's Activity row).
//!
//! [`World::creature_activity`] only reads state the update already keeps;
//! it adds none, scans nothing and never changes the simulation. It looks
//! at the states that outrank a creature's own choice first (held in the
//! net, out of air, buried in the bed, asleep, afraid, in a chase, at the
//! surface for a breath, at a bite), then at what its needs chose
//! (`needs::Action`), and falls back on how it moves (a swimmer swims, a
//! crawler crawls, one that isn't moving rests) for species without needs
//! and for a creature whose needs chose nothing.

use super::needs::Action;
use super::{Creature, Kind, World, Zone};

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
    /// Biting food it has reached.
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
    /// Grazing algae, hungry.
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
    skimming: bool,
    overdue_for_air: bool,
    eating: bool,
    /// What its needs chose (always `Idle` for a species without needs).
    action: Action,
    /// It has no needs: its only commitments are food and its school.
    needless: bool,
    heading_for_food: bool,
    schooling: bool,
    swimming_walker: bool,
    gait: Gait,
    moving: bool,
    grazing: bool,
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
    match f.chase {
        Some(Chase::Prey) => return Activity::Hunting,
        Some(Chase::Rival) => return Activity::ChasingRival,
        None => {}
    }
    if f.skimming {
        return Activity::BreathingAtSurface;
    }
    if f.overdue_for_air {
        return Activity::GoingUpForAir;
    }
    if f.eating {
        return Activity::Eating;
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
        _ if f.grazing => Activity::Grazing,
        _ if !f.moving => Activity::Resting,
        Gait::Walk => Activity::Walking,
        Gait::Crawl => Activity::Crawling,
    }
}

impl World {
    /// What `c` is doing right now (see [`Activity`]), read from the state
    /// the simulation already keeps: a few comparisons, no scans. A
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
        let chase = c.quarry.map(|q| {
            let prey = k.prey_mm > 0
                && self
                    .creature(q)
                    .is_some_and(|n| self.length_mm(n) <= k.prey_mm);
            if prey { Chase::Prey } else { Chase::Rival }
        });
        let eating = c.food.is_some_and(|i| {
            self.feeding_reach(k, c).is_some_and(|reach| {
                let i = i as usize;
                reach.contains(i % self.width, i / self.width)
            })
        });
        let heading_for_food = c.food.is_some();
        Facts {
            // 0 means free (not held up to the first tick).
            held: c.held_until != 0 && c.held_until >= self.tick,
            suffocating: self.out_of_air(k, c),
            burrowed: k.burrow_every > 0 && self.sunk_depth(c) > 0,
            asleep: c.asleep,
            afraid: c.fear > 0,
            chase,
            skimming: self.skimming(k, c),
            overdue_for_air: k.breathes_air
                && !k.gulps_air
                && self.tick >= c.next_breath
                && self.must_surface(k, c),
            eating: eating && c.hungry(),
            action: c.needs.action,
            needless: k.needs.is_none(),
            heading_for_food,
            schooling: k.schooling && c.stray == 0,
            swimming_walker: gait != Gait::Swim
                && k.swim_every > 0
                && !heading_for_food
                && self.swim(k, c).is_some(),
            gait,
            moving: (c.vx, c.vy) != (0, 0),
            grazing: k.grazes() && c.hungry(),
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
        skimming: false,
        overdue_for_air: false,
        eating: false,
        action: Action::Idle,
        needless: false,
        heading_for_food: false,
        schooling: false,
        swimming_walker: false,
        gait: Gait::Swim,
        moving: true,
        grazing: false,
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
        // Hungry on algae: grazing, still or not.
        for moving in [true, false] {
            let got = with(|f| {
                f.needless = true;
                f.gait = Gait::Crawl;
                f.grazing = true;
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
            f.eating = true;
            f.overdue_for_air = true;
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
            (|f| f.afraid = false, Activity::Hunting),
            (|f| f.chase = Some(Chase::Rival), Activity::ChasingRival),
            (|f| f.chase = None, Activity::BreathingAtSurface),
            (|f| f.skimming = false, Activity::GoingUpForAir),
            (|f| f.overdue_for_air = false, Activity::Eating),
            (|f| f.eating = false, Activity::LookingForFood),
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

        #[test]
        fn a_breather_skims_after_a_breath_then_goes_up_when_overdue_and_suffocates() {
            let mut world = tank(&[]);
            let id = add(&mut world, "betta", 100, 20);
            // A new air-breather has just breathed.
            assert_eq!(activity(&world, id), Activity::BreathingAtSurface);
            // Well after its skim, with its breath not yet due.
            let later = world.tick + 100;
            edit(&mut world, id, |c| c.next_breath = later);
            assert!(matches!(
                activity(&world, id),
                Activity::Swimming | Activity::Resting
            ));
            // Long overdue: it goes up whatever else it is doing.
            world.tick = 1_000_000;
            let overdue = world.tick - URGENT;
            edit(&mut world, id, |c| c.next_breath = overdue);
            assert_eq!(activity(&world, id), Activity::GoingUpForAir);
            // And past its grace it is suffocating.
            // Past its grace (45 s).
            let gone = world.tick - 2 * URGENT;
            edit(&mut world, id, |c| c.next_breath = gone);
            assert_eq!(activity(&world, id), Activity::Suffocating);
        }

        #[test]
        fn a_species_without_needs_is_named_by_how_it_moves() {
            let snail = include_str!("../../../../../assets/species/mystery_snail.toml")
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
            // Fed (not grazing), it rests when still and crawls when not.
            edit(&mut world, id, |c| {
                c.satiety = FULL;
                (c.vx, c.vy) = (0, 0);
            });
            assert_eq!(activity(&world, id), Activity::Resting);
            edit(&mut world, id, |c| c.vx = 40);
            assert_eq!(activity(&world, id), Activity::Crawling);
            // Hungry on a film of algae, it grazes.
            edit(&mut world, id, |c| c.satiety = 0);
            assert_eq!(activity(&world, id), Activity::Grazing);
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
