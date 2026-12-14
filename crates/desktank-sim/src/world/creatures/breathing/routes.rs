//! Shared distance fields for surfacing when the direct column is blocked.
//! Each vertex is a body position in one depth band. The flood starts at
//! the nominal surface and crosses only edges whose swept box is open.
//! Fields are derived from current collision masks and the surface row.

use super::super::{
    ARRIVE, Creature, DEPTH_BANDS, Kind, ONE, TICKS_PER_SECOND, World, Zone, body_box, extent, z_of,
};
use super::{Target, cell_fixed};
use crate::grid::Rect;
use crate::world::plants::PlantDepth;
use core::cell::RefCell;

/// Two-cell steps in ordinary tanks. Wider steps bound work in larger worlds.
const STEP: i32 = 2 * ONE;
const MAX_POINTS: usize = 16_384;
const MAX_UNMASKED_POINTS: usize = 1_024;
pub(super) const MAX_FIELDS: usize = 16;
const IDLE_TICKS: u64 = 3 * TICKS_PER_SECOND as u64;
/// Larger worlds read collision directly, avoiding a world-sized allocation.
const MAX_MASKS: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Body {
    wide: i32,
    pub(super) tall: i32,
    bands: (u8, u8),
    zone: Zone,
}

impl Body {
    pub(super) const EMPTY: Self = Self {
        wide: 0,
        tall: 0,
        bands: (0, 0),
        zone: Zone::Mid,
    };

    pub(super) fn of(k: &Kind, c: &Creature) -> Self {
        let (wide, tall) = extent(k, c.turn);
        Self {
            wide,
            tall,
            bands: k.bands,
            zone: k.zone,
        }
    }

    /// Keep single-cell clearance for common adult sizes (7–12 cells).
    /// Round other sides up to even sizes through 16, then to multiples of
    /// four. Preserve clearance in tanks smaller than a bucket.
    pub(super) fn bucket(self, w: &World) -> Self {
        let round = |size: i32, limit: i32| {
            let step = match size {
                7..=12 => 1,
                ..=16 => 2,
                _ => 4,
            };
            ((size + step - 1) / step * step).min(limit).max(size)
        };
        Self {
            wide: round(self.wide, cell_fixed(w.width) / ONE),
            tall: round(self.tall, cell_fixed(w.height) / ONE),
            ..self
        }
    }

    fn soft(self) -> bool {
        self.zone != Zone::Surfaces
    }

    fn bands(self) -> u8 {
        (self.bands.0..=self.bands.1).fold(0, |bits, band| bits | (1 << band))
    }

    /// The rectangle swept by the body between positions. For diagonal
    /// moves it includes both corners, so shortcuts can't cut past a wall.
    pub(super) fn sweep(self, w: &World, from: (i32, i32), to: (i32, i32)) -> Option<Rect> {
        let rect = |(x, y)| body_box(self.wide, self.tall, x, y, w.width, w.height);
        Some(rect(from)?.union(rect(to)?))
    }

    fn clear(self, w: &World, from: (i32, i32), to: (i32, i32), band: u8) -> bool {
        self.sweep(w, from, to)
            .is_some_and(|rect| w.fits_rect(rect, Some(band), self.soft()))
    }
}

/// An open vertical prefix of an exact cell footprint, shared this tick.
/// The same footprint may come from different subcell positions or sizes.
#[derive(Clone, Debug)]
struct Rise {
    rect: Rect,
    band: u8,
    soft: bool,
    blocked: bool,
}

#[derive(Clone, Debug, Default)]
pub(in crate::world::creatures) struct Cache {
    fields: Vec<Field>,
    masks: Vec<u16>,
    masks_tick: Option<u64>,
    surface_row: usize,
    plants_version: u64,
    last_search: Option<u64>,
    rises: RefCell<Vec<Rise>>,
    dirty: Vec<Rect>,
}

