//! A render-only lightmap. Each row shifts by the difference in the sun's
//! shear between rows, so a ray follows a straight line without repeated
//! interpolation. A short filter across each row softens the shadow edges.

use desktank_sim::daylight::{self, DaylightSchedule, MINUTES_PER_DAY, PolarDaylight};
use desktank_sim::ecology::LightConfig;
use desktank_sim::{ALGAE_DENSITY_MASK, DEPTH_BANDS, MaterialId, Rect, World};

use crate::palette::GroundStyle;

pub(crate) const SCALE: u32 = 4;
const MAX_BUCKET: i8 = 8;
const SLOPE_STEPS: i32 = 4;
const AMBIENT: [f32; 3] = [0.62, 0.65, 0.71];
/// Steps from neutral to the full warm or cool grade.
const TONE_STEPS: i8 = 4;
/// Low sun lights the tank amber and rose while the sky fills the shade with
/// blue. The daylight tint is multiplied on top, so both stay gentle.
const WARM_DIRECT: [f32; 3] = [1.0, 0.95, 0.88];
const WARM_AMBIENT: [f32; 3] = [0.60, 0.64, 0.78];
/// Moonlight is cool and slightly dimmer than daylight; its shade is bluer.
const MOON_DIRECT: [f32; 3] = [0.78, 0.90, 1.0];
const MOON_AMBIENT: [f32; 3] = [0.54, 0.62, 0.84];
/// The palette already darkens deep water. Leave most direct light intact
/// along an open ray so a caster still reads clearly on the bed.
const WATER_ABSORPTION_SCALE: f32 = 0.10;

/// Directional lighting preference, independent of the simulation's light field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lighting {
    /// The original flat daylight tint and painted bevels.
    Off,
    /// Light from a fixed angle above the left pane.
    Fixed,
    /// Light crosses the tank in discrete steps during the day.
    #[default]
    Solar,
}

impl Lighting {
    /// Parses a setting's stable name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "off" => Some(Self::Off),
            "fixed" => Some(Self::Fixed),
            "solar" => Some(Self::Solar),
            _ => None,
        }
    }
}

/// The quantized direction and daylight state, shared by timed render effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sun {
    bucket: i8,
    up: bool,
    /// The grade of the light, in steps from cool moonlight (negative)
    /// through neutral daylight to the warm low sun (positive).
    tone: i8,
}

impl Sun {
    pub(crate) fn at(lighting: Lighting, minute: u16, schedule: DaylightSchedule) -> Option<Self> {
        if lighting == Lighting::Off {
            return None;
        }
        let gap = |from, to| (to + MINUTES_PER_DAY - from) % MINUTES_PER_DAY;
        let up = match schedule.polar {
            PolarDaylight::Normal => {
                gap(schedule.dawn_start, minute) < gap(schedule.dawn_start, schedule.night_start)
            }
            PolarDaylight::PolarDay => true,
            PolarDaylight::PolarNight => false,
        };
        let bucket = match (lighting, schedule.polar, up) {
            (Lighting::Fixed, _, _) => 3,
            (Lighting::Solar, PolarDaylight::Normal, true) => {
                let length = gap(schedule.dawn_peak, schedule.dusk_peak);
                let elapsed = if gap(schedule.dawn_start, minute)
                    < gap(schedule.dawn_start, schedule.dawn_peak)
                {
                    0
                } else {
                    gap(schedule.dawn_peak, minute).min(length)
                };
                quantize(elapsed, length)
            }
            _ => 0,
        };
        Some(Self {
            bucket,
            up,
            tone: tone(minute, schedule),
        })
    }

    /// Direction the light travels in grid coordinates (positive y is down).
    #[must_use]
    pub fn direction(self) -> [f32; 2] {
        let slope = f32::from(self.bucket) * 0.25;
        let y = (1.0 + slope * slope).sqrt().recip();
        [slope * y, y]
    }

    /// Strength of the daytime lighting effects, 0 to 1: the daylight
    /// times the sun's height, which is least when it grazes.
    #[must_use]
    pub(crate) fn daylight_strength(self, daylight: f32) -> f32 {
        if !self.up {
            return 0.0;
        }
        let high = ((self.direction()[1] - 0.4) / 0.6).clamp(0.0, 1.0);
        daylight.clamp(0.0, 1.0) * (0.25 + 0.75 * high)
    }

