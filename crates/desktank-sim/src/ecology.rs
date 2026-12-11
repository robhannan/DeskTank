//! The reaction table, slow material processes, field settings and device
//! settings, loaded from TOML (SPEC §2.1, §2.2, T5).
//!
//! `assets/reactions.toml` holds what living cells do on random ticks:
//!
//! - `[[reaction]]`: `a` next to `b` becomes `into` (and `b` becomes
//!   `b_into`) with probability `p` per world second, optionally gated on a
//!   field (`when = { field, below | above }`) and releasing into a field;
//! - `[[decay]]`: after `after` seconds a cell becomes `into`;
//! - `[[emit]]`: a cell adds `rate` per second to a field, up to `up_to`;
//! - `[[buffer]]`: a cell stores up to `capacity` and trades with a field
//!   towards `level`;
//! - `[[grow]]` (T6): a cell grows a new cell into a neighbour,
//!   while fields allow, up to a structure size (plants are individuals of
//!   species from T6b, `desktank_sim::plants`);
//! - `[[wilt]]` (T6): a cell turns into another while a need fails or it
//!   touches none of the materials it must cling to;
//! - `[[spawn]]` (T6): cells appear on exposed surfaces.
//!
//! `assets/fields.toml` holds the field constants, the filter outlet's
//! current, the bubbler, the water change and the water-quality score. Material names are resolved against a
//! [`MaterialTable`]; [`Ecology::builtin_for`] drops entries naming
//! materials a custom table lacks, while [`Ecology::builtin`] requires all
//! of them (a test guards the embedded files).
//!
//! A cell's `state` holds its age in ticks for decay and emit, or the
//! amount drawn from a buffer, or a plant cell's distance from where its
//! part started (a `[[grow]]` count), so a material may use only one of
//! these, and floating materials (whose state is their float timer) and
//! rigid ones (whose state is their body id, D17) none. Reactions may involve rigid
//! cells: their conversions go through the body bookkeeping.

use std::sync::Arc;

use serde::Deserialize;
use thiserror::Error;

use crate::field::{FIELD_DT, FIELD_SCALE, FieldKind, HEATER_TARGET_RANGE, MAX_DIFFUSION};
use crate::material::{MaterialId, MaterialTable, MovementClass};
use crate::world::TICKS_PER_SECOND;

mod variety;

pub use variety::{AlgaeLook, AlgaeStyle};
pub(crate) use variety::{
    Conditions, HOST_FRONT_GLASS, HOST_HARDSCAPE, HOST_REAR_GLASS, HOST_SUBSTRATE, Variety, Verdict,
};

/// Longest decay time, in seconds (ages are `u16` ticks).
pub const MAX_DECAY_TIME: f32 = 3000.0;
/// Fastest a heater may warm water, in degrees per world second.
const MAX_HEATER_RATE: f32 = 10.0;

const REACTIONS: &str = include_str!("../../../assets/reactions.toml");
const FIELDS: &str = include_str!("../../../assets/fields.toml");

/// Error loading or resolving the ecology files.
#[derive(Debug, Error)]
pub enum EcologyError {
    /// A file didn't parse or didn't match the schema.
    #[error("{file}: {source}")]
    Parse {
        /// Which file.
        file: &'static str,
        /// The parse error.
        #[source]
        source: toml::de::Error,
    },
    /// An entry names a material the table doesn't have.
    #[error("unknown material {0:?}")]
    UnknownMaterial(String),
    /// A value is out of range or the entry doesn't fit the material.
    #[error("{what}: {reason}")]
    Invalid {
        /// The entry, e.g. `decay for "detritus"`.
        what: String,
        /// What is wrong.
        reason: &'static str,
    },
}

/// A field amount added when a rule fires.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseDef {
    field: FieldKind,
    amount: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct WhenDef {
    field: FieldKind,
    below: Option<f32>,
    above: Option<f32>,
}

/// One condition or a list of them (all must hold).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum WhenList {
    One(WhenDef),
    Many(Vec<WhenDef>),
}

impl Default for WhenList {
    fn default() -> Self {
        Self::Many(Vec::new())
    }
}

