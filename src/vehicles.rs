//! Things to ride in: a buggy, a sailing boat, a plane and a rocket. Whoever drives one works out where it
//! goes on their own computer, so that it responds at once. The host looks after all others.

use std::f32::consts::{PI, TAU};

use glam::{IVec3, Mat4, Vec2, Vec3};

use crate::{
    body::{Body, Glide},
    chunk::Block,
    mesh::MeshData,
    net::{HOST, PeerId},
    save::{Reader, put_u32},
    shape::{self, CELLS},
    textures::Texture,
    water::LAKE_LEVEL,
};

/// How a guest knows itself, and everyone else in a seat. Only the host knows who they are.
const MYSELF: PeerId = PeerId::MAX;
const SOMEONE: PeerId = PeerId::MAX - 1;
/// Most vehicles in one world.
const MOST: usize = 64;
/// How far away they can still be seen, in blocks.
const SEEN_FROM: f32 = 220.0;
/// Height of the hips of someone who stands.
const HIPS: f32 = 0.72;
const LIGHT_INTERVAL: f32 = 0.4;
/// How far a lump of coal gets you, as a share of a full tank.
const LUMP: f32 = 0.25;

const GRAVITY: f32 = 24.0;
/// The buggy: distance between its axles, top speeds, pull of the engine and the brakes.
const WHEELBASE: f32 = 1.8;
const BUGGY_SPEED: f32 = 19.0;
const REVERSE_SPEED: f32 = 6.0;
const ENGINE: f32 = 10.0;
const BRAKES: f32 = 20.0;
const WHEEL_RADIUS: f32 = 0.36;
/// The boat: how fast it can be rowed, and how deep it sits in the water.
const ROWING_SPEED: f32 = 7.0;
const DRAFT: f32 = 0.3;
/// The plane: the speed at which its wings carry it, the pull of the propeller, and the drag, which
/// together make its top speed 30 blocks per second.
const LIFT_SPEED: f32 = 13.0;
const STALL_SPEED: f32 = 9.5;
const THRUST: f32 = 11.0;
const DRAG: f32 = 0.0122;
/// The rocket: its push, the fastest it climbs and comes down, and how high up space begins.
const LIFTOFF: f32 = 32.0;
const CLIMB_SPEED: f32 = 48.0;
const DESCENT_SPEED: f32 = 8.5;
pub const SPACE: f32 = 420.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Buggy,
    Boat,
    Plane,
    Rocket,
}

impl Kind {
    /// In the order of their numbers in saved worlds, so new ones go at the end.
    pub const ALL: [Kind; 4] = [Kind::Buggy, Kind::Boat, Kind::Plane, Kind::Rocket];

    pub fn name(self) -> &'static str {
        ["BUGGY", "BOAT", "PLANE", "ROCKET"][self as usize]
    }

    /// What it's carried around as.
    pub fn kit(self) -> Block {
        [Block::BuggyKit, Block::BoatKit, Block::PlaneKit, Block::RocketKit][self as usize]
    }

    pub fn of_kit(block: Block) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.kit() == block)
    }

    pub fn has_engine(self) -> bool {
        self != Kind::Boat
    }

    pub fn help(self) -> &'static str {
        match self {
            Kind::Buggy => "W S AND A D TO DRIVE - SPACE IS THE HANDBRAKE - X TO GET OUT",
            Kind::Boat => "W S TO ROW - A D TO STEER - WIND FROM BEHIND HELPS - X TO GET OUT",
            Kind::Plane => "HOLD W FOR SPEED - THEN LOOK UP TO FLY - X TO GET OUT",
            Kind::Rocket => "HOLD W TO CLIMB TO THE STARS - SPACE TO DRIFT WHERE YOU LOOK - X TO GET OUT",
        }
    }

    /// Half its width, and its height, for bumping into things.
    fn size(self) -> (f32, f32) {
        match self {
            Kind::Buggy => (0.8, 1.3),
            Kind::Boat => (0.7, 0.8),
            Kind::Plane => (0.7, 1.4),
            Kind::Rocket => (0.6, 3.3),
        }
    }

    /// Where the hips of the driver and the passenger are.
    fn seats(self) -> [Vec3; 2] {
        match self {
            Kind::Buggy => [Vec3::new(-0.3, 0.62, 0.2), Vec3::new(0.3, 0.62, 0.2)],
            Kind::Boat => [Vec3::new(0.0, 0.55, 0.7), Vec3::new(0.0, 0.55, -0.55)],
            Kind::Plane => [Vec3::new(0.0, 0.62, -0.15), Vec3::new(0.0, 0.62, 0.75)],
            Kind::Rocket => [Vec3::new(0.0, 1.3, -0.1), Vec3::new(0.0, 1.0, 0.15)],
        }
    }
}

/// What the driver does.
#[derive(Clone, Copy, Debug, Default)]
pub struct Drive {
    pub ahead: f32,
    pub turn: f32,
    pub handbrake: bool,
    /// Where the driver looks, which is where a plane goes.
    pub look_yaw: f32,
    pub look_pitch: f32,
    /// Whether the engine uses up fuel.
    pub burns: bool,
    /// Whether a rocket stays where it is, while its driver looks at the star map.
    pub hovers: bool,
}

/// What's worth keeping about a vehicle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parked {
    pub kind: Kind,
    pub position: Vec3,
    pub yaw: f32,
    pub fuel: f32,
}

impl Parked {
    pub fn put(&self, bytes: &mut Vec<u8>) {
        bytes.push(self.kind as u8);
        for number in self.position.to_array().into_iter().chain([self.yaw, self.fuel]) {
            bytes.extend(number.to_le_bytes());
        }
    }

    pub fn read(reader: &mut Reader) -> Option<Self> {
        let [kind] = reader.take()?;
        Some(Self {
            kind: *Kind::ALL.get(kind as usize)?,
            position: Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?),
            yaw: reader.f32()?,
            fuel: reader.f32()?.clamp(0.0, 1.0),
        })
    }
}

/// A vehicle as others are told about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    id: u32,
    kind: Kind,
    pub position: Vec3,
    yaw: f32,
    pitch: f32,
    roll: f32,
    fuel: f32,
    /// For both seats: nobody, whoever gets told about it, or someone else.
    seats: [u8; 2],
}

impl Sight {
    pub fn put(&self, bytes: &mut Vec<u8>) {
        put_u32(bytes, self.id);
        bytes.push(self.kind as u8);
        let angles = [self.yaw, self.pitch, self.roll, self.fuel];
        for number in self.position.to_array().into_iter().chain(angles) {
            bytes.extend(number.to_le_bytes());
        }
        bytes.extend(self.seats);
    }

    pub fn read(reader: &mut Reader) -> Option<Self> {
        let id = reader.u32()?;
        let [kind] = reader.take()?;
        Some(Self {
            id,
            kind: *Kind::ALL.get(kind as usize)?,
            position: Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?),
            yaw: reader.f32()? % TAU,
            pitch: reader.f32()?.clamp(-PI, PI),
            roll: reader.f32()?.clamp(-PI, PI),
            fuel: reader.f32()?.clamp(0.0, 1.0),
            seats: reader.take()?,
        })
    }
}

/// The shortest way from one angle to another.
fn turn_between(from: f32, to: f32) -> f32 {
    (to - from + PI).rem_euclid(TAU) - PI
}

fn heading(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(pitch.cos() * yaw.sin(), pitch.sin(), -pitch.cos() * yaw.cos())
}

