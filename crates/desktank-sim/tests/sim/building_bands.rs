//! Building in a chosen depth band (#188, D21): with an active band, rigid
//! bodies, ornaments, plants and devices are built in it and keep it through
//! settling, splitting, cutting and save and load; with none, everything is
//! built as before.
#![allow(clippy::cast_possible_wrap, clippy::many_single_char_names)]

use desktank_sim::tools::{Button, PaletteItem, Tool, Tools};
use desktank_sim::{
    Brush, DEPTH_BANDS, DeviceKind, FieldKind, MaterialId, MaterialTable, Placeable, PlantStage,
    PlantStart, Propagule, Rect, World, WorldConfig, save,
};

const WIDTH: usize = 160;
const HEIGHT: usize = 96;
const BED: usize = 88;

fn tank(seed: u64) -> World {
    let mut w = World::new(
        WorldConfig {
            width: WIDTH,
            height: HEIGHT,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let soil = id(&w, "aquasoil");
    w.fill_rect(
        Rect {
            x0: 0,
            y0: BED,
            x1: WIDTH,
            y1: HEIGHT,
        },
        soil,
        Brush::Replace,
    )
    .unwrap();
    w
}

fn id(w: &World, name: &str) -> MaterialId {
    w.materials().id(name).unwrap()
}

fn run(w: &mut World, ticks: u32) {
    for _ in 0..ticks {
        w.tick();
    }
}

fn reload(w: &World) -> World {
    save::decode(&save::encode(w), w.materials().clone()).unwrap()
}

/// Pours a rock blob with `tools` centred on `(x, y)` and returns its body.
fn pour_rock(w: &mut World, tools: &mut Tools, x: i64, y: i64) -> desktank_sim::BodyId {
    tools.select(PaletteItem::Material(id(w, "rock")));
    tools.press(w, Button::Primary, (x, y));
    tools.moved(w, (x + 8, y));
    tools.release(w, Button::Primary);
    w.body_at(usize::try_from(x).unwrap(), usize::try_from(y).unwrap())
        .expect("the stroke made a body")
}

#[test]
fn the_active_band_clamps_and_the_world_gets_it_for_one_event_only() {
    let mut w = tank(1);
    let mut tools = Tools::new(id(&w, "rock"));
    assert_eq!(tools.active_band(), None);
    tools.set_active_band(Some(200));
    assert_eq!(tools.active_band(), Some(DEPTH_BANDS - 1));
    tools.set_active_band(Some(3));
    assert_eq!(w.build_band(), None);
    pour_rock(&mut w, &mut tools, 60, 40);
    assert_eq!(w.build_band(), None, "the tools restore the world's band");
    w.set_build_band(Some(99));
    assert_eq!(w.build_band(), Some(DEPTH_BANDS - 1));
    // With no active band the tools leave a band the world was given alone.
    tools.set_active_band(None);
    w.set_build_band(Some(2));
    pour_rock(&mut w, &mut tools, 100, 40);
    assert_eq!(w.build_band(), Some(2));
}

#[test]
fn a_rock_poured_in_a_band_keeps_it_while_it_falls_settles_and_reloads() {
    let mut w = tank(2);
    let mut tools = Tools::new(id(&w, "rock"));
    tools.set_active_band(Some(2));
    let a = pour_rock(&mut w, &mut tools, 40, 40);
    tools.set_active_band(Some(6));
    let b = pour_rock(&mut w, &mut tools, 110, 40);
    tools.set_active_band(None);
    let c = pour_rock(&mut w, &mut tools, 75, 40);
    assert_eq!(w.body(a).unwrap().bands.0, 2);
    assert_eq!(w.body(b).unwrap().bands.0, 6);
    assert!(w.body(b).unwrap().bands.1 < DEPTH_BANDS);

    // Poured, falling and at rest: still in its band.
    for _ in 0..8 {
        run(&mut w, 60);
        assert_eq!(w.body(a).unwrap().bands.0, 2, "tick {}", w.tick_count());
        assert_eq!(w.body(b).unwrap().bands.0, 6, "tick {}", w.tick_count());
    }
    let (fa, ba) = w.body(a).unwrap().bands;
    assert!(ba >= fa && ba < DEPTH_BANDS);
    // Every cell of the body reports the body's bands.
    let info = w.body(a).unwrap();
    let any = (0..info.bounds.area())
        .map(|k| {
            let (x, y) = (
                info.bounds.x0 + k % (info.bounds.x1 - info.bounds.x0),
                info.bounds.y0 + k / (info.bounds.x1 - info.bounds.x0),
            );
            (x, y)
        })
        .find(|&(x, y)| w.body_at(x, y) == Some(a))
        .unwrap();
    assert_eq!(w.rigid_bands(any.1 * WIDTH + any.0), Some((fa, ba)));

    let loaded = reload(&w);
    assert_eq!(loaded.state_hash(), w.state_hash());
    for body in [a, b, c] {
        assert_eq!(
            loaded.body(body).unwrap().bands,
            w.body(body).unwrap().bands
        );
    }
    // The reloaded tank goes on exactly as the saved one.
    let mut loaded = loaded;
    run(&mut w, 120);
    run(&mut loaded, 120);
    assert_eq!(loaded.state_hash(), w.state_hash());
    assert_eq!(loaded.body(a).unwrap().bands.0, 2);
}

#[test]
fn with_no_band_a_pour_is_built_as_before() {
    // The same stroke with the tools' band unset and with `paint` alone.
    let mut a = tank(3);
    let mut tools = Tools::new(id(&a, "rock"));
    let body = pour_rock(&mut a, &mut tools, 60, 40);
    let mut b = tank(3);
    let rock = id(&b, "rock");
    let (_, joined) = b.paint_into(60, 40, 3, rock, Brush::Pour, None).unwrap();
    let joined = joined.unwrap();
    let (_, joined) = b
        .paint_into(60, 40, 3, rock, Brush::Pour, Some(joined))
        .map(|(n, j)| (n, j.unwrap()))
        .unwrap();
    assert_eq!(a.body(body).unwrap().bands, b.body(joined).unwrap().bands);
}

#[test]
fn a_split_body_keeps_its_band_in_every_piece() {
    let mut w = tank(4);
    let mut tools = Tools::new(id(&w, "rock"));
    tools.set_active_band(Some(4));
    let whole = pour_rock(&mut w, &mut tools, 60, 85);
    run(&mut w, 200);
    let info = w.body(whole).unwrap();
    assert_eq!(info.bands.0, 4);
    // Cut it through the middle.
    let water = id(&w, "water");
    let mid = usize::midpoint(info.bounds.x0, info.bounds.x1);
    for y in 0..HEIGHT {
        if w.body_at(mid, y).is_some() {
            w.set_cell(mid, y, water).unwrap();
        }
    }
    run(&mut w, 30);
    let pieces: Vec<_> = w.bodies().collect();
    assert!(pieces.len() >= 2, "cut into pieces: {pieces:?}");
    for p in pieces {
        assert_eq!(p.bands.0, 4, "{p:?}");
    }
}

#[test]
fn an_ornament_is_placed_in_the_band_and_reloads_there() {
    let mut w = tank(5);
    let rock = id(&w, "rock");
    let mut tools = Tools::new(rock);
    tools.select(PaletteItem::Tool(Tool::Place(Placeable::StoneCastle)));
    tools.set_active_band(Some(1));
    tools.moved(&mut w, (50, 40));
    tools.press(&mut w, Button::Primary, (50, 40));
    tools.release(&mut w, Button::Primary);
    let castle = w.bodies().next().expect("the castle is placed");
    assert_eq!(castle.bands.0, 1);

    // Presets and scripts set the world's band directly.
    w.set_build_band(Some(5));
    assert!(w.place(Placeable::PastelCastle, 120, 40).unwrap() > 0);
    w.set_build_band(None);
    let fronts: Vec<u8> = w.bodies().map(|b| b.bands.0).collect();
    assert_eq!(fronts.len(), 2);
    assert!(fronts.contains(&1) && fronts.contains(&5), "{fronts:?}");
    run(&mut w, 100);
    let loaded = reload(&w);
    let reloaded: Vec<u8> = loaded.bodies().map(|b| b.bands.0).collect();
    assert_eq!(reloaded, w.bodies().map(|b| b.bands.0).collect::<Vec<_>>());
}

#[test]
fn a_plant_built_in_a_band_is_based_there_and_so_are_its_fragments() {
    let mut w = tank(6);
    let sp = w.plant_species().id("hygrophila").unwrap();
    w.set_build_band(Some(5));
    let plant = w
        .place_plant(sp, PlantStage::Mature, 60, 60, false)
        .unwrap()
        .expect("it stands");
    w.set_build_band(Some(1));
    let piece = w
        .place_propagule(100, 40, sp, desktank_sim::Propagule::Cuttings)
        .unwrap()
        .expect("the cutting floats");
    w.set_build_band(None);
    assert_eq!(w.plant(plant).unwrap().band, 5);
    assert_eq!(w.plant(piece).unwrap().band, 1);

    // The plant's cells spread from its band by at most one (a stem
    // plant's leaves), inside the tank.
    let mut cells = 0;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            if w.plant_at(x, y) == Some(plant) {
                let band = w.plant_band(x, y).unwrap();
                assert!(band.abs_diff(5) <= 1, "{band} at ({x}, {y})");
                cells += 1;
            }
        }
    }
    assert!(cells > 3);

    // Cut the stem apart: the loose piece is a fragment in the same band.
    run(&mut w, 40);
    let stem = id(&w, "stem");
    let water = id(&w, "water");
    let mut stems: Vec<(usize, usize)> = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .filter(|&(x, y)| w.plant_at(x, y) == Some(plant) && w.cell(x, y).unwrap().material == stem)
        .collect();
    stems.sort_by_key(|&(_, y)| y);
    let (cx, cy) = stems[stems.len() / 2];
    for x in cx.saturating_sub(4)..=(cx + 4).min(WIDTH - 1) {
        w.set_cell(x, cy, water).unwrap();
    }
    run(&mut w, 40);
    let fragments: Vec<_> = w.plants().filter(|p| p.parent == Some(plant)).collect();
    assert!(!fragments.is_empty(), "the cut left a fragment");
    for f in fragments {
        assert_eq!(f.band, 5, "{f:?}");
    }

    // Saved and reloaded: the same bands, cell by cell.
    run(&mut w, 100);
    let loaded = reload(&w);
    assert_eq!(loaded.state_hash(), w.state_hash());
    for p in w.plants() {
        assert_eq!(loaded.plant(p.id).unwrap().band, p.band);
    }
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            assert_eq!(loaded.plant_band(x, y), w.plant_band(x, y));
        }
    }
}

