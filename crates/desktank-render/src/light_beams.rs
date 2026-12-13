//! Occasional render-only shafts of sunlight and twinkles on the surface.
//! The host's monotonic clock drives each burst, independently of the
//! simulation and its random streams. Shafts and glints share one scheduler:
//! a burst has a start, a length and a next-wake, and nothing happens between
//! bursts, so a settled tank sleeps.

use std::time::Duration;

use crate::rng::Rng;

const PREVIEW_LENGTH: Duration = Duration::from_secs(16);
/// Below this daylight (0 at night, 1 by day) the shafts are too faint to
/// see, so none are scheduled or drawn.
pub(crate) const MIN_DAYLIGHT: f32 = 0.1;
/// Shafts need this many water rows to taper and fade over.
pub(crate) const MIN_WATER_ROWS: usize = 2;
const MAX_BEAMS: usize = 3;
const MOTES_PER_BEAM: usize = 24;
/// Surface glints: a few slots along the surface, each twinkling in turn.
const GLINT_SLOTS: usize = 10;
const GLINT_MAX_RUN: usize = 3;
/// A run of up to three texels and two arms.
const GLINT_MAX_TEXELS: usize = GLINT_MAX_RUN + 2;
/// A twinkle grows over two steps and fades over two more. The tank draws
/// at most one frame a step (under 7 fps), never at the full frame cap, and
/// none if a frame was drawn for another reason within the step.
pub(crate) const GLINT_STEP: Duration = Duration::from_millis(150);
const GLINT_ENVELOPE: [f32; 4] = [0.45, 1.0, 0.8, 0.3];
const GLINT_WINDOW: u64 = GLINT_ENVELOPE.len() as u64;
pub(super) const INSTANCE_BYTES: usize = 8 * size_of::<f32>();
pub(super) const BUFFER_BYTES: usize =
    (MAX_BEAMS * (1 + MOTES_PER_BEAM) + GLINT_SLOTS * GLINT_MAX_TEXELS) * INSTANCE_BYTES;

/// How often a burst happens and how long it lasts, in seconds.
#[derive(Clone, Copy, Debug)]
struct Cadence {
    min_gap: u64,
    gap_choices: usize,
    min_length: u64,
    length_choices: usize,
    /// Ask for a frame only when this much of the burst has passed, instead
    /// of at the frame cap.
    step: Option<Duration>,
}

/// Shafts: every two to six minutes for ten to twenty seconds, at the cap.
const BEAM_CADENCE: Cadence = Cadence {
    min_gap: 120,
    gap_choices: 241,
    min_length: 10,
    length_choices: 11,
    step: None,
};
/// Glints: every 40 to 120 seconds for six to twelve, a frame every step.
const GLINT_CADENCE: Cadence = Cadence {
    min_gap: 40,
    gap_choices: 81,
    min_length: 6,
    length_choices: 7,
    step: Some(GLINT_STEP),
};

/// How much daylight reaches the tank under a daylight `tint`.
pub(crate) fn daylight(tint: [f32; 3]) -> f32 {
    1.0 - desktank_sim::daylight::darkness(tint)
}

#[derive(Debug)]
struct Burst {
    start: Duration,
    length: Duration,
    seed: u64,
}

/// One sample of the effect, drawn without modifying its clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BeamFrame {
    seed: u64,
    age: Duration,
    length: Duration,
}

#[derive(Debug)]
pub(crate) struct Beams {
    cadence: Cadence,
    /// The step last asked to draw, for a cadence that redraws by step.
    drawn_step: Option<u128>,
    rng: Option<Rng>,
    next_start: Option<Duration>,
    active: Option<Burst>,
    frame: Option<BeamFrame>,
    preview: Option<BeamFrame>,
}

impl Default for Beams {
    fn default() -> Self {
        Self::new(BEAM_CADENCE)
    }
}

impl Beams {
    fn new(cadence: Cadence) -> Self {
        Self {
            cadence,
            drawn_step: None,
            rng: None,
            next_start: None,
            active: None,
            frame: None,
            preview: None,
        }
    }

    /// The scheduler for surface glints.
    pub(crate) fn glints() -> Self {
        Self::new(GLINT_CADENCE)
    }