impl WhenList {
    fn as_slice(&self) -> &[WhenDef] {
        match self {
            Self::One(w) => core::slice::from_ref(w),
            Self::Many(v) => v,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReactionDef {
    a: String,
    b: String,
    into: String,
    b_into: Option<String>,
    p: f32,
    #[serde(default)]
    when: WhenList,
    release: Option<ReleaseDef>,
}

/// A direction a cell can grow in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DirDef {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoostDef {
    field: FieldKind,
    above: f32,
    factor: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GrowDef {
    material: String,
    into: Vec<String>,
    makes: String,
    dirs: Vec<DirDef>,
    p: f32,
    max: Option<u16>,
    #[serde(default)]
    needs: WhenList,
    boost: Option<BoostDef>,
    consume: Option<ReleaseDef>,
    #[serde(default)]
    touching: Vec<String>,
    #[serde(default)]
    alone: bool,
    becomes: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WiltDef {
    material: String,
    into: String,
    p: f32,
    #[serde(default)]
    unless: WhenList,
    #[serde(default)]
    attached: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpawnDef {
    material: String,
    on: Vec<String>,
    rate: f32,
    #[serde(default)]
    when: WhenList,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecayDef {
    material: String,
    after: f32,
    into: String,
    release: Option<ReleaseDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmitDef {
    material: String,
    field: FieldKind,
    rate: f32,
    up_to: Option<f32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BufferDef {
    material: String,
    field: FieldKind,
    level: f32,
    capacity: f32,
    rate: f32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReactionsFile {
    #[serde(default)]
    reaction: Vec<ReactionDef>,
    #[serde(default)]
    decay: Vec<DecayDef>,
    #[serde(default)]
    emit: Vec<EmitDef>,
    #[serde(default)]
    buffer: Vec<BufferDef>,
    #[serde(default)]
    grow: Vec<GrowDef>,
    #[serde(default)]
    wilt: Vec<WiltDef>,
    #[serde(default)]
    spawn: Vec<SpawnDef>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffusingDef {
    diffusion: f32,
    decay: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FullFieldsDef {
    oxygen_equilibrium: f32,
    ambient_temperature: f32,
    diffusion: FullDiffusionDef,
    co2: Option<FullCo2Config>,
    o2: Option<FullO2Config>,
    temperature: Option<FullTemperatureConfig>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FullDiffusionDef {
    ammonia: f32,
    nitrite: f32,
    nitrate: f32,
    o2: f32,
    temperature: f32,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LightDef {
    surface: f32,
    /// Absent in a fields file from before side light: no light from the
    /// sides, the top light alone.
    #[serde(default)]
    side: f32,
    water: f32,
    opaque: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CurrentDef {
    material: String,
    speed: f32,
    reach: u32,
    spread: u32,
    #[serde(default = "default_intake_speed")]
    intake_speed: f32,
    #[serde(default = "default_intake_reach")]
    intake_reach: u32,
    #[serde(default = "default_surface_ripple_speed")]
    surface_ripple_speed: f32,
}

fn default_intake_speed() -> f32 {
    4.0
}

fn default_intake_reach() -> u32 {
    32
}

fn default_surface_ripple_speed() -> f32 {
    1.0
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BubblerDef {
    material: String,
    emits: String,
    rate: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaterChangeDef {
    fraction: f32,
    siphon: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QualityDef {
    nutrient_ok: f32,
    nutrient_bad: f32,
    nutrient_weight: f32,
    pollutants: Vec<String>,
    pollution_bad: f32,
    pollution_weight: f32,
    plant_full: f32,
    plant_bonus: f32,
    #[serde(default = "default_filter_bonus")]
    filter_bonus: f32,
}

fn default_filter_bonus() -> f32 {
    0.15
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FiltrationDef {
    capture: Vec<String>,
    capacity: f32,
    clog_floor: f32,
    maturity_days: f32,
    waste_boost: f32,
}

impl Default for FiltrationDef {
    fn default() -> Self {
        Self {
            capture: Vec::new(),
            capacity: 200.0,
            clog_floor: 0.3,
            maturity_days: 7.0,
            waste_boost: 2.0,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AlgaeDef {
    substrate: Vec<String>,
    hardscape: Vec<String>,
    nutrient: f32,
    light: f32,
    seed_rate: f32,
    creep_rate: f32,
    growth_rate: f32,
    die_back_rate: f32,
    co2_boost: f32,
    #[serde(default)]
    variety: Vec<variety::VarietyDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldsFile {
    nutrient: DiffusingDef,
    co2: DiffusingDef,
    ecosystem: Option<FullFieldsDef>,
    light: LightDef,
    current: CurrentDef,
    bubbler: BubblerDef,
    water_change: WaterChangeDef,
    quality: QualityDef,
    #[serde(default)]
    filtration: FiltrationDef,
    algae: Option<AlgaeDef>,
}

/// A field amount added when a rule fires.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Release {
    pub field: FieldKind,
    pub amount: f32,
}

/// A field condition: the value at the cell must be below (or above) it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gate {
    pub field: FieldKind,
    pub value: f32,
    pub below: bool,
}

impl Gate {
    /// Whether the condition holds for field value `v`.
    pub fn holds(self, v: f32) -> bool {
        if self.below {
            v < self.value
        } else {
            v > self.value
        }
    }
}

/// Most conditions one rule can have.
pub(crate) const MAX_GATES: usize = 4;

/// Up to [`MAX_GATES`] conditions, all of which must hold.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Gates {
    list: [Option<Gate>; MAX_GATES],
}

impl Gates {
    pub fn iter(&self) -> impl Iterator<Item = Gate> + '_ {
        self.list.iter().flatten().copied()
    }
}

/// A set of material IDs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MaterialSet([u64; 4]);

impl MaterialSet {
    pub fn insert(&mut self, m: MaterialId) {
        self.0[usize::from(m.0 >> 6)] |= 1 << (m.0 & 63);
    }

    pub fn contains(self, m: MaterialId) -> bool {
        self.0[usize::from(m.0 >> 6)] & (1 << (m.0 & 63)) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == [0; 4]
    }
}

/// One `[[reaction]]`, keyed by its `a` material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reaction {
    pub b: MaterialId,
    pub into: MaterialId,
    pub b_into: Option<MaterialId>,
    /// Chance per tick of *not* reacting: `(1 - p)^(1/20)`.
    pub keep_per_tick: f64,
    pub gates: Gates,
    pub release: Option<Release>,
}

/// Grow directions as `(dx, dy)`, in the order a [`Grow`]'s bits use.
pub(crate) const DIRS: [(isize, isize); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

/// One `[[grow]]`, keyed by its `material`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Grow {
    pub into: MaterialSet,
    pub makes: MaterialId,
    /// Bit `k` set: may grow along `DIRS[k]`.
    pub dirs: u8,
    /// Chance per tick of not growing, and the same with the boost.
    pub keep_per_tick: f64,
    pub keep_boosted: f64,
    /// Largest count the new cell may have.
    pub max: u16,
    pub needs: Gates,
    pub boost: Option<Gate>,
    pub consume: Option<Release>,
    /// The new cell must touch one of these (if any are given).
    pub touching: MaterialSet,
    /// The new cell may touch no other cell of `makes`.
    pub alone: bool,
    pub becomes: Option<MaterialId>,
}

/// One `[[wilt]]`, keyed by its `material`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Wilt {
    pub into: MaterialId,
    pub keep_per_tick: f64,
    /// Wilts unless all of these hold.
    pub unless: Gates,
    /// Wilts if it touches none of these (if any are given).
    pub attached: MaterialSet,
}

/// One `[[spawn]]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spawn {
    pub material: MaterialId,
    pub on: MaterialSet,
    /// Attempts per tick per column.
    pub per_column_tick: f64,
    pub when: Gates,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Decay {
    pub after_ticks: u16,
    pub into: MaterialId,
    pub release: Option<Release>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Emit {
    pub field: FieldKind,
    /// Per tick.
    pub rate: f32,
    pub up_to: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Buffer {
    pub field: FieldKind,
    pub level: f32,
    /// State units per field unit: the whole `u16` range is the capacity.
    pub units: f32,
    /// Per tick, in field units.
    pub rate: f32,
}

/// Everything one material does on random ticks.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Behaviour {
    pub reactions: Vec<Reaction>,
    pub decay: Option<Decay>,
    pub emit: Option<Emit>,
    pub buffer: Option<Buffer>,
    pub grows: Vec<Grow>,
    pub wilt: Option<Wilt>,
}

impl Behaviour {
    pub(crate) fn is_living(&self) -> bool {
        !self.reactions.is_empty()
            || self.decay.is_some()
            || self.emit.is_some()
            || self.buffer.is_some()
            || !self.grows.is_empty()
            || self.wilt.is_some()
    }
}

/// The water change (SPEC §2.3): a tray action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterChangeConfig {
    /// Fraction of the water replaced: the nutrient and CO₂ fields lose
    /// this fraction.
    pub fraction: f32,
    pub(crate) siphon: MaterialSet,
}

/// How the water-quality score is worked out (SPEC §2.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QualityConfig {
    /// Mean nutrient level in the water that costs nothing.
    pub nutrient_ok: f32,
    /// Mean nutrient level that costs the whole nutrient weight.
    pub nutrient_bad: f32,
    /// Score lost to excess nutrients, at most.
    pub nutrient_weight: f32,
    /// Pollutant cells per 1000 water cells that cost the whole pollution
    /// weight.
    pub pollution_bad: f32,
    /// Score lost to pollutants, at most.
    pub pollution_weight: f32,
    /// Plant cells per 1000 water cells that earn the whole plant bonus.
    pub plant_full: f32,
    /// Score added by plants, at most.
    pub plant_bonus: f32,
    /// Score added by a mature running filter, at most (DV3).
    pub filter_bonus: f32,
    pub(crate) pollutants: MaterialSet,
}

/// Mechanical and biological filtration settings (D27, DV3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FiltrationConfig {
    /// Suspended materials an intake captures into media load.
    pub(crate) capture: MaterialSet,
    /// Captured cells that fill media load from 0 to 1.
    pub capacity: f32,
    /// Minimum flow fraction at full clog (~0.3).
    pub clog_floor: f32,
    /// Life-days for fresh media to reach 100% maturity.
    pub maturity_days: f32,
    /// Extra pollutant breakdown speed at full biological filtration (`1 + waste_boost`).
    pub waste_boost: f32,
}

/// A diffusing field's constants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Diffusing {
    /// Diffusion constant in cells² per second.
    pub diffusion: f32,
    /// Fraction lost per second.
    pub decay: f32,
}

/// Full-mode settings, with additional fields in `FieldKind::FULL` order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FullFieldsConfig {
    pub diffusion: [f32; FieldKind::FULL.len()],
    /// Initial concentrations and replacement-water values.
    pub replacement: [f32; FieldKind::FULL.len()],
    pub co2: FullCo2Config,
    pub o2: FullO2Config,
    pub temperature: FullTemperatureConfig,
}

/// Full-mode CO₂ sources and sinks (rates per world second).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FullCo2Config {
    pub creature_respiration: f32,
    pub plant_respiration: f32,
    pub photosynthesis: f32,
    pub surface_equilibrium: f32,
    pub surface_outgassing: f32,
    pub agitation_outgassing: f32,
}

/// Full-mode O₂ sources and sinks (rates per world second). The surface
/// and bubblers pull O₂ towards the `oxygen_equilibrium` concentration.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FullO2Config {
    /// Per mm of the creature's body length.
    pub creature_respiration: f32,
    /// Per living plant cell.
    pub plant_respiration: f32,
    /// Per light-facing plant cell at full light and daylight.
    pub photosynthesis: f32,
    /// Per decaying cell of waste, detritus, dead plant matter or food.
    pub decay: f32,
    /// Fraction of the gap to saturation closed per second in calm water.
    pub surface_exchange: f32,
    /// Additional fraction per second per unit of surface agitation.
    pub agitation_exchange: f32,
    /// Fraction of the local gap to saturation closed by each bubble released.
    pub bubble_exchange: f32,
}

/// Full-mode heat exchange and the default heater (rates per world second).
/// The water exchanges heat with the room, at the `ambient_temperature`
/// replacement value, through the surface row and the side and bottom walls.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FullTemperatureConfig {
    /// The target of a new tank's heater, in °C.
    pub heater_target: f32,
    /// Degrees a heater adds per second to each water cell below its target.
    pub heater_rate: f32,
    /// Fraction of the gap to ambient closed per second at the surface.
    pub surface_exchange: f32,
    /// Fraction of the gap to ambient closed per second at each side wall.
    pub wall_exchange: f32,
    /// Fraction of the gap to ambient closed per second at the bottom.
    pub bottom_exchange: f32,
}

/// How light falls through the tank.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightConfig {
    /// Light entering at the top.
    pub surface: f32,
    /// The light level entering each row of field cells at the left and at
    /// the right pane, absolute like `surface` (from 0 to `surface`; 0 is no
    /// side light).
    pub side: f32,
    /// Fraction a field cell of water absorbs.
    pub water: f32,
    /// Fraction a field cell full of opaque cells blocks.
    pub opaque: f32,
}

impl LightConfig {
    /// The fraction of the light that gets through a field cell whose cells
    /// are `opaque` (the mean of their opacities, 0..=1), `watery` (the
    /// fraction that are watery liquid) and carry a `film` of algae (the
    /// mean coat density, 0..=1). The one rule for light going through a
    /// field cell, whichever way it goes.
    #[must_use]
    pub fn clear(&self, opaque: f32, watery: f32, film: f32) -> f32 {
        (1.0 - self.opaque * opaque) * (1.0 - self.water * watery) * (1.0 - FILM_ABSORBS * film)
    }
}

/// The fraction of light a field cell fully coated with algae absorbs.
const FILM_ABSORBS: f32 = 0.5;

/// The filter's 2D current field (directed outlets and intake sinks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurrentConfig {
    /// The legacy outlet material, if the table has it.
    pub material: Option<MaterialId>,
    /// Cells per second at a nozzle (also the cap on combined flow speed).
    pub speed: f32,
    /// Cells over which a jet fades to nothing.
    pub reach: u32,
    /// Field cells per extra field row of width on each side.
    pub spread: u32,
    /// Cells per second drawn towards an intake at its edge.
    pub intake_speed: f32,
    /// Cells over which an intake's pull fades to nothing.
    pub intake_reach: u32,
    /// Minimum current speed (cells/s) at the water surface that triggers
    /// surface ripples and agitation.
    pub surface_ripple_speed: f32,
}

/// The bubbler.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BubblerConfig {
    /// The bubbler material, if the table has it.
    pub material: Option<MaterialId>,
    /// What it releases.
    pub emits: Option<MaterialId>,
    /// Releases per second per exposed top cell.
    pub rate: f32,
}

/// Surface film: where it grows, and its varieties (D28, #369).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AlgaeConfig {
    /// Every material a coat can cover.
    pub surfaces: MaterialSet,
    /// The rigid ones (rock, driftwood); the rest of `surfaces` is substrate.
    pub hardscape: MaterialSet,
    /// Plant competition grows by this fraction per unit of CO₂ in a block.
    pub co2_boost: f32,
    /// In file order.
    pub varieties: Vec<Variety>,
    /// The index in `varieties` plus one, by variety id (0 = none).
    index: [u8; 16],
}

impl AlgaeConfig {
    pub fn variety(&self, id: u8) -> Option<&Variety> {
        let slot = *self.index.get(usize::from(id))?;
        self.varieties.get(usize::from(slot).checked_sub(1)?)
    }

    /// The variety named `name`.
    pub fn by_name(&self, name: &str) -> Option<&Variety> {
        self.varieties.iter().find(|v| v.name == name)
    }

    /// Bits by variety id: those that grow on `host` (a `HOST_*` bit).
    pub fn hosted(&self, host: u8) -> u16 {
        self.varieties
            .iter()
            .filter(|v| v.hosts & host != 0)
            .fold(0, |mask, v| mask | 1 << v.id)
    }

    /// The highest-priority variety among the bits of `mask`; the first in
    /// file order among equals.
    pub fn best(&self, mask: u16) -> Option<&Variety> {
        self.varieties
            .iter()
            .filter(|v| mask & (1 << v.id) != 0)
            .fold(None, |best: Option<&Variety>, v| {
                best.filter(|b| b.priority >= v.priority).or(Some(v))
            })
    }

    /// Bits by variety id: those that grow, and those that only wait, in
    /// `c`.
    pub fn verdicts(&self, c: Conditions) -> (u16, u16) {
        let (mut grow, mut dormant) = (0, 0);
        for v in &self.varieties {
            match v.verdict(c) {
                Verdict::Grow => grow |= 1 << v.id,
                Verdict::Dormant => dormant |= 1 << v.id,
                Verdict::Fade => {}
            }
        }
        (grow, dormant)
    }
}

/// The resolved reaction table, processes, field and device settings for
/// one material table.
#[derive(Clone, Debug, PartialEq)]
pub struct Ecology {
    /// Indexed by material ID.
    pub(crate) behaviour: Vec<Behaviour>,
    /// Nutrient field constants.
    pub nutrient: Diffusing,
    /// CO₂ field constants.
    pub co2: Diffusing,
    pub(crate) full: FullFieldsConfig,
    /// Light settings.
    pub light: LightConfig,
    /// The filter outlet's current.
    pub current: CurrentConfig,
    /// The bubbler.
    pub bubbler: BubblerConfig,
    /// Surface spawns, in file order.
    pub(crate) spawns: Vec<Spawn>,
    /// The water change.
    pub water_change: WaterChangeConfig,
    /// The water-quality score.
    pub quality: QualityConfig,
    /// Mechanical and biological filtration (DV3).
    pub filtration: FiltrationConfig,
    pub(crate) algae: Option<Arc<AlgaeConfig>>,
}

impl Ecology {
    /// The embedded `assets/reactions.toml` and `assets/fields.toml`,
    /// requiring every material they name.
    ///
    /// # Errors
    ///
    /// Returns an error if a file is invalid or names a missing material.
    pub fn builtin(materials: &MaterialTable) -> Result<Self, EcologyError> {
        Self::from_toml(REACTIONS, FIELDS, materials, true)
    }

    /// The embedded files, leaving out entries that name materials
    /// `materials` lacks (for custom test tables).
    ///
    /// # Errors
    ///
    /// Returns an error if an embedded file is invalid (a build defect,
    /// covered by tests).
    pub fn builtin_for(materials: &MaterialTable) -> Result<Self, EcologyError> {
        Self::from_toml(REACTIONS, FIELDS, materials, false)
    }

    /// Parses a reactions file and a fields file against `materials`. With
    /// `strict`, an unknown material name is an error; otherwise its entry
    /// is left out.
    ///
    /// # Errors
    ///
    /// Returns an error if a file doesn't parse, a value is out of range, a
    /// material uses both age and buffer state, or (with `strict`) a name
    /// is unknown.
    #[allow(clippy::too_many_lines)] // one loop per entry kind
    pub fn from_toml(
        reactions: &str,
        fields: &str,
        materials: &MaterialTable,
        strict: bool,
    ) -> Result<Self, EcologyError> {
        let r: ReactionsFile = toml::from_str(reactions).map_err(|source| EcologyError::Parse {
            file: "reactions",
            source,
        })?;
        let f: FieldsFile = toml::from_str(fields).map_err(|source| EcologyError::Parse {
            file: "fields",
            source,
        })?;
        let current = current(&f.current, materials, strict)?;
        let mut eco = Self {
            behaviour: vec![Behaviour::default(); 256],
            nutrient: diffusing("nutrient", f.nutrient)?,
            co2: diffusing("co2", f.co2)?,
            full: full_fields(f.ecosystem, f.nutrient.diffusion, current.speed)?,
            light: light(f.light)?,
            current,
            bubbler: bubbler(&f.bubbler, materials, strict)?,
            spawns: Vec::new(),
            water_change: water_change(&f.water_change, materials, strict)?,
            quality: quality(&f.quality, materials, strict)?,
            filtration: filtration(&f.filtration, materials, strict)?,
            algae: f
                .algae
                .as_ref()
                .map(|d| algae(d, materials, strict).map(Arc::new))
                .transpose()?,
        };
        for (name, d) in [("nutrient", eco.nutrient), ("co2", eco.co2)] {
            if !stable(d.diffusion, eco.current.speed) {
                return Err(invalid(
                    &|| format!("field {name}"),
                    "diffusion and current speed together are too fast to step stably",
                ));
            }
        }
        let resolve = |name: &str| lookup(name, materials, strict);
        for d in &r.reaction {
            let what = || format!("reaction {:?} + {:?}", d.a, d.b);
            check_prob(d.p, &what)?;
            let gates = gates(&d.when, &what)?;
            let release = d.release.map(|x| release(x, &what)).transpose()?;
            let b_into = match &d.b_into {
                Some(n) => match resolve(n)? {
                    Some(id) => Some(id),
                    None => continue,
                },
                None => None,
            };
            let (Some(a), Some(b), Some(into)) =
                (resolve(&d.a)?, resolve(&d.b)?, resolve(&d.into)?)
            else {
                continue;
            };
            eco.behaviour[usize::from(a.0)].reactions.push(Reaction {
                b,
                into,
                b_into,
                keep_per_tick: keep_per_tick(d.p),
                gates,
                release,
            });
        }
        for d in &r.grow {
            let what = || format!("grow for {:?}", d.material);
            let Some(rule) = grow_rule(d, materials, strict, &what)? else {
                continue;
            };
            let Some(m) = resolve(&d.material)? else {
                continue;
            };
            eco.behaviour[usize::from(m.0)].grows.push(rule);
        }
        for d in &r.wilt {
            let what = || format!("wilt for {:?}", d.material);
            check_prob(d.p, &what)?;
            let unless = gates(&d.unless, &what)?;
            let attached = set(&d.attached, materials, strict)?;
            if unless.iter().next().is_none() && attached.is_empty() {
                return Err(invalid(&what, "needs an unless or attached condition"));
            }
            let (Some(m), Some(into)) = (resolve(&d.material)?, resolve(&d.into)?) else {
                continue;
            };
            let slot = &mut eco.behaviour[usize::from(m.0)];
            if slot.wilt.is_some() {
                return Err(invalid(&what, "a material has at most one wilt"));
            }
            slot.wilt = Some(Wilt {
                into,
                keep_per_tick: keep_per_tick(d.p),
                unless,
                attached,
            });
        }
        for d in &r.spawn {
            let what = || format!("spawn of {:?}", d.material);
            // Each attempt scans a column, so keep it to about one column
            // scan per 64 columns per tick.
            if !(d.rate.is_finite() && d.rate > 0.0 && d.rate <= MAX_SPAWN_RATE) {
                return Err(invalid(&what, "rate must be within (0, 20] per second"));
            }
            let when = gates(&d.when, &what)?;
            let on = set(&d.on, materials, strict)?;
            let Some(material) = resolve(&d.material)? else {
                continue;
            };
            eco.spawns.push(Spawn {
                material,
                on,
                per_column_tick: f64::from(d.rate)
                    / f64::from(SPAWN_COLUMNS)
                    / f64::from(TICKS_PER_SECOND),
                when,
            });
        }
        for d in &r.decay {
            let what = || format!("decay for {:?}", d.material);
            if !(d.after.is_finite() && (0.05..=MAX_DECAY_TIME).contains(&d.after)) {
                return Err(invalid(&what, "after must be within 0.05..=3000 seconds"));
            }
            let release = d.release.map(|x| release(x, &what)).transpose()?;
            let (Some(m), Some(into)) = (resolve(&d.material)?, resolve(&d.into)?) else {
                continue;
            };
            let slot = &mut eco.behaviour[usize::from(m.0)];
            if slot.decay.is_some() {
                return Err(invalid(&what, "a material has at most one decay"));
            }
            slot.decay = Some(Decay {
                after_ticks: seconds_to_ticks(d.after),
                into,
                release,
            });
        }
        for d in &r.emit {
            let what = || format!("emit for {:?}", d.material);
            if !(d.rate.is_finite() && d.rate > 0.0) {
                return Err(invalid(&what, "rate must be finite and > 0"));
            }
            let up_to = d.up_to.unwrap_or(f32::INFINITY);
            if up_to.is_nan() || up_to <= 0.0 {
                return Err(invalid(&what, "up_to must be > 0"));
            }
            let Some(m) = resolve(&d.material)? else {
                continue;
            };
            let slot = &mut eco.behaviour[usize::from(m.0)];
            if slot.emit.is_some() {
                return Err(invalid(&what, "a material has at most one emit"));
            }
            slot.emit = Some(Emit {
                field: d.field,
                rate: d.rate / per_second(),
                up_to,
            });
        }
        for d in &r.buffer {
            let what = || format!("buffer for {:?}", d.material);
            let ok = |v: f32| v.is_finite() && v > 0.0;
            if !(ok(d.level) && ok(d.rate) && ok(d.capacity)) {
                return Err(invalid(&what, "level, capacity and rate must be > 0"));
            }
            let Some(m) = resolve(&d.material)? else {
                continue;
            };
            let slot = &mut eco.behaviour[usize::from(m.0)];
            if slot.buffer.is_some() {
                return Err(invalid(&what, "a material has at most one buffer"));
            }
            slot.buffer = Some(Buffer {
                field: d.field,
                level: d.level,
                units: f32::from(u16::MAX) / d.capacity,
                rate: d.rate / per_second(),
            });
        }
        // Materials whose state is a grow count: those that grow, the
        // cells they make and what they become.
        let mut counted = MaterialSet::default();
        for (i, b) in eco.behaviour.iter().enumerate() {
            if !b.grows.is_empty() {
                #[allow(clippy::cast_possible_truncation)] // 256 slots
                counted.insert(MaterialId(i as u8));
            }
            for g in &b.grows {
                counted.insert(g.makes);
                if let Some(m) = g.becomes {
                    counted.insert(m);
                }
            }
        }
        for m in materials.iter() {
            let b = &eco.behaviour[usize::from(m.id.0)];
            let aged = b.decay.is_some() || b.emit.is_some();
            let grows = counted.contains(m.id);
            let what = || format!("material {:?}", m.name);
            if usize::from(aged) + usize::from(b.buffer.is_some()) + usize::from(grows) > 1 {
                return Err(invalid(
                    &what,
                    "can only one of age (decay, emit), buffer or grow",
                ));
            }
            // Their state is the float timer or the body id (D17).
            if (aged || b.buffer.is_some() || grows)
                && matches!(m.class, MovementClass::Floating | MovementClass::Rigid)
            {
                return Err(invalid(
                    &what,
                    "floating and rigid materials can't decay, emit, buffer or grow",
                ));
            }
        }
        Ok(eco)
    }
}

fn per_second() -> f32 {
    #[allow(clippy::cast_precision_loss)] // small constant
    let t = TICKS_PER_SECOND as f32;
    t
}

/// Columns a `[[spawn]]` rate is given per: one chunk's width.
#[allow(clippy::cast_precision_loss)] // small constant
const SPAWN_COLUMNS: f32 = crate::world::CHUNK_SIZE as f32;

/// Largest `[[spawn]]` rate, attempts per second per 64 columns.
const MAX_SPAWN_RATE: f32 = 20.0;

/// Chance per tick of not firing, for a chance `p` per second:
/// `(1 - p)^(1/20)`, by [`nth_root`] so it is the same on every target.
pub(crate) fn keep_per_tick(p: f32) -> f64 {
    nth_root(1.0 - f64::from(p), TICKS_PER_SECOND)
}

/// `a^(1/n)` for `a` in `[0, 1]`, by Newton's method from 1 with plain
/// arithmetic (no `powf`, whose last bit can differ between platforms'
/// maths libraries), so it gives the same bits on every IEEE target.
pub(crate) fn nth_root(a: f64, n: u32) -> f64 {
    if a <= 0.0 {
        return 0.0;
    }
    if a >= 1.0 || n <= 1 {
        return a.min(1.0);
    }
    let nf = f64::from(n);
    let k = u16::try_from(n - 1).unwrap_or(u16::MAX);
    // From above the root the iterates fall monotonically; stop when they
    // no longer do.
    let mut y = 1.0_f64;
    for _ in 0..2000 {
        let next = y - (powu(y, k) * y - a) / (nf * powu(y, k));
        if next >= y {
            break;
        }
        y = next;
    }
    y
}

/// `base^k` by squaring: plain multiplications, so it is the same on every
/// IEEE platform (unlike `powi`).
pub(crate) fn powu(base: f64, mut k: u16) -> f64 {
    let (mut acc, mut b) = (1.0, base);
    while k > 0 {
        if k & 1 == 1 {
            acc *= b;
        }
        b *= b;
        k >>= 1;
    }
    acc
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // validated range
fn seconds_to_ticks(s: f32) -> u16 {
    (f64::from(s) * f64::from(TICKS_PER_SECOND))
        .round()
        .clamp(1.0, f64::from(u16::MAX)) as u16
}

fn invalid(what: &dyn Fn() -> String, reason: &'static str) -> EcologyError {
    EcologyError::Invalid {
        what: what(),
        reason,
    }
}

fn check_prob(p: f32, what: &dyn Fn() -> String) -> Result<(), EcologyError> {
    if p.is_finite() && p > 0.0 && p <= 1.0 {
        Ok(())
    } else {
        Err(invalid(what, "p must be within (0, 1]"))
    }
}

fn gates(list: &WhenList, what: &dyn Fn() -> String) -> Result<Gates, EcologyError> {
    let list = list.as_slice();
    if list.len() > MAX_GATES {
        return Err(invalid(what, "at most 4 conditions"));
    }
    let mut out = Gates::default();
    for (slot, w) in out.list.iter_mut().zip(list) {
        *slot = Some(gate(*w, what)?);
    }
    Ok(out)
}

/// Resolves a list of names; unknown names are an error with `strict`,
/// otherwise left out.
fn set(
    names: &[String],
    materials: &MaterialTable,
    strict: bool,
) -> Result<MaterialSet, EcologyError> {
    let mut out = MaterialSet::default();
    for n in names {
        if let Some(id) = lookup(n, materials, strict)? {
            out.insert(id);
        }
    }
    Ok(out)
}

/// A `[[grow]]` entry, or `None` if it names a missing material (lenient).
fn grow_rule(
    d: &GrowDef,
    materials: &MaterialTable,
    strict: bool,
    what: &dyn Fn() -> String,
) -> Result<Option<Grow>, EcologyError> {
    check_prob(d.p, what)?;
    let needs = gates(&d.needs, what)?;
    let consume = d.consume.map(|x| release(x, what)).transpose()?;
    let (boost, factor) = match d.boost {
        None => (None, 1.0),
        Some(b) => {
            if !(b.factor.is_finite() && b.factor >= 1.0 && d.p * b.factor <= 1.0) {
                return Err(invalid(what, "boost factor must be >= 1 and keep p <= 1"));
            }
            let when = WhenDef {
                field: b.field,
                below: None,
                above: Some(b.above),
            };
            (Some(gate(when, what)?), b.factor)
        }
    };
    if d.dirs.is_empty() || d.into.is_empty() {
        return Err(invalid(what, "needs at least one dir and into material"));
    }
    if d.max == Some(0) {
        return Err(invalid(what, "max must be at least 1"));
    }
    let mut dirs = 0u8;
    for dir in &d.dirs {
        dirs |= 1 << (*dir as u8);
    }
    let into = set(&d.into, materials, strict)?;
    let touching = set(&d.touching, materials, strict)?;
    let becomes = match &d.becomes {
        Some(n) => match lookup(n, materials, strict)? {
            Some(id) => Some(id),
            None => return Ok(None),
        },
        None => None,
    };
    let Some(makes) = lookup(&d.makes, materials, strict)? else {
        return Ok(None);
    };
    if into.is_empty() {
        return Ok(None);
    }
    Ok(Some(Grow {
        into,
        makes,
        dirs,
        keep_per_tick: keep_per_tick(d.p),
        keep_boosted: keep_per_tick(d.p * factor),
        max: d.max.unwrap_or(u16::MAX),
        needs,
        boost,
        consume,
        touching,
        alone: d.alone,
        becomes,
    }))
}

fn water_change(
    d: &WaterChangeDef,
    materials: &MaterialTable,
    strict: bool,
) -> Result<WaterChangeConfig, EcologyError> {
    if !(d.fraction.is_finite() && (0.0..=1.0).contains(&d.fraction)) {
        return Err(invalid(
            &|| "water_change".to_owned(),
            "fraction must be within 0..=1",
        ));
    }
    Ok(WaterChangeConfig {
        fraction: d.fraction,
        siphon: set(&d.siphon, materials, strict)?,
    })
}

fn quality(
    d: &QualityDef,
    materials: &MaterialTable,
    strict: bool,
) -> Result<QualityConfig, EcologyError> {
    let what = || "quality".to_owned();
    let pos = |v: f32| v.is_finite() && v > 0.0;
    let unit = |v: f32| v.is_finite() && (0.0..=1.0).contains(&v);
    if !(d.nutrient_ok.is_finite() && d.nutrient_ok >= 0.0 && d.nutrient_bad > d.nutrient_ok) {
        return Err(invalid(&what, "needs 0 <= nutrient_ok < nutrient_bad"));
    }
    if !(pos(d.pollution_bad) && pos(d.plant_full)) {
        return Err(invalid(&what, "pollution_bad and plant_full must be > 0"));
    }
    if !(unit(d.nutrient_weight)
        && unit(d.pollution_weight)
        && unit(d.plant_bonus)
        && unit(d.filter_bonus))
    {
        return Err(invalid(&what, "weights and bonus must be within 0..=1"));
    }
    Ok(QualityConfig {
        nutrient_ok: d.nutrient_ok,
        nutrient_bad: d.nutrient_bad,
        nutrient_weight: d.nutrient_weight,
        pollution_bad: d.pollution_bad,
        pollution_weight: d.pollution_weight,
        plant_full: d.plant_full,
        plant_bonus: d.plant_bonus,
        filter_bonus: d.filter_bonus,
        pollutants: set(&d.pollutants, materials, strict)?,
    })
}

fn algae(
    d: &AlgaeDef,
    materials: &MaterialTable,
    strict: bool,
) -> Result<AlgaeConfig, EcologyError> {
    let what = || "algae".to_owned();
    if ![
        d.nutrient,
        d.light,
        d.seed_rate,
        d.creep_rate,
        d.growth_rate,
        d.die_back_rate,
    ]
    .into_iter()
    .all(|v| v.is_finite() && v > 0.0)
        || d.light > 1.0
    {
        return Err(invalid(
            &what,
            "thresholds and rates must be finite and positive, with light <= 1",
        ));
    }
    if !(d.co2_boost.is_finite() && d.co2_boost >= 0.0) {
        return Err(invalid(&what, "co2_boost must be finite and >= 0"));
    }
    let substrate = set(&d.substrate, materials, strict)?;
    let hardscape = set(&d.hardscape, materials, strict)?;
    let mut surfaces = substrate;
    for m in materials.iter().filter(|m| hardscape.contains(m.id)) {
        if substrate.contains(m.id) {
            return Err(invalid(
                &what,
                "a surface is substrate or hardscape, not both",
            ));
        }
        surfaces.insert(m.id);
    }
    if materials
        .iter()
        .any(|m| surfaces.contains(m.id) && m.class.is_fluid())
    {
        return Err(invalid(&what, "surfaces must be non-fluid"));
    }
    let varieties = variety::resolve(
        &d.variety,
        variety::Defaults {
            nutrient: d.nutrient,
            light: d.light,
            seed_rate: d.seed_rate,
            creep_rate: d.creep_rate,
            growth_rate: d.growth_rate,
            die_back_rate: d.die_back_rate,
        },
    )?;
    let mut index = [0; 16];
    for (i, v) in varieties.iter().enumerate() {
        // At most 15 varieties, each with a distinct id.
        index[usize::from(v.id)] = u8::try_from(i + 1).unwrap_or(u8::MAX);
    }
    Ok(AlgaeConfig {
        surfaces,
        hardscape,
        co2_boost: d.co2_boost,
        varieties,
        index,
    })
}

fn filtration(
    d: &FiltrationDef,
    materials: &MaterialTable,
    strict: bool,
) -> Result<FiltrationConfig, EcologyError> {
    let what = || "filtration".to_owned();
    if !(d.capacity.is_finite() && d.capacity > 0.0) {
        return Err(invalid(&what, "capacity must be > 0"));
    }
    if !(d.clog_floor.is_finite() && d.clog_floor > 0.0 && d.clog_floor <= 1.0) {
        return Err(invalid(&what, "clog_floor must be within (0, 1]"));
    }
    if !(d.maturity_days.is_finite() && d.maturity_days > 0.0) {
        return Err(invalid(&what, "maturity_days must be > 0"));
    }
    if !(d.waste_boost.is_finite() && d.waste_boost >= 0.0) {
        return Err(invalid(&what, "waste_boost must be >= 0"));
    }
    Ok(FiltrationConfig {
        capture: set(&d.capture, materials, strict)?,
        capacity: d.capacity,
        clog_floor: d.clog_floor,
        maturity_days: d.maturity_days,
        waste_boost: d.waste_boost,
    })
}

fn gate(w: WhenDef, what: &dyn Fn() -> String) -> Result<Gate, EcologyError> {
    let (value, below) = match (w.below, w.above) {
        (Some(v), None) => (v, true),
        (None, Some(v)) => (v, false),
        _ => return Err(invalid(what, "when needs exactly one of below and above")),
    };
    if w.field == FieldKind::Light && !below && value > 1.0 {
        return Err(invalid(what, "light never exceeds 1"));
    }
    if !value.is_finite() || value < 0.0 {
        return Err(invalid(what, "when value must be finite and >= 0"));
    }
    Ok(Gate {
        field: w.field,
        value,
        below,
    })
}

fn release(r: ReleaseDef, what: &dyn Fn() -> String) -> Result<Release, EcologyError> {
    if r.field == FieldKind::Light {
        return Err(invalid(what, "light can't be released into"));
    }
    if !(r.amount.is_finite() && r.amount > 0.0) {
        return Err(invalid(what, "release amount must be finite and > 0"));
    }
    Ok(Release {
        field: r.field,
        amount: r.amount,
    })
}

fn diffusing(name: &'static str, d: DiffusingDef) -> Result<Diffusing, EcologyError> {
    let what = || format!("field {name}");
    if !(d.diffusion.is_finite() && (0.0..=MAX_DIFFUSION).contains(&d.diffusion)) {
        return Err(invalid(&what, "diffusion must be within 0..=80 cells²/s"));
    }
    if !(d.decay.is_finite() && (0.0..=1.0).contains(&d.decay)) {
        return Err(invalid(&what, "decay must be within 0..=1 per second"));
    }
    Ok(Diffusing {
        diffusion: d.diffusion,
        decay: d.decay,
    })
}

/// The built-in `[ecosystem]` settings, which older custom files inherit.
fn builtin_ecosystem() -> Result<FullFieldsDef, EcologyError> {
    #[derive(Deserialize)]
    struct BuiltinEcosystem {
        ecosystem: FullFieldsDef,
    }
    toml::from_str::<BuiltinEcosystem>(FIELDS)
        .map_err(|source| EcologyError::Parse {
            file: "fields",
            source,
        })
        .map(|file| file.ecosystem)
}

fn co2_rates(def: Option<FullCo2Config>) -> Result<FullCo2Config, EcologyError> {
    let co2 = match def {
        Some(co2) => co2,
        None => builtin_ecosystem()?
            .co2
            .ok_or_else(|| invalid(&|| "ecosystem.co2".to_owned(), "missing built-in rates"))?,
    };
    for (name, rate) in [
        ("creature_respiration", co2.creature_respiration),
        ("plant_respiration", co2.plant_respiration),
        ("photosynthesis", co2.photosynthesis),
        ("surface_outgassing", co2.surface_outgassing),
        ("agitation_outgassing", co2.agitation_outgassing),
    ] {
        if !(0.0..=1.0).contains(&rate) {
            return Err(invalid(
                &|| format!("ecosystem.co2.{name}"),
                "rate must be within 0..=1 per second",
            ));
        }
    }
    if !co2.surface_equilibrium.is_finite() || co2.surface_equilibrium < 0.0 {
        return Err(invalid(
            &|| "ecosystem.co2.surface_equilibrium".to_owned(),
            "concentration must be finite and >= 0",
        ));
    }
    Ok(co2)
}

fn o2_rates(def: Option<FullO2Config>) -> Result<FullO2Config, EcologyError> {
    let o2 = match def {
        Some(o2) => o2,
        None => builtin_ecosystem()?
            .o2
            .ok_or_else(|| invalid(&|| "ecosystem.o2".to_owned(), "missing built-in rates"))?,
    };
    for (name, rate) in [
        ("creature_respiration", o2.creature_respiration),
        ("plant_respiration", o2.plant_respiration),
        ("photosynthesis", o2.photosynthesis),
        ("decay", o2.decay),
        ("surface_exchange", o2.surface_exchange),
        ("agitation_exchange", o2.agitation_exchange),
        ("bubble_exchange", o2.bubble_exchange),
    ] {
        if !(0.0..=1.0).contains(&rate) {
            return Err(invalid(
                &|| format!("ecosystem.o2.{name}"),
                "rate or fraction must be within 0..=1",
            ));
        }
    }
    Ok(o2)
}

fn temperature_rates(
    def: Option<FullTemperatureConfig>,
) -> Result<FullTemperatureConfig, EcologyError> {
    let t = match def {
        Some(t) => t,
        None => builtin_ecosystem()?.temperature.ok_or_else(|| {
            invalid(
                &|| "ecosystem.temperature".to_owned(),
                "missing built-in rates",
            )
        })?,
    };
    for (name, rate) in [
        ("surface_exchange", t.surface_exchange),
        ("wall_exchange", t.wall_exchange),
        ("bottom_exchange", t.bottom_exchange),
    ] {
        if !(0.0..=1.0).contains(&rate) {
            return Err(invalid(
                &|| format!("ecosystem.temperature.{name}"),
                "fraction must be within 0..=1 per second",
            ));
        }
    }
    if !(0.0..=MAX_HEATER_RATE).contains(&t.heater_rate) {
        return Err(invalid(
            &|| "ecosystem.temperature.heater_rate".to_owned(),
            "rate must be within 0..=10 degrees per second",
        ));
    }
    if !HEATER_TARGET_RANGE.contains(&t.heater_target) {
        return Err(invalid(
            &|| "ecosystem.temperature.heater_target".to_owned(),
            "target must be within 10..=35 °C",
        ));
    }
    Ok(t)
}

fn full_fields(
    def: Option<FullFieldsDef>,
    nutrient_diffusion: f32,
    current_speed: f32,
) -> Result<FullFieldsConfig, EcologyError> {
    let legacy = def.is_none();
    let def = match def {
        Some(def) => def,
        None => builtin_ecosystem()?,
    };
    let diffusion = if legacy {
        // Older custom files already have a stable diffusion/current pair.
        [nutrient_diffusion; FieldKind::FULL.len()]
    } else {
        let d = def.diffusion;
        let diffusion = [d.ammonia, d.nitrite, d.nitrate, d.o2, d.temperature];
        for (kind, d) in FieldKind::FULL.into_iter().zip(diffusion) {
            let what = || format!("field {}", kind.name());
            if !(0.0..=MAX_DIFFUSION).contains(&d) {
                return Err(invalid(&what, "diffusion must be within 0..=80 cells²/s"));
            }
            if !stable(d, current_speed) {
                return Err(invalid(
                    &what,
                    "diffusion and current speed together are too fast to step stably",
                ));
            }
        }
        diffusion
    };
    let replacement = [
        0.0,
        0.0,
        0.0,
        def.oxygen_equilibrium,
        def.ambient_temperature,
    ];
    if !replacement.iter().all(|v| v.is_finite() && *v >= 0.0) {
        return Err(invalid(
            &|| "ecosystem".to_owned(),
            "oxygen equilibrium and ambient temperature must be finite and >= 0",
        ));
    }
    // Custom files predating the carbon cycle or O₂ inherit the built-in rates.
    let co2 = co2_rates(def.co2)?;
    let o2 = o2_rates(def.o2)?;
    let temperature = temperature_rates(def.temperature)?;
    Ok(FullFieldsConfig {
        diffusion,
        replacement,
        co2,
        o2,
        temperature,
    })
}

/// Whether one field step keeps every cell's own weight non-negative: what
/// diffusion (`4·D·dt/h²`) and 2D upwind advection (at most `v·dt/h` per
/// axis, so `2·v·dt/h` across all four faces) take out of a cell must not
/// exceed what it holds.
fn stable(diffusion: f32, speed: f32) -> bool {
    #[allow(clippy::cast_precision_loss)] // FIELD_SCALE is small
    let h = FIELD_SCALE as f32;
    4.0 * diffusion * FIELD_DT / (h * h) + 2.0 * speed * FIELD_DT / h <= 1.0
}

fn light(d: LightDef) -> Result<LightConfig, EcologyError> {
    let unit = |v: f32| v.is_finite() && (0.0..=1.0).contains(&v);
    if !(unit(d.surface) && unit(d.side) && unit(d.water) && unit(d.opaque)) {
        return Err(invalid(
            &|| "field light".to_owned(),
            "values must be within 0..=1",
        ));
    }
    if d.side > d.surface {
        return Err(invalid(
            &|| "field light".to_owned(),
            "side light can't exceed the surface light",
        ));
    }
    Ok(LightConfig {
        surface: d.surface,
        side: d.side,
        water: d.water,
        opaque: d.opaque,
    })
}

fn lookup(
    name: &str,
    materials: &MaterialTable,
    strict: bool,
) -> Result<Option<MaterialId>, EcologyError> {
    match materials.id(name) {
        None if strict => Err(EcologyError::UnknownMaterial(name.to_owned())),
        id => Ok(id),
    }
}

fn current(
    d: &CurrentDef,
    materials: &MaterialTable,
    strict: bool,
) -> Result<CurrentConfig, EcologyError> {
    let what = || "current".to_owned();
    // At most one swap per cell per tick: 20 cells per second.
    if !(d.speed.is_finite() && d.speed > 0.0 && d.speed <= per_second()) {
        return Err(invalid(&what, "speed must be within (0, 20] cells/s"));
    }
    if d.reach == 0 || d.spread == 0 {
        return Err(invalid(&what, "reach and spread must be > 0"));
    }
    if !(d.intake_speed.is_finite() && d.intake_speed >= 0.0 && d.intake_speed <= d.speed) {
        return Err(invalid(
            &what,
            "intake_speed must be within [0, speed] cells/s",
        ));
    }
    if !(d.surface_ripple_speed.is_finite()
        && d.surface_ripple_speed > 0.0
        && d.surface_ripple_speed <= d.speed)
    {
        return Err(invalid(
            &what,
            "surface_ripple_speed must be within (0, speed] cells/s",
        ));
    }
    Ok(CurrentConfig {
        material: lookup(&d.material, materials, strict)?,
        speed: d.speed,
        reach: d.reach,
        spread: d.spread,
        intake_speed: d.intake_speed,
        intake_reach: d.intake_reach,
        surface_ripple_speed: d.surface_ripple_speed,
    })
}

fn bubbler(
    d: &BubblerDef,
    materials: &MaterialTable,
    strict: bool,
) -> Result<BubblerConfig, EcologyError> {
    if !(d.rate.is_finite() && d.rate > 0.0 && d.rate <= per_second()) {
        return Err(invalid(
            &|| "bubbler".to_owned(),
            "rate must be within (0, 20] per second",
        ));
    }
    Ok(BubblerConfig {
        material: lookup(&d.material, materials, strict)?,
        emits: lookup(&d.emits, materials, strict)?,
        rate: d.rate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_files_resolve_against_the_builtin_materials() {
        let t = MaterialTable::builtin().unwrap();
        let eco = Ecology::builtin(&t).unwrap();
        let b = |n: &str| &eco.behaviour[usize::from(t.id(n).unwrap().0)];
        assert!(b("detritus").decay.is_some());
        assert!(b("aquasoil").buffer.is_some());
        assert!(b("root_tab").emit.is_some() && b("root_tab").decay.is_some());
        assert_eq!(b("liquid_fertiliser").reactions.len(), 1);
        assert!(!b("sand").is_living());
        assert_eq!(eco.current.material, t.id("filter_outlet"));
        assert_eq!(eco.bubbler.emits, t.id("air_bubble"));
        assert!(!b("algae").is_living() && !b("stem").is_living());
        assert!(b("dead_plant").decay.is_some());
        assert_eq!(eco.spawns.len(), 0);
        let algae = eco.algae.unwrap();
        assert!(algae.surfaces.contains(t.id("rock").unwrap()));
        assert!(!algae.surfaces.contains(t.id("water").unwrap()));
        assert!(eco.water_change.siphon.contains(t.id("detritus").unwrap()));
        assert!(!eco.water_change.siphon.contains(t.id("sand").unwrap()));
    }

    #[test]
    fn builtin_algae_varieties_say_where_and_when_they_grow() {
        let t = MaterialTable::builtin().unwrap();
        let eco = Ecology::builtin(&t).unwrap();
        let algae = eco.algae.unwrap();
        let id = |name: &str| algae.by_name(name).unwrap().id;
        assert_eq!(
            ["green_film", "diatoms", "green_spot", "green_dust"].map(id),
            [1, 2, 3, 4]
        );
        for stone in ["rock", "dragon_stone", "seiryu_stone", "driftwood"] {
            assert!(algae.hardscape.contains(t.id(stone).unwrap()), "{stone}");
        }
        assert!(!algae.hardscape.contains(t.id("sand").unwrap()));
        assert!(algae.surfaces.contains(t.id("aquasoil").unwrap()));
        // Neither spots nor dust grow on the bed; the film and diatoms do.
        let bed = algae.hosted(HOST_SUBSTRATE);
        assert_eq!(bed, 1 << 1 | 1 << 2);
        assert_eq!(algae.hosted(HOST_HARDSCAPE), 0b11110);
        assert_eq!(algae.hosted(HOST_FRONT_GLASS), 0b11110);
        assert_eq!(algae.hosted(HOST_REAR_GLASS), 0b11110);
        let at = |nutrient, light, co2, maturity| {
            algae.verdicts(Conditions {
                nutrient,
                light,
                co2,
                maturity,
            })
        };
        let bits = |ids: &[u8]| ids.iter().fold(0u16, |m, &i| m | 1 << i);
        // A young tank in dim, rich water, no CO₂: film and diatoms grow.
        // Spots need strong light to start, but don't recede without it.
        assert_eq!(at(1.2, 0.5, 0.0, 0.0), (bits(&[1, 2]), bits(&[3])));
        // The same once its filter has matured: film only.
        assert_eq!(at(1.2, 0.5, 0.0, 1.0), (bits(&[1]), bits(&[3])));
        // Bright and without CO₂: spots and film (and not diatoms).
        assert_eq!(at(1.2, 0.9, 0.0, 0.0), (bits(&[1, 3]), 0));
        // Lean water at middling light, young: film and dust.
        assert_eq!(at(0.8, 0.5, 0.0, 0.0), (bits(&[1, 4]), bits(&[3])));
        // CO₂ rules out spots and dust.
        assert_eq!(at(0.8, 0.9, 1.0, 0.0), (bits(&[1]), 0));
        // Too dark to grow: dormant, not receding.
        assert_eq!(at(1.2, 0.1, 0.0, 0.0), (0, bits(&[1, 2, 3])));
        // Too little nutrient: everything recedes.
        assert_eq!(at(0.5, 0.9, 0.0, 0.0), (0, 0));
        // The priority picks the specialist over the film.
        assert_eq!(algae.best(bits(&[1, 3])).unwrap().name, "green_spot");
        assert_eq!(algae.best(bits(&[1, 2, 4])).unwrap().name, "diatoms");
    }

    #[test]
    fn bad_algae_varieties_are_rejected() {
        let t = MaterialTable::builtin().unwrap();
        let try_fields = |from: &str, to: &str| {
            // Git may check the file out with CRLF line endings (Windows).
            let fields = FIELDS.replace("\r\n", "\n");
            assert!(fields.contains(from), "{from}");
            Ecology::from_toml("", &fields.replacen(from, to, 1), &t, true).map(|_| ())
        };
        for (from, to, why) in [
            ("id = 2\n", "id = 1\n", "a repeated id"),
            ("id = 2\n", "id = 16\n", "an id past 15"),
            ("name = \"diatoms\"", "name = \"Diatoms\"", "a bad name"),
            (
                "hosts = [\"hardscape\", \"front_glass\", \"rear_glass\"]\nlight = { min = 0.68 }",
                "hosts = []\nlight = { min = 0.68 }",
                "no hosts",
            ),
            (
                "\"rear_glass\"]\nresistance = 0",
                "\"moon\"]\nresistance = 0",
                "an unknown host",
            ),
            (
                "resistance = 100",
                "resistance = 101",
                "resistance past 100",
            ),
            ("dark = \"#3f8a2f\"", "dark = \"green\"", "a bad colour"),
            ("strength = 0.95", "strength = 0.0", "no strength"),
            (
                "light = { min = 0.68 }",
                "light = { min = 0.9, max = 0.8 }",
                "an empty range",
            ),
            ("growth_rate = 0.03", "growth_rate = 0.0", "a zero rate"),
        ] {
            assert!(try_fields(from, to).is_err(), "{why}");
        }
        // The same file with no varieties at all.
        let bare = FIELDS.split("[[algae.variety]]").next().unwrap();
        assert!(Ecology::from_toml("", bare, &t, true).is_err());
    }

    #[test]
    fn a_fields_file_without_co2_rates_inherits_the_builtin_ones() {
        let t = MaterialTable::builtin().unwrap();
        let fields = FIELDS.replace("\r\n", "\n");
        let (head, rest) = fields.split_once("\n[ecosystem.co2]\n").unwrap();
        // Leave the O₂ table (and its comment) in place.
        let (_, tail) = rest.split_once("# Full-mode O₂.").unwrap();
        let without = format!("{head}# Full-mode O₂.{tail}");
        assert!(!without.contains("\n[ecosystem.co2]\n"));
        assert!(without.contains("\n[ecosystem.o2]\n"));
        let inherited = Ecology::from_toml("", &without, &t, true).unwrap();
        let builtin = Ecology::builtin(&t).unwrap();
        assert_eq!(inherited.full.co2, builtin.full.co2);
    }

    #[test]
    fn a_fields_file_without_o2_rates_inherits_the_builtin_ones() {
        let t = MaterialTable::builtin().unwrap();
        let fields = FIELDS.replace("\r\n", "\n");
        let (head, rest) = fields.split_once("\n# Full-mode O₂.").unwrap();
        let (_, tail) = rest.split_once("\n# Light is not diffused").unwrap();
        let without = format!("{head}\n# Light is not diffused{tail}");
        assert!(!without.contains("[ecosystem.o2]"));
        assert!(without.contains("\n[ecosystem.co2]\n"));
        let inherited = Ecology::from_toml("", &without, &t, true).unwrap();
        let builtin = Ecology::builtin(&t).unwrap();
        assert_eq!(inherited.full.o2, builtin.full.o2);
    }

    #[test]
    fn out_of_range_o2_rates_are_rejected() {
        let t = MaterialTable::builtin().unwrap();
        let fields = FIELDS.replace("\r\n", "\n");
        for (from, to, key) in [
            ("decay = 0.002", "decay = -0.1", "decay"),
            (
                "surface_exchange = 0.025",
                "surface_exchange = 1.5",
                "surface_exchange",
            ),
            (
                "bubble_exchange = 0.05",
                "bubble_exchange = nan",
                "bubble_exchange",
            ),
        ] {
            assert!(fields.contains(from), "{from}");
            let bad = fields.replacen(from, to, 1);
            let error = Ecology::from_toml("", &bad, &t, true).unwrap_err();
            assert!(
                error.to_string().contains(&format!("ecosystem.o2.{key}")),
                "{to}: {error}"
            );
        }
    }

    #[test]
    fn out_of_range_co2_rates_are_rejected() {
        let t = MaterialTable::builtin().unwrap();
        let fields = FIELDS.replace("\r\n", "\n");
        for (from, to) in [
            ("photosynthesis = 0.003", "photosynthesis = -0.1"),
            (
                "creature_respiration = 0.00035",
                "creature_respiration = 2.0",
            ),
            ("surface_equilibrium = 0.05", "surface_equilibrium = -1.0"),
        ] {
            assert!(fields.contains(from), "{from}");
            let bad = fields.replacen(from, to, 1);
            assert!(Ecology::from_toml("", &bad, &t, true).is_err(), "{to}");
        }
    }

    #[test]
    fn nth_root_matches_powf_and_is_exact_at_the_ends() {
        for a in [0.999_f64, 0.75, 0.5, 0.1, 1e-3, 1e-9] {
            let want = a.powf(1.0 / 20.0);
            let got = nth_root(a, 20);
            assert!((got / want - 1.0).abs() < 1e-14, "{a}: {got} vs {want}");
        }
        assert!(nth_root(0.0, 20).abs() < f64::MIN_POSITIVE);
        assert!((nth_root(1.0, 20) - 1.0).abs() < f64::EPSILON);
        assert!((nth_root(0.3, 1) - 0.3).abs() < f64::EPSILON);
    }

    #[test]
    fn when_takes_one_condition_or_a_list() {
        let t = MaterialTable::builtin().unwrap();
        let eco = Ecology::from_toml(
            "[[reaction]]\na = \"sand\"\nb = \"water\"\ninto = \"sand\"\np = 0.5\n\
             when = [{ field = \"co2\", above = 1.0 }, { field = \"light\", below = 0.5 }]",
            FIELDS,
            &t,
            true,
        )
        .unwrap();
        let r = eco.behaviour[usize::from(t.id("sand").unwrap().0)].reactions[0];
        assert_eq!(r.gates.iter().count(), 2);
    }

    #[test]
    fn rejects_bad_t6_entries() {
        let t = MaterialTable::builtin().unwrap();
        let bad = |reactions: &str| {
            matches!(
                Ecology::from_toml(reactions, FIELDS, &t, true),
                Err(EcologyError::Invalid { .. })
            )
        };
        let grow = |extra: &str| {
            format!(
                "[[grow]]\nmaterial = \"algae\"\ninto = [\"water\"]\nmakes = \"algae\"\np = 0.5\n{extra}"
            )
        };
        assert!(!bad(&grow("dirs = [\"up\"]")));
        assert!(bad(&grow("dirs = []")));
        assert!(bad(&grow("dirs = [\"up\"]\nmax = 0")));
        // A boost may not push p past 1.
        assert!(bad(&grow(
            "dirs = [\"up\"]\nboost = { field = \"co2\", above = 0.1, factor = 3.0 }"
        )));
        // Growing cells' state is their count, so they can't also age.
        assert!(bad(
            "[[grow]]\nmaterial = \"detritus\"\ninto = [\"water\"]\nmakes = \"detritus\"\n\
             dirs = [\"up\"]\np = 0.5\n[[decay]]\nmaterial = \"detritus\"\nafter = 5.0\ninto = \"water\""
        ));
        assert!(bad(
            "[[grow]]\nmaterial = \"algae\"\ninto = [\"water\"]\nmakes = \"driftwood\"\ndirs = [\"up\"]\np = 0.5"
        ));
        assert!(bad(
            "[[wilt]]\nmaterial = \"algae\"\ninto = \"water\"\np = 0.5"
        ));
        assert!(bad(
            "[[spawn]]\nmaterial = \"algae\"\non = [\"sand\"]\nrate = 0.0"
        ));
        assert!(matches!(
            Ecology::from_toml(
                "[[spawn]]\nmaterial = \"algae\"\non = [\"lava\"]\nrate = 1.0",
                FIELDS,
                &t,
                true
            ),
            Err(EcologyError::UnknownMaterial(_))
        ));
    }

    #[test]
    fn rejects_bad_entries() {
        let t = MaterialTable::builtin().unwrap();
        let bad = |reactions: &str| Ecology::from_toml(reactions, FIELDS, &t, true);
        assert!(matches!(
            bad("[[reaction]]\na = \"sand\"\nb = \"water\"\ninto = \"rock\"\np = 1.5"),
            Err(EcologyError::Invalid { .. })
        ));
        assert!(matches!(
            bad("[[decay]]\nmaterial = \"lava\"\nafter = 1.0\ninto = \"rock\""),
            Err(EcologyError::UnknownMaterial(_))
        ));
        assert!(matches!(
            bad("[[decay]]\nmaterial = \"flake_food\"\nafter = 1.0\ninto = \"rock\""),
            Err(EcologyError::Invalid { .. })
        ));
        assert!(matches!(
            bad("[[decay]]\nmaterial = \"driftwood\"\nafter = 1.0\ninto = \"sand\""),
            Err(EcologyError::Invalid { .. })
        ));
        assert!(matches!(
            bad(
                "[[reaction]]\na = \"sand\"\nb = \"water\"\ninto = \"rock\"\np = 0.5\nwhen = { field = \"co2\" }"
            ),
            Err(EcologyError::Invalid { .. })
        ));
        assert!(matches!(bad("nope = 1"), Err(EcologyError::Parse { .. })));
        // Fast diffusion with a fast current would step unstably.
        let fast = FIELDS
            .replace("diffusion = 16.0", "diffusion = 70.0")
            .replace("speed = 10.0", "speed = 20.0");
        assert!(matches!(
            Ecology::from_toml(REACTIONS, &fast, &t, true),
            Err(EcologyError::Invalid { .. })
        ));
        // Lenient loading drops entries for missing materials.
        let eco = Ecology::from_toml(
            "[[decay]]\nmaterial = \"lava\"\nafter = 1.0\ninto = \"rock\"",
            FIELDS,
            &t,
            false,
        )
        .unwrap();
        assert!(eco.behaviour.iter().all(|b| !b.is_living()));
    }
}
