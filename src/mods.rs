//! Extra blocks, ores and textures that players add themselves. A mod is a folder with a text
//! file and pictures in it. There's no code in one, so it can't do anything but describe things.

use std::{
    collections::HashMap,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

use glam::{IVec2, IVec3, Vec3};

use crate::{
    chunk::{Block, Fuel, HEIGHT, SIZE, Shine},
    noise::Noise,
    save,
    sound::Effect,
    spirits::{Design, MOST_DAYS, MOST_HASTE, Power},
    techniques::{self, Look, RANKS, Rule, Technique},
    textures::{GLINTS, Layer, RESOLUTION, SWAYS, Texture},
};

/// Most kinds of block that mods can add in total.
const MAX_BLOCKS: usize = 250;
/// Largest file worth reading, in bytes.
const MAX_FILE: u64 = 1_000_000;
/// Longest name of a mod's folder, in letters.
const MAX_MOD_NAME: usize = 40;
/// Ore forms in cubes this wide, each with room for one vein.
const VEIN_CELL: i32 = 8;
/// Folders that start with this are switched off.
const OFF: char = '_';

const GUIDE: &str = include_str!("../mods/HOW TO MAKE MODS.txt");
const EXAMPLE: [(&str, &[u8]); 4] = [
    ("mod.txt", include_bytes!("../mods/_Gemstones/mod.txt")),
    ("ruby ore.png", include_bytes!("../mods/_Gemstones/ruby ore.png")),
    ("ruby.png", include_bytes!("../mods/_Gemstones/ruby.png")),
    ("lantern.png", include_bytes!("../mods/_Gemstones/lantern.png")),
];

const TEXTS: [(&str, &str); 5] = [
    ("_Eventide", include_str!("../mods/Eventide/mod.txt")),
    ("_Plumbob", include_str!("../mods/Plumbob/mod.txt")),
    ("_Stillwater", include_str!("../mods/Stillwater/mod.txt")),
    ("_Faultwork", include_str!("../mods/Faultwork/mod.txt")),
    ("_Basins", include_str!("../mods/Basins/mod.txt")),
];

/// Colours in linear light, row by row from the top left.
pub type Picture = Vec<Vec3>;

/// A kind of block that comes from a mod.
pub struct ModBlock {
    /// The mod and the block's name, which is how saved worlds remember it.
    pub id: String,
    pub name: String,
    /// The top, sides and bottom.
    pub layers: [Layer; 3],
    pub is_loose: bool,
    pub is_leafy: bool,
    pub shine: Option<Shine>,
    pub sound: Effect,
    pub erosion: f32,
    pub fuel: Option<Fuel>,
    pub melts: Option<f32>,
    /// Whether it only stands in for a block whose mod isn't there.
    pub is_missing: bool,
}

impl ModBlock {
    fn new(id: String, name: String, layers: [Layer; 3]) -> Self {
        Self {
            id,
            name,
            layers,
            is_loose: false,
            is_leafy: false,
            shine: None,
            sound: Effect::Stone,
            erosion: 0.0005,
            fuel: None,
            melts: Some(1200.0),
            is_missing: false,
        }
    }

    fn missing(id: &str) -> Self {
        let name = id.split_once(':').map_or(id, |(_, name)| name);
        Self {
            is_missing: true,
            erosion: 0.0,
            melts: None,
            ..Self::new(
                id.to_string(),
                format!("{name} - mod is missing"),
                [Texture::Unknown.into(); 3],
            )
        }
    }
}

/// Every block from a mod. They're never removed, so their numbers stay good until the game
/// closes.
static BLOCKS: [OnceLock<ModBlock>; MAX_BLOCKS] = [const { OnceLock::new() }; MAX_BLOCKS];
/// Everything else that the mods brought along.
static PACK: OnceLock<Pack> = OnceLock::new();

#[derive(Default)]
struct Pack {
    pictures: Vec<Picture>,
    /// New pictures for textures that the game already has, by their number.
    replaced: HashMap<u16, Picture>,
    ores: Vec<Ore>,
    spirits: Vec<Design>,
    techniques: Vec<Technique>,
    /// What to say about it on the first screen.
    note: Option<String>,
}

/// Looks up a block by its number.
pub fn get(number: u8) -> &'static ModBlock {
    BLOCKS[number as usize]
        .get()
        .expect("only registered blocks have numbers")
}

/// Every block that can be placed.
pub fn blocks() -> impl Iterator<Item = Block> {
    (0u8..)
        .zip(&BLOCKS)
        .map_while(|(number, slot)| Some((number, slot.get()?)))
        .filter(|(_, block)| !block.is_missing)
        .map(|(number, _)| Block::Mod(number))
}

/// Gives a block a number, unless there's no room left. One that's already known keeps its own.
fn register(mut block: ModBlock) -> Option<Block> {
    for (number, slot) in (0u8..).zip(&BLOCKS) {
        if let Err(returned) = slot.set(block) {
            block = returned;
            if slot.get().is_some_and(|known| known.id == block.id) {
                return Some(Block::Mod(number));
            }
        } else {
            return Some(Block::Mod(number));
        }
    }
    None
}

/// The block with an id from a saved world. If its mod is gone, something else stands in for
/// it, so that it's still there when the mod comes back.
pub fn find_or_stand_in(id: &str) -> Option<Block> {
    register(ModBlock::missing(id))
}

