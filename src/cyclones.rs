//! Tropical storms and hurricanes. They begin near the equator, drift west with the trade winds,
//! and then curve away towards the poles. Warm sea feeds them, so they grow over it and fade
//! over land and cold water.
//!
//! Everything follows from the clock and the seed, so all players see the same storms.

use std::f64::consts::TAU;

use glam::{IVec2, Vec2, Vec3};

use crate::{
    geology::{SEA_LEVEL, smoothstep},
    noise::Noise,
    world::World,
};

/// Seconds from the first gust of a storm to its last, and then the next one begins.
const LIFETIME: f64 = 1500.0;
/// Each stretch of longitude this wide has one storm at a time, in blocks.
const LANE: f32 = 4200.0;
/// Share of the time that there really is one.
const CHANCE: f32 = 0.75;
/// How fast the bands of rain turn, in radians per second. They come in pairs.
pub const TURNING: f64 = 0.15;
/// Distance from the middle to the strongest wind, in blocks. Matches atmosphere.wgsl.
pub const EYE_WALL: f32 = 70.0;
/// Storms further away than this don't matter to anyone.
const NOTICED_FROM: f32 = 1600.0;
/// Weaker ones than this are just bad weather.
const LEAST: f32 = 0.25;
/// From this strength on it's a hurricane.
pub const HURRICANE: f32 = 0.6;
/// The strongest wind, in blocks per second, and by how much the pressure drops.
const FASTEST: f32 = 38.0;
const DEEPEST: f32 = 75.0;
/// How much the wind turns away from the middle, in radians. A quarter turn would be a circle.
const BEND: f32 = 1.3;
/// Blocks per degree of latitude, and the latitude where Z is zero. Matches climate.rs.
const PER_DEGREE: f32 = 6000.0 / 90.0;
const START_LATITUDE: f32 = 40.0;

/// How well a storm has pulled itself together, from 0 for a ragged and lopsided tropical storm
/// to 1 for a hurricane with a ring of cloud around an eye. Matches atmosphere.wgsl.
pub fn form(strength: f32) -> f32 {
    smoothstep(0.5, 0.68, strength)
}

#[derive(Clone, Copy, Debug)]
pub struct Cyclone {
    /// Tells storms apart.
    pub id: (i64, i32, bool),
    pub center: Vec2,
    /// From 0 to 1.
    pub strength: f32,
}

/// What a storm does to one spot.
#[derive(Clone, Copy, Debug, Default)]
pub struct Felt {
    /// How much it takes over from other weather there.
    pub share: f32,
    pub clouds: f32,
    pub rain: f32,
    pub wind: Vec2,
    pub pressure_drop: f32,
    /// Whether the spot is in the calm middle.
    pub is_eye: bool,
}

impl Cyclone {
    pub fn new(center: Vec2, strength: f32, is_south: bool) -> Self {
        Self {
            id: (0, 0, is_south),
            center,
            strength,
        }
    }

    /// 1 for storms that turn like those in the north, and -1 for the south.
    pub fn handedness(&self) -> f32 {
        if self.id.2 { -1.0 } else { 1.0 }
    }

    pub fn felt(&self, spot: Vec2, clock: f64) -> Felt {
        let offset = spot - self.center;
        // In widths of the eye.
        let d = (offset.length() / EYE_WALL).max(0.02);
        if d > 9.0 {
            return Felt::default();
        }
        let handedness = self.handedness();
        let form = form(self.strength);
        let blend = |loose: f32, tight: f32| loose + (tight - loose) * form;
        let outside_eye = smoothstep(0.45, 0.95, d);
        // Bands of rain spiral in towards the ring of cloud around the eye.
        let turned = (clock * TURNING % TAU) as f32;
        let spiral = 2.0 * offset.to_angle() * handedness + 5.0 * d.ln() + turned;
        let bands = (0.5 + 0.5 * spiral.sin()) * (1.0 - smoothstep(3.5, 7.0, d)) * 0.8;
        let wall = (-(d - 1.0) * (d - 1.0) * 1.6).exp();
        let tight_rain = (0.55 + 0.6 * self.strength).min(1.0) * wall.max(bands) * outside_eye;
        // Weaker ones have one loose arm, most of their rain on one side, and no eye at all.
        let turned = (clock * TURNING * 0.5 % TAU) as f32;
        let arm = 0.5 + 0.5 * (offset.to_angle() * handedness + 1.1 * d.ln() + turned).sin();
        let side = 0.5 + 0.5 * offset.x / offset.length().max(0.01);
        let arm = arm * (0.35 + 0.65 * side);
        let loose_rain =
            0.85 * (-d * d * 0.3).exp().max(0.15 + 0.85 * arm) * (1.0 - smoothstep(3.5, 7.0, d));
        let speed = if d < 1.0 { d * d } else { d.powf(-0.6) };
        let speed = speed * (1.0 - smoothstep(5.0, 9.0, d));
        let direction = Vec2::from_angle(BEND * handedness).rotate(-offset.normalize_or(Vec2::X));
        Felt {
            share: 1.0 - smoothstep(4.0, 9.0, d),
            clouds: (1.0 - smoothstep(4.5, 8.5, d)) * blend(0.7 + 0.25 * arm, 0.15 + 0.85 * outside_eye),
            rain: blend(loose_rain, tight_rain),
            wind: direction * speed * FASTEST * self.strength,
            pressure_drop: DEEPEST * self.strength * (1.0 - (-1.0 / d.powf(1.3)).exp()),
            is_eye: d < 0.6 && form > 0.5,
        }
    }
}

