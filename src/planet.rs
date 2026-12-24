//! What becomes of the planet over millions of years. Plates drift, ice ages come and go, the
//! sun slowly gets brighter until the seas boil away, and in the end a new world begins.
//!
//! All of it follows from the age alone, so the same age always gives the same land.

use std::f64::consts::TAU;

use glam::Vec3;

use crate::{
    App, DAY_LENGTH, MESSAGE_TIME,
    chunk::Block,
    cosmos::{self, Address, Class, Nature},
    eruptions::{Chambers, Eruptions},
    geology::SEA_LEVEL,
    mobs::{Herds, Mobs},
    party::News,
    shots::Shots,
    spirits::{Power, Spirit},
    vehicles::{self, Parked, Vehicles},
    world::Changes,
};

/// How old a planet is when a world begins, and how old it gets, in millions of years. All ages
/// here are in millions of years.
const BIRTH: f64 = 4500.0;
const LIFETIME: f64 = 10_000.0;
/// The furthest anyone can go.
pub const OLDEST: f64 = 1_000_000.0;
/// The crust is still molten until this age, and it has rained enough to fill the seas by the
/// second one. Plants spread over the land from the third one on.
const CRUST: f64 = 150.0;
const SEAS: f64 = 500.0;
const PLANTS: f64 = 4000.0;
/// From now on: when the seas start to boil away, when they're gone, when the sun starts to
/// swell, and when it melts the ground.
const BOILS: f64 = 900.0;
const DRY: f64 = 1300.0;
const SWELLS: f64 = 3500.0;
const MELTS: f64 = 4900.0;
/// Time between two ice ages, and between two hothouse climates.
const ICE_CYCLE: f64 = 0.1;
const HOTHOUSE_CYCLE: f64 = 140.0;
/// How many degrees each of them makes, and how far the sea falls when ice sheets hold so much of
/// its water, in blocks.
const ICE_CHILL: f64 = 8.0;
const HOTHOUSE_WARMTH: f64 = 6.0;
const ICE_DROP: f64 = 9.0;
/// Depth of the seas below the usual level that boils away, in blocks.
const DEEPEST: f64 = 52.0;
/// Plants can't take it any hotter, in degrees.
const HOTTEST: f32 = 48.0;

/// The land only gets redrawn after at least this much time. Steps longer than the second one
/// would hit ice ages at random, so they always end between two.
const LEAST_STEP: f64 = 0.01;
const LONG_STEP: f64 = 0.05;
/// Seconds without harm after the ground has moved.
const SHIELDED: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Planet {
    age: f64,
    nature: Nature,
}

/// The long stretches of a planet's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chapter {
    Molten,
    Rains,
    Bare,
    Alive,
    Boiling,
    Dead,
    Swollen,
    Melting,
}

impl Chapter {
    fn news(self) -> &'static str {
        match self {
            Chapter::Molten => "A NEW WORLD IS BORN, STILL MOLTEN",
            Chapter::Rains => "THE FIRST RAINS FILL THE SEAS",
            Chapter::Bare => "BARE ROCK, WAITING FOR LIFE",
            Chapter::Alive => "LIFE SPREADS OVER THE LAND",
            Chapter::Boiling => "THE SEAS ARE BOILING AWAY",
            Chapter::Dead => "THE LAST SEA IS GONE",
            Chapter::Swollen => "THE SUN IS SWELLING UP",
            Chapter::Melting => "THE SUN MELTS THE GROUND",
        }
    }
}

