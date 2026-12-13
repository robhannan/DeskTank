//! The cell world: grid, chunk sleep and wake, dirty rectangles, the
//! movement pass, rigid bodies, the edit API and the state hash (SPEC §2.1).

mod bodies;

use core::mem;
use std::collections::{BTreeMap, BTreeSet};

use rand_core::Rng as _;
use rand_pcg::Pcg32;
use thiserror::Error;

use crate::ecology::Ecology;
use crate::grid::{Cell, Rect};
use crate::hash::Fnv64;
use crate::material::{GLUED_VARIANT_BIT, MAX_RUN, MaterialId, MaterialTable, MovementClass};
use crate::palette::PalettePath;

use crate::plants::{PlantSpeciesId, Propagule, plant_variant};
use crate::rng::{chunk_stream, splitmix64};
use crate::species::SpeciesId;
pub use algae::{ALGAE_DENSITY_MASK, GlassPane};
use bodies::Body;
pub use bodies::{BodyId, BodyInfo, DRIFTWOOD_AIR_DROP, DRIFTWOOD_DRY_DIV, DRIFTWOOD_SOAK_EVERY};

mod algae;
mod catch_up;
mod creatures;
mod devices;
mod hardscape;
mod life;
mod persist;
mod plants;
mod weathering;

pub use catch_up::{CatchUp, MAX_CATCH_UP_SECONDS, catch_up_seconds};
use creatures::Creatures;
pub(crate) use creatures::default_band;
pub use creatures::{
    Activity, BAND_REACH, BITE_ENERGY, BREED_CHECK_SECONDS, CONCEIVE_ODDS, CORPSE_SINK, Clutch,
    Corpse, Creature, CreatureCard, CreatureId, DEFAULT_CREATURE_CAP, DEPTH_BANDS, DeathCause,
    ENERGY_RESERVE, LIFE_DAY_SECONDS, LIFE_DAY_TICKS, LIVE_FOOD_BITES, LifeStage, MAX_CLUTCHES,
    MAX_CORPSES, MAX_CREATURE_CAP, MAX_LIVE_FOOD, MAX_NAME_CHARS, MUTATION_PER_MILLE, Need,
    NeedLevel, NeedReading, PINCH, POOR_QUALITY, PREY_ENERGY, Pane, REVERSION_PER_MILLE,
    ROT_AFTER_SECONDS, ROT_EVERY_SECONDS, SETTLE_TICKS, STRESS_LIMIT, STRIKE_ODDS, SurfacePose,
    Traits, UnmetNeed, clean_name, night, pursuit,
};
pub use hardscape::{FULL_MASK, disc_mask, quarter_bit};
use life::Life;
pub use life::{Ecosystem, RANDOM_TICK_BUDGET, RandomTickStats};
use plants::Plants;
pub use plants::{
    COLOUR_PER_SECOND, MAX_PLANTS, MAX_UPDATES_PER_TICK, PEARL_CO2, PEARL_HEALTH, PEARL_LIGHT,
    PEARL_MAX_PER_SECOND, PlantGhost, PlantGhostCell, PlantId, PlantInfo, TINT_STEPS,
    UPDATE_SECONDS, tint_step,
};

/// Side of a square chunk, in cells.
pub const CHUNK_SIZE: usize = 64;
/// Simulation ticks per second of world time (a fixed 1/20 s tick).
pub const TICKS_PER_SECOND: u32 = 20;
/// Slowest life-time multiplier ([`World::set_time_ratio`]).
pub const MIN_TIME_RATIO: f32 = 0.1;
/// Fastest life-time multiplier.
pub const MAX_TIME_RATIO: f32 = 100.0;
/// The default life-time multiplier: life runs at real time.
pub const DEFAULT_TIME_RATIO: f32 = 1.0;
/// Fixed-point scale of the fractional life-tick accumulator: thousandths.
pub(crate) const LIFE_ACCUM_SCALE: u32 = 1000;
/// Ticks without change after which a chunk falls asleep (1 s).
pub const SLEEP_TICKS: u32 = TICKS_PER_SECOND;
/// How far a blocked liquid looks sideways for somewhere to fall, in cells.
/// Sets how level a settled surface is; at most half a chunk, so a change
/// still reaches only direct neighbour chunks.
pub const LEVEL_REACH: usize = 32;
/// Largest grid side, in cells.
pub const MAX_SIDE: usize = 8192;
/// Longest obstruction a loose particle can pass through in another band.
const MAX_POWDER_PLANT_RUN: usize = 8;

/// Parameters for a new world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldConfig {
    /// Width in cells.
    pub width: usize,
    /// Height in cells.
    pub height: usize,
    /// Seed for every random stream.
    pub seed: u64,
    /// Water level as a fraction of the height, from the floor: 1.0 is a
    /// full tank, 0.96 the default (D12). Above it is air.
    pub water_level: f32,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            width: 640,
            height: 360,
            seed: 0,
            water_level: 0.96,
        }
    }
}

/// Error creating or editing a world.
#[derive(Debug, Error, PartialEq)]
pub enum WorldError {
    /// The grid is empty or larger than [`MAX_SIDE`].
    #[error("grid size {width}x{height} is outside 1..=8192 per side")]
    BadSize {
        /// Requested width.
        width: usize,
        /// Requested height.
        height: usize,
    },
    /// The water level isn't within `0.0..=1.0`.
    #[error("water level {0} is outside 0..=1")]
    BadWaterLevel(f32),
    /// The built-in materials are invalid.
    #[error("materials: {0}")]
    Materials(String),
    /// The material table lacks a material the world needs.
    #[error("material table has no {0:?} material")]
    MissingMaterial(&'static str),
    /// Ornament material is only written by whole-prefab placement.
    #[error("ornament material {0:?} requires whole placement")]
    OrnamentMaterial(MaterialId),
    /// The material ID isn't in the table.
    #[error("unknown material id {}", .0.0)]
    UnknownMaterial(MaterialId),
    /// The old algae material is reserved for save migration.
    #[error("algae grows as a surface film")]
    LegacyAlgae,
    /// The built-in reaction table or field settings are invalid.
    #[error("ecology: {0}")]
    Ecology(String),
    /// The built-in species are invalid.
    #[error("species: {0}")]
    Species(String),
    /// The species ID isn't in the table.
    #[error("unknown species id {}", .0.0)]
    UnknownSpecies(SpeciesId),
    /// The built-in device kinds are invalid.
    #[error("devices: {0}")]
    Device(String),
    /// The built-in plant species are invalid.
    #[error("plant species: {0}")]
    PlantSpecies(String),
    /// The plant species ID isn't in the table.
    #[error("unknown plant species id {}", .0.0)]
    UnknownPlantSpecies(PlantSpeciesId),
    /// The plant species doesn't grow from that propagule.
    #[error("plant species {} doesn't grow from {}", .0.0, .1.name())]
    PlantPropagule(PlantSpeciesId, Propagule),
    /// Seeds are poured as powder (`paint_plant`), not placed as a piece.
    #[error("{} are poured, not placed as a piece", .0.name())]
    PouredPropagule(Propagule),
    /// The tank already holds the most creatures it may.
    #[error("the tank is full ({0} creatures)")]
    PopulationCap(usize),
    /// The morph allele isn't one of the species' morphs.
    #[error("species {} has no morph {}", .0.0, .1)]
    UnknownMorph(SpeciesId, u8),
    /// There is no free water near the spot to put a creature in.
    #[error("no room for a creature there")]
    NoRoom,
    /// The cell is outside the grid.
    #[error("cell ({x}, {y}) is outside the grid")]
    OutOfBounds {
        /// Column.
        x: usize,
        /// Row.
        y: usize,
    },
}

/// How a brush treats the cells it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brush {
    /// Overwrite every cell.
    Replace,
    /// Only fill fluid cells (water, air, bubbles): pouring never
    /// overwrites substrate or rock.
    Pour,
}

