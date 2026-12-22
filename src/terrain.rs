//! Combines geology, climate and plants into chunks.

use glam::{IVec2, IVec3, Vec2};

use crate::{
    chunk::{Block, Chunk, SIZE},
    climate::{Biome, Climate, Weather},
    geology::{Column, Geology, SEA_LEVEL},
    noise::Noise,
    trees::{Species, Tree},
};

/// The land is split into squares this wide, each with room for one tree.
const TREE_CELL: i32 = 6;
/// Distance over which steepness is measured, in blocks.
const SLOPE_SPAN: i32 = 2;
/// Loose soil slides off slopes steeper than this, in blocks up per block along.
const BARE_SLOPE: f32 = 1.1;
/// Snow stays on the ground all year below this temperature.
const SNOW_TEMPERATURE: f32 = -3.0;

/// The surface at one spot.
#[derive(Clone, Copy)]
struct Ground {
    column: Column,
    biome: Biome,
    temperature: f32,
    /// Topmost block and the blocks below it, or nothing where rock is exposed.
    cover: Option<Cover>,
}

#[derive(Clone, Copy)]
struct Cover {
    top: Block,
    soil: Block,
    depth: i32,
}

/// Decides what the world looks like before anyone changes it.
#[derive(Clone, Copy)]
pub struct Terrain {
    geology: Geology,
    weather: Weather,
    /// Small-scale noise that roughens the edges between surfaces.
    detail: Noise,
    trees: Noise,
}

/// The land and climate of one chunk, worked out once and then looked up many times.
struct Survey {
    origin: IVec2,
    columns: Vec<Column>,
    /// Climate at the chunk's surrounding grid corners. It changes slowly, so
    /// everything in between is blended.
    climates: [Climate; 16],
}

impl Survey {
    /// Trees rooted next door are looked up as well, along with their slopes.
    const MARGIN: i32 = Tree::MAX_RADIUS + SLOPE_SPAN;
    const WIDTH: i32 = SIZE + 2 * Self::MARGIN;

    fn new(terrain: &Terrain, chunk_pos: IVec2) -> Self {
        let origin = chunk_pos * SIZE;
        let corner = origin - Self::MARGIN;
        let columns = (0..Self::WIDTH * Self::WIDTH)
            .map(|i| {
                terrain
                    .geology
                    .column(corner.x + i % Self::WIDTH, corner.y + i / Self::WIDTH)
            })
            .collect();
        let climates = std::array::from_fn(|i| {
            let offset = IVec2::new(i as i32 % 4 - 1, i as i32 / 4 - 1);
            terrain
                .weather
                .climate(&terrain.geology, (origin + offset * SIZE).as_vec2())
        });
        Self {
            origin,
            columns,
            climates,
        }
    }

    fn column(&self, x: i32, z: i32) -> Column {
        let local = IVec2::new(x, z) - self.origin + Self::MARGIN;
        self.columns[(local.y * Self::WIDTH + local.x) as usize]
    }

    fn climate(&self, x: i32, z: i32) -> Climate {
        let grid = (IVec2::new(x, z) - self.origin).as_vec2() / SIZE as f32 + 1.0;
        let cell = grid.floor();
        let t = grid - cell;
        let first = cell.y as usize * 4 + cell.x as usize;
        let near = self.climates[first].lerp(self.climates[first + 1], t.x);
        let far = self.climates[first + 4].lerp(self.climates[first + 5], t.x);
        near.lerp(far, t.y)
    }

    fn slope(&self, x: i32, z: i32) -> f32 {
        let height = |dx, dz| self.column(x + dx, z + dz).height as f32;
        let rise = Vec2::new(
            height(SLOPE_SPAN, 0) - height(-SLOPE_SPAN, 0),
            height(0, SLOPE_SPAN) - height(0, -SLOPE_SPAN),
        );
        rise.length() / (2 * SLOPE_SPAN) as f32
    }
}

impl Terrain {
    pub fn new(seed: u32) -> Self {
        Self {
            geology: Geology::new(seed),
            weather: Weather::new(seed),
            detail: Noise::new(seed.wrapping_add(30)),
            trees: Noise::new(seed.wrapping_add(31)),
        }
    }

