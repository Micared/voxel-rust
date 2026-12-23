//! What a player carries in survival, and the screen for sorting it, putting on armour and
//! making things.

use glam::{Vec2, Vec4};

use crate::{
    chunk::Block,
    hotbar::{SLOT_PITCH, SLOT_SIZE, SLOTS},
    hud::{Hud, LETTER_HEIGHT},
    items::{self, Item, Need, Plate, Recipe},
    save::Reader,
};

/// Slots in the pack, including the hotbar, which comes first.
const PACK: usize = SLOTS * 4;
/// All of them, with the four for armour at the end.
const ALL: usize = PACK + 4;

/// Sizes in units of a letter's pixels.
const MARGIN: f32 = 6.0;
const ARMOR_TOP: f32 = 17.0;
const PACK_TOP: f32 = 45.0;
const BAR_TOP: f32 = PACK_TOP + SLOT_PITCH * 3.0 + 4.0;
const LIST_LEFT: f32 = MARGIN * 2.0 + SLOT_PITCH * SLOTS as f32;
const LIST_WIDTH: f32 = 128.0;
const ROW_PITCH: f32 = 18.0;
/// Recipes on the screen at once. The rest can be scrolled to.
const ROWS: usize = 7;
const WIDTH: f32 = LIST_LEFT + LIST_WIDTH + MARGIN;
const HEIGHT: f32 = BAR_TOP + SLOT_PITCH + LETTER_HEIGHT as f32 + MARGIN * 2.0;