/// Movement properties looked up per cell, indexed by material ID.
#[derive(Clone, Copy, Debug)]
struct Props {
    class: MovementClass,
    density: f32,
    milli: i64,
    float_density: f32,
    dispersion: u8,
    /// Mean sideways run per row of drop, in 1/256 cells: `256 / tan(repose)`.
    run_k: u32,
    float_ticks: u16,
    pops_into: Option<MaterialId>,
}

#[derive(Clone, Copy)]
enum PowderDepth {
    Substrate(u8),
    Loose(u8),
}

/// Unknown IDs behave as immovable rock.
const UNKNOWN: Props = Props {
    class: MovementClass::Solid,
    density: f32::INFINITY,
    milli: 1_000_000,
    float_density: f32::INFINITY,
    dispersion: 0,
    run_k: 256,
    float_ticks: 0,
    pops_into: None,
};

#[derive(Clone, Copy, Debug)]
struct Chunk {
    bounds: Rect,
    /// Cells to update this tick.
    work: Rect,
    /// Cells to update next tick: changed cells plus their reach.
    work_next: Rect,
    /// Cells that changed during the last tick (for GPU uploads).
    changed: Rect,
    changed_next: Rect,
    idle_ticks: u32,
    awake: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Fall,
    Rise,
}

/// A deterministic falling-sand world.
#[derive(Clone)]
pub struct World {
    width: usize,
    height: usize,
    seed: u64,
    tick: u64,
    /// Low 32 bits of the tick being computed; marks cells already moved.
    stamp: u32,
    surface_row: usize,
    /// Horizontal reach of one cell update: max dispersion or slide run.
    reach_x: usize,
    materials: MaterialTable,
    props: Vec<Props>,
    cells: Vec<Cell>,
    /// Number of substrate cells behind band 0, to skip band sorting on legacy beds.
    banded_substrate: usize,
    /// Front bands for grains whose cell state is in use, such as aquasoil.
    substrate_fronts: BTreeMap<usize, u8>,
    /// Single bands of non-substrate powder and floating food.
    powder_bands: BTreeMap<usize, u8>,
    /// Full grains beneath nearer plant cells. The map allocates only on insertion.
    covered_substrate: BTreeMap<usize, (Cell, u8)>,
    algae: algae::Algae,
    legacy_algae: Option<MaterialId>,
    moved: Vec<u32>,
    chunks_x: usize,
    chunks_y: usize,
    chunks: Vec<Chunk>,
    rngs: Vec<Pcg32>,
    last_change_tick: u64,
    /// Rigid bodies by id (D17).
    bodies: BTreeMap<u16, Body>,
    /// Next body id to try (ids are 1..=65535).
    next_body: u16,
    /// Ornament bodies whose drawn poses can be sampled by the renderer.
    ornament_ids: BTreeSet<u16>,
    /// Active air emitters derived from the saved body table.
    ornament_emitters: BTreeSet<u16>,
    /// Random ticks, devices and fields (T5).
    life: Life,
    /// Species and creatures (T7).
    creatures: Creatures,
    /// Plant species and the plant table (T6b, D18).
    plants: Plants,
    /// Partial sub-cell outlines of rigid cells by index ([`hardscape`]).
    masks: BTreeMap<usize, u16>,
    /// Prefab devices (D27).
    devices: devices::Devices,
    /// Material id of `driftwood`, if present in the material table.
    driftwood: Option<MaterialId>,
    /// Life-time multiplier: creatures, plants and filter media live this
    /// many times faster than real time ([`World::set_time_ratio`]).
    time_ratio: f32,
    /// Thousandths of a life tick carried between world ticks.
    life_accum: u32,
    /// Life ticks the most recent [`World::tick`] advanced.
    life_ticks: u32,
    /// Depth band for new substrate, rigid bodies, ornaments, plants and devices
    /// (see [`World::set_build_band`]). Transient. Built things keep their own band.
    build_band: Option<u8>,
}

impl World {
    /// A tank filled with water up to the configured level and air above.
    /// Every chunk starts asleep.
    ///
    /// # Errors
    ///
    /// Returns an error if the size or water level is out of range, or the
    /// table has no `water` or `air` material.
    #[allow(clippy::too_many_lines)] // validates, builds tables and the grid
    pub fn new(config: WorldConfig, materials: MaterialTable) -> Result<Self, WorldError> {
        let WorldConfig {
            width,
            height,
            seed,
            water_level,
        } = config;
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return Err(WorldError::BadSize { width, height });
        }
        if !(0.0..=1.0).contains(&water_level) {
            return Err(WorldError::BadWaterLevel(water_level));
        }
        let water = materials
            .id("water")
            .ok_or(WorldError::MissingMaterial("water"))?;
        let air = materials
            .id("air")
            .ok_or(WorldError::MissingMaterial("air"))?;

        let mut props = vec![UNKNOWN; 256];
        let mut reach_x = 1;
        for m in materials.iter() {
            let run_k = run_k(m.repose);
            props[usize::from(m.id.0)] = Props {
                class: m.class,
                density: m.density,
                #[allow(clippy::cast_possible_truncation)] // Rounded and bounded before conversion.
                milli: (m.density * 1000.0).round().clamp(1.0, 1_000_000.0) as i64,
                float_density: m.float_density,
                dispersion: m.dispersion,
                run_k,
                float_ticks: float_ticks(m.float_time),
                pops_into: m.pops_into,
            };
            // A powder looks up to ⌈run⌉ cells sideways, a fluid up to
            // LEVEL_REACH.
            let flows = matches!(m.class, MovementClass::Liquid | MovementClass::Buoyant);
            if flows && m.dispersion > 0 {
                reach_x = reach_x.max(LEVEL_REACH);
            }
            reach_x = reach_x.max(run_k.div_ceil(256) as usize);
        }

        let water_rows = water_rows(height, water_level);
        let surface_row = height - water_rows;
        let mut cells = Vec::with_capacity(width * height);
        for y in 0..height {
            let m = if y >= surface_row { water } else { air };
            for x in 0..width {
                cells.push(Cell::new(m, variant(seed, 0, y * width + x)));
            }
        }

        let (chunks_x, chunks_y) = (width.div_ceil(CHUNK_SIZE), height.div_ceil(CHUNK_SIZE));
        let chunks = asleep_chunks(width, height);
        let rngs = (0..chunks.len() as u64)
            .map(|c| chunk_stream(seed, 0, c))
            .collect();
        let ecology =
            Ecology::builtin_for(&materials).map_err(|e| WorldError::Ecology(e.to_string()))?;
        let (creatures, foods) =
            Creatures::builtin(&materials, ecology.algae.as_deref(), water, air)?;
        let plants = Plants::new(&materials)?;
        let devices = devices::Devices::new(&materials)?;
        let life = Life::new(
            &materials,
            ecology,
            (width, height),
            chunks.len(),
            seed,
            &foods,
            &plants.living_materials(),
        );

