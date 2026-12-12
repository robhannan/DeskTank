//! Full-mode temperature and the heater device (`docs/spec/world.md` §2.3,
//! E1c; `docs/spec/devices.md`, #662): the water exchanges heat with the room
//! through the surface and the walls, so a tank with no heater rests at room
//! temperature, and a heater's thermostat warms the water at its cells to its
//! own target without ever cooling it. Simple mode never touches any of it.

use desktank_sim::field::{FIELD_EVERY, FIELD_SCALE};
use desktank_sim::{
    Brush, DEFAULT_HEATER_TARGET, DaylightSchedule, DeviceId, DeviceKind, Ecology, EcosystemMode,
    FieldKind, FilterSize, HEATER_TARGET_RANGE, HEATER_TARGET_STEP, MaterialTable, Rect, Script,
    ScriptError, TICKS_PER_SECOND, Traits, World, WorldConfig, save,
};

const FIELDS: &str = include_str!("../../../../assets/fields.toml");
const REACTIONS: &str = include_str!("../../../../assets/reactions.toml");
const WIDTH: usize = 160;
const HEIGHT: usize = 96;
const SURFACE: usize = 16;
/// A column on the right glass.
const RIGHT_EDGE: i64 = 159;
/// Whether a field cell `(fx, fy)` lies on a boundary.
type OnBoundary<'a> = &'a dyn Fn(usize, usize) -> bool;

const TEMPERATURE: FieldKind = FieldKind::Temperature;
const AMBIENT: f32 = 20.0;
const RATES: [&str; 4] = [
    "heater_rate_per_watt",
    "surface_exchange",
    "wall_exchange",
    "bottom_exchange",
];
const SIZES: [FilterSize; 4] = FilterSize::ALL;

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

/// Heat is exchanged fast enough to watch in a test tank, through every
/// boundary.
fn fast(fields: &str) -> String {
    ["surface_exchange", "wall_exchange", "bottom_exchange"]
        .iter()
        .fold(fields.to_owned(), |fields, key| {
            with_temperature(&fields, key, "0.02")
        })
}

fn tank_at(fields: &str, mode: EcosystemMode, water_level: f32) -> World {
    tank_wide(fields, mode, WIDTH, water_level)
}

