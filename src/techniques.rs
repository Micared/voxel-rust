//! Techniques from mods, and the strain that they use up.
//!
//! Strain is what builds up in the ground before it gives way. Plates that grind, storms, disasters
//! and old, dead rock are full of it, and calm young land has little to give. Whoever draws on it
//! can push, wear down, mend, stir up the air, call a spirit, or sink a basin: a bubble in which one
//! rule of the world is bent for a moment.
//!
//! Nothing in here simulates anything by itself. It only leans on what's already there: erosion,
//! the weather, the creatures and the age of the land. The host decides, and everyone sees it.

use std::{
    collections::HashMap,
    f32::consts::{PI, TAU},
};

use glam::{IVec3, Mat4, Vec2, Vec3, Vec4};

use crate::{
    air,
    disasters::Disasters,
    eruptions::Eruptions,
    hotbar::Hotbar,
    hud::Hud,
    life::BARS,
    mesh::MeshData,
    mobs::{Mobs, Spell},
    mods,
    net::{HOST, PeerId},
    save::{Reader, put_u32},
    spirits::{Design, Power, Spirit},
    storms::{Bend, Conditions},
    textures::Layer,
    world::{World, Zone},
};

/// Every rank: its name, how much strain someone has to have used in total, and how much they can
/// hold. The names go from soft ground to hard.
pub const RANKS: [(&str, f32, f32); 5] = [
    ("SILT", 0.0, 100.0),
    ("SHALE", 150.0, 130.0),
    ("SLATE", 500.0, 170.0),
    ("GRANITE", 1200.0, 220.0),
    ("BEDROCK", 2500.0, 280.0),
];
/// Most techniques that mods can add, and most that can be at work at once, by everyone together.
pub const MOST_KNOWN: usize = 64;
const MOST_ACTIVE: usize = 10;
const MOST_DOMAINS: usize = 3;
/// Strain that gathers per second in calm young land, what each kind of tension adds to that at
/// its strongest, and the most there can be.
const CALM_FLOW: f32 = 0.6;
const PLATE_FLOW: f32 = 1.6;
const DISASTER_FLOW: f32 = 5.0;
const STORM_FLOW: f32 = 2.2;
const AGE_FLOW: f32 = 2.0;
const MOST_FLOW: f32 = 8.0;
/// The same in creative, where nobody has to wait for long.
const FREE_FLOW: f32 = 15.0;
/// How much faster it gathers next to a spirit with that power.
const SPIRIT_FLOW: f32 = 2.0;
/// Seconds between looks at how tense a place is, and between bites of slow techniques.
const FEEL_INTERVAL: f32 = 0.5;
const TICK: f32 = 0.25;
/// How many seconds of running water a second of wearing down stands for.
const EROSION_RUSH: f32 = 900.0;
/// Blocks that come back in one tick, for a technique and inside a basin.
const MENDED: f32 = 18.0;
const BASIN_MENDED: usize = 10;
/// How fast creatures and other players are while time is slowed around them.
pub const SLOWED: f32 = 0.25;
const SLOWED_PLAYERS: f32 = 0.4;
/// How far a still spirit reaches that came with someone else, and how slow it makes creatures.
const AURA_REACH: f32 = 18.0;
const AURA_PACE: f32 = 0.03;
/// Seconds that a quick technique can be seen.
const FLASH: f32 = 0.7;
/// Seconds that a basin takes to open and to close.
const OPENS: f32 = 0.8;
const CLOSES: f32 = 0.6;
const SEEN_FROM: f32 = 260.0;
/// Whoever the messages from the host are for.
const ME: PeerId = PeerId::MAX;
/// Largest number for a place, in blocks.
const FURTHEST: f32 = 2_000_000.0;

/// The rule that a basin bends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule {
    Gravity,
    Time,
    Weather,
    Erosion,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Push,
    Pull,
    /// Wears down whatever is there.
    Erode,
    /// Changes the share of vapour in the air, and its pressure in hectopascals.
    Weather { damp: f32, pressure: f32 },
    /// Brings back the land as it was.
    Restore,
    /// Calls the spirit with this name.
    Summon(String),
    Domain(Rule),
}

/// What flies around while it's at work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Dust,
    Sparks,
    Shards,
    Drops,
}

/// What a mod says about a technique.
#[derive(Clone, Debug, PartialEq)]
pub struct Technique {
    pub name: String,
    pub effect: Effect,
    pub cost: f32,
    pub cooldown: f32,
    pub range: f32,
    pub radius: f32,
    /// Whether it widens on the way, instead of going in a line.
    pub is_cone: bool,
    pub strength: f32,
    pub lasts: f32,
    /// From 1 on.
    pub rank: usize,
    /// A spirit that has to be there, by name. An empty name stands for any of them.
    pub needs: Option<String>,
    pub look: Look,
    pub trim: Layer,
    pub glow: Layer,
}

impl Technique {
    fn is_domain(&self) -> bool {
        matches!(self.effect, Effect::Domain(_))
    }

    fn title(&self) -> String {
        self.name.to_ascii_uppercase()
    }
}

/// A push that reaches some way ahead of whoever caused it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shove {
    pub from: Vec3,
    pub heading: Vec3,
    pub range: f32,
    pub radius: f32,
    pub is_cone: bool,
    /// In blocks per second. Below zero it pulls.
    pub force: f32,
}

impl Shove {
    /// The speed that it gives something at a point, if it reaches there.
    pub fn on(&self, point: Vec3) -> Option<Vec3> {
        let away = point - self.from;
        let along = away.dot(self.heading);
        // Nobody gets pulled into someone else.
        let least = if self.force < 0.0 { 2.0 } else { 0.3 };
        if !(least..=self.range).contains(&along) {
            return None;
        }
        let share = along / self.range;
        let width = if self.is_cone { 0.8 + self.radius * share } else { self.radius };
        if (away - self.heading * along).length() > width {
            return None;
        }
        let up = Vec3::Y * self.force.abs() * 0.35;
        Some((self.heading * self.force + up) * (1.0 - 0.6 * share))
    }
}

/// How tense the ground and the air are somewhere, all from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tension {
    pub plates: f32,
    pub disaster: f32,
    pub storm: f32,
    pub age: f32,
}

impl Tension {
    pub fn at(world: &World, weather: &Conditions, disasters: &Disasters, eruptions: &Eruptions, point: Vec3) -> Self {
        let planet = world.planet();
        let gale = (weather.wind.length() - 10.0) / 15.0;
        // Without air, there's no pressure at all, which isn't the same as a storm.
        let depth = if weather.pressure > 500.0 { (air::AVERAGE - weather.pressure) / 40.0 } else { 0.0 };
        let storm = gale.max(depth).max(weather.thunder * weather.precipitation);
        Self {
            plates: (world.strain(Vec2::new(point.x, point.z)) / 2.0).clamp(0.0, 1.0),
            disaster: disasters.shake(point).max(disasters.roar(point).0).max(eruptions.shake(point)).clamp(0.0, 1.0),
            storm: storm.clamp(0.0, 1.0),
            age: if planet.has_life() { (planet.since() / 900.0).clamp(0.0, 1.0) as f32 } else { 1.0 },
        }
    }