/// Moves a number towards another by at most some step.
fn towards(from: f32, to: f32, step: f32) -> f32 {
    from + (to - from).clamp(-step, step)
}

pub struct Vehicle {
    id: u32,
    pub kind: Kind,
    body: Body,
    pub yaw: f32,
    pitch: f32,
    roll: f32,
    /// How far the wheels let it sink below or rise above the body, on uneven ground.
    rise: f32,
    pub fuel: f32,
    throttle: f32,
    riders: [Option<PeerId>; 2],
    /// Where it's going according to another computer.
    glide: Glide,
    goal: [f32; 3],
    /// Turns of the wheels or propeller or strokes of the oars, and how far the front wheels turn.
    spin: f32,
    steer: f32,
    clock: f32,
    daylight: f32,
    light_timer: f32,
    gravity: f32,
}

impl Vehicle {
    fn new(id: u32, parked: Parked) -> Self {
        let Parked { kind, position, yaw, fuel } = parked;
        let (half_width, height) = kind.size();
        let mut body = Body::new(position, half_width, height);
        if kind.has_engine() {
            // Wheels this big go up a whole block.
            body.ledge = CELLS;
        }
        Self {
            id,
            kind,
            body,
            yaw,
            pitch: 0.0,
            roll: 0.0,
            rise: 0.0,
            fuel,
            throttle: 0.0,
            riders: [None; 2],
            glide: Glide::new(position),
            goal: [yaw, 0.0, 0.0],
            spin: 0.0,
            steer: 0.0,
            clock: id as f32,
            daylight: 1.0,
            light_timer: 0.0,
            gravity: 1.0,
        }
    }

    pub fn position(&self) -> Vec3 {
        self.body.position
    }

    /// Blocks per second.
    pub fn speed(&self) -> f32 {
        self.body.velocity.length()
    }

    fn transform(&self) -> Mat4 {
        Mat4::from_translation(self.body.position + Vec3::Y * (self.rise - self.body.lag))
            * Mat4::from_rotation_y(-self.yaw)
            * Mat4::from_rotation_x(self.pitch)
            * Mat4::from_rotation_z(-self.roll)
    }

    /// Where the feet of someone in a seat would be if they stood up straight.
    pub fn seat(&self, i: usize) -> Vec3 {
        self.transform().transform_point3(self.kind.seats()[i]) - Vec3::Y * HIPS
    }

    /// Moves on by itself, or as its driver wants. Gives how badly it ran into something.
    fn simulate(
        &mut self,
        space: &impl Fn(IVec3) -> Option<(Block, u64)>,
        drive: Option<Drive>,
        wind: Vec2,
        pull: Vec3,
        dt: f32,
    ) -> f32 {
        if !self.body.is_loaded(space) {
            return 0.0;
        }
        self.body.lag *= (-12.0 * dt).exp();
        if self.body.is_blocked(space) {
            // Something appeared around it, so it works free.
            self.body.position.y += 5.0 * dt;
            self.body.velocity = Vec3::ZERO;
            return 0.0;
        }
        self.body.velocity += pull * dt;
        let has_driver = drive.is_some();
        let mut drive = drive.unwrap_or(Drive { look_yaw: self.yaw, ..Drive::default() });
        let has_power = !drive.burns || self.fuel > 0.0;
        if !has_power && self.kind.has_engine() {
            drive.ahead = drive.ahead.min(0.0);
        }
        match self.kind {
            Kind::Buggy => self.drive_buggy(space, drive, has_driver, dt),
            Kind::Boat => self.sail(space, drive, has_driver, wind, dt),
            Kind::Rocket => self.lift_off(drive, has_driver, has_power, dt),
            Kind::Plane => {
                self.fly(drive, has_driver, has_power, wind, dt);
                let middle = (self.body.position + Vec3::Y * 0.5).floor().as_ivec3();
                if space(middle).is_some_and(|(block, _)| block.is_water()) {
                    // The engine drowns, and it floats like a cork.
                    self.throttle = 0.0;
                    self.body.velocity *= (-3.0 * dt).exp();
                    self.body.velocity.y += GRAVITY * 0.8 * dt;
                }
            }
        }
        if drive.burns && !drive.hovers {
            let use_of_fuel = match self.kind {
                Kind::Buggy => drive.ahead.abs() / 480.0,
                Kind::Boat => 0.0,
                Kind::Plane => self.throttle / 420.0,
                Kind::Rocket => self.throttle / 60.0,
            };
            self.fuel = (self.fuel - use_of_fuel * dt).max(0.0);
        }

        let before = self.body.velocity;
        self.body.travel(space, before * dt, true);
        let lost = before - self.body.velocity;
        if !matches!(self.kind, Kind::Boat | Kind::Rocket) {
            self.settle(space, dt);
        }
        // Walls stop it dead, and hard landings go through the seat.
        (lost.with_y(0.0).length() - 7.0).max(lost.y.abs() - 10.0).max(0.0)
    }

