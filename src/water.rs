//! The rules for moving water. `Water` blocks are endless springs, lakes or seas. `Flow`
//! blocks hold a certain amount of water, which falls, levels out, collects in hollows and
//! spills over their edges. Where it's shallow, it slowly soaks away.

use std::collections::{HashMap, HashSet};

use glam::IVec3;

use crate::{
    chunk::Block,
    shape::{self, Remains},
};

/// Amount of water in a full block. The same as the number of cells in a block, so a
/// carved one has room for exactly as much as was carved out.
pub const CAPACITY: i32 = 64;
/// Height of the surface of lakes, from 0 to 1.
pub const LAKE_LEVEL: f32 = 0.875;

/// Most that a lone spring gives to each side in one step, and that part of a lake does.
const SPRING_RATE: i32 = 3;
const LAKE_RATE: i32 = 24;
/// Water this thin clings to the ground, and only moves on over an edge.
const FILM: i32 = 3;
/// Up to this amount, water soaks away, with this chance to lose some in each step.
const SHALLOW: i32 = 12;
const SOAK_CHANCE: f32 = 0.05;
/// Difference in height that water no longer evens out.
const LEVEL_ENOUGH: f32 = 1.5 / CAPACITY as f32;

/// How much more often than a whole block a small piece of it washes away.
const WASH_SPEED: f32 = 20.0;
/// Amount passing through in one step that wears the ground down at the usual pace, and
/// the least that wears it down at all.
const STRONG_CURRENT: f32 = 6.0;
const WEAK_CURRENT: i32 = 2;
/// How much slower the sides of a stream wear away than its bed.
const BANK_SPEED: f32 = 0.1;

pub const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

/// Somewhere that water can run.
pub trait Basin {
    /// Looks up a block, giving nothing where the world isn't loaded.
    fn block(&self, pos: IVec3) -> Option<Block>;
    /// Which cells of a carved block are left.
    fn solid_cells(&self, pos: IVec3) -> u64;
    /// Changes the amount of running water in a position that has room for it.
    fn set_amount(&mut self, pos: IVec3, amount: i32);
    /// Makes running water part of the lake it's in.
    fn join_lake(&mut self, pos: IVec3);
}

/// What happened in one step.
#[derive(Default)]
pub struct Outcome {
    /// How much water left each position.
    pub currents: HashMap<IVec3, i32>,
    /// Positions to look at in the next step.
    pub awake: HashSet<IVec3>,
}

impl Outcome {
    fn wake(&mut self, pos: IVec3) {
        self.awake.extend([pos, pos + IVec3::Y, pos - IVec3::Y]);
        self.awake.extend(SIDES.map(|side| pos + side));
    }
}

fn amount(block: Block) -> i32 {
    match block {
        Block::Flow(amount) => amount as i32,
        _ => 0,
    }
}

/// How much more water fits somewhere, or nothing if running water can't get in at all.
fn room(basin: &impl Basin, pos: IVec3) -> Option<i32> {
    let block = basin.block(pos).filter(|&block| has_room(block))?;
    Some(shape::capacity(basin.solid_cells(pos)) - amount(block))
}

/// Height of the water in a position that has room for it, from 0 to 1. Without any, it's
/// the height of the ground there.
fn height(basin: &impl Basin, pos: IVec3) -> f32 {
    let amount = basin.block(pos).map_or(0, amount);
    shape::surface(basin.solid_cells(pos), amount)
}

fn falls_through(basin: &impl Basin, pos: IVec3) -> bool {
    shape::passes(
        basin.solid_cells(pos),
        basin.solid_cells(pos - IVec3::Y),
        IVec3::NEG_Y,
    )
}

fn is_lake(basin: &impl Basin, pos: IVec3) -> bool {
    basin.block(pos) == Some(Block::Water)
}

/// Moves the water at some positions, which should come lowest first. `random` gives
/// numbers from 0 to 1.
pub fn step(
    basin: &mut impl Basin,
    positions: &[IVec3],
    mut random: impl FnMut() -> f32,
) -> Outcome {
    let mut outcome = Outcome::default();
    for &pos in positions {
        match basin.block(pos) {
            Some(Block::Water) => pour(basin, pos, &mut outcome),
            Some(Block::Flow(_)) => run(basin, pos, &mut outcome, &mut random),
            _ => {}
        }
    }
    outcome
}

fn give(basin: &mut impl Basin, from: IVec3, to: IVec3, moved: i32, outcome: &mut Outcome) {
    let before = basin.block(to).map_or(0, amount);
    basin.set_amount(to, before + moved);
    *outcome.currents.entry(from).or_default() += moved;
    outcome.wake(to);
}

