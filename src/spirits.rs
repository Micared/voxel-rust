//! Spirits from mods. One floats along with whoever called it and lends them its power: time that
//! runs faster and faster until a sunrise, gravity that flips, or creatures that hold still.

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

/// Seconds until a spirit without power over time is at its strongest.
const GATHERS: f32 = 3.0;

/// What a spirit can do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    Time,
    Gravity,
    Stillness,
    /// Strain gathers faster around it.
    Strain,
}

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
    pub power: Power,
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

    /// One that has been around for some time already.
    pub fn aged(design: Design, place: Vec3, age: f32) -> Self {
        Self { age, ..Self::new(design, place) }
    }

    pub fn age(&self) -> f32 {
        self.age
    }

    pub fn place(&self) -> Vec3 {
        self.place
    }

    pub fn name(&self) -> String {
        self.design.name.to_ascii_uppercase()
    }

    /// What it does right now, which is nothing once it's leaving.
    pub fn gift(&self) -> Option<Power> {
        (!self.is_leaving()).then_some(self.design.power)
    }

    /// Whether its time is up. Those with power over time wait for a sunrise instead.
    pub fn is_spent(&self) -> bool {
        self.design.power != Power::Time && !self.is_leaving() && self.age >= self.design.lasts
    }

    /// What to say when it comes, and when it goes.
    pub fn greeting(&self) -> String {
        let news = match self.design.power {
            Power::Time => "TIME IS SPEEDING UP",
            Power::Gravity => "PRESS U TO FALL UP",
            Power::Stillness => "CREATURES GROW STILL",
            Power::Strain => "STRAIN GATHERS FASTER",
        };
        format!("{} IS HERE - {news}", self.name())
    }

    pub fn farewell(&self) -> String {
        let news = match self.design.power {
            Power::Time => "LETS TIME GO",
            Power::Gravity => "LETS GO - DOWN IS DOWN AGAIN",
            Power::Stillness => "LETS EVERYONE MOVE AGAIN",
            Power::Strain => "SETTLES BACK INTO THE GROUND",
        };
        format!("{} {news}", self.name())
    }

    /// How far it has come, from 0 to 1.
    pub fn power(&self) -> f32 {
        match self.fading {
            Some((seconds, before)) => before * (1.0 - seconds / FADES).max(0.0),
            None if self.design.power == Power::Time => (self.age / self.design.lasts).min(1.0),
            None => (self.age / GATHERS).min(1.0),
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
        if self.design.power != Power::Time {
            return 1.0;
        }
        let usual = MOST_DAYS.ln();
        let beyond = ((self.day_speed().ln() - usual) / (1e6f32.ln() - usual)).clamp(0.0, 1.0);
        1.0 + (self.design.haste.clamp(1.0, MOST_HASTE) - 1.0) * self.power().sqrt() + EXTRA_HASTE * beyond
    }

    /// Whether it only waits for the next sunrise.
    pub fn is_ripe(&self) -> bool {
        // Without a limit, it goes on until it's sent away.
        self.design.power == Power::Time
            && self.fading.is_none()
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
        } else if self.design.power == Power::Time {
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
        let left = (self.design.lasts - self.age).max(0.0).ceil();
        match self.design.power {
            Power::Time => {}
            Power::Gravity => return format!("{} - U FLIPS GRAVITY - {left:.0} S LEFT", self.name()),
            Power::Stillness => return format!("{} - CREATURES HOLD STILL - {left:.0} S LEFT", self.name()),
            Power::Strain => return format!("{} - STRAIN GATHERS TWICE AS FAST - {left:.0} S LEFT", self.name()),
        }
        let days = self.days_gone.floor();
        let gone = match days {
            1.0 => "1 DAY".to_string(),
            days if days < 730.0 => format!("{days:.0} DAYS"),
            days => format!("{} YEARS", amount((days / 365.25).floor())),
        };
        format!("{} - {} - {gone} GONE BY", self.name(), self.pace())
    }

    /// Adds its model. The spirit of time is a lantern with the wings of a moth, inside rings that
    /// turn.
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

        match self.design.power {
            Power::Time => {}
            Power::Gravity => return add_plumbob(&mut add, body, &self.design, self.age, power),
            Power::Stillness => return add_shell(&mut add, body, &self.design, self.age, power),
            Power::Strain => return add_cairn(&mut add, body, &self.design, self.age, power),
        }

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

/// A brass weight on a cord that hangs upwards from a reel, with pebbles that rise around it.
fn add_plumbob(
    add: &mut impl FnMut(Mat4, Vec3, Vec3, Layer, f32),
    body: Mat4,
    design: &Design,
    age: f32,
    power: f32,
) {
    let (wood, trim, glow) = (design.body, design.trim, design.glow);
    let swing = 0.1 * (age * 1.3).sin();
    let weight = body * Mat4::from_translation(Vec3::Y * -0.5) * Mat4::from_rotation_z(swing);
    let spun = weight * Mat4::from_rotation_y(age * 0.5);
    // Middle, half the width and half the height of each tier, up to the point.
    let bright = 0.5 + 0.5 * power;
    let tiers = [
        (0.52, 0.09, 0.08, wood, 0.0),
        (0.64, 0.2, 0.05, trim, 0.12),
        (0.78, 0.3, 0.09, trim, 0.12),
        (0.91, 0.27, 0.04, glow, bright),
        (1.03, 0.25, 0.08, trim, 0.12),
        (1.18, 0.18, 0.08, trim, 0.12),
        (1.33, 0.11, 0.08, trim, 0.12),
        (1.5, 0.045, 0.1, glow, bright),
    ];
    for (y, wide, high, layer, shine) in tiers {
        for (turn, trimmed) in [(0.0, 1.0), (PI / 4.0, 0.94)] {
            let half = Vec3::new(wide, high * trimmed, wide);
            add(spun * Mat4::from_rotation_y(turn), Vec3::Y * y - half, Vec3::Y * y + half, layer, shine);
        }
    }
    add(weight, Vec3::new(-0.012, 0.0, -0.012), Vec3::new(0.012, 0.46, 0.012), trim, 0.1);
    // The reel, which lies on its side.
    let reel = body * Mat4::from_translation(Vec3::Y * -0.58) * Mat4::from_rotation_x(age * 0.8);
    for turn in [0.0, PI / 4.0] {
        let reel = reel * Mat4::from_rotation_x(turn);
        add(reel, Vec3::new(-0.16, -0.08, -0.08), Vec3::new(0.16, 0.08, 0.08), trim, 0.0);
        for side in [-0.18, 0.18] {
            let deep = 0.025 + turn * 0.004;
            add(reel, Vec3::new(side - deep, -0.17, -0.17), Vec3::new(side + deep, 0.17, 0.17), wood, 0.0);
        }
    }
    let stone = Layer::from(crate::textures::Texture::Stone);
    for i in 0..14 {
        let (layer, shine) = if i % 5 == 0 { (glow, 0.9) } else { (stone, 0.0) };
        let i = i as f32;
        let rise = (i / 14.0 + age * (0.05 + 0.08 * power)).fract();
        let turn = i * 2.4 + age * 0.4;
        let away = 0.75 + 0.14 * (i % 4.0);
        let spot = Vec3::new(turn.cos() * away, rise * 2.6 - 1.2, turn.sin() * away);
        // They grow and shrink, so that none of them pops up out of nothing.
        let half = Vec3::splat((0.05 + 0.025 * (i % 3.0)) * (rise * PI).sin());
        let tumble = Mat4::from_rotation_y(age + i) * Mat4::from_rotation_x(age * 0.7 + i * 1.9);
        add(body * Mat4::from_translation(spot) * tumble, -half, half, layer, shine);
    }
}

/// A coiled shell above ripples that hardly spread, with drops that hang in the air.
fn add_shell(
    add: &mut impl FnMut(Mat4, Vec3, Vec3, Layer, f32),
    body: Mat4,
    design: &Design,
    age: f32,
    power: f32,
) {
    const PIECES: u32 = 34;
    let (shell, trim, glow) = (design.body, design.trim, design.glow);
    // Things that shine give off warm light, which would spoil its cool colors.
    let add = &mut |place: Mat4, a: Vec3, b: Vec3, layer: Layer, shine: f32| add(place, a, b, layer, shine * 0.06);
    let sway = 0.5 + 0.12 * (age * 0.6).sin();
    let coil = body * Mat4::from_translation(Vec3::Y * 0.2) * Mat4::from_rotation_y(sway);
    for i in 0..PIECES {
        let angle = 0.38 * i as f32;
        let radius = 0.08 * (0.066 * i as f32).exp();
        let piece = coil * Mat4::from_rotation_z(-angle) * Mat4::from_translation(Vec3::Y * radius);
        // Wider towards the mouth, and in stripes.
        let (long, high) = (radius * 0.24 + 0.012, radius * 0.38);
        let deep = radius * 0.42 + 0.0015 * (i % 2) as f32;
        let layer = if i % 4 == 3 { trim } else { shell };
        add(piece, Vec3::new(-long, -high, -deep), Vec3::new(long, high, deep), layer, 0.08);
        if i == PIECES - 1 {
            let (high, deep) = (high * 0.7, deep * 0.7);
            add(piece, Vec3::new(long, -high, -deep), Vec3::new(long + 0.03, high, deep), glow, 0.4 + 0.6 * power);
        }
    }
    for i in 0..4 {
        let spread = (i as f32 / 4.0 + age * 0.03).fract();
        let ring = body * Mat4::from_translation(Vec3::Y * -0.85) * Mat4::from_rotation_x(PI / 2.0);
        add_ring(add, ring, 0.25 + 0.95 * spread, if i % 2 == 0 { trim } else { glow }, glow);
    }
    for i in 0..9 {
        let i = i as f32;
        let turn = i * 2.4 + age * 0.05;
        let away = 0.5 + 0.12 * (i % 5.0);
        let spot = Vec3::new(turn.cos() * away, -0.65 + 0.17 * (i * 3.0 % 7.0), turn.sin() * away);
        let drop = body * Mat4::from_translation(spot);
        for (y, wide) in [(0.0, 0.032), (0.04, 0.02), (0.07, 0.009)] {
            let half = Vec3::new(wide, 0.024, wide);
            add(drop, Vec3::Y * y - half, Vec3::Y * y + half, glow, 0.6);
        }
    }
}

/// Flat stones piled on top of each other that never quite touch, with light in the gaps that
/// trickles down through them.
fn add_cairn(
    add: &mut impl FnMut(Mat4, Vec3, Vec3, Layer, f32),
    body: Mat4,
    design: &Design,
    age: f32,
    power: f32,
) {
    // Half the width and half the height of each stone, and how far off the middle it lies.
    let stones = [
        (0.52, 0.13, 0.0),
        (0.4, 0.1, 0.05),
        (0.46, 0.08, -0.06),
        (0.3, 0.12, 0.04),
        (0.34, 0.07, -0.03),
        (0.2, 0.1, 0.03),
        (0.12, 0.08, 0.0),
    ];
    let mut y = -0.95;
    for (i, (wide, high, off)) in stones.into_iter().enumerate() {
        let number = i as f32;
        let gap = 0.05 + 0.035 * (1.0 + (age * 1.1 + number * 0.9).sin()) * (0.4 + 0.6 * power);
        y += high;
        let stone = body
            * Mat4::from_translation(Vec3::new(off, y, off * 0.6))
            * Mat4::from_rotation_y(number * 1.9 + 0.12 * (age * 0.4 + number).sin());
        let layer = if i % 3 == 1 { design.trim } else { design.body };
        for (turn, share) in [(0.0, 1.0), (0.7, 0.93)] {
            let half = Vec3::new(wide * share, high * share, wide * 0.8 * share);
            add(stone * Mat4::from_rotation_y(turn), -half, half, layer, 0.0);
        }
        y += high;
        if i + 1 < stones.len() {
            let half = Vec3::new(wide * 0.45, gap * 0.35, wide * 0.4);
            let seam = body * Mat4::from_translation(Vec3::new(off, y + gap * 0.5, off * 0.6));
            add(seam, -half, half, design.glow, 0.15 + 0.2 * power);
        }
        y += gap;
    }
    // Grains that run down around it, and fade in and out on the way.
    for i in 0..12 {
        let i = i as f32;
        let fall = (i / 12.0 + age * 0.16).fract();
        let (turn, away) = (i * 2.4 + fall * 2.0, 0.42 + 0.3 * fall);
        let spot = Vec3::new(turn.cos() * away, 0.85 - 1.9 * fall, turn.sin() * away);
        let half = Vec3::splat(0.035 * (fall * PI).sin());
        add(body, spot - half, spot + half, design.glow, 0.2);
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
        power: Power::Time,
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
    fn other_spirits_leave_time_alone() {
        for power in [Power::Gravity, Power::Stillness, Power::Strain] {
            let mut spirit = Spirit::new(Design { power, ..sample() }, Vec3::ZERO);
            spirit.cap = Cap::Off;
            while !spirit.is_spent() {
                assert!(spirit.gift() == Some(power) && !spirit.is_ripe());
                assert!((spirit.day_speed(), spirit.haste(), spirit.weather_speed()) == (1.0, 1.0, 1.0));
                spirit.update(Vec3::ZERO, 0.1);
            }
            let mut mesh = MeshData::default();
            spirit.add_to(&mut mesh, 0.3, 1.0);
            assert!(!mesh.vertices.is_empty());
            spirit.send_away();
            assert!(spirit.gift().is_none() && !spirit.is_spent());
        }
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
