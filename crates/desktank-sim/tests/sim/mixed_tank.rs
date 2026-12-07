//! Mixed-tank checks for the individual needs rollout (#437, acceptance
//! criterion 4): a planted tank at its population cap with every species in
//! it (the cheat-only ones and live food included) replays identically from
//! a seed, and a save taken mid-run carries on tick for tick exactly as the
//! uninterrupted run does, however often it is saved and loaded again. Every
//! need shows a bar here, but a tank this young is too early for the urge to
//! breed (it takes about half an hour of world time to build) or for a crab
//! to be far from its home: courting and the walk home, and their saved
//! state, are covered from a seeded tank in the crate's own tests
//! (`needs::tests::mixed`).
//!
//! Simulation cost at the cap is measured with a release benchmark
//! (`cargo bench -p desktank-sim -- mixed_at_cap`) and bounded by a work
//! proxy in the crate's own tests (`needs::tests::mixed`).
#![allow(clippy::cast_possible_wrap)]

use std::collections::BTreeSet;

use desktank_sim::save;
use desktank_sim::{
    Brush, DEFAULT_CREATURE_CAP, MaterialTable, Rect, TICKS_PER_SECOND, World, WorldConfig,
};

const WIDTH: usize = 480;
const HEIGHT: usize = 270;
/// The top row of the aquasoil bed.
const BED: usize = 250;
const TPS: u64 = TICKS_PER_SECOND as u64;

fn rect(x0: usize, y0: usize, x1: usize, y1: usize) -> Rect {
    Rect { x0, y0, x1, y1 }
}

/// A planted, stocked tank: an aquasoil bed, a glued rock ledge, a plant of
/// every species along the bed, and every species in the catalogue stocked
/// round the tank until it is at its population cap (live food on top).
fn mixed_tank(seed: u64) -> World {
    let materials = MaterialTable::builtin().unwrap();
    let mut w = World::new(
        WorldConfig {
            width: WIDTH,
            height: HEIGHT,
            seed,
            water_level: 0.92,
        },
        materials,
    )
    .unwrap();
    let id = |w: &World, name: &str| w.materials().id(name).unwrap();
    let (soil, rock) = (id(&w, "aquasoil"), id(&w, "rock"));
    w.fill_rect(rect(0, BED, WIDTH, HEIGHT), soil, Brush::Replace)
        .unwrap();
    w.fill_rect(rect(300, BED - 30, 380, BED - 24), rock, Brush::Replace)
        .unwrap();
    let ledge = w.body_at(310, BED - 28).unwrap();
    assert!(w.set_anchored(ledge, true));
    let plants: Vec<_> = w
        .plant_species()
        .iter()
        .map(|s| (s.id, s.default_propagule()))
        .collect();
    for (k, (species, propagule)) in plants.into_iter().enumerate() {
        let x = 20 + 28 * k as i64;
        let _ = w.paint_plant(x % 280, BED as i64 - 2, 2, species, propagule);
    }
    // Every species, round and round, until the tank is at its cap: a spot
    // with no room is skipped.
    let species: Vec<_> = w.species().iter().map(|s| s.id).collect();
    let mut column = 12;
    let mut tries = 0;
    while stock(&w) < DEFAULT_CREATURE_CAP {
        tries += 1;
        assert!(tries < 3000, "room for the whole population");
        let kind = species[tries % species.len()];
        let (top, bottom) = w.zone_rows(kind).unwrap();
        let row = i64::try_from(usize::midpoint(top, bottom)).unwrap();
        let _ = w.add_creature(kind, column, row);
        column = (column + 37) % (WIDTH as i64 - 20) + 10;
    }
    w
}

fn is_live(w: &World, c: &desktank_sim::Creature) -> bool {
    w.species().get(c.species()).unwrap().live_food
}

/// The creatures that count against the population cap (live food doesn't).
fn stock(w: &World) -> usize {
    w.creatures().iter().filter(|c| !is_live(w, c)).count()
}

/// The same input every tick for every copy of the tank: a pinch of each
/// food now and then, so there are meals to find and to fight over.
fn step(w: &mut World) {
    let t = w.tick_count();
    if t.is_multiple_of(6 * TPS) {
        let foods = ["flake_food", "sinking_pellet", "bloodworm", "algae_wafer"];
        let food = w
            .materials()
            .id(foods[usize::try_from(t / (6 * TPS)).unwrap() % foods.len()])
            .unwrap();
        let x = 30 + i64::try_from(t / TPS * 53 % 400).unwrap();
        w.paint(x, 40, 1, food, Brush::Pour).unwrap();
    }
    w.tick();
}