    /// Advances to the host's current time. Returns whether to animate and
    /// whether an expired or cancelled burst owes one frame to clear it.
    pub(crate) fn advance(
        &mut self,
        now: Duration,
        allowed: bool,
        clock_running: bool,
    ) -> (bool, bool) {
        if !allowed {
            return (false, self.cancel());
        }
        if self.preview.is_some() {
            return (false, false);
        }
        if self.next_start.is_none() && self.active.is_none() && !clock_running {
            return (false, false);
        }
        if let Some(start) = self.next_start {
            if now < start {
                return (false, false);
            }
            let cadence = self.cadence;
            let rng = self.rng(now);
            let length =
                Duration::from_secs(cadence.min_length + rng.below(cadence.length_choices) as u64);
            let seed = rng.next();
            self.start(now, length, seed);
        }
        if let Some(burst) = &self.active {
            let age = now.saturating_sub(burst.start);
            if age < burst.length {
                self.frame = Some(BeamFrame {
                    seed: burst.seed,
                    age,
                    length: burst.length,
                });
                let animates = self.cadence.step.is_none_or(|step| {
                    let index = age.as_nanos() / step.as_nanos();
                    let due = self.drawn_step != Some(index);
                    self.drawn_step = Some(index);
                    due
                });
                return (animates, false);
            }
        }
        let expired = self.active.take().is_some();
        self.frame = None;
        if self.next_start.is_none() {
            let cadence = self.cadence;
            let seconds = cadence.min_gap + self.rng(now).below(cadence.gap_choices) as u64;
            self.next_start = Some(now.saturating_add(Duration::from_secs(seconds)));
        }
        (false, expired)
    }

    fn start(&mut self, start: Duration, length: Duration, seed: u64) {
        self.drawn_step = None;
        self.active = Some(Burst {
            start,
            length,
            seed,
        });
        self.next_start = None;
        self.preview = None;
    }

    pub(crate) fn start_preview(&mut self, start: Duration, seed: u64) {
        self.start(start, PREVIEW_LENGTH, seed);
    }

    #[cfg(test)]
    pub(crate) fn seeded(seed: u64) -> Self {
        Self {
            rng: Some(Rng(seed)),
            ..Self::default()
        }
    }

    /// A scheduler that never starts a burst, for tests of the other.
    #[cfg(test)]
    pub(crate) fn quiet() -> Self {
        Self::new(Cadence {
            min_gap: 1 << 40,
            gap_choices: 1,
            ..GLINT_CADENCE
        })
    }

    #[cfg(test)]
    pub(crate) fn seeded_glints(seed: u64) -> Self {
        Self {
            rng: Some(Rng(seed)),
            ..Self::glints()
        }
    }

    fn rng(&mut self, now: Duration) -> &mut Rng {
        self.rng.get_or_insert_with(|| {
            Rng(now.as_secs().rotate_left(32) ^ u64::from(now.subsec_nanos()))
        })
    }

    /// When the burst starts or ends. A stepped one (glints) is not woken
    /// for: the simulation's own 20 Hz tick calls it often enough.
    pub(crate) fn wake_at(&self) -> Option<Duration> {
        self.active
            .as_ref()
            .map(|burst| burst.start.saturating_add(burst.length))
            .or(self.next_start)
    }

    /// Drops the scheduled and running bursts but keeps a pinned preview,
    /// which holds one still sample and costs nothing while paused. Returns
    /// whether a burst's frame was dropped.
    pub(crate) fn pause(&mut self) -> bool {
        self.next_start = None;
        self.active = None;
        self.frame.take().is_some()
    }

    pub(crate) fn cancel(&mut self) -> bool {
        let was_preview = self.preview.take().is_some();
        self.pause() || was_preview
    }

    pub(crate) fn set_preview(&mut self, preview: Option<(u64, Duration)>) -> bool {
        let frame = preview.map(|(seed, age)| BeamFrame {
            seed,
            age,
            length: PREVIEW_LENGTH,
        });
        if self.preview == frame {
            return false;
        }
        self.cancel();
        self.preview = frame;
        true
    }

    pub(crate) fn frame(&self) -> Option<BeamFrame> {
        self.preview.or(self.frame)
    }
}

/// The instance bytes for one frame's shafts, motes and glints.
pub(super) struct Instances<'a> {
    bytes: &'a mut [u8; BUFFER_BYTES],
    count: usize,
}

impl<'a> Instances<'a> {
    pub(super) fn new(bytes: &'a mut [u8; BUFFER_BYTES]) -> Self {
        Self { bytes, count: 0 }
    }