    /// Whether the schedule is in daylight or a twilight ramp.
    #[must_use]
    pub fn is_up(self) -> bool {
        self.up
    }
}

/// Follows the daylight tint's red-to-blue balance, which is warm at
/// sunrise and sunset and cool at night, in `TONE_STEPS` steps. A grade
/// that moves only when a step changes keeps a settled tank from redrawing
/// every minute of a twilight ramp.
fn tone(minute: u16, schedule: DaylightSchedule) -> i8 {
    let [red, _, blue] = daylight::tint_with_schedule(minute, schedule);
    // The warmest and coolest tints differ by about this much in red - blue.
    let warm = ((red - blue) / 0.36).clamp(0.0, 1.0);
    let cool = ((blue - red) / 0.28).clamp(0.0, 1.0);
    #[allow(clippy::cast_possible_truncation)] // within -4..=4
    let steps = ((warm - cool) * f32::from(TONE_STEPS)).round() as i8;
    steps
}

/// The ambient and direct light colours for a tone step.
fn grade(tone: i8) -> ([f32; 3], [f32; 3]) {
    let amount = f32::from(tone.abs().min(TONE_STEPS)) / f32::from(TONE_STEPS);
    let (ambient, direct) = if tone >= 0 {
        (WARM_AMBIENT, WARM_DIRECT)
    } else {
        (MOON_AMBIENT, MOON_DIRECT)
    };
    let mix = |from: [f32; 3], to: [f32; 3]| {
        std::array::from_fn(|c| from[c] + (to[c] - from[c]) * amount)
    };
    (mix(AMBIENT, ambient), mix([1.0; 3], direct))
}

/// Light colour by direct visibility: the ambient grade rising to the
/// direct grade.
fn colour_table(tone: i8) -> [[u8; 4]; 256] {
    let (ambient, direct) = grade(tone);
    std::array::from_fn(|level| {
        let alpha = u8::try_from(level).unwrap_or_default();
        let visibility = f32::from(alpha) / 255.0;
        let [r, g, b] =
            std::array::from_fn(|c| unorm(ambient[c] + (direct[c] - ambient[c]) * visibility));
        [r, g, b, alpha]
    })
}

fn quantize(elapsed: u16, length: u16) -> i8 {
    if length == 0 {
        return 0;
    }
    // Spend more of the day close to overhead and turn fastest at low sun.
    let length = i32::from(length);
    let phase = length - 2 * i32::from(elapsed);
    let magnitude = (i32::from(MAX_BUCKET) * phase.abs() * phase.abs() + length * length / 2)
        / (length * length);
    i8::try_from(phase.signum() * magnitude).unwrap_or_default()
}

pub(crate) fn size((width, height): (u32, u32)) -> (u32, u32) {
    (width.div_ceil(SCALE), height.div_ceil(SCALE))
}

#[derive(Clone, Copy, Debug, Default)]
struct MaterialLight {
    opacity: u8,
    watery: bool,
    substrate: bool,
}

/// CPU storage shared by the dirty-cell path and the light-angle updates.
#[derive(Debug)]
pub(crate) struct Lightmap {
    width: usize,
    height: usize,
    clear: Vec<f32>,
    bed: Vec<bool>,
    // Cache the per-material light input from the sim without touching its field.
    materials: [MaterialLight; 256],
    coat_version: Option<u64>,
    build_band: u8,
    depths: Vec<u8>,
    bucket: Option<i8>,
    tone: i8,
    initialized: bool,
    cells_changed: bool,
    rays: Vec<f32>,
    next: Vec<f32>,
    row: Vec<f32>,
    /// Each block's per-column transmittance over a multi-column ray step.
    through: Vec<f32>,
    bed_surface: Vec<Option<f32>>,
    received: Vec<f32>,
    pixels: Vec<u8>,
    colours: [[u8; 4]; 256],
}

