//! `[inspect]` in a capture script (docs/capture.md): the card is drawn
//! beside the picked creature, as in the live app.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::render::read_png;

/// The need meters' empty track colour, which only the card has on this tank.
const TRACK: [u8; 3] = [0x16, 0x22, 0x34];

/// Captures the script at `script` at 640×360 into `name`'s own directory
/// and returns the PNG's size and pixels, or `None` without a GPU adapter
/// (outside CI).
fn capture(script: &Path, name: &str) -> Option<(u32, Vec<u8>)> {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("inspect")
        .join(name);
    let _ = std::fs::remove_dir_all(&out);
    let output = Command::new(env!("CARGO_BIN_EXE_desktank"))
        .args(["capture", "--seed", "7", "--size", "640x360", "--script"])
        .arg(script)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        if stderr.contains("no suitable GPU adapter") && std::env::var_os("CI").is_none() {
            eprintln!("skipping {name}: {stderr}");
            return None;
        }
        panic!("desktank capture failed for {name}: {stderr}");
    }
    let (w, _, pixels) = read_png(&out.join("frame.png"));
    Some((w, pixels))
}

fn count(pixels: &[u8], colour: [u8; 3]) -> usize {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3] == colour)
        .count()
}

#[test]
fn an_inspect_table_draws_the_card_beside_the_creature() {
    let scene = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/scenes/inspect.toml");
    // The same tank without its `[inspect]` table (the scene's last).
    let source = std::fs::read_to_string(&scene).unwrap();
    let (plain_source, _) = source.split_once("[inspect]").unwrap();
    let plain = Path::new(env!("CARGO_TARGET_TMPDIR")).join("inspect_plain.toml");
    std::fs::write(&plain, plain_source).unwrap();

    let Some((_, with)) = capture(&scene, "with") else {
        return;
    };
    let (_, without) = capture(&plain, "without").unwrap();
    assert_eq!(with.len(), without.len());
    let differing = with
        .as_chunks::<4>()
        .0
        .iter()
        .zip(without.as_chunks::<4>().0)
        .filter(|(a, b)| a != b)
        .count();
    // A card is thousands of pixels (about a fifth of the frame); the
    // creature itself differs from the plain run only if it moved.
    assert!(differing > 5_000, "only {differing} pixels differ");
    assert_eq!(count(&without, TRACK), 0, "the plain tank has no meters");
    assert!(
        count(&with, TRACK) > 100,
        "the card's need meters are drawn"
    );
}

#[test]
fn an_inspect_table_that_finds_no_creature_fails() {
    let script = Path::new(env!("CARGO_TARGET_TMPDIR")).join("inspect_none.toml");
    std::fs::write(
        &script,
        "[inspect]\nspecies = \"neon_tetra\"\n[world]\nwidth = 64\nheight = 36\n",
    )
    .unwrap();
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("inspect/none");
    let output = Command::new(env!("CARGO_BIN_EXE_desktank"))
        .args(["capture", "--script"])
        .arg(&script)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("finds no creature") || stderr.contains("no suitable GPU adapter"),
        "{stderr}"
    );
}

/// Captures `source` with and without its card; true if the card is drawn.
fn card_drawn(name: &str, source: &str) -> Option<bool> {
    let script = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("inspect_{name}.toml"));
    std::fs::write(&script, source).unwrap();
    let (_, pixels) = capture(&script, name)?;
    Some(count(&pixels, TRACK) > 100)
}

#[test]
fn an_inspect_on_the_tick_its_creature_is_added_draws_the_card() {
    // All defaults: tick 0, no `ticks`.
    let all_defaults = "[world]\nwidth = 80\nheight = 45\nwater_level = 1.0\n\
        [[creature]]\nspecies = \"neon_tetra\"\nx = 40\ny = 22\n\
        [inspect]\nspecies = \"neon_tetra\"\n";
    if let Some(drawn) = card_drawn("same_tick_zero", all_defaults) {
        assert!(drawn, "the card is drawn on tick 0");
    }
    // The creature and the card both on the frame's tick 10.
    let ten = "ticks = 10\n[world]\nwidth = 80\nheight = 45\nwater_level = 1.0\n\
        [[creature]]\ntick = 10\nspecies = \"neon_tetra\"\nx = 40\ny = 22\n\
        [inspect]\ntick = 10\nspecies = \"neon_tetra\"\n";
    if let Some(drawn) = card_drawn("same_tick_ten", ten) {
        assert!(drawn, "the card is drawn on tick 10");
    }
}
