//! Volcanoes that wake up. The lake in the crater swells, breaks through the rim, and lava
//! shoots up out of the middle. Whatever comes down and whatever spills over runs on down the
//! mountain and sets.
//!
//! Under each one is a chamber with only so much magma in it. The pressure in there is what
//! drives an eruption, so that dies down as the chamber drains. Afterwards it takes the better
//! part of an hour for new magma to seep in from below.

use std::collections::HashMap;

use glam::{IVec2, IVec3, Vec2, Vec3};

use crate::{
    air,
    camera::Camera,
    chunk::{Block, SIZE},
    geology::{Vent, smoothstep},
    storms::{ParticleVertex, add_puff, add_streak},
    water::CAPACITY,
    world::{World, next_random},
};

/// How close a volcano has to be to smoke, and to erupt. The land there is always loaded.
const SMOKES_WITHIN: f32 = 340.0;
const ERUPTS_WITHIN: f32 = 300.0;
/// How far to look for a volcano to point the way to.
const SEARCH_RADIUS: f32 = 4000.0;
/// Seconds between fresh looks at which volcanoes are close.
const LOOK_INTERVAL: f32 = 3.0;

/// How long the ground rumbles first, and the longest that it can go on, in seconds.
const RUMBLE_TIME: f32 = 7.0;
const END_TIME: f32 = 240.0;
const FADE_TIME: f32 = 12.0;
/// Blocks of magma in a full chamber.
const CHAMBER: f32 = 1300.0;
/// How full it has to be to start an eruption, and how full it is when that ends.
const READY: f32 = 0.6;
const SPENT: f32 = 0.25;
/// Blocks' worth of pressure that escapes as gas and ash per second.
const GASSING: f32 = 2.0;
/// Seconds for an empty chamber to fill up again.
const REFILL_TIME: f32 = 3600.0;
/// The lake in a crater rises and falls by this much at a time.
const LEVEL_STEP: i32 = 8;
const FULL_LEVEL: i32 = Vent::LAYERS * CAPACITY;
/// Shortest and longest time near a volcano before it erupts by itself, in seconds.
const QUIET_TIME: (f32, f32) = (150.0, 480.0);

/// How high the lake stands during an eruption, just below the lowest parts of the rim.
const BRIM_LEVEL: i32 = Vent::BRIM_LAYERS * CAPACITY - 16;
/// Blocks of lava that well up into the lake per second at full power, and the seconds
/// between pushes.
const SUPPLY: f32 = 10.0;
const PUSH_INTERVAL: f32 = 0.2;
/// Speed of the fastest lava in the fountain, in blocks per second, and how far it spreads.
const FOUNTAIN_SPEED: f32 = 40.0;
const FOUNTAIN_SPREAD: f32 = 0.17;
/// Drops that are only for show, clots that land as lava, and big lumps, per second.
const DROPS_PER_SECOND: f32 = 300.0;
const CLOTS_PER_SECOND: f32 = 9.0;
const BOMBS_PER_SECOND: f32 = 0.7;
/// Amounts of lava in those last two, and how hot they are when they land.
const CLOT_AMOUNT: i32 = 14;
const BOMB_AMOUNT: i32 = 32;
const LANDS_AT: f32 = 1140.0;
const GRAVITY: f32 = 14.0;
/// How far away flames can be seen, in blocks, and most fires drawn in full.
const FIRE_SEEN_FROM: f32 = 150.0;
const MOST_FLAMES: f32 = 140.0;
/// How far away ash comes down and the ground shakes, in blocks.
const ASH_REACH: f32 = 200.0;
const SHAKE_REACH: f32 = 260.0;

const FIRE: Vec3 = Vec3::new(1.0, 0.24, 0.03);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Smoke,
    Ember,
    Ash,
    Steam,
    Flame,
    /// Sulfur burns blue.
    BlueFlame,
    Soot,
}

/// The magma under one volcano.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chamber {
    /// From 0 to 1, which is also how high the pressure is.
    pub fill: f32,
    /// Amount of lava in each column of the lake in the crater.
    pub level: i32,
}

impl Chamber {
    const FULL: Self = Self {
        fill: 1.0,
        level: FULL_LEVEL,
    };

    /// Where the lake should be. It has drained away by the time an eruption ends.
    fn wanted_level(&self) -> i32 {
        let share = ((self.fill - SPENT) / (1.0 - SPENT)).clamp(0.0, 1.0);
        (share * (FULL_LEVEL / LEVEL_STEP) as f32).round() as i32 * LEVEL_STEP
    }
}

