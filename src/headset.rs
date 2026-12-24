//! Talks to a headset through OpenXR: finds one, shares the graphics card with it, tells where
//! the head and hands are, and shows it a picture for each eye. Text and screens go on a flat
//! panel that floats in front of the player. How the player moves with all that is in vr.rs.

use std::{
    ffi::{CStr, CString, c_void},
    path::{Path, PathBuf},
};

use ash::vk::{self, Handle};
use glam::{Quat, UVec2, Vec2, Vec3};
use openxr as xr;
use wgpu::hal::{self, api::Vulkan};
use wgpu::util::DeviceExt;

use crate::{
    camera::{Camera, Slopes},
    scene::{Eye, Moment, Scene},
};

const STEREO: xr::ViewConfigurationType = xr::ViewConfigurationType::PRIMARY_STEREO;
/// Size of the panel in pixels.
pub const PANEL: UVec2 = UVec2::new(1600, 900);
/// How wide the panel is and how far away, in metres, while playing and with a screen open.
pub const WORN_PANEL: (f32, f32) = (1.6, 1.7);
pub const OPEN_PANEL: (f32, f32) = (2.1, 1.7);
/// Most pixels for each eye at full sharpness. Headsets like to ask for more than that, but
/// this game does a lot of work for each one.
const MOST_PIXELS: f32 = 3_200_000.0;
/// Formats of pictures by their number in Vulkan.
const FORMATS: [(u32, wgpu::TextureFormat); 2] = [
    (43, wgpu::TextureFormat::Rgba8UnormSrgb),
    (50, wgpu::TextureFormat::Bgra8UnormSrgb),
];

/// Where something is and which way it's turned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Pose {
    pub const START: Self = Self { position: Vec3::ZERO, rotation: Quat::IDENTITY };

    /// Takes a pose that's given from here to wherever this one is given from.
    pub fn then(&self, pose: Pose) -> Pose {
        Pose { position: self.position + self.rotation * pose.position, rotation: self.rotation * pose.rotation }
    }

    pub fn forward(&self) -> Vec3 {
        self.rotation * Vec3::NEG_Z
    }

    fn read(pose: xr::Posef) -> Self {
        let (p, q) = (pose.position, pose.orientation);
        let rotation = Quat::from_xyzw(q.x, q.y, q.z, q.w);
        // Without a rotation, it's all zeros.
        let rotation = if rotation.length_squared() > 0.5 { rotation.normalize() } else { Quat::IDENTITY };
        Self { position: Vec3::new(p.x, p.y, p.z), rotation }
    }

    fn write(&self) -> xr::Posef {
        let (p, q) = (self.position, self.rotation);
        xr::Posef {
            orientation: xr::Quaternionf { x: q.x, y: q.y, z: q.z, w: q.w },
            position: xr::Vector3f { x: p.x, y: p.y, z: p.z },
        }
    }
}

/// What one controller is doing. Triggers and grips go from 0 to 1.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hand {
    /// Where it points from and where it's held, if it can be seen.
    pub aim: Option<Pose>,
    pub grip: Option<Pose>,
    pub stick: Vec2,
    pub trigger: f32,
    pub squeeze: f32,
    pub click: bool,
    /// The two buttons above each other: A and B, or X and Y.
    pub lower: bool,
    pub upper: bool,
    pub menu: bool,
}

/// Everything the headset knows at the start of a frame. Places are in the room, in metres.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub head: Pose,
    /// The left hand and the right one.
    pub hands: [Hand; 2],
}

/// Where the room is in the world, and the panel in the room, if it isn't stuck to the head.
pub struct Stage {
    pub room: Pose,
    pub panel: Option<Pose>,
}

fn explain(what: &str) -> impl Fn(xr::sys::Result) -> String {
    move |error| match error {
        xr::sys::Result::ERROR_FORM_FACTOR_UNAVAILABLE => "NO HEADSET FOUND - IS IT PLUGGED IN AND TURNED ON?".to_string(),
        _ => format!("{what} ({error})").to_uppercase(),
    }
}

