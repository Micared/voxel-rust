//! Everything that can be carried in survival: what it's called, what it's good for, how it's
//! made and what it looks like. Icons and models are made of simple shapes, so there are no
//! picture files.

use std::sync::OnceLock;

use glam::{IVec3, Mat4, Vec2, Vec3, Vec4};

use crate::{
    chunk::Block,
    circuits::Part,
    hotbar,
    hud::Hud,
    mesh::MeshData,
    evolution::{Gene, Genes},
    mobs::Kind,
    save::{self, Reader},
    textures::Texture,
    world::next_random,
};

/// Most of one thing in a slot.
const STACK: u16 = 99;
/// Damage done with bare hands, and by an arrow.
const FIST: f32 = 5.0;
pub const ARROW_DAMAGE: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Pickaxe,
    Axe,
    Shovel,
    Sword,
}

/// What a tool is made of, from worst to best.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Wood,
    Stone,
    Copper,
    Iron,
    Steel,
    Diamond,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Helmet,
    Chestplate,
    Leggings,
    Boots,
}

/// What armour is made of, from worst to best.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plate {
    Leather,
    Chitin,
    Copper,
    Iron,
    Steel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    Stick,
    Coal,
    CopperIngot,
    IronIngot,
    SteelIngot,
    Diamond,
    Leather,
    Chitin,
    Wool,
    Feather,
    Bow,
    Arrow,
    Apple,
    Honey,
    RawBeef,
    Steak,
    RawMutton,
    RoastMutton,
    RawChicken,
    RoastChicken,
    RawFish,
    GrilledFish,
}

impl ToolKind {
    pub const ALL: [Self; 4] = [Self::Pickaxe, Self::Axe, Self::Shovel, Self::Sword];
}

impl Tier {
    pub const ALL: [Self; 6] =
        [Self::Wood, Self::Stone, Self::Copper, Self::Iron, Self::Steel, Self::Diamond];

    fn texture(self) -> Texture {
        match self {
            Tier::Wood => Texture::Planks,
            Tier::Stone => Texture::Stone,
            Tier::Copper => Texture::CopperMetal,
            Tier::Iron => Texture::IronMetal,
            Tier::Steel => Texture::SteelMetal,
            Tier::Diamond => Texture::DiamondEdge,
        }
    }

    fn color(self) -> Vec3 {
        match self {
            Tier::Wood => Vec3::new(0.42, 0.25, 0.1),
            Tier::Stone => Vec3::new(0.27, 0.27, 0.29),
            Tier::Copper => COPPER,
            Tier::Iron => IRON,
            Tier::Steel => STEEL,
            Tier::Diamond => DIAMOND,
        }
    }
}

impl Piece {
    pub const ALL: [Self; 4] = [Self::Helmet, Self::Chestplate, Self::Leggings, Self::Boots];

    /// Share of the body that it covers.
    fn cover(self) -> f32 {
        [0.2, 0.4, 0.25, 0.15][self as usize]
    }
}

impl Plate {
    pub const ALL: [Self; 5] = [Self::Leather, Self::Chitin, Self::Copper, Self::Iron, Self::Steel];

    pub fn texture(self) -> Texture {
        match self {
            Plate::Leather => Texture::Hide,
            Plate::Chitin => Texture::Chitin,
            Plate::Copper => Texture::CopperMetal,
            Plate::Iron => Texture::IronMetal,
            Plate::Steel => Texture::SteelMetal,
        }
    }

    fn color(self) -> Vec3 {
        match self {
            Plate::Leather => HIDE,
            Plate::Chitin => CHITIN,
            Plate::Copper => COPPER,
            Plate::Iron => IRON,
            Plate::Steel => STEEL,
        }
    }
}

impl Thing {
    /// In the order of their numbers in saved worlds, so new ones go at the end.
    pub const ALL: [Self; 22] = [
        Self::Stick,
        Self::Coal,
        Self::CopperIngot,
        Self::IronIngot,
        Self::SteelIngot,
        Self::Diamond,
        Self::Leather,
        Self::Chitin,
        Self::Wool,
        Self::Feather,
        Self::Bow,
        Self::Arrow,
        Self::Apple,
        Self::Honey,
        Self::RawBeef,
        Self::Steak,
        Self::RawMutton,
        Self::RoastMutton,
        Self::RawChicken,
        Self::RoastChicken,
        Self::RawFish,
        Self::GrilledFish,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Block(Block),
    Tool(ToolKind, Tier),
    Armor(Piece, Plate),
    Thing(Thing),
}

impl From<Block> for Item {
    fn from(block: Block) -> Self {
        Item::Block(block)
    }
}

impl From<Thing> for Item {
    fn from(thing: Thing) -> Self {
        Item::Thing(thing)
    }
}

/// Puts spaces between the words of a name like "RawBeef".
fn spaced(name: &str) -> String {
    let mut text = String::new();
    for letter in name.chars() {
        if letter.is_uppercase() && !text.is_empty() {
            text.push(' ');
        }
        text.push(letter);
    }
    text
}

impl Item {
    pub fn name(self) -> String {
        match self {
            Item::Block(block) => hotbar::name(block),
            Item::Tool(kind, tier) => format!("{tier:?} {kind:?}"),
            Item::Armor(piece, plate) => format!("{plate:?} {piece:?}"),
            Item::Thing(thing) => spaced(&format!("{thing:?}")),
        }
    }

    /// How many fit in one slot.
    pub fn most(self) -> u16 {
        if self.durability().is_some() { 1 } else { STACK }
    }

