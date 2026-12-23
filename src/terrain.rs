//! Combines geology, climate and plants into chunks.

use glam::{IVec2, IVec3, Vec2};

use crate::{
    caves::{CaveMap, Caves, Cavity, LAVA_LEVEL, Roof},
    chunk::{Block, Chunk, SIZE},
    climate::{Biome, Climate, Weather, sunny_side},
    geology::{Column, Geology, SEA_LEVEL, Vent},
    mods,
    noise::Noise,
    planet::Planet,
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

/// The newest rules for making land. Worlds stick to the ones they were made with, because
/// what's saved are changes to that land. The first edition can never change again.
pub const EDITION: u32 = 2;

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
    seed: u32,
    planet: Planet,
    edition: u32,
    geology: Geology,
    weather: Weather,
    caves: Caves,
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
        let landmarks = terrain
            .geology
            .landmarks(corner, corner + Self::WIDTH - 1);
        let columns = (0..Self::WIDTH * Self::WIDTH)
            .map(|i| {
                let spot = corner + IVec2::new(i % Self::WIDTH, i / Self::WIDTH);
                terrain.geology.column_among(&landmarks, spot)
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

    /// How fast the ground rises along X and Z.
    fn slope(&self, x: i32, z: i32) -> Vec2 {
        let height = |dx, dz| self.column(x + dx, z + dz).height as f32;
        let rise = Vec2::new(
            height(SLOPE_SPAN, 0) - height(-SLOPE_SPAN, 0),
            height(0, SLOPE_SPAN) - height(0, -SLOPE_SPAN),
        );
        rise / (2 * SLOPE_SPAN) as f32
    }
}

impl Terrain {
    pub fn new(seed: u32, edition: u32) -> Self {
        Self::of(seed, edition, Planet::default())
    }

    /// The same land when the planet is this many million years older.
    pub fn aged(&self, age: f64) -> Self {
        Self::of(self.seed, self.edition, Planet::new(age))
    }

    fn of(seed: u32, edition: u32, planet: Planet) -> Self {
        // Every new world after the end of this one is a different one.
        let world = seed.wrapping_add(planet.round().wrapping_mul(0x9E37_79B1));
        // No tree lives for ten thousand years.
        let forests = (planet.age() * 100.0) as u64 as u32;
        Self {
            seed,
            planet,
            edition,
            geology: Geology::new(world, edition, planet),
            weather: Weather::new(world, edition, planet),
            caves: Caves::new(world, planet.since()),
            detail: Noise::new(world.wrapping_add(30)).turned(planet.since() / 100.0),
            trees: Noise::new(world.wrapping_add(31).wrapping_add(forests.wrapping_mul(0x85EB_CA77))),
        }
    }

    pub fn planet(&self) -> Planet {
        self.planet
    }

    /// Surveys the caves under a chunk and the trees around it.
    fn cave_map(&self, survey: &Survey) -> CaveMap {
        let top = survey.columns.iter().map(|c| c.height).max().unwrap_or(0);
        self.caves.map(
            survey.origin - Tree::MAX_RADIUS,
            survey.origin + SIZE - 1 + Tree::MAX_RADIUS,
            top,
        )
    }

    fn cave_roof(&self, survey: &Survey, x: i32, z: i32) -> Roof {
        let lowest = (-2..=2)
            .flat_map(|dz| (-2..=2).map(move |dx| (x + dx, z + dz)))
            .map(|(x, z)| survey.column(x, z).height)
            .fold(i32::MAX, i32::min);
        let height = survey.column(x, z).height;
        self.caves.roof(x, z, height, lowest, lowest <= SEA_LEVEL)
    }

    /// Height of the topmost solid block at world position `x`, `z`, ignoring caves.
    pub fn surface(&self, x: i32, z: i32) -> i32 {
        self.geology.column(x, z).height
    }

    /// The nearest place to the start with some kind of block on the surface.
    #[cfg(test)]
    pub fn find(&self, wanted: Block) -> Option<IVec3> {
        use rayon::prelude::*;
        let start = self.start();
        let first = start.div_euclid(IVec2::splat(SIZE));
        (0..161 * 161)
            .into_par_iter()
            .filter_map(|i| {
                let chunk_pos = first + IVec2::new(i % 161 - 80, i / 161 - 80);
                let survey = Survey::new(self, chunk_pos);
                (0..64)
                    .map(|j| survey.origin + IVec2::new(j % 8, j / 8) * 4 + 2)
                    .filter_map(|spot| {
                        let ground = self.ground(&survey, spot.x, spot.y);
                        let height = ground.column.height;
                        let top = match ground.cover {
                            _ if ground.column.lava > 0 => Block::Lava,
                            Some(cover) => cover.top,
                            None => self.geology.rock(&ground.column, height),
                        };
                        (top == wanted).then_some(IVec3::new(spot.x, height, spot.y))
                    })
                    .min_by_key(|pos| (IVec2::new(pos.x, pos.z) - start).length_squared())
            })
            .min_by_key(|pos| (IVec2::new(pos.x, pos.z) - start).length_squared())
    }

    pub fn climate(&self, p: Vec2) -> Climate {
        self.weather.climate(&self.geology, p)
    }

    pub fn rough_height(&self, p: Vec2) -> f32 {
        self.geology.rough_height(p)
    }

    pub fn strain(&self, p: Vec2) -> f32 {
        self.geology.strain(p)
    }

    pub fn vents(&self, p: Vec2, radius: f32) -> Vec<Vent> {
        self.geology.vents(p, radius)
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
                let column = self.geology.column(spot.x, spot.y);
                (SEA_LEVEL + 4..SEA_LEVEL + 40).contains(&column.height) && !column.is_barren()
            })
            .unwrap_or(IVec2::ZERO)
    }

    /// Whether someone with nothing could make a living around the start: plenty of land,
    /// mild weather, and enough trees.
    pub fn is_good_start(&self) -> bool {
        use rayon::prelude::*;
        const LEAST_WOOD: usize = 60;
        let start = self.start();
        let is_land = |i: &i32| {
            let spot = start + IVec2::new(i % 9 - 4, i / 9 - 4) * 16;
            self.surface(spot.x, spot.y) > SEA_LEVEL
        };
        let temperature = self.climate(start.as_vec2()).temperature(self.surface(start.x, start.y) as f32);
        if !(4.0..27.0).contains(&temperature) || (0..81).filter(is_land).count() < 55 {
            return false;
        }
        let first = start.div_euclid(IVec2::splat(SIZE)) - 1;
        let wood = (0..9).into_par_iter().map(|i| {
            let chunk = self.generate(first + IVec2::new(i % 3, i / 3));
            let spots = (0..SIZE * SIZE).map(|i| IVec3::new(i % SIZE, 0, i / SIZE));
            let above = SEA_LEVEL..crate::chunk::HEIGHT;
            spots.flat_map(|spot| above.clone().map(move |y| spot.with_y(y)))
                .filter(|&pos| chunk.get(pos) == Block::Wood)
                .count()
        });
        wood.sum::<usize>() >= LEAST_WOOD
    }

    /// The surface somewhere, as far as the planet lets anything live on it.
    fn ground(&self, survey: &Survey, x: i32, z: i32) -> Ground {
        let mut ground = self.living_ground(survey, x, z);
        if self.planet.is_molten() {
            // A crust that has only just set.
            let is_glassy = self.detail.fractal(Vec2::new(x as f32, z as f32) / 11.0, 2) > 0.12;
            let top = if is_glassy { Block::Obsidian } else { Block::Basalt };
            ground.cover = Some(Cover { top, soil: Block::Basalt, depth: 5 });
            return ground;
        }
        if self.planet.suits_plants(ground.temperature) {
            return ground;
        }
        // Without plants there's no soil, only what's left of the rock. It rusts once there has
        // been oxygen in the air.
        let is_rusty = self.planet.since() > 0.0;
        if let Some(cover) = &mut ground.cover {
            for block in [&mut cover.top, &mut cover.soil] {
                *block = match *block {
                    Block::Grass | Block::DryGrass if is_rusty => Block::RedSoil,
                    Block::Grass | Block::ForestGrass | Block::Peat | Block::Dirt => Block::Gravel,
                    Block::DryGrass | Block::Limestone => Block::Sand,
                    Block::RedSoil if !is_rusty => Block::Sand,
                    other => other,
                };
            }
        }
        ground
    }

    fn living_ground(&self, survey: &Survey, x: i32, z: i32) -> Ground {
        let column = survey.column(x, z);
        let climate = survey.climate(x, z);
        let roughness = self.detail.fractal(Vec2::new(x as f32, z as f32) / 14.0, 2);
        let rise = survey.slope(x, z);
        let mut temperature = climate.temperature(column.height as f32) + roughness * 4.0;
        if self.edition > 1 {
            // Slopes that face the sun are warmer, so snow and trees reach different
            // heights on either side of a mountain.
            temperature -= rise.y.clamp(-1.0, 1.0) * sunny_side(z as f32) * 3.0;
        }
        let rainfall = climate.rainfall * (1.0 + roughness * 0.4);
        let biome = Biome::new(temperature, rainfall);

        let slope = rise.length() + roughness * 0.6;
        if self.edition > 1 {
            let mut ground = Ground {
                column,
                biome,
                temperature,
                cover: None,
            };
            ground.cover = self.soil(&ground, IVec2::new(x, z), slope, rainfall, roughness);
            return ground;
        }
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

    /// The ground that a climate makes out of rock. `rainfall` is in centimetres a year.
    fn soil(
        &self,
        ground: &Ground,
        spot: IVec2,
        slope: f32,
        rainfall: f32,
        roughness: f32,
    ) -> Option<Cover> {
        let height = ground.column.height;
        let t = ground.temperature;
        // Rock rots fastest where it's hot and wet, which makes for deep soil.
        let weathering = (t / 24.0).clamp(0.05, 1.2) * (rainfall / 130.0).clamp(0.1, 1.4);
        let depth = ((2.5 + 3.5 * weathering) * (1.0 - 0.6 * slope)).clamp(1.0, 7.0) as i32;
        let cover = |top, soil| Some(Cover { top, soil, depth });

        if ground.column.is_barren() {
            return None;
        }
        if height <= SEA_LEVEL + 1 {
            let deep = SEA_LEVEL - height;
            return if t > 21.0 && (3..12).contains(&deep) && roughness > 0.08 {
                // Corals build limestone in warm, sunlit water.
                cover(Block::Limestone, Block::Limestone)
            } else if deep >= 9 || deep >= 3 && roughness > 0.22 {
                // Clay is so fine that it only settles in still water.
                cover(Block::Clay, Block::Clay)
            } else if t < 1.0 || roughness < -0.3 {
                // Frost splits rock into pebbles.
                cover(Block::Gravel, Block::Gravel)
            } else {
                cover(Block::Sand, Block::Sand)
            };
        }
        if slope > BARE_SLOPE {
            return None;
        }
        if t < SNOW_TEMPERATURE {
            // Glaciers leave rubble behind.
            let soil = if roughness > 0.0 { Block::Gravel } else { Block::Dirt };
            return cover(Block::Snow, soil);
        }
        let is_low = height < SEA_LEVEL + 13 && slope < 0.35;
        let patch = self.detail.fractal(spot.as_vec2() / 90.0 + 50.0, 2);
        match ground.biome {
            Biome::Desert => {
                if is_low && patch > 0.12 && t > 10.0 {
                    // Water runs in, dries up, and leaves its salt behind.
                    cover(Block::Salt, Block::Clay)
                } else if slope > 0.55 || patch < -0.3 {
                    // Wind takes the sand and leaves the stones.
                    cover(Block::Gravel, Block::Gravel)
                } else {
                    cover(Block::Sand, Block::Sand)
                }
            }
            // Warm rain washes everything out of the soil but rusty iron and aluminium.
            Biome::Savanna if roughness > 0.3 => cover(Block::RedSoil, Block::RedSoil),
            Biome::Savanna => cover(Block::DryGrass, Block::RedSoil),
            Biome::Rainforest => cover(Block::ForestGrass, Block::RedSoil),
            Biome::Grassland => cover(Block::Grass, Block::Dirt),
            // Cold, soaked ground has too little oxygen for dead plants to rot.
            Biome::Tundra | Biome::Taiga | Biome::Forest
                if is_low && patch > 0.08 && rainfall > 30.0 =>
            {
                let is_bare = roughness > 0.1;
                let top = if is_bare { Block::Peat } else { Block::ForestGrass };
                cover(top, Block::Peat)
            }
            Biome::Tundra if roughness > 0.22 => cover(Block::Gravel, Block::Gravel),
            Biome::Tundra => cover(Block::Grass, Block::Dirt),
            Biome::Taiga | Biome::Forest => cover(Block::ForestGrass, Block::Dirt),
        }
    }

    pub fn generate(&self, chunk_pos: IVec2) -> Chunk {
        let mut chunk = Chunk::empty();
        let survey = Survey::new(self, chunk_pos);
        let caves = self.cave_map(&survey);
        let origin = survey.origin;
        let (sea, sea_level) = self.planet.sea();
        let has_water = self.planet.wetness() > 0.0 && sea == Block::Water;
        for z in 0..SIZE {
            for x in 0..SIZE {
                let ground = self.ground(&survey, origin.x + x, origin.y + z);
                let roof = self.cave_roof(&survey, origin.x + x, origin.y + z);
                let height = ground.column.height;
                let deposits = self
                    .geology
                    .deposits(&ground.column, origin.x + x, origin.y + z);
                for y in 0..=height {
                    let pos = IVec3::new(origin.x + x, y, origin.y + z);
                    let rock = self.geology.rock(&ground.column, y);
                    let filling = match caves.cavity(pos, roof, rock) {
                        _ if ground.column.is_throat() => None,
                        Cavity::Rock => None,
                        Cavity::Air => Some(Block::Air),
                        Cavity::Water => has_water.then_some(Block::Water),
                        Cavity::Lava => Some(Block::Lava),
                    };
                    if let Some(filling) = filling {
                        chunk.set(IVec3::new(x, y, z), filling);
                        continue;
                    }
                    let block = match ground.cover {
                        Some(cover) if y == height => cover.top,
                        Some(cover) if y >= height - cover.depth => cover.soil,
                        _ => {
                            let rock = self.geology.enrich(&ground.column, deposits, pos, rock);
                            mods::enrich(&self.detail, pos, rock)
                        }
                    };
                    chunk.set(IVec3::new(x, y, z), block);
                }
                for y in height + 1..=sea_level {
                    let is_frozen = has_water && y == sea_level && ground.temperature < SNOW_TEMPERATURE;
                    let block = if is_frozen { Block::Ice } else { sea };
                    chunk.set(IVec3::new(x, y, z), block);
                }
                for y in height + 1..=ground.column.lava {
                    chunk.set(IVec3::new(x, y, z), Block::Lava);
                }
                let drip = self.caves.drip(origin.x + x, origin.y + z);
                decorate_caves(&mut chunk, x, z, height, drip);
            }
        }
        self.plant_trees(&mut chunk, &survey, &caves);
        chunk
    }

    /// Grows every tree that reaches into the chunk, even if it's rooted next door.
    fn plant_trees(&self, chunk: &mut Chunk, survey: &Survey, caves: &CaveMap) {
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
                if !self.planet.suits_plants(ground.temperature) {
                    continue;
                }
                if let Some(species) = species(&ground, chance * 100 / 256) {
                    let base = IVec3::new(spot.x, ground.column.height + 1, spot.y);
                    // Nothing grows in mid-air over a cave entrance.
                    let root = base - IVec3::Y;
                    let rock = self.geology.rock(&ground.column, root.y);
                    if caves.is_open(root, self.cave_roof(survey, spot.x, spot.y), rock) {
                        continue;
                    }
                    Tree::new(species, base, variation)
                        .build(|pos, block| chunk.grow(pos - origin, block));
                }
            }
        }
    }
}

