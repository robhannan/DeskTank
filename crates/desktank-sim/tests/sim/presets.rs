//! New Tank presets (#473): the preset list, centimetre sizes, the Empty and
//! Artificial layouts, determinism and the initial settings.

use desktank_sim::species::CELLS_PER_CM;
use desktank_sim::{
    DEFAULT_CREATURE_CAP, DEPTH_BANDS, DeviceKind, MAX_CREATURE_CAP, MAX_TIME_RATIO, NewTankConfig,
    TankPreset, World, WorldConfig, dimensions_cm, save,
};

fn config(preset: TankPreset, width: usize, height: usize, seed: u64) -> NewTankConfig {
    NewTankConfig {
        world: WorldConfig {
            width,
            height,
            seed,
            ..WorldConfig::default()
        },
        preset,
        ..NewTankConfig::default()
    }
}

fn count(w: &World, name: &str) -> usize {
    let id = w.materials().id(name).expect("material exists");
    w.material_counts()[usize::from(id.0)]
}

fn rock_bodies(w: &World) -> Vec<desktank_sim::BodyInfo> {
    let rock = w.materials().id("rock").expect("rock exists");
    w.bodies().filter(|b| b.material == rock).collect()
}

#[test]
fn presets_have_stable_ids_names_and_descriptions() {
    assert_eq!(
        TankPreset::ALL,
        &[
            TankPreset::Empty,
            TankPreset::Nature,
            TankPreset::Iwagumi,
            TankPreset::Dutch,
            TankPreset::Artificial,
        ]
    );
    assert_eq!(TankPreset::default(), TankPreset::Empty);
    for (preset, id, name) in [
        (TankPreset::Empty, "empty", "Empty"),
        (TankPreset::Artificial, "artificial", "Artificial"),
    ] {
        assert_eq!(preset.id(), id);
        assert_eq!(preset.name(), name);
        assert!(preset.description().len() > 10);
        assert_eq!(TankPreset::from_id(id), Some(preset));
        assert_eq!(TankPreset::from_id(&id.to_uppercase()), Some(preset));
    }
    for preset in TankPreset::ALL {
        assert_eq!(TankPreset::from_id(preset.id()), Some(*preset));
    }
    assert_eq!(TankPreset::from_id("reef"), None);
    assert_eq!(TankPreset::from_id(""), None);
}

#[test]
fn dimensions_follow_cells_per_cm() {
    let (w, h) = dimensions_cm(640, 360);
    assert!((w - 640.0 / CELLS_PER_CM).abs() < f32::EPSILON);
    assert!((h - 360.0 / CELLS_PER_CM).abs() < f32::EPSILON);
    assert_eq!(dimensions_cm(64, 48), (32.0, 24.0));
    assert_eq!(
        config(TankPreset::Empty, 320, 180, 0).dimensions_cm(),
        (160.0, 90.0)
    );
}

#[test]
fn default_config_matches_the_world_defaults() {
    let c = NewTankConfig::default();
    assert_eq!(c.preset, TankPreset::Empty);
    assert!(c.include_devices);
    assert!(!c.easy_mode);
    assert_eq!(usize::from(c.population_cap), DEFAULT_CREATURE_CAP);
    assert!((c.time_ratio - 1.0).abs() < f32::EPSILON);
    let w = World::from_new_tank(&c).unwrap();
    assert_eq!((w.width(), w.height()), (640, 360));
    assert_eq!(w.creature_cap(), DEFAULT_CREATURE_CAP);
}

#[test]
fn empty_tank_is_water_and_air_only() {
    for include_devices in [true, false] {
        let mut c = config(TankPreset::Empty, 160, 90, 3);
        c.include_devices = include_devices;
        let w = c.build().unwrap();
        assert_eq!(w.devices().count(), 0);
        assert_eq!(w.bodies().count(), 0);
        assert_eq!(w.creatures().len(), 0);
        let (water, air) = (count(&w, "water"), count(&w, "air"));
        assert_eq!(water + air, 160 * 90, "only water and air");
        assert!(water > 0 && air > 0);
    }
}

#[test]
fn artificial_tank_has_gravel_rocks_and_devices() {
    let mut c = config(TankPreset::Artificial, 320, 180, 11);
    let w = c.build().unwrap();
    assert!(count(&w, "clown_vomit_gravel") > 0);
    let rocks = rock_bodies(&w);
    assert!((2..=4).contains(&rocks.len()), "{} rocks", rocks.len());
    let surface = w.surface_row();
    for rock in &rocks {
        assert!(rock.anchored, "rocks are glued");
        assert!(rock.bounds.y0 > surface, "rock stays under the water line");
    }
    let kinds: Vec<_> = w.devices().map(|d| d.kind).collect();
    assert!(kinds.contains(&DeviceKind::InternalFilter));
    assert!(kinds.contains(&DeviceKind::Bubbler));
    assert!(w.devices().all(|d| w.device_status(d.id).is_some()));
    assert_eq!(w.creatures().len(), 0);

    c.include_devices = false;
    let bare = c.build().unwrap();
    assert_eq!(bare.devices().count(), 0);
    assert!(count(&bare, "clown_vomit_gravel") > 0);
    assert!(!rock_bodies(&bare).is_empty(), "rocks stay without devices");
}