fn smooth(low: f64, high: f64, value: f64) -> f64 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Planet {
    /// The planet a number of million years after its world began.
    #[cfg(test)]
    pub fn new(age: f64) -> Self {
        Self::default().at_age(age)
    }

    /// Any planet of a world, by the seed of that world.
    pub fn of(seed: u32, address: Address, age: f64) -> Self {
        let nature = if address.is_home() { None } else { cosmos::nature(seed, address) };
        Self { age: 0.0, nature: nature.unwrap_or_default() }.at_age(age)
    }

    /// The same planet at another age.
    pub fn at_age(self, age: f64) -> Self {
        Self { age: age.clamp(0.0, OLDEST), ..self }
    }

    pub fn nature(self) -> Nature {
        self.nature
    }

    pub fn age(self) -> f64 {
        self.age
    }

    /// How many worlds came before this one.
    pub fn round(self) -> u32 {
        ((self.age + BIRTH) / LIFETIME) as u32
    }

    /// Time since the birth of this world.
    fn years(self) -> f64 {
        (self.age + BIRTH) % LIFETIME
    }

    /// Time since the moment that corresponds to now, which is negative while a world is young.
    pub fn since(self) -> f64 {
        if self.round() == 0 { self.age } else { self.years() - BIRTH }
    }

    pub fn chapter(self) -> Chapter {
        let (years, since) = (self.years(), self.since());
        match () {
            _ if self.round() > 0 && years < CRUST => Chapter::Molten,
            _ if self.round() > 0 && years < SEAS => Chapter::Rains,
            _ if self.round() > 0 && years < PLANTS => Chapter::Bare,
            _ if since < BOILS => Chapter::Alive,
            _ if since < DRY => Chapter::Boiling,
            _ if since < SWELLS => Chapter::Dead,
            _ if since < MELTS => Chapter::Swollen,
            _ => Chapter::Melting,
        }
    }

    /// How far carbon dioxide from volcanoes has got ahead of the rock that takes it up again,
    /// from -1 to 1.
    fn hothouse(self) -> f64 {
        (self.since() / HOTHOUSE_CYCLE * TAU).sin()
    }

    /// How far the ice has spread, from 0 to 1. The planet's orbit wobbles, which only makes a
    /// difference while it isn't too warm anyway.
    fn ice(self) -> f64 {
        if self.chapter() != Chapter::Alive || self.since() > 500.0 {
            return 0.0;
        }
        let wobble = 0.5 - 0.5 * (self.since() / ICE_CYCLE * TAU).cos();
        wobble * (1.0 - smooth(0.0, 0.6, self.hothouse()))
    }

    /// How many degrees warmer it is than now.
    pub fn warming(self) -> f32 {
        let since = self.since();
        // Every star gets brighter as it ages, and a young planet is still hot inside.
        let trend = if since > 0.0 {
            (28.0 * (since / 1000.0).powi(2)).min(300.0)
        } else {
            35.0 * (since / BIRTH).powi(2)
        };
        let change = (trend + HOTHOUSE_WARMTH * self.hothouse() - ICE_CHILL * self.ice()) as f32;
        change + self.nature.warmth
    }

    /// Roughly the same for any time, compared to the present, and without ice ages.
    pub fn warming_at(self, since: f64) -> f32 {
        let trend = if since > 0.0 { (28.0 * (since / 1000.0).powi(2)).min(300.0) } else { 0.0 };
        (trend + HOTHOUSE_WARMTH * (since / HOTHOUSE_CYCLE * TAU).sin()) as f32 + self.nature.warmth
    }

    /// How far the land has come up out of the sea, in blocks. Really the sea goes down, as ice
    /// piles up on land, and comes up again as it melts and the water gets warmer.
    pub fn rise(self) -> f32 {
        let flood = 26.0 * (self.nature.water - 1.0).max(0.0);
        (ICE_DROP * self.ice() - 2.5 * self.hothouse()) as f32 - flood
    }

    /// How full the seas are, from 0 to 1.
    pub fn wetness(self) -> f32 {
        let filled = if self.round() == 0 { 1.0 } else { smooth(CRUST, SEAS, self.years()) };
        (filled * (1.0 - smooth(BOILS, DRY, self.since()))) as f32 * self.nature.water.min(1.0)
    }

    pub fn is_molten(self) -> bool {
        self.nature.class == Class::Molten || matches!(self.chapter(), Chapter::Molten | Chapter::Melting)
    }

    pub fn has_life(self) -> bool {
        self.nature.has_life && matches!(self.chapter(), Chapter::Alive | Chapter::Boiling)
    }

    /// Whether plants can grow somewhere, by its temperature.
    pub fn suits_plants(self, temperature: f32) -> bool {
        self.age == 0.0 && self.nature.address.is_home() || self.has_life() && temperature < HOTTEST
    }

    /// What fills the low ground, up to which height.
    pub fn sea(self) -> (Block, i32) {
        if self.is_molten() {
            return (Block::Lava, SEA_LEVEL - 4);
        }
        match self.wetness() {
            wetness if wetness <= 0.0 => (Block::Water, 0),
            wetness => (Block::Water, SEA_LEVEL - ((1.0 - wetness as f64) * DEEPEST) as i32),
        }
    }

    /// How far the sun has swollen into a red giant, from 0 to 1.
    pub fn star(self) -> f32 {
        smooth(SWELLS, LIFETIME - BIRTH - 200.0, self.since()) as f32
    }

    /// The most time that goes by in a second, and in one step. Life takes it slowly enough to
    /// watch the continents drift, and nobody wants to wait for as long while nothing lives.
    fn pace(self) -> (f64, f64) {
        if self.has_life() { (15.0, 25.0) } else { (110.0, 180.0) }
    }

    /// What it's like, in a few words.
    fn mood(self) -> &'static str {
        match self.chapter() {
            Chapter::Molten => "MOLTEN ROCK",
            Chapter::Rains => "ENDLESS RAIN",
            Chapter::Bare => "BARE ROCK AND SEA",
            Chapter::Alive if !self.nature.address.is_home() => self.nature.class.name(),
            Chapter::Alive if self.ice() > 0.5 => "AN ICE AGE",
            Chapter::Alive if self.since() > 550.0 => "A DRYING WORLD",
            Chapter::Alive if self.hothouse() > 0.5 => "A HOTHOUSE",
            Chapter::Alive if self.hothouse() < -0.5 => "A COLD WORLD",
            Chapter::Alive => "A MILD WORLD",
            Chapter::Boiling => "BOILING SEAS",
            Chapter::Dead => "A DEAD, DRY WORLD",
            Chapter::Swollen => "A SWOLLEN, RED SUN",
            Chapter::Melting => "THE END OF THE WORLD",
        }
    }

    pub fn describe(self) -> String {
        let span = |age: f64| match age {
            age if age >= 1000.0 => format!("{:.2} BILLION YEARS", age / 1000.0),
            age if age >= 1.0 => format!("{age:.0} MILLION YEARS"),
            age => format!("{:.0} THOUSAND YEARS", age * 1000.0),
        };
        if !self.nature.address.is_home() {
            let name = self.nature.name();
            return match self.age {
                0.0 => format!("{name} - {}", self.mood()),
                age => format!("{name}, {} FROM NOW - {}", span(age), self.mood()),
            };
        }
        match self.round() {
            0 if self.age == 0.0 => "THE PLANET IS AS IT ALWAYS WAS".to_string(),
            0 => format!("{} FROM NOW - {}", span(self.age), self.mood()),
            round => format!("WORLD {} - {} OLD - {}", round + 1, span(self.years()), self.mood()),
        }
    }
}

