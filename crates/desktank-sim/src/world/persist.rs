//! Snapshots of a world for the save format (T8, [`crate::save`]): the
//! world's own state here, each part's in its module (`bodies`, `life`,
//! `plants`, `creatures`).

use std::collections::BTreeSet;

use super::algae::{DENSITY_MASK, FRONT_CAP};
use super::{CHUNK_SIZE, DEPTH_BANDS, World, WorldConfig, variant};
use crate::grid::{Cell, Rect};
use crate::material::{MaterialId, MaterialTable};
use crate::plants::PlantSpeciesId;
use crate::save::{
    SaveError, runs, unrun, v1, v9, v10, v11, v12, v13, v14, v15, v16, v17, v18, v19, v20, v21,
    v22, v23, v24, v25, v26, v28, v29, v30, v31,
};
use crate::species::SpeciesId;

type SavedSizes<'a> = Option<&'a [v28::DeviceSize]>;

struct SavedDevices<'a> {
    devices: &'a [v12::Device],
    next: u16,
    filtration: Option<&'a [v13::DeviceFiltration]>,
    sizes: SavedSizes<'a>,
}

impl World {
    /// The world as a version 11 snapshot.
    pub(crate) fn to_v11(&self) -> v11::Save {
        v11::Save {
            base: self.to_v10(),
        }
    }

    /// A world restored from a version 11 snapshot, on `materials`.
    pub(crate) fn from_v11(s: v11::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v10(s.base, materials)
    }

    /// The world as a version 12 snapshot.
    pub(crate) fn to_v12(&self) -> v12::Save {
        let (devices, next_device) = self.save_devices();
        v12::Save {
            base: self.to_v11(),
            devices,
            next_device,
        }
    }

    /// A world restored from a version 12 snapshot, on `materials`.
    pub(crate) fn from_v12(s: v12::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v10_with(
            s.base.base,
            materials,
            Some(SavedDevices {
                devices: &s.devices,
                next: s.next_device,
                filtration: None,
                sizes: None,
            }),
        )
    }

    /// The world as a version 13 snapshot.
    pub(crate) fn to_v13(&self) -> v13::Save {
        v13::Save {
            base: self.to_v12(),
            filtration: self.save_device_filtration(),
        }
    }

    /// A world restored from a version 13 snapshot, on `materials`.
    pub(crate) fn from_v13(
        s: v13::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        Self::from_v10_with(
            s.base.base.base,
            materials,
            Some(SavedDevices {
                devices: &s.base.devices,
                next: s.base.next_device,
                filtration: Some(&s.filtration),
                sizes,
            }),
        )
    }

    pub(crate) fn to_v14(&self) -> v14::Save {
        v14::Save {
            base: self.to_v13(),
            raft_rolls: self.save_raft_rolls(),
        }
    }

    pub(crate) fn from_v14(
        s: v14::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        let rafts = &s.base.base.base.base.base.rafts;
        if s.raft_rolls.len() != rafts.len() {
            return Err(SaveError::Invalid(
                "raft roll count differs from raft count".into(),
            ));
        }
        let rolls: Vec<_> = rafts.iter().map(|r| r.plant).zip(s.raft_rolls).collect();
        let mut world = Self::from_v13(s.base, materials, sizes)?;
        world.load_raft_rolls(rolls);
        Ok(world)
    }

    /// The world as a version 15 snapshot.
    pub(crate) fn to_v15(&self) -> v15::Save {
        v15::Save {
            base: self.to_v14(),
            rest: self.save_rest(),
        }
    }

    /// The world as a version 16 snapshot.
    pub(crate) fn to_v16(&self) -> v16::Save {
        v16::Save {
            base: self.to_v15(),
            panes: self.save_panes(),
        }
    }

    /// A world restored from a version 16 snapshot, on `materials`.
    pub(crate) fn from_v16(
        s: v16::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        let mut w = Self::from_v15(s.base, materials, sizes)?;
        w.load_panes(&s.panes)?;
        Ok(w)
    }

