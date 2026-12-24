//! Puts everything you hear together. The short sounds come from the studio, and the ones that
//! go on, such as wind and rain, are worked out while they play. Sounds get duller and later
//! with distance, reach one ear before the other, and echo in caves and rooms. Everything that
//! has a place in the world keeps it: turning the head or walking on changes how it sounds right
//! away, and things that rush past change their pitch, simply because the way to the ears does.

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
/// Seconds that sound takes to cross half a head.
const HALF_HEAD: f32 = 0.000255;
/// Highest tones that get through the air right here, and those that get around to the far ear.
const CLEAR: f32 = 19_000.0;
const SHADED: f32 = 2_100.0;
/// Thunder from further away than this rolls, without the sharp crack.
const FAR_THUNDER: f32 = 320.0;
/// Most short sounds at once. Any more would only be a blur.
const MAX_VOICES: usize = 48;
/// Time between attempts to find speakers after losing them.
const RETRY_INTERVAL: Duration = Duration::from_secs(3);
/// Background sounds fade out if the game says nothing for this long, in seconds.
const PATIENCE: f32 = 0.6;
const LOUDNESS: f32 = 0.8;

/// Something that goes on making noise somewhere.
#[derive(Clone, Copy, Debug, Default)]
pub struct Source {
    /// From 0 to 1, the way it's heard from here.
    pub level: f32,
    /// Where it is, seen from the player.
    pub offset: Vec3,
    /// From 0 for a single spot to 1 for something all around.
    pub spread: f32,
    /// How much of the way is through walls, from 0 to 1.
    pub muffle: f32,
}

impl Source {
    fn approach(&mut self, other: &Self, share: f32) {
        if self.level < 0.002 {
            // Nobody hears it move while it's silent.
            *self = Self { level: self.level, ..*other };
        }
        self.level += (other.level.clamp(0.0, 1.0) - self.level) * share;
        if other.level > 0.0 {
            self.offset += (other.offset - self.offset) * share;
            self.spread += (other.spread - self.spread) * share;
            self.muffle += (other.muffle - self.muffle) * share;
        }
    }
}

/// Adds up lots of little noises, such as every burning block, to one that's somewhere among them.
#[derive(Default)]
pub struct Chorus {
    level: f32,
    pull: Vec3,
    reach: f32,
}

impl Chorus {
    /// `offset` is where it is from the player, and `level` how loud it is from there.
    pub fn add(&mut self, offset: Vec3, level: f32) {
        self.level += level;
        self.pull += offset.normalize_or_zero() * level;
        self.reach += offset.length() * level;
    }

    pub fn source(&self) -> Source {
        if self.level <= 0.0 {
            return Source::default();
        }
        // Noises on opposite sides pull against each other, and end up all around.
        let lean = (self.pull.length() / self.level).min(1.0);
        Source {
            level: self.level.min(1.0),
            offset: self.pull.normalize_or_zero() * self.reach / self.level,
            spread: 1.0 - lean,
            muffle: 0.0,
        }
    }
}

/// How loud each background sound is, from 0 to 1.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ambience {
    pub wind: f32,
    /// Which way the wind blows. The ear on the windy side hears more of it.
    pub wind_way: Vec3,
    pub rain: f32,
    pub water: Source,
    pub lava: Source,
    pub fire: Source,
    pub rumble: f32,
    pub crickets: f32,
    /// The nearest engine, and how fast it turns.
    pub engine: Source,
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
            (&mut self.rumble, other.rumble),
            (&mut self.crickets, other.crickets),
            (&mut self.revs, other.revs),
            (&mut self.muffled, other.muffled),
            (&mut self.walls, other.walls),
            (&mut self.room, other.room),
        ];
        for (level, target) in pairs {
            *level += (target.clamp(0.0, 1.0) - *level) * share;
        }
        self.wind_way += (other.wind_way - self.wind_way) * share;
        self.water.approach(&other.water, share);
        self.lava.approach(&other.lava, share);
        self.fire.approach(&other.fire, share);
        self.engine.approach(&other.engine, share);
    }
}

/// Where the player's head is, and which way it's turned.
#[derive(Clone, Copy, Debug)]
struct Listener {
    position: Vec3,
    right: Vec3,
    forward: Vec3,
}

impl Listener {
    fn new(camera: &Camera) -> Self {
        Self { position: camera.position, right: camera.right(), forward: camera.forward() }
    }

