//! Day to day weather, which follows the local climate. Big masses of warm, cold, damp and dry
//! air drift over the land. Where the pressure is low the air rises and cools, and if there's
//! enough vapour in it, that makes clouds and rain. Warm and humid afternoons bring thunder.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, IVec2, Vec2, Vec3, Vec4};

use crate::{
    air,
    camera::Camera,
    climate::signed_latitude,
    cyclones::{self, Cyclone, EYE_WALL, HURRICANE, TURNING},
    geology::{SEA_LEVEL, smoothstep},
    moisture::{self, dew_point, saturation},
    noise::Noise,
    world::World,
};

/// Size of a weather front, in blocks, and the seconds it takes to pass over.
const FRONT_SIZE: f32 = 1400.0;
const FRONT_TIME: f32 = 260.0;

/// Size of a mass of warm or cold air, and of a patch of thunder clouds, in blocks.
const MASS_SIZE: f32 = 850.0;
const CELL_SIZE: f32 = 320.0;
/// How far such a mass can be from the usual temperature, in degrees.
const MASS_WARMTH: f32 = 20.0;
const MOST_WARMTH: f32 = 10.0;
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
const SCANS_PER_FRAME: i32 = 3;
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
/// Speeds in blocks per second.
const RAIN_SPEED: f64 = 24.0;
const SNOW_SPEED: f64 = 2.4;
/// How much of the wind's speed drops and flakes take on.
const CARRIED: f64 = 0.75;
/// Difference in pressure between an average place and the middle of a strong front.
const FRONT_DEPTH: f32 = 38.0;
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
    Hurricane,
}

impl Forecast {
    /// Their order is also the one they're picked in.
    pub const ALL: [Forecast; 11] = [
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
            Forecast::Hurricane => "HURRICANE",
        }
    }
}
/// The weather right now. Everything is from 0 to 1 unless it says otherwise.
#[derive(Clone, Copy, Default)]
pub struct Conditions {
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
    /// What to call it.
    pub name: &'static str,
    /// Pressure at sea level, in hectopascals.
    pub pressure: f32,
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
    /// Masses of warm and cold air, of damp and dry air, and patches of thunder clouds.
    masses: Noise,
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
}

