//! Works out what the sun's shadow maps cover. Nearby ground gets a small, sharp map,
//! and the distance gets larger, coarser ones.

use glam::{
    Mat4, Vec3,
    camera::rh::{proj::directx, view},
};

use crate::camera::Camera;

pub const CASCADES: usize = 3;
/// Width and height of each shadow map, in pixels.
pub const RESOLUTION: u32 = 2048;
/// Distance from the camera where each map ends, in blocks.
const ENDS: [f32; CASCADES] = [22.0, 75.0, 250.0];
/// How far beyond a map things can still cast shadows into it.
const CASTER_RANGE: f32 = 300.0;

#[derive(Clone, Copy)]
pub struct Cascade {
    /// Takes world positions to the shadow map.
    pub matrix: Mat4,
    /// Size of one shadow map pixel, in blocks.
    pub texel: f32,
}

pub fn cascades(camera: &Camera, aspect: f32, light_direction: Vec3) -> [Cascade; CASCADES] {
    let rotation = view::look_to_mat4(Vec3::ZERO, -light_direction, Vec3::Y);
    let corner_slope = (camera.fov_y() * 0.5).tan() * (1.0 + aspect * aspect).sqrt();

    std::array::from_fn(|i| {
        let start = if i == 0 { 0.0 } else { ENDS[i - 1] };
        let end = ENDS[i];
        // A sphere around the visible slice keeps its size however the camera turns.
        let half = (end - start) * 0.5;
        let radius = half.hypot(end * corner_slope).ceil();
        let center = camera.position + camera.forward() * (start + half);

        // Moving in whole pixels stops shadow edges from shimmering.
        let texel = 2.0 * radius / RESOLUTION as f32;
        let mut center = rotation.transform_point3(center);
        center.x = (center.x / texel).floor() * texel;
        center.y = (center.y / texel).floor() * texel;

        let projection = directx::orthographic(
            center.x - radius,
            center.x + radius,
            center.y - radius,
            center.y + radius,
            -center.z - radius - CASTER_RANGE,
            -center.z + radius,
        );
        Cascade {
            matrix: projection * rotation,
            texel,
        }
    })
}
