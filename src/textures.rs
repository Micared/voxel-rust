//! The pictures on blocks, animals and everything else. They're drawn in Aseprite, in
//! textures/textures.aseprite, and the game carries the PNG that's exported from it.

use glam::Vec3;

use crate::mods::{self, Picture};

/// Every texture in the order of `Texture::ALL`, row by row.
const SHEET: &[u8] = include_bytes!("../textures/textures.png");
const SHEET_COLUMNS: usize = 10;

/// Width and height of a texture, in pixels.
pub const RESOLUTION: u32 = 16;
/// The full-size image plus smaller copies for distant blocks: 16, 8, 4, 2 and 1 pixels.
pub const MIP_LEVELS: u32 = 5;

/// Set on the number of anything that moves in the wind. Matches sway.wgsl.
pub const SWAYS: u16 = 256;
/// Set on the number of anything that glints. Matches blocks.wgsl.
pub const GLINTS: u16 = 512;
/// Set on the number of gray pictures that get a colour of their own. Matches blocks.wgsl.
pub const TINTED: u16 = 1024;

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

    /// Whether it has writing on it, which shouldn't be the wrong way round.
    pub fn is_labelled(self) -> bool {
        let electric = Texture::CableOff as u16..=Texture::PlaneKit as u16;
        let meters = Texture::PressureSensor as u16..=Texture::WindSensorOn as u16;
        self.is(Texture::TntSide)
            || self.is(Texture::RocketKit)
            || electric.contains(&self.number())
            || meters.contains(&self.number())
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
    Planks,
    BenchTop,
    BenchSide,
    FurnaceSide,
    FurnaceTop,
    Lamp,
    CopperMetal,
    IronMetal,
    SteelMetal,
    DiamondEdge,
    Hide,
    Chitin,
    CrawlerBelly,
    Gloam,
    GloamFace,
    Slinger,
    SlingerFace,
    EyeGlow,
    /// For blocks whose mod is missing.
    Unknown,
    CableOff,
    CableOn,
    Casing,
    SwitchOff,
    SwitchOn,
    ButtonOff,
    ButtonOn,
    PlateTop,
    BatteryLow,
    BatteryHalf,
    BatteryFull,
    BatteryTop,
    SolarTop,
    Turbine,
    WaterWheel,
    SteamOff,
    SteamOn,
    RodSide,
    BulbOff,
    BulbOn,
    GateNot,
    GateAnd,
    GateOr,
    GateXor,
    GateDelay,
    GateLatch,
    GateRelay,
    GateIn,
    GateOut,
    GateOutOn,
    GateSet,
    GateReset,
    LightSensorTop,
    RainSensorTop,
    PistonFront,
    PistonSide,
    ArmSide,
    /// The sides of a logic board, in the order of `circuits::DIRECTIONS`.
    BoardEast,
    BoardWest,
    BoardUp,
    BoardDown,
    BoardSouth,
    BoardNorth,
    BoardEastOn,
    BoardWestOn,
    BoardUpOn,
    BoardDownOn,
    BoardSouthOn,
    BoardNorthOn,
    BuggyKit,
    BoatKit,
    PlaneKit,
    Tire,
    WheelHub,
    RedPaint,
    YellowPaint,
    Seat,
    Headlight,
    PressureSensor,
    PressureSensorOn,
    HumiditySensor,
    HumiditySensorOn,
    TemperatureSensor,
    TemperatureSensorOn,
    WindSensor,
    WindSensorOn,
    SignalOff,
    SignalOn,
    /// Gray, for evolved creatures, whose genes decide the colour.
    Fur,
    Scales,
    Feathers,
    Shell,
    BareSkin,
    Spots,
    Stripes,
    CreatureEye,
    Hull,
    RocketKit,
}

