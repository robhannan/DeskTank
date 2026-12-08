//! DeskTank Android host: `libdesktank_android.so`, driven over JNI by the Kotlin
//! shim in `android/` (SPEC §3.6, D23).
//!
//! The Dream and the launcher Activity each forward their lifecycle and
//! `SurfaceView` callbacks with a host token. The render thread owns the
//! shared tank, applies the Activity's touch input, and loads and saves in
//! the app's private files directory.
//!
//! The lifecycle rules, grid choice, persistence and log filter are
//! OS-agnostic and tested on the desktop. The JNI, NDK and render-thread
//! glue is Android-only.
// FFI crate: `unsafe` is allowed here, only at the JNI and NDK boundary, and
// every block needs a `// SAFETY:` comment (SPEC §4.1).
#![allow(unsafe_code)]

mod lifecycle;
#[cfg(any(target_os = "android", test))]
mod palette_ui;
pub mod persist;
#[cfg(any(target_os = "android", test))]
mod reply;
#[cfg(any(target_os = "android", test))]
mod settings;
#[cfg(any(target_os = "android", test))]
mod touch;

#[cfg(any(target_os = "android", test))]
mod brush;
#[cfg(target_os = "android")]
mod jni_host;

use desktank_render::{TourSettings, even_scale, wgpu};
use desktank_sim::{MaterialError, MaterialTable, World, WorldConfig, WorldError, scene};
use log::{Level, LevelFilter};
#[cfg(any(target_os = "android", test))]
use std::time::Duration;

pub use lifecycle::{Drawable, Event, HostId, HostKind, Hosts, Lifecycle};

/// Cells across and down at the default 4× scale on a 1080p TV (D1, SPEC
/// §3.6): the grid a TV tank aims for at any resolution.
pub const TV_CELLS: (u32, u32) = (480, 270);

/// Smallest and largest even cell scale (D19: even scales from 2 to 8).
const SCALES: (u32, u32) = (2, 8);

/// Fewest cells per side, as the desktop window allows.
const MIN_SIDE: u32 = 16;
/// The web's cap on either grid side, also used on phones.
const PHONE_MAX_SIDE: u32 = 2048;

#[cfg(any(target_os = "android", test))]
const ROTATION_GRACE: Duration = Duration::from_millis(1500);

/// Seed for a new tank, the desktop's default.
pub const SEED: u64 = 7;

/// Creatures a new tank is stocked with (the §6.1 reference load).
pub const STOCK: usize = 30;

/// Tab-separated `id\tname\tdescription` lines for [`desktank_sim::TankPreset::ALL`].
#[cfg(any(target_os = "android", test))]
pub(crate) fn preset_spec() -> String {
    desktank_sim::TankPreset::ALL
        .iter()
        .map(|preset| {
            format!(
                "{}\t{}\t{}",
                preset.id(),
                preset.name(),
                preset.description()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The screensaver tour settings the Dream reads from `SharedPreferences`
/// (SPEC §3.6, D29): the `tour` and `tour_card` booleans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TourPrefs {
    /// Run the camera tour (`tour`, on by default).
    pub tour: bool,
    /// Pin the read-only inspect card to the creature in focus
    /// (`tour_card`, off by default).
    pub card: bool,
}

impl Default for TourPrefs {
    fn default() -> Self {
        Self {
            tour: true,
            card: false,
        }
    }
}

impl TourPrefs {
    /// The tank's tour settings, or `None` with the tour off. The `seed`
    /// comes from [`tour_seed`].
    #[must_use]
    pub fn settings(self, seed: u64) -> Option<TourSettings> {
        self.tour.then_some(TourSettings {
            seed,
            card: self.card,
        })
    }
}

/// A tour seed that is stable for one Dream start and different for the
/// next: the world `seed` mixed with `started_ms`, a clock reading when the
/// Dream started (host code, so the host's clock is fine).
#[must_use]
pub fn tour_seed(seed: u64, started_ms: u64) -> u64 {
    // One splitmix64 round, so nearby start times give unrelated seeds.
    let mut z = seed ^ started_ms.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A grid and the scale it is drawn at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    /// Screen pixels per cell side: 1, or even from 2 to 8.
    pub scale: u32,
    /// Cells across and down.
    pub cells: (u32, u32),
}

#[cfg(any(target_os = "android", test))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum CellScale {
    #[default]
    Auto,
    Fixed(u32),
}

#[cfg(any(target_os = "android", test))]
impl CellScale {
    fn from_pref(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Auto),
            2 | 4 | 6 | 8 => u32::try_from(value).ok().map(Self::Fixed),
            _ => None,
        }
    }

    fn tv_grid(self, (width, height): (u32, u32)) -> Grid {
        match self {
            Self::Auto => tv_grid(width, height),
            Self::Fixed(scale) => {
                grid_at_scale(width.max(height), width.min(height), scale, u32::MAX)
            }
        }
    }
}

