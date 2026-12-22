//! The shape of the land: drifting plates, the mountains and trenches where they meet,
//! wear from weather, rivers, and the layers of rock underneath.

use glam::{IVec2, Vec2};

use crate::{
    chunk::{Block, HEIGHT},
    noise::Noise,
};

/// Height of the topmost water block in rivers, lakes and seas.
pub const SEA_LEVEL: i32 = 62;
const SEA: f32 = SEA_LEVEL as f32;

/// Typical distance between the middles of neighbouring plates, in blocks.
const PLATE_SIZE: f32 = 1300.0;
/// How abruptly one plate gives way to the next.
const PLATE_SHARPNESS: f32 = 12.0;
/// Continental crust is thick and light, so it floats higher than oceanic crust.
const CONTINENT_LEVEL: f32 = 11.0;
const OCEAN_LEVEL: f32 = -27.0;
/// Peaks above this height are worn down harder.
const PEAK_LEVEL: f32 = 150.0;

/// The land at one spot, before soil and plants.
#[derive(Clone, Copy, Default)]
pub struct Column {
    /// Height of the topmost solid block.
    pub height: i32,
    /// From 0 on a continent to 1 on the ocean floor.
    oceanic: f32,
    /// How hard the plates are pushing the land up, or pulling it down if negative.
    uplift: f32,
    /// How far the rock layers have been bent up or down here, in blocks.
    fold: f32,
}

#[derive(Clone, Copy)]
struct Plate {
    /// Middle of the plate, in units of `PLATE_SIZE`.
    center: Vec2,
    velocity: Vec2,
    is_oceanic: bool,
}

#[derive(Clone, Copy)]
pub struct Geology {
    plates: Noise,
    motion: Noise,
    warp: Noise,
    regions: Noise,
    hills: Noise,
    ridges: Noise,
    rivers: Noise,
    folds: Noise,
    layers: Noise,
}

impl Geology {
    pub fn new(seed: u32) -> Self {
        let noise = |n| Noise::new(seed.wrapping_add(n));
        Self {
            plates: noise(0),
            motion: noise(1),
            warp: noise(2),
            regions: noise(3),
            hills: noise(4),
            ridges: noise(5),
            rivers: noise(6),
            folds: noise(7),
            layers: noise(8),
        }
    }

    pub fn column(&self, x: i32, z: i32) -> Column {
        let p = Vec2::new(x as f32, z as f32);
        let (oceanic, uplift) = self.tectonics(p);
        let rising = uplift.max(0.0);

        let mut height = self.lowland(p, oceanic)
            + self.hills.eroded(p / 210.0, 5) * (22.0 + 26.0 * rising)
            + rising * (12.0 + 125.0 * self.ridges.ridges(p / 300.0, 6))
            + uplift.min(0.0) * 26.0;
        height = self.carve_river(p, height, rising);
        if height > PEAK_LEVEL {
            height = PEAK_LEVEL + (height - PEAK_LEVEL) * 0.4;
        }

        Column {
            // Leave room above the peaks for trees.
            height: (height as i32).clamp(4, HEIGHT - 16),
            oceanic,
            uplift,
            fold: self.folds.fractal(p / 170.0, 3) * (14.0 + 70.0 * rising),
        }
    }

    /// Height without local detail, which is all the weather cares about.
    pub fn rough_height(&self, p: Vec2) -> f32 {
        let (oceanic, uplift) = self.tectonics(p);
        self.lowland(p, oceanic) + uplift.max(0.0) * 60.0 + uplift.min(0.0) * 26.0
    }

    /// Height above the sea counts from here.
    pub fn sea_level() -> f32 {
        SEA
    }

    fn lowland(&self, p: Vec2, oceanic: f32) -> f32 {
        let crust = CONTINENT_LEVEL + (OCEAN_LEVEL - CONTINENT_LEVEL) * oceanic;
        SEA + crust + self.regions.fractal(p / 520.0, 4) * 34.0
    }

