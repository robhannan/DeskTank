//! GPU resources for one grid and one target format: the cell and plant
//! band textures, the palette, the uniforms, the sprite atlas and
//! instances. The grid draws first, then depth-sorted sprites, then any
//! film on the front glass. With a camera (D29) all of that draws into an
//! offscreen image first and a post pass shows a view of it, then the
//! screen-space overlay draws over that.

use std::collections::{BTreeMap, BTreeSet};

use desktank_sim::{Cell, FieldKind, Part, Rect, World};

use crate::algae;
use crate::camera::ViewRect;
use crate::card::{self, CardLayout};
use crate::grid::{self, DirtyRects};
use crate::hud::{BrushPreview, Magnifier, MagnifierLayout, PaletteLayout};
use crate::layout::{Layout, even_scale};
use crate::light_beams::{BeamFrame, BeamGpu, Instances};
use crate::lighting::{self, Lightmap, Sun};
use crate::plants::{self, PlantTints};
use crate::post::{Offscreen, Post};
use crate::ruler;
use crate::sheen;
use crate::sprites::{self, Atlas};
use crate::ui_size::UiSize;
use crate::{Gpu, timer::GpuTimer};
use crate::{ornaments, palette};

/// The cover source contains the whole grid, including cells outside the
/// target's usual layout. Two pixels per cell preserve every sprite texel.
fn cover_source_layout(
    grid: (u32, u32),
    target: (u32, u32),
    compact: bool,
    texture_limit: u32,
) -> Layout {
    let desired = if compact {
        2
    } else {
        let matched = (target.1, target.0);
        Layout::fit(grid, matched).scale.max(2)
    };
    let fit = texture_limit / grid.0.max(grid.1).max(1);
    Layout {
        scale: desired.min(even_scale(fit)),
        offset: (0, 0),
        grid,
    }
}

/// The shader's field overlay mode: 0 = none; 1, 2, 3 = nutrient, CO₂, light
/// (the texture's channels); 4 = flow.
fn field_mode(field: Option<crate::FieldOverlay>) -> f32 {
    match field {
        Some(crate::FieldOverlay::Scalar(FieldKind::Nutrient)) => 1.0,
        Some(crate::FieldOverlay::Scalar(FieldKind::Co2)) => 2.0,
        Some(crate::FieldOverlay::Scalar(FieldKind::Light)) => 3.0,
        Some(crate::FieldOverlay::Flow) => 4.0,
        None | Some(crate::FieldOverlay::Scalar(_)) => 0.0,
    }
}

/// What advanced building does to the bands in front of the active one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrontBands {
    /// Drawn see-through, so their outlines stay readable.
    #[default]
    Ghost,
    /// Not drawn at all.
    Hide,
}

/// Advanced building (see [`crate::Tank::set_building`]): the active band
/// and what to do with the bands in front of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Building {
    /// The active band (0 is the front glass, [`desktank_sim::DEPTH_BANDS`] − 1
    /// the back); a larger value counts as the back band.
    pub band: u8,
    /// How the bands in front of it are drawn.
    pub front: FrontBands,
}

/// The opacity a ghosted band keeps.
const GHOST_OPACITY: f32 = 0.35;

impl Building {
    /// The shader's `building` vec4: the active band plus one (0 when off,
    /// so no band is in front) and the opacity the bands in front keep.
    fn uniform(building: Option<Self>) -> [f32; 4] {
        building.map_or([0.0; 4], |b| {
            let opacity = match b.front {
                FrontBands::Ghost => GHOST_OPACITY,
                FrontBands::Hide => 0.0,
            };
            [
                f32::from(b.band.min(desktank_sim::DEPTH_BANDS - 1) + 1),
                opacity,
                0.0,
                0.0,
            ]
        })
    }
}

/// What is drawn over the tank in one frame.
#[derive(Clone, Copy)]
pub struct Overlay {
    /// The interact palette.
    pub palette: Option<PaletteLayout>,
    /// The species card.
    pub card: Option<CardLayout>,
    /// The in-tank inspect card.
    pub inspect: Option<CardLayout>,
    /// The brush outline.
    pub cursor: Option<BrushPreview>,
    /// The magnified lens.
    pub magnifier: Option<Magnifier>,
    /// The field tinted over the tank.
    pub field: Option<crate::FieldOverlay>,
    /// The centimetre ruler on the bottom and left edges: `Some` with the
    /// smallest art pixel in target pixels (0 for none) when shown.
    pub ruler: Option<u32>,
    /// Advanced building: the bands in front of the active one are ghosted
    /// or hidden.
    pub building: Option<Building>,
    /// The UI size, for the magnifier's bezel.
    pub ui_size: UiSize,
}

/// Darkening of water at the floor relative to the surface.
const DEPTH_DIM: f32 = 0.5;

/// Size of the `View` uniform block in `tank.wgsl`, in bytes (320 base, the
/// epiphyte boxes and 16 ripple vec4s).
const VIEW_BYTES: u64 =
    320 + (EPIPHYTE_BOXES as u64) * 16 + (desktank_sim::MAX_DEVICES as u64) * 16;
/// How many boxes the shader tests a pixel against for epiphyte art: the
/// bounds of the epiphyte plants, merged down to this many.
const EPIPHYTE_BOXES: usize = 4;
/// Bytes per sprite instance.
const INSTANCE_BYTES: u64 = (sprites::INSTANCE_FLOATS * 4) as u64;

/// Field value shown at full strength by the overlay (light is 0–1).
const FIELD_SHOW_MAX: f32 = 2.0;

/// Letterbox colour around the grid (sRGB).
const BACKDROP: [u8; 3] = [0x05, 0x0a, 0x12];

#[derive(Debug)]
pub struct Renderer {
    format: wgpu::TextureFormat,
    grid: (u32, u32),
    /// The grid and sprite pipelines, drawn in order: one grid pipeline and
    /// one sprite pipeline, or split passes with [`Gpu::split_grid`].
    pipelines: Pipelines,
    front_film: wgpu::RenderPipeline,
    /// Border and centre reticle drawn over the magnified lens.
    lens_frame: wgpu::RenderPipeline,
    /// The tank shader and pipeline layout, kept to build the camera's
    /// overlay pipeline when a camera is first set.
    shader: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
    /// The centimetre ruler's strips over the finished tank.
    ruler: wgpu::RenderPipeline,
    /// The layout both bind groups use, kept to rebuild them when the grid
    /// textures change size.
    bind_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    /// Second bind group sharing every texture with `lens_view_buffer` at
    /// binding 0, used only while the magnifier is active.
    lens_bind_group: wgpu::BindGroup,
    /// Where each species' frames are in the atlas texture.
    atlas: Atlas,
    atlas_texture: wgpu::Texture,
    /// Per-instance sprite data, [`sprites::BUFFER_SPRITES`] slots.
    instances: wgpu::Buffer,
    /// Sprites to draw, and the instance bytes last written.
    sprite_count: u32,
    sprite_scratch: Vec<sprites::Sprite>,
    instance_bytes: Vec<u8>,
    instance_scratch: Vec<f32>,
    fish_sheen: sheen::History,
    view_buffer: wgpu::Buffer,
    lens_view_buffer: wgpu::Buffer,
    cells: wgpu::Texture,
    /// Physical depth and the substrate source covering buried rigid cells.
    bands: wgpu::Texture,
    band_scratch: Vec<u8>,
    depth_scratch: Vec<u8>,
    algae: AlgaeTextures,
    lightmap: Lightmap,
    light_texture: wgpu::Texture,
    light_sampler: wgpu::Sampler,
    light_dir: [f32; 2],
    /// The caustics' strength and phase for the frame being drawn.
    caustics: [f32; 2],
    caustic_pipeline: Option<wgpu::RenderPipeline>,
    beam_gpu: Option<BeamGpu>,
    /// Each plant's base cell when its bands were last uploaded, and the
    /// plants version then: a stem plant's leaf bands follow its base
    /// column, which can move without its leaf cells changing.
    plant_bases: BTreeMap<u16, (usize, usize)>,
    bases_version: Option<u64>,
    /// Bounds of the epiphyte plants, merged into at most `EPIPHYTE_BOXES`
    /// boxes, updated when the grid changes.
    epiphyte_areas: Vec<desktank_sim::Rect>,
    /// Whether an ornament placement ghost is set (the split grid's
    /// `fs_sprite_ornament_ghost` draws only then).
    ornament_ghost: Option<desktank_sim::ornament::OrnamentGhost>,
    /// Whether any carpet plant is in the tank (the split grid's carpet
    /// passes draw only then).
    has_carpets: bool,
    /// The material palette, built once.
    palette: wgpu::Texture,
    /// Ornament poses (row 0) and image index (row 1), `Rgba32Float`.
    ornaments: wgpu::Texture,
    /// Ornament art images, `Rgba8Unorm`.
    ornament_art: wgpu::Texture,
    /// The drawn pose of each ornament body (by id) written to its slot.
    ornament_poses: BTreeMap<u16, [f32; 4]>,
    /// The pose slot (1 to `ornaments::SLOTS`) of each posed ornament body.
    /// Cells carry the slot in their state bytes. When more bodies are drawn
    /// than there are slots, the extra ones have none (slot 0) and draw their
    /// coarse palette colour.
    ornament_slots: BTreeMap<u16, u8>,
    ornament_materials: [bool; palette::SIDE],
    /// Ramps, shapes and sizes per plant species, built once.
    species: wgpu::Texture,
    /// The palette strip image (top-left corner of a fixed-size texture).
    hud: wgpu::Texture,
    /// Nutrient, CO₂, light and flow speed per field cell (RGBA), for the debug overlay.
    fields: wgpu::Texture,
    /// 2D flow vector `(vx, vy)` and sway lean per field cell (`Rgba8Unorm`,
    /// 128 = 0), for the flow overlay, current-driven surface ripples and
    /// plant sway.
    flow: wgpu::Texture,
    fields_size: (u32, u32),
    /// Field version last uploaded.
    fields_version: Option<u64>,
    /// Current-rebuild counter last uploaded to `flow`.
    flow_version: Option<u64>,
    /// Health tint per plant id (T6b), and its CPU copy.
    plants: wgpu::Texture,
    plant_tints: PlantTints,
    /// Material ids of the root, stem and leaf parts and of water, then of
    /// the runner and floating leaf parts, for the shader's plant shapes
    /// (-1 if missing).
    plant_parts: [f32; 8],
    /// Material ids drawn in the split grid's ground detail draw.
    ground_details: [bool; palette::SIDE],
    /// Bounds of the split grid's detail art, including the visible bed cover.
    ground_detail_bounds: Option<DetailBounds>,
    /// Advanced building as of the last frame (the split grid draws
    /// `fs_building_ground` while it is on).
    building: Option<Building>,
    /// The rectangle of cells covering every plant (none: no plants), so the
    /// split grid's plant passes only draw where a plant is.
    plant_area: Option<desktank_sim::Rect>,
    /// Whether any plant is a rosette, whose broad blades the shader draws
    /// into the water cells beside them (`grid_source`'s wings).
    wide_blades: bool,
    /// Uniform bytes last written.
    view: Vec<u8>,
    /// Uniform bytes last written for the magnifier pass.
    lens_view: Vec<u8>,
    scratch: Vec<u8>,
    /// The camera's pipelines and buffers, built the first time one is set.
    camera: Option<CameraGpu>,
    /// The image the tank draws into while a camera is set; dropped when
    /// it isn't.
    offscreen: Option<Offscreen>,
}

