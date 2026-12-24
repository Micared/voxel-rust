//! Tornadoes, earthquakes, tsunamis and meteors. Spinning thunderstorms make tornadoes, plates
//! that grind past each other make earthquakes, and those make tsunamis if they're under the
//! sea. Only meteors come out of nowhere. When they happen by themselves, they leave whatever
//! someone has built alone. Those that a player asks for don't.
//!
//! Everything that can be seen of them follows from a few numbers, so others who play in the same
//! world only have to be told those. What happens to the land is up to the host.

use std::collections::{HashMap, HashSet};

use glam::{IVec2, IVec3, Vec2, Vec3, Vec4};

use crate::{
    air,
    camera::Camera,
    chunk::Block,
    geology::{SEA_LEVEL, smoothstep},
    storms::{Conditions, ParticleVertex, add_puff, add_scrap, add_streak},
    water::{CAPACITY, LAKE_LEVEL},
    world::{World, next_random},
};

/// Shortest and longest time between disasters that happen by themselves, in seconds.
const QUIET_TIME: (f32, f32) = (900.0, 2100.0);
/// How much a thunderstorm has to spin to make a tornado, the chance of that per second, and
/// the seconds before there can be another one.
const SPIN_FROM: f32 = 0.45;
const TORNADO_CHANCE: f32 = 0.012;
const TORNADO_REST: f32 = 420.0;
/// Where plates move past each other this much, stress is sure to snap a fault.
const SURE_STRAIN: f32 = 1.0;
/// How far away those are, in blocks.
const WILD_DISTANCE: (f32, f32) = (130.0, 190.0);

/// How long a tornado lasts, how fast it moves on, and how wide it is on the ground, in seconds
/// and blocks. tornado.wgsl works out the rest of its shape.
const TORNADO_TIME: f32 = 78.0;
const TORNADO_SPEED: f32 = 5.0;
const TORNADO_RADIUS: f32 = 11.0;
/// Seconds that it takes to die, while it gets thin and winds about.
const ROPE_TIME: f32 = 16.0;
/// How often it grabs at something, per second, and how far away it can be felt.
const GRABS_PER_SECOND: f32 = 520.0;
const TORNADO_PULL: f32 = 42.0;

const QUAKE_TIME: f32 = 26.0;
/// Length, width and depth of the crack it opens, and the seconds in which that happens.
const CRACK_LENGTH: f32 = 150.0;
const CRACK_WIDTH: f32 = 9.0;
const CRACK_DEPTH: f32 = 34.0;
const CRACK_BEGINS: f32 = 2.5;
const CRACK_ENDS: f32 = 16.0;
/// How far away loose ground comes sliding down, and the tries per second.
const SLIDE_REACH: f32 = 70.0;
const SLIDES_PER_SECOND: f32 = 110.0;

/// Seconds that a meteor can be seen coming, and that its smoke stays.
const FALL_TIME: f32 = 6.0;
const SMOKE_TIME: f32 = 24.0;
/// Where it appears, compared to where it lands.
const FALLS_FROM: (f32, f32) = (170.0, 210.0);
const CRATER_RADIUS: f32 = 15.0;
const CRATER_DEPTH: f32 = 10.0;
const RIM: f32 = 4.0;
/// Columns that the crater grows by per second.
const DIGGING: f32 = 2300.0;

/// Seconds in which the sea pulls back before a tsunami arrives, and how far it drops.
const DRAWBACK_TIME: f32 = 14.0;
const DRAWBACK: f32 = 5.0;
/// How fast its front comes, how long the slope of that is, and how high it rises in the end,
/// in blocks. The slope stays gentle enough that the water looks smooth.
const WAVE_SPEED: f32 = 10.0;
const WAVE_SLOPE: f32 = 16.0;
const WAVE_HEIGHT: f32 = 9.0;
const WAVE_WIDTH: f32 = 150.0;
/// Seconds after its front when it stops rising, and when all of it has run off again.
const WAVE_TURNS: f32 = 9.0;
const WAVE_GONE: f32 = 23.0;
/// How far out at sea it begins, how far it gets from there, and how far to look for a sea.
const WAVE_RUNUP: f32 = 70.0;
const WAVE_REACH: f32 = 190.0;
const SEA_REACH: i32 = 200;
/// Seconds between moves of the water, and columns that are looked up per second beforehand.
const WAVE_STEP: f32 = 0.1;
const SURVEYING: f32 = 14000.0;
/// Amount of water in a column up to the usual level of the sea, counted from the bottom of
/// the world. The level of a wave changes by whole steps of this many parts of a block.
const SEA_AMOUNT: i32 = SEA_LEVEL * CAPACITY + (LAKE_LEVEL * CAPACITY as f32) as i32;
const LEVEL_STEP: i32 = 8;
/// A hurricane this wild strips leaves off the trees, this many times per second.
const STRIPS_FROM: f32 = 0.45;
const STRIPS_PER_SECOND: f32 = 8.0;

const FIRE: Vec3 = Vec3::new(1.0, 0.36, 0.06);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tornado,
    Earthquake,
    Tsunami,
    Meteor,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Tornado, Kind::Earthquake, Kind::Tsunami, Kind::Meteor];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Tornado => "TORNADO",
            Kind::Earthquake => "EARTHQUAKE",
            Kind::Tsunami => "TSUNAMI",
            Kind::Meteor => "METEOR",
        }
    }

    fn next(self) -> Self {
        let number = Self::ALL.iter().position(|&other| other == self).unwrap_or(0);
        Self::ALL[(number + 1) % Self::ALL.len()]
    }
}

/// Everything there is to know about a disaster to show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    pub kind: Kind,
    /// Seconds since it began.
    pub age: f32,
    /// Where it begins, or where it all happens if it stays in one place.
    pub start: Vec2,
    /// Which way it goes, or which way the ground splits.
    pub heading: Vec2,
    /// Picks the details.
    pub shape: u32,
}

impl Sight {
    fn life(&self) -> f32 {
        match self.kind {
            Kind::Tornado => TORNADO_TIME,
            Kind::Earthquake => QUAKE_TIME,
            Kind::Meteor => FALL_TIME + SMOKE_TIME,
            Kind::Tsunami => DRAWBACK_TIME + WAVE_REACH / WAVE_SPEED + WAVE_GONE,
        }
    }

    /// How hard it's going, from 0 to 1.
    fn strength(&self) -> f32 {
        let (begun, over) = match self.kind {
            Kind::Tornado => (10.0, ROPE_TIME),
            Kind::Earthquake => (2.0, 10.0),
            Kind::Tsunami => (DRAWBACK_TIME, WAVE_GONE),
            Kind::Meteor => return (-1.6 * (self.age - FALL_TIME)).exp() * self.has_landed(),
        };
        let life = self.life();
        smoothstep(0.0, begun, self.age) * (1.0 - smoothstep(life - over, life, self.age))
    }

    fn has_landed(&self) -> f32 {
        if self.age >= FALL_TIME { 1.0 } else { 0.0 }
    }

    /// Where the middle of it is right now.
    pub fn center(&self) -> Vec2 {
        match self.kind {
            Kind::Tornado => {
                let sway = (self.age * 0.35 + self.shape as f32 % 6.0).sin() * 10.0;
                self.start + self.heading * TORNADO_SPEED * self.age + self.heading.perp() * sway
            }
            Kind::Tsunami => self.start + self.heading * self.front().clamp(0.0, WAVE_REACH),
            Kind::Earthquake | Kind::Meteor => self.start,
        }
    }

    /// How far a spot is along the way it goes, and to the side of that.
    fn split(&self, spot: Vec2) -> (f32, f32) {
        let offset = spot - self.start;
        (offset.dot(self.heading), offset.dot(self.heading.perp()))
    }