        let driftwood = materials.id("driftwood");
        let legacy_algae = materials.id("algae");
        let mut world = Self {
            width,
            height,
            seed,
            tick: 0,
            stamp: 0,
            surface_row,
            reach_x,
            materials,
            props,
            cells,
            banded_substrate: 0,
            substrate_fronts: BTreeMap::new(),
            powder_bands: BTreeMap::new(),
            covered_substrate: BTreeMap::new(),
            algae: algae::Algae::new(width, height, chunks.len()),
            legacy_algae,
            moved: vec![0; width * height],
            chunks_x,
            chunks_y,
            chunks,
            rngs,
            last_change_tick: 0,
            bodies: BTreeMap::new(),
            next_body: 1,
            ornament_ids: BTreeSet::new(),
            ornament_emitters: BTreeSet::new(),
            life,
            creatures,
            plants,
            masks: BTreeMap::new(),
            devices,
            driftwood,
            time_ratio: DEFAULT_TIME_RATIO,
            life_accum: 0,
            life_ticks: 1,
            build_band: None,
        };
        world.init_life();
        Ok(world)
    }

    /// Width in cells.
    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }

    /// Height in cells.
    #[must_use]
    pub fn height(&self) -> usize {
        self.height
    }

    /// Ticks simulated so far.
    #[must_use]
    pub fn tick_count(&self) -> u64 {
        self.tick
    }

    /// World time in seconds (ticks / [`TICKS_PER_SECOND`]).
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // exact below 2^53 ticks
    pub fn world_time(&self) -> f64 {
        self.tick as f64 / f64::from(TICKS_PER_SECOND)
    }

    /// The configured top water row: rows at or below it start as water.
    #[must_use]
    pub fn surface_row(&self) -> usize {
        self.surface_row
    }

    /// The material table.
    #[must_use]
    pub fn materials(&self) -> &MaterialTable {
        &self.materials
    }

    /// All cells, row-major from the top-left.
    #[must_use]
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// The cell at `(x, y)`, if inside the grid.
    #[must_use]
    pub fn cell(&self, x: usize, y: usize) -> Option<Cell> {
        (x < self.width && y < self.height).then(|| self.cells[y * self.width + x])
    }

    /// Number of chunks currently awake.
    #[must_use]
    pub fn awake_chunks(&self) -> usize {
        self.chunks.iter().filter(|c| c.awake).count()
    }

    /// Number of chunks.
    #[must_use]
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Rectangles of cells that changed during the last tick, one per chunk
    /// with changes, in chunk order. The renderer uploads only these.
    pub fn dirty_rects(&self) -> impl Iterator<Item = Rect> + '_ {
        self.chunks
            .iter()
            .map(|c| c.changed)
            .filter(|r| !r.is_empty())
    }

    /// The last tick in which any cell changed, counting edits made just
    /// before it (0 if none has).
    #[must_use]
    pub fn last_change_tick(&self) -> u64 {
        self.last_change_tick
    }

    /// Cell count per material ID.
    #[must_use]
    pub fn material_counts(&self) -> Vec<usize> {
        let mut counts = vec![0; 256];
        for c in &self.cells {
            counts[usize::from(c.material.0)] += 1;
        }
        counts
    }

    /// Sets the depth band for new substrate, rigid bodies, ornaments,
    /// plants, devices and food (0 at the front glass, clamped to the tank's depth).
    /// With `None`, substrate spans the full depth, bodies and plants derive
    /// a band from their id and the seed, devices lie at the back glass,
    /// and food gets a band from the seed, tick and cell.
    /// Built objects and substrate keep their bands as they settle. Loose
    /// food can hop to an adjacent band when it has room to fall.
    /// [`crate::tools::Tools::set_active_band`] applies this setting per input
    /// event. Presets and scripts can set and clear it directly.
    pub fn set_build_band(&mut self, band: Option<u8>) {
        self.build_band = band.map(|b| b.min(DEPTH_BANDS - 1));
    }

    /// The band new things are built in, if one is set
    /// ([`World::set_build_band`]).
    #[must_use]
    pub fn build_band(&self) -> Option<u8> {
        self.build_band
    }

    /// The front band of the substrate at grid index `i`. The grain fills
    /// from this band to the back glass. Returns `None` for other materials
    /// or indices outside the grid.
    #[must_use]
    pub fn substrate_front_band(&self, i: usize) -> Option<u8> {
        let cell = self.cells.get(i)?;
        if !self.is_substrate(cell.material) {
            return None;
        }
        if self.life.state_in_use[usize::from(cell.material.0)] {
            return Some(self.substrate_fronts.get(&i).copied().unwrap_or(0));
        }
        // The save loader verifies packed bands fit the tank's depth.
        Some(u8::try_from(cell.state).unwrap_or_default())
    }

    /// The single depth band of the loose particle at grid index `i`, if any.
    #[must_use]
    pub fn powder_band(&self, i: usize) -> Option<u8> {
        if self.powder_bands.is_empty() {
            return None;
        }
        self.powder_bands.get(&i).copied()
    }

    /// The grain and front band behind a plant at grid index `i`, if any.
    #[must_use]
    pub fn covered_substrate(&self, i: usize) -> Option<(Cell, u8)> {
        if self.covered_substrate.is_empty() {
            return None;
        }
        self.covered_substrate.get(&i).copied()
    }

    /// Material IDs of all grains covered by plant cells.
    pub fn covered_substrate_materials(&self) -> impl Iterator<Item = MaterialId> + '_ {
        self.covered_substrate
            .values()
            .map(|(grain, _)| grain.material)
    }

    fn restore_covered_substrate(&mut self, i: usize) -> bool {
        let Some((grain, band)) = self.covered_substrate.remove(&i) else {
            return false;
        };
        self.cells[i] = grain;
        self.mark_banded_substrate(i, band);
        true
    }

    fn is_substrate(&self, material: MaterialId) -> bool {
        self.creatures.loose[usize::from(material.0)]
    }

    fn can_band_powder(&self, material: MaterialId) -> bool {
        matches!(
            self.props[usize::from(material.0)].class,
            MovementClass::Powder | MovementClass::Floating
        ) && !self.is_substrate(material)
    }

    fn poured_band(&self, i: usize) -> u8 {
        self.build_band.unwrap_or_else(|| {
            // Use a different byte of the cell hash from its colour noise.
            cell_hash(self.seed, self.tick, i).to_le_bytes()[1] % DEPTH_BANDS
        })
    }

    /// Replace one cell, discarding its depth metadata.
    fn replace_cell(&mut self, i: usize, cell: Cell) {
        if self.banded_substrate != 0 && self.substrate_front_band(i).is_some_and(|b| b != 0) {
            self.substrate_fronts.remove(&i);
            self.banded_substrate -= 1;
        }
        if !self.powder_bands.is_empty() {
            self.powder_bands.remove(&i);
        }
        self.cells[i] = cell;
    }

    /// Assign the nonzero front band of a newly written, unbanded grain.
    fn mark_banded_substrate(&mut self, i: usize, band: u8) {
        if self.life.state_in_use[usize::from(self.cells[i].material.0)] {
            self.substrate_fronts.insert(i, band);
        } else {
            self.cells[i].state = u16::from(band);
        }
        self.banded_substrate += 1;
    }

    /// A stable 64-bit hash of the size, tick, every cell, the nutrient
    /// and CO₂ fields, any Full ecosystem fields, the algae film, the
    /// creatures, the plant table and the devices.
    #[must_use]
    pub fn state_hash(&self) -> u64 {
        let mut h = Fnv64::new();
        h.write(&(self.width as u64).to_le_bytes());
        h.write(&(self.height as u64).to_le_bytes());
        h.write(&self.tick.to_le_bytes());
        for c in &self.cells {
            let [s0, s1] = c.state.to_le_bytes();
            h.write(&[c.material.0, c.variant, s0, s1]);
        }
        if !self.substrate_fronts.is_empty() {
            h.write(b"substrate");
            for (&i, &band) in &self.substrate_fronts {
                h.write(&(i as u64).to_le_bytes());
                h.write(&[band]);
            }
        }
        if !self.powder_bands.is_empty() {
            h.write(b"loose powder bands");
            for (&i, &band) in &self.powder_bands {
                h.write(&(i as u64).to_le_bytes());
                h.write(&[band]);
            }
        }
        if !self.covered_substrate.is_empty() {
            h.write(b"covered substrate");
            for (&i, &(cell, band)) in &self.covered_substrate {
                let [s0, s1] = cell.state.to_le_bytes();
                h.write(&(i as u64).to_le_bytes());
                h.write(&[cell.material.0, cell.variant, s0, s1, band]);
            }
        }
        self.hash_life(&mut h);
        self.hash_algae(&mut h);
        self.hash_creatures(&mut h);
        self.hash_plants(&mut h);
        self.hash_masks(&mut h);
        self.hash_devices(&mut h);
        self.hash_body_fronts(&mut h);
        // Only a tank off real time hashes its ratio, so others hash as
        // before version 19.
        if self.time_ratio.to_bits() != DEFAULT_TIME_RATIO.to_bits() || self.life_accum != 0 {
            h.write(b"r");
            h.write(&self.time_ratio.to_bits().to_le_bytes());
            h.write(&self.life_accum.to_le_bytes());
        }
        h.finish()
    }

    /// Sets one cell to `material` (fresh state, deterministic colour
    /// noise) and wakes its chunk and any neighbour within reach. A rigid
    /// material makes a new one-cell body; a cell already of that rigid
    /// material is left as it is (in its body). Editing a plant cell that
    /// covers a rear grain removes the plant cell and exposes that grain.
    /// Replacing any occupied cell of an ornament removes the whole ornament.
    ///
    /// # Errors
    ///
    /// Returns an error if the cell is outside the grid or the material is
    /// unknown or reserved for whole-ornament placement.
    pub fn set_cell(&mut self, x: usize, y: usize, material: MaterialId) -> Result<(), WorldError> {
        self.check_edit_material(material)?;
        if x >= self.width || y >= self.height {
            return Err(WorldError::OutOfBounds { x, y });
        }
        let current = self.cells[y * self.width + x].material;
        if current == material && self.props[usize::from(material.0)].class == MovementClass::Rigid
        {
            return Ok(());
        }
        self.write_edit_cell(x, y, material, &mut None);
        Ok(())
    }

    /// Paints a disc of `radius` cells centred on `(cx, cy)`, clipped to the
    /// grid. Returns how many cells changed. Rigid cells it writes form one
    /// new body.
    ///
    /// # Errors
    ///
    /// Returns an error if the material is unknown or reserved for whole placement.
    pub fn paint(
        &mut self,
        cx: i64,
        cy: i64,
        radius: u32,
        material: MaterialId,
        brush: Brush,
    ) -> Result<usize, WorldError> {
        self.paint_into(cx, cy, radius, material, brush, None)
            .map(|(changed, _)| changed)
    }

    /// [`World::paint`] continuing a stroke: rigid cells join `body` if it
    /// still exists and is of `material`, otherwise a new body. Returns how
    /// many cells changed and the body the stroke now pours into (pass it
    /// to the next call; `None` for a material that isn't rigid). Plant
    /// part cells (stem, leaf, root) one call writes form one new plant of
    /// the default species. A body being poured into is held still until two
    /// ticks after the last call, so a stroke can draw a shape before it
    /// drops.
    ///
    /// # Errors
    ///
    /// Returns an error if the material is unknown or reserved for whole placement.
    pub fn paint_into(
        &mut self,
        cx: i64,
        cy: i64,
        radius: u32,
        material: MaterialId,
        brush: Brush,
        body: Option<BodyId>,
    ) -> Result<(usize, Option<BodyId>), WorldError> {
        self.check_edit_material(material)?;
        let rigid = self.props[usize::from(material.0)].class == MovementClass::Rigid;
        let mut body = body.map(|b| b.0).filter(|_| rigid);
        if let Some(id) = body {
            self.hold(id);
        }
        // A radius beyond the grid diagonal covers it all; clamping keeps the
        // i64 maths far from overflow and the loop clipped to the grid.
        #[allow(clippy::cast_possible_wrap)] // MAX_SIDE is small
        let r = i64::from(radius).min(2 * MAX_SIDE as i64);
        #[allow(clippy::cast_possible_wrap)] // sides are at most MAX_SIDE
        let clip = |c: i64, len: usize| {
            let lo = (c - r).max(0);
            let hi = (c + r).min(len as i64 - 1);
            lo..=hi
        };
        // A weathered stone's dab, whose quarters the cells below read.
        let weathered = rigid
            .then(|| {
                let shape = self.materials.get(material).map(|m| m.shape);
                let w =
                    weathering::Weathering::new(shape.unwrap_or_default(), self.seed, material.0);
                w.is_shaped(r).then(|| w.dab(cx, cy, r))
            })
            .flatten();
        let mut changed = 0;
        for y in clip(cy, self.height) {
            for x in clip(cx, self.width) {
                let (dx, dy) = (x - cx, y - cy);
                if dx * dx + dy * dy > r * r + r {
                    continue;
                }
                // The quarters this dab covers of the cell: the brush's disc,
                // weathered for stones with a shape. A cell the weathering
                // trims away entirely isn't made rigid at all.
                let mask = match &weathered {
                    Some(dab) => dab.mask(cx, cy, x, y),
                    None => disc_mask(dx, dy, r),
                };
                let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
                    continue;
                };
                let i = y * self.width + x;
                if rigid && mask == 0 {
                    continue;
                }
                if self.brush_cell(x, y, material, brush, &mut body) {
                    changed += 1;
                    if rigid && self.cells[i].material == material {
                        self.set_mask(i, mask);
                    }
                } else if rigid && self.cells[i].material == material {
                    // Overlapping dabs of a stroke fill in each other's edges.
                    self.add_mask(i, mask);
                }
            }
        }
        if changed > 0 && !self.creatures().is_empty() {
            self.disturb_creatures(cx, cy, radius, material);
        }
        Ok((changed, body.filter(|_| rigid).map(BodyId)))
    }

    /// Fills a rectangle (clipped to the grid). Returns how many cells
    /// changed. Rigid cells it writes form one new body, and plant part
    /// cells one new plant of the default species. Replacing any occupied
    /// ornament cell removes its whole ornament.
    ///
    /// # Errors
    ///
    /// Returns an error if the material is unknown.
    pub fn fill_rect(
        &mut self,
        rect: Rect,
        material: MaterialId,
        brush: Brush,
    ) -> Result<usize, WorldError> {
        self.check_material(material)?;
        let r = rect.intersect(Rect {
            x0: 0,
            y0: 0,
            x1: self.width,
            y1: self.height,
        });
        let mut changed = 0;
        let mut body = None;
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                if self.brush_cell(x, y, material, brush, &mut body) {
                    changed += 1;
                }
            }
        }
        Ok(changed)
    }

    /// The life-time multiplier (1 is real time).
    #[must_use]
    pub fn time_ratio(&self) -> f32 {
        self.time_ratio
    }

    /// Sets the life-time multiplier, clamped to
    /// [`MIN_TIME_RATIO`]..=[`MAX_TIME_RATIO`] (non-finite becomes 1), and
    /// returns the ratio set. It scales how fast creatures age, grow, burn
    /// energy, breed and tire of foul water, how fast plants grow and heal
    /// and how fast filter media mature, in [`World::tick`] and
    /// [`World::catch_up`]; movement and cells run at normal speed. Saved
    /// with the tank.
    pub fn set_time_ratio(&mut self, ratio: f32) -> f32 {
        self.time_ratio = if ratio.is_finite() {
            ratio.clamp(MIN_TIME_RATIO, MAX_TIME_RATIO)
        } else {
            DEFAULT_TIME_RATIO
        };
        self.time_ratio
    }

    /// How many life ticks the most recent [`World::tick`] advanced: 1 at
    /// ratio 1, more or sometimes none otherwise. Hosts advance a
    /// [`crate::DaylightClock`] by this to keep the day in step.
    #[must_use]
    pub fn last_life_ticks(&self) -> u32 {
        self.life_ticks
    }

    /// Thousandths of a life tick per world tick at the current ratio.
    pub(crate) fn life_step(&self) -> u32 {
        // The ratio is at most 100: the rounded value is at most 100_000
        // (the scale, 1000, is exact in f32).
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let step = (self.time_ratio * LIFE_ACCUM_SCALE as f32).round() as u32;
        step
    }

    /// Advances the fractional life-tick accumulator by one world tick.
    fn advance_life_clock(&mut self) {
        let total = self.life_accum + self.life_step();
        self.life_ticks = total / LIFE_ACCUM_SCALE;
        self.life_accum = total % LIFE_ACCUM_SCALE;
    }

    /// Advances the world by one fixed tick (1/20 s of world time).
    pub fn tick(&mut self) {
        self.tick += 1;
        self.advance_life_clock();
        self.plants.pearled_this_tick = false;
        #[allow(clippy::cast_possible_truncation)] // wraps after 2^31 ticks (~3.4 years)
        let stamp = (self.tick as u32).wrapping_mul(2);
        self.stamp = if stamp == 0 { 2 } else { stamp };
        for (i, c) in self.chunks.iter_mut().enumerate() {
            c.work = mem::take(&mut c.work_next);
            if !c.work.is_empty() {
                self.rngs[i] = chunk_stream(self.seed, self.tick, i as u64);
            }
        }
        // Rigid bodies first: whole objects, one cell per tick. Then the
        // plants edits cut or added to, and the floaters, buoyant bodies of
        // plant cells (T6c part 2).
        self.update_bodies();
        self.tidy_plants();
        self.update_rafts();
        // Even ticks sweep rows left to right, odd ticks right to left.
        let rightward = self.tick.is_multiple_of(2);
        if self.banded_substrate == 0 && self.powder_bands.is_empty() {
            self.fall::<false>(rightward);
        } else {
            self.fall::<true>(rightward);
        }
        // Buoyant materials: top-down, so a column rises together.
        for cy in 0..self.chunks_y {
            let band = self.chunks[cy * self.chunks_x].bounds;
            for y in band.y0..band.y1 {
                self.sweep_row::<false>(cy, y, rightward, Pass::Rise);
            }
        }
        // Edits since the last tick are already in `changed_next`.
        let mut any_change = false;
        for c in &mut self.chunks {
            c.changed = mem::take(&mut c.changed_next);
            any_change |= !c.changed.is_empty();
            if c.work_next.is_empty() {
                c.idle_ticks = c.idle_ticks.saturating_add(1);
                if c.idle_ticks >= SLEEP_TICKS {
                    c.awake = false;
                }
            } else {
                c.idle_ticks = 0;
                c.awake = true;
            }
        }
        if any_change {
            self.last_change_tick = self.tick;
        }
        self.after_tick();
        self.update_creatures();
    }

    fn fall<const BANDED: bool>(&mut self, rightward: bool) {
        // Falling materials: bottom-up, so a column falls together.
        for cy in (0..self.chunks_y).rev() {
            let band = self.chunks[cy * self.chunks_x].bounds;
            for y in (band.y0..band.y1).rev() {
                self.sweep_row::<BANDED>(cy, y, rightward, Pass::Fall);
            }
        }
    }

    fn check_material(&self, material: MaterialId) -> Result<(), WorldError> {
        if Some(material) == self.legacy_algae {
            return Err(WorldError::LegacyAlgae);
        }
        self.materials
            .get(material)
            .map(|_| ())
            .ok_or(WorldError::UnknownMaterial(material))
    }

    fn brush_cell(
        &mut self,
        x: usize,
        y: usize,
        material: MaterialId,
        brush: Brush,
        body: &mut Option<u16>,
    ) -> bool {
        let current = self.cells[y * self.width + x].material;
        if current == material
            || (brush == Brush::Pour && !self.props[usize::from(current.0)].class.is_fluid())
        {
            return false;
        }
        self.write_edit_cell(x, y, material, body);
        true
    }

    fn write_edit_cell(
        &mut self,
        x: usize,
        y: usize,
        material: MaterialId,
        group: &mut Option<u16>,
    ) {
        let i = y * self.width + x;
        let old = self.cells[i];
        if self.restore_covered_substrate(i) {
            self.plant_removed(old.state);
            self.write_coat(i, 0);
            self.mark_changed(x, y);
            return;
        }
        self.write_cell(x, y, material, group);
        if let Some(band) = self.build_band
            && band != 0
            && self.is_substrate(material)
        {
            self.mark_banded_substrate(i, band);
        } else {
            self.band_fish_food(i, self.poured_band(i));
        }
    }

    /// Gives the fish food at grid index `i`, if that is what it holds,
    /// depth band `band`.
    pub(super) fn band_fish_food(&mut self, i: usize, band: u8) {
        let material = self.cells[i].material;
        if self.can_band_powder(material)
            && self.materials.get(material).and_then(|m| m.palette) == Some(PalettePath::FISH_FOOD)
        {
            self.powder_bands.insert(i, band);
        }
    }

    /// Writes a fresh cell. Overwriting a body's or a plant's cell marks it
    /// for a split; a rigid cell joins body `group` and a plant part cell
    /// plant `group` (see [`World::paint_into`]). A part cell with no room
    /// for a new plant (the cap) is written as dead plant matter.
    fn write_cell(&mut self, x: usize, y: usize, material: MaterialId, group: &mut Option<u16>) {
        let i = y * self.width + x;
        let old = self.cells[i];
        self.masks.remove(&i);
        let removes_ornament = self.props[usize::from(old.material.0)].class
            == MovementClass::Rigid
            && self.ornament_art(old.material).is_some();
        if self.props[usize::from(old.material.0)].class == MovementClass::Rigid
            && !removes_ornament
        {
            self.body_removed(old.state);
        }
        if self.plants.part(old.material).is_some() {
            self.plant_removed(old.state);
        }
        let mut cell = Cell::new(material, variant(self.seed, self.tick, i));
        let mut powder_band = None;
        if self.props[usize::from(material.0)].class == MovementClass::Rigid {
            if Some(material) == self.driftwood {
                // Fresh driftwood starts dry (wetness 0 in bits 1..7).
                cell.variant = 0;
            } else {
                cell.variant &= !GLUED_VARIANT_BIT;
            }
            let id = self.join_body(group, material);
            cell.state = id;
            if id != 0 && self.body_added(id, i) {
                cell.variant |= GLUED_VARIANT_BIT;
            }
        } else if let Some(part) = self.plants.part(material) {
            match self.join_plant(group, part, i) {
                0 => {
                    if let Some(dead) = self.plants.dead() {
                        cell.material = dead;
                        // A rejected new plant has no id to derive a band from.
                        powder_band =
                            Some(self.plant_band_at(i).unwrap_or_else(|| self.poured_band(i)));
                    }
                }
                id => {
                    cell.state = id;
                    cell.variant = plant_variant(cell.variant, 0);
                }
            }
        }
        self.write_coat(i, 0);
        self.replace_cell(i, cell);
        if let Some(band) = powder_band
            && self.can_band_powder(cell.material)
        {
            self.powder_bands.insert(i, band);
        }
        self.mark_changed(x, y);
        if removes_ornament {
            self.remove_ornament(old.state);
        }
        // A device's cell takes the whole device with it (D27).
        self.device_cell_removed(old.material, old.state);
    }

    fn sweep_row<const BANDED: bool>(&mut self, cy: usize, y: usize, rightward: bool, pass: Pass) {
        for k in 0..self.chunks_x {
            let cx = if rightward { k } else { self.chunks_x - 1 - k };
            let ci = cy * self.chunks_x + cx;
            let w = self.chunks[ci].work;
            if w.is_empty() || y < w.y0 || y >= w.y1 {
                continue;
            }
            if rightward {
                for x in w.x0..w.x1 {
                    self.update_cell::<BANDED>(x, y, ci, pass);
                }
            } else {
                for x in (w.x0..w.x1).rev() {
                    self.update_cell::<BANDED>(x, y, ci, pass);
                }
            }
        }
    }

    fn update_cell<const BANDED: bool>(&mut self, x: usize, y: usize, ci: usize, pass: Pass) {
        let i = y * self.width + x;
        if self.moved[i] == self.stamp {
            return;
        }
        let cell = self.cells[i];
        let p = self.props[usize::from(cell.material.0)];
        match (pass, p.class) {
            (Pass::Fall, MovementClass::Powder) => {
                self.powder::<BANDED>(x, y, ci, p.density, p.run_k);
            }
            (Pass::Fall, MovementClass::Liquid) => {
                self.flow(x, y, ci, p.density, p.dispersion, 1);
            }
            (Pass::Fall, MovementClass::Floating) => self.floating::<BANDED>(x, y, ci, cell, p),
            (Pass::Rise, MovementClass::Buoyant) => {
                if let Some(into) = p.pops_into
                    && self.pops(x, y, into)
                {
                    self.write_coat(i, 0);
                    self.cells[i] = Cell::new(into, cell.variant);
                    self.moved[i] = self.stamp;
                    self.mark_changed(x, y);
                    return;
                }
                // A 2D current deflects a rising bubble: horizontally with
                // probability |vx| / 20, and a downward current can hold its
                // rise for a tick with probability vy / 20. Use the chunk RNG
                // (re-seeded every tick) rather than `life.rng`, which is only
                // re-seeded in `after_tick` and isn't persisted in saves.
                let [vx, vy] = self.current_at_cell(x, y);
                if vx != 0.0 || vy != 0.0 {
                    let mut chance =
                        |p: f64| f64::from(self.rngs[ci].next_u32()) < p * 4_294_967_296.0;
                    let dx =
                        if vx != 0.0 && chance(f64::from(vx.abs()) / f64::from(TICKS_PER_SECOND)) {
                            if vx > 0.0 { 1 } else { -1 }
                        } else {
                            0
                        };
                    let hold = vy > 0.0 && chance(f64::from(vy) / f64::from(TICKS_PER_SECOND));
                    let dy = if hold { 0 } else { -1 };
                    if (dx != 0 || dy != -1)
                        && let Some(j) = self.enterable(x, y, dx, dy, p.density, false)
                    {
                        self.swap(i, j);
                        return;
                    }
                    if hold && dx == 0 {
                        return;
                    }
                }
                self.flow(x, y, ci, p.density, p.dispersion, -1);
            }
            _ => {}
        }
    }

    /// Index of `(x + dx, y + dy)`, if inside the grid.
    #[inline]
    fn at(&self, x: usize, y: usize, dx: isize, dy: isize) -> Option<usize> {
        let nx = x.checked_add_signed(dx)?;
        let ny = y.checked_add_signed(dy)?;
        (nx < self.width && ny < self.height).then_some(ny * self.width + nx)
    }

    /// The index of `(x + dx, y + dy)` if a mover of `density` travelling
    /// down (`falling`) or up can swap into it: it must be a liquid that is
    /// lighter (falling) or heavier (rising). Equal densities never swap.
    ///
    /// A liquid displaced earlier this tick can be entered again, so a
    /// column falls (or rises) together; the displaced liquid can then be
    /// carried more than one cell in a tick, but never acts itself twice.
    #[inline]
    fn enterable(
        &self,
        x: usize,
        y: usize,
        dx: isize,
        dy: isize,
        density: f32,
        falling: bool,
    ) -> Option<usize> {
        let j = self.at(x, y, dx, dy)?;
        self.can_displace(j, density, falling).then_some(j)
    }

    #[inline]
    fn can_displace(&self, j: usize, density: f32, falling: bool) -> bool {
        let p = self.props[usize::from(self.cells[j].material.0)];
        let lighter_way = if falling {
            p.density < density
        } else {
            p.density > density
        };
        p.class.is_displaceable() && lighter_way
    }

    fn swap(&mut self, i: usize, j: usize) {
        if !self.powder_bands.is_empty() {
            // A band belongs to its particle: it moves with the cell, and
            // no stale entry is left for whatever takes the other's place.
            let a = self.powder_bands.remove(&i);
            if let Some(b) = self.powder_bands.remove(&j) {
                self.powder_bands.insert(i, b);
            }
            if let Some(a) = a {
                self.powder_bands.insert(j, a);
            }
        }
        if self.is_rigid(i) || self.is_rigid(j) {
            self.swap_masks(i, j);
        }
        if self.algae.coat[i] != self.algae.coat[j] {
            let old = self.algae.coat[i];
            self.write_coat(i, self.algae.coat[j]);
            self.write_coat(j, old);
        }
        self.cells.swap(i, j);
        self.moved[i] = self.stamp;
        self.moved[j] = self.stamp;
        self.mark_changed(i % self.width, i / self.width);
        self.mark_changed(j % self.width, j / self.width);
    }

    fn swap_substrate(&mut self, i: usize, j: usize) {
        if !self.substrate_fronts.is_empty() {
            let a = self.substrate_fronts.remove(&i);
            if let Some(b) = self.substrate_fronts.remove(&j) {
                self.substrate_fronts.insert(i, b);
            }
            if let Some(a) = a {
                self.substrate_fronts.insert(j, a);
            }
        }
        self.swap(i, j);
        self.creatures.substrate_moved = true;
    }

    /// Random -1 or +1 from the chunk's stream.
    #[inline]
    fn coin(&mut self, ci: usize) -> isize {
        if self.rngs[ci].next_u32() & 1 == 0 {
            -1
        } else {
            1
        }
    }

    /// Where a powder can fall or slide down a diagonal. Sideways clearance
    /// still requires fluid.
    #[inline]
    fn powder_drop<const BANDED: bool>(
        &self,
        x: usize,
        y: usize,
        dx: isize,
        density: f32,
        depth: Option<PowderDepth>,
    ) -> Option<usize> {
        let j = self.at(x, y, dx, 1)?;
        if self.can_displace(j, density, true) {
            return Some(j);
        }
        if !BANDED {
            return None;
        }
        self.powder_drop_through(j, density, depth?)
    }

    fn powder_drop_through(&self, j: usize, density: f32, depth: PowderDepth) -> Option<usize> {
        let band = match depth {
            PowderDepth::Substrate(band) | PowderDepth::Loose(band) => band,
        };
        if self
            .substrate_front_band(j)
            .is_some_and(|front| front > band)
        {
            return Some(j);
        }
        if matches!(depth, PowderDepth::Loose(_)) {
            if self.powder_band(j).is_some_and(|other| other > band) {
                return Some(j);
            }
            return self.powder_drop_past_plants(j, density, band);
        }
        None
    }

    /// Look below a short column of plants in other bands for a liquid
    /// landing cell. A grain covered by a plant can still block the way.
    fn powder_drop_past_plants(&self, mut j: usize, density: f32, band: u8) -> Option<usize> {
        let mut plant = None;
        for _ in 0..MAX_POWDER_PLANT_RUN {
            if self
                .plant_band_with(j, &mut plant)
                .is_none_or(|b| b == band)
                || self
                    .covered_substrate(j)
                    .is_some_and(|(_, front)| front <= band)
            {
                return None;
            }
            j += self.width;
            let p = self.props[usize::from(self.cells.get(j)?.material.0)];
            if p.class.is_displaceable() {
                return (p.density < density).then_some(j);
            }
        }
        None
    }

    /// Powder: fall; else slide down a diagonal (random order); else, if
    /// this row's repose run is longer than one cell, step sideways towards
    /// a free cell up to `run` cells away on the row below.
    fn powder<const BANDED: bool>(
        &mut self,
        x: usize,
        y: usize,
        ci: usize,
        density: f32,
        run_k: u32,
    ) {
        let i = y * self.width + x;
        let directly_below = self.at(x, y, 0, 1);
        if let Some(j) = directly_below
            && self.can_displace(j, density, true)
        {
            self.swap_powder::<BANDED>(i, j);
            return;
        }
        let depth = if BANDED {
            self.substrate_front_band(i)
                .map(PowderDepth::Substrate)
                .or_else(|| self.powder_band(i).map(PowderDepth::Loose))
        } else {
            None
        };
        if let Some((j, depth)) = directly_below.zip(depth)
            && let Some(j) = self.powder_drop_through(j, density, depth)
        {
            self.swap_powder::<BANDED>(i, j);
            return;
        }
        let first = self.coin(ci);
        for d in [first, -first] {
            if let Some(j) = self.powder_drop::<BANDED>(x, y, d, density, depth) {
                self.swap_powder::<BANDED>(i, j);
                return;
            }
        }
        let run = run_length(y, run_k).cast_signed();
        for d in [first, -first] {
            let Some(side) = self.enterable(x, y, d, 0, density, true) else {
                continue;
            };
            for r in 2..=run {
                if r > 2
                    && self
                        .enterable(x, y, d * (r - 1), 0, density, true)
                        .is_none()
                {
                    break;
                }
                if self
                    .powder_drop::<BANDED>(x, y, d * r, density, depth)
                    .is_some()
                {
                    self.swap_powder::<BANDED>(i, side);
                    return;
                }
            }
        }
        if let Some((j, PowderDepth::Loose(band))) = directly_below.zip(depth) {
            let drop = |band: u8| {
                self.powder_drop_through(j, density, PowderDepth::Loose(band))
                    .map(|j| (band, j))
            };
            let front = band.checked_sub(1).and_then(drop);
            let back = (band + 1 < DEPTH_BANDS).then(|| drop(band + 1)).flatten();
            let hop = match (front, back) {
                (Some(_), Some(_)) if self.coin(ci) > 0 => back,
                _ => front.or(back),
            };
            if let Some((next_band, j)) = hop {
                self.powder_bands.insert(i, next_band);
                self.swap_powder::<BANDED>(i, j);
            }
        }
    }

    #[inline]
    fn swap_powder<const BANDED: bool>(&mut self, i: usize, j: usize) {
        if BANDED && self.banded_substrate != 0 {
            self.swap_substrate(i, j);
        } else {
            self.swap(i, j);
        }
    }

    /// Liquid (`dy = 1`) or buoyant (`dy = -1`) flow: move along `dy`; else
    /// a diagonal; else look sideways along a free path, up to
    /// [`LEVEL_REACH`] cells, for the nearest cell it can fall (or rise) from,
    /// and move up to `dispersion` cells towards it. With no such cell in
    /// reach it stays put, so a surface settles (level to within one cell
    /// per `LEVEL_REACH` columns) instead of jittering forever.
    fn flow(&mut self, x: usize, y: usize, ci: usize, density: f32, dispersion: u8, dy: isize) {
        let i = y * self.width + x;
        let falling = dy > 0;
        if let Some(j) = self.enterable(x, y, 0, dy, density, falling) {
            self.swap(i, j);
            return;
        }
        let first = self.coin(ci);
        for d in [first, -first] {
            if let Some(j) = self.enterable(x, y, d, dy, density, falling) {
                self.swap(i, j);
                return;
            }
        }
        let step = isize::from(dispersion);
        if step == 0 {
            return;
        }
        for d in [first, -first] {
            // The farthest free cell within `dispersion` along the path.
            let mut to = None;
            for r in 1..=LEVEL_REACH.cast_signed() {
                let Some(j) = self.enterable(x, y, d * r, 0, density, falling) else {
                    break;
                };
                if r <= step {
                    to = Some(j);
                }
                if let Some(to) = to
                    && self.enterable(x, y, d * r, dy, density, falling).is_some()
                {
                    self.swap(i, to);
                    return;
                }
            }
        }
    }

    /// Floating: while the timer runs it falls through lighter fluids and
    /// rises through heavier ones at its `float_density`; resting counts the
    /// timer up. Once it reaches `float_ticks` it moves as a powder.
    fn floating<const BANDED: bool>(
        &mut self,
        x: usize,
        y: usize,
        ci: usize,
        cell: Cell,
        p: Props,
    ) {
        if cell.state >= p.float_ticks {
            if BANDED && self.powder_band(y * self.width + x).is_some() {
                self.powder::<true>(x, y, ci, p.density, p.run_k);
            } else {
                self.powder::<false>(x, y, ci, p.density, p.run_k);
            }
            return;
        }
        let i = y * self.width + x;
        for dy in [1, -1] {
            if let Some(j) = self.enterable(x, y, 0, dy, p.float_density, dy > 0) {
                self.swap(i, j);
                return;
            }
        }
        self.cells[i].state = cell.state + 1;
        self.moved[i] = self.stamp;
        self.mark_changed(x, y);
    }

    /// Whether a buoyant cell at `(x, y)` touches `into` above it, or the
    /// top edge.
    fn pops(&self, x: usize, y: usize, into: MaterialId) -> bool {
        match self.at(x, y, 0, -1) {
            None => true,
            Some(j) => self.cells[j].material == into,
        }
    }

    /// Records a visual-only change at `(x, y)` (such as driftwood wetness):
    /// grows its chunk's changed rectangle for GPU upload without waking any
    /// chunk's movement pass.
    pub(in crate::world) fn mark_visual(&mut self, x: usize, y: usize) {
        let own = (y / CHUNK_SIZE) * self.chunks_x + x / CHUNK_SIZE;
        let point = Rect {
            x0: x,
            y0: y,
            x1: x + 1,
            y1: y + 1,
        };
        self.chunks[own].changed_next = self.chunks[own].changed_next.union(point);
    }

    /// Records a change at `(x, y)`: grows its chunk's changed rectangle
    /// and adds the cells that read it next tick (its reach) to the work
    /// rectangle of every chunk they fall in, waking those chunks.
    fn mark_changed(&mut self, x: usize, y: usize) {
        let own = (y / CHUNK_SIZE) * self.chunks_x + x / CHUNK_SIZE;
        let point = Rect {
            x0: x,
            y0: y,
            x1: x + 1,
            y1: y + 1,
        };
        self.chunks[own].changed_next = self.chunks[own].changed_next.union(point);
        // A changed landing cell or a plant in the run can unblock a
        // particle more than one row above this change.
        let mut top = y.saturating_sub(1);
        if !self.powder_bands.is_empty() {
            let limit = y.saturating_sub(MAX_POWDER_PLANT_RUN + 1);
            while top > limit
                && self
                    .plants
                    .part(self.cells[top * self.width + x].material)
                    .is_some()
            {
                top -= 1;
            }
        }
        let reach = Rect {
            x0: x.saturating_sub(self.reach_x),
            y0: top,
            x1: (x + self.reach_x + 1).min(self.width),
            y1: (y + 2).min(self.height),
        };
        for cy in reach.y0 / CHUNK_SIZE..=(reach.y1 - 1) / CHUNK_SIZE {
            for cx in reach.x0 / CHUNK_SIZE..=(reach.x1 - 1) / CHUNK_SIZE {
                let c = &mut self.chunks[cy * self.chunks_x + cx];
                c.work_next = c.work_next.union(reach.intersect(c.bounds));
                c.awake = true;
                c.idle_ticks = 0;
            }
        }
    }
}