/// A number that's the same for everyone with the same blocks and ores from mods. Playing
/// together only works if the land looks the same to all.
pub fn fingerprint() -> u64 {
    let known = BLOCKS.iter().map_while(OnceLock::get);
    let mut parts: Vec<String> = known
        .filter(|block| !block.is_missing)
        .map(|block| block.id.clone())
        .collect();
    for ore in PACK.get().map_or(&[][..], |pack| &pack.ores) {
        let Ore {
            block,
            within,
            lowest,
            highest,
            chance,
            radius,
            salt,
        } = ore;
        parts.push(format!("{block:?} {within:?} {lowest} {highest} {chance} {radius} {salt}"));
    }
    // Others are told about these by their numbers.
    for spirit in spirits() {
        parts.push(format!("{} {:?} {}", spirit.name, spirit.power, spirit.lasts));
    }
    for Technique { name, effect, cost, cooldown, range, radius, strength, lasts, rank, needs, is_cone, .. } in techniques() {
        parts.push(format!("{name} {effect:?} {cost} {cooldown} {range} {radius} {strength} {lasts} {rank} {needs:?} {is_cone}"));
    }
    let bytes = parts.iter().flat_map(|part| part.bytes().chain([0]));
    bytes.fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Pictures that follow the game's own.
pub fn pictures() -> &'static [Picture] {
    PACK.get().map_or(&[], |pack| &pack.pictures)
}

pub fn replacement(texture: Texture) -> Option<&'static Picture> {
    PACK.get()?.replaced.get(&(texture as u16))
}

/// Every spirit that can be called.
pub fn spirits() -> &'static [Design] {
    PACK.get().map_or(&[], |pack| &pack.spirits)
}

/// Every technique that can be used.
pub fn techniques() -> &'static [Technique] {
    PACK.get().map_or(&[], |pack| &pack.techniques)
}

/// Something to say about the mods on the first screen, if there are any.
pub fn note() -> Option<&'static str> {
    PACK.get()?.note.as_deref()
}

/// Swaps rock for ore from a mod, wherever there is some.
pub fn enrich(noise: &Noise, pos: IVec3, rock: Block) -> Block {
    let ores = PACK.get().map_or(&[][..], |pack| &pack.ores);
    let ore = ores.iter().find(|ore| ore.is_at(noise, pos, rock));
    ore.map_or(rock, |ore| ore.block)
}

struct Ore {
    block: Block,
    within: Vec<Block>,
    lowest: i32,
    highest: i32,
    /// Chance that a cube holds a vein, and the vein's radius in blocks.
    chance: f32,
    radius: f32,
    /// Keeps the veins of different ores apart.
    salt: IVec3,
}

impl Ore {
    fn is_at(&self, noise: &Noise, pos: IVec3, rock: Block) -> bool {
        if !(self.lowest..=self.highest).contains(&pos.y) || !self.within.contains(&rock) {
            return false;
        }
        let size = IVec3::splat(VEIN_CELL);
        let cell = pos.div_euclid(size) + self.salt;
        let roll = noise.hash3(cell + IVec3::splat(50_021)) as f32 / u32::MAX as f32;
        if roll >= self.chance {
            return false;
        }
        let place = noise.hash3(cell) as i32;
        let middle = IVec3::new(place & 3, place >> 2 & 3, place >> 4 & 3) + 2;
        (pos.rem_euclid(size) - middle).as_vec3().length() <= self.radius
    }
}

/// The mods that were downloaded along with the game, if there are any beside it.
fn beside_game() -> Option<PathBuf> {
    let folder = std::env::current_exe().ok()?.parent()?.join("mods");
    folder.is_dir().then_some(folder)
}

/// Where players keep mods of their own, next to the worlds.
fn beside_worlds() -> Option<PathBuf> {
    save::folder().map(|folder| folder.join("mods"))
}

/// Where the mods are, or most of them.
pub fn folder() -> Option<PathBuf> {
    beside_game().or_else(beside_worlds)
}

/// Shows the folder with the mods in a window of its own.
pub fn open_folder() -> bool {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    folder().is_some_and(|folder| Command::new(program).arg(folder).spawn().is_ok())
}

/// Reads every mod. Has to happen before anything is drawn.
pub fn load() {
    let (game, worlds) = (beside_game(), beside_worlds());
    if game.is_none()
        && let Some(folder) = worlds.as_ref().filter(|folder| !folder.exists())
        && let Err(error) = write_example(folder)
    {
        eprintln!("could not make a folder for mods: {error}");
    }
    let folders: Vec<PathBuf> = game.into_iter().chain(worlds).filter(|folder| folder.is_dir()).collect();
    load_all(&folders);
}

/// Reads every mod in a folder, and leaves a report there.
#[cfg(test)]
pub fn load_from(folder: &Path) {
    load_all(&[folder.to_path_buf()]);
}

/// Reads every mod in some folders, and leaves a report in the first one.
fn load_all(folders: &[PathBuf]) {
    let Some(folder) = folders.first() else {
        return;
    };
    let mut loader = Loader::default();
    loader.add_all(folders);
    let mut report = loader.report();
    if !report.is_empty() {
        let places: String = folders.iter().map(|folder| format!("Looked in {}\r\n", folder.display())).collect();
        report.insert_str(0, &places);
        eprint!("{report}");
        if let Err(error) = fs::write(folder.join("report.txt"), report) {
            eprintln!("could not write the report about mods: {error}");
        }
    }
    let _ = PACK.set(loader.finish());
}

