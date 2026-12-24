//! Playing with a headset on: walking around the room, turning with the stick, pointing at
//! things with a hand, and what every button does. The headset itself is in headset.rs.
//!
//! The rest of the game doesn't know much about this. It still has one pair of eyes that look
//! at whatever is being dug up, so those look at what the hand points at.

use std::f32::consts::{PI, TAU};

use glam::{Mat4, Quat, Vec2, Vec3};
use winit::{event::MouseButton, keyboard::KeyCode};

use crate::{
    App,
    camera::Camera,
    controls::Input,
    headset::{Found, Motion, OPEN_PANEL, PANEL, Pose, Stage, WORN_PANEL},
    mesh::MeshData,
    renderer::Renderer,
    textures::Texture,
};

/// How far the stick turns the view at a time, in radians. Turning smoothly makes many people
/// feel sick.
const TURN: f32 = PI / 6.0;
/// How far a stick has to be pushed to do something, and to be let go to do it again.
const PUSHED: f32 = 0.6;
const LET_GO: f32 = 0.35;
const WALKS_FROM: f32 = 0.25;
/// Rows per second that a screen moves by with the stick.
const SCROLL_SPEED: f32 = 9.0;
/// A step further than this in one frame wasn't a step, in metres.
const LONGEST_STEP: f32 = 0.4;
/// How far the eyes can go up and down from where they usually are.
const LOWEST: f32 = -1.1;
const HIGHEST: f32 = 0.08;
/// How far away the hand can point at things, in blocks.
const POINTS_TO: f32 = 48.0;
/// Seconds within which the menu button has to be pressed again to leave.
const LEAVE_TIME: f32 = 4.0;
/// How sharp the picture can be, in percent.
pub const SHARPNESS: std::ops::RangeInclusive<f32> = 40.0..=200.0;

/// Which buttons of a controller are down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Down {
    trigger: bool,
    squeeze: bool,
    click: bool,
    lower: bool,
    upper: bool,
    menu: bool,
}

/// Something that a controller asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wish {
    Click(MouseButton, bool),
    Key(KeyCode, bool),
    Scroll(f32),
    Leave,
}

/// Keeps track of where the room is in the world.
pub struct Rig {
    /// Whether there's something to see in the headset.
    pub is_worn: bool,
    /// How far the room is turned to the right, in radians.
    turn: f32,
    /// The line that the room was turned upside down around, while it is.
    flip: Option<Vec3>,
    head: Pose,
    was_at: Option<Vec3>,
    /// Height of the head when standing or sitting upright.
    height: f32,
    down: [Down; 2],
    walk: Vec2,
    is_running: bool,
    has_turned: bool,
    has_scrolled: bool,
    /// Where the panel hangs in the room while a screen is open.
    panel: Option<Pose>,
    leaving: f32,
    /// What the hand points at, and where both hands are in the world.
    target: Vec3,
    hands: [Option<Pose>; 2],
}

impl Rig {
    pub fn new(turn: f32) -> Self {
        Self {
            is_worn: false,
            turn,
            flip: None,
            head: Pose::START,
            was_at: None,
            height: 0.0,
            down: Default::default(),
            walk: Vec2::ZERO,
            is_running: false,
            has_turned: false,
            has_scrolled: false,
            panel: None,
            leaving: 0.0,
            target: Vec3::ZERO,
            hands: [None; 2],
        }
    }

    pub fn turn_by(&mut self, angle: f32) {
        self.turn = (self.turn + angle) % TAU;
    }

    fn rotation(&self) -> Quat {
        let turned = Quat::from_rotation_y(-self.turn);
        self.flip.map_or(turned, |line| Quat::from_axis_angle(line, PI) * turned)
    }

    /// Turns the room over at once. Doing that slowly would be awful.
    fn set_flipped(&mut self, is_flipped: bool) {
        if is_flipped != self.flip.is_some() {
            let line = (self.rotation() * self.head.forward()).with_y(0.0).normalize_or(Vec3::NEG_Z);
            self.flip = is_flipped.then_some(line);
        }
    }

    /// Follows the head, and tells how far it went across the room, in the world.
    fn follow(&mut self, head: Pose) -> Vec3 {
        let before = self.was_at.replace(head.position);
        self.head = head;
        let Some(moved) = before.map(|before| head.position - before).filter(|moved| moved.length() < LONGEST_STEP) else {
            // It has only just begun, or the room has been measured again.
            self.height = head.position.y;
            return Vec3::ZERO;
        };
        // Someone who gets up from a chair is taller than before.
        self.height = self.height.max(head.position.y - HIGHEST);
        self.rotation() * moved.with_y(0.0)
    }

