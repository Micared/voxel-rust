//! Air pressure, and the wind that it drives.
//!
//! Wind starts out blowing from high pressure to low. The turning of the planet bends it
//! sideways, to the right in the north and to the left in the south, so that it ends up
//! circling around the lows instead of filling them. Pressure is in hectopascals.

use glam::Vec2;

use crate::geology::SEA_LEVEL;

/// Average pressure at sea level.
pub const AVERAGE: f32 = 1013.0;
/// Fastest wind there is, in blocks per second.
pub const STRONGEST: f32 = 22.0;
/// Speed of wind for each hectopascal of difference per block.
const SPEED: f32 = 120.0;
/// How far the turning of the planet bends the wind, in radians. Without friction from the
/// ground it would be a quarter turn.
const BEND: f32 = 1.13;
/// Speed of the winds that blow all year.
const PREVAILING: f32 = 2.5;
/// Metres of altitude for each block, as for the temperature, and how many metres up the
/// pressure drops to a bit over a third.
const METRES: f32 = 30.0;
const THINNING: f32 = 8400.0;
/// Added by each block of water overhead.
const WATER_WEIGHT: f32 = 98.0;

/// Pressure at some height, if this is what it is at sea level.
pub fn at_height(sea_pressure: f32, height: f32) -> f32 {
    let metres = (height - SEA_LEVEL as f32 - 1.0).max(0.0) * METRES;
    sea_pressure * (-metres / THINNING).exp()
}

/// Pressure below the surface of a lake or sea.
pub fn under_water(sea_pressure: f32, depth: f32) -> f32 {
    sea_pressure + depth.max(0.0) * WATER_WEIGHT
}

/// Wind towards positive X and Z, which are east and south. `slope` is how fast the
/// pressure rises along each, per block, and `latitude` is in radians, negative in the
/// south.
pub fn wind(slope: Vec2, latitude: f32) -> Vec2 {
    let bend = BEND * (latitude.sin() * 4.0).clamp(-1.0, 1.0);
    let driven = Vec2::from_angle(bend).rotate(-slope * SPEED);
    // The same three belts that decide where rain falls.
    let from_east = (6.0 * latitude.abs()).sin();
    (driven - Vec2::X * from_east * PREVAILING).clamp_length_max(STRONGEST)
}

/// Name of the direction that something points in.
pub fn compass(direction: Vec2) -> &'static str {
    const NAMES: [&str; 8] = [
        "EAST",
        "SOUTH-EAST",
        "SOUTH",
        "SOUTH-WEST",
        "WEST",
        "NORTH-WEST",
        "NORTH",
        "NORTH-EAST",
    ];
    let eighth = (direction.to_angle() / std::f32::consts::FRAC_PI_4).round() as i32;
    NAMES[eighth.rem_euclid(8) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wind_circles_around_lows() {
        // Pressure rises towards the east, so the low is in the west.
        let slope = Vec2::new(0.1, 0.0);
        let (north, south) = (wind(slope, 0.8), wind(slope, -0.8));
        // In the north it's on the left of the wind, which then blows to the north.
        assert!(north.y < -5.0 && south.y > 5.0, "{north} {south}");
        assert!(wind(slope, 0.0).x < -5.0, "nothing bends it at the equator");
        // Trade winds come from the east, and those further north from the west.
        assert!(wind(Vec2::ZERO, 0.25).x < -1.0 && wind(Vec2::ZERO, 0.8).x > 1.0);
        assert!(wind(slope * 100.0, 0.8).length() <= STRONGEST + 0.01);
        assert_eq!(compass(Vec2::NEG_Y), "NORTH");
        assert_eq!(compass(Vec2::new(-1.0, 1.0)), "SOUTH-WEST");
    }

    #[test]
    fn air_thins_with_height_and_water_is_heavy() {
        assert_eq!(at_height(AVERAGE, 10.0), AVERAGE);
        assert!((650.0..780.0).contains(&at_height(AVERAGE, 160.0)));
        // Ten metres of water weigh about as much as all of the air.
        assert!((1950.0..2050.0).contains(&under_water(AVERAGE, 10.0)));
    }
}
