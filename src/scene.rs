//! Draws the world. Each frame goes through these steps: shadow maps, blocks, clouds, sky,
//! water, shafts of light, the glow around bright things, and finally colour adjustment.

use std::{collections::HashMap, ops::Range};

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Mat4, UVec2, Vec2, Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::{
    camera::Camera,
    chunk::{HEIGHT, SIZE},
    font,
    hud::HudVertex,
    mesh::{MeshData, Section, Vertex},
    shadows::{self, CASCADES, Cascade},
    sky::Sky,
    storms::{Conditions, ParticleVertex},
    textures,
    visibility::{self, Links, SECTIONS},
    world::{VIEW_DISTANCE, VIEW_RADIUS},
};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Holds light much brighter than a screen can show, until the last step.
const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Holds a single number from 0 to 1.
const SHARE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// Matches `BLOOM_LEVELS` in final.wgsl.
const BLOOM_LEVELS: usize = 6;

const BLOCK_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/sway.wgsl"),
    include_str!("shaders/blocks.wgsl"),
);
const CLOUD_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/screen.wgsl"),
    include_str!("shaders/clouds.wgsl"),
);
const SKY_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/sky.wgsl"),
);
const SHAFT_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/screen.wgsl"),
    include_str!("shaders/shafts.wgsl"),
);
const WATER_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/screen.wgsl"),
    include_str!("shaders/water.wgsl"),
);
const PARTICLE_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/particles.wgsl"),
);
const TORNADO_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/screen.wgsl"),
    include_str!("shaders/tornado.wgsl"),
);
const FINAL_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/screen.wgsl"),
    include_str!("shaders/final.wgsl"),
);
const SHADOW_SHADER: &str = concat!(
    include_str!("shaders/sway.wgsl"),
    include_str!("shaders/shadow.wgsl"),
);
const HUD_SHADER: &str = concat!(include_str!("shaders/common.wgsl"), include_str!("shaders/hud.wgsl"));
const BLOOM_SHADER: &str = include_str!("shaders/bloom.wgsl");

/// What to draw a frame of.
pub struct Moment<'a> {
    pub camera: &'a Camera,
    /// Seconds since the start, for things that move.
    pub time: f32,
    /// From 0 at midnight, through 0.5 at noon, to 1.
    pub time_of_day: f32,
    pub underwater: bool,
    pub weather: Conditions,
}

/// One of two eyes in a headset. They share the shadows.
pub struct Eye<'a> {
    /// A view in the middle that sees at least as much as both, and its width for its height.
    pub around: &'a Camera,
    pub aspect: f32,
    pub is_second: bool,
}

/// Matches `Frame` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    view_projection: Mat4,
    inverse_view_projection: Mat4,
    cascades: [Mat4; CASCADES],
    cascade_texels: [f32; 4],
    camera_position: Vec3,
    time: f32,
    sun_direction: Vec3,
    underwater: f32,
    light_direction: Vec3,
    view_distance: f32,
    light_color: Vec3,
    cloudiness: f32,
    ambient: Vec3,
    wetness: f32,
    viewport: Vec2,
    snow_cover: f32,
    precipitation: f32,
    rain: f32,
    wind: f32,
    cloud_drift: Vec2,
    fog: f32,
    fog_base: f32,
    dust: f32,
    shimmer: f32,
    storm_center: Vec2,
    storm_strength: f32,
    storm_hand: f32,
    storm_turn: f32,
    menace: f32,
    day_blur: f32,
    star: f32,
    tornado: Vec4,
    tornado_look: Vec4,
    surge: Vec4,
    surge_look: Vec4,
    sunlight: Vec4,
    air: Vec4,
    leaves: Vec4,
    heavens: Vec4,
}

/// Matches `Cascade` in shadow.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CascadeUniform {
    matrix: Mat4,
    time: f32,
    wind: f32,
    padding: [f32; 2],
}

/// Where each section's triangles are in the index buffer, from the bottom up.
type SectionRanges = [Range<u32>; SECTIONS];

/// A chunk's mesh, stored on the graphics card.
struct ChunkMesh {
    vertex_buffer: wgpu::Buffer,
    /// Triangles in daylight first, then those in the dark, then water.
    index_buffer: wgpu::Buffer,
    lit_count: u32,
    lit: SectionRanges,
    dark: SectionRanges,
    water: SectionRanges,
    links: [Links; SECTIONS],
}

impl ChunkMesh {
    /// Sends a mesh to the graphics card, unless there's nothing in it.
    fn new(device: &wgpu::Device, mesh: &MeshData) -> Option<Self> {
        let indices = [mesh.lit.as_slice(), &mesh.dark, &mesh.water].concat();
        if indices.is_empty() {
            return None;
        }
        let buffer = |label, contents, usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let lit_count = mesh.lit.len() as u32;
        let solid_count = lit_count + mesh.dark.len() as u32;
        // Turns the ends of sections into ranges of the whole buffer.
        let ranges = |first: u32, end: fn(&Section) -> u32| {
            std::array::from_fn(|i| {
                let end_of = |i: usize| first + mesh.sections.get(i).map_or(0, end);
                (if i == 0 { first } else { end_of(i - 1) })..end_of(i)
            })
        };
        Some(Self {
            vertex_buffer: buffer(
                "mesh vertices",
                bytemuck::cast_slice(&mesh.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            index_buffer: buffer(
                "mesh indices",
                bytemuck::cast_slice(&indices),
                wgpu::BufferUsages::INDEX,
            ),
            lit_count,
            lit: ranges(0, |section| section.lit_end),
            dark: ranges(lit_count, |section| section.dark_end),
            water: ranges(solid_count, |section| section.water_end),
            links: std::array::from_fn(|i| {
                mesh.sections.get(i).map_or(Links::ALL, |section| section.links)
            }),
        })
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, ranges: impl Iterator<Item = Range<u32>>) {
        let mut ranges = ranges.filter(|range| !range.is_empty());
        let Some(mut current) = ranges.next() else {
            return;
        };
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        for range in ranges {
            // Join up neighbours to save on separate draws.
            if range.start == current.end {
                current.end = range.end;
            } else {
                pass.draw_indexed(current, 0, 0..1);
                current = range;
            }
        }
        pass.draw_indexed(current, 0, 0..1);
    }

    /// Everything the sun could reach.
    fn draw_lit(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw(pass, std::iter::once(0..self.lit_count));
    }
}

/// Picks the ranges of the sections that have their bit set.
fn chosen(ranges: &SectionRanges, sections: u16) -> impl Iterator<Item = Range<u32>> {
    ranges
        .iter()
        .enumerate()
        .filter(move |(i, _)| sections >> i & 1 == 1)
        .map(|(_, range)| range.clone())
}
/// One shadow map and what's needed to draw it.
struct ShadowMap {
    target: wgpu::TextureView,
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// What was last drawn on it.
    drawn: Option<Cascade>,
}

/// Pictures the size of the window that steps pass to each other.
struct Targets {
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    /// Copies made before drawing water, which needs to see what's behind it.
    color_copy: wgpu::Texture,
    depth_copy: wgpu::Texture,
    before_water: wgpu::BindGroup,
    after_water: wgpu::BindGroup,
    color_source: wgpu::BindGroup,
    /// Both of these are half the size of the window.
    clouds: (wgpu::TextureView, wgpu::BindGroup),
    shafts: wgpu::TextureView,
    finish: wgpu::BindGroup,
    /// Each half the size of the one before.
    bloom: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
}

struct Layouts {
    frame: wgpu::BindGroupLayout,
    screen: wgpu::BindGroupLayout,
    source: wgpu::BindGroupLayout,
    finish: wgpu::BindGroupLayout,
}

struct Pipelines {
    shadow: wgpu::RenderPipeline,
    blocks: wgpu::RenderPipeline,
    clouds: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    shafts: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
    tornado: wgpu::RenderPipeline,
    particles: wgpu::RenderPipeline,
    shrink: wgpu::RenderPipeline,
    grow: wgpu::RenderPipeline,
    finish: wgpu::RenderPipeline,
    crosshair: wgpu::RenderPipeline,
    hud: wgpu::RenderPipeline,
    panel: wgpu::RenderPipeline,
}

pub struct Scene {
    size: UVec2,
    layouts: Layouts,
    pipelines: Pipelines,
    smooth_sampler: wgpu::Sampler,
    frame_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    shadow_maps: [ShadowMap; CASCADES],
    targets: Targets,
    chunks: HashMap<IVec2, ChunkMesh>,
    player: Option<ChunkMesh>,
    is_player_visible: bool,
    animals: Option<ChunkMesh>,
    /// Rain, snow and lightning, with the number of corners.
    particles: Option<(wgpu::Buffer, u32)>,
    /// Text on top of everything, in the same form.
    hud: Option<(wgpu::Buffer, u32)>,
    /// The same for the panel in a headset.
    panel: Option<(wgpu::Buffer, u32)>,
    letters: wgpu::BindGroup,
    /// Number of frames drawn so far.
    frames: u32,
}

impl Scene {
    /// `format` is the format of the pictures the scene will be drawn to.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        size: UVec2,
    ) -> Self {
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let picture = |sample_type, view_dimension| wgpu::BindingType::Texture {
            sample_type,
            view_dimension,
            multisampled: false,
        };
        let color = wgpu::TextureSampleType::Float { filterable: true };
        let depth = wgpu::TextureSampleType::Depth;
        let flat = wgpu::TextureViewDimension::D2;
        let array = wgpu::TextureViewDimension::D2Array;
        let smooth = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let comparison = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison);

        let layouts = Layouts {
            frame: layout(
                device,
                "frame",
                &[
                    (both, uniform),
                    (fragment, picture(color, array)),
                    (fragment, smooth),
                    (fragment, picture(depth, array)),
                    (fragment, comparison),
                ],
            ),
            screen: layout(
                device,
                "screen",
                &[
                    (fragment, picture(color, flat)),
                    (fragment, picture(depth, flat)),
                    (fragment, smooth),
                ],
            ),
            source: layout(
                device,
                "source",
                &[(fragment, picture(color, flat)), (fragment, smooth)],
            ),
            finish: layout(
                device,
                "finish",
                &[
                    (fragment, picture(color, flat)),
                    (fragment, smooth),
                    (fragment, picture(color, flat)),
                ],
            ),
        };
        let cascade_layout = layout(device, "cascade", &[(wgpu::ShaderStages::VERTEX, uniform)]);
        let pipelines = create_pipelines(device, format, &layouts, &cascade_layout);

        // Crisp pixels up close, smoothly blended in the distance.
        let block_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("block textures"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let smooth_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("smooth"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });

        let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow maps"),
            size: wgpu::Extent3d {
                width: shadows::RESOLUTION,
                height: shadows::RESOLUTION,
                depth_or_array_layers: CASCADES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let shadow_maps = std::array::from_fn(|i| {
            let buffer = uniform_buffer::<CascadeUniform>(device, "cascade");
            ShadowMap {
                target: shadow_texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                }),
                bind_group: bind(device, &cascade_layout, &[buffer.as_entire_binding()]),
                buffer,
                drawn: None,
            }
        });