    /// How far the wave has come.
    fn front(&self) -> f32 {
        (self.age - DRAWBACK_TIME) * WAVE_SPEED
    }

    /// How far a tsunami lifts the sea at some spot, in blocks. Below zero it pulls it back.
    fn rise(&self, spot: Vec2) -> f32 {
        let (along, across) = self.split(spot);
        let ends = 1.0 - smoothstep(0.5, 1.0, across.abs() / (WAVE_WIDTH / 2.0));
        if ends <= 0.0 || along > WAVE_REACH {
            return 0.0;
        }
        let behind = self.front() - along;
        let arrived = smoothstep(0.0, WAVE_SLOPE, behind);
        let drawn = DRAWBACK * smoothstep(1.0, DRAWBACK_TIME, self.age) * smoothstep(10.0, 60.0, along);
        // It doesn't break and pass by. The sea just keeps on coming, and then it all runs back.
        let coming = 0.6 * arrived + 0.4 * smoothstep(8.0, 60.0, behind);
        let left = 1.0 - smoothstep(WAVE_TURNS, WAVE_GONE, behind / WAVE_SPEED);
        let grown = smoothstep(0.0, 40.0, along) * (1.0 - smoothstep(WAVE_REACH - 45.0, WAVE_REACH, along));
        (WAVE_HEIGHT * coming * left * grown - drawn * (1.0 - arrived)) * ends
    }
    /// How far the crack in the ground is from a straight line.
    fn bend(&self, along: f32) -> f32 {
        let turn = self.shape as f32 % 6.3;
        let jag = noise(self.shape, (along / 3.0).floor() as i32, 0) - 0.5;
        5.0 * (along * 0.07 + turn).sin() + 2.2 * (along * 0.21 + turn * 2.0).sin() + 2.0 * jag
    }

    /// How deep the crack gets in a column, in blocks.
    fn crack(&self, spot: Vec2) -> f32 {
        let (along, across) = self.split(spot);
        let end = 1.0 - (along / (CRACK_LENGTH / 2.0)).powi(2);
        if end <= 0.0 {
            return 0.0;
        }
        let half = 0.6 + CRACK_WIDTH / 2.0 * end.sqrt();
        let side = 1.0 - (across - self.bend(along)).abs() / half;
        if side <= 0.0 { 0.0 } else { CRACK_DEPTH * end.sqrt() * side.powf(0.7) }
    }

    /// How far from its middle the crack has opened.
    fn opened(&self) -> f32 {
        ((self.age - CRACK_BEGINS) / (CRACK_ENDS - CRACK_BEGINS)).clamp(0.0, 1.0) * CRACK_LENGTH / 2.0
    }
}

/// A column of the land or the sea that a tsunami can get to.
struct Reach {
    column: IVec2,
    /// Height of the lowest block that water can be in.
    base: i32,
    /// Usual level of the water, and the level right now. Both are amounts of water, counted
    /// from the bottom of the world.
    usual: i32,
    level: i32,
    /// Whether everything in it stays standing.
    is_spared: bool,
}

impl Reach {
    fn is_sea(&self) -> bool {
        self.usual == SEA_AMOUNT
    }

    fn is_wet(&self) -> bool {
        self.level > self.base * CAPACITY
    }
}

/// What has to be kept track of to change the land.
struct Work {
    /// Whether it happened by itself.
    is_wild: bool,
    /// Columns that are left alone.
    built: HashSet<IVec2>,
    /// Columns that still have to be dug out, with the next one last. First comes how far they
    /// are from the middle.
    columns: Vec<(f32, IVec2)>,
    /// Height of the ground in the middle.
    ground: f32,
    /// Every column that a tsunami can get to, and where each of them is in that list.
    reaches: Vec<Reach>,
    numbers: HashMap<IVec2, usize>,
    /// Seconds since the water last moved.
    waited: f32,}

pub struct Disasters {
    now: Option<(Sight, Work)>,
    /// Seconds until the next one that happens by itself.
    wait: f32,
    /// The same until there can be another tornado.
    tornado_wait: f32,
    /// What the player gets when asking for one.
    chosen: Kind,
    warning: Option<String>,
    blasts: Vec<Vec3>,
    random: u32,
}

impl Disasters {
    pub fn new(seed: u32) -> Self {
        let mut disasters = Self {
            now: None,
            wait: 0.0,
            tornado_wait: 60.0,
            chosen: Kind::Tornado,
            warning: None,
            blasts: Vec::new(),
            random: seed.wrapping_mul(37) | 1,
        };
        disasters.wait = disasters.between(QUIET_TIME.0, QUIET_TIME.1);
        disasters
    }

    pub fn sight(&self) -> Option<Sight> {
        self.now.as_ref().map(|(sight, _)| *sight)
    }

    /// Shows the same one as the host.
    pub fn follow(&mut self, sight: Option<Sight>) {
        match (&mut self.now, sight) {
            (_, None) => self.now = None,
            (Some((now, _)), Some(sight)) if now.kind == sight.kind && now.shape == sight.shape => {
                if (now.age - sight.age).abs() > 0.4 {
                    now.age = sight.age;
                }
            }
            (_, Some(sight)) => self.now = Some((sight, Work::new(false, HashSet::new()))),
        }
    }

    /// What it's called and where, for the world reader.
    pub fn danger(&self) -> Option<(&'static str, Vec2)> {
        self.sight().map(|sight| (sight.kind.name(), sight.center()))
    }

    /// Something that players should hear about, given only once.
    pub fn take_warning(&mut self) -> Option<String> {
        self.warning.take()
    }

    /// Where something has just come down, given only once.
    pub fn take_blasts(&mut self) -> Vec<Vec3> {
        std::mem::take(&mut self.blasts)
    }

    /// Picks another kind for the next time the player asks for one.
    pub fn choose_next(&mut self) -> String {
        self.chosen = self.chosen.next();
        format!("DISASTER: {} - PRESS K", self.chosen.name())
    }

    pub fn choose(&mut self, kind: Kind) {
        self.chosen = kind;
    }

    /// Starts the chosen disaster, or ends the one that's going on. Gives what to tell about it.
    pub fn unleash(&mut self, world: &mut World, viewer: Vec3, forward: Vec3) -> String {
        if let Some(sight) = self.sight() {
            self.stop(world);
            return format!("THE {} IS OVER", sight.kind.name());
        }
        let spot = Vec2::new(viewer.x, viewer.z);
        let ahead = Vec2::new(forward.x, forward.z).normalize_or(Vec2::X);
        let (start, heading) = match self.chosen {
            Kind::Tornado => {
                // It comes this way, and nearly hits.
                let start = spot + ahead * 105.0;
                (start, (spot + ahead.perp() * 9.0 - start).normalize())
            }
            Kind::Earthquake => (spot + ahead * 26.0, ahead.perp()),
            Kind::Meteor => (spot + ahead * 62.0, ahead.perp()),
            Kind::Tsunami => match find_sea(world, spot) {
                Some(sea) => wave_from(sea, spot),
                None => return "A TSUNAMI NEEDS THE SEA NEARBY".to_string(),
            },
        };
        self.begin(world, self.chosen, start, heading, false);
        self.describe(spot)
    }

    /// Ends whatever is going on, and lets its water go.
    pub fn stop(&mut self, world: &mut World) {
        if let Some((_, mut work)) = self.now.take() {
            for reach in &mut work.reaches {
                self.set_level(world, reach, reach.usual);
            }
        }
    }

    fn describe(&self, spot: Vec2) -> String {
        let Some(sight) = self.sight() else {
            return String::new();
        };
        let away = sight.start - spot;
        let (name, distance) = (sight.kind.name(), away.length());
        match sight.kind {
            Kind::Tsunami => "TSUNAMI WARNING - GET TO HIGH GROUND".to_string(),
            _ => format!("{name} {distance:.0} BLOCKS {}", air::compass(away)),
        }
    }

