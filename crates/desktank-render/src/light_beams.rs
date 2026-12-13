//! Occasional render-only shafts of sunlight. The host's monotonic clock
//! drives the burst, independently of the simulation and its random streams.

use std::time::Duration;

use crate::rng::Rng;

const MIN_GAP: u64 = 120;
const GAP_CHOICES: usize = 241;
const MIN_LENGTH: u64 = 10;
const LENGTH_CHOICES: usize = 11;
const PREVIEW_LENGTH: Duration = Duration::from_secs(16);
/// Below this daylight (0 at night, 1 by day) the shafts are too faint to
/// see, so none are scheduled or drawn.
pub(crate) const MIN_DAYLIGHT: f32 = 0.1;
/// Shafts need this many water rows to taper and fade over.
pub(crate) const MIN_WATER_ROWS: usize = 2;
const MAX_BEAMS: usize = 3;
const MOTES_PER_BEAM: usize = 24;
pub(super) const INSTANCE_BYTES: usize = 8 * size_of::<f32>();
pub(super) const BUFFER_BYTES: usize = MAX_BEAMS * (1 + MOTES_PER_BEAM) * INSTANCE_BYTES;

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

#[derive(Debug, Default)]
pub(crate) struct Beams {
    rng: Option<Rng>,
    next_start: Option<Duration>,
    active: Option<Burst>,
    frame: Option<BeamFrame>,
    preview: Option<BeamFrame>,
}

impl Beams {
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
            let rng = self.rng(now);
            let length = Duration::from_secs(MIN_LENGTH + rng.below(LENGTH_CHOICES) as u64);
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
                return (true, false);
            }
        }
        let expired = self.active.take().is_some();
        self.frame = None;
        if self.next_start.is_none() {
            let seconds = MIN_GAP + self.rng(now).below(GAP_CHOICES) as u64;
            self.next_start = Some(now.saturating_add(Duration::from_secs(seconds)));
        }
        (false, expired)
    }

    fn start(&mut self, start: Duration, length: Duration, seed: u64) {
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

    fn rng(&mut self, now: Duration) -> &mut Rng {
        self.rng.get_or_insert_with(|| {
            Rng(now.as_secs().rotate_left(32) ^ u64::from(now.subsec_nanos()))
        })
    }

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
        bytes: &mut [u8; BUFFER_BYTES],
    ) -> u32 {
        let elapsed = self.age.as_secs_f32();
        let remaining = self.length.saturating_sub(self.age).as_secs_f32();
        let fade = smooth(elapsed / 3.0) * smooth(remaining / 4.0) * daylight;
        let surface = surface as f32;
        let water_depth = grid.1 as f32 - surface;
        if fade <= 0.0 || water_depth < 2.0 {
            return 0;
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
        let mut count_written = 0;
        let mut write = |shape: [f32; 4], light: [f32; 4]| {
            let start = count_written * INSTANCE_BYTES;
            for (dst, x) in bytes[start..start + INSTANCE_BYTES]
                .as_chunks_mut::<{ size_of::<f32>() }>()
                .0
                .iter_mut()
                .zip(shape.into_iter().chain(light))
            {
                dst.copy_from_slice(&x.to_le_bytes());
            }
            count_written += 1;
        };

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
            write([x, surface, slant, length], [half_width, gain, 0.0, 0.0]);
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
                write(
                    [mote_x, surface + depth, 0.0, 0.0],
                    [0.0, brightness, 1.0, 0.0],
                );
            }
        }
        u32::try_from(count_written).unwrap_or_default()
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
        let count = frame.instances(grid, surface, direction, daylight, &mut bytes) as usize;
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
}