    fn drive_buggy(&mut self, space: &impl Fn(IVec3) -> Option<(Block, u64)>, drive: Drive, has_driver: bool, dt: f32) {
        self.steer = towards(self.steer, drive.turn, 5.0 * dt);
        let block = |up: f32| {
            let pos = (self.body.position + Vec3::Y * up).floor().as_ivec3();
            space(pos).map_or(Block::Air, |(block, _)| block)
        };
        let is_wet = block(0.5).is_water();
        // How well tyres hold on to it, and how much it slows them down.
        let (grip, softness) = match block(-0.1) {
            Block::Ice => (1.6, 0.2),
            Block::Snow => (4.5, 1.6),
            Block::Sand | Block::Gravel | Block::Peat | Block::Clay => (7.0, 1.8),
            ground if ground.is_loose() => (10.0, 1.0),
            _ => (13.0, 0.6),
        };
        self.body.velocity.y -= GRAVITY * self.gravity * dt;
        if is_wet {
            self.body.velocity *= (-2.5 * dt).exp();
        }
        if !self.body.on_ground {
            return;
        }
        let ahead = heading(self.yaw, 0.0);
        let along = self.body.velocity.dot(ahead);
        let is_braking = drive.ahead * along < -0.5 && along.abs() > 0.5;
        let engine = if is_wet { ENGINE * 0.2 } else { ENGINE.min(grip) };
        let mut change = match drive.ahead {
            _ if is_braking => -along.signum() * BRAKES.min(grip * 1.4) * dt,
            push if push > 0.0 => engine * push * (1.0 - along / BUGGY_SPEED).max(0.0) * dt,
            push => engine * 0.7 * push * (1.0 + along / REVERSE_SPEED).max(0.0) * dt,
        };
        // Rolling, the wind, and a parked one stays where it is.
        let mut resistance = softness + 0.01 * along * along;
        if drive.handbrake || !has_driver {
            resistance += BRAKES.min(grip) * 0.6;
        }
        change -= along.signum() * (resistance * dt).min(along.abs());
        self.body.velocity += ahead * change;

        // Turning needs grip, so the faster it goes, the wider the bend.
        let wanted = along * (self.steer * 0.6).tan() / WHEELBASE;
        let most = grip / along.abs().max(1.0);
        self.yaw = (self.yaw + wanted.clamp(-most, most) * dt) % TAU;
        let side = Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin());
        let slip = self.body.velocity.dot(side);
        // The handbrake locks the back wheels, and then it slides.
        let hold = if drive.handbrake { grip * 0.35 } else { grip * 1.8 };
        self.body.velocity -= side * slip.clamp(-hold * dt, hold * dt);
        self.spin += along / WHEEL_RADIUS * dt;
    }

    fn sail(
        &mut self,
        space: &impl Fn(IVec3) -> Option<(Block, u64)>,
        drive: Drive,
        has_driver: bool,
        wind: Vec2,
        dt: f32,
    ) {
        let depth = water_level(space, self.body.position).map_or(0.0, |level| level - self.body.position.y);
        // It's pushed up by as much water as it pushes away.
        let float = GRAVITY * (depth / DRAFT).clamp(0.0, 2.5);
        self.body.velocity.y += (float - GRAVITY) * dt;
        let ahead = heading(self.yaw, 0.0);
        let side = Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin());
        let (along, across) = (self.body.velocity.dot(ahead), self.body.velocity.dot(side));
        self.steer = towards(self.steer, drive.turn, 3.0 * dt);
        if depth > 0.03 {
            self.body.velocity.y *= (-3.5 * dt).exp();
            let mut change = 4.5 * drive.ahead * (1.0 - along * drive.ahead / ROWING_SPEED).max(0.0);
            let behind = wind.dot(Vec2::new(ahead.x, ahead.z));
            if has_driver && drive.ahead >= 0.0 {
                // The sail only catches wind that's faster than the boat.
                change += 0.35 * (behind - along).max(0.0);
            }
            change -= along * (0.25 + 0.02 * along.abs());
            self.body.velocity += ahead * change * dt;
            // The keel keeps it from drifting sideways.
            self.body.velocity -= side * across * (1.0 - (-2.5 * dt).exp());
            let turn = self.steer * (0.35 + 0.1 * along.abs()).min(1.0);
            self.yaw = (self.yaw + turn * dt) % TAU;
        } else if self.body.on_ground {
            // On land it can only be shoved along.
            let goal = ahead * drive.ahead * 1.5;
            let change = (goal - self.body.velocity.with_y(0.0)) * (1.0 - (-8.0 * dt).exp());
            self.body.velocity += change;
            self.yaw = (self.yaw + self.steer * 0.6 * dt) % TAU;
        }
        self.clock += dt;
        let waves = if depth > 0.03 { 0.02 + 0.0025 * wind.length().min(25.0) } else { 0.0 };
        self.pitch = (self.clock * 1.3).sin() * waves + 0.01 * along.max(0.0);
        self.roll = (self.clock * 0.9 + 1.0).sin() * waves * 1.4 + self.steer * 0.015 * along;
        self.spin += drive.ahead * 3.6 * dt;
    }

    /// Straight up on a pillar of fire, and down again on a small one.
    fn lift_off(&mut self, drive: Drive, has_driver: bool, has_power: bool, dt: f32) {
        if drive.hovers {
            (self.throttle, self.body.velocity) = (0.3, Vec3::ZERO);
            self.clock += dt;
            return;
        }
        let goal = if has_driver && has_power && drive.ahead > 0.0 { 1.0 } else { 0.0 };
        self.throttle = towards(self.throttle, goal, 1.4 * dt);
        let climb = self.body.velocity.y + (LIFTOFF * self.throttle - GRAVITY * 0.5) * dt;
        // It always keeps just enough for a soft landing.
        self.body.velocity.y = climb.clamp(-DESCENT_SPEED, CLIMB_SPEED);
        let drifts = drive.handbrake && has_driver && !self.body.on_ground;
        let drift = if drifts { heading(drive.look_yaw, 0.0) * 11.0 } else { Vec3::ZERO };
        let change = (drift - self.body.velocity.with_y(0.0)) * (1.0 - (-2.0 * dt).exp());
        self.body.velocity += change;
        self.yaw = (self.yaw + drive.turn * dt) % TAU;
        self.clock += dt;
    }

    fn fly(&mut self, drive: Drive, has_driver: bool, has_power: bool, wind: Vec2, dt: f32) {
        self.throttle = if has_driver && has_power {
            (self.throttle + drive.ahead * 0.8 * dt).clamp(0.0, 1.0)
        } else {
            towards(self.throttle, 0.0, dt)
        };
        let nose = heading(self.yaw, self.pitch);
        let speed = self.body.velocity.dot(nose).max(0.0);
        // Share of the weight that the wings carry.
        let lift = (speed / LIFT_SPEED).min(1.0).powi(2);
        let is_down = self.body.on_ground;
        let velocity = &mut self.body.velocity;
        *velocity += nose * THRUST * self.throttle * dt;
        *velocity -= *velocity * velocity.length() * DRAG * dt;
        *velocity -= Vec3::Y * GRAVITY * 0.6 * self.gravity * (1.0 - lift) * dt;
        // Climbing costs speed, and diving gives it back.
        *velocity -= nose * 9.0 * nose.y * lift * dt;
        // The air makes it go where the nose points.
        let sideways = *velocity - nose * velocity.dot(nose);
        *velocity -= sideways * (1.0 - (-2.6 * lift * dt).exp());
        let turn = turn_between(self.yaw, drive.look_yaw);
        if is_down {
            let stop = if drive.ahead < 0.0 || !has_driver { 9.0 } else { 0.7 };
            let flat = velocity.with_y(0.0);
            *velocity -= flat.clamp_length_max(stop * dt);
            let side = Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin());
            *velocity -= side * velocity.dot(side) * (1.0 - (-8.0 * dt).exp());
            // Something has to keep it pressed to the ground until it's fast enough.
            velocity.y -= 1.0 * dt;
            if has_driver {
                self.yaw += turn.clamp(-1.4 * dt, 1.4 * dt) * (speed / 4.0).min(1.0);
            }
            self.roll *= (-6.0 * dt).exp();
            if speed > LIFT_SPEED * 0.85 && has_driver && drive.look_pitch > 0.05 {
                self.pitch = towards(self.pitch, drive.look_pitch.min(0.5), 0.9 * dt);
                velocity.y = velocity.y.max(1.5);
            }
        } else {
            velocity.x += wind.x * 0.05 * dt;
            velocity.z += wind.y * 0.05 * dt;
            let control = lift.max(0.15);
            let goal = match () {
                // Too slow to stay up, so the nose drops until it isn't.
                _ if speed < STALL_SPEED => -0.55,
                _ if has_driver => drive.look_pitch.clamp(-1.2, 0.8),
                _ => -0.2,
            };
            self.pitch = towards(self.pitch, goal, 1.1 * control * dt);
            let rate = if has_driver { (turn * 2.0).clamp(-1.2, 1.2) * control } else { 0.0 };
            self.yaw += rate * dt;
            self.roll += (rate * 0.75 - self.roll) * (1.0 - (-4.0 * dt).exp());
        }
        self.yaw %= TAU;
        self.spin += (self.throttle * 40.0 + speed * 0.4) * dt;
    }

    /// Leans it the way the ground does, as if each wheel stood on it.
    fn settle(&mut self, space: &impl Fn(IVec3) -> Option<(Block, u64)>, dt: f32) {
        let ahead = heading(self.yaw, 0.0);
        let side = Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin());
        let blend = 1.0 - (-9.0 * dt).exp();
        if !self.body.on_ground {
            self.rise -= self.rise * blend;
            return;
        }
        let floor = |offset: Vec3| floor_below(space, self.body.position + offset);
        let (front, back) = (floor(ahead * 0.9), floor(-ahead * 0.9));
        let (left, right) = (floor(-side * 0.7), floor(side * 0.7));
        let is_taking_off = self.kind == Kind::Plane && self.speed() > LIFT_SPEED * 0.85;
        if !is_taking_off {
            self.pitch += ((front - back).atan2(1.8) - self.pitch) * blend;
        }
        self.roll += ((left - right).atan2(1.4) - self.roll) * blend;
        let rise = ((front + back) * 0.5 - self.body.position.y).clamp(-0.8, 0.5);
        self.rise += (rise - self.rise) * blend;
    }

    /// Follows what another computer says about it.
    fn follow(&mut self, dt: f32) {
        let before = self.body.position;
        self.body.position = self.glide.step(dt);
        if dt <= 0.0 {
            return;
        }
        let velocity = (self.body.position - before) / dt;
        self.body.velocity += (velocity - self.body.velocity) * (1.0 - (-10.0 * dt).exp());
        let blend = 1.0 - (-16.0 * dt).exp();
        self.yaw += turn_between(self.yaw, self.goal[0]) * blend;
        self.pitch += (self.goal[1] - self.pitch) * blend;
        self.roll += (self.goal[2] - self.roll) * blend;
        let along = self.body.velocity.dot(heading(self.yaw, 0.0));
        self.spin += dt * match self.kind {
            Kind::Buggy => along / WHEEL_RADIUS,
            Kind::Boat => (along * 0.6).min(3.6),
            Kind::Plane if self.riders[0].is_some() => 20.0 + along,
            Kind::Plane => along * 0.4,
            Kind::Rocket => 0.0,
        };
        if self.kind == Kind::Rocket {
            self.clock += dt;
            self.throttle = if self.body.velocity.y > 2.0 { 1.0 } else { 0.0 };
        }
    }

    fn sight(&self, seats: [u8; 2]) -> Sight {
        Sight {
            id: self.id,
            kind: self.kind,
            position: self.body.position + Vec3::Y * (self.rise - self.body.lag),
            yaw: self.yaw,
            pitch: self.pitch,
            roll: self.roll,
            fuel: self.fuel,
            seats,
        }
    }

    fn show(&mut self, sight: &Sight) {
        self.glide.aim(sight.position);
        self.goal = [sight.yaw, sight.pitch, sight.roll];
        self.fuel = sight.fuel;
        (self.rise, self.body.lag) = (0.0, 0.0);
    }

    /// How far along a ray it is, if the ray meets it.
    fn hit_by(&self, eye: Vec3, direction: Vec3) -> Option<f32> {
        let reach = if self.kind == Kind::Plane { 1.6 } else { 1.15 };
        let low = self.body.position - Vec3::new(reach, 0.1, reach);
        let high = self.body.position + Vec3::new(reach, 1.6, reach);
        let (a, b) = ((low - eye) / direction, (high - eye) / direction);
        let (near, far) = (a.min(b).max_element().max(0.0), a.max(b).min_element());
        (near <= far).then_some(near)
    }

    fn add_to(&self, mesh: &mut MeshData) {
        let body = self.transform();
        let light = self.daylight;
        let mut add = |place: Mat4, a: [f32; 3], b: [f32; 3], texture: Texture| {
            mesh.add_box(place, a.into(), b.into(), [texture; 6], light);
        };
        match self.kind {
            Kind::Buggy => {
                add(body, [-0.55, 0.28, -1.2], [0.55, 0.42, 1.15], Texture::SteelMetal);
                add(body, [-0.5, 0.42, -1.3], [0.5, 0.76, -0.55], Texture::RedPaint);
                add(body, [-0.4, 0.76, -0.95], [0.4, 0.82, -0.55], Texture::RedPaint);
                add(body, [-0.5, 0.42, 0.65], [0.5, 0.84, 1.2], Texture::RedPaint);
                add(body, [-0.34, 0.84, 0.75], [0.34, 0.95, 1.12], Texture::Casing);
                add(body, [-0.62, 0.3, -1.42], [0.62, 0.44, -1.3], Texture::IronMetal);
                add(body, [-0.62, 0.3, 1.2], [0.62, 0.44, 1.3], Texture::IronMetal);
                for side in [-1.0, 1.0] {
                    let across = |a: f32, b: f32| (f32::min(a * side, b * side), f32::max(a * side, b * side));
                    let (a, b) = across(0.5, 0.62);
                    add(body, [a, 0.36, -0.55], [b, 0.66, 0.65], Texture::RedPaint);
                    let (a, b) = across(0.05, 0.5);
                    add(body, [a, 0.42, -0.05], [b, 0.56, 0.45], Texture::Seat);
                    add(body, [a, 0.56, 0.42], [b, 1.2, 0.56], Texture::Seat);
                    let (a, b) = across(0.5, 0.57);
                    add(body, [a, 0.66, 0.58], [b, 1.75, 0.65], Texture::SteelMetal);
                    add(body, [a, 1.68, -0.4], [b, 1.75, 0.65], Texture::SteelMetal);
                    let post = body
                        * Mat4::from_translation(Vec3::new(side * 0.535, 0.7, -0.6))
                        * Mat4::from_rotation_x(0.2);
                    add(post, [-0.035, 0.0, -0.035], [0.035, 1.06, 0.035], Texture::SteelMetal);
                }
                for z in [-0.4, 0.58] {
                    add(body, [-0.57, 1.68, z], [0.57, 1.75, z + 0.07], Texture::SteelMetal);
                }
                let column = body
                    * Mat4::from_translation(Vec3::new(-0.3, 0.9, -0.38))
                    * Mat4::from_rotation_x(-0.5)
                    * Mat4::from_rotation_z(-self.steer * 1.6);
                for (a, b) in [([-0.17, -0.17], [0.17, -0.12]), ([-0.17, 0.12], [0.17, 0.17]), ([-0.17, -0.12], [-0.12, 0.12]), ([0.12, -0.12], [0.17, 0.12]), ([-0.12, -0.02], [0.12, 0.02])] {
                    add(column, [a[0], a[1], -0.02], [b[0], b[1], 0.02], Texture::Tire);
                }
                for (x, z) in [(-0.74, -0.9), (0.74, -0.9), (-0.74, 0.9), (0.74, 0.9)] {
                    let turn = if z < 0.0 { -self.steer * 0.55 } else { 0.0 };
                    let hub = body * Mat4::from_translation(Vec3::new(x, WHEEL_RADIUS, z)) * Mat4::from_rotation_y(turn);
                    add_wheel(mesh, hub, WHEEL_RADIUS, 0.13, self.spin, light);
                }
                // They're on while someone drives.
                let glow = if self.riders[0].is_some() { 0.9 } else { 0.0 };
                for x in [-0.34, 0.34] {
                    let (a, b) = (Vec3::new(x - 0.11, 0.5, -1.36), Vec3::new(x + 0.11, 0.7, -1.29));
                    mesh.add_shape(body, a, b, [Texture::Headlight as u16; 6], light, glow);
                }
            }
            Kind::Boat => {
                // The floor is higher than the water outside, waves and all.
                add(body, [-0.5, 0.0, -1.25], [0.5, 0.38, 1.3], Texture::Planks);
                add(body, [-0.3, 0.03, -1.55], [0.3, 0.38, -1.25], Texture::Planks);
                for side in [-1.0f32, 1.0] {
                    let (a, b) = (f32::min(side * 0.5, side * 0.62), f32::max(side * 0.5, side * 0.62));
                    add(body, [a, 0.04, -1.25], [b, 0.62, 1.3], Texture::Planks);
                    // The bow comes to a point.
                    let bow = body
                        * Mat4::from_translation(Vec3::new(side * 0.56, 0.0, -1.22))
                        * Mat4::from_rotation_y(side * 0.68);
                    add(bow, [-0.06, 0.06, -0.85], [0.06, 0.66, 0.04], Texture::Planks);
                    let stroke = self.spin;
                    let oar = body
                        * Mat4::from_translation(Vec3::new(side * 0.6, 0.67, 0.35))
                        * Mat4::from_rotation_y(-side * 0.5 * stroke.sin())
                        * Mat4::from_rotation_z(side * (-0.3 + 0.18 * stroke.cos()));
                    let (a, b) = (f32::min(-side * 0.35, side * 1.25), f32::max(-side * 0.35, side * 1.25));
                    add(oar, [a, -0.025, -0.025], [b, 0.025, 0.025], Texture::Bark);
                    let (a, b) = (f32::min(side * 1.2, side * 1.6), f32::max(side * 1.2, side * 1.6));
                    add(oar, [a, -0.02, -0.09], [b, 0.02, 0.09], Texture::Planks);
                }
                add(body, [-0.62, 0.04, 1.3], [0.62, 0.66, 1.4], Texture::Planks);
                for z in [0.7, -0.55] {
                    add(body, [-0.5, 0.38, z - 0.16], [0.5, 0.48, z + 0.16], Texture::Bark);
                }
                add(body, [-0.05, 0.1, -0.05], [0.05, 3.1, 0.05], Texture::Bark);
                // The sail swings around the mast with the rudder.
                let sail = body * Mat4::from_rotation_y(0.15 + self.steer * 0.35);
                add(sail, [-1.05, 2.95, -0.09], [1.05, 3.02, -0.03], Texture::Bark);
                add(sail, [-1.0, 1.65, -0.1], [1.0, 2.95, -0.07], Texture::Wool);
                add(sail, [-1.05, 1.58, -0.09], [1.05, 1.65, -0.03], Texture::Bark);
            }
            Kind::Plane => {
                add(body, [-0.36, 0.32, -1.45], [0.36, 0.92, -0.42], Texture::YellowPaint);
                add(body, [-0.36, 0.32, -0.42], [0.36, 0.45, 1.1], Texture::YellowPaint);
                for (a, b) in [(-0.4, -0.3), (0.3, 0.4)] {
                    add(body, [a, 0.4, -0.45], [b, 0.96, 1.12], Texture::YellowPaint);
                }
                for z in [0.2, 1.05] {
                    add(body, [-0.3, 0.45, z - 0.02], [0.3, 1.1, z + 0.08], Texture::Seat);
                }
                add(body, [-0.24, 0.42, 1.1], [0.24, 0.88, 1.8], Texture::YellowPaint);
                add(body, [-0.14, 0.5, 1.8], [0.14, 0.84, 2.4], Texture::YellowPaint);
                add(body, [-0.31, 0.36, -1.72], [0.31, 0.88, -1.45], Texture::SteelMetal);
                add(body, [-3.1, 1.72, -1.05], [3.1, 1.8, -0.15], Texture::RedPaint);
                add(body, [-2.9, 0.36, -1.0], [2.9, 0.43, -0.2], Texture::RedPaint);
                for x in [-2.3, -1.1, 1.1, 2.3] {
                    for z in [-0.92, -0.3] {
                        add(body, [x - 0.03, 0.43, z - 0.03], [x + 0.03, 1.72, z + 0.03], Texture::Bark);
                    }
                }
                for x in [-0.32, 0.32] {
                    add(body, [x - 0.03, 0.9, -0.85], [x + 0.03, 1.72, -0.79], Texture::Bark);
                }
                add(body, [-1.05, 0.72, 1.95], [1.05, 0.78, 2.42], Texture::RedPaint);
                add(body, [-0.035, 0.8, 1.95], [0.035, 1.45, 2.5], Texture::RedPaint);
                let shaft = body
                    * Mat4::from_translation(Vec3::new(0.0, 0.62, -1.8))
                    * Mat4::from_rotation_z(self.spin);
                add(shaft, [-0.08, -0.08, -0.08], [0.08, 0.08, 0.1], Texture::RedPaint);
                add(shaft, [-0.85, -0.07, -0.02], [0.85, 0.07, 0.02], Texture::Bark);
                if self.riders[0].is_some() {
                    // Too fast to see a single blade.
                    let other = shaft * Mat4::from_rotation_z(PI / 2.0);
                    add(other, [-0.85, -0.05, -0.015], [0.85, 0.05, 0.015], Texture::Bark);
                }
                for x in [-0.5, 0.5] {
                    add(body, [x * 0.8 - 0.03, 0.2, -0.88], [x * 0.8 + 0.03, 0.4, -0.8], Texture::SteelMetal);
                }
                for x in [-0.5, 0.5] {
                    let hub = body * Mat4::from_translation(Vec3::new(x, 0.2, -0.84));
                    add_wheel(mesh, hub, 0.2, 0.06, self.spin, light);
                }
                let hub = body * Mat4::from_translation(Vec3::new(0.0, 0.1, 2.2));
                add_wheel(mesh, hub, 0.1, 0.04, self.spin, light);
                mesh.add_box(
                    body,
                    Vec3::new(-0.02, 0.1, 2.17),
                    Vec3::new(0.02, 0.52, 2.23),
                    [Texture::SteelMetal; 6],
                    light,
                );
            }
            Kind::Rocket => {
                // Two boxes across each other look nearly round.
                let turned = body * Mat4::from_rotation_y(PI / 4.0);
                for place in [body, turned] {
                    add(place, [-0.5, 0.62, -0.5], [0.5, 2.5, 0.5], Texture::Hull);
                    add(place, [-0.4, 2.5, -0.4], [0.4, 2.9, 0.4], Texture::RedPaint);
                    add(place, [-0.26, 2.9, -0.26], [0.26, 3.22, 0.26], Texture::RedPaint);
                    add(place, [-0.3, 0.36, -0.3], [0.3, 0.62, 0.3], Texture::Casing);
                }
                add(body, [-0.05, 3.22, -0.05], [0.05, 3.6, 0.05], Texture::SteelMetal);
                for side in 0..4 {
                    let place = body * Mat4::from_rotation_y(PI / 2.0 * side as f32);
                    add(place, [-0.05, 0.2, 0.5], [0.05, 1.05, 0.86], Texture::RedPaint);
                    add(place, [-0.05, 0.0, 0.8], [0.05, 0.62, 1.12], Texture::RedPaint);
                    // Round windows, more or less.
                    add(place, [-0.21, 1.72, 0.6], [0.21, 2.14, 0.72], Texture::SteelMetal);
                    add(place, [-0.15, 1.78, 0.62], [0.15, 2.08, 0.735], Texture::Ice);
                }
                if self.throttle > 0.03 {
                    let flicker = 0.85 + 0.15 * (self.clock * 47.0).sin();
                    for (wide, long, heat) in [(0.26, 1.7, 0.75), (0.15, 1.05, 1.0)] {
                        let (a, b) = (Vec3::new(-wide, 0.4 - long * self.throttle * flicker, -wide), Vec3::new(wide, 0.4, wide));
                        mesh.add_shape(body, a, b, [Texture::YellowPaint as u16; 6], light, heat);
                    }
                }
            }
        }
    }
}

