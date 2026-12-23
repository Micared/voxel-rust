//! Everything you hear. There are no recordings: all of it is worked out from noise and
//! simple waves when the game starts, or while it plays.

use std::{
    f32::consts::{PI, TAU},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use cpal::{
    FromSample, SampleFormat, SizedSample, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use glam::Vec3;

use crate::{camera::Camera, chunk::Block, mods, world::next_random};

/// Blocks that sound travels in a second, so thunder comes after the flash.
const SPEED_OF_SOUND: f32 = 343.0;
/// Most short sounds at once. Any more would only be a blur.
const MAX_VOICES: usize = 48;
/// Time between attempts to find speakers after losing them.
const RETRY_INTERVAL: Duration = Duration::from_secs(3);
/// Background sounds fade out if the game says nothing for this long, in seconds.
const PATIENCE: f32 = 0.6;
const LOUDNESS: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Stone,
    Soil,
    Sand,
    Wood,
    Leaves,
    Glass,
    Splash,
    Hiss,
    Fuse,
    Explosion,
    Thunder,
    Eruption,
    Moo,
    Baa,
    Cluck,
    Buzz,
    Click,
}

impl Effect {
    const ALL: [Effect; 17] = [
        Effect::Stone,
        Effect::Soil,
        Effect::Sand,
        Effect::Wood,
        Effect::Leaves,
        Effect::Glass,
        Effect::Splash,
        Effect::Hiss,
        Effect::Fuse,
        Effect::Explosion,
        Effect::Thunder,
        Effect::Eruption,
        Effect::Moo,
        Effect::Baa,
        Effect::Cluck,
        Effect::Buzz,
        Effect::Click,
    ];

    /// What it sounds like to dig, place or walk on a block.
    pub fn of(block: Block) -> Self {
        match block {
            Block::Grass | Block::ForestGrass | Block::DryGrass | Block::Dirt => Effect::Soil,
            Block::Clay | Block::RedSoil | Block::Peat => Effect::Soil,
            Block::Sand | Block::Snow | Block::Gravel | Block::Salt | Block::Sulfur => Effect::Sand,
            Block::Wood | Block::Tnt => Effect::Wood,
            Block::OakLeaves | Block::PineLeaves | Block::Cactus => Effect::Leaves,
            Block::Ice | Block::Crystal | Block::Obsidian => Effect::Glass,
            Block::Water | Block::Flow(_) => Effect::Splash,
            Block::Lava | Block::LavaFlow(_) => Effect::Hiss,
            Block::Mod(number) => mods::get(number).sound,
            _ => Effect::Stone,
        }
    }

    fn seconds(self) -> f32 {
        match self {
            Effect::Stone | Effect::Soil | Effect::Wood => 0.22,
            Effect::Sand | Effect::Leaves => 0.26,
            Effect::Glass => 0.45,
            Effect::Splash => 0.7,
            Effect::Hiss => 1.3,
            Effect::Fuse => 1.0,
            Effect::Explosion => 2.6,
            Effect::Thunder => 6.0,
            Effect::Eruption => 5.0,
            Effect::Moo => 1.5,
            Effect::Baa => 0.85,
            Effect::Cluck => 0.75,
            Effect::Buzz => 1.0,
            Effect::Click => 0.05,
        }
    }
}

/// How loud each background sound is, from 0 to 1.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ambience {
    pub wind: f32,
    pub rain: f32,
    pub water: f32,
    pub lava: f32,
    pub fire: f32,
    pub rumble: f32,
    pub crickets: f32,
    /// How dull everything gets, as it does under water.
    pub muffled: f32,
}

impl Ambience {
    /// Moves every level part of the way to another one.
    fn approach(&mut self, other: &Self, share: f32) {
        let pairs = [
            (&mut self.wind, other.wind),
            (&mut self.rain, other.rain),
            (&mut self.water, other.water),
            (&mut self.lava, other.lava),
            (&mut self.fire, other.fire),
            (&mut self.rumble, other.rumble),
            (&mut self.crickets, other.crickets),
            (&mut self.muffled, other.muffled),
        ];
        for (level, target) in pairs {
            *level += (target.clamp(0.0, 1.0) - *level) * share;
        }
    }
}

