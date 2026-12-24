use std::{collections::{HashMap, HashSet}, sync::Arc};

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, IVec3, Mat4, Vec2, Vec3, Vec3Swizzles as _};

use crate::{
    chunk::{Block, Chunk, HEIGHT, SIZE, Shine},
    light::{self, Light, lets_light_through},
    shape::{self, CELLS, Remains},
    textures::{Layer, TINTED, Texture},
    visibility::{Links, SECTION_HEIGHT},
    water::LAKE_LEVEL,
};

const FACES: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    position: Vec3,
    normal: [i8; 3],
    /// How brightly the block itself glows with heat, from 0 to 1, or -1 for crystals.
    /// Like the rest, this is squeezed into a byte to save memory.
    heat: i8,
    /// Position on the texture, from 0 to 1, starting at its top left.
    uv: [u8; 2],
    /// How open the surroundings are, from 0 in a tight corner to 1 in the open.
    openness: u8,
    /// How much daylight gets here, from 0 deep in a cave to 1 under the sky.
    daylight: u8,
    texture: u16,
    /// Light from lava nearby, from 0 to 1.
    glow: u8,
    /// Light from crystals nearby, from 0 to 1.
    gleam: u8,
}

/// Stores a number from 0 to 1 in a byte.
fn pack(value: f32) -> u8 {
    (value * 255.0).round() as u8
}

/// Stores a number from -1 to 1 in a byte.
fn pack_signed(value: f32) -> i8 {
    (value * 127.0).round() as i8
}

/// Light on the four corners of a face.
struct Shade {
    openness: [f32; 4],
    daylight: [f32; 4],
    glow: [f32; 4],
    gleam: [f32; 4],
    heat: f32,
}

impl Vertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Snorm8x4,
            2 => Unorm8x4,
            3 => Uint16,
            4 => Unorm8x2,
        ],
    };
}

/// Makes even gentle slopes in water count as a clear direction to flow in.
const FLOW_SCALE: f32 = 3.0;
/// The corners of a face, anticlockwise from outside, as steps along its two directions.
const CORNERS: [(i32, i32); 4] = [(-1, -1), (1, -1), (1, 1), (-1, 1)];
/// Openness of a corner touched by 0, 1, 2 or 3 blocks.
const OPENNESS: [f32; 4] = [1.0, 0.76, 0.56, 0.38];

/// The two directions along a face.
fn face_directions(normal: IVec3) -> (IVec3, IVec3) {
    let u = normal.zxy();
    (u, normal.cross(u))
}

/// Where one section's part of a mesh ends, and how its sides are connected.
#[derive(Clone, Copy)]
pub struct Section {
    pub lit_end: u32,
    pub dark_end: u32,
    pub water_end: u32,
    pub links: Links,
}

/// How open each corner of a face is, with `front` the position that it looks out on. Blocks
/// next to a corner keep light out of it.
fn openness(front: IVec3, normal: IVec3, is_solid: impl Fn(IVec3) -> bool) -> [f32; 4] {
    let (u, v) = face_directions(normal);
    CORNERS.map(|(su, sv)| {
        let sides = [is_solid(front + u * su), is_solid(front + v * sv)];
        let blocks = match sides {
            // Whatever is behind two touching sides can't be seen.
            [true, true] => 3,
            [a, b] => a as usize + b as usize + is_solid(front + u * su + v * sv) as usize,
        };
        OPENNESS[blocks]
    })
}

#[derive(Default)]
pub struct MeshData {
    pub vertices: Vec<Vertex>,
    /// Triangles of solid blocks that get some daylight.
    pub lit: Vec<u32>,
    /// Those that get none. The sun never sees them, so they can't cast shadows.
    pub dark: Vec<u32>,
    /// Triangles of the water, which has to be drawn after everything solid.
    pub water: Vec<u32>,
    /// From the bottom up. Empty for things that aren't part of the world.
    pub sections: Vec<Section>,
}