#[test]
fn artificial_bed_is_gentle_and_leaves_water_above() {
    for (width, height) in [(64, 48), (320, 180), (640, 360)] {
        let w = config(TankPreset::Artificial, width, height, 5)
            .build()
            .unwrap();
        let gravel = w.materials().id("clown_vomit_gravel").unwrap();
        let water_rows = height - w.surface_row();
        let bed: usize = (0..width)
            .map(|x| {
                (0..height)
                    .filter(|&y| w.cell(x, y).is_some_and(|c| c.material == gravel))
                    .count()
            })
            .max()
            .unwrap();
        assert!(bed > 0, "{width}x{height} has a bed");
        assert!(bed <= water_rows / 3, "{width}x{height}: bed {bed} rows");
        assert!(bed <= height * 12 / 100 + 1);
    }
}

#[test]
fn tanks_of_every_size_build() {
    for preset in TankPreset::ALL {
        for (width, height) in [(64, 48), (320, 180), (640, 360), (1, 1), (8, 6), (30, 20)] {
            for include_devices in [true, false] {
                for seed in 0..4 {
                    let mut c = config(*preset, width, height, seed);
                    c.include_devices = include_devices;
                    let w = c.build().unwrap_or_else(|e| {
                        panic!("{} {width}x{height} seed {seed}: {e}", preset.id())
                    });
                    assert_eq!((w.width(), w.height()), (width, height));
                }
            }
        }
    }
}

#[test]
fn small_artificial_tank_still_gets_rocks() {
    let w = config(TankPreset::Artificial, 64, 48, 1).build().unwrap();
    assert!(count(&w, "clown_vomit_gravel") > 0);
    assert!(rock_bodies(&w).len() >= 2);
}

#[test]
fn builds_are_deterministic_and_seeds_vary_the_layout() {
    let hash = |seed| {
        config(TankPreset::Artificial, 320, 180, seed)
            .build()
            .unwrap()
            .state_hash()
    };
    assert_eq!(hash(4), hash(4));
    let hashes: Vec<_> = (0..6).map(hash).collect();
    for (i, a) in hashes.iter().enumerate() {
        for b in &hashes[i + 1..] {
            assert_ne!(a, b, "different seeds make different tanks");
        }
    }
    // A run after the build is deterministic too.
    let run = || {
        let mut w = config(TankPreset::Artificial, 160, 90, 9).build().unwrap();
        for _ in 0..100 {
            w.tick();
        }
        w.state_hash()
    };
    assert_eq!(run(), run());
}

#[test]
fn initial_settings_apply_and_survive_a_save() {
    let mut c = config(TankPreset::Artificial, 160, 90, 2);
    c.world.water_level = 0.8;
    c.easy_mode = true;
    c.population_cap = 24;
    c.time_ratio = 4.0;
    let w = c.build().unwrap();
    assert_eq!(w.surface_row(), w.height() - (w.height() * 4 / 5));
    assert!(w.easy_mode());
    assert_eq!(w.creature_cap(), 24);
    assert!((w.time_ratio() - 4.0).abs() < f32::EPSILON);

    let bytes = save::encode(&w);
    let back = save::decode(&bytes, desktank_sim::MaterialTable::builtin().unwrap()).unwrap();
    assert_eq!(back.surface_row(), w.surface_row());
    assert!(back.easy_mode());
    assert_eq!(back.creature_cap(), 24);
    assert!((back.time_ratio() - 4.0).abs() < f32::EPSILON);
    assert_eq!(back.devices().count(), w.devices().count());
    assert_eq!(back.bodies().count(), w.bodies().count());
    assert_eq!(back.state_hash(), w.state_hash());
}

#[test]
fn settings_are_clamped_not_rejected() {
    let mut c = config(TankPreset::Empty, 64, 48, 0);
    c.population_cap = u16::MAX;
    c.time_ratio = MAX_TIME_RATIO * 10.0;
    let w = c.build().unwrap();
    assert_eq!(w.creature_cap(), MAX_CREATURE_CAP);
    assert!((w.time_ratio() - MAX_TIME_RATIO).abs() < f32::EPSILON);
    c.population_cap = 0;
    c.time_ratio = f32::NAN;
    let w = c.build().unwrap();
    assert_eq!(w.creature_cap(), 1);
    assert!((w.time_ratio() - 1.0).abs() < f32::EPSILON);
    c.world.water_level = 2.0;
    assert!(c.build().is_err());
}

