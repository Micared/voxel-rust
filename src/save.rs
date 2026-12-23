//! Keeps the world on disk. The land itself comes from the seed, so only what changed is
//! stored, along with where the player was.

use std::{
    collections::{BTreeSet, HashMap},
    env, fs,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{SystemTime, UNIX_EPOCH},
};

use glam::{IVec2, IVec3, Vec3};

use crate::{
    chunk::{Block, HEIGHT, SIZE},
    eruptions::{Chamber, Chambers},
    hotbar::SLOTS,
    life::Survivor,
    mods,
    mobs::{Animal, Herds, Kind},
    shape::Remains,
    terrain::EDITION,
    world::Changes,
};

const MAGIC: &[u8; 4] = b"VOXW";
/// Goes up whenever the format changes. The first one didn't store the edition of the land,
/// the second one had no animals, the third one had volcanoes that never ran dry, the
/// fourth one had no blocks from mods, and the fifth one had no survival.
const VERSION: u32 = 6;
const CHECKSUM_BYTES: usize = 8;

/// Everything that makes up a saved game.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    /// The rules that the land was made with.
    pub edition: u32,
    pub seed: u32,
    pub time_of_day: f32,
    /// Where the player's feet are, and the direction of their eyes.
    pub position: Vec3,
    pub looking: Vec3,
    pub is_flying: bool,
    pub slots: [Block; SLOTS],
    pub selected: usize,
    pub changes: Changes,
    pub herds: Herds,
    /// The volcanoes that aren't full.
    pub chambers: Chambers,
    pub survivor: Survivor,
}

impl Save {
    /// The numbers of every block from a mod, wherever they are.
    fn mod_blocks(&self) -> BTreeSet<u8> {
        let edits = self.changes.edits.values().flat_map(HashMap::values).copied();
        let carvings = self.changes.carvings.values().flat_map(HashMap::values);
        self.slots
            .into_iter()
            .chain(edits)
            .chain(carvings.map(|remains| remains.block))
            .filter_map(|block| match block {
                Block::Mod(number) => Some(number),
                _ => None,
            })
            .chain(self.survivor.pack.mod_blocks())
            .collect()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        put_u32(&mut bytes, VERSION);
        put_mod_blocks(&mut bytes, self.mod_blocks());
        put_u32(&mut bytes, self.edition);
        put_u32(&mut bytes, self.seed);
        let numbers = [self.time_of_day]
            .into_iter()
            .chain(self.position.to_array())
            .chain(self.looking.to_array());
        for number in numbers {
            bytes.extend(number.to_le_bytes());
        }
        bytes.extend([self.is_flying as u8, self.selected as u8]);
        for block in self.slots {
            bytes.extend(encode_block(block));
        }

        put_u32(&mut bytes, self.changes.edits.len() as u32);
        for (&chunk, edits) in &self.changes.edits {
            put_chunk(&mut bytes, chunk, edits.len());
            for (&pos, &block) in edits {
                put_u32(&mut bytes, pack(pos));
                bytes.extend(encode_block(block));
            }
        }
        put_u32(&mut bytes, self.changes.carvings.len() as u32);
        for (&chunk, carvings) in &self.changes.carvings {
            put_chunk(&mut bytes, chunk, carvings.len());
            for (&pos, remains) in carvings {
                put_u32(&mut bytes, pack(pos));
                bytes.extend(encode_block(remains.block));
                bytes.extend(remains.cells.to_le_bytes());
            }
        }

        put_u32(&mut bytes, self.herds.settled.len() as u32);
        for chunk in &self.herds.settled {
            bytes.extend(chunk.x.to_le_bytes());
            bytes.extend(chunk.y.to_le_bytes());
        }
        put_u32(&mut bytes, self.herds.animals.len() as u32);
        for animal in &self.herds.animals {
            let kind = Kind::ALL.iter().position(|&kind| kind == animal.kind);
            bytes.push(kind.expect("every animal has a number") as u8);
            let places = [animal.position, animal.home].map(|place| place.to_array());
            for number in places.into_iter().flatten().chain([animal.yaw]) {
                bytes.extend(number.to_le_bytes());
            }
        }

        put_u32(&mut bytes, self.chambers.len() as u32);
        for (middle, chamber) in &self.chambers {
            bytes.extend(middle.x.to_le_bytes());
            bytes.extend(middle.y.to_le_bytes());
            bytes.extend(chamber.fill.to_le_bytes());
            bytes.extend(chamber.level.to_le_bytes());
        }

        self.survivor.put(&mut bytes);

        let checksum = checksum(&bytes);
        bytes.extend(checksum.to_le_bytes());
        bytes
    }