impl Storms {
    pub fn new(seed: u32) -> Self {
        Self {
            fronts: Noise::new(seed.wrapping_add(60)),
            random: Noise::new(seed.wrapping_add(61)),
            masses: Noise::new(seed.wrapping_add(62)),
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
        }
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

    pub fn update(&mut self, world: &World, viewer: Vec3, time_of_day: f32, dt: f32) {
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

        let (usual, damp) = world.climate(viewer);
        let outlook = match self.forecast {
            Forecast::Natural => self.outlook(viewer, usual, damp, time_of_day),
            forecast => self.ordered(forecast, viewer, usual, time_of_day),
        };
        let temperature = usual + outlook.warmth + outlook.swing;
        self.update_wind(viewer, &outlook, dt);
        self.update_storm_view(viewer, dt);
        self.scan(world, viewer, time_of_day);

        let now = &mut self.conditions;
        let approach = |value: &mut f32, target: f32, rate: f32| {
            *value += (target - *value).clamp(-rate * dt, rate * dt);
        };
        approach(&mut now.cloudiness, outlook.clouds, 0.12);
        // Rain waits for the clouds to gather.
        let ready = smoothstep(0.35, 0.8, now.cloudiness);
        approach(&mut now.precipitation, outlook.falling * ready, 0.1);
        approach(&mut now.snow_share, 1.0 - smoothstep(-0.5, 2.5, temperature), 0.15);
        approach(&mut now.thunder, outlook.thunder, 0.1);

        let snowfall = now.precipitation * now.snow_share;
        let rainfall = now.precipitation - snowfall;
        // Snow comes with cold air: always some degrees of frost, and colder than usual.
        let frost = (-7.0 - usual).min(-6.0);
        let snowy = smoothstep(0.0, 0.35, snowfall);
        let with_frost = |warmth: f32| warmth + (frost.min(warmth) - warmth) * snowy - 3.0 * rainfall;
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
        approach(&mut now.fog, fog, 0.05);
        let ground = world.surface(viewer.x.floor() as i32, viewer.z.floor() as i32) as f32;
        let base = ground.max(crate::geology::SEA_LEVEL as f32) + 3.0;
        now.fog_base += (base - now.fog_base) * (1.0 - (-0.5 * dt).exp());
        let dust = outlook.dustiness * smoothstep(9.0, 16.0, wind) * (1.0 - now.wetness);
        approach(&mut now.dust, dust, 0.12);
        let heat = smoothstep(31.0, 42.0, temperature) * (1.0 - now.cloudiness);
        let is_day = smoothstep(0.24, 0.34, time_of_day) * (1.0 - smoothstep(0.7, 0.8, time_of_day));
        now.shimmer = heat * is_day;
        // Strong updraughts carry drops up to where they freeze, and it comes down in bursts.
        let burst = smoothstep(0.0, 0.25, self.masses.fractal(burst_at(self.clock), 2));
        let hail = burst * smoothstep(0.55, 0.9, rainfall) * now.thunder * smoothstep(5.0, 12.0, temperature);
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
        self.update_warnings(viewer, dt);
        self.update_lightning(world, viewer, rainfall, dt);
    }

    /// Where the weather goes when it takes its natural course. `usual` is the temperature on
    /// an average day, and `damp` tells how humid the climate is.
    fn outlook(&self, spot: Vec3, usual: f32, damp: f32, time_of_day: f32) -> Outlook {
        let front = self.front(spot);
        let flat = Vec2::new(spot.x, spot.z);
        let drift = (self.clock / FRONT_TIME as f64) as f32 * FRONT_SIZE * Vec2::new(1.0, 0.3);
        let place = (flat - drift) / MASS_SIZE;
        let warmth = self.masses.fractal(place, 2) * MASS_WARMTH;
        let warmth = warmth.clamp(-MOST_WARMTH, MOST_WARMTH);
        // Lows draw in damp air, and it stays humid for a while after rain.
        let share = moisture::usual_share(damp)
            + 0.4 * self.masses.fractal(place * 0.8 + 41.3, 2)
            + 0.25 * front.max(0.0)
            + 0.12 * self.conditions.wetness;
        let share = share.clamp(0.06, 1.0);
        let vapour = saturation(usual + warmth) * share;

        // The further the air is from its dew point, the higher it has to rise to make clouds.
        let dew = dew_point(vapour);
        let dryness = 0.028 * (usual + warmth - dew - 3.5).max(0.0);
        // Afternoon sun makes warm and humid air rise all by itself, in patches.
        let sunshine = moisture::daily_swing(time_of_day, 0.0, 0.0) / 7.5;
        let patch = self.masses.fractal((flat - drift * 0.8) / CELL_SIZE + 90.7, 2);
        let rising = smoothstep(13.0, 21.0, dew)
            * smoothstep(0.2, 0.9, sunshine)
            * smoothstep(0.05, 0.3, patch);
        let strength = front - dryness + 0.55 * rising;
        let thunder = rising.max(smoothstep(0.25, 0.5, front) * smoothstep(4.0, 15.0, dew));

        let is_dry = 1.0 - smoothstep(0.3, 0.5, damp);
        let is_thawed = smoothstep(2.0, 10.0, usual + warmth);
        let clouds = smoothstep(-0.12, 0.2, strength);
        let falling = smoothstep(0.1, 0.36, strength);
        let wind = self.natural_wind(spot);
        // Where rain dries up before it lands, the cold air that falls instead whips up dust.
        let squall = 5.0 * falling + 8.0 * is_dry * smoothstep(0.1, 0.35, front);
        let mut outlook = Outlook {
            clouds,
            falling,
            thunder,
            warmth,
            swing: moisture::daily_swing(time_of_day, share, clouds),
            vapour,
            pressure: self.natural_pressure(spot),
            wind: wind.normalize_or(Vec2::X) * (wind.length() + squall).min(air::STRONGEST),
            dustiness: is_dry * is_thawed,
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
            Forecast::Storm => (1.0, 1.0, 1.0, warm_to(12.0), 0.95, 974.0, 14.0, air::STRONGEST),
            Forecast::Snow => (0.9, 0.75, 0.0, cool_to(-5.0), 0.9, 995.0, 3.0, 8.0),
            Forecast::Fog => (0.1, 0.0, 0.0, 0.0, 1.3, 1022.0, 0.0, 1.5),
            Forecast::HeatWave => (0.0, 0.0, 0.0, warm_to(38.0).max(6.0), 0.35, 1028.0, 0.5, 3.0),
            Forecast::ColdSnap => (0.1, 0.0, 0.0, cool_to(-14.0).min(-8.0), 0.6, 1041.0, 1.0, 5.0),
            Forecast::Blizzard => (1.0, 1.0, 0.0, cool_to(-14.0), 0.9, 982.0, 15.0, air::STRONGEST),
            Forecast::Sandstorm => (0.15, 0.0, 0.0, warm_to(31.0), 0.12, 1001.0, 16.0, air::STRONGEST),
            Forecast::Hurricane => (0.6, 0.3, 0.3, warm_to(26.0), 0.95, 1000.0, 5.0, 12.0),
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
            ..Default::default()
        };
        if forecast == Forecast::Hurricane {
            let flat = Vec2::new(spot.x, spot.z);
            outlook.add(&self.ordered_storm(spot), flat, self.clock, usual);
        }
        outlook
    }

    /// The hurricane that was asked for. It passes right overhead every few minutes, eye and all.
    fn ordered_storm(&self, spot: Vec3) -> Cyclone {
        let passed = (self.clock / 240.0).fract() as f32 * 2.0 - 1.0;
        let center = Vec2::new(spot.x, spot.z) + Vec2::new(-passed * EYE_WALL * 5.0, 12.0);
        Cyclone::new(center, 1.0, signed_latitude(spot.z) < 0.0)
    }

    /// Every tropical storm that can be noticed from somewhere.
    pub fn cyclones_near(&self, viewer: Vec3) -> Vec<Cyclone> {
        match self.forecast {
            Forecast::Natural => self.cyclones.clone(),
            Forecast::Hurricane => vec![self.ordered_storm(viewer)],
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
            let ground = world.surface(at.x as i32, at.y as i32).max(SEA_LEVEL);
            let point = Vec3::new(at.x, ground as f32, at.y);
            let (usual, damp) = world.climate(point);
            let outlook = self.outlook(point, usual, damp, time_of_day);
            if let Some(name) = strong_name(&outlook, usual) {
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
                now.storm_strength += change.clamp(-0.25 * dt, 0.25 * dt);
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
        now.menace = now.storm_strength * smoothstep(0.5, 1.1, d) * (1.0 - smoothstep(4.0, 10.0, d));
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
        let charge = 0.1 + 0.9 * self.conditions.thunder;
        let chance_per_second = 0.16 * smoothstep(0.6, 0.95, rainfall) * charge;
        if !self.is_led && self.bolt.is_none() && self.roll() < chance_per_second * dt {
            let direction = Vec2::from_angle(self.roll() * std::f32::consts::TAU);
            let spot = Vec2::new(viewer.x, viewer.z) + direction * (50.0 + 200.0 * self.roll());
            let (x, z) = (spot.x.floor() as i32, spot.y.floor() as i32);
            let top = world.roof(x, z).unwrap_or_else(|| world.surface(x, z) + 1);
            let target = Vec3::new(spot.x, top as f32, spot.y);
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
        let count = (MAX_DROPS * self.conditions.precipitation * (1.0 + 0.7 * menace)) as i32;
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
        let start = Vec3::new(
            self.noise(i, 1) * BOX_WIDTH,
            self.noise(i, 2) * BOX_HEIGHT,
            self.noise(i, 3) * BOX_WIDTH,
        );
        // Every drop follows a fixed path that repeats, shifted to stay near the viewer.
        let speed = if is_snow { SNOW_SPEED } else { RAIN_SPEED };
        let fallen = (self.clock * speed).rem_euclid(BOX_HEIGHT as f64) as f32;
        let y = eye.y + wrap(start.y - fallen - eye.y, BOX_HEIGHT);
        let carried = (self.drift * CARRIED).rem_euclid(DVec2::splat(BOX_WIDTH as f64));
        let mut sideways = carried.as_vec2();
        if is_snow {
            let time = (self.clock % 1000.0) as f32;
            let phase = start.x * 7.0 + start.z;
            sideways +=
                Vec2::new((time * 0.9 + phase).sin(), (time * 0.7 + phase * 1.7).cos()) * 0.6;
        }
        let x = eye.x + wrap(start.x + sideways.x - eye.x, BOX_WIDTH);
        let z = eye.z + wrap(start.z + sideways.y - eye.z, BOX_WIDTH);
        let position = Vec3::new(x, y, z);

        let floor = self.floor_at(world, x, z);
        let depth = floor as f32 - y;

        // Fade out towards the sides of the box, and right in front of the eyes.
        let distance = Vec2::new(x - eye.x, z - eye.z).length();
        let fade = (1.0 - smoothstep(BOX_WIDTH * 0.32, BOX_WIDTH * 0.5, distance))
            * smoothstep(0.4, 1.6 + 3.0 * self.conditions.menace, position.distance(eye));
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
            // Rain that has just hit something splashes.
            if !is_snow && depth < 2.6 {
                let progress = depth / 2.6;
                let size = 0.03 + 0.09 * progress;
                let base = Vec3::new(x, floor as f32 + 0.01, z);
                let (side, up) = (right * size, Vec3::Y * size * 1.2);
                let alpha = 0.4 * (1.0 - progress) * fade;
                add_quad(vertices, [base - side, base + side, base + side + up, base - side + up], alpha, 0.0);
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
            let slant = self.conditions.wind * (CARRIED / RAIN_SPEED) as f32;
            // In a hurricane it comes in long, thick sheets.
            let menace = self.conditions.menace;
            let along = Vec3::new(-slant.x, 1.0, -slant.y) * (0.75 + 0.3 * menace);
            let side = along.cross(position - eye).normalize_or_zero() * (0.011 + 0.002 * menace);
            add_quad(
                vertices,
                [
                    position - side,
                    position + side,
                    position + side + along,
                    position - side + along,
                ],
                (0.3 + 0.12 * menace) * fade,
                0.0,
            );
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
        self.swing *= keep;
        // It brings the air of the tropics along.
        self.warmth = self.warmth * keep + (22.0 - usual).clamp(0.0, 8.0) * felt.share;
        let damp = saturation(usual + self.warmth) * 0.93;
        self.vapour = self.vapour * keep + damp * felt.share;
        let core = storm.strength * smoothstep(0.35, 0.8, felt.share);
        if core > self.cyclone {
            (self.cyclone, self.is_eye) = (core, felt.is_eye);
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
        _ if outlook.cyclone > 0.2 => cyclone_name(outlook.cyclone),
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
                storms.outlook(Vec3::ZERO, place.0, place.1, time_of_day)
            })
            .collect()
    }

    fn share(days: &[Outlook], is_so: impl Fn(&Outlook) -> bool) -> f32 {
        days.iter().filter(|day| is_so(day)).count() as f32 / days.len() as f32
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
        assert!(desert[2] < 0.01 && (0.005..0.3).contains(&rainforest[2]));
        assert!(desert[3] > 0.005 && rainforest[3] == 0.0);
        for climate in all {
            assert!((0.01..0.3).contains(&climate[4]) && (0.01..0.3).contains(&climate[5]));
        }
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
            for _ in 0..60 {
                storms.scan(&world, viewer, 0.6);
            }
            for &(name, at) in storms.strong_weather() {
                *seen.entry(name).or_default() += 1;
                assert!(at.distance(Vec2::new(viewer.x, viewer.z)) < SCAN_CELL * SCAN_SIDE as f32);
            }
        }
        println!("{seen:?}, {:?} per frame", clock.elapsed() / 9000);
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