#[test]
fn artificial_layout_holds_still_when_ticked() {
    for (width, height) in [(64, 48), (320, 180)] {
        for seed in 0..6 {
            let mut w = config(TankPreset::Artificial, width, height, seed)
                .build()
                .unwrap();
            let rocks: Vec<_> = rock_bodies(&w)
                .iter()
                .map(|b| (b.bounds, b.cells))
                .collect();
            let devices = w.devices().count();
            assert!(!rocks.is_empty(), "{width}x{height} seed {seed}: no rocks");
            for _ in 0..200 {
                w.tick();
            }
            let after: Vec<_> = rock_bodies(&w)
                .iter()
                .map(|b| (b.bounds, b.cells))
                .collect();
            assert_eq!(rocks, after, "{width}x{height} seed {seed}: rocks moved");
            assert_eq!(w.devices().count(), devices);
        }
    }
}

/// The ornament bodies (volcano, castles) in `w`.
fn ornament_bodies(w: &World) -> Vec<desktank_sim::BodyInfo> {
    w.bodies()
        .filter(|b| {
            w.materials()
                .get(b.material)
                .is_some_and(|m| m.ornament.is_some())
        })
        .collect()
}

#[test]
fn artificial_tank_has_exactly_one_ornament_clear_of_everything() {
    for (width, height) in [(160, 90), (320, 180), (640, 360)] {
        for include_devices in [true, false] {
            for seed in 0..8 {
                let mut cfg = config(TankPreset::Artificial, width, height, seed);
                cfg.include_devices = include_devices;
                let w = cfg.build().unwrap();
                let what = format!("{width}x{height} devices {include_devices} seed {seed}");
                let ornaments = ornament_bodies(&w);
                assert_eq!(ornaments.len(), 1, "{what}: one ornament");
                let orn = ornaments[0];
                assert!(orn.anchored, "{what}: glued");
                assert!(orn.bounds.y0 > w.surface_row(), "{what}: under the water");
                assert_eq!(
                    orn.bounds.y1,
                    height - bed_top_under(&w, orn.bounds),
                    "{what}"
                );
                for rock in rock_bodies(&w) {
                    let (a, b) = (orn.bounds, rock.bounds);
                    assert!(a.x1 <= b.x0 || b.x1 <= a.x0, "{what}: rock overlaps");
                }
                for d in w.devices() {
                    let art = w.device_kinds().for_device(d);
                    assert!(
                        orn.bounds.x1 <= d.x || d.x + art.size.0 <= orn.bounds.x0,
                        "{what}: {:?} overlaps",
                        d.kind
                    );
                }
            }
        }
    }
}

/// How many rows of gravel sit under the ornament's lowest column.
fn bed_top_under(w: &World, bounds: desktank_sim::Rect) -> usize {
    let gravel = w.materials().id("clown_vomit_gravel").unwrap();
    let x = bounds.x0;
    (0..w.height())
        .filter(|&y| w.cell(x, y).is_some_and(|c| c.material == gravel))
        .count()
}

#[test]
fn artificial_seeds_pick_different_ornaments() {
    let kinds: std::collections::HashSet<_> = (0..24)
        .map(|seed| {
            let w = config(TankPreset::Artificial, 320, 180, seed)
                .build()
                .unwrap();
            ornament_bodies(&w)[0].material
        })
        .collect();
    assert!(kinds.len() > 1, "{} ornament type(s)", kinds.len());
    assert_eq!(kinds.len(), 3, "every ornament gets picked");
}

#[test]
fn artificial_ornament_is_skipped_cleanly_in_tiny_tanks() {
    for (width, height) in [(1, 1), (8, 6), (30, 20), (64, 48)] {
        let w = config(TankPreset::Artificial, width, height, 3)
            .build()
            .unwrap();
        assert!(ornament_bodies(&w).len() <= 1, "{width}x{height}");
    }
    let w = config(TankPreset::Artificial, 8, 6, 3).build().unwrap();
    assert_eq!(ornament_bodies(&w).len(), 0);
}

