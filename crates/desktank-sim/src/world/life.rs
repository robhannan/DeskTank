//! Everything after the movement pass (SPEC §2.1, T5): the random-tick
//! scheduler for living cells, the devices (bubbler, filter outlet and its
//! current) and the fields.
//!
//! - **Registries.** Living cells and device cells are kept in per-chunk
//!   index lists. After each tick only the cells that changed (the chunks'
//!   changed rectangles, which every move and edit already records) are
//!   rescanned, so a settled tank pays nothing to keep them current.
//! - **Random ticks.** Each tick visits at most `budget` living cells: a
//!   window over the lists that rotates by `budget` every tick (a
//!   stratified sample), so each living cell is visited once every
//!   ⌈living / budget⌉ ticks. A visit acts for the world time since the last
//!   one, `living / budget` ticks (rounded at random so the mean is exact).
//!   A visit wakes a chunk only if it changes a cell's material; ages and
//!   buffer levels live in the cell `state` and are written quietly.
//! - **Devices** act every tick: bubblers release bubbles, and the outlet
//!   jet's current pushes floating and liquid cells (rising bubbles are
//!   deflected in the movement pass).
//! - **Fields** step every [`FIELD_EVERY`] ticks.

use core::mem;
use std::collections::BTreeSet;

use rand_core::Rng as _;
use rand_pcg::Pcg32;

use super::{World, WorldConfig, WorldError};
use crate::daylight::{darkness, tint_with_schedule};
use crate::device::HEATER_BAND;
use crate::ecology::{DIRS, Ecology, Gate, Gates, Release, powu};
use crate::field::{EcosystemMode, FIELD_DT, FIELD_EVERY, FIELD_SCALE, Field, FieldKind};
use crate::grid::{Cell, Rect};
use crate::hash::Fnv64;
use crate::material::{MaterialId, MaterialTable, MovementClass};
use crate::rng::chunk_stream;
use crate::save::{SaveError, v1, v29};

/// Living cells visited per tick by default (SPEC §2.1: 256 per display).
pub const RANDOM_TICK_BUDGET: usize = 256;
/// Most columns that can attempt a surface spawn in one coarse step.
const CATCH_UP_SPAWN_COLUMNS: usize = 256;

/// Stream id for the life RNG: above any chunk id.
const LIFE_STREAM: u64 = u64::MAX;
/// Weakest current, in cells per second, that still moves cells.
const MIN_CURRENT: f32 = 0.25;

const LIVING: u8 = 1;
const DEVICE: u8 = 2;
/// A material some species eats (T7).
const FOOD: u8 = 4;
/// A dense liquid such as water (not air).
const WATERY: u8 = 8;
/// A pollutant for the water-quality score.
const POLLUTANT: u8 = 16;
/// A cell the 2D current can carry (floaters, non-water dense liquids and
/// light loose powders).
const CARRYABLE: u8 = 32;
/// Solid or heavy substrate cell that blocks water flow (rocks, driftwood,
/// substrate, devices).
const SOLID_BLOCKING: u8 = 64;
/// Light fluid cell (air above the water line).
const AIR_CELL: u8 = 128;
/// Liquids at least this dense count as water for light and current.
const WATERY_DENSITY: f32 = 0.5;
/// Powders lighter than this are loose enough to be carried by the current;
/// heavier powders (sand, gravel, aquasoil, root tabs) stay put on the bed.
const LOOSE_POWDER_MAX_DENSITY: f32 = 1.5;

/// What the random-tick scheduler did in the last tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RandomTickStats {
    /// Living cells in the tank.
    pub living: usize,
    /// Living cells visited (at most the budget).
    pub visited: usize,
}

/// The simple ecosystem at a glance (SPEC §2.3): the water-quality score and
/// what it is made of.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ecosystem {
    /// Water quality from 0 (foul) to 1 (pristine): falls with excess
    /// nutrients and pollutants (waste, detritus, dead plant matter), rises
    /// with plants and water changes (`assets/fields.toml`, `[quality]`).
    pub quality: f32,
    /// Mean nutrient level over the water cells.
    pub mean_nutrient: f32,
    /// Water cells (dense liquids, not air).
    pub water_cells: usize,
    /// Plant cells (every plant's parts, from the plant table).
    pub plant_cells: usize,
    /// Pollutant cells.
    pub pollutant_cells: usize,
    /// Cells with an algae coat.
    pub algae_cells: usize,
    /// Fraction of the substrate surface covered by algae: of the columns
    /// with any non-fluid cell, those whose top non-fluid cell has a coat.
    pub algae_coverage: f32,
}

/// Per-chunk lists of cell indices whose material has a flag.
#[derive(Clone, Debug)]
struct Registry {
    flag: u8,
    lists: Vec<Vec<u32>>,
    total: usize,
    /// Scratch: entries a refresh removed, and the ones it found.
    removed: Vec<u32>,
    found: Vec<u32>,
}

impl Registry {
    fn new(flag: u8, chunks: usize) -> Self {
        Self {
            flag,
            lists: vec![Vec::new(); chunks],
            total: 0,
            removed: Vec::new(),
            found: Vec::new(),
        }
    }

    /// Rescans `rect` of chunk `ci`. Returns whether the list changed.
    fn refresh(
        &mut self,
        ci: usize,
        rect: Rect,
        width: usize,
        cells: &[Cell],
        flags: &[u8],
    ) -> bool {
        let list = &mut self.lists[ci];
        let before = list.len();
        let (removed, found) = (&mut self.removed, &mut self.found);
        removed.clear();
        found.clear();
        list.retain(|&i| {
            let keep = !rect.contains(i as usize % width, i as usize / width);
            if !keep {
                removed.push(i);
            }
            keep
        });
        for y in rect.y0..rect.y1 {
            let row = y * width;
            for x in rect.x0..rect.x1 {
                if flags[usize::from(cells[row + x].material.0)] & self.flag != 0 {
                    #[allow(clippy::cast_possible_truncation)] // grids are ≤ 8192²
                    found.push((row + x) as u32);
                }
            }
        }
        list.extend_from_slice(found);
        self.total = self.total + list.len() - before;
        // Found in index order; the rect's old entries may not have been.
        removed.sort_unstable();
        removed != found
    }
}

/// Life state owned by the world.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent dirty flags
pub(super) struct Life {
    pub(super) eco: Ecology,
    /// Whether ecology uses the cell state of each material.
    pub(super) state_in_use: [bool; 256],
    flags: Vec<u8>,
    living: Registry,
    devices: Registry,
    /// Food cells, for creatures to find (T7).
    food: Registry,
    budget: usize,
    cursor: usize,
    stats: RandomTickStats,
    pub(super) rng: Pcg32,
    /// Scratch list of cell indices for one batch.
    batch: Vec<u32>,
    /// Scratch list of prefab device bubble outlets for one tick (avoids per-tick allocs).
    bubble_outlets: Vec<(usize, usize, f64)>,
    nutrient: Field,
    pub(super) co2: Field,
    light: Field,
    full_fields: Option<Box<[Field; FieldKind::FULL.len()]>>,
    /// Per material: how much light a cell blocks, in 1/255.
    opacity_of: Vec<u8>,
    /// Per field cell: mean opacity and fraction of watery cells.
    opacity: Vec<(f32, f32, f32)>,
    /// Water counts from the opacity scan, also used by surface film.
    film_water: Vec<u8>,
    film_water_total: usize,
    /// Per field cell: the light from the top and the light from the two
    /// side panes, kept apart so a dirty column or a dirty row can redo
    /// its own part. Derived, never saved: a loaded world counts every
    /// block, which rebuilds both. Empty when there is no side light.
    light_top: Vec<f32>,
    light_side: Vec<f32>,
    /// Scratch: field columns whose light needs recomputing.
    columns: Vec<bool>,
    /// Scratch: field rows whose side light needs recomputing.
    rows: Vec<bool>,
    /// Field cells whose opacity needs recounting.
    opacity_dirty: Vec<bool>,
    any_opacity_dirty: bool,
    /// Per field cell: its water and pollutant cells, for the water quality
    /// creatures sample once a second (T9). Recounted only where cells
    /// changed, so a settled tank pays nothing.
    census: Vec<(u16, u16)>,
    /// Field cells whose census needs recounting.
    census_dirty: Vec<bool>,
    /// Per field cell: count of carryable cells (0..=64), so `run_current`
    /// skips blocks with nothing to carry.
    movers: Vec<u8>,
    /// Field cells whose mover count needs recounting.
    movers_dirty: Vec<bool>,
    any_movers_dirty: bool,
    /// Total carryable cells across the tank.
    total_movers: usize,
    /// Per field cell: true if mostly solid (rock, substrate, driftwood,
    /// device) or completely air, so current cannot flow through it.
    blocked: Vec<bool>,
    /// Field cells whose blocked state needs recounting.
    blocked_dirty: Vec<bool>,
    any_blocked_dirty: bool,
    /// Set when any block's blocked/open state flipped, triggering a debounced
    /// current rebuild on the next `FIELD_EVERY` tick.
    blocked_flipped: bool,
    /// Blocks `run_current` actually scanned (for settled-cost tests).
    current_scans: u64,
    /// 2D current per field cell, `[vx, vy]` in cells per second (`+x` right,
    /// `+y` down).
    current: Vec<[f32; 2]>,
    /// Field cells with a current strong enough to move cells.
    current_blocks: Vec<usize>,
    /// Whether any substrate block carries floor-filter downward seepage.
    has_seepage: bool,
    /// Current-driven water-surface agitation in `[0.0, 1.0]` per field column
    /// (`fw`), rebuilt alongside `current` whenever devices or obstacles change.
    surface_agitation: Vec<f32>,
    /// Whether any surface field column exceeds `surface_ripple_speed` (O(1)).
    has_surface_agitation: bool,
    devices_dirty: bool,
    /// Bumped whenever a rendered field changes.
    pub(super) version: u64,
    pub(super) water: Option<MaterialId>,
    air: Option<MaterialId>,
}

/// Materials whose state is already used for age, nutrient charge or growth.
fn ecology_cell_state(eco: &Ecology) -> [bool; 256] {
    let mut state_in_use = [false; 256];
    for (i, behaviour) in eco.behaviour.iter().enumerate() {
        state_in_use[i] |= behaviour.buffer.is_some() || behaviour.decay.is_some();
        for grow in &behaviour.grows {
            state_in_use[usize::from(grow.makes.0)] = true;
            if let Some(material) = grow.becomes {
                state_in_use[usize::from(material.0)] = true;
            }
        }
    }
    state_in_use
}

impl Life {
    /// Life for a `size` (width, height) grid of `chunks` chunks; the
    /// random ticks also visit `plants` (plant parts, seeds and cuttings,
    /// T6b).
    #[allow(clippy::too_many_lines)]
    pub(super) fn new(
        materials: &MaterialTable,
        eco: Ecology,
        size: (usize, usize),
        chunks: usize,
        seed: u64,
        foods: &[MaterialId],
        plants: &[MaterialId],
    ) -> Self {
        let (width, height) = size;
        let water = materials.id("water");
        let algae = materials.id("algae");
        let egg = materials.id("egg");
        // Unknown IDs behave as solid (see `World`), so they block light and flow.
        let mut flags = vec![SOLID_BLOCKING; 256];
        let mut opacity_of = vec![u8::MAX; 256];
        for m in materials.iter() {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // validated 0..=1
            let o = (m.opacity * 255.0).round() as u8;
            opacity_of[usize::from(m.id.0)] = o;
            let f = &mut flags[usize::from(m.id.0)];
            *f = 0;
            if eco.behaviour[usize::from(m.id.0)].is_living() || plants.contains(&m.id) {
                *f |= LIVING;
            }
            if Some(m.id) == eco.bubbler.material || Some(m.id) == eco.current.material {
                *f |= DEVICE;
            }
            if m.class == MovementClass::Liquid {
                if m.density >= WATERY_DENSITY {
                    *f |= WATERY;
                    if Some(m.id) != water {
                        *f |= CARRYABLE;
                    }
                } else {
                    *f |= AIR_CELL;
                }
            }
            if m.class == MovementClass::Floating
                || (m.class == MovementClass::Powder && m.density < LOOSE_POWDER_MAX_DENSITY)
            {
                *f |= CARRYABLE;
            }
            if m.class == MovementClass::Rigid
                || (m.class == MovementClass::Powder && m.density >= LOOSE_POWDER_MAX_DENSITY)
                || (m.class == MovementClass::Solid
                    && !plants.contains(&m.id)
                    && Some(m.id) != algae
                    && Some(m.id) != egg)
            {
                *f |= SOLID_BLOCKING;
            }
            if foods.contains(&m.id) {
                *f |= FOOD;
            }
            if eco.quality.pollutants.contains(m.id) {
                *f |= POLLUTANT;
            }
        }
        let field = Field::new(width, height);
        let fw = field.width();
        let blocks = fw * field.height();
        let side_blocks = if eco.light.side > 0.0 { blocks } else { 0 };
        Self {
            state_in_use: ecology_cell_state(&eco),
            eco,
            flags,
            living: Registry::new(LIVING, chunks),
            devices: Registry::new(DEVICE, chunks),
            food: Registry::new(FOOD, chunks),
            budget: RANDOM_TICK_BUDGET,
            cursor: 0,
            stats: RandomTickStats::default(),
            rng: chunk_stream(seed, 0, LIFE_STREAM),
            batch: Vec::new(),
            bubble_outlets: Vec::new(),
            nutrient: field.clone(),
            co2: field.clone(),
            light: field,
            full_fields: None,
            opacity_of,
            opacity: vec![(0.0, 0.0, 0.0); blocks],
            film_water: vec![0; blocks],
            film_water_total: 0,
            light_top: vec![0.0; side_blocks],
            light_side: vec![0.0; side_blocks],
            columns: Vec::new(),
            rows: Vec::new(),
            opacity_dirty: vec![true; blocks],
            any_opacity_dirty: true,
            census: vec![(0, 0); blocks],
            census_dirty: vec![true; blocks],
            movers: vec![0; blocks],
            movers_dirty: vec![true; blocks],
            any_movers_dirty: true,
            total_movers: 0,
            blocked: vec![false; blocks],
            blocked_dirty: vec![true; blocks],
            any_blocked_dirty: true,
            blocked_flipped: false,
            current_scans: 0,
            current: vec![[0.0, 0.0]; blocks],
            current_blocks: Vec::new(),
            has_seepage: false,
            surface_agitation: vec![0.0; fw],
            has_surface_agitation: false,
            devices_dirty: false,
            version: 0,
            water,
            air: materials.id("air"),
        }
    }

