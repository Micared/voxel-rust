use std::collections::HashMap;

use glam::IVec3;

use crate::{
    circuits::Part,
    mods,
    shape::Remains,
    textures::{Layer, Texture},
    water::CAPACITY,
};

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
    CoalOre,
    IronOre,
    CopperOre,
    GoldOre,
    DiamondOre,
    /// Shines with its own light.
    Crystal,
    Sand,
    Snow,
    Wood,
    OakLeaves,
    PineLeaves,
    Cactus,
    Ice,
    /// A block filled to the top with lava.
    Lava,
    /// Less than a full block of lava, with its amount from 1 to 63.
    LavaFlow(u8),
    Obsidian,
    /// Explodes once its fuse is lit.
    Tnt,
    Shale,
    Slate,
    Marble,
    Quartzite,
    Andesite,
    Salt,
    Clay,
    /// Tropical soil, rich in rust.
    RedSoil,
    Peat,
    Gravel,
    BandedIron,
    Sulfur,
    Planks,
    /// For making tools and armour.
    Workbench,
    /// For smelting and cooking.
    Furnace,
    /// Keeps the dark away, and whatever lives in it.
    Lamp,
    /// A spring, or part of a lake or sea. Never runs out.
    Water,
    /// Running water and its amount, from 1 to 64.
    Flow(u8),
    /// A block from a mod, by its number.
    Mod(u8),
    /// Part of an electric circuit, and its state.
    Part(Part, u8),
    /// Vehicles that are folded up for carrying. These never stand in the world.
    BuggyKit,
    BoatKit,
    PlaneKit,
    RocketKit,
}

/// Light that a block gives off by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shine {
    /// Like lava and fire.
    Warm,
    /// Like crystals.
    Violet,
}

/// How a block burns.
#[derive(Clone, Copy, Debug)]
pub struct Fuel {
    /// How long it lasts.
    pub seconds: f32,
    /// Chance to catch fire when a flame licks at it.
    pub catches: f32,
    /// What it leaves behind.
    pub leaves: Block,
}

impl Block {
    /// How it burns, if it does.
    pub fn fuel(self) -> Option<Fuel> {
        let (seconds, catches, leaves) = match self {
            // Green grass is damp, but that of the savanna is made to burn.
            Block::Grass | Block::ForestGrass => (3.0, 0.28, Block::Dirt),
            Block::DryGrass => (3.0, 0.55, Block::Dirt),
            Block::Wood => (16.0, 0.3, Block::Air),
            Block::Planks | Block::Workbench => (12.0, 0.4, Block::Air),
            Block::OakLeaves => (5.0, 0.7, Block::Air),
            // Full of resin.
            Block::PineLeaves => (5.0, 0.85, Block::Air),
            Block::Cactus => (8.0, 0.15, Block::Air),
            // It smoulders for a long time.
            Block::Peat => (40.0, 0.2, Block::Air),
            Block::Sulfur => (12.0, 0.5, Block::Air),
            Block::Mod(number) => return mods::get(number).fuel,
            _ => return None,
        };
        Some(Fuel {
            seconds,
            catches,
            leaves,
        })
    }

    /// Whether the blocks behind this one can be seen through it.
    pub fn is_see_through(self) -> bool {
        matches!(self, Block::Air | Block::LavaFlow(_)) || self.is_water()
    }

    /// The light it gives off. Lava isn't included, because how much depends on its heat.
    pub fn shine(self) -> Option<Shine> {
        match self {
            Block::Crystal => Some(Shine::Violet),
            Block::Lamp => Some(Shine::Warm),
            Block::Part(part, state) if part.shines(state) => Some(Shine::Warm),
            Block::Mod(number) => mods::get(number).shine,
            _ => None,
        }
    }

    pub fn is_lava(self) -> bool {
        matches!(self, Block::Lava | Block::LavaFlow(_))
    }

    /// How much lava there is, up to 64.
    pub fn lava_amount(self) -> i32 {
        match self {
            Block::Lava => CAPACITY,
            Block::LavaFlow(amount) => amount as i32,
            _ => 0,
        }
    }

    /// The block that holds some amount of lava.
    pub fn lava(amount: i32) -> Self {
        match amount {
            ..=0 => Block::Air,
            CAPACITY.. => Block::Lava,
            _ => Block::LavaFlow(amount as u8),
        }
    }

