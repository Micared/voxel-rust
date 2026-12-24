//! The player's body: how it moves, what it bumps into and what it looks like.

use std::f32::consts::{PI, TAU};

use glam::{IVec3, Mat4, Vec3};

use crate::{
    body::Body,
    camera::Camera,
    chunk::Block,
    controls::Input,
    items::{self, Item, Plate},
    mesh::MeshData,
    shape,
    textures::Texture,
};

/// Half the body's width, its height, and the height of its eyes, in blocks.
const HALF_WIDTH: f32 = 0.3;
const HEIGHT: f32 = 1.8;
const EYE_HEIGHT: f32 = 1.62;


/// Speeds in blocks per second.
const WALK_SPEED: f32 = 4.5;
const RUN_SPEED: f32 = 7.5;
const FLY_SPEED: f32 = 6.0;
const FAST_FLY_SPEED: f32 = 24.0;
const MAX_FALL_SPEED: f32 = 50.0;
/// Enough to clear one block, but not two.
const JUMP_SPEED: f32 = 8.6;
const GRAVITY: f32 = 28.0;
const SWIM_SPEED: f32 = 3.5;
const SINK_SPEED: f32 = 1.8;
/// Speed for climbing out of water onto a shore.
const CLIMB_SPEED: f32 = 7.0;

/// How quickly someone turns over when gravity flips.
const TURN_RATE: f32 = 7.0;

/// How long one swing of the arm takes, in seconds.
const SWING_TIME: f32 = 0.28;

/// What a player holds and wears, for everyone to see.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gear {
    pub held: Option<Item>,
    /// From top to bottom.
    pub armor: [Option<Plate>; 4],
}

pub struct Player {
    pub gear: Gear,
    /// The way the seat faces, for someone who rides in something.
    pub seat: Option<f32>,
    body: Body,
    pub is_flying: bool,
    /// How far through a pair of steps the legs are, in radians.
    stride: f32,
    /// How widely the legs swing, from 0 to 1.
    effort: f32,
    /// Seconds left of the arm's swing.
    swing: f32,
    /// How many swings there have been, starting over after 255.
    swings: u8,
    /// Whether a foot has just come down, and the speed of a fall that has just ended.
    has_stepped: bool,
    landing: Option<f32>,
    /// How strongly gravity pulls, compared to usual, whichever way that is.
    weight: f32,
    /// How far the body has turned over, from 0 to 1.
    turned: f32,
}

impl Player {
    pub fn new(position: Vec3) -> Self {
        Self {
            gear: Gear::default(),
            seat: None,
            body: Body::new(position, HALF_WIDTH, HEIGHT),
            is_flying: false,
            stride: 0.0,
            effort: 0.0,
            swing: 0.0,
            swings: 0,
            has_stepped: false,
            landing: None,
            weight: 1.0,
            turned: 0.0,
        }
    }

    /// Whether a foot has come down since the last time this was asked.
    pub fn take_step(&mut self) -> bool {
        std::mem::take(&mut self.has_stepped)
    }

    /// How fast a fall was that ended since the last time this was asked.
    pub fn take_landing(&mut self) -> Option<f32> {
        self.landing.take()
    }

    /// Changes how gravity pulls. A weight below zero pushes back.
    pub fn bend_gravity(&mut self, weight: f32, is_upended: bool) {
        (self.weight, self.body.is_upended) = (weight, is_upended);
    }

    /// How far the head is tipped over, in radians.
    pub fn roll(&self) -> f32 {
        self.turned * PI
    }

    pub fn velocity(&self) -> Vec3 {
        self.body.velocity
    }

    /// Lets the wind carry the body along a bit. With both feet on the ground it has no hold.
    pub fn blow(&mut self, wind: Vec3, dt: f32) {
        if !self.body.on_ground && !self.is_flying {
            self.body.velocity += wind * wind.length() * 0.02 * dt;
        }
    }

    /// Lets something strong drag the body along, in blocks per second squared.
    pub fn push(&mut self, pull: Vec3, dt: f32) {
        if !self.is_flying {
            self.body.velocity += pull * dt;
        }
    }

    /// Where the feet are.
    pub fn position(&self) -> Vec3 {
        self.body.position
    }

    /// Puts the player down somewhere else, standing still.
    pub fn place(&mut self, position: Vec3) {
        (self.body.position, self.body.velocity, self.body.lag) = (position, Vec3::ZERO, 0.0);
        self.landing = None;
    }