impl Lightmap {
    pub(crate) fn new((width, height): (u32, u32)) -> Self {
        let (width, height) = (width as usize, height as usize);
        Self {
            width,
            height,
            clear: vec![1.0; width * height],
            bed: vec![false; width * height],
            materials: [MaterialLight::default(); 256],
            coat_version: None,
            build_band: 0,
            depths: Vec::new(),
            bucket: None,
            tone: 0,
            initialized: false,
            cells_changed: false,
            rays: vec![1.0; width],
            next: vec![1.0; width],
            row: vec![1.0; width],
            through: vec![1.0; width],
            bed_surface: vec![None; width],
            received: vec![1.0; width],
            pixels: vec![255; width * height * 4],
            colours: colour_table(0),
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.coat_version = None;
        self.initialized = false;
    }

    /// Bilinear direct-light visibility at a sprite centre in grid cells.
    /// Matches the clamp-to-edge sampling of the lightmap's alpha plane.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    pub(crate) fn visibility_at(&self, (x, y): (f32, f32)) -> f32 {
        let axis = |position: f32, len: usize| {
            let last = len - 1;
            let sample = (position / SCALE as f32 - 0.5).clamp(0.0, last as f32);
            let lo = sample as usize;
            (lo, (lo + 1).min(last), sample.fract())
        };
        let (x0, x1, tx) = axis(x, self.width);
        let (y0, y1, ty) = axis(y, self.height);
        let alpha = |x, y| f32::from(self.pixels[(y * self.width + x) * 4 + 3]) / 255.0;
        let row = |y| alpha(x0, y) + (alpha(x1, y) - alpha(x0, y)) * tx;
        row(y0) + (row(y1) - row(y0)) * ty
    }

    /// Hidden and ghosted bands expose the layers behind them to the light.
    pub(crate) fn set_build_band(&mut self, band: u8) {
        if band != self.build_band {
            self.build_band = band;
            self.coat_version = None;
        }
    }

    /// Updates only the blocks intersecting the renderer's dirty cell rect.
    pub(crate) fn dirty_cells(&mut self, world: &World, area: Rect) {
        self.cells_changed = true;
        // A new world or build band refreshes the whole plane in update().
        if self.coat_version.is_some() {
            self.refresh(world, area);
        }
    }

    /// Produces a new image only when its inputs change. Off uses one neutral
    /// image, and can discard updates until lighting is enabled again.
    pub(crate) fn update(&mut self, world: &World, sun: Option<Sun>) -> Option<&[u8]> {
        let bucket = sun.map(|sun| sun.bucket);
        let tone = sun.map_or(0, |sun| sun.tone);
        let mut changed = !self.initialized || self.bucket != bucket || self.tone != tone;
        if self.tone != tone {
            self.colours = colour_table(tone);
        }
        if let Some(bucket) = bucket {
            if let Some(version) = self.coat_version {
                // Only the blocks whose coat density moved need new inputs.
                if version != world.coat_version() {
                    for area in world.changed_coat_density(version) {
                        self.refresh(world, area);
                        changed = true;
                    }
                }
            } else {
                for id in 0..=u8::MAX {
                    let material = MaterialId(id);
                    let (opacity, watery) = world.material_light_attenuation(material);
                    let substrate = world.materials().get(material).is_some_and(|m| {
                        matches!(
                            GroundStyle::for_material(m),
                            GroundStyle::Sand | GroundStyle::Gravel | GroundStyle::Aquasoil
                        )
                    });
                    self.materials[usize::from(id)] = MaterialLight {
                        opacity,
                        watery,
                        substrate,
                    };
                }
                self.refresh(
                    world,
                    Rect {
                        x0: 0,
                        y0: 0,
                        x1: world.width(),
                        y1: world.height(),
                    },
                );
                changed = true;
            }
            self.coat_version = Some(world.coat_version());
            changed |= self.cells_changed;
            if changed {
                self.sweep(bucket, world.surface_row(), world.ecology().light.water);
            }
        } else {
            self.coat_version = None;
            if changed {
                self.pixels.fill(255);
            }
        }
        self.initialized = true;
        self.bucket = bucket;
        self.tone = tone;
        self.cells_changed = false;
        changed.then_some(&self.pixels)
    }

