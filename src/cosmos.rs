//! Galaxies, their stars, and the planets around those. Everything follows from the seed of the
//! world, so the same planet is always the same one.

use std::f32::consts::TAU;

use glam::{IVec2, Vec2, Vec3, Vec4};

use crate::{noise::Noise, save::Reader, world::next_random};

pub const GALAXIES: u16 = 12;
/// Stars in each galaxy that can be visited.
pub const STARS: u16 = 48;
const MOST_PLANETS: usize = 7;
/// Where everyone starts.
const HOME: Address = Address { galaxy: 0, star: 0, orbit: 2 };

/// How cold and how hot planets get, in degrees compared to home.
const COLDEST: f32 = -90.0;
const HOTTEST: f32 = 320.0;
/// Rock melts above this, water boils off above the second one, and seas freeze over below the
/// third one.
const MELTS: f32 = 230.0;
const BOILS: f32 = 42.0;
const FREEZES: f32 = -32.0;

/// Which planet something is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Address {
    pub galaxy: u16,
    pub star: u16,
    pub orbit: u8,
}

impl Default for Address {
    fn default() -> Self {
        HOME
    }
}

impl Address {
    pub fn is_home(self) -> bool {
        self == HOME
    }

    pub fn put(self, bytes: &mut Vec<u8>) {
        bytes.extend(self.galaxy.to_le_bytes());
        bytes.extend(self.star.to_le_bytes());
        bytes.push(self.orbit);
    }

    pub fn read(reader: &mut Reader) -> Option<Self> {
        let (galaxy, star) = (u16::from_le_bytes(reader.take()?), u16::from_le_bytes(reader.take()?));
        let [orbit] = reader.take()?;
        let is_there = galaxy < GALAXIES && star < STARS && (orbit as usize) < MOST_PLANETS;
        is_there.then_some(Self { galaxy, star, orbit })
    }
}

/// Random numbers that are always the same for the same place.
pub struct Dice(u32);

impl Dice {
    pub fn new(seed: u32, a: i32, b: i32) -> Self {
        Self(Noise::new(seed).hash(IVec2::new(a, b)) | 1)
    }

    /// From 0 to 1.
    pub fn roll(&mut self) -> f32 {
        next_random(&mut self.0)
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.roll()
    }

    pub fn pick<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[((self.roll() * choices.len() as f32) as usize).min(choices.len() - 1)]
    }

    /// Makes up a name.
    pub fn name(&mut self, syllables: usize) -> String {
        const STARTS: [&str; 20] = [
            "B", "BR", "D", "DR", "F", "G", "H", "K", "KR", "L", "M", "N", "P", "R", "S", "SK", "T", "TH", "V", "Z",
        ];
        const VOWELS: [&str; 9] = ["A", "E", "I", "O", "U", "A", "O", "AE", "EI"];
        const ENDS: [&str; 10] = ["", "", "N", "R", "S", "L", "X", "TH", "M", "K"];
        let mut name = String::new();
        for _ in 0..syllables {
            name += self.pick(&STARTS);
            name += self.pick(&VOWELS);
        }
        name + self.pick(&ENDS)
    }
}

/// What kind of world a planet is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Mild,
    Ocean,
    Desert,
    Frozen,
    Barren,
    Molten,
    Giant,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Mild => "MILD WORLD",
            Class::Ocean => "OCEAN WORLD",
            Class::Desert => "DESERT WORLD",
            Class::Frozen => "FROZEN WORLD",
            Class::Barren => "BARREN ROCK",
            Class::Molten => "LAVA WORLD",
            Class::Giant => "GAS GIANT",
        }
    }
}

/// What a planet is like. Everything is compared to home, unless it says otherwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nature {
    pub address: Address,
    /// The seed of the world that it's part of, and the one for its own land.
    root: u32,
    pub seed: u32,
    pub class: Class,
    /// How many degrees warmer it is.
    pub warmth: f32,
    /// How much water there is. Above 1, it covers more of the land.
    pub water: f32,
    /// How thick the air is, or 0 if there's none.
    pub air: f32,
    pub gravity: f32,
    pub has_life: bool,
    /// Colour of the light of its star, how bright that is, and how large the star looks.
    pub sunlight: Vec3,
    pub brightness: f32,
    sun_size: f32,
    /// Colours of the air and of the leaves.
    sky: Vec3,
    pub leaves: Vec3,
    pub moons: u8,
}

