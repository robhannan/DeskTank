//! SPEC T6 acceptance tests: plant growth and wilting, moss, algae with
//! overfeeding and a water change, and the water-quality score.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use super::top_lit;
use desktank_sim::{
    Brush, FieldKind, LIFE_DAY_SECONDS, LIFE_DAY_TICKS, MaterialId, MaterialTable, Propagule,
    RANDOM_TICK_BUDGET, Rect, World, WorldConfig, save,
};

/// Plant cells a fed and lit cutting grows in 10 simulated minutes, at
/// least. Measured on seeds 0–5 in [`planted_in`] a [`DEEP`] tank, in the
/// default light: 210–217 cells; N leaves a margin below the smallest.
const N: usize = 150;
/// Rows of a tank deep enough that the light at the bed, side light and all
/// (#647), is near what the hygrophila likes. In the 120-row tank the
/// default light is brighter than its optimum (0.35, falling to nothing at
/// 1.0) and it grows a third less.
const DEEP: usize = 200;
/// Ticks in a simulated minute.
const MINUTE: u32 = 1200;

fn world(width: usize, height: usize, seed: u64) -> World {
    top_lit::world(
        WorldConfig {
            width,
            height,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
}

fn id(w: &World, name: &str) -> MaterialId {
    w.materials().id(name).unwrap()
}

fn count(w: &World, names: &[&str]) -> usize {
    let counts = w.material_counts();
    names.iter().map(|n| counts[usize::from(id(w, n).0)]).sum()
}

fn rect(x0: usize, y0: usize, x1: usize, y1: usize) -> Rect {
    Rect { x0, y0, x1, y1 }
}

fn run(w: &mut World, ticks: u32) {
    for _ in 0..ticks {
        w.tick();
    }
}

const PLANT: &[&str] = &["stem", "leaf", "root"];

/// A tank with a substrate bed `bed` rows deep and one cutting dropped at
/// `x`.
fn planted(seed: u64, substrate: &str, bed: usize, x: i64) -> World {
    planted_in(120, seed, substrate, bed, x)
}

/// [`planted`] in a tank `height` rows tall.
fn planted_in(height: usize, seed: u64, substrate: &str, bed: usize, x: i64) -> World {
    let mut w = world(160, height, seed);
    let s = id(&w, substrate);
    w.fill_rect(rect(0, height - bed, 160, height), s, Brush::Replace)
        .unwrap();
    let cutting = id(&w, "cutting");
    w.paint(x, 20, 0, cutting, Brush::Pour).unwrap();
    w
}

#[test]
fn a_fed_and_lit_plant_grows_at_least_n_cells_in_10_minutes() {
    for seed in 0..3 {
        let mut w = planted_in(DEEP, seed, "aquasoil", 12, 80);
        run(&mut w, 10 * MINUTE);
        let cells = count(&w, PLANT);
        assert!(cells >= N, "seed {seed}: grew {cells} cells, want >= {N}");
        for part in PLANT {
            assert!(count(&w, &[part]) > 0, "seed {seed}: no {part}");
        }
        // The stem stands on its roots and stops at its full height.
        assert!(count(&w, &["stem"]) <= 48);
    }
}

#[test]
fn unsuitable_cuttings_rot_within_one_day() {
    for (name, method, substrate, shaded) in [
        ("hygrophila", Propagule::Cuttings, "sand", false),
        ("hygrophila", Propagule::Cuttings, "aquasoil", true),
        ("java_moss", Propagule::Fragments, "aquasoil", false),
        ("vallisneria", Propagule::Runners, "sand", false),
        ("duckweed", Propagule::Buds, "sand", true),
    ] {
        // A lid shades the water under it only where no light comes in
        // through the side panes (#647), so a shaded case has none.
        let _top = shaded.then(top_lit::guard);
        let mut w = world(48, 48, 1);
        let bed = id(&w, substrate);
        w.fill_rect(rect(0, 40, 48, 48), bed, Brush::Replace)
            .unwrap();
        if shaded {
            lid(&mut w);
        }
        let species = w.plant_species().id(name).unwrap();
        w.paint_plant(24, 39, 0, species, method).unwrap();
        run(&mut w, 5 * MINUTE);
        assert_eq!(w.plant_count(), 0, "{name}");
        assert_eq!(count(&w, &["cutting"]), 1, "{name}");
        let dead = id(&w, "dead_plant");
        let found_dead = (5 * MINUTE..LIFE_DAY_TICKS).any(|_| {
            w.tick();
            w.cell(24, 39).unwrap().material == dead
        });
        assert!(found_dead, "{name} did not rot within one in-tank day");
        assert_eq!(w.plant_count(), 0, "{name}");

        if substrate == "sand" && name == "hygrophila" {
            let detritus = id(&w, "detritus");
            let water = id(&w, "water");
            let became_detritus = (0..3 * MINUTE).any(|_| {
                w.tick();
                w.cell(24, 39).unwrap().material == detritus
            });
            assert!(became_detritus, "dead plant did not decay to detritus");
            let dissolved = (0..4 * MINUTE).any(|_| {
                w.tick();
                w.cell(24, 39).unwrap().material == water
            });
            assert!(dissolved, "detritus did not dissolve into water");
            assert_eq!(count(&w, &["detritus", "dead_plant", "cutting"]), 0);
            assert!(w.field(FieldKind::Nutrient).at_cell(24, 39) > 0.0);
        }
    }
}

#[test]
fn suitable_unrooted_cuttings_do_not_age() {
    // A tank of ordinary size: in a 48-cell one the side light (#647) fills
    // the water to the surface light, 1.0, past what the stand-in stem
    // (hygrophila) takes, so it dies and frees the cap for the cutting.
    let mut w = world(160, 120, 3);
    let aquasoil = id(&w, "aquasoil");
    w.fill_rect(rect(0, 112, 160, 120), aquasoil, Brush::Replace)
        .unwrap();
    // Fill the plant cap of 1 with a separate plant so the cutting stays
    // unrooted despite suitable light, nutrients and substrate.
    w.set_plant_cap(1);
    let stem = id(&w, "stem");
    w.set_cell(4, 111, stem).unwrap();
    run(&mut w, MINUTE);
    assert_eq!(w.plant_count(), 1);
    let rotala = w.plant_species().id("rotala").unwrap();
    w.paint_plant(80, 111, 0, rotala, Propagule::Cuttings)
        .unwrap();
    run(&mut w, LIFE_DAY_TICKS);
    let cell = w.cell(80, 111).unwrap();
    assert_eq!(cell.material, id(&w, "cutting"));
    assert_eq!(cell.state, u16::from(rotala.0));
}

#[test]
fn seeds_wait_and_catch_up_rots_cuttings() {
    let mut w = world(48, 32, 2);
    let sand = id(&w, "sand");
    w.fill_rect(rect(0, 24, 48, 32), sand, Brush::Replace)
        .unwrap();
    let seed = id(&w, "seed");
    let cutting = id(&w, "cutting");
    w.set_cell(16, 23, seed).unwrap();
    w.set_cell(32, 23, cutting).unwrap();
    w.catch_up(LIFE_DAY_SECONDS);
    assert_eq!(w.cell(32, 23).unwrap().material, id(&w, "dead_plant"));
    run(&mut w, LIFE_DAY_TICKS + MINUTE);
    let seed_cell = w.cell(16, 23).unwrap();
    assert_eq!(seed_cell.material, seed);
    assert_eq!(seed_cell.state, 0);
}

#[test]
fn a_dense_cutting_bed_ages_without_waking_chunks() {
    let mut w = world(256, 24, 4);
    let sand = id(&w, "sand");
    w.fill_rect(rect(0, 20, 256, 24), sand, Brush::Replace)
        .unwrap();
    let moss = w.plant_species().id("java_moss").unwrap();
    for y in 18..20 {
        for x in 0..256 {
            w.paint_plant(x, y, 0, moss, Propagule::Fragments).unwrap();
        }
    }
    assert!(count(&w, &["cutting"]) > RANDOM_TICK_BUDGET);
    run(&mut w, MINUTE);
    let age = w.cell(128, 19).unwrap().state >> 8;
    for _ in MINUTE..5 * MINUTE {
        w.tick();
        assert_eq!(w.awake_chunks(), 0);
        assert!(w.random_tick_stats().visited <= RANDOM_TICK_BUDGET);
    }
    assert!(w.cell(128, 19).unwrap().state >> 8 > age);
    for _ in 5 * MINUTE..LIFE_DAY_TICKS {
        w.tick();
        assert!(w.random_tick_stats().visited <= RANDOM_TICK_BUDGET);
    }
    assert_eq!(count(&w, &["cutting"]), 0);
    assert_eq!(w.plant_count(), 0);
}

#[test]
fn saved_cuttings_keep_species_and_rot_timing() {
    let mut w = world(24, 24, 5);
    let sand = id(&w, "sand");
    w.fill_rect(rect(0, 16, 24, 24), sand, Brush::Replace)
        .unwrap();
    let rotala = w.plant_species().id("rotala").unwrap();
    w.paint_plant(12, 15, 0, rotala, Propagule::Cuttings)
        .unwrap();
    run(&mut w, 4 * MINUTE);
    let cell = w.cell(12, 15).unwrap();
    assert_eq!(cell.material, id(&w, "cutting"));
    assert_eq!(cell.state.to_le_bytes()[0], rotala.0);
    assert!(cell.state >> 8 > 0);
    let mut loaded = save::decode(&save::encode(&w), MaterialTable::builtin().unwrap()).unwrap();
    assert_eq!(loaded.cell(12, 15), Some(cell));
    assert_eq!(loaded.state_hash(), w.state_hash());
    let dead = id(&w, "dead_plant");
    let rotted = (4 * MINUTE..LIFE_DAY_TICKS).any(|_| {
        w.tick();
        loaded.tick();
        assert_eq!(loaded.cell(12, 15), w.cell(12, 15));
        w.cell(12, 15).unwrap().material == dead
    });
    assert!(rotted);
    assert_eq!(loaded.state_hash(), w.state_hash());
}

/// Glues a slab of rock across the top two field rows of water, which
/// blocks all but 1% of the light.
fn lid(w: &mut World) {
    let rock = id(w, "rock");
    w.fill_rect(rect(0, 8, w.width(), 24), rock, Brush::Replace)
        .unwrap();
    let body = w.body_at(0, 8).unwrap();
    assert!(w.set_anchored(body, true));
}

#[test]
fn plants_wilt_without_light() {
    // The lid shuts out the light from the top only: with side light the
    // water under it stays lit (#647), so the dark needs none.
    let _top = top_lit::guard();
    let mut w = planted(2, "aquasoil", 12, 80);
    run(&mut w, 10 * MINUTE);
    let grown = count(&w, &["stem", "leaf"]);
    assert!(grown >= 100);
    lid(&mut w);
    run(&mut w, 2 * MINUTE);
    let dead = count(&w, &["dead_plant", "detritus"]);
    assert!(dead > 0, "wilted cells become dead plant matter");
    run(&mut w, 8 * MINUTE);
    let left = count(&w, &["stem", "leaf"]);
    assert!(
        left * 10 <= grown,
        "{left} of {grown} cells left in the dark"
    );
}

#[test]
fn plants_wilt_without_nutrients() {
    let mut w = planted_in(DEEP, 3, "aquasoil", 12, 80);
    run(&mut w, 10 * MINUTE);
    let grown = count(&w, PLANT);
    // Starve it: take the aquasoil away and drain the field every tick.
    let water = id(&w, "water");
    w.fill_rect(rect(0, DEEP - 12, 160, DEEP), water, Brush::Replace)
        .unwrap();
    let before_count = count(&w, PLANT);
    for _ in 0..10 * MINUTE {
        for fy in 0..w.field(FieldKind::Nutrient).height() {
            for fx in 0..w.field(FieldKind::Nutrient).width() {
                w.add_to_field(FieldKind::Nutrient, fx * 8, fy * 8, -1.0);
            }
        }
        w.tick();
    }
    let left = count(&w, PLANT);
    assert!(before_count > 0 && grown >= N);
    assert!(
        left * 10 <= before_count,
        "{left} of {before_count} cells left unfed"
    );
}

#[test]
fn co2_speeds_growth() {
    let grow = |co2: bool| {
        let mut w = planted(4, "aquasoil", 12, 80);
        for _ in 0..4 * MINUTE {
            if co2 {
                for fy in 0..w.field(FieldKind::Co2).height() {
                    for fx in 0..w.field(FieldKind::Co2).width() {
                        let v = w.field(FieldKind::Co2).get(fx, fy);
                        w.add_to_field(FieldKind::Co2, fx * 8, fy * 8, 1.0 - v);
                    }
                }
            }
            w.tick();
        }
        count(&w, &["stem", "leaf"])
    };
    let (with, without) = (grow(true), grow(false));
    assert!(
        with as f64 >= 1.4 * without as f64,
        "with CO₂ {with}, without {without}"
    );
}

#[test]
fn moss_grows_over_rock_and_unattached_moss_falls_off() {
    // T6b: moss is the java_moss species; its cuttings root where they
    // land on rock or wood, and its cells are plant stems.
    let mut w = world(160, 120, 5);
    let (rock, water) = (id(&w, "rock"), id(&w, "water"));
    w.fill_rect(rect(60, 70, 100, 90), rock, Brush::Replace)
        .unwrap();
    let body = w.body_at(60, 70).unwrap();
    assert!(w.set_anchored(body, true));
    let moss = w.plant_species().id("java_moss").unwrap();
    // Cuttings poured over the rock: those landing on it root.
    w.paint_plant(80, 60, 2, moss, Propagule::Fragments)
        .unwrap();
    run(&mut w, 3 * MINUTE);
    let attached = |w: &World| {
        let mut n = 0;
        for y in 1..w.height() - 1 {
            for x in 1..w.width() - 1 {
                let Some(p) = w.plant_at(x, y) else { continue };
                assert_eq!(w.plant(p).unwrap().species, moss);
                let touches = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dy)| {
                    let c = w.cell(x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
                    c.is_some_and(|c| c.material == rock)
                });
                assert!(touches, "moss at ({x}, {y}) isn't on the rock");
                n += 1;
            }
        }
        n
    };
    let kept = attached(&w);
    assert!(kept > 0, "no moss rooted on the rock");
    // It creeps along the rock: water holds a little nutrient here.
    for fy in 0..w.field(FieldKind::Nutrient).height() {
        for fx in 0..w.field(FieldKind::Nutrient).width() {
            w.add_to_field(FieldKind::Nutrient, fx * 8, fy * 8, 0.2);
        }
    }
    run(&mut w, 10 * MINUTE);
    let grown = attached(&w);
    assert!(grown >= kept + 20, "moss grew from {kept} to {grown}");
    // Take away the right half of the rock below its top row: the moss on
    // top there touches nothing and falls off as dead plant matter.
    w.fill_rect(rect(80, 71, 100, 90), water, Brush::Replace)
        .unwrap();
    w.fill_rect(rect(80, 70, 100, 71), water, Brush::Replace)
        .unwrap();
    let on_top = |w: &World| (80..100).filter(|&x| w.plant_at(x, 69).is_some()).count();
    assert!(on_top(&w) > 0, "moss covered the right half's top");
    run(&mut w, 2 * MINUTE);
    assert!(count(&w, &["dead_plant", "detritus"]) > 0);
    assert_eq!(on_top(&w), 0, "the moss there fell off");
    // What is left (and has crept onto the new face) is all on the rock.
    assert!(attached(&w) > 0);
}

/// A sand-bottomed tank with no plants, fed far too much: a pinch of
/// pellets every 15 s for the first 10 minutes. Each pellet rots into
/// detritus after 10 minutes, which breaks down into nutrients 3 minutes
/// later. Returns the tank and a stepper that feeds and ticks once.
fn overfed(seed: u64) -> (World, impl FnMut(&mut World)) {
    let mut w = world(320, 180, seed);
    let sand = id(&w, "sand");
    w.fill_rect(rect(0, 168, 320, 180), sand, Brush::Replace)
        .unwrap();
    let pellet = id(&w, "sinking_pellet");
    let mut t = 0u32;
    let step = move |w: &mut World| {
        if t.is_multiple_of(300) && t / 300 < 40 {
            let k = i64::from(t / 300);
            w.paint(20 + (k * 97) % 280, 20, 3, pellet, Brush::Pour)
                .unwrap();
        }
        t += 1;
        w.tick();
    };
    (w, step)
}

#[test]
fn overfeeding_grows_algae_and_a_water_change_clears_it() {
    let (mut w, mut step) = overfed(0);
    let mut worst = 1.0_f32;
    for _ in 0..30 * MINUTE {
        step(&mut w);
        if w.tick_count().is_multiple_of(u64::from(MINUTE)) {
            let eco = w.ecosystem();
            if w.tick_count().is_multiple_of(10 * u64::from(MINUTE)) {
                eprintln!(
                    "{} min: nutrient {:.3}, {:.1}% coat",
                    w.tick_count() / u64::from(MINUTE),
                    eco.mean_nutrient,
                    eco.algae_coverage * 100.0
                );
            }
            worst = worst.min(eco.quality);
        }
    }
    let before = w.ecosystem();
    assert!(
        before.algae_coverage > 0.05,
        "algae covers {:.1}% after 30 minutes",
        before.algae_coverage * 100.0
    );
    assert!(before.mean_nutrient > 0.6, "{before:?}");
    // Rotting food fouls the water.
    assert!(worst < 0.9, "quality never fell below {worst}");
    w.water_change();
    let after_change = w.ecosystem();
    assert!(after_change.quality > before.quality);
    assert!(after_change.mean_nutrient < 0.5 * before.mean_nutrient + 1e-3);
    for _ in 0..10 * MINUTE {
        step(&mut w);
    }
    let after = w.ecosystem();
    eprintln!(
        "10 min after the water change: nutrient {:.3}, {:.1}% coat",
        after.mean_nutrient,
        after.algae_coverage * 100.0
    );
    assert!(
        after.algae_coverage < 0.01,
        "algae still covers {:.1}% 10 minutes after the water change",
        after.algae_coverage * 100.0
    );
}

#[test]
fn a_water_change_siphons_debris_and_dilutes_the_fields() {
    let mut w = world(160, 120, 6);
    for (name, x) in [
        ("waste", 20),
        ("detritus", 50),
        ("dead_plant", 80),
        ("sinking_pellet", 110),
    ] {
        let m = id(&w, name);
        w.paint(x, 100, 3, m, Brush::Pour).unwrap();
    }
    let rock = id(&w, "rock");
    w.paint(140, 100, 3, rock, Brush::Replace).unwrap();
    w.add_to_field(FieldKind::Nutrient, 40, 40, 2.0);
    w.add_to_field(FieldKind::Co2, 40, 40, 1.0);
    let debris = count(&w, &["waste", "detritus", "dead_plant", "sinking_pellet"]);
    let rocks = count(&w, &["rock"]);
    let polluted = w.ecosystem();
    assert!(polluted.pollutant_cells > 0);
    assert_eq!(w.water_change(), debris);
    assert_eq!(
        count(&w, &["waste", "detritus", "dead_plant", "sinking_pellet"]),
        0
    );
    assert_eq!(count(&w, &["rock"]), rocks);
    assert!((w.field(FieldKind::Nutrient).total() - 1.0).abs() < 1e-5);
    assert!((w.field(FieldKind::Co2).total() - 0.5).abs() < 1e-5);
    let clean = w.ecosystem();
    assert_eq!(clean.pollutant_cells, 0);
    assert!(
        clean.quality > polluted.quality,
        "{clean:?} vs {polluted:?}"
    );
}

#[test]
fn plants_raise_water_quality() {
    // Nutrients just over the comfortable level cost some quality; a
    // planted tank earns it back.
    let quality = |plants: bool| {
        let mut w = planted(1, "sand", 12, 80);
        if plants {
            let (stem, leaf) = (id(&w, "stem"), id(&w, "leaf"));
            w.fill_rect(rect(70, 40, 71, 108), stem, Brush::Replace)
                .unwrap();
            w.fill_rect(rect(71, 40, 74, 108), leaf, Brush::Replace)
                .unwrap();
        }
        for fy in 0..w.field(FieldKind::Nutrient).height() {
            for fx in 0..w.field(FieldKind::Nutrient).width() {
                w.add_to_field(FieldKind::Nutrient, fx * 8, fy * 8, 0.8);
            }
        }
        w.ecosystem()
    };
    let (bare, planted) = (quality(false), quality(true));
    assert!(bare.quality < 1.0 && planted.plant_cells > 200);
    assert!(planted.quality > bare.quality, "{planted:?} vs {bare:?}");
}

#[test]
fn a_planted_tank_is_deterministic_and_falls_asleep_once_grown() {
    let grow = |seed| {
        let mut w = planted(seed, "aquasoil", 12, 50);
        let seed_id = id(&w, "seed");
        w.paint(110, 20, 1, seed_id, Brush::Pour).unwrap();
        run(&mut w, 30 * MINUTE);
        w
    };
    let (a, b) = (grow(7), grow(7));
    assert_eq!(a.state_hash(), b.state_hash());
    assert_ne!(a.state_hash(), grow(8).state_hash());
    // Grown plants only wake chunks when they change; a grown tank sleeps.
    let mut w = a;
    assert!(count(&w, PLANT) > 2 * N);
    let mut asleep = 0;
    for _ in 0..10 * MINUTE {
        w.tick();
        asleep = if w.awake_chunks() == 0 { asleep + 1 } else { 0 };
    }
    assert!(asleep > 0, "still awake after 40 minutes");
}