/// The chambers that aren't full, by the middle of their volcano.
pub type Chambers = HashMap<IVec2, Chamber>;

/// What others need to know about an eruption to show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    /// Middle of the volcano.
    pub middle: IVec2,
    pub age: f32,
    pub fill: f32,
    pub level: i32,
}

struct Puff {
    kind: Kind,
    position: Vec3,
    velocity: Vec3,
    age: f32,
    life: f32,
    size: f32,
    /// It disappears below this height.
    floor: f32,
}

struct Bomb {
    position: Vec3,
    velocity: Vec3,
    /// Seconds until it leaves the next bit of smoke behind.
    trail: f32,
    amount: i32,
}

struct Eruption {
    vent: Vent,
    age: f32,
    /// How full the chamber is.
    fill: f32,
    /// Where the rim gives way, as directions from the middle.
    breaches: Vec<Vec2>,
    /// Level of the lake before it began, and now.
    first_level: i32,
    level: i32,
    push_timer: f32,
}

impl Eruption {
    /// How hard it's going, from 0 to 1.
    fn power(&self) -> f32 {
        let rumble = 0.25 * smoothstep(0.0, RUMBLE_TIME, self.age);
        let outburst = smoothstep(RUMBLE_TIME - 0.3, RUMBLE_TIME + 0.7, self.age);
        let end = (1.0 - smoothstep(END_TIME - FADE_TIME, END_TIME, self.age))
            * smoothstep(SPENT, SPENT + 0.07, self.fill).max(0.35);
        let pressure = 0.35 + 0.65 * smoothstep(SPENT, 0.8, self.fill);
        rumble.max(outburst * pressure) * end
    }

    fn has_burst(&self) -> bool {
        self.age > RUMBLE_TIME
    }

    /// How high the fountain is right now compared to its highest. It never stands still.
    fn gush(&self) -> f32 {
        let pulse = (self.age * 1.9).sin() * (self.age * 0.73 + 1.0).cos();
        (0.35 + 0.65 * self.power()).sqrt() * (0.84 + 0.16 * pulse)
    }

    /// Where the lake should be. It swells up to the rim, and sinks once the pressure is gone.
    fn wanted_level(&self) -> i32 {
        let swollen = smoothstep(0.0, RUMBLE_TIME, self.age);
        let level = self.first_level as f32 + (BRIM_LEVEL - self.first_level) as f32 * swollen;
        let pressure = smoothstep(SPENT, SPENT + 0.12, self.fill);
        (level * pressure / LEVEL_STEP as f32).round() as i32 * LEVEL_STEP
    }
}

pub struct Eruptions {
    /// Volcanoes that are close enough to see smoking.
    vents: Vec<Vent>,
    look_timer: f32,
    eruption: Option<Eruption>,
    /// Seconds near a volcano until the next one starts by itself.
    wait: f32,
    puffs: Vec<Puff>,
    bombs: Vec<Bomb>,
    impacts: Vec<Vec3>,
    /// Where the top has just blown off a volcano, until someone asks.
    outburst: Option<Vec3>,
    chambers: Chambers,
    wind: Vec3,
    random: u32,
}

impl Eruptions {
    pub fn new(seed: u32, chambers: Chambers) -> Self {
        let mut eruptions = Self {
            vents: Vec::new(),
            look_timer: LOOK_INTERVAL,
            eruption: None,
            wait: 0.0,
            puffs: Vec::new(),
            bombs: Vec::new(),
            impacts: Vec::new(),
            outburst: None,
            chambers,
            wind: Vec3::ZERO,
            random: seed.wrapping_mul(31) | 1,
        };
        eruptions.wait = eruptions.between(QUIET_TIME.0, QUIET_TIME.1);
        eruptions
    }

    /// Everything worth keeping for next time.
    pub fn chambers(&self) -> Chambers {
        self.chambers.clone()
    }

    /// The eruption that's going on, if there is one.
    pub fn sight(&self) -> Option<Sight> {
        self.eruption.as_ref().map(|eruption| Sight {
            middle: eruption.vent.middle,
            age: eruption.age,
            fill: eruption.fill,
            level: eruption.level,
        })
    }