#[test]
fn plants_built_with_no_band_keep_their_derived_band() {
    let mut w = tank(7);
    let sp = w.plant_species().id("hygrophila").unwrap();
    let a = w
        .place_plant(sp, PlantStage::Mature, 40, 60, false)
        .unwrap()
        .unwrap();
    let b = w
        .place_plant(sp, PlantStage::Mature, 100, 60, false)
        .unwrap()
        .unwrap();
    let bands = [w.plant(a).unwrap().band, w.plant(b).unwrap().band];
    assert!(bands.iter().all(|&b| b < DEPTH_BANDS));
    let loaded = reload(&w);
    assert_eq!(loaded.state_hash(), w.state_hash());
    assert_eq!(
        [loaded.plant(a).unwrap().band, loaded.plant(b).unwrap().band],
        bands
    );
}

#[test]
fn a_device_lies_against_the_back_glass_unless_built_in_a_band() {
    let mut w = tank(8);
    let default = w
        .add_device(DeviceKind::InternalFilter, 4, 40, false)
        .unwrap()
        .unwrap();
    let (front, back) = w.device_bands(default).unwrap();
    assert_eq!(back, DEPTH_BANDS - 1);
    assert!(front < back, "a 14-cell filter spans several bands");
    assert_eq!(
        w.device_bands(default),
        Some(w.device_bands_for(DeviceKind::InternalFilter, None))
    );
    assert_eq!(w.device(default).unwrap().bands, (front, back));

    w.set_build_band(Some(1));
    let chosen = w
        .add_device(DeviceKind::SpongeFilter, 100, 40, false)
        .unwrap()
        .unwrap();
    w.set_build_band(None);
    let (cf, cb) = w.device_bands(chosen).unwrap();
    assert_eq!(cf, 1);
    assert!(cb >= cf);
    assert_eq!(
        (cf, cb),
        w.device_bands_for(DeviceKind::SpongeFilter, Some(1))
    );

    // A band near the back is cut short by the back glass.
    assert_eq!(
        w.device_bands_for(DeviceKind::InternalFilter, Some(DEPTH_BANDS - 1)),
        (DEPTH_BANDS - 1, DEPTH_BANDS - 1)
    );

    // A HOB filter hangs on the back glass whatever band is chosen.
    let back_glass = w.device_bands_for(DeviceKind::HobFilter, None);
    assert_eq!(back_glass.1, DEPTH_BANDS - 1);
    assert_eq!(
        w.device_bands_for(DeviceKind::HobFilter, Some(0)),
        back_glass
    );

    // The tools' ghost shows the bands the click would build in.
    let mut tools = Tools::new(id(&w, "rock"));
    tools.select(PaletteItem::Tool(Tool::Place(Placeable::SpongeFilter)));
    tools.set_active_band(Some(3));
    tools.moved(&mut w, (50, 60));
    let (ghost, _) = tools.ghost(&w).unwrap();
    assert_eq!(ghost.bands.0, 3);

    run(&mut w, 100);
    let loaded = reload(&w);
    assert_eq!(loaded.state_hash(), w.state_hash());
    assert_eq!(loaded.device_bands(default), w.device_bands(default));
    assert_eq!(loaded.device_bands(chosen), w.device_bands(chosen));
}