enum Message {
    Ambience(Ambience),
    Mute(bool),
    Play {
        effect: Effect,
        speed: f32,
        left: f32,
        right: f32,
        delay: f32,
    },
}

/// A filter that splits sound into its low, middle and high parts.
#[derive(Clone, Copy, Default)]
struct Filter {
    low: f32,
    middle: f32,
}

impl Filter {
    /// `sharpness` is how much it favours tones right at the frequency.
    fn split(&mut self, input: f32, frequency: f32, sharpness: f32, rate: f32) -> [f32; 3] {
        let f = 2.0 * (PI * (frequency / rate).min(0.16)).sin();
        self.low += f * self.middle;
        let high = input - self.low - self.middle / sharpness;
        self.middle += f * high;
        [self.low, self.middle, high]
    }

    fn low(&mut self, input: f32, frequency: f32, rate: f32) -> f32 {
        self.split(input, frequency, 0.8, rate)[0]
    }

    fn middle(&mut self, input: f32, frequency: f32, sharpness: f32, rate: f32) -> f32 {
        self.split(input, frequency, sharpness, rate)[1]
    }

    fn high(&mut self, input: f32, frequency: f32, rate: f32) -> f32 {
        self.split(input, frequency, 0.8, rate)[2]
    }
}

fn noise(random: &mut u32) -> f32 {
    next_random(random) * 2.0 - 1.0
}

/// Rises quickly from 0 to 1 and then fades out.
fn burst(t: f32, attack: f32, fade: f32) -> f32 {
    if t < 0.0 {
        return 0.0;
    }
    (t / attack).min(1.0) * (-(t - attack).max(0.0) * fade).exp()
}