impl Default for Nature {
    fn default() -> Self {
        Self {
            address: HOME,
            root: 0,
            seed: 0,
            class: Class::Mild,
            warmth: 0.0,
            water: 1.0,
            air: 1.0,
            gravity: 1.0,
            has_life: true,
            sunlight: Vec3::ONE,
            brightness: 1.0,
            sun_size: 1.0,
            sky: Vec3::ONE,
            leaves: Vec3::new(0.25, 0.6, 0.15),
            moons: 1,
        }
    }
}

impl Nature {
    pub fn is_airless(&self) -> bool {
        self.air < 0.1
    }

    /// Without air or fire to wipe them out, craters stay for good.
    pub fn is_cratered(&self) -> bool {
        self.is_airless() && self.class != Class::Molten
    }

    pub fn name(&self) -> String {
        planet_name(self.root, self.address)
    }

    pub fn scenery(&self) -> Scenery {
        if self.address.is_home() {
            return Scenery::default();
        }
        let galaxy = self.address.galaxy as f32 / GALAXIES as f32;
        Scenery {
            sunlight: self.sunlight.extend(self.sun_size),
            air: self.sky.extend(self.air.min(1.0)),
            leaves: self.leaves.extend(1.0),
            heavens: Vec4::new(galaxy, self.moons as f32, self.address.star as f32, if self.is_airless() || self.water <= 0.0 { 1.0 } else { 0.0 }),
        }
    }

    /// The essentials, for the star map.
    pub fn facts(&self) -> [String; 3] {
        let air = match self.air {
            air if air < 0.1 => "NO AIR",
            air if air < 0.7 => "THIN AIR",
            air if air < 1.35 => "GOOD AIR",
            _ => "THICK AIR",
        };
        let life = if self.has_life { "LIFE" } else { "NO LIFE" };
        [
            format!("{:.0} C ON AVERAGE - GRAVITY {:.1}", 14.0 + self.warmth, self.gravity),
            format!("{air} - WATER {:.0}%", self.water.min(1.0) * 100.0),
            format!("{life} - {} MOON{}", self.moons, if self.moons == 1 { "" } else { "S" }),
        ]
    }
}

/// How the sky and the plants look somewhere, for the graphics card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scenery {
    /// Colour of sunlight, and the size of the sun.
    pub sunlight: Vec4,
    /// Colour of the air, and how thick it is from 0 to 1.
    pub air: Vec4,
    /// Colour of leaves and grass, and 1 for planets other than home.
    pub leaves: Vec4,
    /// Which galaxy it is from 0 to 1, the number of moons, which star, and 1 if there's nothing to
    /// make clouds of.
    pub heavens: Vec4,
}

impl Default for Scenery {
    fn default() -> Self {
        Self { sunlight: Vec4::ONE, air: Vec4::ONE, leaves: Vec4::new(1.0, 1.0, 1.0, 0.0), heavens: Vec4::new(0.0, 1.0, 0.0, 0.0) }
    }
}

/// A star, with where it is in its galaxy, from -1 to 1.
pub struct Star {
    pub name: String,
    pub kind: &'static str,
    pub color: Vec3,
    pub place: Vec2,
    pub planets: Vec<Nature>,
}

struct Light {
    name: &'static str,
    /// Temperature of its surface, in kelvin.
    heat: f32,
    color: Vec3,
    share: f32,
}

const LIGHTS: [Light; 5] = [
    Light { name: "RED DWARF", heat: 3300.0, color: Vec3::new(1.15, 0.62, 0.4), share: 0.32 },
    Light { name: "ORANGE STAR", heat: 4600.0, color: Vec3::new(1.08, 0.84, 0.66), share: 0.26 },
    Light { name: "YELLOW STAR", heat: 5800.0, color: Vec3::new(1.0, 1.0, 1.0), share: 0.2 },
    Light { name: "WHITE STAR", heat: 7600.0, color: Vec3::new(0.92, 1.0, 1.14), share: 0.14 },
    Light { name: "BLUE GIANT", heat: 12_000.0, color: Vec3::new(0.78, 0.94, 1.35), share: 0.08 },
];

fn dice_of(seed: u32, galaxy: u16, star: u16) -> Dice {
    Dice::new(seed.wrapping_add(0x51AB_0C77), galaxy as i32, star as i32)
}

pub fn galaxy_name(seed: u32, galaxy: u16) -> String {
    if galaxy == 0 {
        return "HOME GALAXY".to_string();
    }
    let mut dice = Dice::new(seed.wrapping_add(0x7A1A), galaxy as i32, -1);
    format!("{} GALAXY", dice.name(3))
}

