//! Whole-cell stretching for the fixed-height filter sprites.

use super::{DeviceArt, FilterSize, SizesDef, Sprite, TEXELS_PER_CELL};

/// Most cells a stretched sprite may span a side. A source sprite is at most
/// 64 cells; a 300 W heater is 71.
const MAX_SIZED_SIDE: usize = 80;

/// Maps each output cell back to the original art. Feature coordinates use
/// the retained cells on either side of a cut, or the original at a repeat.
struct Axis {
    sources: Vec<usize>,
    cut_start: usize,
    cut_end: usize,
    added: usize,
}

impl Axis {
    fn new(len: usize, band: Option<[usize; 2]>, delta: i32) -> Result<Self, &'static str> {
        let mut sources: Vec<_> = (0..len).collect();
        let Some([first, last]) = band else {
            return if delta == 0 {
                Ok(Self {
                    sources,
                    cut_start: len,
                    cut_end: len,
                    added: 0,
                })
            } else {
                Err("a nonzero size delta needs a stretch band")
            };
        };
        if first > last || last >= len {
            return Err("stretch band must be an inclusive range inside the sprite");
        }

        let band_len = last - first + 1;
        let count = delta.unsigned_abs() as usize;
        let (cut_start, cut_end, added) = if delta < 0 {
            if count >= band_len {
                return Err("a shrinking stretch band must retain at least one cell");
            }
            let start = first + (band_len - count) / 2;
            sources.drain(start..start + count);
            (start, start + count, 0)
        } else {
            if len + count > MAX_SIZED_SIDE {
                return Err("sized sprite sides must be at most 80 cells");
            }
            let end = last + 1;
            sources.splice(end..end, (first..=last).cycle().take(count));
            (end, end, count)
        };
        Ok(Self {
            sources,
            cut_start,
            cut_end,
            added,
        })
    }

    /// Maps an existing feature, keeping it on a surviving cell in its band.
    fn map(&self, cell: usize) -> usize {
        if cell < self.cut_start {
            cell
        } else if cell < self.cut_end {
            self.cut_start
        } else {
            cell - (self.cut_end - self.cut_start) + self.added
        }
    }

    fn texels(&self, per_cell: usize) -> impl Iterator<Item = usize> + '_ {
        self.sources
            .iter()
            .flat_map(move |&cell| cell * per_cell..(cell + 1) * per_cell)
    }
}

impl DeviceArt {
    pub(super) fn stretched(
        &self,
        def: &SizesDef,
        size: FilterSize,
        [dw, dh]: [i32; 2],
        rated_flow: f32,
        watts: f32,
    ) -> Result<Self, &'static str> {
        let cols = Axis::new(self.size.0, def.stretch_cols, dw)?;
        let rows = Axis::new(self.size.1, Some(def.stretch_rows), dh)?;
        let width = cols.sources.len();
        let height = rows.sources.len();
        let footprint: Vec<_> = rows
            .sources
            .iter()
            .flat_map(|&y| {
                cols.sources
                    .iter()
                    .map(move |&x| self.footprint[y * self.size.0 + x])
            })
            .collect();
        let map_point = |(x, y)| (cols.map(x), rows.map(y));
        let covered = |(x, y): (usize, usize)| x < width && y < height && footprint[y * width + x];
        let map_points = |points: &[(usize, usize)]| {
            let mut mapped = Vec::with_capacity(points.len());
            for point in points.iter().copied().map(map_point) {
                if !covered(point) || mapped.contains(&point) {
                    return Err("size stretch must preserve each intake and bubble outlet");
                }
                mapped.push(point);
            }
            Ok(mapped)
        };
        let nozzle = self.nozzle.map(map_point);
        let intakes = map_points(&self.intakes)?;
        let bubble_outlets = map_points(&self.bubble_outlets)?;
        let graze_rows = self.graze_rows.map(|(a, b)| (rows.map(a), rows.map(b)));
        let back_band_from = self.back_band_from.map(|y| rows.map(y));
        let spillway = self
            .spillway
            .map(|(a, b, y)| (cols.map(a), cols.map(b), rows.map(y)));
        if nozzle.is_some_and(|p| !covered(p))
            || spillway.is_some_and(|(a, b, y)| {
                !covered((a, y))
                    || !covered((b, y))
                    || self
                        .spillway
                        .is_some_and(|(old_a, old_b, _)| old_a < old_b && a == b)
            })
            || back_band_from.is_some_and(|y| y == 0 || y >= height)
            || graze_rows.is_some_and(|(_, b)| b >= height)
        {
            return Err("size stretch must preserve the nozzle, spillway and row features");
        }
        // Only a filter's flow scales with its rated flow.
        let size_multiplier = if self.rated_flow > 0.0 {
            rated_flow / self.rated_flow
        } else {
            1.0
        };
        Ok(Self {
            sprite: Sprite {
                width: width * TEXELS_PER_CELL,
                height: height * TEXELS_PER_CELL,
                frames: stretch_frames(&self.sprite.frames, self.size.0, &cols, &rows, 2),
                fine_frames: stretch_frames(&self.sprite.fine_frames, self.size.0, &cols, &rows, 4),
                icon: self.sprite.icon.clone(),
            },
            size: (width, height),
            filter_size: size,
            rated_flow,
            watts,
            size_multiplier,
            cells: footprint.iter().filter(|&&f| f).count(),
            footprint,
            nozzle,
            intakes,
            bubble_outlets,
            graze_rows,
            back_band_from,
            spillway,
            kind: self.kind,
            label: self.label.clone(),
            mount: self.mount,
            sizeable: self.sizeable,
            nozzle_dir: self.nozzle_dir,
            flow_scale: self.flow_scale,
            bubble_rate: self.bubble_rate,
            fry_safe: self.fry_safe,
            tube_stretch: None,
        })
    }
}

fn stretch_frames(
    frames: &[Vec<[u8; 4]>],
    width: usize,
    cols: &Axis,
    rows: &Axis,
    per_cell: usize,
) -> Vec<Vec<[u8; 4]>> {
    frames
        .iter()
        .map(|frame| {
            rows.texels(per_cell)
                .flat_map(|y| {
                    cols.texels(per_cell)
                        .map(move |x| frame[y * width * per_cell + x])
                })
                .collect()
        })
        .collect()
}