    /// How often it can be used before it breaks, if it ever does.
    pub fn durability(self) -> Option<u16> {
        match self {
            Item::Tool(_, tier) => Some([50, 110, 180, 300, 600, 1200][tier as usize]),
            Item::Armor(_, plate) => Some([60, 100, 130, 220, 420][plate as usize]),
            Item::Thing(Thing::Bow) => Some(250),
            _ => None,
        }
    }

    pub fn damage(self) -> f32 {
        let Item::Tool(kind, tier) = self else {
            return FIST;
        };
        let sword = [10.0, 13.0, 16.0, 20.0, 25.0, 32.0][tier as usize];
        sword * [0.6, 0.85, 0.5, 1.0][kind as usize]
    }

    /// Share of a blow that this piece of armour takes.
    pub fn protection(self) -> f32 {
        match self {
            Item::Armor(piece, plate) => {
                piece.cover() * [0.3, 0.42, 0.5, 0.65, 0.8][plate as usize]
            }
            _ => 0.0,
        }
    }

    /// How filling it is, if it can be eaten.
    pub fn food(self) -> Option<f32> {
        let Item::Thing(thing) = self else {
            return None;
        };
        Some(match thing {
            Thing::Apple => 12.0,
            Thing::Honey => 18.0,
            Thing::RawBeef | Thing::RawMutton => 9.0,
            Thing::RawChicken | Thing::RawFish => 6.0,
            Thing::Steak => 38.0,
            Thing::RoastMutton => 32.0,
            Thing::RoastChicken => 28.0,
            Thing::GrilledFish => 24.0,
            _ => return None,
        })
    }

    pub fn encode(self) -> [u8; 3] {
        match self {
            Item::Block(block) => {
                let [a, b] = save::encode_block(block);
                [0, a, b]
            }
            Item::Tool(kind, tier) => [1, kind as u8, tier as u8],
            Item::Armor(piece, plate) => [2, piece as u8, plate as u8],
            Item::Thing(thing) => [3, thing as u8, 0],
        }
    }

