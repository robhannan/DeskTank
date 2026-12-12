//! Deterministic input scripts: timed pours replayed against a world, for
//! `desktank capture`, render tests and determinism tests (SPEC §7).
//!
//! A script is TOML. Every key is optional:
//!
//! ```toml
//! ticks = 200        # ticks to run before the first frame (default 0)
//! frame_every = 2    # ticks between frames when capturing several (default 1)
//!
//! [world]
//! width = 160        # grid size in cells (default 160×90)
//! height = 90
//! water_level = 0.96 # fraction of the height (default 0.96)
//! ecosystem_mode = "full" # "simple" by default
//! starter = true     # lay out the starter scene first (default false)
//! preset = "nature"  # or build a New Tank preset ("nature", "iwagumi", "dutch",
//!                    # "artificial" or "empty"; default: none); not with `starter`
//! layered = true     # with `preset`: lay it out in depth bands (default false)
//! devices = false    # with `preset`: place its starter devices (default true)
//!
//! [[pour]]
//! tick = 0           # first tick to pour on (default 0)
//! repeat = 40        # pour on this many consecutive ticks (default 1)
//! x = 80             # disc centre, in cells from the top left
//! y = 10
//! dx = 1             # move the centre this many cells per repeat (default 0)
//! dy = 0             # and this many rows per repeat (default 0)
//! radius = 3         # disc radius in cells (default 2)
//! material = "sand"  # a material name from assets/materials
//! brush = "pour"     # "pour" fills only fluid cells, "replace" overwrites (default "pour")
//! glued = true       # a rigid material's body is glued in place (default false)
//! # plant = "rotala" # instead of a material: pour this plant species
//!                    # (assets/plants), as its palette slot does
//! # propagule = "seeds" # with `plant`: "seeds", "cuttings", "fragments", "runners" or "buds", one
//!                    # the species lists (default: cuttings if it lists them, else its first);
//!                    # an unknown plant or one it doesn't list fails when the script is parsed
//!
//! [[place]]
//! tick = 0           # tick to place on (default 0)
//! x = 20             # footprint centre, in cells from the top left
//! y = 60
//! device = "bubbler" # "bubbler", "internal_filter", "sponge_filter", "hob_filter", "under_gravel_filter", "under_gravel_panel" or "heater" ("filter_outlet" aliases internal_filter; see `Placeable`)
//! # size = "medium" # Optional: "small", "medium" or "large" for sizeable filters; a heater
//!                   # also has "extra_large" (50, 100, 200 and 300 W; default "medium", 100 W).
//!                   # Other devices ignore it.
//! # target = 26     # Optional, heater only: its thermostat target in °C, 18 to 32 (default 25).
//!
//! [[water_change]]
//! tick = 600         # tick to change the water on (see `World::water_change`)
//!
//! [[creature]]
//! tick = 0           # tick to add them on (default 0)
//! species = "neon_tetra" # a species name from assets/species
//! x = 40             # body centre, in cells from the top left (the nearest free spot)
//! y = 30
//! count = 6          # how many (default 1)
//! dx = 3             # move the centre this many cells per creature (default 0)
//! age_days = 10.0    # age in days of its life (default: just mature); a
//!                    # young one is as grown as a well-fed one would be
//! sex = "female"     # "female" or "male" (default: whichever its species
//!                    # has fewer of, a male on a tie)
//! morph = "blue"     # a colour morph of the species, both alleles (default:
//!                    # the palette's)
//! carrying_days = 20.0 # start a mature female of a livebearing species
//!                    # carrying her young (a berried shrimp, a gravid guppy),
//!                    # with this many days of her gestation left, at most
//!                    # her species' gestation (default: not carrying); an
//!                    # error for anything else
//!
//! [inspect]          # open the inspect card on one creature (`desktank capture` only)
//! tick = 0           # world tick to open it on, before that tick runs (default 0)
//! species = "neon_tetra" # pick the creature by species and `index` ...
//! index = 0          # ... which of that species' creatures, in add order (default 0)
//! # x = 40           # ... or the creature nearest this cell instead (both x and y)
//! # y = 30
//! # device = "heater" # ... or a placed device of this kind (as `[[place]]` names it) and its
//! #                  # `index` among them, in placement order, instead of a creature
//! page = "live"      # "live" (needs and readings) or "species" (default "live")
//! ```
//!
//! Water changes, then placements, then pours, then creatures due on tick `t` are applied just
//! before the world's `t`-th tick (counting from 0), so they show from that tick on. Each
//! `[[pour]]` entry is one stroke: the rigid cells of all its repeats form
//! one body, held still until its last repeat (D17).

use serde::{Deserialize, Deserializer};
use thiserror::Error;

use crate::{
    BodyId, Brush, Creature, CreatureId, DeviceId, DeviceKind, EcosystemMode, FilterSize,
    HEATER_TARGET_RANGE, MaterialTable, NewTankConfig, Placeable, PlantSpeciesTable, Propagule,
    TankPreset, World, WorldConfig, WorldError,
};

/// Most creatures one `[[creature]]` entry may add.
#[allow(clippy::cast_possible_truncation)] // 128
const MAX_COUNT: u32 = crate::MAX_CREATURE_CAP as u32;