/// A chunk and the eight around it, so faces and shading along the border come out right.
pub struct Neighborhood {
    /// Three rows of three, by Z and then X, with the chunk itself in the middle.
    chunks: [Arc<Chunk>; 9],
}

impl Neighborhood {
    /// Gathers the chunks with `chunk`, which finds one by its offset from the middle.
    /// Gives nothing if any of them is missing.
    pub fn gather(chunk: impl Fn(IVec2) -> Option<Arc<Chunk>>) -> Option<Self> {
        let chunks: Vec<_> = (0..9)
            .map(|i| chunk(IVec2::new(i % 3 - 1, i / 3 - 1)))
            .collect::<Option<_>>()?;
        Some(Self {
            chunks: chunks.try_into().ok()?,
        })
    }

    /// Builds the visible faces of the centre chunk, in world coordinates. `hot` holds the
    /// brightness of blocks that glow with heat, by their position in the chunk, and `fires`
    /// has those in and around it that are burning.
    pub fn mesh(
        &self,
        chunk_pos: IVec2,
        hot: &HashMap<IVec3, f32>,
        fires: &HashSet<IVec3>,
    ) -> MeshData {
        Area::new(&self.chunks).mesh(chunk_pos, hot, fires)
    }
}

/// The blocks in a chunk and just around it in one list, which is much quicker to look
/// things up in than nine separate chunks.
struct Area {
    blocks: Vec<Block>,
    /// Everything from this height up is air, and out of reach of any glow.
    top: i32,
    has_warm: bool,
    has_violet: bool,
    /// What's left of carved blocks, and a quick way to tell where they are. Both are
    /// empty if there are none.
    remains: HashMap<IVec3, Remains>,
    is_carved: Vec<bool>,
}

/// Tells whether a block is a certain kind of liquid.
type Fluid = fn(Block) -> bool;

/// Keeps water a hair's breadth away from carved blocks, so the two don't flicker.
const WATER_GAP: f32 = 0.004;

impl Area {
    fn new(chunks: &[Arc<Chunk>; 9]) -> Self {
        let margin = light::MARGIN;
        let is_empty = |y: i32| {
            (0..SIZE).all(|z| {
                let mut rows = chunks.iter().map(|chunk| chunk.row(y, z));
                rows.all(|row| row.iter().all(|&block| block == Block::Air))
            })
        };
        let mut remains = HashMap::new();
        for (i, chunk) in (0..).zip(chunks) {
            let origin = IVec3::new(i % 3 - 1, 0, i / 3 - 1) * SIZE;
            let span = -margin..SIZE + margin;
            for (&pos, &left) in chunk.remains() {
                let pos = origin + pos;
                if span.contains(&pos.x) && span.contains(&pos.z) {
                    remains.insert(pos, left);
                }
            }
        }
        let highest = (0..HEIGHT).rev().find(|&y| !is_empty(y)).unwrap_or(0);
        let highest = remains.keys().map(|pos| pos.y).fold(highest, i32::max);
        let top = (highest + 1 + light::REACH).min(HEIGHT);
        let mut blocks = Vec::with_capacity((light::WIDTH * light::WIDTH * top) as usize);
        for y in 0..top {
            for z in -margin..SIZE + margin {
                let first = (z.div_euclid(SIZE) + 1) as usize * 3;
                let row = |i: usize| chunks[first + i].row(y, z.rem_euclid(SIZE));
                blocks.extend_from_slice(&row(0)[(SIZE - margin) as usize..]);
                blocks.extend_from_slice(row(1));
                blocks.extend_from_slice(&row(2)[..margin as usize]);
            }
        }
        let mut is_carved = Vec::new();
        if !remains.is_empty() {
            is_carved.resize(blocks.len(), false);
            for &pos in remains.keys() {
                is_carved[light::index(pos)] = true;
            }
        }
        Self {
            remains,
            is_carved,
            blocks,
            top,
            has_warm: chunks.iter().any(|chunk| chunk.has_warm()),
            has_violet: chunks.iter().any(|chunk| chunk.has_violet()),
        }
    }