    /// How something sounds that's at some offset from the head.
    fn hear(&self, offset: Vec3, muffle: f32) -> Heard {
        let distance = offset.length();
        let way = offset / distance.max(0.001);
        // Something right at the nose isn't on any side.
        let focus = distance / (distance + 0.5);
        let side = self.right.dot(way) * focus;
        let ahead = self.forward.dot(way) * focus;
        // The way round the head, along its curve.
        let angle = side.abs().min(1.0).asin();
        let detour = HALF_HEAD * (angle + angle.sin());
        let through_air = CLEAR / (1.0 + distance / 55.0);
        // Ears point forwards, so whatever is behind sounds a bit duller.
        let behind = 1.0 - 0.5 * (-ahead).max(0.0);
        let through_walls = 0.045f32.powf(muffle);
        let ear = |toward: f32| {
            let shade = (-toward).max(0.0);
            let around = (SHADED / CLEAR).powf(shade * shade.sqrt());
            Hearing {
                level: (1.0 - 0.52 * shade) * (1.0 - 0.6 * muffle),
                delay: distance / SPEED_OF_SOUND + if toward < 0.0 { detour } else { 0.0 },
                cutoff: (through_air * behind * around * through_walls).max(90.0),
            }
        };
        Heard { ears: [ear(-side), ear(side)], distance }
    }
}

/// What gets to one ear.
#[derive(Clone, Copy, Debug)]
struct Hearing {
    level: f32,
    /// Seconds until it gets there.
    delay: f32,
    /// Tones above this get lost on the way.
    cutoff: f32,
}

#[derive(Clone, Copy, Debug)]
struct Heard {
    ears: [Hearing; 2],
    distance: f32,
}

/// Something short to play.
#[derive(Clone, Copy, Debug)]
struct Cue {
    effect: Effect,
    volume: f32,
    speed: f32,
    /// Where it is, how far away it's still about half as loud, and how much is in the way.
    place: Option<(Vec3, f32, f32)>,
}

enum Message {
    Ambience(Ambience, Listener),
    Mute(bool),
    Play(Cue),
}
fn noise(random: &mut u32) -> f32 {
    next_random(random) * 2.0 - 1.0
}

/// How much a filter that keeps the tones below `cutoff` moves with every sample.
fn clarity(cutoff: f32, rate: f32) -> f32 {
    1.0 - (-TAU * cutoff / rate).exp()
}

/// One short sound that is playing.
struct Voice {
    samples: Arc<[f32]>,
    cue: Cue,
    speed: f64,
    /// Samples since it was made.
    clock: f64,
    /// What each ear gets right now, and where that's going.
    now: [Hearing; 2],
    goal: [Hearing; 2],
    clarity: [f32; 2],
    dulled: [[f32; 2]; 2],
    distance: f32,
}

impl Voice {
    fn new(samples: Arc<[f32]>, cue: Cue, listener: &Listener, rate: f32) -> Self {
        let mut voice = Self {
            samples,
            cue,
            speed: f64::from(cue.speed),
            clock: 0.0,
            now: [Hearing { level: 0.0, delay: 0.0, cutoff: CLEAR }; 2],
            goal: [Hearing { level: 0.0, delay: 0.0, cutoff: CLEAR }; 2],
            clarity: [1.0; 2],
            dulled: [[0.0; 2]; 2],
            distance: 0.0,
        };
        voice.aim(listener, rate);
        voice.now = voice.goal;
        voice
    }

    /// Works out again how it gets to the ears, which may have moved.
    fn aim(&mut self, listener: &Listener, rate: f32) {
        let Some((at, reach, muffle)) = self.cue.place else {
            self.goal = [Hearing { level: self.cue.volume, delay: 0.0, cutoff: CLEAR }; 2];
            return;
        };
        let heard = listener.hear(at - listener.position, muffle);
        let volume = self.cue.volume / (1.0 + (heard.distance / reach).powi(2));
        self.distance = heard.distance;
        for ear in 0..2 {
            self.goal[ear] = Hearing { level: heard.ears[ear].level * volume, ..heard.ears[ear] };
            // Nobody runs this fast. They must have been moved somewhere else.
            if (self.goal[ear].delay - self.now[ear].delay).abs() > 0.1 {
                self.now[ear].delay = self.goal[ear].delay;
            }
            self.clarity[ear] = clarity(self.goal[ear].cutoff, rate);
        }
    }

