//! Playing in someone else's world. Everything happens on the host's computer, which tells the
//! guests what changed. A guest makes the same land from the same seed, so only the differences
//! have to be sent.
//!
//! What guests do shows up on their own screen right away. Until the host has had its say, news
//! about those positions is ignored, because it's older than what they just did.

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    env, fs,
    io::Write,
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use glam::{IVec2, IVec3, Vec2, Vec3};

use crate::{
    board::Board,
    body::Glide,
    camera::Camera,
    chat,
    chunk::{Block, HEIGHT, SIZE},
    disasters::{self, Disasters},
    eruptions::{Chambers, Eruptions, Sight},
    hotbar::Hotbar,
    items::{Item, Plate},
    life::Survivor,
    mesh::MeshData,
    cosmos::Address,
    evolution::Genes,
    mobs::{Herds, Kind, Mobs, Sighting},
    mods,
    net::{Event, HOST, Link, PeerId, spaced_code},
    player::{Gear, Player},
    save::{self, Reader, Save, put_mod_blocks, put_u32},
    shape::{CELLS, Remains},
    sound::Effect,
    spirits::TOP_SPEED,
    storms::{Forecast, Storms},
    planet::History,
    techniques::{Order, Overview, Tension, Workings},
    vehicles::{self, Vehicles},
    mats::{Bed, Mats},
    world::{Change, World, bite},
};

/// Has to go up whenever the messages change, or the land that comes from a seed.
const VERSION: u32 = 16;
/// Players in one world, including the host.
const MOST_PLAYERS: usize = 8;
/// Longest name of a player, in letters.
pub const MAX_NAME: usize = 16;

/// Seconds between telling others where everyone is, and what has changed.
const SNAPSHOT_INTERVAL: f32 = 1.0 / 15.0;
const CHANGES_INTERVAL: f32 = 0.1;
/// Seconds between telling everyone about one bed of mats near them. In between, they work out
/// for themselves how it goes on.
const MATS_INTERVAL: f32 = 0.35;
/// Water and lava only get told about every so many times, as they never stop moving.
const LIQUIDS_EVERY: u32 = 3;
/// How far away guests can change things, in blocks. The host sees them a moment late, so this
/// has some room to spare.
const REACH: f32 = 26.0;
/// How far from the middle of the world anyone can be, in blocks.
const FURTHEST: i32 = 2_000_000;
/// Seconds that something waits for the land it's about to load.
const PATIENCE: f32 = 10.0;
/// Most things one guest can have waiting, and most animals that one can see.
const MOST_WAITING: usize = 1000;
const MOST_ANIMALS: usize = 300;
/// Steps per block in the positions of animals.
const FINENESS: f32 = 128.0;
/// How close someone has to be to a logic board to see its wires light up, and to a vehicle to do
/// anything with it, in blocks.
const BOARDS_SEEN_FROM: f32 = 16.0;
const RIDE_REACH: f32 = 12.0;
/// Most vehicles that one can see.
const MOST_VEHICLES: u32 = 100;
/// Seconds between fresh looks at how much daylight reaches someone.
const LIGHT_INTERVAL: f32 = 0.4;
const EYE_HEIGHT: f32 = 1.62;
/// Most damage that a guest can say it did in one go.
const STRONGEST_BLOW: u8 = 60;

/// Sounds of blocks, by the number they're sent with.
const KNOCKS: [Effect; 18] = [
    Effect::Stone,
    Effect::Soil,
    Effect::Sand,
    Effect::Wood,
    Effect::Leaves,
    Effect::Glass,
    Effect::Splash,
    Effect::Hiss,
    Effect::Gravel,
    Effect::Snow,
    Effect::StoneStep,
    Effect::SoilStep,
    Effect::SandStep,
    Effect::GravelStep,
    Effect::SnowStep,
    Effect::WoodStep,
    Effect::LeavesStep,
    Effect::GlassStep,
];

/// The parts of the game that playing together has to do with.
pub struct Stage<'a> {
    pub world: &'a mut World,
    pub mobs: &'a mut Mobs,
    pub vehicles: &'a mut Vehicles,
    pub eruptions: &'a mut Eruptions,
    pub disasters: &'a mut Disasters,
    pub storms: &'a mut Storms,
    pub workings: &'a mut Workings,
    pub mats: &'a mut Mats,
    pub time_of_day: &'a mut f32,
    pub player: &'a Player,
    pub camera: &'a Camera,
}

/// Something that happened, to be shown or heard.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Strike(Vec3),
    Blast(Vec3),
    Steam(Vec3),
    /// The sound of a block, and how loud it is.
    Knock(Vec3, Effect, f32),
    Tell(String),
    /// Someone's name, and what they said in the chat.
    Say(String, String),
    /// A blow from a monster, with where it stood.
    Hurt(f32, Vec3),
    /// Something that this player gets for a kill.
    Loot(Item, u16),
    /// A stone that a monster threw, with its speed.
    Throw(Vec3, Vec3),
    /// This is the planet that everyone is on now, this many million years from the present, and
    /// nothing is as it was.
    Land(Address, f64),
    /// Someone's technique pushed this player, with the speed that it gave them.
    Shove(Vec3),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    position: Vec3,
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    swings: u8,
    gear: Gear,
    /// The way the seat faces that they're in, if any, and the vehicle that a guest drives.
    seat: Option<f32>,
    drives: Option<vehicles::Sight>,
}

impl Pose {
    fn of(player: &Player, camera: &Camera) -> Self {
        Self {
            position: player.position(),
            yaw: camera.yaw(),
            pitch: camera.pitch(),
            on_ground: player.is_on_ground(),
            swings: player.swings(),
            seat: player.seat,
            drives: None,
            gear: Gear {
                // Others may not know blocks from mods by the same number.
                held: player.gear.held.filter(|item| !matches!(item, Item::Block(Block::Mod(_)))),
                ..player.gear
            },
        }
    }

    fn eye(&self) -> Vec3 {
        self.position + Vec3::Y * EYE_HEIGHT
    }
}

/// Something that a guest did.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Dig(IVec3),
    /// With the cell that was hit.
    Chisel(IVec3),
    Place(IVec3, Block),
    Ignite(IVec3),
    /// Prodded an animal.
    Prod(u32),
    /// Hit an animal or monster, with the damage.
    Hit(u32, u8),
    /// Woke up a volcano.
    Wake,
    /// Flipped a switch or pressed a button.
    Press(IVec3),
    /// Turned a sensor to its next setting, or to the one before.
    Tune(IVec3, bool),
    /// Wired up a logic board.
    Wire(IVec3, Board),
    /// Unfolded a vehicle, facing some way.
    Park(vehicles::Kind, IVec3, f32),
    /// Wants to get into a vehicle, or out of the one they're in.
    Ride(u32),
    GetOut,
    /// Folded up a vehicle, or put coal in it.
    PackUp(u32),
    Refuel(u32),
    /// Said something in the chat.
    Say(String),
    /// Used a technique, by its number, looking some way. The host works out what comes of it.
    Cast(u8, Vec3),
    /// Sent their spirit away.
    Dismiss,
}

impl Action {
    /// The block it's about.
    fn target(&self) -> Option<IVec3> {
        match *self {
            Action::Dig(pos)
            | Action::Place(pos, _)
            | Action::Ignite(pos)
            | Action::Press(pos)
            | Action::Tune(pos, _)
            | Action::Wire(pos, _)
            | Action::Park(_, pos, _) => Some(pos),
            Action::Chisel(cell) => Some(cell.div_euclid(IVec3::splat(CELLS))),
            _ => None,
        }
    }