    pub fn eye(&self) -> Vec3 {
        let (upright, upended) = (EYE_HEIGHT - self.body.lag, HEIGHT - EYE_HEIGHT + self.body.lag);
        self.body.position + Vec3::Y * (upright + (upended - upright) * self.turned)
    }

    /// Starts swinging the arm, unless it's already swinging.
    pub fn swing_arm(&mut self) {
        if self.swing <= 0.0 {
            self.swing = SWING_TIME;
            self.swings = self.swings.wrapping_add(1);
        }
    }

    pub fn swings(&self) -> u8 {
        self.swings
    }

    pub fn is_on_ground(&self) -> bool {
        self.body.on_ground
    }

    /// Moves as far as someone has really walked, unless there's something in the way.
    pub fn shift(&mut self, space: &impl Fn(IVec3) -> Option<(Block, u64)>, moved: Vec3) {
        if self.body.is_blocked(space) {
            return;
        }
        let (velocity, on_ground) = (self.body.velocity, self.body.on_ground);
        let moved = moved.with_y(0.0);
        // It only looks at the directions that something is going in.
        self.body.velocity = moved;
        self.body.travel(space, moved, false);
        (self.body.velocity, self.body.on_ground) = (velocity, on_ground);
    }

    /// Moves someone who plays on another computer to where they are now.
    pub fn follow(&mut self, position: Vec3, on_ground: bool, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        self.swing = (self.swing - dt).max(0.0);
        let moved = (position - self.body.position).with_y(0.0).length();
        self.body.position = position;
        self.body.on_ground = on_ground;
        self.stride_along((moved / dt.max(0.001)).min(FAST_FLY_SPEED), dt);
    }

    /// Carries the body along in a seat that faces some way.
    pub fn sit(&mut self, position: Vec3, yaw: f32, dt: f32) {
        self.seat = Some(yaw);
        self.swing = (self.swing - dt).max(0.0);
        self.body.position = position;
        (self.body.velocity, self.body.lag, self.turned) = (Vec3::ZERO, 0.0, 0.0);
        (self.body.on_ground, self.effort, self.landing) = (false, 0.0, None);
    }

    /// Gets up again next to the seat, in the first of some places with enough room.
    pub fn get_up(&mut self, space: &impl Fn(IVec3) -> Option<(Block, u64)>, places: &[Vec3], velocity: Vec3) {
        self.seat = None;
        let start = self.body.position;
        for &place in places {
            self.body.position = place;
            if !self.body.is_blocked(space) {
                self.body.velocity = velocity;
                return;
            }
        }
        self.body.position = start;
    }

    /// Whether the body is at least partly inside a block's space.
    pub fn touches(&self, block: IVec3) -> bool {
        self.body.touches(block)
    }

