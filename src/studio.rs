//! Makes every short sound in the game, without any recordings. Things that are struck ring at
//! their own few tones, loose stuff is made of hundreds of tiny grains, water is made of
//! bubbles, thunder of shock waves from all along a jagged bolt, and animals have a throat
//! that shapes the buzz of their vocal cords. Each sound has several takes, so that nothing
//! repeats itself exactly.

use std::f32::consts::{PI, TAU};

use glam::Vec3;

use crate::{chunk::Block, circuits::Part, mods, world::next_random};

/// How loud the loudest moment of every sound is, so that they can be balanced against
/// each other.
const LOUDEST_MOMENT: f32 = 0.3;
/// Length of such a moment, in seconds.
const MOMENT: f32 = 0.05;
const PEAK: f32 = 0.9;
const SPEED_OF_SOUND: f32 = 343.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Stone,
    Soil,
    Sand,
    Gravel,
    Snow,
    Wood,
    Leaves,
    Glass,
    StoneStep,
    SoilStep,
    SandStep,
    GravelStep,
    SnowStep,
    WoodStep,
    LeavesStep,
    GlassStep,
    Splash,
    Hiss,
    Fuse,
    Explosion,
    Thunder,
    FarThunder,
    Eruption,
    Moo,
    Baa,
    Cluck,
    Buzz,
    Gloam,
    Slinger,
    Crawler,
    Click,
    Thud,
    Crunch,
    Snap,
    Twang,
    Arrow,
    Hurt,
    Cloth,
    Craft,
    Birdsong,
    Frog,
    Drip,
}

impl Effect {
    pub const ALL: [Effect; 42] = [
        Effect::Stone,
        Effect::Soil,
        Effect::Sand,
        Effect::Gravel,
        Effect::Snow,
        Effect::Wood,
        Effect::Leaves,
        Effect::Glass,
        Effect::StoneStep,
        Effect::SoilStep,
        Effect::SandStep,
        Effect::GravelStep,
        Effect::SnowStep,
        Effect::WoodStep,
        Effect::LeavesStep,
        Effect::GlassStep,
        Effect::Splash,
        Effect::Hiss,
        Effect::Fuse,
        Effect::Explosion,
        Effect::Thunder,
        Effect::FarThunder,
        Effect::Eruption,
        Effect::Moo,
        Effect::Baa,
        Effect::Cluck,
        Effect::Buzz,
        Effect::Gloam,
        Effect::Slinger,
        Effect::Crawler,
        Effect::Click,
        Effect::Thud,
        Effect::Crunch,
        Effect::Snap,
        Effect::Twang,
        Effect::Arrow,
        Effect::Hurt,
        Effect::Cloth,
        Effect::Craft,
        Effect::Birdsong,
        Effect::Frog,
        Effect::Drip,
    ];

    /// What it sounds like to dig or place a block.
    pub fn of(block: Block) -> Self {
        match block {
            Block::Grass | Block::ForestGrass | Block::DryGrass | Block::Dirt => Effect::Soil,
            Block::Clay | Block::RedSoil | Block::Peat => Effect::Soil,
            Block::Sand | Block::Salt | Block::Sulfur => Effect::Sand,
            Block::Gravel => Effect::Gravel,
            Block::Snow => Effect::Snow,
            Block::Wood | Block::Tnt | Block::Planks | Block::Workbench => Effect::Wood,
            Block::OakLeaves | Block::PineLeaves | Block::Cactus => Effect::Leaves,
            Block::Ice | Block::Crystal | Block::Obsidian | Block::Lamp => Effect::Glass,
            Block::Water | Block::Flow(_) => Effect::Splash,
            Block::Lava | Block::LavaFlow(_) => Effect::Hiss,
            Block::Part(Part::ElectricLamp | Part::SolarPanel, _) => Effect::Glass,
            Block::Part(Part::WaterWheel, _) => Effect::Wood,
            Block::Mod(number) => mods::get(number).sound,
            _ => Effect::Stone,
        }
    }

    /// What it sounds like to walk on a block.
    pub fn step(block: Block) -> Self {
        match Self::of(block) {
            Effect::Stone => Effect::StoneStep,
            Effect::Soil => Effect::SoilStep,
            Effect::Sand => Effect::SandStep,
            Effect::Gravel => Effect::GravelStep,
            Effect::Snow => Effect::SnowStep,
            Effect::Wood => Effect::WoodStep,
            Effect::Leaves => Effect::LeavesStep,
            Effect::Glass => Effect::GlassStep,
            other => other,
        }
    }

    /// How many versions of it there are.
    pub fn takes(self) -> usize {
        match self {
            Effect::Thunder | Effect::FarThunder | Effect::Explosion => 4,
            Effect::Eruption | Effect::Fuse => 2,
            Effect::Moo | Effect::Baa | Effect::Buzz => 4,
            _ => 5,
        }
    }

    pub fn seconds(self) -> f32 {
        match self {
            Effect::Stone | Effect::Wood | Effect::Sand | Effect::Leaves => 0.45,
            Effect::Soil | Effect::Snow => 0.4,
            Effect::Gravel => 0.5,
            Effect::Glass => 0.8,
            Effect::StoneStep | Effect::WoodStep | Effect::GlassStep => 0.25,
            Effect::SoilStep | Effect::SandStep => 0.28,
            Effect::GravelStep | Effect::SnowStep | Effect::LeavesStep => 0.32,
            Effect::Splash => 1.3,
            Effect::Hiss => 1.6,
            Effect::Fuse | Effect::Buzz => 1.0,
            Effect::Explosion => 3.5,
            Effect::Thunder => 7.0,
            Effect::FarThunder => 9.0,
            Effect::Eruption => 6.0,
            Effect::Moo => 1.9,
            Effect::Baa => 1.0,
            Effect::Cluck => 1.1,
            Effect::Gloam => 2.4,
            Effect::Slinger => 0.9,
            Effect::Crawler => 1.1,
            Effect::Click => 0.06,
            Effect::Thud => 0.3,
            Effect::Crunch => 0.65,
            Effect::Snap => 0.5,
            Effect::Twang => 0.7,
            Effect::Arrow => 0.45,
            Effect::Hurt => 0.38,
            Effect::Cloth => 0.55,
            Effect::Craft => 0.5,
            Effect::Birdsong => 2.2,
            Effect::Frog => 1.1,
            Effect::Drip => 0.45,
        }
    }
}

/// A filter that splits sound into its low, middle and high parts. It stays steady however
/// quickly its frequency moves.
#[derive(Clone, Copy, Default)]
pub struct Filter {
    first: f32,
    second: f32,
}

impl Filter {
    /// `sharpness` is how much it favours tones right at the frequency.
    pub fn split(&mut self, input: f32, frequency: f32, sharpness: f32, rate: f32) -> [f32; 3] {
        let g = (PI * (frequency / rate).clamp(0.0001, 0.45)).tan();
        let k = 1.0 / sharpness;
        let rest = input - self.second;
        let middle = (self.first + g * rest) / (1.0 + g * (g + k));
        let low = self.second + g * middle;
        self.first = 2.0 * middle - self.first;
        self.second = 2.0 * low - self.second;
        [low, middle * k, input - k * middle - low]
    }

    pub fn low(&mut self, input: f32, frequency: f32, rate: f32) -> f32 {
        self.split(input, frequency, 0.7, rate)[0]
    }

    pub fn middle(&mut self, input: f32, frequency: f32, sharpness: f32, rate: f32) -> f32 {
        self.split(input, frequency, sharpness, rate)[1]
    }

