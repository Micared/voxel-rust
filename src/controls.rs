use std::collections::HashSet;

use winit::keyboard::KeyCode;

use crate::camera::Camera;

/// Radians turned per unit of mouse movement.
const SENSITIVITY: f32 = 0.002;

/// Where the player wants to go. Each direction is from -1 to 1.
#[derive(Clone, Copy, Default)]
pub struct Input {
    pub right: f32,
    pub up: f32,
    pub ahead: f32,
    pub fast: bool,
}

/// Keeps track of held keys, and turns the camera with the mouse.
#[derive(Default)]
pub struct Controls {
    held: HashSet<KeyCode>,
}

impl Controls {
    pub fn key(&mut self, key: KeyCode, pressed: bool) {
        if pressed {
            self.held.insert(key);
        } else {
            self.held.remove(&key);
        }
    }

    pub fn is_held(&self, key: KeyCode) -> bool {
        self.held.contains(&key)
    }

    pub fn release_all(&mut self) {
        self.held.clear();
    }

    pub fn look(&self, camera: &mut Camera, dx: f64, dy: f64) {
        // Upside down, everything is the other way round.
        let way = if camera.is_upside_down() { -SENSITIVITY } else { SENSITIVITY };
        camera.turn(dx as f32 * way, -dy as f32 * way);
    }

    pub fn input(&self) -> Input {
        Input {
            right: self.axis(KeyCode::KeyD, KeyCode::KeyA),
            up: self.axis(KeyCode::Space, KeyCode::ShiftLeft),
            ahead: self.axis(KeyCode::KeyW, KeyCode::KeyS),
            fast: self.is_held(KeyCode::ControlLeft),
        }
    }

    fn axis(&self, positive: KeyCode, negative: KeyCode) -> f32 {
        let value = |key| if self.is_held(key) { 1.0 } else { 0.0 };
        value(positive) - value(negative)
    }
}
