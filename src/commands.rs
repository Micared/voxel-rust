//! What can be typed into the chat after a slash, and what it does.

use glam::{Vec2, Vec3};

use crate::{
    App, air, chat,
    chunk::{Block, HEIGHT},
    cosmos::{self, Address},
    disasters,
    evolution::{Gait, Genes, Zone},
    geology::SEA_LEVEL,
    inventory,
    items::{Item, Piece, Plate, Thing, Tier, ToolKind},
    mats::Wish,
    mobs::Kind,
    party::{self, Action, Guest, Host, News},
    planet::OLDEST,
    player::Player,
    spirits::{Cap, TOP_SPEED},
    storms::Forecast,
    vr,
};

/// Most things and animals that can be asked for in one go.
const MOST_THINGS: u16 = 999;
const MOST_ANIMALS: u32 = 20;
/// How far from the middle of the world one can go, in blocks.
const FURTHEST: f32 = 1_000_000.0;
/// Choices that are listed at once.
const MOST_CHOICES: usize = 6;

/// Every command: its name, what goes after that, and what it's for.
const COMMANDS: [(&str, &str, &str); 20] = [
    ("help", "[COMMAND]", "LISTS THE COMMANDS"),
    ("where", "", "TELLS WHERE YOU ARE"),
    ("tp", "X Z, X Y Z, START OR A FRIEND", "TAKES YOU SOMEWHERE"),
    ("time", "DAY, NIGHT OR 14:30", "CHANGES THE TIME"),
    ("weather", "NAME", "CHANGES THE WEATHER"),
    ("disaster", "NAME OR STOP", "STARTS OR STOPS A DISASTER"),
    ("give", "ITEM [COUNT]", "GIVES YOU THINGS"),
    ("spawn", "ANIMAL [COUNT]", "PUTS ANIMALS IN FRONT OF YOU, LIKE A BEAST OR A RUNNER"),
    ("heal", "", "FILLS UP YOUR HEALTH, FOOD AND AIR"),
    ("mode", "SURVIVAL OR CREATIVE", "CHANGES HOW YOU PLAY"),
    ("players", "", "TELLS WHO IS HERE"),
    ("seed", "", "TELLS THE NUMBER THIS LAND COMES FROM"),
    ("speedcap", "OFF, ON OR A NUMBER", "SETS HOW FAR A SPIRIT CAN SPEED UP TIME"),
    ("planet", "[BACK, ON, OFF OR MILLIONS OF YEARS]", "MAKES THE PLANET OLDER, OR TAKES YOU BACK"),
    ("travel", "HOME, NEAR OR A PLANET", "TAKES YOU TO ANOTHER PLANET - P SHOWS THEM ALL"),
    ("life", "", "TELLS WHAT HAS EVOLVED AROUND HERE"),
    ("mats", "[GROW, GLIDER, ON OR OFF]", "TELLS ABOUT THE LIVING MATS ON THE GROUND, OR SOWS SOME IN FRONT OF YOU"),
    ("strain", "", "TELLS HOW MUCH STRAIN YOU HOLD, AND WHERE IT COMES FROM"),
    ("vr", "ON, OFF OR A SHARPNESS LIKE 80", "PLAYS IN A HEADSET, LIKE F8 - RIGHT HAND: TRIGGER DIGS, A JUMPS, B OPENS THE PACK, STICK TURNS AND PICKS, PRESS IT TO FLY - LEFT HAND: STICK WALKS, PRESS IT TO RUN, TRIGGER BUILDS, GRIP GOES DOWN, X CALLS A SPIRIT OR GETS OUT, Y USES A TECHNIQUE - RIGHT GRIP RESETS YOUR HEIGHT"),
    ("clear", "", "EMPTIES THE CHAT"),
];

/// Names for times of the day, in hours.
const TIMES: [(&str, f32); 8] = [
    ("day", 8.0),
    ("night", 21.0),
    ("noon", 12.0),
    ("midnight", 0.0),
    ("sunrise", 6.0),
    ("sunset", 18.0),
    ("morning", 8.0),
    ("evening", 17.0),
];

/// A number, which may be counted from where the player is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Coordinate {
    value: f32,
    is_relative: bool,
}

impl Coordinate {
    fn parse(text: &str) -> Option<Self> {
        let (number, is_relative) = match text.strip_prefix('~') {
            Some(number) => (number, true),
            None => (text, false),
        };
        let value = if is_relative && number.is_empty() { 0.0 } else { number.parse().ok()? };
        let is_number = f32::is_finite(value);
        is_number.then_some(Self { value, is_relative })
    }