/// What a camera needs beyond the tank's own resources (D29): the post
/// pass, and the pipeline, uniform and bind group that draw the overlay
/// (cards, palette, brush outline) over it in screen space.
#[derive(Debug)]
struct CameraGpu {
    post: Post,
    overlay_pipeline: wgpu::RenderPipeline,
    overlay_view_buffer: wgpu::Buffer,
    overlay_bind_group: wgpu::BindGroup,
    /// Uniform bytes last written for the overlay pass.
    overlay_view: Vec<u8>,
}

impl Renderer {
    /// Resources for `world`'s grid, drawing into `format` targets.
    #[allow(clippy::too_many_lines)] // Builds the shared resources and binds them in shader order.
    pub fn new(gpu: &Gpu, world: &World, format: wgpu::TextureFormat) -> Self {
        let d = &gpu.device;
        let grid = (side(world.width()), side(world.height()));
        // Material, variant and the state's two bytes (a plant id).
        let cells = create_grid_texture(d, "cells", grid, wgpu::TextureFormat::Rgba8Unorm);
        let bands = create_grid_texture(d, "depth bands", grid, wgpu::TextureFormat::Rgba8Unorm);
        let palette = create_palette(gpu, world);
        let (ornaments, ornament_art, ornament_materials) = create_ornament_art(gpu, world);
        let plant_tints = PlantTints::default();
        let plants = create_plants(gpu, &plant_tints);
        let species = create_species(gpu, world);
        let material = |name: &str| world.materials().id(name).map_or(-1.0, |m| f32::from(m.0));
        let [root, stem, leaf, runner, float, rhizome] =
            Part::ALL.map(|p| material(p.material_name()));
        let plant_parts = [
            root,
            stem,
            leaf,
            material("water"),
            runner,
            float,
            rhizome,
            material("air"),
        ];
        let hud = create_hud(d);
        let (fields, flow, fields_size) = create_fields(d, world);
        let algae = AlgaeTextures::new(gpu, grid, fields_size, world);
        let light_size = lighting::size(grid);
        let light_texture =
            create_grid_texture(d, "lightmap", light_size, wgpu::TextureFormat::Rgba8Unorm);
        let light_sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lightmap bilinear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let atlas = Atlas::build(world.species(), world.device_kinds());
        let atlas_texture = create_atlas(gpu, &atlas);
        let instances = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprites"),
            size: INSTANCE_BYTES * sprites::BUFFER_SPRITES as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view_buffer = create_view_buffer(d, "view");
        let lens_view_buffer = create_view_buffer(d, "lens view");
        let bind_layout = create_bind_layout(d);
        let textures = [
            &cells,
            &palette,
            &hud,
            &fields,
            &atlas_texture,
            &plants,
            &species,
            &bands,
            &flow,
            &algae.coat,
            &algae.glass,
            &algae.look_atlas,
            &ornaments,
            &ornament_art,
            &light_texture,
        ];
        let bind_group = create_bind_group(d, &bind_layout, &view_buffer, textures, &light_sampler);
        let lens_bind_group =
            create_bind_group(d, &bind_layout, &lens_view_buffer, textures, &light_sampler);
        let (pipelines, [lens_frame, front_film, ruler], shader, pipeline_layout) =
            create_pipelines(gpu, &bind_layout, format);
        Self {
            format,
            grid,
            pipelines,
            front_film,
            lens_frame,
            shader,
            pipeline_layout,
            ruler,
            bind_layout,
            bind_group,
            lens_bind_group,
            atlas,
            atlas_texture,
            instances,
            sprite_count: 0,
            sprite_scratch: Vec::new(),
            instance_bytes: Vec::new(),
            instance_scratch: Vec::new(),
            fish_sheen: sheen::History::default(),
            view_buffer,
            lens_view_buffer,
            cells,
            bands,
            band_scratch: Vec::new(),
            depth_scratch: Vec::new(),
            algae,
            lightmap: Lightmap::new(light_size),
            light_texture,
            light_sampler,
            light_dir: [1.0; 2],
            caustics: [0.0; 2],
            caustic_pipeline: None,
            beam_gpu: None,
            plant_bases: BTreeMap::new(),
            bases_version: None,
            epiphyte_areas: Vec::new(),
            has_carpets: false,
            ornament_ghost: None,
            palette,
            ornaments,
            ornament_art,
            ornament_poses: BTreeMap::new(),
            ornament_slots: BTreeMap::new(),
            ornament_materials,
            species,
            hud,
            fields,
            flow,
            fields_size,
            fields_version: None,
            flow_version: None,
            plants,
            plant_tints,
            plant_parts,
            ground_details: palette::ground_details(world.materials()),
            ground_detail_bounds: gpu.split_grid.then(|| DetailBounds::new(grid)),
            building: None,
            plant_area: None,
            wide_blades: false,
            view: Vec::new(),
            lens_view: Vec::new(),
            scratch: Vec::new(),
            camera: None,
            offscreen: None,
        }
    }

    /// Whether these resources fit `world` and `format`.
    pub fn matches(&self, world: &World, format: wgpu::TextureFormat) -> bool {
        self.format == format && self.grid == (side(world.width()), side(world.height()))
    }

    /// The target format these resources draw into.
    #[must_use]
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Forgets what was uploaded for the previous world, so a new world's
    /// cells, plant bases, tints, fields, flow, algae and sprites are all written
    /// afresh. Textures and pipelines stay.
    pub fn reset_world(&mut self) {
        self.plant_bases.clear();
        self.bases_version = None;
        self.fields_version = None;
        self.flow_version = None;
        self.algae.coat_version = None;
        self.lightmap.invalidate();
        self.algae.glass_version = None;
        self.plant_tints.invalidate();
        self.instance_bytes.clear();
        self.fish_sheen.clear();
        self.view.clear();
        self.lens_view.clear();
        if let Some(camera) = &mut self.camera {
            camera.overlay_view.clear();
        }
    }

    /// Resizes the grid-dependent textures and bind groups to `world`'s grid,
    /// keeping the compiled pipelines and the static textures, and resets
    /// the per-world state. The caller uploads the whole grid next.
    pub fn resize_grid(&mut self, gpu: &Gpu, world: &World) {
        let d = &gpu.device;
        self.grid = (side(world.width()), side(world.height()));
        self.cells = create_grid_texture(d, "cells", self.grid, wgpu::TextureFormat::Rgba8Unorm);
        self.bands =
            create_grid_texture(d, "depth bands", self.grid, wgpu::TextureFormat::Rgba8Unorm);
        (self.fields, self.flow, self.fields_size) = create_fields(d, world);
        let light_size = lighting::size(self.grid);
        self.lightmap = Lightmap::new(light_size);
        if let Some(bounds) = &mut self.ground_detail_bounds {
            *bounds = DetailBounds::new(self.grid);
        }
        self.light_texture =
            create_grid_texture(d, "lightmap", light_size, wgpu::TextureFormat::Rgba8Unorm);
        [self.algae.coat, self.algae.glass] =
            AlgaeTextures::textures(d, self.grid, self.fields_size);
        let textures = [
            &self.cells,
            &self.palette,
            &self.hud,
            &self.fields,
            &self.atlas_texture,
            &self.plants,
            &self.species,
            &self.bands,
            &self.flow,
            &self.algae.coat,
            &self.algae.glass,
            &self.algae.look_atlas,
            &self.ornaments,
            &self.ornament_art,
            &self.light_texture,
        ];
        self.bind_group = create_bind_group(
            d,
            &self.bind_layout,
            &self.view_buffer,
            textures,
            &self.light_sampler,
        );
        self.lens_bind_group = create_bind_group(
            d,
            &self.bind_layout,
            &self.lens_view_buffer,
            textures,
            &self.light_sampler,
        );
        if let Some(camera) = &mut self.camera {
            camera.overlay_bind_group = create_bind_group(
                d,
                &self.bind_layout,
                &camera.overlay_view_buffer,
                textures,
                &self.light_sampler,
            );
        }
        if let Some(beams) = &mut self.beam_gpu {
            beams.rebind_lightmap(d, &self.light_texture);
        }
        self.algae.set_looks(gpu, world);
        self.reset_world();
    }

    fn upload_lightmap(&mut self, gpu: &Gpu, world: &World, sun: Option<Sun>) {
        if let Some(pixels) = self.lightmap.update(world, sun) {
            let (width, height) = lighting::size(self.grid);
            let area = desktank_sim::Rect {
                x0: 0,
                y0: 0,
                x1: width as usize,
                y1: height as usize,
            };
            write_rect(gpu, &self.light_texture, area, pixels, 4);
            self.light_dir = sun.map_or([1.0; 2], Sun::direction);
        }
    }

    /// Uploads the packed coat and glass planes when their shared version changes.
    pub fn upload_algae(&mut self, gpu: &Gpu, world: &World) {
        self.algae.upload(gpu, world, &mut self.scratch);
    }

    /// Makes the split grid's carpet passes the first time a tank has a
    /// carpet.
    fn create_carpet_pipelines(&mut self, gpu: &Gpu) {
        if !(gpu.split_grid && self.has_carpets && self.pipelines.carpet_sprites.is_none()) {
            return;
        }
        for (label, entry, sprites) in [
            ("tank fs_carpets", "fs_carpets", false),
            ("sprites fs_sprite_carpets", "fs_sprite_carpets", true),
        ] {
            let pipeline = Some(create_tank_pipeline(
                &gpu.device,
                &self.pipeline_layout,
                &self.shader,
                self.format,
                label,
                entry,
                Some(wgpu::BlendState::ALPHA_BLENDING),
                &[],
            ));
            if sprites {
                self.pipelines.carpet_sprites = pipeline;
            } else {
                self.pipelines.carpets = pipeline;
            }
        }
    }

    /// Makes the split grid's advanced building pass (`fs_building_ground`)
    /// the first time building is on.
    fn create_building_ground_pipeline(&mut self, gpu: &Gpu) {
        if gpu.split_grid && self.building.is_some() && self.pipelines.building_ground.is_none() {
            self.pipelines.building_ground = Some(create_tank_pipeline(
                &gpu.device,
                &self.pipeline_layout,
                &self.shader,
                self.format,
                "tank fs_building_ground",
                "fs_building_ground",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                &[(
                    "FRONT_IN_LAYERS",
                    f64::from(front_in_layers(self.format, gpu.split_grid)),
                )],
            ));
        }
    }

    /// Makes the split grid's ornament ghost pass the first time a ghost is
    /// set.
    fn create_ornament_ghost_pipeline(&mut self, gpu: &Gpu) {
        if gpu.split_grid
            && self.ornament_ghost.is_some()
            && self.pipelines.ornament_ghost.is_none()
        {
            self.pipelines.ornament_ghost = Some(create_tank_pipeline(
                &gpu.device,
                &self.pipeline_layout,
                &self.shader,
                self.format,
                "sprites fs_sprite_ornament_ghost",
                "fs_sprite_ornament_ghost",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                &[],
            ));
        }
    }

    /// Builds the split-grid epiphyte pipelines the first time an
    /// epiphyte appears.
    fn create_epiphyte_pipelines(&mut self, gpu: &Gpu) {
        if gpu.split_grid
            && !self.epiphyte_areas.is_empty()
            && self.pipelines.epiphyte_sprites.is_none()
        {
            self.pipelines.epiphytes = Some(create_tank_pipeline(
                &gpu.device,
                &self.pipeline_layout,
                &self.shader,
                self.format,
                "tank fs_epiphytes",
                "fs_epiphytes",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                &[],
            ));
            self.pipelines.epiphyte_sprites = Some(create_tank_pipeline(
                &gpu.device,
                &self.pipeline_layout,
                &self.shader,
                self.format,
                "sprites fs_sprite_epiphytes",
                "fs_sprite_epiphytes",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                &[],
            ));
        }
    }