    /// The block to put down for someone who looks some way, because some have a front.
    pub fn turned(self, looking: glam::Vec3) -> Self {
        match self {
            Block::Part(part, state) => Block::Part(part, part.turned(state, looking)),
            _ => self,
        }
    }

    /// Whether it's a vehicle to unfold instead of something to build with.
    pub fn is_kit(self) -> bool {
        matches!(self, Block::BuggyKit | Block::BoatKit | Block::PlaneKit | Block::RocketKit)
    }

    /// Whether it stops the player.
    pub fn is_solid(self) -> bool {
        !self.is_see_through() && self != Block::Lava
    }

    pub fn is_water(self) -> bool {
        matches!(self, Block::Water | Block::Flow(_))
    }

    /// Chance per second that running water washes this block away.
    pub fn erosion_chance(self) -> f32 {
        match self {
            Block::Sand | Block::Snow => 0.05,
            Block::Dirt => 0.03,
            // Roots hold the ground together.
            Block::Grass | Block::ForestGrass | Block::DryGrass => 0.02,
            Block::Sandstone => 0.004,
            // Salt dissolves outright, and carbonate rock does too, slowly.
            Block::Salt => 0.2,
            Block::Limestone | Block::Marble => 0.004,
            Block::Peat => 0.04,
            Block::RedSoil => 0.025,
            // Clay sticks together, and pebbles are heavy.
            Block::Clay | Block::Gravel => 0.015,
            Block::Sulfur => 0.006,
            Block::Shale => 0.003,
            Block::Slate => 0.001,
            Block::Andesite => 0.0005,
            Block::Quartzite | Block::BandedIron => 0.0002,
            // Coal is soft, so water picks it out of a cliff first.
            Block::CoalOre => 0.003,
            Block::Stone | Block::IronOre => 0.001,
            Block::Basalt | Block::CopperOre => 0.0005,
            Block::Granite | Block::GoldOre | Block::DiamondOre | Block::Obsidian => 0.0003,
            Block::Mod(number) => mods::get(number).erosion,
            _ => 0.0,
        }
    }

    /// Whether it's soil or sand, and not solid rock.
    pub fn is_loose(self) -> bool {
        if let Block::Mod(number) = self {
            return mods::get(number).is_loose;
        }
        matches!(
            self,
            Block::Sand
                | Block::Snow
                | Block::Dirt
                | Block::Grass
                | Block::ForestGrass
                | Block::DryGrass
                | Block::Clay
                | Block::RedSoil
                | Block::Peat
                | Block::Gravel
        )
    }

    pub fn is_leaves(self) -> bool {
        match self {
            Block::OakLeaves | Block::PineLeaves => true,
            Block::Mod(number) => mods::get(number).is_leafy,
            _ => false,
        }
    }

    /// Texture of a face that carving has laid bare inside the block.
    pub fn inner_texture(self, normal: IVec3) -> Option<Layer> {
        match self {
            Block::Grass | Block::ForestGrass | Block::DryGrass => Some(Texture::Dirt.into()),
            Block::Wood => Some(Texture::WoodEnd.into()),
            _ => self.texture(normal),
        }
    }