impl Cache {
    pub(in crate::world::creatures) fn start_tick(&mut self, tick: u64) {
        if self
            .last_search
            .is_some_and(|last| tick.saturating_sub(last) >= IDLE_TICKS)
        {
            *self = Self::default();
        }
        self.clear_rises();
    }

    pub(in crate::world::creatures) fn clear_rises(&mut self) {
        self.rises.get_mut().clear();
    }

    pub(super) fn clear_rise(&self, w: &World, rect: Rect, body: Body, band: u8) -> bool {
        let soft = body.soft();
        if w.creatures.substrate_moved {
            return w.fits_rect(rect, Some(band), soft);
        }
        let mut rises = self.rises.borrow_mut();
        let same_column = |rise: &Rise| {
            (
                rise.rect.x0,
                rise.rect.x1,
                rise.rect.y0,
                rise.band,
                rise.soft,
            ) == (rect.x0, rect.x1, rect.y0, band, soft)
        };
        let index = rises.iter().position(same_column).unwrap_or(rises.len());
        if index == rises.len() {
            rises.push(Rise {
                rect: Rect {
                    y1: rect.y0,
                    ..rect
                },
                band,
                soft,
                blocked: false,
            });
        }
        let rise = &mut rises[index];
        if !rise.blocked {
            let mut memo = None;
            for y in rise.rect.y1..rect.y1 {
                if (rect.x0..rect.x1)
                    .any(|x| w.blocks_with(y * w.width + x, Some(band), soft, &mut memo))
                {
                    rise.blocked = true;
                    break;
                }
                rise.rect.y1 = y + 1;
            }
        }
        rect.y1 <= rise.rect.y1
    }

    pub(super) fn refresh(&mut self, w: &World, keys: &[Body]) {
        if keys.is_empty() {
            return;
        }
        self.last_search = Some(w.tick);
        self.refresh_masks(w);
        self.fields.retain(|field| keys.contains(&field.body));
        for &key in keys {
            let slot = self.fields.iter().position(|field| field.body == key);
            if slot.is_some_and(|i| !self.fields[i].stale) {
                continue;
            }
            let field = Field::build(w, key, &self.masks);
            if let Some(i) = slot {
                self.fields[i] = field;
            } else {
                self.fields.push(field);
            }
        }
    }

    /// Dirty rectangles cover local changes, including edits and creature
    /// movement since the preceding snapshot. A plant's base can change
    /// the bands of cells far away, so a plant version change scans all rows.
    fn refresh_masks(&mut self, w: &World) {
        if self.masks_tick == Some(w.tick) {
            return;
        }
        let first_row = w.surface_row.saturating_sub(1);
        let all = Rect {
            x0: 0,
            y0: first_row,
            x1: w.width,
            y1: w.height,
        };
        let scan_all = self
            .masks_tick
            .is_none_or(|tick| w.tick.saturating_sub(tick) > 1)
            || self.plants_version != w.plants_version()
            || self.surface_row != w.surface_row;
        let dirty = || {
            w.chunks
                .iter()
                .map(|c| c.changed.union(c.changed_next).intersect(all))
                .filter(|r| !r.is_empty())
        };
        self.masks_tick = Some(w.tick);
        self.plants_version = w.plants_version();
        let surface_changed = self.surface_row != w.surface_row;
        self.surface_row = w.surface_row;

        if w.cells.len() > MAX_MASKS {
            self.dirty.clear();
            self.dirty.extend(
                Some(all)
                    .into_iter()
                    .filter(|_| scan_all)
                    .chain(dirty().filter(|_| !scan_all)),
            );
            for field in &mut self.fields {
                field.stale |= surface_changed || field.inputs_changed(w, &self.dirty);
            }
            return;
        }

        self.masks.resize(w.cells.len(), 0);
        let mut changed = 0;
        let mut surface_masks_changed = false;
        let mut memo = None;
        for rect in Some(all)
            .into_iter()
            .filter(|_| scan_all)
            .chain(dirty().filter(|_| !scan_all))
        {
            for y in rect.y0..rect.y1 {
                let start = y * w.width + rect.x0;
                let end = y * w.width + rect.x1;
                let mut row_changed = 0;
                for (offset, cached) in self.masks[start..end].iter_mut().enumerate() {
                    let mask = collision_mask(w, start + offset, &mut memo);
                    row_changed |= *cached ^ mask;
                    *cached = mask;
                }
                changed |= row_changed;
                surface_masks_changed |= y <= w.surface_row && row_changed != 0;
            }
        }
        for field in &mut self.fields {
            field.stale |= surface_changed
                || surface_masks_changed
                || select_mask(changed, field.body.soft()) & field.body.bands() != 0;
        }
    }