    /// Copies the waiting dirty rectangles (or the whole grid) into the cell
    /// texture, and their plant, rigid and substrate cells' depth into the band texture.
    #[allow(clippy::too_many_lines)] // Cell, band and lightmap uploads share the dirty rectangles.
    pub fn upload(
        &mut self,
        gpu: &Gpu,
        world: &World,
        dirty: &mut DirtyRects,
        sun: Option<Sun>,
        building: Option<Building>,
    ) {
        let build_band = building.map_or(0, |b| b.band);
        if sun.is_some() {
            self.lightmap.set_build_band(build_band);
        }
        let width = world.width();
        let full = desktank_sim::Rect {
            x0: 0,
            y0: 0,
            x1: width,
            y1: world.height(),
        };
        let cells = world.cells();
        self.upload_ornament_poses(gpu, world, dirty);
        if !dirty.is_empty() {
            let species = world.plant_species();
            self.epiphyte_areas = merge_boxes(
                world
                    .plants()
                    .filter(|p| {
                        species
                            .get(p.species)
                            .is_some_and(|s| s.form.epiphyte().is_some())
                    })
                    .map(|p| p.bounds)
                    .filter(|b| !b.is_empty())
                    .collect(),
                EPIPHYTE_BOXES,
            );
            self.has_carpets = world.plants().any(|p| {
                species
                    .get(p.species)
                    .is_some_and(crate::plants::draws_carpet_art)
            });
            self.create_carpet_pipelines(gpu);
            self.create_epiphyte_pipelines(gpu);
        }
        let (scratch, band_scratch, depths) = (
            &mut self.scratch,
            &mut self.band_scratch,
            &mut self.depth_scratch,
        );
        let (texture, bands) = (&self.cells, &self.bands);
        let (ornament_materials, ornament_slots) = (&self.ornament_materials, &self.ornament_slots);
        dirty.take(|r| {
            let r = r.unwrap_or(full);
            if sun.is_some() {
                self.lightmap.dirty_cells(world, r);
            }
            grid::pack(
                cells,
                width,
                r,
                |i| {
                    // The ornament shader uses its pose slot to find the art pose.
                    if ornament_materials[usize::from(cells[i].material.0)] {
                        Some(u16::from(
                            ornament_slots.get(&cells[i].state).copied().unwrap_or(0),
                        ))
                    } else {
                        world.rigid_mask(i)
                    }
                },
                scratch,
            );
            write_rect(gpu, texture, r, scratch, grid::TEXEL_BYTES);
            let band_rect = grid::band_rect(world, r);
            grid::pack_bands(world, band_rect, depths, band_scratch);
            if let Some(bounds) = &mut self.ground_detail_bounds {
                bounds.update(cells, band_rect, band_scratch, &self.ground_details);
            }
            write_rect(gpu, bands, band_rect, band_scratch, grid::TEXEL_BYTES);
        });
        // Floaters drift without any plant changing, so look every frame.
        self.plant_area = world
            .plants()
            .map(|p| p.bounds)
            .filter(|b| !b.is_empty())
            .reduce(desktank_sim::Rect::union);
        let species = world.plant_species();
        self.wide_blades = world.plants().any(|p| {
            species.get(p.species).is_some_and(|s| {
                use desktank_sim::plants::{Form, LeafShape};
                // Only sword and ribbon rosettes draw wings (a lotus's
                // petioles stay in their own cells).
                matches!(s.form, Form::Rosette(_))
                    && matches!(s.look.leaf, LeafShape::Sword | LeafShape::Ribbon)
            })
        });
        if self.bases_version != Some(world.plants_version()) {
            self.bases_version = Some(world.plants_version());
            for p in world.plants() {
                let old = self.plant_bases.insert(p.id.0, p.base);
                let r = desktank_sim::Rect {
                    x0: p.bounds.x0.min(full.x1),
                    y0: p.bounds.y0.min(full.y1),
                    x1: p.bounds.x1.min(full.x1),
                    y1: p.bounds.y1.min(full.y1),
                };
                if old.is_some_and(|b| b != p.base) && !r.is_empty() {
                    grid::pack_bands(world, r, depths, band_scratch);
                    if let Some(bounds) = &mut self.ground_detail_bounds {
                        bounds.update(cells, r, band_scratch, &self.ground_details);
                    }
                    write_rect(gpu, bands, r, band_scratch, grid::TEXEL_BYTES);
                    if sun.is_some() && build_band != 0 {
                        self.lightmap.dirty_cells(world, r);
                    }
                }
            }
        }
        if let Some(bounds) = &mut self.ground_detail_bounds {
            bounds.finish();
        }
        self.upload_lightmap(gpu, world, sun);
    }

    /// Gives each posed ornament body a pose slot (keeping it while the body
    /// stays posed, reusing freed ones) and writes the drawn poses. Cells
    /// whose slot changed are marked dirty, so they repack with it.
    fn upload_ornament_poses(&mut self, gpu: &Gpu, world: &World, dirty: &mut DirtyRects) {
        if world
            .ornament_poses()
            .eq(self.ornament_poses.iter().map(|(&id, &pose)| (id, pose)))
        {
            return;
        }
        let next: BTreeMap<_, _> = world.ornament_poses().collect();
        let mut changed = BTreeSet::new();
        let mut cleared = Vec::new();
        self.ornament_slots.retain(|id, &mut slot| {
            let keep = next.contains_key(id);
            if !keep {
                changed.insert(*id);
                cleared.push(slot);
            }
            keep
        });
        let mut used = [false; ornaments::SLOTS + 1];
        for &slot in self.ornament_slots.values() {
            used[usize::from(slot)] = true;
        }
        for &id in next.keys() {
            if self.ornament_slots.contains_key(&id) {
                continue;
            }
            // Slot 0 is no pose; bodies beyond the last slot keep it.
            if let Some(slot) = (1..=ornaments::SLOTS).find(|&s| !used[s]) {
                used[slot] = true;
                #[allow(clippy::cast_possible_truncation)] // At most 255.
                self.ornament_slots.insert(id, slot as u8);
                changed.insert(id);
            }
        }
        let update = |slot: usize, pose| {
            write_rect(
                gpu,
                &self.ornaments,
                desktank_sim::Rect {
                    x0: slot,
                    y0: 0,
                    x1: slot + 1,
                    y1: 1,
                },
                &ornaments::info_bytes(&[pose]),
                ornaments::INFO_TEXEL_BYTES,
            );
        };
        for (&id, &pose) in &next {
            // A new slot needs the pose even when the body's pose is unchanged
            // (a body that had no slot while every slot was taken).
            if let Some(&slot) = self.ornament_slots.get(&id)
                && (changed.contains(&id) || self.ornament_poses.get(&id) != Some(&pose))
            {
                update(usize::from(slot), pose);
            }
        }
        for slot in cleared {
            if !used[usize::from(slot)] {
                update(usize::from(slot), [0.0; 4]);
            }
        }
        self.ornament_poses = next;
        if !changed.is_empty() {
            // Cells packed with an old slot (or none) show the wrong pose.
            let width = world.width();
            let mut area: Option<desktank_sim::Rect> = None;
            for (i, c) in world.cells().iter().enumerate() {
                if self.ornament_materials[usize::from(c.material.0)] && changed.contains(&c.state)
                {
                    let (x, y) = (i % width, i / width);
                    let cell = desktank_sim::Rect {
                        x0: x,
                        y0: y,
                        x1: x + 1,
                        y1: y + 1,
                    };
                    area = Some(area.map_or(cell, |a| a.union(cell)));
                }
            }
            if let Some(area) = area {
                dirty.add(area);
            }
        }
    }