/// Works out one short sound, as samples from -1 to 1.
fn render(effect: Effect, rate: f32) -> Vec<f32> {
    let length = effect.seconds();
    let mut random = 7919 * (effect as u32 + 1);
    let [mut a, mut b, mut c] = [Filter::default(); 3];
    // How far along two waves are, in turns, and a level that wanders about.
    let (mut turn, mut second_turn, mut drift) = (0.0f32, 0.0f32, 0.0f32);
    let mut samples: Vec<f32> = (0..(length * rate) as u32)
        .map(|i| {
            let t = i as f32 / rate;
            let n = noise(&mut random);
            let wave = |turn: &mut f32, frequency: f32| {
                *turn = (*turn + frequency / rate).fract();
                *turn
            };
            match effect {
                Effect::Stone => {
                    let chips = burst(t, 0.001, 45.0) + 0.5 * burst(t - 0.035, 0.001, 60.0);
                    a.middle(n, 1700.0, 1.5, rate) * chips
                        + b.middle(n, 420.0, 2.5, rate) * burst(t, 0.002, 32.0)
                }
                Effect::Soil => {
                    let crumbs = 0.6 + 0.4 * (t * 190.0).sin();
                    a.low(n, 620.0, rate) * burst(t, 0.006, 26.0) * crumbs
                        + b.middle(n, 2100.0, 0.8, rate) * burst(t, 0.004, 48.0) * 0.18
                }
                Effect::Sand => {
                    a.middle(n, 3100.0, 0.7, rate) * burst(t, 0.02, 20.0)
                        + b.low(n, 500.0, rate) * burst(t, 0.005, 40.0) * 0.6
                }
                Effect::Wood => {
                    let knock = (TAU * wave(&mut turn, 210.0)).sin()
                        + 0.5 * (TAU * wave(&mut second_turn, 565.0)).sin();
                    knock * burst(t, 0.001, 38.0) * 0.6
                        + a.middle(n, 1100.0, 1.0, rate) * burst(t, 0.001, 70.0)
                }
                Effect::Leaves => {
                    drift += (next_random(&mut random).powi(6) - drift) * 0.02;
                    a.high(n, 2600.0, rate) * burst(t, 0.03, 16.0) * (0.2 + drift * 4.0)
                }
                Effect::Glass => {
                    let ring = [2093.0, 3322.0, 4811.0, 6150.0];
                    let tones = ring.iter().enumerate().map(|(i, tone)| {
                        (TAU * tone * t).sin() * (-t * (9.0 + 6.0 * i as f32)).exp()
                    });
                    tones.sum::<f32>() * 0.3 * (t / 0.001).min(1.0)
                        + a.high(n, 3000.0, rate) * burst(t, 0.001, 70.0) * 0.4
                }
                Effect::Splash => {
                    let bubble = 420.0 + 700.0 * (t * 9.0).fract();
                    a.middle(n, 1500.0 - 1300.0 * t, 0.7, rate) * burst(t, 0.012, 7.0)
                        + (TAU * wave(&mut turn, bubble)).sin() * burst(t - 0.12, 0.05, 8.0) * 0.12
                }
                Effect::Hiss => a.high(n, 3300.0, rate) * burst(t, 0.03, 3.6),
                Effect::Fuse => {
                    drift += (next_random(&mut random).powi(8) - drift) * 0.05;
                    let edges = (t / 0.05).min((length - t) / 0.05).clamp(0.0, 1.0);
                    a.high(n, 3800.0, rate) * (0.35 + 3.0 * drift) * edges
                }
                Effect::Explosion => {
                    let pitch = 34.0 + 60.0 * (-t * 9.0).exp();
                    let boom = a.low(n, 90.0 + 2600.0 * (-t * 6.0).exp(), rate);
                    boom * burst(t, 0.002, 2.3) * 1.4
                        + (TAU * wave(&mut turn, pitch)).sin() * burst(t, 0.004, 3.2)
                }
                Effect::Thunder => {
                    // A crack, and then rumbles from ever further along the bolt.
                    drift += noise(&mut random) * 0.02 - drift * 0.0004;
                    let roll = 0.35 + (drift * 1.6 + 0.4 * (t * 3.1).sin()).abs();
                    let crack = a.middle(n, 1400.0, 0.6, rate) * burst(t, 0.002, 7.0);
                    let rumble = b.low(n, 70.0 + 260.0 * (-t * 1.3).exp(), rate);
                    crack * 0.7 + rumble * burst(t, 0.08, 0.75) * roll.min(1.5) * 2.4
                }
                Effect::Eruption => {
                    let roar = a.low(n, 130.0 + 700.0 * (-t * 1.6).exp(), rate);
                    let pitch = 27.0 + 30.0 * (-t * 4.0).exp();
                    roar * burst(t, 0.03, 0.85) * (1.0 + 0.4 * (t * 23.0).sin())
                        + (TAU * wave(&mut turn, pitch)).sin() * burst(t, 0.02, 1.1) * 0.8
                }
                Effect::Moo => {
                    let along = t / length;
                    let pitch = 88.0 + 42.0 * (PI * along.powf(0.7)).sin();
                    let voice = wave(&mut turn, pitch) * 2.0 - 1.0 + n * 0.04;
                    // The mouth opens and closes again.
                    let open = (PI * along).sin();
                    let throat = a.middle(voice, 260.0 + 330.0 * open, 3.0, rate);
                    let mouth = b.middle(voice, 700.0 + 350.0 * open, 5.0, rate);
                    (throat + mouth * 0.5 * open) * (t / 0.12).min(1.0) * ((length - t) / 0.35).min(1.0)
                }
                Effect::Baa => {
                    let shake = 1.0 + 0.035 * (TAU * 8.5 * t).sin();
                    let voice = wave(&mut turn, (330.0 - 70.0 * t) * shake) * 2.0 - 1.0 + n * 0.08;
                    let warble = 0.6 + 0.4 * (TAU * 8.5 * t).sin();
                    let sound = a.middle(voice, 820.0, 3.0, rate) + b.middle(voice, 1900.0, 5.0, rate) * 0.6;
                    sound * warble * (t / 0.04).min(1.0) * ((length - t) / 0.2).min(1.0)
                }
                Effect::Cluck => {
                    // Two short ones and a long, rising one.
                    let calls = [(0.0, 0.05, 520.0), (0.16, 0.05, 560.0), (0.33, 0.24, 610.0)];
                    let call = calls.iter().rev().find(|(start, ..)| t >= *start);
                    let &(start, hold, pitch) = call.unwrap_or(&calls[0]);
                    let age = t - start;
                    let pitch = pitch + 420.0 * (PI * (age / hold).min(1.0)).sin();
                    let voice = wave(&mut turn, pitch) * 2.0 - 1.0 + n * 0.1;
                    let level = burst(age, 0.008, if age > hold { 40.0 } else { 3.0 });
                    a.middle(voice, 1250.0, 2.0, rate) * level
                }
                Effect::Buzz => {
                    let pitch = 178.0 + 9.0 * (TAU * 2.0 * t).sin();
                    let voice = wave(&mut turn, pitch) + wave(&mut second_turn, pitch * 1.013) - 1.0;
                    // Fades at both ends, so that one can take over from the next.
                    c.low(voice, 1500.0, rate) * (PI * t / length).sin()
                }
                Effect::Click => a.middle(n, 1300.0, 2.0, rate) * burst(t, 0.001, 130.0),
            }
        })
        .collect();

    let loudest = samples.iter().fold(0.0f32, |most, sample| most.max(sample.abs()));
    let fade = 0.01 * rate;
    let count = samples.len();
    for (i, sample) in samples.iter_mut().enumerate() {
        *sample *= 0.9 / loudest.max(0.001) * ((count - i) as f32 / fade).min(1.0);
    }
    samples
}