fn write_example(folder: &Path) -> std::io::Result<()> {
    let example = folder.join("_Gemstones");
    fs::create_dir_all(&example)?;
    fs::write(folder.join("HOW TO MAKE MODS.txt"), GUIDE)?;
    for (name, bytes) in EXAMPLE {
        fs::write(example.join(name), bytes)?;
    }
    // These are switched off as well, until someone wants them.
    for (name, text) in TEXTS {
        let spirit = folder.join(name);
        fs::create_dir_all(&spirit)?;
        fs::write(spirit.join("mod.txt"), text)?;
    }
    Ok(())
}

/// One part of a mod's text file, such as a block.
#[derive(Debug, PartialEq)]
struct Section {
    line: usize,
    /// The first word between the brackets, and the rest.
    kind: String,
    name: String,
    /// Each with the number of its line.
    values: Vec<(usize, String, String)>,
}

impl Section {
    fn get(&self, key: &str) -> Option<&str> {
        let found = self.values.iter().find(|(_, other, _)| other == key);
        found.map(|(.., value)| value.as_str())
    }

    fn number(&self, key: &str, low: f32, high: f32) -> Result<Option<f32>, String> {
        let Some(value) = self.get(key) else {
            return Ok(None);
        };
        match value.parse::<f32>() {
            Ok(number) if (low..=high).contains(&number) => Ok(Some(number)),
            _ => Err(format!("{key} should be a number from {low} to {high}, not \"{value}\"")),
        }
    }

    fn is_on(&self, key: &str) -> Result<bool, String> {
        match self.get(key).map(str::to_ascii_lowercase).as_deref() {
            Some("yes") => Ok(true),
            None | Some("no") => Ok(false),
            Some(other) => Err(format!("{key} should be yes or no, not \"{other}\"")),
        }
    }

    /// Complains about anything that isn't in a list, because it's probably a typing mistake.
    fn check_keys(&self, known: &[&str]) -> Result<(), String> {
        for (i, (line, key, _)) in self.values.iter().enumerate() {
            if !known.contains(&key.as_str()) {
                return Err(format!("line {line}: there's no setting called \"{key}\""));
            }
            if self.values[..i].iter().any(|(_, other, _)| other == key) {
                return Err(format!("line {line}: {key} is there twice"));
            }
        }
        Ok(())
    }
}

fn parse(text: &str) -> Result<Vec<Section>, String> {
    let mut sections: Vec<Section> = Vec::new();
    // Some editors put an invisible mark at the start.
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let (number, line) = (i + 1, line.trim());
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            let header = header
                .strip_suffix(']')
                .ok_or(format!("line {number}: the ] is missing"))?;
            let (kind, name) = header.trim().split_once(' ').unwrap_or((header, ""));
            sections.push(Section {
                line: number,
                kind: kind.to_ascii_lowercase(),
                name: name.trim().to_string(),
                values: Vec::new(),
            });
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or(format!("line {number}: expected something like \"sound = stone\""))?;
        let section = sections
            .last_mut()
            .ok_or(format!("line {number}: start with something like [block Ruby]"))?;
        let key = key.trim().to_ascii_lowercase();
        section.values.push((number, key, value.trim().to_string()));
    }
    Ok(sections)
}

#[derive(Default)]
struct Loader {
    pack: Pack,
    /// Names of the mods that were read, with the number of things in each.
    mods: Vec<(String, usize)>,
    problems: Vec<String>,
}

