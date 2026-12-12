//! Full-mode temperature and the tank heater (`docs/spec/world.md` §2.3,
//! E1c): the water exchanges heat with the room through the surface and the
//! walls, and a thermostat heater warms it to a target without ever cooling
//! it. Simple mode never touches any of it.

use desktank_sim::field::{FIELD_EVERY, FIELD_SCALE, HEATER_TARGET_RANGE};
use desktank_sim::{
    Brush, DaylightSchedule, DeviceKind, Ecology, EcosystemMode, FieldKind, Heater, MaterialTable,
    Rect, Script, ScriptError, TICKS_PER_SECOND, Traits, World, WorldConfig, save,
};

const FIELDS: &str = include_str!("../../../../assets/fields.toml");
const REACTIONS: &str = include_str!("../../../../assets/reactions.toml");
const WIDTH: usize = 160;
const HEIGHT: usize = 96;
const SURFACE: usize = 16;
/// Whether a field cell `(fx, fy)` lies on a boundary.
type OnBoundary<'a> = &'a dyn Fn(usize, usize) -> bool;

const TEMPERATURE: FieldKind = FieldKind::Temperature;
const AMBIENT: f32 = 20.0;
const RATES: [&str; 4] = [
    "heater_rate",
    "surface_exchange",
    "wall_exchange",
    "bottom_exchange",
];

/// `fields.toml` with one `[ecosystem.temperature]` value replaced.
fn with_temperature(fields: &str, key: &str, value: &str) -> String {
    // Windows checkouts may have CRLF line endings.
    let fields = fields.replace("\r\n", "\n");
    let (head, table) = fields.split_once("\n[ecosystem.temperature]\n").unwrap();
    let (table, tail) = table.split_once("\n[").unwrap();
    let line = table
        .lines()
        .find(|line| line.starts_with(&format!("{key} = ")))
        .unwrap_or_else(|| panic!("{key}"));
    let edited = table.replacen(line, &format!("{key} = {value}"), 1);
    assert!(edited.contains(&format!("{key} = {value}")), "{key}");
    format!("{head}\n[ecosystem.temperature]\n{edited}\n[{tail}")
}

fn with_rates(fields: &str, keys: &[&str], value: &str) -> String {
    keys.iter().fold(fields.to_owned(), |fields, key| {
        with_temperature(&fields, key, value)
    })
}

/// `fields.toml` with the temperature diffusion replaced.
fn with_temperature_diffusion(fields: &str, value: &str) -> String {
    let fields = fields.replace("\r\n", "\n");
    let edited = fields.replacen(
        "\ntemperature = 16.0\n",
        &format!("\ntemperature = {value}\n"),
        1,
    );
    assert_ne!(edited, fields, "temperature diffusion {value}");
    edited
}

/// Heat moves fast enough to watch in a test tank: a brisk heater and
/// exchange through every boundary. The heater still outpaces the loss at
/// the corners, so it can hold its target everywhere.
fn fast(fields: &str) -> String {
    let fields = with_temperature(fields, "heater_rate", "0.5");
    ["surface_exchange", "wall_exchange", "bottom_exchange"]
        .iter()
        .fold(fields, |fields, key| with_temperature(&fields, key, "0.02"))
}

fn tank_at(fields: &str, mode: EcosystemMode, water_level: f32) -> World {
    let materials = MaterialTable::builtin().unwrap();
    let ecology = Ecology::from_toml(REACTIONS, fields, &materials, true).unwrap();
    let mut world = World::with_ecology(
        WorldConfig {
            width: WIDTH,
            height: HEIGHT,
            seed: 31,
            water_level,
        },
        materials,
        ecology,
    )
    .unwrap();
    world.set_ecosystem_mode(mode);
    world.set_daylight_schedule(DaylightSchedule::FIXED);
    world
}