    /// Moves for a frame lasting `dt` seconds. `space` looks up a block and which of its
    /// cells are solid, and gives nothing where the world isn't loaded yet.
    pub fn update(
        &mut self,
        space: &impl Fn(IVec3) -> Option<(Block, u64)>,
        camera: &Camera,
        input: Input,
        dt: f32,
    ) {
        if dt <= 0.0 {
            return;
        }
        self.swing = (self.swing - dt).max(0.0);
        self.body.lag *= (-14.0 * dt).exp();
        // Which way is down, and how far the body has got with turning that way.
        let is_upended = self.body.is_upended && !self.is_flying;
        let (down, goal) = if is_upended { (1.0, 1.0) } else { (-1.0, 0.0) };
        self.turned += (goal - self.turned) * (1.0 - (-TURN_RATE * dt).exp());
        if (goal - self.turned).abs() < 0.002 {
            self.turned = goal;
        }
        let block = |pos| space(pos).map(|(block, _)| block);
        // Wait for the ground to load instead of falling through it.
        if !self.body.is_loaded(space) {
            return;
        }
        if self.body.is_blocked(space) {
            // Something appeared around the body, so work free of it.
            self.body.position.y += 8.0 * dt;
            self.body.velocity = Vec3::ZERO;
            return;
        }

        let (sin, cos) = camera.yaw().sin_cos();
        let ahead = Vec3::new(sin, 0.0, -cos);
        let side = if camera.is_upside_down() { -1.0 } else { 1.0 };
        let right = Vec3::new(cos, 0.0, sin) * side;
        let blend = |rate: f32| 1.0 - (-rate * dt).exp();
        let waist = self.body.position + Vec3::Y * 0.7;
        let waist_block = waist.floor().as_ivec3();
        let in_lava = space(waist_block).is_some_and(|(block, cells)| {
            block.is_lava()
                && waist.y - waist.y.floor() < shape::surface(cells, block.lava_amount())
        });
        // Shallow streams are for wading, not swimming.
        let in_water = in_lava
            || match space(waist_block) {
                Some((Block::Flow(amount), cells)) => {
                    waist.y - waist.y.floor() < shape::surface(cells, amount as i32)
                        || block(waist_block + IVec3::Y).is_some_and(Block::is_water)
                }
                Some((block, _)) => block.is_water(),
                None => false,
            };
        let sole = if is_upended { HEIGHT + 0.1 } else { -0.1 };
        let below = (self.body.position + Vec3::Y * sole).floor().as_ivec3();
        let on_ice = self.body.on_ground && block(below) == Some(Block::Ice);

        if self.is_flying {
            let direction = right * input.right + camera.forward() * input.ahead + Vec3::Y * input.up;
            let speed = if input.fast { FAST_FLY_SPEED } else { FLY_SPEED };
            let target = direction.normalize_or_zero() * speed;
            self.body.velocity += (target - self.body.velocity) * blend(14.0);
        } else {
            let direction = (right * input.right + ahead * input.ahead).normalize_or_zero();
            let speed = if input.fast { RUN_SPEED } else { WALK_SPEED };
            let speed = match (in_lava, in_water) {
                (true, _) => speed * 0.25,
                (_, true) => speed * 0.6,
                _ => speed,
            };
            let grip = match (on_ice, self.body.on_ground) {
                (true, _) => 1.6,
                (_, true) => 14.0,
                _ => 4.0,
            };
            let change = (direction * speed - self.body.velocity.with_y(0.0)) * blend(grip);
            self.body.velocity += change;

            if in_water {
                let target = if input.up > 0.0 {
                    SWIM_SPEED
                } else if input.up < 0.0 {
                    -SWIM_SPEED
                } else {
                    -SINK_SPEED
                };
                self.body.velocity.y += (target - self.body.velocity.y) * blend(6.0);
            } else {
                if self.body.on_ground && input.up > 0.0 {
                    // Where gravity is strong, it takes more to get up a single block.
                    self.body.velocity.y = -down * JUMP_SPEED * self.weight.max(1.0).sqrt();
                }
                self.body.velocity.y = (self.body.velocity.y + down * self.weight * GRAVITY * dt)
                    .clamp(-MAX_FALL_SPEED, MAX_FALL_SPEED);
            }
        }

        let (was_on_ground, falling) = (self.body.on_ground, down * self.body.velocity.y);
        let distance = self.body.velocity * dt;
        let bumped = self.body.travel(space, distance, !self.is_flying);
        if in_water && bumped && input.up > 0.0 && !self.is_flying {
            self.body.velocity.y = CLIMB_SPEED;
        }

        let speed = self.body.velocity.with_y(0.0).length();
        if self.body.on_ground && !was_on_ground && !in_water && falling > 4.0 {
            self.landing = Some(falling);
        }
        self.stride_along(speed, dt);
    }

    /// Swings the legs to match some speed.
    fn stride_along(&mut self, speed: f32, dt: f32) {
        // Feet come down twice in every stride.
        let stride = self.stride + speed * dt * 1.9;
        let foot = |stride: f32| (stride / PI + 0.5).floor();
        if self.body.on_ground && foot(stride) != foot(self.stride) {
            self.has_stepped = true;
        }
        self.stride = stride % TAU;
        let effort = if self.body.on_ground {
            (speed / WALK_SPEED).min(1.3)
        } else {
            0.25
        };
        self.effort += (effort - self.effort) * (1.0 - (-10.0 * dt).exp());
    }

    /// Builds the model in its current pose. `daylight` is how much reaches the player.
    pub fn mesh(&self, camera: &Camera, daylight: f32) -> MeshData {
        let mut mesh = MeshData::default();
        self.add_to(&mut mesh, camera, daylight);
        mesh
    }

