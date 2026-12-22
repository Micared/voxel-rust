use glam::IVec3;

use crate::chunk::Block;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Species {
    Oak,
    Pine,
    /// A tall rainforest tree.
    Kapok,
    Cactus,
}

#[derive(Clone, Copy)]
pub struct Tree {
    species: Species,
    /// Position of the lowest trunk block.
    base: IVec3,
    /// Number of trunk blocks.
    height: i32,
}

impl Tree {
    /// Furthest any tree spreads sideways from its trunk, in blocks.
    pub const MAX_RADIUS: i32 = 2;

    /// `variation` is any random number, and picks the tree's height.
    pub fn new(species: Species, base: IVec3, variation: i32) -> Self {
        let height = match species {
            Species::Oak => 4 + variation % 3,
            Species::Pine => 6 + variation % 5,
            Species::Kapok => 8 + variation % 6,
            Species::Cactus => 2 + variation % 3,
        };
        Self {
            species,
            base,
            height,
        }
    }

    /// Calls `place` with every block of the tree, trunk first.
    pub fn build(&self, mut place: impl FnMut(IVec3, Block)) {
        let trunk = match self.species {
            Species::Oak | Species::Pine | Species::Kapok => Block::Wood,
            Species::Cactus => Block::Cactus,
        };
        for y in 0..self.height {
            place(self.base + IVec3::Y * y, trunk);
        }

        match self.species {
            Species::Oak | Species::Kapok => {
                for y in self.height - 3..=self.height {
                    let radius = if y < self.height - 1 { 2 } else { 1 };
                    self.leaf_layer(y, radius, Block::OakLeaves, &mut place);
                }
            }
            Species::Pine => {
                // Wide and narrow layers take turns, up to a pointed tip.
                for y in 2..=self.height {
                    let from_top = self.height - y;
                    let radius = match from_top {
                        0 => 0,
                        n if n % 2 == 1 => 1,
                        _ => 2,
                    };
                    self.leaf_layer(y, radius, Block::PineLeaves, &mut place);
                }
            }
            Species::Cactus => {}
        }
    }

    fn leaf_layer(
        &self,
        y: i32,
        radius: i32,
        leaves: Block,
        place: &mut impl FnMut(IVec3, Block),
    ) {
        for z in -radius..=radius {
            for x in -radius..=radius {
                // Leave the corners off so trees look rounded.
                if radius > 0 && x.abs() == radius && z.abs() == radius {
                    continue;
                }
                place(self.base + IVec3::new(x, y, z), leaves);
            }
        }
    }
}