    /// Gives nothing if the data is damaged, or comes from another version.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (bytes, stored) = bytes.split_last_chunk::<CHECKSUM_BYTES>()?;
        if checksum(bytes) != u64::from_le_bytes(*stored) {
            return None;
        }
        let mut reader = Reader::new(bytes);
        if reader.take::<4>()? != *MAGIC {
            return None;
        }
        let version = reader.u32()?;
        if version >= 5 {
            reader.mod_blocks()?;
        }
        let edition = match version {
            1 => 1,
            2..=VERSION => reader.u32()?,
            _ => return None,
        };
        if !(1..=EDITION).contains(&edition) {
            return None;
        }
        let seed = reader.u32()?;
        let time_of_day = reader.f32()?;
        let position = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
        let looking = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
        let [is_flying, selected] = reader.take()?;
        let mut slots = [Block::Air; SLOTS];
        for slot in &mut slots {
            *slot = reader.block()?;
        }

        let mut changes = Changes::default();
        for _ in 0..reader.u32()? {
            let (chunk, count) = reader.chunk()?;
            let edits = changes.edits.entry(chunk).or_insert_with(HashMap::new);
            for _ in 0..count {
                edits.insert(unpack(reader.u32()?)?, reader.block()?);
            }
        }
        for _ in 0..reader.u32()? {
            let (chunk, count) = reader.chunk()?;
            let carvings = changes.carvings.entry(chunk).or_insert_with(HashMap::new);
            for _ in 0..count {
                let pos = unpack(reader.u32()?)?;
                let block = reader.block()?;
                let cells = u64::from_le_bytes(reader.take()?);
                carvings.insert(pos, Remains { block, cells });
            }
        }

        let mut herds = Herds::default();
        if version >= 3 {
            for _ in 0..reader.u32()? {
                let (x, z) = (reader.take()?, reader.take()?);
                let chunk = IVec2::new(i32::from_le_bytes(x), i32::from_le_bytes(z));
                herds.settled.insert(chunk);
            }
            for _ in 0..reader.u32()? {
                let [kind] = reader.take()?;
                herds.animals.push(Animal {
                    kind: *Kind::ALL.get(kind as usize)?,
                    position: Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?),
                    home: Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?),
                    yaw: reader.f32()?,
                });
            }
        }

        let mut chambers = Chambers::new();
        if version >= 4 {
            for _ in 0..reader.u32()? {
                let (x, z) = (reader.take()?, reader.take()?);
                let middle = IVec2::new(i32::from_le_bytes(x), i32::from_le_bytes(z));
                let fill = reader.f32()?;
                let level = i32::from_le_bytes(reader.take()?);
                chambers.insert(middle, Chamber { fill, level });
            }
        }

        let survivor = if version >= 6 { Survivor::read(&mut reader)? } else { Survivor::default() };

        let is_sound = reader.0.is_empty() && (selected as usize) < SLOTS && looking != Vec3::ZERO;
        is_sound.then_some(Self {
            edition,
            seed,
            time_of_day,
            position,
            looking,
            is_flying: is_flying != 0,
            slots,
            selected: selected as usize,
            changes,
            herds,
            chambers,
            survivor,
        })
    }
}

pub fn put_u32(bytes: &mut Vec<u8>, number: u32) {
    bytes.extend(number.to_le_bytes());
}

/// Writes down what the numbers of blocks from mods stand for. They change with the mods that
/// are there, but the names don't.
pub fn put_mod_blocks(bytes: &mut Vec<u8>, numbers: BTreeSet<u8>) {
    bytes.push(numbers.len() as u8);
    for number in numbers {
        let id = &mods::get(number).id;
        bytes.extend([number, id.len() as u8]);
        bytes.extend(id.as_bytes());
    }
}

fn put_chunk(bytes: &mut Vec<u8>, chunk: IVec2, count: usize) {
    bytes.extend(chunk.x.to_le_bytes());
    bytes.extend(chunk.y.to_le_bytes());
    put_u32(bytes, count as u32);
}

/// Squeezes a position inside a chunk into one number.
fn pack(pos: IVec3) -> u32 {
    ((pos.y * SIZE + pos.z) * SIZE + pos.x) as u32
}