/// Adds dripstone and crystals to the caves in one column of a chunk. `drip` is the
/// length of the dripstone there.
fn decorate_caves(chunk: &mut Chunk, x: i32, z: i32, height: i32, drip: i32) {
    let at = |y| IVec3::new(x, y, z);
    let mut y = LAVA_LEVEL + 1;
    while y < height {
        if chunk.get(at(y)) != Block::Air {
            y += 1;
            continue;
        }
        let bottom = y;
        while y < height && chunk.get(at(y)) == Block::Air {
            y += 1;
        }
        let gap = y - bottom;
        let (floor, ceiling) = (chunk.get(at(bottom - 1)), chunk.get(at(y)));
        // Water seeping through these rocks carries minerals, and leaves them behind.
        let drips = matches!(
            ceiling,
            Block::Limestone | Block::Marble | Block::Sandstone | Block::Stone | Block::Shale
        );
        if gap >= 5 && drips && y < height - 3 {
            let length = drip.min((gap - 1) / 2);
            for i in 0..length {
                chunk.set(at(y - 1 - i), Block::Limestone);
            }
            // The drops leave a shorter one where they land.
            if floor.is_solid() {
                for i in 0..length - 1 {
                    chunk.set(at(bottom + i), Block::Limestone);
                }
            }
        }
        if floor == Block::Crystal && gap >= 3 {
            for i in 0..1 + (x * 5 + z * 3 + bottom) % 3 {
                if i < gap - 2 {
                    chunk.set(at(bottom + i), Block::Crystal);
                }
            }
        }
    }
}

