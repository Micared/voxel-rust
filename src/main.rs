// The finished game is only a window, without a console behind it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod air;
#[cfg(test)]
mod bmp;
mod body;
mod camera;
mod caves;
mod chunk;
mod circuits;
mod climate;
mod controls;
mod cyclones;
mod disasters;
mod eruptions;
mod geology;
mod heat;
mod hotbar;
mod hud;
mod inventory;
mod items;
mod lava;
mod life;
mod light;
mod menu;
mod mesh;
mod mobs;
mod mods;
mod moisture;
mod net;
mod noise;
mod pack;
mod party;
mod player;
mod reader;
mod renderer;
mod save;
mod scene;
mod shadows;
mod shape;
mod shots;
mod sky;
mod sound;
mod storms;
mod studio;
mod terrain;
mod textures;
mod trees;
mod visibility;
mod water;
mod world;

use std::{
    hash::{BuildHasher, RandomState},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use glam::{IVec3, Vec2, Vec3, Vec4};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{DeviceEvent, DeviceId, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};

use camera::Camera;
use chunk::Block;
use controls::Controls;
use geology::SEA_LEVEL;
use disasters::Disasters;
use eruptions::{Chambers, Eruptions};
use hotbar::Hotbar;
use hud::{FrameCounter, Hud};
use items::{Item, Need, Thing};
use life::{Life, Survivor};
use menu::{Choice, Menu};
use mobs::{Herds, Kind, Mobs};
use net::Link;
use pack::{Outcome, Screen};
use party::{Action, Guest, Host, News, Peer, Stage, Waiting};
use player::{Gear, Player};
use reader::Reader;
use renderer::Renderer;
use save::{Save, Store};
use scene::Moment;
use shots::{Hit, Shots};
use sound::{Ambience, Effect, Sound};
use storms::{Forecast, Storms};
use terrain::{EDITION, Terrain};
use water::LAKE_LEVEL;
use world::{Changes, MeshUpdate, Role, World};

/// The land behind the first screen. New worlds get a random one.
const SEED: u32 = 1337;
/// Longest step the camera takes in one frame, so a stall doesn't fling it away.
const MAX_FRAME_SECONDS: f32 = 0.1;
/// Shortest step that the world takes. Frames that come faster than this are still drawn, but
/// with steps any smaller, rounding would make things stick or jitter.
const MIN_STEP: f32 = 0.002;
/// Length of a day and night, in seconds.
const DAY_LENGTH: f32 = 1200.0;
/// How much faster the day passes while T is held.
const FAST_FORWARD: f32 = 80.0;
/// Time of day at the start, where 0.25 is sunrise and 0.5 is noon.
const START_TIME: f32 = 0.34;
/// How far the camera stays from the player when looking from outside, in blocks.
const VIEW_FROM: f32 = 4.5;
/// Time between blocks while a mouse button is held down.
const EDIT_INTERVAL: Duration = Duration::from_millis(180);
/// The same for the chisel, which takes smaller bites.
const CHISEL_INTERVAL: Duration = Duration::from_millis(90);
/// How far away an explosion still lights up the screen, in blocks.
const BLAST_SEEN_FROM: f32 = 60.0;
/// Animals this close to an explosion or a falling lump of lava run away, in blocks.
const BLAST_HEARD_FROM: f32 = 32.0;
const BOMB_HEARD_FROM: f32 = 14.0;
const FIRE_FELT_FROM: f32 = 7.0;
/// How far away an animal can be prodded, in blocks.
const ARM_LENGTH: f32 = 4.5;
/// The strongest wind that can push the player around, so a hurricane doesn't throw anyone off
/// the map.
const STRONGEST_PUSH: f32 = 24.0;
/// How far away things can be dug up in survival, in blocks, and how near a workbench has to be.
const SURVIVAL_REACH: f32 = 6.0;
const STATION_REACH: i32 = 4;
/// Time between blows, between arrows and between bites.
const BLOW_INTERVAL: Duration = Duration::from_millis(450);
const ARROW_INTERVAL: Duration = Duration::from_millis(800);
const BITE_INTERVAL: Duration = Duration::from_millis(600);
/// How far away explosions hurt, in blocks, and those of meteors.
const BLAST_HURTS: f32 = 9.0;
const IMPACT_HURTS: f32 = 34.0;
/// Damage per second in lava and in fire, and by lightning and lumps of lava close by.
const LAVA_DAMAGE: f32 = 45.0;
const FIRE_DAMAGE: f32 = 12.0;
const LIGHTNING_DAMAGE: f32 = 55.0;
const LUMP_DAMAGE: f32 = 40.0;
const HITS_WITHIN: f32 = 3.0;
/// The weather repeats after this many seconds.
const WEATHER_CYCLE: f64 = 1_000_000.0;
/// Bees stay at home when it blows harder than this, in blocks per second.
const TOO_WINDY: f32 = 10.0;
/// Seconds between fresh looks at which liquids can be heard, and between hisses.
const LISTEN_INTERVAL: f32 = 0.25;
const HISS_INTERVAL: f32 = 0.18;
/// Seconds that a message stays on the screen.
const MESSAGE_TIME: f32 = 5.0;
/// The same for the code that friends need, which takes a while to pass on.
const INVITE_TIME: f32 = 20.0;
/// Time between steps while the window is minimised and others are still playing.
const HIDDEN_INTERVAL: Duration = Duration::from_millis(16);
/// Names of others say how far away they are from this distance on, in blocks.
const TELLS_DISTANCE: f32 = 40.0;
/// Most puffs of steam per frame that others are told about.
const MOST_STEAM: usize = 4;
/// Time between saves while playing. It's saved on closing the window as well.
const SAVE_INTERVAL: Duration = Duration::from_secs(60);
/// Distance on a touchpad that counts as one notch of a mouse wheel, in pixels.
const PIXELS_PER_NOTCH: f32 = 40.0;
/// How fast the view turns behind the first screen, in radians per second.
const MENU_TURN: f32 = 0.03;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Dig,
    Place,
}

/// Where the world is seen from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Eyes,
    Behind,
    Front,
}

impl View {
    fn next(self) -> Self {
        match self {
            View::Eyes => View::Behind,
            View::Behind => View::Front,
            View::Front => View::Eyes,
        }
    }
}

fn title(selected: Block, forecast: Forecast) -> String {
    format!("Voxel Engine - {} - {forecast:?} weather", hotbar::name(selected))
}

/// The weather goes by the real time, so it carries on while nobody is playing.
fn weather_clock() -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0.0, |time| time.as_secs_f64() % WEATHER_CYCLE)
}

/// How far the world moves on in a frame. Time that's too short for a step is saved up.
fn step(saved: &mut f32, frame_seconds: f32) -> f32 {
    *saved += frame_seconds;
    if *saved < MIN_STEP {
        return 0.0;
    }
    std::mem::take(saved).min(MAX_FRAME_SECONDS)
}

/// A world where nothing has happened yet.
fn new_save(seed: u32) -> Save {
    let (slots, selected) = Hotbar::new().contents();
    Save {
        edition: EDITION,
        seed,
        time_of_day: START_TIME,
        // On the ground, in the middle of a block.
        position: World::new(seed).start() + Vec3::new(0.5, 0.1, 0.5),
        looking: Vec3::new(1.0, -0.1, -1.0),
        is_flying: false,
        slots,
        selected,
        changes: Changes::default(),
        herds: Herds::default(),
        chambers: Chambers::new(),
        survivor: Survivor::default(),
    }
}

/// Picks land at random. For survival, it takes a place where that's possible.
fn new_seed(is_survival: bool) -> u32 {
    let random = RandomState::new();
    let seed = |i: u32| random.hash_one(i) as u32;
    let is_good = |i: &u32| Terrain::new(seed(*i), EDITION).is_good_start();
    let good = if is_survival { (0..400).find(is_good) } else { None };
    seed(good.unwrap_or(0))
}

/// Where a visitor's things are kept, for when they come back to the same world.
fn visit_file(seed: u32) -> Option<std::path::PathBuf> {
    save::folder().map(|folder| folder.join("visits").join(format!("{seed:08x}.bag")))
}

struct App {
    renderer: Option<Renderer>,
    sound: Option<Sound>,
    /// Water and lava that can be heard, and the seconds until the next look, the next bit of
    /// a burning fuse and the next hiss.
    liquids: (f32, f32),
    /// How closed in the player is, and how big the room or cave is, both from 0 to 1.
    room: (f32, f32),
    listen_timer: f32,
    fuse_timer: f32,
    hiss_timer: f32,
    was_wet: bool,
    /// The first screen, while it's open. The world behind it is only for show.
    menu: Option<Menu>,
    /// Others in this world, or the host if it's someone else's. That one is also there while
    /// the first screen waits for an answer.
    host: Option<Host>,
    guest: Option<Guest>,
    store: Store,
    next_save: Instant,
    seed: u32,
    edition: u32,
    world: World,
    player: Player,
    /// Daylight on the player, which follows changes smoothly.
    player_daylight: f32,
    /// The player's eyes.
    camera: Camera,
    view: View,
    storms: Storms,
    eruptions: Eruptions,
    disasters: Disasters,
    mobs: Mobs,
    reader: Reader,
    /// Something to tell the player, and the seconds it stays.
    message: (String, f32),
    frame_counter: FrameCounter,
    shows_frame_rate: bool,
    /// Seconds since the start.
    time: f64,
    /// Time that hasn't been long enough for a step yet.
    saved_time: f32,
    time_of_day: f32,
    controls: Controls,
    mouse_captured: bool,
    /// What the held mouse button is doing.
    tool: Option<Tool>,
    next_edit: Instant,
    /// Whether digging takes small pieces instead of whole blocks.
    is_chiselling: bool,
    /// Light of an explosion, from 0 to 1, which fades quickly.
    flash: f32,
    hotbar: Hotbar,
    /// Health and belongings, which only matter in survival.
    survivor: Survivor,
    /// The screen with the pack, while it's open.
    screen: Option<Screen>,
    shots: Shots,
    /// The block being dug up, and how far along that is, from 0 to 1.
    digging: Option<(IVec3, f32)>,
    next_blow: Instant,
    /// How red the screen is after getting hurt, from 0 to 1, and what did it last.
    pain: f32,
    cause: &'static str,
    random: u32,
    is_inventory_open: bool,
    /// Rows of the inventory above the top of its panel.
    inventory_row: usize,
    /// Where the mouse points, in pixels from the top left of the window.
    mouse: Vec2,
    last_frame: Instant,
}