fn unpack(number: u32) -> Option<IVec3> {
    let number = i32::try_from(number).ok()?;
    let pos = IVec3::new(
        number % SIZE,
        number / (SIZE * SIZE),
        number / SIZE % SIZE,
    );
    (pos.y < HEIGHT).then_some(pos)
}

/// Every kind of block and its number in saved worlds. These numbers can never change, so
/// new blocks go at the end.
pub const BLOCKS: [Block; 43] = [
    Block::Air,
    Block::Grass,
    Block::ForestGrass,
    Block::DryGrass,
    Block::Dirt,
    Block::Stone,
    Block::Sandstone,
    Block::Limestone,
    Block::Granite,
    Block::Basalt,
    Block::CoalOre,
    Block::IronOre,
    Block::CopperOre,
    Block::GoldOre,
    Block::DiamondOre,
    Block::Crystal,
    Block::Sand,
    Block::Snow,
    Block::Wood,
    Block::OakLeaves,
    Block::PineLeaves,
    Block::Cactus,
    Block::Ice,
    Block::Lava,
    Block::Obsidian,
    Block::Water,
    Block::Tnt,
    Block::Shale,
    Block::Slate,
    Block::Marble,
    Block::Quartzite,
    Block::Andesite,
    Block::Salt,
    Block::Clay,
    Block::RedSoil,
    Block::Peat,
    Block::Gravel,
    Block::BandedIron,
    Block::Sulfur,
    Block::Planks,
    Block::Workbench,
    Block::Furnace,
    Block::Lamp,
];
/// Number for running water, which is followed by its amount.
const FLOW: u8 = 255;
/// The same for lava that doesn't fill its block.
const LAVA_FLOW: u8 = 254;
/// And for blocks from mods, followed by their number.
const MOD: u8 = 253;
/// Electric parts begin here, each followed by its state.
const PARTS: u8 = 200;

pub fn encode_block(block: Block) -> [u8; 2] {
    match block {
        Block::Flow(amount) => [FLOW, amount],
        Block::LavaFlow(amount) => [LAVA_FLOW, amount],
        Block::Mod(number) => [MOD, number],
        Block::Part(part, state) => [PARTS + part as u8, state],
        _ => {
            let number = BLOCKS.iter().position(|&other| other == block);
            [number.expect("every block has a number") as u8, 0]
        }
    }
}

/// The bytes that are left, and what the numbers of blocks from mods stand for.
pub struct Reader<'a>(&'a [u8], HashMap<u8, Block>);

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self(bytes, HashMap::new())
    }

    /// Whatever hasn't been read yet.
    pub fn rest(&self) -> &'a [u8] {
        self.0
    }

    pub fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (taken, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*taken)
    }

    /// Text that begins with its length.
    pub fn text(&mut self) -> Option<&'a str> {
        let [length] = self.take()?;
        let (text, rest) = self.0.split_at_checked(length as usize)?;
        self.0 = rest;
        std::str::from_utf8(text).ok()
    }

    /// Learns what the numbers of blocks from mods stand for.
    pub fn mod_blocks(&mut self) -> Option<()> {
        let [count] = self.take()?;
        for _ in 0..count {
            let [number] = self.take()?;
            let block = mods::find_or_stand_in(self.text()?)?;
            self.1.insert(number, block);
        }
        Some(())
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    pub fn f32(&mut self) -> Option<f32> {
        self.take()
            .map(f32::from_le_bytes)
            .filter(|number| number.is_finite())
    }

    pub fn block(&mut self) -> Option<Block> {
        match self.take()? {
            [FLOW, amount @ 1..=64] => Some(Block::Flow(amount)),
            [LAVA_FLOW, amount @ 1..=63] => Some(Block::LavaFlow(amount)),
            [MOD, number] => self.1.get(&number).copied(),
            [number @ PARTS..MOD, state] => {
                let part = crate::circuits::Part::ALL.get((number - PARTS) as usize)?;
                Some(Block::Part(*part, state))
            }
            [number, _] => BLOCKS.get(number as usize).copied(),
        }
    }

    /// A chunk's position and the number of changes in it.
    fn chunk(&mut self) -> Option<(IVec2, u32)> {
        let x = self.take().map(i32::from_le_bytes)?;
        let z = self.take().map(i32::from_le_bytes)?;
        Some((IVec2::new(x, z), self.u32()?))
    }
}