    /// Puts the room where the head is at the player's eyes.
    fn room(&self, eye: Vec3) -> Pose {
        let rotation = self.rotation();
        let lift = (self.head.position.y - self.height).clamp(LOWEST, HIGHEST);
        let position = eye + rotation * (Vec3::Y * lift - self.head.position);
        Pose { position, rotation }
    }

    /// Where the player looks, for walking that way.
    pub fn gaze(&self, eye: Vec3) -> Camera {
        Camera::of(eye, self.rotation() * self.head.rotation)
    }

    /// Hangs up the panel in front of the player.
    fn hang_panel(&mut self) {
        let ahead = self.head.forward().with_y(0.0).normalize_or(Vec3::NEG_Z);
        let rotation = Quat::from_rotation_y((-ahead.x).atan2(-ahead.z));
        let position = self.head.position + ahead * OPEN_PANEL.1 - Vec3::Y * 0.08;
        self.panel = Some(Pose { position, rotation });
    }

    /// The pixel of the panel that a hand points at.
    fn pointed_pixel(&self, hand: Pose) -> Option<Vec2> {
        let panel = self.panel?;
        let back = panel.rotation.inverse();
        let (from, way) = (back * (hand.position - panel.position), back * hand.forward());
        if way.z > -0.01 || from.z <= 0.0 {
            return None;
        }
        let spot = from - way * (from.z / way.z);
        let pixels = PANEL.as_vec2();
        Some(Vec2::new(spot.x, -spot.y) / OPEN_PANEL.0 * pixels.x + pixels * 0.5)
    }

    /// Works out what the buttons and sticks ask for.
    fn read(&mut self, motion: &Motion, is_screen_open: bool, is_riding: bool, dt: f32) -> Vec<Wish> {
        self.leaving = (self.leaving - dt).max(0.0);
        let before = self.down;
        self.down = [0, 1].map(|i| {
            let (hand, was) = (motion.hands[i], before[i]);
            // Half pressed counts as whatever it was.
            let pressed = |value: f32, was: bool| value > if was { LET_GO } else { PUSHED };
            Down {
                trigger: pressed(hand.trigger, was.trigger),
                squeeze: pressed(hand.squeeze, was.squeeze),
                click: hand.click,
                lower: hand.lower,
                upper: hand.upper,
                menu: hand.menu,
            }
        });
        let ([left, right], [was_left, was_right]) = (self.down, before);
        let mut wishes = Vec::new();
        let mut when = |now: bool, was: bool, wish: &dyn Fn(bool) -> Wish| {
            if now != was {
                wishes.push(wish(now));
            }
        };
        when(right.trigger, was_right.trigger, &|down| Wish::Click(MouseButton::Left, down));
        when(left.trigger, was_left.trigger, &|down| Wish::Click(MouseButton::Right, down));
        when(left.squeeze, was_left.squeeze, &|down| Wish::Key(KeyCode::ShiftLeft, down));
        when(right.lower, was_right.lower, &|down| Wish::Key(KeyCode::Space, down));
        when(right.upper, was_right.upper, &|down| Wish::Key(KeyCode::KeyE, down));
        when(right.click, was_right.click, &|down| Wish::Key(KeyCode::KeyF, down));
        when(left.upper, was_left.upper, &|down| Wish::Key(KeyCode::KeyQ, down));
        let lower_left = if is_riding { KeyCode::KeyX } else { KeyCode::KeyJ };
        when(left.lower, was_left.lower, &|down| Wish::Key(lower_left, down));
        if (left.menu && !was_left.menu) || (right.menu && !was_right.menu) {
            wishes.push(Wish::Leave);
        }
        if right.squeeze && !was_right.squeeze {
            self.height = self.head.position.y;
            if is_screen_open {
                self.hang_panel();
            }
        }

        let [walk, look] = motion.hands.map(|hand| hand.stick);
        self.walk = if walk.length() > WALKS_FROM && !is_screen_open { walk } else { Vec2::ZERO };
        // Running goes on until the stick is let go.
        self.is_running = self.walk != Vec2::ZERO && (self.is_running || left.click);
        if is_screen_open {
            if look.y.abs() > WALKS_FROM {
                wishes.push(Wish::Scroll(look.y * SCROLL_SPEED * dt));
            }
            return wishes;
        }
        if look.x.abs() > PUSHED && !self.has_turned {
            self.has_turned = true;
            self.turn_by(TURN * look.x.signum());
        } else if look.x.abs() < LET_GO {
            self.has_turned = false;
        }
        if look.y.abs() > PUSHED && look.x.abs() < LET_GO && !self.has_scrolled {
            self.has_scrolled = true;
            wishes.push(Wish::Scroll(look.y.signum()));
        } else if look.y.abs() < LET_GO {
            self.has_scrolled = false;
        }
        wishes
    }

