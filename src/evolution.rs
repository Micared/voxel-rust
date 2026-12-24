//! How animals, monsters and plants became what they are. Each kind of creature has a set of
//! genes. Over millions of years they change a little at random, and whatever suits the climate,
//! the gravity, the light, and the others who live there, stays. Now and then a species dies out,
//! and a relative takes its place.
//!
//! It all follows from the planet and its age, so the same age always has the same life.

use glam::Vec3;

use crate::{
    climate::Biome,
    cosmos::Dice,
    mats::{self, Strain},
    mobs::Kind,
    planet::Planet,
    save::Reader,
    world::next_random,
};

pub const GENES: usize = 22;

/// What each gene is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gene {
    Size,
    Legs,
    Pairs,
    Neck,
    Tail,
    Head,
    Snout,
    Ears,
    Horns,
    Fur,
    Armor,
    Plumes,
    Hue,
    Color,
    Light,
    Pattern,
    Speed,
    Eyes,
    Fins,
    Bite,
    Bulk,
    Glow,
}

/// How a creature gets about. It follows from the genes, so it evolves along with them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gait {
    Walk,
    /// Gallops off when it's frightened, or just for fun.
    Run,
    Hop,
    /// Goes straight up walls.
    Climb,
    /// Walks most of the time, but has wings that carry it.
    Wing,
    Flutter,
    /// Circles high up on wide wings.
    Soar,
    Swim,
    /// Jumps out of the water.
    Leap,
}

impl Gait {
    pub const ALL: [Gait; 9] = [
        Gait::Walk,
        Gait::Run,
        Gait::Hop,
        Gait::Climb,
        Gait::Wing,
        Gait::Flutter,
        Gait::Soar,
        Gait::Swim,
        Gait::Leap,
    ];

    /// What it does, and what to call someone who does it.
    pub fn verb(self) -> &'static str {
        ["WALKS", "RUNS", "HOPS", "CLIMBS", "FLIES", "FLUTTERS", "SOARS", "SWIMS", "LEAPS"][self as usize]
    }

    pub fn name(self) -> &'static str {
        ["walker", "runner", "hopper", "climber", "winged", "flutterer", "soarer", "paddler", "leaper"][self as usize]
    }

    pub fn has_wings(self) -> bool {
        matches!(self, Gait::Wing | Gait::Flutter | Gait::Soar)
    }
}

/// From 0 to 1 between two values, the first of which may be the larger one.
fn ramp(value: f32, from: f32, to: f32) -> f32 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

/// How good a body on legs is at running, hopping, climbing and flying, from 0 to 1.
fn talents(kind: Kind, traits: &Traits) -> [f32; 4] {
    let get = |gene: Gene| traits[gene as usize];
    if !kind.has_evolved() || matches!(kind, Kind::Flier | Kind::Swimmer) {
        return [0.0; 4];
    }
    let pairs = (get(Gene::Pairs) * 3.99) as usize;
    let run = ramp(get(Gene::Speed), 0.25, 0.55).min(ramp(get(Gene::Legs), 0.3, 0.55)) * [0.8, 1.0, 0.7, 0.3][pairs];
    // Only small ones hop on four legs.
    let on_four = if kind == Kind::Critter { 0.85 } else { 0.0 };
    let hop = ramp(get(Gene::Legs), 0.3, 0.55).min(ramp(get(Gene::Size), 0.85, 0.55)) * [1.0, on_four, 0.0, 0.0][pairs];
    let climb = ramp(get(Gene::Bulk), 0.8, 0.5) * [0.0, 0.3, 0.9, 1.0][pairs];
    // Whatever flies has to be light, with plenty of wing.
    let light = ramp(get(Gene::Size), 0.8, 0.55).min(ramp(get(Gene::Bulk), 0.8, 0.55)).min(ramp(get(Gene::Armor), 0.65, 0.4));
    // Wings are no use in a cave.
    let wing = if kind == Kind::Lurker { 0.0 } else { ramp(get(Gene::Plumes), 0.35, 0.65).min(light) };
    [run, hop, climb, wing]
}

/// Life starts to spread over the land at this time, compared to the present, in millions of
/// years. That's how long a step takes as well.
const BEGINS: f64 = -500.0;
const STEP: f64 = 4.0;
const PLANT_STEP: f64 = 10.0;
/// Offspring that differ a bit, for every species in every step.
const OFFSPRING: usize = 6;
/// Chance in a step that a species dies out by itself, and that most of them do at once.
const DIES_OUT: f32 = 0.01;
const DISASTER: f32 = 0.012;