    /// Every block it might change.
    fn spots(&self) -> Vec<IVec3> {
        match *self {
            Action::Dig(pos) | Action::Place(pos, _) | Action::Wire(pos, _) => vec![pos],
            Action::Chisel(cell) => bite(cell).into_keys().collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, PartialEq)]
enum GuestMessage {
    Hello {
        version: u32,
        mods: u64,
        name: String,
    },
    Pose(u32, Pose),
    Act(u32, Action),
}

#[derive(Debug, PartialEq)]
enum HostMessage {
    /// Has to stay the first one, so that every version understands it.
    Refuse(String),
    Welcome {
        clock: f64,
        forecast: Forecast,
        /// The world, just as it would be on disk.
        save: Vec<u8>,
    },
    Joined(PeerId, String),
    Left(PeerId),
    /// The number of the guest's last action that this takes into account comes first.
    Changes(u32, Vec<Change>),
    Embers(Vec<(IVec3, u8)>),
    /// What's on a logic board now.
    Board(IVec3, Board),
    /// A bed of mats, as it is right now.
    Mat(Bed),
    Snapshot(Snapshot),
    News(News),
}

/// Where everyone is at some moment.
#[derive(Debug, PartialEq)]
struct Snapshot {
    number: u32,
    /// Number of the guest's last pose that has arrived.
    echo: u32,
    time_of_day: f32,
    day_speed: f32,
    clock: f64,
    forecast: Forecast,
    eruption: Option<Sight>,
    disaster: Option<disasters::Sight>,
    players: Vec<(PeerId, Pose)>,
    /// Positions of animals are relative to this.
    near: Vec3,
    animals: Vec<Sighting>,
    vehicles: Vec<vehicles::Sight>,
    /// Techniques at work, spirits, and the guest's own strain.
    workings: Overview,
}

fn put_f32s(bytes: &mut Vec<u8>, numbers: impl IntoIterator<Item = f32>) {
    for number in numbers {
        bytes.extend(number.to_le_bytes());
    }
}

fn put_pos(bytes: &mut Vec<u8>, pos: IVec3) {
    for number in pos.to_array() {
        bytes.extend(number.to_le_bytes());
    }
}

fn put_text(bytes: &mut Vec<u8>, text: &str) {
    let text: String = text.chars().filter(char::is_ascii).take(255).collect();
    bytes.push(text.len() as u8);
    bytes.extend(text.as_bytes());
}

fn put_pose(bytes: &mut Vec<u8>, pose: &Pose) {
    put_f32s(bytes, pose.position.to_array().into_iter().chain([pose.yaw, pose.pitch]));
    bytes.extend([pose.on_ground as u8, pose.swings, pose.gear.held.is_some() as u8]);
    if let Some(held) = pose.gear.held {
        bytes.extend(held.encode());
    }
    bytes.extend(pose.gear.armor.map(|plate| plate.map_or(0, |plate| plate as u8 + 1)));
    bytes.extend([pose.seat.is_some() as u8, pose.drives.is_some() as u8]);
    put_f32s(bytes, pose.seat);
    if let Some(sight) = &pose.drives {
        sight.put(bytes);
    }
}

fn put_blocks(bytes: &mut Vec<u8>, blocks: impl Iterator<Item = Block>) {
    let numbers: BTreeSet<u8> = blocks
        .filter_map(|block| match block {
            Block::Mod(number) => Some(number),
            _ => None,
        })
        .collect();
    put_mod_blocks(bytes, numbers);
}

fn i32_from(reader: &mut Reader) -> Option<i32> {
    reader.take().map(i32::from_le_bytes)
}

fn is_in_range(number: i32) -> bool {
    (-FURTHEST..=FURTHEST).contains(&number)
}

fn pos_from(reader: &mut Reader) -> Option<IVec3> {
    let pos = IVec3::new(i32_from(reader)?, i32_from(reader)?, i32_from(reader)?);
    (is_in_range(pos.x) && is_in_range(pos.z) && (0..HEIGHT).contains(&pos.y)).then_some(pos)
}

fn point_from(reader: &mut Reader) -> Option<Vec3> {
    let point = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
    (point.abs().max_element() <= FURTHEST as f32).then_some(point)
}

fn pose_from(reader: &mut Reader) -> Option<Pose> {
    let position = point_from(reader)?;
    let (yaw, pitch) = (reader.f32()?, reader.f32()?);
    let [on_ground, swings, holds] = reader.take()?;
    let held = if holds == 0 { None } else { Some(Item::decode(reader)?) };
    let armor = reader.take::<4>()?.map(|number| {
        let number = usize::from(number).checked_sub(1)?;
        Plate::ALL.get(number).copied()
    });
    let [sits, drives] = reader.take()?;
    let seat = if sits == 0 { None } else { Some(reader.f32()? % std::f32::consts::TAU) };
    let drives = if drives == 0 { None } else { Some(vehicle_from(reader)?) };
    Some(Pose {
        seat,
        drives,
        position,
        yaw: yaw % std::f32::consts::TAU,
        pitch,
        on_ground: on_ground != 0,
        swings,
        gear: Gear { held, armor },
    })
}

fn vehicle_from(reader: &mut Reader) -> Option<vehicles::Sight> {
    let is_near = |sight: &vehicles::Sight| sight.position.abs().max_element() <= FURTHEST as f32;
    vehicles::Sight::read(reader).filter(is_near)
}

fn forecast_from(reader: &mut Reader) -> Option<Forecast> {
    let [number] = reader.take()?;
    Forecast::ALL.get(number as usize).copied()
}

fn number_of(forecast: Forecast) -> u8 {
    let number = Forecast::ALL.iter().position(|&other| other == forecast);
    number.expect("every forecast has a number") as u8
}

fn clock_from(reader: &mut Reader) -> Option<f64> {
    let clock = f64::from_le_bytes(reader.take()?);
    (0.0..1e12).contains(&clock).then_some(clock)
}

impl GuestMessage {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        match self {
            GuestMessage::Hello { version, mods, name } => {
                bytes.push(0);
                put_u32(&mut bytes, *version);
                bytes.extend(mods.to_le_bytes());
                put_text(&mut bytes, name);
            }
            GuestMessage::Pose(number, pose) => {
                bytes.push(1);
                put_u32(&mut bytes, *number);
                put_pose(&mut bytes, pose);
            }
            GuestMessage::Act(number, action) => {
                bytes.push(2);
                put_u32(&mut bytes, *number);
                match *action {
                    Action::Wire(pos, ref board) => {
                        bytes.push(8);
                        put_pos(&mut bytes, pos);
                        board.put(&mut bytes);
                    }
                    Action::Park(kind, pos, yaw) => {
                        bytes.extend([9, kind as u8]);
                        put_pos(&mut bytes, pos);
                        put_f32s(&mut bytes, [yaw]);
                    }
                    Action::Ride(id) => {
                        bytes.push(10);
                        put_u32(&mut bytes, id);
                    }
                    Action::Say(ref text) => {
                        bytes.push(15);
                        put_text(&mut bytes, text);
                    }
                    Action::Cast(number, heading) => {
                        bytes.extend([16, number]);
                        put_f32s(&mut bytes, heading.to_array());
                    }
                    Action::Dismiss => bytes.push(17),
                    Action::GetOut => bytes.push(11),
                    Action::PackUp(id) => {
                        bytes.push(12);
                        put_u32(&mut bytes, id);
                    }
                    Action::Refuel(id) => {
                        bytes.push(13);
                        put_u32(&mut bytes, id);
                    }
                    Action::Dig(pos) => {
                        bytes.push(0);
                        put_pos(&mut bytes, pos);
                    }
                    Action::Chisel(cell) => {
                        bytes.push(1);
                        put_pos(&mut bytes, cell);
                    }
                    Action::Place(pos, block) => {
                        bytes.push(2);
                        put_pos(&mut bytes, pos);
                        put_blocks(&mut bytes, [block].into_iter());
                        bytes.extend(save::encode_block(block));
                    }
                    Action::Ignite(pos) => {
                        bytes.push(3);
                        put_pos(&mut bytes, pos);
                    }
                    Action::Prod(id) => {
                        bytes.push(4);
                        put_u32(&mut bytes, id);
                    }
                    Action::Wake => bytes.push(5),
                    Action::Tune(pos, is_back) => {
                        bytes.extend([14, is_back as u8]);
                        put_pos(&mut bytes, pos);
                    }
                    Action::Press(pos) => {
                        bytes.push(7);
                        put_pos(&mut bytes, pos);
                    }
                    Action::Hit(id, damage) => {
                        bytes.push(6);
                        put_u32(&mut bytes, id);
                        bytes.push(damage);
                    }
                }
            }
        }
        bytes
    }

    /// Gives nothing if there's anything wrong with it.
    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader::new(bytes);
        let message = match reader.take()? {
            // Whatever comes after the version may be different in another one.
            [0] => {
                let version = reader.u32()?;
                let mods = u64::from_le_bytes(reader.take()?);
                let name = reader.text()?.to_string();
                GuestMessage::Hello { version, mods, name }
            }
            [1] => GuestMessage::Pose(reader.u32()?, pose_from(&mut reader)?),
            [2] => {
                let number = reader.u32()?;
                let action = match reader.take()? {
                    [0] => Action::Dig(pos_from(&mut reader)?),
                    [1] => {
                        let mut part = || i32_from(&mut reader);
                        let cell = IVec3::new(part()?, part()?, part()?);
                        let most = FURTHEST * CELLS;
                        let is_good = cell.x.checked_abs()? <= most
                            && cell.z.checked_abs()? <= most
                            && (0..HEIGHT * CELLS).contains(&cell.y);
                        is_good.then_some(Action::Chisel(cell))?
                    }
                    [2] => {
                        let pos = pos_from(&mut reader)?;
                        reader.mod_blocks()?;
                        Action::Place(pos, reader.block()?)
                    }
                    [3] => Action::Ignite(pos_from(&mut reader)?),
                    [4] => Action::Prod(reader.u32()?),
                    [5] => Action::Wake,
                    [7] => Action::Press(pos_from(&mut reader)?),
                    [6] => {
                        let id = reader.u32()?;
                        let [damage] = reader.take()?;
                        Action::Hit(id, damage.min(STRONGEST_BLOW))
                    }
                    [8] => Action::Wire(pos_from(&mut reader)?, Board::read(&mut reader)?),
                    [9] => {
                        let [kind] = reader.take()?;
                        let kind = *vehicles::Kind::ALL.get(kind as usize)?;
                        let pos = pos_from(&mut reader)?;
                        Action::Park(kind, pos, reader.f32()? % std::f32::consts::TAU)
                    }
                    [10] => Action::Ride(reader.u32()?),
                    [11] => Action::GetOut,
                    [16] => {
                        let [number] = reader.take()?;
                        Action::Cast(number, point_from(&mut reader)?)
                    }
                    [17] => Action::Dismiss,
                    [15] => Action::Say(chat::tidy(reader.text()?)),
                    [12] => Action::PackUp(reader.u32()?),
                    [13] => Action::Refuel(reader.u32()?),
                    [14] => {
                        let [is_back] = reader.take()?;
                        Action::Tune(pos_from(&mut reader)?, is_back != 0)
                    }
                    _ => return None,
                };
                GuestMessage::Act(number, action)
            }
            _ => return None,
        };
        Some(message)
    }
}