/// What grows somewhere, if anything. `roll` is a random number below 100.
fn species(ground: &Ground, roll: i32) -> Option<Species> {
    let cover = ground.cover?;
    if matches!(cover.top, Block::Salt | Block::Gravel | Block::Peat) {
        return None;
    }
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

    /// Saved worlds only store what changed, so the land under them must never move.
    #[test]
    fn old_worlds_keep_their_land() {
        let digests: Vec<u64> = (0..120)
            .into_par_iter()
            .map(|i| {
                let terrain = Terrain::new(if i % 2 == 0 { crate::SEED } else { 987_654 }, 1);
                let spot = IVec2::new(i * 37 % 101 - 50, i * 53 % 151 - 60);
                let chunk = terrain.generate(spot);
                (0..HEIGHT * SIZE)
                    .flat_map(|j| chunk.row(j / SIZE, j % SIZE))
                    .fold(0xcbf2_9ce4_8422_2325, |hash, &block| {
                        let [number, _] = crate::save::encode_block(block);
                        (hash ^ number as u64).wrapping_mul(0x0100_0000_01b3)
                    })
            })
            .collect();
        let digest = digests.into_iter().fold(0u64, |all, one| all.rotate_left(5) ^ one);
        assert_eq!(digest, 15_565_686_551_385_188_275, "the land has changed");
    }

    #[test]
    fn every_new_rock_and_soil_forms_and_craters_hold_their_lava() {
        const KINDS: [Block; 12] = [
            Block::Shale,
            Block::Slate,
            Block::Marble,
            Block::Quartzite,
            Block::Andesite,
            Block::Salt,
            Block::Clay,
            Block::RedSoil,
            Block::Peat,
            Block::Gravel,
            Block::BandedIron,
            Block::Sulfur,
        ];
        let terrain = Terrain::new(crate::SEED, EDITION);
        let results: Vec<([usize; 12], usize)> = (0..70 * 70)
            .into_par_iter()
            .map(|i| {
                let chunk = terrain.generate(IVec2::new(i % 70 - 35, i / 70 - 35) * 3);
                let mut counts = [0; 12];
                let mut lava = 0;
                for i in 0..SIZE * SIZE * HEIGHT {
                    let pos = IVec3::new(i % SIZE, i / (SIZE * SIZE), i / SIZE % SIZE);
                    let block = chunk.get(pos);
                    if let Some(kind) = KINDS.iter().position(|&kind| kind == block) {
                        counts[kind] += 1;
                    }
                    if block == Block::Lava && pos.y > SEA_LEVEL {
                        lava += 1;
                        for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z, IVec3::NEG_Y] {
                            let next = pos + side;
                            if (0..SIZE).contains(&next.x) && (0..SIZE).contains(&next.z) {
                                assert_ne!(chunk.get(next), Block::Air, "lava leaks");
                            }
                        }
                    }
                }
                (counts, lava)
            })
            .collect();
        for (i, kind) in KINDS.into_iter().enumerate() {
            let total: usize = results.iter().map(|(counts, _)| counts[i]).sum();
            let chunks = results.iter().filter(|(counts, _)| counts[i] > 0).count();
            println!("{kind:?}: {:.1} per chunk, in {chunks} of 4900", total as f32 / 4900.0);
            assert!(total > 0, "{kind:?} never forms");
        }
        let craters = results.iter().filter(|(_, lava)| *lava > 0).count();
        println!("{craters} chunks with crater lava");
        assert!(craters > 0);
    }

    #[test]
    fn world_is_varied_and_fits() {
        let terrain = Terrain::new(crate::SEED, EDITION);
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
    fn every_ore_can_be_found() {
        const ORES: [Block; 6] = [
            Block::CoalOre,
            Block::IronOre,
            Block::CopperOre,
            Block::GoldOre,
            Block::DiamondOre,
            Block::Crystal,
        ];
        let terrain = Terrain::new(crate::SEED, EDITION);
        let start = terrain.start();
        let first = start.div_euclid(IVec2::splat(SIZE));
        // Every ore block near the start, and whether it shows in a cave or cliff.
        let found: Vec<(Block, IVec3, bool)> = (0..41 * 41)
            .into_par_iter()
            .flat_map_iter(|i| {
                let chunk_pos = first + IVec2::new(i % 41 - 20, i / 41 - 20);
                let chunk = terrain.generate(chunk_pos);
                let origin = IVec3::new(chunk_pos.x, 0, chunk_pos.y) * SIZE;
                (0..SIZE * SIZE * HEIGHT)
                    .map(|j| IVec3::new(j % SIZE, j / (SIZE * SIZE), j / SIZE % SIZE))
                    .filter_map(|pos| {
                        let block = chunk.get(pos);
                        ORES.contains(&block).then(|| {
                            let shows = [IVec3::X, IVec3::NEG_X, IVec3::Y, IVec3::Z, IVec3::NEG_Z]
                                .into_iter()
                                .map(|step| pos + step)
                                .filter(|p| p.x.min(p.z) >= 0 && p.x.max(p.z) < SIZE)
                                .any(|p| chunk.get(p) == Block::Air);
                            (block, origin + pos, shows)
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect();

        let middle = IVec3::new(start.x, terrain.surface(start.x, start.y), start.y);
        let mut counts = Vec::new();
        for ore in ORES {
            let all: Vec<_> = found.iter().filter(|(block, ..)| *block == ore).collect();
            let showing: Vec<_> = all.iter().filter(|(.., shows)| *shows).collect();
            let nearest = showing
                .iter()
                .map(|(_, pos, _)| *pos - middle)
                .min_by_key(|offset| offset.length_squared());
            println!(
                "{ore:?}: {:.1} per chunk, {} showing, nearest {nearest:?} from start",
                all.len() as f32 / (41.0 * 41.0),
                showing.len()
            );
            assert!(!showing.is_empty(), "{ore:?} is never exposed");
            counts.push(all.len());
        }
        let (coal, iron, gold, diamond) = (counts[0], counts[1], counts[3], counts[4]);
        assert!(coal > gold && iron > gold && gold > diamond, "wrong rarity: {counts:?}");
    }

    #[test]
    fn caves_are_common_dry_and_reachable() {
        let terrain = Terrain::new(crate::SEED, EDITION);
        let start = terrain.start();
        let first = start.div_euclid(IVec2::splat(SIZE));
        // For each chunk: rock and soil, hollow blocks, openings in the surface, and
        // those that drop straight down a long way.
        let results: Vec<(usize, usize, Vec<IVec2>, Vec<IVec2>)> = (0..41 * 41)
            .into_par_iter()
            .map(|i| {
                let chunk_pos = first + IVec2::new(i % 41 - 20, i / 41 - 20);
                let chunk = terrain.generate(chunk_pos);
                let (mut total, mut hollow) = (0, 0);
                let (mut openings, mut ravines) = (Vec::new(), Vec::new());
                for z in 0..SIZE {
                    for x in 0..SIZE {
                        let spot = chunk_pos * SIZE + IVec2::new(x, z);
                        let height = terrain.surface(spot.x, spot.y);
                        total += height as usize + 1;
                        for y in 0..=height {
                            let pos = IVec3::new(x, y, z);
                            if chunk.get(pos) != Block::Air {
                                continue;
                            }
                            hollow += 1;
                            for step in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z, IVec3::Y] {
                                let next = pos + step;
                                if (0..SIZE).contains(&next.x) && (0..SIZE).contains(&next.z) {
                                    assert_ne!(chunk.get(next), Block::Water, "leak at {spot}");
                                }
                            }
                        }
                        assert_ne!(chunk.get(IVec3::new(x, 0, z)), Block::Air);
                        if chunk.get(IVec3::new(x, height, z)) == Block::Air {
                            openings.push(spot);
                        }
                        let is_air = |y| chunk.get(IVec3::new(x, y, z)) == Block::Air;
                        if height > 25 && (height - 25..=height).all(is_air) {
                            ravines.push(spot);
                        }
                    }
                }
                (total, hollow, openings, ravines)
            })
            .collect();

        let total: usize = results.iter().map(|r| r.0).sum();
        let hollow: usize = results.iter().map(|r| r.1).sum();
        let share = hollow as f32 / total as f32;
        let ravines: Vec<IVec2> = results.iter().flat_map(|r| r.3.clone()).collect();
        let openings: Vec<IVec2> = results.into_iter().flat_map(|r| r.2).collect();
        let area = (41 * 41 * SIZE * SIZE) as f32;
        let nearest_to_start = |spots: &[IVec2]| {
            spots
                .iter()
                .map(|spot| *spot - start)
                .min_by_key(|offset| offset.length_squared())
        };
        let nearest = nearest_to_start(&openings);
        println!(
            "ravines over {:.2}% of the surface, nearest {:?} from start",
            ravines.len() as f32 / area * 100.0,
            nearest_to_start(&ravines),
        );
        assert!(!ravines.is_empty());
        println!(
            "{:.1}% hollow, {:.2}% of the surface open, nearest entrance {nearest:?} from start",
            share * 100.0,
            openings.len() as f32 / area * 100.0,
        );
        assert!((0.02..0.15).contains(&share));
        assert!(!openings.is_empty());
    }

    #[test]
    fn chunks_agree_along_their_borders() {
        let terrain = Terrain::new(crate::SEED, EDITION);
        let start = terrain.start().div_euclid(IVec2::splat(SIZE));
        let clock = Instant::now();
        let mut leaves_at_border = 0;
        for i in 0..40 {
            let west = start + IVec2::new(i * 5, i * 3);
            let (a, b) = (Survey::new(&terrain, west), Survey::new(&terrain, west + IVec2::X));
            let (caves_a, caves_b) = (terrain.cave_map(&a), terrain.cave_map(&b));
            // Both chunks look up the same strip on either side of the border.
            for z in 0..SIZE {
                for x in -Tree::MAX_RADIUS..Tree::MAX_RADIUS {
                    let (x, z) = (b.origin.x + x, b.origin.y + z);
                    let (left, right) = (terrain.ground(&a, x, z), terrain.ground(&b, x, z));
                    assert_eq!(left.column.height, right.column.height);
                    assert_eq!(left.biome, right.biome);
                    let roofs = (terrain.cave_roof(&a, x, z), terrain.cave_roof(&b, x, z));
                    for y in 0..=left.column.height {
                        let pos = IVec3::new(x, y, z);
                        let rock = terrain.geology.rock(&left.column, y);
                        assert_eq!(
                            caves_a.is_open(pos, roofs.0, rock),
                            caves_b.is_open(pos, roofs.1, rock)
                        );
                    }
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
    fn good_places_to_start_are_easy_to_find() {
        let clock = std::time::Instant::now();
        let good = (0..300u32).filter(|i| Terrain::new(i * 7919 + 3, EDITION).is_good_start()).count();
        println!("{good} of 300 seeds have a good start, {:?} each", clock.elapsed() / 300);
        assert!(good >= 12);
    }
    #[test]
    #[ignore = "writes a file"]
    fn draw_map() {
        let path = std::env::var("MAP").expect("set MAP to an output path");
        // AGE is how many million years to look ahead.
        let age = std::env::var("AGE").ok().and_then(|age| age.parse().ok()).unwrap_or(0.0);
        let terrain = Terrain::new(crate::SEED, EDITION).aged(age);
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
                        let (color, shade) = if ground.column.is_barren() {
                            ([255, 40, 0], 1.0)
                        } else if height <= SEA_LEVEL {
                            ([40, 100, 190], 1.0 - (SEA_LEVEL - height) as f32 / 70.0)
                        } else {
                            let color = match (ground.cover.map(|c| c.top), ground.biome) {
                                (None, _) => [130, 130, 130],
                                (Some(Block::Snow), _) => [240, 245, 255],
                                (Some(Block::Salt), _) => [255, 200, 220],
                                (Some(Block::Peat), _) => [70, 45, 30],
                                (Some(Block::Gravel), _) => [150, 140, 130],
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