impl Loader {
    /// Reads the mods in some folders. If a mod is in several, only the first one counts, even if
    /// it's switched off there.
    fn add_all(&mut self, places: &[PathBuf]) {
        let plain_name = |path: &PathBuf| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            name.trim_start_matches(OFF).to_string()
        };
        let mut folders: Vec<PathBuf> = Vec::new();
        for place in places {
            let Ok(entries) = fs::read_dir(place) else {
                continue;
            };
            let known: Vec<String> = folders.iter().map(plain_name).collect();
            let found = entries.filter_map(|entry| Some(entry.ok()?.path()));
            folders.extend(found.filter(|path| path.is_dir() && !known.contains(&plain_name(path))));
        }
        // The same order for everyone, wherever they keep them.
        folders.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        for folder in folders {
            let name = folder.file_name().unwrap_or_default().to_string_lossy().to_string();
            if !name.starts_with([OFF, '.']) {
                self.add_mod(&name, &folder);
            }
        }
    }

    fn add_mod(&mut self, name: &str, folder: &Path) {
        let sections = if name.len() > MAX_MOD_NAME || !name.chars().all(save::is_allowed) {
            Err("the folder's name can only have up to 40 letters, digits, spaces and dashes".into())
        } else {
            read(&folder.join("mod.txt"))
                .and_then(|bytes| {
                    String::from_utf8(bytes).map_err(|_| "mod.txt isn't plain text".to_string())
                })
                .and_then(|text| parse(&text))
        };
        let sections = match sections {
            Ok(sections) => sections,
            Err(problem) => {
                self.problems.push(format!("{name}: {problem}"));
                return;
            }
        };
        let mut count = 0;
        for section in sections {
            let added = match section.kind.as_str() {
                "block" => self.add_block(name, folder, &section),
                "texture" => self.replace_texture(folder, &section),
                "spirit" => self.add_spirit(name, &section),
                "technique" => self.add_technique(name, &section),
                other => Err(format!("there's no such thing as a \"{other}\"")),
            };
            match added {
                Ok(()) => count += 1,
                Err(problem) => {
                    let place = format!("[{} {}], line {}", section.kind, section.name, section.line);
                    self.problems.push(format!("{name}: {place}: {problem}"));
                }
            }
        }
        self.mods.push((name.to_string(), count));
    }

    fn add_block(&mut self, mod_name: &str, folder: &Path, section: &Section) -> Result<(), String> {
        section.check_keys(&[
            "texture", "top", "side", "bottom", "color", "sound", "light", "glints", "leafy",
            "loose", "erosion", "burns", "catches", "melts", "veins", "vein size", "found in",
            "found from", "found to",
        ])?;
        let name = section.name.as_str();
        if name.is_empty() || name.len() > save::MAX_NAME || !name.chars().all(save::is_allowed) {
            return Err("a name can only have up to 24 letters, digits, spaces and dashes".into());
        }
        let id = format!("{mod_name}:{name}");
        if BLOCKS.iter().filter_map(OnceLock::get).any(|known| known.id == id) {
            return Err("there's already a block with that name".into());
        }

        let is_leafy = section.is_on("leafy")?;
        let mut flags = 0;
        if is_leafy {
            flags |= SWAYS;
        }
        if section.is_on("glints")? {
            flags |= GLINTS;
        }
        let shine = match section.get("light") {
            None | Some("none") => None,
            Some("warm") => Some(Shine::Warm),
            Some("violet") => Some(Shine::Violet),
            Some(other) => {
                return Err(format!("light should be warm, violet or none, not \"{other}\""));
            }
        };
        let default_sound = if is_leafy { "leaves" } else { "stone" };
        let sound = match section.get("sound").unwrap_or(default_sound) {
            "stone" => Effect::Stone,
            "soil" => Effect::Soil,
            "sand" => Effect::Sand,
            "gravel" => Effect::Gravel,
            "snow" => Effect::Snow,
            "wood" => Effect::Wood,
            "leaves" => Effect::Leaves,
            "glass" => Effect::Glass,
            other => {
                return Err(format!(
                    "sound should be stone, soil, sand, gravel, snow, wood, leaves or glass, not \"{other}\""
                ));
            }
        };
        let catches = section.number("catches", 0.0, 1.0)?.unwrap_or(0.5);
        let fuel = section.number("burns", 0.5, 600.0)?.map(|seconds| Fuel {
            seconds,
            catches,
            leaves: Block::Air,
        });
        let melts = section.number("melts", 200.0, 5000.0)?;
        let erosion = section.number("erosion", 0.0, 1.0)?;
        let is_loose = section.is_on("loose")?;
        let vein = vein(section, &id)?;
        let layers = self.layers(folder, section, flags, &id)?;

        let block = ModBlock {
            is_loose,
            is_leafy,
            shine,
            sound,
            fuel,
            erosion: erosion.unwrap_or(if is_loose { 0.03 } else { 0.0005 }),
            // Things that burn turn to ash before they'd melt.
            melts: melts.or((fuel.is_none() && !is_leafy).then_some(1200.0)),
            ..ModBlock::new(id, name.to_string(), layers)
        };
        let block = register(block).ok_or("there's no room for any more blocks")?;
        self.pack.ores.extend(vein.map(|vein| Ore { block, ..vein }));
        Ok(())
    }

    /// The pictures for the top, sides and bottom of a block.
    fn layers(
        &mut self,
        folder: &Path,
        section: &Section,
        flags: u16,
        id: &str,
    ) -> Result<[Layer; 3], String> {
        let base = match (section.get("texture"), section.get("color")) {
            (Some(file), _) => Some(self.add_picture(read_picture(folder, file)?, flags)?),
            (None, Some(color)) => Some(self.add_picture(paint(parse_color(color)?, id), flags)?),
            (None, None) => None,
        };
        let mut layers = [base; 3];
        for (layer, key) in layers.iter_mut().zip(["top", "side", "bottom"]) {
            if let Some(file) = section.get(key) {
                *layer = Some(self.add_picture(read_picture(folder, file)?, flags)?);
            }
        }
        match layers {
            [Some(top), Some(side), Some(bottom)] => Ok([top, side, bottom]),
            _ => Err("it needs a texture or a color".into()),
        }
    }

    fn add_picture(&mut self, picture: Picture, flags: u16) -> Result<Layer, String> {
        let layer = Layer::from_mod(self.pack.pictures.len(), flags)
            .ok_or("there's no room for any more pictures")?;
        self.pack.pictures.push(picture);
        Ok(layer)
    }

    fn add_spirit(&mut self, mod_name: &str, section: &Section) -> Result<(), String> {
        section.check_keys(&["power", "body", "trim", "glow", "days", "haste", "lasts"])?;
        let name = section.name.as_str();
        if name.is_empty() || name.len() > save::MAX_NAME || !name.chars().all(save::is_allowed) {
            return Err("a name can only have up to 24 letters, digits, spaces and dashes".into());
        }
        let power = match section.get("power") {
            None | Some("time") => Power::Time,
            Some("gravity") => Power::Gravity,
            Some("stillness") => Power::Stillness,
            Some("strain") => Power::Strain,
            Some(other) => {
                return Err(format!("power should be time, gravity, stillness or strain, not \"{other}\""));
            }
        };
        if power != Power::Time && (section.get("days").is_some() || section.get("haste").is_some()) {
            return Err("days and haste are only for spirits with the power of time".into());
        }
        let days = section.number("days", 1.0, MOST_DAYS)?.unwrap_or(MOST_DAYS);
        let haste = section.number("haste", 1.0, MOST_HASTE)?.unwrap_or(2.0);
        let lasts = section.number("lasts", 5.0, 600.0)?.unwrap_or(60.0);
        let mut colors = Vec::new();
        for key in ["body", "trim", "glow"] {
            let color = section.get(key).ok_or(format!("it needs a color for {key}"))?;
            colors.push(parse_color(color)?);
        }
        let mut layers = Vec::new();
        for (i, color) in colors.into_iter().enumerate() {
            layers.push(self.add_picture(paint(color, &format!("{mod_name}:{name}:{i}")), 0)?);
        }
        let (body, trim, glow) = (layers[0], layers[1], layers[2]);
        self.pack.spirits.push(Design { name: name.to_string(), power, body, trim, glow, days, haste, lasts });
        Ok(())
    }

    fn add_technique(&mut self, mod_name: &str, section: &Section) -> Result<(), String> {
        section.check_keys(&[
            "effect", "cost", "cooldown", "range", "radius", "shape", "strength", "lasts", "rank", "needs", "spirit",
            "rule", "humidity", "pressure", "look", "trim", "glow",
        ])?;
        let name = section.name.as_str();
        if name.is_empty() || name.len() > save::MAX_NAME || !name.chars().all(save::is_allowed) {
            return Err("a name can only have up to 24 letters, digits, spaces and dashes".into());
        }
        if self.pack.techniques.iter().any(|known| is_same_name(&known.name, name)) {
            return Err("there's already a technique with that name".into());
        }
        if self.pack.techniques.len() >= techniques::MOST_KNOWN {
            return Err("there's no room for any more techniques".into());
        }
        let kind = section.get("effect").ok_or("it needs an effect")?;
        let effect = match kind {
            "push" => techniques::Effect::Push,
            "pull" => techniques::Effect::Pull,
            "erode" => techniques::Effect::Erode,
            "restore" => techniques::Effect::Restore,
            "weather" => {
                let damp = section.number("humidity", -100.0, 100.0)?.unwrap_or(0.0) / 100.0;
                let pressure = section.number("pressure", -30.0, 30.0)?.unwrap_or(0.0);
                if damp == 0.0 && pressure == 0.0 {
                    return Err("it needs humidity or pressure, or it wouldn't do anything".into());
                }
                techniques::Effect::Weather { damp, pressure }
            }
            "summon" => techniques::Effect::Summon(section.get("spirit").ok_or("it needs the name of a spirit")?.to_string()),
            "domain" => techniques::Effect::Domain(match section.get("rule") {
                Some("gravity") => Rule::Gravity,
                Some("time") => Rule::Time,
                Some("weather") => Rule::Weather,
                Some("erosion") => Rule::Erosion,
                _ => return Err("rule should be gravity, time, weather or erosion".into()),
            }),
            other => {
                return Err(format!(
                    "effect should be push, pull, erode, weather, restore, summon or domain, not \"{other}\""
                ));
            }
        };
        for (key, wanted) in [("rule", "domain"), ("spirit", "summon"), ("humidity", "weather"), ("pressure", "weather")] {
            if section.get(key).is_some() && kind != wanted {
                return Err(format!("{key} is only for the effect {wanted}"));
            }
        }
        let is_domain = kind == "domain";
        let (least_wait, usual_wait) = if is_domain { (20.0, 90.0) } else { (0.5, 5.0) };
        let (small, large, usual_radius) = match kind {
            "domain" => (10.0, 40.0, 20.0),
            "weather" => (5.0, 60.0, 30.0),
            _ => (1.0, 10.0, 4.0),
        };
        let usual_time = techniques::usual_time(&effect);
        let (shortest, longest) = match kind {
            "domain" => (5.0, 60.0),
            "weather" => (10.0, 180.0),
            "erode" | "restore" => (1.0, 20.0),
            _ if section.get("lasts").is_some() => return Err(format!("lasts isn't for the effect {kind}")),
            _ => (usual_time, usual_time),
        };
        let rank = section.number("rank", 1.0, RANKS.len() as f32)?.unwrap_or(1.0) as usize;
        let cost = section.number("cost", 1.0, RANKS[RANKS.len() - 1].2)?.ok_or("it needs a cost")?;
        let (rank_name, _, most) = RANKS[rank - 1];
        if cost > most {
            return Err(format!("nobody of rank {rank} ({rank_name}) can hold more than {most} strain"));
        }
        let is_cone = match section.get("shape") {
            None | Some("cone") => true,
            Some("line") => false,
            Some(other) => return Err(format!("shape should be cone or line, not \"{other}\"")),
        };
        let look = match section.get("look") {
            None | Some("dust") => Look::Dust,
            Some("sparks") => Look::Sparks,
            Some("shards") => Look::Shards,
            Some("drops") => Look::Drops,
            Some(other) => return Err(format!("look should be dust, sparks, shards or drops, not \"{other}\"")),
        };
        let needs = section.get("needs").map(|name| if name == "any" { String::new() } else { name.to_string() });
        let mut technique = Technique {
            name: name.to_string(),
            effect,
            cost,
            cooldown: section.number("cooldown", least_wait, 600.0)?.unwrap_or(usual_wait),
            range: section.number("range", 2.0, 24.0)?.unwrap_or(12.0),
            radius: section.number("radius", small, large)?.unwrap_or(usual_radius),
            is_cone,
            strength: section.number("strength", 0.1, 3.0)?.unwrap_or(1.0),
            lasts: section.number("lasts", shortest, longest)?.unwrap_or(usual_time),
            rank,
            needs,
            look,
            trim: Texture::Stone.into(),
            glow: Texture::Stone.into(),
        };
        let color = |key: &str| parse_color(section.get(key).ok_or(format!("it needs a color for {key}"))?);
        let (trim, glow) = (color("trim")?, color("glow")?);
        technique.trim = self.add_picture(paint(trim, &format!("{mod_name}:{name}:trim")), 0)?;
        technique.glow = self.add_picture(paint(glow, &format!("{mod_name}:{name}:glow")), 0)?;
        self.pack.techniques.push(technique);
        Ok(())
    }

    fn replace_texture(&mut self, folder: &Path, section: &Section) -> Result<(), String> {
        section.check_keys(&["file"])?;
        let texture = Texture::ALL
            .into_iter()
            .find(|texture| is_same_name(&format!("{texture:?}"), &section.name))
            .ok_or("the game has no texture with that name")?;
        let file = section.get("file").ok_or("it needs a file")?;
        let picture = read_picture(folder, file)?;
        self.pack.replaced.insert(texture as u16, picture);
        Ok(())
    }

    /// What happened, in words, or nothing if there are no mods.
    fn report(&self) -> String {
        let mods = self.mods.iter();
        let mut lines: Vec<String> = mods
            .map(|(name, count)| format!("{name}: {count} things added"))
            .collect();
        if !self.problems.is_empty() {
            lines.push("Problems:".to_string());
            lines.extend(self.problems.iter().map(|problem| format!("- {problem}")));
        }
        lines.into_iter().map(|line| line + "\r\n").collect()
    }

    fn finish(mut self) -> Pack {
        let plural = |count: usize| if count == 1 { "" } else { "S" };
        let (mods, problems) = (self.mods.len(), self.problems.len());
        self.pack.note = match (mods, problems) {
            (0, 0) => None,
            (_, 0) => Some(format!("{mods} MOD{} ON", plural(mods))),
            _ => Some(format!("{problems} MOD PROBLEM{} - SEE REPORT", plural(problems))),
        };
        self.pack
    }
}

