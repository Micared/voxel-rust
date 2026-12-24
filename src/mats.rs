//! Living mats: the simplest life there is, creeping over damp ground. Every cell lives, dies or
//! is born by how many neighbours it has, as in Conway's Game of Life. Here, those numbers are in
//! the cell's own genes. They're passed on, and now and then they change, so whatever copes best
//! with the climate, the food in the soil, and hungry animals, takes over.
//!
//! The land itself never changes. Mats only lie on top of it.

use std::collections::HashMap;

use glam::{IVec2, IVec3, Vec2, Vec3};

use crate::{
    App,
    chunk::{Block, SIZE},
    cosmos::Dice,
    evolution::Zone,
    mesh::MeshData,
    save::{Reader, put_u32},
    world::{World, next_random},
};

/// Cells along a block, blocks along a bed, and cells along a bed.
const FINE: i32 = 4;
const BED: i32 = 16;
const SIDE: i32 = BED * FINE;
/// Where there's nothing to grow on.
const NOWHERE: i16 = i16::MIN;
/// How far above and below its level a bed looks for ground, in blocks.
const CLIMBS: i32 = 8;
/// How far away beds are awake, seen, and told about, in blocks.
const AWAKE_WITHIN: f32 = 72.0;
const SEEN_WITHIN: f32 = 52.0;
/// Mats closer than this are thick enough to see their sides.
const THICK_WITHIN: f32 = 13.0;
/// Most beds that grow by themselves, that are awake, and that are remembered.
const MOST_SETTLED: usize = 9;
const MOST_AWAKE: usize = 16;
const MOST_KEPT: usize = 60;
/// Most pieces drawn at once.
const MOST_DRAWN: usize = 9000;
/// Generations per second, usually and at most.
const PACE: f32 = 2.5;
const FASTEST: f32 = 10.0;
/// Seconds between looks for a place where a new bed could begin.
const SETTLE_INTERVAL: f32 = 1.5;
/// Generations between fresh looks at the ground, and those that an empty bed lasts.
const LOOK_EVERY: u32 = 64;
const FORGET_AFTER: u16 = 500;
/// With fewer living cells than this, a bed is about to come to rest.
const QUIET: usize = 170;
/// Seconds after which a guest gives up on a bed that the host no longer mentions.
const STALE: f32 = 25.0;
/// Chance that a newborn cell isn't quite like its parent, and that it's a mix of two of them.
const DRIFT: f32 = 0.004;
const MIXES: f32 = 0.05;
/// Food that it takes to be born and, for each generation, to live.
const BIRTH_COST: u8 = 4;
const UPKEEP: u8 = 2;
/// Most kinds of cell in one bed.
const MOST_STRAINS: usize = 200;
/// How likely an animal is to take a cell below its mouth in a second, and how far it reaches.
const APPETITE: f32 = 2.5;
const BITE: f32 = 0.55;

const NEIGHBORS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
/// Conway's own numbers: born with 3 neighbours, and alive with 2 or 3.
const CONWAY: (u16, u16) = (1 << 3, 1 << 2 | 1 << 3);
/// Numbers of neighbours that can matter at all. With fewer, mats would grow out of nothing.
const BIRTHS: std::ops::RangeInclusive<u32> = 3..=8;
const STAYS: std::ops::RangeInclusive<u32> = 1..=8;
const GLIDER: [(i32, i32); 5] = [(1, 0), (2, 1), (0, 2), (1, 2), (2, 2)];

/// The genes of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strain {
    /// A bit for every number of neighbours that a cell is born with, or stays alive with.
    born: u16,
    keep: u16,
    hue: u8,
    /// The temperature and the damp that suit it best.
    warmth: u8,
    thirst: u8,
    /// Animals leave bitter ones alone, but it costs food to be bitter.
    bitter: u8,
    glow: u8,
}

impl Strain {
    fn conway(temperature: f32, damp: f32) -> Self {
        let plain = Self { born: CONWAY.0, keep: CONWAY.1, hue: 90, warmth: 0, thirst: 0, bitter: 40, glow: 60 };
        plain.suited(temperature, damp)
    }

    /// The same, at home in some climate.
    fn suited(self, temperature: f32, damp: f32) -> Self {
        let warmth = ((temperature + 20.0) / 70.0 * 255.0).clamp(0.0, 255.0) as u8;
        Self { warmth, thirst: (damp.clamp(0.0, 1.0) * 255.0) as u8, ..self }
    }

    /// The temperature it likes, in degrees.
    fn likes(self) -> f32 {
        self.warmth as f32 / 255.0 * 70.0 - 20.0
    }

    /// How well it does somewhere, from 0 to 1.
    fn fit(self, temperature: f32, damp: f32) -> f32 {
        let (heat, dry) = ((self.likes() - temperature) / 16.0, (self.thirst as f32 / 255.0 - damp) / 0.45);
        (1.15 - heat * heat - dry * dry).clamp(0.0, 1.0)
    }

    fn upkeep(self) -> u8 {
        UPKEEP + self.bitter / 100
    }

    /// Swaps one of the numbers that its life depends on.
    fn with_new_rule(self, random: &mut u32) -> Self {
        let mut pick = |range: std::ops::RangeInclusive<u32>| {
            let (first, count) = (*range.start(), range.end() - range.start() + 1);
            1u16 << (first + ((next_random(random) * count as f32) as u32).min(count - 1))
        };
        let (birth, stay) = (pick(BIRTHS), pick(STAYS));
        let changed = if next_random(random) < 0.5 {
            Self { born: self.born ^ birth, ..self }
        } else {
            Self { keep: self.keep ^ stay, ..self }
        };
        if changed.born == 0 || changed.keep == 0 { self } else { changed }
    }

    /// One change to its genes.
    fn mutant(self, random: &mut u32) -> Self {
        let change = ((next_random(random) - 0.5) * 60.0) as i32;
        let moved = |gene: u8| (gene as i32 + change).clamp(0, 255) as u8;
        match (next_random(random) * 8.0) as u32 {
            0 | 1 => self.with_new_rule(random),
            2 => Self { hue: (self.hue as i32 + change).rem_euclid(256) as u8, ..self },
            3 | 4 => Self { warmth: moved(self.warmth), ..self },
            5 => Self { thirst: moved(self.thirst), ..self },
            6 => Self { bitter: moved(self.bitter), ..self },
            _ => Self { glow: moved(self.glow), ..self },
        }
    }

    /// Every gene comes from one of two parents.
    fn mixed(self, other: Self, random: &mut u32) -> Self {
        let mut pick = || if next_random(random) < 0.5 { self } else { other };
        Self {
            born: pick().born,
            keep: pick().keep,
            hue: pick().hue,
            warmth: pick().warmth,
            thirst: pick().thirst,
            bitter: pick().bitter,
            glow: pick().glow,
        }
    }