    fn refresh(&mut self, world: &World, area: Rect) {
        let scale = SCALE as usize;
        let coats = (world.coated_cells() > 0).then_some(world.coat());
        let cfg = world.ecology().light;
        let tile_area = Rect {
            x0: area.x0 / scale * scale,
            y0: area.y0 / scale * scale,
            x1: (area.x1.next_multiple_of(scale)).min(world.width()),
            y1: (area.y1.next_multiple_of(scale)).min(world.height()),
        };
        let build = self.build_band != 0;
        if build {
            world.render_bands(tile_area, &mut self.depths);
        }
        let stride = tile_area.x1 - tile_area.x0;
        let surface = world.surface_row();
        for by in area.y0 / scale..area.y1.div_ceil(scale) {
            let y0 = by * scale;
            let y1 = (y0 + scale).min(world.height());
            for bx in area.x0 / scale..area.x1.div_ceil(scale) {
                let x0 = bx * scale;
                let x1 = (x0 + scale).min(world.width());
                let mut opaque = 0u16;
                let mut water = 0u8;
                let mut film = 0u8;
                let mut substrate = 0u8;
                for y in y0..y1 {
                    let start = y * world.width() + x0;
                    let end = start + x1 - x0;
                    if build {
                        let column = x0 - tile_area.x0;
                        let row = (y - tile_area.y0) * stride;
                        for (dx, (cell, &tag)) in world.cells()[start..end]
                            .iter()
                            .zip(&self.depths[row + column..])
                            .enumerate()
                        {
                            let i = start + dx;
                            let (material, density) =
                                self.build_cell(world, i, cell.material, tag, y >= surface);
                            opaque += u16::from(material.opacity);
                            water += u8::from(material.watery);
                            substrate += u8::from(material.substrate);
                            film += density;
                        }
                    } else {
                        for cell in &world.cells()[start..end] {
                            let material = self.materials[usize::from(cell.material.0)];
                            opaque += u16::from(material.opacity);
                            water += u8::from(material.watery);
                            substrate += u8::from(material.substrate);
                        }
                        if let Some(coats) = coats {
                            film += coats[start..end]
                                .iter()
                                .map(|coat| coat & ALGAE_DENSITY_MASK)
                                .sum::<u8>();
                        }
                    }
                }
                let area = (x1 - x0) * (y1 - y0);
                let index = by * self.width + bx;
                self.bed[index] = usize::from(substrate) * 4 >= area;
                #[allow(clippy::cast_precision_loss)] // at most 16 cells
                let area = area as f32;
                self.clear[index] = block_clear(cfg, opaque, water, film, area);
            }
        }
    }

    fn build_cell(
        &self,
        world: &World,
        index: usize,
        material: MaterialId,
        tag: u8,
        submerged: bool,
    ) -> (MaterialLight, u8) {
        let light = self.materials[usize::from(material.0)];
        let x = index % world.width();
        let y = index / world.width();
        let faded = if tag != 0 {
            tag % DEPTH_BANDS < self.build_band
        } else {
            world.plant_band(x, y).is_some()
                || world.device_at(x, y).is_some_and(|id| {
                    world
                        .device_bands(id)
                        .is_some_and(|(front, _)| front < self.build_band)
                })
        };
        if faded {
            if let Some((grain, _)) = world
                .covered_substrate(index)
                .filter(|(_, band)| *band >= self.build_band)
            {
                return (self.materials[usize::from(grain.material.0)], 0);
            }
            return (
                MaterialLight {
                    watery: submerged,
                    ..MaterialLight::default()
                },
                0,
            );
        }
        (light, world.coat()[index] & ALGAE_DENSITY_MASK)
    }

    fn sweep(&mut self, bucket: i8, surface_row: usize, water_absorption: f32) {
        let mut edge = 1.0;
        let mut previous_shift = 0;
        self.rays.fill(1.0);
        self.bed_surface.fill(None);
        for y in 0..self.height {
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // grid size
            let shift = (y as i32 * i32::from(bucket) + SLOPE_STEPS / 2).div_euclid(SLOPE_STEPS);
            let step = shift - previous_shift;
            previous_shift = shift;
            let start = y * self.width;
            let end = start + self.width;
            let clear = &self.clear[start..end];
            let bed = &self.bed[start..end];
            // Past one column a row, a ray crosses `|step|` columns, so each
            // takes its share of the transmittance. Otherwise a block-wide
            // caster would only dim every other column.
            let columns = step as isize;
            let crossed = columns.unsigned_abs().max(1);
            if crossed > 1 {
                let exponent = 1.0 / f32::from(u8::try_from(crossed).unwrap_or(u8::MAX));
                for (through, &clear) in self.through.iter_mut().zip(clear) {
                    *through = if crossed == 2 {
                        clear.sqrt()
                    } else {
                        clear.powf(exponent)
                    };
                }
            }
            let last = self.width - 1;
            for (x, (incoming, outgoing)) in self.row.iter_mut().zip(&mut self.next).enumerate() {
                *incoming = x
                    .checked_add_signed(-columns)
                    .and_then(|up| self.rays.get(up))
                    .copied()
                    .unwrap_or(edge);
                *outgoing = *incoming
                    * if crossed > 1 {
                        (0..crossed)
                            .map(|k| {
                                let back = isize::try_from(k).unwrap_or(0) * columns.signum();
                                self.through[x.saturating_add_signed(-back).min(last)]
                            })
                            .product::<f32>()
                    } else {
                        clear[x]
                    };
                // The bed is seen through the front pane. Shade its cutaway
                // face with the light reaching the exposed surface of each
                // column, while the rays still stop at its actual opacity.
                self.received[x] = if bed[x] {
                    *self.bed_surface[x].get_or_insert(*incoming)
                } else {
                    self.bed_surface[x] = None;
                    *incoming
                };
            }
            let row = &self.row;
            for (x, px) in self.pixels[4 * start..4 * end]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let direct = penumbra(row, x);
                let received = if bed[x] {
                    penumbra(&self.received, x)
                } else {
                    direct
                };
                *px = self.colours[usize::from(received)];
                px[3] = direct;
            }
            std::mem::swap(&mut self.rays, &mut self.next);
            let water_rows = ((y + 1) * SCALE as usize)
                .saturating_sub(surface_row)
                .min(SCALE as usize);
            #[allow(clippy::cast_precision_loss)] // at most four rows
            let coverage = water_rows as f32 * 0.25;
            edge *= 1.0 - WATER_ABSORPTION_SCALE * water_absorption * coverage;
        }
    }
}