    /// Uploads the rows of the plant tint texture whose plants changed
    /// since the last upload. Returns how many bytes it wrote.
    pub fn upload_plants(&mut self, gpu: &Gpu, world: &World) -> usize {
        let texture = &self.plants;
        let mut bytes = 0;
        self.plant_tints.update(world, |row, texels| {
            bytes += texels.len();
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: side(row),
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side(texels.len())),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: side(plants::SIDE),
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
        });
        bytes
    }

    /// Writes one sprite instance per creature, corpse and device, and the
    /// placement `ghost` and whole-plant `plant_ghost`, if they changed since
    /// the last upload.
    pub fn upload_sprites(
        &mut self,
        gpu: &Gpu,
        world: &World,
        ghost: Option<(desktank_sim::Device, bool)>,
        plant_ghost: Option<&desktank_sim::PlantGhost>,
        ornament_ghost: Option<desktank_sim::ornament::OrnamentGhost>,
        sunlight: f32,
    ) {
        self.ornament_ghost = ornament_ghost;
        self.create_ornament_ghost_pipeline(gpu);
        let glimmer = self
            .fish_sheen
            .frame(world, &self.lightmap, self.light_dir, sunlight);
        self.sprite_count = self.atlas.instances_with(
            world,
            ghost,
            plant_ghost,
            ornament_ghost,
            glimmer,
            &mut self.sprite_scratch,
            &mut self.instance_scratch,
        );
        let bytes: Vec<u8> = self
            .instance_scratch
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        if bytes != self.instance_bytes && !bytes.is_empty() {
            gpu.queue.write_buffer(&self.instances, 0, &bytes);
        }
        self.instance_bytes = bytes;
    }

    /// Uploads the fields for the overlay if they changed since the last
    /// upload, plus the 2D flow texture if the current was rebuilt.
    pub fn upload_fields(&mut self, gpu: &Gpu, world: &World) {
        if self.fields_version != Some(world.fields_version()) {
            self.fields_version = Some(world.fields_version());
            let [n, c, l] = FieldKind::SIMPLE.map(|k| world.field(k).values());
            let byte = |v: f32| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
                let b = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                b
            };
            // The cell-upload scratch buffer, reused.
            let texels = &mut self.scratch;
            texels.clear();
            let speed = world.ecology().current.speed;
            let current = world.current();
            texels.extend((0..n.len()).flat_map(|i| {
                let [vx, vy] = current[i];
                [
                    byte(n[i] / FIELD_SHOW_MAX),
                    byte(c[i] / FIELD_SHOW_MAX),
                    byte(l[i]),
                    byte((vx * vx + vy * vy).sqrt() / speed),
                ]
            }));
            gpu.queue.write_texture(
                self.fields.as_image_copy(),
                texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.fields_size.0 * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: self.fields_size.0,
                    height: self.fields_size.1,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.upload_flow(gpu, world);
    }

    /// Uploads the 2D current texture if the current field was rebuilt since
    /// the last upload (used by the flow overlay and surface-current ripples).
    pub fn upload_flow(&mut self, gpu: &Gpu, world: &World) {
        if self.flow_version == Some(world.device_rebuilds()) {
            return;
        }
        self.flow_version = Some(world.device_rebuilds());
        let speed = world.ecology().current.speed;
        let current = world.current();
        let lean = sway_lean(current, self.fields_size.0 as usize, speed);
        // 2D flow direction and sway lean: signed values mapped to 1..=255
        // with 128 = 0.
        let signed_byte = |v: f32| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 1..=255
            let b = (v.clamp(-1.0, 1.0) * 127.0 + 128.0).round() as u8;
            b
        };
        let texels = &mut self.scratch;
        texels.clear();
        texels.extend(current.iter().zip(&lean).flat_map(|(&[vx, vy], &l)| {
            [
                signed_byte(vx / speed),
                signed_byte(vy / speed),
                signed_byte(l),
                128,
            ]
        }));
        gpu.queue.write_texture(
            self.flow.as_image_copy(),
            texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.fields_size.0 * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: self.fields_size.0,
                height: self.fields_size.1,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Uploads the palette strip image (`size` palette pixels, RGBA rows).
    pub fn upload_hud(&self, gpu: &Gpu, image: &[u8], size: (u32, u32)) {
        self.write_hud(gpu, image, size, (0, 0));
    }

    /// Uploads the species card image (`size` card pixels, RGBA rows) to the
    /// card's region of the HUD texture, below the palette's.
    pub fn upload_card(&self, gpu: &Gpu, image: &[u8], size: (u32, u32)) {
        self.write_hud(gpu, image, size, card::TEXTURE_ORIGIN);
    }

    /// Uploads the inspect card image (`size` card pixels, RGBA rows) to
    /// its region of the HUD texture, below the species card's.
    pub fn upload_inspect(&self, gpu: &Gpu, image: &[u8], size: (u32, u32)) {
        self.write_hud(gpu, image, size, crate::inspect::TEXTURE_ORIGIN);
    }

    fn write_hud(&self, gpu: &Gpu, image: &[u8], size: (u32, u32), (x, y): (u32, u32)) {
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x, y, z: 0 },
                ..self.hud.as_image_copy()
            },
            image,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Packs the `View` uniform block bytes for one pass (main tank or lens).
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::cast_precision_loss
    )]
    fn pack_view(
        &self,
        size: (u32, u32),
        offset: (f32, f32),
        scale: f32,
        surface_row: usize,
        daylight: [f32; 3],
        phase: f32,
        sway_on: bool,
        ripples: &[[f32; 4]],
        surface_ripple_threshold: f32,
        overlay: Overlay,
        lens: [f32; 4],
        overlay_water_alpha: Option<f32>,
        oled: bool,
    ) -> Vec<u8> {
        let Overlay {
            palette,
            card,
            inspect,
            cursor,
            field,
            ruler,
            building,
            ..
        } = overlay;
        let ruler = ruler.map_or([0.0; 4], |min_px| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let scale = scale.max(1.0).round() as u32;
            ruler::Plan::new(scale, min_px, self.grid).uniform()
        });
        let field_mode = field_mode(field);
        let hud = palette.map_or(
            [
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                field_mode,
                surface_ripple_threshold,
            ],
            |p| {
                let (w, h) = p.image_size();
                [
                    p.origin.0 as f32,
                    p.origin.1 as f32,
                    p.scale as f32,
                    1.0,
                    w as f32,
                    h as f32,
                    field_mode,
                    surface_ripple_threshold,
                ]
            },
        );
        // Origin, scale and 1 if shown; then size and the texture origin of the
        // card's region.
        let region = |c: Option<CardLayout>, (x, y): (u32, u32)| {
            c.map_or([0.0; 8], |c| {
                [
                    c.origin.0 as f32,
                    c.origin.1 as f32,
                    c.scale as f32,
                    1.0,
                    c.image.0 as f32,
                    c.image.1 as f32,
                    x as f32,
                    y as f32,
                ]
            })
        };
        let card = region(card, card::TEXTURE_ORIGIN);
        let inspect = region(inspect, crate::inspect::TEXTURE_ORIGIN);
        let cursor = cursor.map_or([0.0; 4], |c| {
            [c.cell.0 as f32, c.cell.1 as f32, c.radius as f32, 1.0]
        });
        // Sway enabled (bit 0) and rosette blades present (bit 1).
        let target_info = [
            size.0 as f32,
            size.1 as f32,
            phase,
            f32::from(u8::from(sway_on) + 2 * u8::from(self.wide_blades)),
        ];
        let margin = PLANT_MARGIN as f32;
        let mut epiphyte_boxes = [[0.0_f32; 4]; EPIPHYTE_BOXES];
        for (slot, b) in epiphyte_boxes.iter_mut().zip(&self.epiphyte_areas) {
            *slot = [
                b.x0 as f32 - margin,
                b.y0 as f32 - margin,
                b.x1 as f32 + margin,
                b.y1 as f32 + margin,
            ];
        }
        let mut ripple_slots = [[0.0_f32; 4]; desktank_sim::MAX_DEVICES];
        for (slot, &r) in ripple_slots.iter_mut().zip(ripples.iter()) {
            *slot = r;
        }
        [
            self.grid.0 as f32,
            self.grid.1 as f32,
            offset.0,
            offset.1,
            scale,
            surface_row as f32,
            DEPTH_DIM,
            if self.format.is_srgb() { 1.0 } else { 0.0 },
        ]
        .into_iter()
        .chain(backdrop(overlay_water_alpha, oled))
        .chain(hud)
        .chain(card)
        .chain(inspect)
        .chain(cursor)
        .chain(daylight)
        .chain([desktank_sim::daylight::darkness(daylight)])
        .chain(target_info)
        .chain(self.plant_parts)
        .chain(lens)
        .chain([
            f32::from(self.algae.coat_visible),
            f32::from(self.algae.rear_film_visible),
            f32::from(self.algae.front_film_visible && overlay_water_alpha.is_none()),
            f32::from(oled_applies(overlay_water_alpha, oled)),
        ])
        .chain(ruler)
        .chain(Building::uniform(building))
        .chain(ripple_slots.into_iter().flatten())
        .chain(epiphyte_boxes.into_iter().flatten())
        .chain(self.light_dir)
        .chain([
            1.0 / (self.light_texture.width() * lighting::SCALE) as f32,
            1.0 / (self.light_texture.height() * lighting::SCALE) as f32,
        ])
        .chain(self.caustics)
        .chain([0.0; 2])
        .flat_map(f32::to_le_bytes)
        .collect()
    }

    /// Records the draw into `target` (`size` pixels), with the palette at
    /// `palette`, the brush outline at `cursor`, the magnified lens at
    /// `magnifier` and the field overlay `field` if given.
    ///
    /// With a `camera` the tank draws offscreen at `layout`, a post pass
    /// shows that view of it over `target`, and the overlay (palette,
    /// cards, brush outline, lens) draws over that in screen space; without
    /// one the tank and overlay draw straight into `target`, with no
    /// offscreen image. Returns whether light shafts were drawn.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one frame's inputs and passes
    pub fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        layout: Layout,
        camera: Option<ViewRect>,
        cover_pan: bool,
        overlay_water_alpha: Option<f32>,
        surface_row: usize,
        daylight: [f32; 3],
        phase: f32,
        sway_on: bool,
        ripples: &[[f32; 4]],
        surface_ripple_threshold: f32,
        overlay: Overlay,
        oled: bool,
        fx: &LightFx,
        timer: Option<&GpuTimer>,
    ) -> bool {
        let camera = camera.filter(|v| v.is_valid() && size.0 > 0 && size.1 > 0);
        let divisor = if camera.is_some() && gpu.compact_camera {
            (layout.scale / 2).max(1)
        } else {
            1
        };
        let mut source_layout = Layout {
            scale: layout.scale / divisor,
            offset: (
                layout.offset.0 / i64::from(divisor),
                layout.offset.1 / i64::from(divisor),
            ),
            ..layout
        };
        let source_size = if cover_pan && camera.is_some() {
            source_layout = cover_source_layout(
                layout.grid,
                size,
                gpu.compact_camera,
                gpu.device.limits().max_texture_dimension_2d,
            );
            let (w, h) = layout.grid;
            (w * source_layout.scale, h * source_layout.scale)
        } else {
            (size.0.div_ceil(divisor), size.1.div_ceil(divisor))
        };
        self.building = overlay.building;
        self.caustics = [fx.caustics, fx.caustic_phase];
        self.create_building_ground_pipeline(gpu);
        self.create_caustic_pipeline(gpu);
        // With a camera the tank draws without the overlay, which draws in
        // screen space afterwards (the field tint belongs to the tank).
        let tank_overlay = if camera.is_some() {
            Overlay {
                palette: None,
                card: None,
                inspect: None,
                cursor: None,
                magnifier: None,
                ..overlay
            }
        } else {
            overlay
        };
        #[allow(clippy::cast_precision_loss)] // pixels
        let bytes = self.pack_view(
            source_size,
            (source_layout.offset.0 as f32, source_layout.offset.1 as f32),
            source_layout.scale as f32,
            surface_row,
            daylight,
            phase,
            sway_on,
            ripples,
            surface_ripple_threshold,
            tank_overlay,
            [0.0; 4],
            overlay_water_alpha,
            oled,
        );
        if bytes != self.view {
            gpu.queue.write_buffer(&self.view_buffer, 0, &bytes);
            self.view = bytes;
        }

        let lens_layout = overlay.magnifier.and_then(|m| {
            let grid = camera.map_or(layout, |v| v.magnifier_grid(size, &layout, m.cell));
            MagnifierLayout::fit(size, &grid, m, overlay.ui_size)
        });
        if let Some(ml) = lens_layout {
            #[allow(clippy::cast_precision_loss)] // target pixels
            let lens_info = [
                ml.centre.0 as f32,
                ml.centre.1 as f32,
                ml.radius as f32,
                ml.step as f32,
            ];
            #[allow(clippy::cast_precision_loss)] // pixels
            let lens_bytes = self.pack_view(
                size,
                (ml.offset.0 as f32, ml.offset.1 as f32),
                ml.scale as f32,
                surface_row,
                daylight,
                phase,
                sway_on,
                ripples,
                surface_ripple_threshold,
                Overlay {
                    cursor: None,
                    ruler: None,
                    ..overlay
                },
                lens_info,
                overlay_water_alpha,
                oled,
            );
            if lens_bytes != self.lens_view {
                gpu.queue
                    .write_buffer(&self.lens_view_buffer, 0, &lens_bytes);
                self.lens_view = lens_bytes;
            }
        }
        let beam_count = self.upload_beams(gpu, fx, surface_row, daylight);
        let draw = Draw {
            beams: beam_count,
            caustics: fx.caustics > 0.0,
        };
        let front_pass = self.algae.front_film_visible
            && (!front_in_layers(self.format, gpu.split_grid) || overlay_water_alpha.is_some());
        let Some(view) = camera else {
            self.offscreen = None;
            let mut pass = begin_pass(encoder, "tank", target, timer.map(GpuTimer::pass_writes));
            self.draw_view(
                &mut pass,
                &self.bind_group,
                layout.scale,
                front_pass,
                ViewBounds::Within(self.plant_pixels(layout, size)),
                ViewBounds::Within(self.detail_pixels(layout, size)),
                draw,
            );
            if let Some(min_px) = overlay.ruler {
                // Only the edge strips are shaded; the rest of the tank is untouched.
                let strips = ruler::Plan::new(layout.scale, min_px, self.grid).strips(
                    layout.offset,
                    self.grid,
                    layout.scale,
                    size,
                );
                pass.set_pipeline(&self.ruler);
                for (x, y, w, h) in strips.into_iter().flatten() {
                    pass.set_scissor_rect(x, y, w, h);
                    pass.draw(0..3, 0..1);
                }
                pass.set_scissor_rect(0, 0, size.0, size.1);
            }
            if let Some(ml) = lens_layout {
                self.draw_lens(&mut pass, &ml, front_pass, draw);
            }
            return beam_count > 0;
        };

        self.build_camera(gpu, source_size);
        let backdrop = camera_backdrop(self.format, overlay_water_alpha, oled);
        if let Some(camera) = self.camera.as_mut() {
            camera
                .post
                .update(gpu, view, &source_layout, size, source_size, backdrop);
        }
        let Some(image) = self.offscreen.as_ref().map(|o| o.view().clone()) else {
            return false;
        };
        // The tank at its integer layout, into the image.
        {
            let mut pass = begin_pass(
                encoder,
                "tank image",
                &image,
                timer.map(GpuTimer::begin_writes),
            );
            self.draw_view(
                &mut pass,
                &self.bind_group,
                source_layout.scale,
                front_pass,
                ViewBounds::Within(self.plant_pixels(source_layout, source_size)),
                ViewBounds::Within(self.detail_pixels(source_layout, source_size)),
                draw,
            );
        }
        // Where the view puts the grid, for the overlay's brush outline.
        let (sx, sy) = view.pixels_per_cell(size);
        #[allow(clippy::cast_possible_truncation)] // pixels
        let (scale, offset) = (
            sx as f32,
            (
                (-f64::from(view.x) * sx) as f32,
                (-f64::from(view.y) * sy) as f32,
            ),
        );
        let overlay_bytes = self.pack_view(
            size,
            offset,
            scale,
            surface_row,
            daylight,
            phase,
            sway_on,
            ripples,
            surface_ripple_threshold,
            Overlay {
                magnifier: None,
                ..overlay
            },
            [0.0; 4],
            overlay_water_alpha,
            oled,
        );
        if let Some(camera) = self.camera.as_mut()
            && overlay_bytes != camera.overlay_view
        {
            gpu.queue
                .write_buffer(&camera.overlay_view_buffer, 0, &overlay_bytes);
            camera.overlay_view = overlay_bytes;
        }
        let (Some(camera), Some(offscreen)) = (self.camera.as_ref(), self.offscreen.as_ref())
        else {
            return false;
        };
        // The view over the target, then the lens, then the overlay.
        let mut pass = begin_pass(encoder, "camera", target, timer.map(GpuTimer::end_writes));
        pass.set_pipeline(camera.post.pipeline());
        pass.set_bind_group(0, offscreen.bind_group(), &[]);
        pass.draw(0..3, 0..1);
        if let Some(ml) = lens_layout {
            self.draw_lens(&mut pass, &ml, front_pass, draw);
            pass.set_scissor_rect(0, 0, size.0, size.1);
        }
        pass.set_pipeline(&camera.overlay_pipeline);
        pass.set_bind_group(0, &camera.overlay_bind_group, &[]);
        pass.draw(0..3, 0..1);
        beam_count > 0
    }

    /// Writes this frame's shafts, motes and glints and returns how many
    /// instances to draw.
    fn upload_beams(
        &mut self,
        gpu: &Gpu,
        fx: &LightFx,
        surface_row: usize,
        daylight: [f32; 3],
    ) -> u32 {
        if fx.beams.is_none() && fx.glints.is_none() {
            return 0;
        }
        let mut bytes = [0; crate::light_beams::BUFFER_BYTES];
        let mut out = Instances::new(&mut bytes);
        let sunlight = crate::light_beams::daylight(daylight);
        if let Some(frame) = fx.beams {
            frame.instances(self.grid, surface_row, self.light_dir, sunlight, &mut out);
        }
        if let Some(frame) = fx.glints {
            frame.glints(
                self.grid,
                surface_row,
                self.light_dir,
                sunlight,
                &fx.glint_open,
                &mut out,
            );
        }
        let count = out.count();
        if count > 0 {
            let beams = self.beam_gpu.get_or_insert_with(|| {
                BeamGpu::new(
                    &gpu.device,
                    &self.shader,
                    self.format,
                    [&self.view_buffer, &self.lens_view_buffer],
                    [&self.hud, &self.light_texture],
                    &self.light_sampler,
                )
            });
            gpu.queue.write_buffer(
                &beams.instances,
                0,
                &bytes[..count as usize * crate::light_beams::INSTANCE_BYTES],
            );
        }
        count
    }

    /// Makes the split grid's caustics pass the first time its strength is
    /// above zero, on the shared bind layout like the other tank passes. The
    /// one-pass grid blends the caustics into the ground in `fs_main`, under
    /// the plants and the front film, so it needs no pass of its own.
    fn create_caustic_pipeline(&mut self, gpu: &Gpu) {
        if gpu.split_grid && self.caustics[0] > 0.0 && self.caustic_pipeline.is_none() {
            self.caustic_pipeline = Some(create_tank_pipeline(
                &gpu.device,
                &self.pipeline_layout,
                &self.shader,
                self.format,
                "tank fs_caustics",
                "fs_caustics",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                &[],
            ));
        }
    }

    /// Builds the camera's pipelines and uniform on first use, and the
    /// offscreen image for `size` if there isn't one that size.
    fn build_camera(&mut self, gpu: &Gpu, size: (u32, u32)) {
        if self.camera.is_none() {
            let d = &gpu.device;
            let overlay_view_buffer = create_view_buffer(d, "camera overlay view");
            let overlay_bind_group = create_bind_group(
                d,
                &self.bind_layout,
                &overlay_view_buffer,
                self.bound_textures(),
                &self.light_sampler,
            );
            let overlay_pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("camera overlay"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_hud"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
            self.camera = Some(CameraGpu {
                post: Post::new(gpu, self.format),
                overlay_pipeline,
                overlay_view_buffer,
                overlay_bind_group,
                overlay_view: Vec::new(),
            });
        }
        if self.offscreen.as_ref().is_none_or(|o| o.size() != size)
            && let Some(camera) = &self.camera
        {
            self.offscreen = Some(Offscreen::new(gpu, &camera.post, self.format, size));
        }
    }

    /// Frees the offscreen image (the camera was cleared). Its pipelines
    /// stay for the next camera.
    pub fn release_camera(&mut self) {
        self.offscreen = None;
    }

    /// The textures every bind group binds, in binding order from 1.
    fn bound_textures(&self) -> [&wgpu::Texture; 15] {
        [
            &self.cells,
            &self.palette,
            &self.hud,
            &self.fields,
            &self.atlas_texture,
            &self.plants,
            &self.species,
            &self.bands,
            &self.flow,
            &self.algae.coat,
            &self.algae.glass,
            &self.algae.look_atlas,
            &self.ornaments,
            &self.ornament_art,
            &self.light_texture,
        ]
    }

    /// Draws the magnified lens and its frame, scissored to where they are.
    fn draw_lens(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        ml: &MagnifierLayout,
        front_pass: bool,
        draw: Draw,
    ) {
        pass.set_scissor_rect(
            ml.lens_origin.0,
            ml.lens_origin.1,
            ml.lens_size.0,
            ml.lens_size.1,
        );
        self.draw_view(
            pass,
            &self.lens_bind_group,
            ml.scale,
            front_pass,
            ViewBounds::Everywhere,
            ViewBounds::Everywhere,
            draw,
        );
        if ml.frame_size.0 > 0 && ml.frame_size.1 > 0 {
            pass.set_scissor_rect(
                ml.frame_origin.0,
                ml.frame_origin.1,
                ml.frame_size.0,
                ml.frame_size.1,
            );
            pass.set_pipeline(&self.lens_frame);
            pass.draw(0..3, 0..1);
        }
    }

    /// The pixels the plants cover in a view at `layout` into a target of
    /// `size`, with a margin for leaves swaying out of their cells; none if
    /// there are no plants (or none on screen).
    fn plant_pixels(&self, layout: Layout, size: (u32, u32)) -> Option<ViewPixels> {
        area_pixels(self.plant_area?, layout, size, PLANT_MARGIN)
    }

    fn detail_pixels(&self, layout: Layout, size: (u32, u32)) -> Option<ViewPixels> {
        // A plant texel can show its neighbour's ground, one cell away.
        area_pixels(self.ground_detail_bounds.as_ref()?.area?, layout, size, 1)
    }

    /// Draws the grid and creature sprites with `bind_group`.
    #[allow(clippy::too_many_arguments)] // one view's target, bounds and shafts
    fn draw_view(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        bind_group: &wgpu::BindGroup,
        scale: u32,
        front_pass: bool,
        plants: ViewBounds,
        details: ViewBounds,
        draw: Draw,
    ) {
        let pipelines = &self.pipelines;
        pass.set_bind_group(0, bind_group, &[]);
        for (i, p) in pipelines.grid.iter().enumerate() {
            // The split grid's plant passes (after the ground) draw nothing
            // but over plant cells: skip them with no plants, and shade only
            // the rectangle round the plants.
            let plant_pass = i > 0;
            let scissor = match (plant_pass, plants) {
                (true, ViewBounds::Within(None)) => continue,
                (true, ViewBounds::Within(Some(r))) => Some(r),
                _ => None,
            };
            if let Some(r) = scissor {
                pass.set_scissor_rect(r.x, r.y, r.w, r.h);
            }
            pass.set_pipeline(p);
            pass.draw(0..3, 0..1);
            if let Some(r) = scissor {
                pass.set_scissor_rect(0, 0, r.target.0, r.target.1);
            }
            if i == 0 {
                if let Some(detail) = &pipelines.ground_detail
                    && scale >= 2
                {
                    let has_detail = self
                        .ground_detail_bounds
                        .as_ref()
                        .is_some_and(|b| b.area.is_some());
                    details.draw(pass, detail, has_detail);
                }
                if let Some(building) = &pipelines.building_ground
                    && self.building.is_some()
                {
                    pass.set_pipeline(building);
                    pass.draw(0..3, 0..1);
                }
                if let Some(film) = &pipelines.ground_film
                    && (self.algae.coat_visible || self.algae.rear_film_visible)
                {
                    pass.set_pipeline(film);
                    pass.draw(0..3, 0..1);
                }
                if draw.caustics
                    && let Some(caustics) = &self.caustic_pipeline
                {
                    pass.set_pipeline(caustics);
                    pass.draw(0..3, 0..1);
                }
            }
        }
        for p in [
            pipelines.carpets.as_ref().filter(|_| self.has_carpets),
            pipelines
                .epiphytes
                .as_ref()
                .filter(|_| scale >= 2 && !self.epiphyte_areas.is_empty()),
        ]
        .into_iter()
        .flatten()
        {
            plants.draw(pass, p, true);
        }
        if self.sprite_count > 0 {
            pass.set_vertex_buffer(0, self.instances.slice(..));
            let epiphytes = pipelines
                .epiphyte_sprites
                .iter()
                .filter(|_| scale >= 2 && !self.epiphyte_areas.is_empty());
            let carpets = pipelines.carpet_sprites.iter().filter(|_| self.has_carpets);
            let ornament_ghost = pipelines
                .ornament_ghost
                .iter()
                .filter(|_| self.ornament_ghost.is_some());
            for p in pipelines
                .sprites
                .iter()
                .chain(carpets)
                .chain(epiphytes)
                .chain(ornament_ghost)
            {
                pass.set_pipeline(p);
                pass.draw(0..6, 0..self.sprite_count);
            }
        }
        if front_pass {
            pass.set_pipeline(&self.front_film);
            pass.draw(0..3, 0..1);
        }
        if draw.beams > 0
            && let Some(beams) = &self.beam_gpu
        {
            beams.draw(pass, draw.beams, matches!(plants, ViewBounds::Everywhere));
            pass.set_bind_group(0, bind_group, &[]);
        }
    }
}