/// The file that says which program looks after the headset.
#[cfg(windows)]
fn manifest() -> Option<PathBuf> {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            key: isize,
            folder: *const u16,
            name: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> i32;
    }
    const LOCAL_MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
    const ONLY_TEXT: u32 = 2;
    if let Some(file) = std::env::var_os("XR_RUNTIME_JSON") {
        return Some(file.into());
    }
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (folder, name) = (wide("SOFTWARE\\Khronos\\OpenXR\\1"), wide("ActiveRuntime"));
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let status = unsafe {
        RegGetValueW(
            LOCAL_MACHINE,
            folder.as_ptr(),
            name.as_ptr(),
            ONLY_TEXT,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let end = text.iter().position(|&letter| letter == 0)?;
    (status == 0 && end > 0).then(|| String::from_utf16_lossy(&text[..end]).into())
}

#[cfg(not(windows))]
fn manifest() -> Option<PathBuf> {
    std::env::var_os("XR_RUNTIME_JSON").map(PathBuf::from)
}

/// Finds the library's name in the file about it, which may start from that file's folder.
fn library_path(manifest: &Path, text: &str) -> Option<PathBuf> {
    let (_, rest) = text.split_once("\"library_path\"")?;
    let (_, rest) = rest.split_once('"')?;
    let mut name = String::new();
    let mut letters = rest.chars();
    loop {
        match letters.next()? {
            '"' => break,
            '\\' => name.push(letters.next()?),
            letter => name.push(letter),
        }
    }
    // Joining a full path gives just that path.
    Some(manifest.parent()?.join(name.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

/// Matches `XrNegotiateLoaderInfo`.
#[repr(C)]
struct LoaderInfo {
    kind: u32,
    version: u32,
    size: usize,
    min_interface: u32,
    max_interface: u32,
    min_api: xr::Version,
    max_api: xr::Version,
}

/// Matches `XrNegotiateRuntimeRequest`.
#[repr(C)]
struct RuntimeRequest {
    kind: u32,
    version: u32,
    size: usize,
    interface: u32,
    api: xr::Version,
    get_function: Option<xr::sys::pfn::GetInstanceProcAddr>,
}

/// Opens the headset program's library. Usually another library does that, but then everyone
/// who plays would need a copy of that one too.
fn load() -> Result<xr::Entry, String> {
    const NONE: &str = "NO HEADSET PROGRAM FOUND - STEAMVR IS ONE";
    let manifest = manifest().ok_or(NONE)?;
    let text = std::fs::read_to_string(&manifest).map_err(|_| NONE)?;
    let path = library_path(&manifest, &text).ok_or(NONE)?;
    let broken = |_| "THE HEADSET PROGRAM CAN'T BE OPENED".to_string();
    unsafe {
        #[cfg(windows)]
        let library: libloading::Library = {
            // Looks for whatever else it needs next to it.
            const FROM_ITS_FOLDER: u32 = 8;
            libloading::os::windows::Library::load_with_flags(&path, FROM_ITS_FOLDER).map_err(broken)?.into()
        };
        #[cfg(not(windows))]
        let library = libloading::Library::new(&path).map_err(broken)?;
        type Negotiate = unsafe extern "system" fn(*const LoaderInfo, *mut RuntimeRequest) -> xr::sys::Result;
        let negotiate: Negotiate = *library.get(b"xrNegotiateLoaderRuntimeInterface\0").map_err(broken)?;
        let info = LoaderInfo {
            kind: 1,
            version: 1,
            size: size_of::<LoaderInfo>(),
            min_interface: 1,
            max_interface: 1,
            min_api: xr::Version::new(1, 0, 0),
            max_api: xr::Version::new(1, 0x3ff, 0xfff),
        };
        let mut request = RuntimeRequest {
            kind: 3,
            version: 1,
            size: size_of::<RuntimeRequest>(),
            interface: 0,
            api: xr::Version::new(0, 0, 0),
            get_function: None,
        };
        let answer = negotiate(&info, &mut request);
        // It has to stay open until the game closes.
        std::mem::forget(library);
        let refused = explain("THE HEADSET PROGRAM REFUSED");
        if answer != xr::sys::Result::SUCCESS {
            return Err(refused(answer));
        }
        let get_function = request.get_function.ok_or(NONE)?;
        xr::Entry::from_get_instance_proc_addr(get_function, &()).map_err(refused)
    }
}

/// A headset that's there, but that nothing is shown on yet.
pub struct Found {
    instance: xr::Instance,
    system: xr::SystemId,
}

/// The connection to the graphics card, made so that the headset can share it.
pub struct Card {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// Turns names with spaces between them into what Vulkan takes. There are only a few, and
/// they're needed until the end anyway.
fn extension_names(names: &str) -> Vec<&'static CStr> {
    let names = names.split_whitespace().filter_map(|name| CString::new(name).ok());
    names.map(|name| &*Box::leak(name.into_boxed_c_str())).collect()
}

fn add_missing(list: &mut Vec<&'static CStr>, more: Vec<&'static CStr>) {
    for name in more {
        if !list.contains(&name) {
            list.push(name);
        }
    }
}

impl Found {
    pub fn look() -> Result<Self, String> {
        let entry = load()?;
        let offered = entry.enumerate_extensions().map_err(explain("THE HEADSET PROGRAM DOESN'T ANSWER"))?;
        if !offered.khr_vulkan_enable {
            return Err("THIS HEADSET PROGRAM CAN'T WORK WITH VULKAN".to_string());
        }
        let mut wanted = xr::ExtensionSet::default();
        wanted.khr_vulkan_enable = true;
        let about = xr::ApplicationInfo {
            application_name: "Voxel Engine",
            application_version: 1,
            engine_name: "Voxel Engine",
            engine_version: 1,
            api_version: xr::Version::new(1, 0, 0),
        };
        let instance = entry
            .create_instance(&about, &wanted, &[], &())
            .map_err(explain("THE HEADSET PROGRAM DIDN'T START"))?;
        let system = instance
            .system(xr::FormFactor::HEAD_MOUNTED_DISPLAY)
            .map_err(explain("NO HEADSET FOUND"))?;
        Ok(Self { instance, system })
    }

    /// Opens the graphics card that the headset is on.
    pub fn open_card(&self) -> Result<Card, String> {
        let trouble = explain("THE HEADSET CAN'T SHARE THE GRAPHICS CARD");
        let failed = |error: &dyn std::fmt::Display| {
            eprintln!("could not share the graphics card: {error}");
            "THE GRAPHICS CARD CAN'T BE SHARED".to_string()
        };
        // It has to be asked for this, even though anything it answers is fine.
        self.instance.graphics_requirements::<xr::Vulkan>(self.system).map_err(&trouble)?;
        let for_instance = extension_names(&self.instance.vulkan_legacy_instance_extensions(self.system).map_err(&trouble)?);
        let for_device = extension_names(&self.instance.vulkan_legacy_device_extensions(self.system).map_err(&trouble)?);
        let about = hal::InstanceDescriptor {
            name: "Voxel Engine",
            flags: wgpu::InstanceFlags::empty(),
            memory_budget_thresholds: Default::default(),
            backend_options: Default::default(),
            telemetry: None,
            display: None,
        };
        unsafe {
            let raw = hal::vulkan::Instance::init_with_callback(
                &about,
                Some(Box::new(move |args| add_missing(args.extensions, for_instance))),
            )
            .map_err(|error| failed(&error))?;
            let handle = raw.shared_instance().raw_instance().handle().as_raw();
            let card = self.instance.vulkan_graphics_device(self.system, handle as _).map_err(|error| {
                // It only knows once the headset is really running.
                eprintln!("the headset doesn't say which graphics card it's on: {error}");
                "THE HEADSET ISN'T READY - START STEAMVR AND CONNECT IT FIRST".to_string()
            })?;
            let exposed = raw
                .expose_adapter(vk::PhysicalDevice::from_raw(card as u64))
                .ok_or("THIS GRAPHICS CARD IS TOO OLD FOR THE HEADSET")?;
            let wanted = wgpu::DeviceDescriptor::default();
            let open = exposed
                .adapter
                .open_with_callback(
                    wanted.required_features,
                    &wanted.required_limits,
                    &wanted.memory_hints,
                    Some(Box::new(move |args| add_missing(args.extensions, for_device))),
                )
                .map_err(|error| failed(&error))?;
            let instance = wgpu::Instance::from_hal::<Vulkan>(raw);
            let adapter = instance.create_adapter_from_hal(exposed);
            let (device, queue) = adapter.create_device_from_hal(open, &wanted).map_err(|error| failed(&error))?;
            Ok(Card { instance, adapter, device, queue })
        }
    }
}

/// Pictures that the headset takes from the game, one after another.
struct Reel {
    // The game's side of them goes first, and only then the headset's.
    views: Vec<wgpu::TextureView>,
    textures: Vec<wgpu::Texture>,
    swapchain: xr::Swapchain<xr::Vulkan>,
    size: UVec2,
}

impl Reel {
    fn new(
        session: &xr::Session<xr::Vulkan>,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: UVec2,
    ) -> Result<Self, String> {
        let trouble = explain("THE HEADSET HAS NO ROOM FOR PICTURES");
        let number = FORMATS.iter().find(|(_, other)| *other == format).map_or(0, |(number, _)| *number);
        let swapchain = session
            .create_swapchain(&xr::SwapchainCreateInfo {
                create_flags: xr::SwapchainCreateFlags::EMPTY,
                usage_flags: xr::SwapchainUsageFlags::COLOR_ATTACHMENT | xr::SwapchainUsageFlags::SAMPLED,
                format: number as _,
                sample_count: 1,
                width: size.x,
                height: size.y,
                face_count: 1,
                array_size: 1,
                mip_count: 1,
            })
            .map_err(&trouble)?;
        let extent = wgpu::Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 };
        let mut textures = Vec::new();
        for image in swapchain.enumerate_images().map_err(&trouble)? {
            let raw = hal::TextureDescriptor {
                label: Some("headset"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUses::COLOR_TARGET | wgpu::TextureUses::RESOURCE,
                memory_flags: hal::MemoryFlags::empty(),
                texture_binding_view_dimension: None,
                view_formats: Vec::new(),
            };
            let about = wgpu::TextureDescriptor {
                label: Some("headset"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                texture_binding_view_dimension: None,
                view_formats: &[],
            };
            unsafe {
                let texture = {
                    let shared = device.as_hal::<Vulkan>().ok_or("THE GRAPHICS CARD CAN'T BE SHARED")?;
                    // The headset looks after the picture itself, so there's nothing to do at the end.
                    shared.texture_from_raw(
                        vk::Image::from_raw(image as u64),
                        &raw,
                        Some(Box::new(|| {})),
                        hal::vulkan::TextureMemory::External,
                    )
                };
                textures.push(device.create_texture_from_hal::<Vulkan>(
                    texture,
                    &about,
                    wgpu::TextureUses::COLOR_TARGET,
                    true,
                ));
            }
        }
        let views = textures.iter().map(|texture| texture.create_view(&Default::default())).collect();
        Ok(Self { views, textures, swapchain, size })
    }

    /// Waits for a picture that can be drawn on, and gives its number.
    fn take(&mut self) -> xr::Result<usize> {
        let number = self.swapchain.acquire_image()?;
        self.swapchain.wait_image(xr::Duration::INFINITE)?;
        Ok(number as usize)
    }

    fn whole(&self) -> xr::SwapchainSubImage<'_, xr::Vulkan> {
        let extent = xr::Extent2Di { width: self.size.x as i32, height: self.size.y as i32 };
        let rect = xr::Rect2Di { offset: xr::Offset2Di { x: 0, y: 0 }, extent };
        xr::SwapchainSubImage::new().swapchain(&self.swapchain).image_rect(rect)
    }
}

/// Everything on the controllers that does something.
struct Buttons {
    set: xr::ActionSet,
    hands: [xr::Path; 2],
    stick: xr::Action<xr::Vector2f>,
    trigger: xr::Action<f32>,
    squeeze: xr::Action<f32>,
    click: xr::Action<bool>,
    lower: xr::Action<bool>,
    upper: xr::Action<bool>,
    menu: xr::Action<bool>,
    aim: [xr::Space; 2],
    grip: [xr::Space; 2],
}

impl Buttons {
    fn new(instance: &xr::Instance, session: &xr::Session<xr::Vulkan>) -> xr::Result<Self> {
        let set = instance.create_action_set("playing", "Playing", 0)?;
        let hands = [instance.string_to_path(xr::USER_HAND_LEFT)?, instance.string_to_path(xr::USER_HAND_RIGHT)?];
        let stick = set.create_action::<xr::Vector2f>("stick", "Walk and turn", &hands)?;
        let trigger = set.create_action::<f32>("trigger", "Dig and build", &hands)?;
        let squeeze = set.create_action::<f32>("squeeze", "Go down and reset the height", &hands)?;
        let click = set.create_action::<bool>("click", "Run and fly", &hands)?;
        let lower = set.create_action::<bool>("lower", "Jump and call a spirit", &hands)?;
        let upper = set.create_action::<bool>("upper", "Open the pack and use a technique", &hands)?;
        let menu = set.create_action::<bool>("menu", "Go to your worlds", &hands)?;
        let aim = set.create_action::<xr::Posef>("aim", "Point", &hands)?;
        let grip = set.create_action::<xr::Posef>("grip", "Hold", &hands)?;

        // Which controllers there are, and the parts of each that do something.
        let profiles: [(&str, &[&str]); 5] = [
            ("oculus/touch_controller", &[
                "stick * thumbstick", "click * thumbstick/click", "trigger * trigger/value", "squeeze * squeeze/value",
                "lower left x/click", "upper left y/click", "lower right a/click", "upper right b/click", "menu left menu/click",
            ]),
            ("valve/index_controller", &[
                "stick * thumbstick", "click * thumbstick/click", "trigger * trigger/value", "squeeze * squeeze/value",
                "lower * a/click", "upper * b/click",
            ]),
            ("htc/vive_controller", &[
                "stick * trackpad", "click left trackpad/click", "lower right trackpad/click", "trigger * trigger/value",
                "squeeze * squeeze/click", "upper right menu/click", "menu left menu/click",
            ]),
            ("microsoft/motion_controller", &[
                "stick * thumbstick", "click * thumbstick/click", "trigger * trigger/value", "squeeze * squeeze/click",
                "lower right trackpad/click", "upper right menu/click", "menu left menu/click",
            ]),
            ("khr/simple_controller", &["trigger * select/click", "upper right menu/click", "menu left menu/click"]),
        ];
        for (profile, parts) in profiles {
            let mut bindings = Vec::new();
            for part in parts.iter().copied().chain(["aim * aim/pose", "grip * grip/pose"]) {
                let mut words = part.split(' ');
                let (Some(action), Some(side), Some(input)) = (words.next(), words.next(), words.next()) else {
                    continue;
                };
                for hand in ["left", "right"].into_iter().filter(|hand| side == "*" || side == *hand) {
                    let path = instance.string_to_path(&format!("/user/hand/{hand}/input/{input}"))?;
                    bindings.push(match action {
                        "stick" => xr::Binding::new(&stick, path),
                        "trigger" => xr::Binding::new(&trigger, path),
                        "squeeze" => xr::Binding::new(&squeeze, path),
                        "click" => xr::Binding::new(&click, path),
                        "lower" => xr::Binding::new(&lower, path),
                        "upper" => xr::Binding::new(&upper, path),
                        "menu" => xr::Binding::new(&menu, path),
                        "aim" => xr::Binding::new(&aim, path),
                        _ => xr::Binding::new(&grip, path),
                    });
                }
            }
            let path = instance.string_to_path(&format!("/interaction_profiles/{profile}"))?;
            if let Err(error) = instance.suggest_interaction_profile_bindings(path, &bindings) {
                // The other kinds may still work.
                eprintln!("controllers of the kind {profile} won't work: {error}");
            }
        }
        session.attach_action_sets(&[&set])?;
        let spaces = |action: &xr::Action<xr::Posef>| -> xr::Result<[xr::Space; 2]> {
            Ok([
                action.create_space(session, hands[0], xr::Posef::IDENTITY)?,
                action.create_space(session, hands[1], xr::Posef::IDENTITY)?,
            ])
        };
        let (aim, grip) = (spaces(&aim)?, spaces(&grip)?);
        Ok(Self { set, hands, stick, trigger, squeeze, click, lower, upper, menu, aim, grip })
    }

    fn read(&self, session: &xr::Session<xr::Vulkan>, room: &xr::Space, time: xr::Time) -> xr::Result<[Hand; 2]> {
        session.sync_actions(&[(&self.set).into()])?;
        let place = |space: &xr::Space| -> xr::Result<Option<Pose>> {
            let found = space.locate(room, time)?;
            let needed = xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID;
            Ok(found.location_flags.contains(needed).then(|| Pose::read(found.pose)))
        };
        let mut hands = [Hand::default(); 2];
        for (i, hand) in hands.iter_mut().enumerate() {
            let path = self.hands[i];
            let number = |action: &xr::Action<f32>| action.state(session, path).map(|state| state.current_state);
            let is_down = |action: &xr::Action<bool>| action.state(session, path).map(|state| state.current_state);
            let stick = self.stick.state(session, path)?.current_state;
            *hand = Hand {
                aim: place(&self.aim[i])?,
                grip: place(&self.grip[i])?,
                stick: Vec2::new(stick.x, stick.y),
                trigger: number(&self.trigger)?,
                squeeze: number(&self.squeeze)?,
                click: is_down(&self.click)?,
                lower: is_down(&self.lower)?,
                upper: is_down(&self.upper)?,
                menu: is_down(&self.menu)?,
            };
        }
        Ok(hands)
    }
}

/// Shows what the headset sees in the window too.
struct Mirror {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl Mirror {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mirror"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/mirror.wgsl").into()),
        });
        let layer = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mirror"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_mirror"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_mirror"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState { color: layer, alpha: layer }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mirror"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { layout: pipeline.get_bind_group_layout(0), pipeline, sampler }
    }

    /// Fills the window with the middle part of an eye's picture, with the panel on top.
    fn draw(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        window: Vec2,
        eye: (&wgpu::TextureView, Vec2),
        panel: &wgpu::TextureView,
    ) {
        let (eye, size) = eye;
        let (wide, narrow) = (window.x / window.y, size.x / size.y);
        let part = Vec2::new(wide / narrow, narrow / wide).min(Vec2::ONE);
        let groups = [(eye, part), (panel, Vec2::ONE)].map(|(view, part)| {
            let part = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mirror"),
                contents: bytemuck::bytes_of(&[part.x, part.y, 0.0, 0.0]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mirror"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: part.as_entire_binding() },
                ],
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("mirror"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        for group in &groups {
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// A connection to the headset. Everything in it goes in this order at the end.
struct Link {
    reels: [Reel; 2],
    panel: Reel,
    buttons: Buttons,
    room: xr::Space,
    face: xr::Space,
    stream: xr::FrameStream<xr::Vulkan>,
    waiter: xr::FrameWaiter,
    session: xr::Session<xr::Vulkan>,
}

pub struct Headset {
    link: Link,
    mirror: Mirror,
    device: wgpu::Device,
    instance: xr::Instance,
    is_running: bool,
    is_over: bool,
    /// The frame that's being made, and where both eyes will be when it's shown.
    frame: Option<xr::FrameState>,
    eyes: [xr::View; 2],
}

impl Drop for Headset {
    fn drop(&mut self) {
        // The card may still be busy with the last pictures.
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }
}

impl Headset {
    /// Starts showing things. The window has to use one of the formats that suit the headset,
    /// which `choose` picks out of a list.
    pub fn new(
        found: Found,
        card: &Card,
        sharpness: f32,
        choose: impl Fn(&[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat>,
    ) -> Result<(Self, wgpu::TextureFormat), String> {
        let Found { instance, system } = found;
        let trouble = explain("THE HEADSET DIDN'T START");
        let device = &card.device;
        let about = unsafe {
            let shared = device.as_hal::<Vulkan>().ok_or("THE GRAPHICS CARD CAN'T BE SHARED")?;
            xr::vulkan::SessionCreateInfo {
                instance: shared.shared_instance().raw_instance().handle().as_raw() as _,
                physical_device: shared.raw_physical_device().as_raw() as _,
                device: shared.raw_device().handle().as_raw() as _,
                queue_family_index: shared.queue_family_index(),
                queue_index: 0,
            }
        };
        let (session, waiter, stream) =
            unsafe { instance.create_session::<xr::Vulkan>(system, &about) }.map_err(&trouble)?;
        let offered = session.enumerate_swapchain_formats().map_err(&trouble)?;
        let known: Vec<wgpu::TextureFormat> = offered
            .iter()
            .filter_map(|number| FORMATS.iter().find(|(other, _)| *other == *number as u32).map(|(_, format)| *format))
            .collect();
        let format = choose(&known).ok_or("THE HEADSET AND THE WINDOW NEED DIFFERENT COLOURS")?;

        let views = instance.enumerate_view_configuration_views(system, STEREO).map_err(&trouble)?;
        if views.len() != 2 {
            return Err("THIS HEADSET DOESN'T HAVE TWO EYES".to_string());
        }
        let size = eye_size(&views[0], sharpness);
        println!("Headset: {} x {} pixels for each eye", size.x, size.y);
        let reel = |size| Reel::new(&session, device, format, size);
        let link = Link {
            reels: [reel(size)?, reel(size)?],
            panel: reel(PANEL)?,
            buttons: Buttons::new(&instance, &session).map_err(&trouble)?,
            room: session.create_reference_space(xr::ReferenceSpaceType::LOCAL, xr::Posef::IDENTITY).map_err(&trouble)?,
            face: session.create_reference_space(xr::ReferenceSpaceType::VIEW, xr::Posef::IDENTITY).map_err(&trouble)?,
            stream,
            waiter,
            session,
        };
        let headset = Self {
            link,
            mirror: Mirror::new(device, format),
            device: device.clone(),
            instance,
            is_running: false,
            is_over: false,
            frame: None,
            eyes: Default::default(),
        };
        Ok((headset, format))
    }

    /// Size of the picture for each eye.
    pub fn size(&self) -> UVec2 {
        self.link.reels[0].size
    }

    /// Whether it has been switched off or lost.
    pub fn is_over(&self) -> bool {
        self.is_over
    }

    /// Starts a frame, and waits until it's time for that. Gives nothing while nobody can see
    /// anything in the headset, such as before it's ready.
    pub fn begin(&mut self) -> Option<Motion> {
        match self.try_begin() {
            Ok(motion) => motion,
            Err(error) => {
                eprintln!("lost the headset: {error}");
                (self.is_over, self.is_running, self.frame) = (true, false, None);
                None
            }
        }
    }

    fn try_begin(&mut self) -> xr::Result<Option<Motion>> {
        let mut storage = xr::EventDataBuffer::new();
        while let Some(event) = self.instance.poll_event(&mut storage)? {
            match event {
                xr::Event::SessionStateChanged(change) => match change.state() {
                    xr::SessionState::READY => {
                        self.link.session.begin(STEREO)?;
                        self.is_running = true;
                    }
                    xr::SessionState::STOPPING => {
                        self.link.session.end()?;
                        self.is_running = false;
                    }
                    xr::SessionState::EXITING | xr::SessionState::LOSS_PENDING => self.is_over = true,
                    _ => {}
                },
                xr::Event::InstanceLossPending(_) => self.is_over = true,
                _ => {}
            }
        }
        if !self.is_running || self.is_over {
            return Ok(None);
        }
        let link = &mut self.link;
        let frame = link.waiter.wait()?;
        link.stream.begin()?;
        if !frame.should_render {
            // It's lying on a table, so the game goes on in the window.
            link.stream.end(frame.predicted_display_time, xr::EnvironmentBlendMode::OPAQUE, &[])?;
            return Ok(None);
        }
        self.frame = Some(frame);
        let time = frame.predicted_display_time;
        let (flags, views) = link.session.locate_views(STEREO, time, &link.room)?;
        // While it can't tell, the head stays where it was.
        if flags.contains(xr::ViewStateFlags::ORIENTATION_VALID | xr::ViewStateFlags::POSITION_VALID)
            && let [left, right] = views[..]
        {
            if self.eyes[0].fov.angle_right == 0.0 {
                // Helps to find out what's wrong with a picture.
                for (name, eye) in [("left", left), ("right", right)] {
                    let sides = [eye.fov.angle_left, eye.fov.angle_right, eye.fov.angle_up, eye.fov.angle_down];
                    let pose = Pose::read(eye.pose);
                    println!(
                        "Headset: the {name} eye sees {:.0?} degrees to the left, right, up and down, from {:.2} towards {:.2} with {:.2} on top",
                        sides.map(f32::to_degrees), pose.position, pose.forward(), pose.rotation * Vec3::Y,
                    );
                }
            }
            self.eyes = [left, right];
        }
        let [left, right] = self.eyes.map(|eye| Pose::read(eye.pose));
        let head = Pose {
            position: (left.position + right.position) * 0.5,
            rotation: left.rotation.slerp(right.rotation, 0.5),
        };
        let hands = link.buttons.read(&link.session, &link.room, time)?;
        Ok(Some(Motion { head, hands }))
    }

    /// Draws both eyes and the panel, and finishes the frame. `mirror` is the window, with its
    /// size.
    pub fn show(
        &mut self,
        queue: &wgpu::Queue,
        scene: &mut Scene,
        moment: &Moment,
        stage: &Stage,
        mirror: Option<(&wgpu::TextureView, Vec2)>,
    ) {
        let Some(frame) = self.frame.take() else {
            return;
        };
        let done = self.try_show(frame, queue, scene, moment, stage, mirror);
        if let Err(error) = done {
            eprintln!("lost the headset: {error}");
            (self.is_over, self.is_running) = (true, false);
        }
    }

    fn try_show(
        &mut self,
        frame: xr::FrameState,
        queue: &wgpu::Queue,
        scene: &mut Scene,
        moment: &Moment,
        stage: &Stage,
        mirror: Option<(&wgpu::TextureView, Vec2)>,
    ) -> xr::Result<()> {
        let link = &mut self.link;
        let slopes = self.eyes.map(|eye| {
            let fov = eye.fov;
            Slopes { left: fov.angle_left.tan(), right: fov.angle_right.tan(), up: fov.angle_up.tan(), down: fov.angle_down.tan() }
        });
        // Both eyes share the shadows, which have to reach as far to the side as either sees.
        let far = |sides: [f32; 4]| sides.into_iter().fold(0.1, |most: f32, side| most.max(side.abs()));
        let across = far([slopes[0].left, slopes[0].right, slopes[1].left, slopes[1].right]);
        let upright = far([slopes[0].up, slopes[0].down, slopes[1].up, slopes[1].down]);
        let around = moment.camera.clone().with_fov(upright.atan() * 2.0);

        let mut taken = [0; 2];
        for i in 0..2 {
            taken[i] = link.reels[i].take()?;
            let eye = stage.room.then(Pose::read(self.eyes[i].pose));
            let camera = Camera::through(eye.position, eye.rotation, slopes[i]);
            let moment = Moment { camera: &camera, ..*moment };
            let eye = Eye { around: &around, aspect: across / upright, is_second: i == 1 };
            let mut encoder = self.device.create_command_encoder(&Default::default());
            scene.draw_eye(queue, &mut encoder, &link.reels[i].views[taken[i]], &moment, Some(eye));
            // Each eye has its own view, which is only sent along with this.
            queue.submit([encoder.finish()]);
        }
        let number = link.panel.take()?;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        scene.draw_panel(&mut encoder, &link.panel.views[number]);
        if let Some((output, window)) = mirror {
            let eye = (&link.reels[0].views[taken[0]], link.reels[0].size.as_vec2());
            self.mirror.draw(&self.device, &mut encoder, output, window, eye, &link.panel.views[number]);
            // The headset wants them back the way it gave them.
            let used = [&link.reels[0].textures[taken[0]], &link.panel.textures[number]];
            encoder.transition_resources(
                std::iter::empty(),
                used.into_iter().map(|texture| wgpu::TextureTransition {
                    texture,
                    selector: None,
                    state: wgpu::TextureUses::COLOR_TARGET,
                }),
            );
        }
        queue.submit([encoder.finish()]);
        for reel in link.reels.iter_mut().chain([&mut link.panel]) {
            reel.swapchain.release_image()?;
        }

        let views = [0, 1].map(|i| {
            xr::CompositionLayerProjectionView::new()
                .pose(self.eyes[i].pose)
                .fov(self.eyes[i].fov)
                .sub_image(link.reels[i].whole())
        });
        let world = xr::CompositionLayerProjection::new().space(&link.room).views(&views);
        let (space, pose, (width, _)) = match &stage.panel {
            Some(pose) => (&link.room, *pose, OPEN_PANEL),
            None => (&link.face, Pose { position: Vec3::NEG_Z * WORN_PANEL.1, ..Pose::START }, WORN_PANEL),
        };
        let panel = xr::CompositionLayerQuad::new()
            .layer_flags(xr::CompositionLayerFlags::BLEND_TEXTURE_SOURCE_ALPHA)
            .space(space)
            .eye_visibility(xr::EyeVisibility::BOTH)
            .sub_image(link.panel.whole())
            .pose(pose.write())
            .size(xr::Extent2Df { width, height: width * PANEL.y as f32 / PANEL.x as f32 });
        link.stream.end(frame.predicted_display_time, xr::EnvironmentBlendMode::OPAQUE, &[&world, &panel])
    }
}

/// How large to draw each eye. Sharpness is 1 for the usual.
fn eye_size(view: &xr::ViewConfigurationView, sharpness: f32) -> UVec2 {
    let asked = UVec2::new(view.recommended_image_rect_width, view.recommended_image_rect_height).as_vec2();
    let most = UVec2::new(view.max_image_rect_width, view.max_image_rect_height);
    let fits = (MOST_PIXELS / (asked.x * asked.y)).sqrt().min(1.0);
    // Even numbers, because some steps are drawn at half the size.
    let size = (asked * fits * sharpness * 0.5).round().as_uvec2() * 2;
    size.min(most).max(UVec2::splat(64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headset_programs_are_found_from_their_files() {
        let folder = Path::new("programs").join("headset");
        let text = "{ \"file_format_version\": \"1.0.0\", \"runtime\": { \"library_path\": \"bin\\\\client.dll\" } }";
        let found = library_path(&folder.join("about.json"), text).unwrap();
        assert_eq!(found, folder.join("bin\\client.dll"));
        assert_eq!(library_path(&folder.join("about.json"), "{}"), None);
        assert_eq!(library_path(&folder.join("about.json"), "{ \"library_path\": \"never ends"), None);
    }

    #[test]
    fn eyes_get_no_more_pixels_than_the_card_can_take() {
        let view = |width, height| xr::ViewConfigurationView {
            recommended_image_rect_width: width,
            max_image_rect_width: 8192,
            recommended_image_rect_height: height,
            max_image_rect_height: 8192,
            recommended_swapchain_sample_count: 1,
            max_swapchain_sample_count: 1,
        };
        assert_eq!(eye_size(&view(1200, 1400), 1.0), UVec2::new(1200, 1400));
        let large = eye_size(&view(3000, 3200), 1.0);
        assert!((large.x * large.y) as f32 <= MOST_PIXELS * 1.01 && large.x % 2 == 0);
        assert!((large.x as f32 / large.y as f32 - 3000.0 / 3200.0).abs() < 0.01);
        assert!(eye_size(&view(1200, 1400), 0.5).x == 600);
    }

    #[test]
    fn poses_follow_each_other() {
        let room = Pose { position: Vec3::new(10.0, 0.0, 0.0), rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2) };
        let hand = room.then(Pose { position: Vec3::NEG_Z, rotation: Quat::IDENTITY });
        assert!(hand.position.distance(Vec3::new(9.0, 0.0, 0.0)) < 1e-5);
        assert!(hand.forward().distance(Vec3::NEG_X) < 1e-5);
    }
}