    fn put(self, bytes: &mut Vec<u8>) {
        bytes.extend(self.born.to_le_bytes());
        bytes.extend(self.keep.to_le_bytes());
        bytes.extend([self.hue, self.warmth, self.thirst, self.bitter, self.glow]);
    }

    fn read(reader: &mut Reader) -> Option<Self> {
        let (born, keep) = (u16::from_le_bytes(reader.take()?), u16::from_le_bytes(reader.take()?));
        let [hue, warmth, thirst, bitter, glow] = reader.take()?;
        let is_sound = born != 0 && keep != 0 && born & !0b1_1111_1000 == 0 && keep & !0b1_1111_1110 == 0;
        is_sound.then_some(Self { born, keep, hue, warmth, thirst, bitter, glow })
    }

    /// Cells that live by the same numbers have the same name.
    fn name(self) -> String {
        Dice::new((self.born as u32) << 9 | self.keep as u32, 7, 3).name(2)
    }

    fn describe(self) -> String {
        let list = |bits: u16| (0..9).filter(|n| bits >> n & 1 == 1).map(|n: u32| n.to_string()).collect::<Vec<_>>().join(" ");
        let rule = if (self.born, self.keep) == CONWAY {
            "CONWAY'S OWN RULE".to_string()
        } else {
            format!("BORN WITH {}, LIVES WITH {}", list(self.born), list(self.keep))
        };
        let taste = if self.bitter > 120 { ", BITTER" } else { "" };
        format!("{} MAT - {rule} - LIKES {:.0} C{taste}", self.name(), self.likes())
    }

    /// Like mats around hot springs: rust, ochre and gold, some in teal, and some in plum. Green
    /// ones would hardly show on grass.
    fn color(self) -> [f32; 3] {
        let hue = self.hue as f32 / 255.0;
        let (hue, strength) = match hue {
            hue if hue < 0.5 => (0.02 + 0.24 * hue, 0.6),
            hue if hue < 0.78 => (0.43 + 0.3 * (hue - 0.5), 0.45),
            hue => (0.78 + 0.6 * (hue - 0.78), 0.3),
        };
        [hue, strength, 0.46 + 0.14 * self.warmth as f32 / 255.0]
    }

    fn glows(self) -> bool {
        self.glow > 130
    }
}

/// A small world without edges, 32 cells wide, which holds a whole row in one number. It's for
/// trying out rules quickly.
struct Board([u32; 32]);

impl Board {
    fn soup(dice: &mut Dice) -> Self {
        Self(std::array::from_fn(|_| (0..32).fold(0, |row, _| row << 1 | (dice.roll() < 0.3) as u32)))
    }

    fn next(&self, born: u16, keep: u16) -> Self {
        Self(std::array::from_fn(|y| {
            // The number of neighbours of all 32 cells at once, one bit of it in each of these.
            let mut count = [0u32; 4];
            for dy in [31, 0, 1] {
                let row = self.0[(y + dy) % 32];
                let sides = [row.rotate_left(1), row.rotate_right(1), if dy == 0 { 0 } else { row }];
                for mut carry in sides {
                    for bit in &mut count {
                        (*bit, carry) = (*bit ^ carry, *bit & carry);
                    }
                }
            }
            let having = |bits: u16| {
                let numbers = (0..9u32).filter(|n| bits >> n & 1 == 1);
                numbers.fold(0, |all, n| {
                    all | (0..4).fold(u32::MAX, |some, i| some & if n >> i & 1 == 1 { count[i] } else { !count[i] })
                })
            };
            self.0[y] & having(keep) | !self.0[y] & having(born)
        }))
    }
}

/// How promising a rule is. The best ones neither die out, nor fill everything, nor come to rest.
fn promise(strain: Strain, dice: &mut Dice) -> f32 {
    let mut board = Board::soup(dice);
    let mut changed = 0;
    for step in 0..48 {
        let next = board.next(strain.born, strain.keep);
        if step >= 40 {
            changed += board.0.iter().zip(next.0).map(|(a, b)| (a ^ b).count_ones()).sum::<u32>();
        }
        board = next;
    }
    let living = board.0.iter().map(|row| row.count_ones()).sum::<u32>() as f32 / 1024.0;
    if living == 0.0 {
        return -1.0;
    }
    8.0 * (changed as f32 / 8192.0).min(0.12) - 7.0 * (living - 0.2).powi(2)
}

/// The mats of a planet, one for each `Zone`, after some time in millions of years. All of them
/// begin with Conway's numbers.
pub fn evolve(seed: u32, round: u32, years: f64, temperatures: [f32; 4]) -> Vec<Strain> {
    let mut dice = Dice::new(seed.wrapping_add(0x3A75), round as i32, 2);
    let mut random = (dice.roll() * 4e9) as u32 | 1;
    let epochs = (years / 30.0).clamp(0.0, 80.0) as u32;
    let climates = temperatures.into_iter().zip([0.5, 0.55, 0.7, 0.45]);
    climates
        .map(|(temperature, damp)| {
            let (hue, glow) = ((dice.roll() * 255.0) as u8, (dice.roll() * 200.0) as u8);
            let mut strain = Strain { hue, glow, ..Strain::conway(temperature, damp) };
            for _ in 0..epochs {
                // A little luck goes into it as well.
                let mut best = promise(strain, &mut dice) + dice.between(0.0, 0.15);
                let parent = strain;
                for _ in 0..3 {
                    let child = parent.with_new_rule(&mut random);
                    let score = promise(child, &mut dice);
                    if score > best {
                        (best, strain) = (score, child);
                    }
                }
                strain = Strain { born: strain.born, keep: strain.keep, ..strain.mutant(&mut random) };
            }
            strain.suited(temperature, damp)
        })
        .collect()
}

/// Whether mats grow on a block.
fn is_soil(block: Block) -> bool {
    matches!(
        block,
        Block::Grass
            | Block::ForestGrass
            | Block::DryGrass
            | Block::Dirt
            | Block::Peat
            | Block::Clay
            | Block::RedSoil
            | Block::Sand
            | Block::Gravel
    )
}

/// A square of ground with mats on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Bed {
    /// Its place among all beds.
    pos: IVec2,
    /// Roughly the height of its ground.
    level: i32,
    generation: u32,
    /// The kinds of cell in it, and the number of the one in each cell, from 1. Zero is empty.
    strains: Vec<Strain>,
    cells: Vec<u8>,
    /// Food left in the soil of each block.
    food: Vec<u8>,
    /// What waits in the soil when nothing else is left.
    spore: Strain,
    /// Generations without a living cell.
    idle: u16,
    /// Seconds since the host last mentioned it.
    unheard: f32,
    /// What the ground is like: the block below each part, how damp it is, how much daylight gets
    /// there, and the temperature. Empty until someone has looked.
    ground: Vec<i16>,
    damp: Vec<u8>,
    light: Vec<f32>,
    temperature: f32,
}

fn cell_at(x: i32, z: i32) -> usize {
    (z * SIDE + x) as usize
}