impl HostMessage {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        match self {
            HostMessage::Refuse(reason) => {
                bytes.push(0);
                put_text(&mut bytes, reason);
            }
            HostMessage::Welcome { clock, forecast, save } => {
                bytes.push(1);
                bytes.extend(clock.to_le_bytes());
                bytes.push(number_of(*forecast));
                bytes.extend(save);
            }
            HostMessage::Joined(id, name) => {
                bytes.push(2);
                put_u32(&mut bytes, *id);
                put_text(&mut bytes, name);
            }
            HostMessage::Left(id) => {
                bytes.push(3);
                put_u32(&mut bytes, *id);
            }
            HostMessage::Changes(number, changes) => {
                bytes.push(4);
                put_u32(&mut bytes, *number);
                let blocks = changes.iter().map(|change| change.block);
                let remains = changes.iter().filter_map(|change| change.remains);
                put_blocks(&mut bytes, blocks.chain(remains.map(|remains| remains.block)));
                put_u32(&mut bytes, changes.len() as u32);
                for change in changes {
                    put_pos(&mut bytes, change.pos);
                    bytes.extend(save::encode_block(change.block));
                    bytes.push(change.remains.is_some() as u8);
                    if let Some(remains) = change.remains {
                        bytes.extend(save::encode_block(remains.block));
                        bytes.extend(remains.cells.to_le_bytes());
                    }
                }
            }
            HostMessage::Embers(embers) => {
                bytes.push(5);
                put_u32(&mut bytes, embers.len() as u32);
                for &(pos, ember) in embers {
                    put_pos(&mut bytes, pos);
                    bytes.push(ember);
                }
            }
            HostMessage::Board(pos, board) => {
                bytes.push(8);
                put_pos(&mut bytes, *pos);
                board.put(&mut bytes);
            }
            HostMessage::Mat(bed) => {
                bytes.push(9);
                bed.put(&mut bytes);
            }
            HostMessage::Snapshot(snapshot) => {
                bytes.push(6);
                snapshot.put(&mut bytes);
            }
            HostMessage::News(news) => {
                bytes.push(7);
                let (kind, point) = match news {
                    News::Strike(point) => (0, point),
                    News::Blast(point) => (1, point),
                    News::Steam(point) => (2, point),
                    News::Knock(point, ..) => (3, point),
                    News::Tell(text) => {
                        bytes.push(4);
                        put_text(&mut bytes, text);
                        return bytes;
                    }
                    News::Say(name, text) => {
                        bytes.push(8);
                        put_text(&mut bytes, name);
                        put_text(&mut bytes, text);
                        return bytes;
                    }
                    News::Land(address, age) => {
                        bytes.push(9);
                        address.put(&mut bytes);
                        bytes.extend(age.to_le_bytes());
                        return bytes;
                    }
                    News::Shove(speed) => {
                        bytes.push(10);
                        put_f32s(&mut bytes, speed.to_array());
                        return bytes;
                    }
                    News::Hurt(damage, from) => {
                        bytes.push(5);
                        put_f32s(&mut bytes, [*damage].into_iter().chain(from.to_array()));
                        return bytes;
                    }
                    News::Loot(item, count) => {
                        bytes.push(6);
                        bytes.extend(item.encode());
                        bytes.extend(count.to_le_bytes());
                        return bytes;
                    }
                    News::Throw(from, velocity) => {
                        bytes.push(7);
                        put_f32s(&mut bytes, from.to_array().into_iter().chain(velocity.to_array()));
                        return bytes;
                    }
                };
                bytes.push(kind);
                put_f32s(&mut bytes, point.to_array());
                if let News::Knock(_, effect, volume) = news {
                    let number = KNOCKS.iter().position(|other| other == effect);
                    bytes.push(number.unwrap_or(0) as u8);
                    put_f32s(&mut bytes, [*volume]);
                }
            }
        }
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader::new(bytes);
        let message = match reader.take()? {
            [0] => HostMessage::Refuse(reader.text()?.to_string()),
            [1] => HostMessage::Welcome {
                clock: clock_from(&mut reader)?,
                forecast: forecast_from(&mut reader)?,
                save: reader.rest().to_vec(),
            },
            [2] => HostMessage::Joined(reader.u32()?, reader.text()?.to_string()),
            [3] => HostMessage::Left(reader.u32()?),
            [4] => {
                let number = reader.u32()?;
                reader.mod_blocks()?;
                let mut changes = Vec::new();
                for _ in 0..reader.u32()? {
                    let (pos, block) = (pos_from(&mut reader)?, reader.block()?);
                    let remains = match reader.take()? {
                        [0] => None,
                        _ => Some(Remains {
                            block: reader.block()?,
                            cells: u64::from_le_bytes(reader.take()?),
                        }),
                    };
                    // Only air and liquids fit into the hollow part.
                    if remains.is_some() && !block.is_see_through() {
                        return None;
                    }
                    changes.push(Change { pos, block, remains });
                }
                HostMessage::Changes(number, changes)
            }
            [5] => {
                let mut embers = Vec::new();
                for _ in 0..reader.u32()? {
                    let pos = pos_from(&mut reader)?;
                    let [ember] = reader.take()?;
                    embers.push((pos, ember));
                }
                HostMessage::Embers(embers)
            }
            [8] => HostMessage::Board(pos_from(&mut reader)?, Board::read(&mut reader)?),
            [9] => HostMessage::Mat(Bed::read(&mut reader)?),
            [6] => HostMessage::Snapshot(Snapshot::from(&mut reader)?),
            [7] => HostMessage::News(match reader.take()? {
                [0] => News::Strike(point_from(&mut reader)?),
                [1] => News::Blast(point_from(&mut reader)?),
                [2] => News::Steam(point_from(&mut reader)?),
                [3] => {
                    let point = point_from(&mut reader)?;
                    let [number] = reader.take()?;
                    let volume = reader.f32()?.clamp(0.0, 1.0);
                    News::Knock(point, *KNOCKS.get(number as usize)?, volume)
                }
                [4] => News::Tell(reader.text()?.to_string()),
                [9] => News::Land(Address::read(&mut reader)?, save::age_from(&mut reader)?),
                [10] => News::Shove(point_from(&mut reader)?.clamp_length_max(50.0)),
                [8] => News::Say(tidy_name(reader.text()?), chat::tidy(reader.text()?)),
                [5] => News::Hurt(reader.f32()?.clamp(0.0, 200.0), point_from(&mut reader)?),
                [6] => News::Loot(Item::decode(&mut reader)?, u16::from_le_bytes(reader.take()?).min(99)),
                [7] => {
                    let (from, velocity) = (point_from(&mut reader)?, point_from(&mut reader)?);
                    News::Throw(from, velocity.clamp_length_max(60.0))
                }
                _ => return None,
            }),
            _ => return None,
        };
        Some(message)
    }
}

impl Snapshot {
    fn put(&self, bytes: &mut Vec<u8>) {
        put_u32(bytes, self.number);
        put_u32(bytes, self.echo);
        put_f32s(bytes, [self.time_of_day, self.day_speed]);
        bytes.extend(self.clock.to_le_bytes());
        bytes.push(number_of(self.forecast));
        bytes.push(self.eruption.is_some() as u8);
        if let Some(sight) = self.eruption {
            for number in [sight.middle.x, sight.middle.y, sight.level] {
                bytes.extend(number.to_le_bytes());
            }
            put_f32s(bytes, [sight.age, sight.fill]);
        }
        bytes.push(self.disaster.is_some() as u8);
        if let Some(sight) = self.disaster {
            let kind = disasters::Kind::ALL.iter().position(|&kind| kind == sight.kind);
            bytes.push(kind.expect("every disaster has a number") as u8);
            put_u32(bytes, sight.shape);
            let (start, heading) = (sight.start, sight.heading);
            put_f32s(bytes, [sight.age, start.x, start.y, heading.x, heading.y]);
        }
        bytes.push(self.players.len() as u8);
        for (id, pose) in &self.players {
            put_u32(bytes, *id);
            put_pose(bytes, pose);
        }
        put_f32s(bytes, self.near.to_array());
        put_u32(bytes, self.animals.len() as u32);
        for animal in &self.animals {
            put_u32(bytes, animal.id);
            let kind = Kind::ALL.iter().position(|&kind| kind == animal.kind);
            let kind = kind.expect("every animal has a number") as u8;
            bytes.push(kind | (animal.is_grazing as u8) << 6 | (animal.on_ground as u8) << 7);
            for number in ((animal.position - self.near) * FINENESS).to_array() {
                bytes.extend((number.round() as i16).to_le_bytes());
            }
            let turn = (animal.yaw / std::f32::consts::TAU).rem_euclid(1.0);
            bytes.push((turn * 256.0) as u8);
            bytes.push((animal.grown * 127.0).round() as u8 | (animal.genes.is_some() as u8) << 7);
            if let Some(genes) = animal.genes {
                bytes.extend(genes.0);
            }
        }
        put_u32(bytes, self.vehicles.len() as u32);
        for vehicle in &self.vehicles {
            vehicle.put(bytes);
        }
        self.workings.put(bytes);
    }

    fn from(reader: &mut Reader) -> Option<Self> {
        let (number, echo) = (reader.u32()?, reader.u32()?);
        let time_of_day = reader.f32()?.rem_euclid(1.0);
        let day_speed = reader.f32()?.max(1.0).min(TOP_SPEED);
        let clock = clock_from(reader)?;
        let forecast = forecast_from(reader)?;
        let eruption = match reader.take()? {
            [0] => None,
            _ => {
                let middle = IVec2::new(i32_from(reader)?, i32_from(reader)?);
                if !is_in_range(middle.x) || !is_in_range(middle.y) {
                    return None;
                }
                let level = i32_from(reader)?.clamp(0, 10_000);
                let (age, fill) = (reader.f32()?, reader.f32()?);
                Some(Sight { middle, age, fill, level })
            }
        };
        let disaster = match reader.take()? {
            [0] => None,
            _ => {
                let [kind] = reader.take()?;
                let kind = *disasters::Kind::ALL.get(kind as usize)?;
                let shape = reader.u32()?;
                let age = reader.f32()?;
                let start = Vec2::new(reader.f32()?, reader.f32()?);
                let heading = Vec2::new(reader.f32()?, reader.f32()?);
                let is_good = (0.0..1000.0).contains(&age)
                    && start.abs().max_element() <= FURTHEST as f32
                    && (0.9..1.1).contains(&heading.length());
                is_good.then_some(Some(disasters::Sight { kind, age, start, heading, shape }))?
            }
        };
        let mut players = Vec::new();
        let [count] = reader.take()?;
        for _ in 0..count {
            players.push((reader.u32()?, pose_from(reader)?));
        }
        let near = point_from(reader)?;
        let mut animals = Vec::new();
        for _ in 0..reader.u32()?.min(MOST_ANIMALS as u32) {
            let id = reader.u32()?;
            let [kind] = reader.take()?;
            let mut part = || Some(i16::from_le_bytes(reader.take()?) as f32 / FINENESS);
            let offset = Vec3::new(part()?, part()?, part()?);
            let [turn] = reader.take()?;
            let [grown] = reader.take()?;
            let genes = if grown & 0x80 != 0 { Some(Genes::read(reader)?) } else { None };
            animals.push(Sighting {
                genes,
                grown: ((grown & 0x7F) as f32 / 127.0).max(0.1),
                id,
                kind: *Kind::ALL.get((kind & 0x3F) as usize)?,
                position: near + offset,
                yaw: turn as f32 / 256.0 * std::f32::consts::TAU,
                is_grazing: kind & 0x40 != 0,
                on_ground: kind & 0x80 != 0,
            });
        }
        let mut vehicles = Vec::new();
        for _ in 0..reader.u32()?.min(MOST_VEHICLES) {
            vehicles.push(vehicle_from(reader)?);
        }
        Some(Self {
            workings: Overview::read(reader)?,
            vehicles,
            number,
            echo,
            time_of_day,
            day_speed,
            clock,
            forecast,
            eruption,
            disaster,
            players,
            near,
            animals,
        })
    }
}

/// Someone who plays on another computer.
pub struct Peer {
    id: PeerId,
    pub name: String,
    pose: Pose,
    player: Player,
    glide: Glide,
    yaw: f32,
    pitch: f32,
    daylight: f32,
    light_timer: f32,
}

impl Peer {
    fn new(id: PeerId, name: String, pose: Pose) -> Self {
        Self {
            id,
            name,
            pose,
            player: Player::new(pose.position),
            glide: Glide::new(pose.position),
            yaw: pose.yaw,
            pitch: pose.pitch,
            daylight: 1.0,
            light_timer: 0.0,
        }
    }

    fn set_pose(&mut self, pose: Pose) {
        if pose.swings != self.pose.swings {
            self.player.swing_arm();
        }
        self.glide.aim(pose.position);
        (self.player.gear, self.player.seat) = (pose.gear, pose.seat);
        self.pose = pose;
    }

    /// Moves along, and gives the sound of a step if it has taken one.
    fn update(&mut self, world: &World, dt: f32) -> Option<News> {
        let position = self.glide.step(dt);
        self.player.follow(position, self.pose.on_ground && self.pose.seat.is_none(), dt);
        let turned = 1.0 - (-18.0 * dt).exp();
        let half = std::f32::consts::PI;
        let turn = (self.pose.yaw - self.yaw + half).rem_euclid(2.0 * half) - half;
        self.yaw += turn * turned;
        self.pitch += (self.pose.pitch - self.pitch) * turned;
        self.light_timer -= dt;
        if self.light_timer <= 0.0 {
            self.light_timer = LIGHT_INTERVAL;
            self.daylight = world.daylight(self.player.eye());
        }
        let ground = world.footing(position).filter(|_| self.player.take_step())?;
        Some(News::Knock(position, Effect::step(ground), 0.17))
    }

    pub fn position(&self) -> Vec3 {
        self.player.position()
    }

    /// Who it is, where their eyes are and which way they look, for a spirit to follow.
    fn outlook(&self) -> (PeerId, Vec3, f32) {
        (self.id, self.player.eye(), self.yaw)
    }

    /// Where its name goes.
    pub fn above_head(&self) -> Vec3 {
        self.player.position() + Vec3::Y * 2.15
    }