    fn begin(&mut self, world: &World, kind: Kind, start: Vec2, heading: Vec2, is_wild: bool) {
        let shape = (self.roll() * u32::MAX as f32) as u32;
        let sight = Sight { kind, age: 0.0, start, heading, shape };
        let built = if is_wild { world.built_columns() } else { HashSet::new() };
        let mut work = Work::new(is_wild, built);
        if kind == Kind::Earthquake {
            let reach = (CRACK_LENGTH / 2.0 + CRACK_WIDTH) as i32;
            work.columns = around(start, reach)
                .filter(|&column| sight.crack(middle(column)) > 1.0)
                .map(|column| (sight.split(middle(column)).0.abs(), column))
                .collect();
        }
        if kind == Kind::Meteor {
            let reach = CRATER_RADIUS + RIM;
            work.columns = around(start, reach as i32 + 1)
                .map(|column| (middle(column).distance(start), column))
                .filter(|&(distance, _)| distance < reach)
                .collect();
        }
        if kind == Kind::Tsunami {
            let middle_of_it = start + heading * WAVE_REACH / 2.0;
            let reach = (WAVE_REACH / 2.0).hypot(WAVE_WIDTH / 2.0) as i32 + 1;
            work.columns = around(middle_of_it, reach)
                .map(|column| (sight.split(middle(column)), column))
                .filter(|((along, across), _)| {
                    (0.0..WAVE_REACH).contains(along) && across.abs() < WAVE_WIDTH / 2.0
                })
                .map(|((along, _), column)| (along, column))
                .collect();
        }
        // The furthest first, because they're taken from the end.
        work.columns.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.now = Some((sight, work));
        self.wait = self.between(QUIET_TIME.0, QUIET_TIME.1);
    }

    /// Lets a thunderstorm that spins reach down to the ground.
    fn begin_tornado(&mut self, world: &World, viewer: Vec3) {
        let away = self.somewhere(WILD_DISTANCE.0, WILD_DISTANCE.1);
        let aside = away.perp().normalize_or(Vec2::X);
        let heading = (aside * 45.0 - away).normalize_or(Vec2::X);
        self.tornado_wait = TORNADO_REST;
        self.begin_nearby(world, Kind::Tornado, viewer, away, heading);
    }

    fn begin_nearby(&mut self, world: &World, kind: Kind, viewer: Vec3, away: Vec2, heading: Vec2) {
        let spot = Vec2::new(viewer.x, viewer.z);
        self.begin(world, kind, spot + away, heading, true);
        self.warning = Some(self.describe(spot));
    }

    /// Lets a fault slip that's under enough stress, or a meteor come down, unless that would
    /// hit a home.
    fn begin_wild(&mut self, world: &World, viewer: Vec3) {
        self.wait = self.between(QUIET_TIME.0, QUIET_TIME.1);
        let spot = Vec2::new(viewer.x, viewer.z);
        if self.roll() < 0.25 {
            let away = self.somewhere(WILD_DISTANCE.0, WILD_DISTANCE.1);
            let reach = CRATER_RADIUS * 3.0;
            let hits = |&column: &IVec2| middle(column).distance(spot + away) < reach;
            if !world.built_columns().iter().any(hits) {
                self.begin_nearby(world, Kind::Meteor, viewer, away, away.perp().normalize_or(Vec2::X));
            }
            return;
        }
        if let Some((away, heading, strain)) = self.find_fault(world, spot)
            && self.roll() < strain / SURE_STRAIN
        {
            self.begin_nearby(world, Kind::Earthquake, viewer, away, heading);
        }
    }

    /// The spot nearby where plates grind past each other the most, which way their border
    /// runs there, and how fast they move.
    fn find_fault(&mut self, world: &World, spot: Vec2) -> Option<(Vec2, Vec2, f32)> {
        let spots: Vec<Vec2> = (0..24).map(|_| self.somewhere(60.0, WILD_DISTANCE.1)).collect();
        let strain = |away: Vec2| world.strain(spot + away);
        let (away, most) = spots
            .into_iter()
            .map(|away| (away, strain(away)))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        // Along the border it stays the same, and across it, it drops.
        let along = |direction: Vec2| strain(away + direction * 70.0) + strain(away - direction * 70.0);
        let heading = (0..8)
            .map(|i| Vec2::from_angle(i as f32 * std::f32::consts::PI / 8.0))
            .max_by(|a, b| along(*a).total_cmp(&along(*b)))?;
        Some((away, heading, most))
    }

    fn somewhere(&mut self, nearest: f32, furthest: f32) -> Vec2 {
        Vec2::from_angle(self.between(0.0, std::f32::consts::TAU)) * self.between(nearest, furthest)
    }

    /// Moves everything on. Only whoever `leads` changes the land.
    pub fn update(&mut self, world: &mut World, viewer: Vec3, weather: &Conditions, leads: bool, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        if !leads {
            if let Some((sight, _)) = &mut self.now {
                sight.age += dt;
            }
            return;
        }
        self.strip_trees(world, viewer, weather, dt);
        let Some((mut sight, mut work)) = self.now.take() else {
            self.wait -= dt;
            self.tornado_wait -= dt;
            let chance = smoothstep(SPIN_FROM, 1.0, weather.spin) * weather.precipitation * TORNADO_CHANCE;
            if self.tornado_wait <= 0.0 && self.roll() < chance * dt {
                self.begin_tornado(world, viewer);
            } else if self.wait <= 0.0 {
                self.begin_wild(world, viewer);
            }
            return;
        };
        let had_landed = sight.has_landed();
        sight.age += dt;
        match sight.kind {
            Kind::Tornado => self.grab(world, &sight, &work, dt),
            Kind::Earthquake => {
                self.split_ground(world, &sight, &mut work);
                self.slide(world, &sight, &work, dt);
            }
            Kind::Tsunami => self.roll_on(world, &sight, &mut work, dt),
            Kind::Meteor if sight.age >= FALL_TIME => {
                let spot = sight.start.floor().as_ivec2();
                if had_landed == 0.0 {
                    let ground = ground(world, spot).unwrap_or_else(|| world.surface(spot.x, spot.y));
                    work.ground = ground as f32;
                    let top = ground.max(SEA_LEVEL) as f32 + 1.0;
                    self.blasts.push(Vec3::new(sight.start.x, top, sight.start.y));
                }
                self.dig_crater(world, &sight, &mut work, dt);
            }
            Kind::Meteor => {}
        }
        if sight.age < sight.life() {
            self.now = Some((sight, work));
            return;
        }
        self.now = Some((sight, work));
        self.stop(world);
        // Out at sea, it pushes up a wave.
        let spot = Vec2::new(viewer.x, viewer.z);
        let (x, z) = (sight.start.x as i32, sight.start.y as i32);
        let shakes_sea = matches!(sight.kind, Kind::Earthquake | Kind::Meteor)
            && world.surface(x, z) < SEA_LEVEL - 5;
        if shakes_sea && let Some(sea) = find_sea(world, spot) {
            let (start, heading) = wave_from(sea, spot);
            self.begin(world, Kind::Tsunami, start, heading, true);
            self.warning = Some(self.describe(spot));
        }
    }

    /// Lets a hurricane tear at the trees around someone. Leaves that a player put up stay.
    fn strip_trees(&mut self, world: &mut World, viewer: Vec3, weather: &Conditions, dt: f32) {
        if weather.menace < STRIPS_FROM {
            return;
        }
        for _ in 0..self.count(STRIPS_PER_SECOND * weather.menace * dt) {
            let column = self.near(Vec2::new(viewer.x, viewer.z), 55.0);
            let Some(top) = top(world, column) else {
                continue;
            };
            if world.solid_block(top).is_some_and(Block::is_leaves) && !world.is_changed(top) {
                world.tear(top);
            }
        }
    }