fn tank(fields: &str, mode: EcosystemMode) -> World {
    let world = tank_at(fields, mode, 0.833_333_3);
    assert_eq!(world.surface_row(), SURFACE);
    world
}

fn run(world: &mut World, seconds: u32) {
    for _ in 0..seconds * TICKS_PER_SECOND {
        world.tick();
    }
}

/// The temperature of every field cell that holds water.
fn water(world: &World) -> Vec<f32> {
    let field = world.field(TEMPERATURE);
    field.values()[SURFACE / FIELD_SCALE * field.width()..].to_vec()
}

fn mean(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / u16::try_from(values.len()).map_or(1.0, f32::from)
}

/// Warms every field cell by `amount`.
fn warm(world: &mut World, amount: f32) {
    for y in (0..HEIGHT).step_by(FIELD_SCALE) {
        for x in (0..WIDTH).step_by(FIELD_SCALE) {
            world.add_to_field(TEMPERATURE, x, y, amount);
        }
    }
}

fn stock(world: &mut World) {
    let tetra = world.species().id("neon_tetra").unwrap();
    for x in [32, 64, 96, 128] {
        let males = Traits {
            female: Some(false),
            ..Traits::default()
        };
        world.add_creature_with_traits(tetra, x, 40, males).unwrap();
    }
}

#[test]
fn a_new_tank_has_the_heater_on_at_the_default_target() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    assert_eq!(
        world.heater(),
        Heater {
            on: true,
            target: 25.0
        }
    );
    // Targets clamp to the heater's range; a NaN keeps the current one.
    assert!((world.set_heater_target(99.0) - HEATER_TARGET_RANGE.end()).abs() < f32::EPSILON);
    assert!((world.set_heater_target(-5.0) - HEATER_TARGET_RANGE.start()).abs() < f32::EPSILON);
    assert!((world.set_heater_target(f32::NAN) - HEATER_TARGET_RANGE.start()).abs() < f32::EPSILON);
    world.set_heater_on(false);
    assert!(!world.heater().on);
    // A heater is configured by the ecology's default target.
    let fields = with_temperature(FIELDS, "heater_target", "27.5");
    let configured = tank(&fields, EcosystemMode::Full);
    assert!((configured.heater().target - 27.5).abs() < f32::EPSILON);
    assert!(configured.heater().on);
}

#[test]
fn the_heater_warms_the_tank_to_its_target_and_stops_there() {
    let mut world = tank(&fast(FIELDS), EcosystemMode::Full);
    assert!(water(&world).iter().all(|&v| (v - AMBIENT).abs() < 1e-6));
    world.set_heater_target(28.0);
    let mut last = mean(&water(&world));
    for _ in 0..4 {
        run(&mut world, 2);
        let now = mean(&water(&world));
        assert!(now > last + 0.5, "{last} -> {now}");
        last = now;
        // Never above the target, however brisk the heater.
        assert!(water(&world).iter().all(|&v| v <= 28.0));
    }
    assert!(last < 27.0, "still warming: {last}");
    run(&mut world, 600);
    assert!(
        water(&world)
            .iter()
            .all(|&v| v.to_bits() == 28.0_f32.to_bits()),
        "{:?}",
        water(&world)
    );
    assert_eq!(world.awake_chunks(), 0);
}

#[test]
fn a_tank_held_at_its_target_rests_with_no_field_work() {
    let mut world = tank(&fast(FIELDS), EcosystemMode::Full);
    world.set_heater_target(28.0);
    run(&mut world, 600);
    let settled = world.field(TEMPERATURE).values().to_vec();
    let version = world.fields_version();
    // The heater and the wall exchange cancel exactly at the target, so the
    // field holds still (`the_heater_leaves_a_held_tank_asleep` in the
    // crate checks it stops stepping).
    run(&mut world, 60);
    assert_eq!(world.field(TEMPERATURE).values(), settled);
    assert_eq!(world.fields_version(), version);
    assert_eq!(world.awake_chunks(), 0);
}