/// One short sound that is playing.
struct Voice {
    samples: Arc<[f32]>,
    position: f32,
    speed: f32,
    left: f32,
    right: f32,
    /// Samples to wait before it gets here.
    delay: u32,
}

/// Noise for one ear.
#[derive(Default)]
struct Ear {
    wind: Filter,
    whistle: Filter,
    rain: Filter,
    drops: Filter,
    drop: f32,
    water: Filter,
    gurgle: Filter,
    lava: Filter,
    fire: Filter,
    crackle: Filter,
    pop: f32,
    rumble: Filter,
    muffle: Filter,
}

/// Puts everything together. Lives on the thread that feeds the speakers.
struct Mixer {
    rate: f32,
    bank: Vec<Arc<[f32]>>,
    receiver: Receiver<Message>,
    voices: Vec<Voice>,
    wanted: Ambience,
    now: Ambience,
    volume: f32,
    is_muted: bool,
    /// Seconds since the game last said anything.
    silence: f32,
    ears: [Ear; 2],
    clock: f32,
    /// How fast water and lava bubble at the moment, which wanders about.
    bubble: f32,
    bubble_turn: f32,
    random: u32,
}

impl Mixer {
    fn new(rate: f32, receiver: Receiver<Message>) -> Self {
        Self {
            rate,
            bank: Effect::ALL.map(|effect| render(effect, rate).into()).to_vec(),
            receiver,
            voices: Vec::new(),
            wanted: Ambience::default(),
            now: Ambience::default(),
            volume: 1.0,
            is_muted: false,
            silence: 0.0,
            ears: Default::default(),
            clock: 0.0,
            bubble: 0.0,
            bubble_turn: 0.0,
            random: 0x2F6E_2B1,
        }
    }