type Traits = [f32; GENES];

/// The genes of one creature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Genes(pub [u8; GENES]);

impl Genes {
    /// For the animals from before there was any evolution.
    pub const PLAIN: Genes = Genes([90; GENES]);

    fn new(traits: &Traits) -> Self {
        Self(traits.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8))
    }

    fn traits(self) -> Traits {
        self.0.map(|value| value as f32 / 255.0)
    }

    /// From 0 to 1.
    pub fn get(self, gene: Gene) -> f32 {
        self.0[gene as usize] as f32 / 255.0
    }

    /// How many pairs of legs it has.
    pub fn pairs(self) -> usize {
        1 + (self.get(Gene::Pairs) * 3.99) as usize
    }

    pub fn gait(self, kind: Kind) -> Gait {
        match kind {
            Kind::Fish => return Gait::Swim,
            Kind::Bee => return Gait::Flutter,
            Kind::Swimmer => return if self.get(Gene::Speed) > 0.42 { Gait::Leap } else { Gait::Swim },
            Kind::Flier => return if self.get(Gene::Plumes) > 0.58 { Gait::Soar } else { Gait::Flutter },
            _ => {}
        }
        let talents = talents(kind, &self.traits());
        let gaits = [Gait::Run, Gait::Hop, Gait::Climb, Gait::Wing].into_iter().zip(talents);
        let best = gaits.max_by(|a, b| a.1.total_cmp(&b.1));
        best.filter(|(_, talent)| *talent > 0.55).map_or(Gait::Walk, |(gait, _)| gait)
    }

    /// Every gene comes from one parent or the other, and some change on the way.
    pub fn child(self, other: Self, random: &mut u32) -> Self {
        Self(std::array::from_fn(|i| {
            let gene = if next_random(random) < 0.5 { self.0[i] } else { other.0[i] };
            if next_random(random) > 0.4 {
                return gene;
            }
            let change = ((next_random(random) - 0.5) * 34.0) as i32;
            if i == Gene::Hue as usize { (gene as i32 + change).rem_euclid(256) as u8 } else { (gene as i32 + change).clamp(0, 255) as u8 }
        }))
    }

    pub fn read(reader: &mut Reader) -> Option<Self> {
        reader.take().map(Self)
    }

    /// How different two of them are.
    fn distance(self, other: Self) -> i32 {
        self.0.iter().zip(other.0).map(|(&a, b)| (a as i32 - b as i32).pow(2)).sum()
    }

    /// What anyone would notice first.
    pub fn looks(self, kind: Kind) -> &'static str {
        let get = |gene| self.get(gene);
        let has_legs = !matches!(kind, Kind::Swimmer | Kind::Flier);
        let legs = |pairs: usize, score: f32| if has_legs && self.pairs() == pairs { score } else { 0.0 };
        let on_land = |score: f32| if kind == Kind::Swimmer { 0.0 } else { score };
        let choices = [
            ("WOOLLY", on_land(get(Gene::Fur) - 0.5)),
            ("ARMORED", get(Gene::Armor) - 0.45),
            ("HORNED", on_land(get(Gene::Horns) - 0.45)),
            ("LONG NECKED", on_land(get(Gene::Neck) - 0.5)),
            ("LONG LEGGED", on_land(get(Gene::Legs) - 0.62)),
            ("LONG TAILED", get(Gene::Tail) - 0.62),
            ("BIG EARED", on_land(get(Gene::Ears) - 0.68)),
            ("GLOWING", get(Gene::Glow) - 0.4),
            ("STRIPED", if get(Gene::Pattern) > 0.7 { 0.2 } else { 0.0 }),
            ("SPOTTED", if (0.4..0.7).contains(&get(Gene::Pattern)) { 0.12 } else { 0.0 }),
            ("FEATHERED", if has_legs { get(Gene::Plumes) - 0.5 } else { 0.0 }),
            ("TWO LEGGED", legs(1, 0.32)),
            ("SIX LEGGED", legs(3, 0.32)),
            ("EIGHT LEGGED", legs(4, 0.4)),
            ("GIANT", get(Gene::Size) - 0.72),
        ];
        let best = choices.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
        best.filter(|(_, score)| *score > 0.0).map_or("COMMON", |(name, _)| name)
    }
}

/// Where creatures live, by the climate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Cold,
    Mild,
    Hot,
    Dry,
}