    /// How oceanic the crust is here, and how far colliding plates lift it.
    fn tectonics(&self, p: Vec2) -> (f32, f32) {
        // Bend the borders, because real plates don't have straight edges.
        let bend = Vec2::new(
            self.warp.fractal(p / 380.0, 3),
            self.warp.fractal(p / 380.0 + Vec2::new(91.7, 43.1), 3),
        );
        let p = (p + bend * 420.0) / PLATE_SIZE;
        let cell = p.floor().as_ivec2();

        // Each nearby plate's share of this spot. Near a border two plates share it,
        // and because the shares change smoothly, so does the land.
        let mut plates = [(0.0, None); 25];
        let mut total = 0.0;
        for (i, slot) in plates.iter_mut().enumerate() {
            let offset = IVec2::new(i as i32 % 5 - 2, i as i32 / 5 - 2);
            let plate = self.plate(cell + offset);
            let share = (-PLATE_SHARPNESS * plate.center.distance(p)).exp();
            total += share;
            *slot = (share, Some(plate));
        }
        let nearby: Vec<(f32, Plate)> = plates
            .into_iter()
            .filter_map(|(share, plate)| Some((share / total, plate?)))
            .filter(|&(share, _)| share > 0.0005)
            .collect();

        let mut oceanic = 0.0;
        let mut uplift = 0.0;
        for (i, &(share, plate)) in nearby.iter().enumerate() {
            if plate.is_oceanic {
                oceanic += share;
            }
            for &(other_share, other) in &nearby[i + 1..] {
                // Peaks at 1 on the border between the two.
                let contact = 4.0 * share * other_share;
                let toward_other = (other.center - plate.center).normalize_or_zero();
                let closing = (plate.velocity - other.velocity).dot(toward_other);
                uplift += contact
                    * match (plate.is_oceanic, other.is_oceanic) {
                        // Two continents crumple into high ranges, or tear into a rift.
                        (false, false) if closing > 0.0 => closing * 0.85,
                        (false, false) => closing * 0.6,
                        // Sea floor makes volcanic islands, or a low ridge.
                        (true, true) if closing > 0.0 => closing * 0.45,
                        (true, true) => -closing * 0.12,
                        // Sea floor dives under a continent, which leaves a trench
                        // offshore and raises mountains just inland.
                        (is_oceanic, _) if closing > 0.0 => {
                            let inland = if is_oceanic {
                                other_share - share
                            } else {
                                share - other_share
                            };
                            closing * (0.25 + 1.9 * inland).max(-0.8)
                        }
                        _ => 0.0,
                    };
            }
        }
        (oceanic, uplift.min(1.25))
    }

    fn plate(&self, cell: IVec2) -> Plate {
        let [x, y, crust, _] = self.plates.hash(cell).to_le_bytes().map(|b| b as f32 / 255.0);
        let [heading, speed, ..] = self.motion.hash(cell).to_le_bytes().map(|b| b as f32 / 255.0);
        Plate {
            center: cell.as_vec2() + 0.15 + 0.7 * Vec2::new(x, y),
            velocity: Vec2::from_angle(heading * std::f32::consts::TAU) * (0.3 + 0.7 * speed),
            is_oceanic: crust < 0.42,
        }
    }

    /// Cuts winding valleys down to the sea, except through high ground.
    fn carve_river(&self, p: Vec2, height: f32, rising: f32) -> f32 {
        let bed = SEA - 4.0;
        if height <= bed {
            return height;
        }
        let from_river = self.rivers.fractal(p / 1100.0, 4).abs();
        let valley_width = 0.04 + 0.06 * rising;
        let valley = 1.0 - smoothstep(0.004, valley_width, from_river);
        // Rivers die out on high ground, and in places on the plains, so they
        // don't join up into endless loops.
        let source = smoothstep(-0.12, 0.0, self.rivers.fractal(p / 800.0 + 500.0, 2));
        let reach = source * (1.0 - smoothstep(SEA + 28.0, SEA + 60.0, height));
        height + (bed - height) * valley * reach
    }

    /// The rock at height `y` in a column.
    pub fn rock(&self, column: &Column, y: i32) -> Block {
        if column.oceanic > 0.6 {
            return Block::Basalt;
        }
        // Collisions bring up granite that cooled deep inside the crust.
        let level = y as f32 + column.fold;
        if level < 26.0 + 75.0 * column.uplift.max(0.0) {
            return Block::Granite;
        }
        // Above it lie sediments, settled one layer at a time.
        let layer = (level / 6.0).floor() as i32;
        match self.layers.hash(IVec2::new(layer, 0)) % 5 {
            0 | 1 => Block::Sandstone,
            2 => Block::Limestone,
            _ => Block::Stone,
        }
    }
}

/// Rises smoothly from 0 at `low` to 1 at `high`.
pub fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