const GRAY: Vec4 = Vec4::new(0.45, 0.45, 0.45, 1.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stack {
    pub item: Item,
    pub count: u16,
    /// How often it has been used.
    pub wear: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pack {
    slots: [Option<Stack>; ALL],
}

impl Default for Pack {
    fn default() -> Self {
        Self { slots: [None; ALL] }
    }
}

impl Pack {
    pub fn stack(&self, slot: usize) -> Option<Stack> {
        self.slots[slot]
    }

    pub fn item(&self, slot: usize) -> Option<Item> {
        self.slots[slot].map(|stack| stack.item)
    }

    /// Puts things wherever there's room, and gives how many were left over.
    pub fn add(&mut self, item: Item, count: u16) -> u16 {
        self.add_worn(Stack { item, count, wear: 0 })
    }

    fn add_worn(&mut self, stack: Stack) -> u16 {
        let Stack { item, mut count, .. } = stack;
        let most = item.most();
        // First on top of what's already there.
        for slot in self.slots[..PACK].iter_mut().flatten().filter(|slot| slot.item == item) {
            let added = count.min(most.saturating_sub(slot.count));
            slot.count += added;
            count -= added;
        }
        for slot in self.slots[..PACK].iter_mut().filter(|slot| slot.is_none()) {
            if count == 0 {
                break;
            }
            let added = count.min(most);
            *slot = Some(Stack { count: added, ..stack });
            count -= added;
        }
        count
    }

    fn count(&self, need: Need) -> u16 {
        let stacks = self.slots[..PACK].iter().flatten();
        stacks.filter(|stack| need.accepts(stack.item)).map(|stack| stack.count).sum()
    }

    /// Uses things up, and tells whether there were enough. Otherwise nothing happens.
    pub fn take(&mut self, need: Need, mut count: u16) -> bool {
        if self.count(need) < count {
            return false;
        }
        for slot in &mut self.slots[..PACK] {
            if let Some(stack) = slot.as_mut().filter(|stack| need.accepts(stack.item)) {
                let taken = count.min(stack.count);
                stack.count -= taken;
                count -= taken;
                if stack.count == 0 {
                    *slot = None;
                }
            }
        }
        true
    }

    /// Uses up one of what's in a slot.
    pub fn use_up(&mut self, slot: usize) {
        if let Some(stack) = &mut self.slots[slot] {
            stack.count -= 1;
            if stack.count == 0 {
                self.slots[slot] = None;
            }
        }
    }

    /// Wears out what's in a slot a bit, and tells whether that broke it.
    pub fn wear(&mut self, slot: usize) -> bool {
        let Some(stack) = &mut self.slots[slot] else {
            return false;
        };
        let Some(durability) = stack.item.durability() else {
            return false;
        };
        stack.wear += 1;
        let is_broken = stack.wear >= durability;
        if is_broken {
            self.slots[slot] = None;
        }
        is_broken
    }

    /// Share of a blow that the armour takes.
    pub fn protection(&self) -> f32 {
        let worn = self.slots[PACK..].iter().flatten();
        worn.map(|stack| stack.item.protection()).sum()
    }

    /// Wears out the armour, and tells whether some of it broke.
    pub fn wear_armor(&mut self) -> bool {
        (PACK..ALL).fold(false, |broken, slot| self.wear(slot) || broken)
    }

    /// What armour is worn, from top to bottom.
    pub fn armor(&self) -> [Option<Plate>; 4] {
        std::array::from_fn(|i| match self.item(PACK + i) {
            Some(Item::Armor(_, plate)) => Some(plate),
            _ => None,
        })
    }

    /// Swaps a piece of armour in some slot with what's worn there. Tells whether it was one.
    pub fn put_on(&mut self, slot: usize) -> bool {
        let Some(Item::Armor(piece, _)) = self.item(slot) else {
            return false;
        };
        self.slots.swap(slot, PACK + piece as usize);
        true
    }

    fn can_make(&self, recipe: &Recipe, stations: &[Block]) -> bool {
        recipe.at.is_none_or(|at| stations.contains(&at))
            && recipe.needs.iter().all(|&(need, count)| self.count(need) >= count)
    }

    /// Makes something, and tells whether that worked.
    pub fn make(&mut self, recipe: &Recipe, stations: &[Block]) -> bool {
        if !self.can_make(recipe, stations) {
            return false;
        }
        let before = self.clone();
        for &(need, count) in &recipe.needs {
            self.take(need, count);
        }
        if self.add(recipe.makes.0, recipe.makes.1) > 0 {
            // There's no room for it.
            *self = before;
            return false;
        }
        true
    }

    /// The numbers of blocks from mods in here.
    pub fn mod_blocks(&self) -> impl Iterator<Item = u8> {
        self.slots.iter().flatten().filter_map(|stack| match stack.item {
            Item::Block(Block::Mod(number)) => Some(number),
            _ => None,
        })
    }

    pub fn put(&self, bytes: &mut Vec<u8>) {
        for slot in &self.slots {
            bytes.push(slot.is_some() as u8);
            if let Some(stack) = slot {
                bytes.extend(stack.item.encode());
                bytes.extend(stack.count.to_le_bytes());
                bytes.extend(stack.wear.to_le_bytes());
            }
        }
    }

    pub fn read(reader: &mut Reader) -> Option<Self> {
        let mut pack = Self::default();
        for slot in &mut pack.slots {
            if reader.take()? == [0] {
                continue;
            }
            let item = Item::decode(reader)?;
            let count = u16::from_le_bytes(reader.take()?);
            let wear = u16::from_le_bytes(reader.take()?);
            if !(1..=item.most()).contains(&count) {
                return None;
            }
            *slot = Some(Stack { item, count, wear });
        }
        Some(pack)
    }
}

/// Something on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Slot(usize),
    /// By its place on the screen.
    Recipe(usize),
    Panel,
    Outside,
}

/// What a click came to, for playing the right sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Moved,
    Made(Item),
    Nothing,
}

/// The screen while it's open.
pub struct Screen {
    /// What the mouse carries around.
    carried: Option<Stack>,
    /// Blocks close by that things can be made at.
    stations: Vec<Block>,
    /// Recipes in the order they're shown. Those that could be made when it opened come first.
    order: Vec<&'static Recipe>,
    scrolled: usize,
}

impl Screen {
    pub fn open(pack: &Pack, stations: Vec<Block>) -> Self {
        let mut order: Vec<&Recipe> = items::recipes().iter().collect();
        let has_any = |recipe: &Recipe| recipe.needs.iter().any(|&(need, _)| pack.count(need) > 0);
        order.sort_by_key(|recipe| (!pack.can_make(recipe, &stations), !has_any(recipe)));
        Self {
            carried: None,
            stations,
            order,
            scrolled: 0,
        }
    }

