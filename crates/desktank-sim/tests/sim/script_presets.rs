//! Capture scripts can build a New Tank preset (#574): `[world]` takes
//! `preset`, `layered` and `devices`.

use desktank_sim::{
    MaterialTable, NewTankConfig, Script, ScriptError, TankPreset, World, WorldConfig,
};

fn parse(world: &str) -> Result<Script, ScriptError> {
    Script::parse(&format!("[world]\n{world}"))
}

fn same_cells(a: &World, b: &World) -> bool {
    a.cells() == b.cells() && a.plant_count() == b.plant_count()
}

#[test]
fn a_script_without_a_preset_is_as_it_was() {
    let script = Script::parse("[world]\nwidth = 120\nheight = 70").unwrap();
    assert_eq!(script.world.preset, None);
    assert!(!script.world.layered);
    assert!(script.world.devices);
    assert_eq!(script.new_tank_config(7), None);
    let plain = World::new(script.world_config(7), MaterialTable::builtin().unwrap()).unwrap();
    assert!(same_cells(&script.build_world(7).unwrap(), &plain));
    assert_eq!(script.build_world(7).unwrap().plant_count(), 0);
}

#[test]
fn every_preset_id_parses() {
    for &preset in TankPreset::ALL {
        let script = parse(&format!("preset = {:?}", preset.id())).unwrap();
        assert_eq!(script.world.preset, Some(preset));
    }
}

#[test]
fn the_preset_keys_map_to_the_new_tank_config() {
    let script = parse(
        "width = 180\nheight = 400\nwater_level = 0.9\npreset = \"dutch\"\nlayered = true\ndevices = false",
    )
    .unwrap();
    let want = NewTankConfig {
        world: WorldConfig {
            width: 180,
            height: 400,
            seed: 7,
            water_level: 0.9,
        },
        preset: TankPreset::Dutch,
        layered: true,
        include_devices: false,
        ..NewTankConfig::default()
    };
    assert_eq!(script.new_tank_config(7), Some(want));
    assert!(same_cells(
        &script.build_world(7).unwrap(),
        &want.build().unwrap()
    ));
}

#[test]
fn layered_and_devices_default_to_flat_with_devices() {
    let config = parse("preset = \"nature\"")
        .unwrap()
        .new_tank_config(1)
        .unwrap();
    assert!(!config.layered);
    assert!(config.include_devices);
}

#[test]
fn the_preset_builds_a_planted_tank_the_seed_decides() {
    let script = parse("width = 200\nheight = 100\npreset = \"nature\"").unwrap();
    let (a, b) = (
        script.build_world(1).unwrap(),
        script.build_world(2).unwrap(),
    );
    assert!(a.plant_count() > 0);
    assert!(!same_cells(&a, &b));
    assert!(same_cells(&a, &script.build_world(1).unwrap()));
}

#[test]
fn an_unknown_preset_is_an_error() {
    let err = parse("preset = \"jungle\"").unwrap_err();
    assert!(matches!(err, ScriptError::Parse(_)), "{err:?}");
    assert!(err.to_string().contains("jungle"), "{err}");
}

#[test]
fn a_preset_with_the_starter_scene_is_an_error() {
    let err = parse("starter = true\npreset = \"nature\"").unwrap_err();
    assert!(matches!(err, ScriptError::StarterWithPreset), "{err:?}");
    // Either alone is fine.
    assert!(parse("starter = true").is_ok());
    assert!(parse("preset = \"nature\"").is_ok());
}

#[test]
fn the_preset_keys_must_be_the_right_type() {
    assert!(parse("layered = \"yes\"").is_err());
    assert!(parse("devices = 1").is_err());
    assert!(parse("preset = 3").is_err());
}