#[test]
fn turning_the_heater_off_lets_the_tank_drift_to_ambient() {
    let fields = fast(FIELDS);
    let mut world = tank(&fields, EcosystemMode::Full);
    world.set_heater_target(28.0);
    run(&mut world, 600);
    let mut held = world.clone();
    world.set_heater_on(false);
    let mut last = mean(&water(&world));
    assert!(last > 27.9);
    for _ in 0..4 {
        run(&mut world, 60);
        run(&mut held, 60);
        let now = mean(&water(&world));
        assert!(now < last, "{last} -> {now}");
        assert!(now > AMBIENT);
        last = now;
    }
    run(&mut world, 3600);
    run(&mut held, 3600);
    // With the heater off the tank relaxes to the room; left on it holds.
    assert!(
        water(&world).iter().all(|&v| (v - AMBIENT).abs() < 0.05),
        "{:?}",
        water(&world)
    );
    assert!(water(&held).iter().all(|&v| (v - 28.0).abs() < 1e-6));
    // Both hold still rather than creeping on.
    let (drifted, steady) = (
        world.field(TEMPERATURE).values().to_vec(),
        held.field(TEMPERATURE).values().to_vec(),
    );
    run(&mut world, 60);
    run(&mut held, 60);
    assert_eq!(world.field(TEMPERATURE).values(), drifted);
    assert_eq!(held.field(TEMPERATURE).values(), steady);
}

#[test]
fn a_target_below_ambient_never_cools_the_tank() {
    let fields = fast(FIELDS);
    let mut world = tank(&fields, EcosystemMode::Full);
    let before = world.field(TEMPERATURE).values().to_vec();
    world.set_heater_target(15.0);
    run(&mut world, 120);
    // Room-temperature water is already above the target: nothing happens.
    assert_eq!(world.field(TEMPERATURE).values(), before);

    // A warm tank cools to the room, not to the target, with or without a
    // heater, and exactly as it would with the heater off.
    warm(&mut world, 6.0);
    let mut off = world.clone();
    off.set_heater_on(false);
    run(&mut world, 1200);
    run(&mut off, 1200);
    assert_eq!(
        world.field(TEMPERATURE).values(),
        off.field(TEMPERATURE).values()
    );
    assert!(water(&world).iter().all(|&v| v > AMBIENT - 1e-3));
}

#[test]
fn lowering_the_target_lets_the_tank_drift_down_and_hold_it() {
    let mut world = tank(&fast(FIELDS), EcosystemMode::Full);
    world.set_heater_target(28.0);
    run(&mut world, 600);
    assert!(water(&world).iter().all(|&v| (v - 28.0).abs() < 1e-6));
    world.set_heater_target(25.0);
    // The heater never cools: the water drifts down through the walls, and
    // is still above the new target a while later.
    let mut last = mean(&water(&world));
    for _ in 0..3 {
        run(&mut world, 5);
        let now = mean(&water(&world));
        assert!(now < last, "{last} -> {now}");
        assert!(now > 25.0, "{now}");
        last = now;
    }
    // The water settles on the new target and the heater holds it there:
    // nothing is cooled below it, and the room (20 °C) never pulls it lower.
    run(&mut world, 3600);
    let settled = water(&world);
    assert!(
        settled.iter().all(|&v| (25.0 - 1e-6..25.001).contains(&v)),
        "{settled:?}"
    );
    run(&mut world, 600);
    assert!(water(&world).iter().all(|&v| v >= 25.0 - 1e-6));
    assert!(mean(&water(&world)) < mean(&settled) + 1e-6);
    assert_eq!(world.awake_chunks(), 0);
}

