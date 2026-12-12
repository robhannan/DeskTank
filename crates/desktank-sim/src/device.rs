//! Prefab devices (`docs/spec/devices.md`, D27): the device kinds, loaded from
//! `assets/devices/`, and the device instances the world keeps.
//!
//! A device is an instance in the world's device table (id → kind, anchor,
//! facing), like rigid bodies and plants. Its footprint cells are solid
//! cells of the `device` material holding its id in their state, so powders
//! and creatures collide with it in every depth band, and scooping any of
//! them removes the whole device. It is drawn as a hand-drawn sprite; the
//! footprint is every cell its art covers.
//!
//! Built-in kinds:
//! - **Bubbler** (DV7): bed-mounted air-stone diffuser disc (drops onto
//!   substrate/hardscape/floor), emits a dense curtain of rising air bubbles
//!   across its porous face with no water-current jet or filtration intakes.
//! - **Internal filter** (DV1): suction-cupped to the side glass at any height
//!   under the water line; its nozzle drives a horizontal jet away from the glass.
//! - **Sponge filter** (DV4): bed-mounted (drops onto substrate/hardscape/floor),
//!   emits air-driven uplift bubbles and gentle upward flow, is intrinsically
//!   fry-safe, and invites shrimp to graze its porous foam.
//! - **HOB filter** (DV5): rim-mounted (hangs on the top edge partly above the
//!   water line), pours a waterfall into the surface that ripples it, and drops
//!   its intake tube in the back depth band so fish pass in front of it.
//! - **Under-gravel filter** (DV6): floor-mounted (a slotted plate under the
//!   substrate, flush with the tank floor), draws water down through the gravel
//!   bed into its plate and up an air-driven telescoping uplift tube in the back
//!   corner that reaches the top of the tank; intrinsically fry-safe, and rooted
//!   plants over its plate decline.
//! - **Under-gravel panel** (DV6): a modular floor plate that extends an
//!   under-gravel filter's footprint when connected edge-to-edge to it (directly
//!   or through other panels). Passive: no tube or media of its own.
//! - **Heater** (#662): a submersible glass heater on the side glass in four
//!   wattages (50, 100, 200, 300 W; longer tube, more heat). In Full ecosystem
//!   mode its thermostat warms the water at its cells towards its own target
//!   (`DEFAULT_HEATER_TARGET` °C, within [`HEATER_TARGET_RANGE`]) and never cools.

mod stretch;

use std::ops::RangeInclusive;

use serde::Deserialize;

use crate::species::{MAX_DEVICE_SPRITE_SIDE, Sprite, SpriteDef, TEXELS_PER_CELL, sprite_within};

/// Most devices a tank holds.
pub const MAX_DEVICES: usize = 16;

/// Minimum flow fraction at full media clog (D27, DV3: ~30% so an unrinsed
/// screensaver or lock-screen filter never kills the tank).
pub const CLOG_FLOW_FLOOR: f32 = 0.3;

/// Discrete media-load steps for flow scaling (every 5% clog) so the 2D
/// current field rebuilds at most 20 times from clean to full clog while
/// staying bit-for-bit identical across save/load.
const FLOW_STEPS: f32 = 20.0;

/// Targets a heater's thermostat accepts, in °C.
pub const HEATER_TARGET_RANGE: RangeInclusive<f32> = 18.0..=32.0;

/// The target of a new heater, in °C.
pub const DEFAULT_HEATER_TARGET: f32 = 25.0;

/// How far one step of a heater's target control moves it, in °C: targets
/// the controls set are whole multiples of this.
pub const HEATER_TARGET_STEP: f32 = 0.5;

/// How far below its target a heater's sensing cell must fall, in °C, before
/// the thermostat switches it on; once on, it stays on until a step's heat
/// brings the cell up to the target. That latch is the thermostat's
/// hysteresis: without it a tank held at its target would toggle the heater
/// (and flicker its lamp) every step as diffusion nudges the cell across one
/// threshold, where a real heater cycles: on below the band, off at the
/// target.
pub(crate) const HEATER_BAND: f32 = 0.1;

/// How a filter's media is cleaned (D27, DV3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RinseKind {
    /// Gentle rinse in tank water: clears media load and keeps bacteria maturity.
    Gentle,
    /// Hard rinse (e.g. under tap water): clears media load and sets maturity back sharply.
    Hard,
    /// Replace media: clears media load and resets maturity to zero.
    Replace,
}

/// A device's id in the world's device table (1..=65535; 0 is no device).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceId(pub u16);

/// What a device is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeviceKind {
    /// A bed-mounted air-stone diffuser bubbler (DV7).
    Bubbler,
    /// An internal power filter on the side glass (DV1).
    InternalFilter,
    /// A bed-mounted air-driven sponge filter (DV4).
    SpongeFilter,
    /// A rim-mounted hang-on-back waterfall filter (DV5).
    HobFilter,
    /// A floor-mounted slotted plate under the substrate with an uplift tube (DV6).
    UnderGravelFilter,
    /// A modular floor plate that widens an under-gravel filter's footprint (DV6).
    UnderGravelPanel,
    /// A submersible glass heater on the side glass (#662).
    Heater,
}

impl DeviceKind {
    /// Every kind, in palette order.
    pub const ALL: [Self; 7] = [
        Self::Bubbler,
        Self::InternalFilter,
        Self::SpongeFilter,
        Self::HobFilter,
        Self::UnderGravelFilter,
        Self::UnderGravelPanel,
        Self::Heater,
    ];

    /// Its name in saves, scripts and `assets/devices/`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Bubbler => "bubbler",
            Self::InternalFilter => "internal_filter",
            Self::SpongeFilter => "sponge_filter",
            Self::HobFilter => "hob_filter",
            Self::UnderGravelFilter => "under_gravel_filter",
            Self::UnderGravelPanel => "under_gravel_panel",
            Self::Heater => "heater",
        }
    }

    /// The kind named `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    fn index(self) -> usize {
        match self {
            Self::Bubbler => 0,
            Self::InternalFilter => 1,
            Self::SpongeFilter => 2,
            Self::HobFilter => 3,
            Self::UnderGravelFilter => 4,
            Self::UnderGravelPanel => 5,
            Self::Heater => 6,
        }
    }
}

/// The size option of a sizeable device. A filter offers Small, Medium and
/// Large (footprint and rated flow); the heater offers all four, as 50, 100,
/// 200 and 300 W. [`DeviceKinds::sizes`] lists a kind's options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterSize {
    /// The smallest footprint and lowest rated flow (a 50 W heater).
    Small,
    /// The original footprint and flow (a 100 W heater).
    #[default]
    Medium,
    /// A larger footprint and higher rated flow (a 200 W heater).
    Large,
    /// The largest size, offered by the heater alone (300 W).
    ExtraLarge,
}

impl FilterSize {
    /// The size options in ascending order.
    pub const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::ExtraLarge];

    /// Its name in saves and scripts.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::ExtraLarge => "extra_large",
        }
    }

    /// The size named `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|size| size.name() == name)
    }

    /// Its display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
            Self::ExtraLarge => "Extra large",
        }
    }

    pub(crate) const fn index(self) -> usize {
        self as usize
    }
}

/// Where a kind of device may go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mount {
    /// Against a side glass (the nearer one, or the other when flipped),
    /// at any height wholly under the water line.
    SideGlass,
    /// Dropped straight down onto substrate, hardscape or the tank floor,
    /// wholly under the water line (symmetric; wall-flip ignored).
    Bed,
    /// Hanging on the top rim of the tank (`y = 0`), partly above the water
    /// line with its intake submerged (also allowed at `surface_row == 0` when
    /// filled to the brim); mirrors left/right when flipped.
    Rim,
    /// A plate flush with the tank floor, laid under any substrate already
    /// there (which rests on top of it); mirrors left/right when flipped.
    Floor,
    /// A symmetric plate flush with the tank floor like [`Mount::Floor`] (laid
    /// under any substrate already there), that snaps flush beside other floor
    /// devices and only works connected edge-to-edge to an under-gravel filter.
    FloorPanel,
}