impl Zone {
    pub const ALL: [Zone; 4] = [Zone::Cold, Zone::Mild, Zone::Hot, Zone::Dry];

    /// `humidity` is how damp it is, where around 1 is damp and below half is dry.
    pub fn new(temperature: f32, humidity: f32) -> Self {
        match temperature {
            t if t < 5.0 => Zone::Cold,
            _ if humidity < 0.42 => Zone::Dry,
            t if t < 19.0 => Zone::Mild,
            _ => Zone::Hot,
        }
    }

    pub fn name(self) -> &'static str {
        ["COLD", "MILD", "HOT", "DRY"][self as usize]
    }
}

/// What it takes to survive somewhere.
#[derive(Clone, Copy)]
struct Setting {
    temperature: f32,
    /// How much there is to hide behind, and how tall the trees are, from 0 to 1.
    cover: f32,
    canopy: f32,
    /// Hue, strength and lightness of the ground.
    ground: [f32; 3],
    gravity: f32,
    air: f32,
    light: f32,
    /// What hunters and those they hunt are capable of there.
    hunter_speed: f32,
    hunter_bite: f32,
    prey_speed: f32,
    prey_armor: f32,
}

/// A species as it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct Species {
    pub kind: Kind,
    pub zone: Zone,
    pub genes: Genes,
    pub name: String,
    /// The one it came from, and how long ago that was, in millions of years.
    pub parent: Option<String>,
    pub age: f64,
}

struct Lineage {
    kind: Kind,
    zone: Zone,
    traits: Traits,
    /// What they like to see in each other, which has nothing to do with being any use.
    taste: Traits,
    name: String,
    parent: Option<String>,
    born: f64,
}

/// Everything that lives on a planet at some age.
#[derive(Default)]
pub struct Life {
    pub species: Vec<Species>,
    /// The simplest life of all, in the order of `Zone`.
    pub mats: Vec<Strain>,
    settings: Vec<Setting>,
}

/// Hue, strength and lightness of a colour, all from 0 to 1.
fn hsl(color: Vec3) -> [f32; 3] {
    let (most, least) = (color.max_element(), color.min_element());
    let (light, spread) = ((most + least) / 2.0, most - least);
    if spread < 0.001 {
        return [0.0, 0.0, light];
    }
    let hue = match most {
        most if most == color.x => ((color.y - color.z) / spread).rem_euclid(6.0),
        most if most == color.y => (color.z - color.x) / spread + 2.0,
        _ => (color.x - color.y) / spread + 4.0,
    };
    [hue / 6.0, spread / (1.0 - (2.0 * light - 1.0).abs()).max(0.01), light]
}

fn hue_apart(a: f32, b: f32) -> f32 {
    (a - b + 0.5).rem_euclid(1.0) - 0.5
}