fn block_at(x: i32, z: i32) -> usize {
    (z.div_euclid(FINE) * BED + x.div_euclid(FINE)) as usize
}

impl Bed {
    fn new(pos: IVec2, level: i32, spore: Strain) -> Self {
        Self {
            pos,
            level,
            generation: 0,
            strains: Vec::new(),
            cells: vec![0; (SIDE * SIDE) as usize],
            food: vec![160; (BED * BED) as usize],
            spore,
            idle: 0,
            unheard: 0.0,
            ground: Vec::new(),
            damp: Vec::new(),
            light: Vec::new(),
            temperature: 0.0,
        }
    }

    fn middle(&self) -> Vec3 {
        let corner = self.pos * BED + BED / 2;
        Vec3::new(corner.x as f32, self.level as f32 + 1.0, corner.y as f32)
    }

    fn living(&self) -> usize {
        self.cells.iter().filter(|&&id| id != 0).count()
    }

    fn has_looked(&self) -> bool {
        !self.ground.is_empty()
    }

    fn strain(&self, x: i32, z: i32) -> Option<Strain> {
        self.strains.get((self.cells[cell_at(x, z)] as usize).checked_sub(1)?).copied()
    }

    /// The number for a strain, or nothing if there's no room for more of them.
    fn number_of(strains: &mut Vec<Strain>, strain: Strain) -> Option<u8> {
        if let Some(i) = strains.iter().position(|&other| other == strain) {
            return Some(i as u8 + 1);
        }
        (strains.len() < MOST_STRAINS).then(|| {
            strains.push(strain);
            strains.len() as u8
        })
    }

    /// Forgets the strains that have died out.
    fn tidy(&mut self) {
        let old = std::mem::take(&mut self.strains);
        let mut numbers = vec![0u8; old.len() + 1];
        for id in self.cells.iter_mut().filter(|id| **id != 0) {
            if numbers[*id as usize] == 0 {
                self.strains.push(old[*id as usize - 1]);
                numbers[*id as usize] = self.strains.len() as u8;
            }
            *id = numbers[*id as usize];
        }
    }

    fn is_growable(world: &World, pos: IVec3) -> bool {
        world.block(pos).is_some_and(is_soil) && world.space(pos + IVec3::Y) == Some((Block::Air, 0))
    }

    /// Takes a look at the ground. Tells whether the land there has loaded.
    fn look(&mut self, world: &World) -> bool {
        let corner = self.pos * BED;
        if !world.is_loaded(corner.div_euclid(IVec2::splat(SIZE))) {
            return false;
        }
        let (temperature, humidity) = world.climate(self.middle());
        self.temperature = temperature;
        // Puddles, rivers and lakes keep the soil around them damp.
        const NEAR: i32 = 4;
        const WIDE: i32 = BED + 2 * NEAR;
        let wet: Vec<bool> = (0..WIDE * WIDE)
            .map(|i| {
                let (x, z) = (corner.x + i % WIDE - NEAR, corner.y + i / WIDE - NEAR);
                (-3..=2).any(|up| world.block(IVec3::new(x, self.level + up, z)).is_some_and(Block::is_water))
            })
            .collect();
        let count = (BED * BED) as usize;
        (self.ground, self.damp, self.light) = (vec![NOWHERE; count], vec![0; count], vec![1.0; 16]);
        for z in 0..BED {
            for x in 0..BED {
                let i = (z * BED + x) as usize;
                let at = |y: i32| IVec3::new(corner.x + x, y, corner.y + z);
                let heights = (self.level - CLIMBS..=self.level + CLIMBS).rev();
                if let Some(y) = heights.into_iter().find(|&y| Self::is_growable(world, at(y))) {
                    self.ground[i] = y as i16;
                    if x % 4 == 2 && z % 4 == 2 {
                        self.light[(z / 4 * 4 + x / 4) as usize] = world.daylight(at(y + 1).as_vec3() + 0.5);
                    }
                }
                let is_near = (0..=2 * NEAR).any(|dz| (0..=2 * NEAR).any(|dx| wet[((z + dz) * WIDE + x + dx) as usize]));
                let damp = (0.55 * humidity).clamp(0.0, 0.8) + if is_near { 0.35 } else { 0.0 };
                self.damp[i] = (damp.min(1.0) * 255.0) as u8;
            }
        }
        // Nothing hangs in the air, or lies below a new floor.
        for z in 0..SIDE {
            for x in 0..SIDE {
                if self.ground[block_at(x, z)] == NOWHERE {
                    self.cells[cell_at(x, z)] = 0;
                }
            }
        }
        true
    }

    /// Whether the ground below everything that lives is still there.
    fn is_sound(&self, world: &World) -> bool {
        let corner = self.pos * BED;
        (0..BED * BED).all(|i| {
            let (x, z, y) = (i % BED, i / BED, self.ground[i as usize]);
            let is_empty = || (0..FINE * FINE).all(|j| self.cells[cell_at(x * FINE + j % FINE, z * FINE + j / FINE)] == 0);
            y == NOWHERE || is_empty() || Self::is_growable(world, IVec3::new(corner.x + x, y as i32, corner.y + z))
        })
    }

    /// Scatters cells of one kind around a cell. Gives how many there was room for.
    fn sow(&mut self, middle: IVec2, reach: i32, strain: Strain, random: &mut u32) -> usize {
        let mut sown = 0;
        for z in (middle.y - reach).max(0)..=(middle.y + reach).min(SIDE - 1) {
            for x in (middle.x - reach).max(0)..=(middle.x + reach).min(SIDE - 1) {
                if next_random(random) < 0.4 {
                    sown += self.plant(x, z, strain) as usize;
                }
            }
        }
        sown
    }

    fn plant(&mut self, x: i32, z: i32, strain: Strain) -> bool {
        if self.ground.get(block_at(x, z)).is_none_or(|&ground| ground == NOWHERE) {
            return false;
        }
        let number = Self::number_of(&mut self.strains, strain);
        self.cells[cell_at(x, z)] = number.unwrap_or(0);
        number.is_some()
    }

    /// Without what can be seen from the land anyway.
    fn bare(&self) -> Self {
        let mut bed = Self { ground: Vec::new(), damp: Vec::new(), light: Vec::new(), temperature: 0.0, unheard: 0.0, idle: 0, ..self.clone() };
        bed.tidy();
        bed
    }

    /// Writes it down for saved worlds and for guests.
    pub fn put(&self, bytes: &mut Vec<u8>) {
        for number in [self.pos.x, self.pos.y, self.level] {
            bytes.extend(number.to_le_bytes());
        }
        put_u32(bytes, self.generation);
        self.spore.put(bytes);
        bytes.push(self.strains.len() as u8);
        self.strains.iter().for_each(|strain| strain.put(bytes));
        bytes.extend(&self.food);
        // Most of it is empty, so equal cells in a row are only counted.
        for run in self.cells.chunk_by(|a, b| a == b).flat_map(|run| run.chunks(255)) {
            bytes.extend([run.len() as u8, run[0]]);
        }
    }