    /// `glide` is how far it moves towards where it's going with every sample.
    fn next(&mut self, rate: f32, glide: f32) -> [f32; 2] {
        self.clock += 1.0;
        std::array::from_fn(|ear| {
            let (now, goal) = (&mut self.now[ear], &self.goal[ear]);
            now.level += (goal.level - now.level) * glide;
            now.delay += (goal.delay - now.delay) * glide;
            let position = (self.clock - f64::from(now.delay * rate)) * self.speed;
            let sample = if position < 0.0 {
                0.0
            } else {
                let i = position as usize;
                let at = |i: usize| self.samples.get(i).copied().unwrap_or(0.0);
                at(i) + (at(i + 1) - at(i)) * position.fract() as f32
            };
            let [first, second] = &mut self.dulled[ear];
            *first += (sample - *first) * self.clarity[ear];
            *second += (*first - *second) * self.clarity[ear];
            *second * now.level
        })
    }

    fn is_over(&self, rate: f32) -> bool {
        let latest = self.now[0].delay.max(self.now[1].delay) * rate;
        // Dull sounds take a moment longer to die away.
        (self.clock - f64::from(latest)) * self.speed > self.samples.len() as f64 + 600.0
    }
}

/// Puts a sound that goes on and on where it belongs. Part of it comes straight from the spot,
/// and the wider it's spread, the more it's simply all around.
struct Panner {
    /// The last few samples, to get to one ear later than to the other.
    line: [f32; 256],
    at: usize,
    now: [Hearing; 2],
    goal: [Hearing; 2],
    clarity: [f32; 2],
    dulled: [[f32; 2]; 2],
    spread: f32,
}

impl Panner {
    fn new() -> Self {
        let silent = Hearing { level: 0.0, delay: 0.0, cutoff: CLEAR };
        Self {
            line: [0.0; 256],
            at: 0,
            now: [silent; 2],
            goal: [silent; 2],
            clarity: [1.0; 2],
            dulled: [[0.0; 2]; 2],
            spread: 1.0,
        }
    }

    fn aim(&mut self, source: &Source, listener: &Listener, rate: f32) {
        let heard = listener.hear(source.offset, source.muffle);
        let first = heard.ears[0].delay.min(heard.ears[1].delay);
        self.spread = source.spread.clamp(0.0, 1.0);
        for ear in 0..2 {
            // Only the difference between the ears matters for something that never ends.
            self.goal[ear] = Hearing { delay: heard.ears[ear].delay - first, ..heard.ears[ear] };
            self.clarity[ear] = clarity(self.goal[ear].cutoff, rate);
        }
    }