    fn grab(&mut self, world: &mut World, sight: &Sight, work: &Work, dt: f32) {
        for _ in 0..self.count(GRABS_PER_SECOND * sight.strength() * dt) {
            let column = self.near(sight.center(), TORNADO_RADIUS);
            if work.built.contains(&column) {
                continue;
            }
            for _ in 0..5 {
                let Some(top) = top(world, column) else {
                    break;
                };
                let Some(block) = world.solid_block(top) else {
                    break;
                };
                let chance = match block {
                    _ if block.is_leaves() => 1.0,
                    Block::Wood | Block::Cactus => 0.6,
                    _ if block.is_loose() => 0.18,
                    // Whatever someone built out of something stronger holds out for longer.
                    _ if world.is_changed(top) => 0.25,
                    _ => 0.0,
                };
                if self.roll() >= chance || world.tear(top).is_none() {
                    break;
                }
            }
        }
    }

    fn split_ground(&mut self, world: &mut World, sight: &Sight, work: &mut Work) {
        while let Some(&(along, column)) = work.columns.last()
            && along <= sight.opened()
            && sight.age > CRACK_BEGINS
        {
            work.columns.pop();
            let (Some(top), Some(ground)) = (top(world, column), ground(world, column)) else {
                continue;
            };
            if work.built.contains(&column) {
                continue;
            }
            let bottom = (ground - sight.crack(middle(column)) as i32).max(3);
            for y in (bottom..=top.y).rev() {
                world.tear(top.with_y(y));
            }
        }
    }