    /// Shows the same eruption as the host. Tells whether it's a new one.
    pub fn follow(&mut self, world: &World, sight: Option<Sight>) -> bool {
        // Nothing starts by itself here.
        self.wait = f32::INFINITY;
        let Some(sight) = sight else {
            self.eruption = None;
            return false;
        };
        let Sight { middle, age, fill, level } = sight;
        self.chambers.insert(middle, Chamber { fill, level });
        if let Some(eruption) = &mut self.eruption
            && eruption.vent.middle == middle
        {
            if (eruption.age - age).abs() > 0.5 {
                eruption.age = age;
            }
            (eruption.fill, eruption.level) = (fill, level);
            return false;
        }
        let spot = Vec3::new(middle.x as f32, 0.0, middle.y as f32);
        let mut vents = world.vents_near(spot, 4.0).into_iter();
        let Some(vent) = vents.find(|vent| vent.middle == middle) else {
            return false;
        };
        self.eruption = Some(Eruption {
            vent,
            age,
            fill,
            breaches: Vec::new(),
            first_level: FULL_LEVEL,
            level,
            push_timer: 0.0,
        });
        age < RUMBLE_TIME
    }

    fn chamber(&self, vent: &Vent) -> Chamber {
        *self.chambers.get(&vent.middle).unwrap_or(&Chamber::FULL)
    }

    /// Takes some blocks of magma out of a chamber.
    fn drain(&mut self, vent: &Vent, blocks: f32) {
        let chamber = self.chambers.entry(vent.middle).or_insert(Chamber::FULL);
        chamber.fill = (chamber.fill - blocks / CHAMBER).max(0.0);
    }

    /// Lets magma seep back in, and lakes follow the pressure below them.
    fn update_chambers(&mut self, world: &mut World, dt: f32) {
        let erupting = self.eruption.as_ref().map(|eruption| eruption.vent.middle);
        for (middle, chamber) in &mut self.chambers {
            if Some(*middle) != erupting {
                chamber.fill = (chamber.fill + dt / REFILL_TIME).min(1.0);
            }
        }
        for vent in self.vents.iter().filter(|vent| Some(vent.middle) != erupting) {
            if let Some(chamber) = self.chambers.get_mut(&vent.middle) {
                let level = chamber.wanted_level();
                if level != chamber.level && world.drain_crater(vent, level) {
                    world.fill_crater(vent, level, i32::MAX);
                    chamber.level = level;
                }
            }
        }
        self.chambers.retain(|_, chamber| *chamber != Chamber::FULL);
    }

    /// The latest outburst, given only once.
    pub fn take_outburst(&mut self) -> Option<Vec3> {
        self.outburst.take()
    }