fn tank_wide(fields: &str, mode: EcosystemMode, width: usize, water_level: f32) -> World {
    let materials = MaterialTable::builtin().unwrap();
    let ecology = Ecology::from_toml(REACTIONS, fields, &materials, true).unwrap();
    let mut world = World::with_ecology(
        WorldConfig {
            width,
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

/// Ticks `world` through exactly one field step.
fn one_field_step(world: &mut World) {
    for _ in 0..FIELD_EVERY {
        world.tick();
    }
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

/// A heater of `size` on the left glass at the top of the water, set to
/// `target` °C.
fn heater(world: &mut World, size: FilterSize, target: f32) -> DeviceId {
    let id = world
        .add_device_sized(DeviceKind::Heater, size, 0, 0, false)
        .unwrap()
        .expect("the heater fits");
    assert_eq!(world.set_heater_target(id, target), Some(target));
    id
}

/// The field cell at the middle of heater `id`'s tube.
fn sensing(world: &World, id: DeviceId) -> f32 {
    let d = world.device(id).unwrap();
    let art = world.device_kinds().for_device(d);
    world
        .field(TEMPERATURE)
        .at_cell(d.x + art.size.0 / 2, d.y + art.size.1 / 2)
}

/// Seconds until the mean water temperature reaches `to` (at most
/// `limit`), stepping one second at a time.
fn seconds_to(world: &mut World, to: f32, limit: u32) -> Option<u32> {
    (1..=limit).find(|_| {
        run(world, 1);
        mean(&water(world)) >= to
    })
}

#[test]
fn a_full_tank_without_a_heater_rests_at_room_temperature() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let before = world.field(TEMPERATURE).values().to_vec();
    assert!(before.iter().all(|&v| (v - AMBIENT).abs() < f32::EPSILON));
    // (The other fields settle in the first few seconds.)
    run(&mut world, 10);
    let version = world.fields_version();
    run(&mut world, 3600);
    // Nothing warms it, and the room exchange of water already at the room's
    // temperature changes no bits, so it stays exactly where it started.
    assert_eq!(world.field(TEMPERATURE).values(), before);
    assert_eq!(world.fields_version(), version);
    assert_eq!(world.awake_chunks(), 0);
}

#[test]
fn a_heater_warms_the_water_beside_it_first_then_the_whole_tank() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Medium, 25.0);
    assert_eq!(
        world.device(id).unwrap().target.to_bits(),
        25.0_f32.to_bits()
    );
    let field = |world: &World, fx: usize, fy: usize| world.field(TEMPERATURE).get(fx, fy);
    let (near, far) = ((0, 6), (WIDTH / FIELD_SCALE - 1, 6));
    run(&mut world, 30);
    // Half a minute in, the water at the glass is warm and the far end is
    // still at the room's temperature.
    assert!(field(&world, near.0, near.1) > AMBIENT + 2.0);
    assert!((field(&world, far.0, far.1) - AMBIENT).abs() < 0.01);
    let mut last = mean(&water(&world));
    for _ in 0..4 {
        run(&mut world, 120);
        let now = mean(&water(&world));
        assert!(now > last + 0.3, "{last} -> {now}");
        last = now;
        // The thermostat never lets the water pass its target.
        assert!(water(&world).iter().all(|&v| v <= 25.0));
    }
    // The far end follows by diffusion.
    assert!(field(&world, far.0, far.1) > AMBIENT + 0.3);
    run(&mut world, 3600);
    let settled = water(&world);
    assert!(settled.iter().all(|&v| v <= 25.0));
    // The whole tank ends up near the target, a little under: the room
    // keeps drawing heat out through the walls and the surface.
    assert!(mean(&settled) > 24.0, "{}", mean(&settled));
    assert!(settled.iter().copied().fold(99.0_f32, f32::min) > 23.5);
    assert_eq!(world.awake_chunks(), 0);
}

#[test]
fn warm_up_times_for_a_100_w_heater_in_the_default_tank() {
    // 20 to 25 °C is a diffusion-limited climb: the water beside the heater
    // is at the target within seconds, and the mean follows it in minutes.
    let mut world = tank(FIELDS, EcosystemMode::Full);
    heater(&mut world, FilterSize::Medium, 25.0);
    let mut elapsed = 0;
    let to = [21.0, 22.0, 23.0].map(|t| {
        elapsed += seconds_to(&mut world, t, 1800).unwrap();
        elapsed
    });
    println!(
        "100 W: +1 °C in {} s, +2 °C in {} s, +3 °C in {} s",
        to[0], to[1], to[2]
    );
    assert!(to[0] < 150 && to[1] < 360 && to[2] < 720, "{to:?}");
}

#[test]
fn removing_the_heater_lets_the_tank_drift_back_to_room_temperature() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Medium, 25.0);
    run(&mut world, 3600);
    let warmed = mean(&water(&world));
    assert!(warmed > 24.0);
    assert!(world.remove_device(id));
    let mut last = warmed;
    for _ in 0..4 {
        run(&mut world, 600);
        let now = mean(&water(&world));
        assert!(now < last, "{last} -> {now}");
        assert!(now > AMBIENT);
        last = now;
    }
    // The room takes the heat back through the walls and the surface, and
    // nothing holds the tank above it any more.
    run(&mut world, 4 * 3600);
    assert!(
        water(&world).iter().all(|&v| (v - AMBIENT).abs() < 0.1),
        "{:?}",
        water(&world)
    );
}

#[test]
fn a_bigger_heater_warms_the_tank_faster() {
    let times = SIZES.map(|size| {
        let mut world = tank(FIELDS, EcosystemMode::Full);
        heater(&mut world, size, 25.0);
        seconds_to(&mut world, 22.0, 3600).unwrap()
    });
    println!("seconds to +2 °C at 50, 100, 200 and 300 W: {times:?}");
    // Each size is quicker than the one before, and a 300 W heater is more
    // than twice as quick as a 50 W one.
    assert!(times.windows(2).all(|pair| pair[1] < pair[0]), "{times:?}");
    assert!(times[3] * 2 < times[0], "{times:?}");
}