impl Mount {
    /// Whether devices with this mount can be flipped left/right.
    #[must_use]
    pub const fn flippable(self) -> bool {
        match self {
            Self::SideGlass | Self::Rim | Self::Floor => true,
            Self::Bed | Self::FloorPanel => false,
        }
    }

    /// Whether this mount lies on the tank floor under the substrate.
    #[must_use]
    pub const fn is_floor(self) -> bool {
        matches!(self, Self::Floor | Self::FloorPanel)
    }
}

/// One kind's art and placement rules.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceArt {
    /// The kind.
    pub kind: DeviceKind,
    /// Display label.
    pub label: String,
    /// Where it may go.
    pub mount: Mount,
    /// Size in cells.
    pub size: (usize, usize),
    /// The size option this art represents.
    pub filter_size: FilterSize,
    /// Nominal clean flow in L/h (0 for non-filters).
    pub rated_flow: f32,
    /// A heater's power in watts at this size (0 for other devices).
    pub watts: f32,
    sizeable: bool,
    /// Rated flow relative to Medium, or 1 for fixed-size devices.
    pub(crate) size_multiplier: f32,
    /// Footprint cells, row-major over `size`, facing right: the cells its
    /// art covers.
    pub footprint: Vec<bool>,
    /// Footprint cells in all.
    pub cells: usize,
    /// The nozzle tip in cells from the top-left, facing right, if this
    /// device drives a directed water-current jet (`None` for pure air
    /// diffusers such as the bubbler).
    pub nozzle: Option<(usize, usize)>,
    /// Unit direction the nozzle jets, facing right (`+x` right, `+y` down).
    pub nozzle_dir: [f32; 2],
    /// Flow strength multiplier relative to `[current].speed` (1.0 for power
    /// filters, gentler for air-driven uplift, 0.0 for non-jet diffusers).
    pub flow_scale: f32,
    /// Bubble outlet cells from the top-left, facing right: emit rising air
    /// bubbles from the water cell directly above each outlet.
    pub bubble_outlets: Vec<(usize, usize)>,
    /// Clean bubble emission rate per outlet cell, in bubbles per second
    /// (scaled by the device's clog flow factor; 0 for no bubbles).
    pub bubble_rate: f32,
    /// Intake cells from the top-left, facing right: water and loose
    /// particles are drawn towards them.
    pub intakes: Vec<(usize, usize)>,
    /// Whether this kind is intrinsically safe for fry and small shrimp
    /// without an intake guard (e.g. sponge filter).
    pub fry_safe: bool,
    /// Inclusive local cell rows `(y0, y1)` of the foam body that shrimp seek
    /// out and graze, if this device invites shrimp grazing.
    pub graze_rows: Option<(usize, usize)>,
    /// Local cell row from which this device's footprint occupies only the
    /// back depth band (`DEPTH_BANDS - 1`, D21) so fish swim and render in
    /// front of it (e.g. a HOB filter's intake tube). `None` means solid in
    /// every band.
    pub back_band_from: Option<usize>,
    /// Waterfall spillway span `(x0, x1, y)` in local cells (inclusive columns
    /// `x0..=x1` at lip row `y`, facing right) that drives surface ripples.
    pub spillway: Option<(usize, usize, usize)>,
    /// Telescoping tube `(top_end, bottom_start)`: art cell rows `0..top_end`
    /// stay at the top of the device, rows `bottom_start..size.1` stay at the
    /// bottom, and the rows between repeat to fill the device's runtime
    /// height ([`Device::height`]). The nozzle and bubble outlets lie in the
    /// top rows and the intakes in the bottom rows.
    pub tube_stretch: Option<(usize, usize)>,
    /// The art, facing right (mounted on the left glass).
    pub sprite: Sprite,
}

impl DeviceArt {
    /// Whether this kind offers a choice of sizes.
    #[must_use]
    pub const fn sizeable(&self) -> bool {
        self.sizeable
    }

    /// Whether this is a heater.
    #[must_use]
    pub fn is_heater(&self) -> bool {
        self.kind == DeviceKind::Heater
    }

    /// Whether this device filters water (has intake cells that capture
    /// particles, clog media, mature biologically, and can be rinsed).
    #[must_use]
    pub fn is_filter(&self) -> bool {
        !self.intakes.is_empty() && self.mount != Mount::FloorPanel
    }
}

