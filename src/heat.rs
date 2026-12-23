//! Heat that spreads between blocks, and what it does to them.
//!
//! Only blocks that are hotter or colder than their surroundings are followed. All others
//! rest at the natural temperature of the place. Temperatures are in degrees Celsius.

use std::collections::HashMap;

use glam::IVec3;

use crate::{chunk::Block, mods, water::CAPACITY};

/// Temperature of lava that has just been placed, or that rises from deep underground.
pub const LAVA_TEMPERATURE: f32 = 1200.0;
/// Ice that is placed starts out this cold, so it has some cooling power to spend.
pub const PLACED_ICE_TEMPERATURE: f32 = -190.0;
/// Amount of water that a block of ice melts into, and the least that freezes into one.
pub const MELTED_ICE: u8 = 56;
const ENOUGH_FOR_ICE: u8 = 32;
/// Plants, peat and sulfur catch fire above this.
const IGNITES: f32 = 260.0;
/// Lava turns solid below this.
const SOLIDIFIES: f32 = 700.0;
/// Heat taken up by melting and given back by setting, as a change in temperature.
const MELTING_COST: f32 = 90.0;
/// Share of its heat loss that lava feels. Crystals that grow in it give off heat, which makes
/// up for the rest.
const LAVA_COOLING: f32 = 0.2;
/// How much faster the thinnest lava cools than a full block of it.
const MOST_COOLING: f32 = 1.5;
/// Differences smaller than this fade away.
const NOTICEABLE: f32 = 1.0;
/// Keeps the work per step within reason.
const MAX_CELLS: usize = 30_000;
/// Rock starts to glow at the first temperature, and is brightest at the second.
const GLOW_START: f32 = 480.0;
const GLOW_FULL: f32 = 1150.0;
/// Number of brightness steps, so small changes don't rebuild the chunk.
const GLOW_LEVELS: f32 = 6.0;

const NEIGHBORS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

#[derive(Default)]
pub struct Heat {
    cells: HashMap<IVec3, f32>,
    /// Glow of each block as it was last drawn.
    glowing: HashMap<IVec3, u8>,
}

impl Heat {
    /// Temperature of a block, or nothing if it has its natural one.
    pub fn get(&self, pos: IVec3) -> Option<f32> {
        self.cells.get(&pos).copied()
    }

    pub fn set(&mut self, pos: IVec3, temperature: f32) {
        self.cells.insert(pos, temperature);
    }

    pub fn remove(&mut self, pos: IVec3) {
        self.cells.remove(&pos);
    }

    pub fn retain(&mut self, keep: impl Fn(IVec3) -> bool) {
        self.cells.retain(|&pos, _| keep(pos));
        self.glowing.retain(|&pos, _| keep(pos));
    }

    /// Blocks hot enough to glow, with their brightness from 0 to 1.
    pub fn glowing(&self) -> impl Iterator<Item = (IVec3, f32)> {
        self.glowing
            .iter()
            .map(|(&pos, &level)| (pos, level as f32 / GLOW_LEVELS))
    }

    /// The same with the brightness in whole steps, the way the host tells others about it.
    pub fn glow_levels(&self) -> impl Iterator<Item = (IVec3, u8)> {
        self.glowing.iter().map(|(&pos, &level)| (pos, level))
    }

    /// Makes a block glow without following its heat, or stops that.
    pub fn set_glow(&mut self, pos: IVec3, level: u8) {
        if level == 0 {
            self.glowing.remove(&pos);
            self.cells.remove(&pos);
            return;
        }
        let share = (level as f32 / GLOW_LEVELS).min(1.0);
        self.glowing.insert(pos, level.min(GLOW_LEVELS as u8));
        self.cells.insert(pos, GLOW_START + (GLOW_FULL - GLOW_START) * share);
    }