    pub(super) fn field_mut(&mut self, kind: FieldKind) -> Option<&mut Field> {
        match kind {
            FieldKind::Nutrient => Some(&mut self.nutrient),
            FieldKind::Co2 => Some(&mut self.co2),
            FieldKind::Light => Some(&mut self.light),
            kind => Some(&mut self.full_fields.as_mut()?[kind.full_index()?]),
        }
    }

    fn field(&self, kind: FieldKind) -> Option<&Field> {
        match kind {
            FieldKind::Nutrient => Some(&self.nutrient),
            FieldKind::Co2 => Some(&self.co2),
            FieldKind::Light => Some(&self.light),
            kind => Some(&self.full_fields.as_ref()?[kind.full_index()?]),
        }
    }

    fn wake_flow_fields(&mut self) {
        self.nutrient.wake();
        self.co2.wake();
        if let Some(fields) = &mut self.full_fields {
            for field in fields {
                field.wake();
            }
        }
    }

    /// Food cells in the tank (T7).
    pub(super) fn food_cells(&self) -> usize {
        self.food.total
    }

    /// The food cells' indices, one list per chunk. Refreshed after each
    /// tick's movement, so a cell may have been eaten since: check it.
    pub(super) fn food_lists(&self) -> &[Vec<u32>] {
        &self.food.lists
    }

    pub(super) fn chance(&mut self, p: f64) -> bool {
        f64::from(self.rng.next_u32()) < p * 4_294_967_296.0
    }
}

impl World {
    /// A world like [`World::new`] that follows `ecology` instead of the
    /// built-in reaction table and field settings.
    ///
    /// # Errors
    ///
    /// As [`World::new`].
    pub fn with_ecology(
        config: WorldConfig,
        materials: MaterialTable,
        ecology: Ecology,
    ) -> Result<Self, WorldError> {
        let mut w = Self::new(config, materials)?;
        let foods = super::Creatures::foods(w.species());
        w.life = Life::new(
            &w.materials,
            ecology,
            (w.width, w.height),
            w.chunks.len(),
            w.seed,
            &foods,
            &w.plants.living_materials(),
        );
        w.init_life();
        Ok(w)
    }

    /// The reaction table and field settings in use.
    #[must_use]
    pub fn ecology(&self) -> &Ecology {
        &self.life.eco
    }

    /// The tank's ecosystem mode (Simple by default).
    #[must_use]
    pub fn ecosystem_mode(&self) -> EcosystemMode {
        if self.life.full_fields.is_some() {
            EcosystemMode::Full
        } else {
            EcosystemMode::Simple
        }
    }

    /// Changes the ecosystem mode. Entering Full starts its extra fields at
    /// fresh water values. Returning to Simple discards those fields.
    pub fn set_ecosystem_mode(&mut self, mode: EcosystemMode) {
        match mode {
            EcosystemMode::Simple => {
                self.life.full_fields = None;
                // Heaters do nothing without the temperature field.
                self.devices.stop_heating();
            }
            EcosystemMode::Full => {
                let replacement = self.life.eco.full.replacement;
                self.life.full_fields.get_or_insert_with(|| {
                    // Awake, so a uniform start still takes one step under
                    // an existing current before it settles.
                    Box::new(replacement.map(|value| {
                        let mut field = Field::filled(self.width, self.height, value);
                        field.wake();
                        field
                    }))
                });
            }
        }
    }

    /// A field, or `None` when the field requires Full mode and is disabled.
    #[must_use]
    pub fn try_field(&self, kind: FieldKind) -> Option<&Field> {
        self.life.field(kind)
    }

    /// A field that is enabled in this tank.
    ///
    /// # Panics
    ///
    /// Panics if the field requires Full mode and is disabled. Use
    /// [`Self::try_field`] for a field that may be disabled.
    #[must_use]
    pub fn field(&self, kind: FieldKind) -> &Field {
        match self.try_field(kind) {
            Some(field) => field,
            None => panic!("field {} requires Full ecosystem mode", kind.name()),
        }
    }

    /// Adds `amount` (negative to remove) to `kind` over cell `(x, y)`, as
    /// an emission would; the value never drops below zero. Light is
    /// recomputed from the cells, so additions to it don't last. A field
    /// that is disabled receives no addition.
    pub fn add_to_field(&mut self, kind: FieldKind, x: usize, y: usize, amount: f32) {
        if let Some(field) = self.life.field_mut(kind) {
            field.add_at_cell(x, y, amount);
            if kind.full_index().is_none() {
                self.life.version += 1;
            }
        }
    }

    /// Bumped when nutrient, CO₂, light or current changes, for renderers.
    #[must_use]
    pub fn fields_version(&self) -> u64 {
        self.life.version
    }

    /// The light field's material opacity (0–255) and water absorption flag.
    #[must_use]
    pub fn material_light_attenuation(&self, material: MaterialId) -> (u8, bool) {
        let id = usize::from(material.0);
        (self.life.opacity_of[id], self.life.flags[id] & WATERY != 0)
    }

    /// The 2D current per field cell, `[vx, vy]` in cells per second (`+x`
    /// rightwards, `+y` downwards), row-major like a [`Field`].
    #[must_use]
    pub fn current(&self) -> &[[f32; 2]] {
        &self.life.current
    }

    /// The 2D current over cell `(x, y)`, `[vx, vy]` in cells per second.
    #[must_use]
    pub fn current_at(&self, x: usize, y: usize) -> [f32; 2] {
        let fw = self.life.light.width();
        let (fx, fy) = (x / FIELD_SCALE, y / FIELD_SCALE);
        if fx < fw && fy < self.life.light.height() {
            self.life.current[fy * fw + fx]
        } else {
            [0.0, 0.0]
        }
    }

    /// Field blocks `run_current` has scanned (for settled-cost tests).
    #[must_use]
    pub fn current_block_scans(&self) -> u64 {
        self.life.current_scans
    }

    /// Current-driven water-surface agitation in `[0.0, 1.0]` per field column
    /// (`width.div_ceil(8)`). Zero everywhere when the tank has no exposed
    /// water surface or no surface block exceeds `surface_ripple_speed`.
    #[must_use]
    pub fn surface_agitation(&self) -> &[f32] {
        &self.life.surface_agitation
    }

    /// Current-driven water-surface agitation in `[0.0, 1.0]` at grid column
    /// `x` (`0.0` outside the grid or below `surface_ripple_speed`).
    #[must_use]
    pub fn surface_agitation_at(&self, x: usize) -> f32 {
        if x >= self.width {
            return 0.0;
        }
        self.life
            .surface_agitation
            .get(x / FIELD_SCALE)
            .copied()
            .unwrap_or(0.0)
    }

    /// Whether strong 2D current at the water surface is currently driving
    /// surface ripples (O(1)).
    #[must_use]
    pub fn has_surface_current_ripples(&self) -> bool {
        self.life.has_surface_agitation
    }

    /// Living cells visited per tick (SPEC §2.1; default
    /// [`RANDOM_TICK_BUDGET`]). At least 1. A visit acts for at most 65 535
    /// ticks, so with more than 65 535 living cells per unit of budget,
    /// slow processes run slower than configured.
    pub fn set_random_tick_budget(&mut self, budget: usize) {
        self.life.budget = budget.max(1);
    }

    /// The random-tick budget.
    #[must_use]
    pub fn random_tick_budget(&self) -> usize {
        self.life.budget
    }

    /// What the random-tick scheduler did in the last tick.
    #[must_use]
    pub fn random_tick_stats(&self) -> RandomTickStats {
        self.life.stats
    }

    /// A water change (SPEC §2.3, a tray action): the nutrient and CO₂
    /// fields lose the configured fraction, as fresh water replaces old,
    /// and the siphon removes waste, detritus, dead plant matter and
    /// uneaten food, leaving water. In Full mode the nitrogen compounds
    /// are diluted, while oxygen and temperature blend with fresh water.
    /// Returns how many cells it siphoned.
    pub fn water_change(&mut self) -> usize {
        let cfg = self.life.eco.water_change;
        let keep = 1.0 - cfg.fraction;
        self.life.nutrient.scale(keep);
        self.life.co2.scale(keep);
        if let Some(fields) = &mut self.life.full_fields {
            for (field, replacement) in fields.iter_mut().zip(self.life.eco.full.replacement) {
                field.replace_fraction(cfg.fraction, replacement);
            }
        }
        self.life.version += 1;
        let Some(water) = self.life.water else {
            return 0;
        };
        let mut siphoned = 0;
        for i in 0..self.cells.len() {
            if cfg.siphon.contains(self.cells[i].material) {
                self.write_cell(i % self.width, i / self.width, water, &mut None);
                siphoned += 1;
            }
        }
        siphoned
    }

