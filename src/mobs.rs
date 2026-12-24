//! Animals: where they live, what they do all day, and what they look like. In survival, there are
//! also monsters, which come out in the dark and go after players.

use std::{collections::HashSet, f32::consts::TAU};

use glam::{IVec2, IVec3, Mat4, Vec2, Vec3};

use crate::{
    body::{Body, Glide},
    chunk::{Block, SIZE},
    creatures::{self, Form, Pose},
    evolution::{Gait, Gene, Genes, Life, Zone},
    techniques::Shove,
    geology::SEA_LEVEL,
    items::{self, Item},
    mesh::MeshData,
    noise::Noise,
    planet::Planet,
    shots,
    textures::Texture,
    world::{World, next_random},
};

/// Land this close gets its animals, in chunks. It only happens once for each chunk.
const SETTLE_RADIUS: i32 = 5;
/// Animals further away than this stand still and aren't drawn, in blocks.
const AWAKE_WITHIN: f32 = 120.0;
/// How quickly lifted creatures drift up, in blocks per second.
const DRIFT: f32 = 2.2;
/// How far they stray from where they belong.
const ROAM: f32 = 14.0;
const GRAVITY: f32 = 28.0;
/// Enough to get up one block.
const JUMP_SPEED: f32 = 8.6;
/// How fast hoppers take off, at ease and in a hurry, and how fast climbers go up walls.
const HOPS: (f32, f32) = (5.0, 8.4);
const CLIMB_SPEED: f32 = 3.2;
/// How far from home the ones that soar make their rounds, and how close someone can get to a
/// bird on the ground.
const ROUNDS: f32 = 17.0;
const SHY_WITHIN: f32 = 4.5;
/// The rest of a herd runs along when one of them is frightened, this far away.
const STAMPEDE: f32 = 14.0;
/// How long a fright lasts, in seconds.
const FRIGHT: f32 = 4.0;
/// Seconds between fresh looks at how much daylight reaches an animal.
const LIGHT_INTERVAL: f32 = 0.7;

/// Seconds between births near the players, how big the young are compared to grown ones, and
/// how long it takes them to grow up.
const BIRTH_INTERVAL: f32 = 75.0;
const NEWBORN: f32 = 0.4;
const GROWS_UP: f32 = 240.0;
/// Seconds that every bite of a mat brings the next birth closer.
const BITE_WORTH: f32 = 0.05;
/// Most of one kind around a place. With more than that, the one that suits it least dies first.
const MOST_IN_HERD: usize = 7;

/// Most monsters around one player, and how far away they appear, in blocks.
const MOST_MONSTERS: usize = 4;
const APPEARS: (f32, f32) = (22.0, 44.0);
/// Beyond this distance from everyone, they're gone.
const GONE_BEYOND: f32 = 90.0;
/// Seconds between attempts to have one appear.
const APPEAR_INTERVAL: f32 = 3.0;
/// Lamps and lava keep them from appearing this close, in blocks.
const LIT_WITHIN: i32 = 7;
/// How far they notice someone, and for how many seconds a wounded one notices from anywhere.
const NOTICES_WITHIN: f32 = 26.0;
const GRUDGE: f32 = 12.0;
/// Health they lose per second in daylight.
const SUNBURN: f32 = 14.0;
/// Seconds between blows, and between stones.
const BLOW_INTERVAL: f32 = 1.2;
const THROW_INTERVAL: f32 = 2.8;
/// Distances that a slinger likes to keep, in blocks, and the speed of its stones.
const KEEPS_AWAY: (f32, f32) = (7.0, 15.0);
const THROW_SPEED: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cow,
    Sheep,
    Hen,
    Fish,
    Bee,
    /// Drifts about in a tattered cloak, and only at home in the dark.
    Gloam,
    /// Throws stones.
    Slinger,
    /// Lives in caves, under a thick shell.
    Crawler,
    /// The rest have evolved. What they look like depends on their genes.
    Beast,
    Critter,
    Swimmer,
    Flier,
    Stalker,
    /// Throws stones as well.
    Spitter,
    /// The one that lives in caves.
    Lurker,
}

impl Kind {
    /// In the order of their numbers in saved worlds, so new ones go at the end.
    pub const ALL: [Kind; 15] = [
        Kind::Cow,
        Kind::Sheep,
        Kind::Hen,
        Kind::Fish,
        Kind::Bee,
        Kind::Gloam,
        Kind::Slinger,
        Kind::Crawler,
        Kind::Beast,
        Kind::Critter,
        Kind::Swimmer,
        Kind::Flier,
        Kind::Stalker,
        Kind::Spitter,
        Kind::Lurker,
    ];
    #[cfg(test)]
    pub const ANIMALS: [Kind; 5] = [Kind::Cow, Kind::Sheep, Kind::Hen, Kind::Fish, Kind::Bee];

    pub fn is_monster(self) -> bool {
        matches!(self, Kind::Gloam | Kind::Slinger | Kind::Crawler | Kind::Stalker | Kind::Spitter | Kind::Lurker)
    }

    pub fn has_evolved(self) -> bool {
        self as usize >= Kind::Beast as usize
    }

    pub fn swims(self) -> bool {
        matches!(self, Kind::Fish | Kind::Swimmer)
    }

    fn throws(self) -> bool {
        matches!(self, Kind::Slinger | Kind::Spitter)
    }

    /// How it makes a living.
    pub fn role(self) -> &'static str {
        match self {
            Kind::Beast => "GRAZER",
            Kind::Critter => "CRITTER",
            Kind::Swimmer | Kind::Fish => "SWIMMER",
            Kind::Flier | Kind::Bee => "FLIER",
            Kind::Stalker | Kind::Gloam => "HUNTER",
            Kind::Spitter | Kind::Slinger => "STONE THROWER",
            Kind::Lurker | Kind::Crawler => "CAVE DWELLER",
            _ => "ANIMAL",
        }
    }

    fn form(self, genes: Genes) -> Form {
        if self.has_evolved() {
            return creatures::form(self, genes);
        }
        let (half_width, height) = self.size();
        Form { half_width, height, speed: self.speed(), top_speed: self.speed() * if self == Kind::Fish { 3.0 } else { 3.2 }, health: self.health(), strength: self.strength() }
    }

    fn health(self) -> f32 {
        match self {
            Kind::Cow => 40.0,
            Kind::Sheep => 30.0,
            Kind::Hen => 12.0,
            Kind::Fish => 8.0,
            Kind::Bee => 6.0,
            Kind::Gloam => 50.0,
            Kind::Slinger => 36.0,
            Kind::Crawler => 64.0,
            _ => 20.0,
        }
    }

    /// Damage that a blow does, or a stone.
    pub fn strength(self) -> f32 {
        match self {
            Kind::Gloam => 9.0,
            Kind::Slinger => 8.0,
            Kind::Crawler => 13.0,
            _ => 0.0,
        }
    }

    /// Half its width, and its height.
    fn size(self) -> (f32, f32) {
        match self {
            Kind::Cow => (0.42, 1.4),
            Kind::Sheep => (0.38, 1.1),
            Kind::Hen => (0.18, 0.7),
            Kind::Fish => (0.18, 0.3),
            Kind::Bee => (0.15, 0.3),
            Kind::Gloam => (0.28, 2.1),
            Kind::Slinger => (0.34, 1.35),
            Kind::Crawler => (0.48, 0.7),
            _ => (0.3, 1.0),
        }
    }

    /// Usual speed, in blocks per second.
    fn speed(self) -> f32 {
        match self {
            Kind::Cow => 1.1,
            Kind::Sheep => 1.2,
            Kind::Hen => 1.3,
            Kind::Fish => 1.5,
            Kind::Bee => 2.4,
            Kind::Gloam => 3.5,
            Kind::Slinger => 2.7,
            Kind::Crawler => 2.5,
            _ => 1.5,
        }
    }
}

/// What's kept of an animal in a saved world.
#[derive(Clone, Debug, PartialEq)]
pub struct Animal {
    pub kind: Kind,
    pub position: Vec3,
    /// Where it belongs, together with the rest of its group.
    pub home: Vec3,
    pub yaw: f32,
    pub genes: Genes,
    /// Its size compared to a grown one.
    pub grown: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Herds {
    pub animals: Vec<Animal>,
    /// Chunks that have already had their animals.
    pub settled: HashSet<IVec2>,
}

/// What others need to know about an animal to show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sighting {
    pub id: u32,
    pub kind: Kind,
    pub position: Vec3,
    pub yaw: f32,
    pub is_grazing: bool,
    pub on_ground: bool,
    pub grown: f32,
    /// Left out most of the time, because they never change.
    pub genes: Option<Genes>,
}

struct Mob {
    /// Different for everyone in a world.
    id: u32,
    /// Where it's going on the host's computer, for guests.
    glide: Glide,
    kind: Kind,
    genes: Genes,
    form: Form,
    grown: f32,
    /// How strongly everything is pulled down here, compared to usual.
    gravity: f32,
    body: Body,
    home: Vec3,
    /// The way it faces and the way it wants to face. Zero is towards negative Z.
    yaw: f32,
    heading: f32,
    is_moving: bool,
    /// Seconds until it changes its mind.
    timer: f32,
    /// Seconds of fright left.
    fear: f32,
    /// How far its head is down, from 0 to 1, and whether it wants it there.
    graze: f32,
    is_grazing: bool,
    /// Where a bee is going.
    target: Vec3,
    stride: f32,
    effort: f32,
    /// Seconds of its life so far, from a random start, so they don't all move together.
    clock: f32,
    daylight: f32,
    light_timer: f32,
    /// Seconds until it makes a sound.
    voice_timer: f32,
    health: f32,
    /// Who a monster goes after, by their place in the list of players, and where they are.
    prey: Option<(usize, Vec3)>,
    /// Seconds until it can strike again, and those left of its grudge.
    strike_timer: f32,
    grudge: f32,
    /// What it has just done to its prey.
    strike: Option<Strike>,
    /// The height that it floats to while something holds it up.
    lift: Option<f32>,
    gait: Gait,
    /// Seconds that it still wants to fly. Below zero it's coming down, and at zero it's down.
    aloft: f32,
    /// Seconds left of a dash, or until the next hop.
    burst: f32,
}

/// What a spirit does to every creature around a place.
#[derive(Clone, Copy, Debug)]
pub struct Spell {
    pub middle: Vec3,
    pub reach: f32,
    /// How far above the middle they float, if they do.
    pub lift: Option<f32>,
    /// How fast they live, compared to usual.
    pub pace: f32,
}

enum Strike {
    Blow(usize),
    /// Where a stone starts and how fast it goes.
    Throw(Vec3, Vec3),
}

impl Mob {
    fn new(animal: Animal, random: &mut u32) -> Self {
        let form = animal.kind.form(animal.genes);
        next_random(random);
        let gait = animal.genes.gait(animal.kind);
        Self {
            // The state of a random sequence like this one never repeats.
            id: *random,
            glide: Glide::new(animal.position),
            kind: animal.kind,
            genes: animal.genes,
            form,
            grown: animal.grown,
            gravity: 1.0,
            body: Body::new(animal.position, form.half_width * animal.grown, form.height * animal.grown),
            home: animal.home,
            yaw: animal.yaw,
            heading: animal.yaw,
            is_moving: false,
            timer: next_random(random) * 4.0,
            fear: 0.0,
            graze: 0.0,
            is_grazing: false,
            target: animal.position,
            stride: 0.0,
            effort: 0.0,
            clock: next_random(random) * 100.0,
            daylight: 1.0,
            light_timer: next_random(random) * LIGHT_INTERVAL,
            voice_timer: next_random(random) * 20.0,
            health: form.health * animal.grown,
            prey: None,
            strike_timer: 1.0,
            grudge: 0.0,
            strike: None,
            lift: None,
            gait,
            aloft: if animal.kind == Kind::Flier { 5.0 + 20.0 * next_random(random) } else { 0.0 },
            burst: 0.0,
        }
    }

    fn is_aloft(&self) -> bool {
        self.aloft != 0.0
    }

