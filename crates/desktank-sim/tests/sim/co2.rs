use desktank_sim::field::{FIELD_DT, FIELD_EVERY, FIELD_SCALE};
use desktank_sim::{
    Brush, DaylightSchedule, DeviceKind, Ecology, EcosystemMode, FieldKind, MaterialTable,
    PlantStage, Rect, TICKS_PER_SECOND, Traits, World, WorldConfig,
};

const FIELDS: &str = include_str!("../../../../assets/fields.toml");
const REACTIONS: &str = include_str!("../../../../assets/reactions.toml");
const WIDTH: usize = 160;
const HEIGHT: usize = 96;
const SURFACE: usize = 16;
const CO2: FieldKind = FieldKind::Co2;

fn tank(fields: &str, mode: EcosystemMode) -> World {
    let materials = MaterialTable::builtin().unwrap();
    let ecology = Ecology::from_toml(REACTIONS, fields, &materials, true).unwrap();
    let mut world = World::with_ecology(
        WorldConfig {
            width: WIDTH,
            height: HEIGHT,
            seed: 31,
            water_level: 0.833_333_3,
        },
        materials,
        ecology,
    )
    .unwrap();
    assert_eq!(world.surface_row(), SURFACE);
    world.set_ecosystem_mode(mode);
    world.set_daylight_schedule(DaylightSchedule::FIXED);
    world
}

fn stock(world: &mut World) {
    let tetra = world.species().id("neon_tetra").unwrap();
    for x in [32, 64, 96, 128] {
        // All male, so the stock stays at four.
        let males = Traits {
            female: Some(false),
            ..Traits::default()
        };
        world.add_creature_with_traits(tetra, x, 40, males).unwrap();
    }
    assert_eq!(world.creatures().len(), 4);
}

fn plant(world: &mut World) {
    let soil = world.materials().id("aquasoil").unwrap();
    world
        .fill_rect(
            Rect {
                x0: 0,
                y0: 88,
                x1: WIDTH,
                y1: HEIGHT,
            },
            soil,
            Brush::Replace,
        )
        .unwrap();
    let stem = world.plant_species().id("hygrophila").unwrap();
    for x in [28, 80, 132] {
        assert!(
            world
                .place_plant(stem, PlantStage::Mature, x, 80, false)
                .unwrap()
                .is_some()
        );
    }
}

fn agitate(world: &mut World) {
    assert!(
        world
            .add_device(DeviceKind::InternalFilter, 0, 16, false)
            .unwrap()
            .is_some()
    );
}

fn run(world: &mut World, seconds: u32) {
    for _ in 0..seconds * TICKS_PER_SECOND {
        world.tick();
    }
}

fn fill_co2(world: &mut World, amount: f32) {
    for y in (SURFACE..HEIGHT).step_by(FIELD_SCALE) {
        for x in (0..WIDTH).step_by(FIELD_SCALE) {
            world.add_to_field(CO2, x, y, amount);
        }
    }
}

fn mean_co2(world: &World) -> f64 {
    let field = world.field(CO2);
    let wet = &field.values()[SURFACE / FIELD_SCALE * field.width()..];
    wet.iter().map(|&value| f64::from(value)).sum::<f64>()
        / f64::from(u32::try_from(wet.len()).unwrap())
}