    pub(super) fn count(&self) -> u32 {
        u32::try_from(self.count).unwrap_or_default()
    }

    fn push(&mut self, shape: [f32; 4], light: [f32; 4]) {
        let start = self.count * INSTANCE_BYTES;
        for (dst, x) in self.bytes[start..start + INSTANCE_BYTES]
            .as_chunks_mut::<{ size_of::<f32>() }>()
            .0
            .iter_mut()
            .zip(shape.into_iter().chain(light))
        {
            dst.copy_from_slice(&x.to_le_bytes());
        }
        self.count += 1;
    }
}

impl BeamFrame {
    /// Writes a few tapered shaft quads and one-texel mote quads. All
    /// positions are in tank cells, independent of the target or camera.
    #[allow(clippy::cast_precision_loss)] // grid sizes and at most 75 instances
    pub(crate) fn instances(
        self,
        grid: (u32, u32),
        surface: usize,
        direction: [f32; 2],
        daylight: f32,
        out: &mut Instances<'_>,
    ) {
        let elapsed = self.age.as_secs_f32();
        let remaining = self.length.saturating_sub(self.age).as_secs_f32();
        let fade = smooth(elapsed / 3.0) * smooth(remaining / 4.0) * daylight;
        let surface = surface as f32;
        let water_depth = grid.1 as f32 - surface;
        if fade <= 0.0 || water_depth < 2.0 {
            return;
        }

        let mut rng = Rng(self.seed);
        let count = 1 + rng.below(MAX_BEAMS);
        let slope = direction[0] / direction[1];
        let width = grid.0 as f32;
        // Keep the shafts readable at low sun by leaving room on the side
        // they lean toward. Each starts in a different part of that span.
        let reach = (slope * water_depth * 0.65).clamp(-width * 0.6, width * 0.6);
        let left = 0.10 * width + (-reach).max(0.0);
        let span = 0.80 * width - reach.abs();

        // Write shafts first and motes in a second group. Per-shaft parameters
        // use their own stream so changes to the motes don't move the beams.
        let mut shafts = [(0.0, 0.0, 0.0, 0.0, 0.0); MAX_BEAMS];
        for (i, shaft) in shafts[..count].iter_mut().enumerate() {
            let phase = rng.range((0.0, std::f32::consts::TAU));
            let drift = rng.range((-0.4, 0.4)) * elapsed;
            let x = left
                + span * ((i as f32 + rng.range((0.25, 0.75))) / count as f32)
                + (elapsed * 0.44 + phase).sin() * 2.5
                + drift;
            let length = water_depth * rng.range((0.70, 1.0));
            let half_width = (width * rng.range((0.014, 0.029))).clamp(2.0, 25.0);
            let slant = slope + 0.025 * (elapsed * 0.31 + phase).sin();
            let gain = rng.range((0.72, 1.0)) * fade;
            *shaft = (x, length, half_width, slant, gain);
            out.push([x, surface, slant, length], [half_width, gain, 0.0, 0.0]);
        }
        for (x, length, half_width, slant, gain) in shafts.into_iter().take(count) {
            for _ in 0..MOTES_PER_BEAM {
                let phase = rng.range((0.0, std::f32::consts::TAU));
                let depth = length * rng.range((0.035, 0.84)) + elapsed * rng.range((0.08, 0.42));
                let side = rng.range((-0.72, 0.72)) + (phase + elapsed * 0.49).sin() * 0.09;
                let mote_x = x + slant * depth + side * half_width * (1.0 + 0.45 * depth / length);
                let brightness = gain
                    * rng.range((0.42, 1.0))
                    * (0.78 + 0.22 * (phase + elapsed * 0.8).sin())
                    * (1.0 - depth / length).max(0.0);
                out.push(
                    [mote_x, surface + depth, 0.0, 0.0],
                    [0.0, brightness, 1.0, 0.0],
                );
            }
        }
    }

