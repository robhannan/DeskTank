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
