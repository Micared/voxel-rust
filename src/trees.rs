use glam::IVec3;

use crate::{
    chunk::Block,
    evolution::{Crown, Plant},
};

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
    /// What it has evolved into, for land where plants do that, and a random number.
    plant: Option<Plant>,
    variation: i32,
}

impl Tree {
    /// Furthest any tree spreads sideways from its trunk, in blocks.
    pub const MAX_RADIUS: i32 = 4;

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
            plant: None,
            variation,
        }
    }

    /// One tree of a species that has evolved.
    pub fn evolved(plant: Plant, base: IVec3, variation: i32) -> Self {
        let size = 0.75 + 0.5 * (variation % 16) as f32 / 15.0;
        let height = (plant.height * size).round().max(1.0) as i32;
        Self { species: Species::Oak, base, height, plant: Some(plant), variation }
    }

    fn build_plant(&self, plant: Plant, mut place: impl FnMut(IVec3, Block)) {
        let (height, variation) = (self.height, self.variation);
        if plant.is_succulent {
            for y in 0..height {
                place(self.base + IVec3::Y * y, Block::Cactus);
            }
            let reach = if plant.spread > 2.6 { 2 } else { 1 };
            let arms = if height > 3 { variation % 4 } else { 0 };
            for (i, side) in (0..arms).zip([IVec3::X, IVec3::Z, IVec3::NEG_X, IVec3::NEG_Z]) {
                let joint = self.base + IVec3::Y * (height / 2 - i % 2);
                for step in 1..=reach {
                    place(joint + side * step, Block::Cactus);
                }
                for up in 1..=1 + (variation / 4 + i) % 2 {
                    place(joint + side * reach + IVec3::Y * up, Block::Cactus);
                }
            }
            return;
        }
        // The tallest ones need more than one block to stand on.
        let trunk = if height >= 13 { 2 } else { 1 };
        for y in 0..height {
            for i in 0..trunk * trunk {
                place(self.base + IVec3::new(i % trunk, y, i / trunk), Block::Wood);
            }
        }
        let leaves = if plant.has_needles { Block::PineLeaves } else { Block::OakLeaves };
        let depth = ((height as f32 * plant.depth).round() as i32).clamp(1, height);
        let lowest = (height - depth).max(if height > 3 { 2 } else { 0 });
        let mut disc = |y: i32, radius: f32| {
            let most = (radius.ceil() as i32).min(Self::MAX_RADIUS);
            for z in -most..=most {
                for x in -most..=most {
                    if ((x * x + z * z) as f32) <= (radius + 0.3).powi(2) {
                        place(self.base + IVec3::new(x, y, z), leaves);
                    }
                }
            }
        };
        for y in lowest..=height {
            let up = (y - lowest) as f32 / (height - lowest).max(1) as f32;
            let from_top = height - y;
            let bulge = |middle: f32| (1.0 - ((up - middle) * 1.5).powi(2)).max(0.12).sqrt();
            let radius = match plant.crown {
                // Wide and narrow layers take turns.
                Crown::Cone => plant.spread * (1.0 - 0.95 * up) * if from_top % 2 == 1 { 0.6 } else { 1.0 },
                Crown::Round => plant.spread * bulge(0.42),
                Crown::Weeping => plant.spread * bulge(0.7),
                Crown::Umbrella => match from_top {
                    0 => plant.spread * 0.7,
                    1 => plant.spread,
                    2 => plant.spread * 0.4,
                    _ => continue,
                },
                Crown::Tiers if from_top % 3 == 0 => plant.spread * (1.0 - 0.6 * up),
                Crown::Tiers => continue,
            };
            disc(y, radius);
        }
        if plant.crown == Crown::Weeping {
            let rim = plant.spread.round().min(4.0) as i32;
            for i in 0..(2 * rim + 1).pow(2) {
                let (x, z) = (i % (2 * rim + 1) - rim, i / (2 * rim + 1) - rim);
                let away = ((x * x + z * z) as f32).sqrt();
                if (away - plant.spread).abs() < 0.55 && (x * 3 + z * 5 + variation).rem_euclid(5) < 2 {
                    let long = (1 + (x * 7 + z * 13 + variation).rem_euclid(3) + depth / 4).min(height / 2);
                    for y in (height - 1 - long).max(1)..height {
                        place(self.base + IVec3::new(x, y, z), leaves);
                    }
                }
            }
        }
    }

    /// Calls `place` with every block of the tree, trunk first.
    pub fn build(&self, mut place: impl FnMut(IVec3, Block)) {
        if let Some(plant) = self.plant {
            return self.build_plant(plant, place);
        }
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
