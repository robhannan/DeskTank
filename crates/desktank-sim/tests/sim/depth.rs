//! 2.5D depth, part 1 (D24): creatures pass plant cells in other depth
//! bands, so food lodged inside a dense plant is reached and fish don't
//! stall against plants.
#![allow(clippy::cast_precision_loss, clippy::many_single_char_names)]

use desktank_sim::save;
use desktank_sim::species::Zone;
use desktank_sim::{
    BAND_REACH, Brush, Creature, DEPTH_BANDS, MaterialId, MaterialTable, MovementClass, Propagule,
    Rect, SpeciesId, TICKS_PER_SECOND, World, WorldConfig,
};

fn world(width: usize, height: usize, seed: u64) -> World {
    World::new(
        WorldConfig {
            width,
            height,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap()
}

fn id(w: &World, name: &str) -> MaterialId {
    w.materials().id(name).unwrap()
}

fn species(w: &World, name: &str) -> SpeciesId {
    w.species().id(name).unwrap()
}

fn run(w: &mut World, ticks: u32) {
    for _ in 0..ticks {
        w.tick();
    }
}

/// A tank with a dense stand of `plant` grown for ten minutes on aquasoil
/// (from cuttings, or the species' default).
fn thicket(seed: u64, plant: &str) -> World {
    thicket_spaced(seed, plant, 4)
}

/// [`thicket`] with a plant every `spacing` columns. The default light
/// (#647) is brighter than the hygrophila likes, so it grows thinner than
/// before: a test that needs the stand tight plants it closer.
fn thicket_spaced(seed: u64, plant: &str, spacing: usize) -> World {
    let mut w = world(120, 80, seed);
    let soil = id(&w, "aquasoil");
    w.fill_rect(
        Rect {
            x0: 0,
            y0: 72,
            x1: 120,
            y1: 80,
        },
        soil,
        Brush::Replace,
    )
    .unwrap();
    let kind = w.plant_species().id(plant).unwrap();
    for x in (44..=76).step_by(spacing) {
        let s = w.plant_species().get(kind).unwrap();
        let from = if s.grows_from(Propagule::Cuttings) {
            Propagule::Cuttings
        } else {
            s.default_propagule()
        };
        w.paint_plant(x, 71, 0, kind, from).unwrap();
    }
    run(&mut w, 10 * 60 * TICKS_PER_SECOND);
    w
}

/// The food cells with plant cells on both sides of their row.
fn lodged(w: &World, food: MaterialId) -> Vec<(usize, usize)> {
    let plant = |x: usize, y: usize| w.plant_at(x, y).is_some();
    let mut out = Vec::new();
    for y in 0..w.height() {
        for x in 1..w.width() - 1 {
            if w.cell(x, y).unwrap().material == food
                && (0..x).rev().take(4).any(|l| plant(l, y))
                && (x + 1..w.width()).take(4).any(|r| plant(r, y))
            {
                out.push((x, y));
            }
        }
    }
    out
}

/// Seconds until up to eight food cells lodged in a ten-minute stand of
/// `plant` are eaten by four hungry tetras, with the rest of the food
/// cleared.
fn lodged_food_eaten(seed: u64, plant: &str, limit: u32) -> Result<f64, String> {
    let mut w = thicket(seed, plant);
    let (worm, water) = (id(&w, "bloodworm"), id(&w, "water"));
    // Food falls past plants in other bands and rolls off leaves (#613), so
    // little lodges in the canopy itself. A ledge catches it between the
    // stems above the bed, which is the reach this test checks.
    let rock = id(&w, "rock");
    let ledge = 60;
    w.fill_rect(
        Rect {
            x0: 44,
            x1: 76,
            y0: ledge,
            y1: ledge + 1,
        },
        rock,
        Brush::Replace,
    )
    .unwrap();
    assert!(w.set_anchored(w.body_at(60, ledge).unwrap(), true));
    for x in (46..=74).step_by(7) {
        w.paint(x, 20, 1, worm, Brush::Pour).unwrap();
    }
    run(&mut w, 30 * TICKS_PER_SECOND);
    // The deepest eight, so four tetras (four bites each fill one) stay
    // hungry until the last.
    let mut stuck = lodged(&w, worm);
    stuck.retain(|&(_, y)| y < ledge);
    stuck.sort_by_key(|&(x, y)| (core::cmp::Reverse(y), x));
    stuck.truncate(8);
    if stuck.is_empty() {
        return Err(format!("no food lodged in the {plant}"));
    }
    for y in 0..w.height() {
        for x in 0..w.width() {
            if w.cell(x, y).unwrap().material == worm && !stuck.contains(&(x, y)) {
                w.set_cell(x, y, water).unwrap();
            }
        }
    }
    let tetra = species(&w, "neon_tetra");
    for (x, y) in [(10, 30), (110, 30), (10, 55), (110, 55)] {
        let fish = w.add_creature(tetra, x, y).unwrap();
        assert!(w.set_creature_satiety(fish, 0));
    }
    // Every worm left is one of the lodged ones (the rest were cleared):
    // done when none is left, wherever a lodged one may have slipped to.
    let left = |w: &World| -> Vec<(usize, usize)> {
        w.cells()
            .iter()
            .enumerate()
            .filter(|&(_, cell)| cell.material == worm)
            .map(|(i, _)| (i % w.width(), i / w.width()))
            .collect()
    };
    for t in 0..limit {
        if left(&w).is_empty() {
            return Ok(f64::from(t) / f64::from(TICKS_PER_SECOND));
        }
        w.tick();
    }
    let left = left(&w);
    Err(format!("{plant}: food left at {left:?}"))
}

#[test]
fn food_lodged_in_a_dense_plant_is_eaten() {
    // Whether any food lodges in a stand is chance (most seeds lodge none),
    // so these are seeds that do in the default light.
    for (seed, plant) in [
        (2, "hygrophila"),
        (4, "rotala"),
        (7, "hygrophila"),
        (10, "rotala"),
    ] {
        match lodged_food_eaten(seed, plant, 20 * TICKS_PER_SECOND) {
            Ok(s) => eprintln!("seed {seed}: food lodged in {plant} eaten after {s:.1} s"),
            Err(e) => panic!("seed {seed}: {e}"),
        }
    }
}

/// The longest each swimmer sat still (its centre unmoved), in ticks, over
/// `minutes` in a planted tank fed every half minute.
fn longest_stalls(seed: u64, minutes: u32) -> Vec<(String, u32)> {
    let mut w = world(160, 96, seed);
    // Keep the tracked swimmers alive together, including prey-sized fish.
    w.set_easy_mode(true);
    let soil = id(&w, "aquasoil");
    w.fill_rect(
        Rect {
            x0: 0,
            y0: 86,
            x1: 160,
            y1: 96,
        },
        soil,
        Brush::Replace,
    )
    .unwrap();
    for (x, plant) in [
        (20, "hygrophila"),
        (26, "rotala"),
        (40, "vallisneria"),
        (50, "rotala"),
        (60, "ludwigia"),
        (66, "hygrophila"),
        (76, "bacopa"),
        (90, "cabomba"),
        (100, "ludwigia"),
        (110, "amazon_sword"),
        (120, "bacopa"),
        (130, "rotala"),
        (136, "bacopa"),
    ] {
        let kind = w.plant_species().id(plant).unwrap();
        let from = w.plant_species().get(kind).unwrap().default_propagule();
        w.paint_plant(x, 85, 0, kind, from).unwrap();
    }
    run(&mut w, 10 * 60 * TICKS_PER_SECOND);
    // The stand is dense in the default light, which (#647) is brighter than
    // the hygrophila likes: grown 1700 cells here, the top-lit tank's 1250.
    let counts = w.material_counts();
    let stand: usize = ["stem", "leaf", "root"]
        .iter()
        .map(|n| counts[usize::from(id(&w, n).0)])
        .sum();
    assert!(stand >= 1400, "seed {seed}: the stand grew {stand} cells");
    let swimmers: Vec<_> = w
        .species()
        .iter()
        // Live food can be eaten even in easy mode, which would remove it
        // from the cohort tracked throughout this movement test.
        .filter(|s| !s.live_food && matches!(s.zone, Zone::Mid | Zone::Surface))
        .map(|s| s.id)
        .collect();
    for (k, &s) in swimmers.iter().enumerate() {
        // Give large swimmers a gap in the planted stand.
        let art = w.species().get(s).unwrap();
        if art.size_of(false).0.max(art.size_of(true).0) > 16 {
            let spot = (15..150)
                .step_by(5)
                .find(|&x| w.add_creature(s, x, 40).is_ok());
            assert!(spot.is_some(), "no room for {s:?}");
            continue;
        }
        for j in 0..3_i64 {
            let x = 15 + (j * 50 + i64::try_from(k).unwrap() * 4) % 135;
            w.add_creature(s, x, 50).unwrap();
        }
    }
    let worm = id(&w, "bloodworm");
    let n = w.creatures().len();
    let (mut still, mut longest) = (vec![0_u32; n], vec![0_u32; n]);
    let mut last: Vec<_> = w.creatures().iter().map(Creature::centre).collect();
    for t in 0..minutes * 60 * TICKS_PER_SECOND {
        if t % (30 * TICKS_PER_SECOND) == 0 {
            let x = i64::from(t / 600 % 7) * 20 + 20;
            w.paint(x, 10, 2, worm, Brush::Pour).unwrap();
        }
        w.tick();
        for (i, c) in w.creatures().iter().enumerate() {
            // Never inside anything that blocks it in its band.
            let b = w.creature_body(c);
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    let m = w.materials().get(w.cell(x, y).unwrap().material).unwrap();
                    let open = m.passable
                        || matches!(m.class, MovementClass::Buoyant)
                        || (m.class == MovementClass::Liquid && m.density >= 0.5)
                        || w.plant_band(x, y)
                            .is_some_and(|p| p.abs_diff(c.band()) > BAND_REACH);
                    assert!(open, "tick {t}: {:?} in {} at ({x}, {y})", c.id(), m.name);
                }
            }
            if c.centre() == last[i] {
                still[i] += 1;
                longest[i] = longest[i].max(still[i]);
            } else {
                still[i] = 0;
                last[i] = c.centre();
            }
        }
    }
    assert_eq!(w.creatures().len(), n);
    w.creatures()
        .iter()
        .zip(longest)
        .map(|(c, l)| (w.species().get(c.species()).unwrap().name.clone(), l))
        .collect()
}

