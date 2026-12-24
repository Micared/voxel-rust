use std::sync::Arc;

use glam::{IVec2, UVec2, Vec2};
use wgpu::CurrentSurfaceTexture;
use winit::{dpi::PhysicalSize, window::Window};

use crate::{
    headset::{Found, Headset, Motion, PANEL, Stage},
    hud::HudVertex,
    mesh::MeshData,
    scene::{Moment, Scene},
    storms::ParticleVertex,
};

/// Owns the GPU connection and shows the scene in the window.
pub struct Renderer {
    /// It goes first, because it uses everything below.
    headset: Option<Headset>,
    /// Whether the scene is being drawn for the headset right now.
    is_worn: bool,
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
            headset: None,
            is_worn: false,
            window,
            instance,
            surface,
            device,
            queue,
            config,
            scene,
        }
    }

    /// The same with a headset, which decides what graphics card to use.
    pub fn for_headset(window: Arc<Window>, found: Found, sharpness: f32) -> Result<Self, String> {
        let card = found.open_card()?;
        let surface = card.instance.create_surface(window.clone()).map_err(|error| {
            eprintln!("no picture in the window: {error}");
            "THE WINDOW DOESN'T WORK WITH THE HEADSET".to_string()
        })?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&card.adapter, size.width.max(1), size.height.max(1))
            .ok_or("THE HEADSET AND THE WINDOW ARE ON DIFFERENT GRAPHICS CARDS")?;
        config.present_mode = wgpu::PresentMode::AutoNoVsync;
        // Everything is drawn in one format, whichever of the two it's for.
        let formats = surface.get_capabilities(&card.adapter).formats;
        let choose = |known: &[wgpu::TextureFormat]| formats.iter().copied().find(|format| known.contains(format));
        let (headset, format) = Headset::new(found, &card, sharpness, choose)?;
        config.format = format;
        surface.configure(&card.device, &config);
        let scene = Scene::new(&card.device, &card.queue, format, UVec2::new(config.width, config.height));
        Ok(Self {
            headset: Some(headset),
            is_worn: false,
            window,
            instance: card.instance,
            surface,
            device: card.device,
            queue: card.queue,
            config,
            scene,
        })
    }

    /// Starts a frame. With a headset on, it waits for the right time, and tells where the
    /// head and hands are.
    pub fn begin(&mut self) -> Option<Motion> {
        let headset = self.headset.as_mut()?;
        let motion = headset.begin();
        if motion.is_some() != self.is_worn {
            self.is_worn = motion.is_some();
            let size = if self.is_worn { headset.size() } else { UVec2::new(self.config.width, self.config.height) };
            self.scene.resize(&self.device, size);
        }
        motion
    }

    pub fn has_lost_headset(&self) -> bool {
        self.headset.as_ref().is_some_and(Headset::is_over)
    }

    /// Text and screens for the panel. The rest of what's flat goes right in front of the eyes.
    pub fn set_panel(&mut self, vertices: &[HudVertex]) {
        self.scene.set_panel(&self.device, vertices);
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

    /// How many pixels of the picture there are for each one of the window. They only differ
    /// with a headset.
    pub fn mouse_scale(&self) -> Vec2 {
        self.size().as_vec2() / UVec2::new(self.config.width, self.config.height).as_vec2()
    }

    /// Size of the picture in pixels, or of the panel in a headset.
    pub fn size(&self) -> UVec2 {
        if self.is_worn {
            return PANEL;
        }
        UVec2::new(self.config.width, self.config.height)
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn shared_window(&self) -> Arc<Window> {
        self.window.clone()
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        // Minimising a window reports a size of zero.
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.device, &self.config);
        if !self.is_worn {
            self.scene
                .resize(&self.device, UVec2::new(size.width, size.height));
        }
        self.window.request_redraw();
    }

    /// Draws a frame in the headset, and shows it in the window as well if there's room.
    pub fn render_stage(&mut self, moment: &Moment, stage: &Stage, is_minimized: bool) {
        // The headset can't wait for the window, whatever is the matter with that.
        let frame = if is_minimized {
            None
        } else {
            match self.surface.get_current_texture() {
                CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => Some(frame),
                CurrentSurfaceTexture::Outdated => {
                    self.surface.configure(&self.device, &self.config);
                    None
                }
                _ => None,
            }
        };
        let view = frame.as_ref().map(|frame| frame.texture.create_view(&Default::default()));
        let window = UVec2::new(self.config.width, self.config.height).as_vec2();
        if let Some(headset) = &mut self.headset {
            let mirror = view.as_ref().map(|view| (view, window));
            headset.show(&self.queue, &mut self.scene, moment, stage, mirror);
        }
        if let Some(frame) = frame {
            self.window.pre_present_notify();
            self.queue.present(frame);
        }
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
