use glam::{
    Mat4, Quat, Vec3,
    camera::rh::{proj::directx, view},
};

/// Just short of straight up or down, where the view would flip over.
const MAX_PITCH: f32 = 89f32.to_radians();

/// Nearest and furthest things that can be seen, in blocks.
const NEAR: f32 = 0.1;
const FAR: f32 = 1000.0;

/// How far an eye in a headset sees to each side, as slopes. Left and down are below zero.
#[derive(Clone, Copy, Debug)]
pub struct Slopes {
    pub left: f32,
    pub right: f32,
    pub up: f32,
    pub down: f32,
}

#[derive(Clone)]
pub struct Camera {
    pub position: Vec3,
    /// Left and right angle in radians. Zero faces negative Z.
    yaw: f32,
    /// Up and down angle in radians. Zero is level.
    pitch: f32,
    /// Vertical field of view, in radians.
    fov_y: f32,
    /// How far the head is tipped over, in radians. Half a turn is upside down.
    roll: f32,
    /// How an eye in a headset is turned exactly, and what it sees. That's never quite the
    /// same to both sides.
    lens: Option<(Quat, Slopes)>,
}

impl Camera {
    /// The view of a head that's turned in any way.
    pub fn of(position: Vec3, rotation: Quat) -> Self {
        let camera = Self::looking_at(position, position + rotation * Vec3::NEG_Z);
        // The sides that it would have without tipping over.
        let right = camera.right();
        let up = right.cross(camera.forward());
        let top = rotation * Vec3::Y;
        camera.rolled(top.dot(right).atan2(top.dot(up)))
    }

    /// What one eye in a headset sees.
    pub fn through(position: Vec3, rotation: Quat, slopes: Slopes) -> Self {
        Self { lens: Some((rotation, slopes)), ..Self::of(position, rotation) }
    }

    pub fn with_fov(self, fov_y: f32) -> Self {
        Self { fov_y, ..self }
    }

    pub fn looking_at(position: Vec3, target: Vec3) -> Self {
        let direction = (target - position).normalize();
        Self {
            position,
            yaw: direction.x.atan2(-direction.z),
            pitch: direction.y.clamp(-1.0, 1.0).asin().clamp(-MAX_PITCH, MAX_PITCH),
            fov_y: 60f32.to_radians(),
            roll: 0.0,
            lens: None,
        }
    }

    /// The view of someone whose angles are already known.
    pub fn facing(position: Vec3, yaw: f32, pitch: f32) -> Self {
        Self {
            yaw,
            pitch: pitch.clamp(-MAX_PITCH, MAX_PITCH),
            ..Self::looking_at(position, position + Vec3::X)
        }
    }

    /// The same view with the head tipped over.
    pub fn rolled(self, roll: f32) -> Self {
        Self { roll, ..self }
    }

    pub fn roll(&self) -> f32 {
        self.roll
    }

    pub fn is_upside_down(&self) -> bool {
        self.roll.cos() < 0.0
    }

    pub fn fov_y(&self) -> f32 {
        self.fov_y
    }

    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (self.yaw + yaw) % std::f32::consts::TAU;
        self.pitch = (self.pitch + pitch).clamp(-MAX_PITCH, MAX_PITCH);
    }

    pub fn forward(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        Vec3::new(cos_pitch * sin_yaw, sin_pitch, -cos_pitch * cos_yaw)
    }

    pub fn right(&self) -> Vec3 {
        self.tip() * Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin())
    }

    fn tip(&self) -> Quat {
        Quat::from_axis_angle(self.forward(), self.roll)
    }

    /// Matrix that takes world positions to the screen.
    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        if let Some((rotation, slopes)) = self.lens {
            let view = Mat4::from_rotation_translation(rotation, self.position).inverse();
            return slopes.projection() * view;
        }
        let view = view::look_to_mat4(self.position, self.forward(), self.tip() * Vec3::Y);
        // wgpu uses DirectX-style clip space on every backend, including Vulkan.
        let projection = directx::perspective(self.fov_y, aspect, NEAR, FAR);
        projection * view
    }
}

impl Slopes {
    fn projection(self) -> Mat4 {
        let (width, height) = (self.right - self.left, self.up - self.down);
        Mat4::from_cols_array(&[
            2.0 / width, 0.0, 0.0, 0.0,
            0.0, 2.0 / height, 0.0, 0.0,
            (self.right + self.left) / width, (self.up + self.down) / height, FAR / (NEAR - FAR), -1.0,
            0.0, 0.0, NEAR * FAR / (NEAR - FAR), 0.0,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eyes_in_a_headset_see_what_others_would() {
        let plain = Camera::looking_at(Vec3::new(3.0, 5.0, -2.0), Vec3::new(9.0, 3.0, 4.0)).rolled(0.6);
        let up = plain.tip() * Vec3::Y;
        let back = -plain.forward();
        let right = up.cross(back).normalize();
        let rotation = Quat::from_mat3(&glam::Mat3::from_cols(right, back.cross(right), back));
        let (high, wide) = ((plain.fov_y * 0.5).tan(), (plain.fov_y * 0.5).tan() * 1.5);
        let slopes = Slopes { left: -wide, right: wide, up: high, down: -high };
        let eye = Camera::through(plain.position, rotation, slopes);
        assert!(eye.view_projection(1.0).abs_diff_eq(plain.view_projection(1.5), 1e-3));
        // Its angles come out the same too.
        assert!((eye.yaw - plain.yaw).abs() < 1e-3 && (eye.pitch - plain.pitch).abs() < 1e-3);
        assert!(eye.right().dot(right) > 0.999, "{} {right}", eye.right());
    }
}