fn penumbra(row: &[f32], x: usize) -> u8 {
    unorm((row[x.saturating_sub(1)] + 6.0 * row[x] + row[(x + 1).min(row.len() - 1)]) * 0.125)
}

fn block_clear(cfg: LightConfig, opaque: u16, water: u8, film: u8, area: f32) -> f32 {
    // The film follows the ecology field's rule at half its step length.
    // An opaque wall can extinguish direct light on its own.
    let cfg = LightConfig {
        water: cfg.water * WATER_ABSORPTION_SCALE,
        opaque: 1.0,
        ..cfg
    };
    let coated = f32::from(film) / (area * f32::from(ALGAE_DENSITY_MASK));
    let film_clear = cfg.clear(0.0, 0.0, coated);
    cfg.clear(
        f32::from(opaque) / (area * 255.0),
        f32::from(water) / area,
        0.0,
    ) * (0.5 + 0.5 * film_clear)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // normalized below
fn unorm(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktank_sim::{Brush, MaterialTable, WorldConfig};

    fn world(water_level: f32) -> World {
        World::new(
            WorldConfig {
                width: 40,
                height: 40,
                seed: 1,
                water_level,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap()
    }

    fn tile(world: &mut World, name: &str) -> Rect {
        let area = Rect {
            x0: 16,
            y0: 8,
            x1: 20,
            y1: 12,
        };
        let material = world.materials().id(name).unwrap();
        world.fill_rect(area, material, Brush::Replace).unwrap();
        area
    }

    fn visibility(pixels: &[u8], x: usize, y: usize) -> u8 {
        pixels[(y * 10 + x) * 4 + 3]
    }

    #[test]
    fn sprite_visibility_samples_the_alpha_between_block_centres() {
        let mut map = Lightmap::new((2, 2));
        // RGB is still full white; only the direct light differs by block.
        map.pixels[3] = 0;
        map.pixels[7] = 64;
        map.pixels[11] = 128;
        assert!(map.visibility_at((2.0, 2.0)).abs() < f32::EPSILON);
        assert!((map.visibility_at((4.0, 4.0)) - 447.0 / 1020.0).abs() < f32::EPSILON);
        assert!((map.visibility_at((10.0, 10.0)) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn rock_casts_a_soft_shadow_down_light() {
        let mut world = world(0.0);
        tile(&mut world, "rock");
        let mut map = Lightmap::new(size((40, 40)));
        for (bucket, x) in [(0, 4), (4, 7), (-4, 1)] {
            let pixels = map
                .update(
                    &world,
                    Some(Sun {
                        bucket,
                        up: true,
                        tone: 0,
                    }),
                )
                .unwrap();
            assert_eq!(visibility(pixels, x, 5), 64);
            assert_eq!(visibility(pixels, x + 1, 5), 223);
            assert_eq!(visibility(pixels, x + 2, 5), 255);
            assert_eq!(visibility(pixels, 4, 2), 255, "light reaches the rock face");
        }
    }

    #[test]
    fn a_one_block_caster_leaves_a_contiguous_shadow_at_low_sun() {
        let mut world = World::new(
            WorldConfig {
                width: 96,
                height: 48,
                seed: 1,
                water_level: 0.0,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let rock = world.materials().id("rock").unwrap();
        let air = world.materials().id("air").unwrap();
        let mut map = Lightmap::new(size((96, 48)));
        // A stem one block wide. Sloping rays cross it on some rows and not
        // others, so a shadow that follows one column per row is striped.
        for (bucket, x0) in [(-8, 80), (-6, 80), (-5, 80), (5, 8), (6, 8), (8, 8)] {
            let area = Rect {
                x0,
                y0: 4,
                x1: x0 + 4,
                y1: 20,
            };
            world.fill_rect(area, rock, Brush::Replace).unwrap();
            let pixels = map
                .update(
                    &world,
                    Some(Sun {
                        bucket,
                        up: true,
                        tone: 0,
                    }),
                )
                .unwrap();
            for y in 6..9 {
                let dark: Vec<_> = (0..24)
                    .filter(|&x| pixels[(y * 24 + x) * 4 + 3] < 190)
                    .collect();
                assert!(!dark.is_empty(), "bucket {bucket}, row {y}: no shadow");
                assert_eq!(
                    dark.last().unwrap() - dark[0] + 1,
                    dark.len(),
                    "bucket {bucket}, row {y}: {dark:?}"
                );
            }
            world.fill_rect(area, air, Brush::Replace).unwrap();
            map.invalidate();
        }
    }

    #[test]
    fn coat_changes_refresh_only_their_blocks_and_match_a_full_refresh() {
        let mut world = world(1.0);
        let rock = world.materials().id("rock").unwrap();
        for (x, y) in [(39, 39), (9, 11)] {
            world.set_cell(x, y, rock).unwrap();
            assert!(world.set_algae_coat(x, y, 15));
        }
        let mut map = Lightmap::new(size((40, 40)));
        let sun = Some(Sun {
            bucket: 6,
            up: true,
            tone: 0,
        });
        let _ = map.update(&world, sun).unwrap();
        let version = world.coat_version();
        assert!(world.set_algae_coat(9, 11, 0));
        assert!(world.set_algae_coat(39, 39, 8));
        assert_eq!(world.changed_coat_density(version).count(), 2);
        let incremental = map.update(&world, sun).unwrap().to_vec();
        assert!(map.update(&world, sun).is_none());
        map.invalidate();
        assert_eq!(map.update(&world, sun).unwrap(), incremental);
    }

    #[test]
    fn translucent_material_and_algae_cast_partial_shadows() {
        let mut air = world(0.0);
        tile(&mut air, "leaf");
        let sun = Some(Sun {
            bucket: 0,
            up: true,
            tone: 0,
        });
        let mut map = Lightmap::new(size((40, 40)));
        let pixels = map.update(&air, sun).unwrap();
        assert!((194..202).contains(&visibility(pixels, 4, 5)));

        let mut water = world(1.0);
        let rock = water.materials().id("rock").unwrap();
        water.set_cell(16, 8, rock).unwrap();
        map.invalidate();
        let pixels = map.update(&water, sun).unwrap();
        let uncoated = visibility(pixels, 4, 5);
        assert!(uncoated < 255, "water absorbs light");
        assert!(water.set_algae_coat(16, 8, 15));
        let pixels = map.update(&water, sun).unwrap();
        assert!(visibility(pixels, 4, 5) < uncoated);
    }

    #[test]
    fn rebuilds_only_for_dirty_inputs() {
        let mut world = world(1.0);
        let mut map = Lightmap::new(size((40, 40)));
        let sun = Some(Sun {
            bucket: 0,
            up: true,
            tone: 0,
        });
        assert!(map.update(&world, sun).is_some());
        assert!(map.update(&world, sun).is_none());
        assert!(
            map.update(
                &world,
                Some(Sun {
                    bucket: 0,
                    up: false,
                    tone: 0,
                })
            )
            .is_none()
        );
        let area = tile(&mut world, "rock");
        map.dirty_cells(&world, area);
        let incremental = map.update(&world, sun).unwrap().to_vec();
        assert!(map.update(&world, sun).is_none());
        map.invalidate();
        assert_eq!(map.update(&world, sun).unwrap(), incremental);
        assert!(map.update(&world, None).unwrap().iter().all(|b| *b == 255));
        assert!(map.update(&world, None).is_none());
        assert!(map.update(&world, sun).is_some());

        assert_eq!(size((640, 360)), (160, 90));
        assert_eq!(size((41, 43)), (11, 11));
    }

    #[test]
    fn the_grade_is_warm_at_the_twilight_peaks_neutral_by_day_and_blue_at_night() {
        let schedule = DaylightSchedule::FIXED;
        let tone = |minute| Sun::at(Lighting::Solar, minute, schedule).unwrap().tone;
        assert_eq!(tone(390), TONE_STEPS, "sunrise");
        assert_eq!(tone(1230), TONE_STEPS, "sunset");
        assert_eq!(tone(720), 0);
        assert_eq!(tone(0), -TONE_STEPS);
        assert!(tone(375) > 0 && tone(420) > 0 && tone(420) < TONE_STEPS);
        assert!(tone(1260) < tone(1230), "dusk cools into night");
        // Fixed light has the same grade as solar light at that time.
        let fixed = Sun::at(Lighting::Fixed, 390, schedule).unwrap();
        assert_eq!(fixed.tone, TONE_STEPS);

        let day = colour_table(0);
        assert_eq!(day[255], [255, 255, 255, 255], "midday light is white");
        assert_eq!(
            day[0][..3],
            AMBIENT.map(unorm),
            "midday shade is the old ambient"
        );
        let warm = colour_table(TONE_STEPS);
        assert!(
            warm[255][0] > warm[255][1] && warm[255][1] > warm[255][2],
            "{warm:?}"
        );
        assert!(
            warm[0][2] > warm[0][0],
            "the shade stays blue under a warm sun"
        );
        let moon = colour_table(-TONE_STEPS);
        assert!(moon[255][2] > moon[255][0] && moon[255][2] >= moon[255][1]);
        assert!(moon[0][2] > moon[0][0], "moon shade is blue");
        // The grade only changes light colour, never its visibility.
        for table in [&day, &warm, &moon] {
            assert!(
                table
                    .iter()
                    .enumerate()
                    .all(|(i, c)| usize::from(c[3]) == i)
            );
        }
    }

    #[test]
    fn a_new_tone_recolours_the_lightmap_without_a_new_sweep_input() {
        let world = world(1.0);
        let mut map = Lightmap::new(size((40, 40)));
        let sun = |tone| {
            Some(Sun {
                bucket: 0,
                up: true,
                tone,
            })
        };
        let noon = map.update(&world, sun(0)).unwrap().to_vec();
        assert!(map.update(&world, sun(0)).is_none());
        let dusk = map.update(&world, sun(TONE_STEPS)).unwrap().to_vec();
        assert!(map.update(&world, sun(TONE_STEPS)).is_none());
        let night = map.update(&world, sun(-TONE_STEPS)).unwrap().to_vec();
        let at = (5 * 10 + 4) * 4;
        // The same visibility reaches every grade.
        assert_eq!(noon[at + 3], dusk[at + 3]);
        assert_eq!(noon[at + 3], night[at + 3]);
        assert!(dusk[at] > dusk[at + 2], "warm");
        assert!(night[at + 2] > night[at], "cool");
        // No lighting is exactly the neutral image regardless of any tone.
        assert!(map.update(&world, None).unwrap().iter().all(|b| *b == 255));
    }

    #[test]
    fn the_sun_steps_across_the_scheduled_day() {
        let schedule = DaylightSchedule::FIXED;
        let angle = |minute| Sun::at(Lighting::Solar, minute, schedule).unwrap();
        assert_eq!(angle(390).bucket, MAX_BUCKET);
        assert_eq!(angle(1230).bucket, -MAX_BUCKET);
        assert_eq!(angle(799), angle(821));
        assert_eq!(angle(810).direction(), [0.0, 1.0]);
        assert!(angle(900).direction()[0] <= 0.0);
        assert!(!angle(0).is_up());
        let wrapped = DaylightSchedule::from_sun_times(1200, 360);
        assert_eq!(Sun::at(Lighting::Solar, 60, wrapped).unwrap().bucket, 0);
        let fixed = |minute| {
            Sun::at(Lighting::Fixed, minute, schedule)
                .unwrap()
                .direction()
        };
        assert_eq!(fixed(390), fixed(1230));
    }
}