/// Lets a spring or lake fill up whatever is lower around it.
fn pour(basin: &mut impl Basin, pos: IVec3, outcome: &mut Outcome) {
    let below = pos - IVec3::Y;
    let around = SIDES.map(|side| pos + side);
    let is_big = is_lake(basin, below) || around.iter().any(|&side| is_lake(basin, side));
    let rate = if is_big { LAKE_RATE } else { SPRING_RATE };
    let is_deep = basin.block(pos + IVec3::Y).is_some_and(Block::is_water);
    let surface = if is_deep { 1.0 } else { LAKE_LEVEL };

    if let Some(room) = room(basin, below)
        && room > 0
        && falls_through(basin, pos)
    {
        give(basin, pos, below, room.min(rate), outcome);
        outcome.awake.insert(pos);
    }
    for step in SIDES {
        let side = pos + step;
        let (Some(room), Some(sill)) = (
            room(basin, side),
            shape::sill(basin.solid_cells(pos), basin.solid_cells(side), step),
        ) else {
            continue;
        };
        let drop = surface - height(basin, side).max(sill);
        if drop > LEVEL_ENOUGH {
            let moved = ((drop * CAPACITY as f32 * 0.5).ceil() as i32).min(rate).min(room);
            if moved > 0 {
                give(basin, pos, side, moved, outcome);
                outcome.awake.insert(pos);
            }
        }
    }
}

/// Lets running water fall, or else spread to wherever it's lower.
fn run(
    basin: &mut impl Basin,
    pos: IVec3,
    outcome: &mut Outcome,
    random: &mut impl FnMut() -> f32,
) {
    let start = basin.block(pos).map_or(0, amount);
    let mut left = start;
    let below = pos - IVec3::Y;
    if falls_through(basin, pos) {
        if is_lake(basin, below) {
            *outcome.currents.entry(pos).or_default() += left;
            left = 0;
        } else if let Some(room) = room(basin, below) {
            let moved = room.min(left);
            if moved > 0 {
                give(basin, pos, below, moved, outcome);
                left -= moved;
            }
        }
    }

    if left > 0 {
        let cells = basin.solid_cells(pos);
        let surface = shape::surface(cells, left);
        // Neighbours to give water to, with the drop in height to each.
        let mut lower: Vec<(IVec3, f32)> = Vec::with_capacity(4);
        for step in SIDES {
            let side = pos + step;
            let Some(sill) = shape::sill(cells, basin.solid_cells(side), step) else {
                continue;
            };
            let level = if is_lake(basin, side) {
                LAKE_LEVEL
            } else if room(basin, side).is_some() {
                height(basin, side)
            } else {
                continue;
            };
            let drop = surface - level.max(sill);
            let is_edge = || {
                falls_through(basin, side)
                    && room(basin, side - IVec3::Y).is_some_and(|room| room > 0)
            };
            if drop > LEVEL_ENOUGH && (left > FILM || is_edge()) {
                lower.push((side, drop));
            }
        }
        // Sharing it out over everything involved brings them level without overshooting.
        let shares = lower.len() as f32 + 1.0;
        for (side, drop) in lower {
            let share = ((drop * CAPACITY as f32 / shares) as i32).max(1).min(left);
            if is_lake(basin, side) {
                *outcome.currents.entry(pos).or_default() += share;
                left -= share;
                continue;
            }
            let moved = share.min(room(basin, side).unwrap_or(0));
            if moved > 0 {
                give(basin, pos, side, moved, outcome);
                left -= moved;
            }
        }
    }

    // Holes in a lake heal over.
    if left >= CAPACITY * 3 / 4
        && SIDES.iter().filter(|&&side| is_lake(basin, pos + side)).count() >= 2
        && room(basin, below).is_none_or(|room| room == 0)
    {
        basin.join_lake(pos);
        outcome.wake(pos);
        return;
    }
    if left > 0 && left <= SHALLOW {
        if random() < SOAK_CHANCE {
            left -= 1;
        }
        outcome.awake.insert(pos);
    }
    if left != start {
        basin.set_amount(pos, left);
        outcome.wake(pos);
    }
}

/// How hard a current wears at the ground. Rising with its square, this makes the strongest
/// part of a stream dig in and gather the rest, while thin sheets do next to nothing.
fn force(current: i32) -> f32 {
    (current as f32 / STRONG_CURRENT).powi(2).min(1.5) * WASH_SPEED
}

/// Whether `block` is the last bit of soil over rock. Streams drop as much there as they
/// pick up, so their beds stay covered.
fn covers_rock(block: Block, below: Option<Block>) -> bool {
    block.is_loose() && below.is_none_or(|below| below.is_solid() && !below.is_loose())
}

