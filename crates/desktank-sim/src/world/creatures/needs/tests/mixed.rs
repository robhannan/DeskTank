//! A bounded work proxy for a tank at its creature cap (#437): the needs
//! model's searches (cover, roaming, courting, food) walk bodies through
//! `World::fits`, and the count of those calls per tick stays bounded
//! however the mix of species chooses. Wall time is measured by the
//! `mixed_at_cap` release benchmark, not in a test.
use super::*;
use crate::Brush;

const WIDTH: usize = 480;
const HEIGHT: usize = 270;
const BED: usize = 250;

/// A planted tank stocked with every species round and round to the cap.
fn capped_tank(seed: u64) -> World {
    let mut world = World::new(
        WorldConfig {
            width: WIDTH,
            height: HEIGHT,
            seed,
            water_level: 0.92,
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
    let plants: Vec<_> = world
        .plant_species()
        .iter()
        .map(|s| (s.id, s.default_propagule()))
        .collect();
    for (k, (species, propagule)) in plants.into_iter().enumerate() {
        let x = to_i64(20 + 28 * k) % 280;
        let _ = world.paint_plant(x, to_i64(BED) - 2, 2, species, propagule);
    }
    let species: Vec<_> = world.species().iter().map(|s| s.id).collect();
    let (mut column, mut tries) = (12, 0);
    while world.stock_count() < world.creature_cap() {
        tries += 1;
        assert!(tries < 3000, "room for the whole population");
        let kind = species[tries % species.len()];
        let (top, bottom) = world.zone_rows(kind).unwrap();
        let row = to_i64(usize::midpoint(top, bottom));
        let _ = world.add_creature(kind, column, row);
        column = (column + 37) % to_i64(WIDTH - 20) + 10;
    }
    world
}

/// The `fits` calls over `ticks` ticks of the tank.
fn fits_over(world: &mut World, ticks: u64) -> u64 {
    let before = FITS_CALLS.with(std::cell::Cell::get);
    for _ in 0..ticks {
        world.tick();
    }
    FITS_CALLS.with(std::cell::Cell::get) - before
}

/// The most `fits` calls per tick the capped tank may make. It makes about
/// 155 (153 to 161 over seeds 1 to 4, 60 creatures, 2.6 each: nearly all of
/// them the creatures' own movement), so this leaves a bit over twice that
/// for a different mix and still fails if a search starts running every
/// tick (a cover or roam search is dozens of calls a creature).
const MOST_FITS_PER_TICK: u64 = 400;

#[test]
fn a_tank_at_the_cap_does_bounded_search_work_per_tick() {
    for seed in [1, 2] {
        let mut world = capped_tank(seed);
        assert_eq!(world.stock_count(), world.creature_cap());
        // Settle in, then take a window of a minute of world time.
        fits_over(&mut world, 400);
        let ticks = 1200;
        let per_tick = fits_over(&mut world, ticks) / ticks;
        assert!(
            per_tick <= MOST_FITS_PER_TICK,
            "seed {seed}: {per_tick} fits calls per tick"
        );
        // And the tank is working, not asleep: it does make calls.
        assert!(per_tick > 50, "seed {seed}: {per_tick} fits calls per tick");
    }
}

/// The tank as it stands after a long quiet spell in which the breeders
/// have built their urge and the crabs have wandered off: every adult that
/// weighs Breeding is fed, with a high urge and (a female) ready to breed,
/// and every home owning crab has a home 40 cells off and a high away
/// pressure, so courting and the walk home happen in the first minutes
/// instead of after half an hour of world time.
fn seeded_tank(seed: u64) -> World {
    let mut world = capped_tank(seed);
    let ids: Vec<_> = world.creatures().iter().map(Creature::id).collect();
    for id in ids {
        let creature = world.creature(id).unwrap().clone();
        let kind = world.grown_kind(&creature).unwrap();
        let weights = kind.needs;
        let creature = world.creature_mut(id).unwrap();
        creature.satiety = FULL;
        if weights.is_some_and(|w| w.breeding > 0) {
            creature.rest = 0;
            creature.needs.urge = 90;
        }
        if weights.is_some_and(|w| w.home > 0) {
            let column = (creature.x >> 8).clamp(60, to_i64(WIDTH - 60).try_into().unwrap());
            let home = if column > to_i64(WIDTH / 2).try_into().unwrap() {
                column - 40
            } else {
                column + 40
            };
            creature.home = Some((u32::try_from(home).unwrap(), u32::try_from(BED).unwrap()));
            creature.needs.home = 80;
        }
    }
    world
}

/// How many ticks of a window each action is chosen by anybody.
fn actions_over(world: &mut World, ticks: u64) -> std::collections::BTreeMap<String, u64> {
    let mut seen = std::collections::BTreeMap::new();
    for _ in 0..ticks {
        world.tick();
        for c in world.creatures() {
            *seen.entry(format!("{:?}", c.needs.action)).or_insert(0) += 1;
        }
    }
    seen
}

/// The window the replay check covers, in ticks: long enough for pairs to
/// come together and crabs to walk home.
const WINDOW: u64 = 300;
/// The window the save and load check covers, saving and loading at every
/// tick of it (each is a few dozen milliseconds in a debug build).
const SAVE_WINDOW: u64 = 150;

/// Asserts that the tank courted and walked home during the window, so the
/// checks over it cover those actions and their saved state (the courting
/// bit, the snapshot of mates, the home pressure and the walk's patience).
fn assert_courted_and_walked_home(seen: &std::collections::BTreeMap<String, u64>) {
    for action in ["Court", "ReturnHome"] {
        assert!(
            seen.get(action).copied().unwrap_or(0) > 0,
            "nobody chose {action}: {seen:?}"
        );
    }
}

#[test]
fn a_seeded_mixed_tank_courts_and_walks_home_and_replays_identically() {
    for seed in [21, 33] {
        let (mut a, mut b) = (seeded_tank(seed), seeded_tank(seed));
        assert_eq!(a.state_hash(), b.state_hash());
        let seen = actions_over(&mut a, WINDOW);
        assert_courted_and_walked_home(&seen);
        actions_over(&mut b, WINDOW);
        assert_eq!(a.state_hash(), b.state_hash(), "seed {seed}");
        assert_eq!(save::encode(&a), save::encode(&b), "seed {seed}");
        // Another seed goes elsewhere.
        let mut other = seeded_tank(seed + 1);
        actions_over(&mut other, WINDOW);
        assert_ne!(other.state_hash(), a.state_hash());
    }
}

/// A world loaded from a save has no snapshot of mates, so the first tick
/// after must build the urges from the same one a world that was never saved
/// does: saving and loading at every tick of a window in which the tank
/// courts and walks home never changes what happens.
#[test]
fn a_seeded_mixed_tank_saved_and_loaded_at_every_tick_matches_one_that_never_was() {
    let materials = MaterialTable::builtin().unwrap();
    for seed in [21, 33] {
        let mut world = seeded_tank(seed);
        let mut seen = std::collections::BTreeMap::new();
        for step in 0..SAVE_WINDOW {
            let mut loaded = save::decode(&save::encode(&world), materials.clone()).unwrap();
            assert_eq!(
                loaded.state_hash(),
                world.state_hash(),
                "seed {seed}, {step}"
            );
            world.tick();
            loaded.tick();
            assert_eq!(
                loaded.state_hash(),
                world.state_hash(),
                "seed {seed}, tick {step} after a load"
            );
            for c in world.creatures() {
                *seen.entry(format!("{:?}", c.needs.action)).or_insert(0) += 1;
            }
        }
        assert_courted_and_walked_home(&seen);
    }
}