    /// Lets loose ground slide down whatever slope it's on.
    fn slide(&mut self, world: &mut World, sight: &Sight, work: &Work, dt: f32) {
        for _ in 0..self.count(SLIDES_PER_SECOND * sight.strength() * dt) {
            let column = self.near(sight.start, SLIDE_REACH);
            let Some(from) = top(world, column) else {
                continue;
            };
            let Some(block) = world.solid_block(from) else {
                continue;
            };
            let sides = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];
            let lowest = sides
                .into_iter()
                .filter(|&side| !work.built.contains(&(column + side)))
                .filter_map(|side| top(world, column + side))
                .min_by_key(|top| top.y);
            if work.built.contains(&column) {
                continue;
            }
            if block.is_leaves() && self.roll() < 0.3 {
                world.tear(from);
            } else if block.is_loose()
                && let Some(to) = lowest.filter(|to| to.y <= from.y - 2)
                && let Some(block) = world.tear(from)
            {
                world.place_at(to + IVec3::Y, block, |_| false);
            }
        }
    }

    fn dig_crater(&mut self, world: &mut World, sight: &Sight, work: &mut Work, dt: f32) {
        if work.columns.is_empty() {
            return;
        }
        for _ in 0..self.count(DIGGING * dt) {
            let Some((distance, column)) = work.columns.pop() else {
                break;
            };
            if work.built.contains(&column) {
                continue;
            }
            let (Some(top), Some(ground)) = (top(world, column), ground(world, column)) else {
                continue;
            };
            let at = |y: i32| IVec3::new(column.x, y, column.y);
            if distance >= CRATER_RADIUS {
                // What came out of the hole lies around it in a ring.
                for y in (ground + 1..=top.y).rev() {
                    world.tear(at(y));
                }
                let height = 2.6 * (1.0 - (distance - CRATER_RADIUS) / RIM) + self.between(-0.4, 0.6);
                let heap = world.solid_block(at(ground)).unwrap_or(Block::Dirt);
                for y in 1..=height.round() as i32 {
                    world.place_at(at(ground + y), heap, |_| false);
                }
                continue;
            }
            let share = (distance / CRATER_RADIUS).powi(2);
            let level = work.ground + (ground as f32 - work.ground) * share;
            let floor = ((level - CRATER_DEPTH * (1.0 - share)).round() as i32).max(3);
            for y in (floor + 1..=top.y).rev() {
                world.tear(at(y));
            }
            // Most meteorites that make it down are made of iron. The rock around it melts to glass.
            let lining = match distance {
                ..2.2 => Block::IronOre,
                ..7.0 if self.roll() < 0.4 => Block::Obsidian,
                _ => continue,
            };
            if world.tear(at(floor)).is_some() {
                world.place_at(at(floor), lining, |_| false);
            }
        }
        if !work.columns.is_empty() || work.is_wild {
            return;
        }
        for _ in 0..6 {
            let column = self.near(sight.start, 5.5);
            if let Some(top) = top(world, column) {
                world.land_lava(top.as_vec3() + Vec3::new(0.5, 1.5, 0.5), 40, 1150.0);
            }
        }
        for _ in 0..45 {
            let column = self.near(sight.start, CRATER_RADIUS * 2.0);
            if let Some(top) = top(world, column) {
                world.kindle(top);
            }
        }
    }

    /// Moves the water of a tsunami.
    fn roll_on(&mut self, world: &mut World, sight: &Sight, work: &mut Work, dt: f32) {
        // Looking up every column at once would take too long.
        for _ in 0..self.count(SURVEYING * dt) {
            let Some((_, column)) = work.columns.pop() else {
                break;
            };
            if let Some(reach) = survey(world, column, work.built.contains(&column)) {
                work.numbers.insert(column, work.reaches.len());
                work.reaches.push(reach);
            }
        }
        work.waited += dt;
        if work.waited < WAVE_STEP {
            return;
        }
        work.waited = 0.0;
        // They're in order of how far away they are, so the water can get from each to the next.
        for i in 0..work.reaches.len() {
            let reach = &work.reaches[i];
            let rise = sight.rise(middle(reach.column));
            let steps = (rise * (CAPACITY / LEVEL_STEP) as f32).round() as i32;
            let floor = reach.base * CAPACITY;
            let level = match steps {
                ..=0 if !reach.is_sea() => floor,
                _ => (SEA_AMOUNT + steps * LEVEL_STEP).max(floor),
            };
            if level == reach.level {
                continue;
            }
            // Hollows behind a ridge stay dry until the water gets over it.
            if !reach.is_sea() && !reach.is_wet() {
                let sides = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];
                let gets_in = sides.into_iter().any(|side| {
                    let number = work.numbers.get(&(reach.column + side));
                    number.is_some_and(|&number| {
                        let next = &work.reaches[number];
                        next.is_wet() && next.level > floor
                    })
                });
                if !gets_in {
                    continue;
                }
            }
            self.set_level(world, &mut work.reaches[i], level);
        }
    }

    /// Changes how high the water stands in a column, knocking over trees on the way up.
    fn set_level(&mut self, world: &mut World, reach: &mut Reach, level: i32) {
        let old = std::mem::replace(&mut reach.level, level);
        if old == level {
            return;
        }
        let floor = reach.base * CAPACITY;
        for y in old.min(level) / CAPACITY..=(old.max(level) - 1) / CAPACITY {
            let pos = IVec3::new(reach.column.x, y, reach.column.y);
            if level > old
                && !reach.is_spared
                && let Some(block) = world.solid_block(pos)
            {
                let is_weak = match block {
                    _ if block.is_leaves() => true,
                    Block::Wood => self.roll() < 0.25,
                    _ => block.is_solid() && world.is_changed(pos) && self.roll() < 0.12,
                };
                if is_weak {
                    world.tear(pos);
                }
            }
            if level == floor && y == reach.base && !reach.is_sea() && !reach.is_spared && self.roll() < 0.35 {
                // Puddles stay behind for a while.
                world.release_water(pos, 10);
            } else {
                world.hold_water(pos, (level - y * CAPACITY).clamp(0, CAPACITY));
            }
        }
    }
    /// How hard the ground shakes somewhere, from 0 to 1.
    pub fn shake(&self, point: Vec3) -> f32 {
        self.sight().map_or(0.0, |sight| {
            let distance = sight.center().distance(Vec2::new(point.x, point.z));
            let (most, reach) = match sight.kind {
                Kind::Tornado => (0.2, 70.0),
                Kind::Earthquake => (1.0, 420.0),
                Kind::Tsunami => (0.3, 260.0),
                Kind::Meteor => (1.0, 420.0),
            };
            most * sight.strength() * (1.0 - distance / reach).max(0.0)
        })
    }

    /// How loud the wind and the water of it are somewhere, from 0 to 1.
    pub fn roar(&self, point: Vec3) -> (f32, f32) {
        let Some(sight) = self.sight() else {
            return (0.0, 0.0);
        };
        let distance = sight.center().distance(Vec2::new(point.x, point.z));
        let near = |reach: f32| sight.strength() * (1.0 - distance / reach).clamp(0.0, 1.0);
        match sight.kind {
            Kind::Tornado => (near(190.0), 0.0),
            Kind::Tsunami => (near(120.0) * 0.4, near(170.0)),
            _ => (0.0, 0.0),
        }
    }

    /// Which way it is from a point, along the ground.
    pub fn way(&self, point: Vec3) -> Vec3 {
        self.sight().map_or(Vec3::ZERO, |sight| {
            let away = sight.center() - Vec2::new(point.x, point.z);
            Vec3::new(away.x, 0.0, away.y)
        })
    }

    /// How dark it makes the sky somewhere, from 0 to 1.
    pub fn gloom(&self, point: Vec3) -> f32 {
        let tornado = self.sight().filter(|sight| sight.kind == Kind::Tornado);
        tornado.map_or(0.0, |sight| {
            let distance = sight.center().distance(Vec2::new(point.x, point.z));
            0.65 * sight.strength() * (1.0 - smoothstep(80.0, 340.0, distance))
        })
    }

    /// Adds what the graphics card needs to know to show it, and the dark sky that comes with it.
    pub fn dress(&self, world: &World, camera: Vec3, weather: &mut Conditions) {
        let gloom = self.gloom(camera);
        weather.menace = weather.menace.max(gloom);
        weather.cloudiness = weather.cloudiness.max(gloom * 1.45);
        let Some(sight) = self.sight() else {
            return;
        };
        match sight.kind {
            Kind::Tornado => {
                let (foot, is_at_sea) = foothold(world, sight.center());
                let rope = smoothstep(TORNADO_TIME - ROPE_TIME, TORNADO_TIME, sight.age);
                let sea = if is_at_sea { 1.0 } else { 0.0 };
                // Thins out before it lets go of the ground.
                let strength = sight.strength().powf(0.7);
                weather.tornado = foot.extend(strength);
                weather.tornado_look = Vec4::new(sight.age, sight.shape as f32 % 6.28, rope, sea);
            }
            Kind::Tsunami => {
                let shore = WAVE_RUNUP;
                let churning = 1.0 - smoothstep(sight.life() - 14.0, sight.life(), sight.age);
                let (start, heading) = (sight.start, sight.heading);
                weather.surge = Vec4::new(start.x, start.y, heading.x, heading.y);
                weather.surge_look = Vec4::new(sight.front(), WAVE_WIDTH / 2.0, shore, churning);
            }
            _ => {}
        }
    }

    /// Where animals should be running from, and from how far away.
    pub fn scare(&self) -> Option<(Vec2, f32)> {
        let sight = self.sight()?;
        match sight.kind {
            Kind::Tornado => Some((sight.center(), 40.0)),
            Kind::Tsunami => Some((sight.center(), 45.0)),
            Kind::Earthquake => Some((sight.start, 60.0)),
            Kind::Meteor => None,
        }
    }

    /// How hard it drags someone along who isn't flying, in blocks per second squared.
    pub fn push(&self, feet: Vec3, ground: f32) -> Vec3 {
        let Some(sight) = self.sight() else {
            return Vec3::ZERO;
        };
        let spot = Vec2::new(feet.x, feet.z);
        match sight.kind {
            Kind::Tornado => {
                let away = sight.center() - spot;
                let distance = away.length().max(0.5);
                let near = 1.0 - smoothstep(TORNADO_RADIUS, TORNADO_PULL, distance);
                let inward = away / distance;
                let sideways = (inward * 42.0 + inward.perp() * 75.0) * near;
                // Inside, it lifts people off their feet, but not all the way to the clouds.
                let inside = 1.0 - smoothstep(TORNADO_RADIUS, TORNADO_RADIUS * 1.6, distance);
                let up = 46.0 * inside * (1.0 - smoothstep(22.0, 42.0, feet.y - ground));
                Vec3::new(sideways.x, up, sideways.y) * sight.strength()
            }
            Kind::Tsunami => {
                let rise = sight.rise(spot);
                let behind = sight.front() - sight.split(spot).0;
                if rise < 0.3 || behind < 0.0 || feet.y > SEA_LEVEL as f32 + LAKE_LEVEL + rise {
                    return Vec3::ZERO;
                }
                // It sweeps people inland first, and then back out.
                let pull = if behind / WAVE_SPEED < WAVE_TURNS { 46.0 } else { -20.0 };
                Vec3::new(sight.heading.x, 0.15, sight.heading.y) * pull
            }            _ => Vec3::ZERO,
        }
    }

    /// Triangles for everything in the air, with the furthest first.
    pub fn particles(&self, world: &World, camera: &Camera) -> Vec<ParticleVertex> {
        let mut vertices = Vec::new();
        let Some(sight) = self.sight() else {
            return vertices;
        };
        let center = sight.center();
        let height = world.surface(center.x.floor() as i32, center.y.floor() as i32).max(SEA_LEVEL);
        let foot = Vec3::new(center.x, height as f32 + 1.0, center.y);
        let mut puffs = Vec::new();
        match sight.kind {
            Kind::Tornado => {
                let (foot, _) = foothold(world, center);
                add_debris(&sight, foot, camera, &mut vertices);
            }            Kind::Earthquake => add_dust(&sight, world, &mut puffs),
            Kind::Tsunami => add_foam(&sight, world, &mut puffs),
            Kind::Meteor => add_meteor(&sight, foot, camera, &mut puffs, &mut vertices),
        }
        puffs.sort_by(|a, b| {
            let away = |puff: &Puff| puff.position.distance_squared(camera.position);
            away(b).total_cmp(&away(a))
        });
        // Scraps and sparks go on top.
        let scraps = std::mem::take(&mut vertices);
        for puff in puffs {
            let distance = puff.position.distance(camera.position);
            let alpha = puff.alpha * smoothstep(puff.size * 0.4, puff.size * 1.5, distance);
            if alpha > 0.004 {
                add_puff(&mut vertices, camera, puff.position, puff.size, puff.color, alpha, puff.glow);
            }
        }
        vertices.extend(scraps);
        vertices
    }

    /// A column within some distance of a spot.
    fn near(&mut self, spot: Vec2, reach: f32) -> IVec2 {
        let distance = reach * self.roll().sqrt();
        let direction = Vec2::from_angle(self.between(0.0, std::f32::consts::TAU));
        (spot + direction * distance).floor().as_ivec2()
    }

    /// A random number from 0 to 1.
    fn roll(&mut self) -> f32 {
        next_random(&mut self.random)
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.roll()
    }

    /// How many of something happen, if this is the average.
    fn count(&mut self, average: f32) -> u32 {
        (average + self.roll()).floor() as u32
    }
}