#[test]
fn each_boundary_exchanges_heat_with_the_room_through_its_own_rate() {
    // No diffusion, so only the cells on a boundary can change.
    let base = with_temperature_diffusion(&fast(FIELDS), "0.0");
    let base = with_rates(
        &base,
        &["surface_exchange", "wall_exchange", "bottom_exchange"],
        "0.0",
    );
    let (fw, fh) = (WIDTH / FIELD_SCALE, HEIGHT / FIELD_SCALE);
    let surface_row = SURFACE / FIELD_SCALE;
    let on_surface = |fx: usize, fy: usize| fy == surface_row && fx < fw;
    let on_wall = |fx: usize, fy: usize| (fx == 0 || fx + 1 == fw) && fy >= surface_row;
    let on_bottom = |_: usize, fy: usize| fy + 1 == fh;
    let boundaries: [(&str, OnBoundary); 3] = [
        ("surface_exchange", &on_surface),
        ("wall_exchange", &on_wall),
        ("bottom_exchange", &on_bottom),
    ];
    for (key, on) in boundaries {
        let fields = with_temperature(&base, key, "0.05");
        let mut world = tank(&fields, EcosystemMode::Full);
        world.set_heater_on(false);
        warm(&mut world, 5.0);
        let before = world.field(TEMPERATURE).values().to_vec();
        run(&mut world, 5);
        let field = world.field(TEMPERATURE);
        let mut cooled = 0;
        for fy in surface_row..fh {
            for fx in 0..fw {
                let (now, then) = (field.get(fx, fy), before[fy * fw + fx]);
                if on(fx, fy) {
                    assert!(now < then, "{key}: ({fx}, {fy}) {then} -> {now}");
                    assert!(now > AMBIENT);
                    cooled += 1;
                } else {
                    assert_eq!(now.to_bits(), then.to_bits(), "{key}: ({fx}, {fy})");
                }
            }
        }
        assert!(cooled > 0, "{key}");
    }
}

#[test]
fn heat_from_the_walls_reaches_the_interior_by_diffusion() {
    let fields = with_rates(&fast(FIELDS), &["heater_rate"], "0.0");
    let mut world = tank(&fields, EcosystemMode::Full);
    world.set_heater_on(false);
    warm(&mut world, 5.0);
    run(&mut world, 5);
    let field = world.field(TEMPERATURE);
    let (edge, middle) = (field.get(0, 8), field.get(10, 8));
    assert!(edge < middle, "{edge} vs {middle}");
    run(&mut world, 120);
    let field = world.field(TEMPERATURE);
    assert!(
        field.get(10, 8) < AMBIENT + 5.0 - 0.5,
        "{}",
        field.get(10, 8)
    );
}

#[test]
fn a_brim_full_tank_has_no_surface_to_exchange_through() {
    // Only the surface rate is on, and there is no heater.
    let fields = with_rates(&fast(FIELDS), &["wall_exchange", "bottom_exchange"], "0.0");
    let mut world = tank_at(&fields, EcosystemMode::Full, 1.0);
    assert_eq!(world.surface_row(), 0);
    world.set_heater_on(false);
    warm(&mut world, 5.0);
    let before = world.field(TEMPERATURE).values().to_vec();
    run(&mut world, 30);
    // A surface pass at row 0 would cool the top row.
    assert_eq!(world.field(TEMPERATURE).values(), before);
    // The walls still exchange, and the heater still warms.
    let mut walled = tank_at(&fast(FIELDS), EcosystemMode::Full, 1.0);
    walled.set_heater_target(30.0);
    run(&mut walled, 60);
    assert!(
        walled
            .field(TEMPERATURE)
            .values()
            .iter()
            .all(|&v| v.is_finite() && v > AMBIENT + 3.0)
    );
}