fn star_name(seed: u32, galaxy: u16, star: u16) -> String {
    if (galaxy, star) == (HOME.galaxy, HOME.star) {
        return "HOME STAR".to_string();
    }
    Dice::new(seed.wrapping_add(0x5D3), galaxy as i32, star as i32).name(2)
}

pub fn planet_name(seed: u32, address: Address) -> String {
    if address.is_home() {
        return "HOME".to_string();
    }
    format!("{} {}", star_name(seed, address.galaxy, address.star), address.orbit + 1)
}

/// How many arms a galaxy has, and how tightly they're wound.
pub fn arms(seed: u32, galaxy: u16) -> (u16, f32) {
    let mut dice = Dice::new(seed.wrapping_add(0xA2), galaxy as i32, 5);
    (2 + (dice.roll() * 3.99) as u16, dice.between(2.2, 5.0))
}

/// A point along the arms, with `share` from 0 in the middle to 1 at the edge.
pub fn along_arm(arm: f32, share: f32, twist: f32) -> Vec2 {
    let radius = 0.08 + 0.9 * share;
    Vec2::from_angle(arm * TAU + radius * twist) * radius
}

pub fn star(seed: u32, galaxy: u16, star: u16) -> Star {
    let mut dice = dice_of(seed, galaxy, star);
    let is_home = (galaxy, star) == (HOME.galaxy, HOME.star);
    let mut roll = dice.roll();
    let found = LIGHTS.iter().find(|light| {
        roll -= light.share;
        roll < 0.0
    });
    let light = if is_home { &LIGHTS[2] } else { found.unwrap_or(&LIGHTS[0]) };
    let (count, twist) = arms(seed, galaxy);
    let share = ((star as f32 + 0.6) / STARS as f32).sqrt();
    let share = if is_home { 0.62 } else { share };
    let jitter = Vec2::new(dice.roll() - 0.5, dice.roll() - 0.5) * 0.13;
    let place = along_arm((star % count) as f32 / count as f32, share, twist) + jitter;

    // Each planet gets a few times less light than the one before.
    let mut shine = dice.between(4.5, 16.0);
    let count = 3 + (dice.roll() * 4.99) as usize;
    let mut planets = Vec::new();
    for orbit in 0..count.clamp(3, MOST_PLANETS) {
        let address = Address { galaxy, star, orbit: orbit as u8 };
        let step = dice.between(1.9, 3.3);
        if address.is_home() {
            planets.push(Nature { root: seed, ..Nature::default() });
            shine = 1.0 / step;
            continue;
        }
        planets.push(planet(seed, address, light, shine, &mut dice));
        shine /= step;
    }
    Star { name: star_name(seed, galaxy, star), kind: light.name, color: light.color, place, planets }
}