impl Texture {
    /// Every texture, in the same order as the layers on the graphics card.
    pub const ALL: [Texture; 168] = [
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
        Texture::Planks,
        Texture::BenchTop,
        Texture::BenchSide,
        Texture::FurnaceSide,
        Texture::FurnaceTop,
        Texture::Lamp,
        Texture::CopperMetal,
        Texture::IronMetal,
        Texture::SteelMetal,
        Texture::DiamondEdge,
        Texture::Hide,
        Texture::Chitin,
        Texture::CrawlerBelly,
        Texture::Gloam,
        Texture::GloamFace,
        Texture::Slinger,
        Texture::SlingerFace,
        Texture::EyeGlow,
        Texture::Unknown,
        Texture::CableOff,
        Texture::CableOn,
        Texture::Casing,
        Texture::SwitchOff,
        Texture::SwitchOn,
        Texture::ButtonOff,
        Texture::ButtonOn,
        Texture::PlateTop,
        Texture::BatteryLow,
        Texture::BatteryHalf,
        Texture::BatteryFull,
        Texture::BatteryTop,
        Texture::SolarTop,
        Texture::Turbine,
        Texture::WaterWheel,
        Texture::SteamOff,
        Texture::SteamOn,
        Texture::RodSide,
        Texture::BulbOff,
        Texture::BulbOn,
        Texture::GateNot,
        Texture::GateAnd,
        Texture::GateOr,
        Texture::GateXor,
        Texture::GateDelay,
        Texture::GateLatch,
        Texture::GateRelay,
        Texture::GateIn,
        Texture::GateOut,
        Texture::GateOutOn,
        Texture::GateSet,
        Texture::GateReset,
        Texture::LightSensorTop,
        Texture::RainSensorTop,
        Texture::PistonFront,
        Texture::PistonSide,
        Texture::ArmSide,
        Texture::BoardEast,
        Texture::BoardWest,
        Texture::BoardUp,
        Texture::BoardDown,
        Texture::BoardSouth,
        Texture::BoardNorth,
        Texture::BoardEastOn,
        Texture::BoardWestOn,
        Texture::BoardUpOn,
        Texture::BoardDownOn,
        Texture::BoardSouthOn,
        Texture::BoardNorthOn,
        Texture::BuggyKit,
        Texture::BoatKit,
        Texture::PlaneKit,
        Texture::Tire,
        Texture::WheelHub,
        Texture::RedPaint,
        Texture::YellowPaint,
        Texture::Seat,
        Texture::Headlight,
        Texture::PressureSensor,
        Texture::PressureSensorOn,
        Texture::HumiditySensor,
        Texture::HumiditySensorOn,
        Texture::TemperatureSensor,
        Texture::TemperatureSensorOn,
        Texture::WindSensor,
        Texture::WindSensorOn,
        Texture::SignalOff,
        Texture::SignalOn,
        Texture::Fur,
        Texture::Scales,
        Texture::Feathers,
        Texture::Shell,
        Texture::BareSkin,
        Texture::Spots,
        Texture::Stripes,
        Texture::CreatureEye,
        Texture::Hull,
        Texture::RocketKit,
    ];
}

/// How many pictures there are, with those from mods.
pub fn count() -> usize {
    Texture::ALL.len() + mods::pictures().len()
}

/// Cuts the sheet up into its textures.
fn cut_sheet() -> Vec<Picture> {
    let size = RESOLUTION as usize;
    let width = SHEET_COLUMNS * size;
    let height = Texture::ALL.len().div_ceil(SHEET_COLUMNS) * size;
    let sheet = mods::decode(SHEET, width as u32, height as u32).expect("the texture sheet is fine");
    let cut = |i: usize| {
        let corner = i / SHEET_COLUMNS * size * width + i % SHEET_COLUMNS * size;
        (0..size * size).map(|k| sheet[corner + k / size * width + k % size]).collect()
    };
    (0..Texture::ALL.len()).map(cut).collect()
}

/// Every texture followed by its smaller copies, as sRGB bytes ready to upload.
pub fn paint_all() -> Vec<u8> {
    let mut bytes = Vec::new();
    let own = Texture::ALL.into_iter().zip(cut_sheet());
    let own = own.map(|(texture, picture)| mods::replacement(texture).cloned().unwrap_or(picture));
    for mut pixels in own.chain(mods::pictures().iter().cloned()) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_texture_is_on_the_sheet() {
        let pictures = cut_sheet();
        assert_eq!(pictures.len(), Texture::ALL.len());
        for (i, (texture, picture)) in Texture::ALL.into_iter().zip(&pictures).enumerate() {
            assert_eq!(texture as usize, i);
            assert_eq!(picture.len(), (RESOLUTION * RESOLUTION) as usize);
            assert!(picture.iter().any(|pixel| *pixel != picture[0]), "{texture:?} is blank");
            assert!(!pictures[..i].contains(picture), "{texture:?} is there twice");
        }
    }
}