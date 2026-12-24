//! Day to day weather, where everything has a cause. Only two things are left to chance, because
//! they are in reality as well: how the great waves of high and low pressure wander, and where
//! bubbles of warm air come loose from the ground. The rest follows:
//!
//! - Differences in pressure and the turning planet make the wind.
//! - The wind carries air here from somewhere warmer or colder, and from sea or from dry land.
//! - Air rises in lows, where cold air wedges under warm air, up slopes, and over sunny ground.
//!   It sinks in highs and behind mountains, which warms and dries it.
//! - Rising air cools. If it reaches its dew point there are clouds, and then rain.
//! - Rain that falls through dry air evaporates and chills it, and that air crashes down as a
//!   squall, which picks up dust from bare ground.
//! - Where warm and cold air are close together, the wind changes with height. That sets
//!   thunderstorms spinning, and those make tornadoes.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, IVec2, Vec2, Vec3, Vec4};

use crate::{
    air,
    camera::Camera,
    climate::{signed_latitude, usual_at},
    cyclones::{self, Cyclone, EYE_WALL, HURRICANE, TURNING},
    geology::{SEA_LEVEL, smoothstep},
    meters,
    moisture::{self, dew_point, saturation},
    noise::Noise,
    world::World,
};

/// Size of a weather front, in blocks, and the seconds it takes to pass over.
const FRONT_SIZE: f32 = 1400.0;
const FRONT_TIME: f32 = 260.0;

/// Size of a patch of thunder clouds, in blocks.
const CELL_SIZE: f32 = 320.0;
/// How long ago the air here was somewhere else, in seconds, how much of its warmth or cold it
/// keeps on the way, and how much of its vapour.
const JOURNEY: f32 = 190.0;
const KEEPS_WARMTH: f32 = 0.8;
const KEEPS_VAPOUR: f32 = 0.55;
/// Most that it can differ from the usual temperature, in degrees.
const MOST_WARMTH: f32 = 11.0;
/// Distance to either side at which masses of air are compared, in blocks.
const CLASH_SPAN: f32 = 90.0;
/// Seconds between fresh looks at the land that the wind blows over.
const PLACE_INTERVAL: f32 = 1.0;
/// How much warmer air gets where it sinks in a high, and behind mountains, in degrees.
const SINKING_WARMTH: f32 = 3.0;
const FOEHN_WARMTH: f32 = 6.0;
/// How much height it takes to cool air to its dew point, compared to how far it rises, for
/// each degree in between.
const DRYNESS: f32 = 0.031;
/// From this difference on, people would talk about it.
const POCKET: f32 = 5.0;
/// Colour of dust in the air.
const DUST: Vec3 = Vec3::new(1.0, 0.72, 0.42);
const MAX_GRAINS: f32 = 1500.0;
/// Most wind there can be once gusts are added, in blocks per second.
const STRONGEST_GUST: f32 = 46.0;
/// Seconds between looks at where tropical storms are, and how close they get before there's a
/// warning.
const CYCLONE_INTERVAL: f32 = 1.0;
const WARNED_FROM: f32 = 1000.0;
/// Seconds that remarkable weather has to be gone before it's worth telling about again.
const FORGOTTEN_AFTER: f32 = 90.0;
/// The world reader looks for strong weather at the corners of squares this big, this many
/// along each side, and a few of them per frame.
const SCAN_CELL: f32 = 150.0;
const SCAN_SIDE: i32 = 13;
const SCANS_PER_FRAME: i32 = 1;
/// Leaves and twigs, and clouds of spray, that a hurricane drives along.
const MAX_DEBRIS: f32 = 130.0;
const MAX_SPRAY: f32 = 46.0;
/// Weather that deserves a message.
const REMARKABLE: [&str; 6] = [
    "BLIZZARD",
    "COLD SNAP",
    "HAILSTORM",
    "HEAT WAVE",
    "SANDSTORM",
    "THUNDERSTORM",
];

/// Drops fall inside a box around the viewer this wide and high.
const BOX_WIDTH: f32 = 38.0;
const BOX_HEIGHT: f32 = 28.0;
/// Number of drops in the heaviest rain.
const MAX_DROPS: f32 = 3600.0;
/// Rain has this many times more, in a narrower box, because its drops are too small to see from
/// further away.
const RAIN_SHARE: f32 = 1.9;
const RAIN_WIDTH: f32 = 25.0;
/// Speeds in blocks per second.
const HAIL_SPEED: f64 = 24.0;
/// Small drops fall slowly and big ones faster, just like real ones.
const DRIZZLE_SPEED: f64 = 5.5;
const RAIN_SPEED: f64 = 9.5;
/// Radius of the smallest and the biggest drops, in blocks. Real ones are smaller, but those
/// would hardly fill a pixel.
const SMALL_DROP: f32 = 0.013;
const BIG_DROP: f32 = 0.034;
/// Seconds of movement that blur into one look at a drop, and how long its splash lasts.
const BLUR: f32 = 0.009;
const SPLASH_TIME: f32 = 0.24;
/// Drops closer than this throw up more beads when they land, in blocks.
const DETAILED: f32 = 9.0;
/// Marks water for the shader.
const WATER: f32 = 2.0;
const SNOW_SPEED: f64 = 2.4;
/// How much of the wind's speed drops and flakes take on.
const CARRIED: f64 = 0.75;
/// Difference in pressure between an average place and the middle of a strong front.
const FRONT_DEPTH: f32 = 38.0;
/// Seconds between looks at how the pressure has changed.
const TENDENCY_INTERVAL: f32 = 1.0;
/// Distance to either side at which pressures are compared, in blocks.
const SLOPE_SPAN: f32 = 150.0;
/// How fast clouds move across their pattern for each block of wind. Matches the scale in
/// atmosphere.wgsl, and it blows harder up there.
const CLOUD_SPEED: f32 = 0.0042 * 1.4;
/// Seconds between fresh looks at where the ground is.
const ROOF_INTERVAL: f32 = 0.25;

/// How long a bolt of lightning stays visible, and where it starts.
const BOLT_TIME: f32 = 0.2;
const BOLT_TOP: f32 = 235.0;

/// Colour of a bolt.
const LIGHTNING: Vec3 = Vec3::new(0.75, 0.83, 1.17);

/// Picked by the player. Everything but `Natural` stays until it's changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forecast {
    Natural,
    Clear,
    Rain,
    Storm,
    Snow,
    Fog,
    HeatWave,
    ColdSnap,
    Blizzard,
    Sandstorm,
    TropicalStorm,
    Hurricane,
}

impl Forecast {
    /// Their order is also the one they're picked in.
    pub const ALL: [Forecast; 12] = [
        Forecast::Natural,
        Forecast::Clear,
        Forecast::Rain,
        Forecast::Storm,
        Forecast::Snow,
        Forecast::Fog,
        Forecast::HeatWave,
        Forecast::ColdSnap,
        Forecast::Blizzard,
        Forecast::Sandstorm,
        Forecast::TropicalStorm,
        Forecast::Hurricane,
    ];

    /// The one some steps further along, or back for negative steps.
    pub fn step(self, steps: i32) -> Self {
        let number = Self::ALL.iter().position(|&other| other == self).unwrap_or(0);
        Self::ALL[(number as i32 + steps).rem_euclid(Self::ALL.len() as i32) as usize]
    }

    pub fn name(self) -> &'static str {
        match self {
            Forecast::Natural => "NATURAL",
            Forecast::Clear => "CLEAR",
            Forecast::Rain => "RAIN",
            Forecast::Storm => "STORM",
            Forecast::Snow => "SNOW",
            Forecast::Fog => "FOG",
            Forecast::HeatWave => "HEAT WAVE",
            Forecast::ColdSnap => "COLD SNAP",
            Forecast::Blizzard => "BLIZZARD",
            Forecast::Sandstorm => "SANDSTORM",
            Forecast::TropicalStorm => "TROPICAL STORM",
            Forecast::Hurricane => "HURRICANE",
        }
    }
}

/// A time of day when it's neither warmer nor colder than on average.
const AVERAGE_TIME: f32 = 0.4;

/// Something that a technique does to the air around a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    pub middle: Vec3,
    pub radius: f32,
    /// Whether the weather just stays as it is in there.
    pub holds: bool,
    /// What gets added to the share of vapour that the air could hold, and to its pressure in
    /// hectopascals.
    pub damp: f32,
    pub pressure: f32,
}

/// The weather right now. Everything is from 0 to 1 unless it says otherwise.
#[derive(Clone, Copy, Default)]
pub struct Conditions {
    /// How much days that race by blur into one another.
    pub day_blur: f32,
    /// How far the sun has swollen into a red giant.
    pub star: f32,
    /// What the sky and the plants look like on this planet.
    pub scenery: crate::cosmos::Scenery,
    pub cloudiness: f32,
    pub precipitation: f32,
    /// How much of what falls is snow.
    pub snow_share: f32,
    /// How wet the ground is, which lasts a while after rain.
    pub wetness: f32,
    /// How much fresh snow lies on the ground.
    pub snow_cover: f32,
    pub lightning: f32,
    /// Change in air temperature that the weather and the time of day bring, in degrees.
    pub chill: f32,
    /// The same for the ground and the water, which don't follow each day and night as far.
    pub ground_chill: f32,
    /// Vapour in the air, in hectopascals, and how full of it the air is.
    pub vapour: f32,
    pub humidity: f32,
    /// How thick the fog is, and the height in blocks where it starts to thin out.
    pub fog: f32,
    pub fog_base: f32,
    pub dust: f32,
    /// How much hot air shimmers.
    pub shimmer: f32,
    /// Share of the drops that are lumps of ice, and how likely lightning is.
    pub hail: f32,
    pub thunder: f32,
    /// How much thunderstorms turn around themselves, which is what tornadoes come from.
    pub spin: f32,
    /// What to call it, and where it comes from.
    pub name: &'static str,
    pub cause: &'static str,
    /// Pressure at sea level, in hectopascals.
    pub pressure: f32,
    /// How much that changes per minute, for someone who stays in one place.
    pub tendency: f32,
    /// Towards positive X and Z, in blocks per second.
    pub wind: Vec2,
    /// How far the wind has carried the clouds, in units of their pattern.
    pub cloud_drift: Vec2,
    /// The tropical storm that shapes the clouds: its middle, how strong it looks, which way
    /// round it goes, and how far it has turned, in radians.
    pub storm_center: Vec2,
    pub storm_strength: f32,
    pub storm_hand: f32,
    pub storm_turn: f32,
    /// How dark and wild that storm makes everything here.
    pub menace: f32,
    /// What disasters look like. Matches `Frame` in common.wgsl.
    pub tornado: Vec4,
    pub tornado_look: Vec4,
    pub surge: Vec4,
    pub surge_look: Vec4,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ParticleVertex {
    position: Vec3,
    alpha: f32,
    color: Vec3,
    /// 0 for things lit by the sky, and 1 for those that shine themselves.
    glow: f32,
    /// Distance from the middle of something soft and round, or zero for hard edges.
    offset: Vec2,
}

impl ParticleVertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Float32, 4 => Float32x2
        ],
    };
}