    /// The same, added to other models.
    pub fn add_to(&self, mesh: &mut MeshData, camera: &Camera, daylight: f32) {
        let facing = self.seat.unwrap_or(camera.yaw());
        let middle = Vec3::Y * (HEIGHT / 2.0);
        let body = Mat4::from_translation(self.body.position + middle)
            * Mat4::from_rotation_y(-facing)
            * Mat4::from_rotation_z(-self.roll())
            * Mat4::from_translation(-middle);
        // In a seat only the head turns, as far as a neck can.
        let turn = ((camera.yaw() - facing + PI).rem_euclid(TAU) - PI).clamp(-1.3, 1.3);
        // Something that hangs from a joint and swings forwards by `angle`.
        let hinged = |joint: Vec3, angle: f32| {
            body * Mat4::from_translation(joint) * Mat4::from_rotation_x(angle)
        };
        // Textures for the right, left, top, bottom, back and front.
        let wrap = |side| [side; 6];

        let head = [
            Texture::PlayerHead,
            Texture::PlayerHead,
            Texture::PlayerHair,
            Texture::PlayerSkin,
            Texture::PlayerHair,
            Texture::PlayerFace,
        ];
        let head_joint = body
            * Mat4::from_translation(Vec3::Y * 1.36)
            * Mat4::from_rotation_y(-turn)
            * Mat4::from_rotation_x(camera.pitch() * 0.8 * (1.0 - 2.0 * self.turned));
        mesh.add_box(
            head_joint,
            Vec3::new(-0.22, 0.0, -0.22),
            Vec3::new(0.22, 0.44, 0.22),
            head,
            daylight,
        );
        mesh.add_box(
            body,
            Vec3::new(-0.24, 0.7, -0.13),
            Vec3::new(0.24, 1.36, 0.13),
            wrap(Texture::PlayerShirt),
            daylight,
        );

        let [helmet, chestplate, leggings, boots] =
            self.gear.armor.map(|plate| plate.map(|plate| wrap(plate.texture())));
        if let Some(metal) = helmet {
            let head = head_joint;
            for (a, b) in [
                ([-0.25, 0.27, -0.25], [0.25, 0.47, 0.25]),
                ([-0.25, 0.06, -0.06], [0.25, 0.27, 0.25]),
                ([-0.03, 0.12, -0.26], [0.03, 0.27, -0.22]),
            ] {
                mesh.add_box(head, a.into(), b.into(), metal, daylight);
            }
        }
        if let Some(metal) = chestplate {
            let (a, b) = (Vec3::new(-0.27, 0.8, -0.165), Vec3::new(0.27, 1.38, 0.165));
            mesh.add_box(body, a, b, metal, daylight);
        }
        if let Some(metal) = leggings {
            let (a, b) = (Vec3::new(-0.26, 0.66, -0.15), Vec3::new(0.26, 0.8, 0.15));
            mesh.add_box(body, a, b, metal, daylight);
        }

        let step = self.stride.sin() * self.effort * 0.75;
        let chop = (self.swing / SWING_TIME * PI).sin() * 1.5;
        for side in [-1.0, 1.0] {
            // Arms and legs on the same side swing opposite ways.
            let bend = if self.seat.is_some() { 1.45 } else { step * side };
            let leg = hinged(Vec3::new(side * 0.12, 0.72, 0.0), bend);
            mesh.add_box(
                leg,
                Vec3::new(-0.115, -0.72, -0.12),
                Vec3::new(0.115, 0.0, 0.12),
                wrap(Texture::PlayerLeg),
                daylight,
            );
            for (metal, low, high) in [(leggings, -0.42, -0.02), (boots, -0.73, -0.46)] {
                if let Some(metal) = metal {
                    let (a, b) = (Vec3::new(-0.135, low, -0.145), Vec3::new(0.135, high, 0.14));
                    mesh.add_box(leg, a, b, metal, daylight);
                }
            }
            let reach = if side > 0.0 { chop } else { 0.0 };
            let rest = if self.seat.is_some() { 0.95 } else { -step * side };
            let arm = hinged(Vec3::new(side * 0.335, 1.28, 0.0), rest + reach);
            mesh.add_box(
                arm,
                Vec3::new(-0.09, -0.6, -0.1),
                Vec3::new(0.09, 0.07, 0.1),
                wrap(Texture::PlayerArm),
                daylight,
            );
            if let Some(metal) = chestplate {
                let (a, b) = (Vec3::new(-0.115, -0.2, -0.125), Vec3::new(0.115, 0.1, 0.125));
                mesh.add_box(arm, a, b, metal, daylight);
            }
            if let Some(held) = self.gear.held.filter(|_| side > 0.0) {
                let hand = arm
                    * Mat4::from_translation(Vec3::new(0.0, -0.54, -0.06))
                    * Mat4::from_rotation_x(-1.15);
                items::add_model(mesh, hand, held, daylight);
            }
        }
    }