/// Four slabs that are turned against each other make a wheel with eight sides.
fn add_wheel(mesh: &mut MeshData, hub: Mat4, radius: f32, half_width: f32, spin: f32, light: f32) {
    let turned = |turn: f32| hub * Mat4::from_rotation_x(-(spin % TAU) + turn);
    for i in 0..4 {
        // Not quite equally wide, or their sides would flicker.
        let corner = Vec3::new(half_width * (1.0 - 0.02 * i as f32), radius, radius * 0.414);
        mesh.add_box(turned(i as f32 * PI / 4.0), -corner, corner, [Texture::Tire; 6], light);
    }
    let corner = Vec3::new(half_width * 1.06, radius * 0.58, radius * 0.58);
    mesh.add_box(turned(0.0), -corner, corner, [Texture::WheelHub; 6], light);
}

/// Height of the highest thing to stand on around some height.
fn floor_below(space: &impl Fn(IVec3) -> Option<(Block, u64)>, spot: Vec3) -> f32 {
    let step = 1.0 / CELLS as f32;
    for i in 0..10 {
        let cell = ((spot.y + 1.05) * CELLS as f32).floor() as i32 - i;
        let point = spot.with_y((cell as f32 + 0.5) * step);
        let pos = point.floor().as_ivec3();
        let inside = ((point - pos.as_vec3()) * CELLS as f32).floor().as_ivec3();
        if space(pos).is_some_and(|(_, cells)| cells & shape::bit(inside) != 0) {
            return (cell + 1) as f32 * step;
        }
    }
    spot.y - 0.6
}