/// What the frame's additive light effects draw: how many shaft, mote and
/// glint instances, and whether the caustics pass runs.
#[derive(Clone, Copy, Debug)]
struct Draw {
    beams: u32,
    caustics: bool,
}

/// One frame's render-only light effects, all zero or `None` when nothing
/// shows. Built by the tank, which owns the schedules and the gates.
#[derive(Clone, Debug, Default)]
pub(crate) struct LightFx {
    pub(crate) beams: Option<BeamFrame>,
    pub(crate) glints: Option<BeamFrame>,
    /// Per column, whether the surface cell is open water for a glint.
    pub(crate) glint_open: Vec<bool>,
    /// Caustic strength, 0 to 1, and the pattern's phase in steps.
    pub(crate) caustics: f32,
    pub(crate) caustic_phase: f32,
}

/// Cells round the plants that the plant passes still shade: a swaying
/// leaf moves out of its cell, and a plant's cells all lie within its bounds.
const PLANT_MARGIN: usize = 4;

fn area_pixels(area: Rect, layout: Layout, size: (u32, u32), margin: usize) -> Option<ViewPixels> {
    let scale = i64::from(layout.scale);
    let to_px = |cell: usize, origin: i64, limit: u32| {
        let cell = i64::try_from(cell).unwrap_or(i64::MAX / 4);
        (origin + cell * scale).clamp(0, i64::from(limit))
    };
    let (x0, y0) = (
        to_px(area.x0.saturating_sub(margin), layout.offset.0, size.0),
        to_px(area.y0.saturating_sub(margin), layout.offset.1, size.1),
    );
    let (x1, y1) = (
        to_px(area.x1 + margin, layout.offset.0, size.0),
        to_px(area.y1 + margin, layout.offset.1, size.1),
    );
    (x1 > x0 && y1 > y0).then(|| ViewPixels {
        x: u32::try_from(x0).unwrap_or(0),
        y: u32::try_from(y0).unwrap_or(0),
        w: u32::try_from(x1 - x0).unwrap_or(0),
        h: u32::try_from(y1 - y0).unwrap_or(0),
        target: size,
    })
}