    /// Adds the arm and whatever it holds as the player sees it. It's small and close by, so
    /// that it hardly ever sticks into a wall.
    pub fn add_hand(&self, mesh: &mut MeshData, camera: &Camera, daylight: f32) {
        let view = Mat4::from_translation(camera.position)
            * Mat4::from_rotation_y(-camera.yaw())
            * Mat4::from_rotation_x(camera.pitch())
            * Mat4::from_rotation_z(-camera.roll());
        let chop = (self.swing / SWING_TIME * PI).sin();
        let bob = Vec3::new(self.stride.cos() * 0.4, self.stride.sin().abs(), 0.0) * self.effort * 0.014;
        let place = Vec3::new(0.27 - 0.1 * chop, -0.25 + 0.04 * chop, -0.42 - 0.07 * chop) - bob;
        let hand = view * Mat4::from_translation(place) * Mat4::from_rotation_x(-0.75 * chop);
        self.add_arm(mesh, hand, daylight, true);
    }

    /// The same for a hand that's really somewhere, which only one of them holds something in.
    pub fn add_real_hand(&self, mesh: &mut MeshData, hand: Mat4, daylight: f32, holds: bool) {
        let chop = if holds { (self.swing / SWING_TIME * PI).sin() } else { 0.0 };
        self.add_arm(mesh, hand * Mat4::from_rotation_x(-0.5 * chop), daylight, holds);
    }