#[test]
fn swimmers_never_stall_against_plants() {
    // Before depth bands a schooler pressed against a plant towards its
    // school sat still for up to 42 s (848 ticks) here; now a swimmer
    // holds still at most while it shifts band past a plant.
    for seed in [1, 2] {
        for (name, ticks) in longest_stalls(seed, 10) {
            eprintln!("seed {seed}: {name} longest still {ticks} ticks");
            // A gourami that has had enough of open water hides still in
            // the plants until it has settled (#436), which takes up to ten
            // seconds. The gourami can also hold still when frightened
            // (11.4 s in seed 1).
            let longest = if name == "honey_gourami" { 12 } else { 5 };
            assert!(
                ticks <= longest * TICKS_PER_SECOND,
                "seed {seed}: {name} sat still for {ticks} ticks"
            );
        }
    }
}

#[test]
fn plant_cells_have_bands_by_part() {
    let stems = thicket(5, "hygrophila");
    let (stem, leaf) = (id(&stems, "stem"), id(&stems, "leaf"));
    let mut spread = std::collections::BTreeSet::new();
    for p in stems.plants() {
        let b = p.bounds;
        let base = stems.plant_band(p.base.0, p.base.1).unwrap();
        spread.insert(base);
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                if stems.plant_at(x, y) != Some(p.id) {
                    continue;
                }
                let band = stems.plant_band(x, y).unwrap();
                assert!(band < DEPTH_BANDS);
                let m = stems.cell(x, y).unwrap().material;
                if m == stem {
                    assert_eq!(band, base, "a stem keeps its plant's band");
                } else if m == leaf {
                    assert!(band.abs_diff(base) <= 1, "a leaf is a band off at most");
                }
            }
        }
    }
    assert!(
        spread.len() >= 3,
        "plants spread over the bands: {spread:?}"
    );
    // A rosette's blades fan over up to two bands each way, by column.
    let rosettes = thicket(6, "vallisneria");
    let leaf = id(&rosettes, "leaf");
    let mut fan = std::collections::BTreeSet::new();
    for p in rosettes.plants() {
        let base = rosettes.plant_band(p.base.0, p.base.1).unwrap();
        for y in p.bounds.y0..p.bounds.y1 {
            for x in p.bounds.x0..p.bounds.x1 {
                if rosettes.plant_at(x, y) == Some(p.id)
                    && rosettes.cell(x, y).unwrap().material == leaf
                {
                    let band = rosettes.plant_band(x, y).unwrap();
                    assert!(band.abs_diff(base) <= 2);
                    fan.insert(i16::from(band) - i16::from(base));
                }
            }
        }
    }
    assert!(fan.len() >= 3, "blades fan out: {fan:?}");
    // Nothing else has a band; bands are the same in a replay.
    assert_eq!(stems.plant_band(0, 0), None);
    assert_eq!(stems.plant_band(0, 79), None);
    let again = thicket(5, "hygrophila");
    for y in 0..80 {
        for x in 0..120 {
            assert_eq!(stems.plant_band(x, y), again.plant_band(x, y));
        }
    }
    // The renderer's rectangle read gives the same bands, 0 elsewhere,
    // and clips to the grid.
    let r = Rect {
        x0: 30,
        y0: 40,
        x1: 130,
        y1: 90,
    };
    let mut bands = Vec::new();
    assert!(stems.plant_bands(r, &mut bands));
    assert_eq!(bands.len(), 90 * 40);
    for (i, &b) in bands.iter().enumerate() {
        let (x, y) = (30 + i % 90, 40 + i / 90);
        assert_eq!(b, stems.plant_band(x, y).unwrap_or(0), "({x}, {y})");
    }
    let water = Rect {
        x0: 0,
        y0: 0,
        x1: 8,
        y1: 8,
    };
    assert!(!stems.plant_bands(water, &mut bands));
    assert!(!stems.render_bands(water, &mut bands));
    assert_eq!(bands, [0; 64]);
}