    pub(super) fn target(&self, w: &World, k: &Kind, c: &mut Creature) -> Option<Target> {
        if self.last_search != Some(w.tick) {
            return None;
        }
        let body = Body::of(k, c);
        let key = body.bucket(w);
        self.fields
            .iter()
            .find(|field| field.body == key)?
            .target(w, c, body, k.top)
    }
}

fn select_mask(mask: u16, soft: bool) -> u8 {
    mask.to_le_bytes()[usize::from(!soft)]
}

fn collision_mask(w: &World, i: usize, memo: &mut Option<PlantDepth>) -> u16 {
    let m = w.cells[i].material;
    // Water, bubbles and air are equivalent to the flood. Waypoints
    // still have to pass the live water collision check.
    if m == w.creatures.air || w.creatures.swim[usize::from(m.0)] {
        let mask = w
            .covered_substrate(i)
            .map_or(0, |(_, front)| u8::MAX << front);
        return u16::from_le_bytes([mask; 2]);
    }
    if let Some(front) = w.substrate_front_band(i) {
        return u16::from_le_bytes([u8::MAX << front; 2]);
    }
    if w.is_rigid(i) {
        let (front, back) = w.body_bands_at(i);
        let mask = (u8::MAX << front) & (u8::MAX >> (DEPTH_BANDS - 1 - back));
        return u16::from_le_bytes([mask; 2]);
    }
    let (soft, hard) = (0..DEPTH_BANDS).fold((0, 0), |(soft, hard), band| {
        let bit = 1 << band;
        if w.blocks_with(i, Some(band), true, memo) {
            (soft | bit, hard | bit)
        } else {
            (
                soft,
                hard | (u8::from(w.blocks_with(i, Some(band), false, memo)) << band),
            )
        }
    });
    u16::from_le_bytes([soft, hard])
}

/// Starts with the candidate bands and removes any blocked by the box.
fn open_bands(w: &World, masks: &[u16], rect: Rect, mut bands: u8, soft: bool) -> u8 {
    let mut memo = None;
    for y in rect.y0..rect.y1 {
        let row = y * w.width + rect.x0..y * w.width + rect.x1;
        let blocked = if masks.is_empty() {
            row.fold(0, |blocked, i| blocked | collision_mask(w, i, &mut memo))
        } else {
            masks[row].iter().fold(0, |blocked, mask| blocked | mask)
        };
        bands &= !select_mask(blocked, soft);
        if bands == 0 {
            break;
        }
    }
    bands
}

#[derive(Clone, Copy, Debug)]
struct Axis {
    start: i32,
    end: i32,
    step: i32,
    len: usize,
}

impl Axis {
    fn new(start: i32, end: i32, step: i32) -> Self {
        let len = usize::try_from((end - start).max(0)).unwrap_or(0);
        let step_cells = usize::try_from(step).unwrap_or(1);
        Self {
            start,
            end,
            step,
            len: len.div_ceil(step_cells) + 1,
        }
    }

    fn at(self, index: usize) -> i32 {
        let index = i32::try_from(index).unwrap_or(0);
        (self.start + index * self.step).min(self.end)
    }

