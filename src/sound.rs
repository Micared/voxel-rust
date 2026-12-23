//! Puts everything you hear together. The short sounds come from the studio, and the ones that
//! go on, such as wind and rain, are worked out while they play. Sounds get duller and later
//! with distance, reach one ear before the other, and echo in caves and rooms.

use std::{
    f32::consts::TAU,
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
use rayon::prelude::*;

pub use crate::studio::Effect;
use crate::{
    camera::Camera,
    studio::{self, Filter},
    world::next_random,
};

/// Blocks that sound travels in a second, so thunder comes after the flash.
const SPEED_OF_SOUND: f32 = 343.0;
/// Seconds that a sound from the side takes to get around the head.
const AROUND_HEAD: f32 = 0.00062;
/// Thunder from further away than this rolls, without the sharp crack.
const FAR_THUNDER: f32 = 320.0;
/// Most short sounds at once. Any more would only be a blur.
const MAX_VOICES: usize = 48;
/// Time between attempts to find speakers after losing them.
const RETRY_INTERVAL: Duration = Duration::from_secs(3);
/// Background sounds fade out if the game says nothing for this long, in seconds.
const PATIENCE: f32 = 0.6;
const LOUDNESS: f32 = 0.8;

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
    /// The nearest engine, and how fast it turns.
    pub engine: f32,
    pub revs: f32,
    /// How dull everything gets, as it does under water.
    pub muffled: f32,
    /// How closed in the player is, and how big the room or cave is.
    pub walls: f32,
    pub room: f32,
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
            (&mut self.engine, other.engine),
            (&mut self.revs, other.revs),
            (&mut self.muffled, other.muffled),
            (&mut self.walls, other.walls),
            (&mut self.room, other.room),
        ];
        for (level, target) in pairs {
            *level += (target.clamp(0.0, 1.0) - *level) * share;
        }
    }
}

/// How something sounds from where the player is.
#[derive(Clone, Copy)]
struct Heard {
    speed: f32,
    /// Loudness for the left and right ear.
    levels: [f32; 2],
    /// Seconds until it gets to each ear.
    delays: [f32; 2],
    distance: f32,
}

enum Message {
    Ambience(Ambience),
    Mute(bool),
    Play(Effect, Heard),
}

fn noise(random: &mut u32) -> f32 {
    next_random(random) * 2.0 - 1.0
}

/// One short sound that is playing.
struct Voice {
    samples: Arc<[f32]>,
    /// Where each ear is in the samples. Before the start, it's still on its way.
    positions: [f64; 2],
    levels: [f32; 2],
    speed: f64,
    /// How much of every change gets through the air. The rest is lost on the way.
    clarity: f32,
    dulled: [f32; 2],
    distance: f32,
}

impl Voice {
    fn next(&mut self) -> [f32; 2] {
        std::array::from_fn(|ear| {
            let position = self.positions[ear];
            self.positions[ear] += self.speed;
            let sample = if position < 0.0 {
                0.0
            } else {
                let i = position as usize;
                let at = |i: usize| self.samples.get(i).copied().unwrap_or(0.0);
                at(i) + (at(i + 1) - at(i)) * position.fract() as f32
            };
            self.dulled[ear] += (sample - self.dulled[ear]) * self.clarity;
            self.dulled[ear] * self.levels[ear]
        })
    }

    fn is_over(&self) -> bool {
        self.positions.iter().all(|position| *position > self.samples.len() as f64)
    }
}

/// A level that wanders about by itself, so that nothing in nature sounds like a machine.
#[derive(Clone, Copy, Default)]
struct Drift {
    now: f32,
    middle: f32,
    goal: f32,
    left: f32,
}

impl Drift {
    /// Goes to somewhere new from 0 to 1 about once per `interval` seconds.
    fn next(&mut self, interval: f32, step: f32, random: &mut u32) -> f32 {
        self.left -= step;
        if self.left <= 0.0 {
            self.left = interval * (0.4 + 1.2 * next_random(random));
            self.goal = next_random(random);
        }
        let share = (3.0 * step / interval).min(1.0);
        self.middle += (self.goal - self.middle) * share;
        self.now += (self.middle - self.now) * share;
        self.now
    }
}

/// Noise with as much in every octave, like most noise outdoors.
#[derive(Clone, Copy, Default)]
struct Pink([f32; 3]);