    pub fn high(&mut self, input: f32, frequency: f32, rate: f32) -> f32 {
        self.split(input, frequency, 0.7, rate)[2]
    }
}

/// Rises quickly from 0 to 1 and then fades out.
fn burst(t: f32, attack: f32, fade: f32) -> f32 {
    if t < 0.0 {
        return 0.0;
    }
    (t / attack).min(1.0) * (-(t - attack).max(0.0) * fade).exp()
}

/// Goes smoothly from 0 to 1 between two moments.
fn ease(t: f32, from: f32, to: f32) -> f32 {
    let x = ((t - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn mix(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

/// A foot comes down on its heel, and then on its toes.
fn tread(t: f32) -> f32 {
    burst(t, 0.006, 34.0) + 0.55 * burst(t - 0.085, 0.012, 30.0)
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |most, sample| most.max(sample.abs()))
}

/// Loudness of the loudest moment.
fn loudest_moment(samples: &[f32], rate: f32) -> f32 {
    let size = ((MOMENT * rate) as usize).clamp(1, samples.len());
    let moments = samples.windows(size).step_by((size / 4).max(1));
    let power = moments.map(|moment| moment.iter().map(|x| x * x).sum::<f32>() / size as f32);
    power.fold(0.0, f32::max).sqrt()
}

/// Pushes the loud parts together, the way a very loud noise does to ears.
fn squeeze(mut samples: Vec<f32>, amount: f32) -> Vec<f32> {
    let gain = amount / peak(&samples).max(1e-6);
    samples.iter_mut().for_each(|sample| *sample = (*sample * gain).tanh());
    samples
}

/// The tones of a throat: pitch, sharpness and loudness of each.
type Throat = [(f32, f32, f32); 4];

/// Goes from one shape of the mouth to another.
fn between(a: &Throat, b: &Throat, share: f32) -> Throat {
    std::array::from_fn(|i| {
        let ((f1, q1, g1), (f2, q2, g2)) = (a[i], b[i]);
        (mix(f1, f2, share), mix(q1, q2, share), mix(g1, g2, share))
    })
}

/// How a voice changes along the way, which goes from 0 to 1.
struct Singer<'a> {
    pitch: &'a dyn Fn(f32) -> f32,
    level: &'a dyn Fn(f32) -> f32,
    throat: &'a dyn Fn(f32) -> Throat,
    /// Share of air that hisses through.
    breath: f32,
    /// How uneven the vocal cords are.
    roughness: f32,
}

/// Where one sound gets made.
struct Studio {
    rate: f32,
    random: u32,
    seconds: f32,
}

impl Studio {
    fn roll(&mut self) -> f32 {
        next_random(&mut self.random)
    }

    fn noise(&mut self) -> f32 {
        self.roll() * 2.0 - 1.0
    }

    /// Something from low to high, evenly spread for the ear.
    fn pick(&mut self, (low, high): (f32, f32)) -> f32 {
        low * (high / low).powf(self.roll())
    }

    /// A number that's a little off, by up to a share of itself.
    fn vary(&mut self, value: f32, share: f32) -> f32 {
        value * (1.0 + share * self.noise())
    }

    fn silence(&self) -> Vec<f32> {
        vec![0.0; (self.seconds * self.rate) as usize]
    }

    /// Works out a layer one sample at a time, from the time and some noise.
    fn layer(&mut self, mut sample: impl FnMut(f32, f32) -> f32) -> Vec<f32> {
        let mut layer = self.silence();
        for (i, out) in layer.iter_mut().enumerate() {
            *out = sample(i as f32 / self.rate, self.noise());
        }
        layer
    }

    /// Noise around a pitch. Both that and the level follow the time.
    fn rush(&mut self, sharpness: f32, pitch: impl Fn(f32) -> f32, level: impl Fn(f32) -> f32) -> Vec<f32> {
        let (mut filter, rate) = (Filter::default(), self.rate);
        self.layer(|t, n| filter.middle(n, pitch(t), sharpness, rate) * level(t))
    }

    /// Noise below a pitch.
    fn rumble(&mut self, pitch: impl Fn(f32) -> f32, level: impl Fn(f32) -> f32) -> Vec<f32> {
        let (mut first, mut second, rate) = (Filter::default(), Filter::default(), self.rate);
        self.layer(|t, n| second.low(first.low(n, pitch(t), rate), pitch(t), rate) * level(t))
    }

    /// A wave whose pitch follows the time.
    fn hum(&mut self, pitch: impl Fn(f32) -> f32, level: impl Fn(f32) -> f32) -> Vec<f32> {
        let (mut turn, rate) = (0.0f32, self.rate);
        self.layer(|t, _| {
            turn = (turn + pitch(t) / rate).fract();
            (TAU * turn).sin() * level(t)
        })
    }

    /// Adds a tone that rings out.
    fn ping(&self, layer: &mut [f32], start: f32, pitch: f32, fade: f32, gain: f32) {
        let from = (start * self.rate) as usize;
        let count = (8.0 / fade * self.rate) as usize;
        for (i, out) in layer.iter_mut().skip(from).take(count).enumerate() {
            let t = i as f32 / self.rate;
            *out += (TAU * pitch * t).sin() * (-t * fade).exp() * (t / 0.0007).min(1.0) * gain;
        }
    }

    /// Something hard that gets struck, from the pitch, fade and loudness of its tones.
    fn strike(&mut self, layer: &mut [f32], start: f32, size: f32, tones: &[(f32, f32, f32)]) {
        for &(pitch, fade, gain) in tones {
            let (pitch, gain) = (self.vary(pitch / size, 0.05), self.vary(gain, 0.35));
            self.ping(layer, start, pitch, fade, gain);
        }
    }

    /// Lots of tiny bits that knock into each other. `count` is how many per second there are.
    fn grains(
        &mut self,
        pitches: (f32, f32),
        fades: (f32, f32),
        sharpness: f32,
        count: impl Fn(f32) -> f32,
    ) -> Vec<f32> {
        let mut layer = self.silence();
        let mut most = 0.0f32;
        for start in 0..layer.len() {
            let chance = count(start as f32 / self.rate) / self.rate;
            most = most.max(chance);
            if self.roll() >= chance {
                continue;
            }
            let (pitch, fade) = (self.pick(pitches), self.pick(fades));
            // Stragglers are quieter than those in the thick of it.
            let gain = (0.15 + self.roll().powi(3)) * (2000.0 / pitch * chance / most).sqrt();
            let mut filter = Filter::default();
            let length = (7.0 / fade * self.rate) as usize;
            for (i, out) in layer.iter_mut().skip(start).take(length).enumerate() {
                let t = i as f32 / self.rate;
                let noise = self.noise() * burst(t, 0.0004, fade);
                *out += filter.middle(noise, pitch, sharpness, self.rate) * gain;
            }
        }
        layer
    }

    /// Bubbles of air in water. Small ones sound higher, and the pitch rises as they come up.
    fn bubbles(&mut self, pitches: (f32, f32), count: impl Fn(f32) -> f32) -> Vec<f32> {
        let mut layer = self.silence();
        let mut most = 0.0f32;
        for start in 0..layer.len() {
            let chance = count(start as f32 / self.rate) / self.rate;
            most = most.max(chance);
            if self.roll() >= chance {
                continue;
            }
            let pitch = self.pick(pitches);
            let fade = 0.043 * pitch + 0.0014 * pitch.powf(1.5);
            let rise = fade * (0.05 + 0.3 * self.roll());
            let gain = (0.2 + self.roll().powi(2)) * (600.0 / pitch).sqrt() * chance / most;
            let mut turn = 0.0f32;
            let length = (7.0 / fade * self.rate) as usize;
            for (i, out) in layer.iter_mut().skip(start).take(length).enumerate() {
                let t = i as f32 / self.rate;
                turn = (turn + pitch * (1.0 + rise * t) / self.rate).fract();
                *out += (TAU * turn).sin() * burst(t, 0.0015, fade) * gain;
            }
        }
        layer
    }

    /// A voice: puffs of air from vocal cords, shaped by a throat and a mouth.
    fn sing(&mut self, start: f32, length: f32, singer: &Singer) -> Vec<f32> {
        let mut layer = self.silence();
        let rate = self.rate;
        let mut filters = [Filter::default(); 4];
        let (mut turn, mut flow_before) = (0.0f32, 0.0f32);
        let (mut cycle_pitch, mut cycle_level) = (1.0, 1.0);
        let count = (length * rate) as usize;
        for (i, out) in layer.iter_mut().skip((start * rate) as usize).take(count).enumerate() {
            let along = i as f32 / count as f32;
            let pitch = (singer.pitch)(along) * cycle_pitch;
            turn += pitch / rate;
            if turn >= 1.0 {
                turn -= 1.0;
                cycle_pitch = 1.0 + 0.05 * singer.roughness * self.noise();
                cycle_level = 1.0 - 0.6 * singer.roughness * self.roll();
            }
            // The cords open slowly, and snap shut.
            let flow = if turn < 0.42 {
                0.5 - 0.5 * (PI * turn / 0.42).cos()
            } else if turn < 0.6 {
                (0.5 * PI * (turn - 0.42) / 0.18).cos()
            } else {
                0.0
            };
            let push = (flow - flow_before) * rate / pitch * 0.12 * cycle_level;
            flow_before = flow;
            let air = self.noise() * (0.3 + 0.7 * flow) * singer.breath;
            let source = push + air;
            let mut sound = 0.0;
            for (i, (filter, (pitch, sharpness, gain))) in filters.iter_mut().zip((singer.throat)(along)).enumerate() {
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                sound += filter.middle(source, pitch, sharpness, rate) * gain * side;
            }
            *out = sound * (singer.level)(along);
        }
        layer
    }

    /// Thunder, by adding up shock waves from every bit of a jagged bolt. They all leave at
    /// once, but the far end is kilometres away, which is what makes it roll.
    fn thunder(&mut self, distance: f32) -> Vec<f32> {
        const BIT: f32 = 7.0;
        let mut waves = Vec::new();
        let furthest = distance + SPEED_OF_SOUND * (self.seconds - 0.8);
        // Branches start somewhere on the way up, and go off to a side.
        let lean = self.noise() * PI;
        let mut starts = vec![(Vec3::new(distance, 0.0, 0.0), 1.0f32, 700)];
        while let Some((mut at, strength, bits)) = starts.pop() {
            let side = lean + self.noise() * 0.9;
            let mut heading = Vec3::new(side.cos() * 0.3, 1.0, side.sin() * 0.3);
            for _ in 0..bits {
                let wobble = Vec3::new(self.noise(), self.noise(), self.noise());
                // It climbs to the cloud, and then runs along it.
                let goal = if at.y < 900.0 {
                    Vec3::new(side.cos() * 0.4, 1.0, side.sin() * 0.4)
                } else {
                    Vec3::new(side.cos(), 0.0, side.sin())
                };
                heading = (heading * 0.55 + goal * 0.35 + wobble * 0.75).normalize_or_zero();
                at += heading * BIT;
                at.y = at.y.max(1.0);
                let away = at.length().max(20.0);
                if away > furthest {
                    break;
                }
                // Bits seen from the side are heard best.
                let facing = 1.0 - heading.dot(at / away).abs();
                let gain = strength * (0.12 + facing) * (distance.max(60.0) / away).powf(0.8);
                waves.push((away, gain));
                if strength > 0.9 && self.roll() < 0.018 {
                    starts.push((at, 0.45, 60));
                }
            }
        }
        let nearest = waves.iter().fold(f32::MAX, |least, (away, _)| least.min(*away));
        let mut layer = self.silence();
        let mut power = self.silence();
        for (away, gain) in waves {
            let start = ((away - nearest) / SPEED_OF_SOUND * self.rate) as usize;
            // The wave gets longer on its way.
            let length = ((0.0022 + away * 0.000004) * (0.7 + 0.6 * self.roll()) * self.rate) as usize;
            for (i, out) in layer.iter_mut().skip(start).take(length).enumerate() {
                *out += (1.0 - 2.0 * i as f32 / length as f32) * gain;
            }
            if let Some(power) = power.get_mut(start) {
                *power += gain;
            }
        }
        // Air soaks up the high tones first, and the land sends a blur of echoes.
        let (mut air, mut ground, mut level) = (Filter::default(), Filter::default(), 0.0f32);
        let (rate, hold) = (self.rate, (-1.0 / (0.35 * self.rate)).exp());
        let crack: Vec<f32> = layer
            .iter()
            .enumerate()
            .map(|(i, sample)| {
                let away = nearest + i as f32 / rate * SPEED_OF_SOUND;
                air.low(*sample, 9000.0 / (1.0 + away / 130.0), rate)
            })
            .collect();
        let echoes: Vec<f32> = power
            .iter()
            .map(|power| {
                level = level * hold + power;
                let noise = next_random(&mut self.random) * 2.0 - 1.0;
                ground.low(noise, 95.0, rate) * level.sqrt()
            })
            .collect();
        let far = ease(distance, 100.0, 900.0);
        let seconds = self.seconds;
        let fade = |mut layer: Vec<f32>| {
            for (i, sample) in layer.iter_mut().enumerate() {
                *sample *= ease(seconds - i as f32 / rate, 0.0, 0.5 * seconds);
            }
            layer
        };
        self.finish(vec![
            (1.0, fade(squeeze(crack, mix(3.0, 1.6, far)))),
            (mix(0.45, 0.8, far), fade(echoes)),
        ])
    }

    /// Puts layers on top of each other, with each as loud as it says, and evens out the whole.
    fn finish(&self, layers: Vec<(f32, Vec<f32>)>) -> Vec<f32> {
        let mut samples = self.silence();
        for (gain, layer) in layers {
            let gain = gain / peak(&layer).max(1e-6);
            for (out, sample) in samples.iter_mut().zip(layer) {
                *out += sample * gain;
            }
        }
        // Speakers can't play the very lowest part, and it would only use up room.
        let mut filter = Filter::default();
        for sample in &mut samples {
            *sample = filter.high(*sample, 24.0, self.rate);
        }
        let by_loudness = LOUDEST_MOMENT / loudest_moment(&samples, self.rate).max(1e-6);
        let gain = by_loudness.min(2.2 / peak(&samples).max(1e-6));
        let (count, fade) = (samples.len(), 0.012f32.min(self.seconds * 0.3) * self.rate);
        for (i, sample) in samples.iter_mut().enumerate() {
            let end = ((count - i - 1) as f32 / fade).min(1.0);
            *sample = (*sample * gain / PEAK).tanh() * PEAK * end;
        }
        samples
    }
}

/// Works out one take of a short sound, as samples from -1 to 1.
pub fn render(effect: Effect, take: usize, rate: f32) -> Vec<f32> {
    let seed = (effect as u32 * 16 + take as u32 + 1).wrapping_mul(0x9E37_79B9) | 1;
    let length = effect.seconds();
    let mut s = Studio {
        rate,
        random: seed,
        seconds: length,
    };
    // Bigger and smaller pieces sound lower and higher.
    let size = s.vary(1.0, 0.12);
    match effect {
        Effect::Stone => {
            let mut clack = s.silence();
            let tones = [(780.0, 75.0, 0.8), (1370.0, 95.0, 1.0), (2240.0, 120.0, 0.7), (3480.0, 160.0, 0.5)];
            s.strike(&mut clack, 0.0, size, &tones);
            s.strike(&mut clack, 0.028, size * 0.8, &tones.map(|(p, f, g)| (p, f, g * 0.4)));
            let layers = vec![
                (1.0, clack),
                (0.7, s.rush(0.7, |_| 2600.0, |t| burst(t, 0.0006, 170.0))),
                (0.8, s.hum(|t| 95.0 + 90.0 * (-t * 60.0).exp(), |t| burst(t, 0.002, 34.0))),
                (0.5, s.rumble(|_| 700.0, |t| burst(t, 0.002, 38.0))),
                // Crumbs fall down afterwards.
                (0.4, s.grains((900.0, 5200.0), (130.0, 420.0), 4.0, |t| 260.0 * burst(t - 0.03, 0.03, 9.0))),
            ];
            s.finish(layers)
        }
        Effect::StoneStep => {
            let mut tap = s.silence();
            let tones = [(520.0, 110.0, 1.0), (1180.0, 150.0, 0.6), (2350.0, 210.0, 0.3)];
            s.strike(&mut tap, 0.0, size, &tones);
            s.strike(&mut tap, 0.08, size * 0.85, &tones.map(|(p, f, g)| (p, f, g * 0.5)));
            let layers = vec![
                (0.6, tap),
                (0.4, s.hum(|_| 105.0, |t| burst(t, 0.004, 48.0))),
                (0.5, s.rush(0.8, |_| 1900.0, tread)),
                (0.35, s.grains((1800.0, 6000.0), (300.0, 800.0), 2.0, |t| 500.0 * tread(t))),
            ];
            s.finish(layers)
        }
        Effect::Soil => {
            let layers = vec![
                (1.0, s.hum(|t| 62.0 + 70.0 * (-t * 45.0).exp(), |t| burst(t, 0.004, 26.0))),
                (0.8, s.rumble(|t| 900.0 - 900.0 * t, |t| burst(t, 0.005, 24.0))),
                (0.6, s.grains((500.0, 2400.0), (90.0, 320.0), 1.5, |t| 900.0 * burst(t, 0.02, 11.0))),
                // Roots tear.
                (0.22, s.grains((2500.0, 6500.0), (300.0, 900.0), 1.5, |t| 500.0 * burst(t, 0.03, 16.0))),
            ];
            s.finish(layers)
        }
        Effect::SoilStep => {
            let layers = vec![
                (0.9, s.hum(|t| 58.0 + 40.0 * (-t * 50.0).exp(), |t| burst(t, 0.006, 38.0))),
                (0.8, s.rumble(|_| 620.0, tread)),
                (0.4, s.grains((900.0, 3000.0), (150.0, 500.0), 1.2, |t| 900.0 * tread(t))),
                // Blades of grass brush past the shoe.
                (0.3, s.rush(0.6, |t| 3400.0 + 5000.0 * t, |t| burst(t - 0.01, 0.05, 20.0))),
            ];
            s.finish(layers)
        }
        Effect::Sand => {
            let layers = vec![
                (1.0, s.grains((1500.0, 6500.0), (250.0, 900.0), 0.9, |t| 6000.0 * burst(t, 0.025, 10.0))),
                (0.5, s.rush(0.6, |t| 3000.0 - 3200.0 * t, |t| burst(t, 0.03, 12.0))),
                (0.6, s.rumble(|_| 420.0, |t| burst(t, 0.006, 32.0))),
            ];
            s.finish(layers)
        }
        Effect::SandStep => {
            let layers = vec![
                (1.0, s.grains((1200.0, 5000.0), (300.0, 900.0), 0.8, |t| {
                    5000.0 * (burst(t, 0.03, 26.0) + 0.7 * burst(t - 0.09, 0.03, 26.0))
                })),
                (0.6, s.rumble(|_| 330.0, tread)),
            ];
            s.finish(layers)
        }
        Effect::Gravel | Effect::GravelStep => {
            let is_step = effect == Effect::GravelStep;
            let count = |t: f32| if is_step { 700.0 * tread(t) } else { 800.0 * burst(t, 0.015, 9.0) };
            let mut stones = s.silence();
            for i in 0..if is_step { 9 } else { 18 } {
                let start = i as f32 * 0.014 + 0.012 * s.roll();
                let (pitch, gain) = (s.pick((900.0, 3600.0)), 0.2 + 0.8 * s.roll());
                s.ping(&mut stones, start, pitch, 130.0, gain * (-start * 8.0).exp());
            }
            let layers = vec![
                (0.7, stones),
                (1.0, s.grains((700.0, 4500.0), (140.0, 500.0), 2.5, count)),
                (0.6, s.rumble(|_| 480.0, |t| burst(t, 0.004, 32.0))),
            ];
            s.finish(layers)
        }
        Effect::Snow | Effect::SnowStep => {
            // Packed snow gives way in quick little jerks, which is why it creaks.
            let slip = s.vary(105.0, 0.2);
            let press = |t: f32| ease(t, 0.0, 0.05) * (-(t - 0.06).max(0.0) * 17.0).exp();
            let creak = |t: f32| {
                let jerk = 1.0 - (t * slip * (1.0 - 1.2 * t)).fract();
                press(t) * (0.25 + 0.75 * jerk * jerk)
            };
            let layers = vec![
                (1.0, s.rush(1.2, |t| 1100.0 + 1500.0 * t, creak)),
                (0.8, s.grains((500.0, 2600.0), (200.0, 600.0), 1.0, |t| 2600.0 * press(t))),
                (0.6, s.rumble(|_| 300.0, press)),
            ];
            s.finish(layers)
        }
        Effect::Wood => {
            let mut knock = s.silence();
            let tones = [(172.0, 30.0, 1.0), (338.0, 38.0, 0.8), (612.0, 52.0, 0.55), (1015.0, 75.0, 0.4), (1690.0, 110.0, 0.25)];
            s.strike(&mut knock, 0.0, size, &tones);
            let layers = vec![
                (1.0, knock),
                (0.45, s.rush(0.8, |_| 1500.0, |t| burst(t, 0.0008, 110.0))),
                // Splinters.
                (0.4, s.grains((800.0, 3800.0), (180.0, 600.0), 3.0, |t| 190.0 * burst(t - 0.01, 0.02, 11.0))),
            ];
            s.finish(layers)
        }
        Effect::WoodStep => {
            let mut boards = s.silence();
            let tones = [(118.0, 34.0, 1.0), (243.0, 45.0, 0.7), (405.0, 60.0, 0.4), (830.0, 95.0, 0.18)];
            s.strike(&mut boards, 0.0, size, &tones);
            s.strike(&mut boards, 0.085, size * 0.92, &tones.map(|(p, f, g)| (p, f, g * 0.45)));
            let layers = vec![(1.0, boards), (0.3, s.rush(0.8, |_| 1300.0, |t| tread(t * 1.6)))];
            s.finish(layers)
        }
        Effect::Leaves | Effect::LeavesStep => {
            let is_step = effect == Effect::LeavesStep;
            let (first, second) = (s.vary(0.05, 0.4), s.vary(0.2, 0.3));
            let swish = move |t: f32| {
                let wave = |at: f32| (-((t - at) / 0.055).powi(2)).exp();
                if is_step { tread(t) } else { wave(first) + 0.65 * wave(second) }
            };
            let layers = vec![
                (1.0, s.grains((2300.0, 8000.0), (300.0, 1200.0), 1.3, |t| 3200.0 * swish(t))),
                (0.35, s.rush(0.6, |t| 4200.0 + 2000.0 * t, swish)),
                (0.35, s.grains((900.0, 2400.0), (200.0, 500.0), 3.0, |t| 90.0 * swish(t))),
                (if is_step { 0.4 } else { 0.1 }, s.rumble(|_| 350.0, tread)),
            ];
            s.finish(layers)
        }
        Effect::Glass => {
            let mut ring = s.silence();
            let tones = [(1480.0, 26.0, 0.8), (2310.0, 22.0, 1.0), (3590.0, 28.0, 0.7), (5230.0, 36.0, 0.5), (7100.0, 48.0, 0.3)];
            s.strike(&mut ring, 0.0, size, &tones);
            let mut shards = s.silence();
            for _ in 0..26 {
                let start = 0.02 + 0.5 * s.roll().powi(2);
                let (pitch, fade) = (s.pick((2400.0, 9500.0)), s.pick((28.0, 90.0)));
                let gain = (0.2 + 0.8 * s.roll()) * (1.0 - 1.5 * start);
                s.ping(&mut shards, start, pitch, fade, gain);
                s.ping(&mut shards, start, pitch * 1.53, fade * 1.4, gain * 0.5);
            }
            let layers = vec![
                (0.6, ring),
                (0.7, shards),
                (0.8, s.rush(0.6, |_| 4800.0, |t| burst(t, 0.0007, 60.0))),
                (0.3, s.rumble(|_| 500.0, |t| burst(t, 0.001, 60.0))),
            ];
            s.finish(layers)
        }
        Effect::GlassStep => {
            let mut tick = s.silence();
            let tones = [(1240.0, 85.0, 1.0), (2130.0, 95.0, 0.6), (3420.0, 120.0, 0.35)];
            s.strike(&mut tick, 0.0, size, &tones);
            s.strike(&mut tick, 0.08, size * 0.9, &tones.map(|(p, f, g)| (p, f, g * 0.45)));
            let layers = vec![
                (0.7, tick),
                (0.35, s.hum(|_| 130.0, |t| burst(t, 0.003, 55.0))),
                (0.3, s.rush(0.8, |_| 3200.0, tread)),
            ];
            s.finish(layers)
        }
        Effect::Splash => {
            let layers = vec![
                (1.0, s.rumble(|t| 1300.0 * (-t * 9.0).exp() + 220.0, |t| burst(t, 0.006, 11.0))),
                (0.55, s.rush(0.6, |t| 3600.0 - 1500.0 * t, |t| burst(t, 0.03, 6.0))),
                (0.8, s.bubbles((260.0, 1500.0), |t| 75.0 * burst(t - 0.06, 0.1, 3.4))),
                // Drops fall back in.
                (0.35, s.bubbles((1200.0, 4200.0), |t| 70.0 * burst(t - 0.2, 0.15, 3.5))),
            ];
            s.finish(layers)
        }
        Effect::Hiss => {
            let level = |t: f32| burst(t, 0.02, 2.6) + 0.6 * burst(t, 0.01, 14.0);
            let layers = vec![
                (1.0, s.rush(0.5, |t| 2600.0 + 3800.0 * (-t * 3.0).exp(), level)),
                (0.5, s.grains((2500.0, 9000.0), (300.0, 1400.0), 1.5, |t| 900.0 * burst(t, 0.03, 2.2))),
                (0.3, s.bubbles((300.0, 1100.0), |t| 30.0 * burst(t, 0.05, 3.0))),
                (0.3, s.rumble(|_| 380.0, |t| burst(t, 0.03, 7.0))),
            ];
            s.finish(layers)
        }
        Effect::Fuse => {
            // Fades at both ends, so that one can take over from the next.
            let edges = |t: f32| ease(t, 0.0, 0.08) * ease(length - t, 0.0, 0.08);
            let layers = vec![
                (0.7, s.rush(0.6, |t| 5200.0 + 500.0 * (t * 40.0).sin(), edges)),
                (1.0, s.grains((2200.0, 9000.0), (400.0, 1500.0), 1.2, |t| 750.0 * edges(t))),
            ];
            s.finish(layers)
        }
        Effect::Explosion => {
            let slap = s.vary(0.19, 0.3);
            let body = |t: f32| burst(t, 0.003, 4.2) + 0.35 * burst(t - slap, 0.02, 4.0) + 0.2 * burst(t - 2.3 * slap, 0.04, 3.0);
            let boom = s.rumble(|t| 75.0 + 3200.0 * (-t * 9.0).exp(), body);
            let layers = vec![
                (1.0, squeeze(boom, 3.5)),
                (0.9, s.hum(|t| 31.0 + 62.0 * (-t * 7.0).exp(), |t| burst(t, 0.004, 2.8))),
                (0.8, s.rush(0.5, |_| 3000.0, |t| burst(t, 0.0005, 55.0))),
                (0.3, s.rumble(|_| 90.0, |t| ease(t, 0.1, 0.5) * (-t * 1.4).exp())),
                // Whatever it was comes down in pieces.
                (0.16, s.grains((400.0, 3500.0), (60.0, 300.0), 2.5, |t| 130.0 * burst(t - 0.35, 0.3, 1.7))),
            ];
            s.finish(layers)
        }
        Effect::Thunder => {
            let distance = s.vary(130.0, 0.4);
            s.thunder(distance)
        }
        Effect::FarThunder => {
            let distance = s.vary(1500.0, 0.3);
            s.thunder(distance)
        }
        Effect::Eruption => {
            let puffs: Vec<f32> = (0..7).map(|_| 0.2 + 3.6 * s.roll()).collect();
            let jet = move |t: f32| {
                let extra: f32 = puffs.iter().map(|at| 0.5 * burst(t - at, 0.05, 3.5)).sum();
                ease(length - t, 0.0, 2.5) * (burst(t, 0.05, 0.7) + extra)
            };
            let roar = s.rumble(|t| 140.0 + 900.0 * (-t * 1.2).exp(), &jet);
            let layers = vec![
                (1.0, squeeze(roar, 2.6)),
                (0.8, s.hum(|t| 27.0 + 34.0 * (-t * 3.0).exp(), |t| burst(t, 0.03, 0.9))),
                (0.25, s.rush(0.5, |t| 1700.0 - 180.0 * t, &jet)),
                (0.2, s.grains((180.0, 1600.0), (40.0, 200.0), 2.5, |t| 60.0 * burst(t - 0.6, 0.5, 0.6))),
            ];
            s.finish(layers)
        }
        Effect::Moo => {
            // It starts with the mouth shut, opens up, and closes again.
            let shut: Throat = [(210.0, 5.0, 1.0), (640.0, 6.0, 0.12), (1300.0, 7.0, 0.04), (2200.0, 7.0, 0.02)];
            let wide: Throat = [(430.0, 4.5, 1.0), (840.0, 6.0, 0.7), (1650.0, 8.0, 0.25), (2500.0, 8.0, 0.12)];
            let (base, top) = (s.vary(92.0, 0.1), s.vary(1.55, 0.08));
            let voice = Singer {
                pitch: &|x| base * (1.0 + (top - 1.0) * ease(x, 0.05, 0.45) - 0.4 * ease(x, 0.6, 1.0)),
                level: &|x| ease(x, 0.0, 0.12) * ease(1.0 - x, 0.0, 0.3),
                throat: &|x| between(&shut, &wide, ease(x, 0.2, 0.42) * (1.0 - 0.75 * ease(x, 0.75, 1.0))),
                breath: 0.05,
                roughness: 0.2,
            };
            let layers = vec![(1.0, s.sing(0.0, length, &voice))];
            s.finish(layers)
        }
        Effect::Baa => {
            let shut: Throat = [(270.0, 5.0, 1.0), (1100.0, 6.0, 0.1), (2300.0, 7.0, 0.05), (3300.0, 7.0, 0.02)];
            let wide: Throat = [(680.0, 5.0, 1.0), (1540.0, 8.0, 0.75), (2550.0, 9.0, 0.45), (3700.0, 9.0, 0.25)];
            let (base, beat) = (s.vary(215.0, 0.14), s.vary(9.5, 0.1));
            let shake = move |x: f32| (TAU * beat * x * length).sin() * ease(x, 0.1, 0.3);
            let voice = Singer {
                pitch: &|x| base * (0.88 + 0.16 * ease(x, 0.0, 0.2) - 0.14 * x) * (1.0 + 0.045 * shake(x)),
                level: &|x| ease(x, 0.0, 0.06) * ease(1.0 - x, 0.0, 0.25) * (0.68 + 0.32 * shake(x)),
                throat: &|x| between(&shut, &wide, ease(x, 0.05, 0.15)),
                breath: 0.1,
                roughness: 0.35,
            };
            let layers = vec![(1.0, s.sing(0.0, length, &voice))];
            s.finish(layers)
        }
        Effect::Cluck => {
            // Most are a few soft clucks. Some end with a long, proud one.
            let throat: Throat = [(820.0, 4.0, 1.0), (1650.0, 6.0, 0.55), (3000.0, 7.0, 0.3), (4300.0, 7.0, 0.12)];
            let is_proud = take % 5 == 3;
            let count = if is_proud { 3 } else { 2 + (s.roll() * 2.9) as usize };
            let (base, mut start, mut layers) = (s.vary(410.0, 0.1), 0.0, Vec::new());
            for i in 0..count {
                let is_long = is_proud && i == count - 1;
                let long = if is_long { 0.36 } else { s.vary(0.075, 0.2) };
                let pitch = s.vary(base, 0.07);
                let voice = Singer {
                    pitch: &|x| {
                        if is_long {
                            pitch * (1.0 + 1.1 * ease(x, 0.05, 0.4) - 0.6 * ease(x, 0.6, 1.0))
                        } else {
                            pitch * (0.85 + 0.5 * (PI * x.powf(0.6)).sin())
                        }
                    },
                    level: &|x| ease(x, 0.0, 0.12) * ease(1.0 - x, 0.0, if is_long { 0.4 } else { 0.7 }),
                    throat: &|_| throat,
                    breath: 0.12,
                    roughness: 0.3,
                };
                let gain = if is_long { 1.0 } else { 0.5 + 0.3 * s.roll() };
                layers.push((gain, s.sing(start, long, &voice)));
                start += long + s.vary(0.11, 0.35);
            }
            s.finish(layers)
        }
        Effect::Buzz => {
            // Wings, with every beat pushing a bit of air. Fades at both ends, so that one can
            // take over from the next.
            let (base, lazy) = (s.vary(158.0, 0.06), s.vary(1.7, 0.3));
            let throat: Throat = [(330.0, 1.2, 1.0), (760.0, 1.5, 0.5), (1500.0, 2.0, 0.2), (2800.0, 2.0, 0.08)];
            let voice = Singer {
                pitch: &|x| base * (1.0 + 0.05 * (TAU * lazy * x).sin() + 0.015 * (TAU * 6.3 * x).sin()),
                level: &|x| (PI * x).sin() * (0.85 + 0.15 * (TAU * 11.0 * x).sin()),
                throat: &|_| throat,
                breath: 0.03,
                roughness: 0.25,
            };
            let layers = vec![(1.0, s.sing(0.0, length, &voice))];
            s.finish(layers)
        }
        Effect::Gloam => {
            // A hollow moan that slides down, with a cold breath around it.
            let base = s.vary(128.0, 0.12);
            let swell = |x: f32| ease(x, 0.0, 0.35) * ease(1.0 - x, 0.0, 0.45);
            let hollow: Throat = [(300.0, 9.0, 1.0), (760.0, 11.0, 0.45), (2300.0, 14.0, 0.12), (3100.0, 14.0, 0.06)];
            let lower: Throat = [(240.0, 9.0, 1.0), (560.0, 11.0, 0.5), (2050.0, 14.0, 0.14), (2900.0, 14.0, 0.06)];
            let mut layers = Vec::new();
            for (apart, gain) in [(1.0, 1.0), (1.026, 0.7), (0.503, 0.5)] {
                let voice = Singer {
                    pitch: &|x| apart * base * (1.0 + 0.22 * ease(x, 0.1, 0.4) - 0.5 * ease(x, 0.45, 1.0) + 0.012 * (TAU * 5.0 * x * length).sin()),
                    level: &swell,
                    throat: &|x| between(&hollow, &lower, x),
                    breath: 0.12,
                    roughness: 0.15,
                };
                layers.push((gain, s.sing(0.0, length, &voice)));
            }
            layers.push((0.3, s.rush(6.0, |t| 900.0 + 700.0 * (t * 1.7).sin(), |t| swell(t / length))));
            s.finish(layers)
        }
        Effect::Slinger => {
            // Two rough grunts from deep in the throat.
            let throat: Throat = [(360.0, 4.0, 1.0), (980.0, 5.0, 0.6), (1900.0, 6.0, 0.3), (2900.0, 6.0, 0.15)];
            let base = s.vary(84.0, 0.12);
            let mut layers = Vec::new();
            for (start, long, gain) in [(0.0, 0.24, 0.8), (0.3, 0.55, 1.0)] {
                let voice = Singer {
                    pitch: &|x| base * (1.15 + 0.2 * (PI * x).sin() - 0.45 * x),
                    level: &|x| ease(x, 0.0, 0.12) * ease(1.0 - x, 0.0, 0.6) * (0.7 + 0.3 * (TAU * 27.0 * x * long).sin()),
                    throat: &|_| throat,
                    breath: 0.35,
                    roughness: 1.0,
                };
                layers.push((gain, s.sing(start, long, &voice)));
            }
            s.finish(layers)
        }
        Effect::Crawler => {
            // Mouthparts that rattle, faster and faster, and a hiss.
            let mut clicks = s.silence();
            let (mut at, mut gap) = (0.02, s.vary(0.075, 0.2));
            while at < length - 0.15 {
                let gain = 0.5 + 0.5 * s.roll();
                let tones = [(1350.0, 150.0, 1.0), (2900.0, 210.0, 0.8), (4700.0, 300.0, 0.4)];
                s.strike(&mut clicks, at, size, &tones.map(|(p, f, g)| (p, f, g * gain)));
                at += gap * (0.85 + 0.3 * s.roll());
                gap = (gap * 0.92).max(0.022);
            }
            let layers = vec![
                (1.0, clicks),
                (0.35, s.rush(1.2, |t| 3600.0 + 900.0 * (t * 9.0).sin(), |t| (PI * t / length).sin().powi(2))),
                (0.1, s.rumble(|_| 260.0, |t| (PI * t / length).sin())),
            ];
            s.finish(layers)
        }
        Effect::Click => {
            let mut tick = s.silence();
            s.strike(&mut tick, 0.0, 1.0, &[(1150.0, 160.0, 1.0), (2380.0, 230.0, 0.5)]);
            s.strike(&mut tick, 0.014, 0.8, &[(1150.0, 220.0, 0.35)]);
            let layers = vec![(1.0, tick), (0.25, s.rush(0.8, |_| 3500.0, |t| burst(t, 0.0005, 500.0)))];
            s.finish(layers)
        }
        Effect::Thud => {
            let layers = vec![
                (1.0, s.hum(|t| 58.0 + 95.0 * (-t * 38.0).exp(), |t| burst(t, 0.002, 21.0))),
                (0.7, s.rumble(|_| 850.0, |t| burst(t, 0.001, 42.0))),
                (0.4, s.rush(0.8, |_| 1700.0, |t| burst(t, 0.0008, 95.0))),
            ];
            s.finish(layers)
        }
        Effect::Crunch => {
            // Three bites, heard through a full mouth.
            let bites: [(f32, f32); 3] = std::array::from_fn(|i| (i as f32 * 0.19 + 0.03 * s.roll(), 1.0 - 0.25 * i as f32));
            let chew = move |t: f32| bites.iter().map(|(at, gain)| gain * burst(t - at, 0.012, 22.0)).sum::<f32>();
            let layers = vec![
                (1.0, s.grains((700.0, 3200.0), (150.0, 600.0), 2.5, |t| 900.0 * chew(t))),
                (0.5, s.rush(3.0, |_| 620.0, chew)),
                (0.5, s.rumble(|_| 260.0, chew)),
            ];
            s.finish(layers)
        }
        Effect::Snap => {
            let mut pieces = s.silence();
            s.strike(&mut pieces, 0.0, size, &[(420.0, 60.0, 1.0), (910.0, 80.0, 0.8), (1870.0, 120.0, 0.6)]);
            for i in 0..4 {
                let start = 0.1 + 0.07 * i as f32 + 0.03 * s.roll();
                s.strike(&mut pieces, start, size * 0.6, &[(620.0, 90.0, 0.3), (2750.0, 60.0, 0.15)]);
            }
            let layers = vec![
                (0.9, pieces),
                (1.0, s.rush(0.6, |_| 2800.0, |t| burst(t, 0.0005, 130.0))),
                (0.5, s.grains((900.0, 4500.0), (200.0, 700.0), 3.0, |t| 420.0 * burst(t, 0.01, 18.0))),
            ];
            s.finish(layers)
        }
        Effect::Twang => {
            let mut string = s.silence();
            let base = s.vary(148.0, 0.06);
            for i in 1..=9 {
                let i = i as f32;
                // Stiff strings are a little sharp in their high tones.
                let pitch = base * i * (1.0 + 0.0006 * i * i).sqrt();
                s.ping(&mut string, 0.0, pitch, 7.0 + 3.2 * i, (i * 0.9).sin().abs() / i);
            }
            let mut limbs = s.silence();
            s.strike(&mut limbs, 0.004, size, &[(230.0, 60.0, 1.0), (540.0, 90.0, 0.5)]);
            let layers = vec![
                (0.8, string),
                (0.7, limbs),
                (0.35, s.rush(1.2, |t| 3600.0 * (-t * 5.0).exp() + 500.0, |t| burst(t - 0.01, 0.03, 13.0))),
            ];
            s.finish(layers)
        }
        Effect::Arrow => {
            // It sticks, and the shaft wobbles.
            let mut hit = s.silence();
            s.strike(&mut hit, 0.0, size, &[(245.0, 50.0, 1.0), (570.0, 75.0, 0.6), (1320.0, 120.0, 0.3)]);
            let wobble = s.vary(64.0, 0.1);
            let layers = vec![
                (1.0, hit),
                (0.5, s.hum(|_| 190.0, |t| burst(t, 0.004, 11.0) * (0.5 + 0.5 * (TAU * wobble * 0.5 * t).sin()))),
                (0.6, s.rush(0.7, |_| 2100.0, |t| burst(t, 0.0006, 130.0))),
            ];
            s.finish(layers)
        }
        Effect::Hurt => {
            let open: Throat = [(620.0, 5.0, 1.0), (1180.0, 7.0, 0.65), (2450.0, 9.0, 0.25), (3400.0, 9.0, 0.12)];
            let shut: Throat = [(380.0, 5.0, 1.0), (900.0, 7.0, 0.4), (2300.0, 9.0, 0.1), (3300.0, 9.0, 0.05)];
            let base = s.vary(138.0, 0.08);
            let voice = Singer {
                pitch: &|x| base * (1.15 + 0.2 * (PI * x).sin() - 0.42 * x),
                level: &|x| ease(x, 0.0, 0.07) * ease(1.0 - x, 0.0, 0.7),
                throat: &|x| between(&open, &shut, x),
                breath: 0.22,
                roughness: 0.5,
            };
            let layers = vec![
                (1.0, s.sing(0.0, length, &voice)),
                (0.18, s.rush(0.8, |_| 1500.0, |t| burst(t, 0.02, 16.0))),
            ];
            s.finish(layers)
        }
        Effect::Cloth => {
            let rustle = |t: f32| (-((t - 0.08) / 0.05).powi(2)).exp() + 0.8 * (-((t - 0.27) / 0.07).powi(2)).exp();
            let mut buckle = s.silence();
            for (at, gain) in [(0.34, 1.0), (0.4, 0.5)] {
                s.strike(&mut buckle, at, size, &[(2650.0, 38.0, gain), (4120.0, 46.0, gain * 0.7), (6300.0, 60.0, gain * 0.4)]);
            }
            let layers = vec![
                (1.0, s.rush(0.6, |t| 1500.0 + 1600.0 * (t * 14.0).sin().abs(), rustle)),
                (0.5, s.grains((800.0, 3800.0), (250.0, 800.0), 1.2, |t| 900.0 * rustle(t))),
                (0.4, buckle),
            ];
            s.finish(layers)
        }
        Effect::Craft => {
            // Tap, tap, with a hammer on a bench.
            let mut taps = s.silence();
            let second = s.vary(0.17, 0.12);
            for (at, gain) in [(0.0, 0.8), (second, 1.0)] {
                let tones = [(265.0, 42.0, 1.0), (590.0, 60.0, 0.7), (1240.0, 90.0, 0.5), (3150.0, 70.0, 0.18)];
                s.strike(&mut taps, at, size, &tones.map(|(p, f, g)| (p, f, g * gain)));
            }
            let clicks = |t: f32| burst(t, 0.0006, 140.0) + burst(t - second, 0.0006, 140.0);
            let layers = vec![(1.0, taps), (0.4, s.rush(0.8, |_| 2300.0, clicks))];
            s.finish(layers)
        }
        Effect::Birdsong => {
            // A few notes of the same bird: each one slides, and some of them are trills.
            let base = s.pick((2500.0, 4300.0));
            let mut notes = Vec::new();
            let mut start = 0.03;
            while start < length - 0.45 {
                let repeats = 1 + (s.roll() * 3.6) as usize;
                let (from, to) = (s.vary(base, 0.28), s.vary(base, 0.28));
                let long = s.pick((0.05, 0.19));
                let trill = if s.roll() < 0.3 { s.pick((24.0, 42.0)) } else { 0.0 };
                for _ in 0..repeats {
                    if start + long < length - 0.05 {
                        notes.push((start, long, from, to, trill));
                    }
                    start += long + s.pick((0.025, 0.06));
                }
                start += s.pick((0.05, 0.2));
            }
            let note = |t: f32| notes.iter().copied().find(|(start, long, ..)| (*start..start + long).contains(&t));
            let pitch = |t: f32| {
                note(t).map_or(base, |(start, long, from, to, trill)| {
                    mix(from, to, ease(t, start, start + long)) * (1.0 + 0.09 * (TAU * trill * (t - start)).sin())
                })
            };
            let level = |t: f32| note(t).map_or(0.0, |(start, long, ..)| (PI * (t - start) / long).sin().powf(0.7));
            let layers = vec![
                (1.0, s.hum(pitch, level)),
                (0.1, s.hum(|t| pitch(t) * 2.0, |t| level(t).powi(2))),
                (0.03, s.rush(1.5, pitch, level)),
            ];
            s.finish(layers)
        }
        Effect::Frog => {
            // The skin under its chin snaps dozens of times in every croak.
            let (base, rate_of_snaps) = (s.vary(620.0, 0.18), s.vary(46.0, 0.15));
            let (first, second) = (s.vary(0.3, 0.12), s.vary(0.5, 0.06));
            let croak = |t: f32| {
                let one = ease(t, 0.01, 0.07) * ease(first - t, 0.0, 0.09);
                let two = ease(t, second, second + 0.06) * ease(second + first * 1.25 - t, 0.0, 0.12);
                (one + two) * (-7.0 * (t * rate_of_snaps).fract()).exp()
            };
            let layers = vec![
                (1.0, s.hum(|t| base * (1.0 + 0.12 * ease(t, 0.0, 0.3)), croak)),
                (0.6, s.hum(|_| base * 2.55, croak)),
                (0.25, s.rush(4.0, |_| base * 1.7, croak)),
            ];
            s.finish(layers)
        }
        Effect::Drip => {
            // The drop itself hardly makes a sound. It's the bubble it drags under that rings.
            let pitch = s.vary(1050.0, 0.3);
            let (gap, rise) = (s.vary(0.022, 0.3), s.vary(1.1, 0.4));
            let mut tick = s.silence();
            s.ping(&mut tick, 0.0, pitch * 3.1, 420.0, 1.0);
            let layers = vec![
                (0.2, tick),
                (1.0, s.hum(|t| pitch * (1.0 + rise * (t - gap).max(0.0) * 5.0), |t| burst(t - gap, 0.002, 38.0))),
            ];
            s.finish(layers)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// Average loudness.
    fn level(samples: &[f32]) -> f32 {
        (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn every_effect_makes_a_sound_and_ends_quietly() {
        for (i, effect) in Effect::ALL.into_iter().enumerate() {
            assert_eq!(effect as usize, i);
            for rate in [44_100.0, RATE, 96_000.0] {
                for take in 0..effect.takes() {
                    let samples = render(effect, take, rate);
                    assert!(samples.iter().all(|sample| sample.abs() <= 0.901), "{effect:?} is too loud");
                    let average = samples.iter().sum::<f32>() / samples.len() as f32;
                    assert!(average.abs() < 0.02, "{effect:?} is off centre by {average}");
                    let loudest = loudest_moment(&samples, rate);
                    assert!((0.12..0.4).contains(&loudest), "{effect:?} {take} has a loudness of {loudest}");
                    assert!(samples[0].abs() < 0.3, "{effect:?} starts with a click");
                    assert!(samples.last().unwrap().abs() < 0.01, "{effect:?} ends with a click");
                }
            }
        }
    }

    #[test]
    fn takes_differ() {
        for effect in Effect::ALL {
            let (first, second) = (render(effect, 0, RATE), render(effect, 1, RATE));
            let difference: Vec<f32> = first.iter().zip(&second).map(|(a, b)| a - b).collect();
            assert!(level(&difference) > 0.3 * level(&first), "{effect:?} always sounds the same");
        }
    }

    /// The strongest pitch in a range, by trying them all.
    fn strongest(samples: &[f32], range: std::ops::Range<u32>) -> u32 {
        let power = |pitch: u32| {
            let sums = samples.iter().enumerate().fold((0.0f32, 0.0f32), |(a, b), (i, sample)| {
                let (sin, cos) = (TAU * (pitch as f32 / RATE * i as f32).fract()).sin_cos();
                (a + sample * sin, b + sample * cos)
            });
            sums.0 * sums.0 + sums.1 * sums.1
        };
        range.step_by(4).max_by(|a, b| power(*a).total_cmp(&power(*b))).unwrap()
    }

    #[test]
    fn small_things_sound_higher_than_big_ones() {
        let pitch = |effect| {
            let samples = render(effect, 0, RATE);
            strongest(&samples[..samples.len().min(24_000)], 30..6000)
        };
        assert!(pitch(Effect::Glass) > pitch(Effect::Wood));
        assert!(pitch(Effect::WoodStep) < 500);
        assert!(pitch(Effect::Explosion) < 200);
        assert!(pitch(Effect::Moo) < pitch(Effect::Cluck));
    }

    /// Writes every sound to a file, with a picture of it: time goes right, pitch goes up.
    #[test]
    #[ignore = "writes files"]
    fn draw_sounds() {
        const WIDE: usize = 220;
        const HIGH: usize = 120;
        const WINDOW: usize = 1536;
        let folder = std::path::PathBuf::from(std::env::var("PICTURES").expect("no folder for pictures"));
        const ACROSS: usize = 7;
        let down = Effect::ALL.len().div_ceil(ACROSS);
        let (sheet_wide, sheet_high) = (ACROSS * (WIDE + 6), down * (HIGH + 6));
        let mut sheet = vec![90u8; sheet_wide * sheet_high * 3];
        for (n, effect) in Effect::ALL.into_iter().enumerate() {
            let samples = render(effect, 0, RATE);
            let (left, top) = (n % ACROSS * (WIDE + 6), n / ACROSS * (HIGH + 6));
            for x in 0..WIDE {
                let middle = x * samples.len() / WIDE;
                for y in 0..HIGH {
                    // From 40 Hz at the bottom to 12 kHz at the top.
                    let pitch = 40.0 * 300f32.powf((HIGH - 1 - y) as f32 / HIGH as f32);
                    let window = WINDOW.min((RATE / pitch * 14.0) as usize).max(256);
                    let (mut a, mut b) = (0.0f32, 0.0f32);
                    for i in 0..window {
                        let Some(sample) = (middle + i).checked_sub(window / 2).and_then(|i| samples.get(i)) else {
                            continue;
                        };
                        let shape = 0.5 - 0.5 * (TAU * i as f32 / window as f32).cos();
                        let (sin, cos) = (TAU * pitch / RATE * i as f32).sin_cos();
                        a += sample * shape * sin;
                        b += sample * shape * cos;
                    }
                    let decibels = 20.0 * ((a * a + b * b).sqrt() * 4.0 / window as f32).max(1e-6).log10();
                    let bright = ((decibels + 62.0) / 56.0).clamp(0.0, 1.0);
                    let at = ((top + y) * sheet_wide + left + x) * 3;
                    sheet[at] = (255.0 * bright) as u8;
                    sheet[at + 1] = (255.0 * bright * bright) as u8;
                    sheet[at + 2] = (255.0 * (0.25 * bright + 0.75 * bright.powi(5))) as u8;
                }
            }
            println!("{n:2} {effect:?}: loudest moment {:.2}, average {:.3}", loudest_moment(&samples, RATE), level(&samples));
        }
        let file = std::fs::File::create(folder.join("sounds.png")).unwrap();
        let mut encoder = png::Encoder::new(file, sheet_wide as u32, sheet_high as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.write_header().unwrap().write_image_data(&sheet).unwrap();
    }
}
