//! Temperature and rainfall, and the plants that can live with them.

use glam::Vec2;

use crate::{
    geology::{Geology, smoothstep},
    noise::Noise,
    planet::Planet,
};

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

    /// Rainfall compared to what air this warm could bring. Around 1 is damp, and below
    /// half is dry. Cold air holds little water, so it takes little to make it snow.
    pub fn humidity(&self) -> f32 {
        self.rainfall / (130.0 * capacity(self.sea_temperature))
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
    edition: u32,
    variation: Noise,
    /// How much warmer the planet is than now, and how much water it has left.
    warming: f32,
    wetness: f32,
}

/// What the wind brings from one direction.
struct Wind {
    rain: f32,
    /// How much sea there is on that side, from 0 to 1, where nearby sea counts most.
    sea: f32,
}

impl Weather {
    pub fn new(seed: u32, edition: u32, planet: Planet) -> Self {
        Self {
            edition,
            variation: Noise::new(seed.wrapping_add(20)).turned(planet.since() / 400.0),
            warming: planet.warming(),
            wetness: planet.wetness(),
        }
    }

    pub fn climate(&self, geology: &Geology, p: Vec2) -> Climate {
        let latitude = latitude(p.y);
        let mut sea_temperature = usual_at(p.y)
            + self.variation.fractal(p / 700.0, 2) * 10.0
            + self.warming;

        // Air circulates in three belts per hemisphere. Winds blow from the east in the
        // tropics and near the poles, and from the west in between.
        let from_east = 0.5 + 0.5 * (6.0 * latitude).sin();
        let (east, west) = (self.wind(geology, p, 1.0), self.wind(geology, p, -1.0));
        let moisture = east.rain * from_east + west.rain * (1.0 - from_east);
        // Air rises and rains at the equator and near 60 degrees, and sinks dry near 30.
        let mut belt = 0.6 + 0.4 * (6.0 * latitude).cos();
        if self.edition > 1 {
            // Oceans turn in great circles. In the subtropics that brings cold water to the
            // west coasts of continents, and so little rain that there are deserts beside
            // the sea. Nearer the poles it's the other way round.
            let degrees = latitude.to_degrees();
            let gyre = (6.0 * (latitude - 40f32.to_radians())).sin()
                * smoothstep(8.0, 15.0, degrees)
                * (1.0 - smoothstep(68.0, 75.0, degrees));
            sea_temperature += gyre * (4.0 * west.sea - 3.0 * east.sea);
            belt *= 1.0 - 0.6 * west.sea * (-gyre).max(0.0);
        }
        let capacity = capacity(sea_temperature);

        let variation = 1.0 + self.variation.fractal(p / 450.0 + 77.7, 2) * 1.2;
        Climate {
            sea_temperature,
            rainfall: 900.0 * moisture * belt * capacity * variation.max(0.2) * self.wetness,
        }
    }

    /// How much rain the wind drops here after travelling from `direction` along X.
    /// It picks up water over the sea and loses it climbing, leaving dry land behind
    /// mountain ranges.
    fn wind(&self, geology: &Geology, p: Vec2, direction: f32) -> Wind {
        let mut sea = 0.0;
        let mut carried: f32 = 0.45;
        let mut rain = 0.0;
        let mut previous = None;
        for step in (0..=WIND_STEPS).rev() {
            let upwind = p + Vec2::new(direction * step as f32 * WIND_STEP, 0.0);
            let height = geology.rough_height(upwind).max(Geology::sea_level());
            let climb = (height - previous.unwrap_or(height)).max(0.0);
            if height <= Geology::sea_level() {
                carried += (1.0 - carried) * 0.35;
                sea += (WIND_STEPS + 1 - step) as f32 / 45.0;
            } else {
                // Plants and soil return some of the rain to the air.
                carried += (0.5 - carried).max(0.0) * 0.25;
            }
            rain = carried * (0.12 + climb * 0.012).min(0.6);
            carried -= rain;
            previous = Some(height);
        }
        // Rain falls ahead of the mountains too, so count what's still in the air.
        Wind {
            rain: rain + carried * 0.45,
            sea,
        }
    }
}

/// How much of the time the wind comes from the east, from 0 to 1.
pub fn easterly(z: f32) -> f32 {
    0.5 + 0.5 * (6.0 * latitude(z)).sin()
}

/// Average temperature at sea level for how far north or south somewhere is.
pub fn usual_at(z: f32) -> f32 {
    28.0 - 42.0 * latitude(z).sin().powi(3)
}

/// How much water air can carry. Each degree of warmth adds about 7%.
fn capacity(temperature: f32) -> f32 {
    (0.07 * (temperature - 25.0)).exp().clamp(0.22, 1.15)
}

/// Distance from the equator as an angle in radians, from 0 to a quarter turn.
pub fn latitude(z: f32) -> f32 {
    let degrees = START_LATITUDE - z * 90.0 / EQUATOR_TO_POLE;
    // Carrying on past a pole heads back towards the equator.
    degrees.to_radians().sin().asin().abs()
}

/// The same, but negative in the south.
pub fn signed_latitude(z: f32) -> f32 {
    let degrees = START_LATITUDE - z * 90.0 / EQUATOR_TO_POLE;
    degrees.to_radians().sin().asin()
}

/// How much more sun ground gets if it faces towards positive Z, compared to facing away.
/// Between -1 and 1, and nothing at the equator, where the sun passes overhead.
pub fn sunny_side(z: f32) -> f32 {
    let towards_equator = latitude(z - 50.0) - latitude(z + 50.0);
    towards_equator / (100.0 * 90.0 / EQUATOR_TO_POLE).to_radians() * latitude(z).sin()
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