    /// Adds what the left stick says to where the player wants to go.
    pub fn steer(&self, input: &mut Input) {
        input.right = (input.right + self.walk.x).clamp(-1.0, 1.0);
        input.ahead = (input.ahead + self.walk.y).clamp(-1.0, 1.0);
        input.fast |= self.is_running;
    }

    /// Adds a dot at whatever the hand points at. It's always the same size to the eye.
    pub fn add_marker(&self, mesh: &mut MeshData, eye: Vec3) {
        let half = Vec3::splat((self.target.distance(eye) * 0.0055).max(0.002));
        let place = Mat4::from_translation(self.target);
        mesh.add_shape(place, -half, half, [Texture::Snow as u16; 6], 1.0, 0.6);
    }

    /// Where a hand is in the world, turned the way it points.
    pub fn hand(&self, i: usize) -> Option<Mat4> {
        self.hands[i].map(|hand| Mat4::from_rotation_translation(hand.rotation, hand.position))
    }
}

impl App {
    /// Whether the player sees all this through a headset.
    pub fn wears_headset(&self) -> bool {
        self.vr.as_ref().is_some_and(|rig| rig.is_worn)
    }

    /// Starts showing the game in the headset with some sharpness, or stops with nothing.
    pub fn switch_headset(&mut self, sharpness: Option<f32>) -> Result<(), String> {
        let Some(window) = self.renderer.as_ref().map(Renderer::shared_window) else {
            return Err("THERE'S NO WINDOW YET".to_string());
        };
        if sharpness.is_none() && self.vr.is_none() {
            return Ok(());
        }
        // Changing the sharpness starts it all again.
        let had_one = self.vr.take().is_some();
        // While there's no headset, nothing changes at all.
        let found = match sharpness {
            Some(_) if !had_one => Some(Found::look()?),
            _ => None,
        };
        self.controls.release_all();
        // The window can only belong to one connection to the graphics card.
        self.renderer = None;
        let (renderer, answer) = match sharpness {
            Some(sharpness) => {
                let found = found.map_or_else(Found::look, Ok);
                match found.and_then(|found| Renderer::for_headset(window.clone(), found, sharpness)) {
                    Ok(renderer) => {
                        self.vr = Some(Rig::new(self.camera.yaw()));
                        (renderer, Ok(()))
                    }
                    Err(problem) => (pollster::block_on(Renderer::new(window)), Err(problem)),
                }
            }
            None => (pollster::block_on(Renderer::new(window)), Ok(())),
        };
        self.renderer = Some(renderer);
        // The new connection doesn't have any land yet.
        self.world.forget_meshes();
        if let Some(renderer) = &self.renderer {
            renderer.window().request_redraw();
        }
        answer
    }

    /// The key for the headset, which works everywhere.
    pub fn toggle_headset(&mut self) {
        let sharpness = if self.vr.is_some() { None } else { Some(1.0) };
        let text = match self.switch_headset(sharpness) {
            Ok(()) if sharpness.is_some() => "PUT ON YOUR HEADSET - /HELP VR TELLS THE BUTTONS".to_string(),
            Ok(()) => "HEADSET OFF".to_string(),
            Err(problem) => problem,
        };
        println!("Headset: {text}");
        if let Some(menu) = &mut self.menu {
            menu.stop_waiting(text);
        } else {
            self.message = (text, crate::MESSAGE_TIME * 1.6);
        }
    }