#[test]
fn a_stocked_planted_tank_draws_down_co2_in_daylight_and_releases_it_at_night() {
    let planted = |fields| {
        let mut tank = tank(fields, EcosystemMode::Full);
        stock(&mut tank);
        plant(&mut tank);
        // Start below the surface equilibrium so an initial drop isn't just outgassing.
        fill_co2(&mut tank, 0.04);
        tank.set_time_of_day(12 * 60);
        tank
    };
    let mut tank = planted(FIELDS);
    // The same tank in daylight with the light zeroed: plants only respire.
    // No lamp and no room light through the panes.
    let dark = FIELDS
        .replace("surface = 1.0", "surface = 0.0")
        .replace("side = 0.15", "side = 0.0");
    assert_ne!(dark, FIELDS);
    let mut fish_only = planted(&dark);
    let start_total = tank.field(CO2).total();
    run(&mut tank, 40);
    run(&mut fish_only, 40);
    // Diffusion into the air rows moves CO₂ between cells but not the total
    // (the tank starts below the surface equilibrium, so nothing vents).
    let day_total = tank.field(CO2).total();
    let control_total = fish_only.field(CO2).total();
    assert!(
        control_total >= start_total,
        "without light the tank only gains CO₂: {start_total:.4} -> {control_total:.4}"
    );
    assert!(
        day_total < control_total - 0.5,
        "photosynthesis draws down: {day_total:.4} vs {control_total:.4}"
    );
    assert!(
        day_total < start_total,
        "{start_total:.4} -> {day_total:.4}"
    );

    let mut plants_only = tank.clone();
    while let Some(creature) = plants_only.creatures().last() {
        assert!(plants_only.remove_creature(creature.id()));
    }
    plants_only.set_time_of_day(0);
    run(&mut plants_only, 40);
    assert!(plants_only.field(CO2).total() > day_total + 0.5);
    tank.set_time_of_day(0);
    run(&mut tank, 40);
    let night_total = tank.field(CO2).total();
    assert!(
        night_total > day_total + 0.5,
        "{day_total:.4} -> {night_total:.4}"
    );
    assert!(tank.field(CO2).values().iter().all(|&value| value >= 0.0));
}

#[test]
fn surface_agitation_lowers_the_co2_equilibrium_in_a_fish_only_tank() {
    let no_agitation = FIELDS.replace("agitation_outgassing = 0.5", "agitation_outgassing = 0.0");
    let mut calm = tank(FIELDS, EcosystemMode::Full);
    stock(&mut calm);
    let mut agitated = calm.clone();
    agitate(&mut agitated);
    // A filter whose agitation doesn't vent anything, to isolate the term.
    let mut filtered = tank(&no_agitation, EcosystemMode::Full);
    stock(&mut filtered);
    agitate(&mut filtered);
    run(&mut calm, 120);
    run(&mut agitated, 120);
    run(&mut filtered, 120);
    let early = mean_co2(&calm);
    assert!(early > 0.01, "fish haven't added detectable CO₂: {early}");
    assert!(agitated.has_surface_current_ripples());
    assert!(filtered.has_surface_current_ripples());

    run(&mut calm, 3_480);
    run(&mut agitated, 3_480);
    run(&mut filtered, 3_480);
    let calm_equilibrium = mean_co2(&calm);
    let agitated_equilibrium = mean_co2(&agitated);
    let filtered_equilibrium = mean_co2(&filtered);
    assert!(calm_equilibrium > early + 0.02);
    assert!(
        agitated_equilibrium < calm_equilibrium - 0.01,
        "calm {calm_equilibrium:.4}, agitated {agitated_equilibrium:.4}"
    );
    assert!(
        agitated_equilibrium < filtered_equilibrium - 0.01,
        "agitation term: filtered {filtered_equilibrium:.4}, agitated {agitated_equilibrium:.4}"
    );
    run(&mut calm, 120);
    run(&mut agitated, 120);
    for (tank, equilibrium) in [(&calm, calm_equilibrium), (&agitated, agitated_equilibrium)] {
        let later = mean_co2(tank);
        assert!(
            (later - equilibrium).abs() < 0.003,
            "{equilibrium:.4} -> {later:.4}"
        );
    }
    assert_eq!(calm.creatures().len(), 4);
    assert_eq!(agitated.creatures().len(), 4);
}

