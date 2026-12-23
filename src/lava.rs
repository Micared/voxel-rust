//! The rules for moving lava. Its volume never grows, and how fast it runs follows from its
//! weight, its thickness, the slope and its temperature, with the formula that volcanologists
//! use for real flows (Bingham's, for liquids that only move when pushed hard enough).
//! Cooling makes it thicker by orders of magnitude, so it piles up into steep fronts, and
//! runs on between banks that have already set.

use std::collections::HashSet;

use glam::IVec3;

use crate::{
    chunk::Block,
    shape,
    water::{Basin, CAPACITY, SIDES},
};

/// Weight of a cubic metre of molten basalt, in newtons.
const WEIGHT: f32 = 25_500.0;
/// The fastest that rivers of lava have been seen to run, in blocks per second.
const TOP_SPEED: f32 = 9.0;
/// Less than this clings to the ground, even at an edge.
const FILM: i32 = 3;
/// Parts of a block that move in a step at the least, on average, where any can.
const LEAST_MOVE: f32 = 0.1;

/// How strongly lava resists flowing at a temperature, in pascal seconds. Water has 0.001,
/// honey about 10, and fresh basalt about 100.
fn viscosity(temperature: f32) -> f32 {
    10f32.powf(-2.5 + 3600.0 / (temperature.max(650.0) - 400.0))
}

/// How hard it has to be pushed before it moves at all, in pascals.
fn yield_strength(temperature: f32) -> f32 {
    400.0 * 10f32.powf(0.006 * (1200.0 - temperature))
}

/// Blocks of lava that cross into a neighbour per second, if it moves at all. `depth` is how
/// thick it is and `drop` is how much lower it is over there, in blocks.
fn flux(depth: f32, drop: f32, temperature: f32) -> Option<f32> {
    let slope = drop / (1.0 + drop * drop).sqrt();
    let stress = WEIGHT * depth * slope;
    let resisted = yield_strength(temperature) / stress;
    if resisted >= 1.0 {
        return None;
    }
    let sheared = 1.0 - 1.5 * resisted + 0.5 * resisted.powi(3);
    let speed = stress * depth / (3.0 * viscosity(temperature)) * sheared;
    Some(speed.min(TOP_SPEED) * depth)
}
/// Somewhere that lava can run.
pub trait Bed: Basin {
    fn temperature(&self, pos: IVec3) -> f32;
    /// Changes the amount of lava in a position that has room for it.
    fn set_lava(&mut self, pos: IVec3, amount: i32, temperature: f32);
}

fn amount(bed: &impl Bed, pos: IVec3) -> i32 {
    bed.block(pos).map_or(0, Block::lava_amount)
}

/// How much more lava fits somewhere, or nothing if it can't get in at all. Running water
/// boils away before it.
fn room(bed: &impl Bed, pos: IVec3) -> Option<i32> {
    let is_open = |&block: &Block| matches!(block, Block::Air | Block::Flow(_)) || block.is_lava();
    let block = bed.block(pos).filter(is_open)?;
    Some(shape::capacity(bed.solid_cells(pos)) - block.lava_amount())
}

fn falls_through(bed: &impl Bed, pos: IVec3) -> bool {
    let below = bed.solid_cells(pos - IVec3::Y);
    shape::passes(bed.solid_cells(pos), below, IVec3::NEG_Y)
}

/// Moves the lava at some positions by one step of some seconds. Lower ones should come first.
/// `random` gives numbers from 0 to 1. Gives the positions to look at in the next step.
pub fn step(
    bed: &mut impl Bed,
    positions: &[IVec3],
    seconds: f32,
    mut random: impl FnMut() -> f32,
) -> HashSet<IVec3> {
    let mut awake = HashSet::new();
    // Lava that arrives during this step waits for the next, or it would run faster in the
    // direction that the positions happen to be sorted in.
    let before: Vec<i32> = positions.iter().map(|&pos| amount(bed, pos)).collect();
    for (&pos, before) in positions.iter().zip(before) {
        let now = amount(bed, pos);
        let ready = before.min(now);
        if ready == 0 {
            continue;
        }
        let temperature = bed.temperature(pos);
        let mut moved = 0;
        let below = pos - IVec3::Y;
        if falls_through(bed, pos)
            && let Some(room) = room(bed, below)
        {
            moved += give(bed, below, room.min(ready), temperature, &mut awake);
        }
        if moved < ready {
            let left = ready - moved;
            moved += spread(bed, pos, left, temperature, seconds, &mut random, &mut awake);
        }
        if moved > 0 {
            bed.set_lava(pos, now - moved, temperature);
            wake(&mut awake, pos);
        }
    }
    awake
}

