//! Paints the block textures in code, so there are no image files to load.

use glam::{IVec2, Vec3};

use crate::{mods, noise::Noise};

/// Width and height of a texture, in pixels.
pub const RESOLUTION: u32 = 16;
/// The full-size image plus smaller copies for distant blocks: 16, 8, 4, 2 and 1 pixels.
pub const MIP_LEVELS: u32 = 5;

const DIRT: Vec3 = Vec3::new(0.32, 0.2, 0.11);
const GRASS: Vec3 = Vec3::new(0.2, 0.5, 0.12);
const FOREST_GRASS: Vec3 = Vec3::new(0.09, 0.32, 0.08);
const DRY_GRASS: Vec3 = Vec3::new(0.5, 0.42, 0.13);
const BARK: Vec3 = Vec3::new(0.2, 0.12, 0.06);
const CACTUS: Vec3 = Vec3::new(0.15, 0.42, 0.14);
const SKIN: Vec3 = Vec3::new(0.62, 0.36, 0.23);
const HAIR: Vec3 = Vec3::new(0.13, 0.06, 0.03);
const SHIRT: Vec3 = Vec3::new(0.62, 0.13, 0.07);
const TROUSERS: Vec3 = Vec3::new(0.07, 0.1, 0.2);
const LEATHER: Vec3 = Vec3::new(0.1, 0.055, 0.03);
/// The shaggy red coat of a highland cow.
const COW: Vec3 = Vec3::new(0.42, 0.15, 0.045);
const WOOL: Vec3 = Vec3::new(0.72, 0.66, 0.54);
const DARK_SKIN: Vec3 = Vec3::new(0.05, 0.043, 0.04);
const HEN: Vec3 = Vec3::new(0.36, 0.13, 0.05);
const BEE_YELLOW: Vec3 = Vec3::new(0.85, 0.46, 0.04);
const BEE_BLACK: Vec3 = Vec3::new(0.03, 0.024, 0.018);
/// The metal around explosives.
const CASING: Vec3 = Vec3::new(0.05, 0.24, 0.27);

/// Set on the number of anything that moves in the wind. Matches sway.wgsl.
pub const SWAYS: u16 = 256;
/// Set on the number of anything that glints. Matches blocks.wgsl.
pub const GLINTS: u16 = 512;

/// A picture on the graphics card, whether it was painted here or came from a mod. Holds its
/// number, along with `SWAYS` and `GLINTS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer(pub u16);

impl Layer {
    /// Most pictures there can be, which is also the least that every graphics card allows.
    const LIMIT: usize = 256;

    /// The picture at some place in the list from mods, or nothing if that's too many.
    pub fn from_mod(i: usize, flags: u16) -> Option<Self> {
        let number = Texture::ALL.len() + i;
        (number < Self::LIMIT).then_some(Self(number as u16 | flags))
    }

    pub fn number(self) -> u16 {
        self.0 & (Self::LIMIT as u16 - 1)
    }

    pub fn is(self, texture: Texture) -> bool {
        self.number() == texture as u16
    }
}