    /// Texture of the face that points along `normal`. Air has none.
    pub fn texture(self, normal: IVec3) -> Option<Layer> {
        // Picks between the textures for the top, sides and bottom.
        let faces = |top, side, bottom| match normal.y {
            1 => top,
            0 => side,
            _ => bottom,
        };
        let texture = match self {
            Block::Air => return None,
            Block::Mod(number) => {
                let [top, side, bottom] = mods::get(number).layers;
                return Some(match normal.y {
                    1 => top,
                    0 => side,
                    _ => bottom,
                });
            }
            Block::Part(part, state) => part.texture(state, normal),
            Block::Grass => faces(Texture::GrassTop, Texture::GrassSide, Texture::Dirt),
            Block::ForestGrass => faces(Texture::ForestTop, Texture::ForestSide, Texture::Dirt),
            Block::DryGrass => faces(Texture::DryTop, Texture::DrySide, Texture::Dirt),
            Block::Dirt => Texture::Dirt,
            Block::Stone => Texture::Stone,
            Block::Sandstone => Texture::Sandstone,
            Block::Limestone => Texture::Limestone,
            Block::Granite => Texture::Granite,
            Block::Basalt => Texture::Basalt,
            Block::CoalOre => Texture::CoalOre,
            Block::IronOre => Texture::IronOre,
            Block::CopperOre => Texture::CopperOre,
            Block::GoldOre => Texture::GoldOre,
            Block::DiamondOre => Texture::DiamondOre,
            Block::Sand => Texture::Sand,
            Block::Snow => Texture::Snow,
            Block::Wood => faces(Texture::WoodEnd, Texture::Bark, Texture::WoodEnd),
            Block::OakLeaves => Texture::OakLeaves,
            Block::PineLeaves => Texture::PineLeaves,
            Block::Cactus => faces(Texture::CactusTop, Texture::Cactus, Texture::CactusTop),
            Block::Crystal => Texture::Crystal,
            Block::Ice => Texture::Ice,
            Block::Lava | Block::LavaFlow(_) => Texture::Lava,
            Block::Obsidian => Texture::Obsidian,
            Block::Tnt => faces(Texture::TntEnd, Texture::TntSide, Texture::TntEnd),
            Block::Shale => Texture::Shale,
            Block::Slate => Texture::Slate,
            Block::Marble => Texture::Marble,
            Block::Quartzite => Texture::Quartzite,
            Block::Andesite => Texture::Andesite,
            Block::Salt => Texture::Salt,
            Block::Clay => Texture::Clay,
            Block::RedSoil => Texture::RedSoil,
            Block::Peat => Texture::Peat,
            Block::Gravel => Texture::Gravel,
            Block::BandedIron => Texture::BandedIron,
            Block::Sulfur => Texture::Sulfur,
            Block::Planks => Texture::Planks,
            Block::Workbench => faces(Texture::BenchTop, Texture::BenchSide, Texture::Planks),
            Block::Furnace => faces(Texture::FurnaceTop, Texture::FurnaceSide, Texture::FurnaceTop),
            Block::Lamp => Texture::Lamp,
            Block::BuggyKit => Texture::BuggyKit,
            Block::BoatKit => Texture::BoatKit,
            Block::PlaneKit => Texture::PlaneKit,
            Block::RocketKit => Texture::RocketKit,
            Block::Water | Block::Flow(_) => Texture::Water,
        };
        Some(texture.into())
    }
}

/// A full-height column of blocks. Positions inside it start at zero.
#[derive(Clone)]
pub struct Chunk {
    blocks: Box<[Block]>,
    /// Whether there is, or has been, anything to light up the surroundings.
    has_warm: bool,
    has_violet: bool,
    /// The solid part of carved blocks. Their hollow part is in `blocks`.
    remains: HashMap<IVec3, Remains>,
}

impl Chunk {
    pub fn empty() -> Self {
        let volume = (SIZE * SIZE * HEIGHT) as usize;
        Self {
            blocks: vec![Block::Air; volume].into_boxed_slice(),
            has_warm: false,
            has_violet: false,
            remains: HashMap::new(),
        }
    }

    pub fn remains(&self) -> &HashMap<IVec3, Remains> {
        &self.remains
    }

    /// Changes what's left of a carved block, whose position has to hold air or water.
    pub fn set_remains(&mut self, pos: IVec3, remains: Option<Remains>) {
        if let Some(remains) = remains {
            self.notice_light(remains.block);
        }
        match remains {
            Some(remains) => self.remains.insert(pos, remains),
            None => self.remains.remove(&pos),
        };
    }

    fn notice_light(&mut self, block: Block) {
        let shine = block.shine();
        self.has_warm |= block.is_lava() || shine == Some(Shine::Warm);
        self.has_violet |= shine == Some(Shine::Violet);
    }

    pub fn has_violet(&self) -> bool {
        self.has_violet
    }

    pub fn has_warm(&self) -> bool {
        self.has_warm
    }

    pub fn get(&self, pos: IVec3) -> Block {
        self.blocks[index(pos)]
    }

    /// The blocks along X at some height and depth.
    pub fn row(&self, y: i32, z: i32) -> &[Block] {
        let first = index(IVec3::new(0, y, z));
        &self.blocks[first..first + SIZE as usize]
    }

    /// Solid blocks also replace the remains of a carved one, but air and water only fill
    /// the hollow part.
    pub fn set(&mut self, pos: IVec3, block: Block) {
        self.blocks[index(pos)] = block;
        if !self.remains.is_empty() && !block.is_see_through() {
            self.remains.remove(&pos);
        }
        self.notice_light(block);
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
