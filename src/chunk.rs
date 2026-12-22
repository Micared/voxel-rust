use glam::IVec3;

use crate::{textures::Texture, water::FULL_STRENGTH};

/// Width and depth of a chunk, in blocks.
pub const SIZE: i32 = 32;
/// Height of a chunk, and so of the whole world, in blocks.
pub const HEIGHT: i32 = 192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Air,
    Grass,
    ForestGrass,
    DryGrass,
    Dirt,
    Stone,
    Sandstone,
    Limestone,
    Granite,
    Basalt,
    Sand,
    Snow,
    Wood,
    OakLeaves,
    PineLeaves,
    Cactus,
    /// A spring, or part of a lake or sea. Never runs out.
    Water,
    /// Running water and its strength, from 1 to 8.
    Flow(u8),
}

impl Block {
    /// Whether the blocks behind this one can be seen through it.
    pub fn is_see_through(self) -> bool {
        self == Block::Air || self.is_water()
    }

    pub fn is_water(self) -> bool {
        matches!(self, Block::Water | Block::Flow(_))
    }

    /// How strongly water flows out of this block, or zero if it isn't water.
    pub fn water_strength(self) -> u8 {
        match self {
            Block::Water => FULL_STRENGTH,
            Block::Flow(strength) => strength,
            _ => 0,
        }
    }

    /// Chance per second that running water washes this block away.
    pub fn erosion_chance(self) -> f32 {
        match self {
            Block::Sand | Block::Snow => 0.5,
            Block::Dirt => 0.25,
            Block::Grass | Block::ForestGrass | Block::DryGrass => 0.2,
            Block::Sandstone => 0.04,
            Block::Limestone => 0.02,
            Block::Stone => 0.01,
            Block::Basalt => 0.005,
            Block::Granite => 0.003,
            _ => 0.0,
        }
    }

    fn is_leaves(self) -> bool {
        matches!(self, Block::OakLeaves | Block::PineLeaves)
    }

    /// Texture of the face that points along `normal`. Air has none.
    pub fn texture(self, normal: IVec3) -> Option<Texture> {
        // Picks between the textures for the top, sides and bottom.
        let faces = |top, side, bottom| match normal.y {
            1 => top,
            0 => side,
            _ => bottom,
        };
        Some(match self {
            Block::Air => return None,
            Block::Grass => faces(Texture::GrassTop, Texture::GrassSide, Texture::Dirt),
            Block::ForestGrass => faces(Texture::ForestTop, Texture::ForestSide, Texture::Dirt),
            Block::DryGrass => faces(Texture::DryTop, Texture::DrySide, Texture::Dirt),
            Block::Dirt => Texture::Dirt,
            Block::Stone => Texture::Stone,
            Block::Sandstone => Texture::Sandstone,
            Block::Limestone => Texture::Limestone,
            Block::Granite => Texture::Granite,
            Block::Basalt => Texture::Basalt,
            Block::Sand => Texture::Sand,
            Block::Snow => Texture::Snow,
            Block::Wood => faces(Texture::WoodEnd, Texture::Bark, Texture::WoodEnd),
            Block::OakLeaves => Texture::OakLeaves,
            Block::PineLeaves => Texture::PineLeaves,
            Block::Cactus => faces(Texture::CactusTop, Texture::Cactus, Texture::CactusTop),
            Block::Water | Block::Flow(_) => Texture::Water,
        })
    }
}

/// A full-height column of blocks. Positions inside it start at zero.
#[derive(Clone)]
pub struct Chunk {
    blocks: Box<[Block]>,
}

impl Chunk {
    pub fn empty() -> Self {
        let volume = (SIZE * SIZE * HEIGHT) as usize;
        Self {
            blocks: vec![Block::Air; volume].into_boxed_slice(),
        }
    }

    pub fn get(&self, pos: IVec3) -> Block {
        self.blocks[index(pos)]
    }

    pub fn set(&mut self, pos: IVec3, block: Block) {
        self.blocks[index(pos)] = block;
    }

    /// Adds part of a tree without cutting into the ground. Positions outside the
    /// chunk are ignored, because the neighbouring chunk grows its own part.
    pub fn grow(&mut self, pos: IVec3, block: Block) {
        if !contains(pos) {
            return;
        }
        let current = self.get(pos);
        if current == Block::Air || (current.is_leaves() && !block.is_leaves()) {
            self.set(pos, block);
        }
    }
}

fn contains(pos: IVec3) -> bool {
    (0..SIZE).contains(&pos.x) && (0..HEIGHT).contains(&pos.y) && (0..SIZE).contains(&pos.z)
}

fn index(pos: IVec3) -> usize {
    debug_assert!(contains(pos));
    ((pos.y * SIZE + pos.z) * SIZE + pos.x) as usize
}