    pub fn read(reader: &mut Reader) -> Option<Self> {
        let mut number = || reader.take().map(i32::from_le_bytes);
        let (pos, level) = (IVec2::new(number()?, number()?), number()?);
        let is_far = pos.abs().max_element() > 1_000_000 || level.abs() > 10_000;
        let generation = reader.u32()?;
        let mut bed = Self { generation, ..Self::new(pos, level, Strain::read(reader)?) };
        let [count] = reader.take()?;
        for _ in 0..count {
            bed.strains.push(Strain::read(reader)?);
        }
        for food in &mut bed.food {
            [*food] = reader.take()?;
        }
        let mut filled = 0;
        while filled < bed.cells.len() {
            let [length, id] = reader.take()?;
            let end = filled + length as usize;
            if length == 0 || id > count {
                return None;
            }
            bed.cells.get_mut(filled..end)?.fill(id);
            filled = end;
        }
        (!is_far && count as usize <= MOST_STRAINS).then_some(bed)
    }
}

/// Whether cells on two heights are close enough to notice each other.
fn is_level(a: i16, b: i16) -> bool {
    a != NOWHERE && b != NOWHERE && (a - b).abs() <= 1
}

pub struct Mats {
    beds: Vec<Bed>,
    is_on: bool,
    drift: f32,
    step_timer: f32,
    settle_timer: f32,
    random: u32,
    /// Cells that animals ate.
    eaten: u32,
}

impl Mats {
    pub fn new(beds: Vec<Bed>) -> Self {
        Self { beds, is_on: true, drift: DRIFT, step_timer: 0.0, settle_timer: 0.0, random: 0x5EED_0FA7, eaten: 0 }
    }

    /// Everything worth keeping for next time.
    pub fn kept(&self) -> Vec<Bed> {
        self.beds.iter().map(Bed::bare).collect()
    }

    pub fn clear(&mut self) {
        self.beds.clear();
    }

    /// Number of living cells.
    pub fn living(&self) -> usize {
        self.beds.iter().map(Bed::living).sum()
    }

    /// One of the beds that someone can see, a different one every time.
    pub fn glimpse(&self, viewer: Vec3, turn: usize) -> Option<Bed> {
        let near: Vec<&Bed> = self.beds.iter().filter(|bed| bed.has_looked() && bed.middle().distance(viewer) < AWAKE_WITHIN).collect();
        near.get(turn.checked_rem(near.len())?).map(|bed| bed.bare())
    }

    /// Takes over a bed as the host sees it.
    pub fn follow(&mut self, mut bed: Bed) {
        if let Some(known) = self.beds.iter_mut().find(|known| known.pos == bed.pos) {
            if known.level == bed.level {
                bed.ground = std::mem::take(&mut known.ground);
                bed.damp = std::mem::take(&mut known.damp);
                bed.light = std::mem::take(&mut known.light);
                bed.temperature = known.temperature;
            }
            *known = bed;
        } else if self.beds.len() < MOST_KEPT {
            self.beds.push(bed);
        }
    }

    /// Lets time go by. `natives` are what lives on this planet in each zone, and only the host
    /// has them. `wetness` is how much rain has fallen.
    pub fn update(&mut self, world: &World, players: &[Vec3], natives: Option<&[Strain]>, wetness: f32, day_speed: f32, dt: f32) {
        let away = |bed: &Bed| players.iter().map(|player| player.distance(bed.middle())).fold(f32::INFINITY, f32::min);
        if let Some(natives) = natives {
            self.settle_timer -= dt;
            if self.settle_timer <= 0.0 && self.is_on {
                self.settle_timer = SETTLE_INTERVAL;
                self.settle(world, players, natives);
            }
            while self.beds.len() > MOST_KEPT {
                let furthest = (0..self.beds.len()).max_by(|&a, &b| away(&self.beds[a]).total_cmp(&away(&self.beds[b])));
                self.beds.swap_remove(furthest.unwrap_or(0));
            }
        } else {
            self.beds.retain_mut(|bed| {
                bed.unheard += dt;
                bed.unheard < STALE
            });
        }
        let pace = PACE * (1.0 + day_speed.max(1.0).log2() * 0.4);
        self.step_timer += dt * pace.min(FASTEST);
        if self.step_timer < 1.0 {
            return;
        }
        // It rather falls behind than makes everyone wait.
        self.step_timer = (self.step_timer - 1.0).min(1.0);
        for bed in &mut self.beds {
            if away(bed) > AWAKE_WITHIN {
                bed.ground.clear();
            } else if !bed.has_looked() || bed.generation.is_multiple_of(LOOK_EVERY) || !bed.is_sound(world) {
                let has_loaded = bed.look(world);
                if !has_loaded {
                    bed.ground.clear();
                }
            }
        }
        self.step(wetness, natives.is_some());
        if natives.is_some() {
            self.spread(world);
            self.beds.retain(|bed| bed.idle < FORGET_AFTER);
        }
    }

    /// Lets every awake bed go on by a generation, all at the same time.
    fn step(&mut self, wetness: f32, leads: bool) {
        let places: HashMap<IVec2, usize> = self.beds.iter().enumerate().map(|(i, bed)| (bed.pos, i)).collect();
        let next: Vec<Option<Bed>> =
            self.beds.iter().map(|bed| bed.has_looked().then(|| self.next(bed, &places, wetness))).collect();
        for (bed, next) in self.beds.iter_mut().zip(next) {
            let Some(next) = next else {
                continue;
            };
            *bed = next;
            if bed.strains.len() > MOST_STRAINS / 2 || bed.generation.is_multiple_of(LOOK_EVERY) {
                bed.tidy();
            }
            let living = bed.living();
            bed.idle = if living == 0 { bed.idle.saturating_add(1) } else { 0 };
            if living > 0
                && let Some(&id) = bed.cells.iter().filter(|&&id| id != 0).nth((next_random(&mut self.random) * living as f32) as usize)
            {
                bed.spore = bed.strains[id as usize - 1];
            }
            // Spores wake up once it's quiet, if they like it there.
            let restless = if living < 8 { 0.04 } else if living < QUIET { 0.02 } else { 0.0 };
            if leads && next_random(&mut self.random) < restless {
                let mut roll = || ((next_random(&mut self.random) * SIDE as f32) as i32).min(SIDE - 1);
                let spot = IVec2::new(roll(), roll());
                let damp = bed.damp[block_at(spot.x, spot.y)] as f32 / 255.0 + 0.2 * wetness;
                if bed.spore.fit(bed.temperature, damp) > 0.3 {
                    let spore = if living == 0 { bed.spore.mutant(&mut self.random) } else { bed.spore };
                    bed.sow(spot, 5, spore, &mut self.random);
                }
            }
        }
    }