/// Per-cell coverage and per-row bounds for the split terrain detail draw.
#[derive(Debug)]
struct DetailBounds {
    width: usize,
    coverage: Vec<bool>,
    rows: Vec<Rect>,
    area: Option<Rect>,
    changed: bool,
}

impl DetailBounds {
    fn new((width, height): (u32, u32)) -> Self {
        let (width, height) = (width as usize, height as usize);
        Self {
            width,
            coverage: vec![false; width * height],
            rows: vec![Rect::EMPTY; height],
            area: None,
            changed: false,
        }
    }

    /// Mirrors the material selected by `visual_ground_texel`, including
    /// gravel projected across a buried rigid run by the band packer.
    fn update(&mut self, cells: &[Cell], area: Rect, bands: &[u8], detail: &[bool; palette::SIDE]) {
        let span = area.x1 - area.x0;
        for (y, packed) in (area.y0..area.y1).zip(bands.chunks_exact(span * grid::TEXEL_BYTES)) {
            let start = y * self.width;
            let source = &cells[start + area.x0..start + area.x1];
            let row = &mut self.coverage[start..start + self.width];
            let mut changed = false;
            for ((visible, c), band) in row[area.x0..area.x1]
                .iter_mut()
                .zip(source)
                .zip(packed.as_chunks::<{ grid::TEXEL_BYTES }>().0)
            {
                let material = if band[3] == 0 { c.material.0 } else { band[1] };
                let show = detail[usize::from(material)];
                changed |= *visible != show;
                *visible = show;
            }
            if changed {
                self.changed = true;
                self.rows[y] = row.iter().position(|&v| v).map_or(Rect::EMPTY, |x0| Rect {
                    x0,
                    y0: y,
                    x1: row.iter().rposition(|&v| v).map_or(x0, |x| x + 1),
                    y1: y + 1,
                });
            }
        }
    }

    fn finish(&mut self) {
        if self.changed {
            self.area = self
                .rows
                .iter()
                .copied()
                .filter(|r| !r.is_empty())
                .reduce(Rect::union);
            self.changed = false;
        }
    }
}

/// A pixel rectangle in a target of `target` pixels.
#[derive(Clone, Copy, Debug)]
struct ViewPixels {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    target: (u32, u32),
}

/// Where the split grid's plant passes draw.
#[derive(Clone, Copy, Debug)]
enum ViewBounds {
    /// Over the whole view (the lens, whose layout differs from the tank's).
    Everywhere,
    /// Within the plants' rectangle, or not at all with no plants.
    Within(Option<ViewPixels>),
}

impl ViewBounds {
    fn draw(self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline, visible: bool) {
        let clip = match self {
            Self::Within(Some(rect)) => Some(rect),
            Self::Everywhere if visible => None,
            _ => return,
        };
        if let Some(r) = clip {
            pass.set_scissor_rect(r.x, r.y, r.w, r.h);
        }
        pass.set_pipeline(pipeline);
        pass.draw(0..3, 0..1);
        if let Some(r) = clip {
            pass.set_scissor_rect(0, 0, r.target.0, r.target.1);
        }
    }
}

#[derive(Debug)]
struct AlgaeTextures {
    coat: wgpu::Texture,
    glass: wgpu::Texture,
    /// Baked spot and slime patterns and variety colours (`algae.rs`).
    look_atlas: wgpu::Texture,
    coat_version: Option<u64>,
    glass_version: Option<u64>,
    coat_visible: bool,
    rear_film_visible: bool,
    front_film_visible: bool,
}

impl AlgaeTextures {
    fn new(gpu: &Gpu, grid: (u32, u32), fields: (u32, u32), world: &World) -> Self {
        let d = &gpu.device;
        let [coat, glass] = Self::textures(d, grid, fields);
        let look_atlas = create_grid_texture(
            d,
            "algae looks",
            algae::SIZE,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let rect = desktank_sim::Rect {
            x0: 0,
            y0: 0,
            x1: 2 * algae::TILE as usize,
            y1: algae::TILE as usize,
        };
        write_rect(gpu, &look_atlas, rect, &algae::bake_patterns(), 4);
        let mut textures = Self {
            coat,
            glass,
            look_atlas,
            coat_version: None,
            glass_version: None,
            coat_visible: false,
            rear_film_visible: false,
            front_film_visible: false,
        };
        textures.set_looks(gpu, world);
        textures
    }

    /// Uploads `world`'s variety looks into the atlas's colour columns.
    fn set_looks(&mut self, gpu: &Gpu, world: &World) {
        let x0 = 2 * algae::TILE as usize;
        let rect = desktank_sim::Rect {
            x0,
            y0: 0,
            x1: x0 + 2,
            y1: algae::VARIETIES,
        };
        let colours = algae::colours(world.algae_looks());
        write_rect(gpu, &self.look_atlas, rect, &colours, 4);
    }

    fn textures(d: &wgpu::Device, grid: (u32, u32), fields: (u32, u32)) -> [wgpu::Texture; 2] {
        [
            create_grid_texture(d, "algae coat", grid, wgpu::TextureFormat::R8Unorm),
            create_grid_texture(d, "glass film", fields, wgpu::TextureFormat::Rgba8Unorm),
        ]
    }

    fn upload(&mut self, gpu: &Gpu, world: &World, scratch: &mut Vec<u8>) {
        let version = world.coat_version();
        if self.coat_version != Some(version) {
            self.coat_version = Some(version);
            self.coat_visible = world.coated_cells() != 0;
            if self.coat_visible {
                let rect = desktank_sim::Rect {
                    x0: 0,
                    y0: 0,
                    x1: world.width(),
                    y1: world.height(),
                };
                write_rect(gpu, &self.coat, rect, world.coat(), 1);
            }
        }
        let version = world.glass_version();
        if self.glass_version == Some(version) {
            return;
        }
        self.glass_version = Some(version);
        let front = world.front_glass_algae();
        let back = world.back_glass_algae();
        let sides = world.side_glass_algae();
        self.front_film_visible = front.iter().any(|&v| v != 0);
        self.rear_film_visible =
            back.iter().any(|&v| v != 0) || sides.iter().any(|&row| row != [0; 2]);
        // Empty layers are ignored by the shader, so stale texels may stay.
        if self.front_film_visible || self.rear_film_visible {
            let width = world.field(FieldKind::Light).width();
            scratch.clear();
            for ((front, back), &[left, right]) in front
                .chunks_exact(width)
                .zip(back.chunks_exact(width))
                .zip(sides)
            {
                for (&front, &back) in front.iter().zip(back) {
                    scratch.extend([front, back, left, right]);
                }
            }
            let rect = desktank_sim::Rect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: sides.len(),
            };
            write_rect(gpu, &self.glass, rect, scratch, 4);
        }
    }
}

/// A pass over `target`, cleared (every pixel is written, so there is
/// nothing to load).
fn begin_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'static> {
    encoder
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes,
            occlusion_query_set: None,
            multiview_mask: None,
        })
        .forget_lifetime()
}

/// What the camera's post pass shows outside the tank's image, as the
/// target holds it (linear for an sRGB target) and premultiplied: the
/// letterbox colour (black in OLED mode), or nothing in overlay mode, where the letterbox is
/// clear.
fn camera_backdrop(
    format: wgpu::TextureFormat,
    overlay_water_alpha: Option<f32>,
    oled: bool,
) -> [f32; 4] {
    if overlay_water_alpha.is_some() {
        return [0.0; 4];
    }
    let [r, g, b, _] = backdrop(None, oled);
    let [r, g, b] = [r, g, b].map(|c| {
        if format.is_srgb() {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        } else {
            c
        }
    });
    [r, g, b, 1.0]
}

fn create_view_buffer(d: &wgpu::Device, label: &str) -> wgpu::Buffer {
    d.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: VIEW_BYTES,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Writes `texels` (`r`'s cells, row by row, `bytes` each) into `texture`
/// at `r`.
fn write_rect(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    r: desktank_sim::Rect,
    texels: &[u8],
    bytes: usize,
) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: side(r.x0),
                y: side(r.y0),
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        texels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(side((r.x1 - r.x0) * bytes)),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width: side(r.x1 - r.x0),
            height: side(r.y1 - r.y0),
            depth_or_array_layers: 1,
        },
    );
}