impl App {
    fn new() -> Self {
        Self {
            menu: Some(Menu::new(save::folder())),
            ..Self::playing(Store::nowhere(), new_save(SEED))
        }
    }

    /// The start of a session in a world.
    fn playing(store: Store, save: Save) -> Self {
        let world = World::with_changes(save.seed, save.edition, save.changes);
        let mut player = Player::new(save.position);
        player.is_flying = save.is_flying;
        let eye = player.eye();
        let mut storms = Storms::new(save.seed);
        storms.set_clock(weather_clock());
        Self {
            renderer: None,
            sound: None,
            liquids: (0.0, 0.0),
            room: (0.0, 0.0),
            listen_timer: 0.0,
            fuse_timer: 0.0,
            hiss_timer: 0.0,
            was_wet: true,
            menu: None,
            host: None,
            guest: None,
            store,
            next_save: Instant::now() + SAVE_INTERVAL,
            seed: save.seed,
            edition: save.edition,
            world,
            player,
            player_daylight: 1.0,
            camera: Camera::looking_at(eye, eye + save.looking),
            view: View::Eyes,
            storms,
            eruptions: Eruptions::new(save.seed ^ save.time_of_day.to_bits(), save.chambers),
            disasters: Disasters::new(save.seed ^ save.time_of_day.to_bits()),
            mobs: Mobs::new(save.seed, save.herds),
            reader: Reader::new(),
            message: (String::new(), 0.0),
            frame_counter: FrameCounter::default(),
            shows_frame_rate: true,
            time: 0.0,
            saved_time: 0.0,
            time_of_day: save.time_of_day,
            controls: Controls::default(),
            mouse_captured: false,
            tool: None,
            next_edit: Instant::now(),
            is_chiselling: false,
            flash: 0.0,
            hotbar: Hotbar::with_contents(save.slots, save.selected),
            survivor: save.survivor,
            screen: None,
            shots: Shots::default(),
            digging: None,
            next_blow: Instant::now(),
            pain: 0.0,
            cause: "",
            random: save.seed | 1,
            is_inventory_open: false,
            inventory_row: 0,
            mouse: Vec2::ZERO,
            last_frame: Instant::now(),
        }
    }

    /// Leaves the first screen and goes into a world.
    fn enter(&mut self, store: Store, save: Save) {
        let reads_world = self.reader.is_open;
        let mut renderer = self.renderer.take();
        if let Some(renderer) = &mut renderer {
            renderer.remove_all_chunks();
        }
        *self = Self {
            renderer,
            sound: self.sound.take(),
            shows_frame_rate: self.shows_frame_rate,
            mouse: self.mouse,
            ..Self::playing(store, save)
        };
        self.reader.is_open = reads_world;
        self.capture_mouse();
        self.update_title();
    }

    /// Goes into the world of someone else, once they've answered.
    fn wait_for_host(&mut self) {
        let Some(guest) = self.guest.as_mut().filter(|_| self.menu.is_some()) else {
            return;
        };
        match guest.wait() {
            Waiting::Still => {}
            Waiting::In(answer) => {
                let (mut save, clock, forecast) = *answer;
                let bag = visit_file(save.seed).and_then(|file| std::fs::read(file).ok());
                if save.survivor.is_on
                    && let Some(mine) = bag.and_then(|bytes| Survivor::decode(&bytes))
                {
                    save.survivor = Survivor { is_on: true, ..mine };
                }
                let guest = self.guest.take();
                self.enter(Store::nowhere(), save);
                self.guest = guest;
                self.world.set_role(Role::Guest);
                self.storms.follow(clock, forecast);
            }
            Waiting::Failed(problem) => {
                self.guest = None;
                if let Some(menu) = &mut self.menu {
                    menu.stop_waiting(problem);
                }
            }
        }
    }

    /// Lets others join, or shows the code for it again.
    fn invite(&mut self) {
        let message = if self.guest.is_some() {
            "ONLY THE HOST CAN INVITE FRIENDS".to_string()
        } else {
            if self.host.as_ref().is_none_or(Host::has_failed) {
                let name = party::saved_name().unwrap_or("HOST".to_string());
                self.host = Some(Host::new(Link::host(), name, self.seed, self.edition));
                self.world.set_role(Role::Host);
            }
            self.host.as_ref().map(Host::invite).unwrap_or_default()
        };
        self.message = (message, INVITE_TIME);
    }

    /// Keeps up with the others in this world, if there are any.
    fn update_party(&mut self, ears: &Camera, dt: f32) {
        if self.menu.is_some() {
            return;
        }
        let mut stage = Stage {
            world: &mut self.world,
            mobs: &mut self.mobs,
            eruptions: &mut self.eruptions,
            disasters: &mut self.disasters,
            storms: &mut self.storms,
            time_of_day: &mut self.time_of_day,
            player: &self.player,
            camera: &self.camera,
        };
        let news = if let Some(host) = &mut self.host {
            host.is_survival = self.survivor.is_on;
            host.update(&mut stage, dt)
        } else if let Some(guest) = &mut self.guest {
            match guest.update(&mut stage, dt) {
                Ok(news) => news,
                Err(problem) => {
                    self.leave();
                    if let Some(menu) = &mut self.menu {
                        menu.complain(problem);
                    }
                    return;
                }
            }
        } else {
            return;
        };
        for news in news {
            match news {
                News::Strike(target) => {
                    self.storms.show_bolt(target);
                    self.feel_strike(target);
                    self.play_at(Effect::Thunder, 1.0, 140.0, target, ears);
                }
                News::Blast(blast) => self.feel_blast(blast, ears),
                News::Steam(steam) => {
                    self.eruptions.steam(steam);
                    if self.hiss_timer <= 0.0 {
                        self.hiss_timer = HISS_INTERVAL;
                        self.play_at(Effect::Hiss, 0.3, 9.0, steam, ears);
                    }
                }
                News::Knock(point, effect, volume) => {
                    self.play_at(effect, volume, 8.0, point, ears);
                }
                News::Hurt(damage, from) => self.take_blow(damage, from),
                News::Loot(item, count) => self.gain(item, count),
                News::Throw(from, velocity) => {
                    self.shots.throw(from, velocity, Kind::Slinger.strength());
                }
                News::Tell(text) => {                    let has_code = self.host.as_ref().is_some_and(|host| {
                        host.invitation().is_some_and(|invitation| text.starts_with(&invitation))
                    });
                    self.message = (text, if has_code { INVITE_TIME } else { MESSAGE_TIME });
                }
            }
        }
    }

    fn peers(&self) -> impl Iterator<Item = &Peer> {
        let guests = self.host.iter().flat_map(Host::peers);
        guests.chain(self.guest.iter().flat_map(Guest::peers))
    }

    /// Tells the others in this world that something happened, if it's this player's.
    fn shout(&self, news: News) {
        if let Some(host) = &self.host {
            host.shout(news);
        }
    }

    /// Tells the host what this player has just done, if it's someone else's world, and lets
    /// others hear it if it isn't.
    fn report(&mut self, action: Action, at: glam::IVec3, effect: Effect, volume: f32) {
        if let Some(guest) = &mut self.guest {
            guest.act(action);
        }
        self.shout(News::Knock(at.as_vec3() + 0.5, effect, volume));
    }

    fn update_disasters(&mut self, feet: Vec3, ears: &Camera, dt: f32) {
        let (weather, leads) = (self.storms.conditions(), self.guest.is_none());
        self.disasters.update(&mut self.world, feet, &weather, leads, dt);
        if let Some(warning) = self.disasters.take_warning() {
            self.shout(News::Tell(warning.clone()));
            self.message = (warning, MESSAGE_TIME * 1.5);
        }
        for blast in self.disasters.take_blasts() {
            self.shout(News::Blast(blast));
            self.mobs.scare(blast, BLAST_HEARD_FROM * 3.0);
            self.mobs.blast(blast, IMPACT_HURTS, |away| life::blast_damage(away, IMPACT_HURTS));
            self.hurt_by_blast(blast, IMPACT_HURTS);
            self.flash = self.flash.max(1.0 - blast.distance(ears.position) / 250.0);
            self.play_at(Effect::Eruption, 1.0, 180.0, blast, ears);
            self.play_at(Effect::Explosion, 1.0, 120.0, blast, ears);
        }
        if let Some((center, reach)) = self.disasters.scare().filter(|_| dt > 0.0) {
            self.mobs.scare(Vec3::new(center.x, feet.y, center.y), reach);
        }
    }

    fn feel_blast(&mut self, blast: Vec3, ears: &Camera) {
        self.hurt_by_blast(blast, BLAST_HURTS);
        let brightness = 1.0 - blast.distance(ears.position) / BLAST_SEEN_FROM;
        self.flash = self.flash.max(brightness);
        self.play_at(Effect::Explosion, 0.9, 35.0, blast, ears);
    }

    fn is_dead(&self) -> bool {
        self.survivor.is_on && self.survivor.life.is_over()
    }