    pub fn decode(reader: &mut Reader) -> Option<Self> {
        let [kind] = reader.take()?;
        if kind == 0 {
            return reader.block().map(Item::Block);
        }
        let [a, b] = reader.take()?.map(usize::from);
        Some(match kind {
            1 => Item::Tool(*ToolKind::ALL.get(a)?, *Tier::ALL.get(b)?),
            2 => Item::Armor(*Piece::ALL.get(a)?, *Plate::ALL.get(b)?),
            3 => Item::Thing(*Thing::ALL.get(a)?),
            _ => return None,
        })
    }
}

/// How hard a block is: seconds of work by hand, the tool for it, and the least tier of that
/// tool that gets anything out of it. Zero means that hands will do.
fn toughness(block: Block) -> (f32, Option<ToolKind>, usize) {
    use ToolKind::{Axe, Pickaxe, Shovel};
    match block {
        _ if block.is_leaves() => (0.35, None, 0),
        Block::Snow => (0.3, Some(Shovel), 0),
        Block::Clay => (0.9, Some(Shovel), 0),
        _ if block.is_loose() => (0.65, Some(Shovel), 0),
        Block::Cactus => (0.8, Some(Axe), 0),
        Block::Wood => (2.4, Some(Axe), 0),
        Block::Planks | Block::Workbench => (1.8, Some(Axe), 0),
        Block::Lamp | Block::Tnt => (0.4, None, 0),
        Block::Part(Part::Cable | Part::SignalWire, _) => (0.4, None, 0),
        Block::Part(..) => (1.2, Some(Pickaxe), 0),
        Block::Ice => (1.0, Some(Pickaxe), 0),
        Block::Sandstone | Block::Limestone | Block::Shale => (5.0, Some(Pickaxe), 1),
        Block::Salt | Block::Sulfur | Block::CoalOre | Block::Furnace => (5.0, Some(Pickaxe), 1),
        Block::Granite | Block::Basalt | Block::Quartzite => (9.0, Some(Pickaxe), 1),
        Block::CopperOre => (8.0, Some(Pickaxe), 2),
        Block::IronOre | Block::BandedIron | Block::GoldOre => (9.0, Some(Pickaxe), 3),
        Block::Crystal => (6.0, Some(Pickaxe), 3),
        Block::DiamondOre => (12.0, Some(Pickaxe), 4),
        Block::Obsidian => (24.0, Some(Pickaxe), 5),
        _ => (7.0, Some(Pickaxe), 1),
    }
}

/// How long it takes to dig up a block, in seconds, with whatever is in hand.
pub fn dig_seconds(block: Block, held: Option<Item>) -> f32 {
    let (seconds, tool, _) = toughness(block);
    match held {
        Some(Item::Tool(kind, tier)) if tool == Some(kind) => {
            seconds / [3.0, 5.0, 7.0, 10.0, 14.0, 20.0][tier as usize]
        }
        _ => seconds,
    }
}

/// What a block gives when it's dug up, if anything.
pub fn drops(block: Block, held: Option<Item>, random: &mut u32) -> Option<(Item, u16)> {
    let (_, tool, least) = toughness(block);
    let is_good_enough = match held {
        Some(Item::Tool(kind, tier)) => tool == Some(kind) && tier as usize + 1 >= least,
        _ => false,
    };
    if least > 0 && !is_good_enough {
        return None;
    }
    let roll = next_random(random);
    Some(match block {
        Block::Air | Block::Water | Block::Flow(_) | Block::Lava | Block::LavaFlow(_) => return None,
        Block::Grass | Block::ForestGrass | Block::DryGrass => (Block::Dirt.into(), 1),
        Block::CoalOre => (Thing::Coal.into(), 2 + (roll * 2.0) as u16),
        Block::DiamondOre => (Thing::Diamond.into(), 1),
        Block::Part(Part::PistonArm, _) => return None,
        Block::Part(part, state) => (Block::Part(part, part.kept(state)).into(), 1),
        Block::OakLeaves if roll < 0.08 => (Thing::Apple.into(), 1),
        Block::OakLeaves | Block::PineLeaves if roll < 0.25 => (Thing::Stick.into(), 1),
        Block::OakLeaves | Block::PineLeaves => return None,
        block => (block.into(), 1),
    })
}

/// What someone leaves behind.
pub fn loot(kind: Kind, genes: Genes, random: &mut u32) -> Vec<(Item, u16)> {
    let mut some = |thing: Thing, least: u16, most: u16| {
        let count = least + (next_random(random) * (most - least + 1) as f32) as u16;
        (Item::Thing(thing), count.min(most))
    };
    let mut loot = match kind {
        Kind::Cow => vec![some(Thing::RawBeef, 2, 3), some(Thing::Leather, 2, 4)],
        Kind::Sheep => vec![some(Thing::RawMutton, 1, 3), some(Thing::Wool, 1, 3)],
        Kind::Hen => vec![some(Thing::RawChicken, 1, 1), some(Thing::Feather, 1, 3)],
        Kind::Fish => vec![some(Thing::RawFish, 1, 1)],
        Kind::Bee => vec![some(Thing::Honey, 0, 1)],
        Kind::Gloam => vec![some(Thing::Coal, 0, 2), some(Thing::Feather, 0, 1)],
        Kind::Slinger => vec![some(Thing::Arrow, 1, 4), some(Thing::Stick, 0, 2)],
        Kind::Crawler => vec![some(Thing::Chitin, 1, 3)],
        Kind::Beast => {
            let big = genes.get(Gene::Size) > 0.5;
            let meat = if big { some(Thing::RawBeef, 2, 3) } else { some(Thing::RawMutton, 1, 3) };
            let hide = match () {
                _ if genes.get(Gene::Fur) > 0.45 => some(Thing::Wool, 1, 3),
                _ if genes.get(Gene::Armor) > 0.6 => some(Thing::Chitin, 1, 3),
                _ => some(Thing::Leather, 2, 3),
            };
            vec![meat, hide]
        }
        Kind::Critter | Kind::Flier => {
            let cover = if genes.get(Gene::Fur) > genes.get(Gene::Plumes) + 0.2 { Thing::Wool } else { Thing::Feather };
            vec![some(Thing::RawChicken, 1, 1), some(cover, 1, 3)]
        }
        Kind::Swimmer => vec![some(Thing::RawFish, 1, 1 + (genes.get(Gene::Size) * 2.5) as u16)],
        Kind::Stalker => vec![some(Thing::Leather, 0, 2), some(Thing::Coal, 0, 2)],
        Kind::Spitter => vec![some(Thing::Arrow, 1, 4), some(Thing::Stick, 0, 2)],
        Kind::Lurker => vec![some(Thing::Chitin, 1, 3)],
    };
    loot.retain(|(_, count)| *count > 0);
    loot
}

/// Something that a recipe uses up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Need {
    Item(Item),
    /// Any plain rock.
    Rock,
}

impl Need {
    pub fn accepts(self, item: Item) -> bool {
        match self {
            Need::Item(wanted) => wanted == item,
            Need::Rock => matches!(
                item,
                Item::Block(
                    Block::Stone
                        | Block::Sandstone
                        | Block::Limestone
                        | Block::Granite
                        | Block::Basalt
                        | Block::Andesite
                        | Block::Shale
                        | Block::Slate
                        | Block::Marble
                        | Block::Quartzite
                )
            ),
        }
    }

    pub fn name(self) -> String {
        match self {
            Need::Item(item) => item.name(),
            Need::Rock => "Rock".to_string(),
        }
    }
}

pub struct Recipe {
    pub makes: (Item, u16),
    pub needs: Vec<(Need, u16)>,
    /// The block that has to be close by, if any.
    pub at: Option<Block>,
}

pub fn recipes() -> &'static [Recipe] {
    static RECIPES: OnceLock<Vec<Recipe>> = OnceLock::new();
    RECIPES.get_or_init(all_recipes)
}