/// Picks a block for the running water at `pos` to wear down, if any. `current` is how much
/// of it moved on in the last step. `carved` gives what's left where a block has been partly
/// carved away. `random` gives numbers from 0 to 1.
pub fn erode(
    pos: IVec3,
    current: i32,
    at: impl Fn(IVec3) -> Option<Block>,
    carved: impl Fn(IVec3) -> Option<Remains>,
    mut random: impl FnMut() -> f32,
) -> Option<IVec3> {
    if !matches!(at(pos)?, Block::Flow(_)) || current < WEAK_CURRENT {
        return None;
    }
    let mut wears = |target: IVec3, block: Block, speed: f32| {
        !covers_rock(block, at(target - IVec3::Y))
            && random() < (block.erosion_chance() * force(current) * speed).min(0.9)
    };

    // Water that runs over what's left of a block keeps working on that first.
    if let Some(remains) = carved(pos) {
        for side in SIDES {
            if has_room(at(pos + side)?) {
                return (pos.y > 0 && wears(pos, remains.block, 1.0)).then_some(pos);
            }
        }
        return None;
    }

    // The bed wears down only where the water has somewhere lower to run. That cuts
    // channels back upstream, and never drills a shaft straight down.
    let bed = pos - IVec3::Y;
    if bed.y > 0 {
        for side in SIDES {
            if has_room(at(bed + side)?) {
                if wears(bed, at(bed)?, 1.0) {
                    return Some(bed);
                }
                break;
            }
        }
    }
    // Thin walls holding the water back give way too.
    for side in SIDES {
        if at(pos + side * 2)? == Block::Air && wears(pos + side, at(pos + side)?, BANK_SPEED) {
            return Some(pos + side);
        }
    }
    None
}

/// Picks a block beside or just above the running water at `pos` whose edges crumble, if
/// any. Only a proper current undercuts its banks. `solid` gives the kind of block
/// somewhere, even if it's partly carved.
pub fn crumble(
    pos: IVec3,
    current: i32,
    solid: impl Fn(IVec3) -> Option<Block>,
    mut random: impl FnMut() -> f32,
) -> Option<IVec3> {
    if current < WEAK_CURRENT {
        return None;
    }
    let side = SIDES[(random() * 4.0) as usize % 4];
    let target = pos + side + IVec3::Y * ((random() * 3.0) as i32);
    let block = solid(target)?;
    let chance = block.erosion_chance() * force(current) * BANK_SPEED;
    let wears = target.y > 0 && !covers_rock(block, solid(target - IVec3::Y)) && random() < chance;
    wears.then_some(target)
}