/// Height of the surface of the water around a point, if there is any.
fn water_level(space: &impl Fn(IVec3) -> Option<(Block, u64)>, point: Vec3) -> Option<f32> {
    let bottom = point.floor().as_ivec3();
    (-1..=6).rev().map(|y| bottom + IVec3::Y * y).find_map(|pos| {
        let height = match space(pos)? {
            (Block::Water, _) => LAKE_LEVEL,
            (Block::Flow(amount), cells) => shape::surface(cells, amount as i32),
            _ => return None,
        };
        Some(pos.y as f32 + height)
    })
}

pub struct Vehicles {
    list: Vec<Vehicle>,
    next_id: u32,
    /// How whoever plays here is known, and whether the host decides about everything.
    me: PeerId,
    is_guest: bool,
    /// How strong gravity is here, compared to usual.
    pub gravity: f32,
}

impl Vehicles {
    pub fn new(parked: Vec<Parked>) -> Self {
        let mut vehicles = Self {
            list: Vec::new(),
            next_id: 1,
            me: HOST,
            is_guest: false,
            gravity: 1.0,
        };
        for parked in parked {
            vehicles.add(parked);
        }
        vehicles
    }

    /// For someone else's world, where the host tells what's there.
    pub fn following() -> Self {
        Self { me: MYSELF, is_guest: true, ..Self::new(Vec::new()) }
    }