#[test]
fn artificial_ornament_survives_a_save_and_holds_still() {
    for seed in 0..6 {
        let mut w = config(TankPreset::Artificial, 320, 180, seed)
            .build()
            .unwrap();
        let before = ornament_bodies(&w);
        assert_eq!(before.len(), 1);
        let back = save::decode(
            &save::encode(&w),
            desktank_sim::MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        assert_eq!(ornament_bodies(&back), before, "seed {seed}: round-trip");
        assert_eq!(back.state_hash(), w.state_hash());
        for _ in 0..200 {
            w.tick();
        }
        assert_eq!(ornament_bodies(&w), before, "seed {seed}: ornament moved");
    }
}

#[test]
fn layered_artificial_sets_hardscape_midground_and_devices_at_the_back() {
    for (width, height) in [(160, 90), (320, 180), (640, 360)] {
        for seed in [0, 3, 9] {
            let plain = config(TankPreset::Artificial, width, height, seed);
            let mut c = plain;
            c.layered = true;
            let (a, b) = (plain.build().unwrap(), c.build().unwrap());
            let what = format!("{width}x{height} seed {seed}");
            // Bands change nothing about where things go.
            assert_eq!(a.bodies().count(), b.bodies().count(), "{what}");
            assert_eq!(a.material_counts(), b.material_counts(), "{what}");
            assert_eq!(b.state_hash(), c.build().unwrap().state_hash(), "{what}");
            assert_eq!(b.build_band(), None, "{what}");
            assert_ne!(a.state_hash(), b.state_hash(), "{what}");
            for body in b.bodies() {
                assert!((2..=5).contains(&body.bands.0), "{what}: {:?}", body.bands);
            }
            // Devices keep their default depth, against the back glass.
            for (d, p) in b.devices().zip(a.devices()) {
                assert_eq!(d.bands.1, DEPTH_BANDS - 1, "{what}");
                assert_eq!(d.bands, p.bands, "{what}");
            }
            let back = save::decode(
                &save::encode(&b),
                desktank_sim::MaterialTable::builtin().unwrap(),
            )
            .unwrap();
            assert_eq!(back.state_hash(), b.state_hash(), "{what}");
        }
    }
}

/// The substrate front bands of column `x`, from the floor up.
fn column_bands(w: &World, x: usize) -> Vec<u8> {
    (0..w.height())
        .rev()
        .filter_map(|y| w.substrate_front_band(y * w.width() + x))
        .collect()
}

/// Every column's bands never decrease going up (nothing falls through
/// anything), and a grain on the floor is in band 0, at the front glass.
fn assert_band_sorted(w: &World, what: &str) {
    let floor = (w.height() - 1) * w.width();
    for x in 0..w.width() {
        let bands = column_bands(w, x);
        assert!(bands.is_sorted(), "{what}: column {x} is {bands:?}");
        assert!(
            w.substrate_front_band(floor + x).is_none_or(|b| b == 0),
            "{what}: column {x} is {bands:?}"
        );
    }
}

#[test]
fn layered_artificial_gravel_slopes_from_the_front_glass_to_the_back() {
    for (width, height) in [(160, 90), (320, 180), (640, 360)] {
        for seed in [0, 3, 9] {
            let mut c = config(TankPreset::Artificial, width, height, seed);
            c.layered = true;
            let mut w = c.build().unwrap();
            let what = format!("{width}x{height} seed {seed}");
            assert_band_sorted(&w, &what);
            let tops: Vec<u8> = (0..width)
                .filter_map(|x| column_bands(&w, x).last().copied())
                .collect();
            assert_eq!(tops.len(), width, "{what}: gravel in every column");
            // Low at the glass, rising to band 2 or 3 where it is tallest,
            // and never past band 3.
            assert!(tops.iter().all(|&b| b <= 3), "{what}: {tops:?}");
            assert!(tops.iter().copied().max() >= Some(2), "{what}");
            assert!(tops.iter().copied().min() <= Some(2), "{what}");
            // The bed under the ornament stays sorted through its levelling,
            // and the whole bed through a long run.
            let ornaments = ornament_bodies(&w);
            let back = save::decode(
                &save::encode(&w),
                desktank_sim::MaterialTable::builtin().unwrap(),
            )
            .unwrap();
            assert_band_sorted(&back, &what);
            assert_eq!(back.state_hash(), w.state_hash(), "{what}");
            for _ in 0..200 {
                w.tick();
            }
            assert_band_sorted(&w, &what);
            assert_eq!(ornament_bodies(&w), ornaments, "{what}: ornament moved");
            assert_eq!(rock_bodies(&w).len(), rock_bodies(&back).len(), "{what}");
        }
    }
}

#[test]
fn layered_artificial_fits_tiny_tanks_and_low_water() {
    for (width, height) in [(1, 1), (8, 6), (30, 20), (64, 48), (128, 72)] {
        for water_level in [0.05, 0.7, 0.9] {
            let mut c = config(TankPreset::Artificial, width, height, 3);
            c.layered = true;
            c.world.water_level = water_level;
            let w = c.build().unwrap();
            let what = format!("{width}x{height} at {water_level}");
            assert_band_sorted(&w, &what);
            assert_eq!(w.build_band(), None, "{what}");
        }
    }
}