    /// Looks up a block at most `light::MARGIN` outside the chunk.
    fn get(&self, pos: IVec3) -> Block {
        if pos.y < 0 {
            // Nobody sees the underside of the world, so pretend it's covered.
            return Block::Stone;
        }
        if pos.y >= self.top {
            return Block::Air;
        }
        self.blocks[light::index(pos)]
    }

    /// What's left of a block, if it's carved.
    fn remains(&self, pos: IVec3) -> Option<Remains> {
        if self.is_carved.is_empty()
            || !(0..self.top).contains(&pos.y)
            || !self.is_carved[light::index(pos)]
        {
            return None;
        }
        self.remains.get(&pos).copied()
    }

    /// Whether light gets from a block to the next one along `step`, as far as carved
    /// blocks are concerned.
    fn passes(&self, pos: IVec3, step: IVec3) -> bool {
        if self.is_carved.is_empty() {
            return true;
        }
        match (self.remains(pos), self.remains(pos + step)) {
            (None, None) => true,
            (from, to) => {
                let cells = |remains: Option<Remains>| remains.map_or(0, |remains| remains.cells);
                shape::passes(cells(from), cells(to), step)
            }
        }
    }

    /// Whether a cell is solid. Cells are counted from the corner of the chunk.
    fn is_cell_solid(&self, cell: IVec3) -> bool {
        let pos = cell.div_euclid(IVec3::splat(CELLS));
        match self.remains(pos) {
            Some(remains) => remains.cells & shape::bit(cell - pos * CELLS) != 0,
            None => !self.get(pos).is_see_through(),
        }
    }

    /// Height of the water or lava in a block, from 0 to 1, if there is any.
    fn fluid_height(&self, pos: IVec3, is_fluid: Fluid) -> Option<f32> {
        let block = self.get(pos);
        if !is_fluid(block) {
            return None;
        }
        if is_fluid(self.get(pos + IVec3::Y)) {
            return Some(1.0);
        }
        Some(match block {
            Block::Flow(amount) | Block::LavaFlow(amount) => {
                let cells = self.remains(pos).map_or(0, |remains| remains.cells);
                shape::surface(cells, amount as i32)
            }
            Block::Lava => 1.0,
            _ => LAKE_LEVEL,
        })
    }

    /// Height of water or lava where four blocks meet, which makes the surface slope smoothly
    /// from one to the next, and the direction it flows in there. `corner` is the lowest
    /// corner of the last of the four. Falls beside it don't pull the surface up.
    fn fluid_corner(&self, corner: IVec3, is_fluid: Fluid) -> (f32, Vec2) {
        let around: [IVec3; 4] = std::array::from_fn(|i| {
            let i = i as i32;
            corner + IVec3::new(i % 2 - 1, 0, i / 2 - 1)
        });
        let heights = around.map(|pos| self.fluid_height(pos, is_fluid));
        let (mut sum, mut count) = (0.0, 0.0);
        for (pos, height) in around.into_iter().zip(heights) {
            if let Some(height) = height
                && !is_fluid(self.get(pos + IVec3::Y))
            {
                sum += height;
                count += 1.0;
            }
        }
        let mean = if count > 0.0 { sum / count } else { 1.0 };
        // Running water slopes down towards dry ground instead of ending in a wall. Lava is
        // stiffer, so its edges stay steeper.
        let mut edge = (sum, count);
        let runs = |block| match block {
            Block::Flow(_) => Some(1.0),
            Block::LavaFlow(_) => Some(0.45),
            _ => None,
        };
        let slack = around
            .iter()
            .map(|&pos| self.get(pos))
            .filter(|&block| is_fluid(block))
            .find_map(runs);
        if let Some(slack) = slack {
            for pos in around {
                if self.get(pos) == Block::Air {
                    let cells = self.remains(pos).map_or(0, |remains| remains.cells);
                    edge.0 += shape::surface(cells, 0).min(mean) * slack;
                    edge.1 += slack;
                }
            }
        }
        let surface = if count > 0.0 { edge.0 / edge.1 } else { 1.0 };
        let [a, b, c, d] = heights.map(|height| height.unwrap_or(mean));
        let downhill = Vec2::new(a + c - b - d, a + b - c - d) * 0.5;
        (surface, downhill)
    }