    /// Strain that gathers here per second.
    pub fn flow(self) -> f32 {
        let extra = PLATE_FLOW * self.plates + DISASTER_FLOW * self.disaster + STORM_FLOW * self.storm + AGE_FLOW * self.age;
        (CALM_FLOW + extra).min(MOST_FLOW)
    }

    /// Where most of it comes from.
    pub fn source(self) -> &'static str {
        let sources = [
            (0.25, "THE GROUND IS CALM"),
            (PLATE_FLOW * self.plates, "PLATES GRIND BELOW YOU"),
            (DISASTER_FLOW * self.disaster, "THE GROUND IS GIVING WAY"),
            (STORM_FLOW * self.storm, "A STORM IS PULLING AT THE AIR"),
            (AGE_FLOW * self.age, "THIS ROCK IS OLD AND TIRED"),
        ];
        sources.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).map_or("", |(_, source)| source)
    }
}

/// What a world remembers about someone who uses strain. The player whose world it is has no name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adept {
    pub name: String,
    pub strain: f32,
    /// How much they've used in total.
    pub spent: f32,
}

impl Adept {
    pub fn rank(&self) -> usize {
        RANKS.iter().filter(|(_, needed, _)| self.spent >= *needed).count().max(1)
    }

    pub fn capacity(&self) -> f32 {
        RANKS[self.rank() - 1].2
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Caster {
    adept: Adept,
    /// Strain that gathers per second, and what that comes from.
    flow: f32,
    source: &'static str,
    feel_timer: f32,
    /// Seconds until each technique can be used again.
    rests: HashMap<u8, f32>,
}

/// A technique at work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    pub id: u32,
    pub owner: PeerId,
    pub number: u8,
    pub middle: Vec3,
    pub heading: Vec3,
    pub age: f32,
}

/// A spirit that's with someone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Company {
    pub owner: PeerId,
    pub number: u8,
    pub age: f32,
}

/// Everything about this that the host tells one guest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overview {
    sights: Vec<Sight>,
    spirits: Vec<Company>,
    strain: f32,
    spent: f32,
    flow: f32,
    rests: Vec<(u8, f32)>,
}

impl Overview {
    pub fn put(&self, bytes: &mut Vec<u8>) {
        let floats = |bytes: &mut Vec<u8>, numbers: &[f32]| {
            numbers.iter().for_each(|number| bytes.extend(number.to_le_bytes()));
        };
        bytes.push(self.sights.len() as u8);
        for sight in &self.sights {
            put_u32(bytes, sight.id);
            put_u32(bytes, sight.owner);
            bytes.push(sight.number);
            floats(bytes, &sight.middle.to_array());
            floats(bytes, &sight.heading.to_array());
            floats(bytes, &[sight.age]);
        }
        bytes.push(self.spirits.len() as u8);
        for spirit in &self.spirits {
            put_u32(bytes, spirit.owner);
            bytes.push(spirit.number);
            floats(bytes, &[spirit.age]);
        }
        floats(bytes, &[self.strain, self.spent, self.flow]);
        bytes.push(self.rests.len() as u8);
        for (number, seconds) in &self.rests {
            bytes.push(*number);
            floats(bytes, &[*seconds]);
        }
    }

    pub fn read(reader: &mut Reader) -> Option<Self> {
        let mut overview = Self::default();
        for _ in 0..reader.take::<1>()?[0] {
            let (id, owner) = (reader.u32()?, reader.u32()?);
            let [number] = reader.take()?;
            let middle = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
            let heading = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
            let age = reader.f32()?;
            if middle.abs().max_element() > FURTHEST || !(0.5..1.5).contains(&heading.length()) {
                return None;
            }
            overview.sights.push(Sight { id, owner, number, middle, heading, age });
        }
        for _ in 0..reader.take::<1>()?[0] {
            let owner = reader.u32()?;
            let [number] = reader.take()?;
            overview.spirits.push(Company { owner, number, age: reader.f32()?.clamp(0.0, 1000.0) });
        }
        (overview.strain, overview.spent, overview.flow) = (reader.f32()?, reader.f32()?, reader.f32()?);
        for _ in 0..reader.take::<1>()?[0] {
            let [number] = reader.take()?;
            overview.rests.push((number, reader.f32()?));
        }
        Some(overview)
    }
}

/// Who wants to use a technique, and where they stand and look.
#[derive(Clone, Copy, Debug)]
pub struct Order {
    pub who: PeerId,
    pub number: usize,
    pub eye: Vec3,
    pub feet: Vec3,
    pub heading: Vec3,
}

/// What came of it, as far as others have to see to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub message: String,
    /// The spirit that now comes to the player on this computer.
    pub summoned: Option<Design>,
    pub shove: Option<Shove>,
}

pub struct Workings {
    known: Vec<Technique>,
    spirits: Vec<Design>,
    choice: usize,
    /// Which of the casters plays on this computer.
    me: PeerId,
    casters: HashMap<PeerId, Caster>,
    /// Those who aren't here right now.
    absent: HashMap<String, Adept>,
    active: Vec<Sight>,
    /// Those that nobody has heard yet.
    started: Vec<Sight>,
    next_id: u32,
    tick: f32,
    /// Whether everyone has every technique, as in creative.
    pub is_free: bool,
    /// The spirit of this player, and those of others.
    own: Option<(u8, f32)>,
    wanted: Vec<Company>,
    companions: HashMap<PeerId, (u8, Spirit, f32)>,
}

impl Workings {
    /// Remembers everyone who has been in this world.
    pub fn new(adepts: Vec<Adept>) -> Self {
        Self::with(mods::techniques().to_vec(), mods::spirits().to_vec(), adepts)
    }

    pub fn with(known: Vec<Technique>, spirits: Vec<Design>, adepts: Vec<Adept>) -> Self {
        let mut absent: HashMap<String, Adept> = adepts.into_iter().map(|adept| (adept.name.clone(), adept)).collect();
        let adept = absent.remove("").unwrap_or(Adept { strain: 50.0, ..Adept::default() });
        Self {
            known,
            spirits,
            choice: 0,
            me: HOST,
            casters: [(HOST, Caster { adept, ..Caster::default() })].into(),
            absent,
            active: Vec::new(),
            started: Vec::new(),
            next_id: 1,
            tick: 0.0,
            is_free: false,
            own: None,
            wanted: Vec::new(),
            companions: HashMap::new(),
        }
    }

    /// Everyone's progress, for saving.
    pub fn adepts(&self) -> Vec<Adept> {
        let here = self.casters.values().map(|caster| caster.adept.clone());
        let mut adepts: Vec<Adept> = here.chain(self.absent.values().cloned()).collect();
        adepts.sort_by(|a, b| a.name.cmp(&b.name));
        adepts
    }

    /// Someone comes into this world, or leaves it.
    pub fn welcome(&mut self, who: PeerId, name: &str) {
        let fresh = Adept { name: name.to_string(), strain: 50.0, spent: 0.0 };
        let adept = self.absent.remove(name).unwrap_or(fresh);
        self.casters.insert(who, Caster { adept, ..Caster::default() });
    }