    fn add_arm(&self, mesh: &mut MeshData, hand: Mat4, daylight: f32, holds: bool) {
        let forearm = hand * Mat4::from_rotation_y(0.25) * Mat4::from_rotation_x(0.35);
        let (skin, shirt) = ([Texture::PlayerSkin; 6], [Texture::PlayerShirt; 6]);
        let half = Vec3::new(0.04, 0.04, 0.0);
        mesh.add_box(forearm, -half - Vec3::Z * 0.04, half + Vec3::Z * 0.14, skin, daylight);
        let half = half * 1.15;
        mesh.add_box(forearm, -half + Vec3::Z * 0.14, half + Vec3::Z * 0.4, shirt, daylight);
        if let Some(held) = self.gear.held.filter(|_| holds) {
            let grip = hand
                * Mat4::from_rotation_y(0.2)
                * Mat4::from_rotation_x(-0.45)
                * Mat4::from_scale(Vec3::splat(0.42));
            items::add_model(mesh, grip, held, daylight);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::WHOLE;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn walking_across_the_room_stops_at_walls() {
        let mut player = Player::new(Vec3::new(4.5, 1.01, 0.5));
        for _ in 0..100 {
            player.shift(&world, Vec3::new(0.05, 0.3, 0.01));
        }
        let place = player.position();
        assert!(place.x > 5.4 && place.x < 5.8 && (place.z - 1.5).abs() < 0.01, "{place}");
        assert!((place.y - 1.01).abs() < 1e-4 && player.velocity() == Vec3::ZERO);
    }
    /// Flat ground up to 0, with a one block step at x = 3 and a tall wall at x = 6.
    fn world(pos: IVec3) -> Option<(Block, u64)> {
        let is_solid = pos.y < 0 || (pos.x >= 3 && pos.y < 1) || (pos.x >= 6 && pos.y < 9);
        Some(if is_solid {
            (Block::Stone, WHOLE)
        } else {
            (Block::Air, 0)
        })
    }

    fn facing_x() -> Camera {
        Camera::looking_at(Vec3::ZERO, Vec3::X)
    }

    fn run(player: &mut Player, input: Input, seconds: f32) {
        for _ in 0..(seconds / DT) as u32 {
            player.update(&world, &facing_x(), input, DT);
            assert!(!player.body.is_blocked(&world), "inside a block at {}", player.body.position);
        }
    }

    #[test]
    fn falls_walks_and_bumps() {
        let mut player = Player::new(Vec3::new(0.5, 30.0, 0.5));
        run(&mut player, Input::default(), 3.0);
        assert!(player.body.on_ground && player.body.position.y < 0.01);

        let ahead = Input {
            ahead: 1.0,
            ..Default::default()
        };
        run(&mut player, ahead, 2.0);
        assert!((player.body.position.x - (3.0 - HALF_WIDTH)).abs() < 0.01, "should stop at the step");

        let jump = Input { up: 1.0, ..ahead };
        run(&mut player, jump, 3.0);
        assert!((player.body.position.x - (6.0 - HALF_WIDTH)).abs() < 0.01, "should stop at the wall");
        run(&mut player, Input::default(), 1.0);
        assert!((player.body.position.y - 1.0).abs() < 0.01, "should stand on the step");
    }

    #[test]
    fn walks_up_carved_ledges() {
        // Carved blocks that get two cells higher at a time, and then a whole block.
        let stairs = |pos: IVec3| {
            let layers = |count: u32| (1u64 << (16 * count)) - 1;
            Some(match (pos.x, pos.y) {
                (_, ..0) => (Block::Stone, WHOLE),
                (3, 0) => (Block::Air, layers(1)),
                (4, 0) => (Block::Air, layers(3)),
                (5, 0) => (Block::Stone, WHOLE),
                (6.., 0..2) => (Block::Stone, WHOLE),
                _ => (Block::Air, 0),
            })
        };
        let mut player = Player::new(Vec3::new(0.5, 0.01, 0.5));
        let ahead = Input {
            ahead: 1.0,
            ..Default::default()
        };
        for _ in 0..240 {
            player.update(&stairs, &facing_x(), ahead, DT);
            assert!(!player.body.is_blocked(&stairs), "inside a block at {}", player.body.position);
        }
        assert!((player.body.position.y - 1.0).abs() < 0.01, "stopped at {}", player.body.position);
        assert!((player.body.position.x - (6.0 - HALF_WIDTH)).abs() < 0.01);
        assert!((player.eye().y - player.body.position.y - EYE_HEIGHT).abs() < 0.01);
    }

    #[test]
    fn falls_up_and_walks_on_the_ceiling() {
        // A room four blocks high, with a wall at x = 6.
        let room = |pos: IVec3| {
            let is_solid = pos.y < 0 || pos.y >= 4 || pos.x >= 6;
            Some(if is_solid { (Block::Stone, WHOLE) } else { (Block::Air, 0) })
        };
        let go = |player: &mut Player, input: Input, frames: u32| {
            for _ in 0..frames {
                let camera = facing_x().rolled(player.roll());
                player.update(&room, &camera, input, DT);
                assert!(!player.body.is_blocked(&room));
            }
        };
        let mut player = Player::new(Vec3::new(0.5, 0.01, 0.5));
        player.bend_gravity(0.6, true);
        go(&mut player, Input::default(), 120);
        assert!(player.is_on_ground() && (player.position().y + HEIGHT - 4.0).abs() < 0.01);
        assert!(player.take_landing().is_some() && player.roll() == PI);
        assert!((4.0 - player.eye().y - EYE_HEIGHT).abs() < 0.01);
        go(&mut player, Input { ahead: 1.0, ..Default::default() }, 180);
        assert!((player.position().x - (6.0 - HALF_WIDTH)).abs() < 0.01, "stopped at {}", player.position());
        // Right is the other way when hanging upside down.
        let before = player.position().z;
        go(&mut player, Input { right: 1.0, ..Default::default() }, 30);
        assert!(player.position().z < before - 0.5);
        go(&mut player, Input { up: 1.0, ..Default::default() }, 8);
        assert!(player.position().y < 4.0 - HEIGHT - 0.5, "jumps away from the ceiling");
        player.bend_gravity(1.0, false);
        go(&mut player, Input::default(), 120);
        assert!(player.is_on_ground() && player.position().y < 0.01 && player.roll() == 0.0);
    }

    #[test]
    fn jumps_clear_one_block_but_not_two() {
        let mut player = Player::new(Vec3::new(0.5, 0.01, 0.5));
        run(&mut player, Input::default(), 0.5);
        let jump = Input {
            up: 1.0,
            ..Default::default()
        };
        let mut highest: f32 = 0.0;
        for _ in 0..40 {
            run(&mut player, jump, DT * 1.5);
            highest = highest.max(player.body.position.y);
        }
        assert!((1.1..1.6).contains(&highest), "jumped {highest}");
    }

    #[test]
    fn flying_ignores_gravity_but_not_walls() {
        let mut player = Player::new(Vec3::new(0.5, 4.0, 0.5));
        player.is_flying = true;
        run(&mut player, Input::default(), 1.0);
        assert_eq!(player.body.position.y, 4.0);
        let fast = Input {
            ahead: 1.0,
            fast: true,
            ..Default::default()
        };
        run(&mut player, fast, 1.0);
        assert!((player.body.position.x - (6.0 - HALF_WIDTH)).abs() < 0.01);
    }
}