    /// Everything that's worth saving.
    pub fn parked(&self) -> Vec<Parked> {
        let park = |vehicle: &Vehicle| Parked {
            kind: vehicle.kind,
            position: vehicle.body.position,
            yaw: vehicle.yaw,
            fuel: vehicle.fuel,
        };
        self.list.iter().map(park).collect()
    }

    fn add(&mut self, parked: Parked) -> Option<u32> {
        if self.list.len() >= MOST {
            return None;
        }
        self.next_id += 1;
        self.list.push(Vehicle::new(self.next_id, parked));
        Some(self.next_id)
    }

    /// Puts one down that came along from somewhere else.
    pub fn leave_at(&mut self, parked: Parked) {
        self.add(parked);
    }

    /// Unfolds a new one on top of a block, or on the water there, with a full tank.
    pub fn park(
        &mut self,
        space: &impl Fn(IVec3) -> Option<(Block, u64)>,
        kind: Kind,
        pos: IVec3,
        yaw: f32,
    ) -> Option<u32> {
        let mut position = pos.as_vec3() + Vec3::new(0.5, 0.02, 0.5);
        if let Some(level) = water_level(space, position) {
            position.y = position.y.max(level - DRAFT);
        }
        self.add(Parked { kind, position, yaw, fuel: 1.0 })
    }