    /// Writes the glints on the surface's top texel row, one to three
    /// texels wide. Each slot twinkles for a window of steps, then rolls
    /// again for a new place, so a pattern depends only on the seed and the
    /// step. A higher sun makes more of them. `open` says per column whether
    /// the surface cell is open water, so none twinkle on a floating plant;
    /// the shader keeps only glints where the lightmap shows the sun reaching
    /// the surface. Fish at the surface are drawn before the glints and can
    /// be crossed by one.
    #[allow(clippy::cast_precision_loss)] // grid sizes and small counts
    pub(crate) fn glints(
        self,
        grid: (u32, u32),
        surface: usize,
        direction: [f32; 2],
        daylight: f32,
        open: &[bool],
        out: &mut Instances<'_>,
    ) {
        let elapsed = self.age.as_secs_f32();
        let remaining = self.length.saturating_sub(self.age).as_secs_f32();
        let fade = smooth(elapsed / 1.5) * smooth(remaining / 2.0) * daylight;
        if fade <= 0.0 || surface >= grid.1 as usize {
            return;
        }
        // Near overhead the sun makes the most sparkle, and a low one half.
        let high = ((direction[1] - 0.4) / 0.6).clamp(0.0, 1.0);
        let chance = fade * (0.35 + 0.4 * high);
        let step = u64::try_from(self.age.as_nanos() / GLINT_STEP.as_nanos()).unwrap_or(0);
        let width = grid.0 as f32;
        for slot in 0..GLINT_SLOTS as u64 {
            // Stagger the slots so the windows don't all turn over together.
            let tick = step + slot;
            let window = tick / GLINT_WINDOW;
            let phase = (tick % GLINT_WINDOW) as usize;
            let mut rng = Rng(self.seed ^ (slot << 48) ^ window.wrapping_mul(0x9E37_79B9));
            rng.next();
            if rng.unit() >= chance {
                continue;
            }
            let centre = rng.range((0.03 * width, 0.97 * width));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // in the grid
            if !open.get(centre as usize).copied().unwrap_or(true) {
                continue;
            }
            let texels = 1 + rng.below(GLINT_MAX_RUN);
            let bright = rng.range((0.7, 1.0)) * GLINT_ENVELOPE[phase];
            // The ends of the twinkle are one texel, the middle spreads into
            // a run and, past one texel, a small cross.
            let peak = phase == 1 || phase == 2;
            let shown = if peak { texels } else { 1 };
            let mut push = |across: f32, up: f32, light: f32| {
                // Offsets are whole art texels, which the shader applies at
                // the view's texel size.
                out.push(
                    [centre, surface as f32, up, 0.0],
                    [across, bright * light, 1.0, 1.0],
                );
            };
            for k in 0..shown {
                push(k as f32 - ((shown - 1) / 2) as f32, 0.0, 1.0);
            }
            if peak && texels > 1 {
                push(0.0, -1.0, 0.55);
                push(0.0, 1.0, 0.55);
            }
        }
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The instanced draw shares the tank's view, HUD and lightmap. It is allocated
/// on the first visible beam and used only for frames with visible shafts.
#[derive(Debug)]
pub(crate) struct BeamGpu {
    pipeline: wgpu::RenderPipeline,
    groups: [wgpu::BindGroup; 2],
    views: [wgpu::Buffer; 2],
    hud: wgpu::TextureView,
    sampler: wgpu::Sampler,
    pub(crate) instances: wgpu::Buffer,
}

impl BeamGpu {
    pub(crate) fn new(
        d: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
        views: [&wgpu::Buffer; 2],
        [hud, lightmap]: [&wgpu::Texture; 2],
        sampler: &wgpu::Sampler,
    ) -> Self {
        let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("light beams and motes"),
            layout: None,
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_light_beams"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: INSTANCE_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_light_beams"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let hud = hud.create_view(&wgpu::TextureViewDescriptor::default());
        let groups = Self::bind(d, &pipeline, views, &hud, lightmap, sampler);
        let instances = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light beam instances"),
            size: BUFFER_BYTES as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            groups,
            views: views.map(Clone::clone),
            hud,
            sampler: sampler.clone(),
            instances,
        }
    }

    fn bind(
        d: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        views: [&wgpu::Buffer; 2],
        hud: &wgpu::TextureView,
        lightmap: &wgpu::Texture,
        sampler: &wgpu::Sampler,
    ) -> [wgpu::BindGroup; 2] {
        let layout = pipeline.get_bind_group_layout(0);
        let light = lightmap.create_view(&wgpu::TextureViewDescriptor::default());
        views.map(|view| {
            d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("light beams"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: view.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(hud),
                    },
                    wgpu::BindGroupEntry {
                        binding: 15,
                        resource: wgpu::BindingResource::TextureView(&light),
                    },
                    wgpu::BindGroupEntry {
                        binding: 16,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            })
        })
    }

