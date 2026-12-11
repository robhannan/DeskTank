//! Ambient light enters through the left and right panes as well as from
//! the top (#647), by one rule for every tank shape.

use desktank_sim::{
    Brush, Ecology, FieldKind, MaterialTable, NewTankConfig, Rect, TankPreset, World, WorldConfig,
};

const FIELDS: &str = include_str!("../../../../assets/fields.toml");

/// An all-water tank whose panes let in `side` light.
fn tank(width: usize, height: usize, side: f32) -> World {
    let table = MaterialTable::builtin().unwrap();
    let fields = FIELDS.replace("side = 0.15", &format!("side = {side}"));
    let ecology = Ecology::from_toml("", &fields, &table, false).unwrap();
    let config = WorldConfig {
        width,
        height,
        seed: 3,
        water_level: 1.0,
    };
    World::with_ecology(config, table, ecology).unwrap()
}

fn settle(w: &mut World) {
    for _ in 0..8 {
        w.tick();
    }
}

fn light(w: &World, x: usize, y: usize) -> f32 {
    w.field(FieldKind::Light).at_cell(x, y)
}

fn wall(w: &mut World, x0: usize, x1: usize) {
    let rock = w.materials().id("rock").unwrap();
    let r = Rect {
        x0,
        y0: 0,
        x1,
        y1: w.height(),
    };
    w.fill_rect(r, rock, Brush::Replace).unwrap();
}

#[test]
fn a_cell_beside_the_pane_is_brighter_than_mid_tank() {
    let mut w = tank(320, 128, 0.4);
    let mut top_only = tank(320, 128, 0.0);
    settle(&mut w);
    settle(&mut top_only);
    for y in [100, 120] {
        let (glass, mid) = (light(&w, 4, y), light(&w, 160, y));
        assert!(glass > mid, "row {y}: beside the pane {glass}, mid {mid}");
        // The right pane is the mirror image.
        let right = light(&w, 315, y);
        assert!((right - glass).abs() < 1e-5, "row {y}: {right} vs {glass}");
    }
    // Deep down the top light has faded, and the side light makes up for it.
    let (with_side, alone) = (light(&w, 4, 120), light(&top_only, 4, 120));
    assert!(
        with_side > alone + 0.2,
        "deep beside the pane: {with_side} against {alone} from the top alone"
    );
    // Nothing is brighter than the surface.
    for &l in w.field(FieldKind::Light).values() {
        assert!(l <= 1.0, "{l}");
    }
}

#[test]
fn side_light_is_the_same_rule_on_a_tall_tank() {
    let mut w = tank(90, 400, 0.4);
    let mut top_only = tank(90, 400, 0.0);
    settle(&mut w);
    settle(&mut top_only);
    // Even mid-tank, a narrow deep tank gets side light at its bottom.
    assert!(light(&w, 45, 390) > light(&top_only, 45, 390) + 0.1);
}

#[test]
fn a_rock_wall_blocks_the_pane() {
    // Wide, so the right pane is too far off to matter at the cell.
    let gain = |walled: bool| {
        let (mut with, mut without) = (tank(640, 128, 0.4), tank(640, 128, 0.0));
        if walled {
            wall(&mut with, 24, 40);
            wall(&mut without, 24, 40);
        }
        settle(&mut with);
        settle(&mut without);
        // Just past the wall, deep enough that the top light isn't full.
        light(&with, 44, 120) - light(&without, 44, 120)
    };
    let (open, walled) = (gain(false), gain(true));
    assert!(open > 0.2, "{open}");
    assert!(
        walled < 0.2 * open,
        "the wall lets {walled} through of {open}"
    );
}

#[test]
fn a_light_change_reaches_its_row_and_its_column() {
    // Rock set down later (not at the start) must dim the cells below it
    // and the cells it shades along the row, as a fresh tank does.
    let (mut live, mut fresh) = (tank(320, 128, 0.4), tank(320, 128, 0.4));
    settle(&mut live);
    // Beside the wall, in a column nothing was dropped on.
    let before = light(&live, 130, 100);
    wall(&mut live, 100, 124);
    wall(&mut fresh, 100, 124);
    settle(&mut live);
    settle(&mut fresh);
    assert!(light(&live, 130, 100) < before - 0.05);
    assert_eq!(
        live.field(FieldKind::Light).values(),
        fresh.field(FieldKind::Light).values()
    );
}

/// Rock glued in one field cell (8 × 8 cells) at field column `fx`, row
/// `fy`.
fn patch(w: &mut World, fx: usize, fy: usize) {
    let rock = w.materials().id("rock").unwrap();
    let r = Rect {
        x0: fx * 8,
        y0: fy * 8,
        x1: fx * 8 + 8,
        y1: fy * 8 + 8,
    };
    w.fill_rect(r, rock, Brush::Replace).unwrap();
    let body = w.body_at(r.x0, r.y0).unwrap();
    assert!(w.set_anchored(body, true));
}