    /// What becomes of a bed in the next generation. It's the same on every computer.
    fn next(&self, bed: &Bed, places: &HashMap<IVec2, usize>, wetness: f32) -> Bed {
        let around: [Option<&Bed>; 9] = std::array::from_fn(|i| {
            let offset = IVec2::new(i as i32 % 3 - 1, i as i32 / 3 - 1);
            places.get(&(bed.pos + offset)).map(|&i| &self.beds[i]).filter(|bed| bed.has_looked())
        });
        // The cell at a place that may be just outside, and the height of its ground.
        let look = |x: i32, z: i32| -> Option<(Strain, i16)> {
            let (side, row) = (x.div_euclid(SIDE) + 1, z.div_euclid(SIDE) + 1);
            let bed = around[(row * 3 + side) as usize]?;
            let (x, z) = (x.rem_euclid(SIDE), z.rem_euclid(SIDE));
            Some((bed.strain(x, z)?, bed.ground[block_at(x, z)]))
        };
        let mut counts = vec![0u8; bed.cells.len()];
        let mut count_around = |x: i32, z: i32, height: i16| {
            for (dx, dz) in NEIGHBORS {
                let (x, z) = (x + dx, z + dz);
                if (0..SIDE).contains(&x) && (0..SIDE).contains(&z) && is_level(height, bed.ground[block_at(x, z)]) {
                    counts[cell_at(x, z)] += 1;
                }
            }
        };
        for z in -1..=SIDE {
            let is_edge = z == -1 || z == SIDE;
            let mut x = -1;
            while x <= SIDE {
                let is_inside = !is_edge && (0..SIDE).contains(&x);
                if !(is_inside && bed.cells[cell_at(x, z)] == 0)
                    && let Some((_, height)) = look(x, z)
                {
                    count_around(x, z, height);
                }
                x += 1;
            }
        }

        let mut random = (bed.pos.x.wrapping_mul(73_856_093) ^ bed.pos.y.wrapping_mul(19_349_663)) as u32
            ^ bed.generation.wrapping_mul(0x9E37_79B1)
            | 1;
        let mut next = Bed { generation: bed.generation.wrapping_add(1), cells: vec![0; bed.cells.len()], ..bed.clone() };
        let mut needs = vec![0u16; bed.food.len()];
        for z in 0..SIDE {
            for x in 0..SIDE {
                let (i, block) = (cell_at(x, z), block_at(x, z));
                let count = counts[i];
                let id = bed.cells[i];
                if id == 0 && (count < 3 || bed.food[block] < BIRTH_COST || bed.ground[block] == NOWHERE) {
                    continue;
                }
                let damp = bed.damp[block] as f32 / 255.0 + 0.2 * wetness;
                if id != 0 {
                    let strain = bed.strains[id as usize - 1];
                    let is_starving = bed.food[block] == 0 && next_random(&mut random) < 0.5;
                    let suffers = (1.0 - strain.fit(bed.temperature, damp)) * 0.2;
                    if strain.keep >> count & 1 == 1 && !is_starving && (suffers == 0.0 || next_random(&mut random) > suffers) {
                        next.cells[i] = id;
                        needs[block] += strain.upkeep() as u16;
                    }
                    continue;
                }
                // Everyone next to it who could have a child there gets the same chance.
                let mut parents = [None; 8];
                let mut found = 0;
                for (dx, dz) in NEIGHBORS {
                    if let Some((strain, height)) = look(x + dx, z + dz)
                        && strain.born >> count & 1 == 1
                        && is_level(height, bed.ground[block])
                    {
                        parents[found] = Some(strain);
                        found += 1;
                    }
                }
                let pick = |random: &mut u32| parents[((next_random(random) * found as f32) as usize).min(found.max(1) - 1)];
                let Some(parent) = pick(&mut random) else {
                    continue;
                };
                let fit = parent.fit(bed.temperature, damp);
                if fit < 1.0 && next_random(&mut random) > fit {
                    continue;
                }
                let mut child = parent;
                if next_random(&mut random) < MIXES
                    && let Some(other) = pick(&mut random)
                {
                    child = child.mixed(other, &mut random);
                }
                if next_random(&mut random) < self.drift {
                    child = child.mutant(&mut random);
                }
                let number = Bed::number_of(&mut next.strains, child).or_else(|| Bed::number_of(&mut next.strains, parent));
                if let Some(number) = number {
                    next.cells[i] = number;
                    needs[block] += (child.upkeep() + BIRTH_COST) as u16;
                }
            }
        }
        for ((food, need), damp) in next.food.iter_mut().zip(needs).zip(&bed.damp) {
            let grown = *food as u16 + 4 + *damp as u16 / 64;
            *food = grown.saturating_sub(need).min(255) as u8;
        }
        next
    }

    /// The ground at a spot from above, looking past trees.
    fn ground(world: &World, spot: IVec2) -> Option<i32> {
        let top = world.roof(spot.x, spot.y)?;
        (top - 24..top).rev().find(|&y| Bed::is_growable(world, IVec3::new(spot.x, y, spot.y)))
    }

    /// Begins a new bed somewhere around a player, if there's a good place.
    fn settle(&mut self, world: &World, players: &[Vec3], natives: &[Strain]) {
        let is_awake = |bed: &&Bed| players.iter().any(|player| player.distance(bed.middle()) < AWAKE_WITHIN);
        if players.is_empty() || self.beds.iter().filter(is_awake).count() >= MOST_SETTLED {
            return;
        }
        let mut roll = || next_random(&mut self.random);
        let player = players[((roll() * players.len() as f32) as usize).min(players.len() - 1)];
        let away = Vec2::from_angle(roll() * std::f32::consts::TAU) * (5.0 + 40.0 * roll());
        let spot = (Vec2::new(player.x, player.z) + away).floor().as_ivec2();
        let luck = roll();
        let pos = spot.div_euclid(IVec2::splat(BED));
        if self.beds.iter().any(|bed| bed.pos == pos) {
            return;
        }
        let Some(level) = Self::ground(world, spot) else {
            return;
        };
        let (temperature, humidity) = world.climate(Vec3::new(spot.x as f32, level as f32, spot.y as f32));
        let Some(&native) = natives.get(Zone::new(temperature, humidity) as usize) else {
            return;
        };
        let mut bed = Bed::new(pos, level, native);
        if !bed.look(world) {
            return;
        }
        // Dry places hardly ever get any, other than by the water.
        let place = spot.rem_euclid(IVec2::splat(BED)) * FINE + FINE / 2;
        let damp = bed.damp[block_at(place.x, place.y)] as f32 / 255.0;
        let soil = bed.ground.iter().filter(|&&ground| ground != NOWHERE).count();
        if soil < 60 || luck > (damp - 0.15) * 1.6 {
            return;
        }
        bed.sow(place, 7, native.suited(temperature, damp).mutant(&mut self.random), &mut self.random);
        self.beds.push(bed);
    }