    /// Lets go of everyone who isn't here any more, other than the player on this computer.
    pub fn keep_casters(&mut self, is_here: impl Fn(PeerId) -> bool) {
        let gone = self.casters.keys().copied().filter(|&who| who != self.me && !is_here(who));
        for who in gone.collect::<Vec<_>>() {
            self.bid_farewell(who);
        }
    }

    #[cfg(test)]
    pub fn strain(&self) -> f32 {
        self.mine().map_or(0.0, |caster| caster.adept.strain)
    }

    /// How many spirits of others can be seen.
    #[cfg(test)]
    pub fn company(&self) -> usize {
        self.companions.len()
    }

    fn bid_farewell(&mut self, who: PeerId) {
        self.companions.remove(&who);
        if let Some(caster) = self.casters.remove(&who) {
            self.absent.insert(caster.adept.name.clone(), caster.adept);
        }
    }

    pub fn has_any(&self) -> bool {
        !self.known.is_empty()
    }

    pub fn choice(&self) -> Option<usize> {
        (!self.known.is_empty()).then(|| self.choice % self.known.len())
    }

    /// Picks another technique, and tells about it.
    pub fn choose_next(&mut self) -> String {
        self.choice += 1;
        let Some(technique) = self.choice().map(|i| &self.known[i]) else {
            return "THERE'S NO MOD WITH TECHNIQUES".to_string();
        };
        let mut text = format!("Q USES {} NOW - {:.0} STRAIN", technique.title(), technique.cost);
        if !self.is_free && technique.rank > self.rank() {
            text += &format!(" - NEEDS RANK {}", RANKS[technique.rank - 1].0);
        }
        text
    }

    fn mine(&self) -> Option<&Caster> {
        self.casters.get(&self.me)
    }

    pub fn rank(&self) -> usize {
        self.mine().map_or(1, |caster| caster.adept.rank())
    }

    /// Strain, where it comes from, and what's next, in words.
    pub fn describe(&self) -> Vec<String> {
        let Some(caster) = self.mine() else {
            return Vec::new();
        };
        let (adept, rank) = (&caster.adept, caster.adept.rank());
        let why = if caster.source.is_empty() { String::new() } else { format!(" - {}", caster.source) };
        let next = match RANKS.get(rank) {
            Some((name, needed, _)) => format!("{:.0} MORE USED MAKES YOU {name}", needed - adept.spent),
            None => "THERE'S NO HARDER ROCK THAN THAT".to_string(),
        };
        vec![
            format!("STRAIN {:.0} OF {:.0}, {:.1} MORE EACH SECOND{why}", adept.strain, adept.capacity(), caster.flow),
            format!("YOUR RANK IS {} - {next}", RANKS[rank - 1].0),
        ]
    }

    /// Lets strain gather for someone. `feel` tells how tense it is where they are.
    pub fn gather(&mut self, who: PeerId, feel: impl FnOnce() -> Tension, dt: f32) {
        let has_help = self.spirit_of(who).is_some_and(|i| self.spirits[i].power == Power::Strain);
        let is_free = self.is_free;
        let Some(caster) = self.casters.get_mut(&who) else {
            return;
        };
        caster.feel_timer -= dt;
        if caster.feel_timer <= 0.0 {
            caster.feel_timer = FEEL_INTERVAL;
            let tension = feel();
            let help = if has_help { SPIRIT_FLOW } else { 1.0 };
            caster.flow = tension.flow() * help + if is_free { FREE_FLOW } else { 0.0 };
            caster.source = tension.source();
        }
        let capacity = caster.adept.capacity();
        caster.adept.strain = (caster.adept.strain + caster.flow * dt).min(capacity);
    }

    /// The spirit that's with someone, by its number.
    fn spirit_of(&self, who: PeerId) -> Option<usize> {
        let number = if who == self.me {
            self.own.map(|(number, _)| number)
        } else {
            self.companions.get(&who).filter(|(_, spirit, _)| !spirit.is_leaving()).map(|(number, ..)| *number)
        };
        number.map(usize::from).filter(|&number| number < self.spirits.len())
    }

    /// Keeps up with the spirit of the player on this computer.
    pub fn set_own_spirit(&mut self, spirit: Option<&Spirit>) {
        let spirit = spirit.filter(|spirit| !spirit.is_leaving());
        self.own = spirit.and_then(|spirit| {
            let number = self.spirits.iter().position(|design| design.name.eq_ignore_ascii_case(&spirit.name()))?;
            Some((number as u8, spirit.age()))
        });
    }

    /// The spirit that the host says is with this player.
    pub fn own_spirit(&self) -> Option<(Design, f32)> {
        let (number, age) = self.own?;
        Some((self.spirits.get(number as usize)?.clone(), age))
    }

    /// Sends someone else's spirit away.
    pub fn dismiss(&mut self, who: PeerId) {
        if let Some((_, spirit, _)) = self.companions.get_mut(&who) {
            spirit.send_away();
        }
    }

    /// Why someone can't use a technique right now, if so.
    fn problem(&self, order: &Order, technique: &Technique, world: &World) -> Option<String> {
        let caster = self.casters.get(&order.who)?;
        let name = technique.title();
        if !self.is_free && caster.adept.rank() < technique.rank {
            return Some(format!("{name} NEEDS RANK {}", RANKS[technique.rank - 1].0));
        }
        if let Some(seconds) = caster.rests.get(&(order.number as u8)) {
            return Some(format!("{name} RESTS FOR {:.0} S", seconds.ceil()));
        }
        let spirit = self.spirit_of(order.who).map(|i| self.spirits[i].name.as_str());
        match (&technique.needs, spirit) {
            (Some(needed), None) if needed.is_empty() => return Some(format!("{name} TAKES A SPIRIT")),
            (Some(needed), spirit) if !needed.is_empty() && !spirit.is_some_and(|spirit| mods::is_same_name(spirit, needed)) => {
                return Some(format!("{name} TAKES {} AT YOUR SIDE", needed.to_ascii_uppercase()));
            }
            _ => {}
        }
        if caster.adept.strain < technique.cost {
            return Some(format!("NOT ENOUGH STRAIN - {name} TAKES {:.0}", technique.cost));
        }
        if self.active.len() >= MOST_ACTIVE {
            return Some("THE GROUND CAN'T TAKE ANY MORE RIGHT NOW".to_string());
        }
        if technique.is_domain() {
            let domains = || self.active.iter().filter(|sight| self.technique(sight).is_domain());
            if domains().any(|sight| sight.owner == order.who) {
                return Some("YOUR LAST BASIN IS STILL OPEN".to_string());
            }
            if domains().count() >= MOST_DOMAINS {
                return Some("THERE ARE TOO MANY BASINS OPEN".to_string());
            }
        }
        match &technique.effect {
            Effect::Weather { .. } | Effect::Domain(Rule::Weather) if world.planet().nature().is_airless() => {
                Some("THERE'S NO AIR HERE".to_string())
            }
            Effect::Summon(_) if spirit.is_some() => Some("A SPIRIT IS WITH YOU ALREADY".to_string()),
            Effect::Summon(wanted) => match self.find_spirit(wanted) {
                None => Some(format!("NO MOD HAS A SPIRIT CALLED {}", wanted.to_ascii_uppercase())),
                Some(i) if order.who != HOST && self.spirits[i].power == Power::Time => {
                    Some("ONLY THE HOST CAN CALL A SPIRIT OF TIME".to_string())
                }
                Some(_) => None,
            },
            _ => None,
        }
    }