impl Work {
    fn new(is_wild: bool, built: HashSet<IVec2>) -> Self {
        Self {
            is_wild,
            built,
            columns: Vec::new(),
            ground: 0.0,
            reaches: Vec::new(),
            numbers: HashMap::new(),
            waited: 0.0,
        }
    }
}

/// Something soft in the air.
struct Puff {
    position: Vec3,
    size: f32,
    color: Vec3,
    alpha: f32,
    glow: f32,
}

/// A fixed random number from 0 to 1 for the details of a disaster.
fn noise(shape: u32, i: i32, which: i32) -> f32 {
    let mut state = shape
        ^ (i as u32).wrapping_mul(0x9E37_79B1)
        ^ (which as u32).wrapping_add(1).wrapping_mul(0x85EB_CA6B);
    state = (state ^ state >> 15).wrapping_mul(0x2C1B_3C6D);
    state = (state ^ state >> 12).wrapping_mul(0x297A_2D39);
    (state ^ state >> 15) as f32 / u32::MAX as f32
}

/// Where a tornado touches down, which is the average height around there so that it glides over
/// steps in the ground, and whether that's at sea.
fn foothold(world: &World, center: Vec2) -> (Vec3, bool) {
    let heights = (0..12).map(|i| {
        let away = Vec2::from_angle(i as f32 * 2.4) * (i as f32 + 0.5).sqrt() * 2.2;
        let spot = (center + away).floor().as_ivec2();
        world.surface(spot.x, spot.y)
    });
    let heights: Vec<i32> = heights.collect();
    let height = heights.iter().map(|&height| height.max(SEA_LEVEL) as f32).sum::<f32>() / 12.0;
    let is_at_sea = heights.iter().filter(|&&height| height < SEA_LEVEL).count() > 6;
    (Vec3::new(center.x, height + 1.0, center.y), is_at_sea)
}

/// Leaves, twigs and clods that go round and round in a tornado.
fn add_debris(sight: &Sight, foot: Vec3, camera: &Camera, scraps: &mut Vec<ParticleVertex>) {
    let (time, strength) = (sight.age, sight.strength());
    let random = |i: i32, which: i32| noise(sight.shape, i, which);
    let touching = smoothstep(0.55, 0.9, strength);
    if touching <= 0.0 {
        return;
    }
    for i in 0..420 {
        let age = (random(i, 9) + time * (0.1 + 0.12 * random(i, 10))).fract();
        // Most of it never gets far off the ground.
        let height = age * 5.0 + 34.0 * age * random(i, 17).powi(3);
        let radius = 3.0 + 13.0 * random(i, 11).sqrt() + 5.0 * age;
        // What's further out goes round more slowly.
        let speed = 26.0 / (radius + 3.0) + random(i, 13);
        let angle = std::f32::consts::TAU * random(i, 12) - time * speed;
        let position = foot + Vec3::new(angle.cos() * radius, height, angle.sin() * radius);
        let size = 0.06 + 0.22 * random(i, 14).powi(3);
        let tumble = time * (3.0 + 5.0 * random(i, 15)) + i as f32;
        let along = Vec3::new(tumble.cos(), (tumble * 1.3).sin(), tumble.sin()).normalize_or(Vec3::X);
        let across = along.cross(Vec3::new(0.3, 0.5, (tumble * 0.7).sin())).normalize_or(Vec3::Y);
        let color = match random(i, 16) {
            ..0.4 => Vec3::new(0.09, 0.16, 0.05),
            ..0.75 => Vec3::new(0.16, 0.11, 0.07),
            _ => Vec3::new(0.22, 0.18, 0.13),
        };
        let fade = smoothstep(0.0, 0.05, age) * (1.0 - smoothstep(0.8, 1.0, age)) * touching;
        let fade = fade * smoothstep(0.8, 2.5, position.distance(camera.position));
        // Long and thin, like twigs, or broad, like leaves.
        let breadth = 0.25 + 0.6 * random(i, 18);
        add_scrap(scraps, position, along * size * 1.4, across * size * breadth, color, fade);
    }
}
/// Dust that comes out of the ground where it splits.
fn add_dust(sight: &Sight, world: &World, puffs: &mut Vec<Puff>) {
    if sight.age < CRACK_BEGINS {
        return;
    }
    let end = 1.0 - smoothstep(QUAKE_TIME - 8.0, QUAKE_TIME, sight.age);
    for i in 0..130 {
        let random = |which: i32| noise(sight.shape, i, which);
        let turn = random(0) + sight.age * 0.3;
        let age = turn.fract();
        // Every time it starts over, it does so somewhere else.
        let place = noise(sight.shape, i, 100 + turn as i32) * 2.0 - 1.0;
        let along = place * sight.opened();
        let spot = sight.start + sight.heading * along + sight.heading.perp() * sight.bend(along);
        let ground = world.surface(spot.x.floor() as i32, spot.y.floor() as i32) as f32;
        puffs.push(Puff {
            position: Vec3::new(spot.x, ground - 1.0 + 9.0 * age, spot.y),
            size: 1.6 + 4.5 * age,
            color: Vec3::new(0.42, 0.36, 0.29),
            alpha: 0.4 * smoothstep(0.0, 0.2, age) * (1.0 - age) * end,
            glow: 0.0,
        });
    }
}