/// What the land around a spot does to the air above it.
#[derive(Clone, Copy, Debug, Default)]
struct Place {
    /// The temperature on an average day, and how humid the climate is.
    usual: f32,
    damp: f32,
    /// The same humidity where the air comes from.
    upwind: f32,
    /// How steeply the land rises towards positive X and Z, in blocks per block.
    climb: Vec2,
    /// Which way the land is, seen from the sea. Zero away from the coast.
    shore: Vec2,
}

/// Where the weather is heading.
#[derive(Clone, Copy, Debug, Default)]
struct Outlook {
    clouds: f32,
    falling: f32,
    thunder: f32,
    /// How much warmer this mass of air is than usual, and what the time of day adds.
    warmth: f32,
    swing: f32,
    vapour: f32,
    pressure: f32,
    wind: Vec2,
    /// How easily the wind picks up dust.
    dustiness: f32,
    /// Strength of the tropical storm that's right here, and whether this is its eye.
    cyclone: f32,
    is_eye: bool,
    /// How strong it is at its strongest, which decides what it's called.
    power: f32,
    spin: f32,
    /// Degrees between the temperature and the dew point.
    gap: f32,
    /// What makes air rise here the most, what makes it warm or cold, and what makes it windy.
    lifted_by: &'static str,
    warmed_by: &'static str,
    driven_by: &'static str,
    is_high: bool,
}

struct Bolt {
    age: f32,
    /// Where it strikes, and a number that picks its shape.
    target: Vec3,
    shape: i32,
}