    fn take_off(&mut self, seconds: f32) {
        self.aloft = self.aloft.max(seconds);
        self.timer = 0.0;
        self.is_grazing = false;
        self.body.velocity.y = self.body.velocity.y.max(4.5);
    }

    fn ahead(&self) -> Vec3 {
        Vec3::new(self.yaw.sin(), 0.0, -self.yaw.cos())
    }

    fn face(&mut self, direction: Vec3) {
        if direction.with_y(0.0) != Vec3::ZERO {
            self.heading = direction.x.atan2(-direction.z);
        }
    }

    fn flee(&mut self, from: Vec3) {
        if self.kind.is_monster() {
            return;
        }
        self.fear = FRIGHT;
        self.voice_timer = self.voice_timer.min(0.05);
        self.is_moving = true;
        self.is_grazing = false;
        let away = self.body.position - from;
        self.face(away);
        let direction = away.with_y(0.0).normalize_or_zero();
        if self.kind == Kind::Bee {
            self.target = self.body.position + direction * 8.0 + Vec3::Y * 2.0;
            self.timer = 2.0;
        } else if self.gait.has_wings() {
            self.take_off(FRIGHT + 3.0);
            self.target = self.body.position + direction * 16.0 + Vec3::Y * 8.0;
            self.timer = 2.0;
        }
    }

    /// `rests` is whether it's too dark or wet for bees to be out, and `time` is the same for
    /// all animals.
    fn update(&mut self, world: &World, rests: bool, time: f32, dt: f32, random: &mut u32) {
        let space = |pos| world.space(pos);
        if !self.body.is_loaded(&space) {
            return;
        }
        self.clock += dt;
        self.timer -= dt;
        self.fear = (self.fear - dt).max(0.0);
        self.burst = (self.burst - dt).max(-10.0);
        self.body.lag *= (-14.0 * dt).exp();
        self.update_light(world, dt);
        self.set_grown(self.grown + (1.0 - NEWBORN) / GROWS_UP * dt);
        if self.body.is_blocked(&space) {
            // Something appeared around it, so it works its way out.
            self.body.position.y += 8.0 * dt;
            self.body.velocity = Vec3::ZERO;
            return;
        }

        match self.kind {
            Kind::Fish | Kind::Swimmer => self.swim(world, time, dt, random),
            Kind::Bee => self.fly(world, rests, dt, random),
            Kind::Flier => self.live_aloft(world, rests, dt, random),
            _ if self.kind.is_monster() => self.hunt(world, dt, random),
            _ => self.walk(world, dt, random),
        }

        self.animate(dt);
    }

    fn set_grown(&mut self, grown: f32) {
        self.grown = grown.min(1.0);
        (self.body.half_width, self.body.height) = (self.form.half_width * self.grown, self.form.height * self.grown);
    }

    fn update_light(&mut self, world: &World, dt: f32) {
        self.light_timer -= dt;
        if self.light_timer <= 0.0 {
            self.light_timer = LIGHT_INTERVAL;
            self.daylight = world.daylight(self.middle());
        }
    }

    /// Moves along to where the host saw it.
    fn follow(&mut self, world: &World, dt: f32) {
        self.clock += dt;
        self.update_light(world, dt);
        let before = self.body.position;
        self.body.position = self.glide.step(dt);
        let velocity = (self.body.position - before) / dt.max(0.001);
        self.body.velocity += (velocity - self.body.velocity) * (1.0 - (-10.0 * dt).exp());
        self.animate(dt);
    }