/// What someone built, and the planet and the age that it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct Era {
    pub address: Address,
    pub age: f64,
    pub herds: Herds,
    pub changes: Changes,
    /// Where they stood when they left.
    pub position: Vec3,
    pub vehicles: Vec<Parked>,
}

/// How old the planet is, and everything that was left behind at other times.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// The planet that the player is on.
    pub address: Address,
    pub age: f64,
    pub eras: Vec<Era>,
}

/// How the planet's time is going by for whoever watches.
pub struct Passage {
    /// Whether spirits make the planet older at all.
    pub evolves: bool,
    pub eras: Vec<Era>,
    /// Time that the land has yet to catch up with.
    behind: f64,
    /// Whether the land is only passing by, so nothing on it is worth keeping.
    is_passing: bool,
    /// Whether the ground below the player is still from before.
    was_old: bool,
    /// Where to stay until the land there is ready.
    pub hold: Option<Vec3>,
    shield: f32,
}

impl Passage {
    pub fn new(eras: Vec<Era>) -> Self {
        Self { evolves: true, eras, behind: 0.0, is_passing: false, was_old: false, hold: None, shield: 0.0 }
    }

    /// Whether nothing can hurt the player, because it's the ground that moves and not them.
    pub fn is_shielded(&self) -> bool {
        self.shield > 0.0
    }
}

impl App {
    /// Lets the planet grow older along with the days, as fast as the land can keep up.
    pub fn age_planet(&mut self, dt: f32) {
        // It lasts until the ground has been still for a while, however long that takes.
        if !self.passage.was_old && !self.world.is_settling() {
            self.passage.shield = (self.passage.shield - dt).max(0.0);
        }
        self.stay_on_land();
        let speed = match &self.spirit {
            Some(spirit) if self.passage.evolves && self.guest.is_none() && self.menu.is_none() => spirit.day_speed(),
            _ => {
                (self.passage.behind, self.passage.is_passing) = (0.0, false);
                return;
            }
        };
        let planet = self.world.planet();
        let (pace, most) = planet.pace();
        let gone = speed as f64 * dt as f64 / DAY_LENGTH as f64 / 365.25 / 1e6;
        self.passage.behind = (self.passage.behind + gone.min(pace * dt as f64)).min(most);
        let step = self.passage.behind;
        if step < LEAST_STEP || self.world.is_settling() {
            return;
        }
        self.passage.behind = 0.0;
        let mut age = planet.age() + step;
        if step > LONG_STEP {
            age = (age / ICE_CYCLE).round() * ICE_CYCLE;
        }
        // What was built at some other time stays there.
        let here = planet.nature().address;
        while self.passage.eras.iter().any(|era| era.age == age && era.address == here) {
            age += ICE_CYCLE;
        }
        self.turn_planet(age.min(OLDEST), true);
        let chapter = self.world.planet().chapter();
        if chapter != planet.chapter() {
            let news = chapter.news().to_string();
            self.shout(News::Tell(news.clone()));
            self.message = (news, MESSAGE_TIME);
        }
    }