        let frame_buffer = uniform_buffer::<FrameUniform>(device, "frame");
        let as_array = wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        };
        let frame_bind_group = bind(
            device,
            &layouts.frame,
            &[
                frame_buffer.as_entire_binding(),
                wgpu::BindingResource::TextureView(
                    &create_block_textures(device, queue).create_view(&as_array),
                ),
                wgpu::BindingResource::Sampler(&block_sampler),
                wgpu::BindingResource::TextureView(&shadow_texture.create_view(&as_array)),
                wgpu::BindingResource::Sampler(&shadow_sampler),
            ],
        );

        let letters = bind(
            device,
            &layouts.source,
            &[
                wgpu::BindingResource::TextureView(&create_letters(device, queue).create_view(&Default::default())),
                wgpu::BindingResource::Sampler(&smooth_sampler),
            ],
        );

        Self {
            size,
            letters,
            targets: Targets::new(device, &layouts, &smooth_sampler, size),
            layouts,
            pipelines,
            smooth_sampler,
            frame_buffer,
            frame_bind_group,
            shadow_maps,
            chunks: HashMap::new(),
            player: None,
            is_player_visible: false,
            animals: None,
            particles: None,
            hud: None,
            panel: None,
            frames: 0,
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, size: UVec2) {
        self.size = size;
        self.targets = Targets::new(device, &self.layouts, &self.smooth_sampler, size);
    }

    /// Sends a chunk's mesh to the graphics card, replacing any earlier one.
    pub fn upload_chunk(&mut self, device: &wgpu::Device, pos: IVec2, mesh: &MeshData) {
        match ChunkMesh::new(device, mesh) {
            Some(chunk) => self.chunks.insert(pos, chunk),
            None => self.chunks.remove(&pos),
        };
    }

    /// Updates the player's model. It always casts a shadow, but through the player's own
    /// eyes it isn't visible itself.
    pub fn set_player(&mut self, device: &wgpu::Device, mesh: &MeshData, is_visible: bool) {
        self.player = ChunkMesh::new(device, mesh);
        self.is_player_visible = is_visible;
    }

    /// Updates the models of all animals, which are drawn as one.
    pub fn set_animals(&mut self, device: &wgpu::Device, mesh: &MeshData) {
        self.animals = ChunkMesh::new(device, mesh);
    }

    pub fn set_particles(&mut self, device: &wgpu::Device, vertices: &[ParticleVertex]) {
        self.particles = corners(device, "particles", vertices);
    }

    pub fn set_hud(&mut self, device: &wgpu::Device, vertices: &[HudVertex]) {
        self.hud = corners(device, "hud", vertices);
    }

    pub fn set_panel(&mut self, device: &wgpu::Device, vertices: &[HudVertex]) {
        self.panel = corners(device, "panel", vertices);
    }

    pub fn remove_all_chunks(&mut self) {
        self.chunks.clear();
    }

    pub fn remove_chunk(&mut self, pos: IVec2) {
        self.chunks.remove(&pos);
    }

    pub fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        moment: &Moment,
    ) {
        self.draw_eye(queue, encoder, output, moment, None);
    }

    /// Draws the text and screens for a headset, with nothing behind them.
    pub fn draw_panel(&self, encoder: &mut wgpu::CommandEncoder, output: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("panel"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        if let Some((buffer, count)) = &self.panel {
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.letters, &[]);
            pass.set_pipeline(&self.pipelines.panel);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..*count, 0..1);
        }
    }

    /// Draws a frame for the window, or for one eye. Every eye has to be sent to the graphics
    /// card before the next one is drawn.
    pub fn draw_eye(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        moment: &Moment,
        eye: Option<Eye>,
    ) {
        let viewport = self.size.as_vec2();
        let aspect = viewport.x / viewport.y;
        let weather = moment.weather;
        let sky = Sky::at(moment.time_of_day).smeared(weather.day_blur).under(&weather);
        // Shadows further away change too little to redraw them for every frame.
        let is_due = [true, self.frames % 2 == 0, self.frames % 4 == 1];
        let is_second = eye.as_ref().is_some_and(|eye| eye.is_second);
        if !is_second {
            self.frames = self.frames.wrapping_add(1);
        }
        let (around, wide) = eye.as_ref().map_or((moment.camera, aspect), |eye| (eye.around, eye.aspect));
        let wanted = shadows::cascades(around, wide, sky.light_direction);
        let is_kept: [bool; CASCADES] = std::array::from_fn(|i| {
            let drawn = self.shadow_maps[i].drawn;
            drawn.is_some_and(|drawn| is_second || !is_due[i] && drawn.is_close_to(&wanted[i]))
        });
        let cascades: [Cascade; CASCADES] = std::array::from_fn(|i| match is_kept[i] {
            true => self.shadow_maps[i].drawn.unwrap_or(wanted[i]),
            false => wanted[i],
        });
        let view_projection = moment.camera.view_projection(aspect);

        let mut cascade_texels = [0.0; 4];
        for (texel, cascade) in cascade_texels.iter_mut().zip(&cascades) {
            *texel = cascade.texel;
        }
        let frame = FrameUniform {
            view_projection,
            inverse_view_projection: view_projection.inverse(),
            cascades: cascades.map(|cascade| cascade.matrix),
            cascade_texels,
            camera_position: moment.camera.position,
            time: moment.time,
            sun_direction: sky.sun_direction,
            underwater: if moment.underwater { 1.0 } else { 0.0 },
            light_direction: sky.light_direction,
            view_distance: VIEW_DISTANCE,
            light_color: sky.light_color,
            cloudiness: weather.cloudiness,
            ambient: sky.ambient,
            wetness: weather.wetness,
            viewport,
            snow_cover: weather.snow_cover,
            precipitation: weather.precipitation,
            rain: weather.precipitation * (1.0 - weather.snow_share),
            wind: weather.wind.length(),
            cloud_drift: weather.cloud_drift,
            fog: weather.fog,
            fog_base: weather.fog_base,
            dust: weather.dust,
            shimmer: weather.shimmer,
            storm_center: weather.storm_center,
            storm_strength: weather.storm_strength,
            storm_hand: weather.storm_hand,
            storm_turn: weather.storm_turn,
            menace: weather.menace,
            day_blur: weather.day_blur,
            star: weather.star,
            tornado: weather.tornado,
            tornado_look: weather.tornado_look,
            surge: weather.surge,
            surge_look: weather.surge_look,
            sunlight: weather.scenery.sunlight,
            air: weather.scenery.air,
            leaves: weather.scenery.leaves,
            heavens: weather.scenery.heavens,
        };
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));

        for (i, cascade) in cascades.iter().enumerate() {
            if is_kept[i] {
                continue;
            }
            self.shadow_maps[i].drawn = Some(*cascade);
            let map = &self.shadow_maps[i];
            let uniform = CascadeUniform {
                matrix: cascade.matrix,
                time: moment.time,
                wind: weather.wind.length(),
                padding: [0.0; 2],
            };
            queue.write_buffer(&map.buffer, 0, bytemuck::bytes_of(&uniform));
            let mut pass = begin_pass(encoder, "shadow", None, Some((&map.target, true)));
            pass.set_pipeline(&self.pipelines.shadow);
            pass.set_bind_group(0, &map.bind_group, &[]);
            let models = self.player.iter().chain(&self.animals);
            for chunk in self.chunks_on_map(cascade.matrix).chain(models) {
                chunk.draw_lit(&mut pass);
            }
        }

        let targets = &self.targets;
        // Nearest first, so that less gets drawn only to be covered up again.
        let visible: Vec<(&ChunkMesh, u16)> = visibility::visible_sections(
            moment.camera.position,
            view_projection,
            VIEW_RADIUS + 1,
            |pos, section| {
                self.chunks
                    .get(&pos)
                    .map_or(Links::ALL, |chunk| chunk.links[section])
            },
        )
        .into_iter()
        .filter_map(|(pos, sections)| Some((self.chunks.get(&pos)?, sections)))
        .collect();
        {
            let mut pass = begin_pass(
                encoder,
                "blocks",
                Some((&targets.color_view, true)),
                Some((&targets.depth_view, true)),
            );
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_pipeline(&self.pipelines.blocks);
            let player = self.player.as_ref().filter(|_| self.is_player_visible);
            for chunk in player.into_iter().chain(&self.animals) {
                chunk.draw_lit(&mut pass);
            }
            for (chunk, sections) in &visible {
                let dark = chosen(&chunk.dark, *sections);
                chunk.draw(&mut pass, chosen(&chunk.lit, *sections).chain(dark));
            }
        }
        {
            let mut pass = begin_pass(encoder, "clouds", Some((&targets.clouds.0, true)), None);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &targets.after_water, &[]);
            pass.set_pipeline(&self.pipelines.clouds);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = begin_pass(
                encoder,
                "sky",
                Some((&targets.color_view, false)),
                Some((&targets.depth_view, false)),
            );
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &targets.clouds.1, &[]);
            pass.set_pipeline(&self.pipelines.sky);
            pass.draw(0..3, 0..1);
        }

        let has_water = visible.iter().any(|(chunk, sections)| {
            chosen(&chunk.water, *sections).any(|range| !range.is_empty())
        });
        if has_water {
            for (from, to) in [
                (&targets.color, &targets.color_copy),
                (&targets.depth, &targets.depth_copy),
            ] {
                encoder.copy_texture_to_texture(
                    from.as_image_copy(),
                    to.as_image_copy(),
                    from.size(),
                );
            }
        }
        if has_water {
            let mut pass = begin_pass(
                encoder,
                "water",
                Some((&targets.color_view, false)),
                Some((&targets.depth_view, false)),
            );
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &targets.before_water, &[]);
            pass.set_pipeline(&self.pipelines.water);
            for (chunk, sections) in &visible {
                chunk.draw(&mut pass, chosen(&chunk.water, *sections));
            }
        }
        if weather.tornado.w > 0.0 && !moment.underwater {
            // It has to know how far away everything is by now, including the water.
            encoder.copy_texture_to_texture(
                targets.depth.as_image_copy(),
                targets.depth_copy.as_image_copy(),
                targets.depth.size(),
            );
            let mut pass = begin_pass(encoder, "tornado", Some((&targets.color_view, false)), None);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &targets.before_water, &[]);
            pass.set_pipeline(&self.pipelines.tornado);
            pass.draw(0..3, 0..1);
        }
        if let Some((buffer, count)) = &self.particles {
            let mut pass = begin_pass(
                encoder,
                "particles",
                Some((&targets.color_view, false)),
                Some((&targets.depth_view, false)),
            );
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_pipeline(&self.pipelines.particles);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..*count, 0..1);
        }

        {
            let mut pass = begin_pass(encoder, "shafts", Some((&targets.shafts, true)), None);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &targets.after_water, &[]);
            pass.set_pipeline(&self.pipelines.shafts);
            pass.draw(0..3, 0..1);
        }

        for i in 0..BLOOM_LEVELS {
            let source = match i {
                0 => &targets.color_source,
                _ => &targets.bloom[i - 1].1,
            };
            let mut pass = begin_pass(encoder, "shrink", Some((&targets.bloom[i].0, true)), None);
            pass.set_pipeline(&self.pipelines.shrink);
            pass.set_bind_group(0, source, &[]);
            pass.draw(0..3, 0..1);
        }
        for i in (0..BLOOM_LEVELS - 1).rev() {
            let mut pass = begin_pass(encoder, "grow", Some((&targets.bloom[i].0, false)), None);
            pass.set_pipeline(&self.pipelines.grow);
            pass.set_bind_group(0, &targets.bloom[i + 1].1, &[]);
            pass.draw(0..3, 0..1);
        }

        let mut pass = begin_pass(encoder, "finish", Some((output, true)), None);
        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        pass.set_bind_group(1, &targets.after_water, &[]);
        pass.set_bind_group(2, &targets.finish, &[]);
        pass.set_pipeline(&self.pipelines.finish);
        pass.draw(0..3, 0..1);
        // Hands point at things instead.
        if eye.is_none() {
            pass.set_pipeline(&self.pipelines.crosshair);
            pass.draw(0..30, 0..1);
        }
        if let Some((buffer, count)) = &self.hud {
            pass.set_pipeline(&self.pipelines.hud);
            pass.set_bind_group(1, &self.letters, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..*count, 0..1);
        }
    }

    /// Chunks that could show up on a shadow map.
    fn chunks_on_map(&self, matrix: Mat4) -> impl Iterator<Item = &ChunkMesh> {
        self.chunks
            .iter()
            .filter(move |(pos, _)| {
                let min = Vec3::new((pos.x * SIZE) as f32, 0.0, (pos.y * SIZE) as f32);
                let max = min + Vec3::new(SIZE as f32, HEIGHT as f32, SIZE as f32);
                visibility::is_box_visible(matrix, min, max)
            })
            .map(|(_, chunk)| chunk)
    }
}
impl Targets {
    fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        sampler: &wgpu::Sampler,
        size: UVec2,
    ) -> Self {
        let texture = |label, format, size: UVec2, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                texture_binding_view_dimension: None,
                view_formats: &[],
            })
        };
        let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let copied_from = drawn | wgpu::TextureUsages::COPY_SRC;
        let copied_to = wgpu::TextureUsages::COPY_DST;
        let color = texture("color", HDR_FORMAT, size, copied_from);
        let depth = texture("depth", DEPTH_FORMAT, size, copied_from);
        let color_copy = texture("color copy", HDR_FORMAT, size, copied_to);
        let depth_copy = texture("depth copy", DEPTH_FORMAT, size, copied_to);

        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        let screen = |color: &wgpu::Texture, depth: &wgpu::Texture| {
            bind(
                device,
                &layouts.screen,
                &[
                    wgpu::BindingResource::TextureView(&view(color)),
                    wgpu::BindingResource::TextureView(&view(depth)),
                    wgpu::BindingResource::Sampler(sampler),
                ],
            )
        };
        let source = |view: &wgpu::TextureView| {
            bind(
                device,
                &layouts.source,
                &[
                    wgpu::BindingResource::TextureView(view),
                    wgpu::BindingResource::Sampler(sampler),
                ],
            )
        };
        let half = (size / 2).max(UVec2::ONE);
        let clouds = view(&texture("clouds", HDR_FORMAT, half, drawn));
        let shafts = view(&texture("shafts", SHARE_FORMAT, half, drawn));
        let bloom: Vec<_> = (1..=BLOOM_LEVELS)
            .map(|level| {
                let size = (size >> level as u32).max(UVec2::ONE);
                let view = view(&texture("bloom", HDR_FORMAT, size, drawn));
                let source = source(&view);
                (view, source)
            })
            .collect();

        Self {
            color_view: view(&color),
            depth_view: view(&depth),
            before_water: screen(&color_copy, &depth_copy),
            after_water: screen(&color, &depth),
            color_source: source(&view(&color)),
            clouds: (clouds.clone(), source(&clouds)),
            finish: bind(
                device,
                &layouts.finish,
                &[
                    wgpu::BindingResource::TextureView(&bloom[0].0),
                    wgpu::BindingResource::Sampler(sampler),
                    wgpu::BindingResource::TextureView(&shafts),
                ],
            ),
            shafts,
            bloom,
            color,
            depth,
            color_copy,
            depth_copy,
        }
    }
}

/// Sends the picture with all letters to the graphics card, or an empty one without a font.
fn create_letters(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::Texture {
    let empty = vec![0; font::WIDTH * font::HEIGHT];
    let pixels = font::get().map_or(&empty, |font| &font.pixels);
    let size = wgpu::Extent3d {
        width: font::WIDTH as u32,
        height: font::HEIGHT as u32,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("letters"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        texture_binding_view_dimension: None,
        view_formats: &[],
    });
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(font::WIDTH as u32),
        rows_per_image: None,
    };
    queue.write_texture(texture.as_image_copy(), pixels, layout, size);
    texture
}

/// Sends loose triangles to the graphics card, along with their number of corners.
fn corners<T: Pod>(
    device: &wgpu::Device,
    label: &str,
    vertices: &[T],
) -> Option<(wgpu::Buffer, u32)> {
    if vertices.is_empty() {
        return None;
    }
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    Some((buffer, vertices.len() as u32))
}

/// Starts drawing to a colour picture, a depth picture, or both. Each comes with whether
/// to clear it first.
fn begin_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    color: Option<(&wgpu::TextureView, bool)>,
    depth: Option<(&wgpu::TextureView, bool)>,
) -> wgpu::RenderPass<'a> {
    let color = color.map(|(view, clear)| {
        Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: if clear {
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                } else {
                    wgpu::LoadOp::Load
                },
                store: wgpu::StoreOp::Store,
            },
        })
    });
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: color.as_slice(),
        depth_stencil_attachment: depth.map(|(view, clear)| {
            wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(1.0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }
        }),
        ..Default::default()
    })
}

fn uniform_buffer<T>(device: &wgpu::Device, label: &str) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size_of::<T>() as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Describes a group of resources, numbered in order.
fn layout(
    device: &wgpu::Device,
    label: &str,
    entries: &[(wgpu::ShaderStages, wgpu::BindingType)],
) -> wgpu::BindGroupLayout {
    let entries: Vec<_> = entries
        .iter()
        .enumerate()
        .map(|(i, &(visibility, ty))| wgpu::BindGroupLayoutEntry {
            binding: i as u32,
            visibility,
            ty,
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    })
}

/// Fills in a layout with actual resources, in the same order.
fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: &[wgpu::BindingResource],
) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .enumerate()
        .map(|(i, resource)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

/// Paints the block textures and stores them as the layers of one array.
fn create_block_textures(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::Texture {
    device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("block textures"),
            size: wgpu::Extent3d {
                width: textures::RESOLUTION,
                height: textures::RESOLUTION,
                depth_or_array_layers: textures::count() as u32,
            },
            mip_level_count: textures::MIP_LEVELS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            texture_binding_view_dimension: None,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &textures::paint_all(),
    )
}

/// The settings that differ between pipelines.
struct Recipe<'a> {
    label: &'a str,
    shader: &'a wgpu::ShaderModule,
    vertex: &'a str,
    /// Entry point, output format and blending, or nothing to write only depth.
    fragment: Option<(&'a str, wgpu::TextureFormat, Option<wgpu::BlendState>)>,
    layouts: &'a [Option<&'a wgpu::BindGroupLayout>],
    /// What its corners look like in memory, unless it makes up its own.
    vertices: Option<wgpu::VertexBufferLayout<'static>>,
    cull: Option<wgpu::Face>,
    /// Whether to update the depth picture, and which depths pass.
    depth: Option<(bool, wgpu::CompareFunction)>,
}

