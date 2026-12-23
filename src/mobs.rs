//! Animals: where they live, what they do all day, and what they look like.

use std::{collections::HashSet, f32::consts::TAU};

use glam::{IVec2, IVec3, Mat4, Vec2, Vec3};

use crate::{
    body::{Body, Glide},
    chunk::{Block, SIZE},
    geology::SEA_LEVEL,
    mesh::MeshData,
    noise::Noise,
    textures::Texture,
    world::{World, next_random},
};

/// Land this close gets its animals, in chunks. It only happens once for each chunk.
const SETTLE_RADIUS: i32 = 5;
/// Animals further away than this stand still and aren't drawn, in blocks.
const AWAKE_WITHIN: f32 = 120.0;
/// How far they stray from where they belong.
const ROAM: f32 = 14.0;
const GRAVITY: f32 = 28.0;
/// Enough to get up one block.
const JUMP_SPEED: f32 = 8.6;
/// How long a fright lasts, in seconds.
const FRIGHT: f32 = 4.0;
/// Seconds between fresh looks at how much daylight reaches an animal.
const LIGHT_INTERVAL: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cow,
    Sheep,
    Hen,
    Fish,
    Bee,
}

impl Kind {
    /// In the order of their numbers in saved worlds, so new ones go at the end.
    pub const ALL: [Kind; 5] = [Kind::Cow, Kind::Sheep, Kind::Hen, Kind::Fish, Kind::Bee];