#[test]
fn a_heater_too_small_for_the_room_gap_settles_below_its_target() {
    // A wide tank loses heat through a long surface, so a 50 W heater can't
    // hold it 12 °C above the room, though a 300 W one gets much closer.
    let target = 32.0;
    // Well-mixed water (a quick diffusion, as a filter's current gives)
    // spreads the heat evenly, so the heater's power is what limits it.
    let fields = with_temperature_diffusion(FIELDS, "40.0");
    let settle = |size| {
        let mut world = tank_wide(&fields, EcosystemMode::Full, 320, 0.833_333_3);
        heater(&mut world, size, target);
        run(&mut world, 4 * 3600);
        let water = water(&world);
        (mean(&water), water.iter().copied().fold(0.0_f32, f32::max))
    };
    let small = settle(FilterSize::Small);
    let large = settle(FilterSize::ExtraLarge);
    println!("(mean, max) {small:?} at 50 W and {large:?} at 300 W for a target of {target}");
    // The 50 W heater can't even bring the water at its own tube to the
    // target, and the tank as a whole sits well under it; the 300 W heater
    // holds its tube at the target and warms the tank more.
    assert!(
        small.1 < target - 1.0 && small.0 < target - 3.0,
        "{small:?}"
    );
    assert!(large.1 > target - 0.2, "{large:?}");
    assert!(large.0 > small.0 + 1.0, "{small:?} vs {large:?}");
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
    let mut world = tank(&fast(FIELDS), EcosystemMode::Full);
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
    // Only the surface rate is on.
    let fields = with_rates(&fast(FIELDS), &["wall_exchange", "bottom_exchange"], "0.0");
    let mut world = tank_at(&fields, EcosystemMode::Full, 1.0);
    assert_eq!(world.surface_row(), 0);
    warm(&mut world, 5.0);
    let before = world.field(TEMPERATURE).values().to_vec();
    run(&mut world, 30);
    // A surface pass at row 0 would cool the top row.
    assert_eq!(world.field(TEMPERATURE).values(), before);
    // The walls still exchange, and a heater still warms it.
    let mut walled = tank_at(&fast(FIELDS), EcosystemMode::Full, 1.0);
    let id = heater(&mut walled, FilterSize::ExtraLarge, 30.0);
    run(&mut walled, 60);
    assert!(walled.device(id).unwrap().heating);
    assert!(
        walled
            .field(TEMPERATURE)
            .values()
            .iter()
            .all(|&v| v.is_finite() && v >= AMBIENT)
    );
    assert!(walled.field(TEMPERATURE).get(0, 6) > AMBIENT + 3.0);
}

#[test]
fn the_heater_never_cools_even_when_the_water_is_above_its_target() {
    let mut world = tank(&fast(FIELDS), EcosystemMode::Full);
    let id = heater(
        &mut world,
        FilterSize::ExtraLarge,
        *HEATER_TARGET_RANGE.start(),
    );
    // A target below the room: nothing to do, and nothing happens. (The
    // heater never switches on in this test; the case where it is on while
    // a cell of its tube is hotter is the next test.)
    let before = world.field(TEMPERATURE).values().to_vec();
    run(&mut world, 120);
    assert_eq!(world.field(TEMPERATURE).values(), before);
    assert!(!world.device(id).unwrap().heating);

    // Warm water above the target cools to the room exactly as it would with
    // no heater, never below.
    warm(&mut world, 6.0);
    // (The same heater with no power; its body, not its heat, is what
    // changes the exchange beside it.)
    let mut bare = tank(
        &with_rates(&fast(FIELDS), &["heater_rate_per_watt"], "0.0"),
        EcosystemMode::Full,
    );
    heater(
        &mut bare,
        FilterSize::ExtraLarge,
        *HEATER_TARGET_RANGE.start(),
    );
    warm(&mut bare, 6.0);
    run(&mut world, 1200);
    run(&mut bare, 1200);
    assert_eq!(
        world.field(TEMPERATURE).values(),
        bare.field(TEMPERATURE).values()
    );
    assert!(water(&world).iter().all(|&v| v > AMBIENT - 1e-3));
}

#[test]
fn a_heater_warming_one_cell_never_lowers_a_hotter_cell_of_its_footprint() {
    // The sensing cell (the middle of the tube) is cold, so the heater is on;
    // a cell at the top of the same tube is already above the target and
    // must be left alone while the rest of the tube warms.
    let build = |rate: &str| {
        let fields = with_rates(FIELDS, &["heater_rate_per_watt"], rate);
        let mut world = tank(&fields, EcosystemMode::Full);
        let id = heater(&mut world, FilterSize::Medium, 25.0);
        let d = *world.device(id).unwrap();
        world.add_to_field(TEMPERATURE, d.x, d.y, 10.0);
        (world, id, d.y / FIELD_SCALE)
    };
    let (mut world, id, top) = build("0.04");
    let (mut bare, _, _) = build("0.0");
    assert!(world.field(TEMPERATURE).get(0, top) > 29.0);
    one_field_step(&mut world);
    one_field_step(&mut bare);
    assert!(world.device(id).unwrap().heating);
    // The cold part of the tube is warmed ...
    assert!(sensing(&world, id) > sensing(&bare, id) + 0.001);
    // ... and the hot cell is no cooler than the heat-less twin's (the warm
    // neighbours can only add to it), nowhere near pulled down to the target.
    let (hot, bare_hot) = (
        world.field(TEMPERATURE).get(0, top),
        bare.field(TEMPERATURE).get(0, top),
    );
    assert!(hot >= bare_hot && hot > 28.0, "{hot} vs {bare_hot}");
}