/// Where a storm is at some age from 0 to 1, for where it began.
fn path(start_x: f32, reach: f32, is_south: bool, age: f32) -> Vec2 {
    let x = start_x - 5000.0 * (age - 0.9 * age * age);
    let latitude = 10.0 + (24.0 + 8.0 * reach) * age.powf(1.5);
    let latitude = if is_south { -latitude } else { latitude };
    Vec2::new(x, (START_LATITUDE - latitude) * PER_DEGREE)
}

/// Every storm near a viewer at some moment.
pub fn near(random: &Noise, world: &World, clock: f64, viewer: Vec3) -> Vec<Cyclone> {
    let spot = Vec2::new(viewer.x, viewer.z);
    let middle = (spot.x / LANE).floor() as i32;
    let mut storms = Vec::new();
    for is_south in [false, true] {
        for lane in middle - 1..=middle + 2 {
            let roll = |slot: i64, which: i32| {
                let row = slot.rem_euclid(1 << 24) as i32 * 2 + is_south as i32;
                random.hash(IVec2::new(row, lane * 8 + which)) as f32 / u32::MAX as f32
            };
            let progress = clock / LIFETIME + roll(0, 7) as f64;
            let slot = progress.floor() as i64;
            let age = progress.fract() as f32;
            if roll(slot, 0) > CHANCE {
                continue;
            }
            let start_x = (lane as f32 + roll(slot, 1)) * LANE;
            let at = |age: f32| path(start_x, roll(slot, 2), is_south, age);
            let center = at(age);
            if center.distance(spot) > NOTICED_FROM {
                continue;
            }
            // Its strength lags behind the water below, so look at where it has just been.
            let fuel = (0..4)
                .map(|i| {
                    let place = at((age - 0.04 * i as f32).max(0.0));
                    let place = Vec3::new(place.x, 0.0, place.y);
                    let (x, z) = (place.x.floor() as i32, place.z.floor() as i32);
                    if world.rough_height(glam::Vec2::new(x as f32, z as f32)) >= SEA_LEVEL as f32 {
                        return 0.0;
                    }
                    let (temperature, _) = world.climate(place);
                    smoothstep(20.0, 25.5, temperature) / 4.0
                })
                .sum::<f32>();
            let grown = smoothstep(0.0, 0.2, age) * (1.0 - smoothstep(0.82, 1.0, age));
            let strength = grown * (0.12 + 0.88 * fuel) * (0.7 + 0.3 * roll(slot, 3));
            if strength > LEAST {
                storms.push(Cyclone {
                    id: (slot, lane, is_south),
                    center,
                    strength,
                });
            }
        }
    }
    storms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hurricanes_have_a_calm_eye_and_turn_the_right_way() {
        let storm = Cyclone::new(Vec2::ZERO, 1.0, false);
        let eye = storm.felt(Vec2::new(5.0, 0.0), 0.0);
        let wall = storm.felt(Vec2::new(EYE_WALL, 0.0), 0.0);
        assert!(eye.is_eye && eye.wind.length() < 2.0 && eye.rain < 0.05);
        assert!(wall.wind.length() > 33.0 && wall.rain > 0.9);
        assert!(eye.pressure_drop > wall.pressure_drop);
        // East of the middle it blows to the north in the northern half, and the other way
        // round in the south.
        assert!(wall.wind.y < -20.0);
        let south = Cyclone::new(Vec2::ZERO, 1.0, true);
        assert!(south.felt(Vec2::new(EYE_WALL, 0.0), 0.0).wind.y > 20.0);
        assert_eq!(storm.felt(Vec2::new(900.0, 0.0), 0.0).share, 0.0);
    }

    #[test]
    fn tropical_storms_have_no_eye_and_are_lopsided() {
        let storm = Cyclone::new(Vec2::ZERO, 0.5, false);
        let middle = storm.felt(Vec2::new(5.0, 0.0), 0.0);
        assert!(!middle.is_eye && middle.rain > 0.6 && middle.clouds > 0.6);
        let rain = |x: f32| {
            (0..100).map(|i| storm.felt(Vec2::new(x, 0.0), i as f64).rain).sum::<f32>() / 100.0
        };
        assert!(rain(200.0) > rain(-200.0) * 1.3);
    }

    #[test]
    fn storms_grow_over_warm_sea() {
        let world = World::new(crate::SEED);
        let random = Noise::new(crate::SEED.wrapping_add(63));
        let (mut seen, mut strongest, mut hurricanes) = (0, 0.0f32, 0);
        for hour in 0..40 {
            for x in -2..=2 {
                let viewer = Vec3::new(x as f32 * 3000.0, 62.0, 1500.0);
                for storm in near(&random, &world, hour as f64 * 400.0, viewer) {
                    seen += 1;
                    hurricanes += (storm.strength > HURRICANE) as u32;
                    strongest = strongest.max(storm.strength);
                    let latitude = START_LATITUDE - storm.center.y / PER_DEGREE;
                    assert!((8.0..45.0).contains(&latitude.abs()), "{latitude}");
                }
            }
        }
        println!("{seen} storms seen, {hurricanes} hurricanes, strongest {strongest:.2}");
        assert!(hurricanes > 0 && hurricanes < seen);
    }
}