#[test]
fn a_tank_saved_mid_shift_carries_on_exactly() {
    let mut a = thicket(7, "rotala");
    let tetra = species(&a, "neon_tetra");
    for (x, y) in [(10, 30), (110, 30), (60, 20)] {
        a.add_creature(tetra, x, y).unwrap();
    }
    // Run until a creature is between two bands.
    let mut t = 0;
    while a.creatures().iter().all(|c| c.depth().fract() == 0.0) {
        a.tick();
        t += 1;
        assert!(t < 2000, "nobody changed band");
    }
    let mut b = save::decode(&save::encode(&a), MaterialTable::builtin().unwrap()).unwrap();
    assert_eq!(a.state_hash(), b.state_hash());
    let mut bands = std::collections::BTreeSet::new();
    for _ in 0..2000 {
        a.tick();
        b.tick();
        bands.extend(a.creatures().iter().map(Creature::band));
    }
    assert_eq!(a.state_hash(), b.state_hash());
    assert!(bands.len() >= 3, "they swim at several depths: {bands:?}");
}

/// A creature shifting band while it holds still is still drawn anew
/// (D21 part 2: depth decides drawing order, occlusion and the depth cue),
/// so a tick that changes only a depth bumps the creatures version.
#[test]
#[allow(clippy::float_cmp)] // exact: positions and depths in 1/256 cell or band
fn a_change_of_depth_alone_asks_for_a_frame() {
    let mut still_shifts = 0;
    for x in (40..=80).step_by(8) {
        let mut w = thicket_spaced(3, "hygrophila", 2);
        let tetra = species(&w, "neon_tetra");
        w.add_creature(tetra, x, 50).unwrap();
        for _ in 0..2000 {
            let before = w.creatures().first().map(|c| (c.centre(), c.depth()));
            let version = w.creatures_version();
            w.tick();
            let after = w.creatures().first().map(|c| (c.centre(), c.depth()));
            if let (Some(b), Some(a)) = (before, after)
                && b.0 == a.0
                && b.1 != a.1
            {
                still_shifts += 1;
                assert_ne!(w.creatures_version(), version, "tick {}", w.tick_count());
            }
        }
    }
    assert!(still_shifts > 0);
}