    /// Height of the topmost solid block at world position `x`, `z`.
    pub fn surface(&self, x: i32, z: i32) -> i32 {
        self.geology.column(x, z).height
    }

    /// Finds dry land near the middle of the world.
    pub fn start(&self) -> IVec2 {
        const STEP: i32 = 24;
        (0..400)
            .flat_map(|ring: i32| {
                (-ring..=ring)
                    .flat_map(move |a| {
                        [
                            IVec2::new(a, -ring),
                            IVec2::new(a, ring),
                            IVec2::new(-ring, a),
                            IVec2::new(ring, a),
                        ]
                    })
                    .map(|spot| spot * STEP)
            })
            .find(|spot| {
                (SEA_LEVEL + 4..SEA_LEVEL + 40).contains(&self.surface(spot.x, spot.y))
            })
            .unwrap_or(IVec2::ZERO)
    }

    fn ground(&self, survey: &Survey, x: i32, z: i32) -> Ground {
        let column = survey.column(x, z);
        let climate = survey.climate(x, z);
        let roughness = self.detail.fractal(Vec2::new(x as f32, z as f32) / 14.0, 2);
        let temperature = climate.temperature(column.height as f32) + roughness * 4.0;
        let biome = Biome::new(temperature, climate.rainfall * (1.0 + roughness * 0.4));

        let slope = survey.slope(x, z) + roughness * 0.6;
        let cover = if column.height <= SEA_LEVEL + 1 {
            Some((Block::Sand, Block::Sand))
        } else if slope > BARE_SLOPE {
            None
        } else if temperature < SNOW_TEMPERATURE {
            Some((Block::Snow, Block::Dirt))
        } else {
            Some(match biome {
                Biome::Desert => (Block::Sand, Block::Sand),
                Biome::Savanna => (Block::DryGrass, Block::Dirt),
                Biome::Grassland | Biome::Tundra => (Block::Grass, Block::Dirt),
                Biome::Taiga | Biome::Forest | Biome::Rainforest => {
                    (Block::ForestGrass, Block::Dirt)
                }
            })
        };
        Ground {
            column,
            biome,
            temperature,
            // Soil gathers on the flat and thins out on slopes.
            cover: cover.map(|(top, soil)| Cover {
                top,
                soil,
                depth: (4.0 - 2.0 * slope).clamp(1.0, 4.0) as i32,
            }),
        }
    }

    pub fn generate(&self, chunk_pos: IVec2) -> Chunk {
        let mut chunk = Chunk::empty();
        let survey = Survey::new(self, chunk_pos);
        let origin = survey.origin;
        for z in 0..SIZE {
            for x in 0..SIZE {
                let ground = self.ground(&survey, origin.x + x, origin.y + z);
                let height = ground.column.height;
                for y in 0..=height {
                    let block = match ground.cover {
                        Some(cover) if y == height => cover.top,
                        Some(cover) if y >= height - cover.depth => cover.soil,
                        _ => self.geology.rock(&ground.column, y),
                    };
                    chunk.set(IVec3::new(x, y, z), block);
                }
                for y in height + 1..=SEA_LEVEL {
                    chunk.set(IVec3::new(x, y, z), Block::Water);
                }
            }
        }
        self.plant_trees(&mut chunk, &survey);
        chunk
    }