    /// Turns, and moves its head and legs to match what it's doing.
    fn animate(&mut self, dt: f32) {
        let turn = (self.heading - self.yaw + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
        self.yaw += turn * (1.0 - (-6.0 * dt).exp());
        let graze = if self.is_grazing { 1.0 } else { 0.0 };
        self.graze += (graze - self.graze) * (1.0 - (-4.0 * dt).exp());
        let speed = self.body.velocity.with_y(0.0).length();
        // Long leaps in a gallop take fewer steps.
        let pace = speed * (1.0 - 0.5 * creatures::gallop(self.gait, speed));
        self.stride = (self.stride + pace * dt * 5.0 / self.body.height.max(0.5)) % TAU;
        let effort = (speed / self.form.speed).min(1.4);
        self.effort += (effort - self.effort) * (1.0 - (-8.0 * dt).exp());
    }

    /// Whether it makes a sound now. Bees never stop buzzing, and fish have nothing to say.
    fn speaks(&mut self, dt: f32, random: &mut u32) -> bool {
        self.voice_timer -= dt;
        if self.voice_timer > 0.0 {
            return false;
        }
        self.voice_timer = match self.kind {
            Kind::Bee => 0.55,
            _ => 9.0 + 22.0 * next_random(random),
        };
        !self.kind.swims()
    }

    fn middle(&self) -> Vec3 {
        self.body.position + Vec3::Y * self.body.height * 0.5
    }

    fn walk(&mut self, world: &World, dt: f32, random: &mut u32) {
        if self.is_aloft() {
            if self.lift.is_none() {
                self.wing(world, false, dt, random);
                return;
            }
            self.aloft = 0.0;
        }
        if self.timer <= 0.0 && self.fear == 0.0 {
            self.is_moving = !self.is_moving;
            self.is_grazing = !self.is_moving && next_random(random) < 0.65;
            self.timer = if self.is_moving { 2.0 } else { 3.5 } + 4.0 * next_random(random);
            let away = (self.home - self.body.position).with_y(0.0);
            if self.is_moving && away.length() > ROAM {
                self.face(away);
            } else if self.is_moving {
                self.heading = next_random(random) * TAU;
            }
            // Now and then, they do what they're good at just because they can.
            let is_keen = self.is_moving && next_random(random) < 0.3;
            if is_keen && self.gait == Gait::Run {
                self.burst = 1.2 + 1.3 * next_random(random);
            } else if is_keen && self.gait == Gait::Wing && self.is_in_the_open(world) {
                self.take_off(5.0 + 8.0 * next_random(random));
            }
        }
        self.move_along(world, dt, random);
    }

    /// Whether there's nothing but sky above it.
    fn is_in_the_open(&self, world: &World) -> bool {
        let head = self.body.position + Vec3::Y * self.body.height;
        let [x, y, z] = head.floor().as_ivec3().to_array();
        world.roof(x, z).is_some_and(|roof| roof <= y + 1)
    }

    /// Whatever it would land on straight below, unless that's water or lava.
    fn footing(&self, world: &World) -> Option<f32> {
        let feet = (self.body.position + Vec3::Y * 0.1).floor().as_ivec3();
        for y in (0..=feet.y).rev().take(64) {
            match world.space(feet.with_y(y))? {
                (block, _) if block.is_water() || block.is_lava() => return None,
                (_, 0) => {}
                _ => return Some(y as f32 + 1.0),
            }
        }
        None
    }

    /// Birds fly about, and come down for a rest and something to eat.
    fn live_aloft(&mut self, world: &World, rests: bool, dt: f32, random: &mut u32) {
        if !self.is_aloft() {
            let is_wet = world.is_underwater(self.middle());
            if !is_wet && self.timer <= 0.0 && rests {
                self.timer = 3.0;
                self.is_grazing = false;
            }
            if !is_wet && self.timer > 0.0 && self.fear == 0.0 {
                self.body.velocity *= Vec3::new(0.8, 1.0, 0.8);
                self.body.velocity.y = (self.body.velocity.y - GRAVITY * self.gravity * dt).max(-3.0);
                self.travel(world, dt);
                return;
            }
            self.take_off(14.0 + 26.0 * next_random(random));
        }
        self.wing(world, rests, dt, random);
    }

    /// Flies towards its target, or down to the ground once it has had enough.
    fn wing(&mut self, world: &World, rests: bool, dt: f32, random: &mut u32) {
        self.aloft -= dt;
        if rests && self.fear == 0.0 || self.aloft == 0.0 {
            self.aloft = self.aloft.min(-0.001);
        }
        let position = self.body.position;
        let is_landing = self.aloft < 0.0;
        let floor = if is_landing { self.footing(world) } else { None };
        // In a hurry to get away, or to get someone.
        let in_a_hurry = self.fear > 0.0 || self.prey.is_some();
        let speed = self.form.top_speed * if in_a_hurry { 1.0 } else { 0.65 };
        let mut wanted = if let Some(floor) = floor {
            self.ahead() * 1.3 - Vec3::Y * (0.9 + 0.7 * (position.y - floor)).min(4.5)
        } else {
            if is_landing {
                // There's only water here, so it goes home first.
                self.target = self.home + Vec3::Y * 6.0;
            } else if self.timer <= 0.0 {
                self.target = self.next_stop(world, random);
            }
            ((self.target - position) * 1.6).clamp_length_max(speed)
        };
        if floor.is_none() && (self.target - position).with_y(0.0).length() > 0.5 {
            self.face(self.target - position);
        }
        if world.is_underwater(position - Vec3::Y * 0.3) {
            wanted.y = 3.0;
        }
        let nimble = if self.gait == Gait::Soar && !in_a_hurry { 1.8 } else { 3.5 };
        self.body.velocity += (wanted - self.body.velocity) * (1.0 - (-nimble * dt).exp());
        let bumped = self.travel(world, dt);
        if self.body.on_ground && is_landing {
            self.aloft = 0.0;
            self.timer = 4.0 + 9.0 * next_random(random);
            self.is_moving = false;
            self.is_grazing = next_random(random) < 0.6;
        } else if bumped && floor.is_some() {
            self.heading += 1.4;
        } else if bumped {
            // Up and over whatever is in the way.
            self.body.velocity.y = 3.2;
        }
    }

    /// Where someone with wings goes next.
    fn next_stop(&mut self, world: &World, random: &mut u32) -> Vec3 {
        let own = (self.id % 7) as f32;
        let (offset, low, high) = if self.gait == Gait::Soar {
            // On with its round, at a height of its own.
            self.timer = 0.5;
            let from_home = self.body.position - self.home;
            let angle = from_home.z.atan2(from_home.x) + if self.id % 2 == 0 { 0.75 } else { -0.75 };
            (Vec2::from_angle(angle) * (ROUNDS - own), 7.0, 11.0 + 1.4 * own + 2.5 * (self.clock * 0.13).sin())
        } else {
            self.timer = 1.5 + 2.5 * next_random(random);
            let angle = Vec2::from_angle(next_random(random) * TAU);
            let (reach, high) = if self.gait == Gait::Wing { (ROAM, 9.0) } else { (9.0, 6.0) };
            (angle * reach * next_random(random).sqrt(), 1.6, 1.6 + high * next_random(random))
        };
        let stop = self.home + Vec3::new(offset.x, 0.0, offset.y);
        let roof = world.roof(stop.x.floor() as i32, stop.z.floor() as i32);
        let height = (self.home.y + high).max(roof.map_or(0.0, |roof| roof as f32) + low);
        stop.with_y(height)
    }

    /// Goes after its prey, or wanders about if there's none.
    fn hunt(&mut self, world: &World, dt: f32, random: &mut u32) {
        self.strike_timer -= dt;
        self.grudge = (self.grudge - dt).max(0.0);
        let Some((i, player)) = self.prey else {
            self.walk(world, dt, random);
            return;
        };
        let away = player - self.body.position;
        let distance = away.with_y(0.0).length();
        self.is_grazing = false;
        // For a moment after bumping into something, it tries another way.
        if self.timer <= 0.0 {
            self.face(away);
            self.is_moving = distance > self.body.half_width + 0.7;
            if self.kind.throws() {
                self.is_moving = !(KEEPS_AWAY.0..KEEPS_AWAY.1).contains(&distance);
                if distance < KEEPS_AWAY.0 {
                    self.face(-away);
                }
            }
        }
        if self.gait == Gait::Run && distance > 4.0 && self.burst < -3.0 {
            // Nobody can keep that up for long.
            self.burst = 3.0;
        }
        let is_far = self.is_aloft() || distance > 5.0 || away.y > 2.0;
        let swoops = self.gait == Gait::Wing && self.lift.is_none() && is_far && self.is_in_the_open(world);
        if swoops {
            // Around above its prey, and down as soon as it's ready to strike.
            self.aloft = self.aloft.max(1.0);
            self.timer = 1.0;
            let back = -away.with_y(0.0).normalize_or(Vec3::X);
            let side = Vec3::new(-back.z, 0.0, back.x) * 3.0;
            self.target = player + match self.strike_timer {
                _ if self.kind.throws() => back * 10.0 + side + Vec3::Y * 6.0,
                wait if wait > 0.5 => back * 6.0 + side + Vec3::Y * 5.0,
                _ => Vec3::Y * 0.5,
            };
        } else {
            self.aloft = 0.0;
        }
        if self.strike_timer <= 0.0 {
            let eye = self.body.position + Vec3::Y * self.body.height * 0.85;
            let aim = player + Vec3::Y * 1.1 - eye;
            let can_reach = |length: f32| {
                world.clear_distance(eye, aim.normalize_or_zero(), length) >= length - 0.05
            };
            if self.kind.throws() {
                self.strike_timer = 0.5;
                if distance < KEEPS_AWAY.1 + 3.0 && can_reach(aim.length() - 0.5) {
                    self.strike_timer = THROW_INTERVAL * (0.8 + 0.4 * next_random(random));
                    self.face(away);
                    self.strike = Some(Strike::Throw(eye, shots::lob(eye, player + Vec3::Y * 0.9, THROW_SPEED)));
                }
            } else if distance < self.body.half_width + 1.15 && (-1.6..2.1).contains(&away.y) && can_reach(aim.length() - 0.4) {
                self.strike_timer = BLOW_INTERVAL * if swoops { 2.3 } else { 1.0 };
                self.strike = Some(Strike::Blow(i));
            }
        }
        if swoops {
            self.wing(world, false, dt, random);
        } else {
            self.move_along(world, dt, random);
        }
    }

    /// Walks or swims the way it's facing, and hops up whatever is in the way.
    fn move_along(&mut self, world: &World, dt: f32, random: &mut u32) {
        let is_swimming = world.is_underwater(self.middle());
        let hops = self.gait == Gait::Hop && !is_swimming && self.lift.is_none();
        let is_fast = self.fear > 0.0 || self.gait == Gait::Run && self.burst > 0.0 || hops && self.prey.is_some();
        let speed = match self.is_moving || is_swimming {
            false => 0.0,
            true if is_fast => self.form.top_speed,
            // Hops cover more ground than steps.
            true => self.form.speed * if hops { 1.6 } else { 1.0 },
        };
        // How long a hop takes, which is more where little pulls it down.
        let up = if is_fast { HOPS.1 } else { HOPS.0 };
        let airtime = 2.0 * up / (GRAVITY * self.gravity.max(0.2));
        let is_ready = self.is_moving && !is_swimming && self.body.on_ground && (!hops || self.burst <= 0.0);
        let is_good = is_ready && self.is_safe_ahead(world, 0.5) && (!hops || self.is_safe_ahead(world, (speed * airtime).min(9.0)));
        if is_ready && !is_good {
            // Turn away from cliffs and water.
            self.timer = self.timer.max(0.5);
            self.heading += 1.2 + next_random(random);
            self.yaw = self.heading;
            self.body.velocity = Vec3::ZERO;
        } else if is_ready && hops {
            self.body.velocity = self.ahead() * speed + Vec3::Y * up;
            self.burst = airtime + if is_fast { 0.04 } else { 0.25 + 0.3 * next_random(random) };
        }

        let speed = if hops && self.body.on_ground && self.body.velocity.y <= 0.0 { 0.0 } else { speed };
        let grip = if self.body.on_ground { 10.0 } else { 3.0 };
        let change = self.ahead() * speed - self.body.velocity.with_y(0.0);
        self.body.velocity += change * (1.0 - (-grip * dt).exp());        let was_on_ground = self.body.on_ground;
        if is_swimming {
            self.body.velocity.y += (2.2 - self.body.velocity.y) * (1.0 - (-5.0 * dt).exp());
        } else if let Some(height) = self.lift {
            let climb = (height - self.body.position.y).clamp(-1.0, 1.0) * DRIFT;
            self.body.velocity.y += (climb - self.body.velocity.y) * (1.0 - (-2.0 * dt).exp());
        } else {
            // Hens flutter down, and so does anything else with feathers.
            let flutters = self.kind == Kind::Hen || self.kind.has_evolved() && self.genes.get(Gene::Plumes) > 0.5;
            // Climbers hold on to whatever they can on the way down.
            let fastest = if flutters && self.gait != Gait::Hop { 2.6 } else if self.gait == Gait::Climb { 5.0 } else { 45.0 };
            self.body.velocity.y = (self.body.velocity.y - GRAVITY * self.gravity * dt).max(-fastest);
        }
        let bumped = self.travel(world, dt);
        if bumped && self.gait == Gait::Climb && self.is_moving && !is_swimming && self.lift.is_none() {
            let above = self.body.position + Vec3::Y * (self.body.height + 0.15);
            if matches!(world.space(above.floor().as_ivec3()), Some((_, 0))) {
                self.body.velocity = self.ahead() * self.form.speed + Vec3::Y * CLIMB_SPEED;
                if self.prey.is_none() {
                    // It doesn't let go halfway up.
                    self.timer = self.timer.max(0.5);
                }
            } else {
                self.heading += 1.8 + next_random(random);
                self.timer = self.timer.max(0.7);
            }
        } else if bumped && (was_on_ground || is_swimming) && self.is_moving {
            let feet = self.body.position + self.ahead() * (self.body.half_width + 0.4);
            let above = (feet + Vec3::Y * 1.1).floor().as_ivec3();
            if is_swimming || matches!(world.space(above), Some((_, 0))) {
                // Strong gravity makes for strong legs.
                self.body.velocity.y = JUMP_SPEED * self.gravity.max(1.0).sqrt();
            } else {
                self.heading += 1.8 + next_random(random);
                self.timer = self.timer.max(0.7);
            }
        }
    }

    /// Whether there's ground not too far down in front of it.
    fn is_safe_ahead(&self, world: &World, distance: f32) -> bool {
        let front = self.body.position + self.ahead() * (self.body.half_width + distance);
        let feet = (front + Vec3::Y * 0.1).floor().as_ivec3();
        let drop = if self.gait == Gait::Climb { 10 } else { 3 };
        for y in (feet.y - drop..=feet.y + 1).rev() {
            match world.space(feet.with_y(y)) {
                None => return false,
                Some((block, _)) if block.is_water() || block.is_lava() => return false,
                Some((_, 0)) => {}
                Some(_) => return true,
            }
        }
        false
    }

    fn swim(&mut self, world: &World, time: f32, dt: f32, random: &mut u32) {
        let is_deep = |point: Vec3| match world.block(point.floor().as_ivec3()) {
            Some(Block::Flow(amount)) => amount > 40,
            Some(block) => block == Block::Water,
            None => false,
        };
        let middle = self.middle();
        if !is_deep(middle) {
            // Out of the water, all it can do is flop about.
            if self.body.on_ground {
                self.body.velocity = Vec3::ZERO;
                if self.timer <= 0.0 {
                    self.timer = 0.4 + 0.8 * next_random(random);
                    self.heading = next_random(random) * TAU;
                    let hop = Vec2::from_angle(self.heading) * 1.4;
                    self.body.velocity = Vec3::new(hop.x, 4.5, hop.y);
                }
            }
            self.body.velocity.y -= GRAVITY * self.gravity * dt;
            self.travel(world, dt);
            return;
        }

        if self.gait == Gait::Leap {
            if self.body.velocity.y > 4.0 {
                // On its way out.
                self.body.velocity.y -= 4.0 * dt;
                self.travel(world, dt);
                return;
            }
            let eager = if self.fear > 0.0 { 1.5 } else { 0.12 };
            let has_room = || (1..=6).all(|i| is_deep(middle + self.ahead() * i as f32 - Vec3::Y * 0.3));
            if !is_deep(middle + Vec3::Y * 4.0) && next_random(random) < eager * dt && has_room() {
                self.body.velocity = self.ahead() * 5.5 + Vec3::Y * 10.0;
            }
        }
        if self.timer <= 0.0 && self.fear == 0.0 {
            self.timer = 1.0 + 2.0 * next_random(random);
            let away = (self.home - self.body.position).with_y(0.0);
            if away.length() > ROAM {
                self.face(away);
            } else {
                // Fish from the same school mostly agree on where to go next.
                let turn = (time / 6.0).floor() * 2.4 + self.home.x * 0.7 + self.home.z * 1.3;
                self.heading = turn + (next_random(random) - 0.5) * 1.2;
            }
        }
        if !is_deep(middle + self.ahead() * 0.9) {
            self.heading += 6.0 * dt;
            self.yaw = self.heading;
        }
        let speed = if self.fear > 0.0 { self.form.top_speed } else { self.form.speed };
        let mut climb = (self.clock * 0.6).sin() * 0.35;
        if !is_deep(middle + Vec3::Y * 0.6) {
            climb = -0.5;
        } else if !is_deep(middle - Vec3::Y * 0.6) {
            climb = 0.4;
        }
        if self.body.velocity.y > 4.0 {
            return;
        }
        let target = self.ahead() * speed + Vec3::Y * climb;
        self.body.velocity += (target - self.body.velocity) * (1.0 - (-3.0 * dt).exp());
        if self.travel(world, dt) {
            self.heading += 1.5;
        }
    }

    fn fly(&mut self, world: &World, rests: bool, dt: f32, random: &mut u32) {
        if rests && self.fear == 0.0 {
            self.target = self.home;
        } else if self.timer <= 0.0 {
            self.timer = 1.5 + 3.0 * next_random(random);
            let angle = Vec2::from_angle(next_random(random) * TAU) * 7.0 * next_random(random);
            let x = (self.home.x + angle.x).floor() as i32;
            let z = (self.home.z + angle.y).floor() as i32;
            // Mostly low, where the flowers would be.
            let low = self.home.y - 2.0 + 3.0 * next_random(random) * next_random(random);
            let ground = ground(world, IVec2::new(x, z)).map_or(low, |ground| {
                low.max(ground.pos.y as f32 + 1.4)
            });
            self.target = Vec3::new(x as f32 + 0.5, ground, z as f32 + 0.5);
        }
        let away = self.target - self.body.position;
        if away.with_y(0.0).length() > 0.4 {
            self.face(away);
        }
        let speed = self.form.speed * if self.fear > 0.0 { 2.2 } else { 1.0 };
        let bob = Vec3::Y * (self.clock * 5.0).sin() * 0.35;
        let mut wanted = (away * 1.6).clamp_length_max(speed) + bob;
        if world.is_underwater(self.body.position - Vec3::Y * 0.3) {
            wanted.y = 2.0;
        }
        self.body.velocity += (wanted - self.body.velocity) * (1.0 - (-4.0 * dt).exp());
        if self.travel(world, dt) {
            // Up and over whatever is in the way.
            self.body.velocity.y = 1.8;
        }
    }

    fn travel(&mut self, world: &World, dt: f32) -> bool {
        let distance = self.body.velocity * dt;
        self.body.travel(&|pos| world.space(pos), distance, true)
    }

    /// The older animal that it sounds like.
    fn voice(&self) -> Kind {
        match self.kind {
            Kind::Beast if self.genes.get(Gene::Size) > 0.5 => Kind::Cow,
            Kind::Beast => Kind::Sheep,
            Kind::Critter | Kind::Flier => Kind::Hen,
            Kind::Stalker => Kind::Gloam,
            Kind::Spitter => Kind::Slinger,
            Kind::Lurker => Kind::Crawler,
            kind => kind,
        }
    }

    /// Distance along a ray to where it hits, if it does.
    fn hit_by(&self, eye: Vec3, direction: Vec3) -> Option<f32> {
        let (low, high) = self.body.corners();
        let (a, b) = ((low - 0.1 - eye) / direction, (high + 0.1 - eye) / direction);
        let (enter, leave) = (a.min(b).max_element(), a.max(b).min_element());
        (leave >= enter.max(0.0)).then_some(enter.max(0.0))
    }

    fn add_to(&self, mesh: &mut MeshData) {
        let position = self.body.position - Vec3::Y * self.body.lag;
        let body = Mat4::from_translation(position) * Mat4::from_rotation_y(-self.yaw);
        let light = self.daylight;
        if self.kind.has_evolved() {
            let reach = if self.kind.throws() { 1.0 - self.strike_timer / 0.7 } else { self.strike_timer / 0.6 };
            let pose = Pose {
                body,
                grown: self.grown,
                stride: self.stride,
                effort: self.effort,
                clock: self.clock,
                graze: self.graze,
                reach: reach.clamp(0.0, 1.0),
                on_ground: self.body.on_ground,
                climb: self.body.velocity.y,
                pace: self.body.velocity.with_y(0.0).length(),
                daylight: light,
            };
            return creatures::add_to(mesh, self.kind, self.genes, &pose);
        }
        let step = self.stride.sin() * self.effort * 0.55;
        // Something that hangs from a joint and swings forwards by `angle`.
        let hinged = |joint: Vec3, angle: f32| {
            body * Mat4::from_translation(joint) * Mat4::from_rotation_x(angle)
        };
        let mut add = |transform: Mat4, a: [f32; 3], b: [f32; 3], textures: [Texture; 6]| {
            let (a, b) = (Vec3::from(a), Vec3::from(b));
            let heat = if matches!(textures[0], Texture::EyeGlow) { 0.9 } else { 0.0 };
            let numbers = textures.map(|texture| texture as u16);
            mesh.add_shape(transform, a.min(b), a.max(b), numbers, light, heat);
        };
        let wrap = |texture| [texture; 6];
        // The same all over, except for the face.
        let faced = |texture, face| [texture, texture, texture, texture, texture, face];

        // Arms come down quickly after a blow.
        let reach = (self.strike_timer / 0.6).clamp(0.0, 1.0);
        match self.kind {
            Kind::Gloam => {
                let cloth = Texture::Gloam;
                // It never touches the ground, so it bobs instead of walking.
                let float = body * Mat4::from_translation(Vec3::Y * (0.08 + (self.clock * 1.9).sin() * 0.07));
                let lean = Mat4::from_rotation_x(-0.22 * self.effort.min(1.0));
                let float = float * lean;
                add(float, [-0.32, 1.05, -0.2], [0.32, 1.42, 0.2], wrap(cloth));
                add(float, [-0.26, 0.7, -0.17], [0.26, 1.05, 0.17], wrap(cloth));
                // The torn hem, in strips that wave about.
                for i in 0..5 {
                    let x = (i as f32 - 2.0) * 0.105;
                    let wave = (self.clock * 2.6 + i as f32 * 1.7).sin() * 0.16 + 0.3 * self.effort.min(1.0);
                    let length = [0.42, 0.62, 0.36, 0.56, 0.46][i];
                    let strip = float * Mat4::from_translation(Vec3::new(x, 0.72, 0.02)) * Mat4::from_rotation_x(wave);
                    add(strip, [-0.05, -length, -0.1], [0.05, 0.0, 0.1], wrap(cloth));
                }
                let head = float
                    * Mat4::from_translation(Vec3::new(0.0, 1.4, -0.08))
                    * Mat4::from_rotation_z((self.clock * 0.9).sin() * 0.12);
                add(head, [-0.2, -0.04, -0.2], [0.2, 0.36, 0.18], faced(cloth, Texture::GloamFace));
                add(head, [-0.075, 0.08, -0.225], [0.075, 0.23, -0.2], wrap(Texture::EyeGlow));
                for side in [-1.0, 1.0] {
                    // Antlers.
                    let root = head * Mat4::from_translation(Vec3::new(side * 0.13, 0.34, 0.0)) * Mat4::from_rotation_z(-side * 0.45);
                    add(root, [-0.03, 0.0, -0.03], [0.03, 0.42, 0.03], wrap(Texture::Horn));
                    add(root, [0.0, 0.14, -0.025], [side * 0.2, 0.19, 0.025], wrap(Texture::Horn));
                    add(root, [side * 0.16, 0.19, -0.02], [side * 0.2, 0.34, 0.02], wrap(Texture::Horn));
                    add(root, [0.0, 0.3, -0.02], [side * -0.13, 0.34, 0.02], wrap(Texture::Horn));
                    let raise = if self.prey.is_some() || self.effort > 0.8 { 1.0 } else { 0.35 };
                    let arm = float
                        * Mat4::from_translation(Vec3::new(side * 0.33, 1.34, -0.05))
                        * Mat4::from_rotation_x(raise + reach * 0.9);
                    add(arm, [-0.08, -0.5, -0.09], [0.08, 0.04, 0.09], wrap(cloth));
                    for finger in [-0.05, 0.0, 0.05] {
                        add(arm, [finger - 0.014, -0.74, -0.03], [finger + 0.014, -0.5, 0.0], wrap(Texture::Horn));
                    }
                }
            }
            Kind::Slinger => {
                let skin = Texture::Slinger;
                // Bent forward under a mossy back.
                let back = hinged(Vec3::new(0.0, 0.5, 0.08), -0.45);
                add(back, [-0.3, 0.0, -0.2], [0.3, 0.62, 0.2], wrap(skin));
                add(back, [-0.24, 0.2, 0.2], [0.24, 0.66, 0.31], wrap(Texture::ForestTop));
                let head = hinged(Vec3::new(0.0, 0.92, -0.28), 0.0);
                add(head, [-0.2, -0.12, -0.3], [0.2, 0.2, 0.02], faced(skin, Texture::SlingerFace));
                add(head, [-0.24, -0.16, -0.33], [0.24, -0.08, -0.05], wrap(Texture::Horn));
                for side in [-1.0, 1.0] {
                    add(head, [side * 0.05, 0.02, -0.315], [side * 0.13, 0.08, -0.3], wrap(Texture::EyeGlow));
                    let leg = hinged(Vec3::new(side * 0.17, 0.52, 0.08), step * side);
                    add(leg, [-0.1, -0.52, -0.1], [0.1, 0.0, 0.1], wrap(skin));
                }
                let thrown = (self.strike_timer / THROW_INTERVAL).clamp(0.0, 1.0);
                let windup = if thrown > 0.85 { 2.4 } else { 0.5 + 2.2 * (0.25 - thrown).max(0.0) * 4.0 };
                let arm = hinged(Vec3::new(0.38, 0.95, -0.12), windup);
                add(arm, [-0.1, -0.72, -0.1], [0.1, 0.06, 0.1], wrap(skin));
                add(arm, [-0.14, -0.92, -0.14], [0.14, -0.7, 0.14], wrap(Texture::Stone));
                let arm = hinged(Vec3::new(-0.36, 0.92, -0.12), 0.3 - step);
                add(arm, [-0.08, -0.7, -0.08], [0.08, 0.04, 0.08], wrap(skin));
            }
            Kind::Crawler => {
                let bob = (self.stride * 2.0).sin() * 0.02 * self.effort;
                let low = body * Mat4::from_translation(Vec3::Y * bob);
                let shell = Texture::Chitin;
                add(low, [-0.36, 0.22, -0.42], [0.36, 0.42, 0.62], wrap(Texture::CrawlerBelly));
                add(low, [-0.44, 0.38, -0.36], [0.44, 0.56, 0.02], wrap(shell));
                add(low, [-0.42, 0.4, 0.06], [0.42, 0.6, 0.36], wrap(shell));
                add(low, [-0.34, 0.38, 0.4], [0.34, 0.54, 0.68], wrap(shell));
                add(low, [-0.24, 0.24, -0.66], [0.24, 0.46, -0.38], wrap(shell));
                let bite = 0.15 + 0.35 * reach + (self.clock * 3.0).sin() * 0.05;
                for side in [-1.0, 1.0] {
                    add(low, [side * 0.1, 0.36, -0.68], [side * 0.19, 0.42, -0.655], wrap(Texture::EyeGlow));
                    let jaw = low * Mat4::from_translation(Vec3::new(side * 0.17, 0.28, -0.64)) * Mat4::from_rotation_y(-side * bite);
                    add(jaw, [-0.035, -0.04, -0.26], [0.035, 0.04, 0.0], wrap(Texture::Horn));
                    for (i, z) in [-0.28, 0.06, 0.4].into_iter().enumerate() {
                        let swing = (self.stride * 2.0 + i as f32 * 2.1 + side).sin() * 0.4 * self.effort;
                        let hip = low * Mat4::from_translation(Vec3::new(side * 0.36, 0.34, z)) * Mat4::from_rotation_y(swing);
                        add(hip, [0.0, -0.03, -0.04], [side * 0.3, 0.05, 0.04], wrap(Texture::CrawlerBelly));
                        add(hip, [side * 0.25, -0.36, -0.035], [side * 0.32, 0.04, 0.035], wrap(shell));
                    }
                }
            }
            Kind::Cow => {
                add(body, [-0.34, 0.6, -0.62], [0.34, 1.3, 0.6], wrap(Texture::CowHide));
                for (x, z, turn) in [(-1.0, -1.0, 1.0), (1.0, -1.0, -1.0), (-1.0, 1.0, -1.0), (1.0, 1.0, 1.0)] {
                    let leg = hinged(Vec3::new(x * 0.22, 0.66, z * 0.45), step * turn);
                    add(leg, [-0.1, -0.66, -0.1], [0.1, 0.0, 0.1], wrap(Texture::CowLeg));
                }
                let chewing = (self.clock * 5.0).sin() * 0.04 * self.graze;
                let neck = Vec3::new(0.0, 1.18 - 0.5 * self.graze, -0.6 - 0.06 * self.graze);
                let head = hinged(neck, -0.95 * self.graze + chewing);
                let face = faced(Texture::CowHide, Texture::CowFace);
                add(head, [-0.21, -0.22, -0.4], [0.21, 0.22, 0.06], face);
                add(head, [-0.14, -0.24, -0.49], [0.14, -0.05, -0.4], wrap(Texture::CowMuzzle));
                for side in [-1.0, 1.0] {
                    add(head, [side * 0.21, 0.1, -0.2], [side * 0.44, 0.17, -0.12], wrap(Texture::Horn));
                    add(head, [side * 0.38, 0.17, -0.2], [side * 0.44, 0.34, -0.13], wrap(Texture::Horn));
                }
                let tail = hinged(Vec3::new(0.0, 1.24, 0.6), -0.12 + (self.clock * 1.7).sin() * 0.1);
                add(tail, [-0.04, -0.62, 0.0], [0.04, 0.0, 0.07], wrap(Texture::CowHide));
            }
            Kind::Sheep => {
                add(body, [-0.35, 0.4, -0.5], [0.35, 1.04, 0.5], wrap(Texture::Wool));
                for (x, z, turn) in [(-1.0, -1.0, 1.0), (1.0, -1.0, -1.0), (-1.0, 1.0, -1.0), (1.0, 1.0, 1.0)] {
                    let leg = hinged(Vec3::new(x * 0.2, 0.42, z * 0.34), step * turn);
                    add(leg, [-0.07, -0.42, -0.07], [0.07, 0.0, 0.07], wrap(Texture::SheepSkin));
                }
                let neck = Vec3::new(0.0, 0.92 - 0.42 * self.graze, -0.48);
                let head = hinged(neck, -0.8 * self.graze + (self.clock * 6.0).sin() * 0.04 * self.graze);
                let face = faced(Texture::SheepSkin, Texture::SheepFace);
                add(head, [-0.14, -0.16, -0.32], [0.14, 0.16, 0.06], face);
                add(head, [-0.16, 0.08, -0.2], [0.16, 0.24, 0.08], wrap(Texture::Wool));
                for side in [-1.0, 1.0] {
                    add(head, [side * 0.14, 0.0, -0.13], [side * 0.29, 0.06, -0.04], wrap(Texture::SheepSkin));
                }
            }
            Kind::Hen => {
                add(body, [-0.16, 0.2, -0.22], [0.16, 0.46, 0.2], wrap(Texture::HenFeathers));
                let tail = hinged(Vec3::new(0.0, 0.36, 0.14), 0.5);
                add(tail, [-0.08, 0.0, 0.0], [0.08, 0.28, 0.1], wrap(Texture::HenFeathers));
                // Hens keep their heads still and then jerk them along.
                let nod = self.stride.sin().max(0.0) * 0.05 * self.effort;
                let peck = self.graze * (0.9 + 0.4 * (self.clock * 7.0).sin().max(0.0));
                let head = hinged(Vec3::new(0.0, 0.4, -0.16 - nod), -peck);
                add(head, [-0.08, 0.0, -0.1], [0.08, 0.27, 0.06], wrap(Texture::HenHead));
                add(head, [-0.03, 0.12, -0.18], [0.03, 0.18, -0.1], wrap(Texture::HenBeak));
                add(head, [-0.02, 0.27, -0.09], [0.02, 0.35, 0.05], wrap(Texture::HenComb));
                add(head, [-0.03, 0.03, -0.14], [0.03, 0.12, -0.1], wrap(Texture::HenComb));
                let flap = if self.body.on_ground {
                    0.05
                } else {
                    0.9 + 0.7 * (self.clock * 28.0).sin()
                };
                for side in [-1.0, 1.0] {
                    let leg = hinged(Vec3::new(side * 0.08, 0.21, 0.0), step * side);
                    add(leg, [-0.02, -0.21, -0.02], [0.02, 0.0, 0.02], wrap(Texture::HenBeak));
                    add(leg, [-0.04, -0.21, -0.09], [0.04, -0.18, 0.02], wrap(Texture::HenBeak));
                    let wing = body
                        * Mat4::from_translation(Vec3::new(side * 0.16, 0.44, 0.0))
                        * Mat4::from_rotation_z(side * flap);
                    add(wing, [0.0, -0.2, -0.13], [side * 0.04, 0.0, 0.16], wrap(Texture::HenFeathers));
                }
            }
            Kind::Fish => {
                let is_flat = self.body.on_ground;
                let roll = if is_flat { 1.5 } else { 0.0 };
                let pitch = (self.body.velocity.y * 0.35).clamp(-0.5, 0.5);
                let middle = body
                    * Mat4::from_translation(Vec3::Y * if is_flat { 0.07 } else { 0.15 })
                    * Mat4::from_rotation_z(roll)
                    * Mat4::from_rotation_x(pitch);
                let (side, back) = (Texture::FishSide, Texture::FishBack);
                add(middle, [-0.06, -0.12, -0.26], [0.06, 0.12, 0.18], [side, side, back, side, back, back]);
                let wag = (self.clock * 9.0).sin() * (0.25 + 0.2 * self.effort);
                let tail = middle * Mat4::from_translation(Vec3::Z * 0.17) * Mat4::from_rotation_y(wag);
                add(middle, [-0.045, -0.07, -0.32], [0.045, 0.06, -0.26], wrap(back));
                add(tail, [-0.015, -0.13, 0.0], [0.015, 0.13, 0.17], wrap(Texture::FishFin));
                add(middle, [-0.015, 0.12, -0.08], [0.015, 0.2, 0.1], wrap(Texture::FishFin));
            }
            Kind::Bee => {
                let middle = body * Mat4::from_translation(Vec3::Y * 0.15);
                let (side, top) = (Texture::BeeSide, Texture::BeeTop);
                let fur = [side, side, top, top, Texture::BeeTail, Texture::BeeFace];
                add(middle, [-0.12, -0.11, -0.17], [0.12, 0.12, 0.18], fur);
                for side in [-1.0, 1.0] {
                    let beat = 0.45 + 0.55 * (self.clock * 55.0).sin();
                    let wing = middle
                        * Mat4::from_translation(Vec3::new(side * 0.05, 0.12, -0.03))
                        * Mat4::from_rotation_z(side * beat);
                    add(wing, [0.0, 0.0, -0.05], [side * 0.24, 0.015, 0.12], wrap(Texture::BeeWing));
                    // Feelers.
                    add(middle, [side * 0.04, 0.06, -0.26], [side * 0.06, 0.08, -0.17], wrap(Texture::SheepSkin));
                }
            }
            _ => {}
        }
    }
}

/// The topmost ground in a column, looking through trees.
struct Ground {
    pos: IVec3,
    block: Block,
    is_under_leaves: bool,
}

fn ground(world: &World, spot: IVec2) -> Option<Ground> {
    let mut pos = IVec3::new(spot.x, world.roof(spot.x, spot.y)? - 1, spot.y);
    let mut is_under_leaves = false;
    while pos.y > 0 {
        match world.block(pos)? {
            Block::Air => {}
            block if block.is_leaves() => is_under_leaves = true,
            Block::Wood => return None,
            block => {
                return Some(Ground {
                    pos,
                    block,
                    is_under_leaves,
                });
            }
        }
        pos.y -= 1;
    }
    None
}

/// Whether something can stand at a position.
fn is_floor(world: &World, pos: IVec3) -> bool {
    let is_free = |pos| matches!(world.space(pos), Some((Block::Air, 0)));
    is_free(pos)
        && is_free(pos + IVec3::Y)
        && is_free(pos + IVec3::Y * 2)
        && world.block(pos - IVec3::Y).is_some_and(|block| block.is_solid() && !block.is_leaves())
}

/// Whether there's a lamp or lava close by.
fn is_lit(world: &World, pos: IVec3) -> bool {
    let reach = -LIT_WITHIN..=LIT_WITHIN;
    reach.clone().any(|y| {
        reach.clone().any(|z| {
            reach.clone().any(|x| {
                let block = world.block(pos + IVec3::new(x, y, z));
                block.is_some_and(|block| block.is_lava() || block.shine().is_some())
            })
        })
    })
}

pub struct Mobs {
    mobs: Vec<Mob>,
    settled: HashSet<IVec2>,
    /// Decides which animals live where.
    homes: Noise,
    clock: f32,
    random: u32,
    /// Who has made a sound and where, until someone asks.
    voices: Vec<(Kind, Vec3)>,
    /// Whether there are any monsters at all, and whether it's dark outside.
    is_dangerous: bool,
    is_night: bool,
    spells: Vec<Spell>,
    appear_timer: f32,
    /// Blows that landed, with who was hit, and stones that were thrown.
    blows: Vec<(usize, f32, Vec3)>,
    throws: Vec<(Vec3, Vec3)>,
    /// Everything that has evolved, and the seed and the planet that it's for.
    life: Life,
    life_of: Option<(u32, Planet)>,
    /// How much faster than usual generations go by, and the seconds until the next birth.
    tempo: f32,
    birth_timer: f32,
    /// How many were born, and how many had to make room for them.
    pub births: u32,
    pub losses: u32,
}

impl Mobs {
    pub fn new(seed: u32, herds: Herds) -> Self {
        let mut random = seed.wrapping_mul(97) | 1;
        Self {
            mobs: herds
                .animals
                .into_iter()
                .map(|animal| Mob::new(animal, &mut random))
                .collect(),
            settled: herds.settled,
            homes: Noise::new(seed.wrapping_add(70)),
            clock: 0.0,
            random,
            voices: Vec::new(),
            is_dangerous: false,
            is_night: false,
            spells: Vec::new(),
            appear_timer: 0.0,
            blows: Vec::new(),
            throws: Vec::new(),
            life: Life::default(),
            life_of: None,
            tempo: 1.0,
            birth_timer: BIRTH_INTERVAL,
            births: 0,
            losses: 0,
        }
    }