fn all_recipes() -> Vec<Recipe> {
    let block = |block: Block| Need::Item(block.into());
    let thing = |thing: Thing| Need::Item(thing.into());
    let (planks, stick, coal) = (block(Block::Planks), thing(Thing::Stick), thing(Thing::Coal));
    let recipe = |makes: Item, count: u16, needs: &[(Need, u16)], at: Option<Block>| Recipe {
        makes: (makes, count),
        needs: needs.to_vec(),
        at,
    };
    let bench = Some(Block::Workbench);
    let mut recipes = vec![
        recipe(Block::Planks.into(), 4, &[(block(Block::Wood), 1)], None),
        recipe(Thing::Stick.into(), 4, &[(planks, 2)], None),
        recipe(Block::Workbench.into(), 1, &[(planks, 4)], None),
        recipe(Block::Lamp.into(), 2, &[(planks, 1), (coal, 1)], None),
        recipe(Thing::Arrow.into(), 6, &[(stick, 1), (Need::Rock, 1), (thing(Thing::Feather), 1)], None),
        recipe(Block::Furnace.into(), 1, &[(Need::Rock, 8)], bench),
        recipe(Thing::Bow.into(), 1, &[(stick, 3), (thing(Thing::Wool), 2)], bench),
    ];
    for (tier, need) in [
        (Tier::Wood, planks),
        (Tier::Stone, Need::Rock),
        (Tier::Copper, thing(Thing::CopperIngot)),
        (Tier::Iron, thing(Thing::IronIngot)),
        (Tier::Steel, thing(Thing::SteelIngot)),
        (Tier::Diamond, thing(Thing::Diamond)),
    ] {
        for (kind, count, sticks) in [
            (ToolKind::Pickaxe, 3, 2),
            (ToolKind::Axe, 3, 2),
            (ToolKind::Shovel, 1, 2),
            (ToolKind::Sword, 2, 1),
        ] {
            let mut needs = vec![(need, count), (stick, sticks)];
            if tier == Tier::Diamond {
                // Only the edge is diamond. The rest has to hold it.
                needs[0].1 = count.min(2);
                needs.push((thing(Thing::SteelIngot), 1));
            }
            recipes.push(recipe(Item::Tool(kind, tier), 1, &needs, bench));
        }
    }
    for (plate, need) in [
        (Plate::Leather, thing(Thing::Leather)),
        (Plate::Chitin, thing(Thing::Chitin)),
        (Plate::Copper, thing(Thing::CopperIngot)),
        (Plate::Iron, thing(Thing::IronIngot)),
        (Plate::Steel, thing(Thing::SteelIngot)),
    ] {
        for (piece, count) in Piece::ALL.into_iter().zip([3, 6, 5, 2]) {
            recipes.push(recipe(Item::Armor(piece, plate), 1, &[(need, count)], bench));
        }
    }
    let fire = Some(Block::Furnace);
    let smelt = |makes: Thing, needs: &[(Need, u16)]| recipe(makes.into(), 1, needs, fire);
    recipes.extend([
        // Wood that's heated without air turns to charcoal.
        smelt(Thing::Coal, &[(block(Block::Wood), 2)]),
        smelt(Thing::CopperIngot, &[(block(Block::CopperOre), 1), (coal, 1)]),
        smelt(Thing::IronIngot, &[(block(Block::IronOre), 1), (coal, 1)]),
        smelt(Thing::IronIngot, &[(block(Block::BandedIron), 2), (coal, 1)]),
        // Steel is iron with a little carbon in it.
        smelt(Thing::SteelIngot, &[(thing(Thing::IronIngot), 2), (coal, 2)]),
        smelt(Thing::Steak, &[(thing(Thing::RawBeef), 1), (stick, 1)]),
        smelt(Thing::RoastMutton, &[(thing(Thing::RawMutton), 1), (stick, 1)]),
        smelt(Thing::RoastChicken, &[(thing(Thing::RawChicken), 1), (stick, 1)]),
        smelt(Thing::GrilledFish, &[(thing(Thing::RawFish), 1), (stick, 1)]),
    ]);
    let part = |part: Part| Item::Block(Block::Part(part, part.fresh()));
    let cable = Need::Item(part(Part::Cable));
    let (copper, iron) = (thing(Thing::CopperIngot), thing(Thing::IronIngot));
    // Sand is where silicon and glass come from.
    let sand = block(Block::Sand);
    let electric: [(Part, u16, &[(Need, u16)]); 21] = [
        (Part::Cable, 8, &[(copper, 1)]),
        // Light in strands of glass.
        (Part::SignalWire, 8, &[(sand, 2), (cable, 1)]),
        (Part::Switch, 1, &[(cable, 1), (stick, 1), (Need::Rock, 1)]),
        (Part::Button, 1, &[(cable, 1), (Need::Rock, 1)]),
        (Part::PressurePlate, 1, &[(cable, 1), (Need::Rock, 2)]),
        // Two different metals in salty water are all it takes.
        (Part::Battery, 1, &[(copper, 1), (iron, 1), (block(Block::Salt), 1)]),
        (Part::SolarPanel, 1, &[(sand, 4), (cable, 2), (iron, 1)]),
        (Part::WindTurbine, 1, &[(planks, 3), (cable, 2), (iron, 1)]),
        (Part::WaterWheel, 1, &[(planks, 6), (cable, 2), (iron, 1)]),
        (Part::SteamEngine, 1, &[(iron, 4), (copper, 2), (Need::Rock, 4)]),
        (Part::LightningRod, 1, &[(copper, 3)]),
        (Part::ElectricLamp, 2, &[(sand, 2), (cable, 1), (iron, 1)]),
        // Gates are made of silicon, and a board has plenty of them.
        (Part::LogicBoard, 1, &[(sand, 4), (cable, 4), (planks, 1)]),
        (Part::Relay, 1, &[(iron, 1), (cable, 3)]),
        (Part::LightSensor, 1, &[(sand, 2), (cable, 1), (Need::Rock, 1)]),
        (Part::RainSensor, 1, &[(block(Block::Clay), 1), (cable, 2)]),
        // An empty can that the air squeezes.
        (Part::PressureSensor, 1, &[(iron, 2), (sand, 1), (cable, 1)]),
        // Hair gets longer in humid air.
        (Part::HumiditySensor, 1, &[(thing(Thing::Wool), 1), (planks, 1), (cable, 1)]),
        // Two metals that grow differently in the heat bend each other.
        (Part::TemperatureSensor, 1, &[(copper, 1), (iron, 1), (cable, 1)]),
        (Part::WindSensor, 1, &[(planks, 2), (iron, 1), (cable, 1)]),
        (Part::Piston, 1, &[(planks, 3), (Need::Rock, 4), (iron, 1), (cable, 1)]),
    ];
    for (kind, count, needs) in electric {
        recipes.push(recipe(part(kind), count, needs, bench));
    }
    let (leather, wool) = (thing(Thing::Leather), thing(Thing::Wool));
    recipes.extend([
        recipe(Block::BoatKit.into(), 1, &[(planks, 8), (wool, 3), (stick, 4)], bench),
        recipe(Block::BuggyKit.into(), 1, &[(iron, 6), (leather, 4), (copper, 2), (coal, 4)], bench),
        recipe(Block::PlaneKit.into(), 1, &[(planks, 12), (wool, 6), (iron, 5), (copper, 2), (coal, 4)], bench),
    ]);
    let sulfur = block(Block::Sulfur);
    recipes.push(recipe(Block::RocketKit.into(), 1, &[(iron, 14), (copper, 6), (sulfur, 6), (coal, 12), (sand, 4)], bench));
    recipes.push(recipe(Block::Tnt.into(), 1, &[(sulfur, 2), (coal, 2), (block(Block::Salt), 1)], bench));
    recipes
}