    fn find_spirit(&self, name: &str) -> Option<usize> {
        self.spirits.iter().position(|design| mods::is_same_name(&design.name, name))
    }

    fn technique(&self, sight: &Sight) -> &Technique {
        &self.known[sight.number as usize]
    }

    /// Uses a technique, or tells why that's not possible. Only happens on the host's computer.
    /// `is_taken` tells where players and vehicles are.
    pub fn cast(
        &mut self,
        order: Order,
        world: &mut World,
        mobs: &mut Mobs,
        is_taken: &dyn Fn(IVec3) -> bool,
    ) -> Result<Outcome, String> {
        let technique = self.known.get(order.number).cloned().ok_or("THERE'S NO SUCH TECHNIQUE")?;
        let heading = order.heading.try_normalize().ok_or("LOOK SOMEWHERE FIRST")?;
        if let Some(problem) = self.problem(&order, &technique, world) {
            return Err(problem);
        }
        let caster = self.casters.get_mut(&order.who).ok_or("NOBODY KNOWS YOU HERE")?;
        let before = caster.adept.rank();
        caster.adept.strain -= technique.cost;
        caster.adept.spent += technique.cost;
        caster.rests.insert(order.number as u8, technique.cooldown);
        let mut outcome = Outcome { message: technique.title(), ..Outcome::default() };
        if caster.adept.rank() > before {
            outcome.message += &format!(" - YOU'RE {} NOW", RANKS[caster.adept.rank() - 1].0);
        }

        let middle = match technique.effect {
            Effect::Push | Effect::Pull => order.eye,
            Effect::Domain(_) | Effect::Summon(_) => order.feet,
            _ => order.eye + heading * world.clear_distance(order.eye, heading, technique.range),
        };
        match &technique.effect {
            Effect::Push | Effect::Pull => {
                let force = technique.strength * if technique.effect == Effect::Pull { -11.0 } else { 14.0 };
                let shove = Shove {
                    from: order.eye,
                    heading,
                    range: technique.range,
                    radius: technique.radius,
                    is_cone: technique.is_cone,
                    force,
                };
                mobs.shove(&shove);
                world.fling(&shove, |pos| is_taken(pos) || mobs.touches(pos));
                outcome.shove = Some(shove);
            }
            Effect::Summon(name) => {
                if let Some(number) = self.find_spirit(name) {
                    let design = self.spirits[number].clone();
                    if order.who == self.me {
                        outcome.summoned = Some(design);
                    } else {
                        let spirit = Spirit::new(design, order.eye);
                        outcome.message = spirit.greeting();
                        self.companions.insert(order.who, (number as u8, spirit, 0.0));
                    }
                }
            }
            _ => {}
        }
        let sight = Sight { id: self.next_id, owner: order.who, number: order.number as u8, middle, heading, age: 0.0 };
        self.next_id = self.next_id.wrapping_add(1);
        self.active.push(sight);
        self.started.push(sight);
        Ok(outcome)
    }

    /// Moves everything on that's at work. The land only changes on the computer that leads.
    pub fn update(&mut self, world: &mut World, mobs: &Mobs, is_taken: &dyn Fn(IVec3) -> bool, leads: bool, dt: f32) {
        for caster in self.casters.values_mut() {
            caster.rests.retain(|_, left| {
                *left -= dt;
                *left > 0.0
            });
        }
        for sight in &mut self.active {
            sight.age += dt;
        }
        let known = &self.known;
        self.active.retain(|sight| sight.age < known[sight.number as usize].lasts);
        self.tick += dt;
        if self.tick >= TICK && leads {
            self.tick = 0.0;
            for sight in &self.active {
                let technique = &known[sight.number as usize];
                let taken = |pos| is_taken(pos) || mobs.touches(pos);
                match technique.effect {
                    Effect::Erode => {
                        world.corrode(sight.middle, technique.radius, EROSION_RUSH * technique.strength * TICK);
                    }
                    Effect::Restore => {
                        world.mend(sight.middle, technique.radius, (MENDED * technique.strength).ceil() as usize, taken);
                    }
                    Effect::Domain(Rule::Erosion) => {
                        world.mend(sight.middle, technique.radius, BASIN_MENDED, taken);
                    }
                    _ => {}
                }
            }
        }
        world.set_zones(self.zones());
    }

    /// Ends everything that's at work, because the land is about to be another one.
    pub fn clear(&mut self) {
        self.active.clear();
        self.started.clear();
    }

    pub fn take_started(&mut self) -> Vec<Vec3> {
        std::mem::take(&mut self.started).into_iter().map(|sight| sight.middle).collect()
    }

    fn domains(&self) -> impl Iterator<Item = (&Sight, &Technique, Rule)> {
        self.active.iter().filter_map(|sight| match self.technique(sight).effect {
            Effect::Domain(rule) => Some((sight, self.technique(sight), rule)),
            _ => None,
        })
    }

    /// What basins do to water, fire and erosion.
    fn zones(&self) -> Vec<Zone> {
        let bent = self.domains().filter(|(.., rule)| matches!(rule, Rule::Time | Rule::Erosion));
        bent.map(|(sight, technique, rule)| Zone {
            middle: sight.middle,
            radius: technique.radius,
            is_slow: rule == Rule::Time,
        })
        .collect()
    }

    /// What's done to the air.
    pub fn bends(&self) -> Vec<Bend> {
        let bends = self.active.iter().filter_map(|sight| {
            let technique = self.technique(sight);
            let bend = Bend { middle: sight.middle, radius: technique.radius, holds: false, damp: 0.0, pressure: 0.0 };
            match technique.effect {
                Effect::Domain(Rule::Weather) => Some(Bend { holds: true, ..bend }),
                Effect::Weather { damp, pressure } => {
                    // It wears off towards the end, instead of stopping all at once.
                    let share = ((technique.lasts - sight.age) / (0.3 * technique.lasts)).clamp(0.0, 1.0);
                    Some(Bend { damp: damp * share, pressure: pressure * share, ..bend })
                }
                _ => None,
            }
        });
        bends.collect()
    }

    /// What's done to creatures, by basins and by the spirits of others.
    pub fn spells(&self) -> Vec<Spell> {
        let bent = self.domains().filter_map(|(sight, technique, rule)| {
            let spell = Spell { middle: sight.middle, reach: technique.radius, lift: None, pace: 1.0 };
            match rule {
                Rule::Gravity => Some(Spell { lift: Some(technique.radius * 0.35), ..spell }),
                Rule::Time => Some(Spell { pace: SLOWED, ..spell }),
                _ => None,
            }
        });
        let auras = self.companions.values().filter(|(_, spirit, _)| spirit.gift() == Some(Power::Stillness));
        let auras = auras.map(|(_, spirit, _)| Spell {
            middle: spirit.place(),
            reach: AURA_REACH,
            lift: None,
            pace: 1.0 - (1.0 - AURA_PACE) * spirit.power(),
        });
        bent.chain(auras).collect()
    }