    /// Lets heat flow for one step. Gives the blocks that turned into something else, and
    /// the positions where the glow changed. `ambient` is the natural temperature.
    pub fn step(
        &mut self,
        block: &impl Fn(IVec3) -> Option<Block>,
        ambient: &impl Fn(IVec3) -> f32,
    ) -> (Vec<(IVec3, Block)>, Vec<IVec3>) {
        let mut next = HashMap::with_capacity(self.cells.len());
        // Heat arriving in blocks that were at rest until now.
        let mut arriving: HashMap<IVec3, f32> = HashMap::new();
        for (&pos, &temperature) in &self.cells {
            let Some(here) = block(pos).filter(|&here| here != Block::Air) else {
                continue;
            };
            let mut change = 0.0;
            for neighbor in NEIGHBORS.map(|step| pos + step) {
                let Some(there) = block(neighbor) else {
                    continue;
                };
                if there == Block::Air {
                    // Hot things also lose heat by glowing.
                    let rate = 0.0012 * (1.0 + temperature.max(0.0) / 400.0);
                    change += (ambient(neighbor) - temperature) * rate;
                    continue;
                }
                let known = self.get(neighbor);
                if there.is_lava() && known.is_none() {
                    // Deep lava keeps to itself inside a crust.
                    continue;
                }
                let other = known.unwrap_or_else(|| at_rest(there, ambient(neighbor)));
                let rate = (conductivity(here) + conductivity(there)) * 0.5;
                let flow = (other - temperature) * rate;
                change += flow;
                if known.is_none() {
                    *arriving.entry(neighbor).or_default() -= flow;
                }
            }
            if here.is_lava() && change < 0.0 {
                // A thin layer has less heat to lose, so it sets sooner.
                let thinness = CAPACITY as f32 / here.lava_amount() as f32;
                change *= LAVA_COOLING * thinness.sqrt().min(MOST_COOLING);
            }
            next.insert(pos, temperature + change);
        }
        for (pos, change) in arriving {
            if change.abs() >= NOTICEABLE
                && next.len() < MAX_CELLS
                && let Some(here) = block(pos)
            {
                next.insert(pos, at_rest(here, ambient(pos)) + change);
            }
        }

        let mut changes = Vec::new();
        next.retain(|&pos, temperature| {
            let Some(mut here) = block(pos) else {
                return false;
            };
            let touches = |kind: fn(Block) -> bool| {
                NEIGHBORS
                    .into_iter()
                    .any(|step| block(pos + step).is_some_and(kind))
            };
            if let Some(new) = transform(here, temperature, touches) {
                changes.push((pos, new));
                here = new;
            }
            match here {
                Block::Air => false,
                Block::Lava | Block::LavaFlow(_) => true,
                // Ice somewhere warm has to melt before it can rest.
                Block::Ice if ambient(pos) > 0.0 => true,
                _ => (*temperature - at_rest(here, ambient(pos))).abs() >= NOTICEABLE,
            }
        });
        self.cells = next;

        let mut glowing = HashMap::new();
        for (&pos, &temperature) in &self.cells {
            let level = (glow(temperature) * GLOW_LEVELS).round() as u8;
            if level > 0 {
                glowing.insert(pos, level);
            }
        }
        let changed = glowing
            .keys()
            .chain(self.glowing.keys())
            .filter(|pos| glowing.get(pos) != self.glowing.get(pos))
            .copied()
            .collect();
        self.glowing = glowing;
        (changes, changed)
    }
}

fn glow(temperature: f32) -> f32 {
    ((temperature - GLOW_START) / (GLOW_FULL - GLOW_START)).clamp(0.0, 1.0)
}

/// Temperature of an undisturbed block.
pub fn at_rest(block: Block, ambient: f32) -> f32 {
    match block {
        Block::Lava | Block::LavaFlow(_) => LAVA_TEMPERATURE,
        // Below a frozen surface, water stays just above freezing.
        Block::Water | Block::Flow(_) => ambient.max(3.0),
        Block::Ice | Block::Snow => ambient.min(-1.0),
        _ => ambient,
    }
}

/// Share of a temperature difference that crosses over in one step.
fn conductivity(block: Block) -> f32 {
    match block {
        // Water carries heat away by moving.
        Block::Water | Block::Flow(_) => 0.035,
        Block::Ice => 0.02,
        Block::IronOre | Block::CopperOre | Block::GoldOre => 0.006,
        Block::DiamondOre => 0.012,
        // The fuse catches quickly.
        Block::Tnt => 0.03,
        Block::Wood | Block::OakLeaves | Block::PineLeaves | Block::Cactus => 0.004,
        Block::Snow | Block::Dirt | Block::Sand => 0.002,
        Block::Peat | Block::Clay | Block::RedSoil | Block::Gravel => 0.002,
        _ => 0.003,
    }
}

/// Where a kind of ground melts. Granite goes first, as it does in nature.
fn melting_point(block: Block) -> Option<f32> {
    Some(match block {
        Block::Granite | Block::GoldOre => 850.0,
        Block::Salt => 801.0,
        Block::Obsidian => 950.0,
        Block::Andesite | Block::Shale | Block::Slate => 1050.0,
        Block::Clay | Block::RedSoil | Block::Gravel => 1100.0,
        Block::Marble => 1250.0,
        Block::BandedIron => 1350.0,
        Block::Quartzite => 1600.0,
        Block::Stone | Block::CoalOre | Block::CopperOre => 1050.0,
        Block::Dirt => 1100.0,
        Block::Basalt => 1150.0,
        Block::Sandstone | Block::Limestone => 1250.0,
        Block::IronOre => 1350.0,
        Block::Sand | Block::Crystal => 1600.0,
        Block::DiamondOre => 3800.0,
        Block::Mod(number) => return mods::get(number).melts,
        _ => return None,
    })
}