#[test]
fn a_patch_of_rock_changes_the_light_below_it_and_keeps_the_side_light_there() {
    // One field cell of rock dirties its column and its own row only: the
    // rows below it stay clean, so their side light is not worked out again,
    // but their top light is, and the two still add up as in a fresh tank.
    let (fx, fy) = (12, 5);
    let (x, y) = (fx * 8 + 4, 100);
    let build = |side: f32, patched: bool| {
        let mut w = tank(320, 128, side);
        if patched {
            patch(&mut w, fx, fy);
        }
        settle(&mut w);
        w
    };
    let (mut live, mut top_only) = (build(0.2, false), build(0.0, false));
    let before = live.field(FieldKind::Light).values().to_vec();
    let side_before = light(&live, x, y) - light(&top_only, x, y);
    assert!(side_before > 0.05, "side light at the cell: {side_before}");
    patch(&mut live, fx, fy);
    patch(&mut top_only, fx, fy);
    settle(&mut live);
    settle(&mut top_only);
    // Below the patch the light fell, by the top light it shades.
    assert!(light(&live, x, y) < before[(y / 8) * 40 + fx] - 0.1);
    // The side light there is what it was.
    let side_after = light(&live, x, y) - light(&top_only, x, y);
    assert!(
        (side_after - side_before).abs() < 1e-5,
        "side light {side_before} then {side_after}"
    );
    // Columns the patch doesn't shade are not touched below its row.
    for (b, &l) in live.field(FieldKind::Light).values().iter().enumerate() {
        let (cx, cy) = (b % 40, b / 40);
        if cx != fx && cy > fy {
            assert_eq!(l.to_bits(), before[b].to_bits(), "({cx}, {cy})");
        }
    }
    // The whole field is the one a fresh tank with the patch has.
    let fresh = build(0.2, true);
    assert_eq!(
        live.field(FieldKind::Light).values(),
        fresh.field(FieldKind::Light).values()
    );
}

#[test]
fn no_side_light_leaves_cells_alone_that_a_dirty_row_would_overwrite() {
    // Without side light only the columns that changed are written: a light
    // value set by hand elsewhere in the row of a change is left as it was.
    let mut w = tank(320, 128, 0.0);
    settle(&mut w);
    let (cx, cy) = (200, 100);
    let before = light(&w, cx, cy);
    let under = light(&w, 3 * 8 + 4, cy + 16);
    w.add_to_field(FieldKind::Light, cx, cy, -0.25);
    let lowered = light(&w, cx, cy);
    assert!(lowered < before - 0.2);
    // Rock in the same field row, another column.
    patch(&mut w, 3, cy / 8);
    settle(&mut w);
    assert_eq!(light(&w, cx, cy).to_bits(), lowered.to_bits());
    // The patch shades its own column below it.
    assert!(light(&w, 3 * 8 + 4, cy + 16) < under - 0.1);
}

#[test]
fn a_fields_file_without_a_side_light_is_the_top_light_alone() {
    let table = MaterialTable::builtin().unwrap();
    // Line by line, so a CRLF checkout (Windows) drops the line too.
    let old = FIELDS
        .lines()
        .filter(|l| !l.starts_with("side ="))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(old.lines().count() < FIELDS.lines().count());
    let eco = Ecology::from_toml("", &old, &table, false).unwrap();
    assert_eq!(eco.light.side, 0.0);
    assert!((eco.light.surface - 1.0).abs() < 1e-6);
}

#[test]
fn no_side_light_leaves_the_top_light_alone() {
    let mut w = tank(320, 128, 0.0);
    let rock = w.materials().id("rock").unwrap();
    w.fill_rect(
        Rect {
            x0: 60,
            y0: 40,
            x1: 116,
            y1: 48,
        },
        rock,
        Brush::Replace,
    )
    .unwrap();
    settle(&mut w);
    let eco = w.ecology().light;
    assert_eq!(eco.side, 0.0);
    let f = w.field(FieldKind::Light);
    let (fw, fh) = (f.width(), f.height());
    for fx in 0..fw {
        let mut l = eco.surface;
        for fy in 0..fh {
            assert!((f.get(fx, fy) - l).abs() < 1e-5, "({fx}, {fy})");
            let (mut opaque, mut watery) = (0.0f32, 0.0f32);
            for y in fy * 8..(fy * 8 + 8).min(w.height()) {
                for x in fx * 8..(fx * 8 + 8).min(w.width()) {
                    let m = w.cell(x, y).unwrap().material;
                    opaque += w.materials().get(m).unwrap().opacity;
                    watery += f32::from(u8::from(Some(m) == w.materials().id("water")));
                }
            }
            let area = 64.0;
            l *= (1.0 - eco.opaque * opaque / area) * (1.0 - eco.water * watery / area);
        }
    }
}

#[test]
fn bad_side_light_is_refused() {
    let table = MaterialTable::builtin().unwrap();
    for side in ["1.5", "-0.1"] {
        let fields = FIELDS.replace("side = 0.15", &format!("side = {side}"));
        assert!(Ecology::from_toml("", &fields, &table, false).is_err());
    }
    // More than the surface lets in is refused too.
    let fields = FIELDS
        .replace("surface = 1.0", "surface = 0.5")
        .replace("side = 0.15", "side = 0.6");
    assert!(Ecology::from_toml("", &fields, &table, false).is_err());
}

#[test]
fn a_loaded_tank_has_the_light_of_the_tank_that_saved_it() {
    let config = NewTankConfig {
        world: WorldConfig {
            width: 200,
            height: 120,
            seed: 5,
            ..WorldConfig::default()
        },
        preset: TankPreset::Nature,
        ..NewTankConfig::default()
    };
    let mut a = config.build().unwrap();
    for _ in 0..200 {
        a.tick();
    }
    let bytes = desktank_sim::save::encode(&a);
    let mut b = desktank_sim::save::decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
    for _ in 0..40 {
        a.tick();
        b.tick();
    }
    assert_eq!(
        a.field(FieldKind::Light).values(),
        b.field(FieldKind::Light).values()
    );
}

#[test]
fn the_default_side_light_is_room_light_weaker_than_the_lamp() {
    let table = MaterialTable::builtin().unwrap();
    let eco = Ecology::from_toml("", FIELDS, &table, false).unwrap();
    assert!((eco.light.side - 0.15).abs() < 1e-6, "{}", eco.light.side);
    assert!(eco.light.side < 0.2 * eco.light.surface);
}