    /// Adds flames and smoke to everything that's on fire.
    pub fn burn(&mut self, world: &World, viewer: Vec3, dt: f32) {
        let fires = world.fires_near(viewer, FIRE_SEEN_FROM);
        let share = (MOST_FLAMES / fires.len().max(1) as f32).min(1.0);
        for (pos, block) in fires {
            for _ in 0..self.count(24.0 * share * dt) {
                // Flames lick around whichever sides are in the open, but mostly the top.
                let sides = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z, IVec3::Y, IVec3::Y];
                let side = sides[(self.roll() * 5.99) as usize];
                if world.block(pos + side) != Some(Block::Air) {
                    continue;
                }
                let spread = (Vec3::ONE - side.as_vec3().abs()) * 0.45;
                let jitter = Vec3::new(self.between(-1.0, 1.0), self.between(-1.0, 1.0), self.between(-1.0, 1.0));
                let velocity = self.wind * 0.25 + Vec3::Y * self.between(1.1, 2.6);
                let (life, size) = (self.between(0.35, 0.95), self.between(0.2, 0.5));
                self.puffs.push(Puff {
                    kind: if block == Block::Sulfur { Kind::BlueFlame } else { Kind::Flame },
                    position: pos.as_vec3() + 0.5 + side.as_vec3() * 0.55 + jitter * spread,
                    velocity,
                    age: 0.0,
                    life,
                    size,
                    floor: 0.0,
                });
            }
            for _ in 0..self.count(0.8 * share * dt) {
                let position = pos.as_vec3() + Vec3::new(0.5, 1.4, 0.5) + self.sideways(0.3);
                let velocity = self.sideways(0.3) + Vec3::Y * self.between(1.8, 3.0);
                let size = self.between(0.35, 0.65);
                self.puffs.push(Puff {
                    kind: Kind::Soot,
                    position,
                    velocity,
                    age: 0.0,
                    life: 6.0,
                    size,
                    floor: 0.0,
                });
            }
        }
    }

    /// Adds a puff of steam.
    pub fn steam(&mut self, position: Vec3) {
        let velocity = self.sideways(0.5) + Vec3::Y * self.between(1.0, 2.0);
        let size = self.between(0.3, 0.6);
        self.puffs.push(Puff {
            kind: Kind::Steam,
            position,
            velocity,
            age: 0.0,
            life: 2.6,
            size,
            floor: 0.0,
        });
    }

    /// Wakes up the nearest volcano, or tells where it is if that's too far away.
    pub fn wake(&mut self, world: &World, viewer: Vec3) -> String {
        if self.eruption.is_some() {
            return "IT IS ALREADY ERUPTING".to_string();
        }
        let Some(vent) = nearest(&world.vents_near(viewer, SEARCH_RADIUS), viewer) else {
            return "NO VOLCANOES AROUND HERE".to_string();
        };
        let away = vent.middle.as_vec2() + 0.5 - Vec2::new(viewer.x, viewer.z);
        if away.length() <= ERUPTS_WITHIN {
            let chunk = vent.middle.div_euclid(IVec2::splat(SIZE));
            if !world.is_loaded(chunk) {
                return "GET CLOSER TO THE VOLCANO FIRST".to_string();
            }
            let fill = self.chamber(&vent).fill;
            if fill < READY {
                let (now, needed) = (fill * 100.0, READY * 100.0);
                return format!("NOT ENOUGH MAGMA: {now:.0}% FULL AND IT NEEDS {needed:.0}%");
            }
            self.begin(vent);
            return "THE GROUND IS RUMBLING".to_string();
        }
        let direction = air::compass(away);
        format!("NEAREST VOLCANO: {:.0} BLOCKS {direction}", away.length())
    }

    fn begin(&mut self, vent: Vent) {
        let first = self.between(0.0, std::f32::consts::TAU);
        let count = 1 + (self.roll() * 2.0) as i32;
        let breaches = (0..count)
            .map(|i| {
                let turn = (i as f32 + 0.6 * self.roll()) / count as f32;
                Vec2::from_angle(first + turn * std::f32::consts::TAU)
            })
            .collect();
        let Chamber { fill, level } = self.chamber(&vent);
        self.eruption = Some(Eruption {
            vent,
            age: 0.0,
            fill,
            breaches,
            first_level: level,
            level,
            push_timer: 0.0,
        });
        self.wait = self.between(QUIET_TIME.0, QUIET_TIME.1);
    }

    /// Where lumps of lava came down since the last time this was asked.
    pub fn take_impacts(&mut self) -> Vec<Vec3> {
        std::mem::take(&mut self.impacts)
    }

    /// How hard the ground shakes somewhere, from 0 to 1.
    pub fn shake(&self, point: Vec3) -> f32 {
        self.eruption.as_ref().map_or(0.0, |eruption| {
            let distance = eruption.vent.top().distance(point);
            eruption.power() * (1.0 - distance / SHAKE_REACH).max(0.0)
        })
    }

    /// Moves everything on. Tells whether an eruption has just begun by itself.
    pub fn update(&mut self, world: &mut World, viewer: Vec3, wind: Vec2, dt: f32) -> bool {
        self.wind = Vec3::new(wind.x, 0.0, wind.y);
        self.look_timer += dt;
        if self.look_timer >= LOOK_INTERVAL {
            self.look_timer = 0.0;
            self.vents = world.vents_near(viewer, SMOKES_WITHIN);
        }

        let mut has_begun = false;
        let closest = nearest(&self.vents, viewer).filter(|vent| {
            let away = vent.middle.as_vec2() - Vec2::new(viewer.x, viewer.z);
            away.length() < ERUPTS_WITHIN
        });
        if let Some(vent) = closest
            && self.eruption.is_none()
            && self.chamber(&vent).fill >= READY
        {
            self.wait -= dt;
            if self.wait <= 0.0 {
                self.begin(vent);
                has_begun = true;
            }
        }

        // Between eruptions there's always a little smoke, which shows where volcanoes are.
        for i in 0..self.vents.len() {
            for _ in 0..self.count(1.3 * dt) {
                let vent = self.vents[i];
                self.add_smoke(vent, 0.0);
            }
        }
        if let Some(mut eruption) = self.eruption.take() {
            self.erupt(world, viewer, &mut eruption, dt);
            if eruption.age < END_TIME && eruption.fill > SPENT {
                self.eruption = Some(eruption);
            }
        }
        self.update_chambers(world, dt);
        self.move_bombs(world, dt);

        let wind = self.wind;
        self.puffs.retain_mut(|puff| {
            puff.age += dt;
            match puff.kind {
                // Hot smoke shoots up, and then drifts away with the wind as it cools.
                Kind::Smoke => {
                    let target = wind + Vec3::Y * 3.5;
                    puff.velocity += (target - puff.velocity) * (1.0 - (-0.22 * dt).exp());
                }
                Kind::Ember => puff.velocity.y -= GRAVITY * dt,
                Kind::Ash | Kind::Flame | Kind::BlueFlame => {}
                Kind::Soot => {
                    let target = wind * 0.8 + Vec3::Y * 1.8;
                    puff.velocity += (target - puff.velocity) * (1.0 - (-0.6 * dt).exp());
                }
                Kind::Steam => {
                    let target = wind * 0.7 + Vec3::Y * 1.2;
                    puff.velocity += (target - puff.velocity) * (1.0 - (-1.5 * dt).exp());
                }
            }
            puff.position += puff.velocity * dt;
            puff.age < puff.life && puff.position.y > puff.floor
        });
        has_begun
    }

    fn erupt(&mut self, world: &mut World, viewer: Vec3, eruption: &mut Eruption, dt: f32) {
        let had_burst = eruption.has_burst();
        eruption.age += dt;
        let (vent, power) = (eruption.vent, eruption.power());
        self.push_lake(world, eruption, dt);
        for _ in 0..self.count(9.0 * power * dt) {
            self.add_smoke(vent, power);
        }
        if !eruption.has_burst() {
            return;
        }
        if !had_burst {
            self.outburst = Some(vent.top());
            for &direction in &eruption.breaches {
                world.breach(&vent, direction);
            }
        }

        // Lava shoots straight up out of the middle of the lake, and spreads out as it falls.
        let gush = eruption.gush();
        let mouth = vent.top() + Vec3::Y * ((eruption.level - FULL_LEVEL) as f32 / CAPACITY as f32);
        for _ in 0..self.count(DROPS_PER_SECOND * power * dt) {
            let velocity = self.spray(gush);
            let position = mouth + self.sideways(1.1);
            let size = self.between(0.12, 0.34);
            self.puffs.push(Puff {
                kind: Kind::Ember,
                position,
                velocity,
                age: 0.0,
                life: 6.0,
                size,
                floor: vent.top().y - 30.0,
            });
        }
        // It opens with a volley.
        let volley = if had_burst { 0 } else { 7 };
        let clots = self.count(CLOTS_PER_SECOND * power * dt);
        for _ in 0..clots {
            let velocity = self.spray(gush) + self.sideways(1.5);
            self.throw(&vent, mouth, velocity, CLOT_AMOUNT);
        }
        for _ in 0..volley + self.count(BOMBS_PER_SECOND * power * dt) {
            let angle = self.between(0.0, std::f32::consts::TAU);
            let direction = Vec2::from_angle(angle) * self.between(4.0, 13.0);
            let velocity = Vec3::new(direction.x, self.between(17.0, 28.0), direction.y);
            self.throw(&vent, mouth, velocity, BOMB_AMOUNT);
        }
        self.drain(&vent, GASSING * power * dt);
        eruption.fill = self.chamber(&vent).fill;

        let distance = vent.top().distance(viewer);
        let ash = 60.0 * power * (1.0 - distance / ASH_REACH).max(0.0);
        for _ in 0..self.count(ash * dt) {
            let position = viewer + self.sideways(14.0) + Vec3::Y * self.between(2.0, 7.0);
            let column = position.floor().as_ivec3();
            // Roofs keep it out.
            let floor = world.roof(column.x, column.z).unwrap_or(i32::MAX) as f32;
            let size = self.between(0.02, 0.05);
            self.puffs.push(Puff {
                kind: Kind::Ash,
                position,
                velocity: self.wind * 0.5 - Vec3::Y * 1.6,
                age: 0.0,
                life: 7.0,
                size,
                floor,
            });
        }
    }

    /// Moves the lake in the crater to where the pressure puts it. Once it stands at the rim,
    /// whatever wells up runs out through the gaps.
    fn push_lake(&mut self, world: &mut World, eruption: &mut Eruption, dt: f32) {
        eruption.push_timer += dt;
        if eruption.push_timer < PUSH_INTERVAL {
            return;
        }
        let vent = eruption.vent;
        let level = eruption.wanted_level();
        if level < eruption.level {
            world.drain_crater(&vent, level);
        }
        eruption.level = level;
        if eruption.has_burst() {
            let supply = SUPPLY * eruption.power() * eruption.push_timer * CAPACITY as f32;
            let added = world.fill_crater(&vent, level, supply as i32);
            self.drain(&vent, added as f32 / CAPACITY as f32);
        } else {
            world.fill_crater(&vent, level, i32::MAX);
        }
        eruption.push_timer = 0.0;
        self.chambers.entry(vent.middle).or_insert(Chamber::FULL).level = level;
    }

    /// How fast some lava leaves the crater. Most of it goes nearly straight up.
    fn spray(&mut self, gush: f32) -> Vec3 {
        let up = FOUNTAIN_SPEED * gush * (0.45 + 0.55 * self.roll().sqrt());
        let around = Vec2::from_angle(self.between(0.0, std::f32::consts::TAU));
        let out = around * up * FOUNTAIN_SPREAD * self.roll();
        Vec3::new(out.x, up, out.y) + self.wind * 0.15
    }

    /// Throws out lava that lands somewhere.
    fn throw(&mut self, vent: &Vent, position: Vec3, velocity: Vec3, amount: i32) {
        self.bombs.push(Bomb {
            position: position + Vec3::Y,
            velocity,
            trail: 0.0,
            amount,
        });
        self.drain(vent, amount as f32 / CAPACITY as f32);
    }

    fn add_smoke(&mut self, vent: Vent, power: f32) {
        // Gas comes out of the top of the fountain as well.
        let position = vent.top() + self.sideways(2.0 + 2.5 * power) + Vec3::Y * self.between(0.0, 14.0) * power;
        let velocity = self.sideways(1.0 + 2.0 * power) + Vec3::Y * (3.5 + 15.0 * power);
        let size = self.between(0.8, 1.3) * (1.1 + 2.2 * power);
        self.puffs.push(Puff {
            kind: Kind::Smoke,
            position,
            velocity,
            age: 0.0,
            life: 10.0 + 10.0 * power,
            size,
            floor: 0.0,
        });
    }

    fn move_bombs(&mut self, world: &mut World, dt: f32) {
        for mut bomb in std::mem::take(&mut self.bombs) {
            bomb.velocity.y -= GRAVITY * dt;
            let next = bomb.position + bomb.velocity * dt;
            match world.is_solid_at(next) {
                Some(false) if next.y > 1.0 && !world.is_underwater(next) => {}
                Some(true) => {
                    world.land_lava(bomb.position, bomb.amount, LANDS_AT);
                    if bomb.amount == BOMB_AMOUNT {
                        self.impacts.push(bomb.position);
                    }
                    continue;
                }
                // It fizzles out in water, or flies off the edge of the loaded land.
                _ => continue,
            }
            bomb.position = next;
            bomb.trail -= dt;
            if bomb.trail <= 0.0 && bomb.amount == BOMB_AMOUNT {
                bomb.trail = 0.08;
                self.puffs.push(Puff {
                    kind: Kind::Smoke,
                    position: bomb.position,
                    velocity: Vec3::ZERO,
                    age: 0.0,
                    life: 2.2,
                    size: 0.35,
                    floor: 0.0,
                });
            }
            self.bombs.push(bomb);
        }
    }

    /// Triangles for everything in the air, with the furthest first.
    pub fn particles(&self, camera: &Camera) -> Vec<ParticleVertex> {
        let glow = self.eruption.as_ref().map_or(0.0, Eruption::power);
        let mut order: Vec<(f32, &Puff)> = self
            .puffs
            .iter()
            .map(|puff| (puff.position.distance(camera.position), puff))
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));

        let mut vertices = Vec::new();
        for (distance, puff) in order {
            let progress = puff.age / puff.life;
            match puff.kind {
                Kind::Smoke => {
                    // Lit from below while it's still over the crater.
                    let heat = glow * (1.0 - puff.age / 1.8).max(0.0);
                    let color = Vec3::splat(0.07 + 0.16 * progress).lerp(FIRE, heat * 0.7);
                    let alpha = 0.75
                        * smoothstep(0.0, 0.5, puff.age)
                        * (1.0 - smoothstep(0.45, 1.0, progress))
                        * smoothstep(1.0, 6.0, distance);
                    let size = puff.size * (1.0 + puff.age * 0.38);
                    add_puff(&mut vertices, camera, puff.position, size, color, alpha, heat * 0.08);
                }
                Kind::Ember => {
                    let size = puff.size * (1.0 - 0.4 * progress);
                    let alpha = 1.0 - smoothstep(0.7, 1.0, progress);
                    let (color, along) = (molten(puff.age), puff.velocity * 0.035);
                    add_streak(&mut vertices, camera, puff.position, along, size, color, alpha);
                }
                Kind::Flame | Kind::BlueFlame => {
                    let (hot, cool) = if puff.kind == Kind::Flame {
                        (Vec3::new(1.0, 0.5, 0.1), Vec3::new(0.7, 0.09, 0.01))
                    } else {
                        (Vec3::new(0.25, 0.4, 1.0), Vec3::new(0.12, 0.08, 0.7))
                    };
                    let size = puff.size * (1.0 - 0.65 * progress);
                    let alpha = 0.75 * smoothstep(0.0, 0.12, progress) * (1.0 - progress);
                    let (color, along) = (hot.lerp(cool, progress) * 0.55, puff.velocity * 0.08);
                    add_streak(&mut vertices, camera, puff.position, along, size, color, alpha);
                }
                Kind::Soot => {
                    let alpha = 0.42
                        * smoothstep(0.0, 0.4, puff.age)
                        * (1.0 - progress)
                        * smoothstep(0.8, 4.0, distance);
                    let size = puff.size * (1.0 + puff.age * 0.7);
                    let color = Vec3::splat(0.09 + 0.12 * progress);
                    add_puff(&mut vertices, camera, puff.position, size, color, alpha, 0.0);
                }
                Kind::Steam => {
                    let alpha = 0.4 * (1.0 - progress) * smoothstep(0.3, 1.5, distance);
                    let size = puff.size * (1.0 + puff.age * 0.8);
                    let color = Vec3::splat(0.85);
                    add_puff(&mut vertices, camera, puff.position, size, color, alpha, 0.0);
                }
                Kind::Ash => {
                    let color = Vec3::splat(0.3);
                    let alpha = 0.9 * smoothstep(0.4, 1.5, distance);
                    add_puff(&mut vertices, camera, puff.position, puff.size, color, alpha, 0.0);
                }
            }
        }
        for bomb in &self.bombs {
            let size = if bomb.amount == BOMB_AMOUNT { 0.75 } else { 0.45 };
            let along = bomb.velocity * 0.03;
            add_streak(&mut vertices, camera, bomb.position, along, size, molten(0.8), 1.0);
        }
        vertices
    }

    /// A random number from 0 to 1.
    fn roll(&mut self) -> f32 {
        next_random(&mut self.random)
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.roll()
    }

    fn sideways(&mut self, reach: f32) -> Vec3 {
        Vec3::new(self.between(-reach, reach), 0.0, self.between(-reach, reach))
    }

    /// How many of something appear, if this is the average.
    fn count(&mut self, average: f32) -> u32 {
        (average + self.roll()).floor() as u32
    }
}

