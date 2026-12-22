//! Draws the world. Each frame goes through these steps: shadow maps, blocks and sky,
//! water, the glow around bright things, and finally colour adjustment.

use std::{collections::HashMap, ops::Range};

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Mat4, UVec2, Vec2, Vec3};
use wgpu::util::DeviceExt;

use crate::{
    camera::Camera,
    chunk::{HEIGHT, SIZE},
    mesh::{MeshData, Vertex},
    shadows::{self, CASCADES},
    sky::Sky,
    textures::{self, Texture},
    world::VIEW_DISTANCE,
};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Holds light much brighter than a screen can show, until the last step.
const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Matches `BLOOM_LEVELS` in final.wgsl.
const BLOOM_LEVELS: usize = 6;

const BLOCK_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/sway.wgsl"),
    include_str!("shaders/blocks.wgsl"),
);
const WATER_SHADER: &str = concat!(
    include_str!("shaders/common.wgsl"),
    include_str!("shaders/atmosphere.wgsl"),
    include_str!("shaders/screen.wgsl"),
    include_str!("shaders/water.wgsl"),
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
const BLOOM_SHADER: &str = include_str!("shaders/bloom.wgsl");

/// What to draw a frame of.
pub struct Moment<'a> {
    pub camera: &'a Camera,
    /// Seconds since the start, for things that move.
    pub time: f32,
    /// From 0 at midnight, through 0.5 at noon, to 1.
    pub time_of_day: f32,
    pub underwater: bool,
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
    padding: f32,
    ambient: Vec3,
    padding2: f32,
    viewport: Vec2,
    padding3: Vec2,
}

/// Matches `Cascade` in shadow.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CascadeUniform {
    matrix: Mat4,
    time: f32,
    padding: [f32; 3],
}

/// A chunk's mesh, stored on the graphics card.
struct ChunkMesh {
    vertex_buffer: wgpu::Buffer,
    /// Solid triangles first, then water.
    index_buffer: wgpu::Buffer,
    solid_count: u32,
    total_count: u32,
}

impl ChunkMesh {
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, indices: Range<u32>) {
        if indices.is_empty() {
            return;
        }
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(indices, 0, 0..1);
    }
}

/// One shadow map and what's needed to draw it.
struct ShadowMap {
    target: wgpu::TextureView,
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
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
    /// Each half the size of the one before.
    bloom: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
}

struct Layouts {
    frame: wgpu::BindGroupLayout,
    screen: wgpu::BindGroupLayout,
    source: wgpu::BindGroupLayout,
}

struct Pipelines {
    shadow: wgpu::RenderPipeline,
    blocks: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
    shrink: wgpu::RenderPipeline,
    grow: wgpu::RenderPipeline,
    finish: wgpu::RenderPipeline,
    crosshair: wgpu::RenderPipeline,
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

        Self {
            size,
            targets: Targets::new(device, &layouts, &smooth_sampler, size),
            layouts,
            pipelines,
            smooth_sampler,
            frame_buffer,
            frame_bind_group,
            shadow_maps,
            chunks: HashMap::new(),
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, size: UVec2) {
        self.size = size;
        self.targets = Targets::new(device, &self.layouts, &self.smooth_sampler, size);
    }

