//! Spirits from mods. One floats along with whoever called it and makes time run faster and
//! faster, until it burns out in a sunrise.

use std::f32::consts::{PI, TAU};

use glam::{Mat4, Vec3};

use crate::{mesh::MeshData, textures::Layer};

/// The most that a day can be sped up unless someone turns the limit off. At this speed it takes
/// four seconds. Light and dark must not alternate much faster than that, because flicker can
/// cause seizures, so beyond it they blur into one steady light.
pub const MOST_DAYS: f32 = 300.0;
/// Days are all blurred together from here on, when one takes a second.
const BLURRED: f32 = 1200.0;
/// Where even time without a limit stops speeding up, or numbers would run out.
pub const TOP_SPEED: f32 = 1e15;
/// How much sooner time speeds up without the usual limit, and how fast it calms down again.
const RUSH: f32 = 2.5;
const CALMS: f32 = 4.0;
/// What a player gains on top at a million times the usual speed.
const EXTRA_HASTE: f32 = 5.5;
/// The most that whoever called it can be sped up.
pub const MOST_HASTE: f32 = 3.0;
/// Seconds that it takes to appear, and to fade away.
const APPEARS: f32 = 1.2;
const FADES: f32 = 2.5;
/// The weather speeds up less than the days, or it would only be a blur.
const WEATHER_SHARE: f32 = 0.1;

/// How far spirits may speed up time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cap {
    /// As far as the mod says.
    On,
    At(f32),
    Off,
}