#[test]
fn rigid_depth_tracks_reference_shape_and_split_pieces() {
    for material in ["rock", "driftwood"] {
        let mut w = world(64, 48, 7);
        let rigid = id(&w, material);
        let water = id(&w, "water");
        let rect = Rect {
            x0: 16,
            y0: 16,
            x1: 25,
            y1: 25,
        };
        w.fill_rect(rect, rigid, Brush::Replace).unwrap();
        let body = w.body_at(16, 16).unwrap();
        w.set_anchored(body, true);
        // Pending edits and settled shapes both rebuild the same band range
        // when loaded, without any new save fields.
        for _ in 0..2 {
            let (front, back) = w.rigid_bands(16 * 64 + 16).unwrap();
            assert_eq!(back - front + 1, 3);
            let loaded =
                save::decode(&save::encode(&w), MaterialTable::builtin().unwrap()).unwrap();
            for i in 0..w.cells().len() {
                assert_eq!(w.rigid_bands(i), loaded.rigid_bands(i));
            }
            w.tick();
        }
        let (front, back) = w.rigid_bands(16 * 64 + 16).unwrap();
        assert_eq!(back - front + 1, 3);

        let cut = Rect {
            x0: 20,
            x1: 21,
            ..rect
        };
        w.fill_rect(cut, water, Brush::Replace).unwrap();
        w.tick();
        assert_eq!(w.body_at(16, 16), Some(body));
        assert_ne!(w.body_at(24, 16), Some(body));
        let mut packed = Vec::new();
        w.render_bands(rect, &mut packed);
        for (x, packed_band) in (16..25).zip(packed) {
            let bands = w.rigid_bands(16 * 64 + x);
            if x == 20 {
                assert_eq!((bands, packed_band), (None, 0));
            } else {
                let (front, back) = bands.unwrap();
                assert_eq!(front, back);
                assert_eq!(packed_band, DEPTH_BANDS + front);
            }
        }
        // The far side of the split changes body id and band texture even
        // though the tool never painted that cell.
        assert!(w.dirty_rects().any(|r| (r.x0..r.x1).contains(&24)));
    }
}