    /// Makes room for cells that have reached the edge of their bed.
    fn spread(&mut self, world: &World) {
        for i in 0..self.beds.len() {
            if self.beds.iter().filter(|bed| bed.has_looked()).count() >= MOST_AWAKE {
                return;
            }
            if !self.beds[i].has_looked() {
                continue;
            }
            for (side, step) in [IVec2::NEG_X, IVec2::X, IVec2::NEG_Y, IVec2::Y].into_iter().enumerate() {
                let bed = &self.beds[i];
                let pos = bed.pos + step;
                if self.beds.iter().any(|other| other.pos == pos) {
                    continue;
                }
                let edge = (0..SIDE).map(|along| [(0, along), (SIDE - 1, along), (along, 0), (along, SIDE - 1)][side]);
                let Some((x, z)) = edge.into_iter().find(|&(x, z)| bed.cells[cell_at(x, z)] != 0) else {
                    continue;
                };
                let mut new = Bed::new(pos, bed.ground[block_at(x, z)] as i32, bed.spore);
                if new.look(world) {
                    self.beds.push(new);
                }
                break;
            }
        }
    }

    /// Lets animals eat what's below their mouths. Gives how many cells they got.
    pub fn graze(&mut self, mouths: &[Vec3], dt: f32) -> u32 {
        let mut eaten = 0;
        for mouth in mouths {
            let middle = (Vec2::new(mouth.x, mouth.z) * FINE as f32).floor().as_ivec2();
            let reach = (BITE * FINE as f32) as i32;
            for i in 0..(2 * reach + 1).pow(2) {
                let place = middle + IVec2::new(i % (2 * reach + 1), i / (2 * reach + 1)) - reach;
                let pos = place.div_euclid(IVec2::splat(SIDE));
                let Some(bed) = self.beds.iter_mut().find(|bed| bed.pos == pos && bed.has_looked()) else {
                    continue;
                };
                let place = place.rem_euclid(IVec2::splat(SIDE));
                let height = bed.ground[block_at(place.x, place.y)] as f32 + 1.0;
                let Some(strain) = bed.strain(place.x, place.y).filter(|_| (mouth.y - height).abs() < 1.2) else {
                    continue;
                };
                let chance = APPETITE * dt * (1.0 - 0.9 * strain.bitter as f32 / 255.0);
                if next_random(&mut self.random) < chance {
                    bed.cells[cell_at(place.x, place.y)] = 0;
                    eaten += 1;
                }
            }
        }
        self.eaten += eaten;
        eaten
    }

    /// The bed at a point, and the cell in it.
    fn find(&self, point: Vec3) -> Option<(usize, IVec2)> {
        let cell = (Vec2::new(point.x, point.z) * FINE as f32).floor().as_ivec2();
        let pos = cell.div_euclid(IVec2::splat(SIDE));
        let i = self.beds.iter().position(|bed| bed.pos == pos && bed.has_looked())?;
        Some((i, cell.rem_euclid(IVec2::splat(SIDE))))
    }

    /// What grows at a point on the ground.
    pub fn describe(&self, point: Vec3) -> Option<String> {
        let (i, cell) = self.find(point)?;
        let height = self.beds[i].ground[block_at(cell.x, cell.y)] as f32 + 1.0;
        let strain = self.beds[i].strain(cell.x, cell.y).filter(|_| (point.y - height).abs() < 0.4)?;
        Some(strain.describe())
    }

    /// Tells what has become of all of them.
    fn overview(&self) -> Vec<String> {
        let mut counts: HashMap<(u16, u16), (usize, Strain)> = HashMap::new();
        let mut kinds = 0;
        for bed in &self.beds {
            let mut seen = vec![0; bed.strains.len()];
            for &id in bed.cells.iter().filter(|&&id| id != 0) {
                seen[id as usize - 1] += 1;
            }
            for (&strain, count) in bed.strains.iter().zip(seen).filter(|(_, count)| *count > 0) {
                kinds += 1;
                counts.entry((strain.born, strain.keep)).or_insert((0, strain)).0 += count;
            }
        }
        let mut rules: Vec<(usize, Strain)> = counts.into_values().collect();
        rules.sort_by_key(|(count, strain)| (std::cmp::Reverse(*count), strain.born, strain.keep));
        let oldest = self.beds.iter().map(|bed| bed.generation).max().unwrap_or(0);
        let mut lines = vec![format!(
            "{} CELLS OF {kinds} KINDS, UP TO {oldest} GENERATIONS OLD - ANIMALS ATE {}", self.living(), self.eaten
        )];
        lines.extend(rules.into_iter().take(4).map(|(count, strain)| format!("{count} {}", strain.describe())));
        lines
    }

    /// Puts cells on the ground around a point, as a glider or at random. Tells how many.
    fn grow(&mut self, world: &World, point: Vec3, native: Option<Strain>) -> usize {
        let spot = point.floor().as_ivec3();
        let near = (-6..=4).rev().map(|up| spot + IVec3::Y * up).find(|&pos| Bed::is_growable(world, pos));
        let Some(ground) = near else {
            return 0;
        };
        let pos = IVec2::new(spot.x, spot.z).div_euclid(IVec2::splat(BED));
        if !self.beds.iter().any(|bed| bed.pos == pos) {
            self.beds.push(Bed::new(pos, ground.y, Strain::conway(0.0, 0.0)));
        }
        let Some(bed) = self.beds.iter_mut().find(|bed| bed.pos == pos) else {
            return 0;
        };
        if !bed.look(world) {
            return 0;
        }
        let place = IVec2::new(spot.x, spot.z).rem_euclid(IVec2::splat(BED)) * FINE;
        let damp = bed.damp[block_at(place.x, place.y)] as f32 / 255.0;
        if let Some(native) = native {
            return bed.sow(place, 9, native.suited(bed.temperature, damp), &mut self.random);
        }
        // Room for it to fly, and then it's off.
        let strain = Strain::conway(bed.temperature, damp);
        let place = place.clamp(IVec2::ONE, IVec2::splat(SIDE - 4));
        for z in (place.y - 5).max(0)..(place.y + 8).min(SIDE) {
            for x in (place.x - 5).max(0)..(place.x + 8).min(SIDE) {
                bed.cells[cell_at(x, z)] = 0;
            }
        }
        GLIDER.into_iter().filter(|(x, z)| bed.plant(place.x + x, place.y + z, strain)).count()
    }

