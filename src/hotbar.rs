//! The row of blocks at the bottom of the screen, to pick from while playing.

use glam::{Vec2, Vec4};
use winit::keyboard::KeyCode;

use crate::{
    chunk::Block,
    hud::{FAINT, Hud, INK, LETTER_HEIGHT},
    life::{self, Survivor},
    mods, pack,
};

pub const SLOTS: usize = 12;
/// The key for each slot, and how it's labelled.
const KEYS: [(KeyCode, &str); SLOTS] = [
    (KeyCode::Digit1, "1"),
    (KeyCode::Digit2, "2"),
    (KeyCode::Digit3, "3"),
    (KeyCode::Digit4, "4"),
    (KeyCode::Digit5, "5"),
    (KeyCode::Digit6, "6"),
    (KeyCode::Digit7, "7"),
    (KeyCode::Digit8, "8"),
    (KeyCode::Digit9, "9"),
    (KeyCode::Digit0, "0"),
    (KeyCode::Minus, "-"),
    (KeyCode::Equal, "="),
];

/// Sizes in units of a letter's pixels.
pub const SLOT_SIZE: f32 = 22.0;
/// Distance from one slot to the next.
pub const SLOT_PITCH: f32 = SLOT_SIZE + 1.0;
const MARGIN: f32 = 4.0;
const ICON_RADIUS: f32 = 8.0;
/// Seconds that the name of a newly picked block stays up, and how long it takes to fade.
const NAME_SECONDS: f32 = 2.0;
const NAME_FADE: f32 = 0.4;

pub struct Hotbar {
    slots: [Block; SLOTS],
    selected: usize,
    /// Turns of the mouse wheel that don't add up to a whole slot yet.
    scrolled: f32,
    name_seconds: f32,
    /// Room for more bars above it, in units of a letter's pixels.
    pub lift: f32,
}

impl Hotbar {
    pub fn new() -> Self {
        Self {
            slots: [
                Block::Grass,
                Block::Dirt,
                Block::Stone,
                Block::Sand,
                Block::Snow,
                Block::Wood,
                Block::OakLeaves,
                Block::Cactus,
                Block::Water,
                Block::Lava,
                Block::Ice,
                Block::Crystal,
            ],
            selected: 0,
            scrolled: 0.0,
            name_seconds: NAME_SECONDS,
            lift: 0.0,
        }
    }

    /// The block in every slot, and which slot is selected.
    pub fn contents(&self) -> ([Block; SLOTS], usize) {
        (self.slots, self.selected)
    }

