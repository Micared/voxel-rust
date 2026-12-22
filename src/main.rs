#[cfg(test)]
mod bmp;
mod camera;
mod chunk;
mod climate;
mod controls;
mod geology;
mod mesh;
mod noise;
mod renderer;
mod scene;
mod shadows;
mod sky;
mod terrain;
mod textures;
mod trees;
mod water;
mod world;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use glam::Vec3;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{DeviceEvent, DeviceId, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

use camera::Camera;
use chunk::Block;
use controls::FlyControls;
use renderer::Renderer;
use scene::Moment;
use world::{MeshUpdate, World};

/// Change this for a different world.
const SEED: u32 = 1337;
/// Longest step the camera takes in one frame, so a stall doesn't fling it away.
const MAX_FRAME_SECONDS: f32 = 0.1;
/// Length of a day and night, in seconds.
const DAY_LENGTH: f32 = 1200.0;
/// How much faster the day passes while T is held.
const FAST_FORWARD: f32 = 80.0;
/// Time of day at the start, where 0.25 is sunrise and 0.5 is noon.
const START_TIME: f32 = 0.34;
/// Time between blocks while a mouse button is held down.
const EDIT_INTERVAL: Duration = Duration::from_millis(180);
/// Blocks picked with the number keys.
const PALETTE: [(KeyCode, Block); 9] = [
    (KeyCode::Digit1, Block::Grass),
    (KeyCode::Digit2, Block::Dirt),
    (KeyCode::Digit3, Block::Stone),
    (KeyCode::Digit4, Block::Sand),
    (KeyCode::Digit5, Block::Snow),
    (KeyCode::Digit6, Block::Wood),
    (KeyCode::Digit7, Block::OakLeaves),
    (KeyCode::Digit8, Block::Cactus),
    (KeyCode::Digit9, Block::Water),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Dig,
    Place,
}

fn title(selected: Block) -> String {
    format!("Voxel Engine - {selected:?}")
}

struct App {
    renderer: Option<Renderer>,
    world: World,
    camera: Camera,
    /// Seconds since the start.
    time: f32,
    time_of_day: f32,
    controls: FlyControls,
    mouse_captured: bool,
    /// What the held mouse button is doing.
    tool: Option<Tool>,
    next_edit: Instant,
    selected: Block,
    last_frame: Instant,
}

impl App {
    fn new() -> Self {
        let world = World::new(SEED);
        // Start a little above the ground, looking gently down across the hills.
        let start = world.start() + Vec3::Y * 20.0;
        Self {
            renderer: None,
            world,
            camera: Camera::looking_at(start, start + Vec3::new(1.0, -0.3, -1.0)),
            time: 0.0,
            time_of_day: START_TIME,
            controls: FlyControls::default(),
            mouse_captured: false,
            tool: None,
            next_edit: Instant::now(),
            selected: PALETTE[0].1,
            last_frame: Instant::now(),
        }
    }

    fn capture_mouse(&mut self) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let window = renderer.window();
        // Not every platform supports locking, so fall back to confining.
        let grabbed = window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
        match grabbed {
            Ok(()) => {
                window.set_cursor_visible(false);
                self.mouse_captured = true;
            }
            Err(error) => eprintln!("could not capture the mouse: {error}"),
        }
    }

    fn release_mouse(&mut self) {
        self.mouse_captured = false;
        self.tool = None;
        if let Some(renderer) = &self.renderer {
            let window = renderer.window();
            if let Err(error) = window.set_cursor_grab(CursorGrabMode::None) {
                eprintln!("could not release the mouse: {error}");
            }
            window.set_cursor_visible(true);
        }
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        let tool = match button {
            MouseButton::Left => Tool::Dig,
            MouseButton::Right => Tool::Place,
            _ => return,
        };
        if !pressed {
            if self.tool == Some(tool) {
                self.tool = None;
            }
        } else if self.mouse_captured {
            self.tool = Some(tool);
            self.next_edit = Instant::now();
        } else if tool == Tool::Dig {
            // The first click only grabs the mouse.
            self.capture_mouse();
        }
    }

    fn select_block(&mut self, key: KeyCode) {
        if let Some(&(_, block)) = PALETTE.iter().find(|(digit, _)| *digit == key) {
            self.selected = block;
            if let Some(renderer) = &self.renderer {
                renderer.window().set_title(&title(block));
            }
        }
    }

    fn draw_frame(&mut self) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let dt = self.last_frame.elapsed().as_secs_f32().min(MAX_FRAME_SECONDS);
        self.last_frame = Instant::now();

        self.time += dt;
        let day_speed = if self.controls.is_held(KeyCode::KeyT) {
            FAST_FORWARD
        } else {
            1.0
        };
        self.time_of_day = (self.time_of_day + dt * day_speed / DAY_LENGTH).fract();

        self.controls.update(&mut self.camera, dt);
        if let Some(tool) = self.tool
            && Instant::now() >= self.next_edit
        {
            self.next_edit = Instant::now() + EDIT_INTERVAL;
            let (eye, direction) = (self.camera.position, self.camera.forward());
            match tool {
                Tool::Dig => self.world.dig(eye, direction),
                Tool::Place => self.world.place(eye, direction, self.selected),
            }
        }
        for update in self.world.update(self.camera.position, dt) {
            match update {
                MeshUpdate::Upload(pos, mesh) => renderer.upload_chunk(pos, &mesh),
                MeshUpdate::Remove(pos) => renderer.remove_chunk(pos),
            }
        }
        renderer.render(&Moment {
            camera: &self.camera,
            time: self.time,
            time_of_day: self.time_of_day,
            underwater: self.world.is_underwater(self.camera.position),
        });

        // Keep drawing, except while minimised. Restoring the window starts it again.
        if renderer.window().is_minimized() != Some(true) {
            renderer.window().request_redraw();
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title(title(self.selected))
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("failed to create window"),
        );

        let renderer = pollster::block_on(Renderer::new(window.clone()));
        window.request_redraw();
        self.renderer = Some(renderer);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size);
                }
            }
            WindowEvent::RedrawRequested => self.draw_frame(),
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_button(button, state.is_pressed());
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if key == KeyCode::Escape {
                        self.release_mouse();
                    } else {
                        if event.state.is_pressed() {
                            self.select_block(key);
                        }
                        self.controls.key(key, event.state.is_pressed());
                    }
                }
            }
            WindowEvent::Focused(false) => {
                self.controls.release_all();
                self.release_mouse();
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.mouse_captured
        {
            self.controls.look(&mut self.camera, dx, dy);
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // Release the GPU and window while the event loop is still alive.
        self.renderer = None;
    }
}

fn main() {
    env_logger::init();

    let event_loop = EventLoop::new().expect("failed to create event loop");
    event_loop
        .run_app(&mut App::new())
        .expect("event loop failed");
}