    /// How deep still water is where four blocks meet, from 0 beside anything else to 1. The
    /// graphics card makes bigger waves where it's deep.
    fn water_depth(&self, corner: IVec3) -> f32 {
        const DEEP: i32 = 6;
        let least = (0..4).map(|i| {
            let top = corner + IVec3::new(i % 2 - 1, 0, i / 2 - 1);
            if self.get(top + IVec3::Y) != Block::Air {
                return 0;
            }
            (0..DEEP).take_while(|&y| self.get(top - IVec3::Y * y) == Block::Water).count() as i32
        });
        least.min().unwrap_or(0) as f32 / DEEP as f32
    }

    /// Adds the visible faces of the water or lava in a block. For lava, `glow` is its light
    /// and how brightly it glows.
    fn add_fluid(
        &self,
        mesh: &mut MeshData,
        origin: IVec3,
        pos: IVec3,
        sky: &Light,
        glow: Option<(&Light, f32)>,
    ) {
        let is_carved = self.remains(pos).is_some();
        let is_fluid: Fluid = if glow.is_some() {
            Block::is_lava
        } else {
            Block::is_water
        };
        // Water can't be seen through lava, but lava can be seen through water.
        let is_open = |block: Block| {
            block == Block::Air || glow.is_some() && block.is_see_through() && !is_fluid(block)
        };
        // Right below more of the same, it reaches all the way up.
        let is_full = is_fluid(self.get(pos + IVec3::Y));
        for normal in FACES {
            let neighbor = self.get(pos + normal);
            let visible = if normal == IVec3::Y {
                is_open(neighbor)
                    || (!is_fluid(neighbor)
                        && self.fluid_height(pos, is_fluid).is_some_and(|h| h < 1.0))
            } else {
                // The surface is continuous, so there's nothing to see between two blocks
                // of water, except where one falls into the other.
                is_open(neighbor)
                    || (normal.y == 0
                        && is_full
                        && self
                            .fluid_height(pos + normal, is_fluid)
                            .is_some_and(|h| h < 1.0))
            };
            if !visible {
                continue;
            }
            let gap = if is_carved || self.remains(pos + normal).is_some() {
                WATER_GAP
            } else {
                0.0
            };
            let (u, v) = face_directions(normal);
            let mut flows = [Vec2::ZERO; 4];
            let mut i = 0;
            let corners = CORNERS.map(|(su, sv)| {
                let mut corner = (normal + u * su + v * sv).as_vec3() * 0.5;
                if corner.y > 0.0 {
                    let meeting = pos + (corner + 0.5).with_y(0.0).as_ivec3();
                    if is_full {
                        corner.y = 0.5;
                    } else {
                        let (height, downhill) = self.fluid_corner(meeting, is_fluid);
                        corner.y = height - 0.5;
                        flows[i] = downhill;
                    }
                }
                i += 1;
                corner - normal.as_vec3() * gap
            });
            let shade = Shade {
                openness: [1.0; 4],
                daylight: self.light(sky, pos, normal),
                glow: glow.map_or([0.0; 4], |(light, _)| self.light(light, pos, normal)),
                gleam: [0.0; 4],
                heat: glow.map_or(0.0, |(_, heat)| heat),
            };
            if glow.is_some() {
                let is_dark = shade.daylight == [0.0; 4];
                let triangles = mesh.add_quad(origin + pos, corners, normal, Texture::Lava.into(), shade);
                if is_dark {
                    mesh.dark.extend(triangles);
                } else {
                    mesh.lit.extend(triangles);
                }
                continue;
            }
            let triangles = mesh.add_quad(origin + pos, corners, normal, Texture::Water.into(), shade);
            mesh.water.extend(triangles);
            if normal == IVec3::Y {
                // The surface always faces up, so its normal has room for the flow.
                let first = mesh.vertices.len() - 4;
                for (vertex, (su, sv)) in mesh.vertices[first..].iter_mut().zip(CORNERS) {
                    let corner = (normal + u * su + v * sv).as_vec3() * 0.5;
                    let meeting = pos + (corner + 0.5).with_y(0.0).as_ivec3();
                    vertex.openness = pack(self.water_depth(meeting));
                }
                for (vertex, flow) in mesh.vertices[first..].iter_mut().zip(flows) {
                    let flow = (flow * FLOW_SCALE).clamp_length_max(1.0);
                    vertex.normal = [pack_signed(flow.x), 127, pack_signed(flow.y)];
                }
            }
        }
    }