    pub fn with_contents(slots: [Block; SLOTS], selected: usize) -> Self {
        Self {
            slots,
            selected,
            ..Self::new()
        }
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn block(&self) -> Block {
        self.slots[self.selected]
    }

    /// Puts a block in the selected slot.
    pub fn put(&mut self, block: Block) {
        self.slots[self.selected] = block;
        self.name_seconds = NAME_SECONDS;
    }

    /// Picks the slot that belongs to a key, and tells whether there is one.
    pub fn press(&mut self, key: KeyCode) -> bool {
        let slot = KEYS.iter().position(|(other, _)| *other == key);
        if let Some(slot) = slot {
            self.select(slot);
        }
        slot.is_some()
    }

    /// Picks the slot that the mouse points at, if there is one.
    pub fn click(&mut self, hud: &Hud, mouse: Vec2) {
        let (scale, corner) = Self::layout(hud);
        let offset = (mouse - corner) / scale;
        let slot = (offset.x / SLOT_PITCH).floor();
        if (0.0..SLOTS as f32).contains(&slot) && (0.0..SLOT_SIZE).contains(&offset.y) {
            self.select(slot as usize);
        }
    }

    /// Moves along by a number of notches of the mouse wheel. Down goes to the right.
    pub fn scroll(&mut self, notches: f32) {
        self.scrolled -= notches;
        let steps = self.scrolled.trunc();
        self.scrolled -= steps;
        if steps != 0.0 {
            let slot = (self.selected as i32 + steps as i32).rem_euclid(SLOTS as i32);
            self.select(slot as usize);
        }
    }

    fn select(&mut self, slot: usize) {
        self.selected = slot;
        self.name_seconds = NAME_SECONDS;
    }

    pub fn update(&mut self, dt: f32) {
        self.name_seconds = (self.name_seconds - dt).max(0.0);
    }

    /// Size of a letter's pixels, and the top left corner of the first slot.
    pub fn layout(hud: &Hud) -> (f32, Vec2) {
        let window = hud.size();
        let width = SLOT_PITCH * SLOTS as f32;
        // Shrink to fit narrow windows.
        let fitting = (window.x / (width + MARGIN * 2.0)).floor().max(1.0);
        let scale = hud.scale().min(fitting);
        let corner = Vec2::new(
            ((window.x - width * scale) / 2.0).round(),
            window.y - (SLOT_SIZE + MARGIN) * scale,
        );
        (scale, corner)
    }

    /// Width of all slots together, in units of a letter's pixels.
    pub fn width() -> f32 {
        SLOT_PITCH * SLOTS as f32 - 1.0
    }

    /// `note` is shown above the left end.
    #[cfg(test)]
    pub fn draw(&self, hud: &mut Hud, note: Option<&str>) {
        self.draw_with(hud, note, None);
    }

    /// The same, but in survival it shows what's in the pack instead.
    pub fn draw_with(&self, hud: &mut Hud, note: Option<&str>, survivor: Option<&Survivor>) {
        let (scale, corner) = Self::layout(hud);
        // One tray under all of them.
        let edge = Vec2::splat(2.0 * scale);
        let tray = Vec2::new(Self::width(), SLOT_SIZE) * scale + edge * 2.0;
        hud.rounded(corner - edge, tray, 4.0 * scale, Vec4::new(0.012, 0.011, 0.011, 0.55));
        hud.outline(corner - edge, tray, 4.0 * scale, (scale * 0.4).max(1.0), FAINT.with_w(0.3));
        for (i, (&block, (_, label))) in self.slots.iter().zip(KEYS).enumerate() {
            let corner = corner + Vec2::X * i as f32 * SLOT_PITCH * scale;
            let is_selected = i == self.selected;
            match survivor {
                Some(survivor) => pack::draw_slot(hud, corner, scale, survivor.pack.stack(i), is_selected),
                None => draw_slot(hud, corner, scale, block, is_selected),
            }
            let color = if is_selected { INK } else { FAINT };
            hud.letters(corner + Vec2::splat(2.0 * scale).floor(), scale * 0.8, label, color);
        }

        let mut above = (LETTER_HEIGHT as f32 + 6.0 + self.lift) * scale;
        if let Some(survivor) = survivor {
            let width = (SLOT_PITCH * SLOTS as f32 - 1.0) * scale;
            let protection = survivor.pack.protection();
            survivor.life.draw(hud, corner, width, scale, protection);
            above += life::BARS * scale;
        }
        if let Some(note) = note {
            hud.text(corner + Vec2::new(2.0 * scale, -above), scale, note);
        }

        let opacity = (self.name_seconds / NAME_FADE).min(1.0);
        if opacity > 0.0 {
            let name = match survivor {
                Some(survivor) => match survivor.pack.item(self.selected) {
                    Some(item) => item.name(),
                    None => return,
                },
                None => name(self.block()),
            };
            let start = ((hud.size().x - Hud::text_width(scale, &name)) / 2.0).round();
            hud.faded_text(Vec2::new(start, corner.y - above), scale, &name, opacity);
        }
    }
}

/// Whether a key picks a slot.
pub fn is_slot_key(key: KeyCode) -> bool {
    KEYS.iter().any(|(other, _)| *other == key)
}

/// Draws a box with a block in it.
pub fn draw_slot(hud: &mut Hud, corner: Vec2, scale: f32, block: Block, is_marked: bool) {
    let size = Vec2::splat(SLOT_SIZE * scale);
    hud.slot(corner, size, scale, is_marked);

    let middle = corner + Vec2::splat(SLOT_SIZE / 2.0 + 1.0) * scale;
    hud.block(middle, ICON_RADIUS * scale, block);
}

/// Name of a block with spaces between the words.
pub fn name(block: Block) -> String {
    if let Block::Mod(number) = block {
        return mods::get(number).name.clone();
    }
    let mut name = String::new();
    let words = match block {
        Block::Part(part, _) => format!("{part:?}"),
        _ => format!("{block:?}"),
    };
    for letter in words.chars() {
        if letter.is_uppercase() && !name.is_empty() {
            name.push(' ');
        }
        name.push(letter);
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_blocks_with_keys_and_the_wheel() {
        let mut hotbar = Hotbar::new();
        hotbar.press(KeyCode::Digit3);
        assert_eq!(hotbar.block(), Block::Stone);
        hotbar.press(KeyCode::KeyQ);
        assert_eq!(hotbar.block(), Block::Stone);
        hotbar.scroll(-1.0);
        assert_eq!(hotbar.block(), Block::Sand);
        // Both ends are joined up.
        hotbar.scroll(4.0);
        assert_eq!(hotbar.block(), Block::Crystal);
        hotbar.scroll(-1.0);
        assert_eq!(hotbar.block(), Block::Grass);
        // Touchpads scroll in small bits.
        hotbar.scroll(-0.5);
        assert_eq!(hotbar.block(), Block::Grass);
        hotbar.scroll(-0.5);
        assert_eq!(hotbar.block(), Block::Dirt);
        assert_eq!(name(Block::OakLeaves), "Oak Leaves");
    }

    #[test]
    fn slots_can_be_clicked_and_filled() {
        let hud = Hud::new(glam::UVec2::new(1280, 720));
        let mut hotbar = Hotbar::new();
        let (scale, corner) = Hotbar::layout(&hud);
        let third = corner + Vec2::new(SLOT_PITCH * 2.0 + 5.0, 5.0) * scale;
        hotbar.click(&hud, third);
        assert_eq!(hotbar.block(), Block::Stone);
        hotbar.put(Block::Obsidian);
        hotbar.click(&hud, corner);
        assert_eq!(hotbar.block(), Block::Grass);
        // Clicking anywhere else changes nothing.
        hotbar.click(&hud, corner - 20.0);
        assert_eq!(hotbar.block(), Block::Grass);
        hotbar.click(&hud, third);
        assert_eq!(hotbar.block(), Block::Obsidian);
    }
}