    /// Where thrown things slow down.
    pub fn slow_spots(&self) -> Vec<(Vec3, f32)> {
        let slow = self.domains().filter(|(.., rule)| *rule == Rule::Time);
        slow.map(|(sight, technique, _)| (sight.middle, technique.radius)).collect()
    }

    /// How fast this player is somewhere, compared to usual. Whoever slowed time down isn't.
    pub fn pace_at(&self, point: Vec3) -> f32 {
        let is_slowed = self.domains().any(|(sight, technique, rule)| {
            rule == Rule::Time && sight.owner != self.me && sight.middle.distance(point) < technique.radius
        });
        if is_slowed { SLOWED_PLAYERS } else { 1.0 }
    }

    /// The height up to which one falls at a point, if gravity is turned around there.
    pub fn falls_to(&self, point: Vec3) -> Option<f32> {
        self.domains().filter(|(.., rule)| *rule == Rule::Gravity).find_map(|(sight, technique, _)| {
            let aside = (point - sight.middle).with_y(0.0).length();
            // Lower towards the sides, so that nobody bobs up and down through the edge.
            let up = 0.7 * (technique.radius * technique.radius - aside * aside).max(0.0).sqrt();
            let is_inside = sight.middle.distance(point) < technique.radius;
            (is_inside && up > 4.0).then_some(sight.middle.y + up)
        })
    }

    /// Everything that the host tells someone about it.
    pub fn overview(&self, who: PeerId) -> Overview {
        let name = |owner: PeerId| if owner == who { ME } else { owner };
        let own = self.own.map(|(number, age)| Company { owner: self.me, number, age });
        let others = self.companions.iter().filter(|(_, (_, spirit, _))| !spirit.is_leaving());
        let others = others.map(|(&owner, (number, spirit, _))| Company { owner: name(owner), number: *number, age: spirit.age() });
        let caster = self.casters.get(&who).cloned().unwrap_or_default();
        Overview {
            sights: self.active.iter().map(|sight| Sight { owner: name(sight.owner), ..*sight }).collect(),
            spirits: own.into_iter().chain(others).collect(),
            strain: caster.adept.strain,
            spent: caster.adept.spent,
            flow: caster.flow,
            rests: caster.rests.into_iter().collect(),
        }
    }

    /// Takes over what the host says.
    pub fn follow(&mut self, overview: Overview) {
        if self.me != ME {
            (self.me, self.own) = (ME, None);
            self.casters.clear();
        }
        let known = self.known.len();
        let sights = overview.sights.into_iter().filter(|sight| (sight.number as usize) < known);
        let sights: Vec<Sight> = sights.collect();
        let is_new = |sight: &&Sight| sight.age < 1.0 && self.active.iter().all(|other| other.id != sight.id);
        let new: Vec<Sight> = sights.iter().filter(is_new).copied().collect();
        self.started.extend(new);
        self.active = sights;
        let adept = Adept { name: String::new(), strain: overview.strain, spent: overview.spent };
        let caster = self.casters.entry(ME).or_default();
        (caster.adept, caster.flow, caster.rests) = (adept, overview.flow, overview.rests.into_iter().collect());
        let designs = self.spirits.len();
        let (mine, others): (Vec<Company>, Vec<Company>) = overview
            .spirits
            .into_iter()
            .filter(|spirit| (spirit.number as usize) < designs)
            .partition(|spirit| spirit.owner == ME);
        self.own = mine.first().map(|spirit| (spirit.number, spirit.age));
        for (owner, (_, spirit, _)) in &mut self.companions {
            if !others.iter().any(|other| other.owner == *owner) {
                spirit.send_away();
            }
        }
        self.wanted = others;
    }

    /// Has the spirits of others float along with them. `places` tells where their eyes are and
    /// which way they look.
    pub fn move_spirits(&mut self, places: &[(PeerId, Vec3, f32)], dt: f32) {
        for company in std::mem::take(&mut self.wanted) {
            let place = places.iter().find(|(who, ..)| *who == company.owner);
            let is_here = self.companions.get(&company.owner).is_some_and(|(number, spirit, _)| {
                *number == company.number && !spirit.is_leaving()
            });
            if let (Some(&(_, eye, _)), false) = (place, is_here) {
                let spirit = Spirit::aged(self.spirits[company.number as usize].clone(), eye, company.age);
                self.companions.insert(company.owner, (company.number, spirit, 0.0));
            }
        }
        for (owner, (_, spirit, turned)) in &mut self.companions {
            let Some(&(_, eye, yaw)) = places.iter().find(|(who, ..)| who == owner) else {
                spirit.send_away();
                spirit.update(spirit.place(), dt);
                continue;
            };
            let (sin, cos) = yaw.sin_cos();
            // Behind one shoulder, where it isn't in their way.
            let goal = eye + Vec3::new(cos, 0.0, sin) * 1.5 - Vec3::new(sin, 0.0, -cos) * 0.6 + Vec3::Y * 0.5;
            spirit.update(goal, dt);
            *turned = yaw;
            if spirit.is_spent() {
                spirit.send_away();
            }
        }
        self.companions.retain(|_, (_, spirit, _)| !spirit.is_gone());
    }

    /// Height that the bars need above the hotbar, in units of a letter's pixels.
    pub fn bar_rows(&self, has_air_bar: bool) -> f32 {
        match (self.has_any(), has_air_bar) {
            (false, _) => 0.0,
            (true, false) => BARS,
            (true, true) => BARS * 2.0,
        }
    }

    /// Draws the strain, and the technique that's picked, in the same style as health and food.
    /// `below` is the height of the bars that are there already.
    pub fn draw(&self, hud: &mut Hud, below: f32, point: Vec3) {
        let (Some(caster), Some(number)) = (self.mine(), self.choice()) else {
            return;
        };
        let (scale, corner) = Hotbar::layout(hud);
        let width = Hotbar::width() * scale;
        let size = Vec2::new((width / 2.0 - scale).floor(), (BARS - 2.5) * scale);
        let left = corner - Vec2::Y * (below + BARS + 1.5) * scale;
        let mut bar = |place, share, color, text: &str| hud.meter(place, size, scale, share, color, text);

        let adept = &caster.adept;
        let text = format!("STRAIN {:.0} - {}", adept.strain.floor(), RANKS[adept.rank() - 1].0);
        bar(left, adept.strain / adept.capacity(), Vec4::new(0.03, 0.2, 0.1, 0.9), &text);

        let technique = &self.known[number];
        let around = self.domains().find(|(sight, technique, _)| sight.middle.distance(point) < technique.radius);
        let at_work = self.active.iter().find(|sight| sight.owner == self.me && sight.number as usize == number);
        let at_work = at_work.filter(|_| technique.lasts > FLASH).map(|sight| (sight, technique));
        let shown = around.map(|(sight, technique, _)| (sight, technique)).or(at_work);
        let (share, color, text) = if let Some((sight, technique)) = shown {
            let left = technique.lasts - sight.age;
            (left / technique.lasts, Vec4::new(0.3, 0.26, 0.05, 0.9), format!("{} {:.0} S LEFT", technique.title(), left.ceil()))
        } else if let Some(seconds) = caster.rests.get(&(number as u8)) {
            let share = 1.0 - seconds / technique.cooldown;
            (share, Vec4::new(0.1, 0.1, 0.13, 0.9), format!("{} RESTS {:.0} S", technique.title(), seconds.ceil()))
        } else if !self.is_free && adept.rank() < technique.rank {
            (0.0, Vec4::ZERO, format!("{} - {}", technique.title(), RANKS[technique.rank - 1].0))
        } else {
            let share = adept.strain / technique.cost;
            let color = if share < 1.0 { Vec4::new(0.1, 0.1, 0.13, 0.9) } else { Vec4::new(0.05, 0.14, 0.2, 0.9) };
            (share, color, format!("Q {} - {:.0}", technique.title(), technique.cost))
        };
        bar(left + Vec2::X * (width - size.x), share, color, &text);
    }