/// Where a block forms underground, if it does. The block itself isn't known yet.
fn vein(section: &Section, id: &str) -> Result<Option<Ore>, String> {
    let Some(veins) = section.number("veins", 0.0, 200.0)? else {
        return Ok(None);
    };
    let top = (HEIGHT - 1) as f32;
    let lowest = section.number("found from", 1.0, top)?.unwrap_or(1.0) as i32;
    let highest = section.number("found to", 1.0, top)?.unwrap_or(60.0) as i32;
    if lowest > highest {
        return Err("\"found from\" is higher than \"found to\"".into());
    }
    let within = match section.get("found in") {
        None => vec![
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
        ],
        Some(names) => names
            .split(',')
            .map(|name| {
                save::BLOCKS
                    .into_iter()
                    .filter(|block| block.is_solid())
                    .find(|block| is_same_name(&format!("{block:?}"), name))
                    .ok_or(format!("there's no block called \"{}\"", name.trim()))
            })
            .collect::<Result<_, _>>()?,
    };
    let cells = ((SIZE / VEIN_CELL).pow(2) * (highest - lowest + 1)) as f32 / VEIN_CELL as f32;
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3)
    });
    let part = |shift: u32| (hash >> shift & 0xF_FFFF) as i32;
    Ok(Some(Ore {
        block: Block::Air,
        within,
        lowest,
        highest,
        chance: (veins / cells).min(1.0),
        radius: section.number("vein size", 0.5, 4.0)?.unwrap_or(1.6),
        salt: IVec3::new(part(0), part(20), part(40)),
    }))
}