pub struct Storms {
    fronts: Noise,
    random: Noise,
    /// Where bubbles of warm air come loose from the ground.
    masses: Noise,
    place: Place,
    place_timer: f32,
    lanes: Noise,
    cyclones: Vec<Cyclone>,
    cyclone_timer: f32,
    /// The storm that was warned about last, and the last remarkable weather with the seconds
    /// since it was here.
    warned: Option<(i64, i32, bool)>,
    remarked: (&'static str, f32),
    warning: Option<String>,
    /// How many random events there have been.
    rolls: i32,
    forecast: Forecast,
    conditions: Conditions,
    clock: f64,
    /// How many times faster than usual the days go by.
    day_speed: f32,
    /// Where the viewer was a moment ago with the pressure there, and the seconds since then.
    felt: Option<(Vec3, f32)>,
    felt_timer: f32,
    /// The wind without gusts, and how far it has carried whatever is falling.
    steady_wind: Vec2,
    drift: DVec2,
    bolt: Option<Bolt>,
    /// Where lightning has just struck, until someone asks.
    strike: Option<Vec3>,
    /// Height of the open sky's lower end, for columns looked up lately.
    roofs: HashMap<IVec2, i32>,
    roof_timer: f32,
    /// Whether the weather follows another computer's, which also decides where lightning goes.
    is_led: bool,
    /// How far the search for strong weather has got, what it has found so far, and the
    /// closest of each kind from the last complete one.
    scan_step: i32,
    scan_found: Vec<(&'static str, Vec2)>,
    strong: Vec<(&'static str, Vec2)>,
    /// What techniques do to the air, and the weather that one of them holds on to.
    bends: Vec<Bend>,
    frozen: Option<Conditions>,
}

impl Storms {
    pub fn new(seed: u32) -> Self {
        Self {
            fronts: Noise::new(seed.wrapping_add(60)),
            random: Noise::new(seed.wrapping_add(61)),
            masses: Noise::new(seed.wrapping_add(62)),
            place: Place::default(),
            place_timer: PLACE_INTERVAL,
            lanes: Noise::new(seed.wrapping_add(63)),
            cyclones: Vec::new(),
            cyclone_timer: CYCLONE_INTERVAL,
            warned: None,
            remarked: ("", 0.0),
            warning: None,
            rolls: 0,
            forecast: Forecast::Natural,
            conditions: Conditions {
                pressure: air::AVERAGE,
                vapour: 10.0,
                name: "CLEAR",
                ..Default::default()
            },
            clock: 0.0,
            day_speed: 1.0,
            felt: None,
            felt_timer: 0.0,
            steady_wind: Vec2::ZERO,
            drift: DVec2::ZERO,
            bolt: None,
            strike: None,
            roofs: HashMap::new(),
            roof_timer: 0.0,
            is_led: false,
            scan_step: 0,
            scan_found: Vec::new(),
            strong: Vec::new(),
            bends: Vec::new(),
            frozen: None,
        }
    }

    pub fn set_bends(&mut self, bends: Vec<Bend>) {
        self.bends = bends;
    }

    /// Vapour and pressure that techniques add at a spot, less of it towards the edges.
    fn nudge(&self, spot: Vec3) -> (f32, f32) {
        self.bends.iter().fold((0.0, 0.0), |(damp, pressure), bend| {
            let away = Vec2::new(spot.x - bend.middle.x, spot.z - bend.middle.z).length();
            let share = 1.0 - smoothstep(0.7 * bend.radius, bend.radius, away);
            (damp + bend.damp * share, pressure + bend.pressure * share)
        })
    }

    pub fn clock(&self) -> f64 {
        self.clock
    }

    /// Starts at some moment, so the weather isn't the same in every session.
    pub fn set_clock(&mut self, clock: f64) {
        self.clock = clock;
    }

    /// Something about the weather that the player should hear, given only once.
    pub fn take_warning(&mut self) -> Option<String> {
        self.warning.take()
    }

    /// Keeps the weather the same as the host's.
    pub fn follow(&mut self, clock: f64, forecast: Forecast) {
        self.is_led = true;
        self.forecast = forecast;
        // Small differences don't matter, and correcting them would make the rain jump.
        if (self.clock - clock).abs() > 0.5 {
            self.clock = clock;
        }
    }

    /// Shows a bolt of lightning that the host told about.
    pub fn show_bolt(&mut self, target: Vec3) {
        self.rolls = self.rolls.wrapping_add(1);
        self.bolt = Some(Bolt {
            age: 0.0,
            target,
            shape: self.rolls,
        });
    }
    pub fn forecast(&self) -> Forecast {
        self.forecast
    }

    pub fn set_forecast(&mut self, forecast: Forecast) {
        self.forecast = forecast;
    }

    pub fn conditions(&self) -> Conditions {
        self.conditions
    }

    /// The latest lightning strike, given only once.
    pub fn take_strike(&mut self) -> Option<Vec3> {
        self.strike.take()
    }

    pub fn day_speed(&self) -> f32 {
        self.day_speed
    }

    pub fn set_day_speed(&mut self, speed: f32) {
        self.day_speed = speed;
    }

    /// How much days that race by blur into one another, from 0 to 1.
    pub fn day_blur(&self) -> f32 {
        crate::spirits::blur(self.day_speed)
    }

    pub fn update(&mut self, world: &World, viewer: Vec3, time_of_day: f32, dt: f32) {
        let is_held = self.bends.iter().any(|bend| bend.holds && bend.middle.distance(viewer) < bend.radius);
        self.frozen = if is_held { self.frozen.or(Some(self.conditions)) } else { None };
        self.conditions.day_blur = self.day_blur();
        self.conditions.star = world.planet().star();
        self.conditions.scenery = world.planet().nature().scenery();
        // Without air there's no weather, no matter what anyone wishes for.
        let has_air = if world.planet().nature().is_airless() { 0.0 } else { 1.0 };
        // The air can't follow days this short, and stays as warm as it is on average.
        let time_of_day = if self.day_blur() > 0.5 { AVERAGE_TIME } else { time_of_day };
        self.clock += dt as f64;
        self.roof_timer += dt;
        if self.roof_timer > ROOF_INTERVAL {
            self.roof_timer = 0.0;
            self.roofs.clear();
        }
        self.cyclone_timer += dt;
        if self.cyclone_timer > CYCLONE_INTERVAL {
            self.cyclone_timer = 0.0;
            self.cyclones = cyclones::near(&self.lanes, world, self.clock, viewer);
        }

        self.place_timer += dt;
        if self.place_timer >= PLACE_INTERVAL {
            self.place_timer = 0.0;
            self.place = self.look_around(world, viewer);
        }
        (self.place.usual, self.place.damp) = world.climate(viewer);
        let usual = self.place.usual;
        let is_natural = self.forecast == Forecast::Natural;
        let outlook = match self.forecast {
            Forecast::Natural => self.outlook(viewer, &self.place, time_of_day),
            forecast => {
                let mut outlook = self.ordered(forecast, viewer, usual, time_of_day);
                let (damp, pressure) = self.nudge(viewer);
                let lift = damp - pressure / 20.0;
                outlook.vapour = (outlook.vapour + damp * saturation(usual + outlook.warmth)).max(0.1);
                outlook.pressure += pressure;
                outlook.clouds = (outlook.clouds + lift).clamp(0.0, 1.0);
                outlook.falling = (outlook.falling + lift).clamp(0.0, 1.0);
                outlook
            }
        };
        let temperature = usual + outlook.warmth + outlook.swing;
        self.update_wind(viewer, &outlook, dt);
        self.update_tendency(viewer, time_of_day, dt);
        self.update_storm_view(viewer, dt);
        self.scan(world, viewer, time_of_day);
        if has_air == 0.0 {
            (self.conditions.wind, self.conditions.storm_strength, self.conditions.menace) = (Vec2::ZERO, 0.0, 0.0);
            self.conditions.pressure = 0.0;
        }

        let now = &mut self.conditions;
        let approach = |value: &mut f32, target: f32, rate: f32| {
            *value += (target - *value).clamp(-rate * dt, rate * dt);
        };
        // Without seas there's nothing for clouds to be made of.
        let wet = has_air * if is_natural { world.planet().wetness() } else { 1.0 };
        approach(&mut now.cloudiness, outlook.clouds * wet, 0.12);
        // Rain waits for the clouds to gather.
        let ready = smoothstep(0.35, 0.8, now.cloudiness);
        approach(&mut now.precipitation, outlook.falling * ready * wet, 0.1);
        approach(&mut now.snow_share, 1.0 - smoothstep(-0.5, 2.5, temperature), 0.15);
        approach(&mut now.thunder, outlook.thunder * wet, 0.1);
        approach(&mut now.spin, outlook.spin, 0.05);

        let snowfall = now.precipitation * now.snow_share;
        let rainfall = now.precipitation - snowfall;
        // Weather that was asked for brings its own frost. Otherwise, melting flakes use up the
        // last bit of warmth, and drops cool the air as they dry up.
        let frost = if is_natural { -1.0 - usual } else { (-7.0 - usual).min(-6.0) };
        let snowy = smoothstep(0.0, 0.35, snowfall);
        let drying = if is_natural { 0.35 * outlook.gap.clamp(0.0, 20.0) } else { 3.0 };
        let with_frost =
            |warmth: f32| warmth + (frost.min(warmth) - warmth) * snowy - drying * rainfall;
        approach(&mut now.chill, with_frost(outlook.warmth + outlook.swing), 0.6);
        approach(&mut now.ground_chill, with_frost(outlook.warmth + outlook.swing * 0.3), 0.6);

        approach(&mut now.vapour, outlook.vapour, 0.6);
        let temperature = usual + now.chill;
        let wind = now.wind.length();
        now.humidity = (now.vapour / saturation(temperature)).min(1.0);
        // Heavy snow in a gale hides everything as well.
        let whiteout = snowfall * smoothstep(9.0, 18.0, wind);
        let mist = moisture::fog(now.vapour, temperature, self.steady_wind.length());
        let fog = (mist * (1.0 - 0.7 * now.precipitation)).max(whiteout * 0.9);
        approach(&mut now.fog, fog * has_air, 0.05);
        let ground = world.top(viewer.x.floor() as i32, viewer.z.floor() as i32) as f32;
        let base = ground.max(crate::geology::SEA_LEVEL as f32) + 3.0;
        now.fog_base += (base - now.fog_base) * (1.0 - (-0.5 * dt).exp());
        let dust = outlook.dustiness * smoothstep(9.0, 16.0, wind) * (1.0 - now.wetness);
        approach(&mut now.dust, dust * has_air, 0.12);
        let heat = smoothstep(31.0, 42.0, temperature) * (1.0 - now.cloudiness);
        let is_day = smoothstep(0.24, 0.34, time_of_day) * (1.0 - smoothstep(0.7, 0.8, time_of_day));
        now.shimmer = heat * is_day;
        // Strong updraughts carry drops up to where they freeze, and it comes down in bursts.
        let burst = smoothstep(0.0, 0.25, self.masses.fractal(burst_at(self.clock), 2));
        let hail = burst * smoothstep(0.55, 0.9, rainfall) * now.thunder * smoothstep(5.0, 12.0, temperature);
        // Tropical storms are too warm for it all the way up.
        let hail = hail * (1.0 - smoothstep(0.0, 0.2, outlook.cyclone));
        approach(&mut now.hail, hail * 0.5, 0.15);

        // Damp nights leave dew on the grass, or hoarfrost if it's cold enough.
        let is_damp = smoothstep(0.94, 1.0, now.humidity) * (1.0 - smoothstep(4.0, 9.0, wind));
        if rainfall > 0.02 {
            approach(&mut now.wetness, 1.0, 0.02 + rainfall * 0.1);
        } else {
            let dew = if temperature > 0.0 { 0.3 * is_damp } else { 0.0 };
            approach(&mut now.wetness, dew, 0.012);
        }
        if snowfall > 0.02 {
            approach(&mut now.snow_cover, 1.0, snowfall * 0.035);
        } else if temperature < -1.0 && now.snow_cover < 0.25 * is_damp {
            approach(&mut now.snow_cover, 0.25 * is_damp, 0.01);
        } else {
            // Frost keeps it lying, while warmth and rain melt it.
            let warmth = smoothstep(-2.0, 6.0, temperature);
            let melting = 0.002 + 0.03 * warmth + rainfall * 0.05;
            approach(&mut now.snow_cover, 0.0, melting);
        }

        now.name = name_of(now, &outlook, temperature);
        now.cause = if is_natural { cause_of(now, &outlook) } else { "YOU PICKED THIS WEATHER" };
        self.update_warnings(viewer, dt);
        // Nothing builds up where the weather waits.
        self.update_lightning(world, viewer, if is_held { 0.0 } else { rainfall }, dt);
        if let Some(frozen) = self.frozen {
            let Conditions { day_blur, star, scenery, lightning, .. } = self.conditions;
            self.conditions = Conditions { day_blur, star, scenery, lightning, ..frozen };
        }
    }

    /// Where the air at a spot was some time ago. It gets there with the wind on the way.
    fn origin(&self, spot: Vec2) -> Vec2 {
        let back = |at: Vec2| at - self.natural_wind(Vec3::new(at.x, 0.0, at.y)) * JOURNEY * 0.5;
        back(back(spot))
    }

    /// How much warmer it was there, in degrees.
    fn brought(&self, spot: Vec2) -> f32 {
        (usual_at(self.origin(spot).y) - usual_at(spot.y)).clamp(-16.0, 16.0)
    }

    fn look_around(&self, world: &World, spot: Vec3) -> Place {
        let flat = Vec2::new(spot.x, spot.z);
        let (usual, damp) = world.climate(spot);
        let origin = self.origin(flat);
        let (_, upwind) = world.climate(Vec3::new(origin.x, spot.y, origin.y));
        let sea = SEA_LEVEL as f32;
        let [east, west, south, north] = [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y]
            .map(|side| world.rough_height(flat + side * SLOPE_SPAN));
        let rise = |a: f32, b: f32| (a.max(sea) - b.max(sea)) / (2.0 * SLOPE_SPAN);
        let land = |height: f32| smoothstep(sea - 3.0, sea + 3.0, height);
        Place {
            usual,
            damp,
            upwind,
            climb: Vec2::new(rise(east, west), rise(south, north)),
            shore: Vec2::new(land(east) - land(west), land(south) - land(north)) * 0.5,
        }
    }

    /// Where the weather goes when it takes its natural course.
    fn outlook(&self, spot: Vec3, place: &Place, time_of_day: f32) -> Outlook {
        let flat = Vec2::new(spot.x, spot.z);
        let usual = place.usual;
        // Air that was made lighter rises, just as it does in the middle of a low.
        let (damp, pressure) = self.nudge(spot);
        let front = self.front(spot) - pressure / FRONT_DEPTH;
        let wind = self.natural_wind(spot);

        // Warm or cold air that the wind has brought, and how much that changes nearby.
        let brought = self.brought(flat);
        let across = |side: Vec2| {
            self.brought(flat + side * CLASH_SPAN) - self.brought(flat - side * CLASH_SPAN)
        };
        let clash = Vec2::new(across(Vec2::X), across(Vec2::Y));
        // Blowing from the cold side to the warm one, it's a cold front.
        let is_cold = 0.5 + 0.5 * clash.normalize_or_zero().dot(wind.normalize_or_zero());
        let meeting = smoothstep(3.0, 11.0, clash.length()) * smoothstep(-0.05, 0.2, front);
        let cold_front = 0.3 * meeting * is_cold;
        let warm_front = 0.2 * meeting * (1.0 - is_cold);

        // Up one side of the mountains, and down the other.
        let slope = wind.dot(place.climb);
        let uphill = 0.28 * smoothstep(0.1, 1.6, slope);
        let foehn = smoothstep(0.1, 1.6, -slope);
        let sinking = smoothstep(0.2, 0.55, -front);
        let warmth = brought * KEEPS_WARMTH
            + SINKING_WARMTH * sinking * smoothstep(-3.0, 1.0, brought)
            + FOEHN_WARMTH * foehn;
        let warmth = warmth.clamp(-MOST_WARMTH, MOST_WARMTH);

        // Air takes the vapour of where it was along, and picks up more here. Lows gather it
        // from all around, and it stays humid for a while after rain.
        let most = saturation(usual + warmth);
        let from_afar = moisture::usual_share(place.upwind) * saturation(usual + brought);
        let from_here = moisture::usual_share(place.damp) * most;
        let mixed = from_here + (from_afar - from_here) * KEEPS_VAPOUR;
        // Where the air hardly moves, whatever plants and soil give off stays near the ground.
        let still = 1.0 - smoothstep(1.5, 5.0, wind.length());
        let moist = 1.0 + 0.5 * front.max(0.0) + 0.22 * still * place.damp.min(1.0);
        let vapour = mixed * (moist - 0.2 * sinking - 0.3 * foehn)
            + 0.1 * self.conditions.wetness * most
            + damp * most;
        let vapour = vapour.clamp(0.06 * most, 1.02 * most);
        let share = vapour / most;
        let dew = dew_point(vapour);
        let gap = usual + warmth - dew;

        // The sun heats the ground, and land more than the sea, unless it's overcast.
        let sunshine = moisture::daily_swing(time_of_day, 0.0, 0.0) / 7.5;
        let sunshine = sunshine * (1.0 - 0.5 * smoothstep(0.05, 0.3, front));
        let breeze = place.shore * sunshine * 4.0 + (place.climb * sunshine * 9.0).clamp_length_max(2.5);
        let coast = 0.1 * place.shore.length() * sunshine.max(0.0);
        // Bubbles of warm and humid air rise all by themselves, most easily where hills or a
        // sea breeze give them a push. A layer of sinking air is a lid on top.
        let drift = (self.clock / FRONT_TIME as f64) as f32 * FRONT_SIZE * Vec2::new(1.0, 0.3);
        let bubbles = self.masses.fractal((flat - drift * 0.8) / CELL_SIZE + 90.7, 2)
            + 1.2 * coast
            + 0.5 * place.climb.length().min(0.3);
        let rising = smoothstep(13.0, 21.0, dew)
            * smoothstep(0.2, 0.9, sunshine)
            * smoothstep(0.05, 0.3, bubbles)
            * (1.0 - sinking);

        // The further the air is from its dew point, the higher it has to rise to make clouds.
        let dryness = DRYNESS * (gap - 3.5).max(0.0);
        let lift = front + cold_front + warm_front + uphill + coast + 0.55 * rising;
        let strength = lift - dryness;
        let clouds = smoothstep(-0.12, 0.2, strength);
        let falling = smoothstep(0.1, 0.36, strength);
        // Lumps of ice and drops have to rub against each other in a strong updraught.
        let thunder = rising
            .max(smoothstep(0.06, 0.2, cold_front) * smoothstep(4.0, 14.0, dew))
            .max(0.8 * smoothstep(0.3, 0.5, front) * smoothstep(9.0, 16.0, dew));

        let evaporating = smoothstep(4.0, 18.0, gap) * smoothstep(0.26, 0.55, lift);
        let squall = 3.0 * falling + 10.0 * evaporating;
        let steady = wind + breeze;
        let is_dry = 1.0 - smoothstep(0.3, 0.5, place.damp);
        let is_thawed = smoothstep(2.0, 10.0, usual + warmth);

        let lifts = [
            (front, "LOW PRESSURE DRAWS AIR IN AND UP"),
            (cold_front * 2.0, "COLD AIR WEDGES UNDER WARM AIR"),
            (warm_front * 2.0, "WARM AIR SLIDES UP OVER COLD AIR"),
            (uphill * 1.5, "THE WIND PUSHES AIR UP THE SLOPES"),
            (0.55 * rising, "THE SUN HEATS DAMP AIR AND IT RISES"),
            (coast * 2.0, "A SEA BREEZE PUSHES AIR UP"),
        ];
        // On calm nights, the cold air stays at the bottom instead of mixing with what's above.
        let swing = moisture::daily_swing(time_of_day, share, clouds);
        let swing = if swing < 0.0 { swing * (1.0 + 0.5 * still) } else { swing };
        let strongest = lifts.into_iter().max_by(|a, b| a.0.total_cmp(&b.0));
        let mut outlook = Outlook {
            clouds,
            falling,
            thunder,
            warmth,
            swing,
            vapour,
            pressure: self.natural_pressure(spot) + pressure,
            wind: steady.normalize_or(Vec2::X) * (steady.length() + squall).min(air::STRONGEST),
            dustiness: is_dry * is_thawed,
            spin: thunder * smoothstep(4.0, 12.0, clash.length()),
            gap,
            lifted_by: strongest.map_or("", |(_, cause)| cause),
            warmed_by: match () {
                _ if warmth < 0.0 => "THE WIND BRINGS AIR FROM NEAR THE POLE",
                _ if FOEHN_WARMTH * foehn > 3.0 => "AIR WARMS UP SINKING DOWN THE MOUNTAINS",
                _ if brought < 2.5 => "HIGH PRESSURE PRESSES AIR DOWN AND WARMS IT",
                _ => "THE WIND BRINGS AIR FROM NEAR THE EQUATOR",
            },
            driven_by: if evaporating > 0.3 {
                "RAIN DRIED UP HIGH ABOVE AND COLD AIR CRASHED DOWN"
            } else {
                "STRONG WIND BLOWS OVER BARE DRY GROUND"
            },
            is_high: front < -0.1,
            ..Default::default()
        };
        for storm in &self.cyclones {
            outlook.add(storm, flat, self.clock, usual);
        }
        outlook
    }

    /// The weather that the player asked for.
    fn ordered(&self, forecast: Forecast, spot: Vec3, usual: f32, time_of_day: f32) -> Outlook {
        let warm_to = |temperature: f32| (temperature - usual).max(0.0);
        let cool_to = |temperature: f32| (temperature - usual).min(0.0);
        // Clouds, what falls, thunder, warmth, share of vapour, pressure, and the least and
        // most wind.
        let (clouds, falling, thunder, warmth, share, pressure, least, most) = match forecast {
            Forecast::Natural | Forecast::Clear => (0.0, 0.0, 0.0, 0.0, 0.45, 1031.0, 0.5, 4.0),
            Forecast::Rain => (0.9, 0.5, 0.0, warm_to(9.0), 0.9, 999.0, 5.0, 11.0),
            // Matches the spin below.
            Forecast::Storm => (1.0, 1.0, 1.0, warm_to(12.0), 0.95, 974.0, 14.0, air::STRONGEST),
            Forecast::Snow => (0.9, 0.75, 0.0, cool_to(-5.0), 0.9, 995.0, 3.0, 8.0),
            Forecast::Fog => (0.1, 0.0, 0.0, 0.0, 1.3, 1022.0, 0.0, 1.5),
            Forecast::HeatWave => (0.0, 0.0, 0.0, warm_to(38.0).max(6.0), 0.35, 1028.0, 0.5, 3.0),
            Forecast::ColdSnap => (0.1, 0.0, 0.0, cool_to(-14.0).min(-8.0), 0.6, 1041.0, 1.0, 5.0),
            Forecast::Blizzard => (1.0, 1.0, 0.0, cool_to(-14.0), 0.9, 982.0, 15.0, air::STRONGEST),
            Forecast::Sandstorm => (0.15, 0.0, 0.0, warm_to(31.0), 0.12, 1001.0, 16.0, air::STRONGEST),
            Forecast::TropicalStorm | Forecast::Hurricane => {
                (0.6, 0.3, 0.3, warm_to(26.0), 0.95, 1000.0, 5.0, 12.0)
            }
        };
        let natural = self.natural_wind(spot);
        let swing = moisture::daily_swing(time_of_day, share, clouds);
        let mut outlook = Outlook {
            clouds,
            falling,
            thunder,
            warmth,
            swing,
            // Fog that was asked for shows up at noon as well.
            vapour: saturation(usual + warmth + swing.max(0.0)) * share,
            pressure,
            wind: natural.normalize_or(Vec2::X) * natural.length().clamp(least, most),
            dustiness: if forecast == Forecast::Sandstorm { 1.0 } else { 0.0 },
            spin: if forecast == Forecast::Storm { 0.7 } else { 0.0 },
            ..Default::default()
        };
        if matches!(forecast, Forecast::TropicalStorm | Forecast::Hurricane) {
            let flat = Vec2::new(spot.x, spot.z);
            outlook.add(&self.ordered_storm(forecast, spot), flat, self.clock, usual);
        }
        outlook
    }

    /// The tropical storm or hurricane that was asked for. It passes right overhead every few
    /// minutes.
    fn ordered_storm(&self, forecast: Forecast, spot: Vec3) -> Cyclone {
        let passed = (self.clock / 240.0).fract() as f32 * 2.0 - 1.0;
        let center = Vec2::new(spot.x, spot.z) + Vec2::new(-passed * EYE_WALL * 5.0, 12.0);
        let strength = if forecast == Forecast::Hurricane { 1.0 } else { 0.5 };
        Cyclone::new(center, strength, signed_latitude(spot.z) < 0.0)
    }

    /// Every tropical storm that can be noticed from somewhere.
    pub fn cyclones_near(&self, viewer: Vec3) -> Vec<Cyclone> {
        match self.forecast {
            Forecast::Natural => self.cyclones.clone(),
            Forecast::TropicalStorm | Forecast::Hurricane => {
                vec![self.ordered_storm(self.forecast, viewer)]
            }
            _ => Vec::new(),
        }
    }

    /// The closest strong weather of each kind, other than tropical storms.
    pub fn strong_weather(&self) -> &[(&'static str, Vec2)] {
        &self.strong
    }

    /// Looks for strong weather around the viewer, a few places at a time.
    fn scan(&mut self, world: &World, viewer: Vec3, time_of_day: f32) {
        if self.forecast != Forecast::Natural {
            // Weather that was asked for is the same everywhere.
            self.scan_step = 0;
            self.scan_found.clear();
            self.strong.clear();
            return;
        }
        let spot = Vec2::new(viewer.x, viewer.z);
        let middle = (spot / SCAN_CELL).round();
        for _ in 0..SCANS_PER_FRAME {
            let cell = IVec2::new(self.scan_step % SCAN_SIDE, self.scan_step / SCAN_SIDE);
            let at = (middle + (cell - SCAN_SIDE / 2).as_vec2()) * SCAN_CELL;
            let ground = (world.rough_height(at) as i32).max(SEA_LEVEL);
            let point = Vec3::new(at.x, ground as f32, at.y);
            let place = self.look_around(world, point);
            let outlook = self.outlook(point, &place, time_of_day);
            if let Some(name) = strong_name(&outlook, place.usual) {
                self.scan_found.push((name, at));
            }
            self.scan_step += 1;
            if self.scan_step < SCAN_SIDE * SCAN_SIDE {
                continue;
            }
            self.scan_step = 0;
            let mut found = std::mem::take(&mut self.scan_found);
            found.sort_by(|a, b| a.1.distance(spot).total_cmp(&b.1.distance(spot)));
            self.strong.clear();
            for (name, at) in found {
                if self.strong.iter().all(|other| other.0 != name) {
                    self.strong.push((name, at));
                }
            }
        }
    }

    /// Moves the big spiral in the sky along with the storm that matters most here.
    fn update_storm_view(&mut self, viewer: Vec3, dt: f32) {
        let spot = Vec2::new(viewer.x, viewer.z);
        let weight = |storm: &Cyclone| storm.strength / (1.0 + storm.center.distance(spot) / 400.0);
        let storms = self.cyclones_near(viewer).into_iter();
        let storm = storms.max_by(|a, b| weight(a).total_cmp(&weight(b)));
        let now = &mut self.conditions;
        now.storm_turn = (self.clock * TURNING % (2.0 * std::f64::consts::TAU)) as f32;
        match storm {
            Some(storm) if storm.center.distance(now.storm_center) < 250.0 => {
                now.storm_hand = storm.handedness();
                let change = storm.strength - now.storm_strength;
                now.storm_strength += change.clamp(-0.1 * dt, 0.1 * dt);
                now.storm_center = now.storm_center.lerp(storm.center, 1.0 - (-2.0 * dt).exp());
            }
            // Fade out before showing another one.
            _ => {
                now.storm_strength = (now.storm_strength - 0.5 * dt).max(0.0);
                if let Some(storm) = storm.filter(|_| now.storm_strength == 0.0) {
                    now.storm_center = storm.center;
                }
            }
        }
        // It's calm and bright inside the eye.
        let d = now.storm_center.distance(spot) / EYE_WALL;
        let form = cyclones::form(now.storm_strength);
        let outside_eye = 1.0 - form * (1.0 - smoothstep(0.5, 1.1, d));
        // Weaker storms are gray and wet rather than terrifying.
        now.menace = now.storm_strength * (0.3 + 0.7 * form) * outside_eye * (1.0 - smoothstep(4.0, 10.0, d));
    }

    /// Pressure at sea level that belongs to the natural weather, without tropical storms.
    fn natural_pressure(&self, spot: Vec3) -> f32 {
        // Rain falls where air rises, and that's where there's less of it pressing down.
        air::AVERAGE - FRONT_DEPTH * self.front(spot)
    }

    /// The wind that goes with that, before gusts.
    fn natural_wind(&self, spot: Vec3) -> Vec2 {
        let rise = |step: Vec3| {
            (self.natural_pressure(spot + step) - self.natural_pressure(spot - step))
                / (2.0 * SLOPE_SPAN)
        };
        let slope = Vec2::new(rise(Vec3::X * SLOPE_SPAN), rise(Vec3::Z * SLOPE_SPAN));
        air::wind(slope, signed_latitude(spot.z))
    }

    /// Speed of the wind without its gusts.
    pub fn steady_speed(&self) -> f32 {
        self.steady_wind.length()
    }

    /// Where the pressure at sea level is heading, with tropical storms.
    fn pressure_at(&self, spot: Vec3, time_of_day: f32) -> f32 {
        if self.forecast != Forecast::Natural {
            return self.ordered(self.forecast, spot, self.place.usual, time_of_day).pressure;
        }
        let flat = Vec2::new(spot.x, spot.z);
        let drops = self.cyclones.iter().map(|storm| storm.felt(flat, self.clock).pressure_drop);
        self.natural_pressure(spot) + self.nudge(spot).1 - drops.sum::<f32>()
    }

    /// Keeps track of how fast the pressure changes. Walking somewhere else doesn't count.
    fn update_tendency(&mut self, viewer: Vec3, time_of_day: f32, dt: f32) {
        self.felt_timer += dt;
        if self.felt_timer < TENDENCY_INTERVAL {
            return;
        }
        let seconds = std::mem::take(&mut self.felt_timer);
        if let Some((spot, before)) = self.felt {
            // Weather that was picked comes all at once, but the air takes a while to follow.
            let change = (self.pressure_at(spot, time_of_day) - before).clamp(-5.0 * seconds, 5.0 * seconds);
            let now = &mut self.conditions;
            now.tendency = meters::follow_tendency(now.tendency, change / seconds * 60.0, seconds);
        }
        self.felt = Some((viewer, self.pressure_at(viewer, time_of_day)));
    }

    fn update_wind(&mut self, viewer: Vec3, outlook: &Outlook, dt: f32) {
        self.steady_wind += (outlook.wind - self.steady_wind) * (1.0 - (-0.3 * dt).exp());
        // It comes in gusts, and there's more of it higher up.
        let time = Vec2::new((self.clock % 10_000.0) as f32 * 0.22, 0.0);
        let gust = (1.0 + 0.9 * self.fronts.fractal(time, 2)).max(0.3);
        let height = 1.0 + ((viewer.y - 62.0) / 130.0).clamp(-0.4, 0.8);

        let now = &mut self.conditions;
        now.wind = (self.steady_wind * gust * height).clamp_length_max(STRONGEST_GUST);
        now.pressure += (outlook.pressure - now.pressure).clamp(-5.0 * dt, 5.0 * dt);
        now.cloud_drift -= self.steady_wind * CLOUD_SPEED * dt;
        self.drift += now.wind.as_dvec2() * dt as f64;
    }

    /// Notices storms that are on their way, and weather that's out of the ordinary.
    fn update_warnings(&mut self, viewer: Vec3, dt: f32) {
        if self.forecast != Forecast::Natural {
            return;
        }
        let spot = Vec2::new(viewer.x, viewer.z);
        let storm = self.cyclones.iter().find(|storm| {
            storm.center.distance(spot) < WARNED_FROM && self.warned != Some(storm.id)
        });
        if let Some(storm) = storm {
            self.warned = Some(storm.id);
            let kind = cyclone_name(storm.strength);
            let away = storm.center - spot;
            let direction = air::compass(away);
            self.warning = Some(format!("{kind} {:.0} BLOCKS {direction}", away.length()));
            return;
        }
        let name = self.conditions.name;
        self.remarked.1 += dt;
        if name == self.remarked.0 {
            self.remarked.1 = 0.0;
        } else if REMARKABLE.contains(&name) {
            self.remarked = (name, 0.0);
            self.warning = Some(name.to_string());
        } else if self.remarked.1 > FORGOTTEN_AFTER {
            self.remarked = ("", 0.0);
        }
    }
    fn update_lightning(&mut self, world: &World, viewer: Vec3, rainfall: f32, dt: f32) {
        if let Some(bolt) = &mut self.bolt {
            bolt.age += dt;
            if bolt.age > 1.0 {
                self.bolt = None;
            }
        }
        let charge = self.conditions.thunder;
        let chance_per_second = 0.16 * smoothstep(0.6, 0.95, rainfall) * charge;
        if !self.is_led && self.bolt.is_none() && self.roll() < chance_per_second * dt {
            let direction = Vec2::from_angle(self.roll() * std::f32::consts::TAU);
            let spot = Vec2::new(viewer.x, viewer.z) + direction * (50.0 + 200.0 * self.roll());
            let (x, z) = (spot.x.floor() as i32, spot.y.floor() as i32);
            let top = world.roof(x, z).unwrap_or_else(|| world.surface(x, z) + 1);
            let target = Vec3::new(spot.x, top as f32, spot.y);
            let target = world.rod_near(target).unwrap_or(target);
            self.strike = Some(target);
            self.bolt = Some(Bolt {
                age: 0.0,
                target,
                shape: self.rolls,
            });
        }
        self.conditions.lightning = self.bolt.as_ref().map_or(0.0, |bolt| {
            // A second, weaker flash follows the first.
            let flash = |start: f32| {
                let age = bolt.age - start;
                if age < 0.0 { 0.0 } else { (-age * 9.0).exp() }
            };
            (flash(0.0) + flash(0.16) * 0.6).min(1.0)
        });
    }

    /// Strength of the weather front over a spot, mostly between -0.6 and 0.6.
    fn front(&self, viewer: Vec3) -> f32 {
        let drift = (self.clock / FRONT_TIME as f64) as f32;
        let p = Vec2::new(viewer.x, viewer.z) / FRONT_SIZE - Vec2::new(drift, drift * 0.3);
        self.fronts.fractal(p, 3) * 1.8
    }

    #[cfg(test)]
    pub fn bolt_target(&self) -> Option<Vec3> {
        self.bolt.as_ref().map(|bolt| bolt.target)
    }

    /// A random number from 0 to 1.
    fn roll(&mut self) -> f32 {
        self.rolls = self.rolls.wrapping_add(1);
        self.noise(self.rolls, -1)
    }

    fn noise(&self, a: i32, b: i32) -> f32 {
        self.random.hash(IVec2::new(a, b)) as f32 / u32::MAX as f32
    }

    /// Triangles for everything in the air around the camera.
    pub fn particles(&mut self, world: &World, camera: &Camera) -> Vec<ParticleVertex> {
        let mut vertices = Vec::new();
        let menace = self.conditions.menace;
        let more = 1.0 + (RAIN_SHARE - 1.0) * (1.0 - self.conditions.snow_share);
        let count = (MAX_DROPS * more * self.conditions.precipitation * (1.0 + 0.5 * menace)) as i32;
        for i in 0..count {
            self.add_drop(world, camera, i, &mut vertices);
        }
        for i in 0..(MAX_GRAINS * self.conditions.dust) as i32 {
            self.add_grain(camera, i, &mut vertices);
        }
        for i in 0..(MAX_SPRAY * smoothstep(0.25, 0.9, menace)) as i32 {
            self.add_spray(world, camera, i, &mut vertices);
        }
        for i in 0..(MAX_DEBRIS * smoothstep(0.35, 0.95, menace)) as i32 {
            self.add_debris(world, camera, i, &mut vertices);
        }
        self.add_bolt(camera, &mut vertices);
        vertices
    }

    /// Lowest height under the open sky.
    fn floor_at(&mut self, world: &World, x: f32, z: f32) -> i32 {
        let column = IVec2::new(x.floor() as i32, z.floor() as i32);
        let look = || world.roof(column.x, column.y).unwrap_or(i32::MAX);
        *self.roofs.entry(column).or_insert_with(look)
    }

    /// Where something that the wind carries is right now, close to the camera.
    fn blown(&self, camera: &Camera, i: i32, kind: i32, share: f64) -> Vec2 {
        let carried = (self.drift * share).rem_euclid(DVec2::splat(BOX_WIDTH as f64)).as_vec2();
        let eye = camera.position;
        let start = Vec2::new(self.noise(i, kind), self.noise(i, kind + 1)) * BOX_WIDTH + carried;
        let away = Vec2::new(wrap(start.x - eye.x, BOX_WIDTH), wrap(start.y - eye.z, BOX_WIDTH));
        Vec2::new(eye.x, eye.z) + away
    }

    /// Sheets of spray that sweep over the ground.
    fn add_spray(&mut self, world: &World, camera: &Camera, i: i32, vertices: &mut Vec<ParticleVertex>) {
        let spot = self.blown(camera, i, 21, 0.8);
        let floor = self.floor_at(world, spot.x, spot.y);
        if floor == i32::MAX {
            return;
        }
        let position = Vec3::new(spot.x, floor as f32 + 0.6 + 2.6 * self.noise(i, 23), spot.y);
        let distance = position.distance(camera.position);
        let fade = (1.0 - smoothstep(BOX_WIDTH * 0.3, BOX_WIDTH * 0.5, distance))
            * smoothstep(3.0, 8.0, distance);
        let size = 2.0 + 2.2 * self.noise(i, 24);
        add_puff(vertices, camera, position, size, Vec3::splat(0.7), 0.13 * fade, 0.0);
    }

    /// Leaves and twigs that tumble past.
    fn add_debris(&mut self, world: &World, camera: &Camera, i: i32, vertices: &mut Vec<ParticleVertex>) {
        let spot = self.blown(camera, i, 31, 0.65 + 0.3 * self.noise(i, 33) as f64);
        let floor = self.floor_at(world, spot.x, spot.y);
        if floor == i32::MAX {
            return;
        }
        let time = (self.clock % 1000.0) as f32 * (3.0 + 5.0 * self.noise(i, 34)) + i as f32;
        let height = 0.3 + 7.0 * self.noise(i, 35) + 0.5 * (time * 0.6).sin();
        let position = Vec3::new(spot.x, floor as f32 + height.max(0.1), spot.y);
        let distance = position.distance(camera.position);
        let fade = (1.0 - smoothstep(BOX_WIDTH * 0.35, BOX_WIDTH * 0.5, distance))
            * smoothstep(0.7, 2.0, distance);
        let is_twig = self.noise(i, 36) < 0.3;
        let (length, width) = if is_twig { (0.26, 0.025) } else { (0.09, 0.07) };
        let along = Vec3::new(time.cos(), (time * 1.3).sin(), time.sin()).normalize_or(Vec3::X);
        let across = along.cross(Vec3::new((time * 0.7).sin(), 0.5, 0.3)).normalize_or(Vec3::Y);
        let (along, across) = (along * length, across * width);
        let first = vertices.len();
        let corners = [
            position - along - across,
            position + along - across,
            position + along + across,
            position - along + across,
        ];
        add_quad(vertices, corners, fade, 0.0);
        let color = if is_twig {
            Vec3::new(0.16, 0.1, 0.05)
        } else {
            Vec3::new(0.1, 0.2, 0.04).lerp(Vec3::new(0.28, 0.2, 0.05), self.noise(i, 37))
        };
        for vertex in &mut vertices[first..] {
            vertex.color = color;
        }
    }

    /// Dust and sand that race past with the wind.
    fn add_grain(&self, camera: &Camera, i: i32, vertices: &mut Vec<ParticleVertex>) {
        let eye = camera.position;
        let width = BOX_WIDTH as f64;
        let carried = self.drift.rem_euclid(DVec2::splat(width)).as_vec2();
        let bob = ((self.clock % 1000.0) as f32 * 2.0 + i as f32).sin() * 0.3;
        let start = Vec3::new(
            self.noise(i, 11) * BOX_WIDTH + carried.x,
            self.noise(i, 12) * 14.0 + bob,
            self.noise(i, 13) * BOX_WIDTH + carried.y,
        );
        let away = Vec3::new(
            wrap(start.x - eye.x, BOX_WIDTH),
            wrap(start.y - eye.y, 14.0),
            wrap(start.z - eye.z, BOX_WIDTH),
        );
        let fade = (1.0 - smoothstep(BOX_WIDTH * 0.3, BOX_WIDTH * 0.5, away.length()))
            * smoothstep(0.5, 1.8, away.length());
        let wind = Vec3::new(self.conditions.wind.x, 0.0, self.conditions.wind.y);
        let along = wind * 0.012;
        let side = along.cross(away).normalize_or_zero() * 0.012;
        let position = eye + away;
        let first = vertices.len();
        let corners = [position - side, position + side, position + side + along, position - side + along];
        add_quad(vertices, corners, 0.55 * fade, 0.0);
        for vertex in &mut vertices[first..] {
            vertex.color = DUST * 0.8;
        }
    }

    fn add_drop(
        &mut self,
        world: &World,
        camera: &Camera,
        i: i32,
        vertices: &mut Vec<ParticleVertex>,
    ) {
        let eye = camera.position;
        let is_snow = self.noise(i, 0) < self.conditions.snow_share;
        let is_hail = !is_snow && self.noise(i, 5) < self.conditions.hail * 0.5;
        let width = if is_snow { BOX_WIDTH } else { RAIN_WIDTH };
        let start = Vec3::new(
            self.noise(i, 1) * width,
            self.noise(i, 2) * BOX_HEIGHT,
            self.noise(i, 3) * width,
        );
        // Every drop follows a fixed path that repeats, shifted to stay near the viewer.
        // There are many small drops for every big one.
        let bulk = self.noise(i, 8).powf(2.4);
        let speed = match () {
            _ if is_snow => SNOW_SPEED,
            _ if is_hail => HAIL_SPEED,
            _ => DRIZZLE_SPEED + (RAIN_SPEED - DRIZZLE_SPEED) * bulk.sqrt() as f64,
        };
        let fallen = (self.clock * speed).rem_euclid(BOX_HEIGHT as f64) as f32;
        let y = eye.y + wrap(start.y - fallen - eye.y, BOX_HEIGHT);
        let carried = (self.drift * CARRIED).rem_euclid(DVec2::splat(width as f64));
        let mut sideways = carried.as_vec2();
        if is_snow {
            let time = (self.clock % 1000.0) as f32;
            let phase = start.x * 7.0 + start.z;
            sideways +=
                Vec2::new((time * 0.9 + phase).sin(), (time * 0.7 + phase * 1.7).cos()) * 0.6;
        }
        let x = eye.x + wrap(start.x + sideways.x - eye.x, width);
        let z = eye.z + wrap(start.z + sideways.y - eye.z, width);
        let position = Vec3::new(x, y, z);

        let floor = self.floor_at(world, x, z);
        let depth = floor as f32 - y;

        // Fade out towards the sides of the box, and right in front of the eyes.
        let distance = Vec2::new(x - eye.x, z - eye.z).length();
        let fade = (1.0 - smoothstep(width * 0.32, width * 0.5, distance))
            * smoothstep(1.1, 2.6 + self.conditions.menace, position.distance(eye));
        let right = camera.right();
        if depth > 0.0 {
            if is_hail && depth < 8.0 {
                // Lumps of ice bounce.
                let progress = depth / 8.0;
                let height = 1.6 * progress * (1.0 - progress);
                let hop = Vec3::new(self.noise(i, 6) - 0.5, 0.0, self.noise(i, 7) - 0.5) * progress;
                let middle = Vec3::new(x, floor as f32 + 0.05 + height, z) + hop;
                add_lump(vertices, camera, middle, 0.04, fade);
                return;
            }
            // Rain that has just hit something bursts into beads, which hop up and outwards.
            let age = depth / speed as f32;
            if !is_snow && !is_hail && age < SPLASH_TIME {
                let base = Vec3::new(x, floor as f32 + 0.01, z);
                let beads = if distance < DETAILED { 5 } else { 2 };
                for bead in 0..beads {
                    let around = (bead as f32 + self.noise(i, 41 + bead)) * std::f32::consts::TAU / beads as f32;
                    let push = 0.4 + 0.5 * self.noise(i, 51 + bead);
                    let lift = (0.7 + 0.5 * self.noise(i, 61 + bead)) * (0.7 + 0.6 * bulk);
                    let height = (lift - 0.5 * lift / (SPLASH_TIME * 0.5) * age) * age;
                    let hop = Vec3::new(around.cos() * push * age, height.max(0.0), around.sin() * push * age);
                    let radius = (0.007 + 0.009 * bulk) * (1.0 - 0.4 * age / SPLASH_TIME);
                    let alpha = 0.8 * (1.0 - smoothstep(0.7, 1.0, age / SPLASH_TIME)) * fade;
                    add_water(vertices, camera, base + hop, Vec3::Y, radius, radius, alpha);
                }
            }
        } else if is_hail {
            add_lump(vertices, camera, position, 0.045, fade);
        } else if is_snow {
            let size = 0.025 + 0.03 * self.noise(i, 4);
            let up = right.cross(camera.forward()) * size;
            let side = right * size;
            add_quad(
                vertices,
                [
                    position - side - up,
                    position + side - up,
                    position + side + up,
                    position - side + up,
                ],
                0.9 * fade,
                0.0,
            );
        } else {
            let sideways = self.conditions.wind * CARRIED as f32;
            let movement = Vec3::new(sideways.x, -speed as f32, sideways.y);
            let radius = SMALL_DROP + (BIG_DROP - SMALL_DROP) * bulk;
            // Big drops wobble as they fall. They're wider than they're tall, but moving that
            // fast smears them out.
            let time = (self.clock % 1000.0) as f32;
            let wobble = 1.0 + 0.16 * bulk * (time * 34.0 + i as f32).sin();
            let half_length = radius / wobble + movement.length() * BLUR * 0.5;
            let up = -movement.normalize();
            add_water(vertices, camera, position, up, radius * wobble, half_length, 0.8 * fade);
        }
    }
    fn add_bolt(&self, camera: &Camera, vertices: &mut Vec<ParticleVertex>) {
        let Some(bolt) = self.bolt.as_ref().filter(|bolt| bolt.age < BOLT_TIME) else {
            return;
        };
        let right = camera.right();
        let mut line = |from: Vec3, to: Vec3, width: f32| {
            let side = right * width;
            add_quad(vertices, [from - side, from + side, to + side, to - side], 1.0, 1.0);
        };
        const SEGMENTS: i32 = 16;
        let point = |i: i32| {
            let t = i as f32 / SEGMENTS as f32;
            let jitter = Vec3::new(
                self.noise(bolt.shape, 100 + i) - 0.5,
                0.0,
                self.noise(bolt.shape, 200 + i) - 0.5,
            );
            // Ends exactly at its target.
            let height = BOLT_TOP + (bolt.target.y - BOLT_TOP) * t;
            bolt.target.with_y(height) + jitter * 22.0 * (1.0 - t).sqrt()
        };
        for i in 0..SEGMENTS {
            line(point(i), point(i + 1), 0.45);
            if self.noise(bolt.shape, 300 + i) < 0.3 {
                let tip = Vec3::new(
                    self.noise(bolt.shape, 400 + i) - 0.5,
                    -0.6,
                    self.noise(bolt.shape, 500 + i) - 0.5,
                );
                line(point(i), point(i) + tip * 34.0, 0.18);
            }
        }
    }
}

impl Outlook {
    /// Lets a tropical storm take over, as far as it's felt here.
    fn add(&mut self, storm: &Cyclone, spot: Vec2, clock: f64, usual: f32) {
        let felt = storm.felt(spot, clock);
        if felt.share <= 0.0 {
            return;
        }
        let keep = 1.0 - felt.share;
        // The eye clears up whatever else there was.
        self.clouds = (self.clouds * keep).max(felt.clouds);
        self.falling = (self.falling * keep).max(felt.rain);
        self.thunder = (self.thunder * keep).max(0.8 * felt.share);
        self.wind = self.wind * keep + felt.wind;
        self.pressure -= felt.pressure_drop;
        self.dustiness *= keep;
        self.spin *= keep;
        self.swing *= keep;
        // It brings the air of the tropics along.
        self.warmth = self.warmth * keep + (22.0 - usual).clamp(0.0, 8.0) * felt.share;
        let damp = saturation(usual + self.warmth) * 0.93;
        self.vapour = self.vapour * keep + damp * felt.share;
        let core = storm.strength * smoothstep(0.35, 0.8, felt.share);
        if core > self.cyclone {
            (self.cyclone, self.is_eye) = (core, felt.is_eye);
            self.power = storm.strength;
        }
    }
}

fn cyclone_name(strength: f32) -> &'static str {
    if strength > HURRICANE { "HURRICANE" } else { "TROPICAL STORM" }
}

/// What to call weather that's worth knowing about from far away, if it is.
fn strong_name(outlook: &Outlook, usual: f32) -> Option<&'static str> {
    let temperature = usual + outlook.warmth + outlook.swing;
    let wind = outlook.wind.length();
    match () {
        // The reader shows these by themselves.
        _ if outlook.cyclone > 0.1 => None,
        _ if outlook.dustiness * smoothstep(9.0, 16.0, wind) > 0.35 => Some("SANDSTORM"),
        _ if outlook.falling > 0.5 && temperature < 0.5 && wind > 8.5 => Some("BLIZZARD"),
        _ if outlook.falling > 0.65 && temperature > 1.5 && outlook.thunder > 0.4 => {
            Some("THUNDERSTORM")
        }
        _ if outlook.warmth > POCKET && temperature > 30.0 => Some("HEAT WAVE"),
        _ if outlook.warmth < -POCKET && temperature < -2.0 => Some("COLD SNAP"),
        _ => None,
    }
}

/// Where to look for bursts of hail.
fn burst_at(clock: f64) -> Vec2 {
    Vec2::new((clock % 10_000.0) as f32 * 0.06, 9.5)
}

/// What people would call this weather.
fn name_of(now: &Conditions, outlook: &Outlook, temperature: f32) -> &'static str {
    let snowfall = now.precipitation * now.snow_share;
    let rainfall = now.precipitation - snowfall;
    let wind = now.wind.length();
    match () {
        _ if outlook.cyclone > 0.2 && outlook.is_eye => "EYE OF THE STORM",
        _ if outlook.cyclone > 0.2 => cyclone_name(outlook.power),
        _ if now.dust > 0.35 => "SANDSTORM",
        _ if now.precipitation > 0.06 => match () {
            _ if now.snow_share > 0.7 && wind > 8.5 && snowfall > 0.4 => "BLIZZARD",
            _ if now.snow_share > 0.7 => "SNOW",
            _ if now.snow_share > 0.2 => "SLEET",
            _ if now.hail > 0.12 => "HAILSTORM",
            _ if now.thunder > 0.4 && rainfall > 0.6 => "THUNDERSTORM",
            _ if rainfall > 0.65 => "DOWNPOUR",
            _ if rainfall > 0.25 => "RAIN",
            _ => "DRIZZLE",
        },
        _ if now.fog > 0.45 => "FOG",
        _ if now.fog > 0.1 => "MIST",
        _ if outlook.warmth > POCKET && temperature > 30.0 => "HEAT WAVE",
        _ if outlook.warmth < -POCKET && temperature < -2.0 => "COLD SNAP",
        _ if outlook.warmth > POCKET => "WARM POCKET",
        _ if outlook.warmth < -POCKET => "COLD POCKET",
        _ if temperature > 24.0 && dew_point(now.vapour) > 20.0 => "MUGGY",
        _ if now.cloudiness > 0.75 => "OVERCAST",
        _ if now.cloudiness > 0.3 => "CLOUDY",
        _ => "CLEAR",
    }
}

/// Why the weather is the way it is, in one line.
fn cause_of(now: &Conditions, outlook: &Outlook) -> &'static str {
    match now.name {
        "EYE OF THE STORM" => "AIR SINKS IN THE MIDDLE AND DRIES OUT",
        "HURRICANE" | "TROPICAL STORM" => "VAPOUR FROM WARM SEA FEEDS THE STORM",
        "SANDSTORM" => outlook.driven_by,
        "FOG" | "MIST" if outlook.warmth > 2.5 => "WARM DAMP AIR DRIFTED OVER COOLER GROUND",
        "FOG" | "MIST" => "DAMP AIR COOLED DOWN TO ITS DEW POINT",
        "HEAT WAVE" | "WARM POCKET" | "COLD SNAP" | "COLD POCKET" => outlook.warmed_by,
        "MUGGY" => "WARM AIR HOLDS A LOT OF VAPOUR",
        "CLEAR" if outlook.is_high => "HIGH PRESSURE - AIR SINKS AND CLOUDS DRY UP",
        "CLEAR" => "THE AIR IS TOO DRY OR TOO STILL FOR CLOUDS",
        _ => outlook.lifted_by,
    }
}