    /// Adds everything close enough to see.
    pub fn add_to(&self, mesh: &mut MeshData, viewer: Vec3) {
        let size = 1.0 / FINE as f32;
        let mut near: Vec<(f32, &Bed)> = self.beds.iter().map(|bed| (bed.middle().distance(viewer), bed)).collect();
        near.retain(|(away, bed)| bed.has_looked() && *away < SEEN_WITHIN + BED as f32);
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut drawn = 0;
        for (_, bed) in near {
            let corner = bed.pos * BED;
            for z in 0..SIDE {
                let mut x = 0;
                while x < SIDE {
                    let (first, id, block) = (x, bed.cells[cell_at(x, z)], block_at(x, z));
                    x += 1;
                    if id == 0 {
                        continue;
                    }
                    let at = Vec3::new(
                        corner.x as f32 + first as f32 * size,
                        bed.ground[block] as f32 + 1.0,
                        corner.y as f32 + z as f32 * size,
                    );
                    let away = at.distance(viewer);
                    // Equal cells next to each other on a block share one piece.
                    while x % FINE != 0 && bed.cells[cell_at(x, z)] == id {
                        x += 1;
                    }
                    if away > SEEN_WITHIN {
                        continue;
                    }
                    if drawn == MOST_DRAWN {
                        return;
                    }
                    drawn += 1;
                    let strain = bed.strains[id as usize - 1];
                    let light = bed.light[(z / SIZE_OF_LIGHT * 4 + first / SIZE_OF_LIGHT) as usize];
                    let thickness = 0.035 + 0.03 * strain.bitter as f32 / 255.0;
                    let piece = Vec3::new((x - first) as f32 * size, thickness, size);
                    mesh.add_tile(at, piece, light, strain.color(), strain.glows(), away < THICK_WITHIN);
                }
            }
        }
    }
}

/// Cells along a square with the same daylight.
const SIZE_OF_LIGHT: i32 = SIDE / 4;

/// What can be asked of mats in the chat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wish {
    Tell,
    Switch(bool),
    Grow,
    Glider,
}

impl App {
    /// Lets mats grow, and animals eat them.
    pub fn tend_mats(&mut self, players: &[Vec3], dt: f32) {
        let leads = self.guest.is_none();
        let natives = leads.then(|| self.mobs.life(&self.world).mats.clone());
        let wetness = self.storms.conditions().wetness;
        self.mats.update(&self.world, players, natives.as_deref(), wetness, self.storms.day_speed(), dt);
        if leads {
            let eaten = self.mats.graze(&self.mobs.mouths(), dt);
            self.mobs.feed(eaten);
        }
    }

    pub fn wish_mats(&mut self, wish: Wish) -> Result<Vec<String>, String> {
        if let Wish::Switch(is_on) = wish {
            self.mats.is_on = is_on;
            if !is_on {
                self.mats.clear();
            }
            let text = if is_on { "MATS GROW AGAIN - GIVE THEM A MOMENT" } else { "NO MORE MATS UNTIL YOU SAY /MATS ON" };
            return Ok(vec![text.to_string()]);
        }
        if !self.world.planet().has_life() {
            return Err("NOTHING LIVES ON THIS PLANET".to_string());
        }
        if wish == Wish::Tell {
            return Ok(self.mats.overview());
        }
        let ahead = self.camera.forward().with_y(0.0).normalize_or(Vec3::X);
        let point = self.player.position() + ahead * 5.0;
        let (temperature, humidity) = self.world.climate(point);
        let native = self.mobs.life(&self.world).mats.get(Zone::new(temperature, humidity) as usize).copied();
        let native = native.filter(|_| wish == Wish::Grow);
        match self.mats.grow(&self.world, point, native) {
            0 => Err("THERE'S NO SOIL IN FRONT OF YOU".to_string()),
            _ if wish == Wish::Glider => Ok(vec!["THERE IT GOES - CONWAY'S GLIDER, FIVE CELLS THAT WALK".to_string()]),
            count => Ok(vec![format!("{count} CELLS SOWN IN FRONT OF YOU")]),
        }
    }
}

