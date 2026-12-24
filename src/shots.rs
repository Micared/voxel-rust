//! Arrows and thrown stones, from when they leave the hand until they hit something.

use glam::{Mat4, Vec3};

use crate::{mesh::MeshData, mobs::Mobs, techniques::SLOWED, textures::Texture, world::World};

pub const GRAVITY: f32 = 14.0;
pub const ARROW_SPEED: f32 = 34.0;
/// Seconds that they fly at most, and that an arrow sticks in the ground.
const LONGEST: f32 = 8.0;
const STICKS: f32 = 12.0;
/// How close a stone has to get to a player's middle to hit, sideways and up or down.
const HIT_WIDTH: f32 = 0.5;
const HIT_HEIGHT: f32 = 1.0;
const MOST: usize = 100;

struct Shot {
    position: Vec3,
    velocity: Vec3,
    /// Arrows hit animals and monsters, and stones hit players.
    is_arrow: bool,
    damage: f32,
    age: f32,
    is_stuck: bool,
}

/// Something that was hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// An animal or monster, by its number.
    Mob(u32, f32),
    /// The player on this computer.
    Player(f32),
    Ground(Vec3),
}

#[derive(Default)]
pub struct Shots {
    shots: Vec<Shot>,
    /// Where time is slow, as the middle and radius of each place.
    pub slow: Vec<(Vec3, f32)>,
}

impl Shots {
    fn add(&mut self, position: Vec3, velocity: Vec3, is_arrow: bool, damage: f32) {
        if self.shots.len() >= MOST {
            self.shots.remove(0);
        }
        self.shots.push(Shot {
            position,
            velocity,
            is_arrow,
            damage,
            age: 0.0,
            is_stuck: false,
        });
    }

    pub fn shoot(&mut self, from: Vec3, direction: Vec3, damage: f32) {
        self.add(from, direction * ARROW_SPEED, true, damage);
    }

    pub fn throw(&mut self, from: Vec3, velocity: Vec3, damage: f32) {
        self.add(from, velocity, false, damage);
    }

    /// Moves everything along, and gives what was hit on the way.
    pub fn update(&mut self, world: &World, mobs: &Mobs, feet: Vec3, dt: f32) -> Vec<Hit> {
        let mut hits = Vec::new();
        if dt <= 0.0 {
            return hits;
        }
        let slow = &self.slow;
        self.shots.retain_mut(|shot| {
            let is_slow = slow.iter().any(|(middle, radius)| middle.distance(shot.position) < *radius);
            let dt = if is_slow { dt * SLOWED } else { dt };
            shot.age += dt;
            if shot.is_stuck {
                return shot.age < STICKS;
            }
            shot.velocity.y -= GRAVITY * dt;
            let (distance, direction) = (shot.velocity.length() * dt, shot.velocity.normalize());
            if shot.is_arrow {
                if let Some(id) = mobs.aimed(shot.position, direction, distance) {
                    hits.push(Hit::Mob(id, shot.damage));
                    return false;
                }
            } else {
                // The closest that it comes to the player in this step.
                let middle = feet + Vec3::Y * 0.9;
                let along = (middle - shot.position).dot(direction).clamp(0.0, distance);
                let away = middle - (shot.position + direction * along);
                if away.with_y(0.0).length() < HIT_WIDTH && away.y.abs() < HIT_HEIGHT {
                    hits.push(Hit::Player(shot.damage));
                    return false;
                }
            }
            let steps = (distance / 0.2).ceil().max(1.0);
            for _ in 0..steps as u32 {
                let next = shot.position + direction * distance / steps;
                match world.is_solid_at(next) {
                    Some(false) => shot.position = next,
                    // The end of the world as far as it's loaded.
                    None => return false,
                    Some(true) => {
                        hits.push(Hit::Ground(shot.position));
                        (shot.is_stuck, shot.age) = (true, 0.0);
                        return shot.is_arrow;
                    }
                }
            }
            shot.age < LONGEST
        });
        hits
    }

    pub fn add_to(&self, mesh: &mut MeshData, world: &World) {
        for shot in &self.shots {
            let daylight = world.daylight(shot.position);
            let at = Mat4::from_translation(shot.position);
            if !shot.is_arrow {
                let spin = Mat4::from_rotation_x(shot.age * 9.0) * Mat4::from_rotation_y(shot.age * 5.0);
                let half = Vec3::splat(0.11);
                mesh.add_box(at * spin, -half, half, [Texture::Stone; 6], daylight);
                continue;
            }
            let (yaw, pitch) = (
                shot.velocity.x.atan2(-shot.velocity.z),
                shot.velocity.normalize().y.asin(),
            );
            let turned = at * Mat4::from_rotation_y(-yaw) * Mat4::from_rotation_x(pitch);
            let mut add = |a: [f32; 3], b: [f32; 3], texture| {
                mesh.add_box(turned, Vec3::from(a), Vec3::from(b), [texture; 6], daylight);
            };
            add([-0.015, -0.015, -0.1], [0.015, 0.015, 0.6], Texture::Planks);
            add([-0.035, -0.035, -0.18], [0.035, 0.035, -0.1], Texture::Stone);
            add([-0.05, -0.006, 0.42], [0.05, 0.006, 0.6], Texture::HenFeathers);
            add([-0.006, -0.05, 0.42], [0.006, 0.05, 0.6], Texture::HenFeathers);
        }
    }
}

/// The velocity that brings something thrown from one point to another.
pub fn lob(from: Vec3, to: Vec3, speed: f32) -> Vec3 {
    let away = to - from;
    let seconds = (away.with_y(0.0).length() / speed).max(0.1);
    away / seconds + Vec3::Y * 0.5 * GRAVITY * seconds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thrown_stones_land_where_they_should() {
        let (from, to) = (Vec3::new(3.0, 70.0, -2.0), Vec3::new(14.0, 67.0, 5.0));
        let mut velocity = lob(from, to, 13.0);
        let (mut position, mut closest) = (from, f32::MAX);
        for _ in 0..200 {
            velocity.y -= GRAVITY / 60.0;
            position += velocity / 60.0;
            closest = closest.min(position.distance(to));
        }
        assert!(closest < 0.4, "missed by {closest}");
    }
}
