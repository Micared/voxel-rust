//! Winding tunnels and large caverns, shaped by the rock they run through.

use glam::{IVec2, IVec3, Vec2, Vec3};

use crate::{chunk::Block, geology::smoothstep, noise::Noise};

/// Caves are worked out at points this far apart, and blended in between.
const SPACING: i32 = 4;
/// Size of the bends in tunnels, and of caverns. Both are wider than they are tall.
const TUNNEL_SCALE: Vec3 = Vec3::new(58.0, 36.0, 58.0);
const CAVERN_SCALE: Vec3 = Vec3::new(105.0, 44.0, 105.0);
/// Raising this makes tunnels wider.
const TUNNEL_WIDTH: f32 = 0.085;
/// Raising this makes caverns rarer.
const CAVERN_THRESHOLD: f32 = 0.45;

/// Caves up to this height are filled with lava from below.
pub const LAVA_LEVEL: i32 = 11;
/// Highest water block of underground lakes, and the rock that holds up their lowest one.
pub const LAKE_TOP: i32 = 29;
const LAKE_BED: i32 = 17;
/// Groundwater noise at the outer edge of a lake's rocky rim, and at its inner edge. The
/// rim is always a few blocks thick, so no lake can leak.
const RIM_OUTSIDE: f32 = 0.12;
const RIM_INSIDE: f32 = 0.16;

/// Half the width of the widest ravines at the top, in blocks, and how deep they reach.
const RAVINE_WIDTH: f32 = 5.0;
const RAVINE_FLOOR: i32 = 20;
const RAVINE_SCALE: f32 = 280.0;

/// What fills a position in the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cavity {
    Rock,
    Air,
    Water,
    Lava,
}

#[derive(Clone, Copy)]
pub struct Caves {
    /// A tunnel runs wherever both of these are close to zero.
    tunnels: [Noise; 2],
    caverns: Noise,
    entrances: Noise,
    groundwater: Noise,
    /// Ravines run where this is close to zero.
    ravines: Noise,
    drips: Noise,
}

impl Caves {
    /// `age` is in millions of years. Ravines and entrances move along with it.
    pub fn new(seed: u32, age: f64) -> Self {
        let noise = |n| Noise::new(seed.wrapping_add(n)).turned(age / 250.0);
        Self {
            tunnels: [noise(40), noise(41)],
            caverns: noise(42),
            entrances: noise(43),
            groundwater: noise(44),
            ravines: noise(45),
            drips: noise(46),
        }
    }

    /// Length of the dripstone that hangs from cave ceilings in a column, in blocks.
    /// Mostly zero. Long ones have shorter ones around them.
    pub fn drip(&self, x: i32, z: i32) -> i32 {
        let mut longest = 0;
        for dz in -1..=1i32 {
            for dx in -1..=1i32 {
                let hash = self.drips.hash(IVec2::new(x + dx, z + dz));
                if hash % 100 < 2 {
                    let length = 3 + (hash >> 8) as i32 % 6;
                    longest = longest.max(length - 3 * (dx.abs() + dz.abs()));
                }
            }
        }
        longest
    }

    /// Surveys the caves between two corners, up to `top`.
    pub fn map(&self, first: IVec2, last: IVec2, top: i32) -> CaveMap {
        let first = first.div_euclid(IVec2::splat(SPACING));
        let last = last.div_euclid(IVec2::splat(SPACING)) + 1;
        let origin = IVec3::new(first.x, 0, first.y);
        let size = IVec3::new(last.x, top / SPACING + 1, last.y) - origin + 1;
        let mut samples = Vec::with_capacity((size.x * size.y * size.z) as usize);
        for y in 0..size.y {
            for z in 0..size.z {
                for x in 0..size.x {
                    let p = ((origin + IVec3::new(x, y, z)) * SPACING).as_vec3();
                    samples.push(Vec3::new(
                        self.tunnels[0].perlin3(p / TUNNEL_SCALE),
                        self.tunnels[1].perlin3(p / TUNNEL_SCALE),
                        self.caverns.perlin3(p / CAVERN_SCALE),
                    ));
                }
            }
        }
        CaveMap {
            origin,
            size,
            samples,
        }
    }