/// How well something would do somewhere. Only comparisons mean anything.
fn fitness(kind: Kind, traits: &Traits, taste: Option<&Traits>, setting: &Setting) -> f32 {
    use Gene::*;
    let get = |gene: Gene| traits[gene as usize];
    let mut score = 0.0;
    let mut near = |value: f32, target: f32, weight: f32| score -= weight * (value - target.clamp(0.0, 1.0)).powi(2);
    let (swims, flies, hunts) = (kind == Kind::Swimmer, kind == Kind::Flier, kind.is_monster());
    let extra = setting.gravity - 1.0;
    let t = setting.temperature;

    // Fur, feathers and bulk keep heat in, and large ears get rid of it.
    let need = ((20.0 - t) / 38.0).clamp(0.0, 1.0);
    if swims {
        near(get(Fur), 0.0, 1.0);
        near(get(Ears), 0.0, 1.0);
    } else {
        let coat = 0.75 * get(Fur) + if flies { 0.4 } else { 0.35 } * get(Plumes) + 0.2 * get(Size);
        near(coat, 0.1 + need, 3.0);
        near(get(Ears), (t - 2.0) / 32.0, 0.8);
    }
    let base = match kind {
        Kind::Beast => 0.58,
        Kind::Stalker => 0.5,
        Kind::Spitter => 0.4,
        Kind::Lurker => 0.4,
        Kind::Swimmer => 0.3,
        _ => 0.2,
    };
    // Whatever is heavy gets crushed where gravity is strong.
    near(get(Size), base + 0.2 * need - 0.35 * extra, 2.5);
    near(get(Bulk), 0.35 + 0.35 * need + 0.25 * extra, 0.8);
    near(get(Legs), 0.3 + 0.35 * (1.0 - setting.cover) + 0.25 * get(Speed) - 0.4 * extra, 1.0);
    near(get(Pairs), 0.36 + 0.45 * extra + if kind == Kind::Lurker { 0.35 } else { 0.0 }, 0.8);
    // Leaves that nobody else reaches are worth a long neck.
    let reach = if kind == Kind::Beast { 0.75 * setting.canopy * (1.1 - setting.cover) } else { 0.12 };
    near(get(Neck), reach, 0.6);
    near(get(Tail), 0.2 + 0.4 * get(Speed), 0.5);
    near(get(Head), 0.3 + 0.35 * get(Bite), 0.6);
    near(get(Snout), 0.35 + if setting.cover < 0.3 { 0.2 } else { 0.0 }, 0.3);
    near(get(Fins), if swims { 0.55 } else { 0.05 }, 1.0);
    if flies {
        // Thin air and strong gravity take bigger wings.
        near(get(Plumes), 0.6 + 0.3 * extra + 0.3 * (1.0 - setting.air), 3.0);
        near(get(Armor), 0.0, 1.5);
    }
    // Caves are dark, and so is a planet around a dim star.
    let light = if kind == Kind::Lurker { 0.05 } else { setting.light };
    near(get(Eyes), 0.85 - 0.6 * light, 0.7);
    near(get(Glow), if light < 0.2 { 0.75 } else if hunts || swims { 0.25 } else { 0.0 }, 0.9);

    // Either faster than the hunters or too tough for them. Nobody can have everything.
    let gain = |edge: f32| 0.6 * (edge * 5.0).tanh();
    let effort = if hunts {
        near(get(Horns), 0.15, 0.4);
        get(Speed) + get(Bite) + 0.5 * get(Armor)
    } else {
        near(get(Bite), 0.08, 1.5);
        get(Speed) + get(Armor) + 0.35 * get(Horns)
    };
    let edge = if hunts {
        (get(Speed) - setting.prey_speed - 0.05).min(get(Bite) - setting.prey_armor - 0.1)
    } else {
        (get(Speed) - setting.hunter_speed).max(get(Armor) - setting.hunter_bite)
    };
    near((effort - 1.0).max(0.0), 0.0, 3.0);

    // Hard to see, against the ground. Hunters come at night.
    let [hue, strength, lightness] = setting.ground;
    let hides = if flies { 0.25 } else if hunts { 0.9 } else { 1.0 };
    let lightness = if hunts { lightness * 0.45 } else { lightness };
    near(hue_apart(get(Hue), hue).abs(), 0.0, 3.0 * hides * strength.max(0.2));
    near(get(Color), strength, 0.9 * hides);
    near(get(Light), lightness, 1.6 * hides);
    near(get(Pattern), 0.25 + 0.5 * setting.cover, 0.35 * hides);

    // Open land is good for running and trees are good for climbing. Hopping is easiest where
    // little pulls you down, and flying where there's also plenty of air.
    let float = (1.0 / setting.gravity.max(0.5)).min(1.4);
    let worth = [1.0 - 0.75 * setting.cover, 0.68 * float, 0.35 + 0.5 * setting.cover, 0.7 * float * setting.air];
    let moves = talents(kind, traits).into_iter().zip(worth).map(|(talent, worth)| talent * worth);
    // Just walking isn't bad either, so it has to be worth the trouble.
    score += 0.35 * (moves.fold(0.0, f32::max) - 0.5).max(0.0);

    if let Some(taste) = taste {
        for (i, (&value, &wish)) in traits.iter().zip(taste).enumerate() {
            let shows = matches!(i, 2 | 3 | 4 | 6 | 8 | 11 | 12 | 15);
            let apart = if i == Hue as usize { hue_apart(value, wish) } else { value - wish };
            score -= if shows { 0.75 } else { 0.18 } * apart * apart;
        }
    }
    score + gain(edge)
}

/// Every way of life there is, and where.
fn niches() -> impl Iterator<Item = (Kind, Zone)> {
    let land = [Kind::Beast, Kind::Critter, Kind::Flier, Kind::Stalker, Kind::Spitter];
    let land = land.into_iter().flat_map(|kind| Zone::ALL.map(|zone| (kind, zone)));
    land.chain([(Kind::Swimmer, Zone::Cold), (Kind::Swimmer, Zone::Hot), (Kind::Lurker, Zone::Mild)])
}