    fn next(&mut self, own: [f32; 2], rate: f32, glide: f32) -> [f32; 2] {
        self.at = (self.at + 1) % self.line.len();
        self.line[self.at] = own[0];
        let wide = self.spread;
        // Both parts together stay about as loud, whatever their shares are.
        let total = 1.0 / (wide * wide + (1.0 - wide) * (1.0 - wide)).sqrt();
        std::array::from_fn(|ear| {
            let (now, goal) = (&mut self.now[ear], &self.goal[ear]);
            now.level += (goal.level - now.level) * glide;
            now.delay += (goal.delay - now.delay) * glide;
            let back = (now.delay * rate).clamp(0.0, 250.0);
            let at = |back: usize| self.line[(self.at + self.line.len() - back) % self.line.len()];
            let i = back as usize;
            let spot = at(i) + (at(i + 1) - at(i)) * back.fract();
            // What's all around still sounds a bit louder on the side where most of it is.
            let mixed = (spot * (1.0 - wide) + own[ear] * wide) * total * (now.level + (1.0 - now.level) * 0.5 * wide);
            let [first, second] = &mut self.dulled[ear];
            *first += (mixed - *first) * self.clarity[ear];
            *second += (*first - *second) * self.clarity[ear];
            *second
        })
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
    /// Which way it is from the player, and how loud.
    way: Vec3,
    loudness: f32,
    levels: [f32; 2],
    turn: f32,
    /// Seconds since this chirp began, and until the next one.
    age: f32,
    wait: f32,
}

impl Cricket {
    fn new(pitch: f32, angle: f32, loudness: f32) -> Self {
        let way = Vec3::new(angle.cos(), -0.1, angle.sin());
        Self { pitch, way, loudness, levels: [loudness; 2], turn: 0.0, age: 0.0, wait: pitch / 4000.0 }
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
    /// The next sample of the weather, which is everywhere, and then of water, lava, fire and
    /// engines, which each have a place. `windward` is how much this ear is turned to the wind.
    fn next(&mut self, now: &Ambience, windward: f32, step: f32, rate: f32, random: &mut u32) -> (f32, [f32; 4]) {
        let n = noise(random);
        let pink = self.pink.next(n);
        let mut sound = 0.0;
        let mut placed = [0.0; 4];
        // Walls keep the high part of the weather out.
        let outdoors = 1.0 - 0.85 * now.walls;
        if now.wind > 0.001 {
            let gust = self.gust.next(1.6 - 0.8 * now.wind, step, random);
            let force = now.wind * (0.45 + 0.9 * gust) * (1.0 + 0.3 * windward);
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
        if now.water.level > 0.001 {
            let mut sound = 0.0;
            let swell = self.swell.next(1.9, step, random);
            let lap = 0.45 + 0.9 * swell;
            sound += self.stream.middle(pink, 420.0 + 700.0 * swell, 0.5, rate) * 0.55 * lap;
            for bubble in &mut self.bubbles {
                if next_random(random) < step * (2.0 + 7.0 * swell) {
                    let pitch = 260.0 * 7.0f32.powf(next_random(random));
                    let fade = 0.043 * pitch + 0.0014 * pitch.powf(1.5);
                    let level = (0.2 + next_random(random).powi(2)) * (500.0 / pitch).sqrt();
                    bubble.start(level, pitch, fade, fade * 0.25 * next_random(random));
                }
                sound += bubble.next(step) * 0.085;
            }
            placed[0] = sound * now.water.level;
        }
        if now.lava.level > 0.001 {
            let mut sound = self.magma.low(pink, 95.0, rate) * 0.6;
            for blob in &mut self.blobs {
                if next_random(random) < step * 0.9 {
                    // Thick and slow, so each one goes "glorp".
                    let pitch = 48.0 + 75.0 * next_random(random);
                    blob.start(0.5 + 0.5 * next_random(random), pitch, 7.0, 3.0 + 4.0 * next_random(random));
                }
                sound += blob.next(step) * 0.2;
            }
            if next_random(random) < step * 5.0 {
                let pitch = 1200.0 + 2600.0 * next_random(random);
                self.crust.start(next_random(random).powi(3), pitch, 240.0);
            }
            sound += self.crust.next(n, step, rate) * 0.5;
            placed[1] = sound * now.lava.level;
        }
        if now.fire.level > 0.001 {
            let flicker = self.flicker.next(0.13, step, random);
            let mut sound = self.flames[0].low(pink, 130.0 + 260.0 * flicker, rate) * (0.2 + 0.6 * flicker);
            sound += self.flames[1].high(n, 4200.0, rate) * 0.012 * (0.4 + flicker);
            for crackle in &mut self.crackles {
                if next_random(random) < step * 5.5 {
                    // Mostly little ticks, and now and then a big pop.
                    let size = next_random(random).powi(4);
                    let pitch = 4200.0 - 3300.0 * size + 900.0 * noise(random);
                    crackle.start(0.12 + 1.1 * size, pitch.max(500.0), 420.0 - 280.0 * size);
                }
                sound += crackle.next(n, step, rate) * 1.2;
            }
            placed[2] = sound * now.fire.level;
        }
        if now.rumble > 0.001 {
            let heave = self.heave.next(0.22, step, random);
            let deep = self.quake[0].low(pink, 52.0, rate) * 3.4;
            let rattle = self.quake[1].middle(pink, 135.0, 1.4, rate) * 0.9;
            sound += (deep + rattle * heave) * (0.3 + 0.7 * heave) * now.rumble;
        }
        if now.engine.level > 0.001 {
            placed[3] = self.motor.next(now.revs, n, step, rate) * 0.5 * now.engine.level;
        }
        (sound, placed)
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
    listener: Listener,
    /// For water, lava, fire and engines.
    panners: [Panner; 4],
    /// How much each ear is turned to the wind, from -1 to 1.
    windward: [f32; 2],
    crickets: [Cricket; 5],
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
            listener: Listener { position: Vec3::ZERO, right: Vec3::X, forward: Vec3::NEG_Z },
            panners: std::array::from_fn(|_| Panner::new()),
            windward: [0.0; 2],
            crickets: [
                Cricket::new(4350.0, 0.4, 0.9),
                Cricket::new(4710.0, 2.3, 0.7),
                Cricket::new(3980.0, 4.0, 0.35),
                Cricket::new(4530.0, 5.2, 0.5),
                Cricket::new(4120.0, 1.3, 0.25),
            ],
            echo: Echo::new(rate),
            keeps: [0.0; 8],
            random: 0x2F6E_2B1,
        }
    }

    fn start(&mut self, cue: Cue) {
        if self.voices.len() >= MAX_VOICES {
            return;
        }
        let (takes, last) = &mut self.bank[cue.effect as usize];
        // Any take but the one from last time.
        let others = takes.len() - 1;
        let skip = 1 + ((next_random(&mut self.random) * others as f32) as usize).min(others - 1);
        *last = (*last + skip) % takes.len();
        self.voices.push(Voice::new(takes[*last].clone(), cue, &self.listener, self.rate));
    }

    fn listen(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::Ambience(ambience, listener) => {
                    self.wanted = ambience;
                    self.listener = listener;
                    self.silence = 0.0;
                }
                Message::Mute(is_muted) => self.is_muted = is_muted,
                Message::Play(cue) => self.start(cue),
            }
        }
        for voice in &mut self.voices {
            voice.aim(&self.listener, self.rate);
        }
        let sources = [self.now.water, self.now.lava, self.now.fire, self.now.engine];
        for (panner, source) in self.panners.iter_mut().zip(&sources) {
            panner.aim(source, &self.listener, self.rate);
        }
        let lee = self.listener.right.dot(self.now.wind_way.normalize_or_zero());
        self.windward = [lee, -lee];
        for cricket in &mut self.crickets {
            let heard = self.listener.hear(cricket.way * 7.0, 0.0);
            cricket.levels = heard.ears.map(|ear| ear.level * cricket.loudness);
        }        if self.silence > PATIENCE {
            self.wanted = Ambience::default();
        }
        let rate = self.rate;
        self.voices.retain(|voice| !voice.is_over(rate));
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
        // Fast enough to follow a turning head, and slow enough not to crackle.
        let glide = (step * 28.0).min(1.0);
        // Outside there's only a trace of an echo, from the ground.
        let share = 0.02 + 0.3 * self.now.walls;
        for voice in &mut self.voices {
            let heard = voice.next(self.rate, glide);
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
        let mut placed = [[0.0; 2]; 4];
        let mut weather = [0.0; 2];
        for (i, ear) in self.ears.iter_mut().enumerate() {
            let (sound, own) = ear.next(&self.now, self.windward[i], step, self.rate, &mut self.random);
            weather[i] = sound;
            for (source, sample) in placed.iter_mut().zip(own) {
                source[i] = sample;
            }
        }
        for (panner, own) in self.panners.iter_mut().zip(placed) {
            let heard = panner.next(own, self.rate, glide);
            for ear in 0..2 {
                out[ear] += heard[ear];
            }
        }
        for (i, ear) in self.ears.iter_mut().enumerate() {
            let total = out[i] + echo[i] + weather[i];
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
    pub fn set_ambience(&mut self, ambience: Ambience, ears: &Camera) {
        self.check();
        self.send(Message::Ambience(ambience, Listener::new(ears)));
    }

    /// Plays something right here. No two times sound quite the same.
    pub fn play(&mut self, effect: Effect, volume: f32, speed: f32) {
        let speed = speed * (0.96 + 0.08 * next_random(&mut self.random));
        self.send(Message::Play(Cue { effect, volume, speed, place: None }));
    }

    /// Plays something somewhere in the world. `reach` is how far away it's still about half
    /// as loud, in blocks, and `muffle` how much is in the way, from 0 to 1.
    pub fn play_at(&mut self, effect: Effect, volume: f32, reach: f32, at: Vec3, muffle: f32, ears: &Camera) {
        let distance = at.distance(ears.position);
        if volume / (1.0 + (distance / reach).powi(2)) < 0.004 {
            return;
        }
        let effect = if effect == Effect::Thunder && distance > FAR_THUNDER {
            Effect::FarThunder
        } else {
            effect
        };
        let speed = 0.96 + 0.08 * next_random(&mut self.random);
        self.send(Message::Play(Cue { effect, volume, speed, place: Some((at, reach, muffle)) }));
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
        let near = |level: f32| Source { level, offset: Vec3::new(1.0, 0.0, -2.0), spread: 0.3, muffle: 0.0 };
        let ears = Listener { position: Vec3::ZERO, right: Vec3::X, forward: Vec3::NEG_Z };
        let everything = Ambience {
            wind: 1.0,
            rain: 1.0,
            water: near(1.0),
            lava: near(1.0),
            fire: near(1.0),
            rumble: 1.0,
            crickets: 1.0,
            engine: near(1.0),
            revs: 1.0,
            ..quiet
        };
        let cases = [
            ("breeze", Ambience { wind: 0.2, ..quiet }),
            ("wind", Ambience { wind: 1.0, ..quiet }),
            ("rain", Ambience { rain: 1.0, ..quiet }),
            ("water", Ambience { water: near(1.0), ..quiet }),
            ("lava", Ambience { lava: near(1.0), ..quiet }),
            ("fire", Ambience { fire: near(1.0), ..quiet }),
            ("rumble", Ambience { rumble: 1.0, ..quiet }),
            ("crickets", Ambience { crickets: 1.0, ..quiet }),
            ("engine idling", Ambience { engine: near(0.5), ..quiet }),
            ("engine racing", Ambience { engine: near(0.8), revs: 1.0, ..quiet }),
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
                        sender.send(Message::Ambience(ambience, ears)).unwrap();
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

    const AHEAD: Listener = Listener { position: Vec3::ZERO, right: Vec3::X, forward: Vec3::NEG_Z };

    /// Loudness of what each ear hears after something plays, one tenth of a second at a time,
    /// and how much of that is high tones. `head` is where the listener is at each moment.
    fn listen_to(cue: Option<Cue>, ambience: Ambience, head: impl Fn(usize) -> Listener) -> Vec<([f32; 2], [f32; 2])> {
        let (sender, receiver) = mpsc::channel();
        let mut mixer = Mixer::new(RATE, receiver);
        (mixer.wanted, mixer.now) = (ambience, ambience);
        sender.send(Message::Ambience(ambience, head(0))).unwrap();
        if let Some(cue) = cue {
            sender.send(Message::Play(cue)).unwrap();
        }
        (0..20)
            .map(|i| {
                sender.send(Message::Ambience(ambience, head(i))).unwrap();
                let mut data = [0.0f32; 9600];
                for part in data.chunks_mut(960) {
                    mixer.fill(part, 2);
                }
                let one = |ear: usize| data.iter().skip(ear).step_by(2).copied().collect::<Vec<_>>();
                let high = |ear: usize| {
                    let steps: Vec<f32> = one(ear).windows(2).map(|pair| pair[1] - pair[0]).collect();
                    level(&steps) / level(&one(ear)).max(1e-9)
                };
                ([level(&one(0)), level(&one(1))], [high(0), high(1)])
            })
            .collect()
    }

    fn cue(effect: Effect, at: Option<Vec3>, muffle: f32) -> Option<Cue> {
        Some(Cue { effect, volume: 0.5, speed: 1.0, place: at.map(|at| (at, 200.0, muffle)) })
    }

    #[test]
    fn caves_echo_and_open_land_does_not() {
        let stone = || cue(Effect::Stone, None, 0.0);
        let outside = listen_to(stone(), Ambience::default(), |_| AHEAD);
        let cave = listen_to(stone(), Ambience { walls: 1.0, room: 0.8, ..Default::default() }, |_| AHEAD);
        let hut = listen_to(stone(), Ambience { walls: 1.0, room: 0.08, ..Default::default() }, |_| AHEAD);
        let at = |heard: &[([f32; 2], [f32; 2])], i: usize| heard[i].0[0];
        println!("after 0.8 s: outside {}, hut {}, cave {}", at(&outside, 8), at(&hut, 8), at(&cave, 8));
        assert!(at(&cave, 8) > 0.001 && at(&cave, 8) > 10.0 * at(&outside, 8) && at(&cave, 8) > 5.0 * at(&hut, 8));
        assert!(at(&cave, 0) < 2.0 * at(&outside, 0));
        assert!(at(&cave, 19) < 0.25 * at(&cave, 5));
    }

    #[test]
    fn far_sounds_come_later_and_from_the_right_side() {
        let moments = listen_to(cue(Effect::Explosion, Some(Vec3::X * 171.5), 0.0), Ambience::default(), |_| AHEAD);
        assert!(moments[..5].iter().all(|(levels, _)| levels.iter().all(|level| *level < 1e-6)));
        let (levels, _) = moments[5];
        assert!(levels[1] > 1.6 * levels[0] && levels[0] > 0.003, "{levels:?}");
    }

    #[test]
    fn sounds_stay_where_they_are_when_the_head_turns() {
        // It starts out on the right, and then the player turns round.
        let turned = Listener { right: Vec3::NEG_X, forward: Vec3::Z, ..AHEAD };
        let heard = listen_to(
            cue(Effect::Thunder, Some(Vec3::X * 20.0), 0.0),
            Ambience::default(),
            |i| if i < 6 { AHEAD } else { turned },
        );
        let (before, after) = (heard[4].0, heard[9].0);
        println!("before turning {before:?}, after {after:?}");
        assert!(before[1] > 1.4 * before[0] && after[0] > 1.4 * after[1]);

        // The same for a stream that never ends.
        let water = Source { level: 1.0, offset: Vec3::X * 6.0, spread: 0.1, muffle: 0.0 };
        let stream = Ambience { water, ..Default::default() };
        let heard = listen_to(None, stream, |i| if i < 10 { AHEAD } else { turned });
        let total = |moments: &[([f32; 2], [f32; 2])], ear: usize| moments.iter().map(|(levels, _)| levels[ear]).sum::<f32>();
        assert!(total(&heard[4..10], 1) > 1.3 * total(&heard[4..10], 0));
        assert!(total(&heard[12..], 0) > 1.3 * total(&heard[12..], 1));
        // All around, there's hardly any side to it.
        let lake = Ambience { water: Source { spread: 1.0, offset: Vec3::ZERO, ..water }, ..Default::default() };
        let heard = listen_to(None, lake, |_| AHEAD);
        let share = total(&heard[4..], 0) / total(&heard[4..], 1);
        // It still laps louder on one side for a moment, and then on the other.
        assert!((0.45..2.2).contains(&share), "{share}");
    }

    #[test]
    fn walls_and_the_head_take_away_high_tones() {
        let at = Some(Vec3::new(8.0, 0.0, 0.0));
        let open = listen_to(cue(Effect::Glass, at, 0.0), Ambience::default(), |_| AHEAD)[0];
        let walled = listen_to(cue(Effect::Glass, at, 1.0), Ambience::default(), |_| AHEAD)[0];
        println!("open {open:?}, behind a wall {walled:?}");
        assert!(walled.0[1] < 0.5 * open.0[1] && walled.1[1] < 0.6 * open.1[1]);
        // The ear on the far side is in the shadow of the head.
        assert!(open.1[0] < 0.9 * open.1[1]);
        // Something behind sounds duller than the same thing in front.
        let front = listen_to(cue(Effect::Glass, Some(Vec3::Z * -8.0), 0.0), Ambience::default(), |_| AHEAD)[0];
        let back = listen_to(cue(Effect::Glass, Some(Vec3::Z * 8.0), 0.0), Ambience::default(), |_| AHEAD)[0];
        assert!(back.1[0] < front.1[0]);
    }

    #[test]
    fn things_that_come_closer_sound_higher() {
        // Counts how often a steady tone goes up through zero while the listener runs along.
        let rising = |speed: f32| {
            let samples: Vec<f32> = (0..96_000).map(|i| (TAU * 500.0 * i as f32 / RATE).sin()).collect();
            let cue = cue(Effect::Click, Some(Vec3::X * 100.0), 0.0).unwrap();
            let mut voice = Voice::new(samples.into(), cue, &AHEAD, RATE);
            let mut heard = Vec::new();
            for i in 0..100 {
                let position = Vec3::X * speed * i as f32 * 0.01;
                voice.aim(&Listener { position, ..AHEAD }, RATE);
                heard.extend((0..480).map(|_| voice.next(RATE, 28.0 / RATE)[1]));
            }
            heard[24_000..].windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count()
        };
        let (still, coming, leaving) = (rising(0.0), rising(34.3), rising(-34.3));
        println!("waves: still {still}, coming {coming}, leaving {leaving}");
        assert!((245..256).contains(&still));
        assert!((270..281).contains(&coming) && (220..231).contains(&leaving));
    }
}