/// Compares names without caring about spaces or capitals.
pub fn is_same_name(a: &str, b: &str) -> bool {
    let plain = |name: &str| -> String {
        let letters = name.chars().filter(|letter| !letter.is_whitespace());
        letters.map(|letter| letter.to_ascii_lowercase()).collect()
    };
    plain(a) == plain(b)
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let size = fs::metadata(path)
        .map_err(|_| format!("there's no file called {name}"))?
        .len();
    if size > MAX_FILE {
        return Err(format!("{name} is too big"));
    }
    fs::read(path).map_err(|error| format!("{name} can't be read: {error}"))
}

/// Reads a picture from a mod's own folder, and from nowhere else.
fn read_picture(folder: &Path, file: &str) -> Result<Picture, String> {
    let is_plain = |letter: char| save::is_allowed(letter) || letter == '_' || letter == '.';
    if !file.chars().all(is_plain) || !file.to_ascii_lowercase().ends_with(".png") {
        return Err(format!("\"{file}\" should be the name of a PNG picture in the mod's folder"));
    }
    decode(&read(&folder.join(file))?, RESOLUTION, RESOLUTION).map_err(|problem| format!("{file} {problem}"))
}

/// Reads a PNG picture, which has to be exactly this big.
pub fn decode(bytes: &[u8], width: u32, height: u32) -> Result<Picture, String> {
    let broken = |error: png::DecodingError| format!("can't be read: {error}");
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(broken)?;
    let (wide, high) = reader.info().size();
    if (wide, high) != (width, height) {
        return Err(format!("should be {width} by {height} pixels, and is {wide} by {high}"));
    }
    let mut samples = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut samples).map_err(broken)?;
    let count = info.color_type.samples();
    let pixels = samples[..info.buffer_size()].chunks_exact(count).map(|pixel| {
        let [red, green, blue] = match pixel {
            [red, green, blue, ..] => [*red, *green, *blue],
            _ => [pixel[0]; 3],
        };
        Vec3::new(to_linear(red), to_linear(green), to_linear(blue))
    });
    Ok(pixels.collect())
}