#[test]
fn lowering_a_heaters_target_lets_the_tank_drift_down_to_it() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::ExtraLarge, 28.0);
    run(&mut world, 3600);
    let hot = mean(&water(&world));
    assert!(hot > 26.0, "{hot}");
    assert_eq!(world.set_heater_target(id, 24.0), Some(24.0));
    // It doesn't cool: the water above the new target only drifts down
    // through the walls, and the heater holds what is left at the target.
    run(&mut world, 600);
    let now = mean(&water(&world));
    assert!(now < hot && now > 24.0, "{hot} -> {now}");
    run(&mut world, 3 * 3600);
    let settled = water(&world);
    assert!(settled.iter().all(|&v| v < 24.0 + 0.01), "{settled:?}");
    assert!(mean(&settled) > 23.0);
}

#[test]
fn a_heaters_lamp_is_lit_only_while_it_adds_heat() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Medium, 25.0);
    let heating = |world: &World| world.device(id).unwrap().heating;
    assert!(!heating(&world), "the lamp is off before the first step");
    let (mut on, mut off) = (0, 0);
    run(&mut world, 1);
    assert!(heating(&world));
    for _ in 0..600 * TICKS_PER_SECOND / u32::try_from(FIELD_EVERY).unwrap() {
        for _ in 0..FIELD_EVERY {
            world.tick();
        }
        if heating(&world) {
            on += 1;
        } else {
            off += 1;
        }
        // Lit means below target at its sensing cell on that step, so it
        // never lights once the water there has warmed to the target and
        // stays there for good.
        assert!(sensing(&world, id) <= 25.0);
    }
    // The thermostat cycles: the sensing cell reaches the target within a
    // minute and the lamp goes out and comes on again as heat leaves.
    assert!(on > 100 && off > 100, "on {on} off {off}");

    // At a target below the room the lamp stays out.
    assert_eq!(world.set_heater_target(id, 18.0), Some(18.0));
    run(&mut world, 5);
    assert!(!heating(&world));
    // Water already warmer than the target all round leaves it out too: it
    // adds no heat and writes nothing, so no cell of its tube is pulled down
    // to the target.
    let mut warm_tank = tank(FIELDS, EcosystemMode::Full);
    let other = heater(&mut warm_tank, FilterSize::Medium, 25.0);
    warm(&mut warm_tank, 6.0);
    run(&mut warm_tank, 5);
    assert!(!warm_tank.device(other).unwrap().heating);
    assert!(sensing(&warm_tank, other) > 25.0);
    let d = *warm_tank.device(other).unwrap();
    let art = warm_tank.device_kinds().for_device(&d);
    let field = warm_tank.field(TEMPERATURE);
    for (x, y) in d.cells(art) {
        assert!(field.at_cell(x, y) > 25.5, "({x}, {y})");
    }
}

#[test]
fn a_heaters_lamp_holds_steady_while_the_tank_sits_near_its_target() {
    // A thermostat latches: it switches on below the band and stays on until
    // the target, so near the target the lamp doesn't flip every step on the
    // rounding left by diffusion.
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Medium, 25.0);
    run(&mut world, 600);
    let mut lamp = Vec::new();
    for _ in 0..300 {
        one_field_step(&mut world);
        lamp.push(world.device(id).unwrap().heating);
    }
    // It still cycles ...
    assert!(lamp.iter().any(|&on| on) && lamp.iter().any(|&on| !on));
    // ... but the lamp never goes out for a single step between two lit
    // ones, which is what a heater with no hysteresis does as the water
    // sits just under its threshold.
    assert!(
        !lamp.windows(3).any(|w| w == [true, false, true]),
        "{lamp:?}"
    );
}

#[test]
fn the_intake_guard_key_does_nothing_to_a_heater() {
    for mode in [EcosystemMode::Simple, EcosystemMode::Full] {
        let mut world = tank(FIELDS, mode);
        let id = heater(&mut world, FilterSize::Medium, 25.0);
        let before = world.state_hash();
        assert_eq!(world.toggle_device_intake_guard(id), Some(false));
        assert_eq!(world.toggle_device_intake_guard(id), Some(false));
        assert_eq!(world.state_hash(), before, "{mode:?}");
    }
    // A filter's guard still toggles.
    let mut world = tank(FIELDS, EcosystemMode::Simple);
    let filter = world
        .add_device(DeviceKind::InternalFilter, RIGHT_EDGE, 40, false)
        .unwrap()
        .unwrap();
    assert_eq!(world.toggle_device_intake_guard(filter), Some(true));
}