const COPPER: Vec3 = Vec3::new(0.62, 0.23, 0.09);
const IRON: Vec3 = Vec3::new(0.5, 0.47, 0.44);
const STEEL: Vec3 = Vec3::new(0.3, 0.38, 0.48);
const DIAMOND: Vec3 = Vec3::new(0.25, 0.72, 0.78);
const HIDE: Vec3 = Vec3::new(0.32, 0.15, 0.06);
const CHITIN: Vec3 = Vec3::new(0.12, 0.2, 0.09);
const HANDLE: Vec3 = Vec3::new(0.24, 0.13, 0.055);
const BONE: Vec3 = Vec3::new(0.7, 0.64, 0.5);
const DARK: Vec3 = Vec3::new(0.02, 0.02, 0.025);

/// Part of an icon, on a grid of 16 by 16 with Y down.
#[derive(Clone, Copy)]
enum Shape {
    /// From one point to another, with a width.
    Line([f32; 4], f32),
    /// Middle and radii.
    Disc([f32; 4]),
    /// Two corners.
    Box([f32; 4]),
    /// A square on its corner, with its middle and radius.
    Gem([f32; 3]),
}

impl Shape {
    fn covers(&self, point: Vec2) -> bool {
        match *self {
            Shape::Line([ax, ay, bx, by], width) => {
                let (a, b) = (Vec2::new(ax, ay), Vec2::new(bx, by));
                let along = ((point - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                point.distance(a.lerp(b, along)) <= width * 0.5
            }
            Shape::Disc([x, y, across, down]) => {
                ((point - Vec2::new(x, y)) / Vec2::new(across, down)).length() <= 1.0
            }
            Shape::Box([left, top, right, bottom]) => {
                (left..right).contains(&point.x) && (top..bottom).contains(&point.y)
            }
            Shape::Gem([x, y, radius]) => (point.x - x).abs() + (point.y - y).abs() <= radius,
        }
    }
}

/// The shapes that make up an icon, with later ones on top.
fn shapes(item: Item) -> Vec<(Shape, Vec3)> {
    use Shape::{Box, Disc, Gem, Line};
    let meat = |color: Vec3| {
        vec![
            (Line([10.0, 10.0, 13.5, 13.5], 2.0), BONE),
            (Disc([13.5, 12.6, 1.5, 1.5]), BONE),
            (Disc([12.6, 13.6, 1.5, 1.5]), BONE),
            (Disc([7.0, 7.0, 5.4, 4.6]), color),
            (Disc([5.6, 5.6, 1.6, 1.2]), color * 1.5),
        ]
    };
    let ingot = |color: Vec3| {
        vec![
            (Box([2.0, 7.0, 14.0, 12.0]), color * 0.8),
            (Box([4.0, 5.0, 12.0, 8.0]), color * 1.25),
        ]
    };
    match item {
        Item::Block(_) => Vec::new(),
        Item::Tool(kind, tier) => {
            let color = tier.color();
            let handle = (Line([3.0, 13.0, 11.0, 5.0], 1.8), HANDLE);
            match kind {
                ToolKind::Pickaxe => vec![
                    handle,
                    (Line([4.5, 3.0, 9.5, 3.2], 2.0), color),
                    (Line([9.5, 3.2, 12.8, 6.5], 2.6), color),
                    (Line([12.8, 6.5, 13.0, 11.5], 2.0), color),
                ],
                ToolKind::Axe => vec![
                    handle,
                    (Disc([8.4, 4.6, 4.2, 3.2]), color),
                    (Line([10.0, 3.0, 13.0, 6.0], 2.4), color * 0.8),
                ],
                ToolKind::Shovel => vec![
                    handle,
                    (Disc([11.6, 4.4, 3.0, 3.0]), color),
                    (Line([10.0, 6.0, 12.4, 3.6], 1.2), color * 0.7),
                ],
                ToolKind::Sword => vec![
                    (Line([2.5, 13.5, 5.0, 11.0], 1.8), HANDLE),
                    (Line([6.0, 10.0, 13.4, 2.6], 2.6), color),
                    (Line([3.6, 8.6, 7.4, 12.4], 1.8), HANDLE * 1.8),
                ],
            }
        }
        Item::Armor(piece, plate) => {
            let color = plate.color();
            match piece {
                Piece::Helmet => vec![
                    (Disc([8.0, 8.0, 5.6, 5.4]), color),
                    (Box([2.5, 8.0, 13.5, 13.0]), color),
                    (Box([5.0, 9.0, 11.0, 13.0]), DARK),
                    (Box([7.3, 2.0, 8.7, 11.0]), color * 0.7),
                ],
                Piece::Chestplate => vec![
                    (Box([1.5, 3.0, 14.5, 7.5]), color * 0.8),
                    (Box([4.0, 3.0, 12.0, 14.0]), color),
                    (Disc([8.0, 2.8, 2.4, 1.8]), DARK),
                    (Box([4.0, 11.0, 12.0, 12.0]), color * 0.6),
                ],
                Piece::Leggings => vec![
                    (Box([3.5, 2.0, 12.5, 6.5]), color),
                    (Box([3.5, 6.0, 7.4, 14.0]), color),
                    (Box([8.6, 6.0, 12.5, 14.0]), color),
                    (Box([3.5, 2.0, 12.5, 3.4]), color * 0.6),
                ],
                Piece::Boots => vec![
                    (Box([3.0, 4.0, 6.6, 12.0]), color),
                    (Box([1.2, 9.4, 6.6, 13.0]), color),
                    (Box([9.4, 4.0, 13.0, 12.0]), color),
                    (Box([9.4, 9.4, 14.8, 13.0]), color),
                ],
            }
        }
        Item::Thing(thing) => match thing {
            Thing::Stick => vec![(Line([3.5, 13.0, 12.5, 3.0], 1.9), HANDLE * 1.5)],
            Thing::Coal => vec![
                (Disc([6.6, 9.4, 4.6, 3.8]), DARK * 1.6),
                (Disc([10.0, 6.8, 3.6, 3.6]), DARK * 2.4),
            ],
            Thing::CopperIngot => ingot(COPPER),
            Thing::IronIngot => ingot(IRON),
            Thing::SteelIngot => ingot(STEEL),
            Thing::Diamond => vec![
                (Gem([8.0, 8.0, 6.4]), DIAMOND),
                (Gem([7.0, 6.6, 2.6]), DIAMOND * 1.5),
            ],
            Thing::Leather => vec![
                (Box([3.5, 4.0, 12.5, 12.5]), HIDE),
                (Disc([3.5, 4.0, 2.0, 2.0]), HIDE),
                (Disc([12.5, 4.0, 2.0, 2.0]), HIDE),
                (Disc([3.5, 12.4, 2.0, 2.0]), HIDE),
                (Disc([12.5, 12.4, 2.0, 2.0]), HIDE),
            ],
            Thing::Chitin => vec![
                (Disc([8.0, 8.0, 6.0, 5.0]), CHITIN),
                (Line([8.0, 3.0, 8.0, 13.0], 1.2), CHITIN * 0.4),
                (Disc([5.4, 6.4, 1.4, 1.6]), CHITIN * 2.4),
            ],
            Thing::Wool => vec![
                (Disc([6.0, 8.6, 4.2, 4.2]), Vec3::new(0.7, 0.64, 0.52)),
                (Disc([10.2, 7.2, 4.0, 3.8]), Vec3::new(0.78, 0.72, 0.6)),
                (Disc([8.6, 11.0, 3.6, 2.8]), Vec3::new(0.66, 0.6, 0.48)),
            ],
            Thing::Feather => vec![
                (Line([5.0, 11.0, 12.0, 4.0], 4.6), Vec3::new(0.5, 0.26, 0.12)),
                (Line([2.5, 13.5, 12.5, 3.5], 0.9), BONE),
            ],
            Thing::Bow => vec![
                (Line([3.0, 3.0, 13.0, 13.0], 0.8), BONE),
                (Line([3.0, 3.0, 9.0, 3.4], 1.8), HANDLE * 1.5),
                (Line([9.0, 3.4, 12.6, 7.0], 2.2), HANDLE * 1.5),
                (Line([12.6, 7.0, 13.0, 13.0], 1.8), HANDLE * 1.5),
            ],
            Thing::Arrow => vec![
                (Line([3.5, 12.5, 11.0, 5.0], 1.2), HANDLE * 1.6),
                (Gem([12.0, 4.0, 2.6]), Tier::Stone.color() * 1.4),
                (Line([2.6, 10.6, 5.4, 13.4], 2.0), Vec3::new(0.5, 0.26, 0.12)),
            ],
            Thing::Apple => vec![
                (Disc([6.2, 9.0, 3.8, 4.4]), Vec3::new(0.6, 0.05, 0.03)),
                (Disc([9.8, 9.0, 3.8, 4.4]), Vec3::new(0.6, 0.05, 0.03)),
                (Line([8.0, 5.5, 8.8, 2.5], 1.1), HANDLE),
                (Disc([11.0, 3.4, 2.0, 1.1]), Vec3::new(0.12, 0.4, 0.06)),
            ],
            Thing::Honey => vec![
                (Box([4.0, 4.6, 12.0, 14.0]), Vec3::new(0.85, 0.4, 0.03)),
                (Box([5.0, 2.4, 11.0, 5.0]), HANDLE * 1.8),
                (Box([5.4, 7.0, 7.0, 12.0]), Vec3::new(1.0, 0.7, 0.2)),
            ],
            Thing::RawBeef => meat(Vec3::new(0.5, 0.06, 0.05)),
            Thing::Steak => meat(Vec3::new(0.2, 0.08, 0.035)),
            Thing::RawMutton => meat(Vec3::new(0.55, 0.14, 0.12)),
            Thing::RoastMutton => meat(Vec3::new(0.26, 0.12, 0.05)),
            Thing::RawChicken => meat(Vec3::new(0.7, 0.42, 0.32)),
            Thing::RoastChicken => meat(Vec3::new(0.45, 0.2, 0.05)),
            Thing::RawFish | Thing::GrilledFish => {
                let color = if thing == Thing::RawFish {
                    Vec3::new(0.2, 0.36, 0.42)
                } else {
                    Vec3::new(0.34, 0.17, 0.06)
                };
                vec![
                    (Gem([12.6, 8.0, 2.9]), color * 0.8),
                    (Disc([7.0, 8.0, 5.4, 3.3]), color),
                    (Disc([4.2, 7.2, 0.9, 0.9]), DARK),
                ]
            }
        },
    }
}

/// Draws an item that is 16 of its own pixels wide.
pub fn draw_icon(hud: &mut Hud, middle: Vec2, pixel: f32, item: Item) {
    if let Item::Block(block) = item {
        hud.block(middle, pixel * 8.0, block);
        return;
    }
    let shapes = shapes(item);
    // Every one of its pixels gets split up, if there's room for that on the screen.
    let fine = (pixel.round() as i32).clamp(1, 2);
    let corner = middle - 8.0 * pixel;
    let pixel = pixel / fine as f32;
    let top = |x: i32, y: i32| {
        let point = (Vec2::new(x as f32, y as f32) + 0.5) / fine as f32;
        shapes.iter().rposition(|(shape, _)| shape.covers(point))
    };
    for y in 0..16 * fine {
        // Neighbours of the same colour become one rectangle.
        let mut run: Option<(i32, Vec3)> = None;
        for x in 0..=16 * fine {
            let color = top(x, y).filter(|_| x < 16 * fine).map(|i| {
                // Lit from the top left, like the blocks.
                let light = if top(x - 1, y - 1).is_none() {
                    1.35
                } else if top(x + 1, y + 1).is_none() {
                    0.5
                } else {
                    1.0
                };
                shapes[i].1 * light
            });
            if run.map(|(_, color)| color) == color {
                continue;
            }
            if let Some((start, color)) = run {
                let place = corner + Vec2::new(start as f32, y as f32) * pixel;
                hud.rectangle(place, Vec2::new((x - start) as f32, 1.0) * pixel, color.extend(1.0));
            }
            run = color.map(|color| (x, color));
        }
    }
}

/// Adds what someone holds. In `hand`, the item points up from the grip, with its edge forward.
pub fn add_model(mesh: &mut MeshData, hand: Mat4, item: Item, daylight: f32) {
    let mut add = |a: [f32; 3], b: [f32; 3], texture: Texture| {
        mesh.add_box(hand, Vec3::from(a), Vec3::from(b), [texture; 6], daylight);
    };
    match item {
        Item::Block(block) => {
            let sides = [IVec3::X, IVec3::NEG_X, IVec3::Y, IVec3::NEG_Y, IVec3::Z, IVec3::NEG_Z];
            let textures = sides.map(|side| block.texture(side).map_or(0, |layer| layer.number()));
            let (a, b) = (Vec3::new(-0.13, -0.02, -0.13), Vec3::new(0.13, 0.24, 0.13));
            mesh.add_shape(hand, a, b, textures, daylight, 0.0);
        }
        Item::Tool(kind, tier) => {
            let metal = tier.texture();
            if kind == ToolKind::Sword {
                add([-0.025, -0.1, -0.025], [0.025, 0.12, 0.025], Texture::Bark);
                add([-0.035, 0.12, -0.13], [0.035, 0.16, 0.13], Texture::Bark);
                add([-0.015, 0.16, -0.05], [0.015, 0.8, 0.05], metal);
                add([-0.014, 0.8, -0.03], [0.014, 0.88, 0.03], metal);
                return;
            }
            add([-0.028, -0.12, -0.028], [0.028, 0.6, 0.028], Texture::Bark);
            match kind {
                ToolKind::Pickaxe => {
                    add([-0.04, 0.54, -0.16], [0.04, 0.63, 0.16], metal);
                    add([-0.03, 0.47, -0.3], [0.03, 0.58, -0.16], metal);
                    add([-0.03, 0.47, 0.16], [0.03, 0.58, 0.3], metal);
                }
                ToolKind::Axe => {
                    add([-0.035, 0.42, -0.17], [0.035, 0.6, 0.06], metal);
                    add([-0.02, 0.36, -0.27], [0.02, 0.65, -0.17], metal);
                }
                _ => {
                    add([-0.1, 0.5, -0.02], [0.1, 0.76, 0.02], metal);
                    add([-0.06, 0.76, -0.018], [0.06, 0.82, 0.018], metal);
                }
            }
        }
        Item::Thing(Thing::Bow) => {
            add([-0.02, -0.12, -0.06], [0.02, 0.12, -0.02], Texture::Bark);
            add([-0.018, 0.12, -0.04], [0.018, 0.34, 0.0], Texture::Planks);
            add([-0.018, -0.34, -0.04], [0.018, -0.12, 0.0], Texture::Planks);
            add([-0.015, 0.34, -0.01], [0.015, 0.42, 0.05], Texture::Planks);
            add([-0.015, -0.42, -0.01], [0.015, -0.34, 0.05], Texture::Planks);
            add([-0.004, -0.42, 0.045], [0.004, 0.42, 0.053], Texture::Horn);
        }
        Item::Thing(Thing::Stick | Thing::Arrow) => {
            add([-0.02, -0.12, -0.02], [0.02, 0.45, 0.02], Texture::Bark);
        }
        Item::Armor(_, plate) => add([-0.13, 0.0, -0.13], [0.13, 0.22, 0.13], plate.texture()),
        Item::Thing(thing) => {
            let texture = match thing {
                Thing::Coal => Texture::Obsidian,
                Thing::CopperIngot => Texture::CopperMetal,
                Thing::IronIngot => Texture::IronMetal,
                Thing::SteelIngot => Texture::SteelMetal,
                Thing::Diamond => Texture::DiamondEdge,
                Thing::Chitin => Texture::Chitin,
                Thing::Wool => Texture::Wool,
                Thing::Feather => Texture::HenFeathers,
                Thing::Apple | Thing::RawBeef | Thing::RawMutton => Texture::HenComb,
                Thing::Honey => Texture::Sulfur,
                Thing::RawChicken => Texture::CowMuzzle,
                Thing::RawFish => Texture::FishSide,
                _ => Texture::Hide,
            };
            add([-0.08, 0.0, -0.08], [0.08, 0.15, 0.08], texture);
        }
    }
}

/// Colour of the bar that shows how worn something is, from full to broken.
pub fn wear_color(left: f32) -> Vec4 {
    Vec4::new(0.8 * (1.0 - left) + 0.05, 0.6 * left + 0.05, 0.05, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every item there is, apart from blocks.
    fn all() -> impl Iterator<Item = Item> {
        let tools = ToolKind::ALL.into_iter().flat_map(|kind| Tier::ALL.map(|tier| Item::Tool(kind, tier)));
        let armor = Piece::ALL.into_iter().flat_map(|piece| Plate::ALL.map(|plate| Item::Armor(piece, plate)));
        tools.chain(armor).chain(Thing::ALL.map(Item::Thing))
    }

    #[test]
    fn items_survive_being_written_down_and_all_have_icons() {
        let parts = Part::ALL.map(|part| Item::Block(Block::Part(part, part.fresh())));
        for item in all().chain(save::BLOCKS.map(Item::Block)).chain(parts) {
            let bytes = item.encode();
            assert_eq!(Item::decode(&mut Reader::new(&bytes)), Some(item));
            let mut hud = Hud::new(glam::UVec2::new(1280, 720));
            draw_icon(&mut hud, Vec2::splat(100.0), 2.0, item);
            assert!(!hud.vertices.is_empty() || item == Item::Block(Block::Air), "{item:?}");
        }
        assert_eq!(Item::decode(&mut Reader::new(&[1, 9, 0])), None);
    }

    #[test]
    fn everything_can_be_reached_from_bare_hands() {
        // Starts with nothing, and keeps digging and making whatever has become possible.
        let mut have: Vec<Item> = Vec::new();
        let mut random = 5;
        for kind in Kind::ALL {
            for _ in 0..50 {
                have.extend(loot(kind, Genes::PLAIN, &mut random).into_iter().map(|(item, _)| item));
            }
        }
        // Loot shouldn't hide that something can't be made.
        have.retain(|item| !matches!(item, Item::Thing(Thing::Coal | Thing::Stick | Thing::Arrow)));
        for _ in 0..30 {
            for block in save::BLOCKS {
                let hands = have.clone().into_iter().map(Some).chain([None]);
                for held in hands {
                    have.extend(drops(block, held, &mut random).map(|(item, _)| item));
                }
            }
            for recipe in recipes() {
                let is_near = recipe.at.is_none_or(|at| have.contains(&at.into()));
                let has_all = recipe.needs.iter().all(|(need, _)| have.iter().any(|&item| need.accepts(item)));
                if is_near && has_all {
                    have.push(recipe.makes.0);
                }
            }
            let mut unique = Vec::new();
            for item in have {
                if !unique.contains(&item) {
                    unique.push(item);
                }
            }
            have = unique;
        }
        let parts = Part::ALL.into_iter().filter(|part| *part != Part::PistonArm && !part.is_gate());
        for item in all().chain(parts.map(|part| Item::Block(Block::Part(part, part.fresh())))) {
            assert!(have.contains(&item), "there's no way to get a {}", item.name());
        }
    }

    #[test]
    fn better_tools_are_better() {
        let pick = |tier| Some(Item::Tool(ToolKind::Pickaxe, tier));
        for pair in Tier::ALL.windows(2) {
            assert!(dig_seconds(Block::Stone, pick(pair[1])) < dig_seconds(Block::Stone, pick(pair[0])));
            let sword = |tier| Item::Tool(ToolKind::Sword, tier).damage();
            assert!(sword(pair[1]) > sword(pair[0]) && sword(pair[0]) > FIST);
        }
        assert_eq!(drops(Block::Stone, None, &mut 1), None);
        assert_eq!(drops(Block::DiamondOre, pick(Tier::Copper), &mut 1), None);
        assert!(drops(Block::DiamondOre, pick(Tier::Iron), &mut 1).is_some());
        let full: f32 = Piece::ALL.map(|piece| Item::Armor(piece, Plate::Steel).protection()).iter().sum();
        assert!((0.75..0.85).contains(&full));
    }
}