impl Recipe<'_> {
    fn build(self, device: &wgpu::Device) -> wgpu::RenderPipeline {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(self.label),
            bind_group_layouts: self.layouts,
            immediate_size: 0,
        });
        let targets = self.fragment.map(|(_, format, blend)| {
            [Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })]
        });
        let has_vertices = self.vertices.is_some();
        let vertex_buffers = [self.vertices];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(self.label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: self.shader,
                entry_point: Some(self.vertex),
                compilation_options: Default::default(),
                buffers: if has_vertices { &vertex_buffers } else { &[] },
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: self.cull,
                ..Default::default()
            },
            depth_stencil: self.depth.map(|(write, compare)| wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(write),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: self.fragment.zip(targets.as_ref()).map(|((entry, ..), targets)| {
                wgpu::FragmentState {
                    module: self.shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets,
                }
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

fn create_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    layouts: &Layouts,
    cascade_layout: &wgpu::BindGroupLayout,
) -> Pipelines {
    let shader = |label, source: &'static str| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        })
    };
    let shadow_shader = shader("shadow", SHADOW_SHADER);
    let block_shader = shader("blocks", BLOCK_SHADER);
    let cloud_shader = shader("clouds", CLOUD_SHADER);
    let sky_shader = shader("sky", SKY_SHADER);
    let shaft_shader = shader("shafts", SHAFT_SHADER);
    let water_shader = shader("water", WATER_SHADER);
    let tornado_shader = shader("tornado", TORNADO_SHADER);
    let particle_shader = shader("particles", PARTICLE_SHADER);
    let hud_shader = shader("hud", HUD_SHADER);
    let bloom_shader = shader("bloom", BLOOM_SHADER);
    let final_shader = shader("final", FINAL_SHADER);

    let back = Some(wgpu::Face::Back);
    let nearer = wgpu::CompareFunction::Less;
    let blend = |src_factor, dst_factor| {
        Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor,
                dst_factor,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        })
    };
    let add = blend(wgpu::BlendFactor::One, wgpu::BlendFactor::One);
    let fade = blend(wgpu::BlendFactor::SrcAlpha, wgpu::BlendFactor::OneMinusSrcAlpha);
    let cover = blend(wgpu::BlendFactor::One, wgpu::BlendFactor::OneMinusSrcAlpha);
    // Keeps track of how solid the panel is, because the world has to show through.
    let layer = fade.map(|fade| wgpu::BlendState {
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        ..fade
    });
    let invert = blend(wgpu::BlendFactor::OneMinusDst, wgpu::BlendFactor::Zero);

    let frame = Some(&layouts.frame);
    let screen = Some(&layouts.screen);
    let source = Some(&layouts.source);
    let finish = Some(&layouts.finish);
    Pipelines {
        shadow: Recipe {
            label: "shadow",
            shader: &shadow_shader,
            vertex: "vs_shadow",
            fragment: None,
            layouts: &[Some(cascade_layout)],
            vertices: Some(Vertex::LAYOUT),
            cull: back,
            depth: Some((true, nearer)),
        }
        .build(device),
        blocks: Recipe {
            label: "blocks",
            shader: &block_shader,
            vertex: "vs_block",
            fragment: Some(("fs_block", HDR_FORMAT, None)),
            layouts: &[frame],
            vertices: Some(Vertex::LAYOUT),
            cull: back,
            depth: Some((true, nearer)),
        }
        .build(device),
        clouds: Recipe {
            label: "clouds",
            shader: &cloud_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_clouds", HDR_FORMAT, None)),
            layouts: &[frame, screen],
            vertices: None,
            cull: None,
            depth: None,
        }
        .build(device),
        shafts: Recipe {
            label: "shafts",
            shader: &shaft_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_shafts", SHARE_FORMAT, None)),
            layouts: &[frame, screen],
            vertices: None,
            cull: None,
            depth: None,
        }
        .build(device),
        sky: Recipe {
            label: "sky",
            shader: &sky_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_sky", HDR_FORMAT, None)),
            layouts: &[frame, source],
            vertices: None,
            cull: None,
            depth: Some((false, wgpu::CompareFunction::LessEqual)),
        }
        .build(device),
        water: Recipe {
            label: "water",
            shader: &water_shader,
            vertex: "vs_water",
            fragment: Some(("fs_water", HDR_FORMAT, None)),
            layouts: &[frame, screen],
            vertices: Some(Vertex::LAYOUT),
            // Water can be seen from below as well.
            cull: None,
            depth: Some((true, nearer)),
        }
        .build(device),
        tornado: Recipe {
            label: "tornado",
            shader: &tornado_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_tornado", HDR_FORMAT, cover)),
            layouts: &[frame, screen],
            vertices: None,
            cull: None,
            depth: None,
        }
        .build(device),
        particles: Recipe {
            label: "particles",
            shader: &particle_shader,
            vertex: "vs_particle",
            fragment: Some(("fs_particle", HDR_FORMAT, fade)),
            layouts: &[frame],
            vertices: Some(ParticleVertex::LAYOUT),
            cull: None,
            depth: Some((false, nearer)),
        }
        .build(device),
        shrink: Recipe {
            label: "shrink",
            shader: &bloom_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_shrink", HDR_FORMAT, None)),
            layouts: &[source],
            vertices: None,
            cull: None,
            depth: None,
        }
        .build(device),
        grow: Recipe {
            label: "grow",
            shader: &bloom_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_grow", HDR_FORMAT, add)),
            layouts: &[source],
            vertices: None,
            cull: None,
            depth: None,
        }
        .build(device),
        finish: Recipe {
            label: "finish",
            shader: &final_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_final", format, None)),
            layouts: &[frame, screen, finish],
            vertices: None,
            cull: None,
            depth: None,
        }
        .build(device),
        hud: Recipe {
            label: "hud",
            shader: &hud_shader,
            vertex: "vs_hud",
            fragment: Some(("fs_hud", format, fade)),
            layouts: &[frame, source],
            vertices: Some(HudVertex::LAYOUT),
            cull: None,
            depth: None,
        }
        .build(device),
        panel: Recipe {
            label: "panel",
            shader: &hud_shader,
            vertex: "vs_hud",
            fragment: Some(("fs_hud", format, layer)),
            layouts: &[frame, source],
            vertices: Some(HudVertex::LAYOUT),
            cull: None,
            depth: None,
        }
        .build(device),
        crosshair: Recipe {
            label: "crosshair",
            shader: &final_shader,
            vertex: "vs_crosshair",
            fragment: Some(("fs_crosshair", format, invert)),
            layouts: &[frame, screen, finish],
            vertices: None,
            cull: None,
            depth: None,
        }
        .build(device),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::world::{MeshUpdate, World};

    const SIZE: UVec2 = UVec2::new(1280, 720);
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

    /// Draws a frame without a window and saves it as a BMP file.
    fn take_picture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &mut Scene,
        moment: &Moment,
        path: &std::path::Path,
    ) {
        let extent = wgpu::Extent3d {
            width: SIZE.x,
            height: SIZE.y,
            depth_or_array_layers: 1,
        };
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        // 1280 pixels of 4 bytes is a multiple of 256, as copying requires.
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture"),
            size: (SIZE.x * SIZE.y * 4) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let view = output.create_view(&Default::default());
        scene.draw(queue, &mut encoder, &view, moment);
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIZE.x * 4),
                    rows_per_image: None,
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let pixels = buffer.get_mapped_range(..).unwrap();
        crate::bmp::write(path, SIZE.x, SIZE.y, |x, y| {
            let i = ((y * SIZE.x + x) * 4) as usize;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        });
    }

    /// Measures how long the graphics card takes for a frame.
    #[test]
    #[ignore = "needs a graphics card, and has to run alone"]
    fn measure_frames() {
        const FULL: UVec2 = UVec2::new(1920, 1080);
        let (device, queue, mut scene, world) = load_world(FULL);
        let start = world.start();
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame"),
            size: wgpu::Extent3d { width: FULL.x, height: FULL.y, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let view = output.create_view(&Default::default());
        let sea = start.with_y(crate::geology::SEA_LEVEL as f32 + 3.0) + Vec3::new(48.0, 0.0, 48.0);
        for (name, eye, way, underwater) in [
            ("land", start + Vec3::Y * 6.0, Vec3::new(-1.0, -0.1, -0.4), false),
            ("open sea", sea, Vec3::new(1.0, -0.25, 1.0), false),
            ("shallows", sea, Vec3::new(-1.0, -0.45, -1.0), false),
            ("under water", sea - Vec3::Y * 5.0, Vec3::new(-1.0, 0.1, -1.0), true),
        ] {
            let camera = Camera::looking_at(eye, eye + way);
            let mut times = Vec::new();
            for i in 0..150 {
                let moment = Moment { camera: &camera, time: 20.0 + i as f32 * 0.016, time_of_day: 0.42, underwater, weather: Conditions::default() };
                let clock = Instant::now();
                let mut encoder = device.create_command_encoder(&Default::default());
                scene.draw(&queue, &mut encoder, &view, &moment);
                queue.submit([encoder.finish()]);
                device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                times.push(clock.elapsed().as_secs_f32() * 1000.0);
            }
            times.sort_by(f32::total_cmp);
            println!("frame {name}: {:.2} ms", times[times.len() / 2]);
        }
    }
    /// Opens the graphics card and loads the world around the start.
    fn load_world(size: UVec2) -> (wgpu::Device, wgpu::Queue, Scene, World) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&options)).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let clock = Instant::now();
        let mut scene = Scene::new(&device, &queue, FORMAT, size);
        println!("prepared the graphics card in {:?}", clock.elapsed());

        let mut world = World::new(crate::SEED);
        let start = world.start();
        let mut last_change = Instant::now();
        // Other tests may keep the background threads busy before the first chunk arrives.
        let mut has_begun = false;
        while !has_begun || last_change.elapsed() < Duration::from_secs(1) {
            for update in world.update(start, 0.0) {
                has_begun = true;
                last_change = Instant::now();
                match update {
                    MeshUpdate::Upload(pos, mesh) => scene.upload_chunk(&device, pos, &mesh),
                    MeshUpdate::Remove(pos) => scene.remove_chunk(pos),
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        (device, queue, scene, world)
    }

    /// Times full HD frames from a few places. Run it on its own for steady results.
    #[test]
    #[ignore = "needs a graphics card"]
    fn measure_speed() {
        const FRAMES: u32 = 300;
        let size = UVec2::new(1920, 1080);
        let clock = Instant::now();
        let (device, queue, mut scene, world) = load_world(size);
        println!("loaded in {:?}", clock.elapsed());
        // How long one chunk's mesh takes, and the part of it spent on finding links.
        let middle = world.start().as_ivec3().div_euclid(glam::IVec3::splat(32));
        let terrain = crate::terrain::Terrain::new(crate::SEED, crate::terrain::EDITION);
        let around = crate::mesh::Neighborhood::gather(|offset| {
            let pos = IVec2::new(middle.x, middle.z) + offset;
            Some(std::sync::Arc::new(terrain.generate(pos)))
        })
        .unwrap();
        let clock = Instant::now();
        for _ in 0..20 {
            std::hint::black_box(around.mesh(IVec2::ZERO, &HashMap::new(), &Default::default()));
        }
        println!("mesh: {:?} per chunk", clock.elapsed() / 20);
        let chunk = terrain.generate(IVec2::new(middle.x, middle.z));
        let clock = Instant::now();
        for i in 0..20 * SECTIONS as i32 {
            let bottom = glam::IVec3::Y * (i % SECTIONS as i32) * visibility::SECTION_HEIGHT;
            std::hint::black_box(Links::new(|pos| chunk.get(bottom + pos).is_see_through()));
        }
        println!("links: {:?} per chunk", clock.elapsed() / 20);
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("output"),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let view = output.create_view(&Default::default());

        let start = world.start();
        let eye = start + Vec3::Y * 1.6;
        let above = start + Vec3::Y * 14.0;
        let shore = start + Vec3::new(72.0, -3.0, 0.0);
        let rainy = Conditions {
            cloudiness: 0.9,
            wetness: 1.0,
            precipitation: 0.7,
            ..Default::default()
        };
        let clear = Conditions::default();
        for (name, position, direction, weather) in [
            ("ground", eye, Vec3::new(1.0, -0.1, -1.0), clear),
            ("above", above, Vec3::new(-1.0, -0.3, 0.6), clear),
            ("sky", eye, Vec3::new(1.0, 0.6, -1.0), clear),
            ("water", shore, Vec3::new(1.0, -0.15, 0.2), clear),
            ("rain", eye, Vec3::new(1.0, -0.1, -1.0), rainy),
            ("cave", Vec3::new(-415.5, 35.5, -385.5), Vec3::new(1.0, -0.1, 0.1), clear),
        ] {
            let camera = Camera::looking_at(position, position + direction);
            let mut preparing = Duration::ZERO;
            let mut clock = Instant::now();
            // The first few frames only warm up.
            for i in 0..FRAMES + 20 {
                if i == 20 {
                    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    preparing = Duration::ZERO;
                    clock = Instant::now();
                }
                let begun = Instant::now();
                let mut encoder = device.create_command_encoder(&Default::default());
                let moment = Moment {
                    camera: &camera,
                    time: 20.0 + i as f32 / 60.0,
                    time_of_day: 0.4,
                    underwater: false,
                    weather,
                };
                scene.draw(&queue, &mut encoder, &view, &moment);
                preparing += begun.elapsed();
                queue.submit([encoder.finish()]);
            }
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            println!(
                "{name}: {:.3} ms per frame, {:.3} ms of it preparing",
                clock.elapsed().as_secs_f32() * 1000.0 / FRAMES as f32,
                preparing.as_secs_f32() * 1000.0 / FRAMES as f32,
            );
        }
    }

    /// Takes pictures of kinds of land that are far from the start, and of a stream that has
    /// been running for five minutes.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_land_pictures() {
        use crate::chunk::Block;
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let terrain = crate::terrain::Terrain::new(crate::SEED, crate::terrain::EDITION);
        let start = world.start();
        let load = |world: &mut World, scene: &mut Scene, viewer: Vec3| {
            let mut last_change = Instant::now();
            while last_change.elapsed() < Duration::from_millis(700) {
                for update in world.update(viewer, 0.0) {
                    last_change = Instant::now();
                    match update {
                        MeshUpdate::Upload(pos, mesh) => scene.upload_chunk(&device, pos, &mesh),
                        MeshUpdate::Remove(pos) => scene.remove_chunk(pos),
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let shoot = |scene: &mut Scene, from: Vec3, target: Vec3, name: &str| {
            let moment = Moment {
                camera: &Camera::looking_at(from, target),
                time: 20.0,
                time_of_day: 0.42,
                underwater: false,
                weather: Conditions::default(),
            };
            let path = folder.join(name).with_extension("bmp");
            take_picture(&device, &queue, scene, &moment, &path);
        };

        let spring = start + Vec3::new(5.5, 4.0, 6.5);
        world.place(spring, Vec3::NEG_Y, Block::Water, |_| false);
        for _ in 0..3000 {
            for update in world.update(start, 0.1) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        load(&mut world, &mut scene, start);
        let from = spring + Vec3::new(-7.0, 9.0, 9.0);
        shoot(&mut scene, from, spring - Vec3::Y * 5.0, "stream");

        for (block, away) in [
            (Block::Lava, 75.0),
            (Block::Salt, 24.0),
            (Block::RedSoil, 14.0),
            (Block::Peat, 14.0),
            (Block::Gravel, 14.0),
            (Block::Marble, 22.0),
            (Block::Slate, 22.0),
            (Block::Shale, 22.0),
            (Block::Limestone, 22.0),
        ] {
            let found = terrain.find(block);
            println!("{block:?}: {found:?}, start {start}");
            let Some(found) = found.map(|pos| pos.as_vec3()) else {
                continue;
            };
            load(&mut world, &mut scene, found);
            let from = found + Vec3::new(-0.7, 0.5, 0.7) * away;
            let ground = world.surface(from.x as i32, from.z as i32) as f32;
            let from = from.with_y(from.y.max(ground + 5.0));
            shoot(&mut scene, from, found, &format!("land {block:?}"));
        }
    }

    /// Takes pictures of land that water has shaped.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_water_pictures() {
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let terrain = crate::terrain::Terrain::new(crate::SEED, crate::terrain::EDITION);
        let clock = Instant::now();
        let sights = terrain.sights();
        println!("found the sights in {:?}", clock.elapsed());
        for (name, place) in sights {
            println!("{name}: {place}");
            let place = place.as_vec3();
            let clock = Instant::now();
            let mut last_change = Instant::now();
            while last_change.elapsed() < Duration::from_millis(900) {
                for update in world.update(place, 0.0) {
                    last_change = Instant::now();
                    match update {
                        MeshUpdate::Upload(pos, mesh) => scene.upload_chunk(&device, pos, &mesh),
                        MeshUpdate::Remove(pos) => scene.remove_chunk(pos),
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            println!("loaded in {:?}", clock.elapsed());
            let away = match name { "waterfall" => 26.0, "range" => 190.0, _ => 80.0 };
            for (side, offset) in [("a", Vec3::new(-0.7, 0.5, 0.7)), ("b", Vec3::new(0.8, 0.75, -0.6))] {
                let from = place + offset * away;
                let from = from.with_y(from.y.max(world.surface(from.x as i32, from.z as i32) as f32 + 12.0));
                let camera = Camera::looking_at(from, place);
                let moment = Moment { camera: &camera, time: 20.0, time_of_day: 0.42, underwater: false, weather: Conditions::default() };
                for _ in 0..5 {
                    take_picture(&device, &queue, &mut scene, &moment, &folder.join(format!("water {name} {side}.bmp")));
                }
            }
        }
    }

    /// Takes portraits of every animal, and pictures of an eruption from start to finish.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_animal_pictures() {
        use crate::{eruptions::Eruptions, mobs::{Herds, Kind, Mobs}};
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let shoot = |scene: &mut Scene, from: Vec3, target: Vec3, name: &str, time_of_day| {
            let moment = Moment {
                camera: &Camera::looking_at(from, target),
                time: 20.0,
                time_of_day,
                underwater: false,
                weather: Conditions::default(),
            };
            take_picture(&device, &queue, scene, &moment, &folder.join(name).with_extension("bmp"));
        };

        // Up in the air over the start, where nothing is in the way.
        let stage = world.start() + Vec3::new(0.0, 30.0, 0.0);
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        for (i, kind) in Kind::ANIMALS.into_iter().enumerate() {
            let spot = stage + Vec3::X * [0.0, 1.9, 3.3, 4.4, 5.3][i];
            mobs.add(kind, spot, 0.5, false);
            mobs.add(kind, spot + Vec3::Z * -2.6, 2.3, true);
        }
        scene.set_animals(&device, &mobs.mesh(stage));
        let middle = stage + Vec3::new(1.4, 0.6, 0.0);
        shoot(&mut scene, middle + Vec3::new(0.6, 0.7, -5.6), middle, "animals back", 0.42);
        shoot(&mut scene, middle + Vec3::new(-0.4, 0.5, 4.4), middle, "animals other", 0.42);
        let small = stage + Vec3::new(4.3, 0.25, 0.0);
        shoot(&mut scene, small + Vec3::new(0.7, 0.4, -1.9), small, "animals small", 0.42);

        // Then some that settled by themselves, after a few minutes of wandering about.
        let mut wild = Mobs::new(crate::SEED, Herds::default());
        let mut wanted = Kind::ANIMALS.to_vec();
        for viewer in crate::mobs::inland(&world, 6).into_iter().chain([world.start()]) {
            let mut last_change = Instant::now();
            while last_change.elapsed() < Duration::from_secs(1) {
                for update in world.update(viewer, 0.0) {
                    last_change = Instant::now();
                    match update {
                        MeshUpdate::Upload(pos, mesh) => scene.upload_chunk(&device, pos, &mesh),
                        MeshUpdate::Remove(pos) => scene.remove_chunk(pos),
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            for _ in 0..60 * 60 {
                wild.update(&world, &[viewer], false, 1.0 / 60.0);
            }
            scene.set_animals(&device, &wild.mesh(viewer));
            wanted.retain(|&kind| {
                let Some(found) = wild.find(kind, viewer) else {
                    return true;
                };
                let away = if kind == Kind::Bee { 1.6 } else { 4.5 };
                let from = found + Vec3::new(-0.75, 0.45, 0.6) * away;
                if world.is_solid_at(from) == Some(false) {
                    shoot(&mut scene, from, found, &format!("wild {kind:?}"), 0.42);
                }
                false
            });
        }

        let start = world.start();
        let vents = world.vents_near(start, 4000.0);
        let vent = vents
            .into_iter()
            .min_by(|a, b| a.top().distance(start).total_cmp(&b.top().distance(start)))
            .unwrap();
        println!("volcano at {}", vent.top());
        let side = Vec3::new(-0.75, 0.0, 0.66);
        let viewer = vent.top() + side * 110.0;
        let mut last_change = Instant::now();
        while last_change.elapsed() < Duration::from_secs(1) {
            for update in world.update(viewer, 0.0) {
                last_change = Instant::now();
                match update {
                    MeshUpdate::Upload(pos, mesh) => scene.upload_chunk(&device, pos, &mesh),
                    MeshUpdate::Remove(pos) => scene.remove_chunk(pos),
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let ground = world.surface(viewer.x as i32, viewer.z as i32) as f32;
        let from = viewer.with_y(ground.max(vent.top().y - 35.0) + 12.0);
        let target = vent.top() + Vec3::Y * 12.0;
        let mut eruptions = Eruptions::new(crate::SEED, Default::default());
        println!("{}", eruptions.wake(&world, viewer));
        for step in 0..=75 * 30 {
            eruptions.update(&mut world, viewer, Vec2::new(3.5, 1.5), 1.0 / 30.0);
            for update in world.update(viewer, 1.0 / 30.0) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
            let name = match step {
                270 => "eruption 9",
                1050 => "eruption 35",
                2250 => "eruption 75",
                _ => continue,
            };
            let camera = Camera::looking_at(from, target);
            let particles = eruptions.particles(&camera);
            println!("{name}: {} corners", particles.len());
            let across = Vec3::new(0.66, 0.0, 0.75);
            let (from_side, foot) = (vent.top() + across * 48.0, vent.top() + across * 22.0);
            scene.set_particles(&device, &eruptions.particles(&Camera::looking_at(from_side, foot)));
            shoot(&mut scene, from_side, foot - Vec3::Y * 18.0, &format!("{name} side"), 0.42);
            scene.set_particles(&device, &particles);
            shoot(&mut scene, from, target, name, 0.42);
            if step == 1050 {
                shoot(&mut scene, from, target, "eruption night", 0.95);
                let near = vent.top() + side * 32.0 + Vec3::Y * 9.0;
                let camera = Camera::looking_at(near, vent.top());
                scene.set_particles(&device, &eruptions.particles(&camera));
                shoot(&mut scene, near, vent.top() - Vec3::Y * 5.0, "eruption near", 0.42);
            }
        }
    }

    /// Takes pictures of all sorts of weather.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_weather_pictures() {
        use crate::storms::{Forecast, Storms};
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, world) = load_world(SIZE);
        let eye = world.start() + Vec3::Y * 1.6;
        let high = eye + Vec3::Y * 34.0;
        let ahead = Vec3::new(1.0, -0.08, -1.0);
        for (name, forecast, position, direction, time_of_day, seconds) in [
            ("weather fog", Forecast::Fog, eye, ahead, 0.36, 60),
            ("weather fog above", Forecast::Fog, high, Vec3::new(1.0, -0.35, -1.0), 0.3, 60),
            ("weather heat", Forecast::HeatWave, eye, ahead, 0.55, 60),
            ("weather cold", Forecast::ColdSnap, eye, ahead, 0.36, 60),
            ("weather blizzard", Forecast::Blizzard, eye, ahead, 0.4, 60),
            ("weather sandstorm", Forecast::Sandstorm, eye, ahead, 0.45, 60),
            ("weather hail", Forecast::Storm, eye, ahead, 0.45, 60),
            ("weather rain", Forecast::Rain, eye, ahead, 0.45, 60),
            ("weather tropical", Forecast::TropicalStorm, eye, ahead, 0.45, 95),
            ("weather tropical up", Forecast::TropicalStorm, eye, Vec3::new(1.0, 0.7, 0.3), 0.45, 60),
            ("weather tropical far", Forecast::Clear, high, Vec3::new(1.0, 0.15, -1.0), 0.45, 60),
            ("weather tropical middle", Forecast::TropicalStorm, eye, Vec3::new(0.5, 1.5, -0.5), 0.45, 120),
            ("weather hurricane", Forecast::Hurricane, eye, ahead, 0.45, 95),
            ("weather hurricane up", Forecast::Hurricane, eye, Vec3::new(1.0, 0.7, 0.3), 0.45, 60),
            ("weather hurricane far", Forecast::Clear, high, Vec3::new(1.0, 0.15, -1.0), 0.45, 60),
            ("weather eye", Forecast::Hurricane, eye, Vec3::new(0.5, 1.5, -0.5), 0.45, 120),
        ] {
            let camera = Camera::looking_at(position, position + direction);
            let mut storms = Storms::new(crate::SEED);
            storms.set_forecast(forecast);
            for _ in 0..seconds * 30 {
                storms.update(&world, position, time_of_day, 1.0 / 30.0);
            }
            for _ in 0..6000 {
                if name != "weather hail" || storms.conditions().hail > 0.3 {
                    break;
                }
                storms.update(&world, position, time_of_day, 1.0 / 30.0);
            }
            let mut weather = storms.conditions();
            if name.ends_with("far") {
                weather.storm_center = Vec2::new(position.x + 520.0, position.z - 520.0);
                let strength = if name.contains("tropical") { 0.5 } else { 1.0 };
                (weather.storm_strength, weather.storm_hand) = (strength, 1.0);
            }
            let mut hud = crate::hud::Hud::new(SIZE);
            let mut reader = crate::reader::Reader::new();
            let friend = ("ANNA".to_string(), position + Vec3::new(30.0, 0.0, -90.0));
            reader.update(&world, &storms, None, None, vec![friend], position, 0.1);
            reader.draw(&mut hud, position, direction);
            scene.set_hud(&device, &hud.vertices);
            println!(
                "{name}: {}, fog {:.2}, dust {:.2}, wind {:.0}, pressure {:.0}",
                weather.name, weather.fog, weather.dust, weather.wind.length(), weather.pressure
            );
            scene.set_particles(&device, &storms.particles(&world, &camera));
            let moment = Moment {
                camera: &camera,
                time: 20.0,
                time_of_day,
                underwater: false,
                weather,
            };
            let path = folder.join(name).with_extension("bmp");
            take_picture(&device, &queue, &mut scene, &moment, &path);
        }
    }

    /// Takes pictures of every kind of disaster.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_disaster_pictures() {
        use crate::disasters::{Disasters, Kind, inland};
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        for (kind, moments) in [
            (Kind::Tornado, vec![5.0, 13.0, 20.0, 40.0, 70.0]),
            (Kind::Earthquake, vec![19.0]),
            (Kind::Tsunami, vec![19.0, 26.0, 34.0]),
            (Kind::Meteor, vec![4.2, 7.0, 29.0]),
        ] {
            let (device, queue, mut scene, mut world) = load_world(SIZE);
            let start = if kind == Kind::Tsunami { world.start() } else { inland(&world) };
            let mut quiet = 0;
            while quiet < 1500 {
                quiet += 1;
                for update in world.update(start, 0.0) {
                    quiet = 0;
                    if let MeshUpdate::Upload(pos, mesh) = update {
                        scene.upload_chunk(&device, pos, &mesh);
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let ahead = Vec3::new(0.7, 0.0, -0.7).normalize();
            let mut disasters = Disasters::new(crate::SEED);
            while disasters.choose_next() != format!("DISASTER: {} - PRESS K", kind.name()) {}
            println!("{}", disasters.unleash(&mut world, start, ahead));
            let mut age = 0.0;
            for wanted in moments {
                while age < wanted {
                    age += 1.0 / 60.0;
                    disasters.update(&mut world, start, &Conditions::default(), true, 1.0 / 60.0);
                    for update in world.update(start, 1.0 / 60.0) {
                        if let MeshUpdate::Upload(pos, mesh) = update {
                            scene.upload_chunk(&device, pos, &mesh);
                        }
                    }
                    // A wave redraws a lot of land, so this one runs as fast as the game would.
                    let pause = if kind == Kind::Tsunami { 15 } else { 2 };
                    std::thread::sleep(Duration::from_millis(pause));
                }
                let Some(sight) = disasters.sight() else {
                    break;
                };
                let center = sight.center();
                let ground = world.surface(center.x as i32, center.y as i32) as f32;
                let target = Vec3::new(center.x, ground.max(62.0), center.y);
                let side = sight.heading.perp();
                let (from, target) = match kind {
                    Kind::Tornado if wanted == 40.0 => (target - ahead * 60.0 + Vec3::Y * 38.0, target),
                    Kind::Tornado if wanted == 20.0 => (target + ahead * 60.0 + Vec3::Y * 24.0, target + Vec3::Y * 30.0),
                    Kind::Tornado => (target - ahead * 150.0 + Vec3::Y * 34.0, target + Vec3::Y * 62.0),
                    Kind::Earthquake => (target - ahead * 34.0 + Vec3::Y * 30.0, target),
                    Kind::Tsunami if wanted == 19.0 => {
                        // Standing on the bare bottom of the sea, right in its way.
                        let spot = center + sight.heading * 26.0 - side * 14.0;
                        let from = Vec3::new(spot.x, 68.0, spot.y);
                        (from, Vec3::new(center.x, 65.0, center.y) + Vec3::new(side.x, 0.0, side.y) * 6.0)
                    }
                    Kind::Tsunami => {
                        // From the shore, looking out to sea and along the beach.
                        let shore = sight.start + sight.heading * 118.0 - side * 22.0;
                        let beach = sight.start + sight.heading * 78.0 + side * 8.0;
                        let from = Vec3::new(shore.x, 0.0, shore.y);
                        let floor = world.surface(shore.x as i32, shore.y as i32).max(62) as f32;
                        (from.with_y(floor + 15.0), Vec3::new(beach.x, 63.0, beach.y))
                    }
                    Kind::Meteor if wanted < 6.0 => (start + Vec3::Y * 9.0, target + Vec3::Y * 45.0),
                    Kind::Meteor => (target - ahead * 42.0 + Vec3::Y * 28.0, target),
                };
                let camera = Camera::looking_at(from, target);
                let particles = disasters.particles(&world, &camera);
                println!("{kind:?} at {wanted}: {} corners, from {from}", particles.len());
                scene.set_particles(&device, &particles);
                let mut weather = Conditions { wind: Vec2::new(3.0, 1.0), ..Default::default() };
                disasters.dress(&world, from, &mut weather);
                let moment = Moment {
                    camera: &camera,
                    time: 20.0,
                    time_of_day: 0.42,
                    underwater: false,
                    weather,
                };
                let name = format!("{kind:?} {wanted:.0}.bmp");
                take_picture(&device, &queue, &mut scene, &moment, &folder.join(name));
            }
        }
    }

    /// Takes pictures of everything that has to do with survival.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_survival_pictures() {
        use crate::{
            chunk::Block,
            hotbar::Hotbar,
            hud::Hud,
            items::{Item, Piece, Plate, Thing, Tier, ToolKind},
            life::Survivor,
            mobs::{Herds, Kind, Mobs},
            pack::Screen,
            player::{Gear, Player},
        };
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let shoot = |scene: &mut Scene, camera: &Camera, name: &str, time_of_day: f32| {
            let moment = Moment {
                camera,
                time: 20.0,
                time_of_day,
                underwater: false,
                weather: Conditions::default(),
            };
            take_picture(&device, &queue, scene, &moment, &folder.join(name).with_extension("bmp"));
        };
        let start = world.start();
        let stage = start + Vec3::new(0.0, 30.0, 0.0);
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        for (i, kind) in [Kind::Gloam, Kind::Slinger, Kind::Crawler].into_iter().enumerate() {
            mobs.add(kind, stage + Vec3::X * (i as f32 * 1.7), 0.35, false);
        }
        scene.set_animals(&device, &mobs.mesh(stage));
        let middle = stage + Vec3::new(1.8, 0.85, 0.0);
        let front = Camera::looking_at(middle + Vec3::new(0.9, 0.5, -4.2), middle);
        shoot(&mut scene, &front, "monsters", 0.42);
        shoot(&mut scene, &front, "monsters night", 0.95);

        // Two people in armour with something in their hands.
        let mut others = crate::mesh::MeshData::default();
        for (i, plate) in Plate::ALL.into_iter().enumerate() {
            let mut friend = Player::new(stage + Vec3::X * i as f32 * 1.05);
            let held = [
                Item::Tool(ToolKind::Pickaxe, Tier::Copper),
                Item::Tool(ToolKind::Axe, Tier::Stone),
                Thing::Bow.into(),
                Block::Lamp.into(),
                Item::Tool(ToolKind::Sword, Tier::Steel),
            ][i];
            friend.gear = Gear { held: Some(held), armor: [Some(plate); 4] };
            friend.add_to(&mut others, &Camera::facing(Vec3::ZERO, 0.5, 0.0), 1.0);
        }
        scene.set_animals(&device, &others);
        let middle = stage + Vec3::new(2.1, 1.0, 0.0);
        shoot(&mut scene, &Camera::looking_at(middle + Vec3::new(1.0, 0.4, -4.4), middle), "armor", 0.42);

        // The new blocks, seen by someone with a pickaxe in hand.
        let corner = start + Vec3::new(3.5, 5.0, -3.5);
        for (i, block) in [Block::Planks, Block::Workbench, Block::Furnace, Block::Lamp].into_iter().enumerate() {
            world.place(corner + Vec3::new(i as f32, 0.0, i as f32 * 0.4), Vec3::NEG_Y, block, |_| false);
        }
        for _ in 0..100 {
            for update in world.update(start, 0.0) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        let mut survivor = Survivor { is_on: true, ..Survivor::default() };
        (survivor.life.health, survivor.life.food, survivor.life.breath) = (64.0, 38.0, 70.0);
        let pack = &mut survivor.pack;
        for kind in ToolKind::ALL {
            pack.add(Item::Tool(kind, Tier::Iron), 1);
        }
        for _ in 0..90 {
            pack.wear(0);
        }
        for piece in Piece::ALL {
            pack.add(Item::Armor(piece, Plate::Copper), 1);
            pack.put_on(4);
            pack.add(Item::Armor(piece, Plate::Chitin), 1);
        }
        pack.add(Block::Wood.into(), 7);
        pack.add(Block::Stone.into(), 80);
        for thing in Thing::ALL {
            pack.add(thing.into(), if thing == Thing::Bow { 1 } else { 12 });
        }
        for tier in Tier::ALL {
            pack.add(Item::Tool(ToolKind::Sword, tier), 1);
        }
        let eye = start + Vec3::new(1.2, 1.7, 2.2);
        let camera = Camera::looking_at(eye, corner + Vec3::new(1.2, -3.8, 0.4));
        let mut hotbar = Hotbar::new();
        for (name, key, time_of_day) in [
            ("hand pickaxe", winit::keyboard::KeyCode::Digit1, 0.42),
            ("hand sword night", winit::keyboard::KeyCode::Digit4, 0.95),
        ] {
            hotbar.press(key);
            let mut player = Player::new(start);
            player.gear.held = survivor.pack.item(hotbar.selected());
            let mut hand = crate::mesh::MeshData::default();
            player.add_hand(&mut hand, &camera, 1.0);
            scene.set_animals(&device, &hand);
            let mut hud = Hud::new(SIZE);
            hotbar.draw_with(&mut hud, None, Some(&survivor));
            scene.set_hud(&device, &hud.vertices);
            shoot(&mut scene, &camera, name, time_of_day);
        }
        let screen = Screen::open(&survivor.pack, vec![Block::Workbench]);
        let mut hud = Hud::new(SIZE);
        screen.draw(&survivor.pack, 0, &mut hud, Vec2::new(930.0, 330.0));
        scene.set_hud(&device, &hud.vertices);
        shoot(&mut scene, &camera, "pack", 0.42);
        let mut menu = crate::menu::Menu::example(&["world"]);
        menu.start_naming();
        let mut hud = Hud::new(SIZE);
        menu.draw(&mut hud, Vec2::ZERO);
        scene.set_hud(&device, &hud.vertices);
        shoot(&mut scene, &camera, "mode", 0.42);
    }

    /// Takes pictures of all the electric parts, with some of them at work.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_circuit_pictures() {
        use crate::{chunk::Block, circuits::Part};
        use glam::IVec3;
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let start = world.start();
        let base = start.floor().as_ivec3() + IVec3::new(0, 25, 0);
        for i in 0..14 * 9 {
            world.place_at(base + IVec3::new(i % 14 - 1, -1, i / 14 - 1), Block::Slate, |_| false);
        }
        let mut put = |x: i32, y: i32, z: i32, part: Part, looking: Vec3| {
            let block = Block::Part(part, part.fresh()).turned(looking);
            assert!(world.place_at(base + IVec3::new(x, y, z), block, |_| false));
        };
        // One of each at the back, and a circuit in front.
        for (i, part) in Part::ALL.into_iter().take(21).enumerate() {
            put(i as i32 % 11, i as i32 / 11 * 2, 5, part, Vec3::X);
        }
        for (i, part) in Part::ALL.into_iter().filter(|part| part.is_meter()).enumerate() {
            put(i as i32 * 2 + 1, 0, 3, part, Vec3::X);
        }
        put(0, 0, 1, Part::Battery, Vec3::X);
        for x in 1..8 {
            put(x, 0, 1, if x == 3 { Part::Switch } else { Part::Cable }, Vec3::X);
        }
        put(5, 0, 2, Part::ElectricLamp, Vec3::X);
        put(8, 0, 1, Part::Piston, Vec3::Y);
        put(7, 0, 0, Part::ElectricLamp, Vec3::X);
        // A sensor that tells a board what it reads.
        for (x, part) in [
            (1, Part::PressureSensor),
            (2, Part::SignalWire),
            (3, Part::SignalWire),
            (4, Part::LogicBoard),
            (5, Part::SignalWire),
            (6, Part::SignalWire),
            (7, Part::ElectricLamp),
        ] {
            put(x, 0, -1, part, Vec3::X);
        }
        let spot = base + IVec3::new(4, 0, -1);
        {
            use crate::board::{Board, Gate, Source, Target};
            let mut board = Board::default();
            let falling = board.add(Gate::Falling, [60, 16]).unwrap();
            let below = board.add(Gate::Below, [60, 56]).unwrap();
            let or = board.add(Gate::Or, [132, 36]).unwrap();
            for (i, chip) in [falling, below].into_iter().enumerate() {
                board.wire(Source::Side(1), Target::Chip(chip, 0)).unwrap();
                board.wire(Source::Chip(chip), Target::Chip(or, i as u8)).unwrap();
            }
            board.wire(Source::Chip(or), Target::Side(0)).unwrap();
            assert!(world.rewire(spot, board));
        }        world.place_at(base + IVec3::new(8, 1, 1), Block::Planks, |_| false);
        world.press_at(base + IVec3::new(3, 0, 1));
        world.set_sun(1.0);
        world.set_air(crate::meters::Air { tendency: -5.0, wind: 14.0, ..Default::default() });
        for _ in 0..400 {
            for update in world.update(start, 0.02) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            world.power(0.02, |_| false);
            std::thread::sleep(Duration::from_millis(3));
        }
        let middle = base.as_vec3() + Vec3::new(5.0, 0.8, 2.5);
        let camera = Camera::looking_at(middle + Vec3::new(1.0, 5.0, -7.0), middle);
        let mut hud = crate::hud::Hud::new(SIZE);
        crate::inventory::draw(&mut hud, Vec2::ZERO, 0);
        for (name, time_of_day) in [("circuit day", 0.42), ("circuit night", 0.95), ("circuit inventory", 0.42)] {
            if name.ends_with("inventory") {
                scene.set_hud(&device, &hud.vertices);
            }
            let moment = Moment {
                camera: &camera,
                time: 20.0,
                time_of_day,
                underwater: false,
                weather: Conditions::default(),
            };
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(name).with_extension("bmp"));
        }
        let mut hud = crate::hud::Hud::new(SIZE);
        crate::workshop::Workshop::open(spot).draw(&world.board_at(spot).unwrap(), &mut hud, Vec2::ZERO);
        scene.set_hud(&device, &hud.vertices);
        let moment = Moment {
            camera: &camera,
            time: 20.0,
            time_of_day: 0.42,
            underwater: false,
            weather: Conditions::default(),
        };
        take_picture(&device, &queue, &mut scene, &moment, &folder.join("signal board.bmp"));
    }

    /// Takes portraits of what has evolved, and pictures of other planets.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_galaxy_pictures() {
        use crate::{
            cosmos::{self, Address, Class},
            evolution::{Gait, Life, Zone},
            mesh::MeshData,
            mobs::{Herds, Kind, Mobs},
            planet::Planet,
            starmap::StarMap,
            vehicles::{self, Parked, Vehicles},
        };
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let stage = world.start() + Vec3::Y * 30.0;
        let living = cosmos::living(crate::SEED, Address::default());
        let shoot = |scene: &mut Scene, from: Vec3, to: Vec3, name: &str, time_of_day: f32, weather: Conditions| {
            let moment = Moment { camera: &Camera::looking_at(from, to), time: 20.0, time_of_day, underwater: false, weather };
            // Distant shadows only get redrawn every few frames.
            for _ in 0..5 {
                take_picture(&device, &queue, scene, &moment, &folder.join(name).with_extension("bmp"));
            }
        };

        // Everything from one planet, in rows by climate.
        for (name, planet) in [
            ("life home", Planet::new(0.0)),
            ("life home later", Planet::new(300.0)),
            ("life other", Planet::of(crate::SEED, living[2].address, 0.0)),
        ] {
            let seed = if planet.nature().address.is_home() { crate::SEED } else { planet.nature().seed };
            let life = Life::new(seed, planet);
            let mut mobs = Mobs::new(crate::SEED, Herds::default());
            let kinds = [Kind::Beast, Kind::Critter, Kind::Flier, Kind::Stalker, Kind::Spitter];
            for (row, zone) in Zone::ALL.into_iter().enumerate() {
                for (column, kind) in kinds.into_iter().enumerate() {
                    let genes = life.find(kind, zone).unwrap().genes;
                    let spot = stage + Vec3::new(column as f32 * 2.7, -(row as f32) * 0.9, row as f32 * -3.2);
                    mobs.add_with(kind, genes, spot, 2.3, false);
                }
            }
            for (i, (kind, zone)) in [(Kind::Swimmer, Zone::Cold), (Kind::Swimmer, Zone::Hot), (Kind::Lurker, Zone::Mild)].into_iter().enumerate() {
                let genes = life.find(kind, zone).unwrap().genes;
                mobs.add_with(kind, genes, stage + Vec3::new(13.6, -0.9 * i as f32, -3.2 * i as f32), 2.3, false);
            }
            scene.set_animals(&device, &mobs.mesh(stage));
            let middle = stage + Vec3::new(6.6, -0.8, -4.2);
            shoot(&mut scene, middle + Vec3::new(0.0, 6.2, 11.0), middle, name, 0.42, Conditions::default());
            let close = stage + Vec3::new(1.4, 0.8, -1.6);
            shoot(&mut scene, close + Vec3::new(3.4, 1.6, 4.0), close, &format!("{name} close"), 0.42, Conditions::default());
        }
        scene.set_animals(&device, &MeshData::default());

        // Everyone on the move, the way each of them does it.
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        let movers = [Gait::Run, Gait::Hop, Gait::Climb, Gait::Wing, Gait::Soar, Gait::Flutter];
        for (i, gait) in movers.into_iter().enumerate() {
            let lives = (0..60).map(|i| Life::new(i * 91 + 3, Planet::new(0.0)));
            let found: Vec<_> = lives.filter_map(|life| life.mover(gait, Zone::Mild, false).cloned()).take(2).collect();
            for (row, species) in found.into_iter().enumerate() {
                let spot = stage + Vec3::new(i as f32 * 3.4, 0.0, row as f32 * -4.5);
                let (velocity, on_ground) = match gait {
                    Gait::Run => (Vec3::new(6.0, 0.0, 6.0), true),
                    Gait::Hop => (Vec3::new(2.0, 3.0, 2.0), false),
                    Gait::Climb => (Vec3::Y * 3.0, false),
                    // One in the air and one that has landed.
                    _ => (Vec3::new(2.0, 0.5, 2.0), row == 1),
                };
                mobs.add_moving(species.kind, species.genes, spot, 2.3, velocity, on_ground);
            }
        }
        scene.set_animals(&device, &mobs.mesh(stage));
        for (i, name) in ["movers left", "movers right"].into_iter().enumerate() {
            let middle = stage + Vec3::new(3.4 + 10.2 * i as f32, 0.4, -1.5);
            shoot(&mut scene, middle + Vec3::new(0.0, 3.6, 8.5), middle, name, 0.42, Conditions::default());
        }
        scene.set_animals(&device, &MeshData::default());

        // The star map, and a rocket on its way there.
        let mut hud = crate::hud::Hud::new(SIZE);
        StarMap::open(crate::SEED, Address::default()).draw(&mut hud, Vec2::ZERO, None);
        scene.set_hud(&device, &hud.vertices);
        shoot(&mut scene, stage, stage + Vec3::X, "star map", 0.42, Conditions::default());
        scene.set_hud(&device, &[]);
        let ground = world.start();
        let mut vehicles = Vehicles::new(vec![Parked { kind: vehicles::Kind::Rocket, position: ground, yaw: 0.4, fuel: 1.0 }]);
        let mut mesh = MeshData::default();
        vehicles.add_to(&mut mesh, ground);
        scene.set_animals(&device, &mesh);
        shoot(&mut scene, ground + Vec3::new(4.5, 3.0, -5.0), ground + Vec3::Y * 1.7, "rocket", 0.42, Conditions::default());
        vehicles = Vehicles::new(vec![Parked { kind: vehicles::Kind::Rocket, position: ground.with_y(415.0), yaw: 0.4, fuel: 1.0 }]);
        let mut mesh = MeshData::default();
        vehicles.add_to(&mut mesh, ground.with_y(415.0));
        scene.set_animals(&device, &mesh);
        shoot(&mut scene, ground + Vec3::new(5.0, 356.0, -6.0), ground + Vec3::Y * 352.0, "rocket space", 0.42, Conditions::default());
        scene.set_animals(&device, &MeshData::default());

        // One planet of every class, and a few more with life.
        let mut planets: Vec<(String, Address)> = Vec::new();
        for class in [Class::Barren, Class::Molten, Class::Frozen, Class::Desert, Class::Ocean] {
            let all = (0..cosmos::STARS).flat_map(|star| cosmos::star(crate::SEED, 0, star).planets);
            let found = all.into_iter().find(|planet| planet.class == class);
            planets.extend(found.map(|planet| (format!("{class:?}"), planet.address)));
        }
        planets.extend([1, 2, 3, 5, 8].map(|i| (format!("Living {i}"), living[i].address)));
        for (name, address) in planets {
            world.turn_to(address, 0.0, Default::default());
            scene.remove_all_chunks();
            let start = world.start();
            let clock = Instant::now();
            let mut last_change = None;
            while last_change.is_none_or(|last: Instant| last.elapsed() < Duration::from_millis(900)) {
                for update in world.update(start, 1.0 / 60.0) {
                    last_change = Some(Instant::now());
                    match update {
                        MeshUpdate::Upload(pos, mesh) => scene.upload_chunk(&device, pos, &mesh),
                        MeshUpdate::Remove(pos) => scene.remove_chunk(pos),
                    }
                }
                assert!(clock.elapsed() < Duration::from_secs(60), "the land never settled");
                std::thread::sleep(Duration::from_millis(3));
            }
            println!("{name}: {} - {:?} - {start}", world.planet().describe(), world.planet().nature().facts());
            let weather = Conditions { scenery: world.planet().nature().scenery(), ..Conditions::default() };
            let mut mobs = Mobs::new(world.land_seed(), Herds::default());
            if world.planet().has_life() {
                for _ in 0..60 * 8 {
                    mobs.update(&world, &[start], false, 1.0 / 60.0);
                }
            }
            scene.set_animals(&device, &mobs.mesh(start));
            let eye = start + Vec3::Y * 22.0;
            shoot(&mut scene, eye, eye + Vec3::new(1.0, -0.33, 0.62), &format!("planet {name}"), 0.36, weather);
            if name.ends_with('1') || name == "Barren" {
                shoot(&mut scene, eye, eye + Vec3::new(0.6, 1.0, 0.8), &format!("planet {name} night"), 0.93, weather);
            }
        }
    }

    /// Takes pictures of ice, of a splash, and of the sea in calm and in windy weather.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_sea_pictures() {
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let start = world.start();
        let sea = crate::geology::SEA_LEVEL;
        let deep = (0..200 * 200)
            .map(|i| IVec2::new(i % 200, i / 200) * 2 - 200 + IVec2::new(start.x as i32, start.z as i32))
            .filter(|p| world.surface(p.x, p.y) < sea - 7)
            .min_by_key(|p| (*p - IVec2::new(start.x as i32, start.z as i32)).length_squared());
        println!("sea at {deep:?}, start {start}");
        let shoot = |scene: &mut Scene, from: Vec3, to: Vec3, time_of_day: f32, name: &str, underwater: bool, weather: Conditions| {
            let moment = Moment { camera: &Camera::looking_at(from, to), time: 20.0, time_of_day, underwater, weather };
            take_picture(&device, &queue, scene, &moment, &folder.join(name).with_extension("bmp"));
        };
        if let Some(deep) = deep {
            let spot = Vec3::new(deep.x as f32 + 0.5, sea as f32 + 0.9, deep.y as f32 + 0.5);
            let out = (spot - start).with_y(0.0).normalize();
            let windy = Conditions { wind: Vec2::new(17.0, 9.0), cloudiness: 0.55, ..Default::default() };
            shoot(&mut scene, spot + Vec3::Y * 2.2, spot + out * 9.0, 0.45, "sea calm", false, Conditions::default());
            shoot(&mut scene, spot + Vec3::Y * 2.2, spot + out * 9.0, 0.45, "sea windy", false, windy);
            shoot(&mut scene, spot + Vec3::Y * 2.2, spot - out * 14.0, 0.45, "sea shore", false, Conditions::default());
            shoot(&mut scene, spot + Vec3::Y * 3.0, spot + Vec3::new(-9.0, 1.2, 0.0), 0.72, "sea evening", false, Conditions::default());
            shoot(&mut scene, spot - Vec3::Y * 4.0, spot - out * 5.0, 0.45, "sea below", true, Conditions::default());
            shoot(&mut scene, spot - Vec3::Y * 4.0, spot - Vec3::Y * 4.0 - out * 6.0, 0.45, "sea bed", true, Conditions::default());
            let mut splashes = crate::splashes::Splashes::new();
            splashes.burst(spot + Vec3::Y * 0.05, 0.8);
            for _ in 0..12 {
                splashes.update(&world, 0.02);
            }
            let camera = Camera::looking_at(spot + Vec3::new(2.2, 1.3, 1.4), spot + Vec3::Y * 0.6);
            scene.set_particles(&device, &splashes.particles(&camera));
            shoot(&mut scene, camera.position, spot + Vec3::Y * 0.6, 0.4, "sea splash", false, Conditions::default());
            scene.set_particles(&device, &[]);
        }
        let corner = start + Vec3::new(2.5, 4.0, -3.5);
        for i in 0..12 {
            world.place(corner + Vec3::new((i % 4) as f32, 0.0, (i / 4) as f32), Vec3::NEG_Y, crate::chunk::Block::Ice, |_| false);
        }
        for _ in 0..80 {
            for update in world.update(start, 0.0) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        let ice = corner + Vec3::new(1.5, -3.0, 1.0);
        shoot(&mut scene, ice + Vec3::new(-2.6, 1.6, 3.2), ice, 0.42, "ice", false, Conditions::default());
        let wet = Conditions { wetness: 1.0, ..Default::default() };
        shoot(&mut scene, ice + Vec3::new(-3.0, 2.0, 5.0), ice + Vec3::new(4.0, -2.0, -8.0), 0.4, "puddles", false, wet);
    }
    /// Takes pictures of living mats after some time.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_mat_pictures() {
        use crate::{mats::Mats, mesh::MeshData};
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, world) = load_world(SIZE);
        let start = world.start();
        let natives = crate::evolution::Life::new(crate::SEED, world.planet()).mats;
        let mut mats = Mats::sown(&world, start + Vec3::new(3.0, 0.0, 3.0));
        for (round, seconds) in [("early", 12), ("later", 200)] {
            for _ in 0..seconds * 60 {
                mats.update(&world, &[start], Some(&natives), 0.0, 1.0, 1.0 / 60.0);
            }
            for (name, eye, at, time_of_day) in [
                ("close", Vec3::new(0.0, 1.7, 0.0), Vec3::new(3.5, 0.0, 3.5), 0.42),
                ("above", Vec3::new(-6.0, 13.0, -6.0), Vec3::new(5.0, 0.0, 5.0), 0.42),
                ("night", Vec3::new(-1.0, 3.0, -1.0), Vec3::new(5.0, 0.0, 5.0), 0.95),
            ] {
                let camera = Camera::looking_at(start + eye, start + at);
                let mut mesh = MeshData::default();
                mats.add_to(&mut mesh, camera.position);
                scene.set_animals(&device, &mesh);
                let moment = Moment { camera: &camera, time: 20.0, time_of_day, underwater: false, weather: Conditions::default() };
                take_picture(&device, &queue, &mut scene, &moment, &folder.join(format!("mats {round} {name}")).with_extension("bmp"));
            }
        }
        println!("{} cells", mats.living());
        for (name, time_of_day) in [("planets day", 0.42), ("planets night", 0.95)] {
            let mut mesh = MeshData::default();
            let eye = start + Vec3::new(-4.0, 9.0, -4.0);
            for seed in 0..6 {
                let natives = crate::evolution::Life::new(seed, world.planet()).mats;
                let mut mats = Mats::new(Vec::new());
                for _ in 0..90 * 60 {
                    mats.update(&world, &[start], Some(&natives), 0.0, 1.0, 1.0 / 60.0);
                }
                mats.add_to(&mut mesh, eye);
            }
            scene.set_animals(&device, &mesh);
            let camera = Camera::looking_at(eye, start + Vec3::new(8.0, 0.0, 6.0));
            let moment = Moment { camera: &camera, time: 20.0, time_of_day, underwater: false, weather: Conditions::default() };
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(format!("mats {name}")).with_extension("bmp"));
        }
    }

    /// Takes pictures of techniques, basins, and the bars that go with them.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_technique_pictures() {
        use crate::{
            hotbar::Hotbar, hud::Hud, life::{BARS, Survivor}, mesh::MeshData, mobs::{Herds, Mobs}, mods, net::HOST,
            spirits::Spirit, techniques::{Adept, Order, Workings},
        };
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        for (name, text) in [
            ("Faultwork", include_str!("../mods/Faultwork/mod.txt")),
            ("Basins", include_str!("../mods/Basins/mod.txt")),
        ] {
            let place = folder.join("mods").join(name);
            std::fs::create_dir_all(&place).unwrap();
            std::fs::write(place.join("mod.txt"), text).unwrap();
        }
        mods::load_from(&folder.join("mods"));
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        let start = world.start();
        let shoot = |scene: &mut Scene, mesh: &MeshData, eye: Vec3, at: Vec3, time_of_day: f32, name: &str| {
            scene.set_animals(&device, mesh);
            let camera = Camera::looking_at(eye, at);
            let weather = Conditions::default();
            let moment = Moment { camera: &camera, time: 20.0, time_of_day, underwater: false, weather };
            take_picture(&device, &queue, scene, &moment, &folder.join(name).with_extension("bmp"));
        };

        let cairn = mods::spirits().iter().find(|design| design.name == "Cairn").expect("run this test by itself");
        let spot = start + Vec3::Y * 6.0;
        let mut spirit = Spirit::new(cairn.clone(), spot);
        for _ in 0..300 {
            spirit.update(spot, 1.0 / 60.0);
        }
        let mut mesh = MeshData::default();
        spirit.add_to(&mut mesh, 0.0, 1.0);
        shoot(&mut scene, &mesh, spot + Vec3::new(-0.6, 0.3, 2.4), spot, 0.42, "cairn day");
        shoot(&mut scene, &mesh, spot + Vec3::new(0.8, 0.2, 2.2), spot, 0.95, "cairn night");

        for (number, technique) in mods::techniques().iter().enumerate() {
            let mut workings = Workings::new(vec![Adept { name: String::new(), strain: 280.0, spent: 3000.0 }]);
            workings.set_own_spirit(technique.needs.as_ref().map(|_| &spirit));
            let eye = start + Vec3::Y * 1.62;
            let heading = Vec3::new(1.0, -0.12, 0.6).normalize();
            let order = Order { who: HOST, number, eye, feet: start, heading };
            workings.cast(order, &mut world, &mut mobs, &|_| false).unwrap();
            let seconds = (technique.lasts * 0.5).min(3.0);
            for _ in 0..(seconds * 60.0) as u32 {
                workings.update(&mut world, &mobs, &|_| false, false, 1.0 / 60.0);
            }
            let mut mesh = MeshData::default();
            workings.add_to(&mut mesh, eye);
            let is_basin = technique.name.ends_with("Basin");
            let back = if is_basin { technique.radius * 2.1 } else { 7.0 };
            let from = start + Vec3::new(-0.7 * back, 0.55 * back, 0.9 * back);
            let at = if is_basin { start + Vec3::Y * 4.0 } else { start + heading * 6.0 };
            shoot(&mut scene, &mesh, from, at, 0.42, &format!("work {}", technique.name));
            if is_basin {
                shoot(&mut scene, &mesh, eye, eye + Vec3::new(1.0, 0.25, 0.6), 0.95, &format!("inside {}", technique.name));
            }
            if number == 0 || is_basin && technique.rank == 3 {
                // The bars, in survival and while short of breath.
                let mut hud = Hud::new(SIZE);
                let mut survivor = Survivor { is_on: true, ..Survivor::default() };
                survivor.life.breath = if number == 0 { 100.0 } else { 60.0 };
                let mut bar = Hotbar::new();
                bar.lift = workings.bar_rows(number != 0);
                bar.draw_with(&mut hud, None, Some(&survivor));
                workings.draw(&mut hud, if number == 0 { BARS } else { BARS * 2.0 }, eye);
                scene.set_hud(&device, &hud.vertices);
                shoot(&mut scene, &mesh, eye, eye + heading, 0.42, &format!("bars {}", technique.name));
                scene.set_hud(&device, &[]);
            }
        }
    }

    /// Takes pictures of the spirit from the mod that comes with the game.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_spirit_pictures() {
        use crate::{mesh::MeshData, mods, spirits::Spirit};
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let place = folder.join("mods").join("Eventide");
        std::fs::create_dir_all(&place).unwrap();
        std::fs::write(place.join("mod.txt"), include_str!("../mods/Eventide/mod.txt")).unwrap();
        for (name, text) in [
            ("Plumbob", include_str!("../mods/Plumbob/mod.txt")),
            ("Stillwater", include_str!("../mods/Stillwater/mod.txt")),
        ] {
            let place = folder.join("mods").join(name);
            std::fs::create_dir_all(&place).unwrap();
            std::fs::write(place.join("mod.txt"), text).unwrap();
        }
        mods::load_from(&folder.join("mods"));
        let design = mods::spirits().first().expect("run this test by itself").clone();
        let (device, queue, mut scene, world) = load_world(SIZE);
        let spot = world.start() + Vec3::Y * 6.0;
        let mut spirit = Spirit::new(design, spot);
        for (seconds, away, time_of_day, name) in [
            (4.0, Vec3::new(-0.4, 0.2, 2.6), 0.42, "spirit new"),
            (26.0, Vec3::new(1.6, 0.5, 2.2), 0.42, "spirit half"),
            (29.0, Vec3::new(-0.8, 0.1, 2.6), 0.95, "spirit night"),
        ] {
            for _ in 0..(seconds * 60.0) as u32 {
                spirit.update(spot, 1.0 / 60.0);
            }
            let mut mesh = MeshData::default();
            spirit.add_to(&mut mesh, 0.0, 1.0);
            scene.set_animals(&device, &mesh);
            let camera = Camera::looking_at(spot + away, spot);
            let weather = Conditions::default();
            let moment = Moment { camera: &camera, time: 20.0, time_of_day, underwater: false, weather };
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(name).with_extension("bmp"));
        }
        // The other spirits, by day and by night.
        for design in &mods::spirits()[1..] {
            let mut spirit = Spirit::new(design.clone(), spot);
            for (time_of_day, away) in [(0.42, Vec3::new(-0.6, 0.3, 2.6)), (0.95, Vec3::new(1.2, 0.2, 2.4))] {
                for _ in 0..300 {
                    spirit.update(spot, 1.0 / 60.0);
                }
                let mut mesh = MeshData::default();
                spirit.add_to(&mut mesh, 0.0, 1.0);
                scene.set_animals(&device, &mesh);
                let camera = Camera::looking_at(spot + away, spot);
                let moment = Moment { camera: &camera, time: 20.0, time_of_day, underwater: false, weather: Conditions::default() };
                let name = format!("{} {}", spirit.name(), if time_of_day < 0.5 { "day" } else { "night" });
                take_picture(&device, &queue, &mut scene, &moment, &folder.join(name).with_extension("bmp"));
            }
        }
        // The same view upright and upside down.
        for (roll, name) in [(0.0, "upright"), (std::f32::consts::PI, "upended")] {
            let eye = spot + Vec3::Y * 4.0;
            let camera = Camera::looking_at(eye, eye + Vec3::new(1.0, -0.2, 0.6)).rolled(roll);
            let mut mesh = MeshData::default();
            let mut player = crate::player::Player::new(eye);
            player.gear.held = Some(crate::items::Item::Thing(crate::items::Thing::Stick));
            player.add_hand(&mut mesh, &camera, 1.0);
            scene.set_animals(&device, &mesh);
            let moment = Moment { camera: &camera, time: 20.0, time_of_day: 0.42, underwater: false, weather: Conditions::default() };
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(name).with_extension("bmp"));
        }
        // Days that go by faster and faster, until the sun is a band across the sky.
        for (day_blur, time_of_day, name) in [(0.5, 0.42, "blur half"), (1.0, 0.42, "blur day"), (1.0, 0.95, "blur night")] {
            let eye = spot + Vec3::Y * 4.0;
            let camera = Camera::looking_at(eye, eye + Vec3::new(1.0, 0.3, 0.6));
            let weather = Conditions { day_blur, ..Conditions::default() };
            let moment = Moment { camera: &camera, time: 20.0, time_of_day, underwater: false, weather };
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(name).with_extension("bmp"));
        }
    }

    /// Takes pictures of the same place while the planet gets older.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_planet_pictures() {
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        const AGES: [f64; 16] = [0.0, 0.05, 35.0, 60.0, 85.0, 110.0, 250.0, 700.0, 1150.0, 2000.0, 4700.0, 5200.0, 5550.0, 5750.0, 7000.0, 9900.0];
        let lands = AGES.map(|age| crate::terrain::Terrain::new(crate::SEED, crate::terrain::EDITION).aged(age));
        let center = world.start();
        let start = (0..41 * 41)
            .map(|i| center + Vec3::new((i % 41 - 20) as f32, 0.0, (i / 41 - 20) as f32) * 120.0)
            .max_by_key(|spot| {
                // Land below, and some of it ahead.
                let ahead = [0.0, 60.0, 130.0, 200.0].map(|far| *spot + Vec3::new(0.85, 0.0, 0.53) * far);
                // Roughly will do, because finding out where rivers run takes a while.
                lands.iter().map(|land| {
                    ahead.iter().filter(|p| (66.0..125.0).contains(&land.rough_height(Vec2::new(p.x, p.z)))).count()
                }).sum::<usize>()
            })
            .unwrap();
        println!("the pictures are from {start}");
        for age in AGES {
            let clock = Instant::now();
            world.turn_age(age, Default::default());
            let mut done = None;
            while done.is_none_or(|done: Instant| done.elapsed() < Duration::from_millis(700)) {
                for update in world.update(start, 1.0 / 60.0) {
                    match update {
                        MeshUpdate::Upload(pos, mesh) => scene.upload_chunk(&device, pos, &mesh),
                        MeshUpdate::Remove(pos) => scene.remove_chunk(pos),
                    }
                }
                if done.is_none() && !world.is_settling() {
                    println!("{age}: {} - took {:?}", world.planet().describe(), clock.elapsed());
                    done = Some(Instant::now());
                }
                assert!(clock.elapsed() < Duration::from_secs(90), "the land never settled");
                std::thread::sleep(Duration::from_millis(4));
            }
            let eye = start.with_y(150.0);
            let camera = Camera::looking_at(eye, eye + Vec3::new(1.0, -0.38, 0.62));
            let weather = Conditions { star: world.planet().star(), ..Conditions::default() };
            let moment = Moment { camera: &camera, time: 20.0, time_of_day: 0.36, underwater: false, weather };
            // Distant shadows only get redrawn every few frames.
            for _ in 0..5 {
                take_picture(&device, &queue, &mut scene, &moment, &folder.join(format!("planet {age}.bmp")));
            }
        }
        // The swollen sun, from the ground.
        let eye = start.with_y(130.0);
        let camera = Camera::looking_at(eye, eye + Vec3::new(1.0, 0.35, 0.2));
        for (star, day_blur, name) in [(1.0, 0.0, "star"), (1.0, 1.0, "star blur"), (0.4, 0.0, "star young")] {
            let weather = Conditions { star, day_blur, ..Conditions::default() };
            let moment = Moment { camera: &camera, time: 20.0, time_of_day: 0.32, underwater: false, weather };
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(format!("planet {name}.bmp")));
        }
    }

    /// Takes pictures of vehicles with people in them, and of logic boards.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_vehicle_pictures() {
        use crate::{
            board::{Board, Gate, Source, Target},
            chunk::Block,
            circuits::Part,
            geology::SEA_LEVEL,
            hud::Hud,
            mesh::MeshData,
            player::Player,
            vehicles::{Drive, Kind, Vehicles},
            workshop::Workshop,
        };
        use glam::IVec3;
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let start = world.start();
        let shoot = |scene: &mut Scene, camera: &Camera, name: &str, time_of_day: f32| {
            let moment = Moment {
                camera,
                time: 20.0,
                time_of_day,
                underwater: false,
                weather: Conditions::default(),
            };
            take_picture(&device, &queue, scene, &moment, &folder.join(name).with_extension("bmp"));
        };
        let base = start.floor().as_ivec3() + IVec3::Y * 25;
        for i in 0..11 * 11 {
            world.place_at(base + IVec3::new(i % 11 - 5, -1, i / 11 - 5), Block::Slate, |_| false);
        }
        // Two boards, one of which adds up what the switches say.
        let mut board = Board::default();
        let xor = board.add(Gate::Xor, [72, 16]).unwrap();
        let and = board.add(Gate::And, [72, 72]).unwrap();
        let not = board.add(Gate::Not, [132, 72]).unwrap();
        for (from, to) in [
            (Source::Side(5), Target::Chip(xor, 0)),
            (Source::Side(4), Target::Chip(xor, 1)),
            (Source::Side(5), Target::Chip(and, 0)),
            (Source::Side(4), Target::Chip(and, 1)),
            (Source::Chip(and), Target::Chip(not, 0)),
            (Source::Chip(xor), Target::Side(0)),
            (Source::Chip(not), Target::Side(2)),
        ] {
            board.wire(from, to).unwrap();
        }
        let spot = base + IVec3::new(0, 0, 4);
        let part = |part: Part| Block::Part(part, part.fresh());
        for (x, y, z, block) in [
            (0, 0, 0, part(Part::LogicBoard)),
            (0, 0, -1, part(Part::Switch)),
            (1, 0, -1, part(Part::Battery)),
            (1, 0, 0, part(Part::ElectricLamp)),
            (0, 1, 0, part(Part::ElectricLamp)),
            (-2, 0, 0, part(Part::LogicBoard)),
        ] {
            world.place_at(spot + IVec3::new(x, y, z), block, |_| false);
        }
        world.rewire(spot, board);
        world.press_at(spot - IVec3::Z);
        for _ in 0..200 {
            for update in world.update(start, 0.02) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            world.power(0.02, |_| false);
            std::thread::sleep(Duration::from_millis(3));
        }

        // Out at sea, on the side where the water is deep enough.
        let sea = (0..4000)
            .map(|i| start + { let away = Vec2::from_angle(i as f32 * 2.4) * (20.0 + i as f32 * 0.03); Vec3::new(away.x, 0.0, away.y) })
            .map(|p| IVec3::new(p.x as i32, SEA_LEVEL, p.z as i32))
            .find(|p| world.surface(p.x, p.z) < SEA_LEVEL - 4 && world.block(p.with_y(SEA_LEVEL)) == Some(Block::Water))
            .expect("there's no sea");
        for (kind, pos, away, name) in [
            (Kind::Buggy, base, Vec3::new(-3.0, 1.7, -3.6), "buggy"),
            (Kind::Plane, base, Vec3::new(-4.6, 2.4, -5.0), "plane"),
            (Kind::Boat, sea, Vec3::new(-3.4, 2.2, -4.2), "boat"),
        ] {
            let mut vehicles = Vehicles::new(Vec::new());
            let id = vehicles.park(&|pos| world.space(pos), kind, pos, 0.4).unwrap();
            for _ in 0..120 {
                vehicles.update(&|pos| world.space(pos), &|_| 1.0, Drive::default(), Vec2::ZERO, |_| Vec3::ZERO, 0.02);
            }
            assert!(vehicles.enter_myself(id));
            let vehicle = vehicles.get(id).unwrap();
            let mut mesh = MeshData::default();
            vehicles.add_to(&mut mesh, vehicle.position());
            for seat in 0..2 {
                let mut rider = Player::new(start);
                rider.sit(vehicle.seat(seat), vehicle.yaw, 0.0);
                rider.add_to(&mut mesh, &Camera::facing(Vec3::ZERO, 0.4 - 0.5 * seat as f32, 0.0), 1.0);
            }
            scene.set_animals(&device, &mesh);
            let middle = vehicle.position() + Vec3::Y * 0.8;
            shoot(&mut scene, &Camera::looking_at(middle + away, middle), name, 0.42);
            let behind = middle + Vec3::new(-2.6, 3.0, 7.0);
            shoot(&mut scene, &Camera::looking_at(behind, middle), &format!("{name} behind"), 0.42);
        }

        scene.set_animals(&device, &MeshData::default());
        let middle = spot.as_vec3() + Vec3::new(0.2, 0.8, 0.0);
        let camera = Camera::looking_at(middle + Vec3::new(-2.2, 1.9, -3.6), middle);
        shoot(&mut scene, &camera, "board", 0.42);
        let mut hud = Hud::new(SIZE);
        let shop = Workshop::open(spot);
        shop.draw(&world.board_at(spot).unwrap(), &mut hud, Vec2::new(560.0, 215.0));
        scene.set_hud(&device, &hud.vertices);
        shoot(&mut scene, &camera, "workshop", 0.42);
        let mut hud = Hud::new(SIZE);
        crate::inventory::draw(&mut hud, Vec2::ZERO, 0);
        scene.set_hud(&device, &hud.vertices);
        shoot(&mut scene, &camera, "inventory kits", 0.42);
    }

    /// Takes pictures of a tree that lava has set on fire.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_fire_pictures() {
        use crate::{chunk::Block, eruptions::Eruptions};
        use glam::IVec3;
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let start = world.start().as_ivec3();
        let wood = (0..500 * 500)
            .map(|i| start + IVec3::new(i % 500 - 250, 0, i / 500 - 250))
            .filter_map(|column| {
                let roof = world.roof(column.x, column.z)?;
                let mut trunk = (roof - 14..roof).map(|y| column.with_y(y));
                trunk.find(|&pos| world.block(pos) == Some(Block::Wood))
            })
            .min_by_key(|pos| (*pos - start).with_y(0).length_squared())
            .expect("there are no trees");
        world.land_lava((wood + IVec3::X).as_vec3() + 0.5, 64, 1200.0);
        let target = wood.as_vec3() + Vec3::new(0.5, 3.5, 0.5);
        let from = target + Vec3::new(5.0, 11.0, -6.0);
        let mut eruptions = Eruptions::new(crate::SEED, Default::default());
        for step in 0..=20 * 30 {
            for update in world.update(start.as_vec3(), 1.0 / 30.0) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            eruptions.burn(&world, from, 1.0 / 30.0);
            eruptions.update(&mut world, start.as_vec3(), Vec2::new(2.0, 1.0), 1.0 / 30.0);
            std::thread::sleep(Duration::from_millis(1));
            let (name, time_of_day) = match step {
                120 => ("fire 4", 0.42),
                300 => ("fire 10", 0.95),
                600 => ("fire 20", 0.42),
                _ => continue,
            };
            println!("{name}: {} blocks on fire", world.fires_near(from, 200.0).len());
            let camera = Camera::looking_at(from, target);
            scene.set_particles(&device, &eruptions.particles(&camera));
            let moment = Moment {
                camera: &camera,
                time: 20.0,
                time_of_day,
                underwater: false,
                weather: Conditions::default(),
            };
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(name).with_extension("bmp"));
        }
    }

    /// Takes a picture of the example mod. Mods change the land for every other test as well, so
    /// this only does something when MOD_PICTURE is set, and then it has to run alone.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_mod_picture() {
        let Ok(folder) = std::env::var("MOD_PICTURE") else {
            return;
        };
        let folder = std::path::Path::new(&folder);
        let example = folder.join("mods").join("Gemstones");
        std::fs::create_dir_all(&example).unwrap();
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("mods/_Gemstones");
        for entry in std::fs::read_dir(source).unwrap() {
            let file = entry.unwrap().path();
            std::fs::copy(&file, example.join(file.file_name().unwrap())).unwrap();
        }
        crate::mods::load_from(&folder.join("mods"));
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let start = world.start();
        let corner = start + Vec3::new(2.5, 4.0, -3.5);
        let blocks: Vec<_> = crate::mods::blocks().collect();
        assert_eq!(blocks.len(), 3);
        for (i, &block) in blocks.iter().enumerate() {
            let spot = corner + Vec3::X * i as f32;
            assert!(world.place(spot, Vec3::NEG_Y, block, |_| false));
        }
        for _ in 0..80 {
            for update in world.update(start, 0.0) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        let eye = corner + Vec3::new(-0.6, -0.4, 4.2);
        for (name, time_of_day) in [("mod day.bmp", 0.42), ("mod night.bmp", 0.0)] {
            let moment = Moment {
                camera: &Camera::looking_at(eye, corner + Vec3::new(1.0, -3.4, 0.0)),
                time: 20.0,
                time_of_day,
                underwater: false,
                weather: Conditions::default(),
            };
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(name));
        }
    }

    /// Takes pictures of the chat, while someone types and afterwards.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_chat_pictures() {
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, world) = load_world(SIZE);
        let eye = world.start() + Vec3::new(0.5, 6.0, 0.5);
        let moment = Moment {
            camera: &Camera::looking_at(eye, eye + Vec3::new(1.0, -0.2, 0.6)),
            time: 20.0,
            time_of_day: 0.42,
            underwater: false,
            weather: Conditions::default(),
        };
        let mut chat = crate::chat::Chat::default();
        chat.hear("Micah", "Hello! Can you see this (yes, you)?");
        chat.hear("Sam", "Loud & clear, it's 100% working; let's meet @ the start...");
        chat.reply("/help /where /tp /time /weather /disaster /give /spawn /heal /mode /players /seed /clear");
        chat.complain("THERE'S NO \"BANANA\"");
        let names = ["Sam".to_string()];
        for (name, text) in [("chat", None), ("chat typing", Some("/give iron ")), ("chat start", Some("/"))] {
            if let Some(text) = text {
                chat.open(text);
            }
            let mut hud = crate::hud::Hud::new(SIZE);
            let survivor = crate::life::Survivor { is_on: true, ..Default::default() };
            crate::hotbar::Hotbar::new().draw_with(&mut hud, None, Some(&survivor));
            chat.draw(&mut hud, &names);
            scene.set_hud(&device, &hud.vertices);
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(name).with_extension("bmp"));
        }
    }

    /// Takes pictures of the first screen and of explosives, in the same way as the one below.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_menu_pictures() {
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let start = world.start();
        let corner = start + Vec3::new(2.5, 4.0, -3.5);
        for offset in [Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::ZERO] {
            world.place(corner + offset, Vec3::NEG_Y, crate::chunk::Block::Tnt, |_| false);
        }
        for _ in 0..80 {
            for update in world.update(start, 0.0) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        let eye = corner + Vec3::new(-2.0, -0.6, 3.6);
        let moment = Moment {
            camera: &Camera::looking_at(eye, corner - Vec3::Y * 3.0),
            time: 20.0,
            time_of_day: 0.42,
            underwater: false,
            weather: Conditions::default(),
        };
        take_picture(&device, &queue, &mut scene, &moment, &folder.join("explosives.bmp"));

        let names = ["world", "before TNT", "untouched world", "World 2", "Lava Land", "Six", "Seven"];
        let mut menu = crate::menu::Menu::example(&names);
        for name in ["menu.bmp", "naming.bmp"] {
            let mut hud = crate::hud::Hud::new(SIZE);
            menu.draw(&mut hud, Vec2::new(640.0, 300.0));
            scene.set_hud(&device, &hud.vertices);
            take_picture(&device, &queue, &mut scene, &moment, &folder.join(name));
            menu.start_naming();
        }
        menu.start_joining();
        let mut hud = crate::hud::Hud::new(SIZE);
        menu.draw(&mut hud, Vec2::new(640.0, 300.0));
        scene.set_hud(&device, &hud.vertices);
        take_picture(&device, &queue, &mut scene, &moment, &folder.join("joining.bmp"));

        // Someone from another computer, halfway through a step.
        let mut friend = crate::player::Player::new(start + Vec3::new(0.5, 0.0, 0.5));
        for i in 0..40 {
            let along = Vec3::X * (i as f32 * 0.075);
            friend.follow(start + Vec3::new(0.5, 0.0, 0.5) + along, true, 1.0 / 60.0);
        }
        let mut others = crate::mesh::MeshData::default();
        let facing = Camera::facing(Vec3::ZERO, 2.0, -0.2);
        friend.add_to(&mut others, &facing, world.daylight(friend.eye()));
        scene.set_animals(&device, &others);
        scene.set_hud(&device, &[]);
        let moment = Moment {
            camera: &Camera::looking_at(friend.eye() + Vec3::new(3.4, 1.0, 2.4), friend.eye() - Vec3::Y * 0.6),
            ..moment
        };
        take_picture(&device, &queue, &mut scene, &moment, &folder.join("friend.bmp"));
    }

    /// Takes pictures of the world. Run it with the PICTURES environment variable set to
    /// the folder to save them in.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_pictures() {
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let (device, queue, mut scene, mut world) = load_world(SIZE);
        let start = world.start();

        // The nearest open water, for a view across it and one from underneath.
        let water = (1..300)
            .flat_map(|r| [(r, 0), (-r, 0), (0, r), (0, -r)])
            .map(|(x, z)| start + Vec3::new(x as f32, 0.0, z as f32))
            .find(|p| world.surface(p.x as i32, p.z as i32) < crate::geology::SEA_LEVEL - 4);
        println!("start {start}, water {water:?}");
        let sea = crate::geology::SEA_LEVEL as f32;

        let above = start + Vec3::Y * 14.0;
        let mut views = vec![
            ("morning", above, Vec3::new(1.0, -0.25, -1.0), 0.36, false),
            ("noon", above, Vec3::new(-1.0, -0.3, 0.6), 0.5, false),
            ("sunset", above, Vec3::new(-1.0, -0.05, 0.1), 0.735, false),
            ("night", above, Vec3::new(1.0, 0.1, -0.4), 0.95, false),
        ];
        if let Some(water) = water {
            let shore = Vec3::new(water.x, sea + 5.0, water.z);
            let below = Vec3::new(water.x, sea - 1.5, water.z);
            let to_start = (start - water).with_y(0.0).normalize();
            views.push(("water", shore, to_start.with_y(-0.2), 0.4, false));
            views.push(("reflections", shore, Vec3::new(-1.0, -0.15, 0.2), 0.72, false));
            views.push(("underwater", below, to_start.with_y(0.05), 0.45, true));
        }
        // The roomiest cave nearby, and the closest way into one.
        let terrain = crate::terrain::Terrain::new(crate::SEED, crate::terrain::EDITION);
        let middle = start.as_ivec3() / crate::chunk::SIZE;
        let mut best = (0, Vec3::ZERO);
        let mut entrance: Option<Vec3> = None;
        // The longest view over a lava pool.
        let mut lava = (0, Vec3::ZERO);
        let mut lake = (0, Vec3::ZERO);
        // For each ore, the camera position and target of the clearest view of it.
        let mut ores: HashMap<String, (usize, Vec3, Vec3)> = HashMap::new();
        for i in 0..81 {
            let chunk_pos = IVec2::new(middle.x + i % 9 - 4, middle.z + i / 9 - 4);
            let chunk = terrain.generate(chunk_pos);
            let origin = glam::IVec3::new(chunk_pos.x, 0, chunk_pos.y) * crate::chunk::SIZE;
            for column in 0..32 * 32 {
                let (x, z) = (column % 32, column / 32);
                let top = world.surface(origin.x + x, origin.z + z);
                let is_open = |x, y, z| {
                    chunk.get(glam::IVec3::new(x, y, z)) == crate::chunk::Block::Air
                };
                let at = |y| (origin + glam::IVec3::new(x, y, z)).as_vec3() + 0.5;
                if is_open(x, top, z)
                    && entrance.is_none_or(|e| at(top).distance(start) < e.distance(start))
                {
                    entrance = Some(at(top));
                }
                let melt = (x..32)
                    .take_while(|&x| {
                        chunk.get(glam::IVec3::new(x, 11, z)) == crate::chunk::Block::Lava
                            && is_open(x, 14, z)
                    })
                    .count();
                let shore = crate::caves::LAKE_TOP;
                let water = (x..32)
                    .take_while(|&x| {
                        chunk.get(glam::IVec3::new(x, shore, z)) == crate::chunk::Block::Water
                            && is_open(x, shore + 3, z)
                    })
                    .count();
                if water > lake.0 {
                    lake = (water, at(shore + 3));
                }
                if melt > lava.0 {
                    lava = (melt, at(14));
                }
                for y in 8..top - 4 {
                    let name = format!("{:?}", chunk.get(glam::IVec3::new(x, y, z)));
                    // Look along the wall from five blocks away.
                    if !(name.ends_with("Ore") || name == "Crystal") || x > 26 || !(1..=5).all(|i| is_open(x + i, y, z)) {
                        continue;
                    }
                    let around = (-3..=3)
                        .flat_map(|dy| (-3..=3).map(move |dz| (y + dy, z + dz)))
                        .filter(|&(y, z)| (0..32).contains(&z) && y > 0)
                        .filter(|&(y, z)| {
                            format!("{:?}", chunk.get(glam::IVec3::new(x, y, z))) == name
                        })
                        .count();
                    let view = (around, at(y) + Vec3::X * 5.0, at(y));
                    let best = ores.entry(name).or_insert(view);
                    if view.0 > best.0 {
                        *best = view;
                    }
                }
                for y in 8..top - 15 {
                    let ahead = (x..32).take_while(|&x| is_open(x, y, z)).count();
                    let above = (y..top).take_while(|&y| is_open(x, y, z)).count();
                    let score = ahead * above.min(12);
                    if above > 3 && score > best.0 {
                        best = (score, at(y + 2));
                    }
                }
            }
        }
        println!("cave {best:?}, entrance {entrance:?}, lava {lava:?}, start {start}");
        // The nearest place where the ground drops away.
        let ravine = (0..17 * 17 * 64)
            .map(|i| IVec2::new(i % 136, i / 136) * 4 - 272)
            .map(|offset| start + Vec3::new(offset.x as f32 + 0.5, 0.0, offset.y as f32 + 0.5))
            .filter(|p| {
                let (x, z) = (p.x.floor() as i32, p.z.floor() as i32);
                world.roof(x, z).is_some_and(|roof| roof < world.surface(x, z) - 25)
            })
            .min_by(|a, b| a.distance(start).total_cmp(&b.distance(start)));
        println!("lake {lake:?}, ravine {ravine:?}");
        if let Some(ravine) = ravine {
            let top = world.surface(ravine.x as i32, ravine.z as i32) as f32;
            let from = ravine.with_y(top) + Vec3::new(-14.0, 16.0, 12.0);
            views.push(("ravine", from, ravine.with_y(top - 8.0) - from, 0.45, false));
        }
        if lake.0 > 0 {
            views.push(("lake", lake.1, Vec3::new(1.0, -0.2, 0.15), 0.5, false));
        }
        if lava.0 > 0 {
            views.push(("lava", lava.1, Vec3::new(1.0, -0.25, 0.1), 0.5, false));
        }
        views.push(("cave", best.1, Vec3::new(1.0, -0.1, 0.1), 0.5, false));
        views.push(("cave at night", best.1, Vec3::new(1.0, -0.1, 0.1), 0.95, false));
        for (name, (_, from, target)) in &ores {
            views.push((name, *from, *target - *from, 0.5, false));
        }
        if let Some(entrance) = entrance {
            let from = entrance + Vec3::new(-10.0, 12.0, 10.0);
            views.push(("entrance", from, entrance - from, 0.45, false));
        }

        for (name, position, direction, time_of_day, underwater) in views {
            let camera = Camera::looking_at(position, position + direction);
            let moment = Moment {
                camera: &camera,
                time: 20.0,
                time_of_day,
                underwater,
                weather: Conditions::default(),
            };
            let clock = Instant::now();
            let path = folder.join(name).with_extension("bmp");
            take_picture(&device, &queue, &mut scene, &moment, &path);
            println!("{name}: {:?}", clock.elapsed());
        }

        // The player halfway through a step, from the front and from behind.
        let mut player = crate::player::Player::new(start + Vec3::new(0.5, 0.0, 0.5));
        let facing = Camera::looking_at(Vec3::ZERO, Vec3::new(1.0, 0.0, -1.0));
        let input = crate::controls::Input {
            ahead: 1.0,
            ..Default::default()
        };
        for _ in 0..50 {
            player.update(&|pos| world.space(pos), &facing, input, 1.0 / 60.0);
        }
        let daylight = world.daylight(player.eye());
        println!("player eye {}, daylight {daylight}", player.eye());
        scene.set_player(&device, &player.mesh(&facing, daylight), true);
        for (name, offset) in [
            ("player front", Vec3::new(2.6, 0.5, -1.2)),
            ("player back", Vec3::new(-2.8, 1.3, 2.8)),
        ] {
            let camera = Camera::looking_at(player.eye() + offset, player.eye() - Vec3::Y * 0.5);
            let moment = Moment {
                camera: &camera,
                time: 20.0,
                time_of_day: 0.4,
                underwater: false,
                weather: Conditions::default(),
            };
            let path = folder.join(name).with_extension("bmp");
            take_picture(&device, &queue, &mut scene, &moment, &path);
        }

        // A stone wall with a round window chiselled through it, and a bowl in the ground.
        let settle = |world: &mut World, scene: &mut Scene, rounds: u32, dt: f32| {
            for _ in 0..rounds {
                for update in world.update(start, dt) {
                    if let MeshUpdate::Upload(pos, mesh) = update {
                        scene.upload_chunk(&device, pos, &mesh);
                    }
                }
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        let corner = start + Vec3::new(-6.0, 0.0, -8.0);
        for i in 0..20 {
            let spot = corner + Vec3::new((i % 5) as f32 + 0.5, 6.0, 0.5);
            world.place(spot, Vec3::NEG_Y, crate::chunk::Block::Stone, |_| false);
        }
        for i in 0..900 {
            let (angle, reach) = (i as f32 * 2.4, (i as f32 / 900.0).sqrt());
            let aim = Vec3::new(angle.cos(), angle.sin(), 0.0) * reach;
            let eye = corner + Vec3::new(2.5, 2.0, 4.0) + aim * 1.2;
            world.chisel(eye, Vec3::NEG_Z);
            let eye = corner + Vec3::new(2.5 + aim.x * 1.3, 3.0, 3.6 + aim.y * 1.3);
            if i % 4 == 0 {
                world.chisel(eye, Vec3::NEG_Y);
            }
        }
        settle(&mut world, &mut scene, 80, 0.0);
        let eye = corner + Vec3::new(-0.5, 4.5, 7.5);
        let moment = Moment {
            camera: &Camera::looking_at(eye, corner + Vec3::new(2.6, 0.9, 1.4)),
            time: 20.0,
            time_of_day: 0.42,
            underwater: false,
            weather: Conditions::default(),
        };
        take_picture(&device, &queue, &mut scene, &moment, &folder.join("chiselled.bmp"));

        // A spring that has been running for a while.
        let spring = start + Vec3::new(5.5, 4.0, 6.5);
        world.place(spring, Vec3::NEG_Y, crate::chunk::Block::Water, |_| false);
        settle(&mut world, &mut scene, 400, 0.1);
        let young = Moment {
            camera: &Camera::looking_at(spring + Vec3::new(-5.0, 5.0, 6.0), spring - Vec3::Y * 4.0),
            ..moment
        };
        take_picture(&device, &queue, &mut scene, &young, &folder.join("young stream.bmp"));
        settle(&mut world, &mut scene, 1800, 0.1);
        let moment = Moment {
            camera: &Camera::looking_at(spring + Vec3::new(-5.0, 5.0, 6.0), spring - Vec3::Y * 4.0),
            ..moment
        };
        take_picture(&device, &queue, &mut scene, &moment, &folder.join("eroded.bmp"));
        let moment = Moment {
            camera: &Camera::looking_at(spring + Vec3::new(12.0, 7.0, -3.0), spring - Vec3::Y * 4.0),
            ..moment
        };
        take_picture(&device, &queue, &mut scene, &moment, &folder.join("eroded 2.bmp"));

        // Fresh ground hit by lightning, a few seconds later.
        let spot = start + Vec3::new(6.5, 0.0, -9.5);
        let top = world.roof(spot.x.floor() as i32, spot.z.floor() as i32).unwrap();
        let spot = spot.with_y(top as f32 + 0.01);
        world.strike(spot);
        for _ in 0..80 {
            for update in world.update(start, 0.05) {
                if let MeshUpdate::Upload(pos, mesh) = update {
                    scene.upload_chunk(&device, pos, &mesh);
                }
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        let eye = spot + Vec3::new(-3.0, 3.2, 4.0);
        for (name, time_of_day) in [("struck", 0.45), ("struck at night", 0.95)] {
            let moment = Moment {
                camera: &Camera::looking_at(eye, spot),
                time: 20.0,
                time_of_day,
                underwater: false,
                weather: Conditions::default(),
            };
            let path = folder.join(name).with_extension("bmp");
            take_picture(&device, &queue, &mut scene, &moment, &path);
        }

        // A rainbow opposite the evening sun, with some text on top.
        let mut hud = crate::hud::Hud::new(SIZE);
        hud.text(Vec2::splat(14.0), 3.0, "144 FPS  SLOWEST 8.3 MS");
        hud.text(Vec2::new(14.0, 50.0), 3.0, "ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789 .:-/%");
        let mut hotbar = crate::hotbar::Hotbar::new();
        hotbar.press(winit::keyboard::KeyCode::Digit7);
        hotbar.draw(&mut hud, Some("CHISEL"));
        scene.set_hud(&device, &hud.vertices);
        let camera = Camera::looking_at(above, above + Vec3::new(1.0, 0.25, 0.0));
        let moment = Moment {
            camera: &camera,
            time: 20.0,
            time_of_day: 0.7,
            underwater: false,
            weather: Conditions {
                wetness: 1.0,
                ..Default::default()
            },
        };
        let path = folder.join("rainbow.bmp");
        take_picture(&device, &queue, &mut scene, &moment, &path);
        let mut hud = crate::hud::Hud::new(SIZE);
        crate::inventory::draw(&mut hud, Vec2::new(560.0, 370.0), 0);
        hotbar.draw(&mut hud, Some("CHISEL"));
        scene.set_hud(&device, &hud.vertices);
        let path = folder.join("inventory.bmp");
        take_picture(&device, &queue, &mut scene, &moment, &path);
        scene.set_hud(&device, &[]);

        use crate::storms::{Forecast, Storms};
        for (name, forecast) in [
            ("rain", Forecast::Rain),
            ("storm", Forecast::Storm),
            ("snow", Forecast::Snow),
        ] {
            let eye = player.eye() + Vec3::new(-2.8, 0.6, 2.8);
            let mut camera = Camera::looking_at(eye, eye + Vec3::new(1.0, -0.12, -1.0));
            let mut storms = Storms::new(crate::SEED);
            storms.set_forecast(forecast);
            for _ in 0..1200 {
                storms.update(&world, eye, 0.4, 1.0 / 30.0);
            }
            // Catch a storm right as lightning strikes.
            while forecast == Forecast::Storm && storms.conditions().lightning < 0.9 {
                storms.update(&world, eye, 0.4, 1.0 / 60.0);
            }
            if let Some(target) = storms.bolt_target() {
                camera = Camera::looking_at(eye, target + Vec3::Y * 30.0);
            }
            let clock = Instant::now();
            let particles = storms.particles(&world, &camera);
            println!("{name}: {} corners in {:?}", particles.len(), clock.elapsed());
            scene.set_particles(&device, &particles);
            let moment = Moment {
                camera: &camera,
                time: 20.0,
                time_of_day: 0.4,
                underwater: false,
                weather: storms.conditions(),
            };
            let path = folder.join(name).with_extension("bmp");
            take_picture(&device, &queue, &mut scene, &moment, &path);
        }
    }
}
