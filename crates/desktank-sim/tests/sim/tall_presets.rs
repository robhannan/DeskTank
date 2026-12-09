//! Starter presets on portrait grids, including the phone and a 3× grid.

use desktank_sim::{
    BodyInfo, DEPTH_BANDS, DeviceKind, MaterialTable, NewTankConfig, TankPreset, World,
    WorldConfig, save,
};

use desktank_sim::plants::Form;

use super::planted_presets::assert_band_sorted;

fn config(
    preset: TankPreset,
    (width, height): (usize, usize),
    seed: u64,
    layered: bool,
) -> NewTankConfig {
    NewTankConfig {
        world: WorldConfig {
            width,
            height,
            seed,
            ..WorldConfig::default()
        },
        preset,
        layered,
        ..NewTankConfig::default()
    }
}

/// The highest row holding substrate anywhere in the tank (not each
/// column's bed top).
fn highest_substrate_row(world: &World) -> usize {
    (0..world.width() * world.height())
        .find(|&i| world.substrate_front_band(i).is_some() || world.covered_substrate(i).is_some())
        .map_or(world.height(), |i| i / world.width())
}

fn assert_device_placement(world: &World, preset: TankPreset, what: &str) {
    if preset == TankPreset::Empty {
        assert_eq!(world.devices().count(), 0, "{what}");
        return;
    }
    let water = world.height() - world.surface_row();
    let filter = world
        .devices()
        .find(|d| d.kind == DeviceKind::InternalFilter)
        .unwrap_or_else(|| panic!("{what}: missing filter"));
    assert!(
        filter.y >= world.surface_row(),
        "{what}: filter above water"
    );
    let down = filter.y + filter.height / 2 - world.surface_row();
    assert!(
        (water / 4..=water * 35 / 100).contains(&down),
        "{what}: filter is {down} rows down"
    );
    for device in world.devices() {
        assert_eq!(
            device.bands.1,
            DEPTH_BANDS - 1,
            "{what}: device away from the back glass"
        );
    }
}

fn assert_climbing_scape(world: &World, preset: TankPreset, top: usize, layered: bool, what: &str) {
    let surface = world.surface_row();
    let water = world.height() - surface;
    let tallest = world
        .bodies()
        .map(|b| b.bounds.y0)
        .min()
        .expect("hardscape");
    assert!(
        (surface + 2..=world.height() - water / 2).contains(&tallest),
        "{what}: hardscape top at row {tallest}"
    );
    if preset == TankPreset::Iwagumi {
        let ridges = world
            .bodies()
            .filter(|b| b.bounds.y0 <= world.height() - water / 2);
        assert_eq!(
            ridges.count(),
            2,
            "{what}: expected two ridges above midwater"
        );
    }
    for body in world.bodies() {
        assert!(body.anchored, "{what}: body without glue");
        if layered {
            assert!(
                (2..=5).contains(&body.bands.0),
                "{what}: hardscape at band {}",
                body.bands.0
            );
        }
    }
    let mut high = 0;
    let mut clinging = 0;
    for plant in world.plants() {
        let (x, y) = plant.base;
        let form = &world.plant_species().get(plant.species).unwrap().form;
        if !matches!(form, Form::Mat(_) | Form::Epiphyte(_)) {
            continue;
        }
        let attached = [(x.wrapping_sub(1), y), (x + 1, y), (x, y - 1), (x, y + 1)]
            .into_iter()
            .filter_map(|(x, y)| world.body_at(x, y).and_then(|id| world.body(id)))
            .any(|body| !layered || body.bands.0 == plant.band);
        assert!(
            attached,
            "{what}: plant at {x},{y} lacks hardscape in its band"
        );
        assert!(
            !world.plant_unrooted(plant.id),
            "{what}: plant at {x},{y} is loose"
        );
        assert!(
            plant.bounds.y0 > surface,
            "{what}: plant reaches the surface"
        );
        clinging += 1;
        high += usize::from(y + water / 4 <= top);
    }
    assert!(
        clinging >= world.height() / 12,
        "{what}: only {clinging} moss and epiphyte patches"
    );
    assert!(
        high >= 2,
        "{what}: only {high} plants climb at least a quarter of the water above the highest substrate"
    );
}