    /// Changes the age of the planet. Whatever has been built is put away, and comes back along
    /// with its time. `is_step` is for ages that only pass by.
    pub fn turn_planet(&mut self, age: f64, is_step: bool) {
        self.move_to(self.world.planet().nature().address, age, is_step);
    }

    /// Goes to a planet at some age.
    fn move_to(&mut self, address: Address, age: f64, is_step: bool) {
        let (now, left) = (self.world.planet().age(), self.world.planet().nature().address);
        let is_trip = address != left;
        if self.ride.is_some() {
            self.get_out();
            (self.ride, self.view, self.player.seat) = (None, self.view_on_foot, None);
        }
        self.disasters.stop(&mut self.world);
        self.workings.clear();
        self.mats.clear();
        let changes = self.world.changes();
        let vehicles = self.vehicles.parked();
        let has_changed = changes.edits.values().any(|edits| !edits.is_empty())
            || changes.carvings.values().any(|carvings| !carvings.is_empty());
        if !self.passage.is_passing && (has_changed || !vehicles.is_empty() || is_trip) {
            let (herds, position) = (self.mobs.herds(), self.player.position());
            self.passage.eras.push(Era { address: left, age: now, herds, changes, position, vehicles });
        }
        self.passage.is_passing = is_step;
        let home = self.passage.eras.iter().position(|era| (era.address, era.age) == (address, age) && !is_step);
        let home = home.map(|i| self.passage.eras.remove(i));
        self.passage.hold = home.as_ref().map(|era| era.position);
        let (changes, vehicles, herds) =
            home.map_or_else(Default::default, |era| (era.changes, era.vehicles, era.herds));

        self.world.turn_to(address, age, changes);
        if is_trip && self.passage.hold.is_none() {
            self.passage.hold = Some(self.world.start() + Vec3::new(0.5, 0.1, 0.5));
        }
        self.vehicles = Vehicles::new(vehicles);
        self.mobs = Mobs::new(self.world.land_seed(), herds);
        self.eruptions = Eruptions::new(self.world.land_seed() ^ age.to_bits() as u32, Chambers::new());
        self.shots = Shots::default();
        self.digging = None;
        self.feel_new_land();
        self.shout(News::Land(address, age));
    }

    /// Whether the player is in a rocket, high enough to leave.
    pub fn is_in_space(&self) -> bool {
        let vehicle = self.ride.and_then(|(id, _)| self.vehicles.get(id));
        vehicle.is_some_and(|vehicle| {
            vehicle.kind == vehicles::Kind::Rocket && vehicle.position().y > vehicles::SPACE - 70.0
        })
    }