    /// How open each corner of a face is. Blocks next to a corner keep light out of it.
    fn openness(&self, pos: IVec3, normal: IVec3) -> [f32; 4] {
        openness(pos + normal, normal, |pos| !self.get(pos).is_see_through())
    }

    /// Adds the visible faces of what's left of a carved block.
    fn add_cells(
        &self,
        mesh: &mut MeshData,
        origin: IVec3,
        pos: IVec3,
        remains: Remains,
        lights: [Option<&Light>; 3],
    ) {
        for cell in shape::all_cells() {
            if remains.cells & shape::bit(cell) == 0 {
                continue;
            }
            for normal in FACES {
                let front = pos * CELLS + cell + normal;
                if self.is_cell_solid(front) {
                    continue;
                }
                let is_outside = front.div_euclid(IVec3::splat(CELLS)) != pos;
                let texture = if is_outside {
                    remains.block.texture(normal)
                } else {
                    remains.block.inner_texture(normal)
                };
                let Some(texture) = texture else {
                    continue;
                };
                let (u, v) = face_directions(normal);
                let corners = CORNERS.map(|(su, sv)| {
                    let corner = (normal + u * su + v * sv).as_vec3() * 0.5 + 0.5;
                    (cell.as_vec3() + corner) / CELLS as f32 - 0.5
                });
                let light = |light: Option<&Light>| {
                    let Some(light) = light else {
                        return [0.0; 4];
                    };
                    if !is_outside {
                        return [light.get(pos); 4];
                    }
                    // Blend between the corners of the whole block's face.
                    let whole = self.light(light, pos, normal);
                    corners.map(|corner| {
                        let across = corner.dot(u.as_vec3()) + 0.5;
                        let along = corner.dot(v.as_vec3()) + 0.5;
                        let near = whole[0] + (whole[1] - whole[0]) * across;
                        let far = whole[3] + (whole[2] - whole[3]) * across;
                        near + (far - near) * along
                    })
                };
                let [sky, lava, crystal] = lights;
                let shade = Shade {
                    openness: openness(front, normal, |cell| self.is_cell_solid(cell)),
                    daylight: light(sky),
                    glow: light(lava),
                    gleam: light(crystal),
                    heat: if remains.block.shine().is_some() { -1.0 } else { 0.0 },
                };
                let is_dark = shade.daylight == [0.0; 4];
                let triangles = mesh.add_quad(origin + pos, corners, normal, texture, shade);
                if is_dark {
                    mesh.dark.extend(triangles);
                } else {
                    mesh.lit.extend(triangles);
                }
            }
        }
    }