    fn from(self, here: f32) -> f32 {
        if self.is_relative { here + self.value } else { self.value }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Place {
    Start,
    Someone(String),
    /// Without a height, it's on the ground.
    At(Coordinate, Option<Coordinate>, Coordinate),
}

#[derive(Clone, Debug, PartialEq)]
enum Command {
    Help(Option<usize>),
    Where,
    Go(Place),
    /// From 0 to 1.
    Time(f32),
    Weather(Forecast),
    Disaster(disasters::Kind),
    Erupt,
    Stop,
    Give(Item, u16),
    Spawn(Kind, u32),
    /// Whatever gets about in some way.
    SpawnMover(Gait, u32),
    Heal,
    Mode(bool),
    SpeedCap(Cap),
    /// How old the planet is, whether spirits make it older, or how old it should be.
    Planet,
    Evolve(bool),
    Age(f64),
    PlanetBack,
    /// The name of a planet, or what else was typed.
    Travel(String),
    Life,
    Mats(Wish),
    Strain,
    /// How sharp the headset's picture should be, or nothing for no headset.
    Headset(Option<f32>),
    Players,
    Seed,
    Clear,
}

/// Leaves only what matters for comparing names.
fn squash(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// Finds something by its name, or by the start of it if only one fits.
fn pick<T: Clone>(choices: &[(String, T)], text: &str) -> Result<T, String> {
    let wanted = squash(text);
    let one = wanted.strip_suffix('s').unwrap_or(&wanted);
    for wanted in [wanted.as_str(), one] {
        if let Some((_, found)) = choices.iter().find(|(name, _)| squash(name) == wanted) {
            return Ok(found.clone());
        }
    }
    let fits = |(name, _): &&(String, T)| !wanted.is_empty() && squash(name).starts_with(&wanted);
    let fitting: Vec<&(String, T)> = choices.iter().filter(fits).collect();
    match fitting[..] {
        [(_, found)] => Ok(found.clone()),
        [] => Err(format!("THERE'S NO \"{}\"", text.trim())),
        _ => {
            let names: Vec<&str> = fitting.iter().take(MOST_CHOICES).map(|(name, _)| name.as_str()).collect();
            Err(format!("WHICH ONE? {}", names.join(", ")))
        }
    }
}

fn command_names() -> Vec<(String, usize)> {
    let names = COMMANDS.iter().enumerate().map(|(i, (name, ..))| (name.to_string(), i));
    // What people may be used to from elsewhere.
    let others = [("teleport", "tp"), ("gamemode", "mode"), ("summon", "spawn")];
    let number = |name: &str| COMMANDS.iter().position(|(other, ..)| *other == name);
    names.chain(others.into_iter().filter_map(|(other, name)| Some((other.to_string(), number(name)?)))).collect()
}

fn forecasts() -> Vec<(String, Forecast)> {
    Forecast::ALL.map(|forecast| (forecast.name().to_ascii_lowercase(), forecast)).to_vec()
}

fn disaster_names() -> Vec<(String, Command)> {
    let kinds = disasters::Kind::ALL.map(|kind| (kind.name().to_ascii_lowercase(), Command::Disaster(kind)));
    let others = [("eruption", Command::Erupt), ("stop", Command::Stop)];
    kinds.into_iter().chain(others.map(|(name, command)| (name.to_string(), command))).collect()
}

fn animals() -> Vec<(String, Kind)> {
    Kind::ALL.map(|kind| (format!("{kind:?}").to_ascii_lowercase(), kind)).to_vec()
}

fn movers() -> Vec<(String, Gait)> {
    Gait::ALL.map(|gait| (gait.name().to_string(), gait)).to_vec()
}

fn items() -> Vec<(String, Item)> {
    let blocks = inventory::blocks().into_iter().map(|block| match block {
        Block::Part(part, _) => Item::Block(Block::Part(part, part.fresh())),
        block => Item::Block(block),
    });
    let things = Thing::ALL.into_iter().map(Item::Thing);
    let tools = Tier::ALL.into_iter().flat_map(|tier| ToolKind::ALL.map(|kind| Item::Tool(kind, tier)));
    let armor = Plate::ALL.into_iter().flat_map(|plate| Piece::ALL.map(|piece| Item::Armor(piece, plate)));
    let all = blocks.chain(things).chain(tools).chain(armor);
    all.map(|item| (item.name().to_ascii_lowercase(), item)).collect()
}

/// Takes the number off the end, if there is one.
fn split_count(text: &str) -> (&str, Option<u32>) {
    let split = text.trim().rsplit_once(' ');
    match split.and_then(|(name, count)| Some((name, count.parse().ok()?))) {
        Some((name, count)) => (name, Some(count)),
        None => (text, None),
    }
}

/// The hour that a text means, as a share of the day.
fn parse_time(text: &str) -> Option<f32> {
    if let Some((_, hour)) = TIMES.iter().find(|(name, _)| *name == squash(text)) {
        return Some(hour / 24.0);
    }
    let (hour, minute) = text.split_once(':').unwrap_or((text, "0"));
    let (hour, minute): (u32, u32) = (hour.trim().parse().ok()?, minute.trim().parse().ok()?);
    let is_good = hour <= 24 && minute < 60;
    is_good.then_some(((hour as f32 + minute as f32 / 60.0) / 24.0).fract())
}

fn parse_cap(text: &str) -> Option<Cap> {
    match squash(text).as_str() {
        "off" => return Some(Cap::Off),
        "on" => return Some(Cap::On),
        _ => {}
    }
    let speed: f32 = text.replace(',', "").parse().ok()?;
    (2.0..=TOP_SPEED).contains(&speed).then_some(Cap::At(speed))
}

/// Reads a command without its slash, or tells what's wrong with it.
fn parse(text: &str) -> Result<Command, String> {
    let (name, rest) = text.trim().split_once(' ').unwrap_or((text.trim(), ""));
    let rest = rest.trim();
    let number = pick(&command_names(), name).map_err(|problem| {
        if problem.starts_with("WHICH") { problem } else { format!("{problem} COMMAND - TRY /HELP") }
    })?;
    let (name, usage, _) = COMMANDS[number];
    // Whatever is in brackets can be left out.
    if rest.is_empty() && !usage.is_empty() && !usage.starts_with('[') {
        return Err(format!("USE IT LIKE THIS: /{name} {usage}"));
    }
    Ok(match name {
        "help" if rest.is_empty() => Command::Help(None),
        "help" => Command::Help(Some(pick(&command_names(), rest.trim_start_matches('/'))?)),
        "where" => Command::Where,
        "tp" => {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let numbers: Option<Vec<Coordinate>> = words.iter().map(|word| Coordinate::parse(word)).collect();
            match numbers.as_deref() {
                Some(&[x, z]) => Command::Go(Place::At(x, None, z)),
                Some(&[x, y, z]) => Command::Go(Place::At(x, Some(y), z)),
                Some(_) => return Err(format!("USE IT LIKE THIS: /{name} {usage}")),
                None if squash(rest) == "start" => Command::Go(Place::Start),
                None => Command::Go(Place::Someone(rest.to_string())),
            }
        }
        "time" => Command::Time(parse_time(rest).ok_or("TRY DAY, NIGHT, NOON, OR A TIME LIKE 14:30")?),
        "weather" => Command::Weather(pick(&forecasts(), rest)?),
        "disaster" => pick(&disaster_names(), rest)?,
        "give" => {
            let (name, count) = split_count(rest);
            let item = pick(&items(), name)?;
            Command::Give(item, count.unwrap_or(1).clamp(1, MOST_THINGS as u32) as u16)
        }
        "spawn" => {
            let (name, count) = split_count(rest);
            let count = count.unwrap_or(1).clamp(1, MOST_ANIMALS);
            let one = squash(name);
            let one = one.strip_suffix('s').unwrap_or(&one);
            match movers().into_iter().find(|(name, _)| name == one) {
                Some((_, gait)) => Command::SpawnMover(gait, count),
                None => Command::Spawn(pick(&animals(), name)?, count),
            }
        }
        "heal" => Command::Heal,
        "mode" => {
            let modes = [("survival".to_string(), true), ("creative".to_string(), false)];
            Command::Mode(pick(&modes, rest)?)
        }
        "speedcap" => Command::SpeedCap(parse_cap(rest).ok_or("TRY OFF, ON, OR A NUMBER LIKE 100000")?),
        "planet" => match squash(rest).as_str() {
            "" => Command::Planet,
            "back" => Command::PlanetBack,
            "on" => Command::Evolve(true),
            "off" => Command::Evolve(false),
            _ => match rest.replace(',', "").parse::<f64>() {
                Ok(age) if (0.0..=OLDEST).contains(&age) => Command::Age(age),
                _ => return Err("TRY BACK, ON, OFF, OR A NUMBER LIKE 250 FOR 250 MILLION YEARS".to_string()),
            },
        },
        "travel" => Command::Travel(rest.to_string()),
        "life" => Command::Life,
        "mats" => Command::Mats(match squash(rest).as_str() {
            "" => Wish::Tell,
            "grow" => Wish::Grow,
            "glider" => Wish::Glider,
            "on" => Wish::Switch(true),
            "off" => Wish::Switch(false),
            _ => return Err("TRY GROW, GLIDER, ON, OR OFF".to_string()),
        }),
        "strain" => Command::Strain,
        "vr" => match squash(rest).as_str() {
            "on" => Command::Headset(Some(1.0)),
            "off" => Command::Headset(None),
            _ => match rest.trim_end_matches('%').parse::<f32>() {
                Ok(percent) if vr::SHARPNESS.contains(&percent) => Command::Headset(Some(percent / 100.0)),
                _ => return Err("TRY ON, OFF, OR A SHARPNESS FROM 40 TO 200".to_string()),
            },
        },
        "players" => Command::Players,
        "seed" => Command::Seed,
        _ => Command::Clear,
    })
}

/// Everything that could go after a command.
fn choices(name: &str, players: &[String]) -> Vec<String> {
    fn names<T>(choices: Vec<(String, T)>) -> Vec<String> {
        choices.into_iter().map(|(name, _)| name).collect()
    }
    let words = |words: &[&str]| words.iter().map(|word| word.to_string()).collect::<Vec<_>>();
    match name {
        "help" => COMMANDS.iter().map(|(name, ..)| name.to_string()).collect(),
        "tp" => words(&["start"]).into_iter().chain(players.iter().cloned()).collect(),
        "time" => TIMES.iter().map(|(name, _)| name.to_string()).collect(),
        "weather" => names(forecasts()),
        "disaster" => names(disaster_names()),
        "give" => names(items()),
        "spawn" => names(movers()).into_iter().chain(names(animals())).collect(),
        "mode" => words(&["survival", "creative"]),
        "speedcap" => words(&["off", "on"]),
        "planet" => words(&["back", "on", "off"]),
        "travel" => words(&["home", "near"]),
        "mats" => words(&["grow", "glider", "on", "off"]),
        "vr" => words(&["on", "off"]),
        _ => Vec::new(),
    }
}

/// The choices that begin like what has been typed.
fn fitting(choices: Vec<String>, typed: &str) -> Vec<String> {
    let typed = squash(typed);
    choices.into_iter().filter(|choice| squash(choice).starts_with(&typed)).collect()
}

/// Every way to finish what has been typed so far.
pub fn complete(text: &str, players: &[String]) -> Vec<String> {
    let Some(command) = text.strip_prefix('/') else {
        return Vec::new();
    };
    match command.split_once(' ') {
        None => {
            let names = COMMANDS.iter().filter(|(name, ..)| name.starts_with(&squash(command)));
            names.map(|(name, usage, _)| format!("/{name}{}", if usage.is_empty() { "" } else { " " })).collect()
        }
        Some((name, rest)) => {
            let name = squash(name);
            let choices = fitting(choices(&name, players), rest);
            choices.into_iter().map(|choice| format!("/{name} {choice}")).collect()
        }
    }
}

/// A line of help for what's being typed.
pub fn hint(text: &str, players: &[String]) -> String {
    let Some(command) = text.strip_prefix('/') else {
        return "ENTER SENDS IT - COMMANDS START WITH /".to_string();
    };
    let list = |choices: Vec<String>| {
        let more = if choices.len() > MOST_CHOICES { "..." } else { "" };
        format!("{}{more}", choices.into_iter().take(MOST_CHOICES).collect::<Vec<_>>().join(", "))
    };
    let (name, rest) = command.split_once(' ').map_or((command, None), |(name, rest)| (name, Some(rest)));
    let name = squash(name);
    let known = COMMANDS.iter().find(|(other, ..)| *other == name);
    match (known, rest) {
        (Some((_, usage, about)), None) => format!("/{name} {usage} - {about}"),
        (Some((_, usage, _)), Some(rest)) => match list(fitting(choices(&name, players), rest)) {
            choices if choices.is_empty() => format!("/{name} {usage}"),
            choices => format!("TAB: {choices}"),
        },
        (None, _) if name.is_empty() => "TYPE A COMMAND LIKE /HELP - DELETE THE / TO JUST TALK".to_string(),
        (None, _) => {
            let names = COMMANDS.iter().map(|(name, ..)| name.to_string()).collect();
            match list(fitting(names, &name)) {
                names if names.is_empty() => "NO SUCH COMMAND - DELETE THE / TO JUST TALK".to_string(),
                names => format!("TAB: {names}"),
            }
        }
    }
}

fn clock(time_of_day: f32) -> String {
    let minutes = (time_of_day * 24.0 * 60.0).round() as u32 % (24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

impl App {
    /// Names of everyone else in this world.
    pub fn friends(&self) -> Vec<String> {
        self.peers().map(|peer| peer.name.clone()).collect()
    }

    fn my_name(&self) -> String {
        let host = self.host.as_ref().map(Host::name);
        let name = host.or(self.guest.as_ref().map(Guest::name)).map(str::to_string);
        name.or_else(party::saved_name).unwrap_or("YOU".to_string())
    }

    /// Says a line from the chat to everyone, or does what it asks for.
    pub fn enter_line(&mut self, line: &str) {
        let line = chat::tidy(line);
        if line.is_empty() {
            return;
        }
        let Some(command) = line.strip_prefix('/') else {
            let name = self.my_name();
            self.chat.hear(&name, &line);
            if let Some(guest) = &mut self.guest {
                guest.act(Action::Say(line));
            } else {
                self.shout(News::Say(name, line));
            }
            return;
        };
        match parse(command).and_then(|command| self.carry_out(command)) {
            Ok(replies) => replies.iter().for_each(|reply| self.chat.reply(reply)),
            Err(problem) => self.chat.complain(&problem),
        }
    }

    /// Does what a command says, and gives what to answer.
    fn carry_out(&mut self, command: Command) -> Result<Vec<String>, String> {
        let is_harmless = matches!(
            command,
            Command::Help(_)
                | Command::Where
                | Command::Players
                | Command::Seed
                | Command::Planet
                | Command::Life
                | Command::Strain
                | Command::Mats(Wish::Tell)
                | Command::Headset(_)
                | Command::Clear
                | Command::Go(Place::Someone(_))
        );
        if self.guest.is_some() && !is_harmless {
            return Err("ONLY THE HOST CAN DO THAT".to_string());
        }
        if self.is_dead() {
            return Err("CLICK TO COME BACK TO LIFE FIRST".to_string());
        }
        let feet = self.player.position();
        let reply = match command {
            Command::Help(None) => {
                let names: Vec<String> = COMMANDS.iter().map(|(name, ..)| format!("/{name}")).collect();
                return Ok(vec![names.join(" "), "/HELP AND A NAME TELLS MORE - TAB FINISHES WORDS".to_string()]);
            }
            Command::Help(Some(number)) => {
                let (name, usage, about) = COMMANDS[number];
                format!("/{name} {usage} - {about}")
            }
            Command::Where => {
                let [x, y, z] = feet.floor().as_ivec3().to_array();
                let forward = self.camera.forward();
                format!("X {x}, Y {y}, Z {z} - FACING {}", air::compass(Vec2::new(forward.x, forward.z)))
            }
            Command::Go(place) => self.go(place)?,
            Command::Time(time) => {
                self.time_of_day = time;
                format!("IT'S {} NOW", clock(time))
            }
            Command::Weather(forecast) => {
                self.storms.set_forecast(forecast);
                self.update_title();
                format!("WEATHER: {}", forecast.name())
            }
            Command::Disaster(kind) => {
                self.disasters.stop(&mut self.world);
                self.disasters.choose(kind);
                let message = self.disasters.unleash(&mut self.world, feet, self.camera.forward());
                if self.disasters.sight().is_none() {
                    return Err(message);
                }
                self.shout(News::Tell(message.clone()));
                message
            }
            Command::Headset(sharpness) => {
                self.switch_headset(sharpness)?;
                let text = if sharpness.is_some() { "PUT ON YOUR HEADSET - /HELP VR TELLS THE BUTTONS" } else { "HEADSET OFF" };
                text.to_string()
            }
            Command::Erupt => self.eruptions.wake(&self.world, feet),
            Command::Stop => {
                let sight = self.disasters.sight().ok_or("THERE'S NOTHING TO STOP")?;
                self.disasters.stop(&mut self.world);
                let message = format!("THE {} IS OVER", sight.kind.name());
                self.shout(News::Tell(message.clone()));
                message
            }
            Command::Give(item, count) => self.give(item, count)?,
            Command::Spawn(kind, count) => self.spawn(kind, None, count)?,
            Command::SpawnMover(gait, count) => {
                let (temperature, humidity) = self.world.climate(feet);
                let zone = Zone::new(temperature, humidity);
                let with_monsters = self.survivor.is_on;
                let species = self.mobs.life(&self.world).mover(gait, zone, with_monsters).cloned();
                let Some(species) = species else {
                    return Err(format!("NOTHING HERE IS A {} NOW - ANOTHER PLANET OR TIME MAY HAVE ONE", gait.name().to_ascii_uppercase()));
                };
                let reply = self.spawn(species.kind, Some(species.genes), count)?;
                format!("{reply} - THE {} {}", species.name, gait.verb())
            }
            Command::Heal => {
                if !self.survivor.is_on {
                    return Err("NOTHING HURTS YOU IN CREATIVE".to_string());
                }
                self.survivor.life = Default::default();
                "GOOD AS NEW".to_string()
            }
            Command::Mode(is_survival) => {
                let name = if is_survival { "SURVIVAL" } else { "CREATIVE" };
                if self.survivor.is_on == is_survival {
                    return Err(format!("THIS IS {name} ALREADY"));
                }
                self.toggle_mode();
                if self.survivor.is_on != is_survival {
                    return Err("THE MODE CAN'T CHANGE WHILE FRIENDS ARE HERE".to_string());
                }
                format!("THIS IS {name} NOW")
            }
            Command::SpeedCap(cap) => {
                self.speed_cap = cap;
                let next = if self.spirit.is_some() { "J STOPS IT" } else { "J CALLS A SPIRIT" };
                match cap {
                    Cap::Off => format!("TIME HAS NO SPEED LIMIT NOW - {next}"),
                    Cap::On => "THE USUAL SPEED LIMIT IS BACK".to_string(),
                    Cap::At(speed) => format!("TIME CAN GO {speed:.0} TIMES FASTER NOW - {next}"),
                }
            }
            Command::Planet => self.world.planet().describe(),
            Command::Evolve(evolves) => {
                self.passage.evolves = evolves;
                if evolves { "SPIRITS MAKE THE PLANET OLDER NOW" } else { "SPIRITS LEAVE THE LAND ALONE NOW" }.to_string()
            }
            Command::Age(age) => {
                self.turn_planet(age, false);
                format!("{} - /PLANET BACK RETURNS", self.world.planet().describe())
            }
            Command::PlanetBack => {
                let now = self.world.planet().age();
                // Without anything left behind, it goes back to the beginning.
                let here = self.world.planet().nature().address;
                let last = self.passage.eras.iter().rev().find(|era| era.address == here);
                let age = last.map_or(0.0, |era| era.age);
                if age == now {
                    return Err(self.world.planet().describe());
                }
                self.turn_planet(age, false);
                format!("BACK AGAIN - {}", self.world.planet().describe())
            }
            Command::Travel(name) => {
                let address = self.find_planet(&name)?;
                self.travel(address)?
            }
            Command::Life => return Ok(self.describe_life()),
            Command::Strain => return Ok(self.workings.describe()),
            Command::Mats(wish) => return self.wish_mats(wish),
            Command::Players => {
                let names: Vec<String> = [self.my_name()].into_iter().chain(self.friends()).collect();
                format!("HERE: {}", names.join(", "))
            }
            Command::Seed => format!("SEED {}", self.seed),
            Command::Clear => {
                self.chat.clear();
                return Ok(Vec::new());
            }
        };
        Ok(vec![reply])
    }

    /// The planet that someone means.
    fn find_planet(&self, name: &str) -> Result<Address, String> {
        let here = self.world.planet().nature().address;
        match squash(name).as_str() {
            "home" => return Ok(Address::default()),
            "near" => {
                // The nearest one with life that nobody has seen yet.
                let is_new = |address: Address| {
                    address != here && !address.is_home() && self.passage.eras.iter().all(|era| era.address != address)
                };
                let near = cosmos::living(self.seed, here).into_iter().find(|planet| is_new(planet.address));
                return near.map(|planet| planet.address).ok_or("YOU'VE SEEN EVERY LIVING PLANET HERE".to_string());
            }
            _ => {}
        }
        let stars = (0..cosmos::STARS).map(|star| cosmos::star(self.seed, here.galaxy, star));
        let planets: Vec<(String, Address)> =
            stars.flat_map(|star| star.planets).map(|planet| (planet.name(), planet.address)).collect();
        pick(&planets, name)
    }

    /// What has evolved in the climate around the player, and from what.
    fn describe_life(&mut self) -> Vec<String> {
        let (temperature, humidity) = self.world.climate(self.player.position());
        let zone = Zone::new(temperature, humidity);
        let (births, losses) = (self.mobs.births, self.mobs.losses);
        let life = self.mobs.life(&self.world);
        if life.species.is_empty() {
            return vec!["NOTHING LIVES ON THIS PLANET".to_string()];
        }
        let kinds = [Kind::Beast, Kind::Critter, Kind::Flier, Kind::Stalker, Kind::Spitter];
        let species = kinds.into_iter().filter_map(|kind| life.find(kind, zone));
        let mut lines = vec![format!("LIFE IN THE {} - {births} BORN AND {losses} DIED SINCE YOU CAME", zone.name())];
        lines.extend(species.map(|species| {
            let origin = match &species.parent {
                Some(parent) => format!("FROM THE {parent}, {:.0} MILLION YEARS AGO", species.age),
                None => "THE FIRST OF ITS KIND".to_string(),
            };
            format!("{} {} - {}, {} - {origin}", species.genes.looks(species.kind), species.name, species.kind.role(), species.genes.gait(species.kind).verb())
        }));
        lines
    }

    fn go(&mut self, place: Place) -> Result<String, String> {
        if self.ride.is_some() {
            return Err("PRESS X TO GET OUT FIRST".to_string());
        }
        let here = self.player.position();
        let (target, name) = match place {
            Place::Start => (self.world.start() + Vec3::new(0.5, 0.1, 0.5), "THE START".to_string()),
            Place::Someone(name) => {
                let friends: Vec<(String, Vec3)> =
                    self.peers().map(|peer| (peer.name.clone(), peer.position())).collect();
                let places: Vec<(String, usize)> =
                    friends.iter().enumerate().map(|(i, (name, _))| (name.clone(), i)).collect();
                let (name, position) = friends[pick(&places, &name)?].clone();
                (position + Vec3::Y * 0.1, name)
            }
            Place::At(x, y, z) => {
                // In the middle of a block.
                let (x, z) = (x.from(here.x).floor() + 0.5, z.from(here.z).floor() + 0.5);
                if x.abs() > FURTHEST || z.abs() > FURTHEST {
                    return Err("THAT'S TOO FAR AWAY".to_string());
                }
                let y = match y {
                    Some(y) => y.from(here.y).clamp(1.0, HEIGHT as f32 + 100.0),
                    None => {
                        let (x, z) = (x.floor() as i32, z.floor() as i32);
                        let ground = self.world.top(x, z).max(SEA_LEVEL) + 1;
                        self.world.roof(x, z).unwrap_or(ground) as f32
                    }
                };
                (Vec3::new(x, y + 0.1, z), format!("{x:.0}, {y:.0}, {z:.0}"))
            }
        };
        let is_flying = self.player.is_flying;
        self.player = Player::new(target);
        self.player.is_flying = is_flying;
        self.camera.position = self.player.eye();
        (self.digging, self.was_wet) = (None, true);
        Ok(format!("YOU'RE AT {name}"))
    }

    fn give(&mut self, item: Item, count: u16) -> Result<String, String> {
        if !self.survivor.is_on {
            let Item::Block(block) = item else {
                return Err("THAT'S ONLY OF USE IN SURVIVAL".to_string());
            };
            self.hotbar.put(block);
            self.update_title();
            return Ok(format!("{} IS IN YOUR HOTBAR", item.name()));
        }
        match count - self.survivor.pack.add(item, count) {
            0 => Err("YOUR PACK IS FULL".to_string()),
            added if added < count => Ok(format!("{added} {} - THERE WAS NO ROOM FOR MORE", item.name())),
            added => Ok(format!("{added} {}", item.name())),
        }
    }

    fn spawn(&mut self, kind: Kind, genes: Option<Genes>, count: u32) -> Result<String, String> {
        if kind.is_monster() && !self.survivor.is_on {
            return Err("MONSTERS ONLY COME IN SURVIVAL".to_string());
        }
        let ahead = self.camera.forward().with_y(0.0).normalize_or(Vec3::X);
        let middle = self.player.position() + ahead * 4.0;
        let mut spawned = 0;
        // Around that spot, wherever there's room, on the ground or up to two steps higher.
        for i in 0..MOST_ANIMALS * 4 {
            if spawned == count {
                break;
            }
            let away = Vec2::from_angle(i as f32 * 2.4) * (i as f32).sqrt() * 0.8;
            let spot = middle + Vec3::new(away.x, 0.0, away.y);
            let spots = [0.1, 1.1, 2.1].map(|up| spot + Vec3::Y * up);
            let is_good = |spot: &Vec3| {
                let block = self.world.block(spot.floor().as_ivec3());
                block.is_some_and(|block| block.is_water() == kind.swims())
            };
            let yaw = i as f32 * 1.7;
            let good: Vec<Vec3> = spots.into_iter().filter(is_good).collect();
            if good.into_iter().any(|spot| self.mobs.spawn(&self.world, kind, genes, spot, yaw)) {
                spawned += 1;
            }
        }
        let name = format!("{kind:?}").to_ascii_uppercase();
        match spawned {
            0 if kind.swims() => Err("THEY NEED WATER IN FRONT OF YOU".to_string()),
            0 => Err("THERE'S NO ROOM IN FRONT OF YOU".to_string()),
            _ => Ok(format!("{spawned} {name}")),
        }
    }
}

/// Whether the land at a point has loaded.
#[cfg(test)]
fn is_loaded(app: &App, point: Vec3) -> bool {
    let spot = point.floor().as_ivec3();
    app.world.is_loaded(glam::IVec2::new(spot.x, spot.z).div_euclid(glam::IVec2::splat(crate::chunk::SIZE)))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::{SEED, new_save, save::Store};

    #[test]
    fn commands_are_understood() {
        let at = |value: f32| Coordinate { value, is_relative: false };
        let near = |value: f32| Coordinate { value, is_relative: true };
        for (text, command) in [
            ("help", Command::Help(None)),
            ("help /tp", Command::Help(Some(2))),
            ("TIME Night", Command::Time(21.0 / 24.0)),
            ("time 18:00", Command::Time(0.75)),
            ("weather heat wave", Command::Weather(Forecast::HeatWave)),
            ("weather heat", Command::Weather(Forecast::HeatWave)),
            ("disaster tornado", Command::Disaster(disasters::Kind::Tornado)),
            ("disaster stop", Command::Stop),
            ("give iron_pickaxe", Command::Give(Item::Tool(ToolKind::Pickaxe, Tier::Iron), 1)),
            ("give diamonds 5", Command::Give(Thing::Diamond.into(), 5)),
            ("give stone 99999", Command::Give(Block::Stone.into(), MOST_THINGS)),
            ("give buggy kit", Command::Give(Block::BuggyKit.into(), 1)),
            ("summon cow 3", Command::Spawn(Kind::Cow, 3)),
            ("spawn runners 3", Command::SpawnMover(Gait::Run, 3)),
            ("tp start", Command::Go(Place::Start)),
            ("tp -20 35.5", Command::Go(Place::At(at(-20.0), None, at(35.5)))),
            ("teleport ~ ~10 ~-3", Command::Go(Place::At(near(0.0), Some(near(10.0)), near(-3.0)))),
            ("tp Sam 2", Command::Go(Place::Someone("Sam 2".to_string()))),
            ("gamemode survival", Command::Mode(true)),
            ("speedcap off", Command::SpeedCap(Cap::Off)),
            ("planet", Command::Planet),
            ("planet back", Command::PlanetBack),
            ("travel near", Command::Travel("near".to_string())),
            ("life", Command::Life),
            ("mats", Command::Mats(Wish::Tell)),
            ("mats glider", Command::Mats(Wish::Glider)),
            ("planet 1,250.5", Command::Age(1250.5)),
            ("speedcap 100,000", Command::SpeedCap(Cap::At(100_000.0))),
        ] {
            assert_eq!(parse(text), Ok(command), "{text}");
        }
        for text in ["", "dance", "time 25", "time 12:75", "speedcap 0", "speedcap nan", "planet -5", "planet nan", "give", "give nonsense", "give iron", "weather", "tp 1", "tp nan nan x"] {
            let result = parse(text);
            let is_someone = matches!(result, Ok(Command::Go(Place::Someone(_))));
            assert!(result.is_err() || is_someone, "{text} gives {result:?}");
        }
        // Every name leads to its own thing, and Tab offers nothing that doesn't work.
        for (name, item) in items() {
            assert_eq!(parse(&format!("give {name} 2")), Ok(Command::Give(item, 2)));
        }
        for (name, usage, _) in COMMANDS {
            assert!(!complete(&format!("/{name}"), &[]).is_empty());
            for line in complete(&format!("/{name} "), &["Sam".to_string()]) {
                assert!(parse(&line[1..]).is_ok(), "{line}");
            }
            assert!(!hint(&format!("/{name}"), &[]).is_empty() && !hint(&format!("/{name} {usage}"), &[]).is_empty());
        }
    }

    #[test]
    fn commands_do_what_they_say() {
        let mut app = App::playing(Store::nowhere(), new_save(SEED));
        let start = app.player.position();
        let load = |app: &mut App| {
            let started = Instant::now();
            let here = app.player.position();
            while !(0..9).all(|i| is_loaded(app, here + Vec3::new((i % 3 - 1) as f32, 0.0, (i / 3 - 1) as f32) * 10.0)) {
                assert!(started.elapsed() < Duration::from_secs(120), "the land never loaded");
                app.world.update(here, 0.01);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        app.enter_line("hello there!");
        assert!(app.chat.last().ends_with(": hello there!"));
        app.enter_line("/time 14:30");
        assert_eq!((app.chat.last(), (app.time_of_day * 24.0 * 60.0).round()), ("IT'S 14:30 NOW", 870.0));
        app.enter_line("/weather blizzard");
        assert_eq!(app.storms.forecast(), Forecast::Blizzard);
        app.enter_line("/give obsidian");
        assert_eq!(app.hotbar.block(), Block::Obsidian);
        app.enter_line("/spawn gloam");
        assert!(app.chat.last().contains("SURVIVAL"));

        app.enter_line("/mode survival");
        assert!(app.survivor.is_on);
        app.enter_line("/give steel sword");
        assert_eq!(app.survivor.pack.item(0), Some(Item::Tool(ToolKind::Sword, Tier::Steel)));
        app.enter_line("/give coal 150");
        let coal: u16 = (0..12).filter_map(|slot| app.survivor.pack.stack(slot)).map(|stack| stack.count).sum();
        assert_eq!(coal, 151);
        app.survivor.life.health = 5.0;
        app.enter_line("/heal");
        assert_eq!(app.survivor.life.health, crate::life::FULL);

        app.enter_line("/tp 400 -300");
        let there = app.player.position();
        assert!((there.x - 400.5).abs() < 0.1 && (there.z + 299.5).abs() < 0.1, "{there}");
        app.enter_line("/tp ~ 180 ~");
        assert!((app.player.position().y - 180.1).abs() < 0.1);
        app.enter_line("/tp 9999999 0");
        assert!(app.chat.last().contains("TOO FAR"));
        app.enter_line("/tp start");
        assert!(app.player.position().distance(start) < 1.0);
        load(&mut app);
        app.enter_line("/spawn cow 3");
        println!("{}", app.chat.last());
        assert_eq!(app.chat.last(), "3 COW");
        assert!(app.mobs.find(Kind::Cow, start).is_some());

        app.enter_line("/spawn beast 2");
        println!("{}", app.chat.last());
        assert_eq!(app.chat.last(), "2 BEAST");
        app.enter_line("/life");
        println!("{}", app.chat.last());
        assert!(app.chat.last().contains(" - "));

        app.enter_line("/mats grow");
        println!("{}", app.chat.last());
        assert!(app.chat.last().contains("SOWN") && app.mats.living() > 10);
        app.enter_line("/mats glider");
        assert!(app.chat.last().contains("GLIDER"), "{}", app.chat.last());
        app.enter_line("/mats off");
        assert_eq!(app.mats.living(), 0);

        app.enter_line("/disaster meteor");
        assert!(app.disasters.sight().is_some());
        app.enter_line("/disaster stop");
        assert!(app.disasters.sight().is_none());
        app.enter_line("/where");
        assert!(app.chat.last().contains("FACING"));
        app.enter_line("/clear");
        assert_eq!(app.chat.last(), "");
    }
}