impl Pink {
    fn next(&mut self, white: f32) -> f32 {
        let [a, b, c] = &mut self.0;
        *a = 0.99765 * *a + white * 0.099_046;
        *b = 0.963 * *b + white * 0.296_516_4;
        *c = 0.57 * *c + white * 1.052_691_3;
        (*a + *b + *c + white * 0.1848) * 0.25
    }
}

/// A tiny burst of noise: a raindrop, or a bit of wood that bursts.
#[derive(Clone, Copy, Default)]
struct Grain {
    filter: Filter,
    level: f32,
    pitch: f32,
    fade: f32,
}

impl Grain {
    fn start(&mut self, level: f32, pitch: f32, fade: f32) {
        (self.level, self.pitch, self.fade) = (level, pitch, fade);
    }

    fn next(&mut self, noise: f32, step: f32, rate: f32) -> f32 {
        if self.level < 0.0005 {
            return 0.0;
        }
        self.level *= 1.0 - (self.fade * step).min(1.0);
        self.filter.middle(noise * self.level, self.pitch, 2.0, rate)
    }
}

/// A bubble that rings in a liquid. The pitch rises as it comes up.
#[derive(Clone, Copy, Default)]
struct Bubble {
    turn: f32,
    pitch: f32,
    rise: f32,
    fade: f32,
    level: f32,
    swell: f32,
}

impl Bubble {
    fn start(&mut self, level: f32, pitch: f32, fade: f32, rise: f32) {
        *self = Self { turn: 0.0, pitch, rise, fade, level, swell: 0.0 };
    }

    fn next(&mut self, step: f32) -> f32 {
        if self.level < 0.0005 {
            return 0.0;
        }
        self.turn = (self.turn + self.pitch * step).fract();
        self.pitch *= 1.0 + self.rise * step;
        self.level *= 1.0 - self.fade * step;
        self.swell += (1.0 - self.swell) * (step * self.pitch * 2.0).min(1.0);
        (TAU * self.turn).sin() * self.level * self.swell
    }
}

/// One of the crickets around the player.
#[derive(Clone, Copy)]
struct Cricket {
    pitch: f32,
    levels: [f32; 2],
    turn: f32,
    /// Seconds since this chirp began, and until the next one.
    age: f32,
    wait: f32,
}

impl Cricket {
    fn new(pitch: f32, levels: [f32; 2]) -> Self {
        Self { pitch, levels, turn: 0.0, age: 0.0, wait: pitch / 4000.0 }
    }

    fn next(&mut self, step: f32, random: &mut u32) -> f32 {
        /// Seconds from one scrape of the wings to the next, and scrapes in a chirp.
        const SCRAPE: f32 = 0.034;
        const SCRAPES: f32 = 4.0;
        self.age += step;
        if self.age > self.wait {
            (self.age, self.wait) = (0.0, 0.55 + 0.5 * next_random(random));
        }
        if self.age > SCRAPE * SCRAPES {
            return 0.0;
        }
        let along = (self.age / SCRAPE).fract();
        let swell = (along * 1.5).min(1.0);
        self.turn = (self.turn + self.pitch * (1.0 - 0.02 * along) * step).fract();
        (TAU * self.turn).sin() * (TAU * 0.5 * swell).sin().max(0.0) * (0.6 + 0.1 * self.age / SCRAPE)
    }
}

/// An engine with four cylinders, which fire one after the other.
#[derive(Clone, Copy, Default)]
struct Motor {
    turn: f32,
    exhaust: Filter,
    body: Filter,
    clatter: Filter,
}

impl Motor {
    fn next(&mut self, revs: f32, noise: f32, step: f32, rate: f32) -> f32 {
        // No two cylinders are quite alike, which makes it chug.
        const CYLINDERS: [f32; 4] = [1.0, 0.78, 0.92, 0.7];
        self.turn = (self.turn + (7.0 + 21.0 * revs) * step).fract();
        let along = self.turn * 4.0;
        let bang = CYLINDERS[along as usize % 4] * (-5.5 * along.fract()).exp();
        let low = self.exhaust.low(bang - 0.16 + noise * bang * 0.35, 240.0 + 620.0 * revs, rate);
        let hum = self.body.middle(bang, 95.0 + 110.0 * revs, 3.0, rate);
        let tick = self.clatter.high(noise * bang * bang, 2600.0, rate);
        low * 0.75 + hum * 0.5 + tick * (0.04 + 0.06 * revs)
    }
}