/// FNV-1a, which notices any damage that isn't deliberate.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Longest name a new world can have, in letters.
pub const MAX_NAME: usize = 24;

/// A world on disk that hasn't been opened yet.
pub struct SavedWorld {
    pub name: String,
    pub file: PathBuf,
    /// When it was last written.
    pub saved: Option<SystemTime>,
}

/// Where this computer's user keeps their worlds.
pub fn folder() -> Option<PathBuf> {
    let folder = env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/share")))?;
    Some(folder.join("Voxel Engine"))
}

/// Every world in a folder, with the latest one first.
pub fn list(folder: &Path) -> Vec<SavedWorld> {
    let Ok(entries) = fs::read_dir(folder) else {
        // The folder only appears once something has been saved.
        return Vec::new();
    };
    let mut worlds: Vec<SavedWorld> = entries
        .filter_map(|entry| {
            let file = entry.ok()?.path();
            if file.extension()? != "sav" {
                return None;
            }
            let details = fs::metadata(&file).ok()?;
            details.is_file().then(|| SavedWorld {
                name: file.file_stem().unwrap_or_default().to_string_lossy().into(),
                saved: details.modified().ok(),
                file,
            })
        })
        .collect();
    worlds.sort_by(|a, b| b.saved.cmp(&a.saved).then_with(|| a.name.cmp(&b.name)));
    worlds
}

/// Whether a letter can be part of a new world's name, which is also its file's name.
pub fn is_allowed(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == ' ' || letter == '-'
}

/// The file for a new world, or what's wrong with its name.
pub fn new_file(folder: &Path, name: &str) -> Result<PathBuf, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("TYPE A NAME FIRST");
    }
    // Windows keeps these for itself, whatever comes after the dot.
    let lower = name.to_ascii_lowercase();
    let is_port = lower.len() == 4
        && (lower.starts_with("com") || lower.starts_with("lpt"))
        && lower.ends_with(|c: char| c.is_ascii_digit());
    let is_reserved = is_port || ["con", "prn", "aux", "nul"].contains(&lower.as_str());
    if is_reserved || name.len() > MAX_NAME || !name.chars().all(is_allowed) {
        return Err("THAT NAME CAN'T BE USED");
    }
    let file = folder.join(format!("{name}.sav"));
    if file.exists() || file.with_extension("bak").exists() {
        return Err("THAT NAME IS TAKEN");
    }
    Ok(file)
}

/// The place on disk where one world is kept.
pub struct Store {
    /// Nothing if there's nowhere safe to write.
    file: Option<PathBuf>,
    writing: Option<JoinHandle<io::Result<()>>>,
    has_failed: bool,
}

impl Store {
    /// For a world that isn't meant to be kept.
    pub fn nowhere() -> Self {
        Self::new(None)
    }

    /// For a world that isn't on disk yet.
    pub fn create(file: PathBuf) -> Self {
        Self::new(Some(file))
    }

    fn new(file: Option<PathBuf>) -> Self {
        Self {
            has_failed: file.is_none(),
            file,
            writing: None,
        }
    }

    /// Loads a world, if it's there. One that can't be read is moved aside instead of
    /// being overwritten, and then its backup is used.
    pub fn open(file: PathBuf) -> (Self, Option<Save>) {
        let backup = file.with_extension("bak");
        let save = match fs::read(&file) {
            Ok(bytes) => Save::decode(&bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return (Self::new(Some(file)), None);
            }
            Err(_) => None,
        };
        if save.is_some() {
            if let Err(error) = fs::copy(&file, &backup) {
                eprintln!("could not back up the world: {error}");
            }
            return (Self::new(Some(file)), save);
        }

        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        let aside = file.with_extension(format!("{seconds}.unreadable"));
        eprintln!("could not read the saved world, so it's moved to {}", aside.display());
        if let Err(error) = fs::rename(&file, &aside) {
            eprintln!("could not move it, so nothing will be saved: {error}");
            return (Self::new(None), None);
        }
        let save = fs::read(&backup).ok().and_then(|bytes| Save::decode(&bytes));
        // Put it back right away, or the world would be missing from the list.
        if save.is_some()
            && let Err(error) = fs::copy(&backup, &file)
        {
            eprintln!("could not put the backup back: {error}");
        }
        (Self::new(Some(file)), save)
    }

    /// Writes the world in the background, unless that's still going on from last time.
    pub fn save(&mut self, save: Save) {
        self.check();
        if self.writing.is_none()
            && let Some(file) = self.file.clone()
        {
            self.writing = Some(std::thread::spawn(move || write(&file, &save.encode())));
        }
    }