/// Error reading or applying a script.
#[derive(Debug, Error)]
pub enum ScriptError {
    /// `frame_every` is zero.
    #[error("frame_every must be at least 1")]
    ZeroFrameEvery,
    /// `[world]` sets both `starter` and a `preset`.
    #[error("[world] can't set both starter and preset")]
    StarterWithPreset,
    /// A `[[place]]` sets a heater target outside 18 to 32 °C.
    #[error("[[place]] target must be within 18..=32 °C")]
    BadHeaterTarget,
    /// A `[[place]]` sets a target on a device that isn't a heater.
    #[error("[[place]] target is for the heater, not {0:?}")]
    TargetWithoutHeater(String),
    /// The TOML didn't parse or has unknown keys.
    #[error("bad script: {0}")]
    Parse(#[from] toml::de::Error),
    /// A pour names a material the table doesn't have.
    #[error("unknown material {0:?}")]
    UnknownMaterial(String),
    /// A placement names a device that doesn't exist.
    #[error("unknown device {0:?}")]
    UnknownDevice(String),
    /// A `[[creature]]` entry names a species the table doesn't have.
    #[error("unknown species {0:?}")]
    UnknownSpecies(String),
    /// A pour names a plant species the table doesn't have.
    #[error("unknown plant species {0:?}")]
    UnknownPlantSpecies(String),
    /// A pour names a propagule its plant species doesn't grow from.
    #[error("plant species {plant:?} doesn't grow from {propagule:?}")]
    BadPropagule {
        /// The plant species name.
        plant: String,
        /// The propagule name.
        propagule: &'static str,
    },
    /// A pour names a propagule but no plant.
    #[error("propagule {0:?} needs a plant")]
    PropaguleWithoutPlant(&'static str),
    /// A `[[creature]]` entry names a morph its species doesn't have.
    #[error("species {species:?} has no morph {morph:?}")]
    UnknownMorph {
        /// The species name.
        species: String,
        /// The morph name.
        morph: String,
    },
    /// A `[[creature]]` entry sets `carrying_days` on something other than a
    /// mature female of a livebearing species, or to less than a tick.
    #[error(
        "species {species:?} can't start carrying young: needs a mature female livebearer and days > 0"
    )]
    CannotCarry {
        /// The species name.
        species: String,
    },
    /// A `[[film]]` entry names an algae variety the tank doesn't have.
    #[error("unknown algae variety {0:?}")]
    UnknownAlgae(String),
    /// A `[[film]]` density outside 1 to 15.
    #[error("film density {0} is not 1 to 15")]
    FilmDensity(u8),
    /// A `[[creature]]` entry asks for more creatures than a tank holds.
    #[error("count {0} is more than a tank holds")]
    TooMany(u32),
    /// The `[inspect]` table names neither a species, a device nor an `x` and `y`, or more than
    /// one of them, or an `index` with `x` and `y`, or only one of `x` and `y`.
    #[error("[inspect] needs either species (and index), device (and index) or both x and y")]
    InspectTarget,
    /// The `[inspect]` table names a device none of which is placed at that index.
    #[error("[inspect] finds no device on tick {tick}")]
    NoDeviceToInspect {
        /// The tick it was to open on.
        tick: u64,
    },
    /// The `[inspect]` table names no creature: none of that species at that index, or the
    /// tank has no creature at all.
    #[error("[inspect] finds no creature on tick {tick}")]
    NoCreatureToInspect {
        /// The tick it was to open on.
        tick: u64,
    },
    /// The world rejected an edit or its configuration.
    #[error(transparent)]
    World(#[from] WorldError),
}

/// A parsed input script.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Script {
    /// Ticks to run before the first frame.
    #[serde(default)]
    pub ticks: u64,
    /// Ticks between frames when capturing several.
    #[serde(default = "one")]
    pub frame_every: u64,
    /// The world to build.
    #[serde(default)]
    pub world: WorldSpec,
    /// Timed pours.
    #[serde(default, rename = "pour")]
    pub pours: Vec<Pour>,
    /// Timed device placements.
    #[serde(default, rename = "place")]
    pub places: Vec<Place>,
    /// Timed water changes.
    #[serde(default, rename = "water_change")]
    pub water_changes: Vec<WaterChange>,
    /// Timed creature additions.
    #[serde(default, rename = "creature")]
    pub creatures: Vec<AddCreatures>,
    /// Timed algae films, for scenes: in play algae only grows by itself.
    #[serde(default, rename = "film")]
    pub films: Vec<Film>,
    /// The creature whose inspect card to show, for `desktank capture`.
    #[serde(default)]
    pub inspect: Option<InspectSpec>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            ticks: 0,
            frame_every: 1,
            world: WorldSpec::default(),
            pours: Vec::new(),
            places: Vec::new(),
            water_changes: Vec::new(),
            creatures: Vec::new(),
            films: Vec::new(),
            inspect: None,
        }
    }
}

/// The `[world]` table.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct WorldSpec {
    /// Width in cells.
    pub width: usize,
    /// Height in cells.
    pub height: usize,
    /// Water level as a fraction of the height.
    pub water_level: f32,
    /// Which ecosystem fields to simulate.
    pub ecosystem_mode: EcosystemMode,
    /// Lay out the host's starter scene before the script runs.
    pub starter: bool,
    /// Build the world from this New Tank preset instead of an empty tank.
    #[serde(deserialize_with = "preset_id")]
    pub preset: Option<TankPreset>,
    /// With `preset`: lay it out in depth bands ([`NewTankConfig::layered`]).
    pub layered: bool,
    /// With `preset`: place its starter devices ([`NewTankConfig::include_devices`]).
    pub devices: bool,
}

/// Reads a preset id (see [`TankPreset::from_id`]); an unknown one is an error.
fn preset_id<'de, D: Deserializer<'de>>(d: D) -> Result<Option<TankPreset>, D::Error> {
    let Some(id) = Option::<String>::deserialize(d)? else {
        return Ok(None);
    };
    TankPreset::from_id(&id).map(Some).ok_or_else(|| {
        let known: Vec<_> = TankPreset::ALL.iter().map(TankPreset::id).collect();
        serde::de::Error::custom(format!(
            "unknown preset {id:?}; expected one of {}",
            known.join(", ")
        ))
    })
}

impl Default for WorldSpec {
    fn default() -> Self {
        Self {
            width: 160,
            height: 90,
            water_level: WorldConfig::default().water_level,
            ecosystem_mode: EcosystemMode::default(),
            starter: false,
            preset: None,
            layered: false,
            devices: true,
        }
    }
}

/// The `[inspect]` table: which creature's inspect card to show, and when.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InspectSpec {
    /// World tick to open the card on (before that tick runs, after the
    /// script's own changes for it).
    #[serde(default)]
    pub tick: u64,
    /// Pick the creature of this species name ...
    #[serde(default)]
    pub species: Option<String>,
    /// ... the `index`th of them, in add order (births come after).
    #[serde(default)]
    pub index: Option<usize>,
    /// Or pick the placed device of this kind (a `[[place]]` device name),
    /// the `index`th of them in placement order, instead of a creature.
    #[serde(default)]
    pub device: Option<String>,
    /// Or pick the creature nearest this column (with `y`).
    #[serde(default)]
    pub x: Option<i64>,
    /// Row for the nearest creature (with `x`).
    #[serde(default)]
    pub y: Option<i64>,
    /// The page the card shows.
    #[serde(default)]
    pub page: InspectPageName,
}