/// Spray that flies up along the front of a tsunami.
fn add_foam(sight: &Sight, world: &World, puffs: &mut Vec<Puff>) {
    if sight.front() < 0.0 || sight.front() > WAVE_REACH + 10.0 {
        return;
    }
    for i in 0..520 {
        let random = |which: i32| noise(sight.shape, i, which);
        let turn = random(0) + sight.age * (0.8 + 0.7 * random(1));
        let age = turn.fract();
        let place = noise(sight.shape, i, 100 + turn as i32);
        let across = (place - 0.5) * WAVE_WIDTH * 0.9;
        let behind = 1.0 + 13.0 * noise(sight.shape, i, 300 + turn as i32).powi(2) + 2.0 * age;
        let along = sight.front() - behind;
        let spot = sight.start + sight.heading.perp() * across + sight.heading * along;
        let level = SEA_LEVEL as f32 + LAKE_LEVEL + sight.rise(spot);
        // Only where there's really water, and not where hills stick out of it.
        let roof = world.roof(spot.x.floor() as i32, spot.y.floor() as i32);
        if roof.is_none_or(|roof| (roof as f32 - level - 0.5).abs() > 1.2) {
            continue;
        }
        puffs.push(Puff {
            position: Vec3::new(spot.x, level + 0.1 + 3.4 * age * (1.1 - age) * random(4), spot.y),
            size: 0.3 + 1.3 * age * (0.4 + random(5)),
            color: Vec3::new(0.72, 0.72, 0.68),
            alpha: 0.42 * smoothstep(0.0, 0.12, age) * (1.0 - age),
            glow: 0.0,
        });
    }
}
fn add_meteor(
    sight: &Sight,
    foot: Vec3,
    camera: &Camera,
    puffs: &mut Vec<Puff>,
    sparks: &mut Vec<ParticleVertex>,
) {
    let random = |i: i32, which: i32| noise(sight.shape, i, which);
    let from = Vec3::new(-sight.heading.x * FALLS_FROM.0, FALLS_FROM.1, -sight.heading.y * FALLS_FROM.0);
    let path = |age: f32| foot + from * (1.0 - age / FALL_TIME);
    // The trail hangs in the sky for a while after it has come down.
    for i in 0..150 {
        let passed = i as f32 / 150.0 * FALL_TIME;
        let since = sight.age - passed;
        if since < 0.0 {
            break;
        }
        let heat = (1.0 - since / 0.9).max(0.0);
        let jitter = Vec3::new(random(i, 0), random(i, 1), random(i, 2)) - 0.5;
        puffs.push(Puff {
            position: path(passed) + jitter * (1.5 + since * 1.4),
            size: 2.6 + 1.1 * since.min(9.0),
            color: Vec3::splat(0.2).lerp(FIRE, heat),
            alpha: 0.6 * (1.0 - smoothstep(1.0, 12.0, since)),
            glow: heat * 0.6,
        });
    }
    if sight.age < FALL_TIME {
        let position = path(sight.age);
        for (size, color, alpha) in [
            (9.0, FIRE, 0.35),
            (4.6, FIRE, 0.9),
            (2.6, Vec3::new(1.0, 0.75, 0.4), 1.0),
        ] {
            puffs.push(Puff { position, size, color, alpha, glow: 1.0 });
        }
        return;
    }

    let since = sight.age - FALL_TIME;
    // A ring of dust that races outwards.
    for i in 0..120 {
        let angle = i as f32 * 2.4;
        let radius = 52.0 * (1.0 - (-since * 1.3).exp()) * (0.8 + 0.3 * random(i, 3));
        puffs.push(Puff {
            position: foot + Vec3::new(angle.cos() * radius, 1.0 + 3.5 * random(i, 4), angle.sin() * radius),
            size: 3.0 + 3.0 * since.min(3.0),
            color: Vec3::new(0.42, 0.35, 0.27),
            alpha: 0.5 * (1.0 - smoothstep(0.8, 5.0, since)),
            glow: 0.0,
        });
    }
    // Then smoke billows out of the crater.
    for i in 0..170 {
        let age = since - 9.0 * random(i, 5).powi(2);
        if !(0.0..15.0).contains(&age) {
            continue;
        }
        let angle = std::f32::consts::TAU * random(i, 6);
        let radius = 9.0 * random(i, 7).sqrt() + age * 1.1;
        let height = 34.0 * (1.0 - (-age * 0.25).exp()) * (0.4 + 0.9 * random(i, 8));
        let heat = (1.0 - age / 1.6).max(0.0) * (1.0 - since / 5.0).max(0.0);
        puffs.push(Puff {
            position: foot + Vec3::new(angle.cos() * radius, height, angle.sin() * radius),
            size: 3.0 + 0.9 * age,
            color: Vec3::splat(0.11 + 0.012 * age).lerp(FIRE, heat),
            alpha: 0.6 * smoothstep(0.0, 0.3, age) * (1.0 - smoothstep(6.0, 15.0, age)),
            glow: heat * 0.5,
        });
    }
    // Red-hot rock that flies in all directions.
    for i in 0..180 {
        let angle = std::f32::consts::TAU * random(i, 9);
        let speed = 7.0 + 21.0 * random(i, 10);
        let up = 13.0 + 24.0 * random(i, 11);
        let velocity = Vec3::new(angle.cos() * speed, up - 14.0 * since, angle.sin() * speed);
        let height = (up - 7.0 * since) * since;
        if height < -6.0 {
            continue;
        }
        let position = foot + Vec3::new(velocity.x * since, height, velocity.z * since);
        let color = FIRE.lerp(Vec3::new(0.35, 0.04, 0.01), smoothstep(0.5, 4.0, since));
        let alpha = 1.0 - smoothstep(3.0, 5.5, since);
        add_streak(sparks, camera, position, velocity * 0.04, 0.14 + 0.3 * random(i, 12), color, alpha);
    }
}

/// Every column in a square around a spot.
fn around(spot: Vec2, reach: i32) -> impl Iterator<Item = IVec2> {
    let center = spot.floor().as_ivec2();
    (-reach..=reach).flat_map(move |z| (-reach..=reach).map(move |x| center + IVec2::new(x, z)))
}

fn middle(column: IVec2) -> Vec2 {
    column.as_vec2() + 0.5
}

/// The highest thing in a column, or nothing if it isn't loaded.
fn top(world: &World, column: IVec2) -> Option<IVec3> {
    world.roof(column.x, column.y).map(|roof| IVec3::new(column.x, roof - 1, column.y))
}

/// Height of the ground in a column, below any trees and water.
fn ground(world: &World, column: IVec2) -> Option<i32> {
    let top = top(world, column)?;
    (0..=top.y).rev().find(|&y| {
        let is_ground = |block: Block| {
            block.is_solid() && !block.is_leaves() && !matches!(block, Block::Wood | Block::Cactus)
        };
        world.solid_block(top.with_y(y)).is_some_and(is_ground)
    })
}

/// Looks up a column for a tsunami, or gives nothing if it isn't loaded.
fn survey(world: &World, column: IVec2, is_spared: bool) -> Option<Reach> {
    world.roof(column.x, column.y)?;
    let at = |y: i32| world.space(IVec3::new(column.x, y, column.y));
    let is_sea = at(SEA_LEVEL).is_some_and(|(block, _)| block == Block::Water);
    let is_open = |y: i32| {
        at(y).is_some_and(|(block, cells)| cells == 0 && (block == Block::Air || block.is_water()))
    };
    let mut base = world.surface(column.x, column.y).max(SEA_LEVEL) + 1;
    // The sea doesn't get lower than this, and what's below stays as it is.
    let lowest = SEA_LEVEL - DRAWBACK.ceil() as i32 - 1;
    while base > lowest && is_open(base - 1) {
        base -= 1;
    }
    let usual = if is_sea { SEA_AMOUNT } else { base * CAPACITY };
    Some(Reach { column, base, usual, level: usual, is_spared })
}
/// The closest spot with deep enough water for a big wave.
fn find_sea(world: &World, spot: Vec2) -> Option<Vec2> {
    (0..=SEA_REACH / 8).find_map(|ring| {
        (0..24).find_map(|i| {
            let direction = Vec2::from_angle(i as f32 / 24.0 * std::f32::consts::TAU);
            let place = spot + direction * (ring * 8) as f32;
            (world.surface(place.x as i32, place.y as i32) < SEA_LEVEL - 4).then_some(place)
        })
    })
}

/// Where a wave begins that goes past some spot at sea towards someone, and which way it goes.
fn wave_from(sea: Vec2, target: Vec2) -> (Vec2, Vec2) {
    let heading = (target - sea).normalize_or(Vec2::X);
    (sea - heading * WAVE_RUNUP, heading)
}