    /// Adds everything that can be seen of it.
    pub fn add_to(&self, mesh: &mut MeshData, viewer: Vec3) {
        for (_, spirit, yaw) in self.companions.values() {
            spirit.add_to(mesh, *yaw, 1.0);
        }
        for sight in &self.active {
            let technique = self.technique(sight);
            if sight.middle.distance(viewer) > SEEN_FROM {
                continue;
            }
            match technique.effect {
                Effect::Push | Effect::Pull => add_rush(mesh, sight, technique),
                Effect::Domain(rule) => add_basin(mesh, sight, technique, rule),
                Effect::Summon(_) => {}
                _ => add_motes(mesh, sight, technique, technique.radius.min(8.0)),
            }
        }
    }
}

/// How long a technique without a time of its own can be seen.
pub fn usual_time(effect: &Effect) -> f32 {
    match effect {
        Effect::Push | Effect::Pull | Effect::Summon(_) => FLASH,
        Effect::Erode | Effect::Restore => 4.0,
        Effect::Weather { .. } => 60.0,
        Effect::Domain(_) => 15.0,
    }
}

/// One of the things that fly around, with its shape.
fn add_mote(mesh: &mut MeshData, technique: &Technique, place: Vec3, turn: f32, size: f32) {
    let half = size * match technique.look {
        Look::Dust => Vec3::splat(0.07),
        Look::Sparks => Vec3::new(0.02, 0.13, 0.02),
        Look::Shards => Vec3::new(0.16, 0.05, 0.1),
        Look::Drops => Vec3::new(0.035, 0.07, 0.035),
    };
    let tumble = match technique.look {
        Look::Drops => Mat4::IDENTITY,
        _ => Mat4::from_rotation_y(turn) * Mat4::from_rotation_x(turn * 0.7),
    };
    let is_bright = (turn * 7.0) as i32 % 3 != 0;
    let (layer, shine) = if is_bright { (technique.glow, 0.05) } else { (technique.trim, 0.0) };
    mesh.add_shape(Mat4::from_translation(place) * tumble, -half, half, [layer.0; 6], 0.9, shine);
}

/// Slabs that race along the ground's grain, away from whoever pushed or towards them.
fn add_rush(mesh: &mut MeshData, sight: &Sight, technique: &Technique) {
    let share = (sight.age / technique.lasts).clamp(0.0, 1.0);
    let reach = if technique.effect == Effect::Pull { 1.0 - share } else { share };
    let side = sight.heading.any_orthonormal_vector();
    let up = side.cross(sight.heading);
    for i in 0..26 {
        let i = i as f32;
        let along = (reach - 0.012 * i).clamp(0.02, 1.0);
        let width = if technique.is_cone { 0.5 + technique.radius * along } else { technique.radius };
        let turn = i * 2.4;
        let away = width * (0.35 + 0.6 * (i * 0.618).fract());
        let place = sight.middle + sight.heading * technique.range * along + (side * turn.cos() + up * turn.sin()) * away;
        add_mote(mesh, technique, place, turn + sight.age * 9.0, 1.6 * (1.0 - share * 0.7));
    }
}

/// Things that drift through an area: down where it wears away, and up where it comes back.
fn add_motes(mesh: &mut MeshData, sight: &Sight, technique: &Technique, radius: f32) {
    let shown = (sight.age / 0.4).min((technique.lasts - sight.age) / 0.4).clamp(0.0, 1.0);
    let (speed, tall) = match technique.effect {
        Effect::Erode => (-0.35, radius),
        Effect::Restore | Effect::Domain(Rule::Erosion) => (0.35, radius),
        Effect::Weather { damp, .. } if damp < 0.0 => (-0.2, 14.0),
        Effect::Weather { .. } => (0.2, 14.0),
        Effect::Domain(Rule::Gravity) => (0.25, radius * 0.7),
        // Hardly anything moves where time is slow, and nothing does where the weather waits.
        Effect::Domain(Rule::Time) => (0.012, radius * 0.6),
        _ => (0.0, radius * 0.6),
    };
    for i in 0..44 {
        let i = i as f32;
        let rise = (i * 0.618 + sight.age * speed).rem_euclid(1.0);
        let turn = i * 2.4 + sight.age * speed * 0.8;
        let away = radius * (0.2 + 0.75 * (i * 0.367).fract());
        let bottom = if matches!(technique.effect, Effect::Erode | Effect::Restore) { -0.5 } else { 0.0 };
        let place = sight.middle + Vec3::new(turn.cos() * away, (rise + bottom) * tall, turn.sin() * away);
        // They grow and shrink, so that none of them pops up out of nothing.
        add_mote(mesh, technique, place, turn + sight.age * speed * 4.0, 1.8 * shown * (rise * PI).sin());
    }
}

/// The edge of a basin, drawn like the contour lines on a map: level rings of slabs that lie on the
/// block grid, one above the other, with gaps that wander around.
fn add_basin(mesh: &mut MeshData, sight: &Sight, technique: &Technique, rule: Rule) {
    let open = (sight.age / OPENS).min((technique.lasts - sight.age) / CLOSES).clamp(0.0, 1.0);
    let radius = technique.radius * open * (2.0 - open);
    if radius < 1.0 {
        return;
    }
    let pace = match rule {
        Rule::Gravity => 3.0,
        Rule::Time => 0.4,
        Rule::Weather => 0.0,
        Rule::Erosion => -1.5,
    };
    for (level, share) in [0.0, 0.26, 0.5, 0.71, 0.88].into_iter().enumerate() {
        let wide = radius * f32::sqrt(1.0 - share * share);
        let count = (TAU * wide).ceil().max(8.0) as i32;
        let height = (sight.middle.y + radius * share).floor();
        let mut last = IVec3::MIN;
        for i in 0..count {
            let step = i + (sight.age * pace).floor() as i32 + level as i32 * 3;
            if step.rem_euclid(12) > 9 {
                continue;
            }
            let turn = i as f32 / count as f32 * TAU;
            let spot = sight.middle + Vec3::new(turn.cos(), 0.0, turn.sin()) * wide;
            let block = IVec3::new(spot.x.floor() as i32, height as i32, spot.z.floor() as i32);
            if block == last {
                continue;
            }
            last = block;
            let corner = block.as_vec3() + Vec3::new(0.08, 0.05, 0.08);
            // Things that shine give off warm light, so only a little, or they'd all look orange.
            let is_end = matches!(step.rem_euclid(12), 0 | 9);
            let (layer, shine) = if is_end { (technique.trim, 0.0) } else { (technique.glow, 0.11) };
            mesh.add_shape(Mat4::IDENTITY, corner, corner + Vec3::new(0.84, 0.4, 0.84), [layer.0; 6], 0.9, shine);
        }
    }
    add_motes(mesh, sight, technique, radius * 0.9);
}