fn planet(root: u32, address: Address, light: &Light, shine: f32, dice: &mut Dice) -> Nature {
    let rolls: [f32; 8] = std::array::from_fn(|_| dice.roll());
    let seed = Dice::new(
        root.wrapping_add(0x9_7531),
        (address.galaxy as i32) << 16 | address.star as i32,
        address.orbit as i32,
    )
    .0;
    // Far from the star it's cold enough for ice, and planets there gather much more.
    let is_giant = rolls[0] < if shine < 0.22 { 0.5 } else { 0.07 };
    let gravity = if is_giant { 1.6 + 1.2 * rolls[1] } else { 0.32 + 1.25 * rolls[1] };
    // Small planets can't hold on to their air, and those too close to the star get it blown off.
    let loses_air = gravity < 0.48 || shine > 7.0 || rolls[2] < 0.1;
    let air = if loses_air && !is_giant { 0.0 } else { 0.4 + 1.3 * rolls[3] };
    // How warm bare rock would get, and then what the air adds.
    let warmth = 278.6 * shine.powf(0.25) - 278.6 + if air > 0.0 { (air - 1.0) * 14.0 } else { -8.0 };
    let warmth = warmth.clamp(COLDEST, HOTTEST);
    let mut water = 1.3 * rolls[4];
    if warmth > BOILS || air < 0.1 {
        water = 0.0;
    }
    // Ice stays even without air, if it's cold enough.
    if warmth < FREEZES {
        water = 0.4 + 0.6 * rolls[4];
    }
    let class = match () {
        _ if is_giant => Class::Giant,
        _ if warmth > MELTS => Class::Molten,
        _ if warmth < FREEZES => Class::Frozen,
        _ if air < 0.1 => Class::Barren,
        _ if water < 0.14 => Class::Desert,
        _ if water > 1.0 => Class::Ocean,
        _ => Class::Mild,
    };
    let has_life = matches!(class, Class::Mild | Class::Ocean | Class::Desert)
        && (-26.0..32.0).contains(&warmth)
        && water > 0.05
        && rolls[5] < 0.85;
    // What the air is made of decides its colour.
    let sky = match (rolls[6] * 6.0) as u32 {
        0 => Vec3::new(1.25, 0.8, 0.5),
        1 => Vec3::new(0.95, 0.72, 1.3),
        2 => Vec3::new(0.55, 1.15, 1.0),
        3 => Vec3::new(1.25, 0.72, 0.85),
        4 => Vec3::new(0.8, 1.1, 0.6),
        _ => Vec3::new(0.6, 0.95, 1.5),
    };
    // Plants keep the colours of light that they need, and we see the rest. Under a dim red
    // star they need all of it, so they're nearly black.
    let leaves = match light.heat {
        heat if heat < 4000.0 => Vec3::new(0.2, 0.1, 0.26),
        heat if heat < 5000.0 => Vec3::new(0.62, 0.16, 0.12),
        heat if heat < 6500.0 => Vec3::new(0.3, 0.62, 0.16),
        heat if heat < 9000.0 => Vec3::new(0.8, 0.52, 0.1),
        _ => Vec3::new(0.14, 0.5, 0.62),
    };
    let other = Vec3::new(rolls[7], (rolls[7] * 3.7).fract(), (rolls[7] * 7.3).fract());
    Nature {
        address,
        root,
        seed,
        class,
        warmth,
        water,
        air,
        gravity,
        has_life,
        sunlight: light.color,
        brightness: shine.sqrt().clamp(0.3, 1.5),
        sun_size: ((5800.0 / light.heat).powi(2) * shine.sqrt()).clamp(0.35, 4.0),
        sky,
        leaves: leaves.lerp(other * 0.7, 0.3),
        moons: (dice.roll() * 3.99) as u8,
    }
}

/// What a planet is like, or nothing if there's none in that orbit.
pub fn nature(seed: u32, address: Address) -> Option<Nature> {
    star(seed, address.galaxy, address.star).planets.get(address.orbit as usize).copied()
}

/// Planets with life, nearest to some star first, within its galaxy.
pub fn living(seed: u32, from: Address) -> Vec<Nature> {
    let here = star(seed, from.galaxy, from.star).place;
    let mut stars: Vec<Star> = (0..STARS).map(|number| star(seed, from.galaxy, number)).collect();
    stars.sort_by(|a, b| a.place.distance(here).total_cmp(&b.place.distance(here)));
    stars.into_iter().flat_map(|star| star.planets).filter(|planet| planet.has_life).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn galaxies_are_full_of_different_planets() {
        let mut counts = std::collections::HashMap::new();
        let mut alive = 0;
        for galaxy in 0..GALAXIES {
            for number in 0..STARS {
                let star = star(crate::SEED, galaxy, number);
                assert!((3..=MOST_PLANETS).contains(&star.planets.len()) && star.place.length() < 1.2);
                for (orbit, planet) in star.planets.iter().enumerate() {
                    assert_eq!(planet.address, Address { galaxy, star: number, orbit: orbit as u8 });
                    assert_eq!(nature(crate::SEED, planet.address), Some(*planet));
                    assert!((COLDEST..=HOTTEST).contains(&planet.warmth));
                    *counts.entry(planet.class.name()).or_insert(0) += 1;
                    alive += planet.has_life as u32;
                }
            }
        }
        println!("{counts:?}, {alive} with life");
        assert!(counts.len() == 7 && counts.values().all(|&count| count > 20) && alive > 100);
        assert!(nature(crate::SEED, HOME).is_some_and(|home| home.name() == "HOME" && home.warmth == 0.0));
        for planet in living(crate::SEED, HOME).iter().take(5) {
            println!("{} - {} - {:?}", planet.name(), planet.class.name(), planet.facts());
        }
        let mut bytes = Vec::new();
        let address = Address { galaxy: 3, star: 40, orbit: 1 };
        address.put(&mut bytes);
        assert_eq!(Address::read(&mut Reader::new(&bytes)), Some(address));
        bytes[0] = 200;
        assert_eq!(Address::read(&mut Reader::new(&bytes)), None);
    }
}