    /// Describes the ground above the caves at one spot. `lowest` is the height of the
    /// lowest ground close by, and `is_wet` tells whether any of that is under water.
    pub fn roof(&self, x: i32, z: i32, height: i32, lowest: i32, is_wet: bool) -> Roof {
        let p = Vec2::new(x as f32, z as f32);
        let groundwater = self.groundwater.fractal(p / 150.0, 1);
        if is_wet {
            // Stay sealed, or the water would hang over an empty cave.
            return Roof {
                height: lowest,
                entrance: 0.0,
                groundwater,
                ravine_width: 0.0,
                ravine_offset: 0.0,
            };
        }
        let cracking = self.ravines.fractal(p / 310.0 + 200.0, 1);
        Roof {
            height,
            entrance: smoothstep(0.02, 0.2, self.entrances.fractal(p / 95.0, 2)),
            groundwater,
            ravine_width: RAVINE_WIDTH * smoothstep(0.0, 0.15, cracking),
            ravine_offset: self.ravines.fractal(p / RAVINE_SCALE, 3).abs() * RAVINE_SCALE * 0.8,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Roof {
    height: i32,
    /// From 0 where caves stay underground to 1 where they may break the surface.
    entrance: f32,
    /// How wet the deep rock is.
    groundwater: f32,
    /// Half the width of a ravine at its top, and the distance to its middle.
    ravine_width: f32,
    ravine_offset: f32,
}

pub struct CaveMap {
    /// In units of `SPACING`, like `size`.
    origin: IVec3,
    size: IVec3,
    samples: Vec<Vec3>,
}

impl CaveMap {
    /// What there is at a position, once water and lava have settled in the caves.
    pub fn cavity(&self, pos: IVec3, roof: Roof, rock: Block) -> Cavity {
        if !self.is_open(pos, roof, rock) {
            return Cavity::Rock;
        }
        if pos.y <= LAVA_LEVEL {
            return Cavity::Lava;
        }
        let is_lake_height = (LAKE_BED - 1..=LAKE_TOP).contains(&pos.y);
        if !is_lake_height || roof.groundwater < RIM_OUTSIDE {
            Cavity::Air
        } else if roof.groundwater < RIM_INSIDE || pos.y <= LAKE_BED {
            Cavity::Rock
        } else {
            Cavity::Water
        }
    }

    /// Whether the rock at a position has been hollowed out.
    pub fn is_open(&self, pos: IVec3, roof: Roof, rock: Block) -> bool {
        let depth = roof.height - pos.y;
        if depth < 0 {
            return false;
        }
        if roof.ravine_offset < roof.ravine_width && pos.y >= RAVINE_FLOOR {
            // Narrow at the bottom, with rough walls.
            let rise = (pos.y - RAVINE_FLOOR) as f32 / (roof.height - RAVINE_FLOOR).max(1) as f32;
            let width = roof.ravine_width * (0.35 + 0.65 * rise);
            if roof.ravine_offset + self.sample(pos).x * 3.0 < width {
                return true;
            }
        }
        if depth <= 2 && roof.entrance == 0.0 {
            return false;
        }
        // Caves close up towards the surface, except at entrances, and at the very bottom.
        let buried = smoothstep(2.0, 12.0, depth as f32);
        let room = (roof.entrance + (1.0 - roof.entrance) * buried)
            * smoothstep(3.0, 10.0, pos.y as f32);
        let size = room * softness(rock);

        let sample = self.sample(pos);
        let width = TUNNEL_WIDTH * size;
        sample.x * sample.x + sample.y * sample.y < width * width
            || sample.z * size * buried > CAVERN_THRESHOLD
    }

    fn sample(&self, pos: IVec3) -> Vec3 {
        let spacing = IVec3::splat(SPACING);
        let cell = pos.div_euclid(spacing) - self.origin;
        let t = pos.rem_euclid(spacing).as_vec3() / SPACING as f32;
        let at = |x, y, z| {
            let p = cell + IVec3::new(x, y, z);
            self.samples[((p.y * self.size.z + p.z) * self.size.x + p.x) as usize]
        };
        let row = |y, z| at(0, y, z).lerp(at(1, y, z), t.x);
        let layer = |y| row(y, 0).lerp(row(y, 1), t.z);
        layer(0).lerp(layer(1), t.y)
    }
}

/// How large caves get in a kind of rock. Slightly acid groundwater dissolves limestone,
/// while hard granite only opens along cracks.
fn softness(rock: Block) -> f32 {
    match rock {
        Block::Limestone => 1.4,
        Block::Marble | Block::Salt => 1.3,
        Block::Granite | Block::Quartzite => 0.8,
        Block::Basalt | Block::Andesite | Block::Slate => 0.9,
        _ => 1.05,
    }
}