    fn listen(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::Ambience(ambience) => {
                    self.wanted = ambience;
                    self.silence = 0.0;
                }
                Message::Mute(is_muted) => self.is_muted = is_muted,
                Message::Play {
                    effect,
                    speed,
                    left,
                    right,
                    delay,
                } => {
                    if self.voices.len() < MAX_VOICES {
                        self.voices.push(Voice {
                            samples: self.bank[effect as usize].clone(),
                            position: 0.0,
                            speed,
                            left,
                            right,
                            delay: (delay * self.rate) as u32,
                        });
                    }
                }
            }
        }
        if self.silence > PATIENCE {
            self.wanted = Ambience::default();
        }
        self.voices
            .retain(|voice| (voice.position as usize) + 1 < voice.samples.len());
    }

    /// The next sample for the left and right ear.
    fn next(&mut self) -> [f32; 2] {
        let step = 1.0 / self.rate;
        self.silence += step;
        self.clock = (self.clock + step) % 1000.0;
        self.now.approach(&self.wanted, step * 3.0);
        let volume = if self.is_muted { 0.0 } else { LOUDNESS };
        self.volume += (volume - self.volume) * step * 12.0;

        let mut out = [0.0; 2];
        for voice in &mut self.voices {
            if voice.delay > 0 {
                voice.delay -= 1;
                continue;
            }
            let i = voice.position as usize;
            let Some(&[before, after]) = voice.samples.get(i..i + 2).and_then(|pair| pair.first_chunk()) else {
                continue;
            };
            let sample = before + (after - before) * voice.position.fract();
            voice.position += voice.speed;
            out[0] += sample * voice.left;
            out[1] += sample * voice.right;
        }

        let (rate, now, t) = (self.rate, self.now, self.clock);
        let random = &mut self.random;
        // Bubbles rise in pitch as they come up.
        if next_random(random) < step * 7.0 {
            self.bubble = 1.0;
        }
        self.bubble *= 1.0 - step * 11.0;
        let pitch = 90.0 + 190.0 * (1.0 - self.bubble);
        self.bubble_turn = (self.bubble_turn + pitch * step).fract();
        let bubble = (TAU * self.bubble_turn).sin() * self.bubble * self.bubble;
        let chirps = if now.crickets > 0.001 {
            let is_on = (t * 0.83).fract() < 0.4;
            let pulse = (TAU * 31.0 * t).sin().max(0.0);
            if is_on { (TAU * 4350.0 * t).sin() * pulse } else { 0.0 }
        } else {
            0.0
        };

        for (i, ear) in self.ears.iter_mut().enumerate() {
            let side = i as f32 * 1.7;
            let n = noise(random);
            let mut sound = 0.0;
            if now.wind > 0.001 {
                let gust = 0.7 + 0.3 * (t * 0.37 + side).sin() * (t * 0.91 + side).cos();
                let moan = ear.wind.middle(n, 130.0 + 420.0 * now.wind * gust, 1.1, rate);
                let whistle = ear.whistle.middle(n, 500.0 + 500.0 * now.wind * gust, 14.0, rate);
                sound += (moan * 0.55 + whistle * 0.05 * now.wind) * now.wind * gust;
            }
            if now.rain > 0.001 {
                if next_random(random) < now.rain * step * 220.0 {
                    ear.drop = 0.3 + 0.7 * next_random(random);
                }
                ear.drop *= 1.0 - step * 260.0;
                sound += ear.rain.high(n, 2300.0, rate) * 0.1 * now.rain;
                sound += ear.drops.middle(n, 1900.0, 2.0, rate) * ear.drop * 0.35 * now.rain;
            }
            if now.water > 0.001 {
                let lap = 0.75 + 0.25 * (t * 1.3 + side).sin();
                let rush = ear.water.middle(n, 520.0, 0.6, rate) * 0.22 * lap;
                let wobble = 900.0 + 350.0 * (t * 5.3 + side).sin() * (t * 3.1).cos();
                sound += (rush + ear.gurgle.middle(n, wobble, 5.0, rate) * 0.035) * now.water;
            }
            if now.lava > 0.001 {
                sound += (ear.lava.low(n, 110.0, rate) * 0.8 + bubble * 0.22) * now.lava;
            }
            if now.fire > 0.001 {
                // Bits of wood burst open, over a low roar.
                if next_random(random) < step * 14.0 {
                    ear.pop = 0.2 + 0.8 * next_random(random).powi(3);
                }
                ear.pop *= 1.0 - step * 190.0;
                let flicker = 0.7 + 0.3 * (t * 11.0 + side).sin() * (t * 4.3).cos();
                sound += ear.fire.low(n, 210.0, rate) * 0.35 * flicker * now.fire;
                sound += ear.crackle.middle(n, 2300.0, 1.2, rate) * ear.pop * 1.1 * now.fire;
            }
            if now.rumble > 0.001 {
                let throb = 0.75 + 0.25 * (t * 7.0 + side).sin();
                sound += ear.rumble.low(n, 58.0, rate) * 3.2 * throb * now.rumble;
            }
            sound += chirps * 0.035 * now.crickets;
            let total = out[i] + sound;
            // Water swallows everything but the lowest sounds.
            let dull = ear.muffle.low(total, 420.0, rate);
            out[i] = ((total + (dull - total) * now.muffled) * self.volume).tanh();
        }
        out
    }

    fn fill<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        self.listen();
        for frame in data.chunks_mut(channels) {
            let [left, right] = self.next();
            for (i, sample) in frame.iter_mut().enumerate() {
                *sample = T::from_sample(match (channels, i) {
                    (1, _) => (left + right) * 0.5,
                    (_, 0) => left,
                    (_, 1) => right,
                    _ => 0.0,
                });
            }
        }
    }
}