/// A texture of one texel per grid cell, written by [`write_rect`].
fn create_grid_texture(
    d: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn create_ornament_art(
    gpu: &Gpu,
    world: &World,
) -> (wgpu::Texture, wgpu::Texture, [bool; palette::SIDE]) {
    let d = &gpu.device;
    let baked = ornaments::bake(world, d.limits().max_texture_dimension_2d as usize);
    let art_height = baked.art.len() / ornaments::WIDTH;
    let write = |texture, height, bytes: &[u8], texel_bytes| {
        write_rect(
            gpu,
            texture,
            desktank_sim::Rect {
                x0: 0,
                y0: 0,
                x1: ornaments::WIDTH,
                y1: height,
            },
            bytes,
            texel_bytes,
        );
    };
    let info = create_grid_texture(
        d,
        "ornament poses and index",
        (side(ornaments::WIDTH), side(ornaments::INFO_ROWS)),
        wgpu::TextureFormat::Rgba32Float,
    );
    write(
        &info,
        ornaments::INFO_ROWS,
        &ornaments::info_bytes(&baked.info),
        ornaments::INFO_TEXEL_BYTES,
    );
    let art = create_grid_texture(
        d,
        "ornament art",
        (side(ornaments::WIDTH), side(art_height)),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    write(
        &art,
        art_height,
        &ornaments::art_bytes(&baked.art),
        ornaments::ART_TEXEL_BYTES,
    );
    let materials = std::array::from_fn(|id| ornaments::has_image(&baked.info, id));
    (info, art, materials)
}

/// The palette texture for `world`'s materials, sRGB-encoded.
fn create_palette(gpu: &Gpu, world: &World) -> wgpu::Texture {
    let d = &gpu.device;
    // The palette holds sRGB-encoded values, read raw: the shader shades in
    // encoded space and encodes for sRGB targets itself, so every target
    // format (WebGL2's sRGB canvas, the Rgba8Unorm captures) gets the same
    // pixels.
    let palette_format = wgpu::TextureFormat::Rgba8Unorm;
    let side = side(palette::SIDE);
    let palette_size = wgpu::Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 1,
    };
    let palette = d.create_texture(&wgpu::TextureDescriptor {
        label: Some("palette"),
        size: palette_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: palette_format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        palette.as_image_copy(),
        &palette::build(world.materials()),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(side * 4),
            rows_per_image: None,
        },
        palette_size,
    );
    palette
}

/// The per-plant tint texture, filled from `tints` (untinted at first).
fn create_plants(gpu: &Gpu, tints: &PlantTints) -> wgpu::Texture {
    let n = side(plants::SIDE);
    let size = wgpu::Extent3d {
        width: n,
        height: n,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("plants"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        texture.as_image_copy(),
        tints.image(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(n * 4),
            rows_per_image: None,
        },
        size,
    );
    texture
}

/// The species texture (T6d): ramps, shapes and sizes per species id.
fn create_species(gpu: &Gpu, world: &World) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: side(plants::SPECIES_WIDTH),
        height: side(plants::SIDE),
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("plant species"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // sRGB-encoded, read raw like the palette.
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &plants::species_image(world.plant_species()),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(side(plants::SPECIES_WIDTH * 4)),
            rows_per_image: None,
        },
        size,
    );
    texture
}

/// How much of a field row's sway lean carries up to the row above.
const LEAN_CARRY: f32 = 0.8;

/// Per field cell (row-major, `width` across), how far swaying plants lean
/// downstream there, in -1..=1 of the full lean (`tank.wgsl` `sway_dx`).
/// A plant is pushed by the horizontal current along its height, so the
/// lean builds up from the floor through each field row's current
/// (normalized by `speed`) and fades slowly above it: tops above a jet stay
/// bent rather than springing back.
fn sway_lean(current: &[[f32; 2]], width: usize, speed: f32) -> Vec<f32> {
    let mut lean = vec![0.0; current.len()];
    if width == 0 || speed <= 0.0 {
        return lean;
    }
    let height = current.len() / width;
    for x in 0..width {
        let mut acc = 0.0_f32;
        for y in (0..height).rev() {
            let i = y * width + x;
            acc = (acc * LEAN_CARRY + current[i][0] / speed).clamp(-1.0, 1.0);
            lean[i] = acc;
        }
    }
    lean
}

/// The field-overlay textures: RGBA per field cell (`fields`) and RGBA per
/// field cell (`flow`: 2D current vector and sway lean, see [`sway_lean`]).
fn create_fields(d: &wgpu::Device, world: &World) -> (wgpu::Texture, wgpu::Texture, (u32, u32)) {
    let field = world.field(FieldKind::Nutrient);
    let size = (side(field.width()), side(field.height()));
    let extent = wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: 1,
    };
    let texture = d.create_texture(&wgpu::TextureDescriptor {
        label: Some("fields"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let flow = d.create_texture(&wgpu::TextureDescriptor {
        label: Some("flow"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    (texture, flow, size)
}

/// The shared view, fifteen textures and one filtering sampler.
fn create_bind_layout(d: &wgpu::Device) -> wgpu::BindGroupLayout {
    let texture_entry = |binding, filterable| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("tank"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                // The sprite vertex shader places quads with the view.
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(VIEW_BYTES),
                },
                count: None,
            },
            texture_entry(1, false),
            texture_entry(2, false),
            texture_entry(3, false),
            texture_entry(4, false),
            texture_entry(5, false),
            texture_entry(6, false),
            texture_entry(7, false),
            texture_entry(8, false),
            texture_entry(9, false),
            texture_entry(10, false),
            texture_entry(11, false),
            texture_entry(12, false),
            texture_entry(13, false),
            texture_entry(14, false),
            texture_entry(15, true),
            wgpu::BindGroupLayoutEntry {
                binding: 16,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

/// The view at 0, textures at 1–15, and the lightmap sampler at 16.
fn create_bind_group(
    d: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::Buffer,
    textures: [&wgpu::Texture; 15],
    light_sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let views = textures.map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()));
    let mut entries = vec![wgpu::BindGroupEntry {
        binding: 0,
        resource: view.as_entire_binding(),
    }];
    for (binding, v) in (1..).zip(&views) {
        entries.push(wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(v),
        });
    }
    entries.push(wgpu::BindGroupEntry {
        binding: 16,
        resource: wgpu::BindingResource::Sampler(light_sampler),
    });
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tank"),
        layout,
        entries: &entries,
    })
}

/// The sprite atlas texture, filled from `atlas`.
fn create_atlas(gpu: &Gpu, atlas: &Atlas) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: atlas.size.0,
        height: atlas.size.1,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("atlas"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // sRGB-encoded, read raw like the palette.
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // In strips, each staged on its own: one big upload faults the Android
    // emulator's mapped staging buffer (docs/notes/android.md).
    let row_bytes = atlas.size.0 as usize * 4;
    for (y0, rows) in upload_strips(atlas.size.1, atlas.size.0 * 4) {
        let start = y0 as usize * row_bytes;
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: y0, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &atlas.image[start..start + rows as usize * row_bytes],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(atlas.size.0 * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: atlas.size.0,
                height: rows,
                depth_or_array_layers: 1,
            },
        );
    }
    texture
}

/// The most bytes one texture upload stages (docs/notes/android.md).
const UPLOAD_BYTES: u32 = 512 * 1024;

/// `(first row, rows)` strips of a `height`-row texture, `row_bytes` a
/// row, each within [`UPLOAD_BYTES`].
fn upload_strips(height: u32, row_bytes: u32) -> impl Iterator<Item = (u32, u32)> {
    let step = (UPLOAD_BYTES / row_bytes.max(1)).max(1);
    (0..height)
        .step_by(step as usize)
        .map(move |y0| (y0, step.min(height - y0)))
}

/// The HUD texture: the palette strip (top), the species card and the
/// inspect card (below), each sized for the largest.
fn create_hud(d: &wgpu::Device) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor {
        label: Some("hud"),
        size: wgpu::Extent3d {
            width: card::HUD_TEXTURE.0,
            height: card::HUD_TEXTURE.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // sRGB-encoded, read raw like the palette.
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// The grid and sprite pipelines, drawn in order: full-screen triangles
/// for the grid, then the instanced sprites.
#[derive(Debug)]
struct Pipelines {
    grid: Vec<wgpu::RenderPipeline>,
    /// The split grid's detailed hardscape and gravel, drawn over what
    /// `fs_ground` leaves of them (it discards those texels) and before the algae and
    /// plants, only at scale 2 and up and while a cell holds one.
    ground_detail: Option<wgpu::RenderPipeline>,
    /// The split grid's algae over the ground (`fs_ground_film`), drawn after `fs_ground`
    /// only while a coat or a rear or side film shows.
    ground_film: Option<wgpu::RenderPipeline>,
    /// The split grid's advanced building over the ground
    /// (`fs_building_ground`: the water showing through terrain in
    /// front of the active band), drawn after `fs_ground` and the stone
    /// varieties while building is on; made the first time it is.
    building_ground: Option<wgpu::RenderPipeline>,
    sprites: Vec<wgpu::RenderPipeline>,
    /// The split grid's epiphyte blades (`fs_epiphytes`), drawn over the
    /// plant passes, and their occlusion of sprites; each is created on
    /// first use.
    epiphytes: Option<wgpu::RenderPipeline>,
    epiphyte_sprites: Option<wgpu::RenderPipeline>,
    /// The split grid's carpet blades and pads (`fs_carpets`) and the
    /// sprites over them (`fs_sprite_carpets`), made when a tank first has
    /// a carpet.
    carpets: Option<wgpu::RenderPipeline>,
    carpet_sprites: Option<wgpu::RenderPipeline>,
    /// The split grid's ornament placement ghost with its art
    /// (`fs_sprite_ornament_ghost`), made when a ghost is first set.
    ornament_ghost: Option<wgpu::RenderPipeline>,
}

/// `fs_ground_film` blends the algae's colour and keeps the ground's alpha.
const FILM_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendState::ALPHA_BLENDING.color,
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// The grid's fragment entry points: `fs_main`, or with the split grid
/// `fs_ground` and then the plant passes, which blend over it (`fs_ground_detail`
/// and `fs_ground_film` draw between them while they have something to draw).
const GRID_ENTRIES: &[&str] = &["fs_main"];
const SPLIT_GRID_ENTRIES: &[&str] = &["fs_ground", "fs_stems", "fs_leaves"];
/// The sprites' fragment entry points likewise; the split ones each draw
/// the pixels over one kind of plant part.
const SPRITE_ENTRIES: &[&str] = &["fs_sprite"];
const SPLIT_SPRITE_ENTRIES: &[&str] = &["fs_sprite_leaves", "fs_sprite_stems"];
/// `boxes` merged until at most `limit` remain, each time joining the pair
/// whose bounding box adds the fewest cells.
fn merge_boxes(mut boxes: Vec<desktank_sim::Rect>, limit: usize) -> Vec<desktank_sim::Rect> {
    while boxes.len() > limit.max(1) {
        let mut best = (usize::MAX, 0, 1);
        for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                let join = boxes[i].union(boxes[j]).area();
                let cost = join.saturating_sub(boxes[i].area() + boxes[j].area());
                if cost < best.0 {
                    best = (cost, i, j);
                }
            }
        }
        let (_, i, j) = best;
        let other = boxes.swap_remove(j);
        boxes[i] = boxes[i].union(other);
    }
    boxes
}