#[test]
fn target_steps_snap_to_half_degrees_and_stop_at_the_range() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Medium, 25.0);
    assert_eq!(HEATER_TARGET_STEP, 0.5);
    assert_eq!(world.step_heater_target(id, 1), Some(25.5));
    assert_eq!(world.step_heater_target(id, 3), Some(27.0));
    assert_eq!(world.step_heater_target(id, -4), Some(25.0));
    // A script's odd target snaps to the nearest half degree on a step.
    world.set_heater_target(id, 24.3).unwrap();
    assert_eq!(world.step_heater_target(id, 0), Some(24.5));
    world.set_heater_target(id, 24.2).unwrap();
    assert_eq!(world.step_heater_target(id, 1), Some(24.5));
    // It stops at either end of the range.
    assert_eq!(world.step_heater_target(id, 1000), Some(32.0));
    assert_eq!(world.step_heater_target(id, -1000), Some(18.0));
    assert_eq!(world.step_heater_target(id, i32::MAX), Some(32.0));
    // Only a heater has a target.
    let filter = world
        .add_device(DeviceKind::InternalFilter, RIGHT_EDGE, 40, false)
        .unwrap()
        .expect("the filter fits");
    assert_eq!(world.step_heater_target(filter, 1), None);
    assert_eq!(world.step_heater_target(DeviceId(999), 1), None);
}

#[test]
fn a_heaters_status_reads_the_water_at_its_sensing_cell_in_full_mode_only() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Large, 26.0);
    let status = world.device_status(id).unwrap().heater.unwrap();
    assert_eq!(
        (status.watts, status.target, status.heating),
        (200.0, 26.0, false)
    );
    assert_eq!(status.water, Some(sensing(&world, id)));
    assert!((status.water.unwrap() - AMBIENT).abs() < f32::EPSILON);
    // Warm water at the sensing cell shows, and the heater is at target.
    let d = *world.device(id).unwrap();
    let (w, h) = world.device_kinds().for_device(&d).size;
    world.add_to_field(TEMPERATURE, d.x + w / 2, d.y + h / 2, 7.0);
    let status = world.device_status(id).unwrap().heater.unwrap();
    assert!((status.water.unwrap() - 27.0).abs() < 0.01, "{status:?}");
    // Simple mode has no temperature to read.
    world.set_ecosystem_mode(EcosystemMode::Simple);
    let status = world.device_status(id).unwrap().heater.unwrap();
    assert_eq!((status.water, status.heating), (None, false));
    // Other devices have no heater status.
    let filter = world
        .add_device(DeviceKind::InternalFilter, RIGHT_EDGE, 40, false)
        .unwrap()
        .expect("the filter fits");
    assert!(world.device_status(filter).unwrap().heater.is_none());
}

#[test]
fn heaters_are_labelled_by_their_watts() {
    let kinds = desktank_sim::DeviceKinds::builtin().unwrap();
    let labels = FilterSize::ALL.map(|s| kinds.size_label(DeviceKind::Heater, s));
    assert_eq!(labels, ["50 W", "100 W", "200 W", "300 W"]);
    let filter = FilterSize::ALL.map(|s| kinds.size_label(DeviceKind::InternalFilter, s));
    // A size a filter doesn't offer is its nearest smaller one.
    assert_eq!(filter, ["Small", "Medium", "Large", "Large"]);
    assert_eq!(
        kinds.size_label(DeviceKind::Bubbler, FilterSize::Small),
        "Medium"
    );
    // The names toasts and spoken lines use.
    let name = |kind, size| kinds.size_name(kind, size);
    assert_eq!(
        name(DeviceKind::Heater, FilterSize::ExtraLarge),
        "300 W heater"
    );
    assert_eq!(name(DeviceKind::Heater, FilterSize::Medium), "100 W heater");
    assert_eq!(
        name(DeviceKind::SpongeFilter, FilterSize::Large),
        "Large filter"
    );
    assert_eq!(
        name(DeviceKind::InternalFilter, FilterSize::ExtraLarge),
        "Large filter"
    );
}

#[test]
fn the_lamp_version_counts_each_time_a_lamp_lights_or_goes_out() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Medium, 25.0);
    let before = world.lamps_version();
    // Lit on the first step, and a lit lamp that stays lit changes nothing.
    one_field_step(&mut world);
    assert!(world.device(id).unwrap().heating);
    assert_eq!(world.lamps_version(), before + 1);
    // A tank step with no field step in it, so no thermostat run.
    world.tick();
    assert_eq!(world.lamps_version(), before + 1);
    // A target below the water puts it out, once.
    world.set_heater_target(id, 18.0).unwrap();
    one_field_step(&mut world);
    one_field_step(&mut world);
    assert!(!world.device(id).unwrap().heating);
    assert_eq!(world.lamps_version(), before + 2);
    // Simple mode puts a lit lamp out, and counts it.
    world.set_heater_target(id, 25.0).unwrap();
    one_field_step(&mut world);
    assert!(world.device(id).unwrap().heating);
    world.set_ecosystem_mode(EcosystemMode::Simple);
    assert!(!world.device(id).unwrap().heating);
    assert_eq!(world.lamps_version(), before + 4);
}

