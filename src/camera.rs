use glam::{
    Mat4, Vec3,
    camera::rh::{proj::directx, view},
};

/// Just short of straight up or down, where the view would flip over.
const MAX_PITCH: f32 = 89f32.to_radians();

#[derive(Clone)]
pub struct Camera {
    pub position: Vec3,
    /// Left and right angle in radians. Zero faces negative Z.
    yaw: f32,
    /// Up and down angle in radians. Zero is level.
    pitch: f32,
    /// Vertical field of view, in radians.
    fov_y: f32,
}

impl Camera {
    pub fn looking_at(position: Vec3, target: Vec3) -> Self {
        let direction = (target - position).normalize();
        Self {
            position,
            yaw: direction.x.atan2(-direction.z),
            pitch: direction.y.asin().clamp(-MAX_PITCH, MAX_PITCH),
            fov_y: 60f32.to_radians(),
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
        Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin())
    }

    /// Matrix that takes world positions to the screen.
    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let view = view::look_to_mat4(self.position, self.forward(), Vec3::Y);
        // wgpu uses DirectX-style clip space on every backend, including Vulkan.
        let projection = directx::perspective(self.fov_y, aspect, 0.1, 1000.0);
        projection * view
    }
}