/// Why the device kinds couldn't be loaded.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DeviceError {
    /// The TOML didn't parse.
    #[error("{file}: {message}")]
    Parse {
        /// The kind's file name.
        file: String,
        /// What went wrong.
        message: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtDef {
    name: String,
    label: String,
    mount: Mount,
    #[serde(default)]
    nozzle: Option<[usize; 2]>,
    #[serde(default = "default_nozzle_dir")]
    nozzle_dir: [f32; 2],
    #[serde(default = "default_flow_scale")]
    flow_scale: f32,
    #[serde(default)]
    bubble_outlets: Vec<[usize; 2]>,
    #[serde(default)]
    bubble_rate: f32,
    #[serde(default)]
    intakes: Vec<[usize; 2]>,
    #[serde(default)]
    fry_safe: bool,
    #[serde(default)]
    graze_rows: Option<[usize; 2]>,
    #[serde(default)]
    back_band_from: Option<usize>,
    #[serde(default)]
    spillway: Option<[usize; 3]>,
    #[serde(default)]
    tube_stretch: Option<[usize; 2]>,
    #[serde(default)]
    rated_flow: f32,
    sizes: Option<SizesDef>,
    sprite: SpriteDef,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SizesDef {
    stretch_rows: [usize; 2],
    stretch_cols: Option<[usize; 2]>,
    small: [i32; 2],
    large: [i32; 2],
    /// The heater's fourth size.
    extra_large: Option<[i32; 2]>,
    /// A filter's rated flow at Small, Medium and Large.
    rated_flow: Option<[f32; 3]>,
    /// A heater's power at Small, Medium, Large and Extra large.
    watts: Option<[f32; 4]>,
}

fn default_nozzle_dir() -> [f32; 2] {
    [1.0, 0.0]
}

fn default_flow_scale() -> f32 {
    1.0
}

/// The device kinds, by [`DeviceKind`].
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceKinds {
    arts: Vec<KindArt>,
}

#[derive(Clone, Debug, PartialEq)]
struct KindArt {
    medium: DeviceArt,
    /// The other sizes, ascending (empty for a fixed-size device).
    variants: Vec<DeviceArt>,
    /// Every size the kind offers, ascending.
    options: Vec<FilterSize>,
}

const BUILTIN: &[&str] = &[
    include_str!("../../../assets/devices/bubbler.toml"),
    include_str!("../../../assets/devices/internal_filter.toml"),
    include_str!("../../../assets/devices/sponge_filter.toml"),
    include_str!("../../../assets/devices/hob_filter.toml"),
    include_str!("../../../assets/devices/under_gravel_filter.toml"),
    include_str!("../../../assets/devices/under_gravel_panel.toml"),
    include_str!("../../../assets/devices/heater.toml"),
];

impl DeviceKinds {
    /// The kinds embedded in the binary.
    ///
    /// # Errors
    ///
    /// Returns an error if a kind's TOML is invalid or a kind is missing.
    pub fn builtin() -> Result<Self, DeviceError> {
        let mut arts: Vec<KindArt> = BUILTIN
            .iter()
            .map(|src| Self::parse_art(src))
            .collect::<Result<_, _>>()?;
        arts.sort_by_key(|a| a.medium.kind.index());
        for (i, k) in DeviceKind::ALL.iter().enumerate() {
            if arts.get(i).map(|a| a.medium.kind) != Some(*k) {
                return Err(DeviceError::Parse {
                    file: k.name().to_owned(),
                    message: "missing or duplicated".to_owned(),
                });
            }
        }
        Ok(Self { arts })
    }

    fn parse_art(src: &str) -> Result<KindArt, DeviceError> {
        let def: ArtDef = toml::from_str(src).map_err(|e| DeviceError::Parse {
            file: "device".to_owned(),
            message: e.to_string(),
        })?;
        let mut medium = Self::parse_medium(&def)?;
        let Some(sizes) = &def.sizes else {
            return Ok(KindArt {
                medium,
                variants: Vec::new(),
                options: vec![FilterSize::Medium],
            });
        };
        let bad_size = |message: &str| DeviceError::Parse {
            file: def.name.clone(),
            message: message.to_owned(),
        };
        if medium.mount.is_floor() || medium.tube_stretch.is_some() || def.rated_flow != 0.0 {
            return Err(bad_size(
                "sizes apply only to adjustable mounts with fixed-height art",
            ));
        }
        if sizes.small.iter().any(|&d| d > 0)
            || sizes.large.iter().any(|&d| d < 0)
            || sizes.small == [0, 0]
            || sizes.large == [0, 0]
        {
            return Err(bad_size("size deltas must shrink Small and grow Large"));
        }
        // A filter has three sizes with rated flows, the heater four with watts.
        let mut steps = vec![
            (FilterSize::Small, sizes.small),
            (FilterSize::Large, sizes.large),
        ];
        let (rated, watts) = if medium.kind == DeviceKind::Heater {
            let (Some([w0, w1, w2, w3]), None, Some(extra)) =
                (sizes.watts, sizes.rated_flow, sizes.extra_large)
            else {
                return Err(bad_size(
                    "heater sizes need four watts and extra_large, and no rated_flow",
                ));
            };
            if !(0.0 < w0 && w0 < w1 && w1 < w2 && w2 < w3 && w3.is_finite()) {
                return Err(bad_size("heater sizes need four positive, ascending watts"));
            }
            if extra.iter().any(|&d| d < 0) || extra[1] <= sizes.large[1] {
                return Err(bad_size("Extra large must be longer than Large"));
            }
            steps.push((FilterSize::ExtraLarge, extra));
            ([0.0; 4], [w0, w1, w2, w3])
        } else {
            let (Some([small, mid, large]), None, None) =
                (sizes.rated_flow, sizes.watts, sizes.extra_large)
            else {
                return Err(bad_size(
                    "filter sizes need three rated flows and no watts or extra_large",
                ));
            };
            if !medium.is_filter() {
                return Err(bad_size("only filters and the heater are sizeable"));
            }
            if !(0.0 < small
                && small < mid
                && mid < large
                && (large / mid).is_finite()
                && small / mid > 0.0)
            {
                return Err(bad_size("sizes need three positive, ascending rated flows"));
            }
            ([small, mid, large, 0.0], [0.0; 4])
        };
        medium.sizeable = true;
        medium.rated_flow = rated[FilterSize::Medium.index()];
        medium.watts = watts[FilterSize::Medium.index()];
        let mut variants = Vec::with_capacity(steps.len());
        for (size, delta) in steps {
            variants.push(
                medium
                    .stretched(sizes, size, delta, rated[size.index()], watts[size.index()])
                    .map_err(bad_size)?,
            );
        }
        let mut options = vec![FilterSize::Medium];
        options.extend(variants.iter().map(|v| v.filter_size));
        options.sort();
        Ok(KindArt {
            medium,
            variants,
            options,
        })
    }

    #[allow(clippy::too_many_lines)] // one validation check per TOML field
    fn parse_medium(def: &ArtDef) -> Result<DeviceArt, DeviceError> {
        let bad = |file: &str, message: String| DeviceError::Parse {
            file: file.to_owned(),
            message,
        };
        let kind = DeviceKind::from_name(&def.name)
            .ok_or_else(|| bad(&def.name, "unknown device kind".to_owned()))?;
        let art = sprite_within(&def.sprite, MAX_DEVICE_SPRITE_SIDE)
            .map_err(|e| bad(&def.name, e.to_owned()))?;
        let size = (art.width / TEXELS_PER_CELL, art.height / TEXELS_PER_CELL);
        let frame = &art.frames[0];
        let footprint: Vec<bool> = (0..size.0 * size.1)
            .map(|c| {
                let (cx, cy) = (c % size.0, c / size.0);
                (0..TEXELS_PER_CELL * TEXELS_PER_CELL).any(|t| {
                    let x = cx * TEXELS_PER_CELL + t % TEXELS_PER_CELL;
                    let y = cy * TEXELS_PER_CELL + t / TEXELS_PER_CELL;
                    frame[y * art.width + x][3] > 0
                })
            })
            .collect();
        let in_footprint =
            |x: usize, y: usize| x < size.0 && y < size.1 && footprint[y * size.0 + x];
        let nozzle = match def.nozzle {
            Some([nx, ny]) => {
                if !in_footprint(nx, ny) {
                    return Err(bad(
                        &def.name,
                        "the nozzle must be a footprint cell".to_owned(),
                    ));
                }
                Some((nx, ny))
            }
            None => None,
        };
        let nozzle_dir = if nozzle.is_some() {
            let [dx, dy] = def.nozzle_dir;
            let len = (dx * dx + dy * dy).sqrt();
            if !(dx.is_finite() && dy.is_finite() && len > 0.0) {
                return Err(bad(
                    &def.name,
                    "nozzle_dir must be a finite non-zero vector".to_owned(),
                ));
            }
            [dx / len, dy / len]
        } else {
            [0.0, 0.0]
        };
        if nozzle.is_some() {
            if !(def.flow_scale.is_finite() && def.flow_scale > 0.0) {
                return Err(bad(
                    &def.name,
                    "flow_scale must be finite and positive when a nozzle is set".to_owned(),
                ));
            }
        } else if !(def.flow_scale.is_finite() && def.flow_scale >= 0.0) {
            return Err(bad(
                &def.name,
                "flow_scale must be finite and non-negative when no nozzle is set".to_owned(),
            ));
        }
        if !(def.bubble_rate.is_finite() && def.bubble_rate >= 0.0) {
            return Err(bad(
                &def.name,
                "bubble_rate must be finite and non-negative".to_owned(),
            ));
        }
        let tube_stretch = match def.tube_stretch {
            Some([top_end, bottom_start])
                if 0 < top_end && top_end < bottom_start && bottom_start < size.1 =>
            {
                let top_ok = def.nozzle.is_none_or(|[_, y]| y < top_end)
                    && def.bubble_outlets.iter().all(|&[_, y]| y < top_end);
                if !top_ok || !def.intakes.iter().all(|&[_, y]| y >= bottom_start) {
                    return Err(bad(
                        &def.name,
                        "with tube_stretch the nozzle and bubble outlets must lie above top_end and the intakes at or below bottom_start"
                            .to_owned(),
                    ));
                }
                Some((top_end, bottom_start))
            }
            Some(_) => {
                return Err(bad(
                    &def.name,
                    "tube_stretch must be [top_end, bottom_start] with 0 < top_end < bottom_start < sprite height"
                        .to_owned(),
                ));
            }
            None => None,
        };
        let mut bubble_outlets = Vec::with_capacity(def.bubble_outlets.len());
        for &[bx, by] in &def.bubble_outlets {
            if !in_footprint(bx, by) {
                return Err(bad(
                    &def.name,
                    "every bubble outlet must be a footprint cell".to_owned(),
                ));
            }
            bubble_outlets.push((bx, by));
        }
        let mut intakes = Vec::with_capacity(def.intakes.len());
        for &[ix, iy] in &def.intakes {
            if !in_footprint(ix, iy) {
                return Err(bad(
                    &def.name,
                    "every intake must be a footprint cell".to_owned(),
                ));
            }
            intakes.push((ix, iy));
        }
        let graze_rows = match def.graze_rows {
            Some([y0, y1]) if y0 <= y1 && y1 < size.1 => Some((y0, y1)),
            Some(_) => {
                return Err(bad(
                    &def.name,
                    "graze_rows must be an inclusive range within sprite height".to_owned(),
                ));
            }
            None => None,
        };
        let back_band_from = match def.back_band_from {
            Some(y) if y > 0 && y < size.1 => Some(y),
            Some(_) => {
                return Err(bad(
                    &def.name,
                    "back_band_from must be strictly inside sprite height".to_owned(),
                ));
            }
            None => None,
        };
        let spillway = match def.spillway {
            Some([x0, x1, y]) if x0 <= x1 && x1 < size.0 && y < size.1 => {
                if !in_footprint(x0, y) || !in_footprint(x1, y) {
                    return Err(bad(
                        &def.name,
                        "spillway endpoints must be footprint cells".to_owned(),
                    ));
                }
                Some((x0, x1, y))
            }
            Some(_) => {
                return Err(bad(
                    &def.name,
                    "spillway must be [x0, x1, y] within sprite bounds with x0 <= x1".to_owned(),
                ));
            }
            None => None,
        };
        if !def.rated_flow.is_finite()
            || def.rated_flow < 0.0
            || (def.rated_flow > 0.0 && (intakes.is_empty() || def.mount == Mount::FloorPanel))
        {
            return Err(bad(
                &def.name,
                "only filters may have a positive rated_flow".to_owned(),
            ));
        }
        Ok(DeviceArt {
            kind,
            label: def.label.clone(),
            mount: def.mount,
            size,
            filter_size: FilterSize::Medium,
            rated_flow: def.rated_flow,
            watts: 0.0,
            sizeable: false,
            size_multiplier: 1.0,
            cells: footprint.iter().filter(|&&f| f).count(),
            footprint,
            nozzle,
            nozzle_dir,
            flow_scale: def.flow_scale,
            bubble_outlets,
            bubble_rate: def.bubble_rate,
            intakes,
            fry_safe: def.fry_safe,
            graze_rows,
            back_band_from,
            spillway,
            tube_stretch,
            sprite: art,
        })
    }

    /// The Medium art and rules for `kind`.
    #[must_use]
    pub fn get(&self, kind: DeviceKind) -> &DeviceArt {
        self.art(kind, FilterSize::Medium)
    }

    /// The art and rules for `kind` at `size`. A size the kind doesn't
    /// offer gives the nearest smaller one it does (a fixed-size device
    /// always uses its Medium art; a filter's Extra large is its Large).
    #[must_use]
    pub fn art(&self, kind: DeviceKind, size: FilterSize) -> &DeviceArt {
        let arts = &self.arts[kind.index()];
        arts.options
            .iter()
            .rfind(|&&option| option <= size)
            .and_then(|&option| arts.variants.iter().find(|v| v.filter_size == option))
            .unwrap_or(&arts.medium)
    }

    /// The sizes `kind` offers, ascending: just Medium for a fixed-size
    /// device, Small to Large for a filter, and Small to Extra large for
    /// the heater.
    #[must_use]
    pub fn sizes(&self, kind: DeviceKind) -> &[FilterSize] {
        &self.arts[kind.index()].options
    }

    /// What to call `size` of `kind` on a card, a button or a toast: a
    /// heater's power (`"100 W"`), a filter's `Small`, `Medium` or `Large`.
    #[must_use]
    pub fn size_label(&self, kind: DeviceKind, size: FilterSize) -> String {
        let art = self.art(kind, size);
        if art.is_heater() {
            format!("{:.0} W", art.watts)
        } else {
            art.filter_size.label().to_owned()
        }
    }

    /// [`Self::size_label`] and what it sizes, for a toast or a spoken line:
    /// `"100 W heater"`, `"Large filter"`.
    #[must_use]
    pub fn size_name(&self, kind: DeviceKind, size: FilterSize) -> String {
        let noun = if kind == DeviceKind::Heater {
            "heater"
        } else {
            "filter"
        };
        format!("{} {noun}", self.size_label(kind, size))
    }

    /// `size` stepped by `delta` through the sizes `kind` offers, stopping at
    /// either end (a size it doesn't offer counts as the nearest smaller one).
    #[must_use]
    pub fn step_size(&self, kind: DeviceKind, size: FilterSize, delta: i32) -> FilterSize {
        let options = self.sizes(kind);
        let at = options.iter().rposition(|&o| o <= size).unwrap_or(0);
        let next = at.saturating_add_signed(delta as isize);
        options[next.min(options.len() - 1)]
    }

    /// The art for a placed or previewed device.
    #[must_use]
    pub fn for_device(&self, device: &Device) -> &DeviceArt {
        self.art(device.kind, device.size)
    }

    /// Medium art for every kind, in [`DeviceKind::ALL`] order.
    pub fn iter(&self) -> impl Iterator<Item = &DeviceArt> {
        self.arts.iter().map(|art| &art.medium)
    }
}

/// A device in the tank.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // independent flags: facing, guard, lamp, thermostat latch
pub struct Device {
    /// Its id (its footprint cells hold it).
    pub id: DeviceId,
    /// What it is.
    pub kind: DeviceKind,
    /// Its footprint and nominal flow option.
    pub size: FilterSize,
    /// Top-left cell of its art's box.
    pub x: usize,
    /// Top-left row of its art's box.
    pub y: usize,
    /// Rows its box spans in the world: its art's height, or more for an
    /// art with a telescoping tube ([`DeviceArt::tube_stretch`]), which fills
    /// the space down to the tank floor.
    pub height: usize,
    /// Mirrored: on the right glass, jetting left.
    pub facing_left: bool,
    /// Mechanical media load in `[0.0, 1.0]` (0 = clean, 1 = clogged).
    pub media_load: f32,
    /// Biological media maturity in `[0.0, 1.0]` (0 = fresh, 1 = mature).
    pub maturity: f32,
    /// Whether the intake guard is fitted (protects fry and small shrimp).
    pub intake_guard: bool,
    /// Inclusive front and back depth bands it occupies (0 at the front
    /// glass), like a rigid body's (D21): by default against the back glass,
    /// or from the band it was built in. Creatures pass in front of and
    /// behind it.
    pub bands: (u8, u8),
    /// A heater's thermostat target in °C (kept at the default by every
    /// other kind, which ignores it).
    pub target: f32,
    /// Whether a heater added heat on the last field step, so its LED is
    /// lit. Runtime state derived from the temperature field: neither saved
    /// nor hashed, and always false in Simple mode.
    pub heating: bool,
    /// Whether a heater's thermostat is calling for heat: its sensing cell
    /// fell more than `HEATER_BAND` below its target and the heat added
    /// since has not yet brought it up to the target. The thermostat's
    /// latch, runtime state like `heating` (a loaded heater starts idle).
    pub calling: bool,
}

impl Device {
    /// Effective flow multiplier in `[clog_floor, 1.0]` for this device's
    /// media load, quantized to 5% load steps so current rebuilds are bounded
    /// and save/load stays exact.
    #[must_use]
    pub fn flow_factor_with(&self, clog_floor: f32) -> f32 {
        let floor = clog_floor.clamp(0.0, 1.0);
        let step = (self.media_load.clamp(0.0, 1.0) * FLOW_STEPS).round() / FLOW_STEPS;
        1.0 - (1.0 - floor) * step
    }

    /// Effective flow multiplier using [`CLOG_FLOW_FLOOR`].
    #[must_use]
    pub fn flow_factor(&self) -> f32 {
        self.flow_factor_with(CLOG_FLOW_FLOOR)
    }

    /// Rows its box spans in the world: at least its art's height.
    #[must_use]
    pub fn span(&self, art: &DeviceArt) -> usize {
        self.height.max(art.size.1)
    }

    /// The art cell row drawn at world row `self.y + ry` (`ry < span`): the
    /// row itself, or for a telescoping tube the top rows, then the clear
    /// middle rows repeating, then the bottom rows flush with the box's end.
    #[must_use]
    pub fn art_row(&self, art: &DeviceArt, ry: usize) -> usize {
        let Some((top_end, bottom_start)) = art.tube_stretch else {
            return ry;
        };
        let bottom_from = self.span(art) - (art.size.1 - bottom_start);
        if ry < top_end {
            ry
        } else if ry >= bottom_from {
            bottom_start + (ry - bottom_from)
        } else {
            top_end + (ry - top_end) % (bottom_start - top_end)
        }
    }

    /// The world row of art row `ly` of a row that stays at the top
    /// (`ly < top_end`) or the bottom (`ly >= bottom_start`) of a telescoping
    /// device; any row of one that doesn't stretch.
    fn world_row(&self, art: &DeviceArt, ly: usize) -> usize {
        match art.tube_stretch {
            Some((_, bottom_start)) if ly >= bottom_start => {
                self.y + self.span(art) - (art.size.1 - ly)
            }
            _ => self.y + ly,
        }
    }

    /// Whether world cell `(x, y)` is one of its footprint cells.
    #[must_use]
    pub fn covers(&self, art: &DeviceArt, x: usize, y: usize) -> bool {
        let w = art.size.0;
        if x < self.x || y < self.y || x >= self.x + w || y >= self.y + self.span(art) {
            return false;
        }
        let lx = x - self.x;
        let lx = if self.facing_left { w - 1 - lx } else { lx };
        art.footprint[self.art_row(art, y - self.y) * w + lx]
    }

    /// Its footprint cells in the world, row-major.
    pub fn cells<'a>(&'a self, art: &'a DeviceArt) -> impl Iterator<Item = (usize, usize)> + 'a {
        let w = art.size.0;
        (0..w * self.span(art))
            .map(move |c| (self.x + c % w, self.y + c / w))
            .filter(move |&(x, y)| self.covers(art, x, y))
    }

    /// The nozzle tip cell in the world, if this device has one.
    #[must_use]
    pub fn nozzle(&self, art: &DeviceArt) -> Option<(usize, usize)> {
        let (nx, ny) = art.nozzle?;
        let nx = if self.facing_left {
            art.size.0 - 1 - nx
        } else {
            nx
        };
        Some((self.x + nx, self.world_row(art, ny)))
    }

    /// Unit direction the nozzle jets in the world (`+x` right, `+y` down).
    #[must_use]
    pub fn nozzle_dir(&self, art: &DeviceArt) -> [f32; 2] {
        let [dx, dy] = art.nozzle_dir;
        [if self.facing_left { -dx } else { dx }, dy]
    }

    /// Intake cells in the world.
    pub fn intakes<'a>(&'a self, art: &'a DeviceArt) -> impl Iterator<Item = (usize, usize)> + 'a {
        art.intakes.iter().map(move |&(ix, iy)| {
            let ix = if self.facing_left {
                art.size.0 - 1 - ix
            } else {
                ix
            };
            (self.x + ix, self.world_row(art, iy))
        })
    }

    /// Outward unit direction into open water from world intake cell `(ix, iy)`.
    #[must_use]
    pub fn intake_outward(&self, art: &DeviceArt, ix: usize, _iy: usize) -> [f32; 2] {
        match art.mount {
            // Straight up through the gravel bed.
            Mount::Floor | Mount::FloorPanel => [0.0, -1.0],
            Mount::SideGlass => self.nozzle_dir(art),
            Mount::Bed => {
                let lx = ix.saturating_sub(self.x);
                match lx.cmp(&(art.size.0 / 2)) {
                    core::cmp::Ordering::Less => [-1.0, 0.0],
                    core::cmp::Ordering::Greater => [1.0, 0.0],
                    core::cmp::Ordering::Equal => [0.0, -1.0],
                }
            }
            Mount::Rim => {
                // Point outwards from the vertical intake strainer's centre column.
                let sum: usize = self.intakes(art).map(|(x, _)| x).sum();
                let n = art.intakes.len().max(1);
                match (ix * n).cmp(&sum) {
                    core::cmp::Ordering::Less => [-1.0, 0.0],
                    core::cmp::Ordering::Greater => [1.0, 0.0],
                    core::cmp::Ordering::Equal => [0.0, 1.0],
                }
            }
        }
    }

    /// World row from which this device's footprint lies in the back depth
    /// band (`DEPTH_BANDS - 1`), if any.
    #[must_use]
    pub fn back_band_row(&self, art: &DeviceArt) -> Option<usize> {
        art.back_band_from.map(|r| self.y + r)
    }

    /// Waterfall spillway span `(x0, x1_exclusive, y)` in world cells, if any.
    #[must_use]
    pub fn spillway_world(&self, art: &DeviceArt) -> Option<(usize, usize, usize)> {
        let (x0, x1, y) = art.spillway?;
        let (lx0, lx1) = if self.facing_left {
            (art.size.0 - 1 - x1, art.size.0 - 1 - x0)
        } else {
            (x0, x1)
        };
        Some((self.x + lx0, self.x + lx1 + 1, self.y + y))
    }

    /// Bubble outlet cells in the world.
    pub fn bubble_outlets<'a>(
        &'a self,
        art: &'a DeviceArt,
    ) -> impl Iterator<Item = (usize, usize)> + 'a {
        art.bubble_outlets.iter().map(move |&(bx, by)| {
            let bx = if self.facing_left {
                art.size.0 - 1 - bx
            } else {
                bx
            };
            (self.x + bx, self.world_row(art, by))
        })
    }

    /// Inclusive world row range `(y0, y1)` of this device's shrimp-grazeable
    /// foam body, if any.
    #[must_use]
    pub fn graze_band(&self, art: &DeviceArt) -> Option<(usize, usize)> {
        let (y0, y1) = art.graze_rows?;
        Some((self.y + y0, self.y + y1))
    }
}