/// An inspect card page as written in a script.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InspectPageName {
    /// What inspect finds now: the needs and readings.
    #[default]
    Live,
    /// The species card.
    Species,
}

impl InspectSpec {
    /// The device this picks in `world`, if the spec names one (`None` for a
    /// creature spec).
    ///
    /// # Errors
    ///
    /// Returns an error if the device kind is unknown, or none is placed at
    /// that index.
    #[must_use]
    pub fn pick_device(&self, world: &World) -> Option<Result<DeviceId, ScriptError>> {
        let name = self.device.as_ref()?;
        let none = || ScriptError::NoDeviceToInspect { tick: self.tick };
        let Some(kind) = DeviceKind::from_name(name) else {
            return Some(Err(ScriptError::UnknownDevice(name.clone())));
        };
        Some(
            world
                .devices()
                .filter(|d| d.kind == kind)
                .nth(self.index.unwrap_or_default())
                .map(|d| d.id)
                .ok_or_else(none),
        )
    }

    /// The creature this picks in `world`.
    ///
    /// # Errors
    ///
    /// Returns an error if the species is unknown, or no creature matches.
    pub fn pick(&self, world: &World) -> Result<CreatureId, ScriptError> {
        let none = || ScriptError::NoCreatureToInspect { tick: self.tick };
        if let Some(name) = &self.species {
            let species = world
                .species()
                .id(name)
                .ok_or_else(|| ScriptError::UnknownSpecies(name.clone()))?;
            return world
                .creatures()
                .iter()
                .filter(|c| c.species() == species)
                .nth(self.index.unwrap_or_default())
                .map(Creature::id)
                .ok_or_else(none);
        }
        #[allow(clippy::cast_precision_loss)] // a cell coordinate
        let (x, y) = (
            self.x.unwrap_or_default() as f32,
            self.y.unwrap_or_default() as f32,
        );
        let dist = |c: &Creature| {
            let (cx, cy) = c.centre();
            (cx - x).hypot(cy - y)
        };
        world
            .creatures()
            .iter()
            .min_by(|a, b| dist(a).total_cmp(&dist(b)))
            .map(Creature::id)
            .ok_or_else(none)
    }
}

/// One `[[pour]]` entry.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pour {
    /// First tick to pour on.
    #[serde(default)]
    pub tick: u64,
    /// Number of consecutive ticks to pour on.
    #[serde(default = "one")]
    pub repeat: u64,
    /// Disc centre column.
    pub x: i64,
    /// Disc centre row.
    pub y: i64,
    /// Column step per repeat.
    #[serde(default)]
    pub dx: i64,
    /// Row step per repeat.
    #[serde(default)]
    pub dy: i64,
    /// Disc radius in cells.
    #[serde(default = "two")]
    pub radius: u32,
    /// Material name (unused when `plant` is set).
    #[serde(default)]
    pub material: String,
    /// Plant species name: pour its seeds, cuttings, fragments or runners instead.
    #[serde(default)]
    pub plant: Option<String>,
    /// With `plant`: the propagule to pour (default: the species').
    #[serde(default)]
    pub propagule: Option<Propagule>,
    /// How the disc treats the cells it covers.
    #[serde(default)]
    pub brush: BrushName,
    /// Glue the body a rigid pour makes.
    #[serde(default)]
    pub glued: bool,
}

/// Where a `[[film]]` goes.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FilmOn {
    /// The substrate and hardscape cells in the rectangle.
    Surface,
    /// The field blocks of the front pane the rectangle touches.
    Front,
    /// The back wall blocks the rectangle touches.
    Back,
    /// The left wall blocks the rectangle touches.
    Left,
    /// The right wall blocks the rectangle touches.
    Right,
}

/// One `[[film]]` entry: a variety's coat at a density, set on every
/// eligible cell or block in a rectangle (the density is clamped to what the
/// surface allows).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Film {
    /// Tick to set it on.
    #[serde(default)]
    pub tick: u64,
    /// The variety's name, as in `assets/fields.toml`.
    pub variety: String,
    /// Where it goes.
    pub on: FilmOn,
    /// The rectangle `[x0, y0, x1, y1]` in cells; `x1` and `y1` are excluded.
    pub rect: [usize; 4],
    /// Density, 1 to 15.
    #[serde(default = "full_density")]
    pub density: u8,
}

fn full_density() -> u8 {
    15
}

/// One `[[place]]` entry.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// Tick to place on.
    #[serde(default)]
    pub tick: u64,
    /// Footprint centre column.
    pub x: i64,
    /// Footprint centre row.
    pub y: i64,
    /// Device: a [`Placeable`] name.
    pub device: String,
    /// Size option for a sizeable filter or heater. Defaults to Medium.
    #[serde(default)]
    pub size: FilterSize,
    /// A heater's thermostat target in °C, within [`HEATER_TARGET_RANGE`];
    /// `None` keeps the default.
    #[serde(default)]
    pub target: Option<f32>,
}

/// One `[[water_change]]` entry.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaterChange {
    /// Tick to change the water on.
    pub tick: u64,
}

/// One `[[creature]]` entry.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddCreatures {
    /// Tick to add them on.
    #[serde(default)]
    pub tick: u64,
    /// Species name.
    pub species: String,
    /// Body centre column of the first.
    pub x: i64,
    /// Body centre row.
    pub y: i64,
    /// How many.
    #[serde(default = "one_u32")]
    pub count: u32,
    /// Column step per creature.
    #[serde(default)]
    pub dx: i64,
    /// Age in days of a creature's life (`None`: just mature).
    #[serde(default)]
    pub age_days: Option<f64>,
    /// Its sex (`None`: whichever its species has fewer of).
    #[serde(default)]
    pub sex: Option<Sex>,
    /// A colour morph name, given both alleles (`None`: the palette's).
    #[serde(default)]
    pub morph: Option<String>,
    /// Days of gestation left for a female that starts out carrying her
    /// young (`None`: not carrying).
    #[serde(default)]
    pub carrying_days: Option<f64>,
}