/// How much days that go by this many times faster blur together, from 0 to 1.
pub fn blur(day_speed: f32) -> f32 {
    let t = ((day_speed - MOST_DAYS) / (BLURRED - MOST_DAYS)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A number that's still easy to read when it's huge.
fn amount(number: f64) -> String {
    let units = [(1e15, "QUADRILLION"), (1e12, "TRILLION"), (1e9, "BILLION"), (1e6, "MILLION")];
    match units.into_iter().find(|(size, _)| number >= size * 0.9999) {
        Some((size, unit)) => format!("{:.1} {unit}", number / size),
        None => format!("{number:.0}"),
    }
}

/// What a mod says about a spirit.
#[derive(Clone, Debug, PartialEq)]
pub struct Design {
    pub name: String,
    pub body: Layer,
    pub trim: Layer,
    pub glow: Layer,
    /// How many times faster days and the player get in the end, and the seconds until then.
    pub days: f32,
    pub haste: f32,
    pub lasts: f32,
}

pub struct Spirit {
    design: Design,
    age: f32,
    /// Seconds since it was sent away, and how strong it was then.
    fading: Option<(f32, f32)>,
    place: Vec3,
    /// Turns of its rings, which go faster along with time.
    spin: f32,
    /// Days that went by since it came.
    days_gone: f64,
    pub cap: Cap,
    /// Logarithm of how many times faster the days go by, before it fades.
    climb: f32,
}

impl Spirit {
    pub fn new(design: Design, place: Vec3) -> Self {
        Self { design, age: 0.0, fading: None, place, spin: 0.0, days_gone: 0.0, cap: Cap::On, climb: 0.0 }
    }

    pub fn name(&self) -> String {
        self.design.name.to_ascii_uppercase()
    }

    /// How far it has come, from 0 to 1.
    fn power(&self) -> f32 {
        match self.fading {
            Some((seconds, before)) => before * (1.0 - seconds / FADES).max(0.0),
            None => (self.age / self.design.lasts).min(1.0),
        }
    }

    /// How many times faster than usual the days go by.
    pub fn day_speed(&self) -> f32 {
        let left = self.fading.map_or(1.0, |(seconds, _)| (1.0 - seconds / FADES).max(0.0));
        let speed = (self.climb * left).exp();
        // Rounding must not carry it past the limit.
        if self.climb <= MOST_DAYS.ln() { speed.min(MOST_DAYS) } else { speed }
    }

    fn usual_top(&self) -> f32 {
        self.design.days.clamp(1.0, MOST_DAYS).ln()
    }

    fn top(&self) -> f32 {
        match self.cap {
            Cap::On => self.usual_top(),
            Cap::At(speed) => speed.clamp(1.0, TOP_SPEED).ln(),
            Cap::Off => TOP_SPEED.ln(),
        }
    }

    pub fn weather_speed(&self) -> f32 {
        (self.day_speed().min(MOST_DAYS) * WEATHER_SHARE).max(1.0)
    }

    /// How many times faster the player gets things done.
    pub fn haste(&self) -> f32 {
        let usual = MOST_DAYS.ln();
        let beyond = ((self.day_speed().ln() - usual) / (1e6f32.ln() - usual)).clamp(0.0, 1.0);
        1.0 + (self.design.haste.clamp(1.0, MOST_HASTE) - 1.0) * self.power().sqrt() + EXTRA_HASTE * beyond
    }

    /// Whether it only waits for the next sunrise.
    pub fn is_ripe(&self) -> bool {
        // Without a limit, it goes on until it's sent away.
        self.fading.is_none()
            && self.cap != Cap::Off
            && self.age >= self.design.lasts
            && (self.climb - self.top()).abs() < 0.01
    }

    pub fn is_leaving(&self) -> bool {
        self.fading.is_some()
    }

    pub fn is_gone(&self) -> bool {
        self.fading.is_some_and(|(seconds, _)| seconds >= FADES)
    }

    pub fn send_away(&mut self) {
        if self.fading.is_none() {
            self.fading = Some((0.0, self.power()));
        }
    }

    /// Lets go of time at the sunrise that it was waiting for.
    pub fn burn_out(&mut self) {
        // Or many more days would go by, and it would end at any hour.
        self.climb = self.climb.min(MOST_DAYS.ln());
        self.send_away();
    }

    pub fn count_days(&mut self, days: f64) {
        self.days_gone += days;
    }

    pub fn update(&mut self, goal: Vec3, dt: f32) {
        self.age += dt;
        if let Some((seconds, _)) = &mut self.fading {
            *seconds += dt;
        } else {
            let (usual, top) = (self.usual_top() / self.design.lasts, self.top());
            let rate = if self.cap == Cap::On { usual } else { usual.max(MOST_DAYS.ln() / 60.0) * RUSH };
            self.climb = if self.climb <= top {
                (self.climb + rate * dt).min(top)
            } else {
                (self.climb - CALMS * dt).max(top)
            };
        }
        self.place += (goal - self.place) * (1.0 - (-5.0 * dt).exp());
        self.spin = (self.spin + dt * (0.5 + 4.0 * self.power())) % (TAU * 60.0);
    }

    /// How fast time goes, in words.
    pub fn pace(&self) -> String {
        format!("TIME X{}", amount(self.day_speed().round() as f64))
    }

    pub fn describe(&self) -> String {
        let days = self.days_gone.floor();
        let gone = match days {
            1.0 => "1 DAY".to_string(),
            days if days < 730.0 => format!("{days:.0} DAYS"),
            days => format!("{} YEARS", amount((days / 365.25).floor())),
        };
        format!("{} - {} - {gone} GONE BY", self.name(), self.pace())
    }

    /// Adds a lantern with the wings of a moth, inside rings that turn.
    pub fn add_to(&self, mesh: &mut MeshData, yaw: f32, daylight: f32) {
        let shown = match self.fading {
            Some((seconds, _)) => 1.0 - seconds / FADES,
            None => self.age / APPEARS,
        };
        let shown = shown.clamp(0.0, 1.0);
        let size = 0.6 * shown * shown * (3.0 - 2.0 * shown);
        if size < 0.01 {
            return;
        }
        let power = self.power();
        let bob = (self.age * 1.7).sin() * 0.06;
        let body = Mat4::from_translation(self.place + Vec3::Y * bob)
            * Mat4::from_rotation_y(-yaw)
            * Mat4::from_scale(Vec3::splat(size));
        let Design { body: cloth, trim, glow, .. } = &self.design;
        let light = daylight.max(0.35);
        let mut add = |place: Mat4, a: Vec3, b: Vec3, layer: Layer, shine: f32| {
            mesh.add_shape(place, a, b, [layer.0; 6], light, shine);
        };

        // The flame, in its cage.
        let flame = body * Mat4::from_rotation_y(self.spin * 0.7) * Mat4::from_rotation_z(PI / 4.0);
        let half = Vec3::splat(0.15 + 0.04 * power);
        add(flame, -half, half, *glow, 0.6 + 0.4 * power);
        for (x, z) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
            let post = Vec3::new(x * 0.25, 0.0, z * 0.25);
            let half = Vec3::new(0.025, 0.36, 0.025);
            add(body, post - half, post + half, *trim, 0.1);
        }
        for (y, wide, high) in [(0.38, 0.32, 0.04), (0.47, 0.2, 0.05), (0.56, 0.08, 0.06), (-0.38, 0.3, 0.04), (-0.47, 0.16, 0.05)] {
            let (middle, half) = (Vec3::Y * y, Vec3::new(wide, high, wide));
            add(body, middle - half, middle + half, *trim, 0.1);
        }

        // Feelers that end in a spark.
        for side in [-1.0, 1.0] {
            let mut joint = body
                * Mat4::from_translation(Vec3::new(side * 0.05, 0.6, 0.0))
                * Mat4::from_rotation_z(-side * 0.35);
            for i in 0..4 {
                add(joint, Vec3::new(-0.015, 0.0, -0.015), Vec3::new(0.015, 0.17, 0.015), *trim, 0.1);
                let sway = 0.04 * (self.age * 2.3 + i as f32).sin();
                joint = joint
                    * Mat4::from_translation(Vec3::Y * 0.16)
                    * Mat4::from_rotation_z(-side * (0.28 + sway));
            }
            add(joint, Vec3::splat(-0.04), Vec3::splat(0.04), *glow, 0.9);
        }

        // Two pairs of wings, each a fan of slats.
        let flap = 0.35 + 0.3 * (self.age * (2.5 + 5.0 * power)).sin();
        for side in [0.0, PI] {
            let bend = if side == 0.0 { flap } else { -flap };
            let hinge = body
                * Mat4::from_translation(Vec3::Z * 0.18)
                * Mat4::from_rotation_y(side + bend);
            for i in 0..8 {
                let is_upper = i < 5;
                let angle = if is_upper { 0.2 + 0.2 * i as f32 } else { -0.3 - 0.24 * (i - 5) as f32 };
                let long = if is_upper { 1.5 - 0.1 * (i as f32 - 2.5).abs() } else { 1.0 - 0.1 * (i - 5) as f32 };
                let slat = hinge * Mat4::from_rotation_z(angle);
                // Not all at the same depth, or they'd flicker where they overlap.
                let deep = 0.006 * i as f32;
                add(slat, Vec3::new(0.28, -0.1, deep), Vec3::new(long, 0.1, deep + 0.02), *cloth, 0.12 * power);
                add(slat, Vec3::new(long, -0.06, deep), Vec3::new(long + 0.1, 0.06, deep + 0.025), *glow, 0.5);
            }
        }

        // Rings around it all, each at its own pace.
        for (i, radius) in [0.82, 0.96, 1.1].into_iter().enumerate() {
            let pace = self.spin * (1.0 - 0.27 * i as f32);
            let ring = body
                * Mat4::from_rotation_y(pace + i as f32)
                * Mat4::from_rotation_x(0.5 + pace * 0.6 + i as f32 * 1.1);
            add_ring(&mut add, ring, radius, *trim, *glow);
        }

        // A ribbon that trails below.
        let mut joint = body * Mat4::from_translation(Vec3::Y * -0.52);
        for i in 0..8 {
            let wide = 0.13 - 0.012 * i as f32;
            let layer = if i % 3 == 2 { *trim } else { *cloth };
            add(joint, Vec3::new(-wide, -0.2, -0.012), Vec3::new(wide, 0.0, 0.012), layer, 0.0);
            let sway = 0.22 * (self.age * 2.0 - i as f32 * 0.7).sin();
            joint = joint
                * Mat4::from_translation(Vec3::Y * -0.19)
                * Mat4::from_rotation_x(sway)
                * Mat4::from_rotation_z(sway * 0.4);
        }

        // Sparks that gather as time speeds up.
        for i in 0..(3.0 + 15.0 * power) as u32 {
            let i = i as f32;
            let turn = i * 2.4 + self.spin * (0.6 + 0.05 * (i % 5.0));
            let away = 1.35 + 0.12 * (i % 4.0);
            let spot = Vec3::new(turn.cos() * away, (i * 1.7 + self.age).sin() * 0.8, turn.sin() * away);
            add(body, spot - 0.025, spot + 0.025, *glow, 1.0);
        }
    }
}

/// A hoop of straight pieces, with a spark on it.
fn add_ring(
    add: &mut impl FnMut(Mat4, Vec3, Vec3, Layer, f32),
    place: Mat4,
    radius: f32,
    trim: Layer,
    glow: Layer,
) {
    const PIECES: u32 = 16;
    let long = radius * (PI / PIECES as f32).tan();
    for i in 0..PIECES {
        let piece = place
            * Mat4::from_rotation_z(i as f32 * TAU / PIECES as f32)
            * Mat4::from_translation(Vec3::Y * radius);
        add(piece, Vec3::new(-long, -0.02, -0.035), Vec3::new(long, 0.02, 0.035), trim, 0.15);
        if i == 0 {
            add(piece, Vec3::splat(-0.07), Vec3::splat(0.07), glow, 1.0);
        }
    }
}

#[cfg(test)]
pub fn sample() -> Design {
    use crate::textures::Texture;
    Design {
        name: "Test".to_string(),
        body: Texture::Wool.into(),
        trim: Texture::IronMetal.into(),
        glow: Texture::Headlight.into(),
        days: 300.0,
        haste: 2.5,
        lasts: 20.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_speeds_up_and_calms_down() {
        let mut spirit = Spirit::new(sample(), Vec3::ZERO);
        let mut before = 0.0;
        while !spirit.is_ripe() {
            assert!(spirit.day_speed() >= before && spirit.day_speed() <= MOST_DAYS);
            before = spirit.day_speed();
            spirit.update(Vec3::X, 0.1);
        }
        assert!(before > 250.0 && spirit.haste() > 2.4 && spirit.weather_speed() > 20.0);
        let mut mesh = MeshData::default();
        spirit.add_to(&mut mesh, 0.3, 1.0);
        assert!(!mesh.vertices.is_empty());

        spirit.send_away();
        assert!(!spirit.is_ripe() && spirit.is_leaving());
        for _ in 0..30 {
            spirit.update(Vec3::X, 0.1);
            assert!(spirit.day_speed() <= before + 0.1 || spirit.day_speed() <= MOST_DAYS);
        }
        assert!(spirit.is_gone() && spirit.day_speed() < 1.01 && spirit.haste() < 1.01);
    }

    #[test]
    fn time_can_run_without_a_limit() {
        let mut spirit = Spirit::new(sample(), Vec3::ZERO);
        spirit.cap = Cap::Off;
        for _ in 0..4000 {
            spirit.update(Vec3::ZERO, 0.1);
            assert!(!spirit.is_ripe() && spirit.day_speed().is_finite());
        }
        assert!(spirit.day_speed() > 0.99 * TOP_SPEED && spirit.haste() == 8.0);
        assert!(spirit.weather_speed() <= 30.0);
        spirit.count_days(4e14);
        println!("{}", spirit.describe());
        // With the limit back on, it calms down and waits for its sunrise.
        spirit.cap = Cap::On;
        for _ in 0..100 {
            spirit.update(Vec3::ZERO, 0.1);
        }
        assert!(spirit.is_ripe() && spirit.day_speed() <= MOST_DAYS);
        spirit.cap = Cap::At(50_000.0);
        for _ in 0..200 {
            spirit.update(Vec3::ZERO, 0.1);
        }
        assert!(spirit.is_ripe() && (spirit.day_speed() / 50_000.0 - 1.0).abs() < 0.01);
        spirit.burn_out();
        assert!(spirit.day_speed() <= MOST_DAYS);
    }

    #[test]
    fn days_never_flicker() {
        use crate::sky::Sky;
        // Once a day takes a second or less, the hour makes no difference to the light.
        assert_eq!((blur(MOST_DAYS), blur(BLURRED), blur(TOP_SPEED)), (0.0, 1.0, 1.0));
        let noon = Sky::at(0.5).smeared(1.0);
        for i in 0..48 {
            let sky = Sky::at(i as f32 / 48.0).smeared(1.0);
            for (a, b) in [
                (sky.light_color, noon.light_color),
                (sky.ambient, noon.ambient),
                (sky.sun_direction, noon.sun_direction),
                (sky.light_direction, noon.light_direction),
            ] {
                assert!(a.distance(b) < 1e-4);
            }
        }
        let mut wild = Spirit::new(Design { days: 1e9, haste: 1e9, ..sample() }, Vec3::ZERO);
        wild.update(Vec3::ZERO, 1000.0);
        assert!(wild.day_speed() <= MOST_DAYS && wild.haste() <= MOST_HASTE);
    }
}
