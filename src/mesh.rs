use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, IVec3, Vec2, Vec3, Vec3Swizzles as _};

use crate::{
    chunk::{Block, Chunk, HEIGHT, SIZE},
    textures::Texture,
    water::FULL_STRENGTH,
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
    normal: Vec3,
    /// Position on the texture, from 0 to 1, starting at its top left.
    uv: Vec2,
    texture: u32,
    /// How open the surroundings are, from 0 in a tight corner to 1 in the open.
    openness: f32,
}

impl Vertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x3,
            2 => Float32x2,
            3 => Uint32,
            4 => Float32,
        ],
    };
}

/// Water at full strength sits slightly below the top of its block.
const WATER_TOP: f32 = 0.875;
/// Set on the texture number of anything that moves in the wind. Matches sway.wgsl.
const SWAYS: u32 = 256;
/// The corners of a face, anticlockwise from outside, as steps along its two directions.
const CORNERS: [(i32, i32); 4] = [(-1, -1), (1, -1), (1, 1), (-1, 1)];
/// Openness of a corner touched by 0, 1, 2 or 3 blocks.
const OPENNESS: [f32; 4] = [1.0, 0.76, 0.56, 0.38];

/// The two directions along a face.
fn face_directions(normal: IVec3) -> (IVec3, IVec3) {
    let u = normal.zxy();
    (u, normal.cross(u))
}

#[derive(Default)]
pub struct MeshData {
    pub vertices: Vec<Vertex>,
    /// Triangles of the solid blocks.
    pub solid: Vec<u32>,
    /// Triangles of the water, which has to be drawn after everything solid.
    pub water: Vec<u32>,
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

    /// Looks up a block at most one step outside the centre chunk.
    fn get(&self, pos: IVec3) -> Block {
        if pos.y < 0 {
            // Nobody sees the underside of the world, so pretend it's covered.
            return Block::Stone;
        }
        if pos.y >= HEIGHT {
            return Block::Air;
        }
        let row = pos.z.div_euclid(SIZE) + 1;
        let column = pos.x.div_euclid(SIZE) + 1;
        self.chunks[(row * 3 + column) as usize].get(IVec3::new(
            pos.x.rem_euclid(SIZE),
            pos.y,
            pos.z.rem_euclid(SIZE),
        ))
    }

    /// Height of a block's upper surface, from 0 to 1. Weaker water is shallower.
    fn top(&self, pos: IVec3) -> f32 {
        let block = self.get(pos);
        if !block.is_water() || self.get(pos + IVec3::Y).is_water() {
            return 1.0;
        }
        WATER_TOP * block.water_strength() as f32 / FULL_STRENGTH as f32
    }

    /// How open each corner of a face is. Blocks next to a corner keep light out of it.
    fn openness(&self, pos: IVec3, normal: IVec3) -> [f32; 4] {
        let (u, v) = face_directions(normal);
        let front = pos + normal;
        let is_solid = |pos| !self.get(pos).is_see_through();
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

    /// Builds the visible faces of the centre chunk, in world coordinates.
    pub fn mesh(&self, chunk_pos: IVec2) -> MeshData {
        let mut mesh = MeshData::default();
        let origin = IVec3::new(chunk_pos.x * SIZE, 0, chunk_pos.y * SIZE);

        for y in 0..HEIGHT {
            for z in 0..SIZE {
                for x in 0..SIZE {
                    let pos = IVec3::new(x, y, z);
                    let block = self.get(pos);
                    if block == Block::Air {
                        continue;
                    }
                    let is_water = block.is_water();
                    let top = self.top(pos);
                    for normal in FACES {
                        let neighbor = self.get(pos + normal);
                        let visible = if is_water {
                            // Between two water blocks, only a step down shows a side.
                            neighbor == Block::Air
                                || (normal.y == 0
                                    && neighbor.is_water()
                                    && self.top(pos + normal) < top)
                        } else {
                            neighbor.is_see_through()
                        };
                        if visible && let Some(texture) = block.texture(normal) {
                            let openness = if is_water {
                                [1.0; 4]
                            } else {
                                self.openness(pos, normal)
                            };
                            let corners =
                                mesh.add_face(origin + pos, normal, texture, top, openness);
                            if is_water {
                                mesh.water.extend(corners);
                            } else {
                                mesh.solid.extend(corners);
                            }
                        }
                    }
                }
            }
        }
        mesh
    }
}

impl MeshData {
    /// Adds the four corners of a face and returns the indices of its two triangles.
    /// `top` is the height of the block's upper surface, from 0 to 1.
    fn add_face(
        &mut self,
        block_pos: IVec3,
        normal: IVec3,
        texture: Texture,
        top: f32,
        openness: [f32; 4],
    ) -> [u32; 6] {
        let center = block_pos.as_vec3() + 0.5;
        let (u, v) = face_directions(normal);
        let first = self.vertices.len() as u32;
        let mut texture_number = texture as u32;
        if matches!(texture, Texture::OakLeaves | Texture::PineLeaves) {
            texture_number |= SWAYS;
        }

        for ((su, sv), openness) in CORNERS.into_iter().zip(openness) {
            let mut corner = (normal + u * su + v * sv).as_vec3() * 0.5;
            if corner.y > 0.0 {
                corner.y = top - 0.5;
            }
            // Side textures always stand upright.
            let uv = if normal.y != 0 {
                Vec2::new(corner.x, corner.z)
            } else if normal.x != 0 {
                Vec2::new(corner.z, -corner.y)
            } else {
                Vec2::new(corner.x, -corner.y)
            };
            self.vertices.push(Vertex {
                position: center + corner,
                normal: normal.as_vec3(),
                uv: uv + 0.5,
                texture: texture_number,
                openness,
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
