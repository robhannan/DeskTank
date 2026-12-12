use desktank_sim::field::{FIELD_EVERY, FIELD_SCALE};
use desktank_sim::{
    Ecology, EcosystemMode, FieldKind, MaterialTable, Script, World, WorldConfig, save,
};

const FIELDS: &str = include_str!("../../../../assets/fields.toml");

fn config(width: usize, height: usize) -> WorldConfig {
    WorldConfig {
        width,
        height,
        seed: 7,
        water_level: 1.0,
    }
}

fn world(width: usize, height: usize) -> World {
    World::new(config(width, height), MaterialTable::builtin().unwrap()).unwrap()
}

fn tick(world: &mut World, ticks: u64) {
    for _ in 0..ticks {
        world.tick();
    }
}

fn close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 1e-5, "{actual} != {expected}");
}

#[test]
fn mode_controls_field_storage_and_hash() {
    let mut world = world(49, 33);
    let simple_hash = world.state_hash();
    assert_eq!(world.ecosystem_mode(), EcosystemMode::Simple);
    for kind in FieldKind::FULL {
        assert!(world.try_field(kind).is_none(), "{}", kind.name());
        world.add_to_field(kind, 0, 0, 1.0);
    }
    assert_eq!(world.state_hash(), simple_hash);

    world.set_ecosystem_mode(EcosystemMode::Full);
    assert_ne!(world.state_hash(), simple_hash);
    for kind in FieldKind::FULL {
        assert_eq!(FieldKind::from_name(kind.name()), Some(kind));
        let field = world.field(kind);
        assert_eq!((field.width(), field.height()), (7, 5));
        let before = world.state_hash();
        world.add_to_field(kind, 0, 0, 1.0);
        assert_ne!(world.state_hash(), before);
        let observed = world.field(kind).get(0, 0);
        world.set_ecosystem_mode(EcosystemMode::Full);
        close(world.field(kind).get(0, 0), observed);
    }

    world.set_ecosystem_mode(EcosystemMode::Simple);
    assert_eq!(world.state_hash(), simple_hash);
    assert!(
        FieldKind::FULL
            .into_iter()
            .all(|kind| world.try_field(kind).is_none())
    );
}

#[test]
fn full_fields_round_trip_and_continue_stepping() {
    let mut old = world(80, 60);
    old.set_ecosystem_mode(EcosystemMode::Full);
    for kind in FieldKind::FULL {
        old.add_to_field(kind, 20, 45, 1.25);
    }
    tick(&mut old, FIELD_EVERY - 1);
    let mut loaded = save::decode(&save::encode(&old), MaterialTable::builtin().unwrap()).unwrap();
    assert_eq!(loaded.ecosystem_mode(), EcosystemMode::Full);
    for _ in 0..10 {
        assert_eq!(old.state_hash(), loaded.state_hash());
        for kind in FieldKind::FULL {
            assert_eq!(old.field(kind).values(), loaded.field(kind).values());
        }
        tick(&mut old, FIELD_EVERY);
        tick(&mut loaded, FIELD_EVERY);
    }
}

#[test]
fn full_fields_diffuse_on_schedule_without_waking_chunks() {
    let mut world = world(24, 24);
    world.set_ecosystem_mode(EcosystemMode::Full);
    // The default heater would keep warming the fresh water towards its
    // target; this test is about diffusion from an even start.
    world.set_heater_on(false);
    tick(&mut world, 24);
    assert_eq!(world.awake_chunks(), 0);
    let before = FieldKind::FULL.map(|kind| world.field(kind).get(1, 1));
    for kind in FieldKind::FULL {
        world.add_to_field(kind, FIELD_SCALE, FIELD_SCALE, 1.0);
    }
    tick(&mut world, FIELD_EVERY - 1);
    for (kind, baseline) in FieldKind::FULL.into_iter().zip(before) {
        close(world.field(kind).get(1, 1), baseline + 1.0);
        close(world.field(kind).get(0, 1), baseline);
    }
    world.tick();
    for (kind, baseline) in FieldKind::FULL.into_iter().zip(before) {
        assert!(world.field(kind).get(1, 1) < baseline + 1.0);
        assert!(world.field(kind).get(0, 1) > baseline);
    }
    assert_eq!(world.awake_chunks(), 0);

    tick(&mut world, 400 * FIELD_EVERY);
    let settled = FieldKind::FULL.map(|kind| world.field(kind).values().to_vec());
    tick(&mut world, 4 * FIELD_EVERY);
    for (kind, values) in FieldKind::FULL.into_iter().zip(settled) {
        // The extra warmth keeps draining to the room through the walls.
        if kind != FieldKind::Temperature {
            assert_eq!(world.field(kind).values(), values);
        }
    }
    // The added warmth drains to the room (20 °C over the nine field cells)
    // ever more slowly, but never reaches it in this time.
    let warmth =
        |world: &World| f64::from(world.field(FieldKind::Temperature).total()) - 20.0 * 9.0;
    let early = warmth(&world);
    tick(&mut world, 400 * FIELD_EVERY);
    let middle = warmth(&world);
    tick(&mut world, 400 * FIELD_EVERY);
    let late = warmth(&world);
    assert!(
        early > middle && middle > late && late > 0.0,
        "{early} {middle} {late}"
    );
    assert!(early < 1.0, "{early}");
    assert_eq!(world.awake_chunks(), 0);
}