#[test]
fn a_device_blocks_creatures_only_in_its_bands() {
    for chosen in [None, Some(0)] {
        let mut w = tank(9);
        w.set_build_band(chosen);
        let dev = w
            .add_device(DeviceKind::InternalFilter, 4, 40, false)
            .unwrap()
            .unwrap();
        w.set_build_band(None);
        let (front, back) = w.device_bands(dev).unwrap();
        let d = *w.device(dev).unwrap();
        // A cell inside the filter's solid body, under water.
        let (cx, cy) = (d.x + 5, d.y + 15);
        assert_eq!(w.device_at(cx, cy), Some(dev));
        let (cx, cy) = (cx as i64, cy as i64);
        let tetra = w.species().id("neon_tetra").unwrap();
        let (mut passed, mut blocked) = (0, 0);
        for k in 0..60 {
            let at = (60 + (k % 10) * 9, 30 + (k / 10) * 9);
            let Ok(fish) = w.add_creature(tetra, at.0, at.1) else {
                continue;
            };
            let band = w.creature(fish).unwrap().band();
            let inside = (front..=back).contains(&band);
            assert_eq!(
                w.move_creature(fish, cx, cy),
                !inside,
                "band {band} against a device in {front}..={back} (chosen {chosen:?})"
            );
            if inside {
                blocked += 1;
            } else {
                passed += 1;
            }
        }
        assert!(
            passed > 0 && blocked > 0,
            "saw both ({passed} passed, {blocked} blocked)"
        );
    }
}