#[test]
fn a_swimmer_can_cross_a_rigid_body_only_in_free_bands() {
    let mut w = world(80, 48, 7);
    let rock = id(&w, "rock");
    w.fill_rect(
        Rect {
            x0: 36,
            y0: 18,
            x1: 45,
            y1: 27,
        },
        rock,
        Brush::Replace,
    )
    .unwrap();
    w.tick();
    let (front, back) = w.rigid_bands(22 * 80 + 40).unwrap();
    let tetra = species(&w, "neon_tetra");
    let mut tested = [false; DEPTH_BANDS as usize];
    for _ in 0..64 {
        let fish = w.add_creature(tetra, 15, 22).unwrap();
        let band = w.creature(fish).unwrap().band();
        assert_eq!(
            w.move_creature(fish, 40, 22),
            !(front..=back).contains(&band),
            "band {band}, body {front}..={back}",
        );
        tested[usize::from(band)] = true;
        w.remove_creature(fish);
    }
    assert!(tested.into_iter().all(|seen| seen));
}

#[test]
fn a_swimmer_can_move_in_front_of_a_back_band_bed() {
    let mut w = world(160, 96, 530);
    w.set_build_band(Some(4));
    w.fill_rect(
        Rect {
            x0: 55,
            y0: 50,
            x1: 105,
            y1: 96,
        },
        id(&w, "sand"),
        Brush::Replace,
    )
    .unwrap();
    let tetra = species(&w, "neon_tetra");
    let (mut front, mut back) = (false, false);
    for x in (10..150).filter(|x| !(45..115).contains(x)) {
        let Ok(fish) = w.add_creature(tetra, x, 25) else {
            continue;
        };
        let band = w.creature(fish).unwrap().band();
        assert_eq!(w.move_creature(fish, 80, 67), band < 4, "band {band}");
        front |= band < 4;
        back |= band >= 4;
        if front && back {
            break;
        }
    }
    assert!(front && back);
}