    /// The sounds that animals made since the last time this was asked.
    pub fn take_voices(&mut self) -> Vec<(Kind, Vec3)> {
        std::mem::take(&mut self.voices)
    }

    /// Everything worth keeping for next time.
    pub fn herds(&self) -> Herds {
        let animals = self.mobs.iter().filter(|mob| !mob.kind.is_monster()).map(|mob| Animal {
            kind: mob.kind,
            position: mob.body.position,
            home: mob.home,
            yaw: mob.yaw,
            genes: mob.genes,
            grown: mob.grown,
        });
        Herds {
            animals: animals.collect(),
            settled: self.settled.clone(),
        }
    }

    /// Everything that lives on this planet.
    pub fn life(&mut self, world: &World) -> &Life {
        let planet = (world.land_seed(), world.planet());
        if self.life_of != Some(planet) {
            self.life = Life::new(planet.0, planet.1);
            self.life_of = Some(planet);
        }
        &self.life
    }

    /// Where animals have their mouths on the ground right now.
    pub fn mouths(&self) -> Vec<Vec3> {
        let eats = |mob: &&Mob| {
            mob.is_grazing && matches!(mob.kind, Kind::Cow | Kind::Sheep | Kind::Hen | Kind::Beast | Kind::Critter)
        };
        self.mobs.iter().filter(eats).map(|mob| mob.body.position + mob.ahead() * mob.body.half_width * 2.0).collect()
    }