#[test]
fn heating_adds_no_field_version_bumps_and_wakes_no_chunks() {
    let steps = |fields: &str| {
        let mut world = tank(fields, EcosystemMode::Full);
        world.set_heater_target(30.0);
        run(&mut world, 2);
        let versions = (0..8)
            .map(|_| {
                let before = world.fields_version();
                for _ in 0..FIELD_EVERY {
                    world.tick();
                }
                world.fields_version() - before
            })
            .collect::<Vec<_>>();
        assert_eq!(world.awake_chunks(), 0);
        (versions, mean(&water(&world)))
    };
    let (warm_versions, warmed) = steps(&fast(FIELDS));
    let (idle_versions, idle) = steps(&with_rates(FIELDS, &RATES, "0.0"));
    assert!(
        warmed > idle + 0.5,
        "the heater has to run: {warmed} vs {idle}"
    );
    // Nutrient and CO₂ bump the version only when they step; temperature,
    // heated or not, adds nothing.
    assert_eq!(warm_versions, idle_versions);
}

#[test]
fn heat_is_exchanged_on_live_ticks_only_so_catch_up_leaves_it_alone() {
    let mut world = tank(&fast(FIELDS), EcosystemMode::Full);
    let before = world.field(TEMPERATURE).values().to_vec();
    world.catch_up(300);
    // The heater is on at 25 °C and the water is at 22, but away time only
    // diffuses, so an even field stays as it was.
    assert_eq!(world.field(TEMPERATURE).values(), before);
    // Nor does it cool a warm tank towards the room, with the heater off.
    world.set_heater_on(false);
    warm(&mut world, 4.0);
    let warmed = world.field(TEMPERATURE).total();
    world.catch_up(300);
    let after = world.field(TEMPERATURE).total();
    assert!((after - warmed).abs() < 1e-2, "{warmed} -> {after}");
}

#[test]
fn the_heater_setting_is_saved_and_older_saves_load_the_default() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    world.set_heater_on(false);
    world.set_heater_target(27.5);
    run(&mut world, 2);
    let bytes = save::encode(&world);
    assert_eq!(save::check(&bytes), Ok(save::FORMAT_VERSION));
    let loaded = save::decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
    assert_eq!(
        loaded.heater(),
        Heater {
            on: false,
            target: 27.5
        }
    );
    assert_eq!(loaded.state_hash(), world.state_hash());

    // The setting is kept (and inert) in Simple mode, so it survives a
    // round trip there too and comes back when Full mode is turned on.
    let mut simple = tank(FIELDS, EcosystemMode::Simple);
    simple.set_heater_target(31.0);
    let mut loaded =
        save::decode(&save::encode(&simple), MaterialTable::builtin().unwrap()).unwrap();
    assert_eq!(loaded.ecosystem_mode(), EcosystemMode::Simple);
    loaded.set_ecosystem_mode(EcosystemMode::Full);
    assert!((loaded.heater().target - 31.0).abs() < f32::EPSILON);
    assert!(loaded.heater().on);
}

#[test]
fn the_heater_is_in_the_full_hash_but_not_the_simple_one() {
    let mut full = tank(FIELDS, EcosystemMode::Full);
    let mut simple = tank(FIELDS, EcosystemMode::Simple);
    let (full_hash, simple_hash) = (full.state_hash(), simple.state_hash());
    full.set_heater_on(false);
    simple.set_heater_on(false);
    assert_ne!(full.state_hash(), full_hash);
    assert_eq!(simple.state_hash(), simple_hash);
    full.set_heater_on(true);
    assert_eq!(full.state_hash(), full_hash);
    full.set_heater_target(30.0);
    simple.set_heater_target(30.0);
    assert_ne!(full.state_hash(), full_hash);
    assert_eq!(simple.state_hash(), simple_hash);
}

