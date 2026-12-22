//! Paints the block textures in code, so there are no image files to load.

use glam::{IVec2, Vec3};

use crate::noise::Noise;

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

#[derive(Clone, Copy)]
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
}

impl Texture {
    /// Every texture, in the same order as the layers on the graphics card.
    pub const ALL: [Texture; 21] = [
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

        match self {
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

/// Every texture followed by its smaller copies, as sRGB bytes ready to upload.
pub fn paint_all() -> Vec<u8> {
    let mut bytes = Vec::new();
    for texture in Texture::ALL {
        let mut size = RESOLUTION as usize;
        let mut pixels: Vec<Vec3> = (0..size * size)
            .map(|i| texture.pixel((i % size) as i32, (i / size) as i32))
            .collect();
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