/// Everything that keeps going, for one ear.
#[derive(Default)]
struct Ear {
    pink: Pink,
    gust: Drift,
    roar: Filter,
    rush: Filter,
    whistles: [(Filter, Drift); 2],
    shower: [Filter; 2],
    patter: [Grain; 5],
    plops: Bubble,
    stream: Filter,
    swell: Drift,
    bubbles: [Bubble; 7],
    magma: Filter,
    blobs: [Bubble; 3],
    crust: Grain,
    flames: [Filter; 2],
    flicker: Drift,
    crackles: [Grain; 3],
    quake: [Filter; 2],
    heave: Drift,
    motor: Motor,
    muffle: Filter,
}

impl Ear {
    /// The next sample of every background sound together.
    fn next(&mut self, now: &Ambience, step: f32, rate: f32, random: &mut u32) -> f32 {
        let n = noise(random);
        let pink = self.pink.next(n);
        let mut sound = 0.0;
        // Walls keep the high part of the weather out.
        let outdoors = 1.0 - 0.85 * now.walls;
        if now.wind > 0.001 {
            let gust = self.gust.next(1.6 - 0.8 * now.wind, step, random);
            let force = now.wind * (0.45 + 0.9 * gust);
            sound += self.roar.low(pink, 110.0 + 330.0 * force, rate) * 1.1 * force.powf(1.6);
            let pitch = (330.0 + 900.0 * force) * (0.4 + 0.6 * outdoors);
            sound += self.rush.middle(pink, pitch, 0.9, rate) * 0.8 * force.powf(1.7);
            // Strong wind sings around edges.
            for (i, (filter, drift)) in self.whistles.iter_mut().enumerate() {
                let wander = drift.next(2.3, step, random);
                let pitch = (430.0 + 390.0 * i as f32) * (0.75 + 0.5 * wander + 0.3 * force);
                sound += filter.middle(pink, pitch, 22.0, rate) * 1.6 * force.powi(2) * wander;
            }
        }
        if now.rain > 0.001 {
            let soft = self.shower[0].middle(pink, 5200.0 * outdoors + 400.0, 0.5, rate);
            let body = self.shower[1].low(pink, 900.0 * outdoors + 250.0, rate);
            sound += (soft * 0.42 + body * 0.2) * now.rain * (0.5 + 0.5 * now.rain);
            for drop in &mut self.patter {
                if next_random(random) < now.rain * step * 38.0 {
                    let size = next_random(random);
                    let pitch = (900.0 + 5500.0 * size * size) * (0.3 + 0.7 * outdoors);
                    drop.start((1.0 - size).powi(2) * 0.9 + 0.12, pitch, 170.0 + 500.0 * size);
                }
                sound += drop.next(n, step, rate) * 0.55 * now.rain.sqrt();
            }
            if next_random(random) < now.rain * step * 6.0 {
                let pitch = 700.0 + 1400.0 * next_random(random);
                self.plops.start(next_random(random), pitch, 70.0, 6.0);
            }
            sound += self.plops.next(step) * 0.05 * now.rain;
        }
        if now.water > 0.001 {
            let swell = self.swell.next(1.9, step, random);
            let lap = 0.45 + 0.9 * swell;
            sound += self.stream.middle(pink, 420.0 + 700.0 * swell, 0.5, rate) * 0.55 * lap * now.water;
            for bubble in &mut self.bubbles {
                if next_random(random) < step * (2.0 + 7.0 * swell) {
                    let pitch = 260.0 * 7.0f32.powf(next_random(random));
                    let fade = 0.043 * pitch + 0.0014 * pitch.powf(1.5);
                    let level = (0.2 + next_random(random).powi(2)) * (500.0 / pitch).sqrt();
                    bubble.start(level, pitch, fade, fade * 0.25 * next_random(random));
                }
                sound += bubble.next(step) * 0.085 * now.water;
            }
        }
        if now.lava > 0.001 {
            sound += self.magma.low(pink, 95.0, rate) * 0.6 * now.lava;
            for blob in &mut self.blobs {
                if next_random(random) < step * 0.9 {
                    // Thick and slow, so each one goes "glorp".
                    let pitch = 48.0 + 75.0 * next_random(random);
                    blob.start(0.5 + 0.5 * next_random(random), pitch, 7.0, 3.0 + 4.0 * next_random(random));
                }
                sound += blob.next(step) * 0.2 * now.lava;
            }
            if next_random(random) < step * 5.0 {
                let pitch = 1200.0 + 2600.0 * next_random(random);
                self.crust.start(next_random(random).powi(3), pitch, 240.0);
            }
            sound += self.crust.next(n, step, rate) * 0.5 * now.lava;
        }
        if now.fire > 0.001 {
            let flicker = self.flicker.next(0.13, step, random);
            sound += self.flames[0].low(pink, 130.0 + 260.0 * flicker, rate) * (0.2 + 0.6 * flicker) * now.fire;
            sound += self.flames[1].high(n, 4200.0, rate) * 0.012 * (0.4 + flicker) * now.fire;
            for crackle in &mut self.crackles {
                if next_random(random) < step * 5.5 {
                    // Mostly little ticks, and now and then a big pop.
                    let size = next_random(random).powi(4);
                    let pitch = 4200.0 - 3300.0 * size + 900.0 * noise(random);
                    crackle.start(0.12 + 1.1 * size, pitch.max(500.0), 420.0 - 280.0 * size);
                }
                sound += crackle.next(n, step, rate) * 1.2 * now.fire;
            }
        }
        if now.rumble > 0.001 {
            let heave = self.heave.next(0.22, step, random);
            let deep = self.quake[0].low(pink, 52.0, rate) * 3.4;
            let rattle = self.quake[1].middle(pink, 135.0, 1.4, rate) * 0.9;
            sound += (deep + rattle * heave) * (0.3 + 0.7 * heave) * now.rumble;
        }
        if now.engine > 0.001 {
            sound += self.motor.next(now.revs, n, step, rate) * 0.5 * now.engine;
        }
        sound
    }
}