    /// The water-quality score and the counts behind it. Scans the whole
    /// grid, so call it on demand (an inspect card, a tray menu, a test),
    /// not every tick.
    #[must_use]
    pub fn ecosystem(&self) -> Ecosystem {
        let q = self.life.eco.quality;
        let nutrient = &self.life.nutrient;
        let mut e = Ecosystem {
            algae_cells: self.algae.coated,
            ..Ecosystem::default()
        };
        let mut nutrient_sum = 0.0_f64;
        for (i, c) in self.cells.iter().enumerate() {
            let m = c.material;
            if self.life.flags[usize::from(m.0)] & WATERY != 0 {
                e.water_cells += 1;
                nutrient_sum += f64::from(nutrient.at_cell(i % self.width, i / self.width));
            }
            e.pollutant_cells += usize::from(q.pollutants.contains(m));
        }
        e.plant_cells = self.plant_cells();
        let (mut surface, mut covered) = (0usize, 0usize);
        for x in 0..self.width {
            if let Some(i) = (x..self.cells.len())
                .step_by(self.width)
                .find(|&i| !self.is_fluid(self.cells[i].material))
            {
                surface += 1;
                covered += usize::from(self.algae.coat[i] != 0);
            }
        }
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)] // counts ≪ 2^24
        {
            e.algae_coverage = if surface == 0 {
                0.0
            } else {
                covered as f32 / surface as f32
            };
            e.mean_nutrient = (nutrient_sum / e.water_cells.max(1) as f64) as f32;
        }
        e.quality = quality_score(
            &self.life.eco,
            e.mean_nutrient,
            e.water_cells,
            e.pollutant_cells,
            e.plant_cells,
            self.filter_bio_capacity(),
        );
        e
    }

    /// Whether cells of `material` are fluid (liquid or buoyant).
    pub(crate) fn is_fluid(&self, material: MaterialId) -> bool {
        self.props[usize::from(material.0)].class.is_fluid()
    }

    /// Indexes every cell and works out the light, for a new world.
    pub(super) fn init_life(&mut self) {
        let all = Rect {
            x0: 0,
            y0: 0,
            x1: self.width,
            y1: self.height,
        };
        for ci in 0..self.chunks.len() {
            let r = self.chunks[ci].bounds.intersect(all);
            self.refresh_registries(ci, r);
        }
        self.update_light();
        self.refresh_movers();
        self.refresh_blocked();
        self.life.blocked_flipped = false;
        self.recompute_current();
    }

    /// The random-tick scheduler and fields as saved (T8). The lists keep
    /// their order, which the rotation follows; the light is saved too, as
    /// it is only recomputed at the next field step.
    pub(super) fn save_life(&self) -> v1::Life {
        let life = &self.life;
        v1::Life {
            budget: u32::try_from(life.budget).unwrap_or(u32::MAX),
            cursor: life.cursor as u64,
            living: life.living.lists.clone(),
            devices: life.devices.lists.clone(),
            food: life.food.lists.clone(),
            devices_dirty: life.devices_dirty,
            nutrient: life.nutrient.to_v1(),
            co2: life.co2.to_v1(),
            light: life.light.to_v1(),
        }
    }

    /// Restores the scheduler and fields from a save, after the cells.
    pub(super) fn load_life(&mut self, mut saved: v1::Life) -> Result<(), SaveError> {
        for (name, lists) in [
            ("living", &saved.living),
            ("device", &saved.devices),
            ("food", &saved.food),
        ] {
            if lists.len() != self.chunks.len() {
                return Err(SaveError::Invalid(format!(
                    "{} {name} lists for {} chunks",
                    lists.len(),
                    self.chunks.len()
                )));
            }
            for (ci, list) in lists.iter().enumerate() {
                for &i in list {
                    let i = self.cell_index(i, name)?;
                    if self.chunk_of(i) != ci {
                        return Err(SaveError::Invalid(format!(
                            "{name} cell {i} listed in chunk {ci}"
                        )));
                    }
                }
            }
        }
        // Older saves indexed fronds as living cells only. Preserve list
        // order and leave pending edits for the next registry refresh.
        if let Some(frond) = self.materials.id("floating_leaf") {
            for (ci, food) in saved.food.iter_mut().enumerate() {
                let pending = self.chunks[ci].changed_next;
                let missing = saved.living[ci].iter().copied().filter(|&i| {
                    let at = i as usize;
                    self.cells[at].material == frond
                        && !pending.contains(at % self.width, at / self.width)
                });
                let mut indexed = None;
                for i in missing {
                    let sorted = indexed.get_or_insert_with(|| {
                        let mut indices = food.clone();
                        indices.sort_unstable();
                        indices
                    });
                    if sorted.binary_search(&i).is_err() {
                        food.push(i);
                    }
                }
            }
        }
        // The current is a function of the device cells; working it out
        // wakes the fields, so their saved state is restored after.
        let life = &mut self.life;
        for (registry, lists) in [
            (&mut life.living, saved.living),
            (&mut life.devices, saved.devices),
            (&mut life.food, saved.food),
        ] {
            registry.total = lists.iter().map(Vec::len).sum();
            registry.lists = lists;
        }
        life.blocked.fill(false);
        life.blocked_dirty.fill(true);
        life.any_blocked_dirty = true;
        life.blocked_flipped = false;
        self.refresh_blocked();
        self.life.blocked_flipped = false;
        self.recompute_current();
        let life = &mut self.life;
        life.budget = usize::try_from(saved.budget).unwrap_or(usize::MAX).max(1);
        life.cursor = usize::try_from(saved.cursor).unwrap_or(0);
        life.devices_dirty = saved.devices_dirty;
        life.nutrient.load_v1(saved.nutrient)?;
        life.co2.load_v1(saved.co2)?;
        life.light.load_v1(saved.light)?;
        // Recount every block's opacity at the next field step: the clean
        // ones give back the light they have, the dirty ones catch up.
        life.opacity_dirty.fill(true);
        life.any_opacity_dirty = true;
        life.movers.fill(0);
        life.movers_dirty.fill(true);
        life.any_movers_dirty = true;
        life.total_movers = 0;
        life.current_scans = 0;
        life.version += 1;
        Ok(())
    }

    pub(super) fn hash_life(&self, h: &mut Fnv64) {
        for f in [&self.life.nutrient, &self.life.co2] {
            for v in f.values() {
                h.write(&v.to_bits().to_le_bytes());
            }
        }
        if let Some(fields) = &self.life.full_fields {
            h.write(b"full ecosystem");
            for field in fields {
                h.write(&[u8::from(field.is_active())]);
                for v in field.values() {
                    h.write(&v.to_bits().to_le_bytes());
                }
            }
        }
    }

    pub(super) fn save_full_fields(&self) -> Option<v29::FullFields> {
        self.life
            .full_fields
            .as_ref()
            .map(|fields| std::array::from_fn(|i| fields[i].to_v1()))
    }

    #[allow(clippy::similar_names)] // nitrite and nitrate are distinct compounds
    pub(super) fn load_full_fields(&mut self, saved: v29::FullFields) -> Result<(), SaveError> {
        let restore = |saved| {
            let mut field = Field::new(self.width, self.height);
            field.load_v1(saved)?;
            Ok::<_, SaveError>(field)
        };
        let [ammonia, nitrite, nitrate, o2, temperature] = saved;
        self.life.full_fields = Some(Box::new([
            restore(ammonia)?,
            restore(nitrite)?,
            restore(nitrate)?,
            restore(o2)?,
            restore(temperature)?,
        ]));
        Ok(())
    }

    /// Runs after the movement pass and the chunk bookkeeping of a tick.
    pub(super) fn after_tick(&mut self) {
        self.life.rng = chunk_stream(self.seed, self.tick, LIFE_STREAM);
        for ci in 0..self.chunks.len() {
            let r = self.chunks[ci].changed;
            if !r.is_empty() {
                self.devices.invalidate_floor_intakes_in(r.x0, r.x1, r.y1);
                self.refresh_registries(ci, r);
            }
        }
        if self.life.any_blocked_dirty {
            self.refresh_blocked();
        }
        let has_flow = !self.devices.is_empty() || self.life.devices.total > 0;
        let rebuild_devices = mem::take(&mut self.life.devices_dirty);
        let rebuild_obstacles = has_flow && mem::take(&mut self.life.blocked_flipped);
        if rebuild_devices || rebuild_obstacles {
            self.recompute_current();
        }
        self.run_devices();
        self.run_intakes();
        self.run_current();
        self.random_ticks();
        self.run_spawns();
        self.preserve_plant_seed_sequence();
        // Plants grow, drop leaves and die after their cells were sampled;
        // the tidy then keeps the table matching the grid.
        self.update_plants();
        self.tidy_plants();
        // Keep `blocked` and `current` in sync with `after_tick` edits so a
        // tank saved at the end of any tick matches one loaded from that save.
        if has_flow {
            let fw = self.life.light.width();
            for c in &self.chunks {
                let r = c.changed_next;
                if r.is_empty() {
                    continue;
                }
                self.devices.invalidate_floor_intakes_in(r.x0, r.x1, r.y1);
                for fy in r.y0 / FIELD_SCALE..=(r.y1 - 1) / FIELD_SCALE {
                    for fx in r.x0 / FIELD_SCALE..=(r.x1 - 1) / FIELD_SCALE {
                        self.life.blocked_dirty[fy * fw + fx] = true;
                    }
                }
                self.life.any_blocked_dirty = true;
            }
            if self.life.any_blocked_dirty {
                self.refresh_blocked();
            }
            let rebuild_devices = mem::take(&mut self.life.devices_dirty);
            let rebuild_obstacles = mem::take(&mut self.life.blocked_flipped);
            if rebuild_devices || rebuild_obstacles {
                self.recompute_current();
            }
        }
        if self.tick.is_multiple_of(FIELD_EVERY) {
            self.step_fields();
            self.step_algae();
        }
    }

    /// Indexes coarse writes for the next interval while preserving their
    /// upload rectangles and the work queued for ordinary cell physics.
    pub(super) fn catch_up_refresh(&mut self) {
        for ci in 0..self.chunks.len() {
            let c = &mut self.chunks[ci];
            let r = mem::take(&mut c.changed_next);
            if !r.is_empty() {
                c.changed = c.changed.union(r);
                self.refresh_registries(ci, r);
                self.last_change_tick = self.tick;
            }
        }
        self.refresh_light_if_dirty();
    }

    pub(super) fn catch_up_current(&mut self) {
        if self.life.any_blocked_dirty {
            self.refresh_blocked();
        }
        let has_flow = !self.devices.is_empty() || self.life.devices.total > 0;
        if mem::take(&mut self.life.devices_dirty)
            || (has_flow && mem::take(&mut self.life.blocked_flipped))
        {
            self.recompute_current();
        }
    }

    fn refresh_registries(&mut self, ci: usize, r: Rect) {
        if r.is_empty() {
            return;
        }
        let life = &mut self.life;
        life.living
            .refresh(ci, r, self.width, &self.cells, &life.flags);
        if life
            .devices
            .refresh(ci, r, self.width, &self.cells, &life.flags)
        {
            life.devices_dirty = true;
        }
        life.food
            .refresh(ci, r, self.width, &self.cells, &life.flags);
        let fw = life.light.width();
        for fy in r.y0 / FIELD_SCALE..=(r.y1 - 1) / FIELD_SCALE {
            for fx in r.x0 / FIELD_SCALE..=(r.x1 - 1) / FIELD_SCALE {
                let b = fy * fw + fx;
                life.opacity_dirty[b] = true;
                life.census_dirty[b] = true;
                life.movers_dirty[b] = true;
                life.blocked_dirty[b] = true;
            }
        }
        life.any_opacity_dirty = true;
        life.any_movers_dirty = true;
        life.any_blocked_dirty = true;
    }

    /// The water-quality score as [`World::ecosystem`] computes it, from
    /// per-field-cell counts that are recounted only where cells changed
    /// since the last call (including edits not yet seen by a tick), so it
    /// costs about a pass over the field cells and the plant table, not a
    /// scan of the grid. Creatures sample it once a second (T9).
    pub fn water_quality(&mut self) -> f32 {
        let fw = self.life.light.width();
        for ci in 0..self.chunks.len() {
            let r = self.chunks[ci].changed_next;
            if r.is_empty() {
                continue;
            }
            for fy in r.y0 / FIELD_SCALE..=(r.y1 - 1) / FIELD_SCALE {
                for fx in r.x0 / FIELD_SCALE..=(r.x1 - 1) / FIELD_SCALE {
                    self.life.census_dirty[fy * fw + fx] = true;
                }
            }
        }
        let life = &mut self.life;
        let mut water = 0usize;
        let mut pollutants = 0usize;
        let mut nutrient_sum = 0.0_f64;
        for (f, dirty) in life.census_dirty.iter_mut().enumerate() {
            if mem::take(dirty) {
                let (fx, fy) = (f % fw, f / fw);
                let (x0, y0) = (fx * FIELD_SCALE, fy * FIELD_SCALE);
                let (x1, y1) = (
                    (x0 + FIELD_SCALE).min(self.width),
                    (y0 + FIELD_SCALE).min(self.height),
                );
                let (mut w, mut p) = (0u16, 0u16);
                for y in y0..y1 {
                    for c in &self.cells[y * self.width + x0..y * self.width + x1] {
                        let flags = life.flags[usize::from(c.material.0)];
                        w += u16::from(flags & WATERY != 0);
                        p += u16::from(flags & POLLUTANT != 0);
                    }
                }
                life.census[f] = (w, p);
            }
            let (w, p) = life.census[f];
            water += usize::from(w);
            pollutants += usize::from(p);
            nutrient_sum += f64::from(w) * f64::from(life.nutrient.values()[f]);
        }
        let plants = self.plant_cells();
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)] // counts ≪ 2^24
        let mean = (nutrient_sum / water.max(1) as f64) as f32;
        quality_score(
            &self.life.eco,
            mean,
            water,
            pollutants,
            plants,
            self.filter_bio_capacity(),
        )
    }

    /// Visits up to the budget of living cells (see the module docs).
    fn random_ticks(&mut self) {
        let daylight = (self.life.full_fields.is_some() && self.plant_count() != 0).then(|| {
            1.0 - darkness(tint_with_schedule(
                self.time_of_day(),
                self.daylight_schedule(),
            ))
        });
        self.visit_living(self.life.budget, 1, daylight, true);
    }

    pub(super) fn catch_up_cells(&mut self, start: u64) {
        self.life.rng = chunk_stream(self.seed, self.tick, LIFE_STREAM);
        let ticks = u32::try_from(self.tick - start).unwrap_or(u32::MAX);
        // Use a wider sample only when the elapsed time per visit would
        // exceed the u16 limit for the ordinary living-cell rules.
        let min_visits =
            (self.life.living.total as u64 * u64::from(ticks)).div_ceil(u64::from(u16::MAX));
        let budget = self
            .life
            .budget
            .max(usize::try_from(min_visits).unwrap_or(usize::MAX));
        // The host supplies the current daylight, not its history while away,
        // and the live-only gas sinks (see `visit`) stay off with it.
        self.visit_living(budget, ticks, None, false);
        let stride = self.width.div_ceil(CATCH_UP_SPAWN_COLUMNS);
        for s in 0..self.life.eco.spawns.len() {
            let rule = self.life.eco.spawns[s];
            let chance = 1.0
                - powu(
                    1.0 - rule.per_column_tick,
                    u16::try_from(ticks).unwrap_or(u16::MAX),
                );
            let offset = if stride == 1 {
                0
            } else {
                self.life.rng.next_u32() as usize % stride
            };
            for x in (offset..self.width).step_by(stride) {
                if self.life.chance(chance) {
                    self.try_spawn(s, x);
                }
            }
        }
    }

    fn visit_living(&mut self, budget: usize, ticks: u32, daylight: Option<f32>, live: bool) {
        let total = self.life.living.total;
        let n = budget.min(total);
        self.life.stats = RandomTickStats {
            living: total,
            visited: n,
        };
        if n == 0 {
            return;
        }
        let start = self.life.cursor % total;
        self.life.cursor = (start + n) % total;
        let mut batch = mem::take(&mut self.life.batch);
        batch.clear();
        // Walk the concatenated lists from `start`, wrapping round.
        let lists = &self.life.living.lists;
        let mut skip = start;
        let mut ci = 0;
        while skip >= lists[ci].len() {
            skip -= lists[ci].len();
            ci += 1;
        }
        let mut off = skip;
        while batch.len() < n {
            if off >= lists[ci].len() {
                ci = (ci + 1) % lists.len();
                off = 0;
                continue;
            }
            batch.push(lists[ci][off]);
            off += 1;
        }
        #[allow(clippy::cast_precision_loss)] // counts are far below 2^52
        let dt = (total as f64 / budget as f64).max(1.0) * f64::from(ticks);
        for &i in &batch {
            // Whole ticks since the last visit, rounded at random.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // ≥ 1, capped
            let mut k = dt.floor().min(f64::from(u16::MAX)) as u16;
            if dt.fract() > 0.0 && self.life.chance(dt.fract()) {
                k = k.saturating_add(1);
            }
            self.visit(i as usize, k, daylight, live);
        }
        self.life.batch = batch;
    }

    /// One random tick of the living cell at index `i`, acting for `k`
    /// ticks of world time. Dissolved-gas sources and sinks (decay's O₂ use,
    /// plant exchange) run only on `live` visits: away-time catch-up has no
    /// matching respiration or surface exchange to balance them.
    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // cell maths; one block per behaviour
    fn visit(&mut self, i: usize, k: u16, daylight: Option<f32>, live: bool) {
        let cell = self.cells[i];
        let m = usize::from(cell.material.0);
        if self.life.flags[m] & LIVING == 0 {
            return; // changed since it was indexed
        }
        if self.visit_plant(i, cell, k, daylight) {
            return;
        }
        let (x, y) = (i % self.width, i / self.width);
        let b = &self.life.eco.behaviour[m];
        let (buffer, emit, decay, reactions) = (b.buffer, b.emit, b.decay, b.reactions.len());
        let (wilt, grows) = (b.wilt, b.grows.len());
        let kf = f32::from(k);
        if let Some(buf) = buffer
            && let Some(field) = self.life.field_mut(buf.field)
        {
            // The state counts units drawn from a full buffer, so a fresh
            // cell is full; amounts are whole units so cell and field agree.
            let f = field.at_cell(x, y);
            let drawn = cell.state;
            let step = buf.rate * kf;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to u16
            let units = |v: f32| (v.max(0.0) * buf.units).floor().min(f32::from(u16::MAX)) as u16;
            if f > buf.level {
                let take = units(step.min(f - buf.level)).min(drawn);
                if take > 0 {
                    field.add_at_cell(x, y, -f32::from(take) / buf.units);
                    self.cells[i].state = drawn - take;
                }
            } else {
                let give = units(step.min(buf.level - f)).min(u16::MAX - drawn);
                if give > 0 {
                    field.add_at_cell(x, y, f32::from(give) / buf.units);
                    self.cells[i].state = drawn + give;
                }
            }
        }
        if let Some(e) = emit
            && let Some(field) = self.life.field_mut(e.field)
        {
            let f = field.at_cell(x, y);
            if f < e.up_to {
                field.add_at_cell(x, y, (e.rate * kf).min(e.up_to - f));
            }
        }
        if let Some(d) = decay {
            if live {
                self.use_o2_for_decay(m, x, y, k);
            }
            let age = cell.state.saturating_add(self.decay_step(m, k));
            if age >= d.after_ticks {
                self.decay_cell(i, d.into);
                self.release(d.release, x, y);
                return;
            }
            self.cells[i].state = age;
        }
        if let Some(wt) = wilt {
            let attached = wt.attached.is_empty()
                || DIRS.iter().any(|&(dx, dy)| {
                    self.at(x, y, dx, dy)
                        .is_some_and(|j| wt.attached.contains(self.cells[j].material))
                });
            if !attached || !self.gates_open(wt.unless, x, y) {
                // Failing: it may wilt, and doesn't grow or react meanwhile.
                if self.life.chance(1.0 - powu(wt.keep_per_tick, k)) {
                    self.write_cell(x, y, wt.into, &mut None);
                }
                return;
            }
        }
        for r in 0..grows {
            if self.grow(i, cell, r, k) {
                return;
            }
        }
        for r in 0..reactions {
            let rule = self.life.eco.behaviour[m].reactions[r];
            if !self.gates_open(rule.gates, x, y) {
                continue;
            }
            let mut found = [0usize; 4];
            let mut n = 0;
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                if let Some(j) = self.at(x, y, dx, dy)
                    && self.cells[j].material == rule.b
                {
                    found[n] = j;
                    n += 1;
                }
            }
            if n == 0 {
                continue;
            }
            let p = 1.0 - powu(rule.keep_per_tick, k);
            if !self.life.chance(p) {
                continue;
            }
            self.write_cell(x, y, rule.into, &mut None);
            if let Some(b_into) = rule.b_into {
                let j = found[self.life.rng.next_u32() as usize % n];
                self.write_cell(j % self.width, j / self.width, b_into, &mut None);
            }
            self.release(rule.release, x, y);
            return;
        }
    }

    /// Organic matter breaking down uses O₂ where it lies (Full mode only,
    /// no RNG), over `k` ticks.
    fn use_o2_for_decay(&mut self, m: usize, x: usize, y: usize, k: u16) {
        if self.life.flags[m] & (POLLUTANT | FOOD) == 0 {
            return;
        }
        #[allow(clippy::cast_precision_loss)] // small constant
        let used = self.life.eco.full.o2.decay * f32::from(k) / super::TICKS_PER_SECOND as f32;
        if let Some(o2) = self.life.field_mut(FieldKind::O2) {
            o2.add_at_cell(x, y, -used);
        }
    }

    fn decay_cell(&mut self, i: usize, into: MaterialId) {
        let band = self.powder_band(i).filter(|_| self.can_band_powder(into));
        self.write_cell(i % self.width, i / self.width, into, &mut None);
        if let Some(band) = band {
            self.powder_bands.insert(i, band);
        }
    }

    /// Effective decay age increment for material `m` over `k` ticks:
    /// pollutants break down faster with a mature running filter (DV3).
    fn decay_step(&self, m: usize, k: u16) -> u16 {
        if self.life.flags[m] & POLLUTANT == 0 {
            return k;
        }
        let bio = self.filter_bio_capacity();
        if bio <= 0.0 {
            return k;
        }
        let boost = 1.0 + self.life.eco.filtration.waste_boost * bio;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to u16
        let scaled = (f64::from(k) * f64::from(boost))
            .round()
            .clamp(f64::from(k), f64::from(u16::MAX)) as u16;
        scaled
    }

    /// Tries `[[grow]]` rule `r` of the living cell `cell` at index `i`,
    /// acting for `k` ticks. Returns whether it grew.
    #[allow(clippy::many_single_char_names)] // cell maths
    fn grow(&mut self, i: usize, cell: Cell, r: usize, k: u16) -> bool {
        let g = self.life.eco.behaviour[usize::from(cell.material.0)].grows[r];
        let (x, y) = (i % self.width, i / self.width);
        let count = if g.makes == cell.material {
            cell.state.saturating_add(1)
        } else {
            1
        };
        if count > g.max || !self.gates_open(g.needs, x, y) {
            return false;
        }
        let mut found = [0usize; 4];
        let mut n = 0;
        for (bit, &(dx, dy)) in DIRS.iter().enumerate() {
            if g.dirs & (1 << bit) == 0 {
                continue;
            }
            let Some(j) = self.at(x, y, dx, dy) else {
                continue;
            };
            if !g.into.contains(self.cells[j].material) {
                continue;
            }
            if !g.touching.is_empty() || g.alone {
                let (jx, jy) = (j % self.width, j / self.width);
                let (mut touches, mut lonely) = (g.touching.is_empty(), true);
                for &(ex, ey) in &DIRS {
                    let Some(e) = self.at(jx, jy, ex, ey).filter(|&e| e != i) else {
                        continue;
                    };
                    let em = self.cells[e].material;
                    touches |= g.touching.contains(em);
                    lonely &= em != g.makes;
                }
                if !touches || (g.alone && !lonely) {
                    continue;
                }
            }
            found[n] = j;
            n += 1;
        }
        if n == 0 {
            return false;
        }
        let keep = if g.boost.is_some_and(|b| self.gate_open(b, x, y)) {
            g.keep_boosted
        } else {
            g.keep_per_tick
        };
        if !self.life.chance(1.0 - powu(keep, k)) {
            return false;
        }
        let j = found[self.life.rng.next_u32() as usize % n];
        self.write_cell(j % self.width, j / self.width, g.makes, &mut None);
        self.cells[j].state = count;
        if let Some(b) = g.becomes {
            self.write_cell(x, y, b, &mut None);
            self.cells[i].state = 1;
        }
        if let Some(c) = g.consume
            && let Some(field) = self.life.field_mut(c.field)
        {
            field.add_at_cell(x, y, -c.amount);
        }
        true
    }

    /// The retired algae spawn rule drew once to round its attempt count
    /// and once per attempt before plant growth. Preserve that position
    /// in the shared stream so unchanged planted scenes keep their layout.
    fn preserve_plant_seed_sequence(&mut self) {
        const LEGACY_SPAWNS_PER_COLUMN: f64 = 0.2_f32 as f64 / (64.0 * 20.0);
        if self.plant_count() == 0 || self.legacy_algae.is_none() || self.life.eco.algae.is_none() {
            return;
        }
        #[allow(clippy::cast_precision_loss)] // width <= MAX_SIDE
        let expected = LEGACY_SPAWNS_PER_COLUMN * self.width as f64;
        let round_up = self.life.chance(expected.fract());
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=2 at MAX_SIDE
        let draws = expected as u64 + u64::from(round_up);
        self.life.rng.advance(draws);
    }

    /// Spores: each `[[spawn]]` makes its attempts for this tick, each at a
    /// random column's first non-fluid cell.
    fn run_spawns(&mut self) {
        for s in 0..self.life.eco.spawns.len() {
            let sp = self.life.eco.spawns[s];
            #[allow(clippy::cast_precision_loss)] // width ≤ 8192
            let expected = sp.per_column_tick * self.width as f64;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // ≤ width
            let mut n = expected.floor() as usize;
            if self.life.chance(expected.fract()) {
                n += 1;
            }
            for _ in 0..n {
                let x = self.life.rng.next_u32() as usize % self.width;
                self.try_spawn(s, x);
            }
        }
    }

    fn try_spawn(&mut self, rule: usize, x: usize) {
        let sp = self.life.eco.spawns[rule];
        if let Some(y) =
            (0..self.height).find(|&y| !self.is_fluid(self.cells[y * self.width + x].material))
            && y > 0
            && sp.on.contains(self.cells[y * self.width + x].material)
            && Some(self.cells[(y - 1) * self.width + x].material) == self.life.water
            && self.gates_open(sp.when, x, y - 1)
        {
            self.write_cell(x, y - 1, sp.material, &mut None);
        }
    }

    /// A field disabled in Simple mode reads as zero, as out-of-range
    /// cells do.
    fn gate_open(&self, g: Gate, x: usize, y: usize) -> bool {
        g.holds(
            self.life
                .field(g.field)
                .map_or(0.0, |field| field.at_cell(x, y)),
        )
    }

    fn gates_open(&self, gates: Gates, x: usize, y: usize) -> bool {
        gates.iter().all(|g| self.gate_open(g, x, y))
    }

    fn release(&mut self, r: Option<Release>, x: usize, y: usize) {
        if let Some(r) = r
            && let Some(field) = self.life.field_mut(r.field)
        {
            field.add_at_cell(x, y, r.amount);
        }
    }

    /// Bubblers and air-driven prefab devices (e.g. sponge filters, DV4):
    /// each emitter cell with water above releases a bubble at its configured
    /// rate (scaled by the device's flow factor for prefab filters). A bubble
    /// turns into air when it pops at the surface, so to keep the water level,
    /// each release turns the first air cell above it back into water. In a
    /// tank full to the lid there is no air to return until the first bubbles
    /// pop there, so those first releases cost a cell of water each.
    fn run_devices(&mut self) {
        let cfg = self.life.eco.bubbler;
        let (Some(emits), Some(water)) = (cfg.emits, self.life.water) else {
            return;
        };
        // Legacy bubbler cells.
        if let Some(bubbler) = cfg.material
            && self.life.devices.total > 0
        {
            let p = f64::from(cfg.rate) / f64::from(super::TICKS_PER_SECOND);
            let mut batch = mem::take(&mut self.life.batch);
            batch.clear();
            for list in &self.life.devices.lists {
                batch.extend_from_slice(list);
            }
            for &i in &batch {
                let i = i as usize;
                if self.cells[i].material != bubbler {
                    continue;
                }
                let (x, y) = (i % self.width, i / self.width);
                self.emit_bubble_above(x, y, p, emits, water);
            }
            self.life.batch = batch;
        }
        // Air-driven prefab devices (DV4 sponge filter, later DV7 prefab bubbler).
        if !self.devices.is_empty() || !self.ornament_emitters.is_empty() {
            let floor = self.life.eco.filtration.clog_floor;
            let mut outlets = mem::take(&mut self.life.bubble_outlets);
            outlets.clear();
            for d in self.devices.values() {
                let art = self.devices.kinds().for_device(d);
                if art.bubble_rate <= 0.0 || art.bubble_outlets.is_empty() {
                    continue;
                }
                let p = f64::from(art.bubble_rate * d.flow_factor_with(floor))
                    / f64::from(super::TICKS_PER_SECOND);
                for (bx, by) in d.bubble_outlets(art) {
                    if let Some(y) = by.checked_sub(1) {
                        outlets.push((bx, y, p));
                    }
                }
            }
            if !self.ornament_emitters.is_empty() {
                let rate = self
                    .devices
                    .kinds()
                    .get(crate::DeviceKind::Bubbler)
                    .bubble_rate;
                let p = f64::from(rate) / f64::from(super::TICKS_PER_SECOND);
                outlets.extend(self.ornament_bubble_cells().map(|(x, y)| (x, y, p)));
            }
            for &(x, y, p) in &outlets {
                self.emit_bubble_at(x, y, p, emits, water);
            }
            self.life.bubble_outlets = outlets;
        }
    }

    /// Attempts to emit one bubble into the water cell directly above `(x, y)`
    /// with probability `p`, conserving the tank water level against air above.
    fn emit_bubble_above(
        &mut self,
        x: usize,
        y: usize,
        p: f64,
        emits: MaterialId,
        water: MaterialId,
    ) {
        if let Some(y) = y.checked_sub(1) {
            self.emit_bubble_at(x, y, p, emits, water);
        }
    }

    fn emit_bubble_at(&mut self, x: usize, y: usize, p: f64, emits: MaterialId, water: MaterialId) {
        if self.cell(x, y).is_none_or(|c| c.material != water) || !self.life.chance(p) {
            return;
        }
        self.write_cell(x, y, emits, &mut None);
        self.aerate_at(x, y);
        if let Some(air) = self.life.air
            && let Some(top) = (0..y)
                .rev()
                .find(|&ty| self.cells[ty * self.width + x].material == air)
        {
            self.write_cell(x, top, water, &mut None);
        }
    }

    /// Dissolves a little O₂ where a bubble is released into the water, in
    /// Full mode: the gap to saturation closes by `bubble_exchange`. It rides
    /// on the release the bubbler already rolled, so it draws no RNG.
    fn aerate_at(&mut self, x: usize, y: usize) {
        // Simple mode has no O₂ field: leave before copying the settings.
        if self.life.full_fields.is_none() {
            return;
        }
        let cfg = self.life.eco.full;
        let Some(i) = FieldKind::O2.full_index() else {
            return;
        };
        let saturation = cfg.replacement[i];
        if let Some(o2) = self.life.field_mut(FieldKind::O2) {
            let gap = saturation - o2.at_cell(x, y);
            if gap > 0.0 {
                o2.add_at_cell(x, y, gap * cfg.o2.bubble_exchange);
            }
        }
    }

    /// Marks the current for a rebuild after this tick's device edits.
    pub(super) fn mark_devices_dirty(&mut self) {
        self.life.devices_dirty = true;
    }

    /// Marks every field block dirty and recomputes `blocked` without setting
    /// `blocked_flipped` (for load-time migration).
    pub(super) fn refresh_all_blocked(&mut self) {
        self.life.blocked_dirty.fill(true);
        self.life.any_blocked_dirty = true;
        self.refresh_blocked();
        self.life.blocked_flipped = false;
    }

    /// Recounts whether each dirty field block is blocked (mostly solid or
    /// completely air), setting `blocked_flipped` if any block changed state.
    pub(super) fn refresh_blocked(&mut self) {
        let life = &mut self.life;
        life.any_blocked_dirty = false;
        let fw = life.light.width();
        for (b, dirty) in life.blocked_dirty.iter_mut().enumerate() {
            if !mem::take(dirty) {
                continue;
            }
            let (x0, y0) = ((b % fw) * FIELD_SCALE, (b / fw) * FIELD_SCALE);
            let (x1, y1) = (
                (x0 + FIELD_SCALE).min(self.width),
                (y0 + FIELD_SCALE).min(self.height),
            );
            let area = (x1 - x0) * (y1 - y0);
            let (mut solid, mut air) = (0usize, 0usize);
            for y in y0..y1 {
                for c in &self.cells[y * self.width + x0..y * self.width + x1] {
                    let f = life.flags[usize::from(c.material.0)];
                    solid += usize::from(f & SOLID_BLOCKING != 0);
                    air += usize::from(f & AIR_CELL != 0);
                }
            }
            let is_blocked = solid * 2 > area || air == area;
            if life.blocked[b] != is_blocked {
                life.blocked[b] = is_blocked;
                life.blocked_flipped = true;
            }
        }
    }

    /// Flow vector at the open water cell immediately outside a device nozzle.
    pub(super) fn nozzle_flow(&self, x: usize, y: usize, dir: [f32; 2]) -> [f32; 2] {
        let life = &self.life;
        if life.current_blocks.is_empty() {
            return [0.0, 0.0];
        }
        let (fw, fh) = (life.light.width(), life.light.height());
        let Some((ox, oy)) =
            find_open(&life.blocked, fw, fh, x / FIELD_SCALE, y / FIELD_SCALE, dir)
        else {
            return [0.0, 0.0];
        };
        life.current[oy * fw + ox]
    }

    /// Rebuilds the 2D current field without waking resting fields or rafts
    /// (used after migrating legacy outlets on load so saved wake state stays
    /// intact).
    pub(super) fn recompute_current_quiet(&mut self) {
        self.recompute_current_inner(false);
    }

    /// Rebuilds the 2D current field from device nozzles (directed jets),
    /// device intakes (radial sinks) and any legacy filter outlet cells,
    /// then projects onto an obstacle- and wall-aware incompressible flow on
    /// the 1/8-resolution MAC grid so jets deflect off walls and rocks and
    /// circulate back towards intakes.
    pub(super) fn recompute_current(&mut self) {
        self.recompute_current_inner(true);
    }

    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // field maths
    fn recompute_current_inner(&mut self, wake: bool) {
        let device_flows = self.device_flows();
        self.devices.rebuilds += 1;
        let life = &mut self.life;
        life.current.fill([0.0, 0.0]);
        life.current_blocks.clear();
        life.has_seepage = false;
        life.surface_agitation.fill(0.0);
        life.has_surface_agitation = false;
        let outlet = life.eco.current.material;
        let cfg = life.eco.current;
        let (fw, fh) = (life.light.width(), life.light.height());
        let blocked = &life.blocked;
        // Whether a blocked field block is mostly substrate or device (which
        // water seeps through) rather than hard rock, wood or glass.
        let (cells, props, device_material, width, height) = (
            &self.cells,
            &self.props,
            self.devices.material(),
            self.width,
            self.height,
        );
        let flags = &life.flags;
        let permeable = |bx: usize, by: usize| {
            let (x0, y0) = (bx * FIELD_SCALE, by * FIELD_SCALE);
            let (x1, y1) = (
                (x0 + FIELD_SCALE).min(width),
                (y0 + FIELD_SCALE).min(height),
            );
            let (mut soft, mut hard) = (0usize, 0usize);
            for y in y0..y1 {
                for c in &cells[y * width + x0..y * width + x1] {
                    if flags[usize::from(c.material.0)] & SOLID_BLOCKING == 0 {
                        continue;
                    }
                    if props[usize::from(c.material.0)].class == MovementClass::Powder
                        || Some(c.material) == device_material
                    {
                        soft += 1;
                    } else {
                        hard += 1;
                    }
                }
            }
            soft > hard
        };

        // Directed outlets and paired per-device intakes, then any legacy
        // outlet cells.
        let mut jet_sources: Vec<(usize, usize, [f32; 2], f32)> = Vec::new();
        let mut intake_sources: Vec<(usize, usize, [f32; 2], f32, f32)> = Vec::new();
        // Down-flow through each substrate bed over a floor plate: `(block, share)`.
        let mut seepage: Vec<(usize, f32)> = Vec::new();
        let mut paired_flows = Vec::new();
        for (((nx, ny), dir), intakes, scale, reach_scale) in device_flows {
            let open_nozzle = find_open(blocked, fw, fh, nx / FIELD_SCALE, ny / FIELD_SCALE, dir);
            if let Some((ox, oy)) = open_nozzle {
                jet_sources.push((ox, oy, dir, scale));
            }
            // `(open block, inward direction, plate block row)`; the last is set
            // for an intake that draws down through a substrate bed.
            #[allow(clippy::type_complexity)] // local tuple of intake bookkeeping
            let mut open_intakes: Vec<((usize, usize), [f32; 2], Option<usize>)> =
                Vec::with_capacity(intakes.len());
            for ((ix, iy), outward, through_bed) in intakes {
                let (fx, fy) = (ix / FIELD_SCALE, iy / FIELD_SCALE);
                if through_bed {
                    // Walk up through the permeable bed to the open water
                    // above it, which is drawn back down into the bed.
                    let mut oy = fy;
                    let open = loop {
                        if !blocked[oy * fw + fx] {
                            break true;
                        }
                        if oy == 0 || !permeable(fx, oy) {
                            break false;
                        }
                        oy -= 1;
                    };
                    if open {
                        open_intakes.push(((fx, oy), [0.0, 1.0], Some(fy)));
                    }
                } else if let Some((ox, oy)) = find_open(blocked, fw, fh, fx, fy, outward) {
                    open_intakes.push(((ox, oy), [-outward[0], -outward[1]], None));
                }
            }
            if !open_intakes.is_empty() {
                #[allow(clippy::cast_precision_loss)] // small intake count
                let per_intake = scale / open_intakes.len() as f32;
                let down = (cfg.intake_speed * per_intake).min(cfg.speed);
                let mut cells = Vec::with_capacity(open_intakes.len());
                for ((ox, oy), inward, plate) in open_intakes {
                    intake_sources.push((ox, oy, inward, per_intake, reach_scale));
                    cells.push((ox, oy));
                    if let Some(fy) = plate {
                        seepage.extend(((oy + 1)..=fy).map(|by| (by * fw + ox, down)));
                    }
                }
                if let Some(nozzle_cell) = open_nozzle {
                    paired_flows.push((nozzle_cell, cells, scale));
                }
            }
        }
        let mut legacy = BTreeSet::new();
        for list in &life.devices.lists {
            for &i in list {
                let i = i as usize;
                if Some(self.cells[i].material) == outlet {
                    let x = i % self.width;
                    let right = 2 * x + 1 < self.width;
                    legacy.insert((i / self.width / FIELD_SCALE, x / FIELD_SCALE, right));
                }
            }
        }
        for (fy, fx, right) in legacy {
            let dir = [if right { 1.0 } else { -1.0 }, 0.0];
            if let Some((ox, oy)) = find_open(blocked, fw, fh, fx, fy, dir) {
                jet_sources.push((ox, oy, dir, 1.0));
            }
        }

        if jet_sources.is_empty() && intake_sources.is_empty() {
            if wake {
                life.wake_flow_fields();
                self.wake_rafts();
            }
            self.life.version += 1;
            return;
        }

        // Seed unoccluded open-water velocity from jets and intakes.
        let n_cells = fw * fh;
        let mut initial = vec![[0.0_f32; 2]; n_cells];
        let reach = (cfg.reach as usize).div_ceil(FIELD_SCALE).max(1);
        #[allow(clippy::cast_precision_loss)] // small counts
        let (reach_f, spread_f) = (reach as f32, cfg.spread as f32);
        for &(fx, fy, [dx, dy], scale) in &jet_sources {
            let y0 = fy.saturating_sub(reach);
            let y1 = (fy + reach).min(fh - 1);
            let x0 = fx.saturating_sub(reach);
            let x1 = (fx + reach).min(fw - 1);
            for by in y0..=y1 {
                for bx in x0..=x1 {
                    let b = by * fw + bx;
                    if blocked[b] {
                        continue;
                    }
                    #[allow(clippy::cast_precision_loss)] // field coords ≤ 1024
                    let (rx, ry) = (bx as f32 - fx as f32, by as f32 - fy as f32);
                    let along = rx * dx + ry * dy;
                    if along < 0.0 || along >= reach_f {
                        continue;
                    }
                    let across = (rx * -dy + ry * dx).abs();
                    let half = 1.0 + along / spread_f;
                    let transverse = (1.0 - across / (half + 0.5)).max(0.0);
                    if transverse <= 0.0 || !line_of_sight(blocked, fw, fx, fy, bx, by) {
                        continue;
                    }
                    let speed = cfg.speed * scale * (1.0 - along / reach_f) * transverse;
                    initial[b][0] += dx * speed;
                    initial[b][1] += dy * speed;
                }
            }
        }

        let mut target_div = vec![0.0_f32; n_cells];
        if cfg.intake_speed > 0.0 && cfg.intake_reach > 0 {
            let intake_reach = (cfg.intake_reach as usize).div_ceil(FIELD_SCALE).max(1);
            for &(fx, fy, [in_x, in_y], scale, reach_scale) in &intake_sources {
                #[allow(clippy::cast_precision_loss)] // small field dimensions
                let r_max = intake_reach as f32 * reach_scale;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let ireach = (r_max.ceil() as usize).min(fw.max(fh));
                let y0 = fy.saturating_sub(ireach);
                let y1 = (fy + ireach).min(fh - 1);
                let x0 = fx.saturating_sub(ireach);
                let x1 = (fx + ireach).min(fw - 1);
                for by in y0..=y1 {
                    for bx in x0..=x1 {
                        let b = by * fw + bx;
                        if blocked[b] {
                            continue;
                        }
                        #[allow(clippy::cast_precision_loss)] // field coords ≤ 1024
                        let (rx, ry) = (fx as f32 - bx as f32, fy as f32 - by as f32);
                        let dist = (rx * rx + ry * ry).sqrt();
                        if dist == 0.0 {
                            initial[b][0] += in_x * cfg.intake_speed * scale * 0.5;
                            initial[b][1] += in_y * cfg.intake_speed * scale * 0.5;
                        } else if dist < r_max && line_of_sight(blocked, fw, fx, fy, bx, by) {
                            let speed = cfg.intake_speed * scale * (1.0 - dist / r_max);
                            initial[b][0] += (rx / dist) * speed;
                            initial[b][1] += (ry / dist) * speed;
                        }
                    }
                }
            }
            // Pair each device's nozzle (+q) with its own open intakes (-q / n)
            // and zero out net divergence per connected open-water chamber.
            for ((nx, ny), open_intakes, scale) in paired_flows {
                let q = cfg.intake_speed * scale;
                #[allow(clippy::cast_precision_loss)] // small intake count
                let share = q / open_intakes.len() as f32;
                target_div[ny * fw + nx] += q;
                for (ix, iy) in open_intakes {
                    target_div[iy * fw + ix] -= share;
                }
            }
            balance_divergence(blocked, fw, fh, &mut target_div);
        }

        // Transfer seeded velocities onto open-to-open MAC faces (all tank wall
        // and blocked-cell faces stay strictly 0.0).
        let (mut u, mut v) = seed_mac_faces(blocked, fw, fh, &initial);
        project_mac_flow(blocked, fw, fh, &mut u, &mut v, &target_div);

        // Average MAC faces back to cell-centred 2D vectors; blocked cells stay 0.
        for y in 0..fh {
            for x in 0..fw {
                let b = y * fw + x;
                if blocked[b] {
                    continue;
                }
                let vx = f32::midpoint(u[y * (fw + 1) + x], u[y * (fw + 1) + x + 1]);
                let vy = f32::midpoint(v[y * fw + x], v[(y + 1) * fw + x]);
                let mag = (vx * vx + vy * vy).sqrt();
                let (vx, vy) = if mag > cfg.speed {
                    let s = cfg.speed / mag;
                    (vx * s, vy * s)
                } else {
                    (vx, vy)
                };
                life.current[b] = [vx, vy];
                if mag >= MIN_CURRENT {
                    life.current_blocks.push(b);
                }
            }
        }
        // Seepage down through the substrate bed over a floor plate: the
        // permeable blocks the projection left at rest carry the down-flow, so
        // the field and the Flow overlay show it into the plate (these blocks
        // hold only settled substrate, so they stay out of `current_blocks`
        // and cost nothing per tick).
        life.has_seepage = !seepage.is_empty();
        for (b, down) in seepage {
            life.current[b][1] = (life.current[b][1] + down).min(cfg.speed);
        }
        // Surface agitation from strong current at the water-air boundary
        // (zero when the tank is brim-full or completely dry).
        if self.surface_row > 0 && self.surface_row < self.height {
            let sy = self.surface_row / FIELD_SCALE;
            let thresh = cfg.surface_ripple_speed;
            let denom = (cfg.speed - thresh).max(f32::EPSILON);
            for x in 0..fw {
                let b = sy * fw + x;
                if blocked[b] {
                    continue;
                }
                let [vx, vy] = life.current[b];
                let mag = (vx * vx + vy * vy).sqrt();
                if mag > thresh {
                    life.surface_agitation[x] = ((mag - thresh) / denom).clamp(0.0, 1.0);
                    life.has_surface_agitation = true;
                }
            }
        }
        // A resting field may now be carried by the new current, and a
        // resting floater set drifting (T6c part 2).
        if wake {
            life.wake_flow_fields();
            self.wake_rafts();
        }
        self.life.version += 1;
    }

    /// The 2D current at cell `(x, y)`, `[vx, vy]` in cells per second (`+x`
    /// rightwards, `+y` downwards; `[0, 0]` outside the grid or with no current).
    pub(super) fn current_at_cell(&self, x: usize, y: usize) -> [f32; 2] {
        let life = &self.life;
        if life.current_blocks.is_empty() && !life.has_seepage {
            return [0.0, 0.0];
        }
        let fw = life.light.width();
        let (fx, fy) = (x / FIELD_SCALE, y / FIELD_SCALE);
        if fx < fw && fy < life.light.height() {
            life.current[fy * fw + fx]
        } else {
            [0.0, 0.0]
        }
    }

    /// Recounts carryable cells in field blocks that changed since the last
    /// refresh, keeping `movers` and `total_movers` exact.
    fn refresh_movers(&mut self) {
        let life = &mut self.life;
        life.any_movers_dirty = false;
        let fw = life.light.width();
        for (b, dirty) in life.movers_dirty.iter_mut().enumerate() {
            if !mem::take(dirty) {
                continue;
            }
            let (x0, y0) = ((b % fw) * FIELD_SCALE, (b / fw) * FIELD_SCALE);
            let (x1, y1) = (
                (x0 + FIELD_SCALE).min(self.width),
                (y0 + FIELD_SCALE).min(self.height),
            );
            let mut count = 0u8;
            for y in y0..y1 {
                for c in &self.cells[y * self.width + x0..y * self.width + x1] {
                    count += u8::from(life.flags[usize::from(c.material.0)] & CARRYABLE != 0);
                }
            }
            let prev = usize::from(life.movers[b]);
            life.movers[b] = count;
            life.total_movers = life.total_movers + usize::from(count) - prev;
        }
    }

    /// Moves carryable cells (floaters, non-water dense liquids and light
    /// loose powders) along the 2D current: each axis steps with probability
    /// `|v| / 20` per tick. Water itself is the medium and never starts a swap,
    /// and blocks with no carryable cells are skipped altogether, so a settled
    /// tank pays nothing. Sweeps run upstream on both axes so a carried cell
    /// moves at most once per tick and a blob moves together.
    #[allow(clippy::many_single_char_names)] // cell maths
    fn run_current(&mut self) {
        if self.life.current_blocks.is_empty() {
            return;
        }
        if self.life.any_movers_dirty {
            self.refresh_movers();
        }
        if self.life.total_movers == 0 {
            return;
        }
        // Use a dedicated per-tick odd stamp so cells pushed across an 8x8
        // block boundary downstream are never stepped twice in one tick.
        self.stamp = self.stamp.wrapping_add(1);
        let fw = self.life.light.width();
        let blocks = mem::take(&mut self.life.current_blocks);
        for &b in &blocks {
            if self.life.movers[b] == 0 {
                continue;
            }
            self.life.current_scans += 1;
            let [vx, vy] = self.life.current[b];
            let px = f64::from(vx.abs()) / f64::from(super::TICKS_PER_SECOND);
            let py = f64::from(vy.abs()) / f64::from(super::TICKS_PER_SECOND);
            let dir_x: isize = if vx > 0.0 {
                1
            } else if vx < 0.0 {
                -1
            } else {
                0
            };
            let dir_y: isize = if vy > 0.0 {
                1
            } else if vy < 0.0 {
                -1
            } else {
                0
            };
            let (x0, y0) = ((b % fw) * FIELD_SCALE, (b / fw) * FIELD_SCALE);
            let (x1, y1) = (
                (x0 + FIELD_SCALE).min(self.width),
                (y0 + FIELD_SCALE).min(self.height),
            );
            for ky in 0..y1 - y0 {
                let y = if dir_y > 0 { y1 - 1 - ky } else { y0 + ky };
                for kx in 0..x1 - x0 {
                    let x = if dir_x > 0 { x1 - 1 - kx } else { x0 + kx };
                    let i = y * self.width + x;
                    if self.moved[i] == self.stamp {
                        continue;
                    }
                    let m = self.cells[i].material;
                    if self.life.flags[usize::from(m.0)] & CARRYABLE == 0 {
                        continue;
                    }
                    let floating = self.props[usize::from(m.0)].class == MovementClass::Floating;
                    let submerged = floating
                        && self.at(x, y, 0, -1).is_some_and(|a| {
                            self.life.flags[usize::from(self.cells[a].material.0)] & WATERY != 0
                        });
                    let dx = if dir_x != 0 && self.life.chance(px) {
                        dir_x
                    } else {
                        0
                    };
                    let dy = if dir_y != 0 && (!floating || submerged) && self.life.chance(py) {
                        dir_y
                    } else {
                        0
                    };
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let tries = if dx != 0 && dy != 0 {
                        [(dx, dy), (dx, 0), (0, dy)]
                    } else {
                        [(dx, dy), (0, 0), (0, 0)]
                    };
                    for (sx, sy) in tries {
                        if sx == 0 && sy == 0 {
                            continue;
                        }
                        let Some(j) = self.at(x, y, sx, sy) else {
                            continue;
                        };
                        let t = self.cells[j].material;
                        let t_watery = self.life.flags[usize::from(t.0)] & WATERY != 0;
                        let ok = t != m
                            && self.props[usize::from(t.0)].class == MovementClass::Liquid
                            && if floating {
                                t_watery == submerged
                            } else {
                                t_watery
                            };
                        if ok {
                            self.swap_substrate(i, j);
                            break;
                        }
                    }
                }
            }
        }
        self.life.current_blocks = blocks;
    }

    fn step_fields(&mut self) {
        self.refresh_light();
        let co2_decay = if self.life.full_fields.is_some() {
            self.respire_creatures();
            self.exchange_surface_gases();
            self.exchange_heat();
            0.0
        } else {
            self.life.eco.co2.decay
        };
        let life = &mut self.life;
        let current: &[[f32; 2]] = if life.current_blocks.is_empty() {
            &[]
        } else {
            &life.current
        };
        let (n, c) = (life.eco.nutrient, life.eco.co2);
        let a = life.nutrient.step(n.diffusion, n.decay, current);
        let b = life.co2.step(c.diffusion, co2_decay, current);
        if a || b {
            life.version += 1;
        }
        if let Some(fields) = &mut life.full_fields {
            for (field, diffusion) in fields.iter_mut().zip(life.eco.full.diffusion) {
                field.step(diffusion, 0.0, current);
            }
        }
    }

    /// Exchanges gas through the top water layer: excess CO₂ vents, and O₂
    /// moves towards saturation from either side. Reuses the filter's cached
    /// surface-ripple strength so calm and agitated columns can differ.
    fn exchange_surface_gases(&mut self) {
        // No surface when the tank is brim-full (row 0) or has no water.
        if self.surface_row == 0 || self.surface_row >= self.height {
            return;
        }
        let life = &mut self.life;
        let cfg = life.eco.full;
        let o2_index = FieldKind::O2.full_index();
        // Replacement water is saturated.
        let saturation = o2_index.map_or(0.0, |i| cfg.replacement[i]);
        let mut o2 = o2_index.and_then(|i| Some(&mut life.full_fields.as_mut()?[i]));
        let fy = self.surface_row / FIELD_SCALE;
        let row_start = fy * life.co2.width();
        for (fx, &agitation) in life.surface_agitation.iter().enumerate() {
            let index = row_start + fx;
            let (_, watery, _) = life.opacity[index];
            if watery == 0.0 {
                continue;
            }
            let previous = life.co2.values()[index];
            let excess = previous - cfg.co2.surface_equilibrium;
            if excess > 0.0 {
                let fraction = ((cfg.co2.surface_outgassing
                    + cfg.co2.agitation_outgassing * agitation)
                    * FIELD_DT)
                    .min(1.0);
                let next = previous - excess * fraction;
                if next < previous {
                    life.co2.set(index, next);
                    life.co2.wake();
                }
            }
            if let Some(o2) = o2.as_deref_mut() {
                let previous = o2.values()[index];
                let fraction = ((cfg.o2.surface_exchange + cfg.o2.agitation_exchange * agitation)
                    * FIELD_DT)
                    .min(1.0);
                // Rounding near saturation can leave the value unchanged: let
                // the field rest rather than waking it every step.
                let next = previous + (saturation - previous) * fraction;
                if next.to_bits() != previous.to_bits() {
                    o2.set(index, next);
                    o2.wake();
                }
            }
        }
    }

    /// Exchanges heat with the room and runs the heaters, on live ticks only
    /// (away-time catch-up applies diffusion and the current alone, as for
    /// gases). The water closes a fraction of its gap to ambient through
    /// the surface row and the side and bottom walls, so a tank with no
    /// heater settles at room temperature; each heater then warms it
    /// ([`Self::run_heaters`]). Each cell is updated once from its previous
    /// value and written only when its bits change, so the field rests when
    /// nothing moves it.
    ///
    /// Unlike the gas exchange this runs on every field step in Full mode,
    /// resting field or not: a resting tank away from ambient must still
    /// drain through its walls, and a pass that changes no bits allocates
    /// nothing and wakes no chunks. Only water exchanges, in proportion to
    /// the cell's wet fraction; cells above the waterline and solid cells
    /// never exchange with the room, so they cool only by diffusion into the
    /// water.
    fn exchange_heat(&mut self) {
        let Some(index) = FieldKind::Temperature.full_index() else {
            return;
        };
        let (surface_row, height) = (self.surface_row, self.height);
        let life = &mut self.life;
        let cfg = life.eco.full;
        let t = cfg.temperature;
        let ambient = cfg.replacement[index];
        let (opacity, Some(fields)) = (&life.opacity, life.full_fields.as_mut()) else {
            return;
        };
        let field = &mut fields[index];
        let (fw, fh) = (field.width(), field.height());
        // A brim-full tank (row 0) has no surface; its walls still exchange.
        let surface_fy =
            (surface_row > 0 && surface_row < height).then_some(surface_row / FIELD_SCALE);
        let visit = |field: &mut Field, fx: usize, fy: usize, edge: f32| {
            let at = fy * fw + fx;
            let wall = if fx == 0 || fx + 1 == fw {
                t.wall_exchange
            } else {
                0.0
            };
            // Only water exchanges heat with the room: a cell the waterline
            // splits exchanges in proportion to its wet fraction.
            let wet = opacity[at].1;
            let fraction = if wet == 0.0 {
                0.0
            } else {
                ((edge + wall) * wet * FIELD_DT).min(1.0)
            };
            let previous = field.values()[at];
            let next = previous + (ambient - previous) * fraction;
            if next.to_bits() != previous.to_bits() {
                field.set(at, next);
                field.wake();
            }
        };
        for fy in 0..fh {
            let mut edge = 0.0;
            if surface_fy == Some(fy) {
                edge += t.surface_exchange;
            }
            if fy + 1 == fh {
                edge += t.bottom_exchange;
            }
            if edge > 0.0 {
                for fx in 0..fw {
                    visit(field, fx, fy, edge);
                }
            } else {
                // Only the side walls can exchange heat in this row.
                visit(field, 0, fy, edge);
                if fw > 1 {
                    visit(field, fw - 1, fy, edge);
                }
            }
        }
        self.run_heaters(index);
    }

    /// Runs each heater's thermostat on the temperature field (`index` in the
    /// Full fields). A heater switches on when its sensing cell, the field
    /// cell at the middle of its tube, is more than [`HEATER_BAND`] below its
    /// target, and stays on until a step's heat brings that cell up to the
    /// target (a thermostat's hysteresis: each step's diffusion and room
    /// exchange leave the cell a little short of it, so the check is made
    /// once the heat is added). While on it adds
    /// `heater_rate_per_watt × watts × FIELD_DT` degrees, shared among its
    /// footprint cells, to the cells it covers, never taking one above the
    /// target; its `heating` flag, the lamp, is set for each step it adds
    /// heat. It never cools. A value is written, and the field woken, only
    /// when its bits change, so this adds no allocation, no `fields_version`
    /// bump and no chunk wakeup.
    fn run_heaters(&mut self, index: usize) {
        let rate = self.life.eco.full.temperature.heater_rate_per_watt * FIELD_DT;
        let Some(fields) = self.life.full_fields.as_mut() else {
            return;
        };
        let field = &mut fields[index];
        let fw = field.width();
        let devices = &mut self.devices;
        let (kinds, table) = (&devices.kinds, &mut devices.table);
        for d in table.values_mut() {
            let art = kinds.for_device(d);
            if !art.is_heater() {
                continue;
            }
            let lit = d.heating;
            // The middle of its tube, in its box (a heater doesn't stretch).
            let sense =
                (d.y + art.size.1 / 2) / FIELD_SCALE * fw + (d.x + art.size.0 / 2) / FIELD_SCALE;
            // A heater that is calling for heat goes on until the target; an
            // idle one waits for the water to fall below the band.
            let limit = if d.calling {
                d.target
            } else {
                d.target - HEATER_BAND
            };
            d.heating = field.values()[sense] < limit;
            devices.lamp_changes += u64::from(lit != d.heating);
            if !d.heating {
                d.calling = false;
                continue;
            }
            #[allow(clippy::cast_precision_loss)] // a device has at most a few thousand cells
            let heat = rate * art.watts / art.cells as f32;
            for (x, y) in d.cells(art) {
                let at = y / FIELD_SCALE * fw + x / FIELD_SCALE;
                let previous = field.values()[at];
                if previous < d.target {
                    let next = (previous + heat).min(d.target);
                    if next.to_bits() != previous.to_bits() {
                        field.set(at, next);
                        field.wake();
                    }
                }
            }
            // Heat is added last, so the cell reads the target exactly once
            // the heater has caught up (the next step's diffusion and room
            // exchange pull it a little below again): the cycle ends there.
            d.calling = field.values()[sense] < d.target;
        }
    }

    pub(super) fn catch_up_fields(&mut self, start: u64) {
        let steps = u32::try_from(self.tick / FIELD_EVERY - start / FIELD_EVERY).unwrap_or(0);
        let life = &mut self.life;
        let (n, c) = (life.eco.nutrient, life.eco.co2);
        let a = life.nutrient.catch_up(n.diffusion, n.decay, steps);
        // Full-mode gas exchange runs on live ticks, like device activity.
        let decay = if life.full_fields.is_some() {
            0.0
        } else {
            c.decay
        };
        let b = life.co2.catch_up(c.diffusion, decay, steps);
        if a || b {
            life.version += 1;
        }
        if let Some(fields) = &mut life.full_fields {
            for (field, diffusion) in fields.iter_mut().zip(life.eco.full.diffusion) {
                field.catch_up(diffusion, 0.0, steps);
            }
        }
    }

    pub(super) fn mark_film_light_dirty(&mut self, block: usize) {
        self.life.opacity_dirty[block] = true;
        self.life.any_opacity_dirty = true;
    }

    pub(super) fn algae_field_water(&self, block: usize) -> usize {
        usize::from(self.life.film_water[block])
    }

    pub(super) fn algae_water_cells(&self) -> usize {
        self.life.film_water_total
    }

    fn refresh_light(&mut self) {
        // Cells changed since the registries were refreshed this tick
        // (plants growing, spawns) are counted now too, as a tank loaded
        // from a save counts every block at its first step: otherwise a
        // loaded tank's light runs a step ahead of the tank that saved it.
        let fw = self.life.light.width();
        for c in &self.chunks {
            let r = c.changed_next;
            if r.is_empty() {
                continue;
            }
            for fy in r.y0 / FIELD_SCALE..=(r.y1 - 1) / FIELD_SCALE {
                for fx in r.x0 / FIELD_SCALE..=(r.x1 - 1) / FIELD_SCALE {
                    self.life.opacity_dirty[fy * fw + fx] = true;
                }
            }
            self.life.any_opacity_dirty = true;
        }
        self.refresh_light_if_dirty();
    }

    pub(super) fn refresh_light_if_dirty(&mut self) {
        if self.life.any_opacity_dirty {
            self.update_light();
        }
    }

    /// Recounts opaque and watery cells in the dirty field cells and
    /// recomputes light down every column that had one and in from the
    /// side panes along every row that had one.
    fn update_light(&mut self) {
        let life = &mut self.life;
        life.any_opacity_dirty = false;
        let (fw, fh) = (life.light.width(), life.light.height());
        let mut columns = mem::take(&mut life.columns);
        columns.clear();
        columns.resize(fw, false);
        let mut rows = mem::take(&mut life.rows);
        rows.clear();
        rows.resize(fh, false);
        for b in 0..fw * fh {
            if !mem::take(&mut life.opacity_dirty[b]) {
                continue;
            }
            columns[b % fw] = true;
            rows[b / fw] = true;
            let (fx, fy) = (b % fw, b / fw);
            let (water, frac) = count_block(
                &self.cells,
                &self.algae.coat,
                (&life.opacity_of, &life.flags),
                life.water,
                (self.width, self.height),
                (fx, fy),
            );
            life.film_water_total =
                life.film_water_total + usize::from(water) - usize::from(life.film_water[b]);
            life.film_water[b] = water;
            if water == 0 && self.algae.glass != 0 {
                self.algae.clear_dry_glass(b, fw);
            }
            life.opacity[b] = frac;
        }
        let cfg = life.eco.light;
        let mut changed = false;
        if cfg.side == 0.0 {
            // No side light: the light from the top alone, written down the
            // dirty columns, and nothing is kept beyond the light itself.
            for (fx, _) in columns.iter().enumerate().filter(|(_, d)| **d) {
                let mut l = cfg.surface;
                for fy in 0..fh {
                    let b = fy * fw + fx;
                    if life.light.values()[b].to_bits() != l.to_bits() {
                        life.light.set(b, l);
                        changed = true;
                    }
                    let (o, w, film) = life.opacity[b];
                    l *= cfg.clear(o, w, film);
                }
            }
            life.rows = rows;
            life.columns = columns;
            if changed {
                life.version += 1;
            }
            return;
        }
        let attenuate = |l: f32, (o, w, film): (f32, f32, f32)| l * cfg.clear(o, w, film);
        // A cell's light is the top light and both side lights, up to the
        // light at the surface. Written only when it changed.
        let mut put = |life: &mut Life, b: usize| {
            let l = (life.light_top[b] + life.light_side[b]).min(cfg.surface);
            if life.light.values()[b].to_bits() != l.to_bits() {
                life.light.set(b, l);
                changed = true;
            }
        };
        // Light from the top, down each dirty column. A cell in a clean row
        // has its side light already.
        for (fx, _) in columns.iter().enumerate().filter(|(_, d)| **d) {
            let mut l = cfg.surface;
            for (fy, &row_dirty) in rows.iter().enumerate() {
                let b = fy * fw + fx;
                life.light_top[b] = l;
                l = attenuate(l, life.opacity[b]);
                if !row_dirty {
                    put(life, b);
                }
            }
        }
        // Light from the panes, along each dirty row: in from the left
        // pane, and in from the right pane, each losing light cell by cell.
        // Every cell of the row now has its top light too.
        for (fy, _) in rows.iter().enumerate().filter(|(_, d)| **d) {
            let row = fy * fw..(fy + 1) * fw;
            let mut l = cfg.side;
            for b in row.clone() {
                life.light_side[b] = l;
                l = attenuate(l, life.opacity[b]);
            }
            let mut l = cfg.side;
            for b in row.clone().rev() {
                life.light_side[b] += l;
                l = attenuate(l, life.opacity[b]);
            }
            for b in row {
                put(life, b);
            }
        }
        life.rows = rows;
        life.columns = columns;
        if changed {
            life.version += 1;
        }
    }

    /// The fraction of the light that gets through field cell `(fx, fy)`,
    /// counted from its cells now (not from what the light field last
    /// counted), by the rule the light field itself uses.
    pub(crate) fn light_clear(&self, fx: usize, fy: usize) -> f32 {
        let (_, (o, w, film)) = count_block(
            &self.cells,
            &self.algae.coat,
            (&self.life.opacity_of, &self.life.flags),
            self.life.water,
            (self.width, self.height),
            (fx, fy),
        );
        self.life.eco.light.clear(o, w, film)
    }
}

