use desktank_sim::{Brush, DEPTH_BANDS, MaterialTable, Rect, World, WorldConfig, save};

fn tank(width: usize, height: usize) -> World {
    World::new(
        WorldConfig {
            width,
            height,
            water_level: 1.0,
            seed: 613,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap()
}

fn write(world: &mut World, x: usize, y: usize, name: &str) {
    let material = world.materials().id(name).unwrap();
    world.set_cell(x, y, material).unwrap();
}

fn fill(world: &mut World, area: Rect, name: &str) {
    let material = world.materials().id(name).unwrap();
    world.fill_rect(area, material, Brush::Replace).unwrap();
}

fn assert_particle(world: &World, x: usize, y: usize, name: &str, band: Option<u8>) {
    let i = y * world.width() + x;
    assert_eq!(
        world.cells()[i].material,
        world.materials().id(name).unwrap()
    );
    assert_eq!(world.powder_band(i), band);
}

#[test]
fn render_packing_distinguishes_front_band_powder_from_unbanded_powder() {
    let mut world = tank(3, 1);
    write(&mut world, 0, 0, "dead_plant");
    world.set_build_band(Some(0));
    write(&mut world, 1, 0, "sinking_pellet");
    world.set_build_band(Some(DEPTH_BANDS - 1));
    write(&mut world, 2, 0, "sinking_pellet");
    let rect = Rect {
        x0: 0,
        y0: 0,
        x1: 3,
        y1: 1,
    };
    let mut packed = Vec::new();
    assert!(world.render_bands(rect, &mut packed));
    assert_eq!(packed, [0, 3 * DEPTH_BANDS, 4 * DEPTH_BANDS - 1]);
    assert!(!world.plant_bands(rect, &mut packed));
    assert_eq!(packed, [0; 3]);
}

#[test]
fn debris_hops_towards_the_front_only_on_a_sloped_bed() {
    for sloped in [false, true] {
        let mut world = tank(1, 10);
        // Fill the plant cap at the floor, then turn a rejected stem into debris.
        world.set_plant_cap(1);
        write(&mut world, 0, 9, "stem");
        for y in 6..9 {
            world.set_build_band(Some(if sloped {
                u8::try_from(11 - y).unwrap()
            } else {
                0
            }));
            write(&mut world, 0, y, "sand");
        }
        world.set_build_band(Some(5));
        write(&mut world, 0, 5, "stem");
        assert_particle(&world, 0, 5, "dead_plant", Some(5));
        world.tick();
        // The first hop goes down one cell and changes only one band.
        let (y, band) = if sloped { (6, 4) } else { (5, 5) };
        assert_particle(&world, 0, y, "dead_plant", Some(band));
        for _ in 0..8 {
            world.tick();
        }
        let (y, band) = if sloped { (8, 2) } else { (5, 5) };
        assert_particle(&world, 0, y, "dead_plant", Some(band));
    }
}

#[test]
fn prepared_food_keeps_its_band_while_falling_past_plant_cells() {
    for name in [
        "sinking_pellet",
        "bloodworm",
        "brine_shrimp",
        "algae_wafer",
        "flake_food",
    ] {
        let mut world = tank(1, 20);
        world.set_build_band(Some(3));
        fill(
            &mut world,
            Rect {
                x0: 0,
                y0: 5,
                x1: 1,
                y1: 13,
            },
            "stem",
        );
        world.set_build_band(Some(6));
        write(&mut world, 0, 0, name);
        assert_particle(&world, 0, 0, name, Some(6));
        for _ in 0..190 {
            world.tick();
        }
        assert_particle(&world, 0, 19, name, Some(6));
        assert_eq!(world.plant_band(0, 5), Some(3));
    }
}

#[test]
fn front_powder_falls_past_rear_powder_and_rests_on_unbanded_powder() {
    let mut world = tank(1, 3);
    write(&mut world, 0, 2, "detritus");
    world.set_build_band(Some(6));
    write(&mut world, 0, 1, "sinking_pellet");
    world.set_build_band(Some(0));
    write(&mut world, 0, 0, "bloodworm");
    for _ in 0..5 {
        world.tick();
    }
    assert_particle(&world, 0, 0, "sinking_pellet", Some(6));
    assert_particle(&world, 0, 1, "bloodworm", Some(0));
    assert_particle(&world, 0, 2, "detritus", None);
}

#[test]
fn blocked_landing_at_a_chunk_boundary_wakes_the_particle_when_cleared() {
    let mut world = tank(1, 66);
    world.set_build_band(Some(1));
    fill(
        &mut world,
        Rect {
            x0: 0,
            y0: 57,
            x1: 1,
            y1: 65,
        },
        "stem",
    );
    write(&mut world, 0, 65, "rock");
    world.set_build_band(Some(4));
    write(&mut world, 0, 55, "sinking_pellet");
    for _ in 0..40 {
        world.tick();
    }
    assert_particle(&world, 0, 56, "sinking_pellet", Some(4));
    assert_eq!(world.awake_chunks(), 0);
    write(&mut world, 0, 65, "water");
    world.tick();
    assert_particle(&world, 0, 65, "sinking_pellet", Some(4));
}

#[test]
fn particle_decay_keeps_the_band_until_the_material_dissolves() {
    for name in ["dead_plant", "sinking_pellet"] {
        let mut world = tank(2, 3);
        world.set_plant_cap(1);
        write(&mut world, 0, 2, "stem");
        world.set_build_band(Some(0));
        let start = if name == "dead_plant" { "stem" } else { name };
        write(&mut world, 1, 2, start);
        assert_particle(&world, 1, 2, name, Some(0));
        for next in ["detritus", "water"] {
            let material = world.materials().id(next).unwrap();
            assert!(
                (0..20_000).any(|_| {
                    world.tick();
                    world.cell(1, 2).unwrap().material == material
                }),
                "{name} did not decay into {next}"
            );
            assert_particle(&world, 1, 2, next, (next == "detritus").then_some(0));
        }
    }
}

#[test]
fn hashed_food_bands_round_trip_and_replay() {
    let setup = || {
        let mut world = tank(24, 16);
        fill(
            &mut world,
            Rect {
                x0: 0,
                y0: 0,
                x1: 24,
                y1: 2,
            },
            "bloodworm",
        );
        world
    };
    let mut world = setup();
    let mut replay = setup();
    let mut seen = [false; DEPTH_BANDS as usize];
    for i in 0..48 {
        seen[usize::from(world.powder_band(i).unwrap())] = true;
    }
    assert!(seen.iter().all(|&used| used));
    for _ in 0..8 {
        world.tick();
        replay.tick();
    }
    let encoded = save::encode(&world);
    assert_eq!(save::check(&encoded), Ok(save::FORMAT_VERSION));
    let mut loaded = save::decode(&encoded, world.materials().clone()).unwrap();
    assert_eq!(loaded.state_hash(), world.state_hash());
    for i in 0..world.cells().len() {
        assert_eq!(loaded.powder_band(i), world.powder_band(i));
    }
    for _ in 0..80 {
        world.tick();
        replay.tick();
        loaded.tick();
    }
    assert_eq!(loaded.state_hash(), world.state_hash());
    assert_eq!(replay.state_hash(), world.state_hash());
}

#[test]
fn a_plant_run_longer_than_the_reach_holds_banded_food() {
    let mut world = tank(1, 20);
    world.set_build_band(Some(3));
    // Nine cells: one more than a particle passes.
    fill(
        &mut world,
        Rect {
            x0: 0,
            y0: 5,
            x1: 1,
            y1: 14,
        },
        "stem",
    );
    world.set_build_band(Some(6));
    write(&mut world, 0, 0, "sinking_pellet");
    for _ in 0..190 {
        world.tick();
    }
    assert_particle(&world, 0, 4, "sinking_pellet", Some(6));
}