/// A device's status, for the inspect card.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // inspect-card flags
pub struct DeviceStatus {
    /// What it is.
    pub kind: DeviceKind,
    /// The placed size option.
    pub size: FilterSize,
    /// Whether the device offers Small, Medium and Large.
    pub sizeable: bool,
    /// Nominal clean flow in L/h (0 for non-filters).
    pub rated_flow: f32,
    /// Whether this device filters water (intakes, media load, maturity, Rinse).
    pub is_filter: bool,
    /// Jet speed at the nozzle, in cells per second (0 for non-jet diffusers).
    pub flow: f32,
    /// Mounted on the right glass, jetting left.
    pub facing_left: bool,
    /// Mechanical media load in `[0.0, 1.0]` (0 = clean, 1 = clogged).
    pub media_load: f32,
    /// Biological media maturity in `[0.0, 1.0]` (0 = fresh, 1 = mature).
    pub maturity: f32,
    /// Whether the intake guard is fitted.
    pub intake_guard: bool,
    /// Whether this kind is intrinsically fry-safe (no guard needed).
    pub fry_safe: bool,
    /// Whether the device is working: always true, except for a floor panel
    /// that isn't connected edge-to-edge (directly or through other panels)
    /// to an under-gravel filter.
    pub connected: bool,
    /// A heater's power, thermostat and lamp; `None` for other devices.
    pub heater: Option<HeaterStatus>,
}