/// A spot in a wood with nothing but land around it, for tests.
#[cfg(test)]
pub fn inland(world: &World) -> Vec3 {
    let start = world.start();
    let heights = |spot: IVec2| -> Vec<i32> {
        let spots = (0..25).map(|i| spot + (IVec2::new(i % 5, i / 5) - 2) * 55);
        spots.map(|spot| world.surface(spot.x, spot.y)).collect()
    };
    let is_good = |&spot: &IVec2| {
        let (temperature, humidity) = world.climate(Vec3::new(spot.x as f32, 70.0, spot.y as f32));
        if world.surface(spot.x, spot.y) <= SEA_LEVEL + 3 || humidity < 0.5 || !(4.0..26.0).contains(&temperature) {
            return false;
        }
        let heights = heights(spot);
        let (low, high) = (heights.iter().min().unwrap(), heights.iter().max().unwrap());
        *low > SEA_LEVEL + 2 && high - low < 26
    };
    let spot = (1..90)
        .flat_map(|ring| (0..40).map(move |i| (ring, i as f32 / 40.0 * std::f32::consts::TAU)))
        .map(|(ring, angle)| (Vec2::new(start.x, start.z) + Vec2::from_angle(angle) * ring as f32 * 90.0).as_ivec2())
        .find(is_good)
        .expect("there's no wood on level land");
    IVec3::new(spot.x, world.surface(spot.x, spot.y) + 1, spot.y).as_vec3()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn load(world: &mut World, viewer: Vec3) {
        let mut last_change = Instant::now();
        let mut has_begun = false;
        while !has_begun || last_change.elapsed() < Duration::from_secs(1) {
            if !world.update(viewer, 0.0).is_empty() {
                has_begun = true;
                last_change = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Runs whatever is going on to its end. Tells the slowest step of it.
    fn run(disasters: &mut Disasters, world: &mut World, viewer: Vec3, mut look: impl FnMut(&World)) -> Duration {
        let mut slowest = Duration::ZERO;
        let kind = disasters.sight().unwrap().kind;
        while disasters.sight().is_some_and(|sight| sight.kind == kind) {
            let clock = Instant::now();
            disasters.update(world, viewer, &Conditions::default(), true, DT);
            world.update(viewer, DT);
            slowest = slowest.max(clock.elapsed());
            look(world);
        }
        slowest
    }

    fn removed(world: &World) -> usize {
        let changes = world.changes();
        let blocks = changes.edits.values().flat_map(|edits| edits.values());
        blocks.filter(|&&block| block == Block::Air).count()
    }

    fn water(world: &World) -> i32 {
        let changes = world.changes();
        let blocks = changes.edits.values().flat_map(|edits| edits.values());
        let amounts = blocks.map(|block| if let Block::Flow(amount) = block { *amount as i32 } else { 0 });
        amounts.sum::<i32>() / CAPACITY
    }

    #[test]
    fn disasters_change_the_land() {
        for kind in Kind::ALL {
            let mut world = World::new(crate::SEED);
            let viewer = if kind == Kind::Tsunami { world.start() } else { inland(&world) };
            load(&mut world, viewer);
            let mut disasters = Disasters::new(crate::SEED);
            disasters.chosen = kind;
            let message = disasters.unleash(&mut world, viewer, Vec3::X);
            let sight = disasters.sight().expect("it never began");
            let (mut most, mut drained, mut step) = (0, 0, 0);
            let slowest = run(&mut disasters, &mut world, viewer, |world| {
                step += 1;
                if step % 60 == 0 {
                    let (there, gone) = world.held_water();
                    (most, drained) = (most.max(there), drained.max(gone));
                }
            });
            let gone = removed(&world);
            println!("{message}: {gone} blocks gone, up to {most} of water and {drained} of sea gone, slowest step {slowest:?}");
            match kind {
                Kind::Tornado => assert!(gone > 600),
                Kind::Earthquake => {
                    assert!(gone > 3000);
                    let spot = (sight.start + sight.heading.perp() * sight.bend(0.0)).floor().as_ivec2();
                    let depth = world.surface(spot.x, spot.y) - ground(&world, spot).unwrap();
                    assert!(depth > 15, "only {depth} deep");
                }
                Kind::Meteor => {
                    assert!(gone > 1500 && disasters.take_blasts().len() == 1);
                }
                Kind::Tsunami => {
                    assert!(most > 1500 && drained > 1500);
                    // The sea is back where it was.
                    assert_eq!(world.held_water(), (0, 0));
                    let sea = sight.start.floor().as_ivec2();
                    assert_eq!(world.block(IVec3::new(sea.x, SEA_LEVEL, sea.y)), Some(Block::Water));
                    // It drains away again, instead of leaving the land flooded.
                    for _ in 0..90 * 10 {
                        world.update(viewer, 0.1);
                    }
                    let left = water(&world);
                    println!("{left} of that is still there after 90 seconds");
                    assert!(left < 300);
                    assert!(removed(&world) < 20_000, "air that it went through gets saved");
                }
            }
        }
    }

    #[test]
    fn wild_disasters_spare_buildings() {
        for kind in Kind::ALL {
            let mut world = World::new(crate::SEED);
            let viewer = if kind == Kind::Tsunami { world.start() } else { inland(&world) };
            load(&mut world, viewer);
            // A wooden hut, right in the way.
            let corner = viewer.as_ivec3() + IVec3::new(3, 0, 3);
            let parts: Vec<IVec3> = (0..5 * 5 * 4)
                .map(|i| corner + IVec3::new(i % 5, i / 25, i / 5 % 5))
                .filter(|&pos| world.place_at(pos, Block::Wood, |_| false))
                .collect();
            assert!(parts.len() > 40);
            let hut = middle(IVec2::new(corner.x + 2, corner.z + 2));
            let mut disasters = Disasters::new(crate::SEED);
            let (start, heading) = match kind {
                Kind::Tornado => (hut - Vec2::X * 60.0, Vec2::X),
                Kind::Tsunami => wave_from(find_sea(&world, hut).unwrap(), hut),
                _ => (hut, Vec2::X),
            };
            disasters.begin(&world, kind, start, heading, true);
            run(&mut disasters, &mut world, viewer, |_| {});
            let left = parts.iter().filter(|&&pos| world.block(pos) == Some(Block::Wood)).count();
            assert_eq!(left, parts.len(), "a {kind:?} broke it");
        }
    }

    #[test]
    fn faults_run_along_the_borders_of_plates() {
        let world = World::new(crate::SEED);
        let mut disasters = Disasters::new(crate::SEED);
        let mut strains: Vec<f32> = Vec::new();
        for i in 0..400 {
            let spot = (Vec2::new((i % 20) as f32, (i / 20) as f32) - 10.0) * 400.0;
            let Some((away, heading, strain)) = disasters.find_fault(&world, spot) else {
                continue;
            };
            strains.push(strain);
            if strain > SURE_STRAIN {
                let near = |direction: Vec2| {
                    world.strain(spot + away + direction * 70.0) + world.strain(spot + away - direction * 70.0)
                };
                assert!(near(heading) >= near(heading.perp()) - 0.001);
            }
        }
        let active = strains.iter().filter(|&&strain| strain > SURE_STRAIN).count();
        let quiet = strains.iter().filter(|&&strain| strain < 0.1).count();
        println!("{active} active and {quiet} quiet spots of {}", strains.len());
        assert!(active > 20 && quiet > 20);
    }

    #[test]
    fn they_happen_by_themselves_and_can_be_stopped() {
        let mut world = World::new(crate::SEED);
        let viewer = world.start();
        load(&mut world, viewer);
        let mut disasters = Disasters::new(crate::SEED);
        // Thunder alone isn't enough. It also has to spin.
        let still = Conditions { thunder: 1.0, precipitation: 1.0, ..Default::default() };
        let spinning = Conditions { spin: 1.0, ..still };
        disasters.tornado_wait = 0.0;
        for _ in 0..60 * 600 {
            disasters.update(&mut world, viewer, &still, true, DT);
        }
        assert!(disasters.sight().is_none());
        while disasters.sight().is_none() {
            disasters.update(&mut world, viewer, &spinning, true, DT);
        }
        assert_eq!(disasters.sight().unwrap().kind, Kind::Tornado);
        assert!(disasters.take_warning().unwrap().starts_with("TORNADO"));
        assert!(disasters.unleash(&mut world, viewer, Vec3::X).ends_with("IS OVER"));
        assert!(disasters.sight().is_none());

        // A guest sees the same, but leaves the land to the host.
        let sight = Sight { kind: Kind::Earthquake, age: 5.0, start: Vec2::ZERO, heading: Vec2::X, shape: 9 };
        disasters.follow(Some(sight));
        disasters.update(&mut world, viewer, &Conditions::default(), false, DT);
        assert!(disasters.sight().unwrap().age > 5.0 && disasters.shake(Vec3::ZERO) > 0.9);
        assert_eq!(removed(&world), 0);
        disasters.follow(None);
        assert!(disasters.danger().is_none());
    }
}