    /// Puts whatever the mouse still carries back.
    pub fn close(self, pack: &mut Pack) {
        if let Some(stack) = self.carried {
            pack.add_worn(stack);
        }
    }

    pub fn scroll(&mut self, notches: f32) {
        let last = self.order.len().saturating_sub(ROWS) as f32;
        self.scrolled = (self.scrolled as f32 - notches.signum() * 2.0).clamp(0.0, last) as usize;
    }

    fn layout(hud: &Hud) -> (f32, Vec2) {
        let size = Vec2::new(WIDTH, HEIGHT);
        let fitting = (hud.size() * 0.96 / size).min_element().floor();
        let scale = (hud.scale() + 1.0).min(fitting).max(1.0);
        (scale, ((hud.size() - size * scale) * 0.5).floor())
    }

    /// Where a slot is on the panel.
    fn place(slot: usize) -> Vec2 {
        let column = (slot % SLOTS) as f32 * SLOT_PITCH;
        let top = match slot / SLOTS {
            0 => BAR_TOP,
            row if slot < PACK => PACK_TOP + (row - 1) as f32 * SLOT_PITCH,
            _ => ARMOR_TOP,
        };
        Vec2::new(MARGIN + column, top)
    }

    fn row(i: usize) -> Vec2 {
        Vec2::new(LIST_LEFT, ARMOR_TOP + i as f32 * ROW_PITCH)
    }

    fn spot(&self, hud: &Hud, mouse: Vec2) -> Spot {
        let (scale, corner) = Self::layout(hud);
        let point = (mouse - corner) / scale;
        let is_in = |place: Vec2, size: Vec2| {
            point.cmpge(place).all() && point.cmplt(place + size).all()
        };
        if let Some(slot) = (0..ALL).find(|&slot| is_in(Self::place(slot), Vec2::splat(SLOT_SIZE))) {
            return Spot::Slot(slot);
        }
        let rows = self.order.len().saturating_sub(self.scrolled).min(ROWS);
        let size = Vec2::new(LIST_WIDTH, ROW_PITCH - 1.0);
        if let Some(row) = (0..rows).find(|&row| is_in(Self::row(row), size)) {
            return Spot::Recipe(row);
        }
        if is_in(Vec2::ZERO, Vec2::new(WIDTH, HEIGHT)) { Spot::Panel } else { Spot::Outside }
    }

    /// Takes a click. The right button moves one thing at a time, or picks up half.
    pub fn click(&mut self, pack: &mut Pack, hud: &Hud, mouse: Vec2, is_right: bool) -> Outcome {
        match self.spot(hud, mouse) {
            Spot::Recipe(row) => {
                let recipe = self.order[self.scrolled + row];
                if pack.make(recipe, &self.stations) {
                    Outcome::Made(recipe.makes.0)
                } else {
                    Outcome::Nothing
                }
            }
            Spot::Slot(slot) => {
                self.click_slot(&mut pack.slots[slot], slot, is_right);
                Outcome::Moved
            }
            Spot::Outside if self.carried.take().is_some() => Outcome::Moved,
            _ => Outcome::Nothing,
        }
    }

    fn click_slot(&mut self, there: &mut Option<Stack>, slot: usize, is_right: bool) {
        // Only the right piece fits on each part of the body.
        let fits = |stack: Stack| match stack.item {
            _ if slot < PACK => true,
            Item::Armor(piece, _) => piece as usize == slot - PACK,
            _ => false,
        };
        match (&mut self.carried, there) {
            (None, there) => {
                let Some(stack) = there else {
                    return;
                };
                let taken = if is_right { stack.count.div_ceil(2) } else { stack.count };
                self.carried = Some(Stack { count: taken, ..*stack });
                stack.count -= taken;
                if stack.count == 0 {
                    *there = None;
                }
            }
            (Some(carried), _) if !fits(*carried) => {}
            (Some(carried), there) => {
                let is_same = there.is_none_or(|stack| stack.item == carried.item && stack.item.most() > 1);
                if !is_same {
                    std::mem::swap(carried, there.as_mut().expect("something else is there"));
                    return;
                }
                let held = there.map_or(0, |stack| stack.count);
                let room = carried.item.most() - held;
                let moved = if is_right { 1 } else { carried.count }.min(room);
                if moved == 0 {
                    return;
                }
                *there = Some(Stack { count: held + moved, ..*carried });
                carried.count -= moved;
                if carried.count == 0 {
                    self.carried = None;
                }
            }
        }
    }