/// Adds a splash of lava that came from elsewhere. What doesn't fit goes on top.
pub fn splash(bed: &mut impl Bed, pos: IVec3, amount: i32, temperature: f32) {
    let mut left = amount;
    let mut awake = HashSet::new();
    for pos in [pos, pos + IVec3::Y] {
        let space = room(bed, pos).unwrap_or(0);
        left -= give(bed, pos, left.min(space), temperature, &mut awake);
    }
}
fn wake(awake: &mut HashSet<IVec3>, pos: IVec3) {
    awake.extend([pos, pos + IVec3::Y, pos - IVec3::Y]);
    awake.extend(SIDES.map(|side| pos + side));
}

/// Mixes some lava into a position, and tells how much that was.
fn give(
    bed: &mut impl Bed,
    to: IVec3,
    moved: i32,
    temperature: f32,
    awake: &mut HashSet<IVec3>,
) -> i32 {
    if moved <= 0 {
        return 0;
    }
    let before = amount(bed, to);
    let total = before + moved;
    let heat = bed.temperature(to) * before as f32 + temperature * moved as f32;
    bed.set_lava(to, total, heat / total as f32);
    wake(awake, to);
    moved
}

/// Lets lava run to wherever it's lower, and tells how much left.
fn spread(
    bed: &mut impl Bed,
    pos: IVec3,
    amount_here: i32,
    temperature: f32,
    seconds: f32,
    random: &mut impl FnMut() -> f32,
    awake: &mut HashSet<IVec3>,
) -> i32 {
    let cells = bed.solid_cells(pos);
    let surface = shape::surface(cells, amount_here);
    let floor = shape::surface(cells, 0);
    // Neighbours to give lava to, with how much would run there in this step, and the most
    // that can before they're level, or nothing at an edge. In parts of a block.
    let mut lower: Vec<(IVec3, f32, Option<f32>)> = Vec::with_capacity(4);
    for step in SIDES {
        let side = pos + step;
        let (Some(space), Some(sill)) = (
            room(bed, side),
            shape::sill(cells, bed.solid_cells(side), step),
        ) else {
            continue;
        };
        let level = shape::surface(bed.solid_cells(side), amount(bed, side)).max(sill);
        let mut drop = surface - level;
        let depth = surface - floor.max(sill);
        if space <= 0 || drop <= 0.0 || depth <= 0.0 {
            continue;
        }
        let below = side - IVec3::Y;
        let is_edge = falls_through(bed, side) && room(bed, below).is_some_and(|room| room > 0);
        let most = if is_edge {
            // The slope goes on down there.
            drop += 1.0 - shape::surface(bed.solid_cells(below), amount(bed, below));
            None
        } else {
            Some(drop * CAPACITY as f32)
        };
        if let Some(flux) = flux(depth, drop, temperature) {
            let runs = (flux * seconds * CAPACITY as f32).max(LEAST_MOVE);
            lower.push((side, runs, most));
        }
    }
    let shares = lower.len() as f32 + 1.0;
    let mut left = amount_here;
    for (side, runs, most) in lower {
        let (runs, spare) = match most {
            Some(most) => (runs.min(most / shares), left),
            None => (runs, left - FILM),
        };
        // Slow lava moves a little now and then, which comes to the right speed on average.
        let share = (runs + random()).floor() as i32;
        if share == 0 {
            awake.insert(pos);
            continue;
        }
        let moved = share.min(spare).min(room(bed, side).unwrap_or(0));
        left -= give(bed, side, moved, temperature, awake);
    }
    amount_here - left
}
#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::world::next_random;

    /// Stone below y = 0 and air above, plus some changes.
    struct Grid {
        blocks: HashMap<IVec3, Block>,
        temperature: f32,
    }

    impl Basin for Grid {
        fn block(&self, pos: IVec3) -> Option<Block> {
            let natural = if pos.y < 0 { Block::Stone } else { Block::Air };
            Some(self.blocks.get(&pos).copied().unwrap_or(natural))
        }

        fn solid_cells(&self, _pos: IVec3) -> u64 {
            0
        }

        fn set_amount(&mut self, _pos: IVec3, _amount: i32) {}

        fn join_lake(&mut self, _pos: IVec3) {}
    }

    impl Bed for Grid {
        fn temperature(&self, _pos: IVec3) -> f32 {
            self.temperature
        }

        fn set_lava(&mut self, pos: IVec3, amount: i32, _temperature: f32) {
            assert!((0..=CAPACITY).contains(&amount));
            self.blocks.insert(pos, Block::lava(amount));
        }
    }

    impl Grid {
        fn new(height: i32, temperature: f32) -> Self {
            let blocks = (0..height).map(|y| (IVec3::Y * y, Block::Lava));
            Self {
                blocks: blocks.collect(),
                temperature,
            }
        }

        /// Runs until everything is at rest.
        fn settle(&mut self) {
            let mut awake: HashSet<IVec3> = self.blocks.keys().copied().collect();
            let mut random = 12345;
            for _ in 0..30_000 {
                let mut positions: Vec<IVec3> = awake.into_iter().collect();
                positions.sort_by_key(|pos| (pos.y, pos.x, pos.z));
                awake = step(self, &positions, 0.15, || next_random(&mut random));
                if awake.is_empty() {
                    return;
                }
            }
            panic!("never came to rest");
        }

        /// How much there is, and how many blocks it covers.
        fn total(&self) -> (i32, usize) {
            let amounts = self.blocks.values().map(|block| block.lava_amount());
            (amounts.clone().sum(), amounts.filter(|&amount| amount > 0).count())
        }
    }

    #[test]
    fn hot_lava_spreads_further_and_none_is_lost() {
        let covered = [1200.0, 950.0].map(|temperature| {
            let mut grid = Grid::new(6, temperature);
            grid.settle();
            let (total, covered) = grid.total();
            assert_eq!(total, 6 * CAPACITY);
            covered
        });
        println!("covers {} blocks when hot, {} when stiff", covered[0], covered[1]);
        assert!(covered[0] > covered[1] * 3 / 2 && covered[1] > 6);
    }

    #[test]
    fn it_runs_like_real_basalt() {
        // A metre of fresh lava on a gentle slope runs like a river, at its top speed.
        assert_eq!(flux(1.0, 0.3, 1200.0), Some(TOP_SPEED));
        // Colder lava creeps, a thin sheet hardly moves, and a thin cold one stays put.
        let creeping = flux(1.0, 0.3, 950.0);
        assert!(creeping.is_none_or(|flux| flux < 0.2), "{creeping:?}");
        let steep = flux(1.0, 1.0, 950.0).unwrap();
        let hot = flux(1.0, 1.0, 1100.0).unwrap();
        println!("on a steep slope: {steep} at 950 degrees, {hot} at 1100");
        assert!(steep > 0.01 && hot > steep * 5.0);
        assert!(flux(0.1, 0.1, 1200.0).is_none() && flux(0.4, 0.5, 900.0).is_none());
    }

    #[test]
    fn it_spreads_the_same_in_every_direction() {
        let mut grid = Grid::new(6, 1200.0);
        grid.settle();
        let sum = |step: IVec3| -> i32 {
            let blocks = grid.blocks.iter();
            let ahead = blocks.filter(|(pos, _)| pos.dot(step) > 0);
            ahead.map(|(_, block)| block.lava_amount()).sum()
        };
        let sums = SIDES.map(sum);
        println!("towards each side: {sums:?}");
        assert!(sums.iter().max().unwrap() * 3 < sums.iter().min().unwrap() * 4);
    }

    #[test]
    fn it_runs_over_edges_and_fills_pits() {
        let mut grid = Grid::new(1, 1200.0);
        for y in 1..=3 {
            grid.blocks.insert(IVec3::new(1, -y, 0), Block::Air);
        }
        grid.blocks.insert(IVec3::X * 2, Block::Stone);
        grid.settle();
        let (total, _) = grid.total();
        assert_eq!(total, CAPACITY);
        // The rest spreads out over the other three sides, and stays there.
        let in_pit = amount(&grid, IVec3::new(1, -3, 0));
        assert!(in_pit > 12, "only {in_pit} got to the bottom");
    }
}
