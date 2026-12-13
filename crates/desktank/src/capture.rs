//! `desktank capture`: render a scripted scene headlessly to PNG files
//! (SPEC §4.3, T3). No window: frames go to an offscreen target and are
//! read back. The input script format is documented in
//! [`desktank_sim::script`] and `docs/capture.md`.

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context as _;
use desktank_render::{
    FieldOverlay, Gpu, GpuOptions, InspectPage, Inspected, Tank, TankConfig, wgpu,
};
use desktank_sim::Script;
use desktank_sim::script::InspectPageName;

use desktank_sim::scene;

/// What to capture, from the command line.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // independent render toggles
pub struct Options {
    /// World seed.
    pub seed: u64,
    /// Local time of day as minutes after midnight, for day and night
    /// lighting (default noon, untinted). It only tints the drawing; the
    /// simulation is the same at every hour.
    pub time: Option<u16>,
    /// Output size in pixels.
    pub size: (u32, u32),
    /// Number of frames.
    pub frames: u32,
    /// Input script; `None` is the empty script (an idle default world).
    pub script: Option<PathBuf>,
    /// Field to tint the tank by (debug overlay).
    pub field: Option<FieldOverlay>,
    /// Enable optional render-only plant sway.
    pub sway: bool,
    /// OLED mode: true black water, air and letterbox.
    pub oled: bool,
    /// Lighting mode for the captured frames.
    pub lighting: desktank_render::Lighting,
    /// Age of the forced beam burst on the first frame, in milliseconds.
    pub beam_ms: Option<u32>,
    /// Draw the centimetre ruler overlay.
    pub ruler: bool,
    /// Draw with the split grid ([`GpuOptions::split_grid`]).
    pub split_grid: bool,
    /// Output directory.
    pub out: PathBuf,
}

/// Runs the capture and prints each file written.
///
/// # Errors
///
/// Returns an error if the script is invalid, no GPU is available, or a
/// file can't be written.
pub fn run(opts: &Options) -> anyhow::Result<()> {
    let script = match &opts.script {
        Some(path) => {
            let src =
                fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            Script::parse(&src).with_context(|| format!("in {}", path.display()))?
        }
        None => Script::default(),
    };
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = pollster::block_on(Gpu::new(
        &instance,
        None,
        GpuOptions {
            split_grid: Some(opts.split_grid),
            ..GpuOptions::default()
        },
    ))?;

    let mut world = script.build_world(opts.seed)?;
    if script.world.starter {
        scene::starter(&mut world, opts.seed)?;
    }
    let mut tank = Tank::new(world, TankConfig::default());
    tank.set_field_overlay(opts.field);
    tank.set_sway(opts.sway);
    tank.set_oled(opts.oled);
    tank.set_lighting(opts.lighting);
    tank.set_ruler(opts.ruler);
    if let Some(minute) = opts.time {
        tank.set_time_of_day(minute);
    }
    fs::create_dir_all(&opts.out).with_context(|| format!("creating {}", opts.out.display()))?;

    let mut player = script.player();
    let last = script.ticks.saturating_add(
        script
            .frame_every
            .saturating_mul(u64::from(opts.frames.max(1) - 1)),
    );
    if let Some(i) = script.inspect.as_ref().filter(|i| i.tick > last) {
        anyhow::bail!(
            "[inspect] tick {} is after the last frame (tick {last})",
            i.tick
        );
    }
    // The tick whose script changes are already applied (so none run twice).
    let mut applied = None;
    let mut inspected = None;
    let mut warned = false;
    let mut until = script.ticks;
    for frame in 0..opts.frames {
        while tank.world().tick_count() < until {
            let t = tank.world().tick_count();
            if applied != Some(t) {
                player.apply(tank.world_mut(), t)?;
                applied = Some(t);
            }
            open_inspect(&script, &mut tank, t, &mut inspected)?;
            tank.step();
        }
        // Opened here if its tick is the one the frame is of (no tick ran):
        // that tick's own changes go first, so it can pick a creature added then.
        if script
            .inspect
            .as_ref()
            .is_some_and(|i| inspected.is_none() && i.tick == until)
        {
            if applied != Some(until) {
                player.apply(tank.world_mut(), until)?;
                applied = Some(until);
            }
            open_inspect(&script, &mut tank, until, &mut inspected)?;
        }
        if let Some(Inspected::Creature(id)) = inspected.filter(|_| !warned)
            && tank.world().creature(id).is_none()
        {
            eprintln!(
                "warning: the inspected creature is gone (died or eaten); the card is not drawn"
            );
            warned = true;
        }
        if let Some(ms) = opts.beam_ms {
            let ticks = until.saturating_sub(script.ticks);
            let tick_duration = Duration::from_secs(1) / desktank_sim::TICKS_PER_SECOND;
            let elapsed = Duration::from_millis(u64::from(ms)).saturating_add(
                tick_duration.saturating_mul(u32::try_from(ticks).unwrap_or(u32::MAX)),
            );
            tank.set_light_beam_preview(Some((opts.seed, elapsed)));
        }
        let pixels = tank.capture(&gpu, opts.size)?;
        let name = if opts.frames == 1 {
            "frame.png".to_owned()
        } else {
            format!("frame_{frame:04}.png")
        };
        let path = opts.out.join(name);
        write_png(&path, opts.size, &pixels)?;
        println!("{}", path.display());
        until = until.saturating_add(script.frame_every);
    }
    Ok(())
}

