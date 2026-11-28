//! The planted New Tank presets (#474): Nature, Iwagumi and Dutch are
//! deterministic, scaped with real rooted or clinging plants and glued
//! hardscape, fit every tank size and save and simulate like any tank.

use std::collections::BTreeSet;

use desktank_sim::{
    BodyInfo, DeviceKind, MAX_PLANTS, MaterialTable, NewTankConfig, PlantInfo, TankPreset, World,
    WorldConfig, save,
};

const PLANTED: [TankPreset; 3] = [TankPreset::Nature, TankPreset::Iwagumi, TankPreset::Dutch];
/// Small mobile, desktop and large desktop grids.
const SIZES: [(usize, usize); 3] = [(128, 72), (320, 180), (640, 360)];
const HARDSCAPE: [&str; 4] = ["driftwood", "rock", "seiryu_stone", "dragon_stone"];

fn config(preset: TankPreset, (width, height): (usize, usize), seed: u64) -> NewTankConfig {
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

fn build(preset: TankPreset, size: (usize, usize), seed: u64) -> World {
    config(preset, size, seed).build().unwrap()
}

fn material_is(w: &World, x: usize, y: usize, names: &[&str]) -> bool {
    w.cell(x, y).is_some_and(|c| {
        names
            .iter()
            .any(|n| w.materials().id(n) == Some(c.material))
    })
}

fn species_name(w: &World, p: &PlantInfo) -> String {
    w.plant_species().get(p.species).unwrap().name.clone()
}

/// Whether plant `p` clings to hardscape (its base touches it) or is rooted:
/// below its base, through its own and other plants' roots, is the bed (or
/// the floor or a stone buried in it, where the roots reach that far).
fn rooted_or_attached(w: &World, p: &PlantInfo) -> bool {
    let (x, y) = p.base;
    let near = [
        (x.wrapping_sub(1), y),
        (x + 1, y),
        (x, y.wrapping_sub(1)),
        (x, y + 1),
    ];
    if near
        .iter()
        .any(|&(nx, ny)| material_is(w, nx, ny, &HARDSCAPE))
    {
        return true;
    }
    let mut y = y + 1;
    while y < w.height() && w.plant_at(x, y).is_some() {
        y += 1;
    }
    (y > p.base.1 + 1 && (y == w.height() || material_is(w, x, y, &HARDSCAPE)))
        || material_is(w, x, y, &["aquasoil", "sand"])
}

fn hardscape(w: &World) -> Vec<BodyInfo> {
    w.bodies().collect()
}

fn check_plants(w: &World, what: &str) {
    let surface = w.surface_row();
    assert!(w.plant_count() <= MAX_PLANTS.min(w.plant_cap()), "{what}");
    for p in w.plants() {
        let name = species_name(w, &p);
        assert!(!w.plant_unrooted(p.id), "{what}: {name} is loose");
        assert!(
            rooted_or_attached(w, &p),
            "{what}: {name} at {:?} is neither rooted nor attached",
            p.base
        );
        assert!(
            p.bounds.y0 > surface,
            "{what}: {name} reaches the surface ({:?})",
            p.bounds
        );
    }
}

#[test]
fn planted_presets_are_listed_in_picker_order() {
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
    for (preset, id, name) in [
        (TankPreset::Nature, "nature", "Nature"),
        (TankPreset::Iwagumi, "iwagumi", "Iwagumi"),
        (TankPreset::Dutch, "dutch", "Dutch"),
    ] {
        assert_eq!(preset.id(), id);
        assert_eq!(preset.name(), name);
        assert!(preset.description().len() > 20);
        assert_eq!(TankPreset::from_id(&id.to_uppercase()), Some(preset));
    }
}

#[test]
fn planted_builds_are_deterministic_and_seeds_differ() {
    for preset in PLANTED {
        let hash = |seed| build(preset, (320, 180), seed).state_hash();
        assert_eq!(hash(4), hash(4), "{}", preset.id());
        let hashes: Vec<_> = (0..6).map(hash).collect();
        for (i, a) in hashes.iter().enumerate() {
            for b in &hashes[i + 1..] {
                assert_ne!(
                    a,
                    b,
                    "{}: different seeds make different tanks",
                    preset.id()
                );
            }
        }
        let run = || {
            let mut w = build(preset, (128, 72), 9);
            for _ in 0..60 {
                w.tick();
            }
            w.state_hash()
        };
        assert_eq!(run(), run(), "{}: a run is deterministic", preset.id());
    }
}

#[test]
fn planted_tanks_have_rooted_or_attached_plants_at_every_size() {
    for preset in PLANTED {
        for size in SIZES {
            for seed in 0..3 {
                let w = build(preset, size, seed);
                let what = format!("{} {}x{} seed {seed}", preset.id(), size.0, size.1);
                assert!(w.plant_count() >= 10, "{what}: {} plants", w.plant_count());
                check_plants(&w, &what);
                assert!(w.creatures().is_empty(), "{what}");
            }
        }
    }
}

#[test]
fn planted_devices_only_when_asked() {
    for preset in PLANTED {
        for seed in 0..4 {
            let mut c = config(preset, (320, 180), seed);
            let with = c.build().unwrap();
            let kinds: Vec<_> = with.devices().map(|d| d.kind).collect();
            assert!(
                kinds.contains(&DeviceKind::InternalFilter),
                "{}",
                preset.id()
            );
            assert!(with.devices().all(|d| with.device_status(d.id).is_some()));
            c.include_devices = false;
            let without = c.build().unwrap();
            assert_eq!(without.devices().count(), 0, "{}", preset.id());
            assert!(without.plant_count() > 0);
        }
    }
}

#[test]
fn nature_has_glued_driftwood_and_stone_with_epiphytes() {
    for size in SIZES {
        for seed in 0..4 {
            let w = build(TankPreset::Nature, size, seed);
            let what = format!("{}x{} seed {seed}", size.0, size.1);
            let wood = w.materials().id("driftwood").unwrap();
            let bodies = hardscape(&w);
            assert!(bodies.iter().any(|b| b.material == wood), "{what}: no wood");
            assert!(
                bodies.iter().any(|b| b.material != wood),
                "{what}: no rocks"
            );
            for b in &bodies {
                assert!(b.anchored, "{what}: hardscape is glued");
                assert!(b.bounds.y0 > w.surface_row(), "{what}: under the water");
            }
            assert!(w.material_counts()[usize::from(w.materials().id("aquasoil").unwrap().0)] > 0);
            let names: BTreeSet<_> = w.plants().map(|p| species_name(&w, &p)).collect();
            let stems = ["rotala", "ludwigia", "bacopa", "hygrophila", "cabomba"];
            assert!(
                stems.iter().any(|s| names.contains(*s)),
                "{what}: {names:?}"
            );
            assert!(names.contains("cryptocoryne"), "{what}: {names:?}");
            let clingers = ["java_fern", "anubias", "java_moss", "christmas_moss"];
            assert!(
                clingers.iter().any(|s| names.contains(*s)),
                "{what}: {names:?}"
            );
        }
    }
}

#[test]
fn iwagumi_is_one_stone_kind_over_a_carpet() {
    for size in SIZES {
        for seed in 0..6 {
            let w = build(TankPreset::Iwagumi, size, seed);
            let what = format!("{}x{} seed {seed}", size.0, size.1);
            let bodies = hardscape(&w);
            assert!(
                (3..=5).contains(&bodies.len()),
                "{what}: {} stones",
                bodies.len()
            );
            let kinds: BTreeSet<_> = bodies.iter().map(|b| b.material).collect();
            assert_eq!(kinds.len(), 1, "{what}: one kind of stone");
            let kind = *kinds.first().unwrap();
            assert!(
                [
                    w.materials().id("seiryu_stone"),
                    w.materials().id("dragon_stone")
                ]
                .contains(&Some(kind)),
                "{what}"
            );
            // The main stone is the biggest by far.
            let mut sizes: Vec<_> = bodies.iter().map(|b| b.cells).collect();
            sizes.sort_unstable();
            assert!(sizes[sizes.len() - 1] > sizes[sizes.len() - 2], "{what}");
            assert!(bodies.iter().all(|b| b.anchored));
            let names: BTreeSet<_> = w.plants().map(|p| species_name(&w, &p)).collect();
            assert_eq!(names.len(), 1, "{what}: only a carpet, {names:?}");
            let carpet = names.first().unwrap();
            assert!(
                carpet == "dwarf_hairgrass" || carpet == "monte_carlo",
                "{what}: {carpet}"
            );
            assert!(w.plant_count() >= size.0 / 6, "{what}: a full carpet");
        }
    }
}

#[test]
fn dutch_is_dense_streets_without_hardscape() {
    for size in SIZES {
        for seed in 0..4 {
            let w = build(TankPreset::Dutch, size, seed);
            let what = format!("{}x{} seed {seed}", size.0, size.1);
            assert!(hardscape(&w).is_empty(), "{what}: no hardscape");
            let names: BTreeSet<_> = w.plants().map(|p| species_name(&w, &p)).collect();
            assert!(names.len() >= 4, "{what}: {names:?}");
            // Planted edge to edge: most columns have a plant over the bed.
            let covered = (0..size.0)
                .filter(|&x| (0..size.1).any(|y| w.plant_at(x, y).is_some()))
                .count();
            assert!(
                covered * 10 >= size.0 * 8,
                "{what}: {covered} columns planted"
            );
        }
    }
}

#[test]
fn planted_tanks_survive_a_save() {
    for preset in PLANTED {
        let w = build(preset, (320, 180), 3);
        let bytes = save::encode(&w);
        let back = save::decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
        assert_eq!(back.state_hash(), w.state_hash(), "{}", preset.id());
        assert_eq!(back.plant_count(), w.plant_count());
        assert_eq!(back.bodies().count(), w.bodies().count());
        assert_eq!(back.devices().count(), w.devices().count());
    }
}

#[test]
fn planted_layouts_hold_still_when_ticked() {
    for preset in PLANTED {
        for size in [(128, 72), (320, 180)] {
            for seed in 0..3 {
                let mut w = build(preset, size, seed);
                let what = format!("{} {}x{} seed {seed}", preset.id(), size.0, size.1);
                let shape = |w: &World| -> Vec<_> {
                    hardscape(w).iter().map(|b| (b.bounds, b.cells)).collect()
                };
                let before = shape(&w);
                let plants = w.plant_count();
                for _ in 0..200 {
                    w.tick();
                }
                assert_eq!(shape(&w), before, "{what}: hardscape moved");
                assert!(w.plant_count() >= plants * 9 / 10, "{what}: plants lost");
                assert!(
                    w.plants().all(|p| !w.plant_unrooted(p.id)),
                    "{what}: a plant came loose"
                );
            }
        }
    }
}

#[test]
fn planted_tanks_fit_a_low_water_level() {
    for preset in PLANTED {
        for seed in 0..3 {
            let mut c = config(preset, (128, 72), seed);
            c.world.water_level = 0.7;
            let w = c.build().unwrap();
            let what = format!("{} at 70% seed {seed}", preset.id());
            assert!(w.plant_count() > 0, "{what}");
            check_plants(&w, &what);
        }
    }
}

/// Tiny tanks, tanks just over the scaping minimum and nearly dry tanks
/// build without panicking, and no bed rises above the water.
#[test]
fn planted_tanks_keep_the_bed_under_water_at_extremes() {
    for preset in PLANTED {
        for size in [(1, 1), (24, 16), (25, 17), (128, 72), (320, 180)] {
            for water_level in [0.0, 0.05, 0.7] {
                let mut c = config(preset, size, 7);
                c.world.water_level = water_level;
                let w = c.build().unwrap();
                let what = format!("{} {size:?} at {water_level}", preset.id());
                for y in 0..w.surface_row() {
                    for x in 0..w.width() {
                        assert!(
                            !material_is(&w, x, y, &["aquasoil", "sand"]),
                            "{what}: bed above the water at ({x}, {y})"
                        );
                    }
                }
                check_plants(&w, &what);
            }
        }
    }
}

fn layered(preset: TankPreset, size: (usize, usize), seed: u64) -> World {
    let mut c = config(preset, size, seed);
    c.layered = true;
    c.build().unwrap()
}

#[test]
fn layered_is_off_by_default_and_builds_the_same_layout() {
    assert!(!NewTankConfig::default().layered);
    for preset in PLANTED {
        for size in SIZES {
            for seed in 0..3 {
                let plain = build(preset, size, seed);
                let deep = layered(preset, size, seed);
                let what = format!("{} {}x{} seed {seed}", preset.id(), size.0, size.1);
                // Bands change no placement: same bodies, plants and cells.
                assert_eq!(plain.plant_count(), deep.plant_count(), "{what}");
                assert_eq!(plain.bodies().count(), deep.bodies().count(), "{what}");
                assert_eq!(plain.devices().count(), deep.devices().count(), "{what}");
                assert_eq!(plain.material_counts(), deep.material_counts(), "{what}");
                assert_ne!(
                    plain.state_hash(),
                    deep.state_hash(),
                    "{what}: bands hashed"
                );
            }
        }
    }
}

#[test]
fn layered_builds_are_deterministic_and_round_trip_a_save() {
    for preset in PLANTED {
        for size in [(128, 72), (320, 180)] {
            for seed in [1, 5] {
                let w = layered(preset, size, seed);
                let what = format!("{} {}x{} seed {seed}", preset.id(), size.0, size.1);
                assert_eq!(
                    w.state_hash(),
                    layered(preset, size, seed).state_hash(),
                    "{what}"
                );
                assert_eq!(w.build_band(), None, "{what}");
                let back =
                    save::decode(&save::encode(&w), MaterialTable::builtin().unwrap()).unwrap();
                assert_eq!(back.state_hash(), w.state_hash(), "{what}");
                let bands = |w: &World| -> Vec<_> {
                    w.plants().map(|p| (p.id, p.band)).collect::<Vec<_>>()
                };
                assert_eq!(bands(&back), bands(&w), "{what}");
                let body_bands = |w: &World| -> Vec<_> { w.bodies().map(|b| b.bands).collect() };
                assert_eq!(body_bands(&back), body_bands(&w), "{what}");
            }
        }
    }
}

#[test]
fn layered_planted_tanks_put_stems_behind_hardscape_behind_carpets() {
    let stems = ["rotala", "ludwigia", "bacopa", "hygrophila", "cabomba"];
    let carpets = ["dwarf_hairgrass", "monte_carlo"];
    for preset in PLANTED {
        for size in SIZES {
            for seed in 0..4 {
                let w = layered(preset, size, seed);
                let what = format!("{} {}x{} seed {seed}", preset.id(), size.0, size.1);
                let bands_of = |names: &[&str]| -> Vec<u8> {
                    w.plants()
                        .filter(|p| names.contains(&species_name(&w, p).as_str()))
                        .map(|p| p.band)
                        .collect()
                };
                for b in w.bodies() {
                    assert!(
                        (2..=5).contains(&b.bands.0),
                        "{what}: hardscape band {:?}",
                        b.bands
                    );
                }
                let (stem, carpet) = (bands_of(&stems), bands_of(&carpets));
                // Stems stand at the back, in the tall streets (Dutch's
                // trimmed ones step forward) and carpets in front.
                if preset == TankPreset::Dutch {
                    // Tall streets at 5–7, trimmed ones at 3–4, the
                    // vallisneria backdrop at 6–7 and other rosettes at 2–5.
                    assert!(stem.iter().all(|b| (3..=7).contains(b)), "{what}: {stem:?}");
                    let vals = bands_of(&["vallisneria"]);
                    assert!(vals.iter().all(|b| (6..=7).contains(b)), "{what}: {vals:?}");
                    let all: Vec<u8> = w.plants().map(|p| p.band).collect();
                    assert!(all.iter().all(|b| (2..=7).contains(b)), "{what}: {all:?}");
                    assert!(!all.is_empty(), "{what}: a Dutch tank has plants");
                } else {
                    assert!(stem.iter().all(|b| (5..=7).contains(b)), "{what}: {stem:?}");
                }
                assert!(carpet.iter().all(|b| *b <= 2), "{what}: {carpet:?}");
                if let (Some(&far), Some(&near)) = (stem.iter().max(), carpet.iter().min()) {
                    assert!(far >= near, "{what}");
                    assert!(stem.iter().min() >= carpet.iter().max(), "{what}");
                }
                // Devices keep their default depth, against the back glass.
                let plain = build(preset, size, seed);
                for (d, p) in w.devices().zip(plain.devices()) {
                    assert_eq!(d.bands.1, desktank_sim::DEPTH_BANDS - 1, "{what}: device");
                    assert_eq!(d.bands, p.bands, "{what}: device band as unlayered");
                }
            }
        }
    }
}

#[test]
fn layered_focal_hardscape_sits_nearer_than_its_companions() {
    for seed in 0..6 {
        let w = layered(TankPreset::Iwagumi, (320, 180), seed);
        let mut stones: Vec<_> = w.bodies().collect();
        // The main stone is the largest; every other stone is behind it.
        stones.sort_by_key(|b| std::cmp::Reverse(b.cells));
        let (main, rest) = stones.split_first().expect("a main stone");
        for s in rest {
            assert!(
                s.bands.0 > main.bands.0,
                "seed {seed}: {:?} vs {:?}",
                s.bands,
                main.bands
            );
        }
    }
}

#[test]
fn layered_epiphytes_share_their_hardscape_band() {
    let w = layered(TankPreset::Nature, (320, 180), 2);
    let wood = w.materials().id("driftwood").unwrap();
    let body = w.bodies().find(|b| b.material == wood).expect("wood");
    let ferns: Vec<_> = w
        .plants()
        .filter(|p| {
            ["java_fern", "java_moss", "christmas_moss"].contains(&species_name(&w, p).as_str())
        })
        .collect();
    assert_ne!(ferns.len(), 0, "epiphytes grow on the wood");
    for p in ferns {
        assert_eq!(p.band, body.bands.0);
    }
}