    /// Animals that find plenty to eat have young ones sooner.
    pub fn feed(&mut self, bites: u32) {
        self.birth_timer -= bites as f32 * BITE_WORTH;
    }

    /// Generations go by faster along with the days, up to a point.
    pub fn set_tempo(&mut self, day_speed: f32) {
        self.tempo = day_speed.clamp(1.0, 60.0);
    }

    /// The genes of someone new, who isn't quite like the rest of its species. Those that never
    /// evolved are all the same.
    fn genes_for(&mut self, world: &World, kind: Kind, position: Vec3) -> Option<Genes> {
        if !kind.has_evolved() {
            return Some(Genes::PLAIN);
        }
        let (temperature, humidity) = world.climate(position);
        let genes = self.life(world).find(kind, Zone::new(temperature, humidity))?.genes;
        Some(genes.child(genes, &mut self.random))
    }

    /// Has two of a kind raise a young one. Where it's crowded, that costs the one that suits the
    /// place least its life, so herds slowly get better at living where they are.
    fn breed(&mut self, world: &World, players: &[Vec3], dt: f32) {
        self.birth_timer -= dt * self.tempo;
        if self.birth_timer > 0.0 {
            return;
        }
        self.birth_timer = BIRTH_INTERVAL;
        self.life(world);
        let is_near = |mob: &Mob, reach: f32| players.iter().any(|player| player.distance(mob.body.position) < reach);
        let grown: Vec<usize> = (0..self.mobs.len())
            .filter(|&i| {
                let mob = &self.mobs[i];
                mob.kind.has_evolved() && !mob.kind.is_monster() && mob.grown >= 1.0 && is_near(mob, AWAKE_WITHIN)
            })
            .collect();
        if grown.is_empty() {
            return;
        }
        let pick = ((next_random(&mut self.random) * grown.len() as f32) as usize).min(grown.len() - 1);
        let (first, kind) = (grown[pick], self.mobs[grown[pick]].kind);
        let place = self.mobs[first].body.position;
        let herd: Vec<usize> = (0..self.mobs.len())
            .filter(|&i| self.mobs[i].kind == kind && self.mobs[i].body.position.distance(place) < 28.0)
            .collect();
        let Some(&second) = herd.iter().find(|&&i| i != first && grown.contains(&i)) else {
            return;
        };
        let genes = self.mobs[first].genes.child(self.mobs[second].genes, &mut self.random);
        let (home, yaw) = (self.mobs[first].home, self.mobs[first].yaw);
        let position = self.mobs[first].body.position + Vec3::Y * 0.02;
        if herd.len() >= MOST_IN_HERD {
            let (temperature, humidity) = world.climate(place);
            let zone = Zone::new(temperature, humidity);
            let fitness = |i: &usize| self.life.suits(kind, self.mobs[*i].genes, zone);
            // Nobody has to watch it happen.
            let far = herd.iter().copied().filter(|&i| !is_near(&self.mobs[i], 14.0));
            let Some(weakest) = far.min_by(|a, b| fitness(a).total_cmp(&fitness(b))) else {
                return;
            };
            self.mobs.swap_remove(weakest);
            self.losses += 1;
        }
        let young = Mob::new(Animal { kind, position, home, yaw, genes, grown: NEWBORN }, &mut self.random);
        self.mobs.push(young);
        self.births += 1;
    }