#[test]
fn the_thermostat_reads_the_middle_of_the_tube() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Large, 25.0);
    let d = *world.device(id).unwrap();
    let (w, h) = world.device_kinds().for_device(&d).size;
    let (x, mid) = (d.x + w / 2, d.y + h / 2);
    let top = world.field(TEMPERATURE).get(0, d.y / FIELD_SCALE);
    assert!((top - AMBIENT).abs() < f32::EPSILON);
    // The water at the middle of the tube is above the target and the rest
    // is cold: the heater reads the middle, so it stays off.
    world.add_to_field(TEMPERATURE, x, mid, 6.0);
    one_field_step(&mut world);
    assert!(!world.device(id).unwrap().heating);
    assert!(world.field(TEMPERATURE).get(0, d.y / FIELD_SCALE) - AMBIENT < 0.5);
    // Cooler there than the target, with the rest of the tube warm, and it
    // heats.
    let mut other = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut other, FilterSize::Large, 25.0);
    for fy in d.y / FIELD_SCALE..(d.y + h) / FIELD_SCALE {
        if fy != mid / FIELD_SCALE {
            other.add_to_field(TEMPERATURE, x, fy * FIELD_SCALE, 6.0);
        }
    }
    one_field_step(&mut other);
    assert!(other.device(id).unwrap().heating);
    // It never cools: the warm water above the target along the rest of the
    // tube stays warm rather than being pulled back down to it.
    assert!(other.field(TEMPERATURE).get(0, d.y / FIELD_SCALE) > 25.3);
}

#[test]
fn a_filter_never_takes_the_heaters_extra_large_size() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let filter = world
        .add_device_sized(
            DeviceKind::InternalFilter,
            FilterSize::ExtraLarge,
            4,
            30,
            false,
        )
        .unwrap()
        .unwrap();
    assert_eq!(world.device(filter).unwrap().size, FilterSize::Large);
    assert!(world.set_device_size(filter, FilterSize::Small));
    assert!(world.set_device_size(filter, FilterSize::ExtraLarge));
    assert_eq!(world.device(filter).unwrap().size, FilterSize::Large);
    let bubbler = world
        .add_device_sized(DeviceKind::Bubbler, FilterSize::ExtraLarge, 80, 60, false)
        .unwrap()
        .unwrap();
    assert_eq!(world.device(bubbler).unwrap().size, FilterSize::Medium);
}

#[test]
fn a_heater_does_nothing_but_sit_there_in_simple_mode() {
    let mut world = tank(FIELDS, EcosystemMode::Simple);
    let id = heater(&mut world, FilterSize::ExtraLarge, 30.0);
    run(&mut world, 60);
    assert!(!world.device(id).unwrap().heating);
    assert!(world.try_field(TEMPERATURE).is_none());
    // Turning Full mode on starts it; turning Simple back on puts its lamp out.
    world.set_ecosystem_mode(EcosystemMode::Full);
    run(&mut world, 10);
    assert!(world.device(id).unwrap().heating);
    assert!(world.field(TEMPERATURE).get(0, 6) > AMBIENT);
    world.set_ecosystem_mode(EcosystemMode::Simple);
    assert!(!world.device(id).unwrap().heating);
    assert!(
        world
            .device_status(id)
            .unwrap()
            .heater
            .is_some_and(|h| !h.heating)
    );
}