    /// Takes away some health in survival. `cause` is what to say if that was the end.
    fn hurt(&mut self, damage: f32, cause: &'static str) {
        if !self.survivor.is_on || self.is_dead() || damage <= 0.0 || self.menu.is_some() {
            return;
        }
        let life = &mut self.survivor.life;
        life.health = (life.health - damage).max(0.0);
        let is_sudden = damage > 2.0;
        let pain = if is_sudden { (damage / 30.0).clamp(0.4, 0.9) } else { 0.3 };
        self.pain = self.pain.max(pain);
        if is_sudden {
            self.play(Effect::Hurt, 0.5, 1.0);
        }
        if self.is_dead() {
            (self.cause, self.tool, self.digging) = (cause, None, None);
            if self.is_inventory_open {
                self.toggle_inventory();
            }
        }
    }

    /// The same for something that armour helps against.
    fn hurt_through_armor(&mut self, damage: f32, cause: &'static str) {
        if !self.survivor.is_on || damage <= 0.0 || self.is_dead() {
            return;
        }
        let protection = self.survivor.pack.protection();
        if self.survivor.pack.wear_armor() {
            self.tell("SOME OF YOUR ARMOR BROKE");
        }
        self.hurt(damage * (1.0 - protection), cause);
    }

    fn take_blow(&mut self, damage: f32, from: Vec3) {
        if self.survivor.is_on && !self.is_dead() {
            let away = (self.player.position() - from).with_y(0.0).normalize_or_zero();
            self.player.push(away * 7.0 + Vec3::Y * 3.0, 1.0);
        }
        self.hurt_through_armor(damage, "SOMETHING FROM THE DARK GOT YOU");
    }

    fn hurt_by_blast(&mut self, blast: Vec3, reach: f32) {
        let away = blast.distance(self.player.position() + Vec3::Y * 0.9);
        self.hurt_through_armor(life::blast_damage(away, reach), "YOU WERE TOO CLOSE TO THE BLAST");
    }

    fn feel_strike(&mut self, target: Vec3) {
        if target.distance(self.player.position()) < HITS_WITHIN {
            self.hurt(LIGHTNING_DAMAGE, "LIGHTNING STRUCK YOU");
        }
    }

    fn tell(&mut self, message: &str) {
        self.message = (message.to_string(), MESSAGE_TIME * 0.6);
    }

    /// Puts something in the pack, if there's room.
    fn gain(&mut self, item: Item, count: u16) {
        if self.survivor.is_on && self.survivor.pack.add(item, count) > 0 {
            self.tell("YOUR PACK IS FULL");
        }
    }

    fn respawn(&mut self) {
        self.player = Player::new(self.world.start() + Vec3::new(0.5, 0.1, 0.5));
        self.survivor.life = Life::after_death();
        (self.pain, self.was_wet) = (0.0, true);
        self.capture_mouse();
    }

    /// Hunger, breath, and everything else that hurts a bit at a time.
    fn update_life(&mut self, dt: f32) {
        self.pain *= (-3.0 * dt).exp();
        if !self.survivor.is_on || dt <= 0.0 || self.menu.is_some() {
            return;
        }
        let feet = self.player.position();
        let is_running = self.player.velocity().with_y(0.0).length() > 5.5;
        let is_underwater = self.world.is_underwater(self.camera.position);
        let drowning = self.survivor.life.update(is_running, is_underwater, dt);
        self.hurt(drowning, "YOU RAN OUT OF AIR");
        if self.world.is_in_lava(feet + Vec3::Y * 0.1) || self.world.is_in_lava(feet + Vec3::Y * 0.9) {
            self.hurt(LAVA_DAMAGE * dt, "THE LAVA GOT YOU");
        } else if !self.world.fires_near(feet + Vec3::new(-0.5, 0.2, -0.5), 1.35).is_empty() {
            self.hurt(FIRE_DAMAGE * dt, "YOU BURNED UP");
        }
    }

    /// Moves arrows and stones along, and deals with whatever they hit.
    fn update_shots(&mut self, feet: Vec3, ears: &Camera, dt: f32) {
        for hit in self.shots.update(&self.world, &self.mobs, feet, dt) {
            match hit {
                Hit::Mob(id, damage) => self.strike(id, damage),
                Hit::Player(damage) => {
                    self.hurt_through_armor(damage, "A STONE HIT YOU ON THE HEAD");
                }
                Hit::Ground(point) => self.play_at(Effect::Arrow, 0.3, 8.0, point, ears),
            }
        }
    }

    /// Wounds an animal or monster, and collects whatever it leaves behind.
    fn strike(&mut self, id: u32, damage: f32) {
        let eye = self.camera.position;
        self.play(Effect::Thud, 0.4, 1.0);
        if let Some(guest) = &mut self.guest {
            // The host decides, and sends the loot.
            self.mobs.startle(id, eye);
            guest.act(Action::Hit(id, damage as u8));
        } else if let Some(loot) = self.mobs.hurt(id, damage, eye) {
            self.play(Effect::Thud, 0.5, 0.6);
            for (item, count) in loot {
                self.gain(item, count);
            }
        }
    }

    /// Workbenches and furnaces that are close enough to use.
    fn stations(&self) -> Vec<Block> {
        let middle = self.camera.position.floor().as_ivec3();
        let reach = -STATION_REACH..=STATION_REACH;
        let mut stations = Vec::new();
        for y in reach.clone() {
            for z in reach.clone() {
                for x in reach.clone() {
                    match self.world.block(middle + IVec3::new(x, y, z)) {
                        Some(block @ (Block::Workbench | Block::Furnace)) if !stations.contains(&block) => {
                            stations.push(block);
                        }
                        _ => {}
                    }
                }
            }
        }
        stations
    }

    /// What the player holds and wears.
    fn gear(&self) -> Gear {
        if self.survivor.is_on {
            Gear {
                held: self.survivor.pack.item(self.hotbar.selected()),
                armor: self.survivor.pack.armor(),
            }
        } else {
            let block = Some(self.hotbar.block()).filter(|block| !block.is_water() && !block.is_lava());
            Gear { held: block.map(Item::Block), ..Gear::default() }
        }
    }

    /// Wears out whatever is in hand.
    fn wear_held(&mut self) {
        if self.survivor.pack.wear(self.hotbar.selected()) {
            self.play(Effect::Snap, 0.5, 1.0);
            self.tell("IT BROKE");
        }
    }

    /// Does what the held mouse button does in survival.
    fn work(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        match self.tool {
            Some(Tool::Dig) => self.work_with_tool(dt),
            Some(Tool::Place) => self.use_held(),
            None => self.digging = None,
        }
    }

    fn work_with_tool(&mut self, dt: f32) {
        let now = Instant::now();
        let (eye, direction) = (self.camera.position, self.camera.forward());
        let held = self.survivor.pack.item(self.hotbar.selected());
        let reach = self.world.clear_distance(eye, direction, ARM_LENGTH);
        if let Some(id) = self.mobs.aimed(eye, direction, reach) {
            self.digging = None;
            if now >= self.next_blow {
                self.next_blow = now + BLOW_INTERVAL;
                self.player.swing_arm();
                self.strike(id, held.unwrap_or(Thing::Stick.into()).damage());
                self.wear_held();
            }
            return;
        }
        let is_close = |pos: IVec3| (pos.as_vec3() + 0.5).distance(eye) < SURVIVAL_REACH;
        let aim = self.world.aim(eye, direction).filter(|aim| is_close(aim.pos));
        let there = aim.and_then(|aim| {
            let block = self.world.solid_block(aim.pos)?;
            Some((aim, block)).filter(|(aim, block)| block.is_solid() && aim.pos.y > 0)
        });
        let Some((aim, block)) = there else {
            self.digging = None;
            return;
        };
        self.player.swing_arm();
        let seconds = items::dig_seconds(block, held);
        if self.is_chiselling {
            // Chipping a block away takes as long as digging it up, but nothing is left of it.
            if now >= self.next_edit {
                self.next_edit = now + CHISEL_INTERVAL.max(Duration::from_secs_f32(seconds / 8.0));
                if let Some(block) = self.world.chisel_at(aim.cell) {
                    self.play(Effect::of(block), 0.25, 1.35);
                    self.report(Action::Chisel(aim.cell), aim.pos, Effect::of(block), 0.25);
                }
            }
            return;
        }
        let before = self.digging.filter(|(pos, _)| *pos == aim.pos).map_or(0.0, |(_, share)| share);
        let progress = before + dt / seconds;
        self.digging = Some((aim.pos, progress));
        if progress < 1.0 {
            if now >= self.next_edit {
                self.next_edit = now + Duration::from_millis(260);
                self.play(Effect::of(block), 0.16, 1.25);
            }
            return;
        }
        self.digging = None;
        if let Some(block) = self.world.dig_at(aim.pos) {
            self.play(Effect::of(block), 0.5, 1.0);
            self.report(Action::Dig(aim.pos), aim.pos, Effect::of(block), 0.5);
            if let Some((item, count)) = items::drops(block, held, &mut self.random) {
                self.gain(item, count);
            }
            self.wear_held();
        }
    }

