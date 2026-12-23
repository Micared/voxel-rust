use std::sync::Arc;

use glam::{IVec2, UVec2};
use wgpu::CurrentSurfaceTexture;
use winit::{dpi::PhysicalSize, window::Window};

use crate::{
    hud::HudVertex,
    mesh::MeshData,
    scene::{Moment, Scene},
    storms::ParticleVertex,
};

/// Owns the GPU connection and shows the scene in the window.
pub struct Renderer {
    window: Arc<Window>,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    scene: Scene,
}

impl Renderer {
    pub async fn new(window: Arc<Window>) -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window.clone())
            .expect("failed to create surface");

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .expect("no compatible graphics adapter found");
        let info = adapter.get_info();
        println!("Graphics: {} ({:?})", info.name, info.backend);

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .expect("failed to open graphics device");

        // The surface can't be configured with a zero dimension.
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("surface is not supported by this adapter");
        // Shows every frame as soon as it's done, instead of waiting for the monitor.
        config.present_mode = wgpu::PresentMode::AutoNoVsync;
        // Colours are worked out as amounts of light, and sRGB formats convert them.
        let formats = surface.get_capabilities(&adapter).formats;
        let srgb = formats
            .into_iter()
            .find(|format| format.remove_srgb_suffix() != *format);
        if let Some(format) = srgb {
            config.format = format;
        }
        surface.configure(&device, &config);

        let size = UVec2::new(config.width, config.height);
        let scene = Scene::new(&device, &queue, config.format, size);
        Self {
            window,
            instance,
            surface,
            device,
            queue,
            config,
            scene,
        }
    }

    pub fn upload_chunk(&mut self, pos: IVec2, mesh: &MeshData) {
        self.scene.upload_chunk(&self.device, pos, mesh);
    }

    pub fn remove_chunk(&mut self, pos: IVec2) {
        self.scene.remove_chunk(pos);
    }

    /// Clears the land away, to make room for another world.
    pub fn remove_all_chunks(&mut self) {
        self.scene.remove_all_chunks();
    }

    pub fn set_player(&mut self, mesh: &MeshData, is_visible: bool) {
        self.scene.set_player(&self.device, mesh, is_visible);
    }

    pub fn set_animals(&mut self, mesh: &MeshData) {
        self.scene.set_animals(&self.device, mesh);
    }

    pub fn set_particles(&mut self, vertices: &[ParticleVertex]) {
        self.scene.set_particles(&self.device, vertices);
    }

    pub fn set_hud(&mut self, vertices: &[HudVertex]) {
        self.scene.set_hud(&self.device, vertices);
    }

    /// Size of the picture in pixels.
    pub fn size(&self) -> UVec2 {
        UVec2::new(self.config.width, self.config.height)
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        // Minimising a window reports a size of zero.
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.device, &self.config);
        self.scene
            .resize(&self.device, UVec2::new(size.width, size.height));
        self.window.request_redraw();
    }

    pub fn render(&mut self, moment: &Moment) {
        let frame = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            CurrentSurfaceTexture::Timeout => {
                self.window.request_redraw();
                return;
            }
            CurrentSurfaceTexture::Occluded => return,
            CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                self.window.request_redraw();
                return;
            }
            CurrentSurfaceTexture::Lost => {
                self.surface = self
                    .instance
                    .create_surface(self.window.clone())
                    .expect("failed to recreate surface");
                self.surface.configure(&self.device, &self.config);
                self.window.request_redraw();
                return;
            }
            CurrentSurfaceTexture::Validation => {
                eprintln!("validation error while acquiring a frame");
                return;
            }
        };

        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.scene.draw(&self.queue, &mut encoder, &view, moment);
        self.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.queue.present(frame);
    }
}