#[test]
fn heating_adds_no_field_version_bumps_and_wakes_no_chunks() {
    let steps = |with_heater: bool| {
        let mut world = tank(FIELDS, EcosystemMode::Full);
        if with_heater {
            heater(&mut world, FilterSize::ExtraLarge, 30.0);
        }
        run(&mut world, 20);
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
    let (warm_versions, warmed) = steps(true);
    let (idle_versions, idle) = steps(false);
    assert!(
        warmed > idle + 0.3,
        "the heater has to run: {warmed} vs {idle}"
    );
    // Nutrient and CO₂ bump the version only when they step; temperature,
    // heated or not, adds nothing.
    assert_eq!(warm_versions, idle_versions);
}

#[test]
fn heat_is_added_on_live_ticks_only_so_catch_up_leaves_it_alone() {
    let mut world = tank(&fast(FIELDS), EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::ExtraLarge, 28.0);
    let before = world.field(TEMPERATURE).values().to_vec();
    world.catch_up(300);
    // The water is at 20 and the target is 28, but away time only diffuses,
    // so an even field stays as it was and the lamp stays out.
    assert_eq!(world.field(TEMPERATURE).values(), before);
    assert!(!world.device(id).unwrap().heating);
    // Nor does it cool a warm tank towards the room.
    let mut bare = tank(&fast(FIELDS), EcosystemMode::Full);
    warm(&mut bare, 4.0);
    let warmed = bare.field(TEMPERATURE).total();
    bare.catch_up(300);
    let after = bare.field(TEMPERATURE).total();
    assert!((after - warmed).abs() < 1e-2, "{warmed} -> {after}");
}

#[test]
fn a_heaters_size_and_target_are_saved_and_the_previous_format_loads() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let left = heater(&mut world, FilterSize::Large, 27.5);
    let right = world
        .add_device_sized(DeviceKind::Heater, FilterSize::Small, RIGHT_EDGE, 40, false)
        .unwrap()
        .unwrap();
    assert!(world.device(right).unwrap().facing_left);
    run(&mut world, 30);
    assert!(world.device(left).unwrap().heating);
    let bytes = save::encode(&world);
    assert_eq!(save::check(&bytes), Ok(save::FORMAT_VERSION));
    assert_eq!(save::FORMAT_VERSION, 31);
    let loaded = save::decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
    let look = |world: &World, id| {
        let d = world.device(id).unwrap();
        (d.size, d.target.to_bits(), d.facing_left)
    };
    assert_eq!(
        look(&loaded, left),
        (FilterSize::Large, 27.5_f32.to_bits(), false)
    );
    assert_eq!(
        look(&loaded, right),
        (FilterSize::Small, DEFAULT_HEATER_TARGET.to_bits(), true)
    );
    // The lamp is derived from the water, so it is neither saved nor hashed:
    // the loaded tank agrees with the one that saved it.
    assert!(!loaded.device(left).unwrap().heating);
    assert_eq!(loaded.state_hash(), world.state_hash());
    // And it carries on exactly as the original does.
    let mut original = world;
    let mut loaded = loaded;
    run(&mut original, 60);
    run(&mut loaded, 60);
    assert_eq!(loaded.state_hash(), original.state_hash());
    assert_eq!(
        loaded.field(TEMPERATURE).values(),
        original.field(TEMPERATURE).values()
    );
}

#[test]
fn a_heater_target_is_clamped_to_its_range_and_only_heaters_have_one() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Medium, 25.0);
    assert_eq!(
        world.set_heater_target(id, 99.0),
        Some(*HEATER_TARGET_RANGE.end())
    );
    assert_eq!(
        world.set_heater_target(id, -5.0),
        Some(*HEATER_TARGET_RANGE.start())
    );
    assert_eq!(
        world.set_heater_target(id, f32::NAN),
        Some(*HEATER_TARGET_RANGE.start())
    );
    assert_eq!(*HEATER_TARGET_RANGE.start(), 18.0);
    assert_eq!(*HEATER_TARGET_RANGE.end(), 32.0);
    let filter = world
        .add_device(DeviceKind::InternalFilter, RIGHT_EDGE, 40, false)
        .unwrap()
        .unwrap();
    assert_eq!(world.set_heater_target(filter, 25.0), None);
    assert_eq!(world.set_heater_target(DeviceId(999), 25.0), None);
    // The status carries the heater's power, target and lamp.
    let status = world.device_status(id).unwrap();
    let heater_status = status.heater.unwrap();
    assert_eq!(heater_status.watts.to_bits(), 100.0_f32.to_bits());
    assert_eq!(
        heater_status.target.to_bits(),
        HEATER_TARGET_RANGE.start().to_bits()
    );
    assert!(status.sizeable && !status.is_filter);
    assert_eq!(world.device_status(filter).unwrap().heater, None);
}

#[test]
fn a_heater_is_resized_at_its_mount_keeping_its_target() {
    let mut world = tank(FIELDS, EcosystemMode::Full);
    let id = heater(&mut world, FilterSize::Medium, 27.0);
    let height = |world: &World| {
        let d = world.device(id).unwrap();
        world.device_kinds().for_device(d).size.1
    };
    assert_eq!(height(&world), 50);
    for (size, rows, watts) in [
        (FilterSize::ExtraLarge, 71, 300.0),
        (FilterSize::Small, 41, 50.0),
        (FilterSize::Large, 59, 200.0),
    ] {
        assert!(world.set_device_size(id, size), "{size:?}");
        assert_eq!(height(&world), rows);
        let d = world.device(id).unwrap();
        assert_eq!((d.size, d.target.to_bits()), (size, 27.0_f32.to_bits()));
        assert_eq!(
            world.device_status(id).unwrap().heater.unwrap().watts,
            watts
        );
        // Its footprint cells follow it.
        assert_eq!(world.device_at(2, d.y), Some(id));
        assert_eq!(world.device_at(2, d.y + rows - 1), Some(id));
        assert_ne!(world.device_at(2, d.y + rows), Some(id));
    }
    // There is no room to grow below the 71 cells it needs here.
    assert!(!world.set_device_size(id, FilterSize::ExtraLarge) || height(&world) == 71);
}