    /// What the creature is that someone points at.
    pub fn describe(&self, eye: Vec3, direction: Vec3, reach: f32) -> Option<String> {
        let id = self.aimed(eye, direction, reach)?;
        let mob = self.mobs.iter().find(|mob| mob.id == id)?;
        let young = if mob.grown < 0.8 { "YOUNG " } else { "" };
        let Some(species) = self.life.species_of(mob.kind, mob.genes).filter(|_| mob.kind.has_evolved()) else {
            return Some(format!("{young}{:?}", mob.kind).to_ascii_uppercase());
        };
        Some(format!("{young}{} {} - {}, {}", mob.genes.looks(mob.kind), species.name, mob.kind.role(), mob.gait.verb()))
    }

    pub fn update(&mut self, world: &World, players: &[Vec3], rests: bool, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        self.clock += dt;
        let gravity = world.planet().nature().gravity;
        self.breed(world, players, dt);

        for &player in players {
            self.settle_nearby(world, player);
        }
        self.gather_monsters(world, players, dt);
        let is_near = |mob: &Mob| {
            let away = |player: &Vec3| mob.body.position.distance(*player);
            players.iter().any(|player| away(player) < AWAKE_WITHIN)
        };
        // Nobody likes to stand inside someone else.
        let taken: Vec<(Vec3, f32)> = self
            .mobs
            .iter()
            .filter(|mob| is_near(mob))
            .map(|mob| (mob.body.position, mob.body.half_width))
            .chain(players.iter().map(|&player| (player, 0.3)))
            .collect();
        for mob in self.mobs.iter_mut().filter(|mob| is_near(mob)) {
            for &(position, half_width) in &taken {
                let away = mob.body.position - position;
                let (apart, room) = (away.with_y(0.0).length(), half_width + mob.body.half_width);
                if apart > 0.001 && apart < room && away.y.abs() < 1.2 {
                    let push = away.with_y(0.0) / apart * (room - apart) * 12.0 * dt;
                    mob.body.velocity += push;
                }
            }
            if mob.kind.is_monster() {
                let near = |(_, player): &(usize, Vec3)| player.distance(mob.body.position);
                let notices = if mob.grudge > 0.0 { AWAKE_WITHIN } else { NOTICES_WITHIN };
                let nearest = players.iter().copied().enumerate().min_by(|a, b| near(a).total_cmp(&near(b)));
                mob.prey = nearest.filter(|player| near(player) < notices);
                if !self.is_night && mob.daylight > 0.6 {
                    mob.health -= SUNBURN * dt;
                }
            }
            // Birds on the ground don't let anyone get close.
            let is_perched = mob.kind == Kind::Flier && !mob.is_aloft();
            if let Some(&player) = players.iter().find(|player| is_perched && player.distance(mob.body.position) < SHY_WITHIN) {
                mob.flee(player);
            }
            let place = mob.body.position;
            let spells = || self.spells.iter().filter(|spell| spell.middle.distance(place) < spell.reach);
            // Each one floats at a height of its own.
            let own = (mob.id % 5) as f32 * 0.7;
            mob.lift = spells().find_map(|spell| Some(spell.middle.y + spell.lift? + own));
            let pace = spells().map(|spell| spell.pace).product::<f32>();
            mob.gravity = gravity;
            mob.update(world, rests, self.clock, dt * pace, &mut self.random);
            match mob.strike.take() {
                Some(Strike::Blow(i)) => self.blows.push((i, mob.form.strength, mob.middle())),
                Some(Strike::Throw(from, velocity)) => self.throws.push((from, velocity)),
                None => {}
            }
            if mob.speaks(dt, &mut self.random) && self.voices.len() < 32 {
                self.voices.push((mob.voice(), mob.middle()));
            }
        }
    }

    /// Lets monsters come, or sends them all away.
    pub fn set_danger(&mut self, is_dangerous: bool, is_night: bool) {
        (self.is_dangerous, self.is_night) = (is_dangerous, is_night);
    }

    pub fn set_spells(&mut self, spells: Vec<Spell>) {
        self.spells = spells;
    }

    /// Pushes or pulls everyone that a technique reaches.
    pub fn shove(&mut self, shove: &Shove) {
        for mob in &mut self.mobs {
            if let Some(speed) = shove.on(mob.middle()) {
                mob.body.velocity += speed;
            }
        }
    }

    /// Blows that landed since the last time this was asked: who was hit, by their place in the
    /// list of players, how hard, and from where.
    pub fn take_blows(&mut self) -> Vec<(usize, f32, Vec3)> {
        std::mem::take(&mut self.blows)
    }

    /// Stones thrown since the last time this was asked, with where they started and how fast.
    pub fn take_throws(&mut self) -> Vec<(Vec3, Vec3)> {
        std::mem::take(&mut self.throws)
    }

    /// Clears away monsters that are far off or have had too much sun, and has others appear.
    fn gather_monsters(&mut self, world: &World, players: &[Vec3], dt: f32) {
        let is_dangerous = self.is_dangerous;
        self.mobs.retain(|mob| {
            let is_near = |player: &Vec3| player.distance(mob.body.position) < GONE_BEYOND;
            !mob.kind.is_monster() || (is_dangerous && mob.health > 0.0 && players.iter().any(is_near))
        });
        self.appear_timer -= dt;
        if !is_dangerous || self.appear_timer > 0.0 || players.is_empty() {
            return;
        }
        self.appear_timer = APPEAR_INTERVAL;
        let mut roll = || next_random(&mut self.random);
        let player = players[((roll() * players.len() as f32) as usize).min(players.len() - 1)];
        let is_near = |mob: &&Mob| mob.kind.is_monster() && mob.body.position.distance(player) < 60.0;
        if self.mobs.iter().filter(is_near).count() >= MOST_MONSTERS {
            return;
        }
        let away = Vec2::from_angle(roll() * TAU) * (APPEARS.0 + (APPEARS.1 - APPEARS.0) * roll());
        let spot = (Vec2::new(player.x, player.z) + away).floor().as_ivec2();
        let (pick, height) = (roll(), roll());
        let yaw = roll() * TAU;
        let is_deep = world.daylight(player + Vec3::Y) < 0.35;
        let (kind, pos) = if is_deep && pick < 0.8 {
            // Somewhere in the caves around the player.
            let top = IVec3::new(spot.x, player.y as i32 + 10 - (height * 16.0) as i32, spot.y);
            let Some(pos) = (0..12).map(|y| top - IVec3::Y * y).find(|&pos| is_floor(world, pos)) else {
                return;
            };
            if world.daylight(pos.as_vec3() + 0.5) > 0.2 {
                return;
            }
            (if pick < 0.55 { Kind::Lurker } else { Kind::Stalker }, pos)
        } else if self.is_night {
            let Some(ground) = ground(world, spot).filter(|ground| ground.block.is_solid()) else {
                return;
            };
            let pos = ground.pos + IVec3::Y;
            if !is_floor(world, pos) {
                return;
            }
            (if pick < 0.6 { Kind::Stalker } else { Kind::Spitter }, pos)
        } else {
            return;
        };
        if is_lit(world, pos) {
            return;
        }
        let position = pos.as_vec3() + Vec3::new(0.5, 0.01, 0.5);
        let Some(genes) = self.genes_for(world, kind, position) else {
            return;
        };
        let animal = Animal { kind, position, home: position, yaw, genes, grown: 1.0 };
        let mob = Mob::new(animal, &mut self.random);
        if !mob.body.is_blocked(&|pos| world.space(pos)) {
            self.mobs.push(mob);
        }
    }