    /// Grows every tree that reaches into the chunk, even if it's rooted next door.
    fn plant_trees(&self, chunk: &mut Chunk, survey: &Survey) {
        let first = survey.origin - Tree::MAX_RADIUS;
        let last = survey.origin + SIZE - 1 + Tree::MAX_RADIUS;
        let origin = IVec3::new(survey.origin.x, 0, survey.origin.y);
        for z in first.y.div_euclid(TREE_CELL)..=last.y.div_euclid(TREE_CELL) {
            for x in first.x.div_euclid(TREE_CELL)..=last.x.div_euclid(TREE_CELL) {
                let cell = IVec2::new(x, z);
                // Each byte of the hash makes one independent choice.
                let [x, z, chance, variation] =
                    self.trees.hash(cell).to_le_bytes().map(i32::from);
                // Staying off the cell's far edge keeps neighbouring trunks apart.
                let spot = cell * TREE_CELL + IVec2::new(x, z) % (TREE_CELL - 1);
                if spot.cmplt(first).any() || spot.cmpgt(last).any() {
                    continue;
                }
                let ground = self.ground(survey, spot.x, spot.y);
                if let Some(species) = species(&ground, chance * 100 / 256) {
                    let base = IVec3::new(spot.x, ground.column.height + 1, spot.y);
                    Tree::new(species, base, variation)
                        .build(|pos, block| chunk.grow(pos - origin, block));
                }
            }
        }
    }
}