#[cfg(test)]
impl Mats {
    /// Mats on the ground around a point, for tests elsewhere.
    pub fn sown(world: &World, point: Vec3) -> Self {
        let mut mats = Self::new(Vec::new());
        let strain = evolve(crate::SEED, 0, 500.0, [0.0, 12.0, 26.0, 24.0])[1];
        assert!(mats.grow(world, point, Some(strain)) > 0, "nothing grows there");
        mats
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Flat, good ground.
    fn flat(pos: IVec2, temperature: f32) -> Bed {
        let mut bed = Bed::new(pos, 60, Strain::conway(temperature, 0.6));
        bed.food.fill(255);
        (bed.ground, bed.damp, bed.light) = (vec![60; 256], vec![153; 256], vec![1.0; 16]);
        bed.temperature = temperature;
        bed
    }

    fn places(mats: &Mats) -> Vec<(i32, i32)> {
        let mut places = Vec::new();
        for bed in &mats.beds {
            for i in (0..SIDE * SIDE).filter(|&i| bed.cells[i as usize] != 0) {
                places.push((bed.pos.x * SIDE + i % SIDE, bed.pos.y * SIDE + i / SIDE));
            }
        }
        places.sort();
        places
    }

    #[test]
    fn a_glider_walks_from_bed_to_bed() {
        let mut mats = Mats::new(vec![flat(IVec2::ZERO, 12.0), flat(IVec2::X, 12.0), flat(IVec2::Y, 12.0), flat(IVec2::ONE, 12.0)]);
        mats.drift = 0.0;
        let start = SIDE - 12;
        for (x, z) in GLIDER {
            mats.beds[0].plant(start + x, start + z, Strain::conway(12.0, 0.6));
        }
        let before = places(&mats);
        // It moves by one cell each way every four generations, across all the borders.
        for walked in 1..=20 {
            for _ in 0..4 {
                mats.step(0.0, false);
            }
            let expected: Vec<(i32, i32)> = before.iter().map(|(x, z)| (x + walked, z + walked)).collect();
            assert_eq!(places(&mats), expected, "after {walked} steps");
        }
        // A cliff stops it.
        let mut mats = Mats::new(vec![flat(IVec2::ZERO, 12.0), flat(IVec2::X, 12.0)]);
        mats.beds[1].ground.fill(70);
        mats.beds[0].sow(IVec2::splat(SIDE - 8), 7, Strain::conway(12.0, 0.6), &mut 7);
        for _ in 0..60 {
            mats.step(0.0, false);
        }
        assert_eq!(mats.beds[1].living(), 0);
    }

    #[test]
    fn both_ways_to_count_agree() {
        // The quick board against the usual definition.
        let mut dice = Dice::new(5, 1, 1);
        let board = Board::soup(&mut dice);
        let is_alive = |x: i32, y: i32| board.0[y.rem_euclid(32) as usize] >> x.rem_euclid(32) & 1 == 1;
        for (born, keep) in [CONWAY, (0b1_0100_1000, 0b0_0101_0110)] {
            let next = board.next(born, keep);
            for y in 0..32 {
                for x in 0..32 {
                    let count = NEIGHBORS.iter().filter(|(dx, dy)| is_alive(x + dx, y + dy)).count();
                    let expected = if is_alive(x, y) { keep } else { born } >> count & 1 == 1;
                    assert_eq!(next.0[y as usize] >> x & 1 == 1, expected);
                }
            }
        }
    }

    #[test]
    fn planets_evolve_rules_of_their_own() {
        let clock = Instant::now();
        let temperatures = [-6.0, 12.0, 26.0, 24.0];
        let mats = evolve(crate::SEED, 0, 500.0, temperatures);
        println!("it took {:?}", clock.elapsed());
        assert_eq!(mats, evolve(crate::SEED, 0, 500.0, temperatures));
        for strain in &mats {
            println!("{}", strain.describe());
        }
        assert!(evolve(3, 0, 0.0, temperatures).iter().all(|strain| (strain.born, strain.keep) == CONWAY));
        let (mut rules, mut lively) = (std::collections::HashSet::new(), 0);
        for seed in 0..20 {
            for strain in evolve(seed, 0, 500.0, temperatures) {
                rules.insert((strain.born, strain.keep));
                lively += (promise(strain, &mut Dice::new(seed, 9, 9)) > 0.2) as u32;
            }
        }
        println!("{} rules on 20 planets, and {lively} of 80 are lively", rules.len());
        assert!(rules.len() > 15 && lively > 55);
    }

    #[test]
    fn climate_and_animals_choose_the_genes() {
        let run = |temperature: f32, is_grazed: bool| {
            let mut mats = Mats::new((0..4).map(|i| flat(IVec2::new(i % 2, i / 2), temperature)).collect());
            mats.drift = 0.03;
            let first = Strain::conway(14.0, 0.6);
            for bed in &mut mats.beds {
                bed.spore = first;
                bed.sow(IVec2::splat(SIDE / 2), 25, first, &mut 99);
            }
            let mouths: Vec<Vec3> = (0..64).map(|i| Vec3::new((i % 8) as f32 * 4.0 + 1.0, 61.0, (i / 8) as f32 * 4.0 + 1.0)).collect();
            for step in 0..2500 {
                if is_grazed {
                    let sway = Vec3::new((step % 4) as f32 * 0.9, 0.0, (step / 4 % 4) as f32 * 0.9);
                    let mouths: Vec<Vec3> = mouths.iter().map(|&mouth| mouth + sway).collect();
                    mats.graze(&mouths, 0.4);
                }
                mats.step(0.0, true);
            }
            let cells: Vec<Strain> = mats.beds.iter().flat_map(|bed| (0..SIDE * SIDE).filter_map(|i| bed.strain(i % SIDE, i / SIDE))).collect();
            assert!(cells.len() > 40, "only {} left at {temperature}", cells.len());
            let mean = |gene: fn(&Strain) -> f32| cells.iter().map(gene).sum::<f32>() / cells.len() as f32;
            let result = (mean(|strain| strain.likes()), mean(|strain| strain.bitter as f32));
            println!("at {temperature} C, grazed {is_grazed}: {} cells that like {:.1} C, {:.0} bitter", cells.len(), result.0, result.1);
            println!("{:#?}", mats.overview());
            result
        };
        let (cold, hot) = (run(4.0, false), run(26.0, false));
        assert!(hot.0 > cold.0 + 6.0);
        let grazed = run(14.0, true);
        assert!(grazed.1 > run(14.0, false).1 + 15.0);
    }

    #[test]
    fn beds_survive_being_written_down() {
        let mut bed = flat(IVec2::new(-7, 12), 12.0);
        let mut random = 5;
        for i in 0..12 {
            let strain = Strain::conway(12.0, 0.5).mutant(&mut random);
            bed.sow(IVec2::new(5 * i, 60 - 4 * i), 4, strain, &mut random);
        }
        let bed = bed.bare();
        let mut bytes = Vec::new();
        bed.put(&mut bytes);
        println!("{} living cells in {} bytes", bed.living(), bytes.len());
        assert_eq!(Bed::read(&mut Reader::new(&bytes)), Some(bed));
        for i in 0..bytes.len() {
            assert_eq!(Bed::read(&mut Reader::new(&bytes[..i])), None);
            let mut damaged = bytes.clone();
            damaged[i] ^= 0x55;
            // It may mean something else, but it never breaks anything.
            Bed::read(&mut Reader::new(&damaged));
        }
    }

    #[test]
    fn mats_grow_on_real_land_and_let_go_of_dug_up_ground() {
        let mut world = World::new(crate::SEED);
        let start = world.start();
        let clock = Instant::now();
        let is_ready = |world: &World| {
            (0..25).all(|i| world.is_loaded(IVec2::new(start.x as i32, start.z as i32).div_euclid(IVec2::splat(SIZE)) + IVec2::new(i % 5, i / 5) - 2))
        };
        while !is_ready(&world) {
            world.update(start, 0.0);
            assert!(clock.elapsed() < Duration::from_secs(120), "the land never loaded");
            std::thread::sleep(Duration::from_millis(1));
        }
        let natives = crate::evolution::Life::new(crate::SEED, world.planet()).mats;
        let mut mats = Mats::new(Vec::new());
        let (mut slowest, mut total) = (Duration::ZERO, Duration::ZERO);
        const FRAMES: u32 = 240 * 60;
        for _ in 0..FRAMES {
            let clock = Instant::now();
            mats.update(&world, &[start], Some(&natives), 0.0, 1.0, 1.0 / 60.0);
            slowest = slowest.max(clock.elapsed());
            total += clock.elapsed();
        }
        println!("{} beds, {:?} a frame, at most {slowest:?}\n{:#?}", mats.beds.len(), total / FRAMES, mats.overview());
        assert!(mats.living() > 50 && mats.beds.len() <= MOST_KEPT);
        let clock = Instant::now();
        let mut mesh = MeshData::default();
        mats.add_to(&mut mesh, start);
        println!("{} corners drawn in {:?}", mesh.vertices.len(), clock.elapsed());

        // Nothing stays behind in the air.
        let bed = mats.beds.iter().filter(|bed| bed.has_looked()).max_by_key(|bed| bed.living()).unwrap();
        let i = (0..SIDE * SIDE).find(|&i| bed.cells[i as usize] != 0).unwrap();
        let (x, z) = (i % SIDE, i / SIDE);
        let spot = bed.pos * BED + IVec2::new(x, z) / FINE;
        let ground = IVec3::new(spot.x, bed.ground[block_at(x, z)] as i32, spot.y);
        let point = ground.as_vec3() + Vec3::new((x % FINE) as f32 * 0.25 + 0.1, 1.0, (z % FINE) as f32 * 0.25 + 0.1);
        println!("{}", mats.describe(point).unwrap());
        for down in 0..12 {
            world.dig_at(ground - IVec3::Y * down);
        }
        for _ in 0..60 {
            mats.update(&world, &[start], Some(&natives), 0.0, 1.0, 1.0 / 60.0);
        }
        assert_eq!(mats.describe(point), None);
    }
}