    /// Places, eats, shoots or puts on whatever is in hand, or opens what's in front.
    fn use_held(&mut self) {
        let now = Instant::now();
        let slot = self.hotbar.selected();
        let (eye, direction) = (self.camera.position, self.camera.forward());
        let is_close = |pos: IVec3| (pos.as_vec3() + 0.5).distance(eye) < SURVIVAL_REACH;
        let aim = self.world.aim(eye, direction).filter(|aim| is_close(aim.pos));
        if let Some(aim) = &aim
            && matches!(self.world.block(aim.pos), Some(Block::Workbench | Block::Furnace))
            && !self.controls.is_held(KeyCode::ShiftLeft)
        {
            self.toggle_inventory();
            return;
        }
        if aim.as_ref().is_some_and(|aim| self.press(aim.pos)) {
            return;
        }
        let Some(held) = self.survivor.pack.item(slot) else {
            return;
        };
        if let Item::Block(block) = held {
            if now >= self.next_edit
                && let Some(aim) = aim
            {
                self.next_edit = now + EDIT_INTERVAL;
                self.player.swing_arm();
                if self.place(aim.beside, block) {
                    self.survivor.pack.use_up(slot);
                }
            }
            return;
        }
        if now < self.next_blow {
            return;
        }
        if let Some(food) = held.food() {
            if self.survivor.life.food < life::FULL - 1.0 {
                self.next_blow = now + BITE_INTERVAL;
                self.player.swing_arm();
                self.survivor.life.eat(food);
                self.survivor.pack.use_up(slot);
                self.play(Effect::Crunch, 0.5, 1.0);
            }
        } else if held == Item::Thing(Thing::Bow) {
            self.next_blow = now + ARROW_INTERVAL;
            if self.survivor.pack.take(Need::Item(Thing::Arrow.into()), 1) {
                self.player.swing_arm();
                self.play(Effect::Twang, 0.5, 1.0);
                self.shots.shoot(eye + direction * 0.4, direction, items::ARROW_DAMAGE);
                self.wear_held();
            } else {
                self.tell("YOU HAVE NO ARROWS");
            }
        } else if self.survivor.pack.put_on(slot) {
            self.next_blow = now + BITE_INTERVAL;
            self.play(Effect::Cloth, 0.4, 1.0);
        }
    }

    /// Flips a switch or presses a button, and tells whether there is one.
    fn press(&mut self, pos: IVec3) -> bool {
        if self.controls.is_held(KeyCode::ShiftLeft) || !self.world.press_at(pos) {
            return false;
        }
        // Once is enough, however long the mouse button is held.
        self.tool = None;
        self.player.swing_arm();
        self.play(Effect::Click, 0.45, 0.8);
        if let Some(guest) = &mut self.guest {
            guest.act(Action::Press(pos));
        }
        true
    }

    /// Lets everything electric go on for a moment.
    fn update_circuits(&mut self, ears: &Camera, dt: f32) {
        let height = ((self.time_of_day - 0.25) * std::f32::consts::TAU).sin().max(0.0);
        self.world.set_sun(height.sqrt() * (1.0 - 0.8 * self.storms.conditions().cloudiness));
        let peers: Vec<&Peer> = self.host.iter().flat_map(Host::peers).collect();
        self.world.power(dt, |pos| {
            self.player.touches(pos) || self.mobs.touches(pos) || peers.iter().any(|peer| peer.touches(pos))
        });
        for clank in self.world.take_clanks() {
            self.shout(News::Knock(clank, Effect::Wood, 0.4));
            self.play_at(Effect::Thud, 0.6, 12.0, clank, ears);
        }
    }

    /// Puts a block somewhere, and tells whether that worked.
    fn place(&mut self, pos: IVec3, block: Block) -> bool {
        let others = self.host.iter().flat_map(Host::peers);
        let peers: Vec<&Peer> = others.chain(self.guest.iter().flat_map(Guest::peers)).collect();
        let is_taken = |pos| {
            self.player.touches(pos)
                || self.mobs.touches(pos)
                || peers.iter().any(|peer| peer.touches(pos))
        };
        let block = block.turned(self.camera.forward());
        if !self.world.place_at(pos, block, is_taken) {
            return false;
        }
        self.play(Effect::of(block), 0.45, 0.85);
        self.report(Action::Place(pos, block), pos, Effect::of(block), 0.45);
        true
    }

    /// Changes between survival and creative.
    fn toggle_mode(&mut self) {
        if self.guest.is_some() || self.peers().next().is_some() {
            self.tell("THE MODE CAN'T CHANGE WHILE FRIENDS ARE HERE");
            return;
        }
        if self.is_inventory_open {
            self.toggle_inventory();
        }
        self.survivor.is_on = !self.survivor.is_on;
        if self.survivor.is_on {
            self.player.is_flying = false;
            self.tell("SURVIVAL - F4 GOES BACK TO CREATIVE");
        } else {
            self.tell("CREATIVE - F4 GOES BACK TO SURVIVAL");
        }
        self.update_title();
    }

    /// Keeps this player's things for the next visit to someone else's world.
    fn keep_bag(&self) {
        if self.guest.is_none() || !self.survivor.is_on || self.menu.is_some() {
            return;
        }
        let Some(file) = visit_file(self.seed) else {
            return;
        };
        let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
        if let Err(error) = folder.and_then(|()| std::fs::write(&file, self.survivor.encode())) {
            eprintln!("could not keep your things: {error}");
        }
    }

    /// Puts whatever the mouse carries back into the pack.
    fn put_back(&mut self) {
        if let Some(screen) = self.screen.take() {
            screen.close(&mut self.survivor.pack);
        }
    }

    /// Writes everyone's name above their head.
    fn draw_names(&self, hud: &mut Hud, camera: &Camera) {
        let view = camera.view_projection(hud.size().x / hud.size().y);
        for peer in self.peers() {
            let point = peer.above_head();
            let seen = view * point.extend(1.0);
            if seen.w <= 0.1 {
                continue;
            }
            let distance = point.distance(camera.position);
            let name = if distance > TELLS_DISTANCE {
                format!("{} - {distance:.0} BLOCKS", peer.name)
            } else {
                peer.name.clone()
            };
            let scale = hud.scale();
            let spot = Vec2::new(seen.x / seen.w + 1.0, 1.0 - seen.y / seen.w) * 0.5 * hud.size();
            let corner = spot - Vec2::new(Hud::text_width(scale, &name) / 2.0, 5.0 * scale);
            hud.faded_text(corner.round(), scale, &name, 0.85);
        }
    }

    /// Saves the world and goes back to the first screen, unless saving goes wrong.
    fn leave(&mut self) {
        self.put_back();
        self.keep_bag();
        // The host looks after a world that's someone else's.
        if self.guest.is_none() {
            self.disasters.stop(&mut self.world);
            self.store.save_now(self.to_save());
            if self.store.has_failed() {
                return;
            }
        }
        (self.host, self.guest) = (None, None);
        self.world.set_role(Role::Alone);
        self.store = Store::nowhere();
        self.controls.release_all();
        self.release_mouse();
        self.menu = Some(Menu::new(save::folder()));
        self.update_title();
    }

    fn choose(&mut self, choice: Choice) {
        self.play(Effect::Click, 0.3, 0.8);
        let problem = match choice {
            Choice::Open(file) => match Store::open(file) {
                (store, Some(save)) => return self.enter(store, save),
                (_, None) => "THAT WORLD CAN'T BE READ",
            },
            Choice::Create(file, is_survival) => {
                let mut save = new_save(new_seed(is_survival));
                save.survivor.is_on = is_survival;
                let mut store = Store::create(file);
                store.save_now(save.clone());
                if !store.has_failed() {
                    self.enter(store, save);
                    if is_survival {
                        let tip = "DIG UP A TREE FOR WOOD - E OPENS YOUR PACK";
                        self.message = (tip.to_string(), MESSAGE_TIME * 2.0);
                    }
                    return;
                }
                "THE NEW WORLD CAN'T BE SAVED"
            }
            Choice::Join { code, name } => {
                party::remember_name(&name);
                self.guest = Some(Guest::new(Link::join(&code), name));
                return;
            }
            Choice::GiveUp => {
                self.guest = None;
                return;
            }
            Choice::Mods => {
                if mods::open_folder() {
                    "RESTART THE GAME AFTER CHANGING MODS"
                } else {
                    "THE MODS FOLDER CAN'T BE OPENED"
                }
            }
        };
        if let Some(menu) = &mut self.menu {
            menu.complain(problem);
        }
    }

    /// Everything worth keeping for next time.
    fn to_save(&self) -> Save {
        let (slots, selected) = self.hotbar.contents();
        Save {
            seed: self.seed,
            edition: self.edition,
            time_of_day: self.time_of_day,
            position: self.player.position(),
            looking: self.camera.forward(),
            is_flying: self.player.is_flying,
            slots,
            selected,
            changes: self.world.changes(),
            herds: self.mobs.herds(),
            chambers: self.eruptions.chambers(),
            survivor: self.survivor.clone(),
        }
    }

    fn play(&mut self, effect: Effect, volume: f32, speed: f32) {
        if let Some(sound) = &mut self.sound {
            sound.play(effect, volume, speed);
        }
    }

    fn play_at(&mut self, effect: Effect, volume: f32, reach: f32, at: Vec3, ears: &Camera) {
        if let Some(sound) = &mut self.sound {
            sound.play_at(effect, volume, reach, at, ears);
        }
    }