fn has_room(block: Block) -> bool {
    matches!(block, Block::Air | Block::Flow(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small world with stone below y = 0 and air above, plus some changes.
    #[derive(Default)]
    struct Grid {
        blocks: HashMap<IVec3, Block>,
        carved: HashMap<IVec3, u64>,
    }

    impl Basin for Grid {
        fn block(&self, pos: IVec3) -> Option<Block> {
            let natural = if pos.y < 0 { Block::Stone } else { Block::Air };
            Some(self.blocks.get(&pos).copied().unwrap_or(natural))
        }

        fn solid_cells(&self, pos: IVec3) -> u64 {
            self.carved.get(&pos).copied().unwrap_or(0)
        }

        fn set_amount(&mut self, pos: IVec3, amount: i32) {
            assert!((0..=shape::capacity(self.solid_cells(pos))).contains(&amount));
            let block = if amount == 0 {
                Block::Air
            } else {
                Block::Flow(amount as u8)
            };
            self.blocks.insert(pos, block);
        }

        fn join_lake(&mut self, pos: IVec3) {
            self.blocks.insert(pos, Block::Water);
        }
    }

    impl Grid {
        /// Runs some steps with a fixed random number, and tells whether the water came
        /// to rest. With a high number, nothing soaks away.
        fn run(&mut self, steps: u32, random: f32) -> bool {
            let mut awake: HashSet<IVec3> = self.blocks.keys().copied().collect();
            for _ in 0..steps {
                let mut positions: Vec<IVec3> = awake.into_iter().collect();
                positions.sort_by_key(|pos| (pos.y, pos.x, pos.z));
                let outcome = step(self, &positions, || random);
                awake = outcome.awake;
                let is_soaking = random < SOAK_CHANCE && !awake.is_empty();
                if outcome.currents.is_empty() && !is_soaking {
                    return true;
                }
            }
            false
        }

        fn total(&self) -> i32 {
            self.blocks.values().map(|&block| amount(block)).sum()
        }

        /// A walled pit from x = 0 to `last`, open at the top.
        fn trough(last: i32, depth: i32) -> Self {
            let mut grid = Self::default();
            for x in -1..=last + 1 {
                for z in -1..=1 {
                    for y in 0..depth {
                        if x < 0 || x > last || z != 0 {
                            grid.blocks.insert(IVec3::new(x, y, z), Block::Stone);
                        }
                    }
                }
            }
            grid
        }
    }

    #[test]
    fn water_levels_out_without_getting_lost() {
        let mut grid = Grid::trough(3, 4);
        for y in 0..3 {
            grid.blocks.insert(IVec3::Y * y, Block::Flow(64));
        }
        assert!(grid.run(500, 1.0), "never came to rest");
        assert_eq!(grid.total(), 3 * 64);
        for x in 0..4 {
            let depth = amount(grid.block(IVec3::X * x).unwrap());
            assert!((44..=52).contains(&depth), "{depth} deep at {x}");
        }
    }

    #[test]
    fn springs_fill_hollows_and_spill_over() {
        // The far wall is one block high, and the rest two.
        let mut grid = Grid::trough(3, 2);
        grid.blocks.remove(&IVec3::new(4, 1, 0));
        grid.blocks.insert(IVec3::Y, Block::Water);
        grid.run(400, 1.0);
        assert_eq!(grid.block(IVec3::X * 2), Some(Block::Flow(64)));
        assert!(grid.block(IVec3::new(4, 1, 0)).unwrap().is_water(), "never spilled");
        assert!(grid.block(IVec3::X * 6).unwrap().is_water());
    }

    #[test]
    fn puddles_soak_away_but_pools_stay() {
        let mut grid = Grid::default();
        grid.blocks.insert(IVec3::ZERO, Block::Flow(64));
        grid.run(3000, 0.0);
        assert_eq!(grid.total(), 0);
        // Levels out at 32 in each half, which is too deep to soak away.
        let mut grid = Grid::trough(1, 2);
        grid.blocks.insert(IVec3::ZERO, Block::Flow(64));
        grid.run(3000, 0.0);
        assert!(grid.total() >= 60, "{} left", grid.total());
    }

    #[test]
    fn grooves_hold_water_up_to_their_edge() {
        // Both blocks of a trough have lost their top layer.
        let mut grid = Grid::trough(1, 2);
        grid.carved.insert(IVec3::ZERO, u64::MAX >> 16);
        grid.carved.insert(IVec3::X, u64::MAX >> 16);
        grid.blocks.insert(IVec3::ZERO, Block::Flow(16));
        grid.run(200, 1.0);
        assert_eq!(grid.total(), 16);
        let depths = [0, 1].map(|x| amount(grid.block(IVec3::X * x).unwrap()));
        assert!(depths.iter().all(|depth| (4..=12).contains(depth)), "{depths:?}");
        // Beyond a sill it stays dry until the water is above it.
        let mut grid = Grid::trough(1, 2);
        grid.carved.insert(IVec3::X, u64::MAX >> 16);
        grid.blocks.insert(IVec3::ZERO, Block::Flow(40));
        grid.run(200, 1.0);
        assert_eq!(grid.block(IVec3::ZERO), Some(Block::Flow(40)));
    }

    #[test]
    fn erosion_needs_a_current_and_somewhere_lower_to_run() {
        let bed = IVec3::new(0, 5, 0);
        let stream = bed + IVec3::Y;
        let mut grid = Grid::default();
        grid.blocks.insert(stream, Block::Flow(20));
        grid.blocks.insert(bed, Block::Dirt);
        for side in SIDES {
            grid.blocks.insert(bed + side, Block::Stone);
        }
        let none = |_| None;
        assert_eq!(erode(stream, 8, |p| grid.block(p), none, || 0.0), None);
        grid.blocks.insert(bed + IVec3::X, Block::Air);
        assert_eq!(erode(stream, 8, |p| grid.block(p), none, || 0.0), Some(bed));
        assert_eq!(erode(stream, 0, |p| grid.block(p), none, || 0.0), None);
        assert_eq!(erode(stream, 8, |p| grid.block(p), none, || 0.99), None);
        // The last layer over rock stays, so streams don't strip a beach bare.
        grid.blocks.insert(bed - IVec3::Y, Block::Stone);
        assert_eq!(erode(stream, 8, |p| grid.block(p), none, || 0.0), None);
        grid.blocks.insert(bed - IVec3::Y, Block::Dirt);
        assert_eq!(erode(stream, 8, |p| grid.block(p), none, || 0.0), Some(bed));
        // Once it's partly gone, the water that got into it carries on.
        grid.blocks.insert(bed, Block::Flow(8));
        let carved = |p| {
            (p == bed).then_some(Remains {
                block: Block::Dirt,
                cells: u64::MAX >> 8,
            })
        };
        assert_eq!(erode(bed, 8, |p| grid.block(p), carved, || 0.0), Some(bed));
    }
}
