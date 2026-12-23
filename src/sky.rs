//! Where the sun and moon are, and how they light the world.

use std::f32::consts::TAU;

use glam::Vec3;

use crate::storms::Conditions;

pub struct Sky {
    /// Points from the ground to the sun, even when it's below the horizon.
    pub sun_direction: Vec3,
    /// Points to whichever of the sun and moon is lighting the world.
    pub light_direction: Vec3,
    pub light_color: Vec3,
    /// Soft light arriving from the whole sky.
    pub ambient: Vec3,
}

impl Sky {
    /// `time_of_day` runs from 0 at midnight, through 0.5 at noon, to 1.
    pub fn at(time_of_day: f32) -> Self {
        let angle = (time_of_day - 0.25) * TAU;
        // Rises in the east and leans south at noon, as it does north of the tropics.
        let sun_direction = Vec3::new(angle.cos(), angle.sin() * 0.87, angle.sin() * 0.49).normalize();
        let height = sun_direction.y;

        // Low sunlight crosses more air, which scatters the blue away.
        let sun_color = Vec3::new(1.0, 0.42, 0.14)
            .lerp(Vec3::new(1.0, 0.93, 0.82), smoothstep(0.0, 0.4, height));
        let sunlight = sun_color * 3.4 * smoothstep(-0.02, 0.14, height);
        let moonlight = Vec3::new(0.3, 0.42, 0.7) * 0.16 * smoothstep(0.02, 0.2, -height);

        let day = smoothstep(-0.18, 0.25, height);
        let ambient = Vec3::new(0.018, 0.027, 0.055).lerp(Vec3::new(0.38, 0.54, 0.84), day);
        let is_sun = height > 0.0;
        Self {
            sun_direction,
            light_direction: if is_sun { sun_direction } else { -sun_direction },
            light_color: if is_sun { sunlight } else { moonlight },
            ambient,
        }
    }

    /// The sky when days go by too fast to tell apart: the light of a whole day at once. `blur`
    /// goes from 0 to 1.
    pub fn smeared(self, blur: f32) -> Self {
        if blur <= 0.0 {
            return self;
        }
        const HOURS: u32 = 48;
        let (mut light, mut ambient) = (Vec3::ZERO, Vec3::ZERO);
        for i in 0..HOURS {
            let sky = Self::at(i as f32 / HOURS as f32);
            light += sky.light_color / HOURS as f32;
            ambient += sky.ambient / HOURS as f32;
        }
        // Everything comes from the middle of the sun's path.
        let middle = Vec3::new(0.0, 0.87, 0.49).normalize();
        let toward = |from: Vec3| from.lerp(middle, blur).try_normalize().unwrap_or(middle);
        Self {
            sun_direction: toward(self.sun_direction),
            light_direction: toward(self.light_direction),
            light_color: self.light_color.lerp(light, blur),
            ambient: self.ambient.lerp(ambient, blur),
        }
    }

    /// The same sky with weather in front of it.
    pub fn under(self, weather: &Conditions) -> Self {
        // Clouds block direct light and scatter some of it, which turns everything grey.
        let gray = Vec3::new(0.95, 1.0, 1.08) * self.ambient.dot(Vec3::new(0.21, 0.72, 0.07));
        let dimming = 0.9 - 0.4 * weather.precipitation;
        // Deep in a hurricane it's like dusk, with the sickly green of very thick cloud.
        let gloom = Vec3::ONE.lerp(Vec3::new(0.76, 0.87, 0.83), weather.menace);
        // Kept gentle by day and night, because bright flashes are hard on the eyes.
        // A red giant gives a dim, deep red light.
        let hue = Vec3::ONE.lerp(Vec3::new(1.1, 0.42, 0.2), weather.star);
        let flash = (self.ambient * 0.45 + Vec3::new(0.03, 0.035, 0.05)) * weather.lightning;
        // Other stars shine in other colours, and it's the air that spreads their light around.
        let scenery = weather.scenery;
        let sunlight = scenery.sunlight.truncate();
        let gray_sky = self.ambient.dot(Vec3::new(0.21, 0.72, 0.07));
        let spread = 0.24 + 0.76 * scenery.air.w;
        let own = self.ambient.lerp(scenery.air.truncate() * gray_sky, 0.6 * scenery.leaves.w) * sunlight * spread;
        Self {
            light_color: self.light_color
                * hue
                * sunlight
                * (1.0 - 0.95 * weather.cloudiness)
                * (1.0 - 0.7 * weather.fog)
                * (1.0 - 0.6 * weather.dust),
            ambient: own.lerp(gray * dimming, weather.cloudiness.max(weather.fog * 0.8)) * gloom * hue
                + flash,
            ..self
        }
    }
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