    /// Plays whatever has been going on around the player.
    fn update_sounds(&mut self, ears: &Camera, dt: f32) {
        for (kind, at) in self.mobs.take_voices() {
            let (effect, volume, reach) = match kind {
                Kind::Cow => (Effect::Moo, 0.5, 14.0),
                Kind::Sheep => (Effect::Baa, 0.4, 13.0),
                Kind::Hen => (Effect::Cluck, 0.32, 8.0),
                Kind::Bee | Kind::Fish => (Effect::Buzz, 0.14, 3.0),
                Kind::Gloam => (Effect::Gloam, 0.4, 13.0),
                Kind::Slinger => (Effect::Slinger, 0.45, 12.0),
                Kind::Crawler => (Effect::Crawler, 0.35, 10.0),
            };
            self.play_at(effect, volume, reach, at, ears);
        }

        let feet = self.player.position();
        let is_wet = self.world.is_underwater(feet + Vec3::Y * 0.7);
        let fall = -self.player.velocity().y;
        if is_wet && !self.was_wet && fall > 1.0 {
            self.play(Effect::Splash, (fall / 14.0).clamp(0.15, 0.7), 1.0);
        }
        self.was_wet = is_wet;
        let ground = self.world.footing(feet);
        let landing = self.player.take_landing();
        let has_stepped = self.player.take_step();
        self.hurt(landing.map_or(0.0, life::fall_damage), "YOU HIT THE GROUND TOO HARD");
        if let Some(ground) = ground {
            if let Some(speed) = landing {
                self.play(Effect::step(ground), (speed / 20.0).clamp(0.25, 0.8), 0.8);
            } else if has_stepped {
                self.play(Effect::step(ground), 0.17, 1.0);
            }
        }

        self.fuse_timer -= dt;
        if self.fuse_timer <= 0.0
            && let Some(fuse) = self.world.nearest_fuse(ears.position)
        {
            self.fuse_timer = 0.9;
            self.play_at(Effect::Fuse, 0.4, 7.0, fuse, ears);
        }
        self.hiss_timer -= dt;
        for (i, steam) in self.world.take_steams().into_iter().enumerate() {
            if i < MOST_STEAM {
                self.shout(News::Steam(steam));
            }
            self.eruptions.steam(steam);
            if self.hiss_timer <= 0.0 {
                self.hiss_timer = HISS_INTERVAL;
                self.play_at(Effect::Hiss, 0.3, 9.0, steam, ears);
            }
        }

        self.listen_timer -= dt;
        if self.listen_timer <= 0.0 {
            self.listen_timer = LISTEN_INTERVAL;
            self.liquids = self.world.liquids_near(ears.position);
            self.room = self.feel_room(ears.position);
        }
        let weather = self.storms.conditions();
        let speed = weather.wind.length();
        // It gets quieter the further one goes inside.
        let open = self.player_daylight * self.player_daylight;
        let outside = |level: f32| level * (0.1 + 0.9 * open);
        let temperature = self.world.climate(ears.position).0 + weather.chill;
        let chirps = self.is_dark() && temperature > 9.0 && weather.precipitation < 0.1;
        let (gale, surf) = self.disasters.roar(ears.position);
        let rumble = self.disasters.shake(ears.position).max(self.eruptions.shake(ears.position));
        let ambience = if self.menu.is_some() {
            Ambience {
                wind: 0.12,
                ..Default::default()
            }
        } else {
            Ambience {
                wind: outside(((speed - 0.5) / 19.0).clamp(0.0, 1.0).max(gale)),
                rain: outside(weather.precipitation * (1.0 - weather.snow_share)),
                water: self.liquids.0.max(surf),
                lava: self.liquids.1,
                fire: self.world.fire_noise(ears.position),
                rumble: rumble.max(0.6 * gale),
                crickets: if chirps { open } else { 0.0 },
                muffled: if self.world.is_underwater(ears.position) { 1.0 } else { 0.0 },
                walls: self.room.0,
                room: self.room.1,
            }
        };
        if let Some(sound) = &mut self.sound {
            sound.set_ambience(ambience);
        }
    }

    /// How much of what's around a point is walls, and how far away they are.
    fn feel_room(&self, point: Vec3) -> (f32, f32) {
        const FURTHEST: f32 = 24.0;
        // Straight up counts the most, since that's where sound gets out.
        let sides = (0..8).map(|i| {
            let angle = i as f32 * std::f32::consts::FRAC_PI_4;
            (Vec3::new(angle.cos(), if i % 2 == 0 { 0.1 } else { 0.9 }, angle.sin()).normalize(), 1.0)
        });
        let (mut walls, mut far, mut total) = (0.0, 0.0, 0.0);
        for (direction, weight) in sides.chain([(Vec3::Y, 3.0)]) {
            let distance = self.world.clear_distance(point, direction, FURTHEST);
            if distance < FURTHEST - 0.1 {
                walls += weight;
                far += weight * distance;
            }
            total += weight;
        }
        let closed = ((walls / total - 0.4) / 0.6).clamp(0.0, 1.0);
        (closed * closed, far / f32::max(walls, 1.0) / 14.0)
    }

    fn is_dark(&self) -> bool {
        !(0.24..0.77).contains(&self.time_of_day)
    }

    /// The pressure and wind at the camera, for showing on the screen.
    fn describe_air(&self, camera: &Camera) -> String {
        let (weather, height) = (self.storms.conditions(), camera.position.y);
        let pressure = if self.world.is_underwater(camera.position) {
            air::under_water(weather.pressure, SEA_LEVEL as f32 + LAKE_LEVEL - height)
        } else {
            air::at_height(weather.pressure, height)
        };
        // Winds are named after where they come from.
        let (speed, from) = (weather.wind.length(), air::compass(-weather.wind));
        format!("{pressure:.0} HPA - WIND {speed:.0} M/S FROM {from}")
    }