fn settings(planet: Planet, since: f64, lineages: &[Lineage]) -> Vec<Setting> {
    let nature = planet.nature();
    let leaves = hsl(nature.leaves);
    let is_home = nature.address.is_home();
    Zone::ALL
        .map(|zone| {
            let (usual, cover, canopy, ground) = match zone {
                Zone::Cold => (-6.0, 0.35, 0.5, [0.58, 0.12, 0.84]),
                Zone::Mild => (12.0, 0.55, 0.45, if is_home { [0.1, 0.4, 0.42] } else { [leaves[0], leaves[1] * 0.7, 0.42] }),
                Zone::Hot => (26.0, 0.85, 0.8, if is_home { [0.2, 0.45, 0.33] } else { [leaves[0], leaves[1], 0.33] }),
                Zone::Dry => (24.0, 0.1, 0.55, [0.09, 0.45, 0.62]),
            };
            let mean = |gene: Gene, hunts: bool, usual: f32| {
                let all = lineages.iter().filter(|other| {
                    other.zone == zone
                        && other.kind.is_monster() == hunts
                        && !matches!(other.kind, Kind::Flier | Kind::Swimmer | Kind::Lurker)
                });
                let (sum, count) = all.fold((0.0, 0.0), |(sum, count), other| (sum + other.traits[gene as usize], count + 1.0));
                if count > 0.0 { sum / count } else { usual }
            };
            Setting {
                // It never gets as extreme as the averages of a whole planet.
                temperature: usual + planet.warming_at(since).clamp(-40.0, 40.0),
                cover,
                canopy: canopy / nature.gravity.max(0.6),
                ground,
                gravity: nature.gravity,
                air: nature.air.min(1.0),
                light: nature.brightness.min(1.0),
                hunter_speed: mean(Gene::Speed, true, 0.3),
                hunter_bite: mean(Gene::Bite, true, 0.3),
                prey_speed: mean(Gene::Speed, false, 0.3),
                prey_armor: mean(Gene::Armor, false, 0.2),
            }
        })
        .to_vec()
}

impl Life {
    /// Lets everything evolve from the first animals up to the planet's age.
    pub fn new(seed: u32, planet: Planet) -> Self {
        if !planet.has_life() {
            return Self::default();
        }
        let mut dice = Dice::new(seed.wrapping_add(0xE701), planet.round() as i32, 0);
        let first: Traits = std::array::from_fn(|_| dice.between(0.2, 0.5));
        let mut lineages: Vec<Lineage> = niches()
            .map(|(kind, zone)| Lineage {
                kind,
                zone,
                traits: first.map(|value| (value + dice.between(-0.12, 0.12)).clamp(0.0, 1.0)),
                taste: std::array::from_fn(|_| dice.roll()),
                name: dice.name(2),
                parent: None,
                born: BEGINS,
            })
            .collect();

        let steps = ((planet.since() - BEGINS) / STEP).max(0.0) as u32;
        for step in 0..=steps {
            let since = BEGINS + step as f64 * STEP;
            let settings = settings(planet, since, &lineages);
            for lineage in &mut lineages {
                let setting = &settings[lineage.zone as usize];
                for wish in &mut lineage.taste {
                    *wish = (*wish + dice.between(-0.05, 0.05)).clamp(0.0, 1.0);
                }
                let mut best = fitness(lineage.kind, &lineage.traits, Some(&lineage.taste), setting);
                let parent = lineage.traits;
                for _ in 0..OFFSPRING {
                    let mut child = parent;
                    for (i, value) in child.iter_mut().enumerate() {
                        if dice.roll() < 0.3 {
                            let changed = *value + dice.between(-0.13, 0.13);
                            *value = if i == Gene::Hue as usize { changed.rem_euclid(1.0) } else { changed.clamp(0.0, 1.0) };
                        }
                    }
                    let score = fitness(lineage.kind, &child, Some(&lineage.taste), setting);
                    if score > best {
                        (best, lineage.traits) = (score, child);
                    }
                }
            }

            // Whoever is left takes over the places of those that die out.
            let is_disaster = dice.roll() < DISASTER;
            let survives: Vec<bool> =
                lineages.iter().map(|_| dice.roll() > if is_disaster { 0.6 } else { DIES_OUT }).collect();
            for i in 0..lineages.len() {
                if survives[i] {
                    continue;
                }
                let (kind, zone) = (lineages[i].kind, lineages[i].zone);
                let fit = |other: &Lineage| {
                    let related = if other.kind == kind { 0.6 } else { 0.0 };
                    related + fitness(kind, &other.traits, None, &settings[zone as usize])
                };
                let heirs = lineages.iter().zip(&survives).filter(|(_, survives)| **survives).map(|(other, _)| other);
                let Some(heir) = heirs.max_by(|a, b| fit(a).total_cmp(&fit(b))) else {
                    continue;
                };
                let (traits, parent) = (heir.traits, Some(heir.name.clone()));
                let mut taste = heir.taste;
                for wish in &mut taste {
                    *wish = (*wish + dice.between(-0.4, 0.4)).clamp(0.0, 1.0);
                }
                lineages[i] = Lineage { kind, zone, traits, taste, name: dice.name(2), parent, born: since };
            }
        }

        let settings = settings(planet, planet.since(), &lineages);
        let species = lineages.into_iter().map(|lineage| Species {
            kind: lineage.kind,
            zone: lineage.zone,
            genes: Genes::new(&lineage.traits),
            name: lineage.name,
            parent: lineage.parent,
            age: planet.since() - lineage.born,
        });
        let temperatures = Zone::ALL.map(|zone| settings[zone as usize].temperature);
        let mats = mats::evolve(seed, planet.round(), planet.since() - BEGINS, temperatures);
        Self { species: species.collect(), mats, settings }
    }