/// Shifts a value by whole periods until it's within half a period of zero.
fn wrap(value: f32, period: f32) -> f32 {
    (value + period * 0.5).rem_euclid(period) - period * 0.5
}

fn add_quad(vertices: &mut Vec<ParticleVertex>, corners: [Vec3; 4], alpha: f32, glow: f32) {
    let color = Vec3::ONE.lerp(LIGHTNING, glow);
    vertices.extend([0, 1, 2, 0, 2, 3].map(|i| ParticleVertex {
        position: corners[i],
        alpha,
        color,
        glow,
        offset: Vec2::ZERO,
    }));
}

/// Adds a drop of water that's `half_length` long to either side along `up`.
pub fn add_water(
    vertices: &mut Vec<ParticleVertex>,
    camera: &Camera,
    position: Vec3,
    up: Vec3,
    radius: f32,
    half_length: f32,
    alpha: f32,
) {
    // The same way round as in particles.wgsl.
    let side = up.cross(camera.position - position).normalize_or(camera.right()) * radius;
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    vertices.extend([0, 1, 2, 0, 2, 3].map(|i| {
        let (x, y) = corners[i];
        ParticleVertex {
            position: position + side * x + up * half_length * y,
            alpha,
            color: up,
            glow: WATER,
            offset: Vec2::new(x, y),
        }
    }));
}