    /// Half its width, and its height.
    fn size(self) -> (f32, f32) {
        match self {
            Kind::Cow => (0.42, 1.4),
            Kind::Sheep => (0.38, 1.1),
            Kind::Hen => (0.18, 0.7),
            Kind::Fish => (0.18, 0.3),
            Kind::Bee => (0.15, 0.3),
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
}

struct Mob {
    /// Different for everyone in a world.
    id: u32,
    /// Where it's going on the host's computer, for guests.
    glide: Glide,
    kind: Kind,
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
}

impl Mob {
    fn new(animal: Animal, random: &mut u32) -> Self {
        let (half_width, height) = animal.kind.size();
        next_random(random);
        Self {
            // The state of a random sequence like this one never repeats.
            id: *random,
            glide: Glide::new(animal.position),
            kind: animal.kind,
            body: Body::new(animal.position, half_width, height),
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
        }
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
        self.fear = FRIGHT;
        self.voice_timer = self.voice_timer.min(0.05);
        self.is_moving = true;
        self.is_grazing = false;
        let away = self.body.position - from;
        self.face(away);
        if self.kind == Kind::Bee {
            self.target = self.body.position + away.with_y(0.0).normalize_or_zero() * 8.0 + Vec3::Y * 2.0;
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
        self.body.lag *= (-14.0 * dt).exp();
        self.update_light(world, dt);
        if self.body.is_blocked(&space) {
            // Something appeared around it, so it works its way out.
            self.body.position.y += 8.0 * dt;
            self.body.velocity = Vec3::ZERO;
            return;
        }

        match self.kind {
            Kind::Fish => self.swim(world, time, dt, random),
            Kind::Bee => self.fly(world, rests, dt, random),
            _ => self.walk(world, dt, random),
        }

        self.animate(dt);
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
        self.stride = (self.stride + speed * dt * 5.0 / self.kind.size().1.max(0.5)) % TAU;
        let effort = (speed / self.kind.speed()).min(1.4);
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
        self.kind != Kind::Fish
    }

    fn middle(&self) -> Vec3 {
        self.body.position + Vec3::Y * self.body.height * 0.5
    }

    fn walk(&mut self, world: &World, dt: f32, random: &mut u32) {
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
        }
        let is_swimming = world.is_underwater(self.middle());
        if self.is_moving && !is_swimming && self.body.on_ground && !self.is_safe_ahead(world) {
            // Turn away from cliffs and water.
            self.heading += 1.2 + next_random(random);
            self.yaw = self.heading;
            self.body.velocity = Vec3::ZERO;
        }

        let speed = match (self.is_moving || is_swimming, self.fear > 0.0) {
            (false, _) => 0.0,
            (true, false) => self.kind.speed(),
            (true, true) => self.kind.speed() * 3.2,
        };
        let grip = if self.body.on_ground { 10.0 } else { 3.0 };
        let change = self.ahead() * speed - self.body.velocity.with_y(0.0);
        self.body.velocity += change * (1.0 - (-grip * dt).exp());
        let was_on_ground = self.body.on_ground;
        if is_swimming {
            self.body.velocity.y += (2.2 - self.body.velocity.y) * (1.0 - (-5.0 * dt).exp());
        } else {
            // Hens flutter down.
            let fastest = if self.kind == Kind::Hen { 2.6 } else { 45.0 };
            self.body.velocity.y = (self.body.velocity.y - GRAVITY * dt).max(-fastest);
        }
        let bumped = self.travel(world, dt);
        if bumped && (was_on_ground || is_swimming) && self.is_moving {
            let feet = self.body.position + self.ahead() * (self.body.half_width + 0.4);
            let above = (feet + Vec3::Y * 1.1).floor().as_ivec3();
            if is_swimming || matches!(world.space(above), Some((_, 0))) {
                self.body.velocity.y = JUMP_SPEED;
            } else {
                self.heading += 1.8 + next_random(random);
            }
        }
    }

    /// Whether there's ground not too far down in front of it.
    fn is_safe_ahead(&self, world: &World) -> bool {
        let front = self.body.position + self.ahead() * (self.body.half_width + 0.5);
        let feet = (front + Vec3::Y * 0.1).floor().as_ivec3();
        for y in (feet.y - 3..=feet.y + 1).rev() {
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
            self.body.velocity.y -= GRAVITY * dt;
            self.travel(world, dt);
            return;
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
        let speed = self.kind.speed() * if self.fear > 0.0 { 3.0 } else { 1.0 };
        let mut climb = (self.clock * 0.6).sin() * 0.35;
        if !is_deep(middle + Vec3::Y * 0.6) {
            climb = -0.5;
        } else if !is_deep(middle - Vec3::Y * 0.6) {
            climb = 0.4;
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
        let speed = self.kind.speed() * if self.fear > 0.0 { 2.2 } else { 1.0 };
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
        let step = self.stride.sin() * self.effort * 0.55;
        // Something that hangs from a joint and swings forwards by `angle`.
        let hinged = |joint: Vec3, angle: f32| {
            body * Mat4::from_translation(joint) * Mat4::from_rotation_x(angle)
        };
        let mut add = |transform: Mat4, a: [f32; 3], b: [f32; 3], textures: [Texture; 6]| {
            let (a, b) = (Vec3::from(a), Vec3::from(b));
            mesh.add_box(transform, a.min(b), a.max(b), textures, light);
        };
        let wrap = |texture| [texture; 6];
        // The same all over, except for the face.
        let faced = |texture, face| [texture, texture, texture, texture, texture, face];

        match self.kind {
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

pub struct Mobs {
    mobs: Vec<Mob>,
    settled: HashSet<IVec2>,
    /// Decides which animals live where.
    homes: Noise,
    clock: f32,
    random: u32,
    /// Who has made a sound and where, until someone asks.
    voices: Vec<(Kind, Vec3)>,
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
        }
    }

    /// The sounds that animals made since the last time this was asked.
    pub fn take_voices(&mut self) -> Vec<(Kind, Vec3)> {
        std::mem::take(&mut self.voices)
    }

    /// Everything worth keeping for next time.
    pub fn herds(&self) -> Herds {
        let animals = self.mobs.iter().map(|mob| Animal {
            kind: mob.kind,
            position: mob.body.position,
            home: mob.home,
            yaw: mob.yaw,
        });
        Herds {
            animals: animals.collect(),
            settled: self.settled.clone(),
        }
    }

    pub fn update(&mut self, world: &World, players: &[Vec3], rests: bool, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        self.clock += dt;
        for &player in players {
            self.settle_nearby(world, player);
        }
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
            mob.update(world, rests, self.clock, dt, &mut self.random);
            if mob.speaks(dt, &mut self.random) && self.voices.len() < 32 {
                self.voices.push((mob.kind, mob.middle()));
            }
        }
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
            })
            .collect()
    }

    /// Takes over what the host sees. Animals that aren't there are too far away to matter.
    pub fn set_sightings(&mut self, sightings: &[Sighting]) {
        self.mobs
            .retain(|mob| sightings.iter().any(|sighting| sighting.id == mob.id));
        for sighting in sightings {
            let known = self.mobs.iter().position(|mob| mob.id == sighting.id);
            let i = known.unwrap_or_else(|| {
                let animal = Animal {
                    kind: sighting.kind,
                    position: sighting.position,
                    home: sighting.position,
                    yaw: sighting.yaw,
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
        }
    }

    /// Moves everyone along to where the host saw them, instead of letting them decide.
    pub fn follow(&mut self, world: &World, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        for mob in &mut self.mobs {
            mob.follow(world, dt);
            if mob.speaks(dt, &mut self.random) && self.voices.len() < 32 {
                self.voices.push((mob.kind, mob.middle()));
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
            && ground.pos.y == SEA_LEVEL
            && world.block(ground.pos - IVec3::Y * 2) == Some(Block::Water);
        let (kind, count) = if is_sea && chance < 42 {
            (Kind::Fish, 3 + size % 4)
        } else if grass && ground.is_under_leaves && chance < 80 {
            (Kind::Bee, 2 + size % 3)
        } else if grass && chance < 95 {
            let (temperature, _) = world.climate(ground.pos.as_vec3());
            let kind = match pick {
                // Wool is best where it's cold, and hens like cover.
                0..120 if temperature < 6.0 => Kind::Sheep,
                0..90 if ground.block == Block::ForestGrass => Kind::Hen,
                0..60 => Kind::Hen,
                60..130 if ground.block == Block::Grass => Kind::Sheep,
                _ => Kind::Cow,
            };
            (kind, 2 + size % 4)
        } else {
            return;
        };

        let home = ground.pos.as_vec3() + Vec3::new(0.5, 1.0, 0.5);
        let home = match kind {
            Kind::Fish => home - Vec3::Y * 2.3,
            Kind::Bee => home + Vec3::Y * 1.5,
            _ => home,
        };
        for _ in 0..count {
            let mut offset = || ((next_random(&mut self.random) - 0.5) * 7.0) as i32;
            let offset = IVec2::new(offset(), offset());
            let position = home + Vec3::new(offset.x as f32, 0.0, offset.y as f32);
            let position = match kind {
                Kind::Fish | Kind::Bee => position,
                _ => match self::ground(world, spot + offset) {
                    Some(ground) if !ground.block.is_water() && !ground.block.is_lava() => {
                        position.with_y(ground.pos.y as f32 + 1.0)
                    }
                    _ => continue,
                },
            };
            let yaw = next_random(&mut self.random) * TAU;
            let animal = Animal {
                kind,
                position,
                home,
                yaw,
            };
            let mob = Mob::new(animal, &mut self.random);
            let is_wet = world.block(position.floor().as_ivec3()) == Some(Block::Water);
            if !mob.body.is_blocked(&|pos| world.space(pos)) && is_wet == (kind == Kind::Fish) {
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
        if let Some(mob) = self.mobs.iter_mut().find(|mob| mob.id == id) {
            mob.flee(from);
            if mob.body.on_ground {
                mob.body.velocity.y = 4.5;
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
        let animal = Animal {
            kind,
            position,
            home: position,
            yaw,
        };
        let mut mob = Mob::new(animal, &mut self.random);
        (mob.is_grazing, mob.timer) = (is_grazing, 1000.0);
        self.mobs.push(mob);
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
            assert_eq!(mobs.mobs.len(), settled, "they settled twice");
            for mob in mobs.mobs.iter().filter(|mob| mob.body.position.distance(viewer) < 100.0) {
                let position = mob.body.position;
                assert!(position.is_finite() && position.y > 2.0);
                let away = (position - mob.home).with_y(0.0).length();
                assert!(away < 60.0, "a {:?} strayed {away} blocks", mob.kind);
                let is_wet = world.is_underwater(mob.middle());
                if mob.kind == Kind::Fish {
                    assert!(is_wet, "a fish left the water at {position}");
                }
            }
        }
        for kind in Kind::ALL {
            let count = mobs.mobs.iter().filter(|mob| mob.kind == kind).count();
            println!("{kind:?} count: {count}");
            assert!(count > 0, "no {kind:?} anywhere");
        }
        // They come back just as they were.
        let herds = mobs.herds();
        assert_eq!(Mobs::new(crate::SEED, herds.clone()).herds(), herds);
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