/// A creature's sex as written in a script.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Sex {
    /// Female.
    Female,
    /// Male.
    Male,
}

/// A brush as written in a script.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BrushName {
    /// [`Brush::Pour`].
    #[default]
    Pour,
    /// [`Brush::Replace`].
    Replace,
}

fn one() -> u64 {
    1
}

fn one_u32() -> u32 {
    1
}

fn two() -> u32 {
    2
}

impl Script {
    /// Parses a script.
    ///
    /// # Errors
    ///
    /// Returns an error if the TOML is malformed, has unknown keys, sets
    /// `frame_every` to zero, a pour names a propagule without a plant, or
    /// a pour names a plant species (or a propagule it doesn't grow from)
    /// the built-in species don't have.
    pub fn parse(source: &str) -> Result<Self, ScriptError> {
        let script: Self = toml::from_str(source)?;
        if script.frame_every == 0 {
            return Err(ScriptError::ZeroFrameEvery);
        }
        if script.world.starter && script.world.preset.is_some() {
            return Err(ScriptError::StarterWithPreset);
        }
        for p in &script.places {
            let Some(target) = p.target else { continue };
            if Placeable::from_name(&p.device) != Some(Placeable::Heater) {
                return Err(ScriptError::TargetWithoutHeater(p.device.clone()));
            }
            if !HEATER_TARGET_RANGE.contains(&target) {
                return Err(ScriptError::BadHeaterTarget);
            }
        }
        if let Some(p) = script
            .places
            .iter()
            .find(|p| Placeable::from_name(&p.device).is_none())
        {
            return Err(ScriptError::UnknownDevice(p.device.clone()));
        }
        if let Some(q) = script
            .pours
            .iter()
            .filter(|p| p.plant.is_none())
            .find_map(|p| p.propagule)
        {
            return Err(ScriptError::PropaguleWithoutPlant(q.name()));
        }
        script.check_plants()?;
        if let Some(c) = script.creatures.iter().find(|c| c.count > MAX_COUNT) {
            return Err(ScriptError::TooMany(c.count));
        }
        if let Some(f) = script.films.iter().find(|f| !(1..=15).contains(&f.density)) {
            return Err(ScriptError::FilmDensity(f.density));
        }
        if let Some(i) = &script.inspect {
            let by_species =
                i.species.is_some() && i.device.is_none() && i.x.is_none() && i.y.is_none();
            let by_device =
                i.device.is_some() && i.species.is_none() && i.x.is_none() && i.y.is_none();
            let by_cell = i.species.is_none()
                && i.device.is_none()
                && i.x.is_some()
                && i.y.is_some()
                && i.index.is_none();
            if !(by_species || by_device || by_cell) {
                return Err(ScriptError::InspectTarget);
            }
        }
        Ok(script)
    }

    /// Checks every plant pour against the built-in species a script's
    /// world has: the species must exist and grow from its propagule, so a
    /// script that couldn't plant what it says fails at parse time, not
    /// part-way through a run.
    fn check_plants(&self) -> Result<(), ScriptError> {
        if self.pours.iter().all(|p| p.plant.is_none()) {
            return Ok(());
        }
        // The same table `World::new` builds; if it can't be built there is
        // nothing to check against, and the run reports it.
        let Ok(species) = MaterialTable::builtin()
            .map_err(|e| e.to_string())
            .and_then(|m| PlantSpeciesTable::builtin_for(&m).map_err(|e| e.to_string()))
        else {
            return Ok(());
        };
        for p in &self.pours {
            let Some(name) = &p.plant else {
                continue;
            };
            let s = species
                .iter()
                .find(|s| s.name == *name)
                .ok_or_else(|| ScriptError::UnknownPlantSpecies(name.clone()))?;
            let propagule = p.propagule.unwrap_or_else(|| s.default_propagule());
            if !s.grows_from(propagule) {
                return Err(ScriptError::BadPropagule {
                    plant: name.clone(),
                    propagule: propagule.name(),
                });
            }
        }
        Ok(())
    }

    /// The grid configuration for `seed`. Use [`Self::build_world`] to
    /// apply the preset and ecosystem mode as well.
    #[must_use]
    pub fn world_config(&self, seed: u64) -> WorldConfig {
        WorldConfig {
            width: self.world.width,
            height: self.world.height,
            seed,
            water_level: self.world.water_level,
        }
    }

    /// The New Tank configuration for `seed`, when `[world]` names a preset.
    #[must_use]
    pub fn new_tank_config(&self, seed: u64) -> Option<NewTankConfig> {
        self.world.preset.map(|preset| NewTankConfig {
            world: self.world_config(seed),
            preset,
            layered: self.world.layered,
            include_devices: self.world.devices,
            ..NewTankConfig::default()
        })
    }

    /// Builds the script's world for `seed`: its preset's tank when `[world]`
    /// names one, else an empty tank of the configured size. The `starter`
    /// scene is the host's to lay out.
    ///
    /// # Errors
    ///
    /// Returns an error if the size or water level is out of range.
    pub fn build_world(&self, seed: u64) -> Result<World, ScriptError> {
        let mut world = if let Some(config) = self.new_tank_config(seed) {
            config.build()?
        } else {
            let materials =
                MaterialTable::builtin().map_err(|e| WorldError::Materials(e.to_string()))?;
            World::new(self.world_config(seed), materials)?
        };
        world.set_ecosystem_mode(self.world.ecosystem_mode);
        Ok(world)
    }

    /// A player that replays this script against one world.
    #[must_use]
    pub fn player(&self) -> Player<'_> {
        Player {
            script: self,
            bodies: vec![None; self.pours.len()],
        }
    }

    /// Ticks the world from its current tick up to `until`, applying pours
    /// on the way (with a fresh [`Player`]).
    ///
    /// # Errors
    ///
    /// Returns an error if a pour names an unknown material.
    pub fn run(&self, world: &mut World, until: u64) -> Result<(), ScriptError> {
        self.player().run(world, until)
    }
}

/// Replays a [`Script`] against one world, remembering the body each rigid
/// pour is filling.
#[derive(Clone, Debug)]
pub struct Player<'a> {
    script: &'a Script,
    bodies: Vec<Option<BodyId>>,
}