/// What grows somewhere, if anything. `roll` is a random number below 100.
fn species(ground: &Ground, roll: i32) -> Option<Species> {
    let cover = ground.cover?;
    if ground.column.height <= SEA_LEVEL || (cover.top == Block::Sand) != (ground.biome == Biome::Desert) {
        return None;
    }
    let (species, percent) = match ground.biome {
        Biome::Tundra => return None,
        Biome::Taiga => (Species::Pine, 60),
        Biome::Grassland => (Species::Oak, 3),
        Biome::Forest => (Species::Oak, 70),
        // Cacti can't survive hard frosts.
        Biome::Desert if ground.temperature > 12.0 => (Species::Cactus, 6),
        Biome::Desert => return None,
        Biome::Savanna => (Species::Oak, 5),
        Biome::Rainforest => (Species::Kapok, 88),
    };
    (roll < percent).then_some(species)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use rayon::prelude::*;

    use super::*;
    use crate::chunk::HEIGHT;

    const BIOMES: [Biome; 7] = [
        Biome::Tundra,
        Biome::Taiga,
        Biome::Grassland,
        Biome::Forest,
        Biome::Desert,
        Biome::Savanna,
        Biome::Rainforest,
    ];

    #[test]
    fn world_is_varied_and_fits() {
        let terrain = Terrain::new(crate::SEED);
        // From pole to equator and a bit beyond, sampling one chunk in every 8 by 8.
        let chunks: Vec<IVec2> = (-14..34)
            .flat_map(|z| (-24..24).map(move |x| IVec2::new(x, z) * 8))
            .collect();
        let grounds: Vec<(IVec2, Ground)> = chunks
            .par_iter()
            .flat_map_iter(|&chunk| {
                let survey = Survey::new(&terrain, chunk);
                (0..16).map(move |i| {
                    let spot = chunk * SIZE + IVec2::new(i % 4, i / 4) * 8;
                    (spot, terrain.ground(&survey, spot.x, spot.y))
                })
            })
            .collect();

        let start = terrain.start();
        let height = |g: &Ground| g.column.height;
        let highest = grounds.iter().map(|(_, g)| height(g)).max().unwrap();
        let lowest = grounds.iter().map(|(_, g)| height(g)).min().unwrap();
        let land: Vec<_> = grounds.iter().filter(|(_, g)| height(g) > SEA_LEVEL).collect();
        let land_share = land.len() as f32 / grounds.len() as f32;
        let bare = land.iter().filter(|(_, g)| g.cover.is_none()).count();
        println!("start {start}, heights {lowest} to {highest}");
        println!("land {:.0}%, bare rock on {bare} of {}", land_share * 100.0, land.len());
        for biome in BIOMES {
            let spots = land.iter().filter(|(_, g)| g.biome == biome);
            let share = spots.clone().count() as f32 / land.len() as f32;
            let nearest = spots
                .map(|(spot, _)| *spot - start)
                .min_by_key(|offset| offset.length_squared());
            println!("{biome:?}: {:.0}%, nearest {nearest:?} from start", share * 100.0);
            assert!(share > 0.02, "{biome:?} is too rare");
        }
        assert!((0.3..0.85).contains(&land_share));
        assert!(lowest > 4 && highest < HEIGHT - 16, "land is cut off");
    }

    #[test]
    fn chunks_agree_along_their_borders() {
        let terrain = Terrain::new(crate::SEED);
        let start = terrain.start().div_euclid(IVec2::splat(SIZE));
        let clock = Instant::now();
        let mut leaves_at_border = 0;
        for i in 0..40 {
            let west = start + IVec2::new(i * 5, i * 3);
            let (a, b) = (Survey::new(&terrain, west), Survey::new(&terrain, west + IVec2::X));
            // Both chunks look up the same strip on either side of the border.
            for z in 0..SIZE {
                for x in -Tree::MAX_RADIUS..Tree::MAX_RADIUS {
                    let (x, z) = (b.origin.x + x, b.origin.y + z);
                    let (left, right) = (terrain.ground(&a, x, z), terrain.ground(&b, x, z));
                    assert_eq!(left.column.height, right.column.height);
                    assert_eq!(left.biome, right.biome);
                }
            }
            let chunk = terrain.generate(west);
            leaves_at_border += (0..HEIGHT)
                .flat_map(|y| (0..SIZE).map(move |z| IVec3::new(SIZE - 1, y, z)))
                .filter(|&pos| {
                    matches!(chunk.get(pos), Block::OakLeaves | Block::PineLeaves)
                })
                .count();
        }
        println!("{:?} per chunk", clock.elapsed() / 120);
        assert!(leaves_at_border > 0, "no tree reaches a border");
    }

    /// Draws a map of the world. Run it with the MAP environment variable set to the
    /// path of the BMP file to write.
    #[test]
    #[ignore = "writes a file"]
    fn draw_map() {
        let path = std::env::var("MAP").expect("set MAP to an output path");
        let terrain = Terrain::new(crate::SEED);
        const CHUNKS: i32 = 200;
        const PER_CHUNK: i32 = 4;
        let width = CHUNKS * PER_CHUNK;
        let tiles: Vec<Vec<[u8; 3]>> = (0..CHUNKS * CHUNKS)
            .into_par_iter()
            .map(|i| {
                let chunk = IVec2::new(i % CHUNKS, i / CHUNKS) - IVec2::new(100, 80);
                let survey = Survey::new(&terrain, chunk);
                (0..PER_CHUNK * PER_CHUNK)
                    .map(|j| {
                        let step = SIZE / PER_CHUNK;
                        let spot = survey.origin + IVec2::new(j % PER_CHUNK, j / PER_CHUNK) * step;
                        let ground = terrain.ground(&survey, spot.x, spot.y);
                        let height = ground.column.height;
                        let shade = 0.55 + (height - SEA_LEVEL) as f32 / 160.0;
                        let (color, shade) = if height <= SEA_LEVEL {
                            ([40, 100, 190], 1.0 - (SEA_LEVEL - height) as f32 / 70.0)
                        } else {
                            let color = match (ground.cover.map(|c| c.top), ground.biome) {
                                (None, _) => [130, 130, 130],
                                (Some(Block::Snow), _) => [240, 245, 255],
                                (_, Biome::Tundra) => [170, 180, 150],
                                (_, Biome::Taiga) => [50, 110, 90],
                                (_, Biome::Grassland) => [140, 200, 90],
                                (_, Biome::Forest) => [50, 140, 50],
                                (_, Biome::Desert) => [240, 215, 130],
                                (_, Biome::Savanna) => [200, 180, 70],
                                (_, Biome::Rainforest) => [10, 100, 30],
                            };
                            (color, shade)
                        };
                        color.map(|c| (c as f32 * shade).clamp(0.0, 255.0) as u8)
                    })
                    .collect()
            })
            .collect();

        crate::bmp::write(path.as_ref(), width as u32, width as u32, |x, z| {
            let (x, z) = (x as i32, z as i32);
            let tile = &tiles[(z / PER_CHUNK * CHUNKS + x / PER_CHUNK) as usize];
            tile[(z % PER_CHUNK * PER_CHUNK + x % PER_CHUNK) as usize]
        });
    }
}