    /// The temperature and moisture at the camera, and what the weather is called.
    fn describe_weather(&self, camera: &Camera) -> [String; 2] {
        let weather = self.storms.conditions();
        let temperature = self.world.climate(camera.position).0 + weather.chill;
        let feels = moisture::feels_like(temperature, weather.vapour, weather.wind.length());
        let dew_point = moisture::dew_point(weather.vapour).min(temperature);
        let humidity = weather.humidity * 100.0;
        [
            format!("{} - {temperature:.0} C - FEELS LIKE {feels:.0} C", weather.name),
            format!("HUMIDITY {humidity:.0}% - DEW POINT {dew_point:.0} C"),
        ]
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

    /// Opens or closes the inventory. The mouse is free to point at things while it's open.
    fn toggle_inventory(&mut self) {
        self.is_inventory_open = !self.is_inventory_open;
        if !self.is_inventory_open {
            self.put_back();
            self.capture_mouse();
            return;
        }
        if self.survivor.is_on {
            self.screen = Some(Screen::open(&self.survivor.pack, self.stations()));
        }
        self.controls.release_all();
        self.release_mouse();
        if let Some(renderer) = &self.renderer {
            let middle = renderer.size().as_vec2() * 0.5;
            self.mouse = middle;
            // Some platforms can't move the mouse, and then it stays where it was.
            let _ = renderer
                .window()
                .set_cursor_position(PhysicalPosition::new(middle.x, middle.y));
        }
    }

    /// The block in the inventory that the mouse points at.
    fn pointed_block(&self) -> Option<Block> {
        let is_shown = self.is_inventory_open && self.screen.is_none();
        let renderer = self.renderer.as_ref().filter(|_| is_shown)?;
        inventory::block_at(&Hud::new(renderer.size()), self.mouse, self.inventory_row)
    }

    fn click_inventory(&mut self, is_right: bool) {
        if let Some(screen) = &mut self.screen {
            let Some(renderer) = &self.renderer else {
                return;
            };
            let hud = Hud::new(renderer.size());
            match screen.click(&mut self.survivor.pack, &hud, self.mouse, is_right) {
                Outcome::Moved => self.play(Effect::Click, 0.25, 1.0),
                Outcome::Made(Item::Thing(_)) => self.play(Effect::Craft, 0.35, 1.15),
                Outcome::Made(_) => self.play(Effect::Craft, 0.4, 0.95),
                Outcome::Nothing => {}
            }
            return;
        }
        if is_right {
            return;
        }        self.play(Effect::Click, 0.25, 1.0);
        if let Some(block) = self.pointed_block() {
            self.hotbar.put(block);
        } else if let Some(renderer) = &self.renderer {
            self.hotbar.click(&Hud::new(renderer.size()), self.mouse);
        }
        self.update_title();
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        if let Some(menu) = &mut self.menu {
            if pressed
                && button == MouseButton::Left
                && let Some(renderer) = &self.renderer
                && let Some(choice) = menu.click(&Hud::new(renderer.size()), self.mouse)
            {
                self.choose(choice);
            }
            return;
        }
        if self.is_dead() {
            if pressed && button == MouseButton::Left && self.pain < 0.35 {
                self.respawn();
            }
            return;
        }
        if self.is_inventory_open {
            if pressed && matches!(button, MouseButton::Left | MouseButton::Right) {
                self.click_inventory(button == MouseButton::Right);
            }
            return;
        }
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

    /// Handles keys that do something once, instead of for as long as they're held.
    fn key_pressed(&mut self, key: KeyCode) {
        if self.is_dead() && !matches!(key, KeyCode::KeyM | KeyCode::F3) {
            return;
        }
        match key {
            KeyCode::F4 => self.toggle_mode(),
            KeyCode::KeyF if self.survivor.is_on => self.tell("NOBODY CAN FLY IN SURVIVAL"),
            KeyCode::KeyF => self.player.is_flying = !self.player.is_flying,
            KeyCode::KeyC => self.is_chiselling = !self.is_chiselling,
            KeyCode::KeyE => self.toggle_inventory(),
            KeyCode::KeyG if !self.is_inventory_open => {
                let (eye, direction) = (self.camera.position, self.camera.forward());
                if let Some(aim) = self.world.aim(eye, direction)
                    && self.world.ignite_at(aim.pos)
                {
                    self.player.swing_arm();
                    if let Some(guest) = &mut self.guest {
                        guest.act(Action::Ignite(aim.pos));
                    }
                }
            }
            KeyCode::KeyH if !self.is_inventory_open => self.invite(),
            KeyCode::KeyB if !self.is_inventory_open => {
                if let Some(guest) = &mut self.guest {
                    // The host answers.
                    guest.act(Action::Wake);
                    return;
                }
                let message = self.eruptions.wake(&self.world, self.player.position());
                self.message = (message, MESSAGE_TIME);
            }
            KeyCode::KeyM => {
                let is_muted = self.sound.as_mut().is_none_or(Sound::toggle_mute);
                let message = if is_muted { "SOUND OFF" } else { "SOUND ON" };
                self.message = (message.to_string(), MESSAGE_TIME * 0.4);
            }
            KeyCode::KeyN => {
                self.reader.is_open = !self.reader.is_open;
                let message = if self.reader.is_open { "WORLD READER ON" } else { "WORLD READER OFF" };
                self.message = (message.to_string(), MESSAGE_TIME * 0.4);
            }
            KeyCode::KeyK if self.is_inventory_open => {}
            KeyCode::KeyK if self.guest.is_some() => {
                let message = "ONLY THE HOST CAN CAUSE DISASTERS".to_string();
                self.message = (message, MESSAGE_TIME * 0.6);
            }
            KeyCode::KeyK => {
                // Shift only picks another one.
                let message = if self.controls.is_held(KeyCode::ShiftLeft) {
                    self.disasters.choose_next()
                } else {
                    let (feet, forward) = (self.player.position(), self.camera.forward());
                    let message = self.disasters.unleash(&mut self.world, feet, forward);
                    self.shout(News::Tell(message.clone()));
                    message
                };
                self.message = (message, MESSAGE_TIME);
            }
            KeyCode::KeyV => self.view = self.view.next(),
            KeyCode::F3 => self.shows_frame_rate = !self.shows_frame_rate,
            KeyCode::KeyR if self.guest.is_some() => {
                let message = "ONLY THE HOST CAN CHANGE THE WEATHER".to_string();
                self.message = (message, MESSAGE_TIME * 0.6);
            }
            KeyCode::KeyR => {
                // Shift goes back to the one before.
                let steps = if self.controls.is_held(KeyCode::ShiftLeft) { -1 } else { 1 };
                let forecast = self.storms.forecast().step(steps);
                self.storms.set_forecast(forecast);
                self.message = (format!("WEATHER: {}", forecast.name()), MESSAGE_TIME * 0.6);
                self.update_title();
            }
            _ => {
                // Over a block in the inventory, this puts it straight in that slot.
                let pointed = self.pointed_block();
                if self.hotbar.press(key)
                    && let Some(block) = pointed
                {
                    self.hotbar.put(block);
                }
                if let (Some(screen), Some(renderer)) = (&self.screen, &self.renderer) {
                    let hud = Hud::new(renderer.size());
                    let slot = self.hotbar.selected();
                    if hotbar::is_slot_key(key) {
                        screen.send_to_bar(&mut self.survivor.pack, &hud, self.mouse, slot);
                    }
                }
                self.update_title();
            }
        }
    }

    /// The camera to draw with, which may be outside the player's body.
    fn view_camera(&self) -> Camera {
        let eye = self.camera.position;
        let away = match self.view {
            View::Eyes => return self.camera.clone(),
            View::Behind => -self.camera.forward(),
            View::Front => self.camera.forward(),
        };
        // Move in closer when there's a wall in the way.
        let distance = self.world.clear_distance(eye, away, VIEW_FROM).max(0.1);
        let position = eye + away * distance;
        Camera::looking_at(position, eye)
    }

    fn update_title(&self) {
        if let Some(renderer) = &self.renderer {
            let title = if self.menu.is_some() {
                "Voxel Engine".to_string()
            } else if self.survivor.is_on {
                format!("Voxel Engine - Survival - {:?} weather", self.storms.forecast())
            } else {
                title(self.hotbar.block(), self.storms.forecast())
            };
            renderer.window().set_title(&title);
        }
    }

    fn is_minimized(&self) -> bool {
        let window = self.renderer.as_ref().map(Renderer::window);
        window.is_some_and(|window| window.is_minimized() == Some(true))
    }

    fn draw_frame(&mut self) {
        if self.renderer.is_none() {
            return;
        }
        self.wait_for_host();
        let frame_seconds = self.last_frame.elapsed().as_secs_f32();
        self.last_frame = Instant::now();
        self.frame_counter.add(frame_seconds);
        let dt = step(&mut self.saved_time, frame_seconds);

        self.time += dt as f64;
        let day_speed = if self.controls.is_held(KeyCode::KeyT) && self.guest.is_none() {
            FAST_FORWARD
        } else {
            1.0
        };
        self.time_of_day = (self.time_of_day + dt * day_speed / DAY_LENGTH).fract();

        if Instant::now() >= self.next_save {
            self.next_save = Instant::now() + SAVE_INTERVAL;
            if self.guest.is_none() {
                self.store.save(self.to_save());
            } else {
                self.keep_bag();
            }
        }

        if self.menu.is_some() {
            self.camera.turn(MENU_TURN * dt, 0.0);
        }
        // Walls and roofs keep the wind out.
        if self.player_daylight > 0.95 && !self.was_wet {
            let wind = self.storms.conditions().wind.clamp_length_max(STRONGEST_PUSH);
            self.player.blow(Vec3::new(wind.x, 0.0, wind.y), dt);
        }
        let feet = self.player.position();
        let spot = feet.floor().as_ivec3();
        let ground = self.world.surface(spot.x, spot.z).max(SEA_LEVEL) as f32;
        self.player.push(self.disasters.push(feet, ground), dt);
        let input = if self.is_dead() { Default::default() } else { self.controls.input() };
        self.player.gear = self.gear();
        let world = &self.world;
        self.player.update(&|pos| world.space(pos), &self.camera, input, dt);
        self.camera.position = self.player.eye();
        if self.survivor.is_on {
            self.work(dt);
        } else if let Some(tool) = self.tool
            && Instant::now() >= self.next_edit
        {
            let chisels = tool == Tool::Dig && self.is_chiselling;
            let interval = if chisels { CHISEL_INTERVAL } else { EDIT_INTERVAL };
            self.next_edit = Instant::now() + interval;
            let (eye, direction) = (self.camera.position, self.camera.forward());
            self.player.swing_arm();
            let reach = self.world.clear_distance(eye, direction, ARM_LENGTH);
            let aim = self.world.aim(eye, direction);
            let prodded = if tool == Tool::Dig {
                self.mobs.hit(eye, direction, reach)
            } else {
                None
            };
            match (tool, aim) {
                // There's an animal in the way, which doesn't like this at all.
                _ if prodded.is_some() => {
                    if let (Some(guest), Some(id)) = (&mut self.guest, prodded) {
                        guest.act(Action::Prod(id));
                    }
                }
                (_, None) => {}
                (Tool::Dig, Some(aim)) if chisels => {
                    if let Some(block) = self.world.chisel_at(aim.cell) {
                        self.play(Effect::of(block), 0.25, 1.35);
                        self.report(Action::Chisel(aim.cell), aim.pos, Effect::of(block), 0.25);
                    }
                }
                (Tool::Dig, Some(aim)) => {
                    if let Some(block) = self.world.dig_at(aim.pos) {
                        self.play(Effect::of(block), 0.5, 1.0);
                        self.report(Action::Dig(aim.pos), aim.pos, Effect::of(block), 0.5);
                    }
                }
                (Tool::Place, Some(aim)) => {
                    if !self.press(aim.pos) {
                        let block = self.hotbar.block();
                        self.place(aim.beside, block);
                    }
                }
            }
        }
        self.update_life(dt);

        let daylight = self.world.daylight(self.camera.position);
        self.player_daylight += (daylight - self.player_daylight) * (1.0 - (-8.0 * dt).exp());
        let model = self.player.mesh(&self.camera, self.player_daylight);
        let mut camera = self.view_camera();
        self.storms
            .update(&self.world, camera.position, self.time_of_day, dt);
        if self.menu.is_none()
            && let Some(warning) = self.storms.take_warning()
        {
            self.message = (warning, MESSAGE_TIME);
        }
        let weather = self.storms.conditions();
        self.world.set_chill(weather.ground_chill);
        let rainfall = weather.precipitation * (1.0 - weather.snow_share);
        self.world.set_weather(weather.wind, rainfall, weather.wetness);
        if self.menu.is_none() {
            self.update_circuits(&camera, dt);
        }
        for fire in self.world.take_kindled() {
            self.mobs.scare(fire, FIRE_FELT_FROM);
        }
        if let Some(target) = self.storms.take_strike() {
            self.world.strike(target);
            self.feel_strike(target);
            self.shout(News::Strike(target));
            self.play_at(Effect::Thunder, 1.0, 140.0, target, &camera);
        }
        self.flash *= (-5.0 * dt).exp();
        for blast in self.world.take_blasts() {
            self.shout(News::Blast(blast));
            self.mobs.scare(blast, BLAST_HEARD_FROM);
            self.mobs.blast(blast, BLAST_HURTS, |away| life::blast_damage(away, BLAST_HURTS));
            self.feel_blast(blast, &camera);
        }

        let feet = self.player.position();
        if self.menu.is_none() {
            self.update_disasters(feet, &camera, dt);
        }
        // Nothing erupts behind the first screen.
        if self.menu.is_none()
            && self.eruptions.update(&mut self.world, feet, self.storms.conditions().wind, dt)
        {
            self.message = ("THE GROUND IS RUMBLING".to_string(), MESSAGE_TIME);
        }
        self.eruptions.burn(&self.world, camera.position, dt);
        for impact in self.eruptions.take_impacts() {
            self.mobs.scare(impact, BOMB_HEARD_FROM);
            if impact.distance(feet) < HITS_WITHIN {
                self.hurt_through_armor(LUMP_DAMAGE, "A LUMP OF LAVA LANDED ON YOU");
            }
            self.play_at(Effect::Explosion, 0.35, 16.0, impact, &camera);
        }
        if let Some(outburst) = self.eruptions.take_outburst() {
            self.play_at(Effect::Eruption, 1.0, 150.0, outburst, &camera);
        }
        let conditions = self.storms.conditions();
        let rests = self.is_dark()
            || conditions.precipitation > 0.15
            || conditions.wind.length() > TOO_WINDY;
        // In someone else's world, they do what the host says.
        if self.guest.is_none() || self.menu.is_some() {
            let others = self.host.iter().flat_map(Host::peers).map(Peer::position);
            let players: Vec<Vec3> = [feet].into_iter().chain(others).collect();
            self.mobs.set_danger(self.survivor.is_on && self.menu.is_none(), self.is_dark());
            self.mobs.update(&self.world, &players, rests, dt);
            for (i, damage, from) in self.mobs.take_blows() {
                match (i.checked_sub(1), &self.host) {
                    (None, _) => self.take_blow(damage, from),
                    (Some(i), Some(host)) => host.tell(i, News::Hurt(damage, from)),
                    _ => {}
                }
            }
            for (from, velocity) in self.mobs.take_throws() {
                self.shout(News::Throw(from, velocity));
                self.shots.throw(from, velocity, Kind::Slinger.strength());
            }
        }
        self.update_party(&camera, dt);
        self.update_shots(feet, &camera, dt);
        self.update_sounds(&camera, dt);
        let mut animals = self.mobs.mesh(camera.position);
        for peer in self.peers() {
            peer.add_to(&mut animals);
        }
        self.shots.add_to(&mut animals, &self.world);
        let is_first_person = self.view == View::Eyes && self.menu.is_none() && !self.is_dead();
        let mut particles = self.eruptions.particles(&camera);
        particles.extend(self.disasters.particles(&self.world, &camera));
        particles.extend(self.storms.particles(&self.world, &camera));
        // Everything trembles a little while a volcano is at work, and more in an earthquake.
        let tremble = [41.0, 47.0, 37.0].map(|speed| (self.time * speed).sin() as f32);
        let shake = 0.05 * self.eruptions.shake(camera.position)
            + 0.11 * self.disasters.shake(camera.position);
        camera.position += Vec3::from_array(tremble) * shake;
        if is_first_person {
            self.player.add_hand(&mut animals, &camera, self.player_daylight);
        }
        self.message.1 = (self.message.1 - dt).max(0.0);
        let looking_at = self
            .world
            .inspect(self.camera.position, self.camera.forward());
        let reading = self.world.reading(self.camera.position, self.camera.forward());
        let is_in_lava = self.world.is_in_lava(camera.position);
        let air = self.describe_air(&camera);
        let [sky, damp] = self.describe_weather(&camera);
        let is_minimized = self.is_minimized();
        let size = self.renderer.as_ref().map_or(glam::UVec2::ONE, Renderer::size);
        let mut hud = Hud::new(size);
        if self.menu.is_none() {
            self.draw_names(&mut hud, &camera);
            let friends = self.peers().map(|peer| (peer.name.clone(), peer.position())).collect();
            let erupting = self.eruptions.sight().map(|sight| sight.middle);
            self.reader.update(&self.world, &self.storms, self.disasters.danger(), erupting, friends, feet, dt);
            if !self.is_inventory_open {
                self.reader.draw(&mut hud, feet, self.camera.forward());
            }
        }
        let party = match (&self.host, &self.guest) {
            (Some(host), _) => host.invitation(),
            (_, Some(guest)) => guest
                .ping()
                .map(|ping| format!("{} MS TO THE HOST", ping.as_millis())),
            _ => None,
        };
        let is_guest = self.guest.is_some();
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        renderer.set_player(&model, self.view != View::Eyes);
        renderer.set_animals(&animals);
        renderer.set_particles(&particles);
        if is_in_lava {
            let melt = Vec4::new(0.9, 0.16, 0.01, 0.9);
            hud.rectangle(Vec2::ZERO, renderer.size().as_vec2(), melt);
        }
        if self.flash > 0.01 {
            // Kept gentle, because a chain of explosions goes off in quick succession.
            let light = Vec4::new(1.0, 0.7, 0.4, self.flash * 0.3);
            hud.rectangle(Vec2::ZERO, renderer.size().as_vec2(), light);
        }
        if self.pain > 0.02 {
            hud.rectangle(Vec2::ZERO, hud.size(), Vec4::new(0.5, 0.0, 0.0, self.pain * 0.45));
        }
        if let Some((_, progress)) = self.digging.filter(|_| !self.is_inventory_open) {
            // A small bar under the crosshair.
            let scale = hud.scale();
            let size = Vec2::new(24.0, 2.0) * scale;
            let corner = (hud.size() * 0.5 + Vec2::new(-size.x * 0.5, 9.0 * scale)).round();
            hud.rectangle(corner - scale, size + scale * 2.0, Vec4::new(0.0, 0.0, 0.0, 0.5));
            hud.rectangle(corner, Vec2::new(size.x * progress.min(1.0), size.y), Vec4::ONE);
        }
        if self.menu.is_none() && self.shows_frame_rate && !self.frame_counter.text().is_empty() {
            let scale = hud.scale();
            hud.text(Vec2::splat(5.0 * scale), scale, self.frame_counter.text());
            let cause = format!("WHY - {}", self.storms.conditions().cause);
            for (i, line) in [&sky, &damp, &air, &cause].into_iter().enumerate() {
                hud.text(Vec2::new(5.0, 15.0 + 10.0 * i as f32) * scale, scale, line);
            }
            if let Some((block, temperature)) = looking_at {
                let text = match &reading {
                    Some(reading) => format!("{} - {reading}", hotbar::name(block)),
                    None => format!("{} {temperature:.0} C", hotbar::name(block)),
                };
                hud.text(Vec2::new(5.0, 55.0) * scale, scale, &text);
            }
            if let Some(ping) = party.as_ref().filter(|_| is_guest) {
                hud.text(Vec2::new(5.0, 65.0) * scale, scale, ping);
            }
        }
        self.hotbar.update(dt);
        if let Some(screen) = &self.screen {
            screen.draw(&self.survivor.pack, self.hotbar.selected(), &mut hud, self.mouse);
        } else if self.is_inventory_open {
            inventory::draw(&mut hud, self.mouse, self.inventory_row);
        }
        let note = if !is_guest && self.store.has_failed() {
            Some("NOT SAVED")
        } else {
            self.is_chiselling.then_some("CHISEL")
        };
        if let Some(menu) = &self.menu {
            menu.draw(&mut hud, self.mouse);
        } else {
            let survivor = Some(&self.survivor).filter(|survivor| survivor.is_on);
            if self.screen.is_none() {
                self.hotbar.draw_with(&mut hud, note, survivor);
            }
            if self.message.1 > 0.0 {
                let scale = hud.scale();
                let width = Hud::text_width(scale, &self.message.0);
                let corner = hud.size() * Vec2::new(0.5, 0.2) - Vec2::X * width / 2.0;
                hud.text(corner.round(), scale, &self.message.0);
            }
            let is_dead = survivor.is_some_and(|survivor| survivor.life.is_over());
            if is_dead {
                hud.rectangle(Vec2::ZERO, hud.size(), Vec4::new(0.05, 0.0, 0.0, 0.6));
                let scale = hud.scale();
                for (text, size, down) in [
                    ("YOU DIED", scale * 3.0, 0.36),
                    (self.cause, scale, 0.46),
                    ("CLICK TO COME BACK WITH ALL YOUR THINGS", scale, 0.5),
                ] {
                    let start = (hud.size().x - Hud::text_width(size, text)) * 0.5;
                    hud.letters(Vec2::new(start, hud.size().y * down).round(), size, text, Vec4::ONE);
                }
            }
            if !self.mouse_captured && !self.is_inventory_open && !is_dead {
                let scale = hud.scale();
                let hint = "CLICK TO PLAY - ESC FOR YOUR WORLDS".to_string();
                let invitation = if is_guest {
                    None
                } else {
                    Some(party.unwrap_or("PRESS H TO INVITE FRIENDS".to_string()))
                };
                for (i, line) in [hint].into_iter().chain(invitation).enumerate() {
                    let start = hud.size() * Vec2::new(0.5, 0.35) + Vec2::Y * 12.0 * scale * i as f32;
                    let corner = start - Vec2::X * Hud::text_width(scale, &line) / 2.0;
                    hud.text(corner.round(), scale, &line);
                }
            }
        }
        renderer.set_hud(&hud.vertices);
        for update in self.world.update(self.camera.position, dt) {
            match update {
                MeshUpdate::Upload(pos, mesh) => renderer.upload_chunk(pos, &mesh),
                MeshUpdate::Remove(pos) => renderer.remove_chunk(pos),
            }
        }
        // Keep drawing, except while minimised. Restoring the window starts it again.
        if !is_minimized {
            // A tornado brings its own dark clouds along.
            let mut weather = self.storms.conditions();
            self.disasters.dress(&self.world, camera.position, &mut weather);
            renderer.render(&Moment {
                camera: &camera,
                time: self.time as f32,
                time_of_day: self.time_of_day,
                underwater: self.world.is_underwater(camera.position),
                weather,
            });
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
            .with_title("Voxel Engine")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("failed to create window"),
        );

        let renderer = pollster::block_on(Renderer::new(window.clone()));
        window.request_redraw();
        self.renderer = Some(renderer);
        self.sound = Some(Sound::new());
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
            WindowEvent::MouseWheel { delta, .. }
                if self.mouse_captured || self.is_inventory_open || self.menu.is_some() =>
            {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(moved) => moved.y as f32 / PIXELS_PER_NOTCH,
                };
                if let Some(menu) = &mut self.menu {
                    menu.scroll(notches);
                } else if let Some(screen) = &mut self.screen {
                    screen.scroll(notches);
                } else if self.is_inventory_open && inventory::hidden_rows() > 0 {
                    let row = self.inventory_row as f32 - notches.signum();
                    self.inventory_row = row.clamp(0.0, inventory::hidden_rows() as f32) as usize;
                } else {
                    self.hotbar.scroll(notches);
                    self.update_title();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = Vec2::new(position.x as f32, position.y as f32);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if let Some(menu) = &mut self.menu {
                        if event.state.is_pressed()
                            && let Some(choice) = menu.key(key, event.text.as_deref())
                        {
                            self.choose(choice);
                        }
                    } else if key == KeyCode::Escape {
                        if !event.state.is_pressed() || event.repeat {
                            return;
                        }
                        if self.is_inventory_open {
                            self.toggle_inventory();
                        } else if self.mouse_captured {
                            self.release_mouse();
                        } else {
                            self.leave();
                        }
                    } else {
                        if event.state.is_pressed() && !event.repeat {
                            self.key_pressed(key);
                        }
                        // Nobody walks around while looking through their things.
                        let is_held = event.state.is_pressed() && !self.is_inventory_open;
                        self.controls.key(key, is_held);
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

    /// Others can't go on without this player's computer, so the game doesn't stop while it's
    /// minimised.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let is_needed = self.host.is_some() || self.guest.is_some();
        if !is_needed || !self.is_minimized() {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if self.last_frame.elapsed() >= HIDDEN_INTERVAL {
            self.draw_frame();
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + HIDDEN_INTERVAL));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.put_back();
        self.keep_bag();
        if self.guest.is_none() {
            self.disasters.stop(&mut self.world);
            self.store.save_now(self.to_save());
        }
        // Say goodbye, so the others don't have to wonder.
        (self.host, self.guest) = (None, None);
        // Release the GPU and window while the event loop is still alive.
        self.renderer = None;
        self.sound = None;
    }
}

fn main() {
    env_logger::init();
    // Leave a processor core for drawing, so loading land doesn't make the game stutter.
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let pool = rayon::ThreadPoolBuilder::new().num_threads((cores - 1).max(1));
    if let Err(error) = pool.build_global() {
        eprintln!("could not set up background threads: {error}");
    }

    mods::load();
    let event_loop = EventLoop::new().expect("failed to create event loop");
    event_loop
        .run_app(&mut App::new())
        .expect("event loop failed");
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// Someone in survival on a small stone platform high up, looking at a block ahead.
    fn survivor_in_the_air() -> (App, IVec3) {
        let mut save = new_save(SEED);
        save.survivor.is_on = true;
        let mut app = App::playing(Store::nowhere(), save);
        let feet = app.player.position() + Vec3::Y * 40.0;
        let below = feet.floor().as_ivec3() - IVec3::Y;
        let started = Instant::now();
        // What's in front may be in the next chunk.
        while app.world.block(below - IVec3::Z * 3).is_none()
            || !app.world.place_at(below, Block::Stone, |_| false)
        {
            assert!(started.elapsed() < Duration::from_secs(30), "the land never loaded");
            app.world.update(feet, DT);
            std::thread::sleep(Duration::from_millis(1));
        }
        app.player = Player::new(feet.with_y(below.y as f32 + 1.0));
        let front = below + IVec3::new(0, 2, -2);
        app.camera = Camera::looking_at(app.player.eye(), front.as_vec3() + 0.5);
        (app, front)
    }

    /// Holds a mouse button until something has happened, and tells how many seconds it took.
    #[track_caller]
    fn hold(app: &mut App, tool: Tool, is_done: impl Fn(&App) -> bool) -> f32 {
        app.tool = Some(tool);
        for step in 0..60 * 30 {
            if is_done(app) {
                app.tool = None;
                app.work(DT);
                return step as f32 * DT;
            }
            (app.next_edit, app.next_blow) = (Instant::now(), Instant::now());
            app.work(DT);
        }
        let aim = app.world.aim(app.camera.position, app.camera.forward()).map(|aim| (aim.pos, aim.beside));
        panic!("it never happened: aim {aim:?}, digging {:?}, held {:?}", app.digging, app.gear().held);
    }

    #[test]
    fn survivors_mine_build_eat_and_make_things() {
        use items::{Tier, ToolKind};
        let (mut app, front) = survivor_in_the_air();
        // Hands get wood, but nothing out of stone.
        app.world.place_at(front, Block::Wood, |_| false);
        let seconds = hold(&mut app, Tool::Dig, |app| app.world.block(front) == Some(Block::Air));
        assert!((2.0..3.0).contains(&seconds), "it took {seconds} seconds");
        assert_eq!(app.survivor.pack.item(0), Some(Block::Wood.into()));
        app.world.place_at(front, Block::Stone, |_| false);
        let by_hand = hold(&mut app, Tool::Dig, |app| app.world.block(front) == Some(Block::Air));
        assert_eq!(app.survivor.pack.item(1), None);
        // What's in hand gets placed, and used up.
        app.world.place_at(front - IVec3::Z, Block::Stone, |_| false);
        hold(&mut app, Tool::Place, |app| app.survivor.pack.item(0).is_none());
        assert_eq!(app.world.block(front), Some(Block::Wood));
        app.world.dig_at(front);

        app.gain(Item::Tool(ToolKind::Pickaxe, Tier::Stone), 1);
        app.world.place_at(front, Block::Stone, |_| false);
        let with_pick = hold(&mut app, Tool::Dig, |app| app.world.block(front) == Some(Block::Air));
        assert!(with_pick * 3.0 < by_hand);
        assert_eq!(app.survivor.pack.item(1), Some(Block::Stone.into()));
        assert_eq!(app.survivor.pack.stack(0).unwrap().wear, 1);

        // Food goes down until there's no need for more.
        app.survivor.life.food = 50.0;
        app.gain(Thing::Steak.into(), 5);
        app.hotbar.press(KeyCode::Digit3);
        assert_eq!(app.survivor.pack.item(2), Some(Thing::Steak.into()));
        hold(&mut app, Tool::Place, |app| app.survivor.life.food >= life::FULL);
        assert_eq!(app.survivor.pack.stack(2).unwrap().count, 3);

        // A workbench can be used from close by, and everything is there again next time.
        app.world.place_at(front, Block::Workbench, |_| false);
        assert_eq!(app.stations(), [Block::Workbench]);
        hold(&mut app, Tool::Place, |app| app.screen.is_some());
        app.toggle_inventory();
        assert!(app.screen.is_none());
        let saved = Save::decode(&app.to_save().encode()).unwrap();
        assert_eq!(saved.survivor, app.survivor);
    }

    #[test]
    fn survivors_fight_die_and_come_back() {
        use items::{Piece, Plate};
        let (mut app, front) = survivor_in_the_air();
        app.menu = None;
        let feet = app.player.position();
        app.mobs.add(Kind::Cow, front.as_vec3() + Vec3::new(0.5, -0.4, 0.5), 0.0, true);
        hold(&mut app, Tool::Dig, |app| app.survivor.pack.item(0).is_some());
        assert_eq!(app.survivor.pack.item(0), Some(Thing::RawBeef.into()));

        // Arrows reach further.
        app.survivor = Survivor { is_on: true, ..Survivor::default() };
        app.gain(Thing::Bow.into(), 1);
        app.gain(Thing::Arrow.into(), 20);
        app.mobs.add(Kind::Hen, front.as_vec3() + Vec3::new(0.5, -0.4, -5.0), 0.0, true);
        app.tool = Some(Tool::Place);
        let ears = app.camera.clone();
        for _ in 0..600 {
            app.next_blow = app.next_blow.min(Instant::now());
            app.work(DT);
            app.update_shots(feet, &ears, DT);
        }
        assert!(app.survivor.pack.stack(1).is_none_or(|stack| stack.count < 20));
        let has_meat = (0..12).any(|slot| app.survivor.pack.item(slot) == Some(Thing::RawChicken.into()));
        assert!(has_meat, "every arrow missed");

        app.tool = None;
        app.take_blow(20.0, front.as_vec3());
        let bare = life::FULL - app.survivor.life.health;
        app.survivor.life = Life::default();
        for piece in Piece::ALL {
            app.gain(Item::Armor(piece, Plate::Steel), 1);
        }
        for slot in 0..12 {
            app.survivor.pack.put_on(slot);
        }
        app.take_blow(20.0, front.as_vec3());
        let armored = life::FULL - app.survivor.life.health;
        println!("a blow does {bare} without armour, and {armored} with it");
        assert!(bare == 20.0 && armored < 6.0);
        app.hurt(life::fall_damage(40.0), "YOU HIT THE GROUND TOO HARD");
        assert!(app.is_dead() && app.cause.contains("GROUND"));
        let pack = app.survivor.pack.clone();
        app.respawn();
        assert!(!app.is_dead() && app.survivor.pack == pack);
        assert!(app.player.position().distance(app.world.start()) < 2.0);
        // Nothing hurts in creative.
        app.toggle_mode();
        app.hurt(500.0, "");
        assert!(!app.is_dead() && app.survivor.life.health == life::FULL);
    }

    #[test]
    fn time_passes_equally_fast_at_any_frame_rate() {
        for frames in [20, 60, 144, 700, 3000, 20_000] {
            let mut saved = 0.0;
            let steps: Vec<f32> = (0..frames).map(|_| step(&mut saved, 1.0 / frames as f32)).collect();
            let total = steps.iter().sum::<f32>();
            assert!((total - 1.0).abs() < 0.01, "{total} seconds at {frames} frames");
            assert!(steps.iter().all(|&step| step == 0.0 || step >= MIN_STEP));
        }
    }
}