    pub fn get(&self, id: u32) -> Option<&Vehicle> {
        self.list.iter().find(|vehicle| vehicle.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut Vehicle> {
        self.list.iter_mut().find(|vehicle| vehicle.id == id)
    }

    /// The vehicle that someone points at.
    pub fn aimed(&self, eye: Vec3, direction: Vec3, reach: f32) -> Option<u32> {
        let hits = self.list.iter().filter_map(|vehicle| Some((vehicle.hit_by(eye, direction)?, vehicle.id)));
        let near = hits.filter(|(distance, _)| *distance <= reach).min_by(|a, b| a.0.total_cmp(&b.0));
        near.map(|(_, id)| id)
    }

    pub fn touches(&self, block: IVec3) -> bool {
        self.list.iter().any(|vehicle| vehicle.body.touches(block))
    }

    /// The vehicle and the seat that someone is in.
    fn seat_of(&self, who: PeerId) -> Option<(u32, usize)> {
        self.list.iter().find_map(|vehicle| {
            let seat = vehicle.riders.iter().position(|rider| *rider == Some(who))?;
            Some((vehicle.id, seat))
        })
    }

    /// The same for whoever plays here. The first seat is the driver's.
    pub fn my_seat(&self) -> Option<(u32, usize)> {
        self.seat_of(self.me)
    }

    /// Puts someone in the first free seat, and tells whether there was one.
    pub fn enter(&mut self, id: u32, who: PeerId) -> bool {
        if self.seat_of(who).is_some() {
            return false;
        }
        let seat = self.get_mut(id).and_then(|vehicle| vehicle.riders.iter_mut().find(|seat| seat.is_none()));
        seat.map(|seat| *seat = Some(who)).is_some()
    }

    pub fn enter_myself(&mut self, id: u32) -> bool {
        self.enter(id, self.me)
    }

    pub fn leave(&mut self, who: PeerId) {
        self.keep_riders(|rider| rider != who);
    }

    pub fn leave_myself(&mut self) {
        self.leave(self.me);
    }

    /// Empties the seats of everyone who isn't there any more.
    pub fn keep_riders(&mut self, is_there: impl Fn(PeerId) -> bool) {
        for vehicle in &mut self.list {
            let was_driven = vehicle.riders[0].is_some();
            for seat in &mut vehicle.riders {
                *seat = seat.filter(|&rider| is_there(rider));
            }
            if was_driven && vehicle.riders[0].is_none() {
                // From here on it rolls on by itself.
                let position = vehicle.body.position;
                vehicle.glide = Glide::new(position);
            }
        }
    }

    /// Folds one up again, unless someone is in it.
    pub fn pack_up(&mut self, id: u32) -> Option<Kind> {
        let i = self.list.iter().position(|vehicle| vehicle.id == id && vehicle.riders == [None; 2])?;
        Some(self.list.swap_remove(i).kind)
    }

    /// Whether a lump of coal would fit in.
    pub fn is_thirsty(&self, id: u32) -> bool {
        self.get(id).is_some_and(|vehicle| vehicle.kind.has_engine() && vehicle.fuel < 0.9)
    }

    pub fn refuel(&mut self, id: u32) {
        if let Some(vehicle) = self.get_mut(id) {
            vehicle.fuel = (vehicle.fuel + LUMP).min(1.0);
        }
    }

    /// Moves everything on. `pull` is how disasters drag things along. Gives how badly the driver
    /// who plays here ran into something.
    pub fn update(
        &mut self,
        space: &impl Fn(IVec3) -> Option<(Block, u64)>,
        daylight: &impl Fn(Vec3) -> f32,
        drive: Drive,
        wind: Vec2,
        pull: impl Fn(Vec3) -> Vec3,
        dt: f32,
    ) -> f32 {
        let mut crash: f32 = 0.0;
        if dt <= 0.0 {
            return crash;
        }
        for vehicle in &mut self.list {
            vehicle.gravity = self.gravity;
            let driver = vehicle.riders[0];
            if driver == Some(self.me) {
                crash = vehicle.simulate(space, Some(drive), wind, pull(vehicle.body.position), dt);
            } else if self.is_guest || driver.is_some() {
                vehicle.follow(dt);
            } else {
                vehicle.simulate(space, None, wind, pull(vehicle.body.position), dt);
            }
            vehicle.light_timer -= dt;
            if vehicle.light_timer <= 0.0 {
                vehicle.light_timer = LIGHT_INTERVAL;
                vehicle.daylight = daylight(vehicle.body.position + Vec3::Y);
            }
        }
        crash
    }

    /// What a guest tells the host about the vehicle it drives.
    pub fn driven(&self) -> Option<Sight> {
        let (id, _) = self.my_seat().filter(|(_, seat)| *seat == 0)?;
        self.get(id).map(|vehicle| vehicle.sight([0; 2]))
    }

    /// Takes over what a driver says about their vehicle.
    pub fn accept(&mut self, who: PeerId, sight: &Sight) {
        if let Some(vehicle) = self.get_mut(sight.id)
            && vehicle.riders[0] == Some(who)
        {
            vehicle.show(sight);
        }
    }

    /// What a guest can see from somewhere.
    pub fn sights(&self, viewer: Vec3, who: PeerId) -> Vec<Sight> {
        let near = self.list.iter().filter(|vehicle| vehicle.body.position.distance(viewer) < SEEN_FROM);
        let seat = |rider: Option<PeerId>| match rider {
            None => 0,
            Some(rider) if rider == who => 1,
            Some(_) => 2,
        };
        near.map(|vehicle| vehicle.sight(vehicle.riders.map(seat))).collect()
    }

    /// Takes over what the host says, other than about the one that's driven here.
    pub fn show(&mut self, sights: &[Sight]) {
        self.list.retain(|vehicle| sights.iter().any(|sight| sight.id == vehicle.id));
        for sight in sights {
            let riders = sight.seats.map(|seat| match seat {
                0 => None,
                1 => Some(MYSELF),
                _ => Some(SOMEONE),
            });
            let Some(vehicle) = self.get_mut(sight.id) else {
                let (kind, position) = (sight.kind, sight.position);
                let parked = Parked { kind, position, yaw: sight.yaw, fuel: sight.fuel };
                self.list.push(Vehicle { riders, ..Vehicle::new(sight.id, parked) });
                continue;
            };
            let was_mine = vehicle.riders[0] == Some(MYSELF);
            vehicle.riders = riders;
            if !(was_mine && riders[0] == Some(MYSELF)) {
                vehicle.show(sight);
            }
        }
    }

    /// Where something is going fast enough to frighten animals.
    pub fn rushing(&self) -> impl Iterator<Item = Vec3> {
        let fast = self.list.iter().filter(|vehicle| vehicle.kind.has_engine() && vehicle.speed() > 5.0);
        fast.map(|vehicle| vehicle.body.position)
    }

    /// How loud the loudest engine is from somewhere, how fast it turns, both from 0 to 1, and
    /// where it is.
    pub fn noise(&self, ears: Vec3) -> (f32, f32, Vec3) {
        let running = self.list.iter().filter(|vehicle| vehicle.kind.has_engine() && vehicle.riders[0].is_some());
        let heard = running.map(|vehicle| {
            let distance = vehicle.body.position.distance(ears);
            let (top, reach) = if vehicle.kind == Kind::Plane { (30.0, 40.0) } else { (BUGGY_SPEED, 18.0) };
            let effort = (vehicle.speed() / top).max(vehicle.throttle).min(1.0);
            ((0.35 + 0.4 * effort) / (1.0 + (distance / reach).powi(2)), effort, vehicle.body.position)
        });
        heard.max_by(|a, b| a.0.total_cmp(&b.0)).filter(|(level, ..)| *level > 0.01).unwrap_or((0.0, 0.0, ears))
    }

    pub fn add_to(&self, mesh: &mut MeshData, viewer: Vec3) {
        for vehicle in self.list.iter().filter(|vehicle| vehicle.body.position.distance(viewer) < SEEN_FROM) {
            vehicle.add_to(mesh);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::WHOLE;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn a_rocket_climbs_to_space_and_lands_softly() {
        let mut rocket = Vehicle::new(1, Parked { kind: Kind::Rocket, position: Vec3::new(0.5, 1.02, 0.5), yaw: 0.0, fuel: 1.0 });
        let climb = Drive { ahead: 1.0, burns: true, ..Drive::default() };
        let mut seconds = 0.0;
        while rocket.position().y < SPACE {
            assert_eq!(rocket.simulate(&land, Some(climb), Vec2::ZERO, Vec3::ZERO, DT), 0.0);
            seconds += DT;
            assert!(seconds < 30.0, "it only got to {}", rocket.position());
        }
        println!("it takes {seconds} seconds to space, with {} fuel left", rocket.fuel);
        assert!(rocket.fuel > 0.6);
        let up = rocket.position();
        for _ in 0..120 {
            rocket.simulate(&land, Some(Drive { hovers: true, ..climb }), Vec2::ZERO, Vec3::ZERO, DT);
        }
        assert_eq!(rocket.position(), up);
        for _ in 0..60 * 70 {
            assert_eq!(rocket.simulate(&land, None, Vec2::ZERO, Vec3::ZERO, DT), 0.0, "that hurt");
        }
        assert!(rocket.position().y < 1.1, "{}", rocket.position());
    }

    /// Flat ground up to 0. Beyond x = 40 it goes up a block at a time, and at x = 70 there's a
    /// wall. Everything south of z = 100 is sea.
    fn land(pos: IVec3) -> Option<(Block, u64)> {
        let height = match pos.x {
            70.. => 30,
            40.. => (pos.x - 37) / 3,
            _ => 0,
        };
        Some(match pos.z {
            100.. if pos.y < -8 => (Block::Stone, WHOLE),
            100.. if pos.y < 0 => (Block::Water, 0),
            100.. => (Block::Air, 0),
            _ if pos.y < height => (Block::Stone, WHOLE),
            _ => (Block::Air, 0),
        })
    }

    fn one(kind: Kind, pos: IVec3, yaw: f32) -> (Vehicles, u32) {
        let mut vehicles = Vehicles::new(Vec::new());
        let id = vehicles.park(&land, kind, pos, yaw).unwrap();
        assert!(vehicles.enter_myself(id));
        (vehicles, id)
    }

    fn run(vehicles: &mut Vehicles, drive: Drive, wind: Vec2, seconds: f32) -> f32 {
        let steps = (seconds / DT) as u32;
        (0..steps).fold(0.0, |worst: f32, _| {
            worst.max(vehicles.update(&land, &|_| 1.0, drive, wind, |_| Vec3::ZERO, DT))
        })
    }

    const EAST: f32 = PI / 2.0;

    #[test]
    fn buggies_drive_turn_climb_and_crash() {
        let (mut vehicles, id) = one(Kind::Buggy, IVec3::new(0, 0, 0), EAST);
        let go = Drive { ahead: 1.0, burns: true, ..Drive::default() };
        run(&mut vehicles, go, Vec2::ZERO, 2.5);
        let speed = vehicles.get(id).unwrap().speed();
        assert!((10.0..BUGGY_SPEED).contains(&speed), "{speed}");
        assert!(vehicles.get(id).unwrap().fuel < 1.0);
        let stop = Drive { ahead: -1.0, ..Drive::default() };
        run(&mut vehicles, stop, Vec2::ZERO, 0.8);
        assert!(vehicles.get(id).unwrap().speed() < 4.0);

        // In a tight circle it comes back to about where it was.
        let (mut round, id) = one(Kind::Buggy, IVec3::new(0, 0, 0), EAST);
        let turn = Drive { ahead: 0.4, turn: 1.0, ..Drive::default() };
        let mut furthest: f32 = 0.0;
        for _ in 0..200 {
            run(&mut round, turn, Vec2::ZERO, 0.1);
            furthest = furthest.max(round.get(id).unwrap().position().length());
        }
        assert!((3.0..30.0).contains(&furthest), "{furthest}");

        // Up the steps, and then into the wall.
        let (mut vehicles, id) = one(Kind::Buggy, IVec3::new(20, 0, 0), EAST);
        let crash = run(&mut vehicles, go, Vec2::ZERO, 8.0);
        let place = vehicles.get(id).unwrap().position();
        assert!(place.y > 8.0 && place.x > 66.0, "{place}");
        assert!(crash > 0.0);
        assert_eq!(vehicles.pack_up(id), None);
        vehicles.leave_myself();
        assert_eq!(vehicles.pack_up(id), Some(Kind::Buggy));
    }

    #[test]
    fn an_empty_tank_goes_nowhere() {
        let mut vehicles = Vehicles::new(vec![Parked { kind: Kind::Buggy, position: Vec3::Y * 0.01, yaw: 0.0, fuel: 0.0 }]);
        let id = vehicles.list[0].id;
        vehicles.enter_myself(id);
        let go = Drive { ahead: 1.0, burns: true, ..Drive::default() };
        run(&mut vehicles, go, Vec2::ZERO, 2.0);
        assert!(vehicles.get(id).unwrap().position().length() < 0.5);
        assert!(vehicles.is_thirsty(id));
        vehicles.refuel(id);
        run(&mut vehicles, go, Vec2::ZERO, 2.0);
        assert!(vehicles.get(id).unwrap().position().length() > 5.0);
    }

    #[test]
    fn boats_float_and_like_the_wind() {
        // Put down on the bottom of the sea, it ends up at the surface.
        let (mut boat, id) = one(Kind::Boat, IVec3::new(0, -8, 200), EAST);
        run(&mut boat, Drive::default(), Vec2::ZERO, 4.0);
        let place = boat.get(id).unwrap().position();
        assert!((place.y - (LAKE_LEVEL - 1.0 - DRAFT)).abs() < 0.1, "{place}");
        let row = Drive { ahead: 1.0, ..Drive::default() };
        run(&mut boat, row, Vec2::ZERO, 8.0);
        let calm = boat.get(id).unwrap().speed();
        run(&mut boat, row, Vec2::X * 12.0, 8.0);
        let windy = boat.get(id).unwrap().speed();
        println!("the boat goes {calm} by hand, and {windy} with the wind");
        assert!(calm > 3.0 && windy > calm + 1.0);
        // On land it's no good.
        let (mut boat, id) = one(Kind::Boat, IVec3::new(0, 0, 0), EAST);
        run(&mut boat, row, Vec2::ZERO, 4.0);
        assert!(boat.get(id).unwrap().speed() < 2.0);
    }

    #[test]
    fn planes_take_off_turn_and_come_down() {
        let (mut plane, id) = one(Kind::Plane, IVec3::new(0, 0, 0), -EAST);
        let look = |yaw: f32, pitch: f32, ahead: f32| Drive { ahead, look_yaw: yaw, look_pitch: pitch, ..Drive::default() };
        run(&mut plane, look(-EAST, 0.35, 1.0), Vec2::ZERO, 8.0);
        let vehicle = plane.get(id).unwrap();
        println!("after 8 seconds the plane is at {}, going {}", vehicle.position(), vehicle.speed());
        assert!(vehicle.position().y > 20.0);
        // Level flight stays level, and it turns to where the driver looks.
        run(&mut plane, look(-EAST, 0.0, 0.0), Vec2::ZERO, 3.0);
        let height = plane.get(id).unwrap().position().y;
        run(&mut plane, look(-PI, 0.0, 0.0), Vec2::ZERO, 5.0);
        let vehicle = plane.get(id).unwrap();
        assert!((vehicle.position().y - height).abs() < 4.0, "{height} to {}", vehicle.position());
        assert!(turn_between(vehicle.yaw, PI).abs() < 0.1);
        // Without its engine it glides down, and stalls instead of hanging in the air.
        run(&mut plane, look(0.0, 0.4, -1.0), Vec2::ZERO, 40.0);
        let vehicle = plane.get(id).unwrap();
        assert!(vehicle.position().y < 6.0, "{}", vehicle.position());
    }

    #[test]
    fn parked_ones_stay_put_and_two_can_ride() {
        let (mut vehicles, id) = one(Kind::Buggy, IVec3::new(0, 0, 0), 0.7);
        assert_eq!(vehicles.my_seat(), Some((id, 0)));
        assert!(vehicles.enter(id, 5) && !vehicles.enter(id, 6));
        let [driver, passenger] = [0, 1].map(|i| vehicles.get(id).unwrap().seat(i));
        assert!((0.4..1.0).contains(&driver.distance(passenger)));
        vehicles.leave(5);
        vehicles.leave_myself();
        run(&mut vehicles, Drive::default(), Vec2::new(20.0, 0.0), 3.0);
        assert!(vehicles.get(id).unwrap().position().distance(Vec3::new(0.5, 0.0, 0.5)) < 0.1);
        let eye = Vec3::new(4.0, 1.5, 0.5);
        assert_eq!(vehicles.aimed(eye, Vec3::new(-1.0, -0.2, 0.0).normalize(), 5.0), Some(id));
        assert_eq!(vehicles.aimed(eye, Vec3::X, 5.0), None);

        // It's the same for a guest, who knows which seat is theirs.
        vehicles.enter(id, 9);
        let mut there = Vehicles::following();
        there.show(&vehicles.sights(Vec3::ZERO, 9));
        assert_eq!(there.my_seat(), Some((id, 0)));
        let sight = there.driven().unwrap();
        let mut bytes = Vec::new();
        sight.put(&mut bytes);
        assert_eq!(Sight::read(&mut Reader::new(&bytes)), Some(sight));
        there.show(&vehicles.sights(Vec3::ZERO, 4));
        assert_eq!(there.my_seat(), None);
    }
}