    /// Swaps what the mouse points at with a slot of the hotbar.
    pub fn send_to_bar(&self, pack: &mut Pack, hud: &Hud, mouse: Vec2, bar: usize) {
        if let Spot::Slot(slot @ 0..PACK) = self.spot(hud, mouse) {
            pack.slots.swap(slot, bar);
        }
    }

    pub fn draw(&self, pack: &Pack, selected: usize, hud: &mut Hud, mouse: Vec2) {
        let (scale, corner) = Self::layout(hud);
        let at = |place: Vec2| corner + place * scale;
        hud.rectangle(Vec2::ZERO, hud.size(), Vec4::new(0.0, 0.0, 0.0, 0.4));
        let (size, border) = (Vec2::new(WIDTH, HEIGHT) * scale, Vec2::splat(scale));
        hud.rectangle(corner - border, size + border * 2.0, Vec4::new(0.3, 0.33, 0.4, 1.0));
        hud.rectangle(corner, size, Vec4::new(0.025, 0.028, 0.036, 1.0));
        hud.letters(at(Vec2::splat(MARGIN)), scale, "ARMOR", Vec4::ONE);
        hud.letters(at(Vec2::new(LIST_LEFT, MARGIN)), scale, "THINGS TO MAKE", Vec4::ONE);
        let protection = pack.protection() * 100.0;
        let text = format!("STOPS {protection:.0}% OF EVERY BLOW");
        hud.letters(at(Vec2::new(MARGIN + SLOT_PITCH * 4.0 + 4.0, ARMOR_TOP + 8.0)), scale, &text, GRAY);

        let pointed = self.spot(hud, mouse);
        for slot in 0..ALL {
            let is_marked = pointed == Spot::Slot(slot) || slot == selected;
            draw_slot(hud, at(Self::place(slot)), scale, pack.slots[slot], is_marked);
            if slot >= PACK && pack.slots[slot].is_none() {
                let label = ["HEAD", "BODY", "LEGS", "FEET"][slot - PACK];
                let start = (SLOT_SIZE - Hud::text_width(1.0, label)) / 2.0;
                hud.letters(at(Self::place(slot) + Vec2::new(start, 8.0)), scale, label, GRAY);
            }
        }
        for (row, recipe) in self.order.iter().skip(self.scrolled).take(ROWS).enumerate() {
            let can_make = pack.can_make(recipe, &self.stations);
            let color = match (can_make, pointed == Spot::Recipe(row)) {
                (true, true) => Vec4::new(0.05, 0.26, 0.29, 1.0),
                (true, false) => Vec4::new(0.03, 0.12, 0.13, 1.0),
                (false, true) => Vec4::new(0.07, 0.075, 0.09, 1.0),
                (false, false) => Vec4::new(0.04, 0.043, 0.055, 1.0),
            };
            let place = Self::row(row);
            hud.rectangle(at(place), Vec2::new(LIST_WIDTH, ROW_PITCH - 1.0) * scale, color);
            let (item, count) = recipe.makes;
            items::draw_icon(hud, at(place + Vec2::new(9.5, 8.5)), scale, item);
            let name = if count > 1 { format!("{count} {}", item.name()) } else { item.name() };
            let color = if can_make { Vec4::ONE } else { GRAY };
            hud.letters(at(place + Vec2::new(21.0, 6.0)), scale, &name, color);
        }

        let below = at(Vec2::new(MARGIN, HEIGHT - MARGIN - LETTER_HEIGHT as f32));
        let (text, color) = self.explain(pack, pointed);
        hud.letters(below, scale, &text, color);
        if let Some(stack) = self.carried {
            draw_stack(hud, mouse - SLOT_SIZE * 0.5 * scale, scale, stack);
        }
    }