    pub(crate) fn rebind_lightmap(&mut self, d: &wgpu::Device, lightmap: &wgpu::Texture) {
        let [main, lens] = &self.views;
        self.groups = Self::bind(
            d,
            &self.pipeline,
            [main, lens],
            &self.hud,
            lightmap,
            &self.sampler,
        );
    }

    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, count: u32, lens: bool) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.groups[usize::from(lens)], &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..6, 0..count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_burst_has_a_bounded_gap_and_duration_and_a_clear_frame() {
        for seed in 0..50 {
            let mut beams = Beams::seeded(seed);
            let now = Duration::from_secs(51);
            assert_eq!(beams.advance(now, true, true), (false, false));
            let first = beams.wake_at().unwrap();
            assert!((120..=360).contains(&first.checked_sub(now).unwrap().as_secs()));
            assert_eq!(
                beams.advance(
                    first.checked_sub(Duration::from_millis(1)).unwrap(),
                    true,
                    false
                ),
                (false, false)
            );
            assert_eq!(beams.wake_at(), Some(first));
            assert!(beams.frame().is_none());
            assert_eq!(beams.advance(first, true, false), (true, false));
            let end = beams.wake_at().unwrap();
            assert!((10..=20).contains(&end.checked_sub(first).unwrap().as_secs()));
            assert_eq!(
                beams.advance(
                    end.checked_sub(Duration::from_millis(1)).unwrap(),
                    true,
                    false
                ),
                (true, false)
            );
            assert_eq!(beams.advance(end, true, false), (false, true));
            assert_eq!(beams.advance(end, true, false), (false, false));
            assert!(
                (120..=360).contains(&beams.wake_at().unwrap().checked_sub(end).unwrap().as_secs())
            );
        }
    }

    type Instance = [f32; 8];

    fn sample(
        seed: u64,
        age: u64,
        grid: (u32, u32),
        surface: usize,
        direction: [f32; 2],
        daylight: f32,
    ) -> Vec<Instance> {
        let frame = BeamFrame {
            seed,
            age: Duration::from_millis(age),
            length: Duration::from_secs(16),
        };
        let mut bytes = [0; BUFFER_BYTES];
        let mut out = Instances::new(&mut bytes);
        frame.instances(grid, surface, direction, daylight, &mut out);
        let count = out.count() as usize;
        assert!(count * INSTANCE_BYTES <= BUFFER_BYTES, "{count} instances");
        bytes
            .as_chunks::<INSTANCE_BYTES>()
            .0
            .iter()
            .take(count)
            .map(|chunk| {
                let mut instance = [0.0; 8];
                for (x, raw) in instance.iter_mut().zip(chunk.as_chunks::<4>().0) {
                    *x = f32::from_le_bytes(*raw);
                }
                instance
            })
            .collect()
    }

    /// Every combination of grids, slopes, seeds and ages the shafts see.
    fn samples() -> impl Iterator<Item = (Vec<Instance>, (u32, u32), usize, [f32; 2])> {
        let grids = [(16, 24, 6), (24, 400, 20), (400, 24, 6), (120, 90, 10)];
        let directions = [[2.0, 1.0], [-2.0, 1.0], [0.5, 1.0], [0.0, 1.0], [-1.0, 1.0]];
        grids.into_iter().flat_map(move |(w, h, surface)| {
            directions.into_iter().flat_map(move |direction| {
                (0..40_u64).flat_map(move |seed| {
                    (0..=16_000).step_by(1_300).map(move |age| {
                        let found = sample(seed, age, (w, h), surface, direction, 1.0);
                        (found, (w, h), surface, direction)
                    })
                })
            })
        })
    }

    #[test]
    fn instances_stay_within_the_buffer_and_are_finite() {
        let mut most = 0;
        for (found, ..) in samples() {
            most = most.max(found.len());
            assert!(found.iter().flatten().all(|x| x.is_finite()));
        }
        assert_eq!(most, MAX_BEAMS * (1 + MOTES_PER_BEAM), "the buffer is full");
    }

    #[test]
    #[allow(clippy::cast_precision_loss)] // small test grids
    fn shafts_are_valid_at_steep_slopes_on_narrow_and_tall_grids() {
        for (found, (width, height), surface, direction) in samples() {
            let slope = direction[0] / direction[1];
            let water = (height as usize - surface) as f32;
            let shafts: Vec<_> = found.iter().filter(|i| i[6] < 0.5).collect();
            if found.is_empty() {
                continue;
            }
            assert!((1..=MAX_BEAMS).contains(&shafts.len()));
            for [x, y, slant, length, half_width, gain, ..] in shafts.into_iter().copied() {
                assert_eq!(y, surface as f32, "shafts start at the surface");
                assert!(
                    length > 0.0 && length <= water,
                    "length {length} of {water}"
                );
                assert!(
                    (2.0..=25.0).contains(&half_width),
                    "half width {half_width}"
                );
                assert!((0.0..=1.0).contains(&gain), "gain {gain}");
                assert!((slant - slope).abs() <= 0.025 + 1e-5, "slant {slant}");
                // The top edge stays near the tank: its drift and sway are
                // bounded, and the span keeps leaning shafts on the grid.
                let margin = 2.5 + 0.4 * 16.0 + half_width;
                assert!(
                    (-margin..=width as f32 + margin).contains(&x),
                    "top at {x} on a {width} wide grid, slope {slope}"
                );
            }
        }
    }

    #[test]
    #[allow(clippy::cast_precision_loss)] // small test grids
    fn motes_stay_inside_their_shaft() {
        for (found, grid, ..) in samples() {
            let shafts: Vec<_> = found.iter().filter(|i| i[6] < 0.5).collect();
            let motes: Vec<_> = found.iter().filter(|i| i[6] > 0.5).collect();
            assert_eq!(motes.len(), shafts.len() * MOTES_PER_BEAM);
            for (shaft, motes) in shafts.iter().zip(motes.chunks(MOTES_PER_BEAM)) {
                let [x, y, slant, length, half_width, ..] = **shaft;
                for &&[mx, my, _, _, _, brightness, ..] in motes {
                    assert!(brightness >= 0.0);
                    if brightness == 0.0 {
                        continue;
                    }
                    let depth = my - y;
                    assert!((0.0..=length).contains(&depth), "depth {depth} of {length}");
                    // The shaft widens by 45% over its length, as drawn.
                    let width = half_width * (1.0 + 0.45 * depth / length);
                    let across = (mx - x - slant * depth).abs();
                    assert!(across <= 0.81 * width + 1e-3, "{across} outside {width}");
                    assert!(my < grid.1 as f32 && mx.is_finite());
                }
            }
        }
    }

    #[test]
    fn nothing_is_written_without_daylight_or_enough_water() {
        let written =
            |grid, surface, daylight| sample(1, 5_000, grid, surface, [0.0, 1.0], daylight).len();
        assert_eq!(written((64, 48), 10, 0.0), 0, "no daylight");
        assert_eq!(written((64, 12), 11, 1.0), 0, "one row of water");
        assert!(written((64, 12), 10, 1.0) > 0, "two rows of water");
    }

    fn read(bytes: &[u8; BUFFER_BYTES], n: usize) -> [f32; 8] {
        std::array::from_fn(|k| {
            let at = n * INSTANCE_BYTES + k * 4;
            f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
        })
    }

    fn glints_at(age_ms: u64, direction: [f32; 2], daylight: f32) -> (Vec<[f32; 8]>, usize) {
        let frame = BeamFrame {
            seed: 11,
            age: Duration::from_millis(age_ms),
            length: Duration::from_secs(9),
        };
        let mut bytes = [0; BUFFER_BYTES];
        let mut out = Instances::new(&mut bytes);
        frame.glints((160, 90), 6, direction, daylight, &[], &mut out);
        let count = out.count() as usize;
        ((0..count).map(|n| read(&bytes, n)).collect(), count)
    }

    #[test]
    fn glints_are_small_runs_and_crosses_on_the_surface_row() {
        let mut seen = 0;
        for step in 0..60 {
            let (glints, _) = glints_at(2_000 + step * 150, [0.0, 1.0], 1.0);
            seen += glints.len();
            assert!(glints.len() <= GLINT_SLOTS * GLINT_MAX_TEXELS);
            for g in &glints {
                assert_eq!(g[1], 6.0, "the surface row");
                assert!((0.0..=160.0).contains(&g[0]));
                assert!(
                    g[2].abs() <= 1.0 && g[4].abs() <= 1.0,
                    "a run of at most three and a cross: {g:?}"
                );
                assert!(g[2] == 0.0 || g[4] == 0.0, "one axis at a time");
                assert!((0.0..=1.0).contains(&g[5]), "{g:?}");
                assert_eq!(g[6..], [1.0, 1.0], "a flagged one-texel quad");
            }
        }
        assert!(seen > 60, "{seen} glints over 7.5 s");
    }

    #[test]
    fn no_glint_twinkles_over_a_closed_surface_column() {
        let frame = BeamFrame {
            seed: 11,
            age: Duration::from_millis(3_000),
            length: Duration::from_secs(9),
        };
        let count = |open: &[bool]| {
            let mut bytes = [0; BUFFER_BYTES];
            let mut out = Instances::new(&mut bytes);
            frame.glints((160, 90), 6, [0.0, 1.0], 1.0, open, &mut out);
            out.count()
        };
        assert!(count(&[]) > 0, "no mask means open water everywhere");
        assert!(count(&[true; 160]) > 0);
        assert_eq!(
            count(&[false; 160]),
            0,
            "a floating plant across the surface"
        );
        // Half the columns closed leaves only glints over the open half.
        let mut half = [true; 160];
        half[..80].fill(false);
        let mut bytes = [0; BUFFER_BYTES];
        let mut out = Instances::new(&mut bytes);
        frame.glints((160, 90), 6, [0.0, 1.0], 1.0, &half, &mut out);
        assert!((0..out.count() as usize).all(|n| read(&bytes, n)[0] >= 80.0));
    }

    #[test]
    fn a_glint_pattern_is_fixed_by_its_seed_and_step() {
        let (a, _) = glints_at(3_000, [0.0, 1.0], 1.0);
        // Within one step the pattern doesn't change.
        let (b, _) = glints_at(3_000 + 120, [0.0, 1.0], 1.0);
        assert_eq!(a, b);
        let (c, _) = glints_at(3_000 + 150, [0.0, 1.0], 1.0);
        assert_ne!(a, c);
    }

    #[test]
    fn a_higher_sun_makes_more_glints_and_the_night_none() {
        let count = |direction, daylight| -> usize {
            (0..160)
                .map(|step| glints_at(2_000 + step * 150, direction, daylight).1)
                .sum()
        };
        let overhead = count([0.0, 1.0], 1.0);
        let low = count([0.89, 0.45], 1.0);
        assert!(overhead > low && low > 0, "{overhead} against {low}");
        assert!(count([0.0, 1.0], 0.5) < overhead);
        assert_eq!(count([0.0, 1.0], 0.0), 0, "none without daylight");
        // A burst fades in and out and is empty at its ends.
        assert_eq!(glints_at(0, [0.0, 1.0], 1.0).1, 0);
        assert_eq!(glints_at(9_000, [0.0, 1.0], 1.0).1, 0);
    }

    #[test]
    fn a_glint_burst_asks_for_a_frame_a_step_and_then_nothing() {
        let mut glints = Beams::seeded_glints(5);
        let tick = Duration::from_millis(50);
        let now = Duration::from_secs(10);
        assert_eq!(glints.advance(now, true, true), (false, false));
        let start = glints.wake_at().unwrap();
        assert!((40..=120).contains(&start.checked_sub(now).unwrap().as_secs()));
        // Sim-tick calls before the start ask for nothing.
        let mut t = now;
        while t + tick < start {
            t += tick;
            assert_eq!(glints.advance(t, true, true), (false, false));
        }
        // From the start, one frame per step at 20 Hz calls, then a clearing frame.
        let (mut frames, mut expired) = (0_u64, 0);
        let mut first = None;
        while expired == 0 {
            t += tick;
            match glints.advance(t, true, true) {
                (true, false) => {
                    frames += 1;
                    first.get_or_insert(t);
                }
                (false, true) => expired += 1,
                (false, false) => {}
                other => panic!("{other:?}"),
            }
        }
        let seconds = t.checked_sub(first.unwrap()).unwrap().as_secs_f64();
        assert!((6.0..=12.5).contains(&seconds), "{seconds} s");
        // A step is three ticks, so a third of the calls ask.
        let calls = (seconds / 0.05).round();
        let frames_f = f64::from(u32::try_from(frames).unwrap());
        assert!(
            (frames_f - calls / 3.0).abs() <= 2.0,
            "{frames} of {calls} calls"
        );
        assert!((40..=120).contains(&glints.wake_at().unwrap().checked_sub(t).unwrap().as_secs()));
        // Then nothing until the next start.
        assert_eq!(glints.advance(t + tick, true, true), (false, false));
    }
}