    /// Sends a chunk's mesh to the graphics card, replacing any earlier one.
    pub fn upload_chunk(&mut self, device: &wgpu::Device, pos: IVec2, mesh: &MeshData) {
        let indices = [mesh.solid.as_slice(), mesh.water.as_slice()].concat();
        if indices.is_empty() {
            self.chunks.remove(&pos);
            return;
        }
        let buffer = |label, contents, usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let chunk = ChunkMesh {
            vertex_buffer: buffer(
                "chunk vertices",
                bytemuck::cast_slice(&mesh.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            index_buffer: buffer(
                "chunk indices",
                bytemuck::cast_slice(&indices),
                wgpu::BufferUsages::INDEX,
            ),
            solid_count: mesh.solid.len() as u32,
            total_count: indices.len() as u32,
        };
        self.chunks.insert(pos, chunk);
    }

    pub fn remove_chunk(&mut self, pos: IVec2) {
        self.chunks.remove(&pos);
    }

    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        moment: &Moment,
    ) {
        let viewport = self.size.as_vec2();
        let aspect = viewport.x / viewport.y;
        let sky = Sky::at(moment.time_of_day);
        let cascades = shadows::cascades(moment.camera, aspect, sky.light_direction);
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
            padding: 0.0,
            ambient: sky.ambient,
            padding2: 0.0,
            viewport,
            padding3: Vec2::ZERO,
        };
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));

        for (map, cascade) in self.shadow_maps.iter().zip(&cascades) {
            let uniform = CascadeUniform {
                matrix: cascade.matrix,
                time: moment.time,
                padding: [0.0; 3],
            };
            queue.write_buffer(&map.buffer, 0, bytemuck::bytes_of(&uniform));
            let mut pass = begin_pass(encoder, "shadow", None, Some((&map.target, true)));
            pass.set_pipeline(&self.pipelines.shadow);
            pass.set_bind_group(0, &map.bind_group, &[]);
            for chunk in self.visible_chunks(cascade.matrix) {
                chunk.draw(&mut pass, 0..chunk.solid_count);
            }
        }

        let targets = &self.targets;
        let visible: Vec<&ChunkMesh> = self.visible_chunks(view_projection).collect();
        {
            let mut pass = begin_pass(
                encoder,
                "blocks",
                Some((&targets.color_view, true)),
                Some((&targets.depth_view, true)),
            );
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_pipeline(&self.pipelines.blocks);
            for chunk in &visible {
                chunk.draw(&mut pass, 0..chunk.solid_count);
            }
            pass.set_pipeline(&self.pipelines.sky);
            pass.draw(0..3, 0..1);
        }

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
        {
            let mut pass = begin_pass(
                encoder,
                "water",
                Some((&targets.color_view, false)),
                Some((&targets.depth_view, false)),
            );
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &targets.before_water, &[]);
            pass.set_pipeline(&self.pipelines.water);
            for chunk in &visible {
                chunk.draw(&mut pass, chunk.solid_count..chunk.total_count);
            }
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
        pass.set_bind_group(2, &targets.bloom[0].1, &[]);
        pass.set_pipeline(&self.pipelines.finish);
        pass.draw(0..3, 0..1);
        pass.set_pipeline(&self.pipelines.crosshair);
        pass.draw(0..12, 0..1);
    }

    /// Chunks that could show up in a view, leaving out those entirely off one side.
    fn visible_chunks(&self, view_projection: Mat4) -> impl Iterator<Item = &ChunkMesh> {
        self.chunks
            .iter()
            .filter(move |(pos, _)| {
                let corners: [_; 8] = std::array::from_fn(|i| {
                    let x = (pos.x + (i as i32 & 1)) * SIZE;
                    let y = (i as i32 >> 1 & 1) * HEIGHT;
                    let z = (pos.y + (i as i32 >> 2)) * SIZE;
                    view_projection * Vec3::new(x as f32, y as f32, z as f32).extend(1.0)
                });
                let all = |outside: fn(glam::Vec4) -> bool| corners.iter().all(|&c| outside(c));
                !(all(|c| c.x < -c.w)
                    || all(|c| c.x > c.w)
                    || all(|c| c.y < -c.w)
                    || all(|c| c.y > c.w)
                    || all(|c| c.z < 0.0))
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
        let bloom = (1..=BLOOM_LEVELS)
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
            bloom,
            color,
            depth,
            color_copy,
            depth_copy,
        }
    }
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
                depth_or_array_layers: Texture::ALL.len() as u32,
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
    /// Whether it draws chunk meshes, or makes up its own corners.
    draws_chunks: bool,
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
        let chunk_buffers = [Some(Vertex::LAYOUT)];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(self.label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: self.shader,
                entry_point: Some(self.vertex),
                compilation_options: Default::default(),
                buffers: if self.draws_chunks { &chunk_buffers } else { &[] },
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
    let water_shader = shader("water", WATER_SHADER);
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
    let invert = blend(wgpu::BlendFactor::OneMinusDst, wgpu::BlendFactor::Zero);

    let frame = Some(&layouts.frame);
    let screen = Some(&layouts.screen);
    let source = Some(&layouts.source);
    Pipelines {
        shadow: Recipe {
            label: "shadow",
            shader: &shadow_shader,
            vertex: "vs_shadow",
            fragment: None,
            layouts: &[Some(cascade_layout)],
            draws_chunks: true,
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
            draws_chunks: true,
            cull: back,
            depth: Some((true, nearer)),
        }
        .build(device),
        sky: Recipe {
            label: "sky",
            shader: &block_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_sky", HDR_FORMAT, None)),
            layouts: &[frame],
            draws_chunks: false,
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
            draws_chunks: true,
            // Water can be seen from below as well.
            cull: None,
            depth: Some((true, nearer)),
        }
        .build(device),
        shrink: Recipe {
            label: "shrink",
            shader: &bloom_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_shrink", HDR_FORMAT, None)),
            layouts: &[source],
            draws_chunks: false,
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
            draws_chunks: false,
            cull: None,
            depth: None,
        }
        .build(device),
        finish: Recipe {
            label: "finish",
            shader: &final_shader,
            vertex: "vs_fullscreen",
            fragment: Some(("fs_final", format, None)),
            layouts: &[frame, screen, source],
            draws_chunks: false,
            cull: None,
            depth: None,
        }
        .build(device),
        crosshair: Recipe {
            label: "crosshair",
            shader: &final_shader,
            vertex: "vs_crosshair",
            fragment: Some(("fs_crosshair", format, invert)),
            layouts: &[frame, screen, source],
            draws_chunks: false,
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
        scene: &Scene,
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

    /// Takes pictures of the world. Run it with the PICTURES environment variable set to
    /// the folder to save them in.
    #[test]
    #[ignore = "writes files and needs a graphics card"]
    fn take_pictures() {
        let folder = std::env::var("PICTURES").expect("set PICTURES to an output folder");
        let folder = std::path::Path::new(&folder);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&options)).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let mut scene = Scene::new(&device, &queue, FORMAT, SIZE);

        let mut world = World::new(crate::SEED);
        let start = world.start();
        let mut last_change = Instant::now();
        while last_change.elapsed() < Duration::from_secs(1) {
            for update in world.update(start, 0.0) {
                last_change = Instant::now();
                match update {
                    MeshUpdate::Upload(pos, mesh) => scene.upload_chunk(&device, pos, &mesh),
                    MeshUpdate::Remove(pos) => scene.remove_chunk(pos),
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }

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
        for (name, position, direction, time_of_day, underwater) in views {
            let camera = Camera::looking_at(position, position + direction);
            let moment = Moment {
                camera: &camera,
                time: 20.0,
                time_of_day,
                underwater,
            };
            let clock = Instant::now();
            let path = folder.join(name).with_extension("bmp");
            take_picture(&device, &queue, &scene, &moment, &path);
            println!("{name}: {:?}", clock.elapsed());
        }
    }
}