/// Every chunk of a `width × height` grid, row-major, asleep.
fn asleep_chunks(width: usize, height: usize) -> Vec<Chunk> {
    let (chunks_x, chunks_y) = (width.div_ceil(CHUNK_SIZE), height.div_ceil(CHUNK_SIZE));
    let mut chunks = Vec::with_capacity(chunks_x * chunks_y);
    for cy in 0..chunks_y {
        for cx in 0..chunks_x {
            let bounds = Rect {
                x0: cx * CHUNK_SIZE,
                y0: cy * CHUNK_SIZE,
                x1: ((cx + 1) * CHUNK_SIZE).min(width),
                y1: ((cy + 1) * CHUNK_SIZE).min(height),
            };
            chunks.push(Chunk {
                bounds,
                work: Rect::EMPTY,
                work_next: Rect::EMPTY,
                changed: Rect::EMPTY,
                changed_next: Rect::EMPTY,
                idle_ticks: SLEEP_TICKS,
                awake: false,
            });
        }
    }
    chunks
}

/// `256 / tan(repose)`: the mean sideways run per row of drop, in 1/256
/// cells.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // repose is validated to 15..=45°
fn run_k(repose_deg: f32) -> u32 {
    let k = 256.0 / f64::from(repose_deg).to_radians().tan();
    (k.round() as u32).clamp(256, 256 * MAX_RUN as u32)
}