    /// Light at each corner of a face, averaged over the open blocks that touch it.
    fn light(&self, light: &Light,pos: IVec3, normal: IVec3) -> [f32; 4] {
        let (u, v) = face_directions(normal);
        let front = pos + normal;
        CORNERS.map(|(su, sv)| {
            let mut total = light.get(front);
            let mut count = 1.0;
            let mut add = |pos| {
                let is_open = lets_light_through(self.get(pos));
                if is_open {
                    total += light.get(pos);
                    count += 1.0;
                }
                is_open
            };
            let sides = [add(front + u * su), add(front + v * sv)];
            // Light can't get around two touching sides.
            if sides != [false, false] {
                add(front + u * su + v * sv);
            }
            total / count
        })
    }

    /// Light from the sky, from lava and fires, and from crystals. `kind` looks up what a block
    /// is made of, even if it's carved.
    fn lights(
        &self,
        fires: &HashSet<IVec3>,
        kind: impl Fn(IVec3) -> Block,
        passes: impl Fn(IVec3, IVec3) -> bool + Copy,
    ) -> [Option<Light>; 3] {
        let get = |pos| self.get(pos);
        let burns = !fires.is_empty();
        let is_warm = |pos| {
            self.get(pos).is_lava()
                || kind(pos).shine() == Some(Shine::Warm)
                || burns && fires.contains(&pos)
        };
        let is_violet = |pos| kind(pos).shine() == Some(Shine::Violet);
        [
            Some(Light::daylight(self.top, get, passes)),
            (self.has_warm || burns)
                .then(|| Light::glow(is_warm, 15, self.top, get, passes)),
            self.has_violet
                .then(|| Light::glow(is_violet, 11, self.top, get, passes)),
        ]
    }

    fn mesh(&self, chunk_pos: IVec2, hot: &HashMap<IVec3, f32>, fires: &HashSet<IVec3>) -> MeshData {
        let mut mesh = MeshData::default();
        // Hardly any chunk has carved blocks, and without them this is much quicker.
        let [sky, lava, crystal] = if self.is_carved.is_empty() {
            self.lights(fires, |pos| self.get(pos), |_, _| true)
        } else {
            // Crystals still shine after being carved.
            let kind = |pos| {
                let remains = self.remains(pos);
                remains.map_or(self.get(pos), |remains| remains.block)
            };
            self.lights(fires, kind, |pos, step| self.passes(pos, step))
        };
        let origin = IVec3::new(chunk_pos.x * SIZE, 0, chunk_pos.y * SIZE);

        for y in 0..HEIGHT {
            for z in 0..if y < self.top { SIZE } else { 0 } {
                for x in 0..SIZE {
                    let pos = IVec3::new(x, y, z);
                    let block = self.get(pos);
                    let remains = self.remains(pos);
                    if let Some(remains) = remains {
                        let lights = [sky.as_ref(), lava.as_ref(), crystal.as_ref()];
                        self.add_cells(&mut mesh, origin, pos, remains, lights);
                    }
                    if block == Block::Air {
                        continue;
                    }
                    if block.is_water() {
                        if let Some(sky) = &sky {
                            self.add_fluid(&mut mesh, origin, pos, sky, None);
                        }
                        continue;
                    }
                    // The crust gets darker as lava cools.
                    let lava_heat = || hot.get(&pos).map_or(1.0, |heat| heat.max(0.4));
                    if matches!(block, Block::LavaFlow(_)) {
                        if let (Some(sky), Some(lava)) = (&sky, &lava) {
                            let glow = Some((lava, lava_heat()));
                            self.add_fluid(&mut mesh, origin, pos, sky, glow);
                        }
                        continue;
                    }
                    for normal in FACES {
                        let visible = self.get(pos + normal).is_see_through();
                        if visible && let Some(texture) = block.texture(normal) {
                            let openness = self.openness(pos, normal);
                            let from = |light: &Option<Light>| {
                                light
                                    .as_ref()
                                    .map_or([0.0; 4], |light| self.light(light, pos, normal))
                            };
                            let heat = match block {
                                Block::Lava => lava_heat(),
                                _ if block.shine().is_some() => -1.0,
                                _ => hot.get(&pos).copied().unwrap_or(0.0),
                            };
                            let shade = Shade {
                                openness,
                                daylight: from(&sky),
                                glow: from(&lava),
                                gleam: from(&crystal),
                                heat,
                            };
                            let is_dark = shade.daylight == [0.0; 4];
                            let corners = mesh.add_face(origin + pos, normal, texture, shade);
                            if is_dark {
                                mesh.dark.extend(corners);
                            } else {
                                mesh.lit.extend(corners);
                            }
                        }
                    }
                }
            }
            if (y + 1) % SECTION_HEIGHT == 0 {
                let bottom = IVec3::Y * (y + 1 - SECTION_HEIGHT);
                mesh.sections.push(Section {
                    lit_end: mesh.lit.len() as u32,
                    dark_end: mesh.dark.len() as u32,
                    water_end: mesh.water.len() as u32,
                    links: Links::new(|pos| self.get(bottom + pos).is_see_through()),
                });
            }
        }
        mesh
    }
}