/// The game's end of the line to the speakers. Without any, it all stays silent.
pub struct Sound {
    line: Option<(Stream, Sender<Message>)>,
    is_broken: Arc<AtomicBool>,
    next_try: Instant,
    is_muted: bool,
    random: u32,
}

impl Sound {
    pub fn new() -> Self {
        let mut sound = Self {
            line: None,
            is_broken: Arc::new(AtomicBool::new(true)),
            next_try: Instant::now(),
            is_muted: false,
            random: 0x5EED,
        };
        sound.check();
        sound
    }

    /// Looks for speakers if there aren't any, or if they've been unplugged.
    fn check(&mut self) {
        if !self.is_broken.load(Ordering::Relaxed) || Instant::now() < self.next_try {
            return;
        }
        self.next_try = Instant::now() + RETRY_INTERVAL;
        self.line = None;
        self.is_broken = Arc::new(AtomicBool::new(false));
        match open(self.is_broken.clone()) {
            Ok(line) => {
                self.line = Some(line);
                self.send(Message::Mute(self.is_muted));
            }
            Err(error) => {
                eprintln!("no sound: {error}");
                self.is_broken.store(true, Ordering::Relaxed);
            }
        }
    }

    fn send(&self, message: Message) {
        if let Some((_, sender)) = &self.line {
            // This only fails when the speakers are gone, which `check` deals with.
            let _ = sender.send(message);
        }
    }

    pub fn toggle_mute(&mut self) -> bool {
        self.is_muted = !self.is_muted;
        self.send(Message::Mute(self.is_muted));
        self.is_muted
    }

    /// Call once per frame.
    pub fn set_ambience(&mut self, ambience: Ambience) {
        self.check();
        self.send(Message::Ambience(ambience));
    }

    /// Plays something right here. No two times sound quite the same.
    pub fn play(&mut self, effect: Effect, volume: f32, speed: f32) {
        let speed = speed * (0.92 + 0.16 * next_random(&mut self.random));
        self.send(Message::Play {
            effect,
            speed,
            left: volume,
            right: volume,
            delay: 0.0,
        });
    }

    /// Plays something somewhere in the world. `reach` is how far away it's still about half
    /// as loud, in blocks.
    pub fn play_at(&mut self, effect: Effect, volume: f32, reach: f32, at: Vec3, ears: &Camera) {
        let away = at - ears.position;
        let distance = away.length();
        let volume = volume / (1.0 + (distance / reach).powi(2));
        if volume < 0.004 {
            return;
        }
        let side = ears.right().dot(away / distance.max(1.0)) * 0.7;
        let speed = 0.92 + 0.16 * next_random(&mut self.random);
        self.send(Message::Play {
            effect,
            speed,
            left: volume * (1.0 - side).min(1.0),
            right: volume * (1.0 + side).min(1.0),
            delay: distance / SPEED_OF_SOUND,
        });
    }
}