/// Echoes in rooms and caves: sound goes round and round between eight pairs of walls, and
/// loses a bit every time, high tones first.
struct Echo {
    lines: [Vec<f32>; 8],
    at: [usize; 8],
    soft: [f32; 8],
}

impl Echo {
    const TIMES: [f32; 8] = [0.0229, 0.0297, 0.0371, 0.0411, 0.0437, 0.0533, 0.0617, 0.0797];

    fn new(rate: f32) -> Self {
        Self {
            lines: Self::TIMES.map(|time| vec![0.0; (time * rate) as usize]),
            at: [0; 8],
            soft: [0.0; 8],
        }
    }

    /// `keeps` is what's left of a sound after a second.
    fn next(&mut self, input: [f32; 2], keeps: &[f32; 8]) -> [f32; 2] {
        let out: [f32; 8] = std::array::from_fn(|i| self.lines[i][self.at[i]]);
        let shared = out.iter().sum::<f32>() * 0.25;
        for i in 0..8 {
            let back = (out[i] - shared) * keeps[i];
            self.soft[i] += (back - self.soft[i]) * 0.55;
            let line = &mut self.lines[i];
            // Numbers that keep getting smaller are slow to work with, so they stop somewhere.
            line[self.at[i]] = input[i % 2] + self.soft[i] + 1e-18;
            self.at[i] = (self.at[i] + 1) % line.len();
        }
        [
            (out[0] - out[2] + out[4] - out[6]) * 0.5,
            (out[1] - out[3] + out[5] - out[7]) * 0.5,
        ]
    }
}

/// Puts everything together. Lives on the thread that feeds the speakers.
struct Mixer {
    rate: f32,
    /// All takes of every effect, and which one was last.
    bank: Vec<(Vec<Arc<[f32]>>, usize)>,
    receiver: Receiver<Message>,
    voices: Vec<Voice>,
    wanted: Ambience,
    now: Ambience,
    volume: f32,
    is_muted: bool,
    /// Seconds since the game last said anything.
    silence: f32,
    ears: [Ear; 2],
    crickets: [Cricket; 3],
    echo: Echo,
    /// What each pair of walls gives back in the current room.
    keeps: [f32; 8],
    random: u32,
}

impl Mixer {
    fn new(rate: f32, receiver: Receiver<Message>) -> Self {
        let render = |effect: Effect| -> (Vec<Arc<[f32]>>, usize) {
            let takes = 0..effect.takes();
            let takes = takes.into_par_iter().map(|take| studio::render(effect, take, rate).into());
            (takes.collect(), 0)
        };
        Self {
            rate,
            bank: Effect::ALL.into_par_iter().map(render).collect(),
            receiver,
            voices: Vec::new(),
            wanted: Ambience::default(),
            now: Ambience::default(),
            volume: 1.0,
            is_muted: false,
            silence: 0.0,
            ears: Default::default(),
            crickets: [
                Cricket::new(4350.0, [0.9, 0.35]),
                Cricket::new(4710.0, [0.25, 0.7]),
                Cricket::new(3980.0, [0.3, 0.22]),
            ],
            echo: Echo::new(rate),
            keeps: [0.0; 8],
            random: 0x2F6E_2B1,
        }
    }

