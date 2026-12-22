use std::collections::HashSet;

use glam::Vec3;
use winit::keyboard::KeyCode;

use crate::camera::Camera;

/// Blocks per second.
const SPEED: f32 = 6.0;
const FAST_MULTIPLIER: f32 = 4.0;
/// Radians turned per unit of mouse movement.
const SENSITIVITY: f32 = 0.002;

/// Turns held keys and mouse movement into camera movement.
#[derive(Default)]
pub struct FlyControls {
    held: HashSet<KeyCode>,
}

impl FlyControls {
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
        camera.turn(dx as f32 * SENSITIVITY, -dy as f32 * SENSITIVITY);
    }

    /// Moves the camera for a frame lasting `dt` seconds.
    pub fn update(&self, camera: &mut Camera, dt: f32) {
        let direction = camera.forward() * self.axis(KeyCode::KeyW, KeyCode::KeyS)
            + camera.right() * self.axis(KeyCode::KeyD, KeyCode::KeyA)
            + Vec3::Y * self.axis(KeyCode::Space, KeyCode::ShiftLeft);
        let speed = if self.held.contains(&KeyCode::ControlLeft) {
            SPEED * FAST_MULTIPLIER
        } else {
            SPEED
        };
        camera.position += direction.normalize_or_zero() * speed * dt;
    }

    fn axis(&self, positive: KeyCode, negative: KeyCode) -> f32 {
        let value = |key| if self.held.contains(&key) { 1.0 } else { 0.0 };
        value(positive) - value(negative)
    }
}
