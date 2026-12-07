use desktank_sim::tools::{Button, Tools};
use desktank_sim::{Brush, MaterialTable, Rect, World, WorldConfig, save};

fn tank(width: usize, height: usize) -> World {
    World::new(
        WorldConfig {
            width,
            height,
            water_level: 1.0,
            ..WorldConfig::default()
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap()
}

#[test]
fn tool_press_drag_and_hold_pour_in_the_active_substrate_band() {
    let mut world = tank(96, 72);
    let sand = world.materials().id("sand").unwrap();
    let mut tools = Tools::new(sand);
    tools.set_active_band(Some(6));
    tools.press(&mut world, Button::Primary, (15, 18));
    let drag = (55, 18);
    tools.moved(&mut world, drag);
    let at = 18 * world.width() + 55;
    assert_eq!(world.substrate_front_band(at), Some(6));
    assert_eq!(world.build_band(), None);

    let water = world.materials().id("water").unwrap();
    world.set_cell(55, 18, water).unwrap();
    assert!(tools.hold(&mut world) > 0);
    assert_eq!(world.substrate_front_band(at), Some(6));
    tools.release(&mut world, Button::Primary);
    tools.set_active_band(None);
    tools.press(&mut world, Button::Primary, (15, 38));
    assert_eq!(world.substrate_front_band(38 * world.width() + 15), Some(0));
}

#[test]
fn front_substrate_sinks_below_rear_grains_and_builds_a_slope() {
    let mut world = tank(73, 70);
    let sand = world.materials().id("sand").unwrap();
    let gravel = world.materials().id("gravel").unwrap();
    let soil = world.materials().id("aquasoil").unwrap();
    let floor = Rect {
        x0: 0,
        x1: world.width(),
        y0: 64,
        y1: world.height(),
    };

    // Put the rear grains at the bottom first, then drop nearer grains
    // onto them. Motion and band sorting cross the chunk boundary.
    world.set_build_band(Some(7));
    world.fill_rect(floor, gravel, Brush::Pour).unwrap();
    world.set_build_band(Some(3));
    world.paint(36, 50, 9, soil, Brush::Pour).unwrap();
    world.set_build_band(None);
    world.paint(36, 29, 14, sand, Brush::Pour).unwrap();

    let bands = |world: &World| {
        let mut counts = [0; 8];
        for i in 0..world.cells().len() {
            if let Some(band) = world.substrate_front_band(i) {
                counts[usize::from(band)] += 1;
            }
        }
        counts
    };
    let before = bands(&world);
    for _ in 0..40 {
        world.tick();
    }
    let encoded = save::encode(&world);
    let mut loaded = save::decode(&encoded, world.materials().clone()).unwrap();
    for _ in 0..600 {
        world.tick();
        loaded.tick();
    }
    assert_eq!(loaded.state_hash(), world.state_hash());
    assert_eq!(bands(&world), before);
    assert_eq!(world.awake_chunks(), 0);

    let mut slopes = 0;
    for x in 0..world.width() {
        let column: Vec<_> = (0..world.height())
            .rev()
            .filter_map(|y| world.substrate_front_band(y * world.width() + x))
            .collect();
        assert!(column.is_sorted(), "column {x}: {column:?}");
        if column.first() == Some(&0) && column.last() == Some(&7) {
            slopes += 1;
        }
    }
    assert!(slopes > 1);
}

#[test]
fn rooted_plant_covers_rear_grains_and_scooping_restores_them_after_load() {
    use desktank_sim::PlantStage;

    let mut world = tank(64, 48);
    let soil = world.materials().id("aquasoil").unwrap();
    let gravel = world.materials().id("gravel").unwrap();
    let species = world.plant_species().id("hygrophila").unwrap();
    world
        .fill_rect(
            Rect {
                x0: 0,
                x1: 64,
                y0: 40,
                y1: 48,
            },
            soil,
            Brush::Replace,
        )
        .unwrap();
    world.set_build_band(Some(6));
    world
        .fill_rect(
            Rect {
                x0: 0,
                x1: 64,
                y0: 28,
                y1: 40,
            },
            soil,
            Brush::Replace,
        )
        .unwrap();
    for _ in 0..100 {
        world.tick();
    }
    world.set_cell(32, 38, gravel).unwrap();
    let at = |y: usize| y * 64 + 32;
    let soil_cell = world.cells()[at(39)];
    let gravel_cell = world.cells()[at(38)];
    assert!(soil_cell.state > 0);

    let rear = world
        .plant_placement(species, PlantStage::Mature, 32, 28, false)
        .unwrap();
    assert!(rear.fits);
    assert_eq!(rear.base, (32, 27));

    world.set_build_band(Some(1));
    let front = world
        .plant_placement(species, PlantStage::Mature, 32, 28, false)
        .unwrap();
    assert!(front.fits);
    assert_eq!(front.base, (32, 39));
    world
        .place_plant(species, PlantStage::Mature, 32, 28, false)
        .unwrap()
        .unwrap();
    assert_eq!(world.covered_substrate(at(39)), Some((soil_cell, 6)));
    assert_eq!(world.covered_substrate(at(38)), Some((gravel_cell, 6)));

    let encoded = save::encode(&world);
    assert_eq!(save::check(&encoded), Ok(save::FORMAT_VERSION));
    let mut loaded = save::decode(&encoded, world.materials().clone()).unwrap();
    assert_eq!(loaded.state_hash(), world.state_hash());

    let mut tools = Tools::new(soil);
    tools.press(&mut loaded, Button::Secondary, (32, 39));
    for (y, original) in [(38, gravel_cell), (39, soil_cell)] {
        assert_eq!(loaded.cells()[at(y)], original);
        assert_eq!(loaded.substrate_front_band(at(y)), Some(6));
        assert_eq!(loaded.covered_substrate(at(y)), None);
    }
}