/// Adds a flat piece of something that tumbles through the air.
pub fn add_scrap(
    vertices: &mut Vec<ParticleVertex>,
    middle: Vec3,
    along: Vec3,
    across: Vec3,
    color: Vec3,
    alpha: f32,
) {
    let first = vertices.len();
    let corners = [
        middle - along - across,
        middle + along - across,
        middle + along + across,
        middle - along + across,
    ];
    add_quad(vertices, corners, alpha, 0.0);
    for vertex in &mut vertices[first..] {
        vertex.color = color;
    }
}

/// Adds a hailstone.
fn add_lump(vertices: &mut Vec<ParticleVertex>, camera: &Camera, middle: Vec3, size: f32, alpha: f32) {
    let side = camera.right() * size;
    let up = camera.right().cross(camera.forward()) * size;
    let corners = [middle - side - up, middle + side - up, middle + side + up, middle - side + up];
    add_quad(vertices, corners, alpha, 0.0);
}

/// Adds a soft, round spot that always faces the camera.
pub fn add_puff(
    vertices: &mut Vec<ParticleVertex>,
    camera: &Camera,
    position: Vec3,
    size: f32,
    color: Vec3,
    alpha: f32,
    glow: f32,
) {
    let (right, up) = (camera.right(), camera.right().cross(camera.forward()));
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    vertices.extend([0, 1, 2, 0, 2, 3].map(|i| {
        let (x, y) = corners[i];
        ParticleVertex {
            position: position + (right * x + up * y) * size,
            alpha,
            color,
            glow,
            offset: Vec2::new(x, y),
        }
    }));
}