    /// Why nobody can travel to another planet right now, if so.
    pub fn travel_problem(&self) -> Option<&'static str> {
        match () {
            _ if self.guest.is_some() => Some("ONLY THE HOST CAN CHOOSE WHERE TO GO"),
            _ if self.is_dead() => Some("CLICK TO COME BACK TO LIFE FIRST"),
            _ if self.survivor.is_on && !self.is_in_space() => Some("FLY A ROCKET ABOVE THE CLOUDS TO TRAVEL"),
            _ => None,
        }
    }

    /// Goes to another planet, along with everyone here and the rocket, if there is one.
    pub fn travel(&mut self, address: Address) -> Result<String, String> {
        if let Some(problem) = self.travel_problem() {
            return Err(problem.to_string());
        }
        let nature = Planet::of(self.seed, address, 0.0).nature();
        if address == self.world.planet().nature().address {
            return Err("YOU'RE THERE ALREADY".to_string());
        }
        if nature.address != address || nature.class == Class::Giant {
            return Err("THERE'S NOTHING TO LAND ON".to_string());
        }
        let rocket = self.ride.filter(|_| self.is_in_space()).map(|(id, _)| id);
        let fuel = rocket.and_then(|id| self.vehicles.get(id)).map(|vehicle| vehicle.fuel);
        if let Some(id) = rocket {
            // It comes along, so it doesn't stay behind up in the air.
            self.vehicles.keep_riders(|_| false);
            self.vehicles.pack_up(id);
            let spot = self.player.position().floor().as_ivec3();
            let ground = self.world.surface(spot.x, spot.z).max(SEA_LEVEL) + 1;
            self.player.place(self.player.position().with_y(ground as f32 + 0.1));
        }
        // Back to how it was left, or as it is today.
        let age = self.passage.eras.iter().rev().find(|era| era.address == address).map_or(0.0, |era| era.age);
        self.move_to(address, age, false);
        if let (Some(fuel), Some(landing)) = (fuel, self.passage.hold) {
            let spot = (landing + Vec3::X * 4.0).floor().as_ivec3();
            let ground = self.world.surface(spot.x, spot.z).max(self.world.planet().sea().1) + 1;
            let position = Vec3::new(spot.x as f32 + 0.5, ground as f32 + 1.0, spot.z as f32 + 0.5);
            self.vehicles.leave_at(Parked { kind: vehicles::Kind::Rocket, position, yaw: 0.0, fuel });
        }
        let planet = self.world.planet();
        let air = if nature.is_airless() { " - NO AIR HERE" } else { "" };
        let news = format!("WELCOME TO {}{air}", if address.is_home() { "YOUR HOME PLANET".to_string() } else { planet.describe() });
        self.shout(News::Tell(news.clone()));
        self.message = (news.clone(), MESSAGE_TIME * 1.5);
        Ok(news)
    }

    /// Gets ready for the ground to change below the player.
    pub fn feel_new_land(&mut self) {
        (self.passage.was_old, self.passage.shield) = (true, SHIELDED);
    }

    /// Keeps the player on top of land that rises or sinks.
    fn stay_on_land(&mut self) {
        if !self.passage.was_old || self.ride.is_some() {
            return;
        }
        let place = self.passage.hold.unwrap_or(self.player.position());
        let spot = place.floor().as_ivec3();
        let landing = if self.world.is_old_land(spot) { None } else { self.world.landing(spot) };
        if self.passage.hold.is_some() {
            // Back exactly where they were, even if that's inside a house or a cave.
            self.player.place(place);
            self.passage.shield = SHIELDED;
        }
        let Some(height) = landing else {
            return;
        };
        if self.passage.hold.is_none() && (!self.player.is_flying || place.y < height) {
            self.player.place(place.with_y(height));
        }
        (self.passage.hold, self.passage.was_old) = (None, false);
    }

    /// What to say about time while a spirit is here.
    pub fn describe_passage(&self) -> Option<String> {
        let spirit = self.spirit.as_ref().filter(|spirit| !spirit.is_leaving())?;
        let planet = self.world.planet();
        if planet.age() == 0.0 && planet.nature().address.is_home() || spirit.gift() != Some(Power::Time) {
            return Some(Spirit::describe(spirit));
        }
        Some(format!("{} - {}", spirit.pace(), planet.describe()))
    }
}