/// Sideways run, in whole cells, allowed between row `y` and the row below.
/// Rows alternate between ⌊k⌋ and ⌈k⌉ so the mean slope over a pile matches
/// the repose angle exactly; the pattern depends only on the row, so it is
/// deterministic and the same on both flanks.
#[inline]
fn run_length(y: usize, run_k: u32) -> usize {
    let k = u64::from(run_k);
    let y = y as u64;
    #[allow(clippy::cast_possible_truncation)] // at most MAX_RUN
    let run = ((((y + 1) * k) >> 8) - ((y * k) >> 8)) as usize;
    run.clamp(1, MAX_RUN)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // validated to (0, 3000] s
fn float_ticks(seconds: f32) -> u16 {
    let t = (f64::from(seconds) * f64::from(TICKS_PER_SECOND)).round();
    t.clamp(0.0, f64::from(u16::MAX - 1)) as u16
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)] // height ≤ 8192 and level in 0..=1
pub(super) fn water_rows(height: usize, level: f32) -> usize {
    ((height as f64) * f64::from(level))
        .round()
        .clamp(0.0, height as f64) as usize
}

/// Colour-noise byte for a new cell, from the seed, tick and position.
fn variant(seed: u64, tick: u64, index: usize) -> u8 {
    cell_hash(seed, tick, index).to_le_bytes()[0]
}

