//! Drops that fly up where something falls into water, or wades through it.

use glam::Vec3;

use crate::{
    camera::Camera,
    storms::{ParticleVertex, add_water},
    world::{World, next_random},
};

/// Most drops in the air at once.
const MOST: usize = 420;
/// Blocks per second that drops speed up by on their way down.
const GRAVITY: f32 = 15.0;
/// Seconds after which a drop is gone in any case.
const LIFETIME: f32 = 2.5;

struct Drop {
    position: Vec3,
    velocity: Vec3,
    radius: f32,
    age: f32,
}

pub struct Splashes {
    drops: Vec<Drop>,
    random: u32,
}

impl Splashes {
    pub fn new() -> Self {
        Self { drops: Vec::new(), random: 0x0D20_9511 }
    }

    fn roll(&mut self) -> f32 {
        next_random(&mut self.random)
    }

    /// Throws up drops from the surface. `force` goes from 0 for a step to 1 for a high dive.
    pub fn burst(&mut self, at: Vec3, force: f32) {
        let force = force.clamp(0.0, 1.0);
        for _ in 0..(8.0 + 170.0 * force) as usize {
            if self.drops.len() >= MOST {
                return;
            }
            let angle = self.roll() * std::f32::consts::TAU;
            let way = Vec3::new(angle.cos(), 0.0, angle.sin());
            // Most of it goes up in a ring, with a few higher drops from the middle.
            let is_jet = self.roll() < 0.2;
            let out = if is_jet { 0.3 } else { 0.9 + 2.4 * force } * (0.5 + 0.7 * self.roll());
            let up = (1.6 + 4.6 * force) * (0.35 + 0.75 * self.roll()) * if is_jet { 1.3 } else { 1.0 };
            let radius = (0.007 + 0.019 * self.roll().powi(3)) * (0.8 + 0.7 * force);
            let from = at + way * (0.12 + 0.3 * force * self.roll());
            self.drops.push(Drop { position: from, velocity: way * out + Vec3::Y * up, radius, age: 0.0 });
        }
    }

    pub fn update(&mut self, world: &World, dt: f32) {
        let dt = dt.min(0.1);
        self.drops.retain_mut(|drop| {
            drop.age += dt;
            drop.velocity.y -= GRAVITY * dt;
            // The air slows small drops down more.
            drop.velocity *= 1.0 - (0.016 / drop.radius * dt).min(0.5);
            drop.position += drop.velocity * dt;
            let has_landed = drop.velocity.y < 0.0
                && (world.is_underwater(drop.position) || world.is_solid_at(drop.position) != Some(false));
            drop.age < LIFETIME && !has_landed
        });
    }

    pub fn particles(&self, camera: &Camera) -> Vec<ParticleVertex> {
        let mut vertices = Vec::new();
        for drop in &self.drops {
            let speed = drop.velocity.length();
            let way = drop.velocity.normalize_or(Vec3::Y);
            // Fast ones leave a short streak, like they do to the eye.
            let half_length = drop.radius * (1.0 + 0.35 * speed);
            add_water(&mut vertices, camera, drop.position, way, drop.radius, half_length, 0.75);
        }
        vertices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_fly_up_and_come_back_down() {
        let world = World::new(crate::SEED);
        let mut splashes = Splashes::new();
        let start = world.start() + Vec3::Y * 60.0;
        for _ in 0..9 {
            splashes.burst(start, 1.0);
        }
        assert_eq!(splashes.drops.len(), MOST);
        let eye = Camera::looking_at(start + Vec3::X * 4.0, start);
        assert_eq!(splashes.particles(&eye).len(), MOST * 6);
        splashes.update(&world, 0.01);
        assert!(splashes.drops.iter().any(|drop| drop.position.y > start.y));
        for _ in 0..200 {
            splashes.update(&world, 0.02);
        }
        assert!(splashes.drops.is_empty());
    }
}
