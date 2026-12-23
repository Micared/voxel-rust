//! How much water there is in the air, and what that does.
//!
//! Warm air can hold more vapour than cold air. When air cools until it's full, the rest turns
//! into drops: dew on the ground, fog just above it, or clouds higher up. The amount of vapour is
//! given as its share of the air pressure, in hectopascals. Temperatures are in degrees Celsius.

use crate::geology::smoothstep;

/// The most vapour that air can hold (the Magnus formula).
pub fn saturation(temperature: f32) -> f32 {
    6.112 * (17.62 * temperature / (243.12 + temperature)).exp()
}

/// The temperature at which air with this much vapour is full.
pub fn dew_point(vapour: f32) -> f32 {
    let log = (vapour.max(0.01) / 6.112).ln();
    243.12 * log / (17.62 - log)
}

/// What a temperature feels like (Steadman's apparent temperature). Sweat can't dry in humid
/// air, and wind carries warmth away. Wind is in metres per second.
pub fn feels_like(temperature: f32, vapour: f32, wind: f32) -> f32 {
    temperature + 0.33 * vapour - 0.7 * wind - 4.0
}

/// Share of the vapour it can hold that air has on an average day, from how humid the climate
/// is.
pub fn usual_share(climate_humidity: f32) -> f32 {
    0.22 + 0.6 * smoothstep(0.1, 1.2, climate_humidity)
}

/// How much warmer it is than the day's average. Damp air and clouds keep warmth in, so
/// deserts have the hottest afternoons and the coldest nights.
pub fn daily_swing(time_of_day: f32, share: f32, cloudiness: f32) -> f32 {
    // It keeps warming for a while after noon, and is coldest before dawn.
    let phase = ((time_of_day - 0.65) * std::f32::consts::TAU).cos();
    phase * (3.0 + 4.5 * (1.0 - share.clamp(0.0, 1.0))) * (1.0 - 0.5 * cloudiness)
}

/// How thick the fog gets, from 0 to 1. Wind mixes it with drier air from above.
pub fn fog(vapour: f32, temperature: f32, wind: f32) -> f32 {
    let fullness = vapour / saturation(temperature);
    smoothstep(0.92, 1.1, fullness) * (1.0 - smoothstep(3.0, 9.0, wind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn air_behaves_as_it_does_in_tables() {
        assert!((saturation(20.0) - 23.4).abs() < 0.2);
        assert!((saturation(0.0) - 6.11).abs() < 0.1);
        // At 20 degrees and half full, dew forms at a bit over 9 degrees.
        assert!((dew_point(saturation(20.0) * 0.5) - 9.3).abs() < 0.2);
        for temperature in [-30.0, 0.0, 35.0] {
            assert!((dew_point(saturation(temperature)) - temperature).abs() < 0.01);
        }
        assert!(feels_like(34.0, saturation(34.0) * 0.8, 1.0) > 40.0);
        assert!(feels_like(-5.0, saturation(-5.0) * 0.8, 10.0) < -13.0);
    }

    #[test]
    fn fog_forms_in_damp_calm_nights() {
        let foggy = |share: f32, time: f32, wind: f32| {
            let temperature = 12.0 + daily_swing(time, share, 0.0);
            fog(saturation(12.0) * share, temperature, wind)
        };
        assert!(foggy(0.9, 0.2, 1.0) > 0.5);
        assert_eq!(foggy(0.9, 0.6, 1.0), 0.0, "the sun burns it off");
        assert_eq!(foggy(0.9, 0.2, 12.0), 0.0, "wind clears it");
        assert_eq!(foggy(0.35, 0.2, 1.0), 0.0, "dry air has nothing to give");
    }
}