fn cell_hash(seed: u64, tick: u64, index: usize) -> u64 {
    splitmix64(seed ^ splitmix64(tick ^ ((index as u64) << 20)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_lengths_average_the_repose_slope() {
        for (deg, want) in [(45.0_f32, 1.0_f64), (35.0, 1.428), (26.57, 2.0)] {
            let k = run_k(deg);
            let total: usize = (0..1000).map(|y| run_length(y, k)).sum();
            #[allow(clippy::cast_precision_loss)]
            let mean = total as f64 / 1000.0;
            assert!((mean - want).abs() < 0.01, "{deg}°: mean run {mean}");
        }
    }

    #[test]
    fn rejects_bad_config() {
        let t = MaterialTable::builtin().unwrap();
        let bad = WorldConfig {
            width: 0,
            ..WorldConfig::default()
        };
        assert!(matches!(
            World::new(bad, t.clone()),
            Err(WorldError::BadSize { .. })
        ));
        let bad = WorldConfig {
            water_level: 1.5,
            ..WorldConfig::default()
        };
        assert!(matches!(
            World::new(bad, t),
            Err(WorldError::BadWaterLevel(_))
        ));
    }

    #[test]
    fn edits_wake_neighbours_within_reach() {
        let t = MaterialTable::builtin().unwrap();
        let sand = t.id("sand").unwrap();
        let mut w = World::new(
            WorldConfig {
                width: 128,
                height: 128,
                ..WorldConfig::default()
            },
            t,
        )
        .unwrap();
        assert_eq!(w.awake_chunks(), 0);
        // Interior of chunk 0: only it wakes.
        w.set_cell(30, 30, sand).unwrap();
        assert_eq!(w.awake_chunks(), 1);
        // One cell from the corner shared by all four chunks.
        w.set_cell(63, 63, sand).unwrap();
        assert_eq!(w.awake_chunks(), 4);
        assert_eq!(
            w.set_cell(128, 0, sand),
            Err(WorldError::OutOfBounds { x: 128, y: 0 })
        );
        assert_eq!(
            w.set_cell(0, 0, MaterialId(99)),
            Err(WorldError::UnknownMaterial(MaterialId(99)))
        );
    }
}