/// Whether a world holds a block, for finding out if something came back.
#[cfg(test)]
fn holds(changes: &Changes, block: Block) -> bool {
    changes.edits.values().flat_map(std::collections::HashMap::values).any(|&other| other == block)
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, time::{Duration, Instant}};

    use glam::{IVec2, IVec3};
    use rayon::prelude::*;

    use super::*;
    use crate::{
        SEED,
        chunk::{HEIGHT, SIZE},
        new_save,
        save::{Save, Store, encode_block},
        spirits,
        terrain::{EDITION, Terrain},
    };

    const DT: f32 = 1.0 / 60.0;

    /// The share of dry land, and how many blocks of some kinds there are.
    fn census(age: f64) -> (f32, HashMap<u8, usize>) {
        let terrain = Terrain::new(SEED, EDITION).aged(age);
        let counts: Vec<(i32, HashMap<u8, usize>)> = (0..18 * 18)
            .into_par_iter()
            .map(|i| {
                let place = IVec2::new(i % 18 - 9, i / 18 - 9) * 11;
                let chunk = terrain.generate(place);
                let mut counts = HashMap::new();
                for i in 0..SIZE * SIZE * HEIGHT {
                    let pos = IVec3::new(i % SIZE, i / (SIZE * SIZE), i / SIZE % SIZE);
                    *counts.entry(encode_block(chunk.get(pos))[0]).or_default() += 1;
                }
                let middle = place * SIZE + SIZE / 2;
                ((terrain.surface(middle.x, middle.y) > SEA_LEVEL) as i32, counts)
            })
            .collect();
        let land = counts.iter().map(|(land, _)| land).sum::<i32>() as f32 / counts.len() as f32;
        let mut total: HashMap<u8, usize> = HashMap::new();
        for (block, count) in counts.into_iter().flat_map(|(_, counts)| counts) {
            *total.entry(block).or_default() += count;
        }
        (land, total)
    }

    #[test]
    fn a_planet_lives_dies_and_begins_again() {
        let mut chapters = Vec::new();
        for (age, chapter) in [
            (0.0, Chapter::Alive),
            (0.05, Chapter::Alive),
            (35.0, Chapter::Alive),
            (300.0, Chapter::Alive),
            (700.0, Chapter::Alive),
            (1150.0, Chapter::Boiling),
            (2000.0, Chapter::Dead),
            (4500.0, Chapter::Swollen),
            (5200.0, Chapter::Melting),
            (5550.0, Chapter::Molten),
            (5800.0, Chapter::Rains),
            (7000.0, Chapter::Bare),
            (9900.0, Chapter::Alive),
        ] {
            let planet = Planet::new(age);
            let (land, blocks) = census(age);
            let count = |block| blocks.get(&encode_block(block)[0]).copied().unwrap_or(0);
            let green = count(Block::Grass) + count(Block::ForestGrass) + count(Block::DryGrass);
            println!(
                "{age} ({chapter:?}): {}, {:+.1} degrees, {:.0}% land, {green} grass, {} trees, {} water, {} ice, {} lava",
                planet.describe(), planet.warming(), land * 100.0,
                count(Block::Wood), count(Block::Water), count(Block::Ice) + count(Block::Snow), count(Block::Lava),
            );
            assert_eq!(planet.chapter(), chapter);
            assert_eq!(planet.has_life(), matches!(chapter, Chapter::Alive | Chapter::Boiling));
            assert!((0.2..0.95).contains(&land), "all land or all sea");
            if chapter == Chapter::Alive {
                assert!(green > 1000 && count(Block::Wood) > 100 && count(Block::Water) > 10_000);
            } else if chapter != Chapter::Boiling {
                assert_eq!((green, count(Block::Wood), count(Block::Peat)), (0, 0, 0));
            }
            chapters.push((chapter, blocks));
        }
        let of = |i: usize, block| chapters[i].1.get(&encode_block(block)[0]).copied().unwrap_or(0);
        assert!(of(1, Block::Snow) > of(0, Block::Snow), "an ice age brings snow");
        assert!(of(6, Block::Water) + of(7, Block::Water) == 0, "the seas are gone");
        assert!(of(9, Block::Lava) > 10 * of(0, Block::Lava), "it's molten");
    }

    #[test]
    fn land_changes_little_by_little() {
        let heights = |age: f64| -> Vec<i32> {
            let terrain = Terrain::new(SEED, EDITION).aged(age);
            (0..40 * 40).into_par_iter().map(|i| terrain.surface((i % 40 - 20) * 50, (i / 40 - 20) * 50)).collect()
        };
        let apart = |a: &[i32], b: &[i32]| {
            a.iter().zip(b).map(|(a, b)| (a - b).abs() as f32).sum::<f32>() / a.len() as f32
        };
        let now = heights(0.0);
        assert_eq!(now, {
            let terrain = Terrain::new(SEED, EDITION);
            (0..40 * 40).map(|i| terrain.surface((i % 40 - 20) * 50, (i / 40 - 20) * 50)).collect::<Vec<_>>()
        });
        let (soon, later) = (heights(5.0), heights(300.0));
        println!("5 million years move the ground by {}, and 300 by {}", apart(&now, &soon), apart(&now, &later));
        assert!(apart(&now, &soon) > 0.2 && apart(&now, &soon) < 0.4 * apart(&now, &later));
        assert_eq!(later, heights(300.0));
    }

    #[test]
    fn old_land_has_no_seams() {
        for age in [0.0, 35.0, 120.0, 600.0] {
            let terrain = Terrain::new(SEED, EDITION).aged(age);
            let start = Terrain::new(SEED, EDITION).start();
            // Steps between neighbouring columns, by where they are in their chunk.
            let steps: Vec<[(f32, f32); 2]> = (0..600)
                .into_par_iter()
                .map(|z| {
                    let mut sums = [(0.0, 0.0); 2];
                    for x in 0..600 {
                        let spot = start + IVec2::new(x - 300, z - 300);
                        let step = (terrain.surface(spot.x, spot.y) - terrain.surface(spot.x - 1, spot.y)).abs();
                        let sum = &mut sums[(spot.x.rem_euclid(SIZE) == 0) as usize];
                        *sum = (sum.0 + step as f32, sum.1 + 1.0);
                    }
                    sums
                })
                .collect();
            let mean = |i: usize| {
                let (total, count) = steps.iter().fold((0.0, 0.0), |sum, row| (sum.0 + row[i].0, sum.1 + row[i].1));
                total / count
            };
            println!("{age}: steps of {} inside chunks and {} between them", mean(0), mean(1));
            assert!(mean(1) < 1.5 * mean(0) + 0.05);
        }
    }

    /// Runs the world until the land is all of one age.
    fn wait(app: &mut App) -> f32 {
        let clock = Instant::now();
        loop {
            let here = app.player.position();
            app.world.update(here, DT);
            app.age_planet(DT);
            if !app.world.is_settling() && app.world.is_loaded(IVec2::new(here.x as i32, here.z as i32).div_euclid(IVec2::splat(SIZE))) {
                return clock.elapsed().as_secs_f32();
            }
            assert!(clock.elapsed() < Duration::from_secs(120), "the land never settled");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn what_was_built_comes_back_with_its_time() {
        let mut save = new_save(SEED);
        save.survivor.is_on = true;
        let mut app = App::playing(Store::nowhere(), save);
        wait(&mut app);
        let start = app.player.position();
        let brick = start.floor().as_ivec3() + IVec3::new(2, 6, 0);
        assert!(app.world.place_at(brick, Block::Obsidian, |_| false));
        app.enter_line("/planet 240");
        println!("{}", app.chat.last());
        assert_eq!(app.world.planet().age(), 240.0);
        wait(&mut app);
        assert_ne!(app.world.block(brick), Some(Block::Obsidian));
        assert!(!holds(&app.world.changes(), Block::Obsidian));
        // On top of the new ground, and unharmed.
        let feet = app.player.position();
        let is_free = |up: i32| app.world.space(feet.floor().as_ivec3() + IVec3::Y * up).is_some_and(|(_, cells)| cells == 0);
        assert!(is_free(0) && is_free(1), "stuck at {feet}");
        app.hurt(50.0, "");
        assert_eq!(app.survivor.life.health, crate::life::FULL);

        // It's all still there after saving in between.
        let bytes = app.to_save().encode();
        let mut app = App::playing(Store::nowhere(), Save::decode(&bytes).unwrap());
        assert_eq!(app.world.planet().age(), 240.0);
        wait(&mut app);
        app.enter_line("/planet back");
        wait(&mut app);
        assert_eq!(app.world.planet().age(), 0.0);
        assert_eq!(app.world.block(brick), Some(Block::Obsidian));
        assert!(app.player.position().distance(start) < 0.5 && app.passage.eras.is_empty());
        app.enter_line("/planet back");
        assert!(app.chat.last().contains("ALWAYS"), "{}", app.chat.last());
    }

    #[test]
    fn a_trip_to_other_planets_and_back() {
        let mut save = new_save(SEED);
        save.survivor.is_on = true;
        let mut app = App::playing(Store::nowhere(), save);
        wait(&mut app);
        let start = app.player.position();
        let brick = start.floor().as_ivec3() + IVec3::new(2, 6, 0);
        assert!(app.world.place_at(brick, Block::Obsidian, |_| false));
        // In survival it takes a rocket.
        app.enter_line("/travel near");
        assert!(app.chat.last().contains("ROCKET"), "{}", app.chat.last());
        app.survivor.is_on = false;
        let mut seen = Vec::new();
        for _ in 0..3 {
            let clock = Instant::now();
            app.enter_line("/travel near");
            println!("{} - {:?}", app.chat.last(), clock.elapsed());
            let planet = app.world.planet();
            assert!(planet.has_life() && !planet.nature().address.is_home() && !seen.contains(&planet.nature().address));
            seen.push(planet.nature().address);
            wait(&mut app);
            let feet = app.player.position();
            let is_free = |up: i32| app.world.space(feet.floor().as_ivec3() + IVec3::Y * up).is_some_and(|(_, cells)| cells == 0);
            assert!(is_free(0) && is_free(1), "stuck at {feet}");
            assert_ne!(app.world.block(brick), Some(Block::Obsidian));
        }
        // All of that is still there after saving, and so is home.
        let bytes = app.to_save().encode();
        let mut app = App::playing(Store::nowhere(), Save::decode(&bytes).unwrap());
        assert_eq!(app.world.planet().nature().address, seen[2]);
        wait(&mut app);
        app.enter_line("/travel home");
        wait(&mut app);
        assert!(app.world.planet().nature().address.is_home());
        assert_eq!(app.world.block(brick), Some(Block::Obsidian));
        assert!(app.player.position().distance(start) < 0.5);
        assert_eq!(app.passage.eras.len(), 3);

        // With a rocket, it comes along.
        app.survivor.is_on = true;
        let up = Parked { kind: vehicles::Kind::Rocket, position: start.with_y(vehicles::SPACE), yaw: 0.0, fuel: 0.7 };
        app.vehicles.leave_at(up);
        let id = app.vehicles.aimed(start.with_y(vehicles::SPACE + 0.5) - Vec3::X * 4.0, Vec3::X, 9.0).unwrap();
        assert!(app.vehicles.enter_myself(id));
        app.ride = Some((id, 0));
        assert!(app.is_in_space());
        app.travel(seen[0]).unwrap();
        let parked = app.vehicles.parked();
        assert!(app.ride.is_none() && parked.len() == 1 && (parked[0].fuel - 0.7).abs() < 0.01);
        assert!(parked[0].position.distance(app.passage.hold.unwrap()) < 40.0);
    }

    #[test]
    fn every_class_of_planet_makes_land() {
        let mut classes = std::collections::HashMap::new();
        for galaxy in 0..cosmos::GALAXIES {
            for star in 0..cosmos::STARS {
                for nature in cosmos::star(SEED, galaxy, star).planets {
                    classes.entry(nature.class.name()).or_insert(nature);
                }
            }
        }
        for nature in classes.into_values().filter(|nature| nature.class != Class::Giant) {
            let clock = Instant::now();
            let terrain = Terrain::new(SEED, 1).on(nature.address, 0.0);
            let planet = terrain.planet();
            let start = terrain.start();
            let middle = start.div_euclid(IVec2::splat(SIZE));
            let mut counts: HashMap<u8, usize> = HashMap::new();
            for i in 0..36 {
                let chunk = terrain.generate(middle + IVec2::new(i % 6 - 3, i / 6 - 3) * 4);
                for i in 0..SIZE * SIZE * HEIGHT {
                    let pos = IVec3::new(i % SIZE, i / (SIZE * SIZE), i / SIZE % SIZE);
                    *counts.entry(encode_block(chunk.get(pos))[0]).or_default() += 1;
                }
            }
            let count = |block| counts.get(&encode_block(block)[0]).copied().unwrap_or(0);
            println!(
                "{} - {:?} - {} water, {} ice and snow, {} lava, {} wood, {} gravel, start {start}, took {:?}",
                planet.describe(), nature.facts(), count(Block::Water), count(Block::Ice) + count(Block::Snow),
                count(Block::Lava), count(Block::Wood), count(Block::Gravel), clock.elapsed(),
            );
            match nature.class {
                Class::Molten => assert!(count(Block::Lava) > 1000 && count(Block::Water) == 0),
                Class::Barren => assert!(count(Block::Water) + count(Block::Wood) == 0 && count(Block::Gravel) > 1000),
                Class::Frozen => assert!(count(Block::Ice) + count(Block::Snow) > 1000 && count(Block::Wood) == 0),
                Class::Ocean => assert!(count(Block::Water) > 10_000),
                _ => {}
            }
        }
    }

    #[test]
    fn a_spirit_without_a_limit_makes_the_planet_older() {
        let mut app = App::playing(Store::nowhere(), new_save(SEED));
        app.enter_line("/speedcap off");
        app.spirit = Some(Spirit::new(spirits::sample(), app.player.position()));
        // Up to the speed where it starts to show.
        for _ in 0..140 * 60 {
            app.pass_time(DT);
            app.update_spirit(DT);
        }
        assert_eq!(app.world.planet().age(), 0.0);
        let mut turns = Vec::new();
        for _ in 0..4 {
            for _ in 0..60 {
                app.pass_time(DT);
                app.age_planet(DT);
            }
            let (clock, here) = (Instant::now(), app.player.position());
            while app.world.is_settling() {
                app.world.update(here, DT);
                assert!(clock.elapsed() < Duration::from_secs(60), "the land never settled");
                std::thread::sleep(Duration::from_millis(2));
            }
            turns.push(clock.elapsed().as_secs_f32());
        }
        println!("{} - the land took {turns:?} seconds", app.describe_passage().unwrap());
        assert!(app.world.planet().age() > 20.0);
        app.enter_line("/planet off");
        let age = app.world.planet().age();
        for _ in 0..120 {
            app.age_planet(DT);
        }
        assert_eq!(app.world.planet().age(), age);
    }
}
