//! Full-mode dissolved O₂ (`docs/spec/world.md` §2.3, E1c): plants make it
//! by day, creatures and decay use it, and the surface and bubblers pull it
//! towards saturation. Simple mode never touches it.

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
const O2: FieldKind = FieldKind::O2;
const RATES: [&str; 7] = [
    "creature_respiration",
    "plant_respiration",
    "photosynthesis",
    "decay",
    "surface_exchange",
    "agitation_exchange",
    "bubble_exchange",
];

/// `fields.toml` with one `[ecosystem.o2]` value replaced.
fn with_o2(fields: &str, key: &str, value: &str) -> String {
    // Windows checkouts may have CRLF line endings.
    let fields = fields.replace("\r\n", "\n");
    let (head, table) = fields.split_once("\n[ecosystem.o2]\n").unwrap();
    let (table, tail) = table.split_once("\n[").unwrap();
    let line = table
        .lines()
        .find(|line| line.starts_with(&format!("{key} = ")))
        .unwrap_or_else(|| panic!("{key}"));
    let edited = table.replacen(line, &format!("{key} = {value}"), 1);
    assert_ne!(edited, table, "{key} = {value}");
    format!("{head}\n[ecosystem.o2]\n{edited}\n[{tail}")
}

/// `fields.toml` with the O₂ diffusion (`[ecosystem.diffusion] o2`) replaced.
fn with_o2_diffusion(fields: &str, value: f32) -> String {
    let fields = fields.replace("\r\n", "\n");
    let edited = fields.replacen("\no2 = 24.0\n", &format!("\no2 = {value:?}\n"), 1);
    assert_ne!(edited, fields, "o2 diffusion {value}");
    edited
}