/// Counts field cell `(fx, fy)` of a `width` × `height` grid, returning how
/// many of its cells are water (for surface film) and the fractions of
/// opaque, watery and algae-coated cells that the light attenuates by.
fn count_block(
    cells: &[Cell],
    coat: &[u8],
    (opacity_of, flags): (&[u8], &[u8]),
    water: Option<MaterialId>,
    (width, height): (usize, usize),
    (fx, fy): (usize, usize),
) -> (u8, (f32, f32, f32)) {
    let (x0, y0) = (fx * FIELD_SCALE, fy * FIELD_SCALE);
    let (x1, y1) = (
        (x0 + FIELD_SCALE).min(width),
        (y0 + FIELD_SCALE).min(height),
    );
    let (mut opaque, mut watery, mut film, mut water_cells) = (0u32, 0u32, 0u32, 0u8);
    for y in y0..y1 {
        for i in y * width + x0..y * width + x1 {
            let m = usize::from(cells[i].material.0);
            opaque += u32::from(opacity_of[m]);
            watery += u32::from(flags[m] & WATERY != 0);
            water_cells += u8::from(Some(cells[i].material) == water);
            film += u32::from(coat[i] & super::algae::DENSITY_MASK);
        }
    }
    #[allow(clippy::cast_precision_loss)] // ≤ 64
    let area = ((x1 - x0) * (y1 - y0)) as f32;
    #[allow(clippy::cast_precision_loss)] // ≤ 64 × 255
    let frac = (
        opaque as f32 / (area * 255.0),
        watery as f32 / area,
        film as f32 / (area * 15.0),
    );
    (water_cells, frac)
}