    pub fn touches(&self, block: IVec3) -> bool {
        self.player.touches(block)
    }

    pub fn add_to(&self, mesh: &mut MeshData) {
        let camera = Camera::facing(self.player.eye(), self.yaw, self.pitch);
        self.player.add_to(mesh, &camera, self.daylight);
    }
}

/// Makes a name fit for showing to others.
pub fn tidy_name(name: &str) -> String {
    let letters = name.chars().filter(|&letter| save::is_allowed(letter));
    let name: String = letters.take(MAX_NAME).collect();
    name.trim().to_string()
}

fn name_file() -> Option<std::path::PathBuf> {
    save::folder().map(|folder| folder.join("player name.txt"))
}

/// The name that this player used last time, if there was one.
pub fn saved_name() -> Option<String> {
    let name = tidy_name(&fs::read_to_string(name_file()?).ok()?);
    (!name.is_empty()).then_some(name)
}

pub fn remember_name(name: &str) {
    let Some(file) = name_file() else {
        return;
    };
    let folder = file.parent().map_or(Ok(()), fs::create_dir_all);
    if let Err(error) = folder.and_then(|()| fs::write(&file, name)) {
        eprintln!("could not remember the name: {error}");
    }
}

/// Puts some text on the clipboard, and tells whether that worked.
fn copy(text: &str) -> bool {
    let program = if cfg!(windows) {
        "clip"
    } else if cfg!(target_os = "macos") {
        "pbcopy"
    } else if env::var_os("WAYLAND_DISPLAY").is_some() {
        "wl-copy"
    } else {
        "xsel"
    };
    let copying = || {
        let mut command = Command::new(program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Keeps a console window from flashing up.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.stdin(Stdio::piped()).spawn()?;
        // Closing its input is what makes it finish.
        child.stdin.take().map_or(Ok(()), |mut input| input.write_all(text.as_bytes()))?;
        child.wait()
    };
    copying().is_ok_and(|status| status.success())
}

/// One guest, as the host sees it.
struct Seat {
    id: PeerId,
    /// Nothing until it has introduced itself.
    peer: Option<Peer>,
    /// Number of the last pose that arrived.
    last_pose: u32,
    /// What it did that hasn't been carried out yet, and for how long the first one has waited.
    waiting: VecDeque<(u32, Action)>,
    waited: f32,
    /// Number of the last action that was carried out, and the last one it was told about.
    done: u32,
    told: u32,
    /// Positions that it changed, or tried to.
    touched: HashSet<IVec3>,
}

pub struct Host {
    /// Whether guests have to survive as well.
    pub is_survival: bool,
    link: Link,
    name: String,
    seed: u32,
    edition: u32,
    code: Option<String>,
    has_failed: bool,
    seats: Vec<Seat>,
    /// Everything that glows, as the guests know it.
    embers: HashMap<IVec3, u8>,
    changes_timer: f32,
    rounds: u32,
    snapshot_timer: f32,
    snapshots: u32,
    mats_timer: f32,
    /// How many beds of mats everyone has been told about.
    mats_told: usize,
    news: Vec<News>,
}

impl Host {
    pub fn new(link: Link, name: String, seed: u32, edition: u32) -> Self {
        Self {
            is_survival: false,
            link,
            name,
            seed,
            edition,
            code: None,
            has_failed: false,
            seats: Vec::new(),
            embers: HashMap::new(),
            changes_timer: 0.0,
            rounds: 0,
            snapshot_timer: 0.0,
            snapshots: 0,
            mats_timer: 0.0,
            mats_told: 0,
            news: Vec::new(),
        }
    }

    /// Whether it's no use, because nobody can get through.
    pub fn has_failed(&self) -> bool {
        self.has_failed
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// What others have to type to join, once that's possible.
    pub fn invitation(&self) -> Option<String> {
        let code = self.code.as_ref()?;
        Some(format!("FRIENDS CAN JOIN WITH {}", spaced_code(code)))
    }

    /// Puts the code on the clipboard and tells about it.
    pub fn invite(&self) -> String {
        match (&self.code, self.invitation()) {
            (Some(code), Some(invitation)) if copy(&spaced_code(code)) => {
                format!("{invitation} - COPIED")
            }
            (_, Some(invitation)) => invitation,
            _ => "GETTING READY FOR FRIENDS...".to_string(),
        }
    }

    pub fn peers(&self) -> impl Iterator<Item = &Peer> {
        self.seats.iter().filter_map(|seat| seat.peer.as_ref())
    }

    fn send(&self, to: PeerId, message: &HostMessage) {
        self.link.send(to, message.encode().into());
    }

    /// Sends the same to every guest but one.
    fn send_others(&self, but: PeerId, message: &HostMessage) {
        let bytes: Arc<[u8]> = message.encode().into();
        for peer in self.peers().filter(|peer| peer.id != but) {
            self.link.send(peer.id, bytes.clone());
        }
    }

    /// Tells everyone that something happened.
    pub fn shout(&self, news: News) {
        self.send_others(HOST, &HostMessage::News(news));
    }

    /// Tells one guest something, by their place among the others.
    pub fn tell(&self, i: usize, news: News) {
        if let Some(peer) = self.peers().nth(i) {
            self.send(peer.id, &HostMessage::News(news));
        }
    }

    /// Call once per frame. Gives what the host should see and hear of it.
    pub fn update(&mut self, stage: &mut Stage, dt: f32) -> Vec<News> {
        while let Some(event) = self.link.poll() {
            match event {
                Event::Ready { code, .. } => {
                    self.code = Some(code);
                    self.news.push(News::Tell(self.invite()));
                }
                Event::Failed(problem) => {
                    self.has_failed = true;
                    self.news.push(News::Tell(problem.to_string()));
                }
                Event::Opened(id) => self.seats.push(Seat {
                    id,
                    peer: None,
                    last_pose: 0,
                    waiting: VecDeque::new(),
                    waited: 0.0,
                    done: 0,
                    told: 0,
                    touched: HashSet::new(),
                }),
                Event::Message(id, bytes) => self.receive(id, &bytes, stage),
                Event::Closed(id) => self.remove(id),
            }
        }

        // Whoever left doesn't take their seat along.
        stage.vehicles.keep_riders(|who| who == HOST || self.peers().any(|peer| peer.id == who));
        let spots = self.peers().map(|peer| peer.pose.position.floor().as_ivec3());
        stage.world.set_guests(spots.collect());
        for peer in self.seats.iter_mut().filter_map(|seat| seat.peer.as_mut()) {
            self.news.extend(peer.update(stage.world, dt));
        }
        stage.workings.keep_casters(|who| self.peers().any(|peer| peer.id == who));
        let weather = stage.storms.conditions();
        for peer in self.peers() {
            let (world, disasters, eruptions) = (&*stage.world, &*stage.disasters, &*stage.eruptions);
            let feel = || Tension::at(world, &weather, disasters, eruptions, peer.pose.position);
            stage.workings.gather(peer.id, feel, dt);
        }
        let places: Vec<_> = self.peers().map(Peer::outlook).collect();
        stage.workings.move_spirits(&places, dt);
        for i in 0..self.seats.len() {
            self.carry_out(i, stage, dt);
        }

        self.changes_timer += dt;
        if self.changes_timer >= CHANGES_INTERVAL {
            self.changes_timer = 0.0;
            self.rounds = self.rounds.wrapping_add(1);
            self.send_changes(stage.world, self.rounds.is_multiple_of(LIQUIDS_EVERY));
        } else if self.seats.iter().any(|seat| seat.done != seat.told) {
            // Whoever did something shouldn't have to wait.
            self.send_changes(stage.world, false);
        }
        self.snapshot_timer += dt;
        if self.snapshot_timer >= SNAPSHOT_INTERVAL {
            self.snapshot_timer %= SNAPSHOT_INTERVAL;
            self.send_snapshots(stage);
        }
        self.mats_timer += dt;
        if self.mats_timer >= MATS_INTERVAL {
            self.mats_timer = 0.0;
            self.mats_told = self.mats_told.wrapping_add(1);
            for peer in self.peers() {
                if let Some(bed) = stage.mats.glimpse(peer.pose.position, self.mats_told) {
                    self.send(peer.id, &HostMessage::Mat(bed));
                }
            }
        }
        std::mem::take(&mut self.news)
    }

    fn remove(&mut self, id: PeerId) {
        let Some(i) = self.seats.iter().position(|seat| seat.id == id) else {
            return;
        };
        if let Some(peer) = self.seats.remove(i).peer {
            self.send_others(id, &HostMessage::Left(id));
            self.news.push(News::Tell(format!("{} LEFT", peer.name)));
        }
    }

    fn receive(&mut self, id: PeerId, bytes: &[u8], stage: &mut Stage) {
        let Some(i) = self.seats.iter().position(|seat| seat.id == id) else {
            return;
        };
        match GuestMessage::decode(bytes) {
            Some(GuestMessage::Hello { version, mods, name }) => {
                if self.seats[i].peer.is_none() {
                    self.greet(i, version, mods, &name, stage);
                }
            }
            Some(GuestMessage::Pose(number, pose)) => {
                let seat = &mut self.seats[i];
                // They can overtake each other on the way.
                if let Some(peer) = &mut seat.peer
                    && number > seat.last_pose
                {
                    seat.last_pose = number;
                    if let Some(sight) = &pose.drives {
                        stage.vehicles.accept(id, sight);
                    }
                    peer.set_pose(pose);
                }
            }
            Some(GuestMessage::Act(number, action)) => {
                let seat = &mut self.seats[i];
                if seat.peer.is_some() && seat.waiting.len() < MOST_WAITING {
                    seat.waiting.push_back((number, action));
                }
            }
            None => {
                self.link.hang_up(id);
                self.remove(id);
            }
        }
    }

    /// Lets a new guest in, or explains why not.
    fn greet(&mut self, i: usize, version: u32, mods: u64, name: &str, stage: &mut Stage) {
        let id = self.seats[i].id;
        let problem = if version != VERSION {
            Some("YOU AND THE HOST NEED THE SAME VERSION OF THE GAME")
        } else if mods != mods::fingerprint() {
            Some("YOU AND THE HOST NEED THE SAME MODS")
        } else if self.peers().count() + 1 >= MOST_PLAYERS {
            Some("THE HOST'S WORLD IS FULL")
        } else {
            None
        };
        if let Some(problem) = problem {
            self.send(id, &HostMessage::Refuse(problem.to_string()));
            self.link.hang_up(id);
            self.seats.remove(i);
            return;
        }

        let name = match tidy_name(name) {
            name if name.is_empty() => "FRIEND".to_string(),
            name => name,
        };
        let is_taken = |name: &str| self.name == name || self.peers().any(|peer| peer.name == name);
        let numbered = (2..).map(|i| format!("{name} {i}"));
        let name = [name.clone()].into_iter().chain(numbered).find(|name| !is_taken(name));
        let name = name.expect("there are plenty of numbers");

        let (slots, selected) = Hotbar::new().contents();
        let save = Save {
            edition: self.edition,
            seed: self.seed,
            time_of_day: *stage.time_of_day,
            // Right where the host is, so nobody has to look for each other.
            position: stage.player.position(),
            looking: stage.camera.forward(),
            is_flying: false,
            slots,
            selected,
            changes: stage.world.changes(),
            herds: Herds::default(),
            chambers: Chambers::new(),
            survivor: Survivor { is_on: self.is_survival, ..Survivor::default() },
            // They come with the first snapshot.
            vehicles: Vec::new(),
            history: History {
                address: stage.world.planet().nature().address,
                age: stage.world.planet().age(),
                eras: Vec::new(),
            },
            // That's between them and the host.
            adepts: Vec::new(),
            // These come one by one.
            mats: Vec::new(),
        };
        stage.workings.welcome(id, &name);
        self.send(
            id,
            &HostMessage::Welcome {
                clock: stage.storms.clock(),
                forecast: stage.storms.forecast(),
                save: save.encode(),
            },
        );
        let embers = self.embers.iter().map(|(&pos, &ember)| (pos, ember));
        self.send(id, &HostMessage::Embers(embers.collect()));
        self.send(id, &HostMessage::Joined(HOST, self.name.clone()));
        for peer in self.peers() {
            self.send(id, &HostMessage::Joined(peer.id, peer.name.clone()));
        }
        self.send_others(id, &HostMessage::Joined(id, name.clone()));
        self.news.push(News::Tell(format!("{name} JOINED")));
        let pose = Pose::of(stage.player, stage.camera);
        self.seats[i].peer = Some(Peer::new(id, name, pose));
    }

    /// Does whatever a guest did, as soon as the land there has loaded.
    fn carry_out(&mut self, i: usize, stage: &mut Stage, dt: f32) {
        self.seats[i].waited += dt;
        while let Some((number, action)) = self.seats[i].waiting.front().cloned() {
            let chunk = action.target().map(|pos| IVec2::new(pos.x, pos.z).div_euclid(IVec2::splat(SIZE)));
            let is_ready = chunk.is_none_or(|chunk| stage.world.is_loaded(chunk));
            if !is_ready && self.seats[i].waited < PATIENCE {
                return;
            }
            self.act(i, action.clone(), stage);
            let seat = &mut self.seats[i];
            seat.waiting.pop_front();
            (seat.waited, seat.done) = (0.0, number);
            // Even if nothing came of it, the guest has to hear what's there now.
            seat.touched.extend(action.spots());
        }
        self.seats[i].waited = 0.0;
    }

    fn act(&mut self, i: usize, action: Action, stage: &mut Stage) {
        let Some(peer) = &self.seats[i].peer else {
            return;
        };
        let (id, eye, feet) = (peer.id, peer.pose.eye(), peer.pose.position);
        let is_too_far = |pos: IVec3| (pos.as_vec3() + 0.5).distance(eye) > REACH;
        if action.target().is_some_and(is_too_far) {
            return;
        }
        let is_close = |vehicles: &Vehicles, vehicle: u32| {
            vehicles.get(vehicle).is_some_and(|vehicle| vehicle.position().distance(eye) < RIDE_REACH)
        };
        let mut knock = None;
        match action {
            Action::Dig(pos) => {
                let block = stage.world.dig_at(pos);
                knock = block.map(|block| (pos, block, 0.5));
            }
            Action::Chisel(cell) => {
                let block = stage.world.chisel_at(cell).filter(|&block| block != Block::Air);
                knock = action.target().zip(block).map(|(pos, block)| (pos, block, 0.25));
            }
            Action::Place(pos, block) => {
                let is_taken = |pos| {
                    let mut others = self.peers().filter(|peer| peer.id != id);
                    stage.player.touches(pos)
                        || stage.mobs.touches(pos)
                        || stage.vehicles.touches(pos)
                        || others.any(|peer| peer.touches(pos))
                };
                if stage.world.place_at(pos, block, is_taken) {
                    knock = Some((pos, block, 0.45));
                }
            }
            Action::Ignite(pos) => {
                stage.world.ignite_at(pos);
            }
            Action::Press(pos) => {
                stage.world.press_at(pos);
            }
            Action::Tune(pos, is_back) => {
                stage.world.tune_at(pos, is_back);
            }
            Action::Wire(pos, board) => {
                stage.world.rewire(pos, board);
            }
            Action::Park(kind, pos, yaw) => {
                let world = &*stage.world;
                if world.space(pos).is_some_and(|(block, _)| !block.is_solid()) {
                    stage.vehicles.park(&|pos| world.space(pos), kind, pos, yaw);
                }
            }
            Action::Ride(vehicle) => {
                if is_close(stage.vehicles, vehicle) {
                    stage.vehicles.enter(vehicle, id);
                }
            }
            Action::Say(text) if text.is_empty() => {}
            Action::Say(text) => {
                // The name is the one that everyone knows them by.
                let news = News::Say(peer.name.clone(), text);
                self.send_others(id, &HostMessage::News(news.clone()));
                self.news.push(news);
            }
            Action::Cast(number, heading) => {
                let (player, vehicles) = (stage.player, &*stage.vehicles);
                let peers: Vec<&Peer> = self.peers().collect();
                let is_taken = |pos| {
                    player.touches(pos) || vehicles.touches(pos) || peers.iter().any(|peer| peer.touches(pos))
                };
                let order = Order { who: id, number: number as usize, eye, feet, heading };
                let text = match stage.workings.cast(order, stage.world, stage.mobs, &is_taken) {
                    Ok(outcome) => {
                        let middle = Vec3::Y * 0.9;
                        let felt = |feet: Vec3| outcome.shove.and_then(|shove| shove.on(feet + middle));
                        for other in self.peers().filter(|other| other.id != id) {
                            if let Some(speed) = felt(other.pose.position) {
                                self.send(other.id, &HostMessage::News(News::Shove(speed)));
                            }
                        }
                        self.news.extend(felt(player.position()).map(News::Shove));
                        outcome.message
                    }
                    Err(problem) => problem,
                };
                self.send(id, &HostMessage::News(News::Tell(text)));
            }
            Action::Dismiss => stage.workings.dismiss(id),
            Action::GetOut => stage.vehicles.leave(id),
            Action::PackUp(vehicle) => {
                if is_close(stage.vehicles, vehicle)
                    && let Some(kind) = stage.vehicles.pack_up(vehicle)
                {
                    self.send(id, &HostMessage::News(News::Loot(kind.kit().into(), 1)));
                }
            }
            Action::Refuel(vehicle) => {
                if is_close(stage.vehicles, vehicle) {
                    stage.vehicles.refuel(vehicle);
                }
            }
            Action::Prod(animal) => stage.mobs.startle(animal, eye),
            Action::Hit(animal, damage) => {
                for (item, count) in stage.mobs.hurt(animal, damage as f32, eye).unwrap_or_default() {
                    self.send(id, &HostMessage::News(News::Loot(item, count)));
                }
            }
            Action::Wake => {
                let was_quiet = stage.eruptions.sight().is_none();
                let text = stage.eruptions.wake(stage.world, feet);
                if was_quiet && stage.eruptions.sight().is_some() {
                    self.news.push(News::Tell(text.clone()));
                }
                self.send(id, &HostMessage::News(News::Tell(text)));
            }
        }
        if let Some((pos, block, volume)) = knock {
            let news = News::Knock(pos.as_vec3() + 0.5, Effect::of(block), volume);
            self.send_others(id, &HostMessage::News(news.clone()));
            self.news.push(news);
        }
    }

    fn send_changes(&mut self, world: &mut World, with_liquids: bool) {
        let changes = world.take_changes(with_liquids);
        let [rewired, running] = world.take_boards(with_liquids);
        if self.peers().next().is_none() {
            // Whoever joins gets the whole world anyway, but not what glows.
            if with_liquids {
                self.embers = world.embers();
            }
            return;
        }
        let known: HashSet<IVec3> = changes.iter().map(|change| change.pos).collect();
        for seat in self.seats.iter_mut().filter(|seat| seat.peer.is_some()) {
            let own = std::mem::take(&mut seat.touched);
            let own = own.into_iter().filter(|pos| !known.contains(pos));
            let mut changes = changes.clone();
            changes.extend(own.filter_map(|pos| world.change_at(pos)));
            if !changes.is_empty() || seat.done != seat.told {
                seat.told = seat.done;
                let message = HostMessage::Changes(seat.done, changes);
                self.link.send(seat.id, message.encode().into());
            }
        }
        for (boards, reach) in [(rewired, f32::INFINITY), (running, BOARDS_SEEN_FROM)] {
            for (pos, board) in boards {
                let bytes: Arc<[u8]> = HostMessage::Board(pos, board).encode().into();
                for peer in self.peers().filter(|peer| peer.pose.eye().distance(pos.as_vec3()) < reach) {
                    self.link.send(peer.id, bytes.clone());
                }
            }
        }

        if with_liquids {
            let embers = world.embers();
            let gone = self.embers.keys().filter(|pos| !embers.contains_key(pos));
            let mut news: Vec<(IVec3, u8)> = gone.map(|&pos| (pos, 0)).collect();
            let is_new = |(pos, ember): &(&IVec3, &u8)| self.embers.get(pos) != Some(ember);
            news.extend(embers.iter().filter(is_new).map(|(&pos, &ember)| (pos, ember)));
            if !news.is_empty() {
                self.send_others(HOST, &HostMessage::Embers(news));
            }
            self.embers = embers;
        }
    }

    fn send_snapshots(&mut self, stage: &Stage) {
        self.snapshots += 1;
        let host = (HOST, Pose::of(stage.player, stage.camera));
        for seat in &self.seats {
            let Some(peer) = &seat.peer else {
                continue;
            };
            let others = self.peers().filter(|other| other.id != peer.id);
            let near = peer.pose.position;
            let mut animals = stage.mobs.sightings(near);
            animals.truncate(MOST_ANIMALS);
            for animal in &mut animals {
                // Once in a while is enough for what never changes.
                if self.snapshots.wrapping_add(animal.id) % 12 != 0 {
                    animal.genes = None;
                }
            }
            let snapshot = Snapshot {
                number: self.snapshots,
                echo: seat.last_pose,
                time_of_day: *stage.time_of_day,
                day_speed: stage.storms.day_speed(),
                clock: stage.storms.clock(),
                forecast: stage.storms.forecast(),
                eruption: stage.eruptions.sight(),
                disaster: stage.disasters.sight(),
                players: [host].into_iter().chain(others.map(|other| (other.id, other.pose))).collect(),
                near,
                animals,
                vehicles: stage.vehicles.sights(near, peer.id),
                workings: stage.workings.overview(peer.id),
            };
            self.link.send_loose(seat.id, HostMessage::Snapshot(snapshot).encode());
        }
    }
}

/// How joining is going.
pub enum Waiting {
    Still,
    /// It worked, and this is the world, with the clock and forecast of its weather.
    In(Box<(Save, f64, Forecast)>),
    Failed(String),
}

pub struct Guest {
    link: Link,
    name: String,
    /// Everyone's names, including those who haven't been seen yet.
    names: HashMap<PeerId, String>,
    peers: Vec<Peer>,
    /// Positions that this player changed, with the number of the last action that did.
    pending: HashMap<IVec3, u32>,
    actions: u32,
    pose_timer: f32,
    poses: u32,
    /// When the latest poses were sent.
    sent: VecDeque<(u32, Instant)>,
    ping: Option<Duration>,
    last_snapshot: u32,
    /// The host's time of day.
    time_of_day: Option<f32>,
}

impl Guest {
    pub fn new(link: Link, name: String) -> Self {
        Self {
            link,
            name,
            names: HashMap::new(),
            peers: Vec::new(),
            pending: HashMap::new(),
            actions: 0,
            pose_timer: 0.0,
            poses: 0,
            sent: VecDeque::new(),
            ping: None,
            last_snapshot: 0,
            time_of_day: None,
        }
    }

    pub fn peers(&self) -> impl Iterator<Item = &Peer> {
        self.peers.iter()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Time for something to get to the host and back.
    pub fn ping(&self) -> Option<Duration> {
        self.ping
    }

    /// Call once per frame until it gives a world.
    pub fn wait(&mut self) -> Waiting {
        while let Some(event) = self.link.poll() {
            match event {
                Event::Opened(_) => {
                    let hello = GuestMessage::Hello {
                        version: VERSION,
                        mods: mods::fingerprint(),
                        name: self.name.clone(),
                    };
                    self.link.send(HOST, hello.encode().into());
                }
                Event::Message(_, bytes) => match HostMessage::decode(&bytes) {
                    Some(HostMessage::Refuse(reason)) => return Waiting::Failed(reason),
                    Some(HostMessage::Welcome { clock, forecast, save }) => {
                        return match Save::decode(&save) {
                            Some(save) => Waiting::In(Box::new((save, clock, forecast))),
                            None => Waiting::Failed("THE HOST'S WORLD CAN'T BE READ".to_string()),
                        };
                    }
                    // Anything else is too early to be of use.
                    _ => {}
                },
                Event::Closed(_) => return Waiting::Failed("THE HOST HUNG UP".to_string()),
                Event::Failed(problem) => return Waiting::Failed(problem.to_string()),
                Event::Ready { .. } => {}
            }
        }
        Waiting::Still
    }

    /// Tells the host what this player did. It should already be done here.
    pub fn act(&mut self, action: Action) {
        self.actions += 1;
        for pos in action.spots() {
            self.pending.insert(pos, self.actions);
        }
        let message = GuestMessage::Act(self.actions, action);
        self.link.send(HOST, message.encode().into());
    }

    /// Call once per frame. Gives what the player should see and hear of it, or why it's over.
    pub fn update(&mut self, stage: &mut Stage, dt: f32) -> Result<Vec<News>, &'static str> {
        let mut news = Vec::new();
        while let Some(event) = self.link.poll() {
            match event {
                Event::Message(_, bytes) => match HostMessage::decode(&bytes) {
                    Some(message) => self.receive(message, stage, &mut news),
                    None => return Err("THE HOST SENT SOMETHING STRANGE"),
                },
                Event::Closed(_) => return Err("THE CONNECTION TO THE HOST ENDED"),
                Event::Failed(problem) => return Err(problem),
                Event::Opened(_) | Event::Ready { .. } => {}
            }
        }

        stage.mobs.follow(stage.world, dt);
        for peer in &mut self.peers {
            news.extend(peer.update(stage.world, dt));
        }
        let places: Vec<_> = self.peers.iter().map(Peer::outlook).collect();
        stage.workings.move_spirits(&places, dt);
        if let Some(target) = self.time_of_day {
            let now = &mut *stage.time_of_day;
            let behind = (target - *now + 0.5).rem_euclid(1.0) - 0.5;
            *now = (*now + behind * (1.0 - (-5.0 * dt).exp())).rem_euclid(1.0);
        }

        self.pose_timer += dt;
        if self.pose_timer >= SNAPSHOT_INTERVAL {
            self.pose_timer %= SNAPSHOT_INTERVAL;
            self.poses += 1;
            self.sent.push_back((self.poses, Instant::now()));
            if self.sent.len() > 100 {
                self.sent.pop_front();
            }
            let pose = Pose { drives: stage.vehicles.driven(), ..Pose::of(stage.player, stage.camera) };
            let message = GuestMessage::Pose(self.poses, pose);
            self.link.send_loose(HOST, message.encode());
        }
        Ok(news)
    }

    fn receive(&mut self, message: HostMessage, stage: &mut Stage, news: &mut Vec<News>) {
        match message {
            HostMessage::Refuse(_) | HostMessage::Welcome { .. } => {}
            HostMessage::Joined(id, name) => {
                // Those who were already there come with the first snapshot.
                if self.last_snapshot > 0 {
                    news.push(News::Tell(format!("{name} JOINED")));
                }
                self.names.insert(id, name);
            }
            HostMessage::Left(id) => {
                self.peers.retain(|peer| peer.id != id);
                if let Some(name) = self.names.remove(&id) {
                    news.push(News::Tell(format!("{name} LEFT")));
                }
            }
            HostMessage::Changes(done, changes) => {
                self.pending.retain(|_, number| *number > done);
                for change in changes {
                    if !self.pending.contains_key(&change.pos) {
                        stage.world.apply(change);
                    }
                }
            }
            HostMessage::Embers(embers) => {
                for (pos, ember) in embers {
                    stage.world.set_ember(pos, ember);
                }
            }
            HostMessage::Board(pos, board) => {
                if !self.pending.contains_key(&pos) {
                    stage.world.follow_board(pos, board);
                }
            }
            HostMessage::Mat(bed) => stage.mats.follow(bed),
            HostMessage::Snapshot(snapshot) => {
                if snapshot.number > self.last_snapshot {
                    self.last_snapshot = snapshot.number;
                    self.show(snapshot, stage, news);
                }
            }
            HostMessage::News(heard) => {
                // Changes that come after this one are about the new land.
                if let News::Land(address, age) = heard {
                    stage.world.turn_to(address, age, Default::default());
                    *stage.eruptions = Eruptions::new(1, Chambers::new());
                    self.pending.clear();
                    stage.mats.clear();
                }
                news.push(heard);
            }
        }
    }

    fn show(&mut self, snapshot: Snapshot, stage: &mut Stage, news: &mut Vec<News>) {
        while let Some(&(number, sent)) = self.sent.front()
            && number <= snapshot.echo
        {
            self.sent.pop_front();
            if number == snapshot.echo {
                let latest = sent.elapsed();
                self.ping = Some(self.ping.map_or(latest, |ping| (ping * 7 + latest) / 8));
            }
        }
        self.time_of_day = Some(snapshot.time_of_day);
        stage.storms.follow(snapshot.clock, snapshot.forecast);
        stage.storms.set_day_speed(snapshot.day_speed);
        if stage.eruptions.follow(stage.world, snapshot.eruption) {
            news.push(News::Tell("THE GROUND IS RUMBLING".to_string()));
        }
        stage.disasters.follow(snapshot.disaster);
        stage.mobs.set_sightings(&snapshot.animals);
        stage.vehicles.show(&snapshot.vehicles);
        stage.workings.follow(snapshot.workings);
        self.peers
            .retain(|peer| snapshot.players.iter().any(|(id, _)| *id == peer.id));
        for (id, pose) in snapshot.players {
            if let Some(peer) = self.peers.iter_mut().find(|peer| peer.id == id) {
                peer.set_pose(pose);
            } else if let Some(name) = self.names.get(&id) {
                self.peers.push(Peer::new(id, name.clone(), pose));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        spirits::{self, Design, Power, Spirit},
        techniques::{Effect as Work, Rule, Technique, sample},
        terrain::EDITION,
        world::Role,
    };

    /// A basin that turns gravity around, and a call for a spirit.
    fn workings() -> Workings {
        let basin = Technique { radius: 20.0, lasts: 15.0, cooldown: 200.0, ..sample(Work::Domain(Rule::Gravity)) };
        let summon = Technique { cost: 5.0, ..sample(Work::Summon("Test".to_string())) };
        let design = Design { power: Power::Strain, ..spirits::sample() };
        Workings::with(vec![basin, summon], vec![design], Vec::new())
    }

    /// One player's side of the game.
    struct Side {
        world: World,
        mobs: Mobs,
        vehicles: Vehicles,
        eruptions: Eruptions,
        disasters: Disasters,
        storms: Storms,
        workings: Workings,
        mats: Mats,
        time_of_day: f32,
        player: Player,
        camera: Camera,
    }

    impl Side {
        fn new(save: Save, role: Role) -> Self {
            let mut world = World::with_changes(save.seed, save.edition, save.changes).on(save.history.address, save.history.age);
            world.set_role(role);
            let player = Player::new(save.position);
            Self {
                world,
                mobs: Mobs::new(save.seed, save.herds),
                vehicles: if role == Role::Guest { Vehicles::following() } else { Vehicles::new(save.vehicles) },
                eruptions: Eruptions::new(save.seed, save.chambers),
                disasters: Disasters::new(save.seed),
                storms: Storms::new(save.seed),
                workings: workings(),
                mats: Mats::new(save.mats),
                time_of_day: save.time_of_day,
                camera: Camera::looking_at(player.eye(), player.eye() + save.looking),
                player,
            }
        }

        fn stage(&mut self) -> Stage<'_> {
            Stage {
                world: &mut self.world,
                mobs: &mut self.mobs,
                vehicles: &mut self.vehicles,
                eruptions: &mut self.eruptions,
                disasters: &mut self.disasters,
                storms: &mut self.storms,
                workings: &mut self.workings,
                mats: &mut self.mats,
                time_of_day: &mut self.time_of_day,
                player: &self.player,
                camera: &self.camera,
            }
        }
    }

    struct Game {
        host: Host,
        guest: Guest,
        here: Side,
        there: Side,
        /// What the guest heard, and what the host did.
        news: Vec<News>,
        heard: Vec<News>,
    }

    const DT: f32 = 1.0 / 60.0;

    impl Game {
        fn new() -> Self {
            let world = World::new(crate::SEED);
            let (slots, selected) = Hotbar::new().contents();
            let save = Save {
                edition: EDITION,
                seed: crate::SEED,
                time_of_day: 0.6,
                position: world.start() + Vec3::new(0.5, 0.1, 0.5),
                looking: Vec3::X,
                is_flying: false,
                slots,
                selected,
                changes: Default::default(),
                herds: Herds::default(),
                chambers: Chambers::new(),
                survivor: Survivor::default(),
                vehicles: Vec::new(),
                history: History::default(),
                adepts: Vec::new(),
                mats: Vec::new(),
            };
            let mut here = Side::new(save, Role::Host);
            // Something from before the guest came.
            let old = here.player.position().floor().as_ivec3() + IVec3::new(3, 2, 0);
            let feet = here.player.position();
            wait_for(|| {
                here.world.update(feet, DT);
                here.world.place_at(old, Block::Marble, |_| false)
            });

            let (host, guest) = Link::local_pair();
            let mut host = Host::new(host, "HOST".to_string(), crate::SEED, EDITION);
            let mut guest = Guest::new(guest, "Sam!".to_string());
            let mut welcome = None;
            wait_for(|| {
                here.world.update(feet, DT);
                host.update(&mut here.stage(), DT);
                match guest.wait() {
                    Waiting::Still => {}
                    Waiting::In(world) => welcome = Some(world),
                    Waiting::Failed(problem) => panic!("{problem}"),
                }
                welcome.is_some()
            });
            let (save, clock, forecast) = *welcome.unwrap();
            let mut there = Side::new(save, Role::Guest);
            there.storms.follow(clock, forecast);
            let mut game = Self {
                host,
                guest,
                here,
                there,
                news: Vec::new(),
                heard: Vec::new(),
            };
            game.until(|game| game.there.world.block(old) == Some(Block::Marble));
            game
        }

        fn step(&mut self) {
            let (here, there) = (&mut self.here, &mut self.there);
            let feet = [here.player.position(), there.player.position()];
            here.storms.update(&here.world, feet[0], here.time_of_day, DT);
            here.mobs.update(&here.world, &feet, false, DT);
            here.world.update(feet[0], DT);
            here.world.power(DT, |_| false);
            for (side, ahead) in [(&mut *here, 0.0), (&mut *there, 1.0)] {
                let (world, drive) = (&side.world, vehicles::Drive { ahead, ..Default::default() });
                side.vehicles.update(&|pos| world.space(pos), &|_| 1.0, drive, Vec2::ZERO, |_| Vec3::ZERO, DT);
            }
            for (side, leads) in [(&mut *here, true), (&mut *there, false)] {
                side.workings.update(&mut side.world, &side.mobs, &|_| false, leads, DT);
            }
            self.heard.extend(self.host.update(&mut here.stage(), DT));
            there.world.update(feet[1], DT);
            self.news.extend(self.guest.update(&mut there.stage(), DT).unwrap());
        }

        #[track_caller]
        fn until(&mut self, mut is_done: impl FnMut(&mut Self) -> bool) {
            wait_for(|| {
                self.step();
                is_done(self)
            });
        }

        /// Whether both see the same, other than small differences in how high water stands.
        fn agrees(&self) -> bool {
            let changes = self.here.world.changes();
            let spots = changes.edits.iter().flat_map(|(chunk, edits)| {
                let origin = IVec3::new(chunk.x, 0, chunk.y) * SIZE;
                edits.keys().map(move |&pos| origin + pos)
            });
            spots.into_iter().all(|pos| {
                let (Some(a), Some(b)) =
                    (self.here.world.change_at(pos), self.there.world.change_at(pos))
                else {
                    return false;
                };
                let is_close = match (a.block, b.block) {
                    (Block::Flow(a), Block::Flow(b)) => a.abs_diff(b) < 4,
                    (a, b) => a == b,
                };
                let is_same = is_close && a.remains == b.remains;
                if !is_same && std::env::var_os("EXPLAIN").is_some() {
                    println!("host {a:?}, guest {b:?}, pending {:?}", self.guest.pending.get(&pos));
                }
                is_same
            })
        }
    }

    #[track_caller]
    fn wait_for(mut is_done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !is_done() {
            assert!(start.elapsed() < Duration::from_secs(60), "it never happened");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn guests_and_hosts_see_the_same_world() {
        let mut game = Game::new();
        let ground = game.here.player.position().floor().as_ivec3() - IVec3::Y;
        game.until(|game| game.guest.peers().count() == 1 && game.host.peers().count() == 1);
        assert_eq!(game.guest.peers().next().unwrap().name, "HOST");
        assert_eq!(game.host.peers().next().unwrap().name, "Sam");

        // They can talk to each other.
        game.guest.act(Action::Say("Hello, host!".to_string()));
        let said = News::Say("Sam".to_string(), "Hello, host!".to_string());
        game.until(|game| game.heard.contains(&said));
        let answer = News::Say("HOST".to_string(), "Hi (at last)".to_string());
        game.host.shout(answer.clone());
        game.until(|game| game.news.contains(&answer));

        // What the guest does shows up at once here, and a little later at the host's.
        let on_top = |game: &Game, x: i32, z: i32| {
            let spot = ground + IVec3::new(x, 0, z);
            spot.with_y(game.here.world.roof(spot.x, spot.z).unwrap() - 1)
        };
        let (hole, carved) = (on_top(&game, 2, 1), on_top(&game, 1, 0));
        assert!(game.there.world.dig_at(hole).is_some());
        game.guest.act(Action::Dig(hole));
        assert_ne!(game.here.world.block(hole), Some(Block::Air));
        game.until(|game| game.here.world.block(hole) == Some(Block::Air));
        let cell = carved * CELLS + IVec3::new(1, 3, 1);
        for _ in 0..3 {
            game.there.world.chisel_at(cell);
            game.guest.act(Action::Chisel(cell));
        }
        let tower = hole + IVec3::Y * 9;
        game.there.world.place_at(tower, Block::Wood, |_| false);
        game.guest.act(Action::Place(tower, Block::Wood));
        game.until(|game| game.guest.pending.is_empty() && game.agrees());
        assert_eq!(game.here.world.block(tower), Some(Block::Wood));
        assert!(game.here.world.change_at(carved).unwrap().remains.is_some());

        // The host has the last word. Nobody can be walled in, or reach across the map.
        let inside = game.here.player.position().floor().as_ivec3();
        game.there.world.place_at(inside, Block::Stone, |_| false);
        game.guest.act(Action::Place(inside, Block::Stone));
        let far = ground + IVec3::X * 60;
        game.until(|game| {
            game.there.world.block(far).is_some() && game.here.world.block(far).is_some()
        });
        let natural = game.there.world.block(far);
        assert_ne!(natural, Some(Block::Stone));
        game.there.world.apply(Change { pos: far, block: Block::Snow, remains: None });
        game.guest.act(Action::Place(far, Block::Snow));
        game.until(|game| game.guest.pending.is_empty());
        assert_eq!(game.there.world.block(inside), Some(Block::Air));
        assert_eq!(game.there.world.block(far), game.here.world.block(far));

        // A guest can build something electric at the host's, and switch it on.
        use crate::circuits::Part;
        let bench = on_top(&game, 3, -3) + IVec3::Y * 9;
        for (i, part) in [Part::Battery, Part::Switch, Part::ElectricLamp].into_iter().enumerate() {
            let (pos, block) = (bench + IVec3::X * i as i32, Block::Part(part, part.fresh()));
            game.there.world.place_at(pos, block, |_| false);
            game.guest.act(Action::Place(pos, block));
        }
        let lamp = bench + IVec3::X * 2;
        game.until(|game| game.guest.pending.is_empty() && game.agrees());
        assert!(game.there.world.block(lamp).unwrap().shine().is_none());
        assert!(game.there.world.press_at(bench + IVec3::X));
        game.guest.act(Action::Press(bench + IVec3::X));
        game.until(|game| game.there.world.block(lamp).unwrap().shine().is_some());

        // The same with a logic board that the guest wires up: with the switch on, it's off.
        use crate::board::{Gate, Source, Target};
        let spot = bench + IVec3::new(1, 1, 0);
        let block = Block::Part(Part::LogicBoard, 0);
        assert!(game.there.world.place_at(spot, block, |_| false));
        game.guest.act(Action::Place(spot, block));
        let mut board = game.there.world.board_at(spot).unwrap();
        let not = board.add(Gate::Not, board.free_place()).unwrap();
        board.wire(Source::Side(3), Target::Chip(not, 0)).unwrap();
        board.wire(Source::Chip(not), Target::Side(2)).unwrap();
        assert!(game.there.world.rewire(spot, board.clone()));
        game.guest.act(Action::Wire(spot, board.clone()));
        let sends = |world: &World| world.block(spot) == Some(Block::Part(Part::LogicBoard, 1 << 2));
        game.until(|game| game.guest.pending.is_empty() && game.here.world.board_at(spot).is_some());
        game.until(|game| game.here.world.board_at(spot).unwrap().at_rest() == board);
        for _ in 0..60 {
            game.step();
        }
        assert!(!sends(&game.here.world) && !sends(&game.there.world));
        game.guest.act(Action::Press(bench + IVec3::X));
        game.until(|game| sends(&game.there.world));
        game.until(|game| game.there.world.board_at(spot).unwrap().is_source_on(Source::Chip(0)));

        // And the guest can go for a ride, which the host gets to see.
        let garage = on_top(&game, 4, 4) + IVec3::Y;
        game.guest.act(Action::Park(vehicles::Kind::Buggy, garage, 0.0));
        let aimed = |vehicles: &Vehicles| vehicles.aimed(garage.as_vec3() + Vec3::Y * 5.0, Vec3::new(0.05, -1.0, 0.1), 9.0);
        game.until(|game| aimed(&game.there.vehicles).is_some());
        let id = aimed(&game.there.vehicles).unwrap();
        game.guest.act(Action::Ride(id));
        game.until(|game| game.there.vehicles.my_seat() == Some((id, 0)));
        let start = game.here.vehicles.get(id).unwrap().position();
        game.until(|game| game.here.vehicles.get(id).unwrap().position().distance(start) > 3.0);
        assert_eq!(game.here.vehicles.pack_up(id), None);
        game.guest.act(Action::GetOut);
        game.until(|game| game.there.vehicles.my_seat().is_none());
        game.there.player = Player::new(game.there.vehicles.get(id).unwrap().position());
        game.until(|game| {
            let peer = game.host.peers().next().unwrap();
            peer.position().distance(game.there.player.position()) < 1.0
        });
        game.guest.act(Action::PackUp(id));
        game.until(|game| game.there.vehicles.get(id).is_none());
        assert!(game.news.contains(&News::Loot(Block::BuggyKit.into(), 1)));
        game.there.player = Player::new(ground.as_vec3() + Vec3::new(0.5, 1.1, 0.5));

        // Water, fire and explosions happen at the host's, and reach the guest.
        let spring = on_top(&game, -6, 0) + IVec3::Y;
        let wood = on_top(&game, 0, 8) + IVec3::Y * 9;
        let lava = wood + IVec3::X;
        assert!(game.here.world.place_at(spring, Block::Water, |_| false));
        assert!(game.here.world.place_at(wood, Block::Wood, |_| false));
        assert!(game.here.world.place_at(lava, Block::Lava, |_| false));
        println!("spring at {spring}, wood at {wood}, ground {ground}");
        let feet = game.there.player.position();
        game.until(|game| !game.there.world.fires_near(feet, 30.0).is_empty());
        println!("the guest sees fire");
        let flows = |world: &World| {
            let changes = world.changes();
            let mut blocks = changes.edits.values().flat_map(HashMap::values);
            blocks.any(|block| matches!(block, Block::Flow(_)))
        };
        game.until(|game| flows(&game.here.world));
        println!("the host has running water");
        game.until(|game| flows(&game.there.world));
        let bomb = ground + IVec3::new(9, 1, 9);
        game.there.world.place_at(bomb, Block::Tnt, |_| false);
        game.guest.act(Action::Place(bomb, Block::Tnt));
        game.guest.act(Action::Ignite(bomb));
        game.until(|game| game.there.world.nearest_fuse(feet).is_some());
        game.until(|game| game.here.world.block(bomb) == Some(Block::Air));
        for blast in game.here.world.take_blasts() {
            game.host.shout(News::Blast(blast));
        }
        game.until(|game| game.news.iter().any(|news| matches!(news, News::Blast(_))));
        game.until(|game| game.there.world.nearest_fuse(feet).is_none());

        // With the spring gone, it all comes to rest, and still looks the same to both.
        game.here.world.place_at(spring, Block::Stone, |_| false);
        for _ in 0..600 {
            game.step();
        }
        game.until(|game| game.agrees());
        println!("ping {:?}", game.guest.ping().unwrap());
    }

    #[test]
    fn everyone_sees_techniques_and_the_host_keeps_count() {
        let mut game = Game::new();
        game.until(|game| game.guest.peers().count() == 1 && game.host.peers().count() == 1);
        let above = game.here.player.position() + Vec3::Y * 2.0;
        let is_open = |side: &Side| side.workings.falls_to(above).is_some();
        game.until(|game| game.there.workings.strain() > 40.0);
        assert!(!is_open(&game.here) && !is_open(&game.there));

        // The guest asks, and it's the host who takes the strain and opens the basin.
        game.guest.act(Action::Cast(0, Vec3::X));
        game.until(|game| is_open(&game.here) && is_open(&game.there));
        let kept = game.here.workings.adepts();
        let sam = kept.iter().find(|adept| adept.name == "Sam").unwrap();
        assert!(sam.spent == 20.0 && (sam.strain - game.there.workings.strain()).abs() < 5.0);
        assert_eq!(game.here.workings.strain(), 50.0, "the host's own isn't touched");
        // Asking again doesn't help, and neither does nonsense.
        game.guest.act(Action::Cast(0, Vec3::X));
        game.guest.act(Action::Cast(200, Vec3::X));
        game.until(|game| {
            let has = |part: &str| game.news.iter().any(|news| matches!(news, News::Tell(text) if text.contains(part)));
            has("RESTS") && has("NO SUCH")
        });
        assert_eq!(game.here.workings.adepts(), game.here.workings.adepts());
        game.until(|game| !is_open(&game.here) && !is_open(&game.there));

        // Spirits show up at everyone's, whoever they came to.
        game.guest.act(Action::Cast(1, Vec3::X));
        game.until(|game| game.there.workings.own_spirit().is_some() && game.here.workings.company() == 1);
        assert_eq!(game.there.workings.company(), 0);
        let design = Design { power: Power::Strain, ..spirits::sample() };
        game.here.workings.set_own_spirit(Some(&Spirit::new(design, above)));
        game.until(|game| game.there.workings.company() == 1);
        game.guest.act(Action::Dismiss);
        game.until(|game| game.there.workings.own_spirit().is_none());
        game.here.workings.set_own_spirit(None);
        game.until(|game| game.there.workings.company() == 0 && game.here.workings.company() == 0);
    }

    #[test]
    fn everyone_sees_the_mats() {
        let mut game = Game::new();
        let feet = game.here.player.position();
        game.here.mats = Mats::sown(&game.here.world, feet);
        game.until(|game| {
            game.here.mats.update(&game.here.world, &[feet], Some(&[]), 0.0, 1.0, DT);
            game.there.mats.update(&game.there.world, &[feet], None, 0.0, 1.0, DT);
            game.there.mats.living() > 10
        });
        // The guest works out by itself how they go on, and it comes to the same.
        for _ in 0..240 {
            game.step();
            game.here.mats.update(&game.here.world, &[feet], Some(&[]), 0.0, 1.0, DT);
            game.there.mats.update(&game.there.world, &[feet], None, 0.0, 1.0, DT);
        }
        let (here, there) = (game.here.mats.living() as f32, game.there.mats.living() as f32);
        println!("{here} cells here and {there} there");
        assert!((here - there).abs() < 0.35 * here.max(there) + 10.0);
    }

    #[test]
    fn guests_can_go_far_away_and_see_the_animals_there() {
        let mut game = Game::new();
        let places = crate::mobs::inland(&game.here.world, 4);
        let place = *places.last().unwrap() + Vec3::new(0.5, 1.0, 0.5);
        assert!(place.distance(game.here.player.position()) > 500.0);
        game.there.player = Player::new(place);
        let ground = place.floor().as_ivec3() - IVec3::Y;
        // Time passes faster in here than outside, so the host gets a moment to load as well.
        game.until(|game| {
            game.there.world.block(ground).is_some() && game.here.world.block(ground).is_some()
        });
        // The host hasn't been there, but it will still happen.
        let old = game.there.world.dig_at(ground).unwrap();
        game.guest.act(Action::Dig(ground));
        game.until(|game| game.here.world.block(ground) == Some(Block::Air));
        println!("dug {old:?} at {ground}");
        for _ in 0..600 {
            game.step();
        }
        game.until(|game| game.guest.pending.is_empty() && game.agrees());
        // More of them may still be settling in, and the guest hears of that a moment later.
        game.until(|game| {
            let (seen, real) = (game.there.mobs.sightings(place).len(), game.here.mobs.sightings(place).len());
            real > 0 && seen.abs_diff(real) < 3
        });
        let (seen, real) = (game.there.mobs.sightings(place), game.here.mobs.sightings(place));
        println!("the guest sees {} of {} animals", seen.len(), real.len());
        assert!(!real.is_empty() && seen.len().abs_diff(real.len()) < 3);
        for animal in &seen {
            let same = real.iter().find(|other| other.id == animal.id);
            let Some(same) = same else { continue };
            assert_eq!(same.kind, animal.kind);
            assert!(same.position.distance(animal.position) < 2.0);
        }

        // Everyone notices when someone leaves.
        let Game { mut host, mut here, guest, .. } = game;
        drop(guest);
        let mut heard = Vec::new();
        wait_for(|| {
            heard.extend(host.update(&mut here.stage(), DT));
            host.peers().count() == 0
        });
        assert!(heard.contains(&News::Tell("Sam LEFT".to_string())));
    }

    #[test]
    fn messages_survive_and_nonsense_is_noticed() {
        let pose = Pose {
            position: Vec3::new(-20.5, 71.25, 900.0),
            yaw: 1.5,
            pitch: -0.5,
            on_ground: true,
            swings: 200,
            seat: Some(0.5),
            drives: None,
            gear: Gear {
                held: Some(Block::Granite.into()),
                armor: [None, Some(Plate::Steel), Some(Plate::Leather), None],
            },
        };
        let pos = IVec3::new(-5, 60, 77);
        for action in [
            Action::Dig(pos),
            Action::Chisel(pos * 3),
            Action::Place(pos, Block::Tnt),
            Action::Ignite(pos),
            Action::Prod(u32::MAX),
            Action::Hit(12, 32),
            Action::Press(pos),
            Action::Tune(pos, true),
            Action::Wake,
            Action::Wire(pos, Board::default()),
            Action::Park(vehicles::Kind::Plane, pos, 1.25),
            Action::Ride(3),
            Action::GetOut,
            Action::PackUp(4),
            Action::Refuel(5),
            Action::Say("Hi, all!".to_string()),
            Action::Cast(3, Vec3::new(0.6, 0.0, -0.8)),
            Action::Dismiss,
        ] {
            let message = GuestMessage::Act(7, action);
            assert_eq!(GuestMessage::decode(&message.encode()), Some(message));
        }
        let message = GuestMessage::Pose(3, pose);
        assert_eq!(GuestMessage::decode(&message.encode()), Some(message));
        let high = GuestMessage::Act(1, Action::Dig(IVec3::new(0, HEIGHT, 0)));
        assert_eq!(GuestMessage::decode(&high.encode()), None);
        let far = GuestMessage::Act(1, Action::Dig(IVec3::new(i32::MAX, 5, 0)));
        assert_eq!(GuestMessage::decode(&far.encode()), None);

        let remains = Remains { block: Block::Clay, cells: 0xF0F0 };
        let mut vehicles = Vehicles::new(Vec::new());
        vehicles.park(&|_| Some((Block::Air, 0)), vehicles::Kind::Boat, pos, 0.5);
        let messages = [
            HostMessage::Refuse("NO".to_string()),
            HostMessage::Joined(4, "Sam".to_string()),
            HostMessage::Left(4),
            HostMessage::Changes(
                9,
                vec![
                    Change { pos, block: Block::Flow(12), remains: Some(remains) },
                    Change { pos: pos + 1, block: Block::Granite, remains: None },
                ],
            ),
            HostMessage::Embers(vec![(pos, 0x83)]),
            HostMessage::Board(pos, Board::default()),
            HostMessage::News(News::Knock(Vec3::ONE, Effect::Wood, 0.5)),
            HostMessage::News(News::Tell("HI".to_string())),
            HostMessage::News(News::Say("Sam".to_string(), "HI".to_string())),
            HostMessage::News(News::Hurt(14.0, Vec3::ONE)),
            HostMessage::News(News::Loot(Block::Clay.into(), 3)),
            HostMessage::News(News::Throw(Vec3::ONE, Vec3::X * 9.0)),
            HostMessage::News(News::Shove(Vec3::new(8.0, 3.0, 0.0))),
            HostMessage::News(News::Land(Address { galaxy: 4, star: 7, orbit: 2 }, 240.1)),
            HostMessage::Snapshot(Snapshot {
                number: 5,
                echo: 4,
                time_of_day: 0.25,
                day_speed: 5e6,
                clock: 1234.5,
                forecast: Forecast::Storm,
                eruption: Some(Sight {
                    middle: IVec2::new(-900, 4),
                    age: 12.5,
                    fill: 0.75,
                    level: 300,
                }),
                disaster: Some(disasters::Sight {
                    kind: disasters::Kind::Meteor,
                    age: 3.5,
                    start: Vec2::new(-70.5, 12.0),
                    heading: Vec2::Y,
                    shape: 77,
                }),
                players: vec![(0, pose), (3, pose)],
                near: Vec3::new(100.0, 64.0, -100.0),
                animals: vec![Sighting {
                    id: 77,
                    kind: Kind::Bee,
                    position: Vec3::new(40.5, 70.0, -30.25),
                    yaw: std::f32::consts::PI,
                    is_grazing: true,
                    on_ground: false,
                    grown: 1.0,
                    genes: Some(Genes::PLAIN),
                }],
                vehicles: vehicles.sights(pos.as_vec3(), 0),
                workings: Overview::default(),
            }),
        ];
        for message in messages {
            let bytes = message.encode();
            for i in 0..bytes.len() {
                // Cut short, it may mean something else, but it never breaks anything.
                HostMessage::decode(&bytes[..i]);
                let mut damaged = bytes.clone();
                damaged[i] ^= 0xFF;
                HostMessage::decode(&damaged);
                GuestMessage::decode(&damaged);
            }
            assert_eq!(HostMessage::decode(&bytes), Some(message));
        }
        assert_eq!(tidy_name("  Sam <3 the\u{1F600} very long name "), "Sam 3 the very");
    }
}
