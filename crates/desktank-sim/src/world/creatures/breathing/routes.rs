//! Shared distance fields for surfacing when the direct column is blocked.
//! Each vertex is a body position in one depth band. The flood starts at
//! the surface and crosses only edges whose entire swept box is open.

use super::super::{ARRIVE, Creature, DEPTH_BANDS, Kind, ONE, World, body_box, extent, z_of};
use super::{Gap, cell_fixed};
use crate::grid::Rect;

/// Two-cell steps in ordinary tanks. Larger grids use a wider spacing
/// to keep the number of vertices and amount of work bounded.
const STEP: i32 = 2 * ONE;
const MAX_POINTS: usize = 16_384;
pub(super) const MAX_FIELDS: usize = 4;
/// Keep one byte per cell to distinguish collision edits from visual edits
/// and moving food or bubbles. Larger worlds just invalidate on any edit.
const MAX_MASKS: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Body {
    wide: i32,
    tall: i32,
    bands: (u8, u8),
}

impl Body {
    pub(super) fn of(k: &Kind, c: &Creature) -> Self {
        let (wide, tall) = extent(k, c.turn);
        Self {
            wide,
            tall,
            bands: k.bands,
        }
    }

    /// The rectangle swept by the body between positions. For diagonal
    /// moves it includes both corners, so shortcuts can't cut past a wall.
    fn sweep(self, w: &World, from: (i32, i32), to: (i32, i32)) -> Option<Rect> {
        let rect = |(x, y)| body_box(self.wide, self.tall, x, y, w.width, w.height);
        Some(rect(from)?.union(rect(to)?))
    }

    fn clear(self, w: &World, from: (i32, i32), to: (i32, i32), band: u8) -> bool {
        self.sweep(w, from, to)
            .is_some_and(|rect| w.fits_rect(rect, Some(band), true))
    }
}

#[derive(Clone, Debug, Default)]
pub(in crate::world::creatures) struct Cache {
    fields: Vec<Field>,
    masks: Vec<u8>,
    tick: Option<u64>,
    plants_version: u64,
}

impl Cache {
    pub(super) fn refresh(&mut self, w: &World, keys: &[Body], gaps_changed: bool) {
        if keys.is_empty() {
            self.fields.clear();
            self.tick = None;
            return;
        }
        // A change at a stem's base can affect leaf bands far from the edit.
        let scan_all = self
            .tick
            .is_none_or(|tick| tick.checked_add(1) != Some(w.tick))
            || self.plants_version != w.plants_version();
        self.tick = Some(w.tick);
        self.plants_version = w.plants_version();
        let collision_changed = self.refresh_masks(w, scan_all);
        if gaps_changed || collision_changed {
            self.fields.clear();
        }
        self.fields.retain(|field| keys.contains(&field.body));
        for &key in keys {
            if self.fields.iter().all(|field| field.body != key) {
                self.fields.push(Field::build(w, key, &self.masks));
            }
        }
    }

    fn refresh_masks(&mut self, w: &World, scan_all: bool) -> bool {
        let dirty = || {
            w.chunks
                .iter()
                .map(|c| c.changed.union(c.changed_next))
                .filter(|r| !r.is_empty())
        };
        if w.cells.len() > MAX_MASKS {
            return scan_all || dirty().next().is_some();
        }
        self.masks.resize(w.cells.len(), 0);
        let mut changed = false;
        let mut memo = None;
        let full = Rect {
            x0: 0,
            y0: 0,
            x1: w.width,
            y1: w.height,
        };
        for rect in Some(full)
            .into_iter()
            .filter(|_| scan_all)
            .chain(dirty().filter(|_| !scan_all))
        {
            for y in rect.y0..rect.y1 {
                for i in y * w.width + rect.x0..y * w.width + rect.x1 {
                    let mask = if w.creatures.swim[usize::from(w.cells[i].material.0)]
                        && w.covered_substrate(i).is_none()
                    {
                        0
                    } else {
                        (0..DEPTH_BANDS).fold(0, |bits, band| {
                            bits | (u8::from(w.blocks_with(i, Some(band), true, &mut memo)) << band)
                        })
                    };
                    changed |= self.masks[i] != mask;
                    self.masks[i] = mask;
                }
            }
        }
        changed
    }

    pub(super) fn target(&self, w: &World, k: &Kind, c: &mut Creature) -> Option<(i32, i32, i32)> {
        let body = Body::of(k, c);
        self.fields
            .iter()
            .find(|field| field.body == body)?
            .target(w, c, k.top)
    }
}