#[cfg(any(target_os = "android", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TankShape {
    Wide,
    Tall,
}

#[cfg(any(target_os = "android", test))]
impl TankShape {
    fn from_grid(width: usize, height: usize) -> Self {
        if height > width {
            Self::Tall
        } else {
            Self::Wide
        }
    }

    fn matches_surface(self, (width, height): (u32, u32)) -> bool {
        self == Self::from_grid(width as usize, height as usize)
    }

    fn replacement(self, extra: Option<&str>, television: bool) -> Option<Self> {
        match extra {
            Some("wide") if !television && self != Self::Wide => Some(Self::Wide),
            Some("tall") if !television && self != Self::Tall => Some(Self::Tall),
            _ => None,
        }
    }

    fn phone_grid(self, (width, height): (u32, u32), scale: CellScale) -> Grid {
        let short = width.min(height);
        let long = width.max(height);
        let mut grid = match scale {
            CellScale::Auto => phone_grid(long, short),
            CellScale::Fixed(scale) => grid_at_scale(long, short, scale, PHONE_MAX_SIDE),
        };
        if self == Self::Tall {
            grid.cells = (grid.cells.1, grid.cells.0);
            if grid.cells.0 == grid.cells.1 {
                // Rounding or clamping can make a square grid, which reloads as wide.
                if grid.cells.1 < PHONE_MAX_SIDE {
                    grid.cells.1 += 1;
                } else {
                    grid.cells.0 -= 1;
                }
            }
        }
        grid
    }
}

/// Give Android time to rotate a phone Activity to the tank's shape.
#[cfg(any(target_os = "android", test))]
fn can_draw(
    shape: TankShape,
    television: bool,
    kind: HostKind,
    size: (u32, u32),
    waited: Duration,
    multi_window: bool,
) -> bool {
    television
        || kind == HostKind::Dream
        || shape.matches_surface(size)
        || multi_window
        || waited >= ROTATION_GRACE
}

/// The grid for a new tank on a `width`×`height` pixel surface (SPEC §3.6):
/// the largest even scale (2 to 8) at which [`TV_CELLS`] fit, and as many
/// cells as cover the surface at that scale. 1080p gives 4× and 480×270
/// cells, 4K 8× and the same cells. The longer side is used as the width
/// so TV tanks always use a landscape grid.
#[must_use]
pub fn tv_grid(width: u32, height: u32) -> Grid {
    let (width, height) = (width.max(height), width.min(height));
    let fit = (width / TV_CELLS.0).min(height / TV_CELLS.1);
    let scale = even_scale(fit.clamp(SCALES.0, SCALES.1));
    grid_at_scale(width, height, scale, u32::MAX)
}

/// The grid for a new tank on a phone (SPEC §3.5–3.6). Like the web, use
/// the largest even scale that gives at least 320 cells across, or 1×
/// below 640 px, and cap either side at 2048 cells.
#[must_use]
pub fn phone_grid(width: u32, height: u32) -> Grid {
    const MIN_ACROSS: u32 = 320;
    let scale = even_scale((width / MIN_ACROSS).clamp(1, SCALES.1));
    grid_at_scale(width, height, scale, PHONE_MAX_SIDE)
}

fn grid_at_scale(width: u32, height: u32, scale: u32, cap: u32) -> Grid {
    let max = u32::try_from(desktank_sim::MAX_SIDE)
        .unwrap_or(u32::MAX)
        .min(cap);
    let cells = |px: u32| (px / scale).clamp(MIN_SIDE, max);
    Grid {
        scale,
        cells: (cells(width), cells(height)),
    }
}