/// Pins the inspect card to the creature the script's `[inspect]` picks, once
/// the world is at its tick `at` (and not before).
fn open_inspect(
    script: &Script,
    tank: &mut Tank,
    at: u64,
    inspected: &mut Option<Inspected>,
) -> anyhow::Result<()> {
    let Some(spec) = script
        .inspect
        .as_ref()
        .filter(|i| inspected.is_none() && i.tick == at)
    else {
        return Ok(());
    };
    let what = match spec.pick_device(tank.world()) {
        Some(device) => Inspected::Device(device?),
        None => Inspected::Creature(spec.pick(tank.world())?),
    };
    tank.set_inspected(Some(what));
    tank.set_inspect_page(match spec.page {
        InspectPageName::Live => InspectPage::Live,
        InspectPageName::Species => InspectPage::Species,
    });
    *inspected = Some(what);
    Ok(())
}

/// Writes RGBA8 `pixels` as an sRGB PNG.
fn write_png(path: &Path, (w, h): (u32, u32), pixels: &[u8]) -> anyhow::Result<()> {
    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    Ok(())
}

/// Parses `WxH` (for example `640x360`).
pub fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("{s:?} is not WxH"))?;
    let w: u32 = w.parse().map_err(|_| format!("bad width in {s:?}"))?;
    let h: u32 = h.parse().map_err(|_| format!("bad height in {s:?}"))?;
    if w == 0 || h == 0 {
        return Err(format!("{s:?} has a zero side"));
    }
    Ok((w, h))
}

/// Parses a field name (`nutrient`, `co2`, `light`).
pub fn parse_field(s: &str) -> Result<FieldOverlay, String> {
    FieldOverlay::from_name(s).ok_or_else(|| format!("{s:?} is not nutrient, co2, light or flow"))
}

/// Parses `HH:MM` into minutes after midnight.
pub fn parse_time(s: &str) -> Result<u16, String> {
    let bad = || format!("{s:?} is not a time HH:MM");
    let (h, m) = s.split_once(':').ok_or_else(bad)?;
    let (h, m): (u16, u16) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if h > 23 || m > 59 || s.len() != 5 {
        return Err(bad());
    }
    Ok(h * 60 + m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sizes_and_times() {
        assert_eq!(parse_size("640x360"), Ok((640, 360)));
        assert_eq!(parse_size("2X1"), Ok((2, 1)));
        for bad in ["640", "0x5", "ax5", "5x"] {
            assert!(parse_size(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_time("07:30"), Ok(450));
        assert_eq!(parse_time("23:59"), Ok(1439));
        for bad in ["24:00", "7:30", "12:60", "noon"] {
            assert!(parse_time(bad).is_err(), "{bad}");
        }
    }
}