    /// The animal or monster that's being pointed at.
    pub fn aimed(&self, eye: Vec3, direction: Vec3, reach: f32) -> Option<u32> {
        self.mobs
            .iter()
            .filter(|mob| mob.body.position.distance(eye) < reach + 3.0)
            .filter_map(|mob| Some((mob.hit_by(eye, direction)?, mob.id)))
            .filter(|(distance, _)| *distance <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }

    /// Wounds an animal or monster. If that was the end of it, this gives what it leaves behind.
    pub fn hurt(&mut self, id: u32, damage: f32, from: Vec3) -> Option<Vec<(Item, u16)>> {
        self.startle(id, from);
        let i = self.mobs.iter().position(|mob| mob.id == id)?;
        let mob = &mut self.mobs[i];
        mob.health -= damage;
        mob.grudge = GRUDGE;
        let away = (mob.body.position - from).with_y(0.0).normalize_or_zero();
        mob.body.velocity += away * 6.0;
        if mob.health > 0.0 {
            return None;
        }
        let mob = self.mobs.swap_remove(i);
        Some(items::loot(mob.kind, mob.genes, &mut self.random))
    }

    /// Wounds everyone near an explosion. Nothing is left of those who don't survive it.
    pub fn blast(&mut self, point: Vec3, reach: f32, damage: impl Fn(f32) -> f32) {
        self.mobs.retain_mut(|mob| {
            let distance = mob.middle().distance(point);
            if distance < reach {
                mob.health -= damage(distance);
            }
            mob.health > 0.0
        });
    }

    /// The animals that someone can see.
    pub fn sightings(&self, viewer: Vec3) -> Vec<Sighting> {
        self.mobs
            .iter()
            .filter(|mob| mob.body.position.distance(viewer) < AWAKE_WITHIN)
            .map(|mob| Sighting {
                id: mob.id,
                kind: mob.kind,
                position: mob.body.position,
                yaw: mob.yaw,
                is_grazing: mob.is_grazing,
                on_ground: mob.body.on_ground,
                grown: mob.grown,
                genes: Some(mob.genes),
            })
            .collect()
    }

    /// Takes over what the host sees. Animals that aren't there are too far away to matter.
    pub fn set_sightings(&mut self, sightings: &[Sighting]) {
        self.mobs
            .retain(|mob| sightings.iter().any(|sighting| sighting.id == mob.id));
        for sighting in sightings {
            let known = self.mobs.iter().position(|mob| mob.id == sighting.id);
            let genes = sighting.genes.or((!sighting.kind.has_evolved()).then_some(Genes::PLAIN));
            if known.is_none() && genes.is_none() {
                // Nobody has told yet what it looks like, but that won't take long.
                continue;
            }
            let i = known.unwrap_or_else(|| {
                let animal = Animal {
                    kind: sighting.kind,
                    position: sighting.position,
                    home: sighting.position,
                    yaw: sighting.yaw,
                    genes: genes.unwrap_or(Genes::PLAIN),
                    grown: sighting.grown,
                };
                let mut mob = Mob::new(animal, &mut self.random);
                mob.id = sighting.id;
                self.mobs.push(mob);
                self.mobs.len() - 1
            });
            let mob = &mut self.mobs[i];
            mob.glide.aim(sighting.position);
            mob.heading = sighting.yaw;
            mob.is_grazing = sighting.is_grazing;
            mob.body.on_ground = sighting.on_ground;
            mob.set_grown(sighting.grown);
        }
    }

    /// Moves everyone along to where the host saw them, instead of letting them decide.
    pub fn follow(&mut self, world: &World, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        self.life(world);
        for mob in &mut self.mobs {
            mob.follow(world, dt);
            if mob.speaks(dt, &mut self.random) && self.voices.len() < 32 {
                self.voices.push((mob.voice(), mob.middle()));
            }
        }
    }

    /// Gives one chunk at a time its animals, once it's loaded.
    fn settle_nearby(&mut self, world: &World, player: Vec3) {
        let middle = Vec2::new(player.x, player.z).floor().as_ivec2();
        let middle = middle.div_euclid(IVec2::splat(SIZE));
        let next = (-SETTLE_RADIUS..=SETTLE_RADIUS)
            .flat_map(|z| (-SETTLE_RADIUS..=SETTLE_RADIUS).map(move |x| middle + IVec2::new(x, z)))
            .find(|pos| !self.settled.contains(pos) && world.is_loaded(*pos));
        if let Some(chunk_pos) = next {
            self.settled.insert(chunk_pos);
            self.settle(world, chunk_pos);
        }
    }

    fn settle(&mut self, world: &World, chunk_pos: IVec2) {
        // Each part of the hash makes one independent choice.
        let [chance, place, pick, size] = self.homes.hash(chunk_pos).to_le_bytes().map(i32::from);
        let spot = chunk_pos * SIZE + 8 + IVec2::new(place & 15, place >> 4);
        let Some(ground) = ground(world, spot) else {
            return;
        };
        let grass = matches!(
            ground.block,
            Block::Grass | Block::ForestGrass | Block::DryGrass
        );
        let is_sea = ground.block == Block::Water
            && ground.pos.y >= SEA_LEVEL
            && world.block(ground.pos - IVec3::Y * 2) == Some(Block::Water);
        // A few can live off what grows among stones and sand.
        let bare = matches!(ground.block, Block::Sand | Block::Snow | Block::Gravel | Block::RedSoil);
        let (kind, count) = if is_sea && chance < 42 {
            (Kind::Swimmer, 3 + size % 4)
        } else if grass && (ground.is_under_leaves && chance < 60 || chance < 12) {
            (Kind::Flier, 2 + size % 3)
        } else if grass && chance < 95 || bare && ground.pos.y > SEA_LEVEL && chance < 26 {
            // Small ones like cover.
            let small = if ground.block == Block::ForestGrass { 120 } else { 80 };
            (if pick < small { Kind::Critter } else { Kind::Beast }, 2 + size % 4)
        } else {
            return;
        };

        let home = ground.pos.as_vec3() + Vec3::new(0.5, 1.0, 0.5);
        let home = match kind {
            Kind::Swimmer => home - Vec3::Y * 2.3,
            Kind::Flier => home + Vec3::Y * 1.5,
            _ => home,
        };
        for _ in 0..count {
            let mut offset = || ((next_random(&mut self.random) - 0.5) * 7.0) as i32;
            let offset = IVec2::new(offset(), offset());
            let position = home + Vec3::new(offset.x as f32, 0.0, offset.y as f32);
            let position = match kind {
                Kind::Swimmer | Kind::Flier => position,
                _ => match self::ground(world, spot + offset) {
                    Some(ground) if !ground.block.is_water() && !ground.block.is_lava() => {
                        position.with_y(ground.pos.y as f32 + 1.0)
                    }
                    _ => continue,
                },
            };
            let yaw = next_random(&mut self.random) * TAU;
            let Some(genes) = self.genes_for(world, kind, home) else {
                return;
            };
            let animal = Animal { kind, position, home, yaw, genes, grown: 1.0 };
            let mob = Mob::new(animal, &mut self.random);
            let is_wet = world.block(position.floor().as_ivec3()) == Some(Block::Water);
            if !mob.body.is_blocked(&|pos| world.space(pos)) && is_wet == kind.swims() {
                self.mobs.push(mob);
            }
        }
    }

    /// Gives the animal being pointed at a fright, and tells which one that was.
    pub fn hit(&mut self, eye: Vec3, direction: Vec3, reach: f32) -> Option<u32> {
        let hit = self
            .mobs
            .iter()
            .filter(|mob| mob.body.position.distance(eye) < reach + 2.0)
            .filter_map(|mob| Some((mob.hit_by(eye, direction)?, mob)))
            .filter(|(distance, _)| *distance <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let id = hit.map(|(_, mob)| mob.id)?;
        self.startle(id, eye);
        Some(id)
    }

    /// Frightens one animal, from wherever someone is standing.
    pub fn startle(&mut self, id: u32, from: Vec3) {
        let Some(mob) = self.mobs.iter_mut().find(|mob| mob.id == id) else {
            return;
        };
        mob.flee(from);
        if mob.body.on_ground {
            mob.body.velocity.y = 4.5;
        }
        let (kind, place) = (mob.kind, mob.body.position);
        if !matches!(mob.gait, Gait::Walk | Gait::Climb) && kind.has_evolved() {
            for mate in self.mobs.iter_mut().filter(|mate| mate.kind == kind && mate.body.position.distance(place) < STAMPEDE) {
                mate.flee(from);
            }
        }
    }

    /// Has everyone near something loud run away from it.
    pub fn scare(&mut self, point: Vec3, reach: f32) {
        for mob in &mut self.mobs {
            if mob.body.position.distance(point) < reach {
                mob.flee(point);
            }
        }
    }

    /// Whether an animal is in the way of a block.
    pub fn touches(&self, pos: IVec3) -> bool {
        self.mobs.iter().any(|mob| mob.body.touches(pos))
    }

    /// The models of all animals close enough to see.
    pub fn mesh(&self, viewer: Vec3) -> MeshData {
        let mut mesh = MeshData::default();
        for mob in &self.mobs {
            if mob.body.position.distance(viewer) < AWAKE_WITHIN {
                mob.add_to(&mut mesh);
            }
        }
        mesh
    }

    /// Puts someone new in a place, and tells whether there was room.
    pub fn spawn(&mut self, world: &World, kind: Kind, genes: Option<Genes>, position: Vec3, yaw: f32) -> bool {
        let Some(genes) = genes.or_else(|| self.genes_for(world, kind, position)) else {
            return false;
        };
        let animal = Animal { kind, position, home: position, yaw, genes, grown: 1.0 };
        let mob = Mob::new(animal, &mut self.random);
        let (body, space) = (&mob.body, |pos| world.space(pos));
        if !body.is_loaded(&space) || body.is_blocked(&space) {
            return false;
        }
        self.mobs.push(mob);
        true
    }

    /// Where some animal of a kind is.
    #[cfg(test)]
    pub fn find(&self, kind: Kind, near: Vec3) -> Option<Vec3> {
        self.mobs
            .iter()
            .filter(|mob| mob.kind == kind)
            .map(|mob| mob.middle())
            .find(|position| position.distance(near) < AWAKE_WITHIN)
    }

    #[cfg(test)]
    pub fn add(&mut self, kind: Kind, position: Vec3, yaw: f32, is_grazing: bool) {
        self.add_with(kind, Genes::PLAIN, position, yaw, is_grazing);
    }

    #[cfg(test)]
    pub fn add_with(&mut self, kind: Kind, genes: Genes, position: Vec3, yaw: f32, is_grazing: bool) {
        let animal = Animal { kind, position, home: position, yaw, genes, grown: 1.0 };
        let mut mob = Mob::new(animal, &mut self.random);
        (mob.is_grazing, mob.timer) = (is_grazing, 1000.0);
        self.mobs.push(mob);
    }
}

#[cfg(test)]
impl Mobs {
    /// Someone in the middle of a movement, for pictures.
    pub fn add_moving(&mut self, kind: Kind, genes: Genes, position: Vec3, yaw: f32, velocity: Vec3, on_ground: bool) {
        self.add_with(kind, genes, position, yaw, false);
        if let Some(mob) = self.mobs.last_mut() {
            (mob.body.velocity, mob.body.on_ground) = (velocity, on_ground);
            (mob.stride, mob.effort, mob.clock) = (0.9, 1.2, 0.35);
        }
    }
}

/// Places with plenty of dry land around them, nearest first.
#[cfg(test)]
pub fn inland(world: &World, count: usize) -> Vec<Vec3> {
    let start = world.start();
    let is_dry = |p: Vec3| world.surface(p.x as i32, p.z as i32) > SEA_LEVEL;
    (0..240)
        .map(|i| {
            let direction = Vec2::from_angle(i as f32 * 2.4) * (i as f32 * 30.0);
            start + Vec3::new(direction.x, 0.0, direction.y)
        })
        .filter(|&place| {
            (0..25).all(|i| {
                let offset = Vec3::new((i % 5 - 2) as f32, 0.0, (i / 5 - 2) as f32);
                is_dry(place + offset * 45.0)
            })
        })
        .take(count)
        .map(|p| p.with_y(world.surface(p.x as i32, p.z as i32) as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn load(world: &mut World, viewer: Vec3) {
        let mut last_change = Instant::now();
        let mut has_begun = false;
        let middle = IVec2::new(viewer.x as i32, viewer.z as i32).div_euclid(IVec2::splat(SIZE));
        let is_ready = |world: &World| {
            let mut around = (-SETTLE_RADIUS..=SETTLE_RADIUS)
                .flat_map(|z| (-SETTLE_RADIUS..=SETTLE_RADIUS).map(move |x| IVec2::new(x, z)));
            around.all(|offset| world.is_loaded(middle + offset))
        };
        while !has_begun || !is_ready(world) || last_change.elapsed() < Duration::from_secs(1) {
            if !world.update(viewer, 0.0).is_empty() {
                has_begun = true;
                last_change = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn animals_settle_once_and_stay_where_they_belong() {
        let mut world = World::new(crate::SEED);
        let start = world.start();
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        for viewer in inland(&world, 5).into_iter().chain([start]) {
            load(&mut world, viewer);
            for _ in 0..(2 * SETTLE_RADIUS + 1).pow(2) {
                mobs.settle_nearby(&world, viewer);
            }
            let settled = mobs.mobs.len();
            let clock = Instant::now();
            for _ in 0..60 * 40 {
                mobs.update(&world, &[viewer], false, 1.0 / 60.0);
            }
            println!("{settled} animals, {:?} per frame", clock.elapsed() / 2400);
            let expected = settled + mobs.births as usize - mobs.losses as usize;
            assert_eq!(mobs.mobs.len(), expected, "they settled twice");
            (mobs.births, mobs.losses) = (0, 0);
            for mob in mobs.mobs.iter().filter(|mob| mob.body.position.distance(viewer) < 100.0) {
                let position = mob.body.position;
                assert!(position.is_finite() && position.y > 2.0);
                let away = (position - mob.home).with_y(0.0).length();
                assert!(away < 60.0, "a {:?} strayed {away} blocks", mob.kind);
                let is_wet = world.is_underwater(mob.middle());
                if mob.kind.swims() {
                    // Some of them jump, but they always come down in the water again.
                    let falls_in = mob.gait == Gait::Leap && (1..5).any(|y| world.is_underwater(mob.middle() - Vec3::Y * y as f32));
                    assert!(is_wet || falls_in, "a fish left the water at {position}");
                }
            }
        }
        for kind in [Kind::Beast, Kind::Critter, Kind::Swimmer, Kind::Flier] {
            let count = mobs.mobs.iter().filter(|mob| mob.kind == kind).count();
            println!("{kind:?} count: {count}");
            assert!(count > 0, "no {kind:?} anywhere");
        }
        // They come back just as they were.
        let herds = mobs.herds();
        assert_eq!(Mobs::new(crate::SEED, herds.clone()).herds(), herds);
    }

    #[test]
    fn herds_raise_young_and_the_fittest_stay() {
        let mut world = World::new(crate::SEED);
        let place = inland(&world, 1)[0];
        load(&mut world, place);
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        let start = place + Vec3::new(0.5, 1.0, 0.5);
        let (temperature, humidity) = world.climate(start);
        let zone = Zone::new(temperature, humidity);
        let genes = mobs.life(&world).find(Kind::Beast, zone).unwrap().genes;
        // Some that don't belong here at all, far enough away from the player.
        let mut odd = genes;
        for gene in [Gene::Fur, Gene::Ears, Gene::Size, Gene::Light] {
            odd.0[gene as usize] = 255 - odd.0[gene as usize];
        }
        for i in 0..6 {
            mobs.add_with(Kind::Beast, if i % 2 == 0 { genes } else { odd }, start + Vec3::X * i as f32 * 0.4, 0.0, true);
        }
        let suits = |mobs: &Mobs| {
            let all = mobs.mobs.iter().filter(|mob| mob.kind == Kind::Beast);
            let (sum, count) = all.fold((0.0, 0.0), |(sum, count), mob| (sum + mobs.life.suits(Kind::Beast, mob.genes, zone), count + 1.0));
            sum / count
        };
        let before = suits(&mobs);
        let player = start + Vec3::new(60.0, 0.0, 0.0);
        for _ in 0..150 {
            // Only the births, without anyone walking off.
            for mob in &mut mobs.mobs {
                mob.set_grown(1.0);
            }
            mobs.breed(&world, &[player], BIRTH_INTERVAL + 1.0);
        }
        println!("{} born, {} lost, suited {before} before and {} after", mobs.births, mobs.losses, suits(&mobs));
        assert!(mobs.births > 100 && mobs.losses > 90 && mobs.mobs.len() <= MOST_IN_HERD);
        assert!(suits(&mobs) > before);
        let text = mobs.describe(start + Vec3::new(0.0, 0.5, 4.0), Vec3::NEG_Z, 6.0);
        println!("{text:?}");
        assert!(text.is_some_and(|text| text.contains("GRAZER")));
    }

    #[test]
    fn monsters_come_at_night_hunt_and_vanish_in_the_sun() {
        let mut world = World::new(crate::SEED);
        // Out in the open, and not on a tree or down in a ravine.
        let place = inland(&world, 12)
            .into_iter()
            .map(|place| place + Vec3::new(0.5, 1.0, 0.5))
            .find(|place| {
                load(&mut world, *place);
                let (x, z) = (place.x.floor() as i32, place.z.floor() as i32);
                (0..81).all(|i| {
                    let (x, z) = (x + i % 9 - 4, z + i / 9 - 4);
                    world.roof(x, z) == Some(world.surface(x, z) + 1)
                })
            })
            .expect("there's open ground somewhere");
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        let count = |mobs: &Mobs| mobs.mobs.iter().filter(|mob| mob.kind.is_monster()).count();
        // Whether one that throws has had someone to throw at for a while.
        let noticed = std::cell::Cell::new(false);
        let run = |mobs: &mut Mobs, seconds: u32| {
            let (mut blows, mut throws, mut most) = (0, 0, 0);
            for _ in 0..seconds * 60 {
                mobs.update(&world, &[place], false, 1.0 / 60.0);
                blows += mobs.take_blows().len();
                noticed.set(noticed.get() || mobs.mobs.iter().any(|mob| mob.kind.throws() && mob.prey.is_some() && mob.strike_timer < -3.0));
                throws += mobs.take_throws().len();
                most = most.max(count(mobs));
            }
            (blows, throws, most)
        };
        // Nothing comes to a world without danger, or by day.
        assert_eq!(run(&mut mobs, 60), (0, 0, 0));
        mobs.set_danger(true, false);
        assert_eq!(run(&mut mobs, 60).2, 0);
        mobs.set_danger(true, true);
        let clock = Instant::now();
        let (blows, throws, most) = run(&mut mobs, 180);
        println!("night: {blows} blows, {throws} stones, up to {most} monsters, {:?} per frame", clock.elapsed() / 10800);
        // Which ones come is up to chance.
        println!("one that could have thrown: {}", noticed.get());
        assert!(blows > 3 && (throws > 0 || !noticed.get()) && (1..=MOST_MONSTERS + 3).contains(&most));
        assert!(mobs.herds().animals.iter().all(|animal| !animal.kind.is_monster()));
        mobs.set_danger(true, false);
        run(&mut mobs, 12);
        println!("morning: {} left", count(&mobs));
        assert!(count(&mobs) <= 1);
    }

    #[test]
    fn wounds_add_up_and_leave_something_behind() {
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        mobs.add(Kind::Cow, Vec3::new(0.5, 70.0, 0.5), 0.0, true);
        mobs.add(Kind::Gloam, Vec3::new(5.5, 70.0, 0.5), 0.0, true);
        let eye = Vec3::new(0.5, 71.0, 3.0);
        let cow = mobs.aimed(eye, Vec3::NEG_Z, 4.0).unwrap();
        assert!(mobs.aimed(eye, Vec3::Z, 4.0).is_none());
        assert_eq!(mobs.hurt(cow, 25.0, eye), None);
        let loot = mobs.hurt(cow, 25.0, eye).unwrap();
        assert!(!loot.is_empty() && mobs.mobs.len() == 1);
        mobs.blast(Vec3::new(5.5, 71.0, 3.0), 9.0, |_| 100.0);
        assert!(mobs.mobs.is_empty());
    }

    /// Genes for getting about in some way.
    fn mover(kind: Kind, gait: Gait) -> Genes {
        let mut genes = Genes([100; crate::evolution::GENES]);
        let changes: &[(Gene, u8)] = match gait {
            Gait::Run => &[(Gene::Speed, 220), (Gene::Legs, 200), (Gene::Plumes, 20)],
            Gait::Hop => &[(Gene::Legs, 200), (Gene::Pairs, 10), (Gene::Speed, 60)],
            Gait::Climb => &[(Gene::Pairs, 250), (Gene::Bulk, 60)],
            Gait::Wing => &[(Gene::Plumes, 240), (Gene::Legs, 90)],
            Gait::Soar => &[(Gene::Plumes, 230)],
            Gait::Leap => &[(Gene::Speed, 220)],
            _ => &[],
        };
        for &(gene, value) in changes {
            genes.0[gene as usize] = value;
        }
        assert_eq!(genes.gait(kind), gait);
        genes
    }

    #[test]
    fn everyone_gets_about_in_their_own_way() {
        let mut world = World::new(crate::SEED);
        let place = inland(&world, 1)[0].floor();
        load(&mut world, place);
        // A floor of stone with a wall, high above everything.
        let floor = IVec3::new(place.x as i32, 170, place.z as i32);
        for i in 0..61 * 61 {
            let (x, z) = (i % 61 - 30, i / 61 - 30);
            assert!(world.place_at(floor + IVec3::new(x, 0, z), Block::Stone, |_| false));
            if z == -12 {
                for y in 1..=6 {
                    assert!(world.place_at(floor + IVec3::new(x, y, z), Block::Stone, |_| false));
                }
            }
        }
        let start = floor.as_vec3() + Vec3::new(0.5, 1.02, 0.5);
        let run = |mob: &mut Mob, seconds: f32, each: &mut dyn FnMut(&mut Mob)| {
            for _ in 0..(seconds * 60.0) as u32 {
                mob.update(&world, false, 0.0, 1.0 / 60.0, &mut 5);
                each(mob);
            }
        };
        let new = |kind, gait| {
            let animal = Animal { kind, position: start, home: start, yaw: 0.0, genes: mover(kind, gait), grown: 1.0 };
            Mob::new(animal, &mut 9)
        };

        // Away from someone behind them, at full speed.
        let mut speeds = Vec::new();
        for gait in [Gait::Walk, Gait::Run, Gait::Hop] {
            let mut mob = new(Kind::Beast, gait);
            run(&mut mob, 0.2, &mut |_| {});
            mob.flee(start + Vec3::Z);
            let (mut fastest, mut highest) = (0.0f32, 0.0f32);
            run(&mut mob, 1.2, &mut |mob| {
                fastest = fastest.max(mob.body.velocity.with_y(0.0).length());
                highest = highest.max(mob.body.position.y - start.y);
            });
            println!("{gait:?}: {fastest} blocks per second, up to {highest} high");
            speeds.push((fastest, highest));
        }
        assert!(speeds[1].0 > 8.0 && speeds[1].0 > speeds[0].0 + 2.0, "runners are the fastest");
        assert!(speeds[2].1 > 0.9 && speeds[0].1 < 0.2, "only hoppers leave the ground");

        let mut climber = new(Kind::Critter, Gait::Climb);
        let mut highest = 0.0f32;
        run(&mut climber, 14.0, &mut |mob| {
            (mob.is_moving, mob.timer) = (true, 1.0);
            if highest < 5.9 {
                mob.heading = 0.0;
            }
            highest = highest.max(mob.body.position.y - start.y);
        });
        println!("climbed {highest} up a wall of 6");
        assert!(highest > 5.9);

        // Birds go up, come down, and fly off when someone gets close.
        for (kind, gait) in [(Kind::Flier, Gait::Soar), (Kind::Flier, Gait::Flutter), (Kind::Beast, Gait::Wing)] {
            let mut bird = new(kind, gait);
            let (mut highest, mut down, mut up, mut away) = (0.0f32, 0, 0, 0.0f32);
            run(&mut bird, 240.0, &mut |mob| {
                highest = highest.max(mob.body.position.y - start.y);
                away = away.max((mob.body.position - start).with_y(0.0).length());
                if mob.body.on_ground { down += 1 } else { up += 1 }
            });
            println!("{gait:?}: up to {highest}, {away} away, {up} steps in the air and {down} on the ground");
            assert!(highest > 3.0 && down > 120 && up > 600 && away < 45.0);
            if gait == Gait::Soar {
                assert!(highest > 9.0);
            }
        }

        // One with wings comes down on someone who thought they were safe on a tower.
        let mut hunter = new(Kind::Stalker, Gait::Wing);
        let prey = start + Vec3::new(4.0, 7.0, 4.0);
        let (mut blows, mut highest) = (0, 0.0f32);
        run(&mut hunter, 30.0, &mut |mob| {
            mob.prey = Some((0, prey));
            highest = highest.max(mob.body.position.y - start.y);
            blows += mob.strike.take().is_some() as i32;
        });
        println!("{blows} blows from above, from up to {highest}");
        assert!((3..=12).contains(&blows) && highest > 8.0);
        let mut thrower = new(Kind::Spitter, Gait::Wing);
        let mut stones = 0;
        run(&mut thrower, 30.0, &mut |mob| {
            mob.prey = Some((0, start + Vec3::new(9.0, 0.0, 4.0)));
            stones += matches!(mob.strike.take(), Some(Strike::Throw(..))) as i32;
        });
        println!("{stones} stones from the air");
        assert!((5..=15).contains(&stones));
    }

    #[test]
    fn some_fish_jump() {
        let mut world = World::new(crate::SEED);
        let near = world.start();
        let is_deep = |world: &World, x: i32, z: i32| world.surface(x, z) < SEA_LEVEL - 6;
        let spot = (0..4000)
            .map(|i| near + Vec3::new((i as f32 * 2.4).cos(), 0.0, (i as f32 * 2.4).sin()) * i as f32 * 2.0)
            .find(|p| (0..25).all(|i| is_deep(&world, p.x as i32 + (i % 5 - 2) * 8, p.z as i32 + (i / 5 - 2) * 8)))
            .expect("there's a sea somewhere");
        load(&mut world, spot);
        let position = Vec3::new(spot.x.floor() + 0.5, SEA_LEVEL as f32 - 1.5, spot.z.floor() + 0.5);
        let animal = Animal { kind: Kind::Swimmer, position, home: position, yaw: 0.0, genes: mover(Kind::Swimmer, Gait::Leap), grown: 1.0 };
        let mut fish = Mob::new(animal, &mut 9);
        let (mut jumps, mut was_wet, mut dry) = (0, true, 0);
        let mut random = 5;
        for i in 0..60 * 120 {
            fish.update(&world, false, i as f32 / 60.0, 1.0 / 60.0, &mut random);
            let is_wet = world.is_underwater(fish.middle());
            jumps += (was_wet && !is_wet) as i32;
            dry += !is_wet as i32;
            was_wet = is_wet;
        }
        println!("{jumps} jumps in two minutes, {dry} steps out of the water");
        assert!(jumps >= 3 && dry < 60 * 60);
    }

    #[test]
    fn a_fright_makes_them_run() {
        let mut world = World::new(crate::SEED);
        let start = world.start();
        load(&mut world, start);
        let mut mobs = Mobs::new(crate::SEED, Herds::default());
        mobs.add(Kind::Hen, start + Vec3::new(0.5, 0.1, 0.5), 0.0, true);
        let (eye, target) = (start + Vec3::new(0.5, 1.0, 3.0), start + Vec3::new(0.5, 0.3, 0.5));
        let direction = (target - eye).normalize();
        assert!(mobs.hit(eye, -direction, 5.0).is_none() && mobs.hit(eye, direction, 1.0).is_none());
        assert!(mobs.hit(eye, direction, 5.0).is_some());
        for _ in 0..120 {
            mobs.mobs[0].update(&world, false, 0.0, 1.0 / 60.0, &mut 5);
        }
        let ran = mobs.mobs[0].body.position.distance(start + Vec3::new(0.5, 0.0, 0.5));
        println!("ran {ran} blocks");
        assert!(ran > 1.0);
    }
}
