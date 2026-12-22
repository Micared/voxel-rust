//! Temperature and rainfall, and the plants that can live with them.

use glam::Vec2;

use crate::{geology::Geology, noise::Noise};

/// Latitude of the world's origin. North is towards negative Z.
const START_LATITUDE: f32 = 40.0;
/// Distance from the equator to a pole, in blocks.
const EQUATOR_TO_POLE: f32 = 6000.0;
/// Cooling per block of altitude, in degrees Celsius. Real air cools by about 6.5 degrees
/// per kilometre, and a block of height here stands for roughly 30 metres.
const LAPSE_RATE: f32 = 0.2;

/// How far upwind to follow the air when working out rainfall.
const WIND_STEPS: i32 = 8;
const WIND_STEP: f32 = 170.0;

#[derive(Clone, Copy, Default)]
pub struct Climate {
    /// Yearly average at sea level, in degrees Celsius.
    sea_temperature: f32,
    /// Yearly rainfall, in centimetres.
    pub rainfall: f32,
}

impl Climate {
    pub fn temperature(&self, height: f32) -> f32 {
        self.sea_temperature - (height - Geology::sea_level()).max(0.0) * LAPSE_RATE
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            sea_temperature: self.sea_temperature
                + (other.sea_temperature - self.sea_temperature) * t,
            rainfall: self.rainfall + (other.rainfall - self.rainfall) * t,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Weather {
    variation: Noise,
}

impl Weather {
    pub fn new(seed: u32) -> Self {
        Self {
            variation: Noise::new(seed.wrapping_add(20)),
        }
    }

    pub fn climate(&self, geology: &Geology, p: Vec2) -> Climate {
        let latitude = latitude(p.y);
        let sea_temperature = 28.0 - 42.0 * latitude.sin().powi(3)
            + self.variation.fractal(p / 700.0, 2) * 10.0;

        // Air circulates in three belts per hemisphere. Winds blow from the east in the
        // tropics and near the poles, and from the west in between.
        let from_east = 0.5 + 0.5 * (6.0 * latitude).sin();
        let moisture = self.moisture(geology, p, 1.0) * from_east
            + self.moisture(geology, p, -1.0) * (1.0 - from_east);
        // Air rises and rains at the equator and near 60 degrees, and sinks dry near 30.
        let belt = 0.6 + 0.4 * (6.0 * latitude).cos();
        // Each degree of warmth lets air carry about 7% more water.
        let capacity = (0.07 * (sea_temperature - 25.0)).exp().clamp(0.22, 1.15);

        let variation = 1.0 + self.variation.fractal(p / 450.0 + 77.7, 2) * 1.2;
        Climate {
            sea_temperature,
            rainfall: 900.0 * moisture * belt * capacity * variation.max(0.2),
        }
    }

    /// How much rain the wind drops here after travelling from `direction` along X.
    /// It picks up water over the sea and loses it climbing, leaving dry land behind
    /// mountain ranges.
    fn moisture(&self, geology: &Geology, p: Vec2, direction: f32) -> f32 {
        let mut carried: f32 = 0.45;
        let mut rain = 0.0;
        let mut previous = None;
        for step in (0..=WIND_STEPS).rev() {
            let upwind = p + Vec2::new(direction * step as f32 * WIND_STEP, 0.0);
            let height = geology.rough_height(upwind).max(Geology::sea_level());
            let climb = (height - previous.unwrap_or(height)).max(0.0);
            if height <= Geology::sea_level() {
                carried += (1.0 - carried) * 0.35;
            } else {
                // Plants and soil return some of the rain to the air.
                carried += (0.5 - carried).max(0.0) * 0.25;
            }
            rain = carried * (0.12 + climb * 0.012).min(0.6);
            carried -= rain;
            previous = Some(height);
        }
        // Rain falls ahead of the mountains too, so count what's still in the air.
        rain + carried * 0.45
    }
}

/// Distance from the equator as an angle in radians, from 0 to a quarter turn.
fn latitude(z: f32) -> f32 {
    let degrees = START_LATITUDE - z * 90.0 / EQUATOR_TO_POLE;
    // Carrying on past a pole heads back towards the equator.
    degrees.to_radians().sin().asin().abs()
}

/// Communities of plants, as ecologists sort them by temperature and rainfall
/// (Whittaker's classification).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Biome {
    Tundra,
    Taiga,
    Grassland,
    Forest,
    Desert,
    Savanna,
    Rainforest,
}

impl Biome {
    pub fn new(temperature: f32, rainfall: f32) -> Self {
        // Warm places dry out faster, so they need more rain for the same plants.
        match temperature {
            t if t < -4.0 => Biome::Tundra,
            t if t < 5.0 => {
                if rainfall < 18.0 {
                    Biome::Tundra
                } else {
                    Biome::Taiga
                }
            }
            t if t < 19.0 => match rainfall {
                r if r < 28.0 => Biome::Desert,
                r if r < 62.0 => Biome::Grassland,
                _ => Biome::Forest,
            },
            _ => match rainfall {
                r if r < 48.0 => Biome::Desert,
                r if r < 125.0 => Biome::Savanna,
                _ => Biome::Rainforest,
            },
        }
    }
}