/// Starts with the candidate bands and removes any blocked by the box.
fn open_bands(w: &World, masks: &[u8], rect: Rect, mut bands: u8) -> u8 {
    if masks.is_empty() {
        return (0..DEPTH_BANDS)
            .filter(|&band| bands & (1 << band) != 0 && w.fits_rect(rect, Some(band), true))
            .fold(0, |open, band| open | (1 << band));
    }
    for y in rect.y0..rect.y1 {
        let row = &masks[y * w.width + rect.x0..y * w.width + rect.x1];
        bands &= !row.iter().fold(0, |blocked, mask| blocked | mask);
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

#[derive(Clone, Copy, Debug)]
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

#[derive(Clone, Debug)]
struct Field {
    body: Body,
    x: Axis,
    y: Axis,
    paths: Vec<Path>,
    /// The y coordinate where the body actually touches air, by column.
    air: Vec<i32>,
}

impl Field {
    fn build(w: &World, body: Body, masks: &[u8]) -> Self {
        let (half_w, half_h) = (body.wide * ONE / 2, body.tall * ONE / 2);
        let mut step = STEP;
        let (x, y) = loop {
            let x = Axis::new(half_w, cell_fixed(w.width) - half_w, step);
            let y = Axis::new(
                (cell_fixed(w.surface_row) + half_h).min(cell_fixed(w.height) - half_h),
                cell_fixed(w.height) - half_h,
                step,
            );
            if x.len * y.len <= MAX_POINTS {
                break (x, y);
            }
            step *= 2;
        };
        let mut field = Self {
            body,
            x,
            y,
            paths: vec![
                Path::UNREACHED;
                x.len * y.len * usize::from(body.bands.1 - body.bands.0 + 1)
            ],
            air: vec![0; x.len],
        };
        field.flood(w, masks, (half_w, half_h));
        field
    }

    fn flood(&mut self, w: &World, masks: &[u8], (half_w, half_h): (i32, i32)) {
        let (lo, hi) = self.body.bands;
        let bands = (lo..=hi).fold(0, |bits, b| bits | (1 << b));
        let mut queue = Vec::new();
        let mut gap = w.creatures.gaps.iter().peekable();
        for col in 0..self.x.len {
            let x = self.x.at(col);
            while gap.peek().is_some_and(|g| cell_fixed(g.x1) < x + half_w) {
                gap.next();
            }
            let Some(&Gap { x0, x1, row }) = gap.peek().copied() else {
                break;
            };
            if !(cell_fixed(x0) + half_w..=cell_fixed(x1) - half_w).contains(&x) {
                continue;
            }
            let y = cell_fixed(row) + half_h;
            let row_at = self.y.near(y).find(|&row| self.y.at(row) >= y);
            let Some(row_at) = row_at else { continue };
            let Some(rect) = self.body.sweep(w, (x, y), (x, self.y.at(row_at))) else {
                continue;
            };
            if rect.y0 == 0
                || !(rect.x0..rect.x1)
                    .any(|x| w.cells[(rect.y0 - 1) * w.width + x].material == w.creatures.air)
            {
                continue;
            }
            self.air[col] = y;
            let open = open_bands(w, masks, rect, bands);
            for band in lo..=hi {
                if open & (1 << band) != 0 {
                    let i = self.index(col, row_at, band);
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
                        .map_or(0, |rect| open_bands(w, masks, rect, bands))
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

    fn target(&self, w: &World, c: &mut Creature, speed: i32) -> Option<(i32, i32, i32)> {
        let band = c.band();
        if !(self.body.bands.0..=self.body.bands.1).contains(&band) {
            return None;
        }
        let from = (c.x, c.y);
        let mut best = None;
        for y in self.y.near(c.y) {
            for x in self.x.near(c.x) {
                let i = self.index(x, y, band);
                let at = (self.x.at(x), self.y.at(y));
                let steps = self.paths[i].steps;
                let distance = (at.0 - c.x).abs() + (at.1 - c.y).abs();
                let score = i64::from(steps) * i64::from(self.x.step) + i64::from(distance);
                if steps != u32::MAX
                    && best.is_none_or(|(found, _)| score < found)
                    && self.body.clear(w, from, at, band)
                {
                    best = Some((score, i));
                }
            }
        }
        let (_, mut node) = best?;
        let (x, y, _) = self.decode(node);
        let mut aim = (self.x.at(x), self.y.at(y));
        c.tz = z_of(band);
        // Look ahead along the field to carry speed through open water.
        // Keep the last confirmed waypoint at a corner or band change.
        for _ in 0..4 {
            let path = self.paths[node];
            let next_node = path.next as usize;
            let (x, y, next_band) = self.decode(next_node);
            if next_band != band {
                if self.body.clear(w, from, aim, next_band) {
                    c.tz = z_of(next_band);
                    return Some((c.x, c.y, 0));
                }
                break;
            }
            let reached_air = path.steps == 0;
            let next = (
                self.x.at(x),
                if reached_air {
                    self.air[x]
                } else {
                    self.y.at(y)
                },
            );
            if !self.body.clear(w, from, next, band) {
                break;
            }
            aim = next;
            node = next_node;
            if reached_air {
                break;
            }
        }
        // Close to a waypoint, ask the easing in `steer` for the full
        // remaining distance, subject to the creature's speed limit.
        // Rounding the speed to zero early can leave the next edge blocked.
        let remaining = (aim.0 - c.x).abs() + (aim.1 - c.y).abs();
        let speed = if remaining <= ONE { ARRIVE } else { speed };
        (remaining > 0).then_some((aim.0, aim.1, speed))
    }
}

fn node_id(index: usize) -> u32 {
    // The field contains at most MAX_POINTS * DEPTH_BANDS vertices.
    u32::try_from(index).unwrap_or(0)
}