#[test]
fn a_rock_built_in_a_band_hashes_differently_from_one_built_without() {
    let build = |band: Option<u8>| {
        let mut w = tank(11);
        let mut tools = Tools::new(id(&w, "rock"));
        tools.set_active_band(band);
        pour_rock(&mut w, &mut tools, 60, 40);
        w
    };
    let plain = build(None);
    let chosen = build(Some(0));
    assert_ne!(plain.state_hash(), chosen.state_hash());
    assert_eq!(reload(&chosen).state_hash(), chosen.state_hash());
}

#[test]
fn rooted_plants_only_take_hold_in_substrate_that_covers_their_band() {
    let mut w = tank(530);
    let soil = id(&w, "aquasoil");
    // Use a different material so the banded fill replaces the band-zero bed.
    let gravel = id(&w, "gravel");
    w.set_build_band(Some(4));
    w.fill_rect(
        Rect {
            x0: 0,
            y0: BED - 1,
            x1: WIDTH,
            y1: HEIGHT,
        },
        gravel,
        Brush::Replace,
    )
    .unwrap();
    let sp = w.plant_species().id("hygrophila").unwrap();
    let mut tools = Tools::new(soil);
    tools.select(PaletteItem::Tool(Tool::Plant(sp)));
    assert!(tools.set_plant_start(&w, PlantStart::Mature));
    tools.moved(&mut w, (60, 60));
    for band in [3, 4] {
        tools.set_active_band(Some(band));
        w.set_build_band(None);
        let preview = tools.plant_ghost(&w).unwrap();
        w.set_build_band(Some(band));
        let ghost = w
            .plant_placement(sp, PlantStage::Mature, 60, 60, false)
            .unwrap();
        assert_eq!(ghost.fits, band == 4);
        assert_eq!(preview, ghost);
        let placed = w
            .place_plant(sp, PlantStage::Mature, 60, 60, false)
            .unwrap();
        assert_eq!(placed.is_some(), band == 4);
        if let Some(plant) = placed {
            assert_eq!(w.plant(plant).unwrap().band, band);
            assert_eq!(w.plant_at(ghost.base.0, ghost.base.1 + 1), Some(plant));
        }
        let x = 100 + usize::from(band) * 8;
        let y = BED - 2;
        // Give the lowest stem optimal conditions for immediate rooting.
        for (kind, value) in [
            (FieldKind::Light, 0.35),
            (FieldKind::Nutrient, 0.4),
            (FieldKind::Co2, 1.0),
        ] {
            w.add_to_field(kind, x, y, value - w.field(kind).at_cell(x, y));
        }
        let cutting = w
            .place_propagule(x as i64, y as i64 - 1, sp, Propagule::Cuttings)
            .unwrap()
            .unwrap();
        assert_eq!(w.plant_unrooted(cutting), band == 3);
    }
}