type Problem = Box<dyn std::error::Error>;

/// Starts playing through the usual speakers.
fn open(is_broken: Arc<AtomicBool>) -> Result<(Stream, Sender<Message>), Problem> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("there are no speakers")?;
    let supported = device.default_output_config()?;
    let format = supported.sample_format();
    let config = supported.config();
    let (sender, receiver) = mpsc::channel();
    let mixer = Mixer::new(config.sample_rate.0 as f32, receiver);
    let stream = match format {
        SampleFormat::F32 => start::<f32>(&device, &config, mixer, is_broken),
        SampleFormat::I32 => start::<i32>(&device, &config, mixer, is_broken),
        SampleFormat::I16 => start::<i16>(&device, &config, mixer, is_broken),
        SampleFormat::U16 => start::<u16>(&device, &config, mixer, is_broken),
        other => return Err(format!("the speakers want {other} samples").into()),
    }?;
    stream.play()?;
    Ok((stream, sender))
}

fn start<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut mixer: Mixer,
    is_broken: Arc<AtomicBool>,
) -> Result<Stream, cpal::BuildStreamError> {
    let channels = config.channels as usize;
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| mixer.fill(data, channels),
        move |error| {
            eprintln!("the sound stopped: {error}");
            is_broken.store(true, Ordering::Relaxed);
        },
        None,
    )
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
                let samples = render(effect, rate);
                assert!(samples.iter().all(|sample| sample.abs() <= 0.901), "{effect:?} is too loud");
                let average = samples.iter().sum::<f32>() / samples.len() as f32;
                assert!(average.abs() < 0.05, "{effect:?} is off centre by {average}");
                assert!(level(&samples) > 0.02, "{effect:?} is silent");
                assert!(samples.last().unwrap().abs() < 0.01, "{effect:?} ends with a click");
                if rate == RATE {
                    // Crossings of the middle tell roughly how high it sounds.
                    let crossings = samples.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
                    let pitch = crossings as f32 / 2.0 / effect.seconds();
                    println!("{effect:?}: level {:.2}, about {pitch:.0} Hz", level(&samples));
                }
            }
        }
    }

    #[test]
    fn backgrounds_play_together_and_fade_when_the_game_stops() {
        let quiet = Ambience::default();
        let cases = [
            ("wind", Ambience { wind: 1.0, ..quiet }),
            ("rain", Ambience { rain: 1.0, ..quiet }),
            ("water", Ambience { water: 1.0, ..quiet }),
            ("lava", Ambience { lava: 1.0, ..quiet }),
            ("fire", Ambience { fire: 1.0, ..quiet }),
            ("rumble", Ambience { rumble: 1.0, ..quiet }),
            ("crickets", Ambience { crickets: 1.0, ..quiet }),
        ];
        for (name, ambience) in cases {
            let (sender, receiver) = mpsc::channel();
            let mut mixer = Mixer::new(RATE, receiver);
            let mut run = |seconds: f32, talks: bool| {
                let mut heard = Vec::new();
                for _ in 0..(seconds * 100.0) as u32 {
                    if talks {
                        sender.send(Message::Ambience(ambience)).unwrap();
                    }
                    let mut data = [0.0f32; 960];
                    mixer.fill(&mut data, 2);
                    heard.extend(data);
                }
                assert!(heard.iter().all(|sample| sample.is_finite() && sample.abs() <= 1.0));
                level(&heard)
            };
            run(2.0, true);
            let playing = run(3.0, true);
            run(5.0, false);
            let after = run(0.5, false);
            println!("{name}: level {playing:.3}, then {after:.5}");
            assert!((0.004..0.5).contains(&playing), "{name} is {playing}");
            assert!(after < 0.001, "{name} never stops");
        }
    }
}