/// Paints `cells` as one glued body of `material` (in the build band
/// `band`, if any) and returns how many depth bands it occupies once it has
/// settled.
fn painted_bands(w: &mut World, material: &str, band: Option<u8>, cells: &[(usize, usize)]) -> u8 {
    let rigid = id(w, material);
    w.set_build_band(band);
    let mut stroke = None;
    for &(x, y) in cells {
        let (_, body) = w
            .paint_into(
                i64::try_from(x).unwrap(),
                i64::try_from(y).unwrap(),
                0,
                rigid,
                Brush::Replace,
                stroke,
            )
            .unwrap();
        stroke = body;
    }
    let body = w.body_at(cells[0].0, cells[0].1).unwrap();
    assert_eq!(w.bodies().count(), 1, "one stroke is one body");
    w.set_anchored(body, true);
    let at = cells[0].1 * w.width() + cells[0].0;
    // Pending (judged by its bounding box until the next tick) and settled
    // (by its thickness) bodies both come back from a save as they were.
    let mut bands = (0, 0);
    for _ in 0..2 {
        bands = w.rigid_bands(at).unwrap();
        let loaded = save::decode(&save::encode(w), MaterialTable::builtin().unwrap()).unwrap();
        assert_eq!(loaded.rigid_bands(at), Some(bands));
        w.tick();
    }
    bands.1 - bands.0 + 1
}

fn rect_cells(x0: usize, y0: usize, x1: usize, y1: usize) -> Vec<(usize, usize)> {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .collect()
}

/// A stick `len` long and about `thick` across, along a diagonal: each row
/// is shifted a cell, and `thick · √2` cells wide.
fn diagonal_stick(len: usize, thick: usize) -> Vec<(usize, usize)> {
    let span = (thick * 1414).div_ceil(1000);
    (0..len)
        .flat_map(|i| (i..i + span).map(move |x| (10 + x, 10 + i)))
        .collect()
}

#[test]
fn a_rigid_body_is_as_deep_as_it_is_thick() {
    for thick in [2, 4, 6, 8, 12] {
        let mut flat = world(160, 160, 7);
        let level = painted_bands(
            &mut flat,
            "driftwood",
            None,
            &rect_cells(10, 60, 70, 60 + thick),
        );
        let mut tilted = world(160, 160, 7);
        let slope = painted_bands(&mut tilted, "driftwood", None, &diagonal_stick(60, thick));
        // Laying a stick at 45° must not fatten it (its bounding box is
        // about 14 cells for even a thin one).
        assert!(
            level.abs_diff(slope) <= 1,
            "{thick} thick: {level} flat, {slope} tilted"
        );
    }
    // A solid block keeps one band per four cells.
    for (side, bands) in [(4, 1), (9, 3), (12, 3), (16, 4), (20, 5)] {
        let mut w = world(64, 64, 7);
        let got = painted_bands(
            &mut w,
            "rock",
            None,
            &rect_cells(10, 10, 10 + side, 10 + side),
        );
        assert_eq!(got, bands, "{side}×{side} block");
    }
}

#[test]
fn a_branching_tree_is_not_as_deep_as_its_bounding_box() {
    // A 6-wide trunk 70 tall with a 6-thick, 24-long limb every 14 rows,
    // alternately left and right: about 54 × 70 cells.
    let mut cells = rect_cells(30, 10, 36, 80);
    for (n, y) in (14..70).step_by(14).enumerate() {
        let (x0, x1) = if n % 2 == 0 { (6, 30) } else { (36, 60) };
        cells.extend(rect_cells(x0, y, x1, y + 6));
    }
    let mut w = world(120, 120, 7);
    let bands = painted_bands(&mut w, "driftwood", None, &cells);
    // The bounding box's short side (54) would have filled every band.
    assert!(bands <= 3, "a 6-cell-limbed tree spans {bands} bands");
}

#[test]
fn only_a_body_built_in_a_chosen_band_can_fill_every_band() {
    for seed in 0..8 {
        let mut w = world(120, 120, seed);
        let bands = painted_bands(&mut w, "rock", None, &rect_cells(10, 10, 70, 70));
        assert_eq!(
            bands,
            DEPTH_BANDS - 2,
            "seed {seed}: a huge block, no band chosen"
        );
    }
    let mut w = world(120, 120, 7);
    let bands = painted_bands(&mut w, "rock", Some(0), &rect_cells(10, 10, 70, 70));
    assert_eq!(bands, DEPTH_BANDS, "a huge block built in the front band");
}
