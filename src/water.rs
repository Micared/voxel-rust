//! The rules for moving water. `Water` blocks are endless springs or lakes. `Flow` blocks
//! are running water, which exists only while something upstream keeps feeding it.

use glam::IVec3;

use crate::chunk::Block;

/// Strength of water straight from a spring, or that has just fallen. It weakens by one
/// for every block it runs along the flat, and falling restores it.
pub const FULL_STRENGTH: u8 = 8;

pub const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

/// What an empty or flowing position turns into next, or nothing if it stays the same.
/// `at` looks up blocks, returning nothing where the world isn't loaded.
pub fn next_state(pos: IVec3, at: impl Fn(IVec3) -> Option<Block>) -> Option<Block> {
    let current = at(pos)?;
    if !has_room(current) {
        return None;
    }

    let mut strength = 0;
    if at(pos + IVec3::Y)?.is_water() {
        strength = FULL_STRENGTH;
    } else {
        for side in SIDES {
            let neighbor = pos + side;
            let incoming = at(neighbor)?.water_strength().saturating_sub(1);
            if incoming > strength && spreads(neighbor, &at)? {
                strength = incoming;
            }
        }
    }

    let next = if strength == 0 {
        Block::Air
    } else {
        Block::Flow(strength)
    };
    (next != current).then_some(next)
}

/// Whether water here runs sideways instead of falling.
fn spreads(pos: IVec3, at: impl Fn(IVec3) -> Option<Block>) -> Option<bool> {
    if at(pos)? == Block::Water {
        return Some(true);
    }
    let below = pos - IVec3::Y;
    match at(below)? {
        Block::Air => Some(false),
        // A hole that's full to the brim carries water across, but a waterfall doesn't.
        Block::Flow(_) => {
            for side in SIDES {
                let beside = at(below + side)?;
                if has_room(beside) && beside.water_strength() < FULL_STRENGTH {
                    return Some(false);
                }
            }
            Some(true)
        }
        _ => Some(true),
    }
}

/// Picks a block for the running water at `pos` to wash away, if any.
/// `random` gives numbers from 0 to 1.
pub fn erode(
    pos: IVec3,
    at: impl Fn(IVec3) -> Option<Block>,
    mut random: impl FnMut() -> f32,
) -> Option<IVec3> {
    if !matches!(at(pos)?, Block::Flow(_)) {
        return None;
    }
    let mut washes_away = |target| Some(random() < at(target)?.erosion_chance());

    // The bed wears down only where the water has somewhere lower to run. That cuts
    // channels back upstream, and never drills a shaft straight down.
    let bed = pos - IVec3::Y;
    if bed.y > 0 {
        for side in SIDES {
            if has_room(at(bed + side)?) {
                if washes_away(bed)? {
                    return Some(bed);
                }
                break;
            }
        }
    }
    // Thin walls holding the water back give way too.
    for side in SIDES {
        if at(pos + side * 2)? == Block::Air && washes_away(pos + side)? {
            return Some(pos + side);
        }
    }
    None
}

fn has_room(block: Block) -> bool {
    matches!(block, Block::Air | Block::Flow(_))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    /// A small world with stone below y = 0 and air above, plus some changes.
    struct Grid(HashMap<IVec3, Block>);

    impl Grid {
        fn at(&self, pos: IVec3) -> Option<Block> {
            let natural = if pos.y < 0 { Block::Stone } else { Block::Air };
            Some(self.0.get(&pos).copied().unwrap_or(natural))
        }

        fn run(&mut self) {
            for _ in 0..60 {
                let mut changes = Vec::new();
                for y in -4..4 {
                    for z in -12..=12 {
                        for x in -12..=12 {
                            let pos = IVec3::new(x, y, z);
                            if let Some(next) = next_state(pos, |p| self.at(p)) {
                                changes.push((pos, next));
                            }
                        }
                    }
                }
                self.0.extend(changes);
            }
        }
    }

    #[test]
    fn water_spreads_and_dries_up() {
        let mut grid = Grid(HashMap::from([(IVec3::ZERO, Block::Water)]));
        grid.run();
        assert_eq!(grid.at(IVec3::X * 7), Some(Block::Flow(1)));
        assert_eq!(grid.at(IVec3::X * 8), Some(Block::Air));

        grid.0.insert(IVec3::ZERO, Block::Stone);
        grid.run();
        assert_eq!(grid.at(IVec3::X), Some(Block::Air));
        assert_eq!(grid.at(IVec3::X * 7), Some(Block::Air));
    }

    #[test]
    fn water_fills_a_hole_and_carries_on() {
        let hole = IVec3::new(2, -1, 0);
        let mut grid = Grid(HashMap::from([
            (IVec3::ZERO, Block::Water),
            (hole, Block::Air),
        ]));
        grid.run();
        assert_eq!(grid.at(hole), Some(Block::Flow(FULL_STRENGTH)));
        assert_eq!(grid.at(IVec3::X * 3), Some(Block::Flow(5)));
    }

    #[test]
    fn erosion_needs_somewhere_lower_to_run() {
        let bed = IVec3::new(0, 5, 0);
        let stream = bed + IVec3::Y;
        let mut grid = Grid(HashMap::from([
            (stream, Block::Flow(5)),
            (bed, Block::Dirt),
        ]));
        for side in SIDES {
            grid.0.insert(bed + side, Block::Stone);
        }
        assert_eq!(erode(stream, |p| grid.at(p), || 0.0), None);
        grid.0.insert(bed + IVec3::X, Block::Air);
        assert_eq!(erode(stream, |p| grid.at(p), || 0.0), Some(bed));
        assert_eq!(erode(stream, |p| grid.at(p), || 0.99), None);
    }
}