    /// The species that lives in some way, in some climate.
    pub fn find(&self, kind: Kind, zone: Zone) -> Option<&Species> {
        let zone = match (kind, zone) {
            (Kind::Lurker, _) => Zone::Mild,
            (Kind::Swimmer, Zone::Cold | Zone::Mild) => Zone::Cold,
            (Kind::Swimmer, _) => Zone::Hot,
            _ => zone,
        };
        self.species.iter().find(|species| species.kind == kind && species.zone == zone)
    }

    /// A species that gets about in some way, from the same climate if there is one.
    pub fn mover(&self, gait: Gait, zone: Zone, with_monsters: bool) -> Option<&Species> {
        let fits = |species: &&Species| {
            species.genes.gait(species.kind) == gait && (with_monsters || !species.kind.is_monster())
        };
        self.species.iter().filter(fits).min_by_key(|species| (species.kind.is_monster(), species.zone != zone))
    }

    /// The species that some genes are closest to.
    pub fn species_of(&self, kind: Kind, genes: Genes) -> Option<&Species> {
        self.species.iter().filter(|species| species.kind == kind).min_by_key(|species| species.genes.distance(genes))
    }

    /// How well one animal does in a climate.
    pub fn suits(&self, kind: Kind, genes: Genes, zone: Zone) -> f32 {
        let setting = self.settings.get(zone as usize);
        setting.map_or(0.0, |setting| fitness(kind, &genes.traits(), None, setting))
    }
}

/// How the crown of a tree grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crown {
    /// Narrow at the top, so that snow slides off.
    Cone,
    Round,
    /// Flat and wide, high up.
    Umbrella,
    /// Layers with gaps between them.
    Tiers,
    /// With branches that hang down.
    Weeping,
}

/// What grows in one kind of place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plant {
    pub crown: Crown,
    /// Usual height of the trunk, how far the crown reaches, and how far down that goes, as a
    /// share of the height.
    pub height: f32,
    pub spread: f32,
    pub depth: f32,
    /// How many there are, compared to usual.
    pub density: f32,
    pub has_needles: bool,
    /// Holds water instead of having leaves.
    pub is_succulent: bool,
}

/// The plants of every biome, in the order of `Biome`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flora([Plant; 7]);

/// Height, spread, depth of the crown, its shape, and density.
type Habit = [f32; 5];