/// The same for something that moves so fast that it's stretched along its path.
pub fn add_streak(
    vertices: &mut Vec<ParticleVertex>,
    camera: &Camera,
    position: Vec3,
    along: Vec3,
    size: f32,
    color: Vec3,
    alpha: f32,
) {
    let length = along.length().max(0.001);
    let forward = along / length;
    let across = forward.cross(position - camera.position).normalize_or(camera.right()) * size;
    let ahead = forward * (size + length);
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    vertices.extend([0, 1, 2, 0, 2, 3].map(|i| {
        let (x, y) = corners[i];
        ParticleVertex {
            position: position + across * x + ahead * y,
            alpha,
            color,
            glow: 1.0,
            offset: Vec2::new(x, y),
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Usual temperatures and humidities of a few climates.
    const DESERT: (f32, f32) = (25.0, 0.3);
    const GRASSLAND: (f32, f32) = (12.0, 0.75);
    const RAINFOREST: (f32, f32) = (26.0, 1.3);

    /// The weather of many days somewhere, every 20 seconds.
    fn days(place: (f32, f32)) -> Vec<Outlook> {
        let mut storms = Storms::new(crate::SEED);
        (0..6000)
            .map(|i| {
                storms.clock = i as f64 * 20.0;
                let time_of_day = (i as f32 * 20.0 / 1200.0).fract();
                let place = Place { usual: place.0, damp: place.1, upwind: place.1, ..Default::default() };
                storms.outlook(Vec3::ZERO, &place, time_of_day)
            })
            .collect()
    }

    fn share(days: &[Outlook], is_so: impl Fn(&Outlook) -> bool) -> f32 {
        days.iter().filter(|day| is_so(day)).count() as f32 / days.len() as f32
    }

    #[test]
    fn techniques_stir_up_the_air_or_hold_it_still() {
        let world = World::new(crate::SEED);
        let spot = world.start();
        let bend = Bend { middle: spot, radius: 45.0, holds: false, damp: 0.45, pressure: -16.0 };
        let (mut clouds, mut rain, mut sinks) = ([0.0; 2], [0.0; 2], 0.0);
        for day in 0..12 {
            let mut pressures = [0.0; 2];
            for (i, bends) in [vec![], vec![bend]].into_iter().enumerate() {
                let mut storms = Storms::new(crate::SEED);
                storms.set_clock(day as f64 * 700.0);
                storms.set_bends(bends);
                for _ in 0..600 {
                    storms.update(&world, spot, 0.5, 0.1);
                }
                let now = storms.conditions();
                clouds[i] += now.cloudiness / 12.0;
                rain[i] += now.precipitation / 12.0;
                pressures[i] = now.pressure;
            }
            sinks += (pressures[0] - pressures[1]) / 12.0;
        }
        println!("clouds {clouds:?}, rain {rain:?}, {sinks} hectopascals lower");
        assert!(clouds[1] > clouds[0] + 0.2 && rain[1] > rain[0] + 0.1 && (sinks - 16.0).abs() < 2.0);
        // It's only like that in one spot.
        let mut storms = Storms::new(crate::SEED);
        storms.set_bends(vec![bend]);
        assert_eq!(storms.nudge(spot + Vec3::X * 50.0), (0.0, 0.0));

        // Nothing changes while the weather is held, however long that takes, and then it goes on.
        storms.set_bends(Vec::new());
        storms.set_forecast(Forecast::Clear);
        for _ in 0..600 {
            storms.update(&world, spot, 0.5, 0.1);
        }
        let look = |storms: &Storms| {
            let now = storms.conditions();
            (now.cloudiness, now.precipitation, now.pressure, now.vapour, now.wind)
        };
        let before = look(&storms);
        storms.set_bends(vec![Bend { holds: true, damp: 0.0, pressure: 0.0, ..bend }]);
        storms.set_forecast(Forecast::Storm);
        for _ in 0..600 {
            storms.update(&world, spot, 0.5, 0.1);
        }
        assert_eq!(look(&storms), before);
        assert!(storms.take_strike().is_none());
        storms.set_bends(Vec::new());
        for _ in 0..600 {
            storms.update(&world, spot, 0.5, 0.1);
        }
        assert!(storms.conditions().precipitation > 0.5);
    }

    #[test]
    fn storms_come_with_low_pressure_and_wind() {
        let days = days(GRASSLAND);
        let (wet, dry): (Vec<_>, Vec<_>) = days.iter().partition(|day| day.falling > 0.3);
        let average = |days: &[&Outlook]| {
            days.iter().map(|day| day.pressure).sum::<f32>() / days.len() as f32
        };
        let speed = days.iter().map(|day| day.wind.length()).sum::<f32>() / days.len() as f32;
        println!("pressure {:.0} in rain and {:.0} otherwise, wind {speed:.1}", average(&wet), average(&dry));
        assert!(days.iter().all(|day| (950.0..1070.0).contains(&day.pressure)));
        assert!(average(&wet) < average(&dry) - 8.0);
        assert!((2.0..9.0).contains(&speed));
    }

    /// How well different sensors see rain coming.
    #[test]
    fn machines_can_predict_rain() {
        const STEP: f32 = 5.0;
        for (name, place) in [("grassland", GRASSLAND), ("rainforest", RAINFOREST)] {
            let mut storms = Storms::new(crate::SEED);
            let (mut tendency, mut before) = (0.0, None);
            let days: Vec<(f32, f32, f32, f32)> = (0..40_000)
                .map(|i| {
                    storms.clock = (i as f32 * STEP) as f64;
                    let time_of_day = (i as f32 * STEP / 1200.0).fract();
                    let place = Place { usual: place.0, damp: place.1, upwind: place.1, ..Default::default() };
                    let day = storms.outlook(Vec3::ZERO, &place, time_of_day);
                    let change = (day.pressure - before.unwrap_or(day.pressure)) / STEP * 60.0;
                    before = Some(day.pressure);
                    tendency = meters::follow_tendency(tendency, change, STEP);
                    let temperature = place.usual + day.warmth + day.swing;
                    let humidity = (day.vapour / saturation(temperature)).min(1.0) * 100.0;
                    (day.falling, day.pressure, tendency, humidity)
                })
                .collect();
            let mut speeds: Vec<f32> = days.iter().map(|day| day.2.abs()).collect();
            speeds.sort_by(f32::total_cmp);
            println!("{name}: changes {:.1} usually, {:.1} at times", speeds[speeds.len() / 2], speeds[speeds.len() * 9 / 10]);
            let rules: [(&str, fn(&(f32, f32, f32, f32)) -> bool); 6] = [
                ("falling 3", |day| day.2 < -3.0),
                ("falling 8", |day| day.2 < -8.0),
                ("falling 3 and below 1015", |day| day.2 < -3.0 && day.1 < 1015.0),
                ("falling 3 and below 1010", |day| day.2 < -3.0 && day.1 < 1010.0),
                ("falling 3 and above 80%", |day| day.2 < -3.0 && day.3 > 80.0),
                ("falling 3 and above 60%", |day| day.2 < -3.0 && day.3 > 60.0),
            ];
            let starts: Vec<usize> = (24..days.len())
                .filter(|&i| days[i].0 > 0.1 && days[i - 12..i].iter().all(|day| day.0 <= 0.1))
                .collect();
            for (rule, is_on) in rules {
                // On 20 seconds ahead of the first drops, and right about rain within 3 minutes.
                let seen = starts.iter().filter(|&&i| is_on(&days[i - 4])).count();
                let calls: Vec<usize> = (0..days.len() - 36).filter(|&i| days[i].0 <= 0.1 && is_on(&days[i])).collect();
                let right = calls.iter().filter(|&&i| days[i..i + 36].iter().any(|day| day.0 > 0.1)).count();
                let any = (0..days.len() - 36).filter(|&i| days[i].0 <= 0.1);
                let (mut dry, mut lucky) = (0, 0);
                for i in any {
                    dry += 1;
                    lucky += days[i..i + 36].iter().any(|day| day.0 > 0.1) as usize;
                }
                println!(
                    "{name}, {rule}: sees {seen} of {} coming, right {:.0}% of the time, against {:.0}% by chance",
                    starts.len(),
                    100.0 * right as f32 / calls.len().max(1) as f32,
                    100.0 * lucky as f32 / dry as f32,
                );
                let share = right as f32 / calls.len().max(1) as f32;
                assert!(share > lucky as f32 / dry as f32 + 0.08, "{rule} is no better than guessing");
                assert!(rule != "falling 3" || seen * 10 > starts.len() * 8);
            }
        }
    }

    #[test]
    fn climates_have_their_own_weather() {
        let climates = [DESERT, GRASSLAND, RAINFOREST].map(days);
        let kinds = [DESERT, GRASSLAND, RAINFOREST];
        let all: Vec<[f32; 6]> = climates
            .iter()
            .zip(kinds)
            .map(|(days, (usual, _))| {
                let fog = |day: &Outlook| {
                    let temperature = usual + day.warmth + day.swing;
                    moisture::fog(day.vapour, temperature, day.wind.length()) > 0.4
                };
                [
                    share(days, |day| day.falling > 0.1),
                    share(days, |day| day.falling > 0.6 && day.thunder > 0.4),
                    share(days, fog),
                    share(days, |day| day.dustiness > 0.5 && day.wind.length() > 13.0),
                    share(days, |day| day.warmth > POCKET),
                    share(days, |day| day.warmth < -POCKET),
                ]
            })
            .collect();
        for (name, [rain, thunder, fog, dust, warm, cold]) in
            ["desert", "grassland", "rainforest"].into_iter().zip(&all)
        {
            println!(
                "{name}: rain {rain:.3}, thunder {thunder:.3}, fog {fog:.3}, dust {dust:.3}, \
                 warm {warm:.3}, cold {cold:.3}"
            );
        }
        let [desert, grassland, rainforest] = [all[0], all[1], all[2]];
        assert!(desert[0] < 0.05 && grassland[0] > 0.03);
        assert!(grassland[0] > desert[0] && rainforest[0] > grassland[0]);
        assert!((0.1..0.55).contains(&rainforest[0]));
        assert!(rainforest[1] > 0.01 && rainforest[1] > desert[1]);
        assert!(grassland[2] > 0.002, "calm nights should bring fog");
        assert!(desert[2] < 0.01 && (0.005..0.3).contains(&rainforest[2]));
        assert!(desert[3] > 0.005 && rainforest[3] == 0.0);
        for climate in all {
            assert!((0.01..0.3).contains(&climate[4]) && (0.01..0.3).contains(&climate[5]));
        }
    }

    #[test]
    fn weather_follows_from_its_causes() {
        let mut storms = Storms::new(crate::SEED);
        let flat = Place { usual: 14.0, damp: 0.8, upwind: 0.8, ..Default::default() };
        let (mut spinning, mut from_south, mut from_north) = (0, 0.0, 0.0);
        let mut causes: HashMap<&str, u32> = HashMap::new();
        for i in 0..4000 {
            storms.clock = i as f64 * 31.0;
            let time_of_day = (i as f32 * 31.0 / 1200.0).fract();
            let wind = storms.natural_wind(Vec3::ZERO);
            let day = storms.outlook(Vec3::ZERO, &flat, time_of_day);
            // South is towards the equator here, and Y is negative for wind towards the north.
            if wind.y < -3.0 { from_south += day.warmth } else if wind.y > 3.0 { from_north += day.warmth }
            spinning += (day.spin > 0.5 && day.falling > 0.5) as u32;
            if day.falling > 0.2 {
                *causes.entry(day.lifted_by).or_default() += 1;
            }
            if wind.length() < 2.0 {
                continue;
            }
            // The same air, pushed up a slope, and coming down behind one.
            let along = wind.normalize() * 0.3;
            let up = storms.outlook(Vec3::ZERO, &Place { climb: along, ..flat }, 0.25);
            let down = storms.outlook(Vec3::ZERO, &Place { climb: -along, ..flat }, 0.25);
            assert!(up.falling >= down.falling && up.gap <= down.gap + 0.01);
            // And air that comes from the sea, or from a desert.
            let wet = storms.outlook(Vec3::ZERO, &Place { upwind: 1.3, ..flat }, 0.25);
            let dry = storms.outlook(Vec3::ZERO, &Place { upwind: 0.1, ..flat }, 0.25);
            assert!(wet.clouds >= dry.clouds && wet.vapour > dry.vapour);
        }
        println!("{causes:?}, spinning {spinning} times of 4000");
        assert!(from_south > 0.0 && from_north < 0.0);
        assert!(causes.len() >= 3 && (1..400).contains(&spinning));
        // By day the wind comes off the sea, and at night off the land.
        let coast = Place { shore: Vec2::X, ..flat };
        let wind = |time| storms.outlook(Vec3::ZERO, &coast, time).wind - storms.outlook(Vec3::ZERO, &flat, time).wind;
        assert!(wind(0.6).x > 0.0 && wind(0.15).x < 0.0);
    }

    #[test]
    fn strong_weather_is_found_from_afar() {
        let world = World::new(crate::SEED);
        let viewer = world.start();
        let mut storms = Storms::new(crate::SEED);
        let mut seen: HashMap<&str, u32> = HashMap::new();
        let clock = std::time::Instant::now();
        for hour in 0..150 {
            storms.clock = hour as f64 * 97.0;
            for _ in 0..180 {
                storms.scan(&world, viewer, 0.6);
            }
            for &(name, at) in storms.strong_weather() {
                *seen.entry(name).or_default() += 1;
                assert!(at.distance(Vec2::new(viewer.x, viewer.z)) < SCAN_CELL * SCAN_SIDE as f32);
            }
        }
        println!("{seen:?}, {:?} per frame", clock.elapsed() / 27000);
        assert!(seen.contains_key("THUNDERSTORM"));
        storms.set_forecast(Forecast::Clear);
        storms.scan(&world, viewer, 0.6);
        assert!(storms.strong_weather().is_empty());
    }

    #[test]
    fn hurricanes_look_menacing_except_in_the_eye() {
        let world = World::new(crate::SEED);
        let viewer = world.start();
        let mut storms = Storms::new(crate::SEED);
        storms.set_forecast(Forecast::Hurricane);
        let mut most = 0.0f32;
        for _ in 0..1200 {
            storms.update(&world, viewer, 0.5, 0.1);
            most = most.max(storms.conditions().menace);
        }
        let eye = storms.conditions();
        assert!(most > 0.9 && eye.menace < 0.1 && eye.storm_strength > 0.95, "{most} {}", eye.menace);
        storms.set_forecast(Forecast::Clear);
        for _ in 0..50 {
            storms.update(&world, viewer, 0.5, 0.1);
        }
        assert_eq!(storms.conditions().storm_strength, 0.0);
    }

    #[test]
    fn tropical_storms_are_calmer_than_hurricanes() {
        let world = World::new(crate::SEED);
        let viewer = world.start();
        let most = |forecast| {
            let mut storms = Storms::new(crate::SEED);
            storms.set_forecast(forecast);
            let (mut menace, mut wind) = (0.0f32, 0.0f32);
            for _ in 0..2400 {
                storms.update(&world, viewer, 0.5, 0.1);
                let now = storms.conditions();
                assert!(forecast == Forecast::Hurricane || now.name != "EYE OF THE STORM");
                (menace, wind) = (menace.max(now.menace), wind.max(now.wind.length()));
            }
            (menace, wind)
        };
        let (weak, strong) = (most(Forecast::TropicalStorm), most(Forecast::Hurricane));
        println!("tropical storm {weak:?}, hurricane {strong:?}");
        assert!(weak.0 < 0.25 && strong.0 > 0.9 && weak.1 < strong.1 * 0.8);
    }

    #[test]
    fn every_forecast_gives_what_it_promises() {
        let world = World::new(crate::SEED);
        let viewer = world.start();
        for forecast in Forecast::ALL.into_iter().skip(1) {
            let mut storms = Storms::new(crate::SEED);
            storms.set_forecast(forecast);
            let mut names = Vec::new();
            for _ in 0..3000 {
                storms.update(&world, viewer, 0.5, 0.1);
                let name = storms.conditions().name;
                if names.last() != Some(&name) {
                    names.push(name);
                }
            }
            println!("{}: {names:?}", forecast.name());
            let expected: &[&str] = match forecast {
                Forecast::Storm => &["THUNDERSTORM", "HAILSTORM"],
                Forecast::Hurricane => &["HURRICANE", "EYE OF THE STORM"],
                Forecast::Rain => &["RAIN"],
                _ => &[forecast.name()],
            };
            assert!(expected.iter().all(|name| names.contains(name)));
            assert_eq!(forecast.step(1).step(-1), forecast);
        }
    }
}