#[cfg(test)]
pub fn sample(effect: Effect) -> Technique {
    use crate::textures::Texture;
    Technique {
        name: "Test".to_string(),
        lasts: usual_time(&effect),
        effect,
        cost: 20.0,
        cooldown: 5.0,
        range: 12.0,
        radius: 4.0,
        is_cone: true,
        strength: 1.0,
        rank: 1,
        needs: None,
        look: Look::Shards,
        trim: Texture::Stone.into(),
        glow: Texture::Headlight.into(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::{SEED, chunk::Block, mobs::Herds, spirits};

    const DT: f32 = 1.0 / 60.0;

    fn stage(known: Vec<Technique>) -> (Workings, World, Mobs) {
        (Workings::with(known, vec![], vec![]), World::new(SEED), Mobs::new(SEED, Herds::default()))
    }

    fn order(number: usize) -> Order {
        Order { who: HOST, number, eye: Vec3::new(0.0, 101.6, 0.0), feet: Vec3::new(0.0, 100.0, 0.0), heading: Vec3::X }
    }

    #[test]
    fn strain_is_used_up_and_comes_back() {
        let domain = Technique { cost: 90.0, rank: 3, ..sample(Effect::Domain(Rule::Time)) };
        let (mut workings, mut world, mut mobs) = stage(vec![sample(Effect::Push), domain]);
        let mut cast = |workings: &mut Workings, number| workings.cast(order(number), &mut world, &mut mobs, &|_| false);
        assert_eq!(workings.casters[&HOST].adept.strain, 50.0);
        cast(&mut workings, 0).unwrap();
        assert_eq!(workings.casters[&HOST].adept.strain, 30.0);
        assert!(cast(&mut workings, 0).unwrap_err().contains("RESTS"));
        assert!(cast(&mut workings, 1).unwrap_err().contains("SLATE"));
        // Both the wait and the strain matter.
        workings.casters.get_mut(&HOST).unwrap().rests.clear();
        cast(&mut workings, 0).unwrap();
        workings.casters.get_mut(&HOST).unwrap().rests.clear();
        assert!(cast(&mut workings, 0).unwrap_err().contains("NOT ENOUGH"));
        assert_eq!(workings.casters[&HOST].adept.strain, 10.0);

        let calm = Tension::default();
        for _ in 0..600 {
            workings.gather(HOST, || calm, DT);
        }
        let after = workings.casters[&HOST].adept.strain;
        assert!((after - 10.0 - CALM_FLOW * 10.0).abs() < 0.1, "{after}");
        // It never goes over the top.
        for _ in 0..60 * 200 {
            workings.gather(HOST, || Tension { disaster: 1.0, ..calm }, DT);
        }
        assert_eq!(workings.casters[&HOST].adept.strain, RANKS[0].2);
        // Whoever uses enough of it gets to hold more.
        workings.casters.get_mut(&HOST).unwrap().adept.spent = 499.0;
        assert_eq!(workings.rank(), 2);
        let outcome = cast(&mut workings, 0).unwrap();
        assert!(workings.rank() == 3 && outcome.message.contains("SLATE"), "{}", outcome.message);
    }

    #[test]
    fn tense_places_give_more_than_calm_ones() {
        let calm = Tension::default();
        for tense in [
            Tension { plates: 1.0, ..calm },
            Tension { disaster: 0.5, ..calm },
            Tension { storm: 1.0, ..calm },
            Tension { age: 1.0, ..calm },
        ] {
            assert!(tense.flow() > 2.5 * calm.flow(), "{tense:?}");
            assert_ne!(tense.source(), calm.source());
        }
        let everything = Tension { plates: 1.0, disaster: 1.0, storm: 1.0, age: 1.0 };
        assert_eq!(everything.flow(), MOST_FLOW);
        // The real world, now and once it's dead.
        let weather = Conditions { pressure: air::AVERAGE, ..Conditions::default() };
        let feel = |world: &World| Tension::at(world, &weather, &Disasters::new(1), &Eruptions::new(1, Default::default()), Vec3::ZERO);
        let mut world = World::new(SEED);
        let young = feel(&world);
        world.turn_age(2000.0, Default::default());
        let old = feel(&world);
        println!("now {young:?}, 2 billion years on {old:?}");
        assert!(young.age == 0.0 && young.disaster == 0.0 && old.age == 1.0);
    }

    #[test]
    fn basins_open_and_close_in_time() {
        let of = |rule| Technique { radius: 20.0, lasts: 3.0, cost: 1.0, cooldown: 1.0, ..sample(Effect::Domain(rule)) };
        let known = [Rule::Gravity, Rule::Time, Rule::Weather, Rule::Erosion].map(of).to_vec();
        let (mut workings, mut world, mut mobs) = stage(known);
        let inside = Vec3::new(5.0, 101.0, 0.0);
        for number in 0..4 {
            workings.cast(order(number), &mut world, &mut mobs, &|_| false).unwrap();
            let again = workings.cast(order((number + 1) % 4), &mut world, &mut mobs, &|_| false);
            assert!(again.unwrap_err().contains("STILL OPEN"));
            workings.update(&mut world, &mobs, &|_| false, true, DT);
            assert_eq!(workings.falls_to(inside).is_some(), number == 0);
            assert_eq!(workings.spells().len(), (number < 2) as usize);
            assert_eq!(workings.zones().len(), (number % 2) as usize);
            assert_eq!(workings.bends().iter().filter(|bend| bend.holds).count(), (number == 2) as usize);
            // It doesn't slow down whoever made it.
            assert_eq!(workings.pace_at(inside), 1.0);
            let mut mesh = MeshData::default();
            workings.active[0].age = 1.5;
            workings.add_to(&mut mesh, inside);
            assert!((1000..30_000).contains(&mesh.vertices.len()), "{} corners", mesh.vertices.len());
            workings.active[0].age = 0.0;
            let mut seconds = 0.0;
            while workings.domains().next().is_some() {
                workings.update(&mut world, &mobs, &|_| false, true, DT);
                seconds += DT;
            }
            assert!((2.9..3.1).contains(&seconds), "it stayed for {seconds} seconds");
            assert!(workings.spells().is_empty() && workings.zones().is_empty() && workings.falls_to(inside).is_none());
        }
        // There can only be so many, whoever makes them.
        for who in 1..=4 {
            workings.welcome(who, &format!("Guest {who}"));
            let result = workings.cast(Order { who, ..order(1) }, &mut world, &mut mobs, &|_| false);
            assert_eq!(result.is_ok(), who <= MOST_DOMAINS as PeerId, "{result:?}");
        }
        assert_eq!(workings.pace_at(inside), SLOWED_PLAYERS);
    }

    #[test]
    fn spirits_come_along_and_help() {
        let summon = Technique { cost: 1.0, ..sample(Effect::Summon("test".to_string())) };
        let picky = Technique { cost: 1.0, needs: Some(String::new()), ..sample(Effect::Push) };
        let design = Design { power: Power::Strain, ..spirits::sample() };
        let mut workings = Workings::with(vec![summon, picky], vec![design], vec![]);
        let (mut world, mut mobs) = (World::new(SEED), Mobs::new(SEED, Herds::default()));
        workings.welcome(7, "Sam");
        let theirs = |number| Order { who: 7, ..order(number) };
        assert!(workings.cast(theirs(1), &mut world, &mut mobs, &|_| false).unwrap_err().contains("SPIRIT"));
        workings.cast(theirs(0), &mut world, &mut mobs, &|_| false).unwrap();
        workings.cast(theirs(1), &mut world, &mut mobs, &|_| false).unwrap();
        workings.gather(7, Tension::default, DT);
        workings.gather(HOST, Tension::default, DT);
        assert_eq!(workings.casters[&7].flow, SPIRIT_FLOW * workings.casters[&HOST].flow);

        // Someone else hears about it, and sees it next to them.
        let mut other = Workings::with(workings.known.clone(), workings.spirits.clone(), vec![]);
        other.follow(workings.overview(3));
        other.move_spirits(&[(7, Vec3::X, 0.0)], DT);
        assert!(other.companions.len() == 1 && other.own_spirit().is_none());
        let mut own = Workings::with(workings.known.clone(), workings.spirits.clone(), vec![]);
        own.follow(workings.overview(7));
        assert!(own.own_spirit().is_some() && own.wanted.is_empty());
        // They keep what they've learned for next time.
        workings.bid_farewell(7);
        let kept = workings.adepts();
        assert!(kept.iter().any(|adept| adept.name == "Sam" && adept.spent == 2.0));
        assert!(Workings::with(vec![], vec![], kept).absent.contains_key("Sam"));
    }

    #[test]
    fn land_wears_down_and_comes_back() {
        let mut world = World::new(SEED);
        let start = world.start();
        let spot = start.floor().as_ivec3() - IVec3::Y;
        let clock = Instant::now();
        let corners = [IVec3::new(-9, 0, -9), IVec3::new(9, 0, -9), IVec3::new(-9, 0, 9), IVec3::new(9, 0, 9)];
        while corners.iter().any(|corner| world.block(spot + *corner).is_none()) {
            world.update(start, 0.0);
            assert!(clock.elapsed() < Duration::from_secs(120), "the land never loaded");
            std::thread::sleep(Duration::from_millis(1));
        }
        let around = || (0..9 * 9 * 9).map(|i| spot + IVec3::new(i % 9 - 4, i / 81 - 4, i / 9 % 9 - 4));
        let look = |world: &World| around().map(|pos| world.space(pos).unwrap()).collect::<Vec<_>>();
        let whole = |spaces: &[(Block, u64)]| spaces.iter().map(|(_, cells)| cells.count_ones()).sum::<u32>();
        let before = look(&world);
        // Something that someone built has to stay.
        let hut = spot + IVec3::new(2, 2, 0);
        assert!(world.place_at(hut, Block::Planks, |_| false));
        for _ in 0..16 {
            world.corrode(spot.as_vec3() + 0.5, 4.0, EROSION_RUSH * TICK);
        }
        let worn = look(&world);
        println!("{} cells before, {} after", whole(&before), whole(&worn));
        assert!(whole(&worn) + 500 < whole(&before));
        for _ in 0..100 {
            world.mend(spot.as_vec3() + 0.5, 6.0, 20, |_| false);
        }
        assert_eq!(world.block(hut), Some(Block::Planks));
        world.dig_at(hut);
        let solid = |spaces: Vec<(Block, u64)>| spaces.into_iter().map(|(_, cells)| cells).collect::<Vec<_>>();
        assert_eq!(solid(look(&world)), solid(before));

        // Loose soil gets thrown ahead, and none of it gets lost.
        for x in 1..4 {
            world.place_at(spot + IVec3::new(x, 1, 0), Block::Sand, |_| false);
        }
        let sand = |world: &World| {
            let all = (0..30 * 30 * 30).map(|i| spot + IVec3::new(i % 30 - 5, i / 900 - 15, i / 30 % 30 - 15));
            all.filter(|&pos| world.block(pos) == Some(Block::Sand)).collect::<Vec<_>>()
        };
        let heap = sand(&world);
        let eye = spot.as_vec3() + Vec3::new(-0.5, 2.0, 0.5);
        let heading = Vec3::new(1.0, -0.2, 0.0).normalize();
        let shove = Shove { from: eye, heading, range: 8.0, radius: 3.0, is_cone: true, force: 14.0 };
        assert!(world.fling(&shove, |_| false) > 0);
        let after = sand(&world);
        assert!(after.len() == heap.len() && after != heap);
        assert!(shove.on(eye - heading * 2.0).is_none() && shove.on(eye + heading * 4.0).unwrap().x > 0.0);
    }

    #[test]
    fn basins_are_cheap() {
        let wide = Technique { radius: 40.0, cost: 1.0, ..sample(Effect::Domain(Rule::Time)) };
        let (mut workings, mut world, mut mobs) = stage(vec![wide]);
        for who in 0..3 {
            if who != HOST {
                workings.welcome(who, &who.to_string());
            }
            workings.cast(Order { who, ..order(0) }, &mut world, &mut mobs, &|_| false).unwrap();
        }
        let clock = Instant::now();
        let mut corners = 0;
        for _ in 0..100 {
            workings.update(&mut world, &mobs, &|_| false, true, 0.02);
            let mut mesh = MeshData::default();
            workings.add_to(&mut mesh, Vec3::ZERO);
            corners = mesh.vertices.len();
        }
        let each = clock.elapsed().as_secs_f32() * 10.0;
        println!("three of the widest basins take {each} ms per frame, with {corners} corners");
        assert!(each < 8.0 && corners < 100_000);
    }

    #[test]
    fn overviews_survive_the_trip() {
        let (mut workings, mut world, mut mobs) = stage(vec![sample(Effect::Domain(Rule::Gravity))]);
        workings.cast(order(0), &mut world, &mut mobs, &|_| false).unwrap();
        let overview = workings.overview(5);
        let mut bytes = Vec::new();
        overview.put(&mut bytes);
        assert_eq!(Overview::read(&mut Reader::new(&bytes)), Some(overview));
        for i in 0..bytes.len() {
            assert_eq!(Overview::read(&mut Reader::new(&bytes[..i])), None);
        }
    }
}