#[test]
fn portrait_presets_fit_the_grid_and_repeat_for_the_seed() {
    for size in [(90, 200), (180, 400), (540, 1200)] {
        let wide = config(TankPreset::Empty, (size.1, size.0), 1, false)
            .build()
            .unwrap();
        let cap = (wide.height() - wide.surface_row()) / 3;
        for &preset in TankPreset::ALL {
            for seed in [1, 7, 42] {
                for layered in [false, true] {
                    let cfg = config(preset, size, seed, layered);
                    let world = cfg.build().unwrap();
                    let what = format!("{} {size:?} seed {seed} layered {layered}", preset.id());
                    let top = highest_substrate_row(&world);
                    assert!(size.1 - top <= cap, "{what}: bed exceeds the landscape cap");
                    assert_device_placement(&world, preset, &what);
                    match preset {
                        TankPreset::Nature | TankPreset::Iwagumi => {
                            assert_climbing_scape(&world, preset, top, layered, &what);
                        }
                        TankPreset::Artificial => {
                            let tower = world.bodies().min_by_key(|body| body.bounds.y0).unwrap();
                            let water = world.height() - world.surface_row();
                            assert!(
                                top.saturating_sub(tower.bounds.y0) >= water * 30 / 100,
                                "{what}"
                            );
                            assert!(tower.anchored, "{what}: tower without glue");
                            assert!(
                                tower.bounds.x1 <= world.width() / 2
                                    || tower.bounds.x0 >= world.width() / 2,
                                "{what}: tower straddles the middle"
                            );
                        }
                        _ => {}
                    }
                    assert_band_sorted(&world, &what);
                    assert_eq!(
                        world.state_hash(),
                        cfg.build().unwrap().state_hash(),
                        "{what}"
                    );
                }
            }
        }
    }
}

#[test]
fn portrait_presets_round_trip_and_tick() {
    let mats = MaterialTable::builtin().unwrap();
    for size in [(90, 200), (180, 400), (540, 1200)] {
        for &preset in TankPreset::ALL {
            for layered in [false, true] {
                let world = config(preset, size, 7, layered).build().unwrap();
                let what = format!("{} {size:?} layered {layered}", preset.id());
                let mut loaded = save::decode(&save::encode(&world), mats.clone()).unwrap();
                assert_eq!(world.state_hash(), loaded.state_hash(), "{what}");
                for _ in 0..250 {
                    loaded.tick();
                }
                assert_band_sorted(&loaded, &what);
                if preset == TankPreset::Artificial {
                    // A freshly built body's bands come from its bounding
                    // box until its first tick gives its shape's thickness,
                    // so compare the rest.
                    let unbanded = |w: &World| -> Vec<_> {
                        w.bodies()
                            .map(|b| BodyInfo { bands: (0, 0), ..b })
                            .collect()
                    };
                    assert!(
                        unbanded(&world) == unbanded(&loaded),
                        "{what}: hardscape shifted"
                    );
                }
            }
        }
    }
}

#[test]
fn portrait_dutch_backdrop_reaches_midwater_where_mature_plants_can_reach() {
    // Mature stems and ribbon leaves are around 40–56 cells high, so
    // this grid can show the intended proportions without changing species.
    for seed in [1, 7, 42] {
        for layered in [false, true] {
            let world = config(TankPreset::Dutch, (44, 84), seed, layered)
                .build()
                .unwrap();
            let top = highest_substrate_row(&world);
            let water = world.height() - world.surface_row();
            let mut tall_stem = false;
            let mut tall_val = false;
            let val = world.plant_species().id("vallisneria").unwrap();
            for plant in world.plants() {
                if top.saturating_sub(plant.bounds.y0) >= water * 40 / 100 {
                    let form = &world.plant_species().get(plant.species).unwrap().form;
                    tall_stem |= matches!(form, Form::Stem(_));
                    tall_val |= plant.species == val;
                }
            }
            assert!(
                tall_stem,
                "stem does not reach 40% on seed {seed}, layered {layered}"
            );
            assert!(
                tall_val,
                "Vallisneria does not reach 40% on seed {seed}, layered {layered}"
            );
        }
    }
}

#[test]
fn portrait_hardscapes_keep_their_foreground_planting() {
    // The bed of a deep tank is dim, and the light is the unchanged
    // physics: its foreground is the low-light plants that bed can keep,
    // and Monte Carlo and hairgrass carpets only where it is brighter.
    for size in [(90, 400), (180, 400)] {
        for preset in [TankPreset::Nature, TankPreset::Iwagumi] {
            let mut world = config(preset, size, 7, true).build().unwrap();
            let counts = |world: &World| {
                let mut foreground = 0;
                let mut rosettes = 0;
                for plant in world.plants().filter(|plant| plant.health > 0.5) {
                    match world.plant_species().get(plant.species).unwrap().form {
                        Form::Carpet(_) => foreground += 1,
                        Form::Rosette(_) => {
                            foreground += 1;
                            rosettes += 1;
                        }
                        _ => {}
                    }
                }
                (foreground, rosettes)
            };
            let (foreground, rosettes) = counts(&world);
            assert!(
                foreground >= world.width() / 16 && rosettes >= 2,
                "{preset:?} {size:?}: foreground {foreground}, rosettes {rosettes}"
            );
            for _ in 0..2_400 {
                world.tick();
            }
            let (grown, grown_rosettes) = counts(&world);
            assert!(
                grown * 4 >= foreground * 3 && grown_rosettes * 4 >= rosettes * 3,
                "{preset:?} {size:?}: foreground {foreground} to {grown}, rosettes {rosettes} to {grown_rosettes}"
            );
        }
    }
}