/// Finds an open (non-blocked) field cell at `(fx, fy)` or one step along
/// `dir` (stepping out of the device's own block without jumping over an
/// external obstacle).
fn find_open(
    blocked: &[bool],
    fw: usize,
    fh: usize,
    fx: usize,
    fy: usize,
    [dx, dy]: [f32; 2],
) -> Option<(usize, usize)> {
    #[allow(clippy::cast_possible_truncation)] // unit vector rounded to -1..=1
    let (sx, sy) = (dx.round() as isize, dy.round() as isize);
    for step in 0..=1isize {
        let Some(x) = fx.checked_add_signed(sx * step) else {
            break;
        };
        let Some(y) = fy.checked_add_signed(sy * step) else {
            break;
        };
        if x >= fw || y >= fh {
            break;
        }
        if !blocked[y * fw + x] {
            return Some((x, y));
        }
    }
    None
}

/// Ensures every connected open-water chamber has zero net `target_div`, so
/// the Neumann pressure projection converges cleanly even if rocks separate a
/// filter's nozzle from its intake.
fn balance_divergence(blocked: &[bool], fw: usize, fh: usize, target_div: &mut [f32]) {
    if target_div.iter().all(|&d| d == 0.0) {
        return;
    }
    let mut visited = vec![false; fw * fh];
    let mut queue = Vec::new();
    for start in 0..fw * fh {
        if blocked[start] || visited[start] {
            continue;
        }
        visited[start] = true;
        queue.clear();
        queue.push(start);
        let mut head = 0;
        let mut sum = 0.0_f32;
        while head < queue.len() {
            let b = queue[head];
            head += 1;
            sum += target_div[b];
            let (x, y) = (b % fw, b / fw);
            for n in [
                (x > 0).then(|| b - 1),
                (x + 1 < fw).then(|| b + 1),
                (y > 0).then(|| b - fw),
                (y + 1 < fh).then(|| b + fw),
            ]
            .into_iter()
            .flatten()
            {
                if !blocked[n] && !visited[n] {
                    visited[n] = true;
                    queue.push(n);
                }
            }
        }
        if sum.abs() > 1e-6 {
            #[allow(clippy::cast_precision_loss)] // field cells ≤ 10^6
            let mean = sum / queue.len() as f32;
            for &b in &queue {
                target_div[b] -= mean;
            }
        }
    }
}