/// Grid passes use a full-screen triangle, sprite passes instanced quads.
#[allow(clippy::too_many_arguments)] // the pipeline's shared state and entry point
fn create_tank_pipeline(
    d: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    label: &str,
    entry: &str,
    blend: Option<wgpu::BlendState>,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    // Per instance: top-left cell, size, atlas origin, mirror and turn,
    // frame size, look and fine atlas origin (vec2 each), then depth and
    // the night glow and pitch rotation with upright body size (vec4s), and
    // the band for advanced building.
    let attributes = wgpu::vertex_attr_array![
        0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2,
        4 => Float32x2, 5 => Float32x2, 6 => Float32x2, 7 => Float32,
        8 => Float32x4, 9 => Float32x4, 10 => Float32, 11 => Float32x4
    ];
    let instances = [Some(wgpu::VertexBufferLayout {
        array_stride: INSTANCE_BYTES,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &attributes,
    })];
    let sprite = entry.starts_with("fs_sprite");
    d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if sprite { "vs_sprite" } else { "vs_main" }),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: if sprite { &instances } else { &[] },
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The grid and sprite pipelines, plus the lens frame, front film and ruler
/// pipelines, drawing into `format`, one pass each or split ([`Gpu::split_grid`]),
/// and the shader and layout they were built from.
fn create_pipelines(
    gpu: &Gpu,
    bind_layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> (
    Pipelines,
    [wgpu::RenderPipeline; 3],
    wgpu::ShaderModule,
    wgpu::PipelineLayout,
) {
    let d = &gpu.device;
    let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tank"),
        source: wgpu::ShaderSource::Wgsl(include_str!("tank.wgsl").into()),
    });
    let pipeline_layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tank"),
        bind_group_layouts: &[Some(bind_layout)],
        immediate_size: 0,
    });
    let pipeline = |label: &str, entry: &str, blend, constants: &[(&str, f64)]| {
        create_tank_pipeline(
            d,
            &pipeline_layout,
            &shader,
            format,
            label,
            entry,
            blend,
            constants,
        )
    };
    let (grid_entries, sprite_entries) = if gpu.split_grid {
        (SPLIT_GRID_ENTRIES, SPLIT_SPRITE_ENTRIES)
    } else {
        (GRID_ENTRIES, SPRITE_ENTRIES)
    };
    let constants = [(
        "FRONT_IN_LAYERS",
        f64::from(front_in_layers(format, gpu.split_grid)),
    )];
    let pipelines = Pipelines {
        grid: grid_entries
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let blend = (i > 0).then_some(wgpu::BlendState::ALPHA_BLENDING);
                pipeline(&format!("tank {entry}"), entry, blend, &constants)
            })
            .collect(),
        ground_detail: gpu
            .split_grid
            .then(|| pipeline("tank fs_ground_detail", "fs_ground_detail", None, &[])),
        ground_film: gpu.split_grid.then(|| {
            pipeline(
                "tank fs_ground_film",
                "fs_ground_film",
                Some(FILM_BLEND),
                &constants,
            )
        }),
        building_ground: None,
        sprites: sprite_entries
            .iter()
            .map(|entry| {
                // Sprites blend only a glow's halo (alpha below 1); every
                // other sprite fragment is opaque or discarded.
                let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
                pipeline(&format!("sprites {entry}"), entry, blend, &constants)
            })
            .collect(),
        epiphytes: None,
        epiphyte_sprites: None,
        carpets: None,
        carpet_sprites: None,
        ornament_ghost: None,
    };
    let lens_frame = pipeline(
        "lens frame",
        "fs_lens_frame",
        Some(wgpu::BlendState::ALPHA_BLENDING),
        &[],
    );
    let front_film = pipeline(
        "front glass film",
        "fs_front_film",
        Some(wgpu::BlendState::ALPHA_BLENDING),
        &[],
    );
    let ruler = pipeline(
        "ruler",
        "fs_ruler",
        Some(wgpu::BlendState::ALPHA_BLENDING),
        &[],
    );
    (
        pipelines,
        [lens_frame, front_film, ruler],
        shader,
        pipeline_layout,
    )
}

/// Whether the grid and sprites apply the front film before encoding into
/// an sRGB `format` (see `FRONT_IN_LAYERS` in `tank.wgsl`). The split grid
/// has no room for it in `fs_ground`, so it draws the film's own pass.
fn front_in_layers(format: wgpu::TextureFormat, split_grid: bool) -> bool {
    format.is_srgb() && !split_grid
}

/// Whether OLED mode (true black water, air and letterbox) takes effect: only
/// on opaque tanks, never on the translucent click-through overlay.
fn oled_applies(overlay_water_alpha: Option<f32>, oled: bool) -> bool {
    oled && overlay_water_alpha.is_none()
}

/// The sRGB-encoded backdrop (black in OLED mode) and the overlay water
/// opacity (-1 for opaque mode).
fn backdrop(overlay_water_alpha: Option<f32>, oled: bool) -> [f32; 4] {
    let [r, g, b] = if oled_applies(overlay_water_alpha, oled) {
        [0.0; 3]
    } else {
        BACKDROP.map(|c| f32::from(c) / 255.0)
    };
    [r, g, b, overlay_water_alpha.unwrap_or(-1.0)]
}

/// A grid or texture side as `u32`. Sides are at most
/// [`desktank_sim::MAX_SIDE`], so this never saturates in practice.
fn side(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::{
        DetailBounds, Layout, UPLOAD_BYTES, cover_source_layout, merge_boxes, upload_strips,
    };
    use crate::{grid, palette};
    use desktank_sim::{Brush, MaterialTable, Rect, World, WorldConfig};

    /// The ground detail draw is limited to the gravel and the wood, and
    /// shrinks again once they are gone.
    #[test]
    fn detail_bounds_follow_the_cells_that_use_the_detail_draw() {
        let mut world = World::new(
            WorldConfig {
                width: 64,
                height: 48,
                seed: 1,
                water_level: 1.0,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let details = palette::ground_details(world.materials());
        let [sand, gravel] = ["sand", "gravel"].map(|name| world.materials().id(name).unwrap());
        let full = Rect {
            x0: 0,
            y0: 0,
            x1: 64,
            y1: 48,
        };
        let mut bounds = DetailBounds::new((64, 48));
        let (mut depths, mut packed) = (Vec::new(), Vec::new());
        let mut update = |world: &World, r: Rect| {
            grid::pack_bands(world, r, &mut depths, &mut packed);
            bounds.update(world.cells(), r, &packed, &details);
            bounds.finish();
            bounds.area
        };
        let rect = |x0, y0, x1, y1| Rect { x0, y0, x1, y1 };
        world
            .fill_rect(rect(0, 40, 64, 48), sand, Brush::Replace)
            .unwrap();
        assert_eq!(update(&world, full), None, "sand needs no detail");
        let patch = rect(20, 42, 30, 45);
        world.fill_rect(patch, gravel, Brush::Replace).unwrap();
        assert_eq!(update(&world, patch), Some(patch));
        let more = rect(40, 46, 44, 48);
        world.fill_rect(more, gravel, Brush::Replace).unwrap();
        assert_eq!(update(&world, more), Some(rect(20, 42, 44, 48)));
        world.fill_rect(patch, sand, Brush::Replace).unwrap();
        assert_eq!(update(&world, patch), Some(more));
        world.fill_rect(more, sand, Brush::Replace).unwrap();
        assert_eq!(update(&world, more), None);
    }

    /// The atlas uploads in strips that cover it once, each within the
    /// staging budget that the Android emulator survives.
    #[test]
    fn atlas_strips_cover_every_row_within_the_upload_budget() {
        for height in [1, 255, 256, 257, 1978, 2048] {
            let strips: Vec<_> = upload_strips(height, 512 * 4).collect();
            let mut next = 0;
            for &(y0, rows) in &strips {
                assert_eq!(y0, next);
                assert!(rows > 0 && rows * 512 * 4 <= UPLOAD_BYTES);
                next = y0 + rows;
            }
            assert_eq!(next, height, "{strips:?}");
        }
    }

    #[test]
    fn cover_source_keeps_sprite_texels_and_respects_the_texture_limit() {
        let grid = (180, 400);
        let target = (2400, 1080);
        assert_eq!(cover_source_layout(grid, target, false, 8192).scale, 6);
        assert_eq!(cover_source_layout(grid, target, true, 8192).scale, 2);
        assert_eq!(cover_source_layout(grid, target, false, 2000).scale, 4);
        assert_eq!(cover_source_layout(grid, target, false, 512).scale, 1);

        let grid = (540, 1200); // A tall tank saved by the old grid rule.
        assert_eq!(Layout::fit(grid, target).scale, 1);
        assert_eq!(cover_source_layout(grid, target, false, 8192).scale, 2);
        assert_eq!(cover_source_layout(grid, target, true, 8192).scale, 2);
    }

    #[test]
    fn epiphyte_boxes_merge_the_closest_pairs_first() {
        let r = |x0, x1| Rect {
            x0,
            y0: 0,
            x1,
            y1: 10,
        };
        let boxes = vec![r(0, 10), r(100, 110), r(12, 20), r(300, 310), r(105, 115)];
        let merged = merge_boxes(boxes.clone(), 3);
        assert_eq!(merged.len(), 3);
        assert!(merged.contains(&r(0, 20)) && merged.contains(&r(100, 115)));
        assert_eq!(merge_boxes(boxes.clone(), 8), boxes);
        assert_eq!(merge_boxes(boxes, 1), vec![r(0, 310)]);
    }

    #[test]
    fn building_packs_the_active_band_and_front_opacity() {
        use super::{Building, FrontBands, GHOST_OPACITY};
        // Off: band + 1 is 0, so nothing is in front of it.
        assert_eq!(Building::uniform(None), [0.0; 4]);
        let ghost = Building::uniform(Some(Building {
            band: 3,
            front: FrontBands::Ghost,
        }));
        assert_eq!(ghost, [4.0, GHOST_OPACITY, 0.0, 0.0]);
        let hide = Building::uniform(Some(Building {
            band: 0,
            front: FrontBands::Hide,
        }));
        assert_eq!(hide, [1.0, 0.0, 0.0, 0.0]);
        // Past the back band counts as the back band.
        let back = Building::uniform(Some(Building {
            band: 250,
            front: FrontBands::Ghost,
        }));
        assert_eq!(back[0], f32::from(desktank_sim::DEPTH_BANDS));
    }

    #[test]
    fn oled_mode_blacks_the_backdrop_only_on_opaque_tanks() {
        assert_eq!(super::backdrop(None, true), [0.0, 0.0, 0.0, -1.0]);
        let normal = super::backdrop(None, false);
        assert!(normal[..3].iter().any(|&c| c > 0.0), "{normal:?}");
        // The translucent overlay ignores OLED mode.
        assert_eq!(super::backdrop(Some(0.5), true), {
            let [r, g, b, _] = normal;
            [r, g, b, 0.5]
        });
        assert!(super::oled_applies(None, true));
        assert!(!super::oled_applies(Some(0.5), true));
        assert!(!super::oled_applies(None, false));
    }

    #[test]
    fn sway_lean_builds_up_through_a_jet_and_fades_above_it() {
        // One column of 6 field rows, a rightward jet in row 3 only.
        let mut current = vec![[0.0, 0.0]; 6];
        current[3] = [0.5, 0.0];
        let lean = super::sway_lean(&current, 1, 1.0);
        assert_eq!(&lean[4..], &[0.0, 0.0], "still below the jet");
        assert!((lean[3] - 0.5).abs() < 1e-6);
        assert!(lean[2] > 0.3 && lean[2] < lean[3], "fading above: {lean:?}");
        assert!(lean[0] > 0.0 && lean[0] < lean[2]);
        // Reversed flow reverses the lean; strong flow saturates at 1.
        current[3] = [-0.5, 0.0];
        assert!(super::sway_lean(&current, 1, 1.0)[2] < -0.3);
        current[3] = [3.0, 0.0];
        assert!((super::sway_lean(&current, 1, 1.0)[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_shader_knows_the_back_band() {
        let back = format!(
            "const BACK_BAND: f32 = {}.0;",
            desktank_sim::DEPTH_BANDS - 1
        );
        assert!(include_str!("tank.wgsl").contains(&back), "{back}");
    }

    #[test]
    fn the_shader_knows_the_glow_alphas() {
        let wgsl = include_str!("tank.wgsl");
        for (name, alpha) in [
            ("ALPHA_EYE", crate::sprites::ALPHA_EYE),
            ("ALPHA_UNLIT", crate::sprites::ALPHA_UNLIT),
        ] {
            let line = format!("const {name}: f32 = {alpha}.0;");
            assert!(wgsl.contains(&line), "{line}");
        }
        assert!(wgsl.contains("@location(8) glow: vec4<f32>"));
    }

    #[test]
    fn the_shader_knows_the_ground_styles() {
        let wgsl = include_str!("tank.wgsl");
        for (name, style) in crate::palette::GroundStyle::ALL {
            let line = format!("const {name}: i32 = {};", style as u8);
            assert!(wgsl.contains(&line), "{line}");
        }
    }
}