    fn start(&mut self, effect: Effect, heard: Heard) {
        if self.voices.len() >= MAX_VOICES {
            return;
        }
        let (takes, last) = &mut self.bank[effect as usize];
        // Any take but the one from last time.
        let others = takes.len() - 1;
        let skip = 1 + ((next_random(&mut self.random) * others as f32) as usize).min(others - 1);
        *last = (*last + skip) % takes.len();
        let speed = f64::from(heard.speed);
        let cutoff = 20_000.0 / (1.0 + heard.distance / 55.0);
        self.voices.push(Voice {
            samples: takes[*last].clone(),
            positions: heard.delays.map(|delay| -f64::from(delay * self.rate) * speed),
            levels: heard.levels,
            speed,
            clarity: 1.0 - (-TAU * cutoff / self.rate).exp(),
            dulled: [0.0; 2],
            distance: heard.distance,
        });
    }

    fn listen(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::Ambience(ambience) => {
                    self.wanted = ambience;
                    self.silence = 0.0;
                }
                Message::Mute(is_muted) => self.is_muted = is_muted,
                Message::Play(effect, heard) => self.start(effect, heard),
            }
        }
        if self.silence > PATIENCE {
            self.wanted = Ambience::default();
        }
        self.voices.retain(|voice| !voice.is_over());
        // Big caves ring for seconds, and little huts hardly at all.
        let seconds = 0.18 + 2.6 * self.now.room;
        self.keeps = Echo::TIMES.map(|time| 0.001f32.powf(time / seconds));
    }

    /// The next sample for the left and right ear.
    fn next(&mut self) -> [f32; 2] {
        let step = 1.0 / self.rate;
        self.silence += step;
        self.now.approach(&self.wanted, step * 3.0);
        let volume = if self.is_muted { 0.0 } else { LOUDNESS };
        self.volume += (volume - self.volume) * step * 12.0;

        let mut out = [0.0; 2];
        let mut sent = [0.0; 2];
        // Outside there's only a trace of an echo, from the ground.
        let share = 0.02 + 0.3 * self.now.walls;
        for voice in &mut self.voices {
            let heard = voice.next();
            // Far away sounds arrive mostly by way of the walls.
            let share = share * (1.0 + (voice.distance / 12.0).min(1.5));
            for ear in 0..2 {
                out[ear] += heard[ear];
                sent[ear] += heard[ear] * share;
            }
        }
        let echo = self.echo.next(sent, &self.keeps);
        if self.now.crickets > 0.001 {
            for cricket in &mut self.crickets {
                let chirp = cricket.next(step, &mut self.random) * 0.09 * self.now.crickets;
                for ear in 0..2 {
                    out[ear] += chirp * cricket.levels[ear];
                }
            }
        }
        for (i, ear) in self.ears.iter_mut().enumerate() {
            let total = out[i] + echo[i] + ear.next(&self.now, step, self.rate, &mut self.random);
            // Water swallows everything but the lowest sounds.
            let dull = ear.muffle.low(total, 420.0, self.rate);
            out[i] = ((total + (dull - total) * self.now.muffled) * self.volume).tanh();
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
        let heard = Heard {
            speed: speed * (0.96 + 0.08 * next_random(&mut self.random)),
            levels: [volume; 2],
            delays: [0.0; 2],
            distance: 0.0,
        };
        self.send(Message::Play(effect, heard));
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
        let effect = if effect == Effect::Thunder && distance > FAR_THUNDER {
            Effect::FarThunder
        } else {
            effect
        };
        // It gets to the ear on its side first, and a bit louder.
        let side = ears.right().dot(away / distance.max(1.0));
        let delay = distance / SPEED_OF_SOUND;
        let heard = Heard {
            speed: 0.96 + 0.08 * next_random(&mut self.random),
            levels: [
                volume * (1.0 - 0.65 * side).min(1.0),
                volume * (1.0 + 0.65 * side).min(1.0),
            ],
            delays: [
                delay + AROUND_HEAD * side.max(0.0),
                delay + AROUND_HEAD * (-side).max(0.0),
            ],
            distance,
        };
        self.send(Message::Play(effect, heard));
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
    fn backgrounds_play_together_and_fade_when_the_game_stops() {
        let quiet = Ambience::default();
        let everything = Ambience {
            wind: 1.0,
            rain: 1.0,
            water: 1.0,
            lava: 1.0,
            fire: 1.0,
            rumble: 1.0,
            crickets: 1.0,
            engine: 1.0,
            revs: 1.0,
            ..quiet
        };
        let cases = [
            ("breeze", Ambience { wind: 0.2, ..quiet }),
            ("wind", Ambience { wind: 1.0, ..quiet }),
            ("rain", Ambience { rain: 1.0, ..quiet }),
            ("water", Ambience { water: 1.0, ..quiet }),
            ("lava", Ambience { lava: 1.0, ..quiet }),
            ("fire", Ambience { fire: 1.0, ..quiet }),
            ("rumble", Ambience { rumble: 1.0, ..quiet }),
            ("crickets", Ambience { crickets: 1.0, ..quiet }),
            ("engine idling", Ambience { engine: 0.5, ..quiet }),
            ("engine racing", Ambience { engine: 0.8, revs: 1.0, ..quiet }),
            ("everything", everything),
        ];
        let (sender, receiver) = mpsc::channel();
        let started = Instant::now();
        let mut mixer = Mixer::new(RATE, receiver);
        println!("all takes made in {:.0} ms", started.elapsed().as_secs_f32() * 1000.0);
        for (name, ambience) in cases {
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
            let started = Instant::now();
            let playing = run(5.0, true);
            let load = started.elapsed().as_secs_f32() / 5.0;
            run(5.0, false);
            let after = run(0.5, false);
            println!("{name}: level {playing:.3}, then {after:.5}, load {:.1}%", load * 100.0);
            assert!((0.002..0.6).contains(&playing), "{name} is {playing}");
            assert!(after < 0.001, "{name} never stops");
        }
    }

    /// Loudness of what each ear hears after something plays, one tenth of a second at a time.
    fn listen_to(effect: Effect, heard: Heard, ambience: Ambience) -> Vec<[f32; 2]> {
        let (sender, receiver) = mpsc::channel();
        let mut mixer = Mixer::new(RATE, receiver);
        (mixer.wanted, mixer.now) = (ambience, ambience);
        sender.send(Message::Play(effect, heard)).unwrap();
        (0..20)
            .map(|_| {
                sender.send(Message::Ambience(ambience)).unwrap();
                let mut data = [0.0f32; 9600];
                mixer.fill(&mut data, 2);
                [0, 1].map(|ear| level(&data.iter().skip(ear).step_by(2).copied().collect::<Vec<_>>()))
            })
            .collect()
    }

    #[test]
    fn caves_echo_and_open_land_does_not() {
        let heard = Heard {
            speed: 1.0,
            levels: [0.5; 2],
            delays: [0.0; 2],
            distance: 0.0,
        };
        let outside = listen_to(Effect::Stone, heard, Ambience::default());
        let cave = listen_to(Effect::Stone, heard, Ambience { walls: 1.0, room: 0.8, ..Default::default() });
        let hut = listen_to(Effect::Stone, heard, Ambience { walls: 1.0, room: 0.08, ..Default::default() });
        println!("after 0.8 s: outside {:?}, hut {:?}, cave {:?}", outside[8], hut[8], cave[8]);
        assert!(cave[8][0] > 0.001 && cave[8][0] > 10.0 * outside[8][0] && cave[8][0] > 5.0 * hut[8][0]);
        assert!(cave[0][0] < 2.0 * outside[0][0]);
        assert!(cave[19][0] < 0.25 * cave[5][0]);
    }

    #[test]
    fn far_sounds_come_later_and_from_the_right_side() {
        let heard = Heard {
            speed: 1.0,
            levels: [0.2, 0.5],
            delays: [0.5006, 0.5],
            distance: 171.5,
        };
        let moments = listen_to(Effect::Explosion, heard, Ambience::default());
        assert!(moments[..5].iter().flatten().all(|level| *level < 1e-6));
        assert!(moments[5][1] > 2.0 * moments[5][0] && moments[5][0] > 0.01);
    }
}