/// Places a `[[place]]`'s device; a heater takes its target too.
fn place_device(world: &mut World, p: &Place, device: Placeable) -> Result<(), ScriptError> {
    match (p.target, device.device()) {
        (Some(target), Some(kind)) => {
            if let Some(id) = world.add_device_sized(kind, p.size, p.x, p.y, false)? {
                world.set_heater_target(id, target);
            }
        }
        _ => {
            world.place_sized(device, p.size, p.x, p.y, false)?;
        }
    }
    Ok(())
}

/// Sets a `[[film]]` on every eligible cell or block of its rectangle.
fn place_film(world: &mut World, f: &Film) -> Result<(), ScriptError> {
    let id = world
        .algae_variety(&f.variety)
        .ok_or_else(|| ScriptError::UnknownAlgae(f.variety.clone()))?;
    let [x0, y0, x1, y1] = f.rect;
    let pane = match f.on {
        FilmOn::Surface => None,
        FilmOn::Front => Some(crate::GlassPane::Front),
        FilmOn::Back => Some(crate::GlassPane::Back),
        FilmOn::Left => Some(crate::GlassPane::Left),
        FilmOn::Right => Some(crate::GlassPane::Right),
    };
    if let Some(pane) = pane {
        let scale = crate::field::FIELD_SCALE;
        for fy in y0 / scale..y1.div_ceil(scale) {
            for fx in x0 / scale..x1.div_ceil(scale) {
                world.set_algae_glass(pane, fx, fy, id, f.density);
            }
        }
    } else {
        for y in y0..y1 {
            for x in x0..x1 {
                world.set_algae_variety(x, y, id, f.density);
            }
        }
    }
    Ok(())
}