fn grows(biome: Biome, habit: &Habit, taste: &Habit, planet: Planet, warming: f32) -> f32 {
    let nature = planet.nature();
    let [height, spread, depth, crown, density] = *habit;
    // What light, rain and frost ask for.
    let (tall, wide, deep, shape) = match biome {
        Biome::Tundra => (0.03, 0.15, 0.9, 0.35),
        Biome::Taiga => (0.45, 0.3, 0.85, 0.1),
        Biome::Grassland => (0.28, 0.6, 0.5, 0.4),
        Biome::Forest => (0.42, 0.45, 0.55, 0.4),
        Biome::Desert => (0.2, 0.2, 0.5, 0.5),
        Biome::Savanna => (0.32, 0.9, 0.2, 0.6),
        Biome::Rainforest => (0.75, 0.55, 0.3, 0.5),
    };
    let warm = (warming / 60.0).clamp(-0.2, 0.2);
    let tall = (tall / nature.gravity.max(0.55) + 0.3 * warm).clamp(0.02, 1.0);
    // Where light is scarce, wide crowns catch more of it.
    let wide = (wide + 0.35 * (1.0 - nature.brightness).max(0.0)).clamp(0.0, 1.0);
    let strict = if biome == Biome::Taiga { 3.0 } else { 0.5 };
    let near = |value: f32, target: f32, weight: f32| -weight * (value - target).powi(2);
    let own: f32 = habit.iter().zip(taste).map(|(a, b)| near(*a, *b, 0.6)).sum();
    near(height, tall, 5.0) + near(spread, wide, 1.6) + near(depth, deep, 1.0) + near(crown, shape, strict) + near(density, 0.5, 1.0) + own
}

impl Flora {
    pub fn new(seed: u32, planet: Planet) -> Self {
        const BIOMES: [Biome; 7] = [
            Biome::Tundra,
            Biome::Taiga,
            Biome::Grassland,
            Biome::Forest,
            Biome::Desert,
            Biome::Savanna,
            Biome::Rainforest,
        ];
        let mut dice = Dice::new(seed.wrapping_add(0x71EE), planet.round() as i32, 1);
        let steps = ((planet.since().min(1300.0) - BEGINS) / PLANT_STEP).max(0.0) as u32;
        Self(BIOMES.map(|biome| {
            let mut habit: Habit = std::array::from_fn(|_| dice.between(0.2, 0.6));
            let mut taste: Habit = std::array::from_fn(|_| dice.roll());
            for step in 0..=steps {
                let warming = planet.warming_at(BEGINS + step as f64 * PLANT_STEP);
                for wish in &mut taste {
                    *wish = (*wish + dice.between(-0.09, 0.09)).clamp(0.0, 1.0);
                }
                let mut best = grows(biome, &habit, &taste, planet, warming);
                for _ in 0..4 {
                    let child = habit.map(|value| (value + dice.between(-0.12, 0.12)).clamp(0.0, 1.0));
                    let score = grows(biome, &child, &taste, planet, warming);
                    if score > best {
                        (best, habit) = (score, child);
                    }
                }
            }
            let [height, spread, depth, crown, density] = habit;
            Plant {
                crown: match crown {
                    crown if crown < 0.26 => Crown::Cone,
                    crown if crown < 0.48 => Crown::Round,
                    crown if crown < 0.66 => Crown::Umbrella,
                    crown if crown < 0.82 => Crown::Tiers,
                    _ => Crown::Weeping,
                },
                height: 1.0 + 15.0 * height,
                spread: 1.2 + 2.8 * spread,
                depth: 0.2 + 0.75 * depth,
                density: 0.7 + 0.6 * density,
                has_needles: matches!(biome, Biome::Tundra | Biome::Taiga),
                is_succulent: biome == Biome::Desert,
            }
        }))
    }