#[test]
fn a_heater_in_simple_mode_hashes_as_a_device_and_nothing_more() {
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
        tank
    };
    let disabled = with_rates(FIELDS, &RATES, "0.0");
    let mut bare = stocked(FIELDS);
    let mut simple = stocked(FIELDS);
    let mut control = stocked(&disabled);
    let id = heater(&mut simple, FilterSize::ExtraLarge, 30.0);
    heater(&mut control, FilterSize::ExtraLarge, 30.0);
    // Placing it changes the hash, as any device does.
    assert_ne!(simple.state_hash(), bare.state_hash());
    // Its power and the room's exchange rates are inert in Simple mode, and
    // so is the heater: tanks that differ in them only stay identical.
    for minute in [12 * 60, 0] {
        for tank in [&mut simple, &mut control] {
            tank.set_time_of_day(minute);
            run(tank, 15);
        }
        assert_eq!(simple.state_hash(), control.state_hash());
    }
    assert!(simple.try_field(TEMPERATURE).is_none());
    assert!(!simple.device(id).unwrap().heating);
    // The target is the device's own setting, hashed with it in either mode.
    let before = simple.state_hash();
    simple.set_heater_target(id, 20.0);
    assert_ne!(simple.state_hash(), before);
    simple.set_heater_target(id, 30.0);
    assert_eq!(simple.state_hash(), before);
    // And a tank without one is as it was.
    run(&mut bare, 1);
}

#[test]
fn the_script_places_a_heater_with_a_size_and_a_target() {
    let build = |places: &str| {
        let source =
            format!("[world]\nwidth = 120\nheight = 100\necosystem_mode = 'full'\n{places}");
        let script = Script::parse(&source).unwrap();
        let mut world = script.build_world(7).unwrap();
        let mut player = script.player();
        player.apply(&mut world, 0).unwrap();
        world
    };
    let world = build(
        "[[place]]\ndevice = 'heater'\nx = 2\ny = 40\nsize = 'extra_large'\ntarget = 28.5\n\
         [[place]]\ndevice = 'heater'\nx = 118\ny = 40\n",
    );
    let mut heaters: Vec<_> = world
        .devices()
        .filter(|d| d.kind == DeviceKind::Heater)
        .collect();
    heaters.sort_by_key(|d| d.x);
    assert_eq!(heaters.len(), 2);
    let [left, right] = [heaters[0], heaters[1]];
    assert_eq!(
        (left.size, left.target.to_bits()),
        (FilterSize::ExtraLarge, 28.5_f32.to_bits())
    );
    assert_eq!(
        (right.size, right.target.to_bits()),
        (FilterSize::Medium, DEFAULT_HEATER_TARGET.to_bits())
    );
    for bad in [10.0, 17.9, 32.1] {
        let source = format!("[[place]]\ndevice = 'heater'\nx = 2\ny = 40\ntarget = {bad}");
        assert!(
            matches!(Script::parse(&source), Err(ScriptError::BadHeaterTarget)),
            "{bad}"
        );
    }
    assert!(matches!(
        Script::parse("[[place]]\ndevice = 'bubbler'\nx = 2\ny = 40\ntarget = 25"),
        Err(ScriptError::TargetWithoutHeater(_))
    ));
    // The tank-level keys are gone.
    for gone in ["heater = false", "heater_target = 27"] {
        assert!(
            Script::parse(&format!("[world]\n{gone}")).is_err(),
            "{gone}"
        );
    }
}

#[test]
fn temperature_settings_reject_negative_nonfinite_and_out_of_range_values() {
    let materials = MaterialTable::builtin().unwrap();
    for (key, invalid) in [
        ("heater_rate_per_watt", "-0.1"),
        ("heater_rate_per_watt", "1.5"),
        ("heater_rate_per_watt", "inf"),
        ("heater_rate_per_watt", "nan"),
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
        ("heater_rate_per_watt", "0.0"),
        ("heater_rate_per_watt", "1.0"),
        ("surface_exchange", "1.0"),
    ] {
        let fields = with_temperature(FIELDS, key, value);
        Ecology::from_toml("", &fields, &materials, true).unwrap();
    }
    // The tank-level heater's keys are gone.
    for key in ["heater_target", "heater_rate"] {
        let fields = FIELDS.replace(
            "\nheater_rate_per_watt = ",
            &format!("\n{key} = 25.0\nheater_rate_per_watt = "),
        );
        assert_ne!(fields, FIELDS);
        assert!(
            Ecology::from_toml("", &fields, &materials, true).is_err(),
            "{key}"
        );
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
        heater(&mut world, FilterSize::Medium, 25.0);
        run(&mut world, 30);
        world.state_hash()
    };
    assert_eq!(run_tank(&fields), run_tank(&without));
}
