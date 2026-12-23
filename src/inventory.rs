//! A panel with every kind of block, to choose what goes in the hotbar.

use glam::{Vec2, Vec4};

use crate::{
    chunk::Block,
    circuits::Part,
    hotbar::{self, SLOT_PITCH, SLOT_SIZE},
    hud::{Hud, LETTER_HEIGHT},
    mods,
};

const BLOCKS: [Block; 67] = [
    Block::Grass,
    Block::ForestGrass,
    Block::DryGrass,
    Block::Dirt,
    Block::Sand,
    Block::Gravel,
    Block::Clay,
    Block::RedSoil,
    Block::Peat,
    Block::Salt,
    Block::Snow,
    Block::Ice,
    Block::Water,
    Block::Lava,
    Block::Stone,
    Block::Sandstone,
    Block::Limestone,
    Block::Shale,
    Block::Slate,
    Block::Marble,
    Block::Quartzite,
    Block::Granite,
    Block::Andesite,
    Block::Basalt,
    Block::Obsidian,
    Block::Crystal,
    Block::Wood,
    Block::Planks,
    Block::Workbench,
    Block::Furnace,
    Block::Lamp,
    Block::Cactus,
    Block::CoalOre,
    Block::IronOre,
    Block::BandedIron,
    Block::CopperOre,
    Block::GoldOre,
    Block::DiamondOre,
    Block::Sulfur,
    Block::OakLeaves,
    Block::PineLeaves,
    Block::Tnt,
    Block::Part(Part::Cable, 0),
    Block::Part(Part::SignalWire, 0),
    Block::Part(Part::Switch, 0),
    Block::Part(Part::Button, 0),
    Block::Part(Part::PressurePlate, 0),
    Block::Part(Part::Battery, 0xF0),
    Block::Part(Part::SolarPanel, 0),
    Block::Part(Part::WindTurbine, 0),
    Block::Part(Part::WaterWheel, 0),
    Block::Part(Part::SteamEngine, 0),
    Block::Part(Part::LightningRod, 0),
    Block::Part(Part::ElectricLamp, 0),
    Block::Part(Part::LogicBoard, 0),
    Block::Part(Part::Relay, 0),
    Block::Part(Part::LightSensor, 0),
    Block::Part(Part::RainSensor, 0),
    Block::Part(Part::PressureSensor, 0),
    Block::Part(Part::HumiditySensor, 0),
    Block::Part(Part::TemperatureSensor, 0),
    Block::Part(Part::WindSensor, 0),
    Block::Part(Part::Piston, 0),
    Block::BuggyKit,
    Block::BoatKit,
    Block::PlaneKit,
    Block::RocketKit,
];

/// Sizes in units of a letter's pixels.
const COLUMNS: usize = 9;
/// Rows on the screen at once. The rest can be scrolled to.
const ROWS: usize = 8;
const MARGIN: f32 = 6.0;
/// Room for the line above the blocks and the one below them.
const LINE: f32 = LETTER_HEIGHT as f32 + 6.0;

/// Every block there is, with those from mods at the end.
pub fn blocks() -> Vec<Block> {
    BLOCKS.into_iter().chain(mods::blocks()).collect()
}

/// The blocks on the screen, with a number of rows scrolled past.
fn shown(scrolled: usize) -> Vec<Block> {
    let hidden = scrolled.min(hidden_rows()) * COLUMNS;
    blocks().into_iter().skip(hidden).take(ROWS * COLUMNS).collect()
}

/// How many rows don't fit on the screen.
pub fn hidden_rows() -> usize {
    blocks().len().div_ceil(COLUMNS).saturating_sub(ROWS)
}

/// Where the panel is on the screen, in pixels.
struct Layout {
    scale: f32,
    corner: Vec2,
    size: Vec2,
}

impl Layout {
    fn new(hud: &Hud) -> Self {
        let rows = blocks().len().div_ceil(COLUMNS).min(ROWS);
        let slots = Vec2::new(COLUMNS as f32, rows as f32) * SLOT_PITCH;
        let size = slots + Vec2::new(MARGIN * 2.0, MARGIN * 2.0 + LINE * 2.0);
        // A little larger than the hotbar, if it fits.
        let fitting = (hud.size() * 0.9 / size).min_element().floor();
        let scale = (hud.scale() + 1.0).min(fitting).max(1.0);
        let size = size * scale;
        Self {
            scale,
            corner: ((hud.size() - size) * 0.5).floor(),
            size,
        }
    }

    fn slot(&self, i: usize) -> Vec2 {
        let place = Vec2::new((i % COLUMNS) as f32, (i / COLUMNS) as f32) * SLOT_PITCH;
        self.corner + (place + Vec2::new(MARGIN, MARGIN + LINE)) * self.scale
    }
}

/// The block that the mouse points at.
pub fn block_at(hud: &Hud, mouse: Vec2, scrolled: usize) -> Option<Block> {
    let layout = Layout::new(hud);
    let is_inside = |i: &usize| {
        let offset = (mouse - layout.slot(*i)) / layout.scale;
        offset.cmpge(Vec2::ZERO).all() && offset.cmplt(Vec2::splat(SLOT_SIZE)).all()
    };
    let blocks = shown(scrolled);
    (0..blocks.len()).find(is_inside).map(|i| blocks[i])
}

pub fn draw(hud: &mut Hud, mouse: Vec2, scrolled: usize) {
    let layout = Layout::new(hud);
    let scale = layout.scale;
    hud.rectangle(Vec2::ZERO, hud.size(), Vec4::new(0.0, 0.0, 0.0, 0.4));
    let border = Vec2::splat(scale);
    let edge = Vec4::new(0.3, 0.33, 0.4, 1.0);
    hud.rectangle(layout.corner - border, layout.size + border * 2.0, edge);
    let back = Vec4::new(0.025, 0.028, 0.036, 1.0);
    hud.rectangle(layout.corner, layout.size, back);

    let pointed = block_at(hud, mouse, scrolled);
    for (i, block) in shown(scrolled).into_iter().enumerate() {
        hotbar::draw_slot(hud, layout.slot(i), scale, block, pointed == Some(block));
    }
    let line = layout.corner + Vec2::splat(MARGIN * scale);
    hud.letters(line, scale, "INVENTORY", Vec4::ONE);
    let below = line + Vec2::Y * (layout.size.y - (MARGIN * 2.0 + LETTER_HEIGHT as f32) * scale);
    match pointed {
        Some(block) => hud.letters(below, scale, &hotbar::name(block), Vec4::ONE),
        None => {
            let gray = Vec4::new(0.45, 0.45, 0.45, 1.0);
            let hint = if hidden_rows() > 0 {
                "CLICK A BLOCK TO USE IT - SCROLL FOR MORE"
            } else {
                "CLICK A BLOCK TO PUT IT IN YOUR HOTBAR"
            };
            hud.letters(below, scale, hint, gray);
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::UVec2;

    use super::*;

    #[test]
    fn finds_the_block_under_the_mouse() {
        for size in [UVec2::new(1280, 720), UVec2::new(3840, 2160), UVec2::new(400, 300)] {
            let hud = Hud::new(size);
            let layout = Layout::new(&hud);
            for (i, &block) in BLOCKS.iter().enumerate() {
                let slot = layout.slot(i);
                let end = slot + SLOT_SIZE * layout.scale;
                assert!(slot.min_element() >= 0.0 && end.cmple(hud.size()).all());
                assert_eq!(block_at(&hud, (slot + end) * 0.5, 0), Some(block));
            }
            assert_eq!(block_at(&hud, Vec2::ZERO, 0), None);
        }
    }
}