/// A heater's state, for the inspect card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeaterStatus {
    /// Its power in watts.
    pub watts: f32,
    /// Its thermostat target in °C.
    pub target: f32,
    /// Whether it is warming the water now (its LED is lit); always false in
    /// Simple mode.
    pub heating: bool,
    /// The water's temperature in °C at its sensing cell (the middle of its
    /// tube); `None` in Simple mode, which has no temperature.
    pub water: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::species::sprite;

    #[test]
    fn sized_filters_keep_original_medium_frames_and_remap_art_features() {
        let kinds = DeviceKinds::builtin().unwrap();
        for (kind, dimensions, nozzles, intakes) in [
            (
                DeviceKind::InternalFilter,
                [(14, 22), (14, 30), (14, 40)],
                [(13, 8), (13, 8), (13, 8)],
                [(10, 16), (10, 24), (10, 34)],
            ),
            (
                DeviceKind::SpongeFilter,
                [(15, 21), (15, 26), (15, 36)],
                [(7, 0), (7, 0), (7, 0)],
                [(0, 13), (0, 18), (0, 18)],
            ),
            (
                DeviceKind::HobFilter,
                [(18, 26), (22, 32), (31, 44)],
                [(3, 9), (7, 9), (7, 9)],
                [(10, 20), (14, 26), (23, 38)],
            ),
        ] {
            let original: ArtDef = toml::from_str(BUILTIN[kind.index()]).unwrap();
            let medium = kinds.get(kind);
            assert_eq!(medium.sprite, sprite(&original.sprite).unwrap());
            assert_eq!(kinds.sizes(kind), &FilterSize::ALL[..3]);
            for &size in kinds.sizes(kind) {
                let art = kinds.art(kind, size);
                let (w, h) = art.size;
                assert_eq!(art.filter_size, size);
                assert!(art.sizeable());
                assert_eq!(art.size, dimensions[size.index()]);
                assert_eq!(art.nozzle, Some(nozzles[size.index()]));
                assert!(art.intakes.contains(&intakes[size.index()]));
                assert_eq!(art.intakes.len(), medium.intakes.len());
                assert_eq!(art.bubble_outlets.len(), medium.bubble_outlets.len());
                for &(x, y) in art
                    .intakes
                    .iter()
                    .chain(&art.bubble_outlets)
                    .chain(art.nozzle.iter())
                {
                    assert!(x < w && y < h && art.footprint[y * w + x]);
                }
                assert_eq!(art.sprite.frames.len(), medium.sprite.frames.len());
                assert_eq!(
                    art.sprite.fine_frames.len(),
                    medium.sprite.fine_frames.len()
                );
                assert!(art.sprite.frames.iter().all(|f| f.len() == w * h * 4));
                assert!(art.sprite.fine_frames.iter().all(|f| f.len() == w * h * 16));
            }
        }
    }

    #[test]
    fn stretching_repeats_whole_cell_rows_in_every_pose_and_resolution() {
        let kinds = DeviceKinds::builtin().unwrap();
        let medium = kinds.get(DeviceKind::InternalFilter);
        let large = kinds.art(DeviceKind::InternalFilter, FilterSize::Large);
        for (per_cell, original, stretched) in [
            (2, &medium.sprite.frames, &large.sprite.frames),
            (4, &medium.sprite.fine_frames, &large.sprite.fine_frames),
        ] {
            let row_texels = medium.size.0 * per_cell * per_cell;
            for (original, stretched) in original.iter().zip(stretched) {
                let repeated = &original[11 * row_texels..21 * row_texels];
                assert_eq!(repeated, &stretched[21 * row_texels..31 * row_texels]);
            }
        }
    }

    #[test]
    fn invalid_size_definitions_are_rejected_at_parse_time() {
        let sponge = BUILTIN[DeviceKind::SpongeFilter.index()];
        for (original, invalid) in [
            ("stretch_rows = [10, 20]", "stretch_rows = [10, 26]"),
            ("small = [0, -5]", "small = [0, -11]"),
            ("large = [0, 10]", "large = [1, 10]"),
            ("[100.0, 200.0, 400.0]", "[100.0, 200.0, 100.0]"),
            ("[0, 12], [0, 18]", "[0, 13], [0, 14]"),
        ] {
            assert!(
                matches!(
                    DeviceKinds::parse_art(&sponge.replace(original, invalid)),
                    Err(DeviceError::Parse { .. })
                ),
                "{invalid}"
            );
        }
    }

    #[test]
    fn the_heater_is_a_tall_glass_tube_that_has_no_current_or_intake() {
        let kinds = DeviceKinds::builtin().unwrap();
        let art = kinds.get(DeviceKind::Heater);
        assert_eq!(DeviceKind::from_name("heater"), Some(DeviceKind::Heater));
        // A 100 W heater is 25 cm long at two cells per cm, 5 cells wide, in
        // both resolutions.
        assert_eq!(art.size, (5, 50));
        assert_eq!(art.sprite.width, 10);
        assert_eq!(art.sprite.height, 100);
        assert_eq!(art.mount, Mount::SideGlass);
        assert!(art.is_heater() && !art.is_filter());
        assert!(art.nozzle.is_none() && art.intakes.is_empty());
        assert!(art.bubble_outlets.is_empty() && art.flow_scale == 0.0);
        // The caps and label are solid; only the corners of the round bottom
        // cap and the shoulders beside the knob are open.
        assert!(art.cells > 230 && art.cells <= art.size.0 * art.size.1);
    }

    #[test]
    fn the_heater_has_four_wattages_and_a_longer_tube_for_more_power() {
        let kinds = DeviceKinds::builtin().unwrap();
        let heater = DeviceKind::Heater;
        assert_eq!(kinds.sizes(heater), &FilterSize::ALL);
        assert_eq!(
            kinds.sizes(DeviceKind::InternalFilter),
            &[FilterSize::Small, FilterSize::Medium, FilterSize::Large]
        );
        assert_eq!(kinds.sizes(DeviceKind::Bubbler), &[FilterSize::Medium]);
        // 50, 100, 200 and 300 W: close to true scale (20, 25, 30 and 35 cm
        // at two cells per cm), in whole three-cell coil turns.
        let sizes = FilterSize::ALL.map(|size| {
            let art = kinds.art(heater, size);
            assert!(art.sizeable() && art.is_heater());
            assert_eq!(art.filter_size, size);
            assert_eq!(art.rated_flow.to_bits(), 0.0_f32.to_bits());
            (art.size, art.watts)
        });
        assert_eq!(
            sizes,
            [
                ((5, 41), 50.0),
                ((5, 50), 100.0),
                ((5, 59), 200.0),
                ((5, 71), 300.0)
            ]
        );
        assert_eq!(kinds.get(heater).watts.to_bits(), 100.0_f32.to_bits());
        // A filter's Extra large is its Large, and a bubbler stays Medium.
        let large = kinds.art(DeviceKind::InternalFilter, FilterSize::Large);
        assert_eq!(
            kinds.art(DeviceKind::InternalFilter, FilterSize::ExtraLarge),
            large
        );
        assert_eq!(
            kinds.art(DeviceKind::Bubbler, FilterSize::ExtraLarge),
            kinds.get(DeviceKind::Bubbler)
        );
        // Stepping stops at each kind's own ends.
        let step = |kind, size, delta| kinds.step_size(kind, size, delta);
        assert_eq!(step(heater, FilterSize::Small, -1), FilterSize::Small);
        assert_eq!(step(heater, FilterSize::Large, 1), FilterSize::ExtraLarge);
        assert_eq!(
            step(heater, FilterSize::ExtraLarge, 1),
            FilterSize::ExtraLarge
        );
        assert_eq!(
            step(DeviceKind::HobFilter, FilterSize::Large, 1),
            FilterSize::Large
        );
        assert_eq!(
            step(DeviceKind::HobFilter, FilterSize::ExtraLarge, -1),
            FilterSize::Medium
        );
    }

    #[test]
    fn a_longer_heater_repeats_whole_coil_turns_and_keeps_its_caps() {
        let kinds = DeviceKinds::builtin().unwrap();
        let medium = kinds.get(DeviceKind::Heater);
        // The coil is cell rows 29 to 43 and repeats every 3 cells. The glass
        // edge columns alternate light and dark every 2 cells, so beside the
        // coil they can slip by a cell where a size joins: compare the cells
        // between them.
        let (coil, turn) = (29, 3);
        for (per_cell, original) in [(2, &medium.sprite.frames), (4, &medium.sprite.fine_frames)] {
            let row = |frame: &[[u8; 4]], width: usize, y: usize| {
                let n = width * per_cell;
                (y * per_cell..(y + 1) * per_cell)
                    .flat_map(|t| frame[t * n + per_cell..(t + 1) * n - per_cell].to_vec())
                    .collect::<Vec<_>>()
            };
            for size in FilterSize::ALL {
                let art = kinds.art(DeviceKind::Heater, size);
                let stretched = if per_cell == 2 {
                    &art.sprite.frames
                } else {
                    &art.sprite.fine_frames
                };
                let (w, h) = art.size;
                let coil_end = coil + (h + 15 - 50);
                for y in coil..coil_end - turn {
                    assert_eq!(
                        row(&stretched[0], w, y),
                        row(&stretched[0], w, y + turn),
                        "{size:?} row {y}"
                    );
                }
                for y in 0..coil {
                    assert_eq!(row(&stretched[0], w, y), row(&original[0], w, y));
                }
                for y in 1..=6 {
                    assert_eq!(row(&stretched[0], w, h - y), row(&original[0], w, 50 - y));
                }
            }
        }
    }

    #[test]
    fn heater_sizes_must_be_four_ascending_wattages_with_a_longer_extra_large() {
        // Windows checkouts may have CRLF line endings.
        let heater = &BUILTIN[DeviceKind::Heater.index()].replace("\r\n", "\n");
        assert!(DeviceKinds::parse_art(heater).is_ok());
        for (original, invalid) in [
            (
                "watts = [50.0, 100.0, 200.0, 300.0]",
                "watts = [50.0, 100.0, 100.0, 300.0]",
            ),
            (
                "watts = [50.0, 100.0, 200.0, 300.0]",
                "watts = [0.0, 100.0, 200.0, 300.0]",
            ),
            (
                "watts = [50.0, 100.0, 200.0, 300.0]",
                "rated_flow = [1.0, 2.0, 3.0]",
            ),
            ("extra_large = [0, 21]\n", ""),
            ("extra_large = [0, 21]", "extra_large = [0, 9]"),
            ("stretch_rows = [29, 43]", "stretch_rows = [29, 60]"),
            ("small = [0, -9]", "small = [0, -15]"),
        ] {
            assert!(heater.contains(original), "{original}");
            assert!(
                matches!(
                    DeviceKinds::parse_art(&heater.replace(original, invalid)),
                    Err(DeviceError::Parse { .. })
                ),
                "{invalid}"
            );
        }
        // A filter can't have watts.
        let sponge = BUILTIN[DeviceKind::SpongeFilter.index()]
            .replace("[sizes]", "[sizes]\nwatts = [1.0, 2.0, 3.0, 4.0]");
        assert!(DeviceKinds::parse_art(&sponge).is_err());
    }

    #[test]
    fn the_internal_filter_footprint_follows_its_art() {
        let kinds = DeviceKinds::builtin().unwrap();
        let art = kinds.get(DeviceKind::InternalFilter);
        assert_eq!(art.size, (14, 30));
        assert_eq!(art.mount, Mount::SideGlass);
        // The body is solid; the corner beside the nozzle is open.
        assert!(art.footprint[15 * 14 + 5]);
        assert!(!art.footprint[13]);
        assert!(art.cells > 300 && art.cells < 14 * 30);
        // Mirrored, the nozzle is on the left.
        let d = |facing_left| Device {
            id: DeviceId(1),
            size: FilterSize::Medium,
            kind: DeviceKind::InternalFilter,
            x: 100,
            y: 50,
            height: 30,
            facing_left,
            media_load: 0.0,
            maturity: 0.0,
            intake_guard: false,
            bands: (0, 7),
            target: DEFAULT_HEATER_TARGET,
            heating: false,
            calling: false,
        };
        assert_eq!(d(false).nozzle(art), Some((113, 58)));
        assert_eq!(d(true).nozzle(art), Some((100, 58)));
        assert!(d(true).covers(art, 100, 58));
        assert_eq!(d(true).cells(art).count(), art.cells);
    }

    #[test]
    fn the_bubbler_is_bed_mounted_fry_safe_and_pure_air_diffuser() {
        let kinds = DeviceKinds::builtin().unwrap();
        let art = kinds.get(DeviceKind::Bubbler);
        assert_eq!(art.size, (14, 6));
        assert_eq!(art.mount, Mount::Bed);
        assert!(!art.mount.flippable());
        assert!(!art.is_filter());
        assert!(art.fry_safe);
        assert_eq!(art.nozzle, None);
        assert_eq!(art.flow_scale, 0.0);
        assert_eq!(art.intakes, Vec::new());
        assert!(art.bubble_rate > 0.0 && art.bubble_outlets.len() == 8);
        // Every bubble outlet has open water (or top edge) directly above it.
        for &(bx, by) in &art.bubble_outlets {
            assert!(art.footprint[by * art.size.0 + bx]);
            if by > 0 {
                assert!(
                    !art.footprint[(by - 1) * art.size.0 + bx],
                    "outlet ({bx}, {by}) must not be covered by another footprint cell"
                );
            }
        }
        // Water above the puck, with a solid body and side fitting below.
        assert!(!art.footprint[0]);
        assert!(!art.footprint[13]);
        assert!(art.footprint[3 * 14 + 6]);
        assert!(art.footprint[3 * 14 + 13]);
    }

    #[test]
    fn the_sponge_filter_is_bed_mounted_fry_safe_and_bubbling() {
        let kinds = DeviceKinds::builtin().unwrap();
        let art = kinds.get(DeviceKind::SpongeFilter);
        assert_eq!(art.size, (15, 26));
        assert_eq!(art.mount, Mount::Bed);
        assert!(art.is_filter());
        assert!(art.fry_safe);
        assert!(art.flow_scale > 0.0 && art.flow_scale < 1.0);
        assert!(art.bubble_rate > 0.0 && !art.bubble_outlets.is_empty());
        assert_eq!(art.nozzle, Some((7, 0)));
        assert_eq!(art.nozzle_dir, [0.0, -1.0]);
        assert_eq!(art.graze_rows, Some((8, 23)));
        assert!(art.intakes.len() >= 2);
        // Open corners beside the uplift tube; solid sponge body below.
        assert!(!art.footprint[0]);
        assert!(art.footprint[7]);
        assert!(art.footprint[15 * 15 + 7]);
    }

    #[test]
    fn the_hob_filter_is_rim_mounted_with_back_band_tube_and_spillway() {
        let kinds = DeviceKinds::builtin().unwrap();
        let art = kinds.get(DeviceKind::HobFilter);
        assert_eq!(art.size, (22, 32));
        assert_eq!(art.mount, Mount::Rim);
        assert!(art.mount.flippable());
        assert!(!art.fry_safe);
        assert_eq!(art.back_band_from, Some(10));
        assert_eq!(art.spillway, Some((1, 12, 9)));
        assert_eq!(art.intakes.len(), 4);
        assert!(art.nozzle_dir[1] > 0.9, "waterfall jets downwards");
        // Under the spillway is open water; the intake tube sits on the right.
        assert!(!art.footprint[15 * 22 + 5]);
        assert!(art.footprint[15 * 22 + 16]);
        let unflipped = Device {
            id: DeviceId(1),
            size: FilterSize::Medium,
            kind: DeviceKind::HobFilter,
            x: 40,
            y: 0,
            height: 32,
            facing_left: false,
            media_load: 0.0,
            maturity: 0.0,
            intake_guard: false,
            bands: (0, 7),
            target: DEFAULT_HEATER_TARGET,
            heating: false,
            calling: false,
        };
        let flipped = Device {
            facing_left: true,
            ..unflipped
        };
        assert_eq!(unflipped.spillway_world(art), Some((41, 53, 9)));
        assert_eq!(flipped.spillway_world(art), Some((49, 61, 9)));
        assert_eq!(unflipped.back_band_row(art), Some(10));
        assert!(unflipped.nozzle_dir(art)[0] < 0.0);
        assert!(flipped.nozzle_dir(art)[0] > 0.0);
    }

    #[test]
    fn the_under_gravel_filter_is_a_floor_plate_with_a_telescoping_corner_uplift_tube() {
        let kinds = DeviceKinds::builtin().unwrap();
        let art = kinds.get(DeviceKind::UnderGravelFilter);
        assert_eq!(DeviceKind::ALL.len(), 7);
        assert_eq!(art.size, (28, 28));
        assert_eq!(art.mount, Mount::Floor);
        assert!(art.mount.flippable());
        assert!(art.is_filter());
        assert!(art.fry_safe);
        assert_eq!(art.nozzle, Some((6, 2)));
        assert_eq!(art.nozzle_dir, [1.0, 0.0]);
        assert!((art.flow_scale - 0.65).abs() < f32::EPSILON);
        assert_eq!(art.intakes.len(), 5);
        assert_eq!(art.graze_rows, None);
        assert_eq!(art.back_band_from, None);
        assert_eq!(art.spillway, None);
        assert_eq!(art.tube_stretch, Some((5, 17)));
        let at = |x: usize, y: usize| art.footprint[y * 28 + x];
        // The slotted plate spans the whole width of the bottom three rows.
        for y in 25..28 {
            assert!((0..28).all(|x| at(x, y)), "plate row {y} is solid");
        }
        // The uplift tube rises in the back-left corner to the spout; the rest is open.
        assert!(at(2, 10) && at(2, 2) && at(5, 2) && at(6, 2));
        assert!(!at(10, 10) && !at(20, 2) && !at(2, 0) && !at(10, 24));
        // Every intake is on the plate's top row, clear of the tube and collar.
        for &(ix, iy) in &art.intakes {
            assert_eq!(iy, 25);
            assert!(ix >= 6 && at(ix, iy) && !at(ix, iy - 1));
        }
        // Bubble outlets have open water directly above them.
        assert!(!art.bubble_outlets.is_empty() && art.bubble_rate > 0.0);
        for &(bx, by) in &art.bubble_outlets {
            assert!(at(bx, by) && (by == 0 || !at(bx, by - 1)));
        }
        let d = |facing_left, height| Device {
            id: DeviceId(1),
            size: FilterSize::Medium,
            kind: DeviceKind::UnderGravelFilter,
            x: 10,
            y: 20,
            height,
            facing_left,
            media_load: 0.0,
            maturity: 0.0,
            intake_guard: false,
            bands: (0, 7),
            target: DEFAULT_HEATER_TARGET,
            heating: false,
            calling: false,
        };
        // At the art's own height nothing stretches.
        assert_eq!(d(false, 28).span(art), 28);
        assert_eq!(d(true, 28).cells(art).count(), art.cells);
        for ry in 0..28 {
            assert_eq!(d(false, 28).art_row(art, ry), ry);
        }
        // Mirrored, the tube and spout are on the right and the spout jets left.
        assert_eq!(d(false, 28).nozzle(art), Some((16, 22)));
        assert_eq!(d(true, 28).nozzle(art), Some((31, 22)));
        assert!(d(false, 28).nozzle_dir(art)[0] > 0.0 && d(true, 28).nozzle_dir(art)[0] < 0.0);
        // Water is drawn straight up through the gravel to the intakes.
        assert_eq!(d(false, 28).intake_outward(art, 18, 45), [0.0, -1.0]);

        // Telescoped to 60 rows: the spout and bubble outlets stay at the top,
        // the plate, collar and intakes at the bottom, and the clear middle
        // rows repeat between them.
        let tall = d(false, 60);
        assert_eq!(tall.span(art), 60);
        assert_eq!(tall.nozzle(art), Some((16, 22)));
        assert_eq!(
            tall.bubble_outlets(art).collect::<Vec<_>>(),
            [(15, 21), (16, 21)]
        );
        assert!(tall.intakes(art).all(|(_, y)| y == 20 + 60 - 3));
        assert_eq!(d(true, 60).nozzle(art), Some((31, 22)));
        assert!(d(true, 60).intakes(art).all(|(_, y)| y == 77));
        let rows: Vec<_> = (0..60).map(|ry| tall.art_row(art, ry)).collect();
        assert_eq!(rows[..5], [0, 1, 2, 3, 4]);
        assert_eq!(rows[5..17], [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(rows[17..29], [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(rows[49..60], [17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27]);
        let tube_row = (0..28).filter(|&x| at(x, 5)).count();
        assert_eq!(tall.cells(art).count(), art.cells + 32 * tube_row);
        assert_eq!(d(true, 60).cells(art).count(), tall.cells(art).count());
        // The tube is solid all the way down and the plate sits on the floor.
        assert!(tall.covers(art, 12, 20 + 30) && !tall.covers(art, 22, 20 + 30));
        assert!(tall.covers(art, 22, 79) && !tall.covers(art, 22, 80));
        assert!(!tall.covers(art, 22, 76));
        assert!(d(true, 60).covers(art, 35, 50) && !d(true, 60).covers(art, 12, 50));
    }

    #[test]
    fn the_under_gravel_panel_is_a_passive_floor_plate() {
        let kinds = DeviceKinds::builtin().unwrap();
        let art = kinds.get(DeviceKind::UnderGravelPanel);
        assert_eq!(art.size, (24, 3));
        assert_eq!(art.mount, Mount::FloorPanel);
        assert!(!art.mount.flippable() && art.mount.is_floor());
        assert!(!art.is_filter(), "a panel has no media of its own");
        assert!(art.fry_safe);
        assert_eq!(art.nozzle, None);
        assert_eq!(art.flow_scale, 0.0);
        assert_eq!(art.bubble_rate, 0.0);
        assert_eq!(art.bubble_outlets.len(), 0);
        assert_eq!(art.tube_stretch, None);
        assert_eq!(art.intakes, [(3, 0), (8, 0), (13, 0), (18, 0), (21, 0)]);
        assert_eq!(art.cells, 24 * 3, "the plate is solid");
        assert_eq!(DeviceKind::from_name("under_gravel_panel"), Some(art.kind));
        let d = Device {
            id: DeviceId(2),
            size: FilterSize::Medium,
            kind: DeviceKind::UnderGravelPanel,
            x: 40,
            y: 77,
            height: 3,
            facing_left: false,
            media_load: 0.0,
            maturity: 0.0,
            intake_guard: false,
            bands: (0, 7),
            target: DEFAULT_HEATER_TARGET,
            heating: false,
            calling: false,
        };
        assert!(d.intakes(art).all(|(_, y)| y == 77));
        assert_eq!(d.intake_outward(art, 43, 77), [0.0, -1.0]);
        assert_eq!(d.cells(art).count(), art.cells);
    }
}