#[test]
fn temperature_rates_and_the_heater_are_inert_in_simple_mode() {
    let disabled = with_rates(FIELDS, &RATES, "0.0");
    let stocked = |fields: &str| {
        let mut tank = tank(fields, EcosystemMode::Simple);
        stock(&mut tank);
        let soil = tank.materials().id("aquasoil").unwrap();
        let bed = Rect {
            x0: 0,
            y0: 88,
            x1: WIDTH,
            y1: HEIGHT,
        };
        tank.fill_rect(bed, soil, Brush::Replace).unwrap();
        assert!(
            tank.add_device(DeviceKind::InternalFilter, 0, 16, false)
                .unwrap()
                .is_some()
        );
        tank
    };
    let mut simple = stocked(FIELDS);
    let mut control = stocked(&disabled);
    control.set_heater_on(false);
    control.set_heater_target(33.0);
    for minute in [12 * 60, 0] {
        for tank in [&mut simple, &mut control] {
            tank.set_time_of_day(minute);
            run(tank, 15);
        }
        assert_eq!(simple.state_hash(), control.state_hash());
    }
    assert!(simple.try_field(TEMPERATURE).is_none());
}

#[test]
fn the_script_world_table_sets_the_heater() {
    let build = |settings: &str| {
        Script::parse(&format!(
            "[world]\nwidth = 80\nheight = 60\necosystem_mode = 'full'\n{settings}"
        ))
        .unwrap()
        .build_world(7)
        .unwrap()
    };
    assert_eq!(
        build("").heater(),
        Heater {
            on: true,
            target: 25.0
        }
    );
    assert_eq!(
        build("heater = false\nheater_target = 27.5").heater(),
        Heater {
            on: false,
            target: 27.5
        }
    );
    assert!(build("heater_target = 30").heater().on);
    for bad in [
        "heater_target = 5",
        "heater_target = 40",
        "heater_target = nan",
    ] {
        let source = format!("[world]\n{bad}");
        assert!(
            matches!(Script::parse(&source), Err(ScriptError::BadHeaterTarget)),
            "{bad}"
        );
    }
    assert!(Script::parse("[world]\nheater = 'warm'").is_err());
}

#[test]
fn temperature_settings_reject_negative_nonfinite_and_out_of_range_values() {
    let materials = MaterialTable::builtin().unwrap();
    for (key, invalid) in [
        ("heater_target", "9.0"),
        ("heater_target", "36.0"),
        ("heater_target", "nan"),
        ("heater_rate", "-0.1"),
        ("heater_rate", "11.0"),
        ("heater_rate", "inf"),
        ("surface_exchange", "-0.1"),
        ("surface_exchange", "1.5"),
        ("wall_exchange", "nan"),
        ("bottom_exchange", "inf"),
    ] {
        let fields = with_temperature(FIELDS, key, invalid);
        let error = Ecology::from_toml("", &fields, &materials, true).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("ecosystem.temperature.{key}")),
            "{key} = {invalid}: {error}"
        );
    }
    // The ends of the ranges are fine.
    for (key, value) in [
        ("heater_target", "10.0"),
        ("heater_target", "35.0"),
        ("heater_rate", "0.0"),
        ("heater_rate", "10.0"),
        ("surface_exchange", "1.0"),
    ] {
        let fields = with_temperature(FIELDS, key, value);
        Ecology::from_toml("", &fields, &materials, true).unwrap();
    }
}

#[test]
fn a_fields_file_without_the_temperature_table_inherits_the_builtin_rates() {
    let fields = FIELDS.replace("\r\n", "\n");
    let (head, rest) = fields.split_once("\n[ecosystem.temperature]\n").unwrap();
    let (_, tail) = rest.split_once("\n[").unwrap();
    let without = format!("{head}\n[{tail}");
    assert!(!without.contains("[ecosystem.temperature]"));
    assert_ne!(without, fields);
    // Built-in rates are the shipped ones, so both tanks behave alike.
    let run_tank = |fields: &str| {
        let mut world = tank(fields, EcosystemMode::Full);
        run(&mut world, 30);
        (world.heater(), world.state_hash())
    };
    assert_eq!(run_tank(&fields), run_tank(&without));
    // The shipped file keeps the documented default.
    assert_eq!(run_tank(&without).0.target.to_bits(), 25.0_f32.to_bits());
}