    fn near(self, pos: i32) -> core::ops::RangeInclusive<usize> {
        let index = usize::try_from((pos - self.start).max(0) / self.step).unwrap_or(0);
        // The last step can be shorter, to cover the far wall or floor.
        index.min(self.len - 1)..=(index + 1).min(self.len - 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Path {
    steps: u32,
    next: u32,
}

impl Path {
    const UNREACHED: Self = Self {
        steps: u32::MAX,
        next: 0,
    };
}

/// On large grids keep only the collision queries read by the flood.
/// Rechecking the queries touched by edits avoids rescanning open cells
/// or building a new field when their collision result is unchanged.
#[derive(Clone, Copy, Debug)]
struct Input {
    rect: Rect,
    open: u8,
    surface: bool,
}

impl Input {
    fn read(self, w: &World, masks: &[u16], body: Body) -> u8 {
        let (bands, soft) = if self.surface {
            (u8::MAX, false)
        } else {
            (body.bands(), body.soft())
        };
        open_bands(w, masks, self.rect, bands, soft)
    }
}

#[derive(Clone, Debug)]
struct Field {
    body: Body,
    stale: bool,
    x: Axis,
    y: Axis,
    paths: Vec<Path>,
    inputs: Vec<Input>,
}

impl Field {
    fn build(w: &World, body: Body, masks: &[u16]) -> Self {
        let (half_w, half_h) = (body.wide * ONE / 2, body.tall * ONE / 2);
        let max_points = if masks.is_empty() {
            MAX_UNMASKED_POINTS
        } else {
            MAX_POINTS
        };
        let mut step = STEP;
        let (x, y) = loop {
            let x = Axis::new(half_w, cell_fixed(w.width) - half_w, step);
            let y = Axis::new(
                (cell_fixed(w.surface_row) + half_h).min(cell_fixed(w.height) - half_h),
                cell_fixed(w.height) - half_h,
                step,
            );
            if x.len * y.len <= max_points {
                break (x, y);
            }
            step *= 2;
        };
        let mut field = Self {
            body,
            stale: false,
            x,
            y,
            inputs: Vec::new(),
            paths: vec![
                Path::UNREACHED;
                x.len * y.len * usize::from(body.bands.1 - body.bands.0 + 1)
            ],
        };
        field.flood(w, masks);
        field
    }

    fn inputs_changed(&self, w: &World, dirty: &[Rect]) -> bool {
        if dirty.is_empty() {
            return false;
        }
        self.inputs.iter().any(|&input| {
            dirty
                .iter()
                .any(|&rect| !rect.intersect(input.rect).is_empty())
                && input.read(w, &[], self.body) != input.open
        })
    }

    fn read_input(&mut self, w: &World, masks: &[u16], rect: Rect, surface: bool) -> u8 {
        let mut input = Input {
            rect,
            surface,
            open: 0,
        };
        input.open = input.read(w, masks, self.body);
        if masks.is_empty() {
            self.inputs.push(input);
        }
        input.open
    }

    fn flood(&mut self, w: &World, masks: &[u16]) {
        let (lo, hi) = self.body.bands;
        let mut queue = Vec::new();
        if w.surface_row == 0 {
            return;
        }
        // Seed at an opening in the nominal waterline. The body's top
        // row and the one above it are clear across all bands, like the
        // live surface gaps. Below that it only needs room in its own band.
        // Air, water and bubbles have the same mask, so ripples cannot
        // move the seeds.
        let y = self.y.at(0);
        for col in 0..self.x.len {
            let x = self.x.at(col);
            let Some(rect) = self.body.sweep(w, (x, y), (x, y)) else {
                continue;
            };
            if rect.y0 != w.surface_row {
                continue;
            }
            let top = Rect {
                y0: rect.y0 - 1,
                y1: rect.y0 + 1,
                ..rect
            };
            if self.read_input(w, masks, top, true) != u8::MAX {
                continue;
            }
            let open = self.read_input(w, masks, rect, false);
            for band in lo..=hi {
                if open & (1 << band) != 0 {
                    let i = self.index(col, 0, band);
                    self.paths[i] = Path {
                        steps: 0,
                        next: node_id(i),
                    };
                    queue.push(i);
                }
            }
        }

        let mut read = 0;
        // Cache swept edges shared by the depth bands during this flood.
        let mut edges = vec![[None; 3]; self.x.len * self.y.len];
        while let Some(&i) = queue.get(read) {
            read += 1;
            let (x, y, band) = self.decode(i);
            let neighbors = [
                y.checked_sub(1).map(|n| (x, n, band, x, n, 0)),
                (x + 1 < self.x.len).then_some((x + 1, y, band, x, y, 1)),
                x.checked_sub(1).map(|n| (n, y, band, n, y, 1)),
                (y + 1 < self.y.len).then_some((x, y + 1, band, x, y, 0)),
                (band < hi).then_some((x, y, band + 1, x, y, 2)),
                (band > lo).then(|| (x, y, band - 1, x, y, 2)),
            ];
            for (nx, ny, next_band, ax, ay, axis) in neighbors.into_iter().flatten() {
                let next = self.index(nx, ny, next_band);
                if self.paths[next].steps != u32::MAX {
                    continue;
                }
                let open = *edges[ay * self.x.len + ax][axis].get_or_insert_with(|| {
                    let from = (self.x.at(x), self.y.at(y));
                    let to = (self.x.at(nx), self.y.at(ny));
                    self.body
                        .sweep(w, from, to)
                        .map_or(0, |rect| self.read_input(w, masks, rect, false))
                });
                if open & (1 << next_band) != 0 {
                    self.paths[next] = Path {
                        steps: self.paths[i].steps + 1,
                        next: node_id(i),
                    };
                    queue.push(next);
                }
            }
        }
    }

    fn index(&self, x: usize, y: usize, band: u8) -> usize {
        (usize::from(band - self.body.bands.0) * self.y.len + y) * self.x.len + x
    }

    fn decode(&self, i: usize) -> (usize, usize, u8) {
        let row = i / self.x.len;
        let band = u8::try_from(row / self.y.len).unwrap_or(0) + self.body.bands.0;
        (i % self.x.len, row % self.y.len, band)
    }

    fn target(&self, w: &World, c: &mut Creature, body: Body, speed: i32) -> Option<Target> {
        let band = c.band();
        if !(body.bands.0..=body.bands.1).contains(&band) {
            return None;
        }
        let mut candidates = [(i64::MAX, 0); 4];
        let mut len = 0;
        for y in self.y.near(c.y) {
            for x in self.x.near(c.x) {
                let node = self.index(x, y, band);
                let steps = self.paths[node].steps;
                if steps == u32::MAX {
                    continue;
                }
                let distance = (self.x.at(x) - c.x).abs() + (self.y.at(y) - c.y).abs();
                candidates[len] = (
                    i64::from(steps) * i64::from(self.x.step) + i64::from(distance),
                    node,
                );
                len += 1;
            }
        }
        candidates[..len].sort_unstable();
        for &(_, node) in &candidates[..len] {
            if let Some(target) = self.follow(w, c, body, speed, node) {
                return Some(target);
            }
        }
        None
    }

    fn follow(
        &self,
        w: &World,
        c: &mut Creature,
        body: Body,
        speed: i32,
        mut node: usize,
    ) -> Option<Target> {
        let band = c.band();
        let from = (c.x, c.y);
        let (x, y, _) = self.decode(node);
        let mut aim = self.waypoint(w, body, node, x, y)?;
        if !body.clear(w, from, aim, band) {
            return None;
        }
        // Look ahead along the field to carry speed through open water.
        // Keep the last confirmed waypoint at a corner or band change.
        for _ in 0..4 {
            let path = self.paths[node];
            let next_node = path.next as usize;
            let (x, y, next_band) = self.decode(next_node);
            if next_band != band {
                if body.clear(w, from, aim, next_band) {
                    c.tz = z_of(next_band);
                    return Some((c.x, c.y, 0).into());
                }
                break;
            }
            let Some(next) = self.waypoint(w, body, next_node, x, y) else {
                break;
            };
            if !body.clear(w, from, next, band) {
                break;
            }
            aim = next;
            node = next_node;
            if self.paths[node].steps == 0 {
                break;
            }
        }
        let remaining = (aim.0 - c.x).abs() + (aim.1 - c.y).abs();
        if remaining == 0 {
            return None;
        }
        c.tz = z_of(band);
        // Ask easing for the full remaining distance on the final approach.
        let precise = remaining <= ONE;
        let speed = if precise { ARRIVE } else { speed };
        Some(Target {
            motion: (aim.0, aim.1, speed),
            precise,
        })
    }

    /// Aim at the current waterline instead of the nominal seed position.
    fn waypoint(
        &self,
        w: &World,
        body: Body,
        node: usize,
        x: usize,
        y: usize,
    ) -> Option<(i32, i32)> {
        let x = self.x.at(x);
        if self.paths[node].steps == 0 {
            let half_w = body.wide * ONE / 2;
            let gaps = &w.creatures.gaps;
            let gap = gaps.get(gaps.partition_point(|g| cell_fixed(g.x1) < x + half_w))?;
            return (cell_fixed(gap.x0) <= x - half_w)
                .then(|| (x, cell_fixed(gap.row) + body.tall * ONE / 2));
        }
        Some((x, self.y.at(y)))
    }
}

fn node_id(index: usize) -> u32 {
    // The field contains at most MAX_POINTS * DEPTH_BANDS vertices.
    u32::try_from(index).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Brush, MaterialTable, WorldConfig};

    fn tank(width: usize, height: usize) -> World {
        World::new(
            WorldConfig {
                width,
                height,
                seed: 0,
                water_level: 0.75,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap()
    }

    fn body(wide: i32) -> Body {
        Body {
            wide,
            tall: 4,
            bands: (0, 2),
            zone: Zone::Mid,
        }
    }

    #[test]
    fn surface_ripples_and_bubbles_keep_the_cached_field() {
        let mut w = tank(40, 40);
        let mut cache = Cache::default();
        let key = body(4);
        cache.refresh(&w, &[key]);
        let paths = cache.fields[0].paths.as_ptr();
        let i = w.surface_row * w.width + 1;
        let bubble = w.materials().id("air_bubble").unwrap();
        for material in [w.creatures.air, bubble, w.creatures.water] {
            w.tick += 1;
            w.cells[i].material = material;
            w.mark_changed(1, w.surface_row);
            cache.refresh(&w, &[key]);
            assert_eq!(paths, cache.fields[0].paths.as_ptr());
        }
    }

    #[test]
    fn filling_a_gap_changes_the_field_on_the_next_tick() {
        let mut w = tank(40, 40);
        let key = body(4);
        let rock = w.materials().id("rock").unwrap();
        let water = w.creatures.water;
        let mut cache = Cache::default();
        let y = w.surface_row;
        let lid = Rect {
            x0: 10,
            y0: y,
            x1: 30,
            y1: y + 3,
        };
        let mut gaps = Vec::new();
        w.surface_gaps(&mut gaps);
        assert_eq!(gaps.len(), 1);
        cache.refresh(&w, &[key]);
        let node = cache.fields[0].index(8, 0, 0);
        assert_eq!(cache.fields[0].paths[node].steps, 0);

        w.tick += 1;
        w.fill_rect(lid, rock, Brush::Replace).unwrap();
        gaps.clear();
        w.surface_gaps(&mut gaps);
        assert_eq!(gaps.len(), 2);
        cache.refresh(&w, &[key]);
        assert_ne!(cache.fields[0].paths[node].steps, 0);

        w.tick += 1;
        w.fill_rect(lid, water, Brush::Replace).unwrap();
        cache.refresh(&w, &[key]);
        assert_eq!(cache.fields[0].paths[node].steps, 0);
    }

    #[test]
    fn six_body_sizes_get_fields_in_the_same_tick() {
        let w = tank(40, 40);
        let keys = [3, 5, 7, 9, 10, 11].map(|wide| body(wide).bucket(&w));
        let mut cache = Cache::default();
        cache.refresh(&w, &keys);
        assert_eq!(cache.fields.len(), keys.len());
        for (field, key) in cache.fields.iter().zip(keys) {
            assert_eq!(field.body, key);
            assert!(field.paths.iter().any(|path| path.steps == 0));
        }
        cache.start_tick(w.tick + IDLE_TICKS);
        assert!(cache.fields.is_empty() && cache.masks.is_empty());
        assert_eq!(cache.masks.capacity(), 0);
    }

    #[test]
    fn the_coarse_grid_covers_the_far_wall_and_floor() {
        let w = tank(512, 500);
        let mut cache = Cache::default();
        cache.refresh(&w, &[body(6)]);
        let field = &cache.fields[0];
        assert!(field.x.step > STEP);
        assert!(field.x.len * field.y.len <= MAX_POINTS);
        assert_eq!(field.x.at(field.x.len - 1), cell_fixed(w.width - 3));
        assert_eq!(field.y.at(field.y.len - 1), cell_fixed(w.height - 2));
        let corner = field.index(field.x.len - 1, field.y.len - 1, 0);
        assert_ne!(field.paths[corner].steps, u32::MAX);
    }

    #[test]
    fn a_large_tank_checks_edited_inputs_without_a_cell_mask() {
        let mut w = tank(800, 500);
        let mut cache = Cache::default();
        let key = body(6);
        cache.refresh(&w, &[key]);
        let field = &cache.fields[0];
        assert_eq!(cache.masks, [] as [u16; 0]);
        assert!(field.x.len * field.y.len <= MAX_UNMASKED_POINTS);
        let node = field.index(0, 0, 0);
        let paths = field.paths.as_ptr();
        assert_eq!(field.paths[node].steps, 0);

        w.tick += 1;
        let rock = w.materials().id("rock").unwrap();
        let y = w.surface_row;
        w.cells[y * w.width].material = w.creatures.air;
        w.mark_changed(0, y);
        cache.refresh(&w, &[key]);
        assert_eq!(cache.fields[0].paths.as_ptr(), paths);

        w.tick += 1;
        w.fill_rect(
            Rect {
                x0: 0,
                y0: y,
                x1: 8,
                y1: y + 3,
            },
            rock,
            Brush::Replace,
        )
        .unwrap();
        cache.refresh(&w, &[key]);
        assert_ne!(cache.fields[0].paths[node].steps, 0);
        let fresh = Field::build(&w, key, &[]);
        assert_eq!(cache.fields[0].paths, fresh.paths);
    }

    #[test]
    fn a_blocked_next_edge_tries_another_candidate() {
        let mut w = tank(40, 40);
        let kind = w.species().id("honey_gourami").unwrap();
        let id = w.add_creature(kind, 10, 22).unwrap();
        let mut c = w.creature(id).unwrap().clone();
        (c.x, c.y, c.z) = (10 * ONE, 22 * ONE, z_of(0));
        let key = body(4);
        let mut cache = Cache::default();
        cache.refresh(&w, &[key]);
        let field = &cache.fields[0];
        let rock = w.materials().id("rock").unwrap();
        w.cells[19 * w.width + 8].material = rock;
        let start = field.index(4, 5, 0);
        assert!(field.follow(&w, &mut c, key, ONE, start).is_none());
        let target = field.target(&w, &mut c, key, ONE).unwrap();
        assert_eq!(target.motion, (12 * ONE, 22 * ONE, ONE));
    }

    #[test]
    fn a_body_wider_than_the_tank_has_no_route() {
        let w = tank(16, 40);
        let mut cache = Cache::default();
        let key = body(17).bucket(&w);
        cache.refresh(&w, &[key]);
        assert!(
            cache.fields[0]
                .paths
                .iter()
                .all(|path| path.steps == u32::MAX)
        );
    }
}
