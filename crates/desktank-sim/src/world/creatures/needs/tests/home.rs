use super::super::super::centre_of;
use super::super::super::habits::{HOME_FORAGE, HOME_RANGE};
use super::super::super::pursuit::SENSE_EVERY;
use super::*;
use crate::rng::chunk_stream;
use crate::{Brush, Rect, TICKS_PER_SECOND};

const WIDTH: usize = 200;
const HEIGHT: usize = 96;
/// The top row of the aquasoil bed.
const BED: usize = 86;
/// The column a crab's home is claimed at, and a row that sits a crab on the bed.
const HOME: u32 = 100;
const ON_BED: i64 = 82;

/// A tank with a bed, and a home owning crab standing at `x` on it.
fn crab_tank(seed: u64, x: i64) -> (World, CreatureId) {
    let mut world = World::new(
        WorldConfig {
            width: WIDTH,
            height: HEIGHT,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let soil = world.materials().id("aquasoil").unwrap();
    world
        .fill_rect(
            Rect {
                x0: 0,
                y0: BED,
                x1: WIDTH,
                y1: HEIGHT,
            },
            soil,
            Brush::Replace,
        )
        .unwrap();
    world.set_easy_mode(true);
    let species = world.species().id("home_owning_crab").unwrap();
    let id = world.add_creature(species, x, ON_BED).unwrap();
    (world, id)
}

/// The crab with its home claimed, as it would after a half minute.
fn homed_tank(seed: u64, x: i64) -> (World, CreatureId) {
    let (mut world, id) = crab_tank(seed, x);
    world.creature_mut(id).unwrap().home = Some((HOME, u32::try_from(BED).unwrap()));
    (world, id)
}

fn home_reading(world: &World, id: CreatureId) -> u8 {
    world
        .creature_card(id)
        .unwrap()
        .needs
        .iter()
        .find(|r| r.need == Need::Home)
        .unwrap()
        .satisfaction
}

fn labels(world: &World, id: CreatureId) -> Vec<&'static str> {
    world
        .creature_card(id)
        .unwrap()
        .needs
        .iter()
        .map(|r| r.need.label())
        .collect()
}

/// A decision for the crab as it is, with a fed or starving appetite, a
/// `pressure` of away time and food `distance` cells to its left (none if
/// `None`), by creature id `seed_id` (so by its own quirks).
fn choose(
    world: &World,
    id: CreatureId,
    (x, pressure, satiety): (i64, u8, u16),
    food_distance: Option<i32>,
    seed_id: u32,
) -> Action {
    let mut c = world.creature(id).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    c.id = CreatureId(seed_id);
    c.x = centre_of(x);
    c.satiety = satiety;
    c.needs.home = pressure;
    let food = food_distance.map(|d| (c.x - d * ONE, c.y, k.top));
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    world.choose_need_action(&k, &mut c, food, None, None, &mut rng)
}

#[test]
fn the_crab_weighs_hunger_and_home_but_not_shelter() {
    let (world, id) = crab_tank(1, 100);
    let weights = world
        .kind(world.creature(id).unwrap().species)
        .unwrap()
        .needs;
    let weights = weights.unwrap();
    assert!(weights.hunger > 0 && weights.home > 0);
    assert_eq!((weights.shelter, weights.social), (0, 0));
    assert_eq!((weights.territory, weights.air), (0, 0));
    assert_eq!(labels(&world, id), ["Hunger", "Home"]);
}

#[test]
fn away_from_home_the_crab_heads_back_unless_food_is_near_enough() {
    let (world, id) = homed_tank(2, 100);
    let span = (
        i64::from(HOME) - HOME_RANGE,
        i64::from(HOME) + HOME_RANGE + 1,
    );
    let (inside, outside) = (span.0 + 2, span.1 + 5);
    let (fed, starving) = (FULL, 0);
    // (where it is, how long away, how fed), then food or none, and what it
    // does, for every individual.
    for (case, state, food, expect) in [
        (
            "away and fed, no food",
            (outside, 60, fed),
            None,
            Action::ReturnHome,
        ),
        (
            "away and fed, food beside it",
            (outside, 60, fed),
            Some(2),
            Action::ReturnHome,
        ),
        (
            "away and starving, food beside it",
            (outside, 60, starving),
            Some(2),
            Action::Forage,
        ),
        (
            "away and starving, no food",
            (outside, 60, starving),
            None,
            Action::ReturnHome,
        ),
        (
            "at home and starving, food beside it",
            (inside, 0, starving),
            Some(2),
            Action::Forage,
        ),
    ] {
        for seed_id in 16..48 {
            assert_eq!(
                choose(&world, id, state, food, seed_id),
                expect,
                "{case}, id {seed_id}"
            );
        }
    }
    // At home nothing sends it back, however stale the observation: the
    // look at where it is takes the pressure off.
    for seed_id in 16..48 {
        for (state, food) in [
            ((inside, 80, fed), None),
            ((inside, 80, starving), None),
            ((inside, 80, fed), Some(2)),
        ] {
            assert_ne!(
                choose(&world, id, state, food, seed_id),
                Action::ReturnHome,
                "id {seed_id}"
            );
        }
    }
    // A short trip costs nothing: below the tolerance it just wanders home.
    for seed_id in 16..48 {
        assert_ne!(
            choose(&world, id, (outside, 10, fed), None, seed_id),
            Action::ReturnHome
        );
    }
}

#[test]
fn a_crab_without_a_home_has_nothing_to_return_to() {
    let (world, id) = crab_tank(3, 160);
    assert_eq!(world.creature(id).unwrap().home(), None);
    for seed_id in 16..48 {
        for food in [None, Some(2)] {
            assert_ne!(
                choose(&world, id, (190, 100, FULL), food, seed_id),
                Action::ReturnHome
            );
        }
    }
}

#[test]
fn individuals_differ_where_food_and_home_are_worth_the_same() {
    let (world, id) = homed_tank(4, 100);
    let outside = i64::from(HOME) + HOME_RANGE + 6;
    let count = |state: (i64, u8, u16), distance: i32| {
        let choices: Vec<_> = (16..48)
            .map(|seed_id| choose(&world, id, state, Some(distance), seed_id))
            .collect();
        let forage = choices.iter().filter(|&&a| a == Action::Forage).count();
        let home = choices.iter().filter(|&&a| a == Action::ReturnHome).count();
        (forage, home)
    };
    assert_eq!(HOME_FORAGE, 24);
    // A starving crab whose Home is empty always eats food beside it, and
    // always heads home rather than go for food well beyond its forage
    // range. At 24 cells, where the two are worth about the same, some
    // do each.
    let (forage, home) = count((outside, 100, 0), 2);
    assert_eq!((forage, home), (32, 0));
    let (forage, home) = count((outside, 100, 0), 24);
    assert!(forage > 0 && home > 0, "{forage} forage, {home} home");
    let (forage, home) = count((outside, 100, 0), 90);
    assert_eq!((forage, home), (0, 32));
    // With only half of Home gone it is foraging that wins at 24 cells.
    let (forage, home) = count((outside, 50, 0), 24);
    assert_eq!((forage, home), (32, 0));
    // A crab that has just eaten one bite wants more far less than it
    // wants to be home, once a good part of Home is gone.
    let (forage, home) = count((outside, 60, FULL / 4), 2);
    assert_eq!((forage, home), (0, 32));
}

#[test]
fn the_bar_falls_outside_the_span_and_recovers_inside_it() {
    let (mut world, id) = homed_tank(5, 100);
    let k = world.grown_kind(world.creature(id).unwrap()).unwrap();
    // A look at its own tick: observe once outside, and once inside.
    let look = |world: &mut World, x: i64| {
        let mut c = world.creature(id).unwrap().clone();
        c.x = centre_of(x);
        while !(world.tick + u64::from(c.id.0)).is_multiple_of(SENSE_EVERY) {
            world.tick += 1;
        }
        world.observe_home(&k, &mut c);
        world.creature_mut(id).unwrap().needs.home = c.needs.home;
        world.tick += 1;
    };
    let edge = i64::from(HOME) + HOME_RANGE;
    // Inside the span, even at its edge, nothing builds.
    for x in [i64::from(HOME), edge] {
        look(&mut world, x);
        assert_eq!(home_reading(&world, id), 100, "{x}");
    }
    // One column past it, every look takes a few points...
    let mut seen = Vec::new();
    for _ in 0..4 {
        look(&mut world, edge + 1);
        seen.push(home_reading(&world, id));
    }
    assert_eq!(seen, [96, 92, 88, 84]);
    // ...up to an empty bar...
    for _ in 0..40 {
        look(&mut world, edge + 20);
    }
    assert_eq!(home_reading(&world, id), 0);
    // ...and back home it refills faster than it fell.
    let mut seen = Vec::new();
    for _ in 0..13 {
        look(&mut world, i64::from(HOME));
        seen.push(home_reading(&world, id));
    }
    assert_eq!(seen[..3], [8, 16, 24]);
    assert_eq!(seen[12], 100);
}

#[test]
fn a_new_crab_is_comfortable_before_it_has_a_home() {
    let (mut world, id) = crab_tank(6, 100);
    // Nothing to be away from yet: the bar is full, so Inspect shows it
    // comfortable and the card keeps the same bars when the home is claimed.
    assert_eq!(labels(&world, id), ["Hunger", "Home"]);
    let reading = |world: &World| {
        let card = world.creature_card(id).unwrap();
        card.needs
            .iter()
            .map(|r| r.satisfaction)
            .collect::<Vec<_>>()
    };
    assert_eq!(reading(&world), [75, 100]);
    let level = |world: &World| {
        let card = world.creature_card(id).unwrap();
        card.needs.iter().map(|r| r.level()).collect::<Vec<_>>()
    };
    assert_eq!(level(&world), [Comfortable, Comfortable]);
    // It stays so, however far it goes, until it has claimed a home.
    world.creature_mut(id).unwrap().satiety = FULL;
    for tick in 0..400 {
        world.tick();
        let c = world.creature(id).unwrap();
        if c.home().is_some() {
            break;
        }
        assert_eq!(home_reading(&world, id), 100, "tick {tick}");
        assert_ne!(c.needs.action, Action::ReturnHome);
    }
    assert!(world.creature(id).unwrap().home().is_some(), "claimed");
    assert_eq!(labels(&world, id), ["Hunger", "Home"]);
    assert_eq!(home_reading(&world, id), 100);
}

/// Where the crab is, in columns.
fn column(world: &World, id: CreatureId) -> i64 {
    i64::from(world.creature(id).unwrap().x >> 8)
}

#[test]
fn a_hungry_crab_leaves_home_for_food_and_goes_back_after() {
    for seed in [7, 8, 9] {
        let (mut world, id) = homed_tank(seed, 100);
        world.creature_mut(id).unwrap().satiety = 0;
        let flake = world.materials().id("flake_food").unwrap();
        // One flake on the bed, 20 cells from home (well outside the span
        // of 12 either side, well within the 24 it forages).
        world.set_cell(HOME as usize + 20, BED - 1, flake).unwrap();
        let mut away = (0, 0);
        let mut lowest = 100;
        let mut went_home = None;
        let mut actions = Vec::new();
        for tick in 0..60 * TICKS_PER_SECOND {
            world.tick();
            let c = world.creature(id).unwrap();
            let col = column(&world, id);
            if (col - i64::from(HOME)).abs() > HOME_RANGE {
                away.0 = away.0.max(col - i64::from(HOME));
                away.1 = u64::from(tick);
            }
            lowest = lowest.min(home_reading(&world, id));
            if actions.last() != Some(&c.needs.action) {
                actions.push(c.needs.action);
            }
            // Eaten, and then back in the span with the bar refilled.
            if c.eaten() > 0
                && went_home.is_none()
                && (col - i64::from(HOME)).abs() <= HOME_RANGE
                && home_reading(&world, id) == 100
            {
                went_home = Some(tick);
            }
        }
        assert!(world.creature(id).unwrap().eaten() > 0, "seed {seed}: ate");
        assert!(
            away.0 > HOME_RANGE,
            "seed {seed}: left the span for the food ({away:?})"
        );
        assert!(lowest < 100, "seed {seed}: Home fell while away ({lowest})");
        assert!(
            went_home.is_some(),
            "seed {seed}: came back and settled ({actions:?})"
        );
        assert!(
            actions.contains(&Action::Forage) && actions.contains(&Action::ReturnHome),
            "seed {seed}: {actions:?}"
        );
        // And the crab is in no hurry to go out again.
        assert!((column(&world, id) - i64::from(HOME)).abs() <= HOME_RANGE);
    }
}

/// A crab at `start` with one flake `food` cells from home on the bed, at
/// `satiety_percent` fed: how many times it switches between foraging and
/// walking home, and the tick it first eats (if it does in a minute).
fn trip_for_food(seed: u64, start: i64, food: usize, satiety_percent: u16) -> (u32, Option<u32>) {
    let (mut world, id) = homed_tank(seed, start);
    world.creature_mut(id).unwrap().satiety = FULL / 100 * satiety_percent;
    let flake = world.materials().id("flake_food").unwrap();
    world
        .set_cell(HOME as usize + food, BED - 1, flake)
        .unwrap();
    let mut last = None;
    let mut flips = 0;
    for tick in 0..60 * TICKS_PER_SECOND {
        world.tick();
        let c = world.creature(id).unwrap();
        if c.eaten() > 0 {
            return (flips, Some(tick));
        }
        let action = c.needs.action;
        if matches!(action, Action::Forage | Action::ReturnHome) {
            if last.is_some_and(|l| l != action) {
                flips += 1;
            }
            last = Some(action);
        }
    }
    (flips, None)
}

#[test]
fn food_just_past_the_span_is_walked_to_not_paced_before() {
    // Food 18 to 24 cells from home, which it forages for (`HOME_FORAGE`),
    // with the span's edge at 12: the walk home must not end at the edge
    // only for the crab to turn round and pace there.
    const { assert!(HOME_FORAGE >= 24 && HOME_RANGE < 18) };
    let mut paced = Vec::new();
    for seed in [21, 22, 23] {
        for satiety in [40, 55, 74] {
            for food in [18, 21, 24] {
                let (flips, ate) = trip_for_food(seed, 108, food, satiety);
                let ate = ate.unwrap_or(u32::MAX);
                // A trip out and back or two at most, and no slower to the
                // food than a crab with no need for home (about tick 311).
                if flips > 4 || ate > 450 {
                    paced.push((seed, satiety, food, flips, ate));
                }
            }
        }
    }
    assert!(
        paced.is_empty(),
        "paced (seed, fed %, food, flips, ate): {paced:?}"
    );
}

#[test]
fn inspect_follows_the_crab_out_and_back() {
    let (mut world, id) = homed_tank(10, 100);
    world.creature_mut(id).unwrap().satiety = FULL;
    assert_eq!(labels(&world, id), ["Hunger", "Home"]);
    assert_eq!(home_reading(&world, id), 100);
    // Put just outside the span, it falls as it walks back...
    let outside = i64::from(HOME) + HOME_RANGE + 8;
    assert!(world.move_creature(id, outside, ON_BED));
    world.release_creature(id);
    let mut readings = vec![home_reading(&world, id)];
    let mut returned = None;
    for tick in 0..30 * TICKS_PER_SECOND {
        world.creature_mut(id).unwrap().satiety = FULL;
        world.tick();
        readings.push(home_reading(&world, id));
        if returned.is_none() && column(&world, id) <= i64::from(HOME) + HOME_RANGE {
            returned = Some(tick);
        }
    }
    let lowest = *readings.iter().min().unwrap();
    assert!(lowest < 85, "fell to {lowest}");
    let returned = returned.expect("walked back into the span");
    // It stops falling once back and then recovers to full.
    let back = usize::try_from(returned).unwrap();
    assert!(
        readings[back..].windows(2).all(|w| w[1] >= w[0]),
        "{readings:?}"
    );
    assert_eq!(*readings.last().unwrap(), 100);
    assert!(readings.iter().position(|&r| r == lowest).unwrap() <= back + 20);
    assert_eq!(labels(&world, id), ["Hunger", "Home"]);
}

#[test]
fn the_home_state_round_trips_and_replays() {
    let build = || {
        // Out past the span, with a flake a few cells further on.
        let (mut world, id) = homed_tank(11, 122);
        let flake = world.materials().id("flake_food").unwrap();
        world.set_cell(128, BED - 1, flake).unwrap();
        let c = world.creature_mut(id).unwrap();
        c.satiety = 0;
        c.needs.home = 63;
        (world, id)
    };
    let run = |world: &mut World, ticks: u64| {
        for _ in 0..ticks {
            world.tick();
        }
    };
    let (mut world, id) = build();
    run(&mut world, 30);
    assert!(state(&world, id).home > 0, "a non-zero observation");
    assert!(world.to_v24().needs.iter().any(|n| n.observations[5] > 0));
    let bytes = save::encode(&world);
    let mut loaded = save::decode(&bytes, world.materials().clone()).unwrap();
    assert_eq!(loaded.state_hash(), world.state_hash());
    assert_eq!(save::encode(&loaded), bytes);
    assert_eq!(state(&loaded, id), state(&world, id));
    assert_eq!(home_reading(&loaded, id), home_reading(&world, id));
    let (mut replay, _) = build();
    run(&mut replay, 30);
    assert_eq!(replay.state_hash(), world.state_hash());
    let mut seen = std::collections::BTreeSet::new();
    for tick in 0..900 {
        world.tick();
        loaded.tick();
        replay.tick();
        seen.insert(state(&world, id).action as u8);
        assert_eq!(loaded.state_hash(), world.state_hash(), "loaded, {tick}");
        assert_eq!(replay.state_hash(), world.state_hash(), "replay, {tick}");
    }
    assert!(seen.contains(&(Action::ReturnHome as u8)), "{seen:?}");
}

#[test]
fn only_a_crab_with_a_home_can_save_a_home_observation() {
    let (mut world, owner) = homed_tank(12, 100);
    let homeless = world
        .add_creature(world.species().id("home_owning_crab").unwrap(), 40, ON_BED)
        .unwrap();
    let tetra = world
        .add_creature(world.species().id("neon_tetra").unwrap(), 60, 30)
        .unwrap();
    let materials = world.materials().clone();
    let snapshot = world.to_v24();
    let at = |id: CreatureId| world.creatures().iter().position(|c| c.id() == id).unwrap();
    let load = |change: &dyn Fn(&mut NeedState), id: CreatureId| {
        let mut bad = snapshot.clone();
        change(&mut bad.needs[at(id)]);
        World::from_v24(bad, materials.clone())
    };
    let pressure = |value: u8| move |s: &mut NeedState| s.observations[5] = value;
    let walking = |s: &mut NeedState| (s.action, s.remaining) = (7, 5);
    // A crab with a home keeps one, up to a whole percent.
    assert!(load(&pressure(63), owner).is_ok());
    assert!(load(&pressure(100), owner).is_ok());
    assert!(load(&pressure(101), owner).is_err());
    assert!(load(&walking, owner).is_ok());
    // One that hasn't claimed one has nothing to be away from, and neither
    // has a species without the need.
    assert!(load(&pressure(1), homeless).is_err());
    assert!(load(&walking, homeless).is_err());
    assert!(load(&pressure(1), tetra).is_err());
    assert!(load(&walking, tetra).is_err());
    // The Breeding and Space slots stay reserved.
    let reserved = |slot: usize| move |s: &mut NeedState| s.observations[slot] = 1;
    assert!(load(&reserved(4), owner).is_err());
    assert!(load(&reserved(6), owner).is_err());
}

#[test]
fn a_home_weight_needs_a_home_carpet() {
    let materials = MaterialTable::builtin().unwrap();
    let load = |source: &str| crate::SpeciesTable::from_toml_sources(&[source], &materials);
    let crab = include_str!("../../../../../../../assets/species/home_owning_crab.toml");
    let tetra = include_str!("../../../../../../../assets/species/neon_tetra.toml");
    assert!(load(crab).is_ok());
    // Home may be left out, and then the crab only forages.
    assert!(load(&crab.replace("home = 100", "")).is_ok());
    assert!(load(&crab.replace("home = 100", "home = 0")).is_ok());
    // Without somewhere to keep a carpet there is no home to be away from.
    assert!(load(&crab.replace("home_carpet = \"dwarf_hairgrass\"", "")).is_err());
    assert!(load(&tetra.replace("hunger = 180", "hunger = 180\nhome = 50")).is_err());
    // A needs table must still weight something.
    assert!(load(&crab.replace("hunger = 150", "hunger = 0")).is_err());
}

#[test]
fn a_crab_blocked_on_its_way_home_keeps_its_depth() {
    // The walk home is aimed at the home column, not at the wander target,
    // so a block redrew a target (and, every other draw, a band) for
    // nothing: each blocked tick sent the crab into the band behind and,
    // the draw after, back to the front, which a stepped bed makes a climb
    // and a drop again and again.
    let (mut world, id) = homed_tank(31, 140);
    let mut c = world.creature(id).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    let front = c.tz;
    c.needs.action = Action::ReturnHome;
    c.needs.home = 100;
    c.retarget = HOME_PATIENCE;
    for n in 0..200 {
        let mut rng = chunk_stream(world.seed, world.tick, 7 + n);
        world.blocked_steering(&k, &mut c, &mut rng);
        assert_eq!(c.tz, front, "block {n}: still heading for the same band");
        world.tick += 1;
    }
    // Wandering, a block still draws a new target and, at times, a band.
    c.needs.action = Action::Idle;
    let mut bands = std::collections::BTreeSet::new();
    for n in 0..200 {
        let mut rng = chunk_stream(world.seed, world.tick, 7 + n);
        world.blocked_steering(&k, &mut c, &mut rng);
        bands.insert(c.tz);
        world.tick += 1;
    }
    assert!(bands.len() > 1, "{bands:?}");
}

/// A crab at `x` with its home at the claimed column, a wall of rock between
/// them if there is a `wall` (32 cells wide, so in every band, from the
/// water's top to the bed), and its action and column every tick for
/// `seconds` (fed, so only Home asks anything of it).
fn walk_home_actions(wall: Option<usize>, x: i64, seconds: u64) -> Vec<(Action, i64)> {
    let (mut world, id) = homed_tank(41, x);
    if let Some(wall) = wall {
        // One band for every four cells of its width: 32 cells fill all eight.
        let rock = world.materials().id("rock").unwrap();
        world.set_build_band(Some(0));
        world
            .fill_rect(
                Rect {
                    x0: wall,
                    y0: 0,
                    x1: wall + 32,
                    y1: BED,
                },
                rock,
                Brush::Replace,
            )
            .unwrap();
        world.set_build_band(None);
    }
    (0..seconds * u64::from(TICKS_PER_SECOND))
        .map(|_| {
            world.creature_mut(id).unwrap().satiety = FULL;
            world.tick();
            (world.creature(id).unwrap().needs.action, column(&world, id))
        })
        .collect()
}

/// The ticks of each run of `action` in `actions`.
fn runs(actions: &[(Action, i64)], action: Action) -> Vec<usize> {
    actions
        .chunk_by(|a, b| (a.0 == action) == (b.0 == action))
        .filter(|run| run[0].0 == action)
        .map(<[_]>::len)
        .collect()
}

#[test]
fn a_crab_that_cannot_get_home_gives_the_walk_up_and_tries_again_later() {
    // A wall from the surface to the bed, between a crab and its home: no
    // band gets past it. It used to press against it, walking home, for as
    // long as it was away (the seed-1 mixed bed's crab, 27,000 ticks).
    let actions = walk_home_actions(Some(118), 160, 300);
    let second = usize::try_from(TICKS_PER_SECOND).unwrap();
    let walks = runs(&actions, Action::ReturnHome);
    let longest = walks.iter().max().copied().unwrap_or(0);
    // The longest walk is the patience for being blocked plus the walk to
    // the wall (the crab is 10 cells from it) and a look or two of slack.
    let patience = usize::try_from(HOME_PATIENCE).unwrap();
    assert!(
        longest <= patience + 10 * second,
        "walked home for {longest} ticks at a stretch: {walks:?}"
    );
    // It sets out again, a few times in five minutes, and in between wanders
    // and feeds (here, wanders: the bed is bare and it is fed) rather than
    // pressing on.
    assert!(walks.len() >= 3, "{walks:?}");
    let walking: usize = walks.iter().sum();
    assert!(
        walking * 2 < actions.len(),
        "walking home {walking} of {} ticks: {walks:?}",
        actions.len()
    );
    let elsewhere = actions
        .iter()
        .filter(|(a, _)| matches!(a, Action::Wander | Action::Idle | Action::Forage))
        .count();
    assert!(
        elsewhere * 2 > actions.len(),
        "wandering or foraging {elsewhere} of {} ticks",
        actions.len()
    );
}

#[test]
fn a_crab_a_long_way_from_a_reachable_home_walks_all_the_way_without_giving_up() {
    // The patience is for being blocked, not for the length of the walk:
    // a crab 80 cells away takes far longer than its patience and goes the
    // whole way in one walk.
    let actions = walk_home_actions(None, 190, 180);
    let walks = runs(&actions, Action::ReturnHome);
    let home = i64::from(HOME);
    let arrived = actions
        .iter()
        .position(|&(_, col)| (col - home).abs() <= HOME_RANGE)
        .expect("walked into the span");
    assert!(
        arrived > 3 * usize::try_from(HOME_PATIENCE).unwrap(),
        "arrived at tick {arrived}: not a long walk"
    );
    assert!(
        walks[0] >= arrived,
        "one walk to the span ({arrived} ticks), not {walks:?}"
    );
}

#[test]
fn giving_up_the_walk_home_is_saved_and_cleared_at_home() {
    let (world, id) = homed_tank(42, 150);
    let mut c = world.creature(id).unwrap().clone();
    c.needs.home = 60;
    c.needs.action = Action::ReturnHome;
    c.needs.remaining = 5;
    c.needs.give_up_home();
    assert!(c.needs.gave_up_home && c.needs.action == Action::Idle);
    let saved = c.needs.encode();
    assert_eq!(saved.observations[5], 0x3C | GAVE_UP_HOME_BIT);
    assert_eq!(State::decode(saved), Some(c.needs));
    // Only a crab with a home to give up on can have given up.
    let weights = world.kind(c.species).unwrap().needs;
    assert!(allowed(weights, true, false, true, c.needs));
    assert!(!allowed(weights, true, false, false, c.needs));
    // Inside its span it takes the walk up again at its next try (a decision).
    let k = world.grown_kind(&c).unwrap();
    c.x = centre_of(i64::from(HOME));
    let mut rng = chunk_stream(world.seed, world.tick, 5);
    world.choose_need_action(&k, &mut c, None, None, None, &mut rng);
    assert!(!c.needs.gave_up_home);
}

#[test]
fn a_crab_that_stops_walking_home_draws_a_fresh_wander_target_at_once() {
    let (mut world, crab) = homed_tank(3, 40);
    let c = world.creature_mut(crab).unwrap();
    // Walking home, with the walk's patience still running and the wander
    // target left over from before it.
    c.needs.action = Action::ReturnHome;
    c.retarget = HOME_PATIENCE - 5 * TICKS_PER_SECOND;
    c.tx = 190;
    // Deciding to wander instead wipes the countdown, so the next step
    // draws a target rather than steering to the old one for seconds.
    commit_home(c, Action::Wander);
    assert_eq!(c.retarget, 0);
    // Staying on the walk keeps the countdown.
    c.needs.action = Action::ReturnHome;
    c.retarget = 77;
    commit_home(c, Action::ReturnHome);
    assert_eq!(c.retarget, 77);
}