    pub fn plant(&self, biome: Biome) -> Plant {
        self.0[biome as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cosmos;

    #[test]
    fn life_evolves_and_fits_its_climate() {
        let clock = std::time::Instant::now();
        let now = Life::new(crate::SEED, Planet::new(0.0));
        println!("it took {:?}", clock.elapsed());
        for species in &now.species {
            println!(
                "{:?} in the {} - {} {} - from {:?}, {:.0} million years old, {} pairs of legs",
                species.kind, species.zone.name(), species.genes.looks(species.kind), species.name, species.parent, species.age, species.genes.pairs(),
            );
        }
        assert_eq!(now.species.len(), niches().count());
        assert_eq!(Life::new(crate::SEED, Planet::new(0.0)).species, now.species);

        // Over many worlds, the cold makes for thicker coats and the heat for larger ears.
        let mean = |zone, gene| {
            let all = (0..30).map(|i| {
                let life = Life::new(i * 77 + 5, Planet::new(0.0));
                life.find(Kind::Beast, zone).unwrap().genes.get(gene)
            });
            all.sum::<f32>() / 30.0
        };
        let (cold, hot) = (mean(Zone::Cold, Gene::Fur), mean(Zone::Hot, Gene::Fur));
        let ears = (mean(Zone::Cold, Gene::Ears), mean(Zone::Hot, Gene::Ears));
        println!("fur {cold} in the cold and {hot} in the heat, ears {ears:?}");
        assert!(cold > hot + 0.25 && ears.1 > ears.0 + 0.25);

        // It takes a while until nothing is as it was, and old species die out.
        let soon = Life::new(crate::SEED, Planet::new(20.0));
        let later = Life::new(crate::SEED, Planet::new(300.0));
        let apart = |other: &Life| {
            now.species.iter().zip(&other.species).map(|(a, b)| a.genes.distance(b.genes) as f64).sum::<f64>()
        };
        println!("{} apart after 20 million years, and {} after 300", apart(&soon), apart(&later));
        assert!(apart(&later) > 1.5 * apart(&soon) && apart(&soon) > 0.0);
        let same = now.species.iter().zip(&later.species).filter(|(a, b)| a.name == b.name).count();
        println!("{same} of {} species are still around", now.species.len());
        assert!(same < now.species.len());
        assert!(Life::new(crate::SEED, Planet::new(2000.0)).species.is_empty(), "nothing lives there any more");
    }

    #[test]
    fn they_find_every_way_to_get_about() {
        let mut counts = std::collections::HashMap::new();
        for i in 0..40 {
            for species in Life::new(i * 91 + 3, Planet::new(0.0)).species {
                *counts.entry((format!("{:?}", species.genes.gait(species.kind)), format!("{:?}", species.zone))).or_insert(0) += 1;
            }
        }
        let count = |gait: Gait, zone: &str| *counts.get(&(format!("{gait:?}"), zone.to_string())).unwrap_or(&0);
        for gait in Gait::ALL {
            let all = Zone::ALL.map(|zone| count(gait, &format!("{zone:?}")));
            println!("{gait:?} in the cold, mild, hot and dry: {all:?}");
            assert!(all.iter().sum::<i32>() >= 5, "hardly anything is a {}", gait.name());
        }
        assert!(count(Gait::Run, "Dry") > count(Gait::Run, "Hot"), "open land makes runners");
        for (name, age) in [("now", 0.0), ("in 100", 100.0), ("in 250", 250.0)] {
            let species = Life::new(crate::SEED, Planet::new(age)).species;
            println!("home {name}: {:?}", species.iter().map(|one| (one.kind, one.zone, one.genes.gait(one.kind))).collect::<Vec<_>>());
        }
    }

    #[test]
    fn heavy_planets_keep_life_small() {
        let mut sizes = [(0.0, 0), (0.0, 0)];
        for planet in (0..cosmos::GALAXIES).flat_map(|galaxy| cosmos::living(crate::SEED, cosmos::Address { galaxy, star: 0, orbit: 0 })) {
            let group = match planet.gravity {
                g if g < 0.75 => 0,
                g if g > 1.25 => 1,
                _ => continue,
            };
            let life = Life::new(planet.seed, Planet::of(crate::SEED, planet.address, 0.0));
            for species in life.species.iter().filter(|species| species.kind == Kind::Beast) {
                sizes[group].0 += species.genes.get(Gene::Size);
                sizes[group].1 += 1;
            }
        }
        let [light, heavy] = sizes.map(|(sum, count)| sum / count as f32);
        println!("size {light} with little gravity, and {heavy} with a lot, {sizes:?}");
        assert!(light > heavy + 0.1);
    }

    #[test]
    fn children_take_after_their_parents() {
        let life = Life::new(crate::SEED, Planet::new(0.0));
        let (a, b) = (life.species[0].genes, life.species[1].genes);
        let mut random = 7;
        let mut herd = vec![a; 8];
        for _ in 0..50 {
            let child = herd[0].child(herd[1], &mut random);
            assert!(child.distance(a) < 22 * 90 * 90);
            herd.remove(0);
            herd.push(child);
        }
        assert_ne!(herd[7], a);
        assert_eq!(life.species_of(life.species[0].kind, a).unwrap().name, life.species[0].name);
        assert_ne!(a, b);
    }

    #[test]
    fn plants_differ_between_planets() {
        let home = Flora::new(crate::SEED, Planet::new(0.0));
        println!("{home:#?}");
        assert!(home.plant(Biome::Rainforest).height > home.plant(Biome::Tundra).height + 4.0);
        assert_eq!(home.plant(Biome::Taiga).crown, Crown::Cone);
        let crowns: std::collections::HashSet<String> = (0..40)
            .map(|i| format!("{:?}", Flora::new(i, Planet::new(0.0)).plant(Biome::Forest).crown))
            .collect();
        println!("crowns in forests: {crowns:?}");
        assert!(crowns.len() >= 3);
    }
}