fn run(w: &mut World, ticks: u32) {
    for _ in 0..ticks {
        step(w);
    }
}

/// The labels of every need bar shown by any creature in the tank.
fn bars(w: &World) -> BTreeSet<&'static str> {
    w.creatures()
        .iter()
        .flat_map(|c| w.creature_card(c.id()).unwrap().needs)
        .map(|r| r.need.label())
        .collect()
}

/// Every creature's bars, in order.
fn readings(w: &World) -> Vec<Vec<u8>> {
    w.creatures()
        .iter()
        .map(|c| {
            w.creature_card(c.id())
                .unwrap()
                .needs
                .iter()
                .map(|r| r.satisfaction)
                .collect()
        })
        .collect()
}

#[test]
fn the_mixed_tank_is_at_its_cap_with_every_species_in_it() {
    let w = mixed_tank(1);
    assert_eq!(stock(&w), w.creature_cap());
    let present: BTreeSet<_> = w
        .creatures()
        .iter()
        .map(desktank_sim::Creature::species)
        .collect();
    let missing: Vec<_> = w
        .species()
        .iter()
        .filter(|s| !present.contains(&s.id))
        .map(|s| s.name.clone())
        .collect();
    assert!(missing.is_empty(), "no room for {missing:?}");
    // Every creature has bars, and between them they show every need (they
    // are shown from the start; whether the tank acts on them is covered
    // by the replay and save checks below and `needs::tests::mixed`).
    for c in w.creatures() {
        assert!(
            !w.creature_card(c.id()).unwrap().needs.is_empty(),
            "{:?} has no needs",
            w.species().get(c.species()).unwrap().name
        );
    }
    let expected: BTreeSet<_> = [
        "Hunger",
        "Social",
        "Shelter",
        "Territory",
        "Air",
        "Home",
        "Space",
        "Breeding",
    ]
    .into();
    assert_eq!(bars(&w), expected);
}

#[test]
fn a_mixed_tank_replays_identically_from_a_seed() {
    let (mut a, mut b) = (mixed_tank(21), mixed_tank(21));
    let started = readings(&a);
    assert_eq!(a.state_hash(), b.state_hash());
    for t in 0..4_800 {
        step(&mut a);
        step(&mut b);
        if t % 200 == 0 {
            assert_eq!(a.state_hash(), b.state_hash(), "tick {t}");
        }
    }
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(save::encode(&a), save::encode(&b));
    assert_eq!(readings(&a), readings(&b));
    // Most of the tank lives through it (live food is eaten), so the
    // replay covers the creatures' choices and not a tank of corpses.
    assert!(stock(&a) >= DEFAULT_CREATURE_CAP * 3 / 4, "{}", stock(&a));
    // The run is not trivially the same: another seed goes elsewhere, and
    // the creatures' bars have moved off where they started.
    let mut other = mixed_tank(22);
    run(&mut other, 4_800);
    assert_ne!(other.state_hash(), a.state_hash());
    assert_ne!(started, readings(&a));
}

#[test]
fn a_mixed_tank_saved_mid_run_carries_on_exactly() {
    let mut a = mixed_tank(33);
    run(&mut a, 3_000);
    let bytes = save::encode(&a);
    assert_eq!(save::check(&bytes), Ok(save::FORMAT_VERSION));
    let mut b = save::decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
    assert_eq!(b.state_hash(), a.state_hash());
    assert_eq!(save::encode(&b), bytes, "everything saved comes back");
    // The hash matches on every tick for a stretch, minutes of world time
    // through which the creatures choose, forage, hide and roam. `b` is
    // saved and loaded again before each of the first 150 ticks, and every
    // 50 ticks after: a world fresh from a save has no memory of the tick
    // before (the snapshot of mates, say), and the first tick after a load
    // must still be the one the uninterrupted world takes.
    for t in 0..1_800 {
        if t < 150 || t % 50 == 0 {
            b = save::decode(&save::encode(&b), MaterialTable::builtin().unwrap()).unwrap();
            assert_eq!(a.state_hash(), b.state_hash(), "tick {t}, loaded");
        }
        step(&mut a);
        step(&mut b);
        assert_eq!(a.state_hash(), b.state_hash(), "tick {t} after the load");
    }
    assert_eq!(save::encode(&a), save::encode(&b));
    assert_eq!(readings(&a), readings(&b));
    // Saving the loaded tank and loading that again changes nothing either.
    let mut c = save::decode(&save::encode(&b), MaterialTable::builtin().unwrap()).unwrap();
    run(&mut b, 600);
    run(&mut c, 600);
    assert_eq!(b.state_hash(), c.state_hash());
}