    /// A world restored from a version 15 snapshot, on `materials`.
    pub(crate) fn from_v15(
        s: v15::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        let mut w = Self::from_v14(s.base, materials, sizes)?;
        w.load_rest(&s.rest)?;
        Ok(w)
    }

    pub(crate) fn to_v18(&self) -> v18::Save {
        v18::Save {
            base: self.to_v17(),
            // The current format saves pitch in its own field.
            pitches: vec![0; self.creatures().len()],
        }
    }

    pub(crate) fn from_v18(
        mut s: v18::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        for pitch in &mut s.pitches {
            *pitch = pitch
                .checked_mul(45)
                .ok_or_else(|| SaveError::Invalid("invalid eighth-turn swim pitch".into()))?;
        }
        let mut world = Self::from_v17(s.base, materials, sizes)?;
        world.load_pitch_degrees(&s.pitches)?;
        Ok(world)
    }

    pub(crate) fn to_v19(&self) -> v19::Save {
        v19::Save {
            base: self.to_v18(),
            time_ratio: self.time_ratio,
            life_accum: self.life_accum,
        }
    }

    pub(crate) fn from_v19(s: v19::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v19_with(s, materials, None)
    }

    fn from_v19_with(
        s: v19::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        let ratio_ok = s.time_ratio.is_finite()
            && (super::MIN_TIME_RATIO..=super::MAX_TIME_RATIO).contains(&s.time_ratio);
        if !ratio_ok || s.life_accum >= super::LIFE_ACCUM_SCALE {
            return Err(SaveError::Invalid("invalid time ratio".into()));
        }
        let mut world = Self::from_v18(s.base, materials, sizes)?;
        world.time_ratio = s.time_ratio;
        world.life_accum = s.life_accum;
        Ok(world)
    }

    #[cfg(test)]
    pub(crate) fn to_v20(&self) -> v20::Save {
        v20::Save {
            base: self.to_v19(),
            needs: self.save_legacy_needs(),
        }
    }

    pub(crate) fn from_v20(s: v20::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        let mut world = Self::from_v19(s.base, materials)?;
        world.load_legacy_needs(&s.needs)?;
        Ok(world)
    }

    #[cfg(test)]
    pub(crate) fn to_v21(&self) -> v21::Save {
        v21::Save {
            base: self.to_v20(),
            body_fronts: self.save_body_fronts(),
            plant_bands: self.save_plant_bands(),
            device_bands: self.save_device_bands(),
        }
    }

    pub(crate) fn from_v21(s: v21::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        let mut world = Self::from_v20(s.base, materials)?;
        world.load_body_fronts(&s.body_fronts)?;
        world.load_plant_bands(&s.plant_bands)?;
        world.load_device_bands(&s.device_bands, false)?;
        Ok(world)
    }

    #[cfg(test)]
    pub(crate) fn to_v22(&self) -> v22::Save {
        v22::Save {
            base: self.to_v21(),
            substrate_fronts: self.save_substrate_fronts(),
        }
    }

    pub(crate) fn from_v22(s: v22::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        let mut world = Self::from_v21(s.base, materials)?;
        world.load_substrate_fronts(s.substrate_fronts)?;
        Ok(world)
    }

    fn save_substrate_fronts(&self) -> Vec<(u32, u8)> {
        self.substrate_fronts
            .iter()
            .map(|(&i, &band)| (u32::try_from(i).unwrap_or_default(), band))
            .collect()
    }