    /// Writes the world and waits until it's done.
    pub fn save_now(&mut self, save: Save) {
        self.finish();
        self.save(save);
        self.finish();
    }

    /// Whether the last attempt to save went wrong.
    pub fn has_failed(&mut self) -> bool {
        self.check();
        self.has_failed
    }

    fn check(&mut self) {
        if self.writing.as_ref().is_some_and(JoinHandle::is_finished) {
            self.finish();
        }
    }

    fn finish(&mut self) {
        let Some(writing) = self.writing.take() else {
            return;
        };
        let result = writing
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("saving stopped halfway")));
        self.has_failed = result.is_err();
        if let Err(error) = result {
            eprintln!("could not save the world: {error}");
        }
    }
}

/// Replaces a file in one go, so a crash or power cut never leaves half of one.
fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let unfinished = file.with_extension("tmp");
    let mut output = fs::File::create(&unfinished)?;
    output.write_all(bytes)?;
    output.sync_all()?;
    drop(output);
    fs::rename(&unfinished, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn survivor() -> Survivor {
        use crate::items::{Item, Thing, Tier, ToolKind};
        let mut survivor = Survivor { is_on: true, ..Survivor::default() };
        survivor.life.health = 41.5;
        survivor.pack.add(Item::Tool(ToolKind::Axe, Tier::Steel), 1);
        survivor.pack.add(Thing::Arrow.into(), 120);
        survivor.pack.wear(0);
        survivor
    }

    fn example() -> Save {
        let mut changes = Changes::default();
        let edits = changes.edits.entry(IVec2::new(-3, 7)).or_default();
        let liquids = [Block::Flow(1), Block::Flow(64), Block::LavaFlow(1), Block::LavaFlow(63)];
        for (i, block) in BLOCKS.into_iter().chain(liquids).enumerate() {
            let i = i as i32;
            edits.insert(IVec3::new(i % SIZE, HEIGHT - 1 - i / SIZE, SIZE - 1), block);
        }
        changes.carvings.entry(IVec2::new(i32::MIN, 0)).or_default().insert(
            IVec3::new(31, 5, 2),
            Remains {
                block: Block::Granite,
                cells: 0x0123_4567_89AB_CDEF,
            },
        );
        Save {
            edition: EDITION,
            seed: 1337,
            time_of_day: 0.75,
            position: Vec3::new(-384.5, 70.1, 12.25),
            looking: Vec3::new(0.6, 0.0, -0.8),
            is_flying: true,
            slots: [Block::Obsidian; SLOTS],
            selected: 11,
            changes,
            herds: Herds {
                animals: Kind::ALL
                    .map(|kind| Animal {
                        kind,
                        position: Vec3::new(-4.5, 70.0, 9.25),
                        home: Vec3::new(-1.5, 69.0, 3.5),
                        yaw: -1.25,
                    })
                    .to_vec(),
                settled: [IVec2::new(-9, 4), IVec2::ZERO].into(),
            },
            chambers: [(IVec2::new(-70, 900), Chamber { fill: 0.4, level: 56 })].into(),
            survivor: survivor(),
        }
    }

    #[test]
    fn saves_survive_a_round_trip_and_damage_is_noticed() {
        let save = example();
        let bytes = save.encode();
        assert_eq!(Save::decode(&bytes), Some(save));
        for i in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[i] ^= 4;
            assert_eq!(Save::decode(&damaged), None);
            assert_eq!(Save::decode(&bytes[..i]), None);
        }
    }

    /// Reads every world in the folder that SAVES is set to, without changing any.
    #[test]
    #[ignore = "needs a folder with worlds"]
    fn real_worlds_open() {
        let Some(folder) = env::var_os("SAVES") else {
            return;
        };
        for world in list(Path::new(&folder)) {
            let bytes = fs::read(&world.file).unwrap();
            let save = Save::decode(&bytes);
            println!("world {}: version {}, opens: {}", world.name, bytes[4], save.is_some());
            let save = save.unwrap();
            assert_eq!(Save::decode(&save.encode()), Some(save));
        }
    }

    #[test]
    fn older_worlds_still_open() {
        let full = Save {
            survivor: Survivor::default(),
            chambers: Chambers::new(),
            ..example()
        };
        let save = Save {
            survivor: Survivor::default(),
            herds: Herds::default(),
            chambers: Chambers::new(),
            ..example()
        };
        let seal = |bytes: &[u8]| [bytes, &checksum(bytes).to_le_bytes()].concat();
        // The fifth version ended before everything about survival.
        let mut survival = Vec::new();
        Survivor::default().put(&mut survival);
        let mut bytes = full.encode();
        bytes.truncate(bytes.len() - CHECKSUM_BYTES - survival.len());
        bytes[4] = 5;
        assert_eq!(Save::decode(&seal(&bytes)), Some(full.clone()));
        // The third version ended before the count of volcanoes, and the second one before
        // the two counts of the herds as well.
        let mut bytes = full.encode();
        bytes.truncate(bytes.len() - CHECKSUM_BYTES - survival.len() - 4);
        // None of them had the count of blocks from mods.
        assert_eq!(bytes.remove(8), 0);
        bytes[4] = 3;
        assert_eq!(Save::decode(&seal(&bytes)), Some(full));
        let mut bytes = save.encode();
        bytes.truncate(bytes.len() - CHECKSUM_BYTES - survival.len() - 12);
        bytes.remove(8);
        bytes[4] = 2;
        assert_eq!(Save::decode(&seal(&bytes)), Some(save.clone()));
        bytes.drain(8..12);
        bytes[4] = 1;
        assert_eq!(Save::decode(&seal(&bytes)), Some(Save { edition: 1, ..save }));
    }

    #[test]
    fn blocks_from_mods_survive_their_mod_going_missing() {
        let block = mods::find_or_stand_in("Test Mod:Thing").unwrap();
        assert_eq!(mods::find_or_stand_in("Test Mod:Thing"), Some(block));
        let mut save = example();
        save.slots[3] = block;
        let bytes = save.encode();
        assert_eq!(Save::decode(&bytes), Some(save));

        // On another computer, nobody has heard of it.
        let place = bytes.windows(5).position(|part| part == b"Thing").unwrap();
        let mut other = bytes[..bytes.len() - CHECKSUM_BYTES].to_vec();
        other[place..place + 5].copy_from_slice(b"Other");
        let sum = checksum(&other).to_le_bytes();
        other.extend(sum);
        let loaded = Save::decode(&other).unwrap();
        let Block::Mod(number) = loaded.slots[3] else {
            panic!("it turned into {:?}", loaded.slots[3]);
        };
        assert!(mods::get(number).is_missing);
        assert_eq!(loaded.encode().len(), other.len());
    }

    #[test]
    fn unreadable_worlds_are_kept_and_the_backup_takes_over() {
        let folder = env::temp_dir().join(format!("voxel-rust-test-{}", std::process::id()));
        let file = folder.join("world.sav");
        let (_, nothing) = Store::open(file.clone());
        assert_eq!(nothing, None);
        assert!(list(&folder).is_empty());
        assert_eq!(new_file(&folder, " world "), Ok(file.clone()));
        let mut store = Store::create(file.clone());
        let first = example();
        store.save_now(first.clone());
        assert!(!store.has_failed());

        // Opening it makes a backup, and saving again leaves that alone.
        let (mut store, loaded) = Store::open(file.clone());
        assert_eq!(loaded.as_ref(), Some(&first));
        for name in ["world", "", "  ", "NUL", "com1", "../up", "a.b"] {
            assert!(new_file(&folder, name).is_err(), "{name}");
        }
        // Another world has nothing to do with this one.
        let other = new_file(&folder, "Other").unwrap();
        Store::create(other.clone()).save_now(first.clone());
        assert_eq!(list(&folder).len(), 2);
        fs::remove_file(other).unwrap();
        let second = Save {
            seed: 5,
            ..first.clone()
        };
        store.save_now(second.clone());
        assert_eq!(Save::decode(&fs::read(&file).unwrap()), Some(second));

        fs::write(&file, b"nonsense").unwrap();
        let (_, loaded) = Store::open(file.clone());
        assert_eq!(loaded.as_ref(), Some(&first));
        assert_eq!(list(&folder).len(), 1);
        let kept = fs::read_dir(&folder)
            .unwrap()
            .filter_map(|entry| fs::read(entry.unwrap().path()).ok())
            .any(|bytes| bytes == b"nonsense");
        assert!(kept);
        assert_eq!(Save::decode(&fs::read(&file).unwrap()), Some(first));
        fs::remove_dir_all(&folder).unwrap();
    }
}