    /// Starts a frame in the headset, if there's one, and does what the controllers ask for.
    pub fn feel_headset(&mut self, dt: f32) -> Option<Motion> {
        let renderer = self.renderer.as_mut()?;
        let motion = renderer.begin();
        if renderer.has_lost_headset() {
            let _ = self.switch_headset(None);
            self.message = ("THE HEADSET IS GONE".to_string(), crate::MESSAGE_TIME);
            return None;
        }
        let is_screen_open = self.menu.is_some() || self.is_inventory_open;
        let (is_riding, is_flipped) = (self.ride.is_some(), self.player.roll().cos() < 0.0);
        let rig = self.vr.as_mut()?;
        if motion.is_none() && rig.is_worn {
            (rig.is_worn, rig.was_at, rig.panel) = (false, None, None);
            (rig.down, rig.walk) = (Default::default(), Vec2::ZERO);
            self.tool = None;
            self.controls.release_all();
        }
        let motion = motion?;
        if !rig.is_worn {
            println!("Headset: showing the game");
        }
        rig.is_worn = true;
        let moved = rig.follow(motion.head);
        rig.set_flipped(is_flipped);
        match (is_screen_open, rig.panel.is_some()) {
            (true, false) => rig.hang_panel(),
            (false, true) => rig.panel = None,
            _ => {}
        }
        let wishes = rig.read(&motion, is_screen_open, is_riding, dt);
        if let Some(pixel) = motion.hands[1].aim.and_then(|hand| rig.pointed_pixel(hand)) {
            self.mouse = pixel;
        }
        if !is_riding && moved != Vec3::ZERO {
            let world = &self.world;
            self.player.shift(&|pos| world.space(pos), moved);
        }
        for wish in wishes {
            self.grant(wish);
        }
        Some(motion)
    }

    fn grant(&mut self, wish: Wish) {
        match wish {
            Wish::Click(button, is_down) => self.mouse_button(button, is_down),
            Wish::Scroll(notches) => self.scroll(notches),
            Wish::Key(key, is_down) => {
                if self.menu.is_some() || self.chat.is_open() {
                    return;
                }
                if key == KeyCode::ShiftLeft {
                    self.is_shift_down = is_down;
                }
                if is_down {
                    self.key_pressed(key);
                }
                self.controls.key(key, is_down && !self.is_inventory_open);
            }
            Wish::Leave if self.menu.is_some() => {}
            Wish::Leave if self.is_inventory_open => self.toggle_inventory(),
            Wish::Leave => {
                let Some(rig) = &mut self.vr else {
                    return;
                };
                if rig.leaving > 0.0 {
                    rig.leaving = 0.0;
                    self.leave();
                } else {
                    rig.leaving = LEAVE_TIME;
                    self.message = ("PRESS MENU AGAIN TO GO TO YOUR WORLDS".to_string(), LEAVE_TIME);
                }
            }
        }
    }