    fn load_substrate_fronts(&mut self, fronts: Vec<(u32, u8)>) -> Result<(), SaveError> {
        for (i, cell) in self.cells.iter().enumerate() {
            let material = usize::from(cell.material.0);
            if cell.state == 0
                || !self.creatures.loose[material]
                || self.life.state_in_use[material]
            {
                continue;
            }
            if cell.state >= u16::from(DEPTH_BANDS) {
                return Err(SaveError::Invalid(format!("invalid substrate band at {i}")));
            }
            self.banded_substrate += 1;
        }
        for (index, band) in fronts {
            let i = index as usize;
            if band == 0
                || band >= DEPTH_BANDS
                || !self.cells.get(i).is_some_and(|cell| {
                    self.is_substrate(cell.material)
                        && self.life.state_in_use[usize::from(cell.material.0)]
                })
                || self.substrate_fronts.insert(i, band).is_some()
            {
                return Err(SaveError::Invalid(format!(
                    "invalid stored substrate band at {i}"
                )));
            }
            self.banded_substrate += 1;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn to_v23(&self) -> v23::Save {
        v23::Save {
            base: self.to_v22(),
            covered_substrate: self.save_covered_substrate(),
        }
    }

    pub(crate) fn from_v23(s: v23::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        let mut world = Self::from_v22(s.base, materials)?;
        world.load_covered_substrate(s.covered_substrate)?;
        Ok(world)
    }

    fn save_covered_substrate(&self) -> Vec<v23::Grain> {
        self.covered_substrate
            .iter()
            .map(|(&i, &(cell, front_band))| v23::Grain {
                index: u32::try_from(i).unwrap_or_default(),
                material: cell.material.0,
                variant: cell.variant,
                state: cell.state,
                front_band,
            })
            .collect()
    }

    fn load_covered_substrate(&mut self, covered: Vec<v23::Grain>) -> Result<(), SaveError> {
        for grain in covered {
            let i = grain.index as usize;
            let material = MaterialId(grain.material);
            let band = grain.front_band;
            if band == 0
                || band >= DEPTH_BANDS
                || !self.is_substrate(material)
                || (!self.life.state_in_use[usize::from(grain.material)]
                    && grain.state != u16::from(band))
                || !self.valid_substrate_cover(i, band)
            {
                return Err(SaveError::Invalid(format!(
                    "invalid covered substrate at {i}"
                )));
            }
            let cell = Cell {
                material,
                variant: grain.variant,
                state: grain.state,
            };
            if self.covered_substrate.insert(i, (cell, band)).is_some() {
                return Err(SaveError::Invalid(format!(
                    "duplicate covered substrate at {i}"
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn to_v24(&self) -> v24::Save {
        v24::Save {
            base: self.to_v19(),
            body_fronts: self.save_body_fronts(),
            plant_bands: self.save_plant_bands(),
            device_bands: self.save_device_bands(),
            substrate_fronts: self.save_substrate_fronts(),
            covered_substrate: self.save_covered_substrate(),
            needs: self.save_needs(),
        }
    }

    pub(crate) fn from_v24(s: v24::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v24_with(s, materials, None)
    }

    fn from_v24_with(
        s: v24::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        let mut world = Self::from_v19_with(s.base, materials, sizes)?;
        world.load_body_fronts(&s.body_fronts)?;
        world.load_plant_bands(&s.plant_bands)?;
        world.load_device_bands(&s.device_bands, sizes.is_some())?;
        world.load_substrate_fronts(s.substrate_fronts)?;
        world.load_covered_substrate(s.covered_substrate)?;
        world.load_needs(&s.needs)?;
        Ok(world)
    }

    pub(crate) fn to_v25(&self) -> v25::Save {
        v25::Save {
            base: self.to_v24(),
            pitch_degrees: self.save_pitch_degrees(),
        }
    }

    pub(crate) fn from_v25(s: v25::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v25_with(s, materials, None)
    }

    fn from_v25_with(
        s: v25::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        let mut world = Self::from_v24_with(s.base, materials, sizes)?;
        world.load_pitch_degrees(&s.pitch_degrees)?;
        Ok(world)
    }

    pub(crate) fn to_v26(&self) -> v26::Save {
        v26::Save {
            base: self.to_v25(),
            powder_bands: self
                .powder_bands
                .iter()
                .map(|(&i, &band)| (u32::try_from(i).unwrap_or_default(), band))
                .collect(),
        }
    }

    pub(crate) fn to_v28(&self) -> v28::Save {
        v28::Save {
            base: self.to_v26(),
            device_sizes: self
                .devices()
                .map(|d| v28::DeviceSize {
                    id: d.id.0,
                    name: d.size.name().to_owned(),
                })
                .collect(),
        }
    }

    pub(crate) fn from_v28(s: v28::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v26(s.base, materials, Some(&s.device_sizes))
    }

    pub(crate) fn from_v26(
        s: v26::Save,
        materials: MaterialTable,
        sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        let mut world = Self::from_v25_with(s.base, materials, sizes)?;
        for (index, band) in s.powder_bands {
            let i = world.cell_index(index, "powder band")?;
            if band >= DEPTH_BANDS
                || !world.can_band_powder(world.cells[i].material)
                || world.powder_bands.insert(i, band).is_some()
            {
                return Err(SaveError::Invalid(format!(
                    "invalid stored powder band at {i}"
                )));
            }
        }
        Ok(world)
    }

    pub(crate) fn to_v29(&self) -> v29::Save {
        v29::Save {
            base: self.to_v28(),
            ecosystem: self.save_full_fields(),
        }
    }

    pub(crate) fn from_v29(s: v29::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        let mut world = Self::from_v28(s.base, materials)?;
        if let Some(fields) = s.ecosystem {
            world.load_full_fields(fields)?;
        }
        Ok(world)
    }

    /// Version 30 stored a tank-level heater, which no longer exists: its
    /// setting is dropped (a device heater replaces it).
    pub(crate) fn from_v30(s: v30::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v29(s.base, materials)
    }

    pub(crate) fn to_v31(&self) -> v31::Save {
        v31::Save {
            base: self.to_v29(),
            heater_targets: self
                .devices()
                .filter(|d| d.kind == crate::DeviceKind::Heater)
                .map(|d| v31::HeaterTarget {
                    id: d.id.0,
                    target: d.target,
                })
                .collect(),
        }
    }

    pub(crate) fn from_v31(s: v31::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        let mut world = Self::from_v29(s.base, materials)?;
        let mut seen = BTreeSet::new();
        for saved in s.heater_targets {
            // Each record is a distinct heater's, within range.
            let ok = crate::HEATER_TARGET_RANGE.contains(&saved.target)
                && seen.insert(saved.id)
                && world
                    .set_heater_target(crate::DeviceId(saved.id), saved.target)
                    .is_some();
            if !ok {
                return Err(SaveError::Invalid(format!(
                    "invalid target for heater {}",
                    saved.id
                )));
            }
        }
        Ok(world)
    }

    /// Before v22 all grains occupy the whole tank depth. Preserve the
    /// state of grains that use it for other purposes, such as aquasoil.
    pub(crate) fn migrate_substrate_bands(&mut self) {
        for cell in &mut self.cells {
            let material = usize::from(cell.material.0);
            if self.creatures.loose[material] && !self.life.state_in_use[material] {
                cell.state = 0;
            }
        }
    }

    /// The world as a version 17 snapshot.
    pub(crate) fn to_v17(&self) -> v17::Save {
        v17::Save {
            base: self.to_v16(),
            coat: runs(self.coat().iter().copied()),
            front: runs(self.front_glass_algae().iter().copied()),
            back: runs(self.back_glass_algae().iter().copied()),
            sides: runs(self.side_glass_algae().iter().copied()),
        }
    }

    /// A world restored from a version 17 snapshot, on `materials`.
    pub(crate) fn from_v17(
        s: v17::Save,
        materials: MaterialTable,
        device_sizes: SavedSizes<'_>,
    ) -> Result<Self, SaveError> {
        let mut world = Self::from_v16(s.base, materials, device_sizes)?;
        let coat = unrun(&s.coat, world.cells.len(), "the surface coat")?;
        let front = unrun(&s.front, world.algae.front.len(), "the front glass film")?;
        let back = unrun(&s.back, world.algae.back.len(), "the back wall film")?;
        let sides = unrun(&s.sides, world.algae.sides.len(), "the side wall film")?;
        // Hosts are not checked: a variety's data may change between releases.
        let known: Vec<bool> = (0..16).map(|id| world.algae_known(id)).collect();
        let film = |v: u8| v == 0 || (v & DENSITY_MASK != 0 && known[usize::from(v >> 4)]);
        if !front
            .iter()
            .chain(&back)
            .chain(sides.iter().flatten())
            .all(|&v| film(v))
        {
            return Err(SaveError::Invalid(
                "glass film of an unknown variety".into(),
            ));
        }
        if front.iter().any(|&v| v & DENSITY_MASK > FRONT_CAP) {
            return Err(SaveError::Invalid(
                "glass film exceeds its density cap".into(),
            ));
        }
        for (i, v) in coat.into_iter().enumerate().filter(|&(_, v)| v != 0) {
            // Exposure changes when objects move, so an otherwise eligible
            // cell may be temporarily dry or buried between field updates.
            if !film(v) || !world.algae_surface(world.cells[i]) {
                return Err(SaveError::Invalid(format!("invalid film on cell {i}")));
            }
            world.write_coat(i, v);
        }
        for &v in front.iter().chain(&back).chain(sides.iter().flatten()) {
            world.algae.glass_changed((0, v));
        }
        world.algae.front = front;
        world.algae.back = back;
        world.algae.sides = sides;
        Ok(world)
    }

    /// The old material disappears into water. A legacy cell represented
    /// volume in the water and could touch several different surfaces.
    pub(crate) fn migrate_algae(&mut self) {
        let (Some(algae), Some(water)) = (self.legacy_algae, self.life.water) else {
            return;
        };
        for i in 0..self.cells.len() {
            if self.cells[i].material == algae {
                self.write_cell(i % self.width, i / self.width, water, &mut None);
            }
        }
    }

    /// A world restored from a pre-v11 snapshot: resets driftwood cells'
    /// random colour-noise bits to dry (preserving glue).
    pub(crate) fn from_v10_migrated(
        s: v10::Save,
        materials: MaterialTable,
    ) -> Result<Self, SaveError> {
        let mut w = Self::from_v10(s, materials)?;
        w.migrate_driftwood_v10();
        Ok(w)
    }

    /// The world as a version 10 snapshot.
    pub(crate) fn to_v10(&self) -> v10::Save {
        v10::Save {
            base: self.to_v9(),
            masks: self.save_masks(),
            shapes: self.save_shape_masks(),
        }
    }

    /// A world restored from a version 10 snapshot, on `materials`.
    pub(crate) fn from_v10(s: v10::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v10_with(s, materials, None)
    }

    /// [`World::from_v10`] with a version 12/13 device table.
    fn from_v10_with(
        s: v10::Save,
        materials: MaterialTable,
        devices: Option<SavedDevices<'_>>,
    ) -> Result<Self, SaveError> {
        let mut w = Self::from_v9_with(s.base, materials, devices)?;
        w.load_masks(&s.masks)?;
        w.load_shape_masks(s.shapes)?;
        Ok(w)
    }

    /// The world as a version 9 snapshot.
    pub(crate) fn to_v9(&self) -> v9::Save {
        let base = |i: usize| variant(self.seed, 0, i);
        #[allow(clippy::cast_possible_truncation)] // sides ≤ MAX_SIDE
        v9::Save {
            width: self.width as u32,
            height: self.height as u32,
            seed: self.seed,
            tick: self.tick,
            last_change_tick: self.last_change_tick,
            surface_row: self.surface_row as u32,
            materials: self
                .materials
                .iter()
                .map(|m| named(m.id.0, &m.name))
                .collect(),
            plant_species: self
                .plant_species()
                .iter()
                .map(|s| named(s.id.0, &s.name))
                .collect(),
            species: self
                .species()
                .iter()
                .map(|s| named(s.id.0, &s.name))
                .collect(),
            morphs: self
                .species()
                .iter()
                .map(|s| v9::Morphs {
                    species: s.id.0,
                    names: s.morphs.clone(),
                })
                .collect(),
            grid: v1::Grid {
                materials: runs(self.cells.iter().map(|c| c.material.0)),
                variants: self
                    .cells
                    .iter()
                    .enumerate()
                    .map(|(i, c)| c.variant ^ base(i))
                    .collect(),
                states: runs(self.cells.iter().map(|c| c.state)),
            },
            chunks: self
                .chunks
                .iter()
                .map(|c| v1::Chunk {
                    work_next: rect_v1(c.work_next),
                    changed_next: rect_v1(c.changed_next),
                    idle_ticks: c.idle_ticks,
                    awake: c.awake,
                })
                .collect(),
            next_body: self.next_body,
            bodies: self.save_bodies(),
            life: self.save_life(),
            plants: self.save_plants(),
            creatures: self.save_creatures(),
            rafts: self.save_rafts(),
            colours: self.save_plant_colours(),
        }
    }

    /// A world restored from a version 9 snapshot, on `materials`.
    #[cfg(test)]
    pub(crate) fn from_v9(s: v9::Save, materials: MaterialTable) -> Result<Self, SaveError> {
        Self::from_v9_with(s, materials, None)
    }

    /// [`World::from_v9`] with a version 12/13 device table, restored before
    /// the life lists so the current is worked out with the devices.
    fn from_v9_with(
        s: v9::Save,
        materials: MaterialTable,
        devices: Option<SavedDevices<'_>>,
    ) -> Result<Self, SaveError> {
        let config = WorldConfig {
            width: s.width as usize,
            height: s.height as usize,
            seed: s.seed,
            ..WorldConfig::default()
        };
        let mut w = Self::new(config, materials)?;
        w.check_names(&s)?;
        let (width, height) = (w.width, w.height);
        if s.surface_row as usize > height {
            return Err(SaveError::Invalid(format!(
                "surface row {} below the floor",
                s.surface_row
            )));
        }
        w.surface_row = s.surface_row as usize;
        w.tick = s.tick;
        #[allow(clippy::cast_possible_truncation)] // the stamp wraps, as in `tick`
        {
            w.stamp = s.tick as u32;
        }
        w.last_change_tick = s.last_change_tick;

        let n = width * height;
        let materials = unrun(&s.grid.materials, n, "the material plane")?;
        let states = unrun(&s.grid.states, n, "the state plane")?;
        if s.grid.variants.len() != n {
            return Err(SaveError::Invalid(format!(
                "{} variants for {n} cells",
                s.grid.variants.len()
            )));
        }
        for (i, ((&m, &state), &v)) in materials
            .iter()
            .zip(&states)
            .zip(&s.grid.variants)
            .enumerate()
        {
            let material = MaterialId(m);
            if w.materials.get(material).is_none() {
                return Err(SaveError::Invalid(format!("unknown material id {m}")));
            }
            w.cells[i] = Cell {
                material,
                variant: v ^ variant(w.seed, 0, i),
                state,
            };
        }

        if s.chunks.len() != w.chunks.len() {
            return Err(SaveError::Invalid(format!(
                "{} chunks, the grid has {}",
                s.chunks.len(),
                w.chunks.len()
            )));
        }
        for (c, saved) in w.chunks.iter_mut().zip(&s.chunks) {
            let inside = |r: v1::Rect| {
                let r = rect_from_v1(r, width, height)?;
                if r.intersect(c.bounds) == r {
                    Ok(r)
                } else {
                    Err(SaveError::Invalid(format!("chunk work {r:?} outside it")))
                }
            };
            c.work_next = inside(saved.work_next)?;
            c.changed_next = inside(saved.changed_next)?;
            c.work = Rect::EMPTY;
            c.changed = Rect::EMPTY;
            c.idle_ticks = saved.idle_ticks;
            c.awake = saved.awake;
        }

        w.next_body = s.next_body;
        w.load_bodies(s.bodies)?;
        if let Some(saved) = devices {
            w.load_devices(saved.devices, saved.next, saved.filtration, saved.sizes)?;
        }
        w.load_life(s.life)?;
        w.load_plants(s.plants)?;
        w.load_rafts(s.rafts)?;
        w.load_plant_colours(&s.colours)?;
        w.load_creatures(s.creatures)?;
        Ok(w)
    }

    /// Every material and species id the save names must still name the
    /// same thing, and every species' morphs must start with the saved ones.
    fn check_names(&self, s: &v9::Save) -> Result<(), SaveError> {
        let check = |what: &str, saved: &[v1::Named], now: &dyn Fn(u8) -> Option<String>| {
            for e in saved {
                let current = now(e.id);
                if current.as_deref() != Some(e.name.as_str()) {
                    return Err(SaveError::Mismatch(format!(
                        "{what} {} was {:?}, now {}",
                        e.id,
                        e.name,
                        current.map_or_else(|| "unknown".to_owned(), |n| format!("{n:?}"))
                    )));
                }
            }
            Ok(())
        };
        check("material", &s.materials, &|id| {
            self.materials.get(MaterialId(id)).map(|m| m.name.clone())
        })?;
        check("plant species", &s.plant_species, &|id| {
            self.plant_species()
                .get(PlantSpeciesId(id))
                .map(|p| p.name.clone())
        })?;
        check("species", &s.species, &|id| {
            self.species().get(SpeciesId(id)).map(|p| p.name.clone())
        })?;
        for m in &s.morphs {
            let now = self.species().get(SpeciesId(m.species));
            if !now.is_some_and(|sp| sp.morphs.starts_with(&m.names)) {
                return Err(SaveError::Mismatch(format!(
                    "species {} morphs were {:?}, now {:?}",
                    m.species,
                    m.names,
                    now.map(|sp| &sp.morphs)
                )));
            }
        }
        Ok(())
    }

    /// Checks a saved cell index.
    pub(super) fn cell_index(&self, i: u32, what: &str) -> Result<usize, SaveError> {
        let i = i as usize;
        if i < self.cells.len() {
            Ok(i)
        } else {
            Err(SaveError::Invalid(format!(
                "{what} cell {i} outside the grid"
            )))
        }
    }

    /// The chunk holding cell `i`.
    pub(super) fn chunk_of(&self, i: usize) -> usize {
        let (x, y) = (i % self.width, i / self.width);
        (y / CHUNK_SIZE) * self.chunks_x + x / CHUNK_SIZE
    }
}

fn named(id: u8, name: &str) -> v1::Named {
    v1::Named {
        id,
        name: name.to_owned(),
    }
}

#[allow(clippy::cast_possible_truncation)] // within MAX_SIDE
pub(super) fn rect_v1(r: Rect) -> v1::Rect {
    v1::Rect {
        x0: r.x0 as u32,
        y0: r.y0 as u32,
        x1: r.x1 as u32,
        y1: r.y1 as u32,
    }
}

/// A saved rectangle, which must lie within a `width × height` grid (or be
/// empty).
pub(super) fn rect_from_v1(r: v1::Rect, width: usize, height: usize) -> Result<Rect, SaveError> {
    let rect = Rect {
        x0: r.x0 as usize,
        y0: r.y0 as usize,
        x1: r.x1 as usize,
        y1: r.y1 as usize,
    };
    if rect.is_empty() {
        return Ok(Rect::EMPTY);
    }
    if rect.x1 <= width && rect.y1 <= height {
        Ok(rect)
    } else {
        Err(SaveError::Invalid(format!(
            "rectangle {rect:?} outside the grid"
        )))
    }
}