impl MeshData {
    /// Adds a box that isn't part of the block grid. Textures go in the order of `FACES`:
    /// positive X, negative X, up, down, positive Z and negative Z.
    pub fn add_box(
        &mut self,
        transform: Mat4,
        min: Vec3,
        max: Vec3,
        textures: [Texture; 6],
        daylight: f32,
    ) {
        self.add_shape(transform, min, max, textures.map(|texture| texture as u16), daylight, 0.0);
    }

    /// The same with any textures, by their number, and glowing by itself from 0 to 1.
    pub fn add_shape(
        &mut self,
        transform: Mat4,
        min: Vec3,
        max: Vec3,
        textures: [u16; 6],
        daylight: f32,
        heat: f32,
    ) {
        let (center, size) = ((min + max) * 0.5, max - min);
        for (normal, texture) in FACES.into_iter().zip(textures) {
            let (u, v) = face_directions(normal);
            let first = self.vertices.len() as u32;
            for (su, sv) in CORNERS {
                let corner = (normal + u * su + v * sv).as_vec3() * 0.5;
                let uv = if normal.y != 0 {
                    Vec2::new(corner.x, corner.z)
                } else if normal.x != 0 {
                    Vec2::new(corner.z, -corner.y)
                } else {
                    Vec2::new(corner.x, -corner.y)
                };
                self.vertices.push(Vertex {
                    position: transform.transform_point3(center + corner * size),
                    normal: transform
                        .transform_vector3(normal.as_vec3())
                        .to_array()
                        .map(pack_signed),
                    heat: pack_signed(heat),
                    uv: (uv + 0.5).to_array().map(pack),
                    openness: pack(1.0),
                    daylight: pack(daylight),
                    texture,
                    glow: 0,
                    gleam: 0,
                });
            }
            self.lit.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
    }

    /// The same with a gray picture and any colour, as its hue, strength and lightness.
    pub fn add_tinted(
        &mut self,
        transform: Mat4,
        min: Vec3,
        max: Vec3,
        texture: Texture,
        daylight: f32,
        [hue, strength, light]: [f32; 3],
    ) {
        let first = self.vertices.len();
        self.add_shape(transform, min, max, [texture as u16 | TINTED; 6], daylight, 0.0);
        // Creatures don't need the room for light from lava and crystals.
        let level = |value: f32| (value.clamp(0.0, 1.0) * 15.0).round() as u8;
        for vertex in &mut self.vertices[first..] {
            (vertex.glow, vertex.gleam) = (pack(hue.rem_euclid(1.0)), level(strength) << 4 | level(light));
        }
    }

    /// Adds something thin that lies on the ground, from its corner, in any colour. It may shine
    /// by itself. From far away, the top is enough.
    pub fn add_tile(&mut self, corner: Vec3, size: Vec3, daylight: f32, color: [f32; 3], shines: bool, has_sides: bool) {
        let level = |value: f32| (value.clamp(0.0, 1.0) * 15.0).round() as u8;
        let (hue, shade) = (pack(color[0].rem_euclid(1.0)), level(color[1]) << 4 | level(color[2]));
        for normal in FACES.into_iter().filter(|normal| *normal == IVec3::Y || has_sides && normal.y == 0) {
            let (u, v) = face_directions(normal);
            let first = self.vertices.len() as u32;
            for (su, sv) in CORNERS {
                let place = (normal + u * su + v * sv).as_vec3() * 0.5 + 0.5;
                let uv = if normal.y != 0 { Vec2::new(place.x, place.z) } else { Vec2::new(place.x + place.z - 0.5, 1.0 - place.y) };
                self.vertices.push(Vertex {
                    position: corner + place * size,
                    normal: normal.as_vec3().to_array().map(pack_signed),
                    heat: pack_signed(if shines { -1.0 } else { 0.0 }),
                    uv: uv.clamp(Vec2::ZERO, Vec2::ONE).to_array().map(pack),
                    openness: pack(if normal.y == 0 && place.y < 0.5 { 0.6 } else { 1.0 }),
                    daylight: pack(daylight),
                    texture: Texture::BareSkin as u16 | TINTED,
                    glow: hue,
                    gleam: shade,
                });
            }
            self.lit.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
    }

    /// Adds the four corners of a face and returns the indices of its two triangles.
    fn add_face(
        &mut self,
        block_pos: IVec3,
        normal: IVec3,
        texture: Layer,
        shade: Shade,
    ) -> [u32; 6] {
        let (u, v) = face_directions(normal);
        let corners = CORNERS.map(|(su, sv)| (normal + u * su + v * sv).as_vec3() * 0.5);
        self.add_quad(block_pos, corners, normal, texture, shade)
    }

    /// Adds any rectangle in a block. Its corners are relative to the block's middle.
    fn add_quad(
        &mut self,
        block_pos: IVec3,
        corners: [Vec3; 4],
        normal: IVec3,
        texture: Layer,
        shade: Shade,
    ) -> [u32; 6] {
        let openness = shade.openness;
        let center = block_pos.as_vec3() + 0.5;
        let first = self.vertices.len() as u32;
        for (i, corner) in corners.into_iter().enumerate() {
            // Side textures always stand upright.
            let uv = if normal.y != 0 {
                Vec2::new(corner.x, corner.z)
            } else if normal.x != 0 {
                Vec2::new(corner.z, -corner.y)
            } else {
                Vec2::new(corner.x, -corner.y)
            };
            // Two of the sides are mirrored, which only shows when there's writing on them.
            let is_mirrored = normal == IVec3::X || normal == IVec3::NEG_Z;
            let uv = if is_mirrored && texture.is_labelled() {
                uv * Vec2::new(-1.0, 1.0)
            } else {
                uv
            };
            self.vertices.push(Vertex {
                position: center + corner,
                normal: normal.as_vec3().to_array().map(pack_signed),
                heat: pack_signed(shade.heat),
                uv: (uv + 0.5).to_array().map(pack),
                openness: pack(openness[i]),
                daylight: pack(shade.daylight[i]),
                texture: texture.0,
                glow: pack(shade.glow[i]),
                gleam: pack(shade.gleam[i]),
            });
        }
        // Split the face along its brighter diagonal, so corner shading looks even.
        let triangles = if openness[0] + openness[2] < openness[1] + openness[3] {
            [1, 2, 3, 1, 3, 0]
        } else {
            [0, 1, 2, 0, 2, 3]
        };
        triangles.map(|i| first + i)
    }
}