/// What a block turns into at some temperature, if anything. Adjusts the temperature for
/// the heat that takes or gives. `touches` tells whether a kind of block is next to it.
fn transform(
    block: Block,
    temperature: &mut f32,
    touches: impl Fn(fn(Block) -> bool) -> bool,
) -> Option<Block> {
    let t = *temperature;
    match block {
        Block::Lava | Block::LavaFlow(_) if t < SOLIDIFIES => {
            *temperature += MELTING_COST;
            // Chilled quickly, it has no time to grow crystals and becomes glass.
            Some(if touches(Block::is_water) {
                Block::Obsidian
            } else {
                Block::Basalt
            })
        }
        Block::Ice if t > 1.0 => Some(if touches(|other| other == Block::Water) {
            Block::Water
        } else {
            Block::Flow(MELTED_ICE)
        }),
        Block::Snow if t > 1.0 => Some(Block::Flow(8)),
        Block::Water | Block::Flow(ENOUGH_FOR_ICE..) if t < 0.0 => Some(Block::Ice),
        Block::Flow(_) if t > 100.0 => Some(Block::Air),
        Block::Water if t > 100.0 => {
            // The rest of the heat leaves as steam.
            *temperature = 100.0;
            None
        }
        // These stay what they are, but reporting them tells the world to set them on fire.
        _ if block.fuel().is_some() && t > IGNITES => Some(block),
        // The same goes for lighting the fuse.
        Block::Tnt if t > 150.0 => Some(Block::Tnt),
        _ if melting_point(block).is_some_and(|melts| t > melts) => {
            *temperature -= MELTING_COST;
            Some(Block::Lava)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lab {
        blocks: HashMap<IVec3, Block>,
        heat: Heat,
        ambient: f32,
    }

    impl Lab {
        /// Ground up to and including height 0, and air above.
        fn new(ground: Block, ambient: f32) -> Self {
            let blocks = (0..21 * 21 * 21)
                .map(|i| IVec3::new(i % 21 - 10, i / 21 % 21 - 10, i / 441 - 10))
                .map(|pos| (pos, if pos.y <= 0 { ground } else { Block::Air }))
                .collect();
            Self {
                blocks,
                heat: Heat::default(),
                ambient,
            }
        }

        /// Runs a number of steps, and tells which kinds of block appeared.
        fn run(&mut self, steps: u32) -> Vec<Block> {
            let mut seen = Vec::new();
            for _ in 0..steps {
                let blocks = &self.blocks;
                let (changes, _) = self
                    .heat
                    .step(&|pos| blocks.get(&pos).copied(), &|_| self.ambient);
                for (pos, block) in changes {
                    self.blocks.insert(pos, block);
                    seen.push(block);
                }
            }
            seen
        }

        fn count(&self, kind: Block) -> usize {
            self.blocks.values().filter(|&&block| block == kind).count()
        }
    }

    #[test]
    fn a_strike_melts_rock_which_sets_as_basalt() {
        let mut lab = Lab::new(Block::Granite, 15.0);
        lab.heat.set(IVec3::ZERO, 3500.0);
        lab.run(8);
        assert!(lab.count(Block::Lava) >= 1);
        assert!(lab.heat.glowing().count() > 0);
        let mut steps = 8;
        while lab.count(Block::Lava) > 0 {
            lab.run(1);
            steps += 1;
            assert!(steps < 4000, "never cooled");
        }
        println!("lava lasted {steps} steps, left {} basalt", lab.count(Block::Basalt));
        assert!(steps > 60 && lab.count(Block::Basalt) >= 1);
    }

    #[test]
    fn water_chills_lava_to_obsidian() {
        let mut lab = Lab::new(Block::Water, 15.0);
        lab.blocks.insert(IVec3::ZERO, Block::Lava);
        lab.heat.set(IVec3::ZERO, LAVA_TEMPERATURE);
        lab.run(60);
        assert_eq!(lab.blocks[&IVec3::ZERO], Block::Obsidian);
    }

    #[test]
    fn ice_freezes_water_and_melts_when_spent() {
        let mut lab = Lab::new(Block::Water, 12.0);
        lab.blocks.insert(IVec3::ZERO, Block::Ice);
        lab.heat.set(IVec3::ZERO, PLACED_ICE_TEMPERATURE);
        let mut most = 0;
        for _ in 0..60 {
            lab.run(1);
            most = most.max(lab.count(Block::Ice));
        }
        println!("ice grew to {most} blocks");
        assert!(most > 1, "froze nothing");
        lab.run(2000);
        assert_eq!(lab.count(Block::Ice), 0);
        assert!(lab.heat.cells.is_empty(), "never came to rest");
    }
}