/// Whether the straight segment of field cells from `(x0, y0)` to `(x1, y1)`
/// stays in open water (no blocked cell in between).
#[allow(clippy::many_single_char_names)] // grid raycast
fn line_of_sight(blocked: &[bool], fw: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> bool {
    let steps = x0.abs_diff(x1).max(y0.abs_diff(y1));
    if steps <= 1 {
        return true;
    }
    #[allow(clippy::cast_precision_loss)] // field coords ≤ 1024
    let (fx0, fy0, dx, dy, n) = (
        x0 as f32,
        y0 as f32,
        x1 as f32 - x0 as f32,
        y1 as f32 - y0 as f32,
        steps as f32,
    );
    for k in 1..steps {
        #[allow(clippy::cast_precision_loss)]
        let t = k as f32 / n;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let bx = (fx0 + dx * t).round() as usize;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let by = (fy0 + dy * t).round() as usize;
        if blocked[by * fw + bx] {
            return false;
        }
    }
    true
}

/// Transfers cell-centred seeded velocities onto staggered MAC faces, keeping
/// every tank-wall and blocked-cell face strictly zero.
#[allow(clippy::many_single_char_names)] // grid maths
fn seed_mac_faces(
    blocked: &[bool],
    fw: usize,
    fh: usize,
    seed: &[[f32; 2]],
) -> (Vec<f32>, Vec<f32>) {
    let mut u = vec![0.0_f32; (fw + 1) * fh];
    let mut v = vec![0.0_f32; fw * (fh + 1)];
    for y in 0..fh {
        for x in 1..fw {
            let l = y * fw + x - 1;
            let r = l + 1;
            if !blocked[l] && !blocked[r] {
                u[y * (fw + 1) + x] = f32::midpoint(seed[l][0], seed[r][0]);
            }
        }
    }
    for y in 1..fh {
        for x in 0..fw {
            let t = (y - 1) * fw + x;
            let b = y * fw + x;
            if !blocked[t] && !blocked[b] {
                v[y * fw + x] = f32::midpoint(seed[t][1], seed[b][1]);
            }
        }
    }
    (u, v)
}

/// Projects staggered MAC face velocities `(u, v)` onto a divergence-free
/// flow (`∇ · u = target_div`) with exact zero normal flow at tank walls and
/// blocked cells, interleaved with mild viscous smoothing so deflected jets
/// circulate smoothly around obstacles and walls.
#[allow(clippy::many_single_char_names)] // stencil maths
fn project_mac_flow(
    blocked: &[bool],
    fw: usize,
    fh: usize,
    u: &mut [f32],
    v: &mut [f32],
    target_div: &[f32],
) {
    const OMEGA: f32 = 1.5;
    const VISC: f32 = 0.12;
    let mut u_tmp = vec![0.0_f32; u.len()];
    let mut v_tmp = vec![0.0_f32; v.len()];

    let project = |u: &mut [f32], v: &mut [f32], sweeps: usize| {
        for _ in 0..sweeps {
            for y in 0..fh {
                for x in 0..fw {
                    let b = y * fw + x;
                    if blocked[b] {
                        continue;
                    }
                    let left = x > 0 && !blocked[b - 1];
                    let right = x + 1 < fw && !blocked[b + 1];
                    let up = y > 0 && !blocked[b - fw];
                    let down = y + 1 < fh && !blocked[b + fw];
                    let s =
                        f32::from(u8::from(left) + u8::from(right) + u8::from(up) + u8::from(down));
                    if s == 0.0 {
                        continue;
                    }
                    let ui = y * (fw + 1) + x;
                    let vi = y * fw + x;
                    let div = (u[ui + 1] - u[ui]) + (v[vi + fw] - v[vi]) - target_div[b];
                    let corr = -OMEGA * div / s;
                    if left {
                        u[ui] -= corr;
                    }
                    if right {
                        u[ui + 1] += corr;
                    }
                    if up {
                        v[vi] -= corr;
                    }
                    if down {
                        v[vi + fw] += corr;
                    }
                }
            }
        }
    };

    for _ in 0..2 {
        project(u, v, 14);
        // Mild viscous diffusion across open-to-open faces only.
        u_tmp.copy_from_slice(u);
        for y in 0..fh {
            for x in 1..fw {
                let l = y * fw + x - 1;
                if blocked[l] || blocked[l + 1] {
                    continue;
                }
                let ui = y * (fw + 1) + x;
                let c = u_tmp[ui];
                let mut sum = 0.0;
                if x > 1 {
                    sum += u_tmp[ui - 1] - c;
                }
                if x + 1 < fw {
                    sum += u_tmp[ui + 1] - c;
                }
                if y > 0 {
                    sum += u_tmp[ui - (fw + 1)] - c;
                }
                if y + 1 < fh {
                    sum += u_tmp[ui + (fw + 1)] - c;
                }
                u[ui] = c + VISC * sum;
            }
        }
        v_tmp.copy_from_slice(v);
        for y in 1..fh {
            for x in 0..fw {
                let t = (y - 1) * fw + x;
                if blocked[t] || blocked[t + fw] {
                    continue;
                }
                let vi = y * fw + x;
                let c = v_tmp[vi];
                let mut sum = 0.0;
                if x > 0 {
                    sum += v_tmp[vi - 1] - c;
                }
                if x + 1 < fw {
                    sum += v_tmp[vi + 1] - c;
                }
                if y > 1 {
                    sum += v_tmp[vi - fw] - c;
                }
                if y + 1 < fh {
                    sum += v_tmp[vi + fw] - c;
                }
                v[vi] = c + VISC * sum;
            }
        }
    }
    project(u, v, 20);
}

/// The water-quality score (SPEC §2.3) from a mean nutrient level over
/// `water` water cells holding `pollutants` pollutant cells, with `plants`
/// plant cells and `filter_bio` effective biological filtration in the tank.
fn quality_score(
    eco: &Ecology,
    mean_nutrient: f32,
    water: usize,
    pollutants: usize,
    plants: usize,
    filter_bio: f32,
) -> f32 {
    let q = eco.quality;
    #[allow(clippy::cast_precision_loss)] // counts ≪ 2^24
    let per_mille = |n: usize| n as f32 * 1000.0 / water.max(1) as f32;
    let excess =
        ((mean_nutrient - q.nutrient_ok) / (q.nutrient_bad - q.nutrient_ok)).clamp(0.0, 1.0);
    let pollution = (per_mille(pollutants) / q.pollution_bad).min(1.0);
    let plants = (per_mille(plants) / q.plant_full).min(1.0);
    let filter = filter_bio.clamp(0.0, 1.0);
    (1.0 - q.nutrient_weight * excess - q.pollution_weight * pollution
        + q.plant_bonus * plants
        + q.filter_bonus * filter)
        .clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::LIVING;
    use crate::ecology::powu;
    use crate::{Brush, MaterialTable, Placeable, Rect, World, WorldConfig};

    /// Every living cell, by a full scan, in index order.
    fn scan(w: &World) -> Vec<u32> {
        (0..w.cells.len())
            .filter(|&i| w.life.flags[usize::from(w.cells[i].material.0)] & LIVING != 0)
            .map(|i| u32::try_from(i).unwrap())
            .collect()
    }

    fn listed(w: &World) -> Vec<u32> {
        let mut v: Vec<u32> = w.life.living.lists.iter().flatten().copied().collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn registries_match_a_full_rescan_and_report_only_real_changes() {
        let config = WorldConfig {
            width: 192,
            height: 128,
            seed: 4,
            water_level: 0.9,
        };
        let mut w = World::new(config, MaterialTable::builtin().unwrap()).unwrap();
        let t = w.materials().clone();
        let id = |n: &str| t.id(n).unwrap();
        w.fill_rect(
            Rect {
                x0: 0,
                y0: 120,
                x1: 192,
                y1: 128,
            },
            id("aquasoil"),
            Brush::Replace,
        )
        .unwrap();
        w.place(Placeable::Bubbler, 100, 60).unwrap();
        for k in 0..400u32 {
            if k % 20 == 0 {
                let x = i64::from(k % 180) + 5;
                w.paint(
                    x,
                    15,
                    2,
                    id(["waste", "liquid_fertiliser", "detritus"][(k / 20) as usize % 3]),
                    Brush::Pour,
                )
                .unwrap();
            }
            w.tick();
            // Every living cell is listed. Cells a visit converted this
            // tick stay listed until the next refresh (visits skip them).
            let (listed, living) = (listed(&w), scan(&w));
            assert_eq!(w.life.living.total, listed.len());
            // Cells grown or spawned this tick (only grow and spawn
            // products) are listed at the next refresh, which rescans the
            // rects they changed.
            let mut products = crate::ecology::MaterialSet::default();
            for b in &w.life.eco.behaviour {
                for g in &b.grows {
                    products.insert(g.makes);
                    if let Some(m) = g.becomes {
                        products.insert(m);
                    }
                }
            }
            for sp in &w.life.eco.spawns {
                products.insert(sp.material);
            }
            let pending = |i: u32| {
                let (x, y) = (i as usize % w.width, i as usize / w.width);
                products.contains(w.cells[i as usize].material)
                    && w.chunks.iter().any(|c| c.changed_next.contains(x, y))
            };
            let missing = living
                .iter()
                .filter(|&&i| listed.binary_search(&i).is_err() && !pending(i))
                .count();
            assert_eq!(missing, 0, "tick {k}: living cells not listed");
            let mut dedup = listed.clone();
            dedup.dedup();
            assert_eq!(dedup.len(), listed.len(), "tick {k}: listed twice");
            assert!(
                // New products can make `living` the longer list.
                listed.len().saturating_sub(living.len()) <= 256,
                "tick {k}: too many stale"
            );
        }
        // Rescanning a rect whose cells didn't change reports no change.
        let r = Rect {
            x0: 0,
            y0: 64,
            x1: 64,
            y1: 128,
        };
        let (width, cells, flags) = (w.width, w.cells.clone(), w.life.flags.clone());
        assert!(
            !w.life
                .living
                .refresh(2, r.intersect(w.chunks[2].bounds), width, &cells, &flags)
        );
        assert!(
            !w.life
                .devices
                .refresh(4, w.chunks[4].bounds, width, &cells, &flags)
        );
    }

    #[test]
    fn surface_o2_exchange_rounding_to_nothing_leaves_a_resting_field_asleep() {
        let config = WorldConfig {
            width: 160,
            height: 96,
            seed: 4,
            water_level: 0.833_333_3,
        };
        let mut w = World::new(config, MaterialTable::builtin().unwrap()).unwrap();
        w.set_ecosystem_mode(crate::EcosystemMode::Full);
        let o2 = crate::FieldKind::O2;
        let index = o2.full_index().unwrap();
        let active = |w: &World| w.life.full_fields.as_ref().unwrap()[index].is_active();
        // Water a single ulp short of saturation: the exchange's step is far
        // smaller than f32 can add, so the value can't change.
        let fy = w.surface_row() / crate::field::FIELD_SCALE;
        let cell = fy * w.field(o2).width();
        let short = f32::from_bits(1.0_f32.to_bits() - 1);
        // A uniform field rests after a few steps.
        for _ in 0..40 {
            w.tick();
        }
        assert!(!active(&w), "the field is at rest");
        w.life.full_fields.as_mut().unwrap()[index].set(cell, short);
        w.exchange_surface_gases();
        assert_eq!(w.field(o2).values()[cell], short);
        assert!(!active(&w), "a rounded-away exchange leaves it asleep");
        // A real gap still wakes it.
        w.life.full_fields.as_mut().unwrap()[index].set(cell, 0.5);
        w.exchange_surface_gases();
        assert!(w.field(o2).values()[cell] > 0.5);
        assert!(active(&w));
    }

    fn full_world() -> World {
        let config = WorldConfig {
            width: 160,
            height: 96,
            seed: 4,
            water_level: 0.833_333_3,
        };
        let mut w = World::new(config, MaterialTable::builtin().unwrap()).unwrap();
        w.set_ecosystem_mode(crate::EcosystemMode::Full);
        w
    }

    #[test]
    fn a_heater_at_its_target_adds_nothing_and_wakes_nothing() {
        let mut w = full_world();
        let id = w
            .add_device(crate::DeviceKind::Heater, 4, 60, false)
            .unwrap()
            .unwrap();
        let index = crate::FieldKind::Temperature.full_index().unwrap();
        let active = |w: &World| w.life.full_fields.as_ref().unwrap()[index].is_active();
        let target = w.device(id).unwrap().target;
        // The whole tank at the target, and the field at rest.
        let cells = w.field(crate::FieldKind::Temperature).values().len();
        for at in 0..cells {
            w.life.full_fields.as_mut().unwrap()[index].set(at, target);
        }
        // A step over an even field puts it to rest.
        w.life.full_fields.as_mut().unwrap()[index].wake();
        w.life.full_fields.as_mut().unwrap()[index].step(16.0, 0.0, &[]);
        assert!(!active(&w));
        let before = w.field(crate::FieldKind::Temperature).values().to_vec();
        w.run_heaters(index);
        assert!(!w.device(id).unwrap().heating);
        assert_eq!(w.field(crate::FieldKind::Temperature).values(), before);
        assert!(
            !active(&w),
            "a heater at its target leaves the field asleep"
        );
        // A real shortfall at its sensing cell lights it and wakes the field.
        let art = w.device_kinds().for_device(w.device(id).unwrap());
        let d = w.device(id).unwrap();
        let sense = (d.y + art.size.1 / 2) / crate::field::FIELD_SCALE
            * w.field(crate::FieldKind::Temperature).width()
            + (d.x + art.size.0 / 2) / crate::field::FIELD_SCALE;
        w.life.full_fields.as_mut().unwrap()[index].set(sense, target - 1.0);
        w.run_heaters(index);
        assert!(w.device(id).unwrap().heating);
        assert!(active(&w));
        let warmed = w.field(crate::FieldKind::Temperature).values()[sense];
        assert!(warmed > target - 1.0 && warmed <= target, "{warmed}");
        // A step's heat can be more than the shortfall that switches it on
        // (just over the dead band); it never takes the water past the target.
        let big = w
            .add_device_sized(
                crate::DeviceKind::Heater,
                crate::FilterSize::ExtraLarge,
                154,
                60,
                false,
            )
            .unwrap()
            .unwrap();
        let d = w.device(big).unwrap();
        let art = w.device_kinds().for_device(d);
        let sense = (d.y + art.size.1 / 2) / crate::field::FIELD_SCALE
            * w.field(crate::FieldKind::Temperature).width()
            + (d.x + art.size.0 / 2) / crate::field::FIELD_SCALE;
        w.life.full_fields.as_mut().unwrap()[index].set(sense, target - 0.11);
        w.run_heaters(index);
        assert!(w.device(big).unwrap().heating);
        let capped = w.field(crate::FieldKind::Temperature).values()[sense];
        assert_eq!(capped.to_bits(), target.to_bits());
    }

    /// A heated world whose waterline falls on row `surface`.
    fn full_world_at(surface: usize) -> World {
        #[allow(clippy::cast_precision_loss)] // ≤ 96
        let water_level = 1.0 - surface as f32 / 96.0;
        let config = WorldConfig {
            width: 160,
            height: 96,
            seed: 4,
            water_level,
        };
        let mut w = World::new(config, MaterialTable::builtin().unwrap()).unwrap();
        w.set_ecosystem_mode(crate::EcosystemMode::Full);
        for _ in 0..40 {
            w.tick();
        }
        assert_eq!(w.surface_row(), surface);
        w
    }

    #[test]
    fn a_half_wet_surface_cell_exchanges_heat_at_half_the_rate() {
        let temperature = crate::FieldKind::Temperature;
        let index = temperature.full_index().unwrap();
        // One field cell warmed by 10 K at the surface, then one exchange.
        let drop = |surface: usize| {
            let mut w = full_world_at(surface);
            let width = w.field(temperature).width();
            let cell = surface / crate::field::FIELD_SCALE * width + 3;
            let ambient = w.life.eco.full.replacement[index];
            w.life.full_fields.as_mut().unwrap()[index].set(cell, ambient + 10.0);
            w.exchange_heat();
            ambient + 10.0 - w.field(temperature).values()[cell]
        };
        // Row 24 starts a field row: the surface cell is fully wet. Row 20
        // splits one: four of its eight rows hold water.
        let (whole, half) = (drop(24), drop(20));
        assert!(whole > 0.0);
        assert!(
            (half / whole - 0.5).abs() < 1e-3,
            "half-wet {half} vs fully wet {whole}"
        );
    }

    #[test]
    fn heat_exchange_rounding_to_nothing_leaves_a_resting_field_asleep() {
        let mut w = full_world();
        let temperature = crate::FieldKind::Temperature;
        let index = temperature.full_index().unwrap();
        let active = |w: &World| w.life.full_fields.as_ref().unwrap()[index].is_active();
        for _ in 0..40 {
            w.tick();
        }
        assert!(!active(&w), "a field at ambient is at rest");
        // The surface row a single ulp short of ambient: the exchange's step
        // is far smaller than f32 can add.
        let ambient = w.life.eco.full.replacement[index];
        let cell = w.surface_row() / crate::field::FIELD_SCALE * w.field(temperature).width() + 3;
        let short = f32::from_bits(ambient.to_bits() - 1);
        w.life.full_fields.as_mut().unwrap()[index].set(cell, short);
        w.exchange_heat();
        assert_eq!(
            w.field(temperature).values()[cell].to_bits(),
            short.to_bits()
        );
        assert!(!active(&w));
        // A real gap still wakes it.
        w.life.full_fields.as_mut().unwrap()[index].set(cell, ambient + 3.0);
        w.exchange_heat();
        assert!(w.field(temperature).values()[cell] < ambient + 3.0);
        assert!(active(&w));
    }

    #[test]
    fn placing_an_outlet_wakes_a_resting_field() {
        let config = WorldConfig {
            width: 256,
            height: 64,
            seed: 4,
            water_level: 1.0,
        };
        let mut w = World::new(config, MaterialTable::builtin().unwrap()).unwrap();
        // A uniform field rests at once.
        for y in (0..64).step_by(8) {
            for x in (0..256).step_by(8) {
                w.add_to_field(crate::FieldKind::Nutrient, x, y, 1.0);
            }
        }
        for _ in 0..8 {
            w.tick();
        }
        assert!(!w.life.nutrient.is_active(), "the field came to rest");
        let before = w.field(crate::FieldKind::Nutrient).values().to_vec();
        let rebuilds = w.device_rebuilds();
        assert!(w.place(Placeable::InternalFilter, 4, 20).unwrap() > 0);
        for _ in 0..40 {
            w.tick();
        }
        assert_ne!(w.field(crate::FieldKind::Nutrient).values(), &before[..]);
        // The jet was rebuilt once for the new filter, then never again.
        assert_eq!(w.device_rebuilds(), rebuilds + 1);
    }

    /// D27: an idle device costs nothing per tick. Once the tank settles
    /// around a filter, ticking changes no cell, wakes no chunk and
    /// rebuilds no jet.
    #[test]
    fn an_idle_device_costs_no_work() {
        let config = WorldConfig {
            width: 128,
            height: 64,
            seed: 5,
            water_level: 1.0,
        };
        let mut w = World::new(config, MaterialTable::builtin().unwrap()).unwrap();
        assert!(w.place(Placeable::InternalFilter, 4, 30).unwrap() > 0);
        for _ in 0..400 {
            w.tick();
        }
        let (rebuilds, changed, scans, hash) = (
            w.device_rebuilds(),
            w.last_change_tick(),
            w.current_block_scans(),
            w.state_hash(),
        );
        let [vx, vy] = w.current_at(20, 22);
        assert!(vx.hypot(vy) > 1.0, "the nozzle drives the jet");
        for _ in 0..200 {
            w.tick();
        }
        assert_eq!(w.device_rebuilds(), rebuilds);
        assert_eq!(w.last_change_tick(), changed);
        assert_eq!(
            w.current_block_scans(),
            scans,
            "settled tank scans zero current blocks"
        );
        assert_eq!(w.awake_chunks(), 0);
        assert_ne!(w.state_hash(), hash, "the tick still advances");
    }

    #[test]
    fn powu_matches_powi() {
        for k in [0u16, 1, 2, 7, 20, 1000] {
            assert!((powu(0.97, k) - 0.97f64.powi(i32::from(k))).abs() < 1e-12);
        }
    }
}