#[test]
fn full_mode_rates_are_inert_in_simple_mode() {
    let disabled = FIELDS
        .replace(
            "creature_respiration = 0.00035",
            "creature_respiration = 0.0",
        )
        .replace("plant_respiration = 0.00035", "plant_respiration = 0.0")
        .replace("photosynthesis = 0.003", "photosynthesis = 0.0")
        .replace("surface_outgassing = 0.025", "surface_outgassing = 0.0")
        .replace("agitation_outgassing = 0.5", "agitation_outgassing = 0.0");
    assert_ne!(disabled, FIELDS);
    let stocked = |fields| {
        let mut tank = tank(fields, EcosystemMode::Simple);
        stock(&mut tank);
        plant(&mut tank);
        agitate(&mut tank);
        fill_co2(&mut tank, 0.3);
        tank
    };
    let mut simple = stocked(FIELDS);
    let mut control = stocked(&disabled);
    for minute in [12 * 60, 0] {
        for tank in [&mut simple, &mut control] {
            tank.set_time_of_day(minute);
            run(tank, 15);
        }
        assert_eq!(simple.field(CO2).values(), control.field(CO2).values());
        assert_eq!(simple.state_hash(), control.state_hash());
    }
}

#[test]
fn gas_exchange_bumps_the_fields_version_once_per_field_step() {
    let mut tank = tank(FIELDS, EcosystemMode::Full);
    stock(&mut tank);
    plant(&mut tank);
    tank.set_time_of_day(12 * 60);
    run(&mut tank, 2);
    for _ in 0..8 {
        let before = tank.fields_version();
        for _ in 0..FIELD_EVERY {
            tank.tick();
        }
        assert!(tank.fields_version() - before <= 1);
    }
}

#[test]
fn full_outgassing_acts_only_on_surface_excess_and_keeps_chunks_asleep() {
    // Windows checkouts may have CRLF line endings.
    let fields = FIELDS
        .replace("\r\n", "\n")
        .replace("[co2]\ndiffusion = 24.0", "[co2]\ndiffusion = 0.0");
    assert!(fields.contains("[co2]\ndiffusion = 0.0"));
    let mut tank = tank(&fields, EcosystemMode::Full);
    run(&mut tank, 2);
    tank.add_to_field(CO2, 0, SURFACE, 1.0);
    tank.add_to_field(CO2, FIELD_SCALE, SURFACE, 0.04);
    tank.add_to_field(CO2, 0, SURFACE + FIELD_SCALE, 1.0);
    for _ in 0..FIELD_EVERY - 1 {
        tank.tick();
    }
    assert!((tank.field(CO2).total() - 2.04).abs() < 1e-6);
    tank.tick();
    let field = tank.field(CO2);
    let vented = (1.0 - 0.05) * 0.025 * FIELD_DT;
    assert!((field.at_cell(0, SURFACE) - (1.0 - vented)).abs() < 1e-6);
    assert!((field.at_cell(FIELD_SCALE, SURFACE) - 0.04).abs() < 1e-6);
    assert!((field.at_cell(0, SURFACE + FIELD_SCALE) - 1.0).abs() < 1e-6);
    assert_eq!(tank.awake_chunks(), 0);
}

#[test]
fn full_co2_settings_reject_negative_nonfinite_and_out_of_range_values() {
    let materials = MaterialTable::builtin().unwrap();
    for (setting, invalid) in [
        ("creature_respiration = 0.00035", "-0.1"),
        ("plant_respiration = 0.00035", "nan"),
        ("photosynthesis = 0.003", "1.1"),
        ("surface_equilibrium = 0.05", "inf"),
        ("surface_outgassing = 0.025", "-0.1"),
        ("agitation_outgassing = 0.5", "1.1"),
    ] {
        let key = setting.split_once(" = ").unwrap().0;
        let fields = FIELDS.replace(setting, &format!("{key} = {invalid}"));
        let error = Ecology::from_toml("", &fields, &materials, true).unwrap_err();
        assert!(error.to_string().contains(key), "{error}");
    }
}