impl From<Texture> for Layer {
    fn from(texture: Texture) -> Self {
        let flags = match texture {
            Texture::OakLeaves | Texture::PineLeaves => SWAYS,
            Texture::CopperOre
            | Texture::GoldOre
            | Texture::DiamondOre
            | Texture::Snow
            | Texture::Ice
            | Texture::Obsidian
            | Texture::Crystal => GLINTS,
            _ => 0,
        };
        Self(texture as u16 | flags)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Texture {
    GrassTop,
    GrassSide,
    ForestTop,
    ForestSide,
    Dirt,
    Stone,
    Sand,
    Snow,
    Bark,
    WoodEnd,
    OakLeaves,
    PineLeaves,
    Cactus,
    CactusTop,
    Water,
    DryTop,
    DrySide,
    Sandstone,
    Limestone,
    Granite,
    Basalt,
    CoalOre,
    IronOre,
    CopperOre,
    GoldOre,
    DiamondOre,
    PlayerFace,
    PlayerHead,
    PlayerHair,
    PlayerSkin,
    PlayerShirt,
    PlayerArm,
    PlayerLeg,
    Ice,
    Lava,
    Obsidian,
    Crystal,
    TntSide,
    TntEnd,
    Shale,
    Slate,
    Marble,
    Quartzite,
    Andesite,
    Salt,
    Clay,
    RedSoil,
    Peat,
    Gravel,
    BandedIron,
    Sulfur,
    CowHide,
    CowLeg,
    CowFace,
    CowMuzzle,
    Horn,
    Wool,
    SheepFace,
    SheepSkin,
    HenFeathers,
    HenHead,
    HenBeak,
    HenComb,
    FishSide,
    FishBack,
    FishFin,
    BeeSide,
    BeeTop,
    BeeFace,
    BeeTail,
    BeeWing,
    /// For blocks whose mod is missing.
    Unknown,
}

impl Texture {
    /// Every texture, in the same order as the layers on the graphics card.
    pub const ALL: [Texture; 72] = [
        Texture::GrassTop,
        Texture::GrassSide,
        Texture::ForestTop,
        Texture::ForestSide,
        Texture::Dirt,
        Texture::Stone,
        Texture::Sand,
        Texture::Snow,
        Texture::Bark,
        Texture::WoodEnd,
        Texture::OakLeaves,
        Texture::PineLeaves,
        Texture::Cactus,
        Texture::CactusTop,
        Texture::Water,
        Texture::DryTop,
        Texture::DrySide,
        Texture::Sandstone,
        Texture::Limestone,
        Texture::Granite,
        Texture::Basalt,
        Texture::CoalOre,
        Texture::IronOre,
        Texture::CopperOre,
        Texture::GoldOre,
        Texture::DiamondOre,
        Texture::PlayerFace,
        Texture::PlayerHead,
        Texture::PlayerHair,
        Texture::PlayerSkin,
        Texture::PlayerShirt,
        Texture::PlayerArm,
        Texture::PlayerLeg,
        Texture::Ice,
        Texture::Lava,
        Texture::Obsidian,
        Texture::Crystal,
        Texture::TntSide,
        Texture::TntEnd,
        Texture::Shale,
        Texture::Slate,
        Texture::Marble,
        Texture::Quartzite,
        Texture::Andesite,
        Texture::Salt,
        Texture::Clay,
        Texture::RedSoil,
        Texture::Peat,
        Texture::Gravel,
        Texture::BandedIron,
        Texture::Sulfur,
        Texture::CowHide,
        Texture::CowLeg,
        Texture::CowFace,
        Texture::CowMuzzle,
        Texture::Horn,
        Texture::Wool,
        Texture::SheepFace,
        Texture::SheepSkin,
        Texture::HenFeathers,
        Texture::HenHead,
        Texture::HenBeak,
        Texture::HenComb,
        Texture::FishSide,
        Texture::FishBack,
        Texture::FishFin,
        Texture::BeeSide,
        Texture::BeeTop,
        Texture::BeeFace,
        Texture::BeeTail,
        Texture::BeeWing,
        Texture::Unknown,
    ];

    /// Colour of one pixel, in linear light. `y` counts down from the top.
    fn pixel(self, x: i32, y: i32) -> Vec3 {
        let noise = Noise::new(self as u32 * 101);
        let random = |x, y| noise.hash(IVec2::new(x, y)) as f32 / u32::MAX as f32;
        let grain = random(x, y);
        // Varies the brightness by up to `amount` either way.
        let vary = |color: Vec3, value: f32, amount: f32| color * (1.0 + (value * 2.0 - 1.0) * amount);
        // Distance from the middle, in square rings.
        let ring = (x * 2 - 15).abs().max((y * 2 - 15).abs()) / 2;

        let grass_side = |grass: Vec3| {
            let blade_length = 3 + (random(x, 99) * 3.0) as i32;
            if y < blade_length {
                vary(grass, grain, 0.25)
            } else {
                vary(DIRT, grain, 0.3)
            }
        };
        let leaves = |color: Vec3| {
            if grain < 0.2 {
                color * 0.35
            } else {
                vary(color, grain, 0.45)
            }
        };

        // Nuggets set into rock, lit from the top left.
        let ore = |rock: Texture, color: Vec3| {
            let is_nugget = |x: i32, y: i32| {
                (0..6).any(|i| {
                    // Spread over a grid of three by two, each nudged at random.
                    let middle = IVec2::new(i % 3 * 5 + 2, i / 3 * 7 + 3)
                        + IVec2::new((random(i, 200) * 3.0) as i32, (random(i, 201) * 4.0) as i32);
                    (IVec2::new(x, y) - middle).length_squared() <= 1 + (random(i, 202) * 3.0) as i32
                })
            };
            if !is_nugget(x, y) {
                let shadow = if is_nugget(x - 1, y - 1) { 0.55 } else { 1.0 };
                rock.pixel(x, y) * shadow
            } else if !is_nugget(x - 1, y - 1) {
                vary(color * 1.5, grain, 0.1)
            } else {
                vary(color, grain, 0.25)
            }
        };

        match self {
            Texture::Ice => {
                // Pale cracks running across at a slant.
                let line = (x * 2 + y * 3 + (random(y / 5, 7) * 6.0) as i32) % 19;
                let color = Vec3::new(0.42, 0.66, 0.85);
                if line == 0 {
                    color * 1.4
                } else {
                    vary(color, grain, 0.06)
                }
            }
            Texture::Lava => {
                // Dark skin that has cracked open over bright melt.
                let plate = random(x / 4 + (y / 4) % 2 * 9, y / 4 + 40);
                let is_crack = (x + y / 4 * 2) % 5 == 0 || (y + x / 5) % 6 == 0;
                if is_crack || plate < 0.35 {
                    vary(Vec3::new(1.0, 0.55, 0.12), grain, 0.15)
                } else {
                    vary(Vec3::new(0.42, 0.1, 0.03), plate, 0.4)
                }
            }
            Texture::Crystal => {
                // Slanted facets, each catching the light differently.
                let facet = random((x + y / 2) / 4, (y - x / 3 + 16) / 6);
                let color = Vec3::new(0.3, 0.1, 0.72).lerp(Vec3::new(0.36, 0.38, 0.92), facet);
                let edge = if (x + y / 2) % 4 == 0 { 1.5 } else { 1.0 };
                vary(color * edge, grain, 0.08)
            }
            Texture::Obsidian => {
                let sheen = random((x + y) / 3, 11);
                let color = Vec3::new(0.022, 0.016, 0.034);
                if sheen > 0.78 {
                    color * 4.0
                } else {
                    vary(color, grain, 0.3)
                }
            }
            Texture::TntSide => {
                // A riveted metal casing with a burst on a diamond-shaped warning sign.
                let (across, down) = ((x * 2 - 15).abs(), (y * 2 - 15).abs());
                let is_burst = across.min(down) == 1 && across.max(down) <= 7
                    || across == down && across <= 5;
                match across + down {
                    ..=12 if is_burst => Vec3::splat(0.02),
                    ..=12 => vary(Vec3::new(0.9, 0.5, 0.05), grain, 0.08),
                    14 => Vec3::splat(0.02),
                    _ if ring == 7 => vary(CASING * 0.5, grain, 0.15),
                    _ if across == 11 && down == 11 => CASING * 2.2,
                    _ => vary(CASING, grain, 0.12),
                }
            }
            Texture::TntEnd => {
                // A round lid with an amber rim, and a copper cap in the middle.
                let (across, down) = ((x * 2 - 15).abs(), (y * 2 - 15).abs());
                match across * across + down * down {
                    ..=2 => Vec3::splat(0.02),
                    3..=18 => vary(Vec3::new(0.6, 0.24, 0.08), grain, 0.12),
                    19..=80 => vary(CASING * 0.6, grain, 0.12),
                    81..=130 => vary(Vec3::new(0.9, 0.5, 0.05), grain, 0.08),
                    _ if ring == 7 => vary(CASING * 0.5, grain, 0.15),
                    _ => vary(CASING, grain, 0.12),
                }
            }
            Texture::Shale => {
                // Mud in paper-thin sheets, some of which have split.
                let sheet = random(x / 6, y);
                let split = if sheet < 0.18 { 0.6 } else { 1.0 };
                vary(vary(Vec3::new(0.2, 0.19, 0.185), sheet, 0.2), grain, 0.08) * split
            }
            Texture::Slate => {
                // Squeezed until it splits at a slant.
                let sheet = random((x + y * 2) / 4, 5);
                let edge = if (x + y * 2) % 8 == 0 { 0.65 } else { 1.0 };
                vary(vary(Vec3::new(0.13, 0.15, 0.2), sheet, 0.2), grain, 0.07) * edge
            }
            Texture::Marble => {
                let wobble = (random(y / 3, 8) * 3.0) as i32;
                let shade = match (x + y + wobble) % 11 {
                    0 => 0.6,
                    1 => 0.82,
                    _ => 1.0,
                };
                vary(Vec3::new(0.78, 0.77, 0.75), grain, 0.05) * shade
            }
            Texture::Quartzite => {
                let patch = random(x / 3 + 20, y / 3);
                vary(vary(Vec3::new(0.62, 0.52, 0.47), patch, 0.1), grain, 0.12)
            }
            Texture::Andesite => {
                // Pale crystals that grew before the rest set.
                if grain > 0.88 {
                    Vec3::new(0.42, 0.42, 0.4)
                } else if grain < 0.1 {
                    Vec3::new(0.06, 0.07, 0.06)
                } else {
                    vary(Vec3::new(0.17, 0.17, 0.165), grain, 0.12)
                }
            }
            Texture::Salt => {
                // Salt grows in cubes.
                let cube = random(x / 4 + 60, y / 4);
                let edge = if x % 4 == 0 || y % 4 == 0 { 0.88 } else { 1.0 };
                vary(Vec3::new(0.84, 0.77, 0.76), cube, 0.08) * edge
            }
            Texture::Clay => {
                let smear = random(x / 5, y / 2 + 70);
                vary(vary(Vec3::new(0.35, 0.36, 0.4), smear, 0.08), grain, 0.05)
            }
            Texture::RedSoil => {
                let lump = if grain > 0.92 { 1.4 } else { 1.0 };
                vary(Vec3::new(0.44, 0.13, 0.05), grain, 0.25) * lump
            }
            Texture::Peat => {
                let is_fibre = random(x / 4, y + 30) > 0.8;
                let color = Vec3::new(0.055, 0.035, 0.022);
                vary(if is_fibre { color * 2.4 } else { color }, grain, 0.3)
            }
            Texture::Gravel => {
                // Each pixel belongs to the closest of a few scattered pebbles.
                let cell = IVec2::new(x / 4, y / 4);
                let (mut closest, mut tint) = (i32::MAX, 0.0);
                for i in 0..9 {
                    let near = (cell + IVec2::new(i % 3 - 1, i / 3 - 1)).rem_euclid(IVec2::splat(4));
                    let (a, b) = (random(near.x, near.y + 80), random(near.x, near.y + 90));
                    let middle = near * 4 + IVec2::new((a * 4.0) as i32, (b * 4.0) as i32);
                    // Distances wrap around, so the texture has no seams.
                    let away = (IVec2::new(x, y) - middle + 24) % 16 - 8;
                    if away.length_squared() < closest {
                        (closest, tint) = (away.length_squared(), a);
                    }
                }
                let gap = if closest >= 6 { 0.5 } else { 1.0 };
                vary(vary(Vec3::new(0.3, 0.28, 0.26), tint, 0.35), grain, 0.08) * gap
            }
            Texture::BandedIron => {
                // Rust from one season, and pale silica from the next.
                match (y + (x / 5) % 2) % 6 {
                    0..=2 => vary(Vec3::new(0.32, 0.07, 0.035), grain, 0.15),
                    3 => vary(Vec3::new(0.09, 0.09, 0.11), grain, 0.15),
                    _ => vary(Vec3::new(0.45, 0.3, 0.24), grain, 0.12),
                }
            }
            Texture::Sulfur => {
                let crust = random(x / 2 + 10, y / 2);
                vary(vary(Vec3::new(0.82, 0.68, 0.06), crust, 0.22), grain, 0.1)
            }
            Texture::CowHide => {
                // Long locks of hair that hang down.
                let lock = random(x / 2, (y + (x / 2) % 3 * 2) / 6);
                vary(vary(COW, lock, 0.3), grain, 0.14)
            }
            Texture::CowLeg => match y {
                0..13 => Texture::CowHide.pixel(x, y) * 0.85,
                _ => vary(DARK_SKIN, grain, 0.2),
            },
            Texture::CowFace => {
                // A fringe with uneven ends, which almost covers the eyes.
                let side = if x < 8 { 7 - x } else { x - 8 };
                let fringe = 6 + (random(x / 2, 98) * 4.0) as i32;
                match (side, y) {
                    _ if y < fringe => Texture::CowHide.pixel(x, y) * 1.25,
                    (4..6, 7..10) => Vec3::splat(0.015),
                    _ => vary(COW * 0.9, grain, 0.12),
                }
            }
            Texture::CowMuzzle => {
                let side = if x < 8 { 7 - x } else { x - 8 };
                match (side, y) {
                    (3..5, 4..8) => Vec3::new(0.12, 0.05, 0.045),
                    (0..5, 12) => Vec3::new(0.2, 0.09, 0.08),
                    _ => vary(Vec3::new(0.5, 0.29, 0.25), grain, 0.08),
                }
            }
            Texture::Horn => vary(Vec3::new(0.62, 0.55, 0.42), grain, 0.1),
            Texture::Wool => {
                // Tight curls.
                let curl = random((x + (y / 3) % 2) / 3, y / 3 + 40);
                let gap = if grain < 0.14 { 0.88 } else { 1.0 };
                vary(vary(WOOL, curl, 0.12), grain, 0.06) * gap
            }
            Texture::SheepFace => {
                let side = if x < 8 { 7 - x } else { x - 8 };
                match (side, y) {
                    (4..7, 5..8) if side == 5 => Vec3::splat(0.01),
                    (4..7, 5..8) => Vec3::new(0.6, 0.42, 0.12),
                    (1, 12) => Vec3::splat(0.012),
                    (0, 13) => Vec3::new(0.16, 0.09, 0.08),
                    _ => vary(DARK_SKIN * 1.3, grain, 0.15),
                }
            }
            Texture::SheepSkin => vary(DARK_SKIN, grain, 0.2),
            Texture::HenFeathers => {
                // Rows of feathers with pale tips.
                let (row, across) = (y / 4, (x + y / 4 % 2 * 2) % 4);
                let tip = y % 4 == 3 && (1..3).contains(&across);
                let feather = random((x + row % 2 * 2) / 4, row + 60);
                let color = if tip { Vec3::new(0.72, 0.5, 0.28) } else { HEN };
                vary(vary(color, feather, 0.25), grain, 0.1)
            }
            Texture::HenHead => match (x, y) {
                (6..10, 4..8) if (7..9).contains(&x) && (5..7).contains(&y) => Vec3::splat(0.01),
                (6..10, 4..8) => Vec3::new(0.85, 0.4, 0.05),
                _ => vary(HEN * 1.15, grain, 0.18),
            },
            Texture::HenBeak => vary(Vec3::new(0.7, 0.42, 0.1), grain, 0.1),
            Texture::HenComb => vary(Vec3::new(0.62, 0.03, 0.03), grain, 0.15),
            Texture::FishSide => {
                // The head is on the left. Dark back, copper stripe and pale belly.
                let scale = if (x + y / 2 * 2) % 4 == 0 { 0.8 } else { 1.0 };
                let color = match y {
                    0..5 => Vec3::new(0.05, 0.16, 0.22),
                    5..8 => Vec3::new(0.65, 0.22, 0.06),
                    _ => Vec3::new(0.5, 0.58, 0.6),
                };
                match (x, y) {
                    (2..4, 4..6) => Vec3::splat(0.01),
                    (1..5, 3..7) => Vec3::new(0.8, 0.7, 0.3),
                    (5, 3..13) => color * 0.55,
                    _ => vary(color, grain, 0.1) * scale,
                }
            }
            Texture::FishBack => vary(Vec3::new(0.05, 0.16, 0.22), grain, 0.2),
            Texture::FishFin => {
                let ray = if y % 3 == 0 { 0.6 } else { 1.0 };
                vary(Vec3::new(0.62, 0.2, 0.06), grain, 0.12) * ray
            }
            Texture::BeeSide | Texture::BeeTop => {
                // Bands of fur from the head to the pale tail.
                let along = if matches!(self, Texture::BeeSide) { x } else { y };
                let color = match along + (grain * 1.5) as i32 {
                    ..=2 => BEE_BLACK,
                    3..=5 => BEE_YELLOW,
                    6..=9 => BEE_BLACK,
                    10..=12 => BEE_YELLOW,
                    _ => Vec3::new(0.75, 0.7, 0.6),
                };
                vary(color, grain, 0.2)
            }
            Texture::BeeFace => {
                let side = if x < 8 { 7 - x } else { x - 8 };
                match (side, y) {
                    (3..7, 4..10) if (side, y) == (4, 5) => Vec3::splat(0.5),
                    (3..7, 4..10) => Vec3::splat(0.006),
                    (_, 0..4) => vary(BEE_YELLOW, grain, 0.2),
                    _ => vary(BEE_BLACK * 2.6, grain, 0.3),
                }
            }
            Texture::BeeTail => vary(Vec3::new(0.75, 0.7, 0.6), grain, 0.15),
            Texture::BeeWing => {
                let is_vein = (x + y) % 5 == 0 || x % 7 == 3;
                Vec3::new(0.62, 0.72, 0.8) * if is_vein { 0.65 } else { 1.0 }
            }
            Texture::Unknown => {
                // A question mark.
                const ROWS: [u16; 10] = [0x3C, 0x66, 0x66, 0x06, 0x0C, 0x18, 0x18, 0, 0x18, 0x18];
                let row = ROWS.get((y - 3) as usize).copied().unwrap_or(0);
                if (4..12).contains(&x) && row >> (11 - x) & 1 == 1 {
                    Vec3::splat(0.03)
                } else {
                    vary(Vec3::new(0.85, 0.32, 0.05), grain, 0.08)
                }
            }
            Texture::PlayerFace => {
                // Both halves of the face mirror each other.
                let side = if x < 8 { 7 - x } else { x - 8 };
                match (side, y) {
                    (_, 0..4) | (6.., 4..7) => vary(HAIR, grain, 0.25),
                    (3..=4, 6) => HAIR,
                    (4, 8..10) => Vec3::splat(0.85),
                    (3, 8..10) => Vec3::new(0.04, 0.16, 0.2),
                    (0, 10) => SKIN * 0.75,
                    (0..3, 13) => SKIN * 0.4,
                    _ => vary(SKIN, grain, 0.06),
                }
            }
            Texture::PlayerHead => {
                let hairline = 7 + (random(x, 99) * 3.0) as i32;
                if y < hairline {
                    vary(HAIR, grain, 0.25)
                } else {
                    vary(SKIN, grain, 0.06)
                }
            }
            Texture::PlayerHair => vary(HAIR, grain, 0.25),
            Texture::PlayerSkin => vary(SKIN, grain, 0.06),
            Texture::PlayerShirt => match y {
                14.. if (7..9).contains(&x) => Vec3::new(0.7, 0.5, 0.12),
                14.. => vary(LEATHER, grain, 0.2),
                0..2 => vary(SHIRT * 0.6, grain, 0.12),
                _ => vary(SHIRT, grain, 0.12),
            },
            Texture::PlayerArm => match y {
                0..8 => vary(SHIRT, grain, 0.12),
                8 => SHIRT * 0.6,
                _ => vary(SKIN, grain, 0.06),
            },
            Texture::PlayerLeg => match y {
                0..11 => vary(TROUSERS, grain, 0.2),
                _ => vary(LEATHER, grain, 0.2),
            },
            Texture::CoalOre => ore(Texture::Stone, Vec3::new(0.025, 0.025, 0.03)),
            Texture::IronOre => ore(Texture::Stone, Vec3::new(0.55, 0.38, 0.3)),
            Texture::CopperOre => {
                // Copper turns green where it has been exposed.
                let green = random(x / 2 + 30, y / 2 + 30) < 0.4;
                let color = if green {
                    Vec3::new(0.1, 0.42, 0.3)
                } else {
                    Vec3::new(0.65, 0.24, 0.08)
                };
                ore(Texture::Stone, color)
            }
            Texture::GoldOre => ore(Texture::Granite, Vec3::new(0.85, 0.55, 0.06)),
            Texture::DiamondOre => ore(Texture::Basalt, Vec3::new(0.25, 0.75, 0.8)),
            Texture::GrassTop => vary(GRASS, grain, 0.25),
            Texture::GrassSide => grass_side(GRASS),
            Texture::ForestTop => vary(FOREST_GRASS, grain, 0.35),
            Texture::ForestSide => grass_side(FOREST_GRASS),
            Texture::DryTop => vary(DRY_GRASS, grain, 0.25),
            Texture::DrySide => grass_side(DRY_GRASS),
            Texture::Sandstone => {
                // Thin beds of old sand.
                let bed = random(0, y / 2);
                vary(vary(Vec3::new(0.55, 0.36, 0.2), bed, 0.2), grain, 0.08)
            }
            Texture::Limestone => {
                let bed = if y % 8 == 7 { 0.75 } else { 1.0 };
                vary(Vec3::new(0.56, 0.54, 0.47), grain, 0.1) * bed
            }
            Texture::Granite => {
                // Speckled with separate crystals.
                if grain < 0.15 {
                    Vec3::new(0.09, 0.08, 0.09)
                } else if grain < 0.45 {
                    Vec3::new(0.42, 0.29, 0.26)
                } else {
                    vary(Vec3::new(0.4, 0.37, 0.36), grain, 0.15)
                }
            }
            Texture::Basalt => {
                let column = if x % 8 == 0 { 0.6 } else { 1.0 };
                vary(Vec3::new(0.07, 0.07, 0.08), grain, 0.25) * column
            }
            Texture::Dirt => {
                let pebble = if grain > 0.94 { 1.6 } else { 1.0 };
                vary(DIRT, grain, 0.3) * pebble
            }
            Texture::Stone => {
                // Wide, flat blotches with fine grain on top.
                let blotch = random(x / 4 + 50, y / 2 + 50);
                vary(vary(Vec3::new(0.3, 0.3, 0.32), blotch, 0.22), grain, 0.12)
            }
            Texture::Sand => {
                let ripple = if (y + (x / 5) % 2) % 5 == 0 { 0.9 } else { 1.0 };
                vary(Vec3::new(0.78, 0.65, 0.36), grain, 0.1) * ripple
            }
            Texture::Snow => vary(Vec3::new(0.86, 0.9, 0.95), grain, 0.05),
            Texture::Bark => {
                let groove = random(x, y / 6);
                vary(vary(BARK, groove, 0.45), grain, 0.15)
            }
            Texture::WoodEnd => {
                if ring == 7 {
                    vary(BARK, grain, 0.3)
                } else {
                    let shade = if ring % 2 == 0 { 1.0 } else { 0.7 };
                    vary(Vec3::new(0.5, 0.33, 0.16), grain, 0.1) * shade
                }
            }
            Texture::OakLeaves => leaves(Vec3::new(0.14, 0.44, 0.08)),
            Texture::PineLeaves => leaves(Vec3::new(0.05, 0.26, 0.14)),
            Texture::Cactus => {
                let rib = if x % 4 == 0 { 0.6 } else { 1.0 };
                if x % 4 == 2 && grain > 0.7 {
                    Vec3::new(0.7, 0.72, 0.5)
                } else {
                    vary(CACTUS, grain, 0.12) * rib
                }
            }
            Texture::CactusTop => {
                let shade = if ring == 7 { 0.6 } else { 1.15 };
                vary(CACTUS, grain, 0.15) * shade
            }
            Texture::Water => {
                let streak = random(x / 4, y);
                vary(vary(Vec3::new(0.05, 0.25, 0.5), streak, 0.18), grain, 0.05)
            }
        }
    }
}

/// How many pictures there are, with those from mods.
pub fn count() -> usize {
    Texture::ALL.len() + mods::pictures().len()
}

/// Every texture followed by its smaller copies, as sRGB bytes ready to upload.
pub fn paint_all() -> Vec<u8> {
    let mut bytes = Vec::new();
    let painted = Texture::ALL.into_iter().map(|texture| {
        let size = RESOLUTION as i32;
        mods::replacement(texture).cloned().unwrap_or_else(|| {
            (0..size * size).map(|i| texture.pixel(i % size, i / size)).collect()
        })
    });
    for mut pixels in painted.chain(mods::pictures().iter().cloned()) {
        let mut size = RESOLUTION as usize;
        for level in 0..MIP_LEVELS {
            if level > 0 {
                pixels = halve(&pixels, size);
                size /= 2;
            }
            for pixel in &pixels {
                bytes.extend(pixel.to_array().map(to_srgb));
                bytes.push(255);
            }
        }
    }
    bytes
}

/// Shrinks a square image to half its size by averaging each group of four pixels.
fn halve(pixels: &[Vec3], size: usize) -> Vec<Vec3> {
    let half = size / 2;
    (0..half * half)
        .map(|i| {
            let first = (i / half) * 2 * size + (i % half) * 2;
            (pixels[first] + pixels[first + 1] + pixels[first + size] + pixels[first + size + 1])
                / 4.0
        })
        .collect()
}

fn to_srgb(linear: f32) -> u8 {
    let linear = linear.clamp(0.0, 1.0);
    let encoded = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}