    /// Something about whatever the mouse points at.
    fn explain(&self, pack: &Pack, pointed: Spot) -> (String, Vec4) {
        match pointed {
            Spot::Recipe(row) => {
                let recipe = self.order[self.scrolled + row];
                let needs = recipe.needs.iter().map(|&(need, count)| {
                    format!("{} OF {count} {}", pack.count(need).min(count), need.name())
                });
                let needs = needs.collect::<Vec<_>>().join(" + ");
                match recipe.at {
                    Some(at) if !self.stations.contains(&at) => {
                        let at = Item::Block(at).name();
                        (format!("{needs} - STAND NEXT TO A {at}"), GRAY)
                    }
                    _ => (needs, Vec4::ONE),
                }
            }
            Spot::Slot(slot) if pack.slots[slot].is_some() => {
                let item = pack.slots[slot].map(|stack| stack.item).expect("it's there");
                let use_for = match item {
                    Item::Tool(..) => format!(" - {:.0} DAMAGE", item.damage()),
                    Item::Armor(..) => format!(" - STOPS {:.0}%", item.protection() * 100.0),
                    _ => item.food().map_or(String::new(), |food| format!(" - {food:.0} FOOD")),
                };
                (item.name() + &use_for, Vec4::ONE)
            }
            Spot::Outside if self.carried.is_some() => ("CLICK TO THROW IT AWAY".to_string(), GRAY),
            _ => ("CLICK SOMETHING TO MAKE IT - SCROLL FOR MORE".to_string(), GRAY),
        }
    }
}

/// Draws a box with things in it.
pub fn draw_slot(hud: &mut Hud, corner: Vec2, scale: f32, stack: Option<Stack>, is_marked: bool) {
    let size = Vec2::splat(SLOT_SIZE * scale);
    if is_marked {
        let border = Vec2::splat(scale);
        hud.rectangle(corner - border, size + border * 2.0, Vec4::ONE);
        hud.rectangle(corner, size, Vec4::new(0.09, 0.1, 0.13, 1.0));
    } else {
        hud.rectangle(corner, size, Vec4::new(0.06, 0.065, 0.08, 0.7));
    }
    if let Some(stack) = stack {
        draw_stack(hud, corner, scale, stack);
    }
}

fn draw_stack(hud: &mut Hud, corner: Vec2, scale: f32, stack: Stack) {
    let middle = corner + SLOT_SIZE / 2.0 * scale;
    items::draw_icon(hud, middle, scale, stack.item);
    if stack.count > 1 {
        let text = stack.count.to_string();
        let start = SLOT_SIZE - 1.0 - Hud::text_width(1.0, &text);
        let place = corner + Vec2::new(start, SLOT_SIZE - 6.0) * scale;
        hud.letters(place + scale * 0.5, scale, &text, Vec4::new(0.0, 0.0, 0.0, 0.8));
        hud.letters(place, scale, &text, Vec4::ONE);
    }
    if let Some(durability) = stack.item.durability().filter(|_| stack.wear > 0) {
        let left = 1.0 - stack.wear as f32 / durability as f32;
        let place = corner + Vec2::new(2.0, SLOT_SIZE - 3.0) * scale;
        let width = SLOT_SIZE - 4.0;
        hud.rectangle(place, Vec2::new(width, 1.5) * scale, Vec4::new(0.0, 0.0, 0.0, 1.0));
        hud.rectangle(place, Vec2::new(width * left, 1.5) * scale, items::wear_color(left));
    }
}


#[cfg(test)]
mod tests {
    use glam::UVec2;

    use super::*;
    use crate::items::{Piece, Thing, Tier, ToolKind};

