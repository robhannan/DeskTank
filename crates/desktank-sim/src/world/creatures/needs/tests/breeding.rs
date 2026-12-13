//! The Breeding need: an adult's urge to find a mate, which builds with the
//! species' breeding cadence, sends it courting and is eased by courting
//! and cleared by spawning.

use super::super::super::breeding::{BREED_CHECK_TICKS, COURTED_ODDS};
use super::*;
use crate::rng::chunk_stream;
use crate::world::creatures::Move;
use crate::{Brush, LIFE_DAY_TICKS, NewTankConfig, Rect, TICKS_PER_SECOND, TankPreset, Traits};

const TPS: u64 = TICKS_PER_SECOND as u64;

/// Every species that breeds in a tank and weighs Breeding.
const BREEDERS: [&str; 17] = [
    "angelfish",
    "african_dwarf_frog",
    "axolotl",
    "betta",
    "bristlenose_pleco",
    "cherry_shrimp",
    "common_goldfish",
    "corydoras",
    "fancy_goldfish",
    "guppy",
    "harlequin_rasbora",
    "honey_gourami",
    "kuhli_loach",
    "neon_tetra",
    "otocinclus",
    "pea_puffer",
    "ramshorn_snail",
];

fn tank(seed: u64) -> World {
    World::new(
        WorldConfig {
            width: 240,
            height: 96,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap()
}

/// The row in the middle of the species' zone, or just above the floor of a
/// walker's or crawler's.
fn row_of(world: &World, name: &str) -> i64 {
    let species = world.species().id(name).unwrap();
    let (top, bottom) = world.zone_rows(species).unwrap();
    let zone = world.species().get(species).unwrap().zone;
    let row = if matches!(zone, Zone::Bottom | Zone::Surfaces) {
        bottom - 3
    } else {
        usize::midpoint(top, bottom)
    };
    i64::try_from(row).unwrap()
}

fn add(world: &mut World, name: &str, x: i64, female: bool) -> CreatureId {
    let species = world.species().id(name).unwrap();
    let y = row_of(world, name);
    let traits = Traits {
        female: Some(female),
        ..Traits::default()
    };
    world
        .add_creature_with_traits(species, x, y, traits)
        .unwrap()
}

/// A tank with an adult male at 40 and a female `gap` cells away, ready to
/// breed, and both fed.
fn breeders(name: &str, seed: u64, gap: i64) -> (World, CreatureId, CreatureId) {
    let mut world = tank(seed);
    let male = add(&mut world, name, 40, false);
    let female = add(&mut world, name, 40 + gap, true);
    world.creature_mut(female).unwrap().rest = 0;
    (world, male, female)
}

fn feed(world: &mut World, ids: &[CreatureId]) {
    for &id in ids {
        world.creature_mut(id).unwrap().satiety = FULL;
    }
}

/// Takes the Breeding weight from every species.
fn drop_need(world: &mut World) {
    for kind in world.creatures.kinds.iter_mut().flatten() {
        if let Some(w) = kind.needs.as_mut() {
            w.breeding = 0;
        }
    }
}

fn urge(world: &World, id: CreatureId) -> u8 {
    world.creature(id).unwrap().needs.urge
}

fn bar(world: &World, id: CreatureId) -> u8 {
    world
        .creature_needs(world.creature(id).unwrap())
        .into_iter()
        .find(|r| r.need == Need::Breeding)
        .unwrap()
        .satisfaction
}

fn courting(world: &World, id: CreatureId) -> bool {
    state(world, id).action == Action::Court
}

/// The snapshot of mates a tick takes, as the world is now.
fn note_mates(world: &mut World) {
    let list = std::mem::take(&mut world.creatures.list);
    world.note_mates(&list);
    world.creatures.list = list;
}

/// A decision for the creature as it is, at a tick when every window is
/// open, with `edit` applied to it first and the quirks and window of id
/// `seed_id`.
fn decide(
    world: &mut World,
    id: CreatureId,
    seed_id: u32,
    edit: impl FnOnce(&mut Creature),
) -> Action {
    note_mates(world);
    world.tick = 3 * COURT_CYCLE;
    let mut c = world.creature(id).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    c.id = CreatureId(seed_id);
    c.needs.interrupt();
    c.satiety = FULL;
    edit(&mut c);
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    world.choose_need_action(&k, &mut c, None, None, None, &mut rng)
}

/// The share of the ids 16..80 (and so quirks and windows) for whom the
/// creature courts.
fn courts(world: &mut World, id: CreatureId, edit: impl Fn(&mut Creature) + Copy) -> usize {
    (16..80)
        .filter(|&seed_id| decide(world, id, seed_id, edit) == Action::Court)
        .count()
}

#[test]
fn every_species_that_breeds_in_a_tank_weighs_breeding_and_no_other_does() {
    let world = tank(1);
    for species in world.species().iter() {
        let weighs = species.needs.is_some_and(|w| w.breeding > 0);
        let allowed = species.breeding.is_some();
        assert!(
            !weighs || allowed,
            "{} weighs it without a table",
            species.name
        );
        assert_eq!(
            weighs,
            BREEDERS.contains(&species.name.as_str()),
            "{}",
            species.name
        );
    }
}

#[test]
fn a_breeding_weight_needs_a_breeding_table() {
    let materials = MaterialTable::builtin().unwrap();
    let load = |source: &str| crate::SpeciesTable::from_toml_sources(&[source], &materials);
    let guppy = include_str!("../../../../../../../assets/species/guppy.toml");
    let weight = guppy
        .lines()
        .find(|l| l.starts_with("breeding ="))
        .unwrap()
        .trim_end();
    assert!(load(guppy).is_ok());
    // The weight may be left out, or be zero.
    assert!(load(&guppy.replace(weight, "")).is_ok());
    assert!(load(&guppy.replace(weight, "breeding = 0")).is_ok());
    // A species that doesn't breed in a tank can't weigh it.
    let nerite = include_str!("../../../../../../../assets/species/nerite.toml");
    assert!(load(nerite).is_ok());
    let hunger = nerite
        .lines()
        .find(|l| l.starts_with("hunger ="))
        .unwrap()
        .trim_end();
    assert!(load(&nerite.replace(hunger, &format!("{hunger}\nbreeding = 20"))).is_err());
}

/// How many of `seeds` guppy pairs have conceived by the first check after
/// the female is ready, and how many of the males were courting at it. The
/// male starts beside her, and they are both fed and full of the urge.
fn conceived_at_the_first_check(need: bool, seeds: u64) -> (u64, u64) {
    let (mut conceived, mut courted) = (0, 0);
    for seed in 0..seeds {
        let (mut world, male, female) = breeders("guppy", seed, 10);
        if !need {
            drop_need(&mut world);
        }
        // Ready a hundred ticks before the check, so no check comes first.
        world.creature_mut(female).unwrap().rest = u32::try_from(BREED_CHECK_TICKS - 100).unwrap();
        for id in [male, female] {
            world.creature_mut(id).unwrap().needs.urge = 100;
        }
        while world.tick <= BREED_CHECK_TICKS + 2 {
            feed(&mut world, &[male, female]);
            world.tick();
            if world.tick == BREED_CHECK_TICKS - 1 {
                courted += u64::from(courting(&world, male));
            }
        }
        conceived += u64::from(world.creature(female).unwrap().carrying > 0);
    }
    (conceived, courted)
}

#[test]
fn a_fed_adult_with_a_mate_courts_and_conceives_sooner_than_without_the_need() {
    let seeds = 120;
    let (with, courted) = conceived_at_the_first_check(true, seeds);
    let (without, never) = conceived_at_the_first_check(false, seeds);
    // He courts her, and only with the need.
    assert!(courted >= seeds * 9 / 10, "{courted} of {seeds} courted");
    assert_eq!(never, 0);
    // Her odds at the check are a courted pair's, which are better by the
    // factor of the odds, as the seeds' draws allow.
    assert!(
        with * 10 >= without * 15 && with >= without + 15,
        "{with} conceived with the need against {without} without"
    );
    assert_eq!(COURTED_ODDS * 2, crate::CONCEIVE_ODDS);
}

#[test]
fn courting_brings_a_pair_together_and_fills_the_bar_until_spawning_clears_it() {
    let (mut world, male, female) = breeders("guppy", 3, 150);
    for id in [male, female] {
        world.creature_mut(id).unwrap().needs.urge = 100;
    }
    assert_eq!((bar(&world, male), bar(&world, female)), (0, 0));
    let start = i64::from(world.creature(male).unwrap().x - world.creature(female).unwrap().x);
    // No check comes for a minute: they court and come together.
    let mut closest = i64::MAX;
    let mut least = 100;
    for _ in 0..40 * TPS {
        feed(&mut world, &[male, female]);
        world.tick();
        let (m, f) = (
            world.creature(male).unwrap(),
            world.creature(female).unwrap(),
        );
        closest = closest.min(dist(m.x - f.x, m.y - f.y));
        least = least.min(urge(&world, male));
    }
    assert!(closest < start.abs() / 5, "{closest} of {start}");
    // The bar rose a little while they were together: the courtship eases it
    // a point a second.
    assert!(least < 100, "least urge {least}");
    assert!(
        bar(&world, male) > 0 && bar(&world, male) <= 60,
        "bar {}",
        bar(&world, male)
    );
}

#[test]
fn a_courting_male_is_the_sire_and_spawning_clears_both_urges() {
    let (mut cleared, mut by_chance) = (0, 0);
    for seed in 0..60 {
        let (mut world, male, female) = breeders("guppy", seed, 10);
        world.creature_mut(female).unwrap().rest = u32::try_from(BREED_CHECK_TICKS - 100).unwrap();
        for id in [male, female] {
            world.creature_mut(id).unwrap().needs.urge = 100;
        }
        let mut suitor = false;
        while world.tick <= BREED_CHECK_TICKS + 2 {
            feed(&mut world, &[male, female]);
            world.tick();
            if world.tick == BREED_CHECK_TICKS - 1 {
                let (m, f) = (
                    world.creature(male).unwrap(),
                    world.creature(female).unwrap(),
                );
                let reach = court_reach(&world.grown_kind(m).unwrap());
                suitor = (courting(&world, male) || courting(&world, female))
                    && dist(m.x - f.x, m.y - f.y) <= reach;
            }
        }
        let her = world.creature(female).unwrap();
        if her.carrying == 0 {
            continue;
        }
        if suitor {
            cleared += 1;
            // The courting male sired it, and both urges are cleared.
            assert_eq!(her.sire, world.creature(male).unwrap().alleles);
            assert_eq!(
                (bar(&world, female), bar(&world, male)),
                (100, 100),
                "seed {seed}"
            );
        } else {
            by_chance += 1;
        }
    }
    assert!(
        cleared > 15,
        "{cleared} courted conceptions ({by_chance} by chance)"
    );
}

#[test]
fn an_egg_layer_that_lays_clears_her_urge_and_her_suitors() {
    let mut laid = 0;
    for seed in 0..60 {
        let (mut world, male, female) = breeders("neon_tetra", seed, 10);
        world.creature_mut(female).unwrap().rest = u32::try_from(BREED_CHECK_TICKS - 100).unwrap();
        for id in [male, female] {
            world.creature_mut(id).unwrap().needs.urge = 100;
        }
        let mut suitor = false;
        while world.tick <= BREED_CHECK_TICKS + 2 {
            feed(&mut world, &[male, female]);
            world.tick();
            if world.tick == BREED_CHECK_TICKS - 1 {
                let (m, f) = (
                    world.creature(male).unwrap(),
                    world.creature(female).unwrap(),
                );
                let reach = court_reach(&world.grown_kind(m).unwrap());
                suitor = (courting(&world, male) || courting(&world, female))
                    && dist(m.x - f.x, m.y - f.y) <= reach;
            }
        }
        if !world.clutches().is_empty() {
            laid += 1;
            assert!(world.creature(female).unwrap().rest > 0);
            assert_eq!(bar(&world, female), 100, "seed {seed}");
            if suitor {
                assert_eq!(bar(&world, male), 100, "seed {seed}");
            }
        }
    }
    assert!(laid > 15, "{laid}");
}

#[test]
fn a_starving_exposed_or_rival_pressed_adult_does_not_court() {
    // A guppy: hunger, and a hurt body.
    let (mut world, male, _) = breeders("guppy", 1, 60);
    let ordinary = |c: &mut Creature| c.needs.urge = 100;
    assert!(
        courts(&mut world, male, ordinary) >= 60,
        "a calm, fed male courts"
    );
    for hungry in [0, FULL / 8] {
        assert_eq!(
            courts(&mut world, male, |c| {
                c.needs.urge = 100;
                c.satiety = hungry;
            }),
            0,
            "satiety {hungry}"
        );
    }
    assert_eq!(
        courts(&mut world, male, |c| {
            c.needs.urge = 100;
            c.energy = ENERGY_RESERVE / 4;
        }),
        0,
        "wasted"
    );
    assert_eq!(
        courts(&mut world, male, |c| {
            c.needs.urge = 100;
            c.stress = 1;
        }),
        0,
        "stressed"
    );
    // A gourami among plants: exposed, it goes for cover.
    let (mut world, gourami) = gourami_tank(true);
    let species = world.creature(gourami).unwrap().species;
    let traits = Traits {
        female: Some(true),
        ..Traits::default()
    };
    let partner = world
        .add_creature_with_traits(species, 30, 24, traits)
        .unwrap();
    world.creature_mut(partner).unwrap().rest = 0;
    world.creature_mut(gourami).unwrap().female = false;
    let calm = courts(&mut world, gourami, |c| {
        c.needs.urge = 100;
        c.needs.exposure = 0;
    });
    assert!(calm >= 60, "a sheltered gourami courts: {calm}");
    let exposed = courts(&mut world, gourami, |c| {
        c.needs.urge = 100;
        c.needs.exposure = 100;
    });
    assert_eq!(exposed, 0, "an exposed one hides");
    // An angelfish pressed in its claim drives its rival off.
    let mut world = tank(2);
    let angel = add(&mut world, "angelfish", 60, false);
    let consort = add(&mut world, "angelfish", 80, true);
    world.creature_mut(consort).unwrap().rest = 0;
    let free = courts(&mut world, angel, |c| c.needs.urge = 100);
    assert!(free >= 60, "an angelfish with a clear claim courts: {free}");
    let pressed = courts(&mut world, angel, |c| {
        c.needs.urge = 100;
        c.needs.territory_pressure = PATROL_PRESSURE;
    });
    assert_eq!(pressed, 0, "a rival-pressed one defends");
}

#[test]
fn only_a_fit_ready_pair_is_to_be_courted() {
    let (mut world, male, female) = breeders("guppy", 4, 60);
    let edit = |c: &mut Creature| c.needs.urge = 100;
    assert!(courts(&mut world, male, edit) >= 60);
    // A female carrying, resting or hurt is not a mate for him...
    for hurt in [
        (|c: &mut Creature| c.rest = 1000) as fn(&mut Creature),
        |c| c.carrying = 100,
        |c| c.stress = 1,
        |c| c.energy = 0,
    ] {
        hurt(world.creature_mut(female).unwrap());
        assert_eq!(courts(&mut world, male, edit), 0);
        let c = world.creature_mut(female).unwrap();
        (c.rest, c.carrying, c.stress, c.energy) = (0, 0, 0, ENERGY_RESERVE);
    }
    // ...nor is one that isn't grown...
    world.creature_mut(female).unwrap().growth = 0;
    assert_eq!(courts(&mut world, male, edit), 0);
    let maturity = world
        .kind(world.creature(male).unwrap().species)
        .unwrap()
        .maturity;
    world.creature_mut(female).unwrap().growth = maturity;
    assert!(courts(&mut world, male, edit) >= 60);
    // ...and a female with no male in the tank has no one to go to.
    world.remove_creature(male);
    assert_eq!(courts(&mut world, female, edit), 0);
}

#[test]
fn juveniles_do_not_court_and_have_a_full_bar() {
    let mut world = tank(6);
    let species = world.species().id("guppy").unwrap();
    let maturity = world.kind(species).unwrap().maturity;
    let y = row_of(&world, "guppy");
    let female = add(&mut world, "guppy", 60, true);
    world.creature_mut(female).unwrap().rest = 0;
    let adult = add(&mut world, "guppy", 70, false);
    let juvenile = world
        .add_creature_aged(species, 50, y, maturity / 2)
        .unwrap();
    let fry = world
        .add_creature_aged(species, 55, y, maturity / 20)
        .unwrap();
    for id in [adult, juvenile, fry] {
        world.creature_mut(id).unwrap().needs.urge = 100;
    }
    let mut adult_courted = false;
    for _ in 0..COURT_CYCLE {
        feed(&mut world, &[female, adult, juvenile, fry]);
        world.tick();
        for id in [juvenile, fry] {
            assert!(!courting(&world, id), "{id:?}");
            assert_eq!((urge(&world, id), bar(&world, id)), (0, 100));
        }
        adult_courted |= courting(&world, adult);
    }
    assert!(adult_courted, "the adult beside them courts");
    // Grown up, with the bar still full: it builds from nothing.
    world.creature_mut(juvenile).unwrap().growth = maturity;
    world.tick();
    assert_eq!(bar(&world, juvenile), 100);
}

#[test]
fn with_no_mate_there_is_no_courting_and_the_urge_holds() {
    // A lone male, who has nobody to go to: whatever urge he has holds,
    // however long it is.
    let mut world = tank(7);
    let male = add(&mut world, "guppy", 60, false);
    world.creature_mut(male).unwrap().needs.urge = 30;
    for _ in 0..300 * TPS {
        feed(&mut world, &[male]);
        world.tick();
        assert!(!courting(&world, male));
    }
    assert_eq!(urge(&world, male), 30);
    // A female that is resting is no mate either, and a juvenile no mate.
    let female = add(&mut world, "guppy", 90, true);
    world.creature_mut(female).unwrap().rest = 5 * LIFE_DAY_TICKS;
    let species = world.species().id("guppy").unwrap();
    let y = row_of(&world, "guppy");
    let young = world.add_creature_aged(species, 100, y, 100).unwrap();
    world.creature_mut(young).unwrap().female = true;
    for _ in 0..120 * TPS {
        feed(&mut world, &[male, female, young]);
        world.tick();
        assert!(!courting(&world, male));
    }
    assert_eq!(urge(&world, male), 30);
    // With a ready one, he courts once he is eager enough (inside his
    // window, which is most of every cycle), and his urge builds again.
    world.creature_mut(female).unwrap().rest = 0;
    world.creature_mut(male).unwrap().needs.urge = 100;
    let mut courted = false;
    for _ in 0..COURT_CYCLE {
        feed(&mut world, &[male, female]);
        world.tick();
        courted |= courting(&world, male);
    }
    assert!(courted);
}

/// A rock wall sixty cells thick from the floor to the top, with the tank
/// to either side of it: nothing on one side is within reach of the other.
/// It is built in the front band, which lets a body fill every depth band.
fn wall_off(world: &mut World) {
    let rock = world.materials().id("rock").unwrap();
    world.set_build_band(Some(0));
    let wall = Rect {
        x0: 90,
        y0: 0,
        x1: 150,
        y1: 96,
    };
    world.fill_rect(wall, rock, Brush::Replace).unwrap();
    let body = world.body_at(100, 40).unwrap();
    assert!(world.set_anchored(body, true));
}

/// A tank cut in two by a rock wall, with a male at 60 on one side and, if
/// `female` is given, a female on the other with her rest in ticks: no
/// courtship can reach her, so only the urge is at issue. Returns his urge.
fn urge_across_a_wall(name: &str, female: Option<u32>, seed: u64, ticks: u64) -> u8 {
    let mut world = tank(seed);
    // No room for a brood: a ready female stays ready.
    world.creatures.cap = 2;
    wall_off(&mut world);
    let male = add(&mut world, name, 60, false);
    let mut ids = vec![male];
    ids.extend(female.map(|rest| {
        let id = add(&mut world, name, 190, true);
        world.creature_mut(id).unwrap().rest = rest;
        id
    }));
    for _ in 0..ticks {
        feed(&mut world, &ids);
        if let Some(rest) = female {
            // A rest never runs out in this run, and she never courts him.
            let f = world.creature_mut(ids[1]).unwrap();
            (f.rest, f.needs.urge) = (rest, 0);
        }
        world.tick();
    }
    urge(&world, male)
}

#[test]
fn the_urge_builds_only_while_a_mate_is_to_be_had() {
    // Forty points' worth of a guppy's cadence.
    let rest = {
        let world = tank(1);
        let id = world.species().id("guppy").unwrap();
        world.kind(id).unwrap().breeding.unwrap().rest
    };
    let ticks = 40 * u64::from(World::urge_period(rest));
    // A lone male stays comfortable.
    assert_eq!(urge_across_a_wall("guppy", None, 3, ticks), 0);
    // So does one whose only female is resting.
    assert_eq!(urge_across_a_wall("guppy", Some(rest), 3, ticks), 0);
    // One with a ready female (whom he can't reach) becomes urgent.
    let eager = urge_across_a_wall("guppy", Some(0), 3, ticks);
    assert!((35..=45).contains(&eager), "{eager} points");
}

#[test]
fn a_courtship_swims_to_the_mate_and_without_the_need_nothing_does() {
    // Territorial angelfish keep apart as they wander; an eager male and a
    // ready female start at either end of the tank and, in half a minute,
    // are close (the mean over its last ten seconds, in cells).
    let mean_gap = |need: bool| {
        let (mut sum, mut looks) = (0, 0);
        for seed in 0..10 {
            let (mut world, male, female) = breeders("angelfish", seed, 140);
            if !need {
                drop_need(&mut world);
            }
            world.creature_mut(male).unwrap().needs.urge = 100;
            for t in 0..40 * TPS {
                feed(&mut world, &[male, female]);
                world.tick();
                if t >= 30 * TPS {
                    let (m, f) = (
                        world.creature(male).unwrap(),
                        world.creature(female).unwrap(),
                    );
                    sum += dist(m.x - f.x, m.y - f.y) / i64::from(ONE);
                    looks += 1;
                }
            }
        }
        sum / looks
    };
    let (with, without) = (mean_gap(true), mean_gap(false));
    // (Without it they are about 95 cells apart: the angelfish's claim is
    // 60 cells in radius, most of this tank, so they wander near each
    // other more than they did in a 24 cell claim, at about 140.)
    assert!(with <= 40, "{with} cells apart with the need");
    assert!(without >= 75, "{without} cells apart without it");
    assert!(without >= 3 * with, "{without} cells apart without it");
}

#[test]
fn individuals_cross_over_at_their_own_urge() {
    for name in BREEDERS {
        let (mut world, male, _) = breeders(name, 8, 20);
        let weight = u64::from(
            world
                .grown_kind(world.creature(male).unwrap())
                .unwrap()
                .needs
                .unwrap()
                .breeding,
        );
        // Well below the urge worth a start none court; well above it all
        // do; at it, some of the ids (their quirks make their worth differ
        // by 15% either way) do and some don't.
        let start = u8::try_from((COURT_START * 100).div_ceil(weight)).unwrap();
        let mut at = |urge: u8| courts(&mut world, male, move |c| c.needs.urge = urge);
        assert_eq!(at(start / 2), 0, "{name} at half");
        assert_eq!(at(100), 64, "{name} at the most");
        let near = at(start);
        assert!((1..64).contains(&near), "{name} at {start}: {near} of 64");
    }
}

#[test]
fn a_courtship_has_hysteresis_and_stops_when_its_worth_falls_to_wandering() {
    let (mut world, male, _) = breeders("guppy", 9, 40);
    // Between stopping (wandering's score) and starting (a jitter above it)
    // the urge is worth keeping but not starting.
    let weight = u64::from(
        world
            .grown_kind(world.creature(male).unwrap())
            .unwrap()
            .needs
            .unwrap()
            .breeding,
    );
    let between = u8::try_from(7 * 100 / weight).unwrap();
    let started = courts(&mut world, male, move |c| c.needs.urge = between);
    assert_eq!(started, 0, "{between} is not worth a start");
    let kept = courts(&mut world, male, move |c| {
        c.needs.urge = between;
        c.needs.action = Action::Court;
        c.needs.remaining = 0;
    });
    assert!(kept >= 50, "{between} keeps one underway: {kept}");
    // Below wandering's own score it stops.
    let low = u8::try_from(2 * 100 / weight).unwrap();
    let stopped = courts(&mut world, male, move |c| {
        c.needs.urge = low;
        c.needs.action = Action::Court;
        c.needs.remaining = 0;
    });
    assert_eq!(stopped, 0, "{low} no longer holds");
}

/// A tank cut in two by a rock wall, an eager male on one side and a
/// ready female on the other.
fn walled(seed: u64) -> (World, CreatureId, CreatureId) {
    let (mut world, male, female) = breeders("guppy", seed, 120);
    let rock = world.materials().id("rock").unwrap();
    world
        .fill_rect(
            Rect {
                x0: 100,
                y0: 0,
                x1: 104,
                y1: 96,
            },
            rock,
            Brush::Replace,
        )
        .unwrap();
    let body = world.body_at(100, 40).unwrap();
    assert!(world.set_anchored(body, true));
    world.creature_mut(male).unwrap().needs.urge = 100;
    (world, male, female)
}

#[test]
fn a_courtship_never_runs_for_ever() {
    let (mut longest, mut courting_ticks) = (0, 0);
    for seed in [1, 2, 3] {
        let (mut world, male, female) = walled(seed);
        let mut run = 0;
        for _ in 0..600 * TPS {
            feed(&mut world, &[male, female]);
            // Eager throughout: only the window and the wall hold him back.
            world.creature_mut(male).unwrap().needs.urge = 100;
            world.tick();
            if courting(&world, male) {
                run += 1;
                courting_ticks += 1;
            } else {
                longest = longest.max(run);
                run = 0;
            }
        }
        longest = longest.max(run);
    }
    // Never past the window, with a look or two over, and not most of the
    // time either.
    assert!(
        longest <= COURT_WINDOW + 2 * TPS,
        "{longest} ticks in a row"
    );
    assert!(
        courting_ticks <= 3 * 600 * TPS * 7 / 10,
        "{courting_ticks} ticks"
    );
    assert!(
        courting_ticks > 3 * 600 * TPS / 10,
        "{courting_ticks} ticks"
    );
}

#[test]
fn a_blocked_courtship_is_given_up_until_the_next_window() {
    let (mut world, male, _) = walled(4);
    note_mates(&mut world);
    let mut c = world.creature(male).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    c.needs.action = Action::Court;
    c.needs.remaining = 9;
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    world.blocked_steering(&k, &mut c, &mut rng);
    assert_eq!(c.needs.action, Action::Idle);
    assert!(c.needs.gave_up_court);
    // It stays given up through the window, and is saved so.
    assert_eq!(c.needs.encode().observations[6], GAVE_UP_COURT_BIT);
    c.needs.urge = 100;
    world.tick = 3 * COURT_CYCLE + u64::from(c.id.0) + 100;
    assert_eq!(decide_for(&mut world, &c), Action::Wander);
    // Until the next window begins.
    world.tick = 4 * COURT_CYCLE - u64::from(c.id.0);
    world.retry_court(&mut c);
    assert!(!c.needs.gave_up_court);
}

/// The decision of `c` as it stands, at the tick the world is at.
fn decide_for(world: &mut World, c: &Creature) -> Action {
    let mut c = c.clone();
    let k = world.grown_kind(&c).unwrap();
    c.satiety = FULL;
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    // A wander, or what else it picks: never a court.
    let action = world.choose_need_action(&k, &mut c, None, None, None, &mut rng);
    if action == Action::Idle {
        Action::Wander
    } else {
        action
    }
}

#[test]
fn the_urge_builds_at_each_species_cadence_and_only_while_fit() {
    for name in BREEDERS {
        let mut world = tank(10);
        // No room for a brood: a ready female stays ready.
        world.creatures.cap = 2;
        // A ready female the other side of a wall, whom he can't reach, is
        // the mate whose being there lets the urge build.
        wall_off(&mut world);
        let id = add(&mut world, name, 60, false);
        let mate = add(&mut world, name, 190, true);
        world.creature_mut(mate).unwrap().rest = 0;
        let species = world.creature(id).unwrap().species;
        let rest = world.kind(species).unwrap().breeding.unwrap().rest;
        // A quarter of the rest to fill, in a hundred points.
        let period = u64::from(World::urge_period(rest));
        assert_eq!(period % 10, 0, "{name}: a whole number of looks");
        assert!(
            (period * 100).abs_diff(u64::from(rest) / 4) <= 100 * 10,
            "{name}: {period} ticks a point against a rest of {rest}"
        );
        // Fed and well, it rises a point a period.
        let ready = |world: &mut World| {
            let f = world.creature_mut(mate).unwrap();
            (f.rest, f.satiety, f.needs.urge) = (0, FULL, 0);
        };
        for _ in 0..3 * period {
            feed(&mut world, &[id]);
            ready(&mut world);
            world.tick();
        }
        let built = urge(&world, id);
        assert!(
            (2..=4).contains(&built),
            "{name}: {built} points in 3 periods"
        );
        // Hungry, it holds.
        for _ in 0..3 * period {
            world.creature_mut(id).unwrap().satiety = 0;
            ready(&mut world);
            world.tick();
        }
        assert_eq!(urge(&world, id), built, "{name}: hungry");
        // An elder has none.
        let lifespan = world.creature_lifespan(world.creature(id).unwrap());
        world.creature_mut(id).unwrap().age = lifespan - 100;
        world.tick();
        let elder = world.creature(id).unwrap();
        assert_eq!(world.life_stage(elder), crate::LifeStage::Elder, "{name}");
        assert_eq!(urge(&world, id), 0, "{name}: an elder has no urge");
    }
}

#[test]
fn the_bar_is_the_simulations_reading_and_a_new_creature_and_a_newborn_start_full() {
    let (mut world, male, female) = breeders("guppy", 11, 20);
    for id in [male, female] {
        assert_eq!(bar(&world, id), 100);
    }
    let card = world.creature_card(male).unwrap();
    assert_eq!(card.needs.last().unwrap().need, Need::Breeding);
    assert_eq!(
        card.needs.last().unwrap().describe(),
        "Breeding 100%, comfortable"
    );
    world.creature_mut(male).unwrap().needs.urge = 70;
    assert_eq!(bar(&world, male), 30);
    let card = world.creature_card(male).unwrap();
    assert!(
        card.summary().ends_with("Breeding 30%, low"),
        "{}",
        card.summary()
    );
    world.creature_mut(male).unwrap().needs.urge = 100;
    assert_eq!(
        world
            .creature_card(male)
            .unwrap()
            .needs
            .last()
            .unwrap()
            .level(),
        Critical
    );
    // At spawn: a mother carrying has none, and what she bears starts full.
    let her = world.creature_mut(female).unwrap();
    her.needs.urge = 90;
    assert!(world.start_carrying(female, 100));
    world.creature_mut(female).unwrap().needs.urge = 0;
    let before = world.creatures().len();
    world.skip_breeding_time(100);
    for _ in 0..3 {
        feed(&mut world, &[male, female]);
        world.tick();
    }
    assert!(world.creatures().len() > before, "a brood was born");
    for c in world.creatures() {
        if c.id() != male && c.id() != female {
            assert_eq!(bar(&world, c.id()), 100);
            assert_eq!(c.needs.urge, 0);
        }
    }
}

/// A mixed tank of breeders in a few species, seeded, with an urge in each.
fn mix(seed: u64) -> (World, Vec<CreatureId>) {
    let mut world = tank(seed);
    let mut ids = vec![];
    for (i, name) in ["guppy", "neon_tetra", "betta", "honey_gourami", "angelfish"]
        .into_iter()
        .enumerate()
    {
        let x = 20 + 40 * i64::try_from(i).unwrap();
        for (dx, female) in [(0, false), (12, true), (24, false)] {
            let id = add(&mut world, name, x + dx, female);
            world.creature_mut(id).unwrap().rest = 0;
            world.creature_mut(id).unwrap().needs.urge = 60;
            ids.push(id);
        }
    }
    world.set_creature_cap(40);
    (world, ids)
}

#[test]
fn the_urge_and_a_courtship_survive_a_save_and_replay_the_same() {
    let (mut world, ids) = mix(12);
    let mut courted = false;
    for _ in 0..30 * TPS {
        feed(&mut world, &ids);
        world.tick();
        courted |= ids.iter().any(|&id| courting(&world, id));
    }
    assert!(courted, "somebody courts");
    // Hold a snapshot with a creature courting.
    while !ids.iter().any(|&id| courting(&world, id)) {
        feed(&mut world, &ids);
        world.tick();
    }
    let who = *ids.iter().find(|&&id| courting(&world, id)).unwrap();
    let snapshot = world.to_v24();
    let at = |id: CreatureId| world.creatures().iter().position(|c| c.id() == id).unwrap();
    // Court is a wander with a bit in the Space byte, and the urge rides in
    // the slot reserved for it.
    let saved = &snapshot.needs[at(who)];
    assert_eq!(saved.action & 7, Action::Wander as u8);
    assert_eq!(saved.observations[6] & COURTING_BIT, COURTING_BIT);
    assert_eq!(saved.observations[6] & ROAMING_BIT, 0);
    assert_eq!(saved.observations[4], urge(&world, who));
    assert!(saved.observations[4] > 0);
    let bytes = save::encode(&world);
    let mut loaded = save::decode(&bytes, world.materials().clone()).unwrap();
    assert_eq!(loaded.state_hash(), world.state_hash());
    assert_eq!(save::encode(&loaded), bytes);
    assert_eq!(state(&loaded, who), state(&world, who));
    assert_eq!(bar(&loaded, who), bar(&world, who));
    let tick = world.tick;
    for step in 0..1200 {
        feed(&mut world, &ids);
        feed(&mut loaded, &ids);
        world.tick();
        loaded.tick();
        assert_eq!(loaded.state_hash(), world.state_hash(), "loaded, {step}");
    }
    // The same seed from the start does the same.
    let (mut replay, replay_ids) = mix(12);
    while replay.tick < tick + 1200 {
        feed(&mut replay, &replay_ids);
        replay.tick();
    }
    assert_eq!(replay.state_hash(), world.state_hash());
}

/// A planted Nature tank with a pair each of guppies, tetras, gouramis and
/// corydoras, fed and ready to breed, at `ratio` times real life time.
fn nature_pairs(ratio: f32) -> (World, Vec<CreatureId>) {
    let mut world = NewTankConfig {
        world: WorldConfig {
            width: 240,
            height: 120,
            seed: 31,
            water_level: 0.95,
        },
        preset: TankPreset::Nature,
        population_cap: 40,
        time_ratio: ratio,
        ..NewTankConfig::default()
    }
    .build()
    .unwrap();
    let mut ids = vec![];
    for (i, name) in ["guppy", "neon_tetra", "honey_gourami", "corydoras"]
        .into_iter()
        .enumerate()
    {
        let x = 30 + 45 * i64::try_from(i).unwrap();
        for (dx, female) in [(0, false), (10, true)] {
            // The scape takes some places; a pair goes in the first free ones.
            let species = world.species().id(name).unwrap();
            let y = row_of(&world, name);
            let traits = Traits {
                female: Some(female),
                ..Traits::default()
            };
            let id = (0..200)
                .step_by(5)
                .find_map(|shift| {
                    world
                        .add_creature_with_traits(species, x + dx + shift, y, traits)
                        .ok()
                })
                .unwrap();
            world.creature_mut(id).unwrap().rest = 0;
            ids.push(id);
        }
    }
    (world, ids)
}

/// A world loaded from a save has no snapshot of mates yet, and the first
/// tick after must build the urge from the same one a world that was never
/// saved does: saving and loading at every tick of a long run, in breeders
/// whose urges keep crossing points, never changes what happens.
#[test]
fn a_world_saved_and_loaded_at_every_tick_matches_one_that_never_was() {
    for (ratio, ticks) in [(1.0, 400), (100.0, 200)] {
        let (mut world, ids) = nature_pairs(ratio);
        let materials = world.materials().clone();
        for step in 0..ticks {
            feed(&mut world, &ids);
            let mut loaded = save::decode(&save::encode(&world), materials.clone()).unwrap();
            world.tick();
            loaded.tick();
            assert_eq!(
                loaded.state_hash(),
                world.state_hash(),
                "ratio {ratio}, tick {step}"
            );
        }
        // The run did cross points: somebody has an urge.
        assert!(
            ids.iter()
                .any(|&id| urge(&world, id) > 0 || courting(&world, id))
        );
    }
}

#[test]
fn only_a_species_that_weighs_breeding_can_save_its_urge_and_it_must_be_in_order() {
    let mut world = tank(13);
    let guppy = add(&mut world, "guppy", 60, false);
    let crab_species = world.species().id("home_owning_crab").unwrap();
    let crab = world.add_creature(crab_species, 40, 90).unwrap();
    world.tick();
    let materials = world.materials().clone();
    let snapshot = world.to_v24();
    let at = |id: CreatureId| world.creatures().iter().position(|c| c.id() == id).unwrap();
    let load = |change: &dyn Fn(&mut NeedState), id: CreatureId| {
        let mut bad = snapshot.clone();
        change(&mut bad.needs[at(id)]);
        World::from_v24(bad, materials.clone())
    };
    assert!(load(&|_| {}, guppy).is_ok());
    assert!(load(&|s| s.observations[4] = 100, guppy).is_ok());
    assert!(load(&|s| s.observations[4] = 101, guppy).is_err());
    assert!(load(&|s| s.observations[4] = 1, crab).is_err());
    // A court is a wander with its bit and nothing else; not given up and
    // being underway; not also a roam; and not for a species without it.
    let courting = |s: &mut NeedState| {
        (s.action, s.remaining) = (Action::Wander as u8, 5);
        s.observations[6] = COURTING_BIT;
    };
    assert!(load(&courting, guppy).is_ok());
    assert!(load(&courting, crab).is_err());
    assert!(load(&|s| s.observations[6] = COURTING_BIT, guppy).is_err());
    assert!(
        load(
            &|s| {
                courting(s);
                s.observations[6] |= GAVE_UP_COURT_BIT;
            },
            guppy
        )
        .is_err()
    );
    assert!(
        load(
            &|s| {
                courting(s);
                s.observations[6] |= ROAMING_BIT;
            },
            guppy
        )
        .is_err()
    );
    // Given up, the court is no longer underway; and only a breeder can.
    assert!(load(&|s| s.observations[6] = GAVE_UP_COURT_BIT, guppy).is_ok());
    assert!(load(&|s| s.observations[6] = GAVE_UP_COURT_BIT, crab).is_err());
    assert!(load(&|s| s.observations[6] = 16, guppy).is_err());
}

/// What a run of a mixed breeding tank brought: the most creatures and
/// clutches it held, the broods begun (a livebearer conceiving or an egg
/// layer laying), and whether any female began broods faster than her rest
/// lets her.
struct Run {
    most: usize,
    clutches: usize,
    broods: usize,
    too_soon: bool,
}

fn run(need: bool, ratio: u16, ticks: u64) -> Run {
    let (mut world, ids) = mix(14);
    if !need {
        drop_need(&mut world);
    }
    world.set_time_ratio(f32::from(ratio));
    let mut out = Run {
        most: 0,
        clutches: 0,
        broods: 0,
        too_soon: false,
    };
    // For each founder: carrying and rest as they were, and the broods.
    let mut seen: std::collections::BTreeMap<CreatureId, (u32, u32, u64)> =
        ids.iter().map(|&id| (id, (0, 0, 0))).collect();
    for _ in 0..ticks {
        for id in world
            .creatures()
            .iter()
            .map(Creature::id)
            .collect::<Vec<_>>()
        {
            world.creature_mut(id).unwrap().satiety = FULL;
            world.set_creature_energy(id, ENERGY_RESERVE);
        }
        world.tick();
        out.most = out.most.max(world.creatures().len());
        out.clutches = out.clutches.max(world.clutches().len());
        for c in world.creatures() {
            let Some(before) = seen.get_mut(&c.id()) else {
                continue;
            };
            let eggs = world.kind(c.species()).unwrap().breeding.unwrap().eggs;
            // A brood begins when a livebearer's carrying rises from nothing
            // or an egg layer's rest jumps back up.
            let began = c.female
                && if eggs {
                    c.rest > before.1 + 1
                } else {
                    c.carrying > 0 && before.0 == 0
                };
            before.2 += u64::from(began);
            out.broods += usize::from(began);
            before.0 = c.carrying;
            before.1 = c.rest;
        }
    }
    // A female begins a brood at most once in a rest (and one more for the
    // first, which hadn't a rest to wait out).
    let life = ticks * u64::from(ratio);
    // (A founder that died is no longer a mother: at the fastest ratio a
    // fish kept from the surface a while suffocates, and a gourami in an
    // angelfish's claim now sometimes is.)
    out.too_soon = ids.iter().any(|&id| {
        let Some(c) = world.creature(id) else {
            return false;
        };
        let rest = u64::from(world.kind(c.species()).unwrap().breeding.unwrap().rest);
        seen[&id].2 > life / rest + 1
    });
    out
}

#[test]
fn breeding_over_a_long_mixed_run_stays_within_the_limits_and_is_not_runaway() {
    // Fifty-odd life days at the fastest time ratio.
    let ticks = 4 * 60 * TPS;
    let with = run(true, 100, ticks);
    let without = run(false, 100, ticks);
    for (name, r) in [("with", &with), ("without", &without)] {
        assert!(r.most <= 40, "{name}: {} creatures", r.most);
        assert!(r.clutches <= crate::MAX_CLUTCHES, "{name}");
        assert!(!r.too_soon, "{name}: bred inside a rest");
        assert!(r.broods > 0, "{name}: no broods");
    }
    // The need moves a brood by minutes of a rest of days: it can't breed
    // more than a brood or two more per female.
    let females = 5;
    assert!(
        with.broods <= without.broods + females * 2,
        "{} broods against {}",
        with.broods,
        without.broods
    );
    assert!(with.most <= without.most + females * 8);
}

/// What a courting creature does about a mate that stays where it is: a
/// male of `name`, `gap` cells from a ready female, steered by its own
/// court targets (stepping as the world would, without the rest of a tick)
/// for `seconds`. Its places, with how each step went, are one a tick.
struct Courtship {
    mate: (i32, i32),
    reach: i64,
    cruise: i64,
    start: (i32, i32),
    looks: Vec<(i32, i32, Move)>,
}

fn court_beside_a_mate(name: &str, seed: u64, seconds: u64, gap: i32) -> Courtship {
    let (mut world, male, female) = breeders(name, seed, 0);
    // She stands where she is: the one mate he knows of.
    world.creature_mut(female).unwrap().x += 30 * ONE;
    note_mates(&mut world);
    let at = {
        let f = world.creature(female).unwrap();
        (f.x, f.y)
    };
    let mut c = world.creature(male).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    let reach = court_reach(&k);
    // He starts a little way off along the floor of the zone he swims in
    // or walks on, the way a courtship would find him, and is fed and eager.
    c.x = at.0 - gap * ONE;
    c.y = at.1;
    c.satiety = FULL;
    c.needs.urge = 100;
    c.needs.action = Action::Court;
    (c.tx, c.ty) = at;
    let start = (c.x, c.y);
    let mut looks = Vec::new();
    // A courtship underway, at a tick in its window; the mate is looked for
    // again at every look.
    for t in 0..seconds * TPS {
        world.tick = 3 * COURT_CYCLE + t;
        let target = world.court_target(&k, &mut c);
        let moved = world.step_toward(&k, &mut c, target.into(), true, false);
        looks.push((c.x, c.y, moved));
    }
    Courtship {
        mate: at,
        reach,
        cruise: i64::from(k.cruise),
        start,
        looks,
    }
}

/// How many ticks `seconds` are, as an index.
fn ticks(seconds: u64) -> usize {
    usize::try_from(seconds * TPS).unwrap()
}

/// The sector (of 16, from the right clockwise on the screen) a creature is
/// in round its mate, the way the orbit sees it: the flattened ellipse
/// stretched back to a circle.
fn sector(mate: (i32, i32), x: i32, y: i32) -> usize {
    let (dx, dy) = (f64::from(x - mate.0), f64::from(2 * (y - mate.1)));
    let turn = dy.atan2(dx).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let sector = (turn * 16.0).round() as usize % 16;
    sector
}

#[test]
fn a_courting_swimmer_circles_its_mate_and_does_not_park() {
    for name in [
        "guppy",
        "angelfish",
        "betta",
        "neon_tetra",
        "common_goldfish",
        "harlequin_rasbora",
        "pea_puffer",
        "honey_gourami",
    ] {
        let run = court_beside_a_mate(name, 5, 150, 3);
        let reach = run.reach;
        // After a few seconds in, it keeps within reach (so the courtship
        // goes on easing the urge) and never in its mate's place.
        let settled = &run.looks[ticks(10)..];
        let (mut sectors, mut travelled) = ([false; 16], 0);
        let mut last = (run.start.0, run.start.1);
        let mut closest = i64::MAX;
        for &(x, y, moved) in settled {
            let d = dist(x - run.mate.0, y - run.mate.1);
            assert!(d <= reach, "{name}: {d} from its mate, reach {reach}");
            closest = closest.min(d);
            assert_ne!(moved, Move::Blocked, "{name}");
            sectors[sector(run.mate, x, y)] = true;
            travelled += dist(x - last.0, y - last.1);
            last = (x, y);
        }
        let seen = sectors.iter().filter(|&&s| s).count();
        if seen < 12 {
            eprintln!(
                "{name} {:?} mate {:?} reach {}",
                settled
                    .iter()
                    .step_by(100)
                    .map(|l| (l.0, l.1))
                    .collect::<Vec<_>>(),
                run.mate,
                run.reach
            );
        }
        assert!(seen >= 12, "{name}: only {seen} of 16 sectors");
        // Not parked: it keeps swimming, over a body's width from its mate.
        let cruise = run.cruise;
        assert!(
            travelled >= cruise / 4 * i64::try_from(settled.len()).unwrap(),
            "{name}: moved {travelled} in {} ticks",
            settled.len()
        );
        assert!(
            closest >= i64::from(ONE) * 2,
            "{name}: {closest} from its mate"
        );
    }
}

#[test]
fn a_courting_walker_or_crawler_stays_on_its_bed_or_face_and_paces() {
    for name in ["corydoras", "kuhli_loach", "axolotl", "cherry_shrimp"] {
        let run = court_beside_a_mate(name, 6, 120, 3);
        let _ = run.start;
        // On the bed throughout (it settles onto it, and a hop is a few
        // cells and back), never swimming above it, walking back and forth,
        // and not past its reach.
        let settled = &run.looks[ticks(10)..];
        let floor = settled.iter().map(|l| l.1).max().unwrap();
        let (mut lo, mut hi) = (i32::MAX, i32::MIN);
        for &(x, y, moved) in settled {
            // Reaching the end of a leg is no reason to give the courtship up.
            assert_ne!(moved, Move::Blocked, "{name}");
            assert!((floor - y) <= 4 * ONE, "{name}: {y} off {floor}");
            assert!(dist(x - run.mate.0, 0) <= run.reach, "{name}");
            (lo, hi) = (lo.min(x), hi.max(x));
        }
        assert!(
            hi - lo >= 2 * ONE,
            "{name}: paced {} cells",
            (hi - lo) / ONE
        );
    }
}

#[test]
fn a_courting_crawler_paces_along_its_face_beside_its_mate() {
    for name in ["otocinclus", "ramshorn_snail", "bristlenose_pleco"] {
        let (mut world, male, female) = breeders(name, 8, 0);
        world.creature_mut(female).unwrap().x += 100 * ONE;
        note_mates(&mut world);
        let at = {
            let herself = world.creature(female).unwrap();
            (herself.x, herself.y)
        };
        let mut c = world.creature(male).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        // It is on the bed beside her, foot down.
        (c.x, c.y, c.turn) = (at.0 - 3 * ONE, at.1, 0);
        (c.needs.action, c.tx, c.ty) = (Action::Court, at.0, at.1);
        let mut aims = Vec::new();
        for t in 0..120 * TPS {
            world.tick = 3 * COURT_CYCLE + t;
            let (x, y, speed) = world.court_target(&k, &mut c);
            // Along the bed it stands on, on its own side of her, and
            // within her reach but not on top of her.
            assert_eq!(y, at.1, "{name}");
            assert!(speed > 0, "{name}");
            assert!(x < at.0, "{name}: {x} against {}", at.0);
            assert!(dist(x - at.0, 0) <= court_reach(&k), "{name}");
            aims.push(x);
        }
        let (lo, hi) = (aims.iter().min().unwrap(), aims.iter().max().unwrap());
        assert!(
            hi - lo >= 2 * ONE,
            "{name}: aimed over {} cells",
            (hi - lo) / ONE
        );
    }
}

#[test]
fn a_courting_walker_in_a_running_tank_keeps_to_the_bed() {
    for name in ["corydoras", "kuhli_loach", "axolotl", "cherry_shrimp"] {
        let (mut world, male, female) = breeders(name, 9, 12);
        // No room for a brood: she stays a mate for the whole run.
        world.creatures.cap = 2;
        let mut ys = Vec::new();
        for t in 0..120 * TPS {
            feed(&mut world, &[male, female]);
            world.creature_mut(male).unwrap().needs.urge = 100;
            world.tick();
            // Past its settling onto the bed.
            if t >= 5 * TPS && courting(&world, male) {
                ys.push(world.creature(male).unwrap().y);
            }
        }
        let (lo, hi) = (ys.iter().min().unwrap(), ys.iter().max().unwrap());
        assert!(ys.len() > ticks(20), "{name}: courted {} ticks", ys.len());
        assert!(
            hi - lo <= 4 * ONE,
            "{name}: {} cells off the bed",
            (hi - lo) / ONE
        );
    }
}