    /// Puts the player's eyes where the head is, and has them look at what the hand points at.
    /// Gives the view for everything that's in front of the face, and where the room is.
    pub fn place_headset(&mut self, motion: &Motion) -> Option<(Camera, Stage)> {
        let rig = self.vr.as_mut()?;
        let room = rig.room(self.player.eye());
        let head = room.then(motion.head);
        rig.hands = [0, 1].map(|i| {
            let hand = &motion.hands[i];
            // It's held in one place, but points another way.
            let rotation = hand.aim.or(hand.grip)?.rotation;
            Some(room.then(Pose { position: hand.grip.or(hand.aim)?.position, rotation }))
        });
        let pointer = motion.hands[1].aim.map_or(head, |aim| room.then(aim));
        let (from, way) = (pointer.position, pointer.forward());
        let mut reach = self.world.clear_distance(from, way, POINTS_TO) + 0.25;
        // Whatever moves about may be in front of that.
        let is_hit = |reach: f32| {
            self.mobs.aimed(from, way, reach).is_some() || self.vehicles.aimed(from, way, reach).is_some()
        };
        if is_hit(reach) {
            let mut free = 0.0;
            for _ in 0..10 {
                let middle = (free + reach) * 0.5;
                if is_hit(middle) { reach = middle } else { free = middle }
            }
        }
        rig.target = from + way * reach;
        let ahead = (rig.target - head.position).try_normalize().unwrap_or(way);
        self.camera = Camera::looking_at(head.position, head.position + ahead).rolled(self.player.roll());
        let stage = Stage { room, panel: rig.panel };
        // As wide as the panel, so that names on it are over the right heads.
        let high = WORN_PANEL.0 * PANEL.y as f32 / PANEL.x as f32;
        let fov = 2.0 * (high * 0.5 / WORN_PANEL.1).atan();
        Some((Camera::of(head.position, head.rotation).with_fov(fov), stage))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headset::Hand;

    fn head(x: f32, y: f32, z: f32) -> Pose {
        Pose { position: Vec3::new(x, y, z), rotation: Quat::IDENTITY }
    }

    fn holding(left: Hand, right: Hand) -> Motion {
        Motion { head: Pose::START, hands: [left, right] }
    }

    #[test]
    fn the_head_is_always_at_the_players_eyes() {
        let mut rig = Rig::new(0.7);
        let eye = Vec3::new(100.0, 64.0, -20.0);
        assert_eq!(rig.follow(head(0.3, 1.5, 0.2)), Vec3::ZERO);
        assert!(rig.room(eye).then(rig.head).position.distance(eye) < 1e-3);
        // Walking across the room moves the player instead, turned the way the room is.
        let moved = rig.follow(head(0.3, 1.5, 0.1));
        assert!((moved.length() - 0.1).abs() < 1e-4 && moved.dot(rig.gaze(eye).forward()) > 0.099);
        assert!(rig.room(eye).then(rig.head).position.distance(eye) < 1e-3);
        // Crouching doesn't.
        assert!(rig.follow(head(0.3, 1.2, 0.1)).length() < 1e-4);
        let low = rig.room(eye).then(rig.head).position;
        assert!(low.distance(eye - Vec3::Y * 0.3) < 1e-3, "{low}");
        // Neither does a room that has moved by itself.
        assert_eq!(rig.follow(head(3.0, 1.2, 0.1)), Vec3::ZERO);
    }

    #[test]
    fn upside_down_everything_is_the_other_way_up() {
        let mut rig = Rig::new(0.4);
        rig.follow(head(0.0, 1.5, 0.0));
        let before = rig.gaze(Vec3::ZERO);
        rig.set_flipped(true);
        let after = rig.gaze(Vec3::ZERO);
        assert!(!before.is_upside_down() && after.is_upside_down());
        assert!(before.forward().distance(after.forward()) < 1e-3);
        rig.follow(head(0.0, 1.3, 0.0));
        assert!(rig.room(Vec3::ZERO).then(rig.head).position.y > 0.19);
        rig.set_flipped(false);
        assert!(!rig.gaze(Vec3::ZERO).is_upside_down());
    }

    #[test]
    fn sticks_turn_once_and_buttons_press_once() {
        let mut rig = Rig::new(0.0);
        let turning = holding(Hand::default(), Hand { stick: Vec2::X, trigger: 0.9, ..Default::default() });
        assert_eq!(rig.read(&turning, false, false, 0.01), [Wish::Click(MouseButton::Left, true)]);
        assert!(rig.read(&turning, false, false, 0.01).is_empty());
        assert!((rig.turn - TURN).abs() < 1e-5);
        // Turning to the right goes to the right.
        assert!(rig.gaze(Vec3::ZERO).forward().x > 0.4);
        let let_go = rig.read(&holding(Hand::default(), Hand::default()), false, false, 0.01);
        assert_eq!(let_go, [Wish::Click(MouseButton::Left, false)]);

        let walking = Hand { stick: Vec2::new(0.0, 1.0), click: true, ..Default::default() };
        rig.read(&holding(walking, Hand::default()), false, false, 0.01);
        let mut input = Input::default();
        rig.steer(&mut input);
        assert!(input.ahead == 1.0 && input.fast);
        // Nobody walks around while a screen is open.
        rig.read(&holding(walking, Hand::default()), true, false, 0.01);
        let mut input = Input::default();
        rig.steer(&mut input);
        assert!(input.ahead == 0.0 && !input.fast);
    }

    #[test]
    fn hands_point_at_pixels_of_the_panel() {
        let mut rig = Rig::new(0.0);
        for yaw in [0.0, 1.2, -2.6] {
            let rotation = Quat::from_rotation_y(yaw);
            rig.follow(Pose { position: Vec3::new(0.0, 1.5, 0.0), rotation });
            rig.hang_panel();
            let panel = rig.panel.unwrap();
            let hand = Vec3::new(0.0, 1.2, 0.0);
            let at = |spot: Vec3| Pose { position: hand, rotation: Quat::from_rotation_arc(Vec3::NEG_Z, (spot - hand).normalize()) };
            let middle = rig.pointed_pixel(at(panel.position)).unwrap();
            assert!(middle.distance(PANEL.as_vec2() * 0.5) < 1.0, "{middle}");
            let corner = panel.then(head(-OPEN_PANEL.0 * 0.5, OPEN_PANEL.0 * 0.5 * 9.0 / 16.0, 0.0)).position;
            assert!(rig.pointed_pixel(at(corner)).unwrap().length() < 1.0);
            assert_eq!(rig.pointed_pixel(at(hand * 2.0 - panel.position)), None);
        }
    }
}