    fn recipe_for(item: Item) -> &'static Recipe {
        items::recipes().iter().find(|recipe| recipe.makes.0 == item).unwrap()
    }

    #[test]
    fn things_stack_get_used_and_wear_out() {
        let mut pack = Pack::default();
        assert_eq!(pack.add(Block::Dirt.into(), 150), 0);
        assert_eq!((pack.stack(0).unwrap().count, pack.stack(1).unwrap().count), (99, 51));
        assert!(!pack.take(Need::Item(Block::Dirt.into()), 151));
        assert!(pack.take(Need::Item(Block::Dirt.into()), 149));
        pack.use_up(1);
        assert_eq!(pack, Pack::default());

        let pick = Item::Tool(ToolKind::Pickaxe, Tier::Wood);
        pack.add(pick, 2);
        assert_eq!(pack.stack(0).unwrap().count, 1);
        let uses = (1..1000).find(|_| pack.wear(0)).unwrap();
        assert_eq!(Some(uses), pick.durability());
        assert!(pack.stack(0).is_none() && pack.stack(1).is_some());
        // A full pack has no room.
        assert_eq!(pack.add(Block::Sand.into(), 99 * 60), 99 * 60 - 99 * 47);
        assert_eq!(pack.add(Thing::Stick.into(), 1), 1);
    }

    #[test]
    fn making_things_needs_the_right_place_and_parts() {
        let mut pack = Pack::default();
        pack.add(Block::Wood.into(), 3);
        let planks = recipe_for(Block::Planks.into());
        for _ in 0..3 {
            assert!(pack.make(planks, &[]));
        }
        assert!(!pack.make(planks, &[]));
        assert!(pack.make(recipe_for(Thing::Stick.into()), &[]));
        let pick = recipe_for(Item::Tool(ToolKind::Pickaxe, Tier::Wood));
        assert!(!pack.make(pick, &[]));
        assert!(pack.make(pick, &[Block::Workbench]));
        assert_eq!(pack.count(Need::Item(Block::Planks.into())), 7);
        // Different rocks can be mixed.
        pack.add(Block::Granite.into(), 1);
        pack.add(Block::Marble.into(), 2);
        assert!(pack.make(recipe_for(Item::Tool(ToolKind::Axe, Tier::Stone)), &[Block::Workbench]));
    }

    #[test]
    fn the_screen_moves_things_around() {
        let mut pack = Pack::default();
        pack.add(Block::Sand.into(), 10);
        pack.add(Item::Armor(Piece::Boots, Plate::Iron), 1);
        for size in [UVec2::new(1280, 720), UVec2::new(3840, 2160), UVec2::new(480, 300)] {
            let hud = Hud::new(size);
            let mut screen = Screen::open(&pack, Vec::new());
            let (scale, corner) = Screen::layout(&hud);
            let middle = |slot| corner + (Screen::place(slot) + SLOT_SIZE / 2.0) * scale;
            for slot in 0..ALL {
                assert!(middle(slot).cmplt(hud.size()).all());
                assert_eq!(screen.spot(&hud, middle(slot)), Spot::Slot(slot));
            }
            let mut pack = pack.clone();
            screen.click(&mut pack, &hud, middle(0), true);
            screen.click(&mut pack, &hud, middle(20), false);
            assert_eq!((pack.stack(0).unwrap().count, pack.stack(20).unwrap().count), (5, 5));
            // Boots only go on feet, and sand goes on nobody.
            screen.click(&mut pack, &hud, middle(0), false);
            screen.click(&mut pack, &hud, middle(PACK), false);
            assert!(pack.stack(PACK).is_none());
            screen.click(&mut pack, &hud, middle(1), false);
            assert_eq!(pack.item(1), Some(Block::Sand.into()));
            screen.click(&mut pack, &hud, middle(PACK), false);
            assert!(pack.stack(PACK).is_none());
            screen.click(&mut pack, &hud, middle(PACK + 3), false);
            assert_eq!(pack.armor(), [None, None, None, Some(Plate::Iron)]);
            assert!(pack.protection() > 0.05);
            screen.send_to_bar(&mut pack, &hud, middle(20), 5);
            assert_eq!(pack.item(5), Some(Block::Sand.into()));
            // Whatever is still carried comes back.
            screen.click(&mut pack, &hud, middle(5), false);
            assert!(pack.stack(5).is_none());
            screen.close(&mut pack);
            assert_eq!(pack.count(Need::Item(Block::Sand.into())), 10);
        }
    }
}