fn with_rates(fields: &str, keys: &[&str], value: &str) -> String {
    keys.iter().fold(fields.to_owned(), |fields, key| {
        with_o2(&fields, key, value)
    })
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

fn run(world: &mut World, seconds: u32) {
    for _ in 0..seconds * TICKS_PER_SECOND {
        world.tick();
    }
}

/// Moves every water field cell's O₂ by `amount` (negative to deplete),
/// from the tank's top water row down.
fn shift_o2(world: &mut World, amount: f32) {
    for y in (world.surface_row()..HEIGHT).step_by(FIELD_SCALE) {
        for x in (0..WIDTH).step_by(FIELD_SCALE) {
            world.add_to_field(O2, x, y, amount);
        }
    }
}

/// Adds `amount` of CO₂ to every water field cell, so plants aren't
/// CO₂-starved.
fn feed_co2(world: &mut World, amount: f32) {
    for y in (SURFACE..HEIGHT).step_by(FIELD_SCALE) {
        for x in (0..WIDTH).step_by(FIELD_SCALE) {
            world.add_to_field(FieldKind::Co2, x, y, amount);
        }
    }
}

fn mean_o2(world: &World) -> f64 {
    let field = world.field(O2);
    let wet = &field.values()[SURFACE / FIELD_SCALE * field.width()..];
    wet.iter().map(|&value| f64::from(value)).sum::<f64>()
        / f64::from(u32::try_from(wet.len()).unwrap())
}

#[test]
fn a_stocked_planted_tank_gains_o2_in_daylight_and_loses_it_at_night() {
    let planted = |fields: &str| {
        let mut tank = tank(fields, EcosystemMode::Full);
        stock(&mut tank);
        plant(&mut tank);
        // Photosynthesis needs CO₂ to take up.
        feed_co2(&mut tank, 0.5);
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
    let mut unlit = planted(&dark);
    // Start in saturated water, so the surface neither adds nor vents yet.
    let start = tank.field(O2).total();
    run(&mut tank, 40);
    run(&mut unlit, 40);
    let day_total = tank.field(O2).total();
    let control_total = unlit.field(O2).total();
    assert!(
        control_total < start - 0.5,
        "respiration without light: {start:.3} -> {control_total:.3}"
    );
    assert!(
        day_total > control_total + 1.0,
        "photosynthesis adds: {day_total:.3} vs {control_total:.3}"
    );
    assert!(day_total > start, "{start:.3} -> {day_total:.3}");

    // At night the same tank, with the surface exchange off so the total is
    // conserved, only uses O₂.
    let mut sealed = planted(&with_rates(
        FIELDS,
        &["surface_exchange", "agitation_exchange"],
        "0.0",
    ));
    sealed.set_time_of_day(0);
    let before = sealed.field(O2).total();
    run(&mut sealed, 40);
    let night_total = sealed.field(O2).total();
    assert!(
        night_total < before - 0.5,
        "night: {before:.3} -> {night_total:.3}"
    );
    let mut plants_only = sealed.clone();
    while let Some(creature) = plants_only.creatures().last() {
        assert!(plants_only.remove_creature(creature.id()));
    }
    let before = plants_only.field(O2).total();
    run(&mut plants_only, 40);
    assert!(plants_only.field(O2).total() < before, "plants respire too");
    assert!(tank.field(O2).values().iter().all(|&value| value >= 0.0));
    assert!(sealed.field(O2).values().iter().all(|&value| value >= 0.0));
}

#[test]
fn creatures_use_o2_in_proportion_to_their_length_and_never_go_below_zero() {
    let sealed = with_rates(FIELDS, &["surface_exchange", "agitation_exchange"], "0.0");
    let used_by = |name: &str| {
        let mut tank = tank(&sealed, EcosystemMode::Full);
        let species = tank.species().id(name).unwrap();
        let male = Traits {
            female: Some(false),
            ..Traits::default()
        };
        tank.add_creature_with_traits(species, 80, 40, male)
            .unwrap();
        let before = tank.field(O2).total();
        run(&mut tank, 20);
        let used = before - tank.field(O2).total();
        let length = f64::from(tank.species().get(species).unwrap().length_cm_of(false));
        (used, length)
    };
    let (tetra_used, tetra_cm) = used_by("neon_tetra");
    let (goldfish_used, goldfish_cm) = used_by("common_goldfish");
    assert!(tetra_used > 0.0);
    // 0.00035 per mm per second, over 20 s.
    let expected = tetra_cm * 10.0 * 0.00035 * 20.0;
    assert!(
        (tetra_used - expected).abs() < expected * 0.35,
        "used {tetra_used:.4}, expected about {expected:.4}"
    );
    let (ratio, length_ratio) = (goldfish_used / tetra_used, goldfish_cm / tetra_cm);
    assert!(
        (ratio / length_ratio - 1.0).abs() < 0.35,
        "use ratio {ratio:.2}, length ratio {length_ratio:.2}"
    );
    // Fully depleted water stays at zero, not negative.
    let mut tank = tank(&sealed, EcosystemMode::Full);
    stock(&mut tank);
    shift_o2(&mut tank, -2.0);
    run(&mut tank, 5);
    assert!(tank.field(O2).values().iter().all(|&value| value >= 0.0));
}

#[test]
fn bubblers_and_surface_agitation_restore_depleted_o2_faster_than_calm_water() {
    let depleted = |fields: &str, device: Option<DeviceKind>| {
        let mut tank = tank(fields, EcosystemMode::Full);
        if let Some(device) = device {
            let (x, y) = if device == DeviceKind::Bubbler {
                (66, 60)
            } else {
                (0, 16)
            };
            assert!(tank.add_device(device, x, y, false).unwrap().is_some());
        }
        shift_o2(&mut tank, -0.7);
        tank
    };
    let no_agitation = with_o2(FIELDS, "agitation_exchange", "0.0");
    let no_bubbles = with_o2(FIELDS, "bubble_exchange", "0.0");
    let mut calm = depleted(FIELDS, None);
    let mut filtered = depleted(FIELDS, Some(DeviceKind::InternalFilter));
    // A filter whose ripples don't exchange anything, to isolate the term.
    let mut ripples_only = depleted(&no_agitation, Some(DeviceKind::InternalFilter));
    let mut bubbled = depleted(FIELDS, Some(DeviceKind::Bubbler));
    // A bubbler whose bubbles dissolve no O₂.
    let mut silent = depleted(&no_bubbles, Some(DeviceKind::Bubbler));
    let start = mean_o2(&calm);
    for tank in [
        &mut calm,
        &mut filtered,
        &mut ripples_only,
        &mut bubbled,
        &mut silent,
    ] {
        run(tank, 60);
    }
    assert!(filtered.has_surface_current_ripples());
    let (calm, filtered, ripples_only, bubbled, silent) = (
        mean_o2(&calm),
        mean_o2(&filtered),
        mean_o2(&ripples_only),
        mean_o2(&bubbled),
        mean_o2(&silent),
    );
    assert!(
        calm > start,
        "the surface alone still refills: {start} {calm}"
    );
    assert!(
        filtered > calm + 0.01,
        "calm {calm:.4}, filtered {filtered:.4}"
    );
    assert!(
        filtered > ripples_only + 0.01,
        "agitation term: {ripples_only:.4} vs {filtered:.4}"
    );
    assert!(
        bubbled > calm + 0.01,
        "calm {calm:.4}, bubbled {bubbled:.4}"
    );
    assert!(
        bubbled > silent + 0.01,
        "bubble term: {silent:.4} vs {bubbled:.4}"
    );
    // Neither device overshoots saturation.
    assert!(bubbled < 1.0 && filtered < 1.0);
}

#[test]
fn decaying_waste_uses_o2_where_it_lies() {
    let local = with_o2(FIELDS, "surface_exchange", "0.0");
    let local = with_o2(&local, "agitation_exchange", "0.0");
    let local = with_o2_diffusion(&local, 0.0);
    let patch = |with_waste: bool| {
        let mut tank = tank(&local, EcosystemMode::Full);
        let sand = tank.materials().id("sand").unwrap();
        let ledge = Rect {
            x0: 40,
            y0: 88,
            x1: 56,
            y1: HEIGHT,
        };
        tank.fill_rect(ledge, sand, Brush::Replace).unwrap();
        if with_waste {
            let waste = tank.materials().id("waste").unwrap();
            // Eight by eight cells: one field cell's worth, resting on the ledge.
            let pile = Rect {
                x0: 40,
                y0: 80,
                x1: 48,
                y1: 88,
            };
            tank.fill_rect(pile, waste, Brush::Replace).unwrap();
        }
        run(&mut tank, 5);
        tank
    };
    let with_waste = patch(true);
    let control = patch(false);
    // With no diffusion the O₂ the pile uses comes from the field cells it
    // lies in; sum a band of them so the pile's footprint is covered.
    let near = |tank: &World| {
        let field = tank.field(O2);
        (3..10)
            .flat_map(|fx| (8..HEIGHT / FIELD_SCALE).map(move |fy| (fx, fy)))
            .map(|(fx, fy)| f64::from(field.get(fx, fy)))
            .sum::<f64>()
    };
    // 64 cells at 0.002 per second for 5 s.
    let expected = 64.0 * 0.002 * 5.0;
    let used = near(&control) - near(&with_waste);
    assert!(
        (used - expected).abs() < expected * 0.15,
        "used {used:.3}, expected about {expected:.3}"
    );
    let beside = (100, 86);
    let at = |tank: &World, (x, y)| tank.field(O2).at_cell(x, y);
    assert!((at(&with_waste, beside) - at(&control, beside)).abs() < 1e-6);
    assert!(
        (control.field(O2).total() - with_waste.field(O2).total() - used).abs() < 1e-3,
        "nothing but the pile uses O₂"
    );
}

#[test]
fn away_time_catch_up_leaves_o2_alone_as_decay_use_is_live_only() {
    let mut tank = tank(FIELDS, EcosystemMode::Full);
    let sand = tank.materials().id("sand").unwrap();
    let waste = tank.materials().id("waste").unwrap();
    let ledge = Rect {
        x0: 40,
        y0: 88,
        x1: 56,
        y1: HEIGHT,
    };
    tank.fill_rect(ledge, sand, Brush::Replace).unwrap();
    let pile = Rect {
        x0: 40,
        y0: 80,
        x1: 48,
        y1: 88,
    };
    tank.fill_rect(pile, waste, Brush::Replace).unwrap();
    run(&mut tank, 1);
    let before = tank.field(O2).total();
    tank.catch_up(60);
    // Diffusion keeps the total; nothing restores what decay would use.
    let after = tank.field(O2).total();
    assert!(
        (after - before).abs() < 1e-3,
        "catch-up: {before:.4} -> {after:.4}"
    );
}

#[test]
fn photosynthesis_makes_less_o2_in_a_co2_starved_tank() {
    // Seal the tank so only the plants change the total.
    let sealed = with_rates(FIELDS, &["surface_exchange", "agitation_exchange"], "0.0");
    let gain = |co2: f32| {
        let mut tank = tank(&sealed, EcosystemMode::Full);
        plant(&mut tank);
        feed_co2(&mut tank, co2);
        tank.set_time_of_day(12 * 60);
        shift_o2(&mut tank, -0.3);
        let before = tank.field(O2).total();
        run(&mut tank, 30);
        tank.field(O2).total() - before
    };
    let (starved, fed) = (gain(0.0), gain(0.5));
    assert!(fed > 0.0, "fed plants make O₂: {fed:.3}");
    assert!(
        starved < fed * 0.5,
        "starved {starved:.3} should be well under fed {fed:.3}"
    );
}

#[test]
fn surface_exchange_moves_o2_towards_saturation_from_either_side() {
    let fields = with_o2_diffusion(FIELDS, 0.0);
    let mut tank = tank(&fields, EcosystemMode::Full);
    run(&mut tank, 2);
    let (below, above, deep) = (
        (0, SURFACE),
        (FIELD_SCALE, SURFACE),
        (0, SURFACE + 4 * FIELD_SCALE),
    );
    tank.add_to_field(O2, below.0, below.1, -0.5);
    tank.add_to_field(O2, above.0, above.1, 0.5);
    tank.add_to_field(O2, deep.0, deep.1, -0.5);
    for _ in 0..FIELD_EVERY - 1 {
        tank.tick();
    }
    tank.tick();
    let field = tank.field(O2);
    let step = 0.025 * FIELD_DT;
    assert!((field.at_cell(below.0, below.1) - (0.5 + 0.5 * step)).abs() < 1e-6);
    assert!((field.at_cell(above.0, above.1) - (1.5 - 0.5 * step)).abs() < 1e-6);
    assert!((field.at_cell(deep.0, deep.1) - 0.5).abs() < 1e-6);
    assert_eq!(tank.awake_chunks(), 0);
}

#[test]
fn a_brim_full_tank_has_no_surface_to_exchange_through() {
    // Nothing else uses or makes O₂: no life, decay or current.
    let mut tank = tank_at(FIELDS, EcosystemMode::Full, 1.0);
    assert_eq!(tank.surface_row(), 0);
    // Deplete every row, the top one too: a surface pass at row 0 would
    // pull it back towards saturation and the total would rise.
    shift_o2(&mut tank, -0.5);
    assert!(tank.field(O2).at_cell(0, 0) < 0.6);
    let before = tank.field(O2).total();
    run(&mut tank, 5);
    assert!(tank.field(O2).values().iter().all(|&v| v.is_finite()));
    let after = tank.field(O2).total();
    assert!(
        (after - before).abs() < 1e-3,
        "O₂ is conserved without a surface: {before:.4} -> {after:.4}"
    );
}

#[test]
fn o2_rates_are_inert_in_simple_mode() {
    let disabled = with_rates(FIELDS, &RATES, "0.0");
    let stocked = |fields: &str| {
        let mut tank = tank(fields, EcosystemMode::Simple);
        stock(&mut tank);
        plant(&mut tank);
        let waste = tank.materials().id("waste").unwrap();
        let pile = Rect {
            x0: 40,
            y0: 80,
            x1: 48,
            y1: 82,
        };
        tank.fill_rect(pile, waste, Brush::Replace).unwrap();
        assert!(
            tank.add_device(DeviceKind::InternalFilter, 0, 16, false)
                .unwrap()
                .is_some()
        );
        assert!(
            tank.add_device(DeviceKind::Bubbler, 66, 60, false)
                .unwrap()
                .is_some()
        );
        shift_o2(&mut tank, -0.3);
        tank
    };
    let mut simple = stocked(FIELDS);
    let mut control = stocked(&disabled);
    for minute in [12 * 60, 0] {
        for tank in [&mut simple, &mut control] {
            tank.set_time_of_day(minute);
            run(tank, 15);
        }
        assert_eq!(simple.state_hash(), control.state_hash());
    }
    // Simple mode has no O₂ field to change.
    assert!(simple.try_field(O2).is_none());
}

#[test]
fn o2_exchange_adds_no_field_version_bumps_beyond_the_co2_ones() {
    let steps = |fields: &str| {
        let mut tank = tank(fields, EcosystemMode::Full);
        stock(&mut tank);
        plant(&mut tank);
        tank.set_time_of_day(12 * 60);
        shift_o2(&mut tank, -0.3);
        run(&mut tank, 2);
        (0..8)
            .map(|_| {
                let before = tank.fields_version();
                for _ in 0..FIELD_EVERY {
                    tank.tick();
                }
                tank.fields_version() - before
            })
            .collect::<Vec<_>>()
    };
    let with_o2 = steps(FIELDS);
    // CO₂ already bumps once per step; the O₂ rates must add nothing.
    let without_o2 = steps(&with_rates(FIELDS, &RATES, "0.0"));
    assert!(with_o2.iter().all(|&bumps| bumps <= 1), "{with_o2:?}");
    assert_eq!(with_o2, without_o2);
}

#[test]
fn full_o2_settings_reject_negative_nonfinite_and_out_of_range_values() {
    let materials = MaterialTable::builtin().unwrap();
    for (key, invalid) in [
        ("creature_respiration", "-0.1"),
        ("plant_respiration", "nan"),
        ("photosynthesis", "1.1"),
        ("decay", "-0.1"),
        ("surface_exchange", "inf"),
        ("agitation_exchange", "1.1"),
        ("bubble_exchange", "-1.0"),
    ] {
        let fields = with_o2(FIELDS, key, invalid);
        let error = Ecology::from_toml("", &fields, &materials, true).unwrap_err();
        assert!(
            error.to_string().contains(&format!("ecosystem.o2.{key}")),
            "{error}"
        );
    }
}

#[test]
fn a_fields_file_without_the_o2_table_inherits_the_builtin_rates() {
    let materials = MaterialTable::builtin().unwrap();
    let fields = FIELDS.replace("\r\n", "\n");
    let (head, rest) = fields.split_once("\n[ecosystem.o2]\n").unwrap();
    let (_, tail) = rest.split_once("\n[").unwrap();
    let without = format!("{head}\n[{tail}");
    assert!(!without.contains("[ecosystem.o2]"));
    assert_ne!(without, fields);
    // Built-in rates are the shipped ones, so both tanks behave alike.
    let run_tank = |fields: &str| {
        let ecology = Ecology::from_toml(REACTIONS, fields, &materials, true).unwrap();
        let mut world = World::with_ecology(
            WorldConfig {
                width: WIDTH,
                height: HEIGHT,
                seed: 31,
                water_level: 0.833_333_3,
            },
            materials.clone(),
            ecology,
        )
        .unwrap();
        world.set_ecosystem_mode(EcosystemMode::Full);
        stock(&mut world);
        run(&mut world, 10);
        world.state_hash()
    };
    assert_eq!(run_tank(&fields), run_tank(&without));
}