#[test]
fn full_fields_advect_with_the_filter_current() {
    use desktank_sim::DeviceKind;

    let mut flowing = world(160, 96);
    flowing.set_ecosystem_mode(EcosystemMode::Full);
    assert!(
        flowing
            .add_device(DeviceKind::InternalFilter, 6, 48, false)
            .unwrap()
            .is_some()
    );
    tick(&mut flowing, 40);
    assert_eq!(flowing.awake_chunks(), 0);
    let (x, y) = (16..112)
        .step_by(FIELD_SCALE)
        .flat_map(|x| (16..80).step_by(FIELD_SCALE).map(move |y| (x, y)))
        .find(|&(x, y)| {
            flowing.current_at(x, y)[0] > 1.0 && flowing.current_at(x + FIELD_SCALE, y)[0] > 1.0
        })
        .expect("filter has a downstream current");
    let mut control = flowing.clone();
    for kind in FieldKind::FULL {
        flowing.add_to_field(kind, x, y, 1.0);
        // Wake the control fields without changing their concentrations.
        control.add_to_field(kind, x, y, 1.0);
        control.add_to_field(kind, x, y, -1.0);
    }
    tick(&mut flowing, FIELD_EVERY);
    tick(&mut control, FIELD_EVERY);
    for kind in FieldKind::FULL {
        let dose = |x| flowing.field(kind).at_cell(x, y) - control.field(kind).at_cell(x, y);
        assert!(
            dose(x + FIELD_SCALE) > dose(x - FIELD_SCALE),
            "{}",
            kind.name()
        );
    }
    assert_eq!(flowing.awake_chunks(), 0);
}

#[test]
fn water_change_uses_the_configured_replacement_water() {
    let materials = MaterialTable::builtin().unwrap();
    for edit in [
        "fraction = 0.5",
        "oxygen_equilibrium = 1.0",
        "ambient_temperature = 20.0",
    ] {
        assert!(FIELDS.contains(edit), "{edit}");
    }
    let fields = FIELDS
        .replace("fraction = 0.5", "fraction = 0.25")
        .replace("oxygen_equilibrium = 1.0", "oxygen_equilibrium = 0.8")
        .replace("ambient_temperature = 20.0", "ambient_temperature = 18.0");
    let ecology = Ecology::from_toml("", &fields, &materials, true).unwrap();
    let mut world = World::with_ecology(config(16, 16), materials, ecology).unwrap();
    world.set_ecosystem_mode(EcosystemMode::Full);
    for kind in [
        FieldKind::Ammonia,
        FieldKind::Nitrite,
        FieldKind::Nitrate,
        FieldKind::Temperature,
    ] {
        world.add_to_field(kind, 0, 0, 4.0);
    }
    world.add_to_field(FieldKind::O2, 0, 0, -0.8);
    world.add_to_field(FieldKind::Co2, 0, 0, 4.0);
    assert_eq!(world.water_change(), 0);
    for kind in [
        FieldKind::Ammonia,
        FieldKind::Nitrite,
        FieldKind::Nitrate,
        FieldKind::Co2,
    ] {
        close(world.field(kind).get(0, 0), 3.0);
        close(world.field(kind).get(1, 1), 0.0);
    }
    close(world.field(FieldKind::O2).get(0, 0), 0.2);
    close(world.field(FieldKind::O2).get(1, 1), 0.8);
    close(world.field(FieldKind::Temperature).get(0, 0), 21.0);
    close(world.field(FieldKind::Temperature).get(1, 1), 18.0);
}

#[test]
fn script_builds_full_and_simple_tanks() {
    let build = |settings: &str| {
        Script::parse(&format!("[world]\nwidth = 80\nheight = 60\n{settings}"))
            .unwrap()
            .build_world(7)
            .unwrap()
    };
    assert_eq!(build("").ecosystem_mode(), EcosystemMode::Simple);
    for settings in [
        "ecosystem_mode = 'full'",
        "ecosystem_mode = 'full'\npreset = 'empty'",
    ] {
        assert_eq!(build(settings).ecosystem_mode(), EcosystemMode::Full);
    }
    assert!(Script::parse("[world]\necosystem_mode = 'unknown'").is_err());
}