impl Player<'_> {
    /// Applies the water changes, placements, pours and creatures due on
    /// `tick` (call before the world's tick).
    ///
    /// # Errors
    ///
    /// Returns an error if a pour names an unknown material, a placement an
    /// unknown device or a creature an unknown species, or a creature has
    /// no room (or the tank is full).
    pub fn apply(&mut self, world: &mut World, tick: u64) -> Result<(), ScriptError> {
        for _ in self.script.water_changes.iter().filter(|c| c.tick == tick) {
            world.water_change();
        }
        for p in self.script.places.iter().filter(|p| p.tick == tick) {
            let device = Placeable::from_name(&p.device)
                .ok_or_else(|| ScriptError::UnknownDevice(p.device.clone()))?;
            place_device(world, p, device)?;
        }
        for (p, body) in self.script.pours.iter().zip(&mut self.bodies) {
            let Some(i) = tick.checked_sub(p.tick).filter(|&i| i < p.repeat) else {
                continue;
            };
            let step = i64::try_from(i).unwrap_or(i64::MAX);
            let x = p.x.saturating_add(p.dx.saturating_mul(step));
            let y = p.y.saturating_add(p.dy.saturating_mul(step));
            // Clamped far outside any grid, so `paint`'s clipping maths can't
            // overflow; a disc there misses the grid either way.
            let far = 4 * i64::try_from(crate::MAX_SIDE).unwrap_or(i64::MAX / 8);
            let (x, y) = (x.clamp(-far, far), y.clamp(-far, far));
            if let Some(name) = &p.plant {
                let s = world
                    .plant_species()
                    .iter()
                    .find(|s| s.name == *name)
                    .ok_or_else(|| ScriptError::UnknownPlantSpecies(name.clone()))?;
                let propagule = p.propagule.unwrap_or_else(|| s.default_propagule());
                if !s.grows_from(propagule) {
                    return Err(ScriptError::BadPropagule {
                        plant: name.clone(),
                        propagule: propagule.name(),
                    });
                }
                let species = s.id;
                world.paint_plant(x, y, p.radius, species, propagule)?;
                continue;
            }
            let material = world
                .materials()
                .id(&p.material)
                .ok_or_else(|| ScriptError::UnknownMaterial(p.material.clone()))?;
            let brush = match p.brush {
                BrushName::Pour => Brush::Pour,
                BrushName::Replace => Brush::Replace,
            };
            let (_, joined) = world.paint_into(x, y, p.radius, material, brush, *body)?;
            *body = joined;
            if p.glued
                && let Some(id) = joined
            {
                world.set_anchored(id, true);
            }
        }
        for f in self.script.films.iter().filter(|f| f.tick == tick) {
            place_film(world, f)?;
        }
        for c in self.script.creatures.iter().filter(|c| c.tick == tick) {
            let species = world
                .species()
                .id(&c.species)
                .ok_or_else(|| ScriptError::UnknownSpecies(c.species.clone()))?;
            // Clamped to the longest lifespan, so the cast is exact.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let age = c.age_days.map(|d| {
                (d.clamp(0.0, f64::from(crate::species::MAX_LIFESPAN_DAYS))
                    * f64::from(crate::LIFE_DAY_TICKS))
                .round() as u32
            });
            let alleles = match &c.morph {
                Some(name) => {
                    let m = world
                        .species()
                        .get(species)
                        .and_then(|s| s.morph(name))
                        .ok_or_else(|| ScriptError::UnknownMorph {
                            species: c.species.clone(),
                            morph: name.clone(),
                        })?;
                    Some([m, m])
                }
                None => None,
            };
            let traits = crate::Traits {
                age,
                female: c.sex.map(|s| s == Sex::Female),
                alleles,
            };
            // Clamped to a year of gestation, so the cast is exact.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let carrying = c
                .carrying_days
                .map(|d| (d.clamp(0.0, 365.0) * f64::from(crate::LIFE_DAY_TICKS)).round() as u32);
            for i in 0..i64::from(c.count) {
                let x = c.x.saturating_add(c.dx.saturating_mul(i));
                let id = world.add_creature_with_traits(species, x, c.y, traits)?;
                if let Some(ticks) = carrying
                    && !world.start_carrying(id, ticks)
                {
                    return Err(ScriptError::CannotCarry {
                        species: c.species.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Ticks the world from its current tick up to `until`, applying pours
    /// on the way.
    ///
    /// # Errors
    ///
    /// Returns an error if a pour names an unknown material.
    pub fn run(&mut self, world: &mut World, until: u64) -> Result<(), ScriptError> {
        while world.tick_count() < until {
            self.apply(world, world.tick_count())?;
            world.tick();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MaterialTable;

    const SCRIPT: &str = r#"
        ticks = 60
        [world]
        width = 64
        height = 48
        [[pour]]
        tick = 2
        repeat = 10
        x = 20
        y = 8
        dx = 2
        material = "sand"
    "#;

    fn world(script: &Script, seed: u64) -> World {
        World::new(script.world_config(seed), MaterialTable::builtin().unwrap()).unwrap()
    }

    #[test]
    fn inspect_picks_a_creature_by_species_index_or_nearest_cell() {
        let script = Script::parse(
            r#"
            [world]
            width = 80
            height = 45
            water_level = 1.0
            [[creature]]
            species = "neon_tetra"
            x = 20
            y = 20
            count = 3
            dx = 10
            [inspect]
            species = "neon_tetra"
            index = 2
            "#,
        )
        .unwrap();
        let mut w = world(&script, 7);
        script.run(&mut w, 1).unwrap();
        let ids: Vec<_> = w.creatures().iter().map(Creature::id).collect();
        let spec = script.inspect.as_ref().unwrap();
        assert_eq!(spec.page, InspectPageName::Live);
        assert_eq!(spec.pick(&w).unwrap(), ids[2]);
        let (x, y) = w.creature(ids[1]).unwrap().centre();
        #[allow(clippy::cast_possible_truncation)]
        let near = InspectSpec {
            species: None,
            index: None,
            x: Some(x as i64),
            y: Some(y as i64),
            ..spec.clone()
        };
        assert_eq!(near.pick(&w).unwrap(), ids[1]);
        let past = InspectSpec {
            index: Some(3),
            ..spec.clone()
        };
        assert!(matches!(
            past.pick(&w),
            Err(ScriptError::NoCreatureToInspect { tick: 0 })
        ));
        let unknown = InspectSpec {
            species: Some("unicorn".into()),
            ..spec.clone()
        };
        assert!(matches!(
            unknown.pick(&w),
            Err(ScriptError::UnknownSpecies(_))
        ));
    }

    #[test]
    fn inspect_picks_a_placed_device_by_kind_and_index() {
        let script = Script::parse(
            r#"
            [world]
            width = 160
            height = 160
            [[place]]
            device = "bubbler"
            x = 80
            y = 40
            [[place]]
            device = "heater"
            x = 10
            y = 30
            [[place]]
            device = "heater"
            x = 10
            y = 100
            [inspect]
            device = "heater"
            index = 1
            "#,
        )
        .unwrap();
        let mut w = world(&script, 7);
        script.run(&mut w, 1).unwrap();
        let heaters: Vec<_> = w
            .devices()
            .filter(|d| d.kind == DeviceKind::Heater)
            .map(|d| d.id)
            .collect();
        assert_eq!(heaters.len(), 2);
        let spec = script.inspect.as_ref().unwrap();
        assert_eq!(spec.pick_device(&w).unwrap().unwrap(), heaters[1]);
        let past = InspectSpec {
            index: Some(2),
            ..spec.clone()
        };
        assert!(matches!(
            past.pick_device(&w),
            Some(Err(ScriptError::NoDeviceToInspect { tick: 0 }))
        ));
        let unknown = InspectSpec {
            device: Some("toaster".into()),
            ..spec.clone()
        };
        assert!(matches!(
            unknown.pick_device(&w),
            Some(Err(ScriptError::UnknownDevice(_)))
        ));
        // A creature spec picks no device, and a device spec can't also name
        // a species or a cell.
        let creature = InspectSpec {
            device: None,
            species: Some("neon_tetra".into()),
            ..spec.clone()
        };
        assert!(creature.pick_device(&w).is_none());
        for bad in [
            "[inspect]\ndevice = \"heater\"\nspecies = \"neon_tetra\"",
            "[inspect]\ndevice = \"heater\"\nx = 4\ny = 4",
        ] {
            assert!(
                matches!(Script::parse(bad), Err(ScriptError::InspectTarget)),
                "{bad}"
            );
        }
    }

    #[test]
    fn inspect_needs_one_way_to_pick_and_no_unknown_keys() {
        for bad in [
            "[inspect]",
            "[inspect]\nx = 4",
            "[inspect]\nspecies = \"neon_tetra\"\nx = 4\ny = 4",
            "[inspect]\nx = 4\ny = 4\nindex = 1",
            "[inspect]\nx = 4\ny = 4\nindex = 0",
        ] {
            assert!(
                matches!(Script::parse(bad), Err(ScriptError::InspectTarget)),
                "{bad}"
            );
        }
        for bad in [
            "[inspect]\nspecies = \"neon_tetra\"\nwho = 1",
            "[inspect]\nspecies = \"neon_tetra\"\npage = \"third\"",
        ] {
            assert!(
                matches!(Script::parse(bad), Err(ScriptError::Parse(_))),
                "{bad}"
            );
        }
        let ok = Script::parse("[inspect]\nx = 4\ny = 9\ntick = 5\npage = \"species\"").unwrap();
        let spec = ok.inspect.unwrap();
        assert_eq!((spec.tick, spec.page), (5, InspectPageName::Species));
    }

    #[test]
    fn parses_defaults() {
        let s = Script::parse("").unwrap();
        assert_eq!((s.ticks, s.frame_every), (0, 1));
        assert_eq!((s.world.width, s.world.height), (160, 90));
        let s = Script::parse(SCRIPT).unwrap();
        assert_eq!(s.pours[0].radius, 2);
        assert_eq!(s.pours[0].brush, BrushName::Pour);
    }

    #[test]
    fn films_set_coats_and_glass_of_a_named_variety() {
        let script = Script::parse(
            r#"
            [world]
            width = 32
            height = 32
            water_level = 1.0
            [[pour]]
            x = 16
            y = 24
            radius = 5
            material = "rock"
            brush = "replace"
            glued = true
            [[film]]
            variety = "green_spot"
            on = "surface"
            rect = [0, 0, 32, 32]
            density = 9
            [[film]]
            tick = 1
            variety = "diatoms"
            on = "front"
            rect = [8, 8, 17, 16]
            density = 15
            [[film]]
            tick = 1
            variety = "green_dust"
            on = "left"
            rect = [0, 0, 1, 32]
            density = 6
            "#,
        )
        .unwrap();
        let mut w = world(&script, 1);
        script.run(&mut w, 2).unwrap();
        let (spot, diatoms) = (
            w.algae_variety("green_spot").unwrap(),
            w.algae_variety("diatoms").unwrap(),
        );
        // Only the stone's exposed cells, none on the empty water.
        assert!(w.coated_cells_of(spot) > 5);
        assert_eq!(w.coated_cells(), w.coated_cells_of(spot));
        assert!(w.coat().iter().all(|&v| v == 0 || v == spot << 4 | 9));
        // The front pane's cap applies; the rectangle covers blocks 1..=2.
        let front: Vec<_> = (0..4)
            .map(|fy| {
                (0..4)
                    .map(|fx| w.front_glass_algae()[fy * 4 + fx])
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(front[1], [0, diatoms << 4 | 5, diatoms << 4 | 5, 0]);
        assert_eq!(front[2], [0, 0, 0, 0]);
        assert!(w.side_glass_algae().iter().all(|row| row[1] == 0));
        assert_eq!(w.side_glass_algae()[2][0] & 15, 6);
        // An unknown variety is an error.
        let s = Script::parse("[[film]]\nvariety = \"purple\"\non = \"back\"\nrect = [0, 0, 8, 8]")
            .unwrap();
        assert!(matches!(
            s.run(&mut world(&s, 1), 1),
            Err(ScriptError::UnknownAlgae(_))
        ));
        assert!(
            Script::parse("[[film]]\nvariety = \"diatoms\"\non = \"floor\"\nrect = [0, 0, 1, 1]")
                .is_err()
        );
        for density in [0, 16] {
            let src = format!(
                "[[film]]\nvariety = \"diatoms\"\non = \"back\"\nrect = [0, 0, 8, 8]\ndensity = {density}"
            );
            assert!(
                matches!(Script::parse(&src), Err(ScriptError::FilmDensity(d)) if d == density)
            );
        }
    }

    #[test]
    fn rejects_unknown_keys_and_materials() {
        assert!(Script::parse("tickz = 3").is_err());
        let s = Script::parse("[[pour]]\nx = 1\ny = 1\nmaterial = \"lava\"").unwrap();
        let mut w = world(&s, 1);
        assert!(matches!(
            s.run(&mut w, 1),
            Err(ScriptError::UnknownMaterial(_))
        ));
    }

    #[test]
    fn pours_a_plant_propagule_the_species_lists() {
        let pour = |extra: &str| {
            format!("[[pour]]\nx = 32\ny = 8\nradius = 0\nplant = \"hygrophila\"\n{extra}")
        };
        let s = Script::parse(&pour("propagule = \"seeds\"")).unwrap();
        let mut w = world(&s, 1);
        s.run(&mut w, 1).unwrap();
        let seed = w.materials().id("seed").unwrap();
        assert_eq!(w.material_counts()[usize::from(seed.0)], 1);
        // Without one, cuttings (hygrophila's default).
        let s = Script::parse(&pour("")).unwrap();
        let mut w = world(&s, 1);
        s.run(&mut w, 1).unwrap();
        let cutting = w.materials().id("cutting").unwrap();
        assert_eq!(w.material_counts()[usize::from(cutting.0)], 1);
        // Rotala only grows from cuttings: a script that pours its seeds
        // fails when parsed, as does one pouring an unknown plant.
        assert!(matches!(
            Script::parse("[[pour]]\nx = 32\ny = 8\nplant = \"rotala\"\npropagule = \"seeds\""),
            Err(ScriptError::BadPropagule {
                propagule: "seeds",
                ..
            })
        ));
        assert!(matches!(
            Script::parse("[[pour]]\nx = 32\ny = 8\nplant = \"kelp\""),
            Err(ScriptError::UnknownPlantSpecies(_))
        ));
        // Runners and buds are checked the same way.
        assert!(matches!(
            Script::parse(&pour("propagule = \"buds\"")),
            Err(ScriptError::BadPropagule {
                propagule: "buds",
                ..
            })
        ));
        assert!(Script::parse(&pour("propagule = \"fragments\"")).is_ok());
        // A propagule needs a plant, and a known name.
        assert!(matches!(
            Script::parse("[[pour]]\nx = 1\ny = 1\nmaterial = \"sand\"\npropagule = \"seeds\""),
            Err(ScriptError::PropaguleWithoutPlant("seeds"))
        ));
        assert!(Script::parse(&pour("propagule = \"spores\"")).is_err());
    }

    #[test]
    fn a_female_livebearer_can_start_out_carrying() {
        let carrying = |extra: &str| {
            format!("[[creature]]\nspecies = \"cherry_shrimp\"\nx = 20\ny = 40\n{extra}")
        };
        // Deterministic: the same script gives the same world, berried.
        let s = Script::parse(&carrying("sex = \"female\"\ncarrying_days = 10.0")).unwrap();
        let (mut a, mut b) = (world(&s, 5), world(&s, 5));
        s.run(&mut a, 3).unwrap();
        s.run(&mut b, 3).unwrap();
        assert_eq!(a.state_hash(), b.state_hash());
        let shrimp = &a.creatures()[0];
        assert!(shrimp.female());
        // About ten days left, less the three ticks run.
        let left = i64::from(shrimp.carrying());
        assert!(
            (left - 10 * i64::from(crate::LIFE_DAY_TICKS)).abs() <= 3,
            "{left}"
        );
        // Not carrying without the key.
        let s = Script::parse(&carrying("sex = \"female\"")).unwrap();
        let mut w = world(&s, 5);
        s.run(&mut w, 1).unwrap();
        assert_eq!(w.creatures()[0].carrying(), 0);
        // Only a mature female of a livebearing species.
        for bad in [
            carrying("sex = \"male\"\ncarrying_days = 10.0"),
            carrying("sex = \"female\"\ncarrying_days = 0.0"),
            carrying("sex = \"female\"\nage_days = 1.0\ncarrying_days = 10.0"),
            // Longer than the cherry shrimp's 30-day gestation: a save
            // would reject it.
            carrying("sex = \"female\"\ncarrying_days = 35.0"),
            "[[creature]]\nspecies = \"betta\"\nx = 20\ny = 10\nsex = \"female\"\ncarrying_days = 1.0"
                .to_owned(),
        ] {
            let s = Script::parse(&bad).unwrap();
            let mut w = world(&s, 5);
            assert!(
                matches!(s.run(&mut w, 1), Err(ScriptError::CannotCarry { .. })),
                "{bad}"
            );
        }
    }

    #[test]
    fn replays_deterministically() {
        let s = Script::parse(SCRIPT).unwrap();
        let (mut a, mut b) = (world(&s, 3), world(&s, 3));
        s.run(&mut a, s.ticks).unwrap();
        s.run(&mut b, 20).unwrap();
        s.run(&mut b, s.ticks).unwrap();
        assert_eq!(a.state_hash(), b.state_hash());
        let sand = a.materials().id("sand").unwrap();
        assert!(a.material_counts()[usize::from(sand.0)] > 50);
    }

    #[test]
    fn rejects_zero_frame_every_and_survives_extreme_coordinates() {
        assert!(matches!(
            Script::parse("frame_every = 0"),
            Err(ScriptError::ZeroFrameEvery)
        ));
        assert_eq!(Script::default().frame_every, 1);
        let s = Script::parse(&format!(
            "[[pour]]\nx = {}\ny = {}\nmaterial = \"sand\"\n[[pour]]\nx = {}\ny = 0\ndx = {}\nrepeat = 3\nmaterial = \"sand\"",
            i64::MAX,
            i64::MIN,
            i64::MIN,
            i64::MAX
        ))
        .unwrap();
        let mut w = world(&s, 1);
        s.run(&mut w, 3).unwrap();
    }

    #[test]
    fn places_devices() {
        let s = Script::parse("[[place]]\ntick = 1\nx = 10\ny = 5\ndevice = \"bubbler\"").unwrap();
        let mut w = world(&s, 1);
        let device = w.materials().id("device").unwrap();
        let cells = w.device_kinds().get(crate::DeviceKind::Bubbler).cells;
        s.run(&mut w, 1).unwrap();
        assert_eq!(w.material_counts()[usize::from(device.0)], 0);
        assert_eq!(w.devices().count(), 0);
        s.run(&mut w, 2).unwrap();
        assert_eq!(w.material_counts()[usize::from(device.0)], cells);
        let d = *w.devices().next().unwrap();
        assert_eq!(d.kind, crate::DeviceKind::Bubbler);
        // Rejected up front, not mid-run.
        assert!(matches!(
            Script::parse("[[place]]\ntick = 2\nx = 1\ny = 1\ndevice = \"toaster\""),
            Err(ScriptError::UnknownDevice(_))
        ));
    }

    #[test]
    fn places_a_filter_at_the_named_size() {
        let source = r#"
            [[place]]
            x = 8
            y = 48
            device = "internal_filter"
            size = "large"
        "#;
        let script = Script::parse(source).unwrap();
        let mut w = world(&script, 1);
        script.run(&mut w, 1).unwrap();
        assert_eq!(w.devices().next().unwrap().size, FilterSize::Large);
        assert!(matches!(
            Script::parse(&source.replace("large", "giant")),
            Err(ScriptError::Parse(_))
        ));
    }

    #[test]
    fn changes_the_water() {
        let s = Script::parse(
            "[[pour]]\nx = 30\ny = 40\nradius = 3\nmaterial = \"detritus\"\n[[water_change]]\ntick = 5",
        )
        .unwrap();
        let mut w = world(&s, 1);
        let detritus = w.materials().id("detritus").unwrap();
        s.run(&mut w, 5).unwrap();
        assert!(w.material_counts()[usize::from(detritus.0)] > 0);
        s.run(&mut w, 6).unwrap();
        assert_eq!(w.material_counts()[usize::from(detritus.0)], 0);
    }

    #[test]
    fn adds_creatures() {
        let s = Script::parse(
            "[[creature]]\ntick = 2\nspecies = \"neon_tetra\"\nx = 20\ny = 40\ncount = 3\ndx = 10",
        )
        .unwrap();
        let mut w = world(&s, 1);
        s.run(&mut w, 2).unwrap();
        assert_eq!(w.creatures().len(), 0);
        s.run(&mut w, 3).unwrap();
        assert_eq!(w.creatures().len(), 3);
        let bad = Script::parse("[[creature]]\nspecies = \"shark\"\nx = 1\ny = 40").unwrap();
        assert!(matches!(
            bad.run(&mut world(&bad, 1), 1),
            Err(ScriptError::UnknownSpecies(_))
        ));
        assert!(matches!(
            Script::parse("[[creature]]\nspecies = \"betta\"\nx = 1\ny = 1\ncount = 999"),
            Err(ScriptError::TooMany(999))
        ));
        // Sex and morph (T9 part 2).
        let s = Script::parse(
            "[[creature]]\nspecies = \"cherry_shrimp\"\nx = 20\ny = 40\ncount = 2\ndx = 10\n\
             sex = \"female\"\nmorph = \"blue\"",
        )
        .unwrap();
        let mut w = world(&s, 1);
        s.run(&mut w, 1).unwrap();
        let blue = w
            .species()
            .get(w.creatures()[0].species())
            .unwrap()
            .morph("blue");
        for c in w.creatures() {
            assert!(c.female());
            assert_eq!(Some(w.creature_morph(c)), blue);
        }
        let bad = Script::parse(
            "[[creature]]\nspecies = \"cherry_shrimp\"\nx = 20\ny = 40\nmorph = \"tartan\"",
        )
        .unwrap();
        assert!(matches!(
            bad.run(&mut world(&bad, 1), 1),
            Err(ScriptError::UnknownMorph { .. })
        ));
    }

    #[test]
    fn pours_only_within_their_window() {
        let s = Script::parse(SCRIPT).unwrap();
        let mut w = world(&s, 3);
        s.run(&mut w, 2).unwrap();
        let sand = w.materials().id("sand").unwrap();
        assert_eq!(w.material_counts()[usize::from(sand.0)], 0);
    }
}