fn to_linear(encoded: u8) -> f32 {
    let encoded = encoded as f32 / 255.0;
    if encoded <= 0.04045 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    }
}

/// Reads a colour like #c03050.
fn parse_color(text: &str) -> Result<Vec3, String> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    let is_color = digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit());
    match u32::from_str_radix(digits, 16) {
        Ok(number) if is_color => {
            let part = |shift: u32| to_linear((number >> shift) as u8);
            Ok(Vec3::new(part(16), part(8), part(0)))
        }
        _ => Err(format!("a color looks like #c03050, not \"{text}\"")),
    }
}

/// A plain texture with some grain, for blocks without a picture.
fn paint(color: Vec3, id: &str) -> Picture {
    let noise = Noise::new(id.bytes().map(u32::from).sum());
    let size = RESOLUTION as i32;
    (0..size * size)
        .map(|i| {
            let grain = noise.hash(IVec2::new(i % size, i / size)) as f32 / u32::MAX as f32;
            color * (0.82 + 0.36 * grain)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_works() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("mods/_Gemstones");
        let mut loader = Loader::default();
        loader.add_mod("Gemstones", &folder);
        assert_eq!(loader.problems, Vec::<String>::new());
        assert_eq!(loader.mods, [("Gemstones".to_string(), 3)]);
        assert_eq!(loader.pack.pictures.len(), 3);
        assert!(loader.pack.pictures.iter().all(|picture| picture.len() == 256));

        // About as many veins as it asks for.
        let ore = &loader.pack.ores[0];
        let noise = Noise::new(5);
        let mut cells = 0;
        for x in 0..160 {
            for z in 0..160 {
                for y in 0..HEIGHT {
                    cells += ore.is_at(&noise, IVec3::new(x, y, z), Block::Granite) as u32;
                }
            }
        }
        let per_chunk = cells as f32 / 25.0;
        println!("{per_chunk} blocks of ore per chunk");
        assert!((10.0..120.0).contains(&per_chunk));
        assert!(!ore.is_at(&noise, IVec3::ZERO, Block::Dirt));

        // It can be used like any other block.
        let blocks: Vec<Block> = blocks().collect();
        let named = |name: &str| {
            let is_named = |block: &&Block| crate::hotbar::name(**block) == name;
            *blocks.iter().find(is_named).unwrap()
        };
        assert!(named("Ruby Ore").is_solid() && named("Ruby Ore").texture(IVec3::Y).is_some());
        assert_eq!(named("Lantern").shine(), Some(Shine::Warm));
    }

    #[test]
    fn the_spirit_loads() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("mods/Eventide");
        let mut loader = Loader::default();
        loader.add_mod("Eventide", &folder);
        assert_eq!(loader.problems, Vec::<String>::new());
        assert_eq!(loader.pack.spirits[0].name, "Eventide");
        assert_eq!(loader.pack.pictures.len(), 3);
        for (name, power) in [("Plumbob", Power::Gravity), ("Stillwater", Power::Stillness)] {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("mods").join(name);
            let mut loader = Loader::default();
            loader.add_mod(name, &folder);
            assert_eq!(loader.problems, Vec::<String>::new());
            assert!(loader.pack.spirits[0].name == name && loader.pack.spirits[0].power == power);
        }
        // Faster days than that would flicker.
        let fast = parse("[spirit Fast]\nbody = #000000\ntrim = #000000\nglow = #000000\ndays = 5000").unwrap();
        assert!(loader.add_spirit("Fast", &fast[0]).is_err());
    }

    #[test]
    fn techniques_load_and_their_mistakes_are_explained() {
        let mut all = Loader::default();
        for (name, count) in [("Faultwork", 4), ("Basins", 7)] {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("mods").join(name);
            all.add_mod(name, &folder);
            assert_eq!(all.problems, Vec::<String>::new());
            assert_eq!(all.mods.last(), Some(&(name.to_string(), count)));
        }
        let find = |name: &str| all.pack.techniques.iter().find(|technique| technique.name == name).unwrap();
        let rush = find("Scree Rush");
        assert!(rush.effect == techniques::Effect::Push && rush.is_cone && rush.look == Look::Shards);
        assert_eq!((rush.cost, rush.cooldown, rush.range, rush.radius, rush.rank), (14.0, 3.0, 14.0, 5.0, 1));
        assert_eq!(find("Low Front").effect, techniques::Effect::Weather { damp: 0.45, pressure: -16.0 });
        assert_eq!(find("Uplift Basin").needs.as_deref(), Some("Cairn"));
        // Everything that gets summoned or needed is there, and every rule has a basin.
        for technique in &all.pack.techniques {
            let summoned = if let techniques::Effect::Summon(name) = &technique.effect { Some(name) } else { None };
            for name in summoned.into_iter().chain(&technique.needs) {
                assert!(all.pack.spirits.iter().any(|spirit| is_same_name(&spirit.name, name)), "no {name}");
            }
        }
        for rule in [Rule::Gravity, Rule::Time, Rule::Weather, Rule::Erosion] {
            assert!(all.pack.techniques.iter().any(|technique| technique.effect == techniques::Effect::Domain(rule)));
        }

        let colors = "trim = #101010\nglow = #ffffff\n";
        for (text, problem) in [
            ("effect = teleport\ncost = 5", "effect should be"),
            ("effect = push", "needs a cost"),
            ("effect = push\ncost = 5\nrule = time", "only for the effect domain"),
            ("effect = domain\ncost = 5", "rule should be"),
            ("effect = domain\nrule = time\ncost = 5\nradius = 90", "radius should be"),
            ("effect = domain\nrule = time\ncost = 5\ncooldown = 1", "cooldown should be"),
            ("effect = pull\ncost = 200", "can hold more"),
            ("effect = weather\ncost = 20", "wouldn't do anything"),
            ("effect = summon\ncost = 20", "name of a spirit"),
            ("effect = push\ncost = 5\npower = 9", "no setting"),
        ] {
            let sections = parse(&format!("[technique Odd]\n{text}\n{colors}")).unwrap();
            let error = Loader::default().add_technique("Odd", &sections[0]).unwrap_err();
            assert!(error.contains(problem), "{error}");
        }
    }

    #[test]
    fn mods_beside_the_game_come_first() {
        let folder = std::env::temp_dir().join(format!("voxel-rust-places-{}", std::process::id()));
        let (game, worlds) = (folder.join("game"), folder.join("worlds"));
        let add = |place: &Path, name: &str, lasts: u32| {
            fs::create_dir_all(place.join(name)).unwrap();
            let plain = name.trim_start_matches(OFF);
            let text = format!("[spirit {plain}]\nbody = #101010\ntrim = #101010\nglow = #101010\nlasts = {lasts}");
            fs::write(place.join(name).join("mod.txt"), text).unwrap();
        };
        add(&game, "Moth", 10);
        add(&game, "Shell", 10);
        add(&game, "_Weight", 10);
        // Switched off, a copy, one that's off beside the game, and one that's only here.
        add(&worlds, "_Moth", 20);
        add(&worlds, "Shell", 20);
        add(&worlds, "Weight", 20);
        add(&worlds, "Owl", 20);
        let mut loader = Loader::default();
        loader.add_all(&[game.clone(), worlds.clone()]);
        let mut only_worlds = Loader::default();
        only_worlds.add_all(&[folder.join("nothing"), worlds]);
        fs::remove_dir_all(&folder).unwrap();
        let found = |loader: &Loader| -> Vec<(String, f32)> {
            loader.pack.spirits.iter().map(|spirit| (spirit.name.clone(), spirit.lasts)).collect()
        };
        assert_eq!(loader.problems, Vec::<String>::new());
        let expected = [("Moth", 10.0), ("Owl", 20.0), ("Shell", 10.0)];
        assert_eq!(found(&loader), expected.map(|(name, lasts)| (name.to_string(), lasts)));
        let expected = [("Owl", 20.0), ("Shell", 20.0), ("Weight", 20.0)];
        assert_eq!(found(&only_worlds), expected.map(|(name, lasts)| (name.to_string(), lasts)));
    }

    #[test]
    fn mistakes_are_explained_and_the_rest_still_loads() {
        let folder = std::env::temp_dir().join(format!("voxel-rust-mods-{}", std::process::id()));
        let broken = folder.join("Broken");
        fs::create_dir_all(&broken).unwrap();
        fs::create_dir_all(folder.join("_Off")).unwrap();
        let text = "\u{feff}# A comment\r\n\
            [block Good One]\r\ncolor = #336699\r\nburns = 5\r\n\
            [block Typo]\r\ncolour = #336699\r\n\
            [block Outside]\r\ntexture = ../../secret.png\r\n\
            [block No Picture]\r\ntexture = nothing.png\r\n\
            [block Bad Number]\r\ncolor = #336699\r\nmelts = lots\r\n\
            [block Bare]\r\nsound = wood\r\n\
            [block Good One]\r\ncolor = #000000\r\n\
            [texture Cheese]\r\nfile = a.png\r\n\
            [spaceship Big]\r\n";
        fs::write(broken.join("mod.txt"), text).unwrap();
        let mut loader = Loader::default();
        loader.add_all(std::slice::from_ref(&folder));
        fs::remove_dir_all(&folder).unwrap();
        print!("{}", loader.report());
        assert_eq!(loader.mods, [("Broken".to_string(), 1)]);
        assert_eq!(loader.problems.len(), 8);
        let good = blocks().find(|block| crate::hotbar::name(*block) == "Good One");
        assert!(good.unwrap().fuel().is_some());

        assert!(parse("sound = stone").is_err());
        assert!(parse("[block A").is_err());
        assert!(parse("[block A]\nnonsense").is_err());
        assert!(decode(b"not a picture", 16, 16).is_err());
    }
}