/// A new tank of `grid`'s cells: the starter scene (sand, gravel, rocks)
/// stocked with [`STOCK`] creatures, from [`SEED`].
///
/// # Errors
///
/// Returns an error if the built-in tables don't load (a build defect,
/// covered by `desktank-sim`'s tests) or the grid is out of range (never for
/// a grid from [`tv_grid`] or [`phone_grid`]).
pub fn new_world(grid: Grid) -> Result<World, NewWorldError> {
    let materials = MaterialTable::builtin()?;
    let config = WorldConfig {
        width: grid.cells.0 as usize,
        height: grid.cells.1 as usize,
        seed: SEED,
        ..WorldConfig::default()
    };
    let mut world = World::new(config, materials)?;
    scene::starter(&mut world, SEED)?;
    scene::stock(&mut world, STOCK, SEED)?;
    Ok(world)
}

/// Error making a new tank.
#[derive(Debug, thiserror::Error)]
pub enum NewWorldError {
    /// The built-in materials don't load.
    #[error("built-in materials: {0}")]
    Materials(#[from] MaterialError),
    /// The world rejected the grid or the starter scene.
    #[error("new world: {0}")]
    World(#[from] WorldError),
}

/// The wgpu backends to try, in order, from the `debug.desktank.backend`
/// system property (`adb shell setprop debug.desktank.backend gl`) or the
/// saved app preference. `vulkan` or `gl` forces one; anything else tries
/// Vulkan, then GLES (SPEC §3.6).
#[must_use]
pub fn backend_order(
    property: Option<&str>,
    preference: Option<&str>,
) -> &'static [wgpu::Backends] {
    match property.or(preference).map(str::trim) {
        Some("vulkan") => &[wgpu::Backends::VULKAN],
        Some("gl" | "gles") => &[wgpu::Backends::GL],
        _ => &[wgpu::Backends::VULKAN, wgpu::Backends::GL],
    }
}

/// The log level the `debug.desktank.log` system property asks for
/// (`adb shell setprop debug.desktank.log debug`): `off`, `error`, `warn`,
/// `info`, `debug` or `trace` applies to every crate; unset (or anything
/// else) keeps the default of [`log_enabled`].
#[must_use]
pub fn log_override(property: Option<&str>) -> Option<LevelFilter> {
    property.and_then(|p| p.trim().parse().ok())
}

/// Whether a `level` record from module `target` goes to logcat: with an
/// override, anything at or above it; by default this crate's info and up
/// and everything else's (wgpu's) warnings and errors.
#[must_use]
pub fn log_enabled(target: &str, level: Level, over: Option<LevelFilter>) -> bool {
    let max = over.unwrap_or(if target.starts_with(env!("CARGO_CRATE_NAME")) {
        LevelFilter::Info
    } else {
        LevelFilter::Warn
    });
    level <= max
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tv_grid_keeps_the_1080p_tank_on_any_tv() {
        let hd = Grid {
            scale: 4,
            cells: (480, 270),
        };
        assert_eq!(tv_grid(1920, 1080), hd);
        assert_eq!(
            tv_grid(3840, 2160),
            Grid {
                scale: 8,
                cells: (480, 270)
            }
        );
        // 1440p: 5× fits, rounded down to an even 4×.
        assert_eq!(
            tv_grid(2560, 1440),
            Grid {
                scale: 4,
                cells: (640, 360)
            }
        );
        // 720p and smaller: never below 2×.
        assert_eq!(
            tv_grid(1280, 720),
            Grid {
                scale: 2,
                cells: (640, 360)
            }
        );
        assert_eq!(
            tv_grid(10, 10),
            Grid {
                scale: 2,
                cells: (16, 16)
            }
        );
        // Never above 8×.
        assert_eq!(tv_grid(7680, 4320).scale, 8);
    }

    #[test]
    fn phone_grid_uses_the_web_width_rule_and_clamps_both_sides() {
        for (size, scale, cells) in [
            ((0, 1), 1, (16, 16)),
            ((639, 350), 1, (639, 350)),
            ((640, 350), 2, (320, 175)),
            ((1279, 21), 2, (639, 16)),
            ((1280, 720), 4, (320, 180)),
            ((2400, 1080), 6, (400, 180)),
            ((2560, 1440), 8, (320, 180)),
            ((u32::MAX, u32::MAX), 8, (2048, 2048)),
        ] {
            assert_eq!(phone_grid(size.0, size.1), Grid { scale, cells });
        }
    }

    #[test]
    fn tank_shape_comes_from_the_saved_grid() {
        assert_eq!(TankShape::from_grid(540, 1200), TankShape::Tall);
        assert_eq!(TankShape::from_grid(400, 180), TankShape::Wide);
        assert_eq!(TankShape::from_grid(320, 320), TankShape::Wide);
        assert!(TankShape::Tall.matches_surface((1080, 2400)));
        assert!(!TankShape::Tall.matches_surface((2400, 1080)));
        assert!(!TankShape::Wide.matches_surface((1080, 2400)));
    }

    #[test]
    fn phones_wait_for_activity_rotation_with_a_bounded_escape() {
        use HostKind::{App, Dream};
        use TankShape::{Tall, Wide};

        let start = Duration::ZERO;
        let almost = ROTATION_GRACE.saturating_sub(Duration::from_millis(1));
        let portrait = (1080, 2400);
        let landscape = (2400, 1080);
        let square = (1080, 1080);

        assert!(can_draw(Wide, true, App, portrait, start, false));
        assert!(can_draw(Wide, false, Dream, portrait, start, false));
        assert!(can_draw(Tall, false, Dream, landscape, start, false));
        assert!(can_draw(Tall, false, App, portrait, start, false));
        assert!(can_draw(Wide, false, App, landscape, start, false));
        assert!(can_draw(Wide, false, App, square, start, false));
        assert!(!can_draw(Tall, false, App, square, almost, false));
        assert!(can_draw(Tall, false, App, square, ROTATION_GRACE, false));
        assert!(!can_draw(Wide, false, App, portrait, almost, false));
        assert!(can_draw(Wide, false, App, portrait, ROTATION_GRACE, false));
        assert!(can_draw(Wide, false, App, portrait, start, true));
    }

    #[test]
    fn phone_grid_uses_the_requested_shape_in_either_surface_orientation() {
        for size in [(1080, 2400), (2400, 1080)] {
            assert_eq!(
                TankShape::Wide.phone_grid(size, CellScale::Auto),
                Grid {
                    scale: 6,
                    cells: (400, 180)
                }
            );
            assert_eq!(
                TankShape::Tall.phone_grid(size, CellScale::Auto),
                Grid {
                    scale: 6,
                    cells: (180, 400)
                }
            );
        }
        for size in [(1, 1), (640, 641), (u32::MAX, u32::MAX)] {
            let (width, height) = TankShape::Tall.phone_grid(size, CellScale::Auto).cells;
            assert!(width >= MIN_SIDE && height > width && height <= 2048);
        }
    }

    #[test]
    fn television_ignores_shape_extras_and_always_makes_a_wide_grid() {
        assert_eq!(tv_grid(1080, 1920), tv_grid(1920, 1080));
        assert_eq!(TankShape::Wide.replacement(Some("tall"), true), None);
        assert_eq!(TankShape::Wide.replacement(Some("wide"), true), None);
    }

    #[test]
    fn forced_scales_control_grid_size_without_changing_phone_shape() {
        for (pref, scale) in [(2, 2), (4, 4), (6, 6), (8, 8)] {
            let forced = CellScale::from_pref(pref).unwrap();
            let (long, short) = (2400 / scale, 1080 / scale);
            assert_eq!(
                TankShape::Wide.phone_grid((1080, 2400), forced),
                Grid {
                    scale,
                    cells: (long, short)
                }
            );
            assert_eq!(
                TankShape::Tall.phone_grid((2400, 1080), forced),
                Grid {
                    scale,
                    cells: (short, long)
                }
            );
            assert_eq!(
                forced.tv_grid((2160, 3840)),
                Grid {
                    scale,
                    cells: (3840 / scale, 2160 / scale)
                }
            );
        }
        assert_eq!(CellScale::from_pref(0), Some(CellScale::Auto));
        for invalid in [-2, 1, 3, 5, 7, 9, 10] {
            assert_eq!(CellScale::from_pref(invalid), None);
        }
        let forced = CellScale::Fixed(2);
        assert_eq!(TankShape::Tall.phone_grid((10, 10), forced).cells, (16, 17));
        assert_eq!(forced.tv_grid((10, 10)).cells, (16, 16));
        assert_eq!(
            TankShape::Wide.phone_grid((u32::MAX, 1080), forced).cells,
            (PHONE_MAX_SIDE, 540)
        );
        assert_eq!(
            forced.tv_grid((u32::MAX, 1080)).cells.0 as usize,
            desktank_sim::MAX_SIDE
        );
    }

    #[test]
    fn only_a_different_valid_phone_shape_requests_a_replacement() {
        assert_eq!(TankShape::Wide.replacement(Some("wide"), false), None);
        assert_eq!(TankShape::Tall.replacement(Some("tall"), false), None);
        assert_eq!(TankShape::Tall.replacement(None, false), None);
        assert_eq!(TankShape::Wide.replacement(Some("portrait"), false), None);
        assert_eq!(
            TankShape::Wide.replacement(Some("tall"), false),
            Some(TankShape::Tall)
        );
        assert_eq!(
            TankShape::Tall.replacement(Some("wide"), false),
            Some(TankShape::Wide)
        );
    }

    #[test]
    fn new_world_is_the_stocked_starter_scene() {
        let world = new_world(tv_grid(1920, 1080)).unwrap();
        assert_eq!((world.width(), world.height()), (480, 270));
        assert_eq!(world.creatures().len(), STOCK);
        let sand = scene::material(&world, "sand").unwrap();
        assert!(world.material_counts()[usize::from(sand.0)] > 0);
    }

    #[test]
    fn tour_defaults_to_on_without_the_card() {
        let prefs = TourPrefs::default();
        assert_eq!(
            prefs.settings(5),
            Some(TourSettings {
                seed: 5,
                card: false
            })
        );
        let card = TourPrefs {
            tour: true,
            card: true,
        };
        assert_eq!(card.settings(5).map(|t| t.card), Some(true));
        // Off wins over the card.
        let off = TourPrefs {
            tour: false,
            card: true,
        };
        assert_eq!(off.settings(5), None);
    }

    #[test]
    fn tour_seed_varies_with_the_start_time_and_repeats_for_the_same_one() {
        assert_eq!(tour_seed(SEED, 1000), tour_seed(SEED, 1000));
        assert_ne!(tour_seed(SEED, 1000), tour_seed(SEED, 1001));
        assert_ne!(tour_seed(SEED, 1000), tour_seed(SEED + 1, 1000));
    }

    #[test]
    fn backend_property_forces_one_or_tries_vulkan_first() {
        use wgpu::Backends;
        assert_eq!(backend_order(Some("vulkan"), None), [Backends::VULKAN]);
        assert_eq!(backend_order(Some("gl"), None), [Backends::GL]);
        assert_eq!(backend_order(Some(" gles\n"), None), [Backends::GL]);
        let both = [Backends::VULKAN, Backends::GL];
        assert_eq!(backend_order(None, None), both);
        assert_eq!(backend_order(Some(""), None), both);
        assert_eq!(backend_order(Some("metal"), None), both);
    }

    #[test]
    fn backend_property_takes_precedence_over_the_app_preference() {
        use wgpu::Backends;

        let both = [Backends::VULKAN, Backends::GL];
        assert_eq!(backend_order(None, Some("vulkan")), [Backends::VULKAN]);
        assert_eq!(backend_order(None, Some("gl")), [Backends::GL]);
        assert_eq!(backend_order(None, Some("auto")), both);
        assert_eq!(backend_order(Some("gl"), Some("vulkan")), [Backends::GL]);
        assert_eq!(
            backend_order(Some("vulkan"), Some("gl")),
            [Backends::VULKAN]
        );
        assert_eq!(backend_order(Some("auto"), Some("gl")), both);
    }

    #[test]
    fn logs_our_info_and_wgpu_warnings_unless_overridden() {
        let ours = "desktank_android::jni_host";
        assert!(log_enabled(ours, Level::Info, None));
        assert!(!log_enabled(ours, Level::Debug, None));
        assert!(log_enabled("wgpu_hal::gles::egl", Level::Warn, None));
        assert!(!log_enabled("wgpu_core::device", Level::Info, None));

        let debug = log_override(Some("debug\n"));
        assert_eq!(debug, Some(LevelFilter::Debug));
        assert!(log_enabled("wgpu_core::device", Level::Debug, debug));
        assert!(!log_enabled(ours, Level::Trace, debug));
        assert!(!log_enabled(ours, Level::Error, log_override(Some("off"))));
        assert_eq!(log_override(Some("loud")), None);
        assert_eq!(log_override(None), None);
    }

    #[test]
    fn preset_spec_lists_all_presets_without_control_characters() {
        let spec = preset_spec();
        let lines: Vec<_> = spec.lines().collect();
        assert_eq!(lines.len(), desktank_sim::TankPreset::ALL.len());
        for (line, preset) in lines.iter().zip(desktank_sim::TankPreset::ALL) {
            let fields: Vec<_> = line.split('\t').collect();
            assert_eq!(fields, [preset.id(), preset.name(), preset.description()]);
            assert!(
                fields
                    .iter()
                    .all(|field| !field.contains('\n') && !field.contains('\r'))
            );
        }
    }
}