/// Colour of lava some seconds after it was thrown into the air.
fn molten(age: f32) -> Vec3 {
    let fresh = Vec3::new(1.0, 0.42, 0.06);
    let cool = Vec3::new(0.4, 0.045, 0.008);
    let color = fresh.lerp(FIRE, smoothstep(0.0, 1.6, age));
    color.lerp(cool, smoothstep(2.0, 5.5, age))
}

fn nearest(vents: &[Vent], viewer: Vec3) -> Option<Vent> {
    let away = |vent: &Vent| (vent.middle.as_vec2() - Vec2::new(viewer.x, viewer.z)).length_squared();
    vents
        .iter()
        .min_by(|a, b| away(a).total_cmp(&away(b)))
        .copied()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn eruptions_pour_lava_that_sets_as_new_rock() {
        let mut world = World::new(crate::SEED);
        let start = world.start();
        let vent = nearest(&world.vents_near(start, SEARCH_RADIUS), start).unwrap();
        let viewer = vent.top() + Vec3::new(60.0, 0.0, 0.0);
        let mut last_change = Instant::now();
        let mut has_begun = false;
        while !has_begun || last_change.elapsed() < Duration::from_secs(1) {
            if !world.update(viewer, 0.0).is_empty() {
                has_begun = true;
                last_change = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let count = |world: &World, kind| {
            let changes = world.changes();
            let blocks = changes.edits.values().flat_map(|edits| edits.values());
            blocks.filter(|&&block| block == kind).count()
        };

        // Amounts of lava anywhere that has changed.
        let molten = |world: &World| {
            let changes = world.changes();
            let blocks = changes.edits.values().flat_map(|edits| edits.values());
            blocks.map(|block| block.lava_amount()).sum::<i32>()
        };
        let in_lake = |world: &World| {
            let at = |y| world.block(glam::IVec3::new(vent.middle.x, y, vent.middle.y));
            let layers = vent.floor()..vent.floor() + Vent::LAYERS;
            layers.map(|y| at(y).unwrap().lava_amount()).sum::<i32>()
        };
        assert_eq!(in_lake(&world), FULL_LEVEL);

        let wind = Vec2::new(4.0, 1.0);
        let mut eruptions = Eruptions::new(crate::SEED, Chambers::new());
        eruptions.wait = 0.05;
        const DT: f32 = 1.0 / 30.0;
        assert!((0..5).any(|_| eruptions.update(&mut world, viewer, wind, DT)), "it never began");
        assert_eq!(eruptions.wake(&world, viewer), "IT IS ALREADY ERUPTING");
        let (mut most, mut impacts, mut slowest) = (0, 0, Duration::ZERO);
        let furthest = |world: &World| {
            let changes = world.changes();
            let spots = changes.edits.iter().flat_map(|(chunk, edits)| {
                let lava = edits.iter().filter(|(_, block)| block.is_lava());
                lava.map(|(pos, _)| *chunk * crate::chunk::SIZE + IVec2::new(pos.x, pos.z))
            });
            let away = spots.map(|spot| (spot - vent.middle).as_vec2().length());
            away.fold(0.0, f32::max)
        };
        let mut reach = 0.0f32;
        let (mut seconds, mut highest) = (0.0, 0);
        while eruptions.eruption.is_some() {
            highest = highest.max(eruptions.eruption.as_ref().unwrap().level);
            let clock = Instant::now();
            eruptions.update(&mut world, viewer, wind, DT);
            world.update(viewer, DT);
            slowest = slowest.max(clock.elapsed());
            impacts += eruptions.take_impacts().len();
            seconds += DT;
            if (seconds / DT) as i32 % 30 == 0 {
                most = most.max(molten(&world) / CAPACITY);
                reach = reach.max(furthest(&world));
            }
            assert!(seconds < END_TIME + 1.0);
        }
        println!("{impacts} lumps came down, up to {most} lava, slowest frame {slowest:?}");
        assert!(most > 50 && impacts > 5);
        assert_eq!(highest, BRIM_LEVEL);
        println!("lava got {reach:.0} blocks from the middle");
        assert!(reach > 25.0);
        // The chamber has drained, and so has the crater.
        eruptions.update(&mut world, viewer, wind, DT);
        let left = eruptions.chamber(&vent);
        println!("it went on for {seconds:.0} s, and left {left:?} with {} in the lake", in_lake(&world));
        assert!((60.0..220.0).contains(&seconds));
        assert!(left.fill < SPENT + 0.01 && left.level == 0);
        assert!(eruptions.wake(&world, viewer).starts_with("NOT ENOUGH MAGMA"));
        while molten(&world) > 0 {
            world.update(viewer, 0.25);
            seconds += 0.25;
            assert!(seconds < 900.0, "still molten");
        }
        println!("all set after {seconds:.0} s, with {} new basalt", count(&world, Block::Basalt));
        let changes = world.changes();
        let carvings = changes.carvings.values().flat_map(|carvings| carvings.values());
        let cells: u32 = carvings.map(|remains| remains.cells.count_ones()).sum();
        let rock = count(&world, Block::Basalt) + cells as usize / 64;
        println!("{rock} blocks' worth of new rock, {} of it in thin layers", cells / 64);
        assert!(rock > 50);

        // In time it fills up again, and the lake comes back.
        for _ in 0..REFILL_TIME as u32 {
            eruptions.wait = 1000.0;
            eruptions.update(&mut world, viewer, wind, 1.0);
        }
        assert_eq!(eruptions.chambers(), Chambers::new());
        assert!(molten(&world) > FULL_LEVEL * 50, "the lake is still empty");
    }
}
