//! Blocks that are partly carved away. Each is made of small cells, four along every edge.
//!
//! In a chunk, the position of a carved block holds whatever fills the hollow part, which
//! is air or water. What's left of the solid part is kept separately.

use glam::IVec3;

use crate::chunk::Block;

/// Number of cells along the edge of a block.
pub const CELLS: i32 = 4;
/// Every cell of a block that hasn't been carved.
pub const WHOLE: u64 = u64::MAX;
/// One side of a block that is entirely covered.
const COVERED: u16 = u16::MAX;
/// Number of cells that water washes away at once.
const WASHED_CELLS: usize = 8;
/// Number that crumble off a river bank at once, and how many always stay, so that banks
/// become slopes without disappearing.
const CRUMBLED_CELLS: usize = 4;
const BANK_CELLS: u32 = 36;

/// What's left of a carved block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remains {
    pub block: Block,
    /// One bit for every cell that is still there.
    pub cells: u64,
}

/// The bit of a cell, by its position in the block.
pub fn bit(cell: IVec3) -> u64 {
    1 << ((cell.y * CELLS + cell.z) * CELLS + cell.x)
}

pub fn all_cells() -> impl Iterator<Item = IVec3> {
    let volume = CELLS * CELLS * CELLS;
    (0..volume).map(|i| IVec3::new(i % CELLS, i / (CELLS * CELLS), i / CELLS % CELLS))
}

fn is_inside(cell: IVec3) -> bool {
    cell.cmpge(IVec3::ZERO).all() && cell.cmplt(IVec3::splat(CELLS)).all()
}

/// Which cells cover the side that `normal` points to. Opposite sides use the same order,
/// so those of two neighbours can be compared.
fn side(cells: u64, normal: IVec3) -> u16 {
    let (u, v) = match normal.abs() {
        IVec3::X => (IVec3::Y, IVec3::Z),
        IVec3::Y => (IVec3::X, IVec3::Z),
        _ => (IVec3::X, IVec3::Y),
    };
    let corner = normal.max(IVec3::ZERO) * (CELLS - 1);
    (0..CELLS * CELLS)
        .filter(|i| cells & bit(corner + u * (i % CELLS) + v * (i / CELLS)) != 0)
        .fold(0, |covered, i| covered | 1 << i)
}

/// Whether light and water can get from one block to the next one along `step`.
pub fn passes(from: u64, to: u64, step: IVec3) -> bool {
    side(from, step) | side(to, -step) != COVERED
}

/// How much water fits around the solid cells of a block, which is one part per cell.
pub fn capacity(cells: u64) -> i32 {
    cells.count_zeros() as i32
}

/// Height that an amount of water comes up to, from 0 to 1. The hollow part fills from the
/// bottom up, so without any water this is the height of its floor.
pub fn surface(cells: u64, amount: i32) -> f32 {
    let mut left = amount;
    for y in 0..CELLS {
        let open = (cells >> (y * 16) & 0xFFFF).count_zeros() as i32 - 48;
        if open == 0 {
            continue;
        }
        if left <= open {
            return (y as f32 + left as f32 / open as f32) / CELLS as f32;
        }
        left -= open;
    }
    1.0
}

/// Height that water has to reach to get into the next block along `step`, from 0 to 1, or
/// nothing if there's no gap between the two.
pub fn sill(from: u64, to: u64, step: IVec3) -> Option<f32> {
    if from == 0 && to == 0 {
        return Some(0.0);
    }
    let covered = side(from, step) | side(to, -step);
    let is_open = |i: i32| covered >> i & 1 == 0;
    (0..CELLS * CELLS)
        .filter(|&i| is_open(i))
        // Height is the first direction along the sides that point to X, and the second
        // along those that point to Z.
        .map(|i| if step.x != 0 { i % CELLS } else { i / CELLS })
        .min()
        .map(|y| y as f32 / CELLS as f32)
}

/// Whether carving opens up a side that was covered.
pub fn opens_side(before: u64, after: u64) -> bool {
    [IVec3::X, IVec3::Y, IVec3::Z]
        .into_iter()
        .flat_map(|axis| [axis, -axis])
        .any(|normal| side(before, normal) == COVERED && side(after, normal) != COVERED)
}

/// Picks the cells that running water takes off a block. The most exposed ones go first,
/// so edges get rounded. `is_open` tells whether a cell just outside the block is empty.
pub fn wash(
    cells: u64,
    is_open: impl Fn(IVec3) -> bool,
    random: impl FnMut() -> f32,
) -> u64 {
    if cells.count_ones() as usize <= WASHED_CELLS {
        return cells;
    }
    most_exposed(cells, 1, WASHED_CELLS, is_open, random)
}

/// Picks the cells that fall off the edges of a block beside running water.
pub fn crumble(
    cells: u64,
    is_open: impl Fn(IVec3) -> bool,
    random: impl FnMut() -> f32,
) -> u64 {
    let spare = cells.count_ones().saturating_sub(BANK_CELLS) as usize;
    most_exposed(cells, 2, spare.min(CRUMBLED_CELLS), is_open, random)
}

/// Picks up to `count` cells that have at least `least` open sides.
fn most_exposed(
    cells: u64,
    least: usize,
    count: usize,
    is_open: impl Fn(IVec3) -> bool,
    mut random: impl FnMut() -> f32,
) -> u64 {
    let mut exposed: Vec<(f32, u64)> = all_cells()
        .filter(|&cell| cells & bit(cell) != 0)
        .filter_map(|cell| {
            let open_sides = [IVec3::X, IVec3::Y, IVec3::Z]
                .into_iter()
                .flat_map(|axis| [cell + axis, cell - axis])
                .filter(|&next| {
                    if is_inside(next) {
                        cells & bit(next) == 0
                    } else {
                        is_open(next)
                    }
                })
                .count();
            (open_sides >= least).then(|| (open_sides as f32 + random() * 1.5, bit(cell)))
        })
        .collect();
    exposed.sort_by(|a, b| b.0.total_cmp(&a.0));
    exposed
        .iter()
        .take(count)
        .fold(0, |washed, (_, cell)| washed | cell)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grooves_let_things_through_only_where_they_meet() {
        assert!(!passes(WHOLE, 0, IVec3::X));
        // A groove along X at the top of a block.
        let groove = all_cells()
            .filter(|cell| cell.y == 3 && cell.z == 1)
            .fold(WHOLE, |cells, cell| cells & !bit(cell));
        assert!(passes(groove, 0, IVec3::X) && passes(0, groove, IVec3::X));
        assert!(passes(groove, groove, IVec3::X) && passes(groove, 0, IVec3::Y));
        assert!(!passes(groove, 0, IVec3::Z) && !passes(groove, 0, IVec3::NEG_Y));
        // The same groove one cell over doesn't line up.
        let beside = all_cells()
            .filter(|cell| cell.y == 3 && cell.z == 2)
            .fold(WHOLE, |cells, cell| cells & !bit(cell));
        assert!(!passes(groove, beside, IVec3::X));
        assert!(opens_side(WHOLE, groove) && !opens_side(groove, groove));
    }

    #[test]
    fn water_rises_around_solid_cells() {
        assert_eq!(surface(0, 16), 0.25);
        // The lower half is solid, and so is most of the third layer.
        let cells = (1 << 32) - 1 | 0x0FFF << 32;
        assert_eq!(capacity(cells), 20);
        assert_eq!(surface(cells, 0), 0.5);
        assert_eq!(surface(cells, 2), 0.625);
        assert_eq!(surface(cells, 12), 0.875);
        for step in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
            assert_eq!(sill(0, 0, step), Some(0.0));
            assert_eq!(sill((1 << 32) - 1, 0, step), Some(0.5));
            assert_eq!(sill(0, (1 << 48) - 1, step), Some(0.75));
            assert_eq!(sill(0, WHOLE, step), None);
        }
    }

    #[test]
    fn water_rounds_off_edges_first() {
        // Only the top and one side are open.
        let is_open = |cell: IVec3| cell.y == CELLS || cell.x == CELLS;
        let washed = wash(WHOLE, is_open, || 0.5);
        assert_eq!(washed.count_ones() as usize, WASHED_CELLS);
        let edge = all_cells().filter(|cell| cell.y == 3 && cell.x == 3);
        assert!(edge.into_iter().all(|cell| washed & bit(cell) != 0));
        // It takes all of the block in the end.
        let (mut cells, mut rounds) = (WHOLE, 0);
        while cells != 0 {
            cells &= !wash(cells, is_open, || 0.5);
            rounds += 1;
        }
        assert_eq!(rounds, 8);
    }

    #[test]
    fn banks_crumble_into_slopes_and_stay() {
        let is_open = |cell: IVec3| cell.y == CELLS || cell.x == CELLS;
        let mut cells = WHOLE;
        for _ in 0..50 {
            cells &= !crumble(cells, is_open, || 0.5);
        }
        assert_eq!(cells.count_ones(), BANK_CELLS);
        // A flat face has no edges to lose.
        assert_eq!(crumble(WHOLE, |cell| cell.y == CELLS, || 0.5), 0);
    }
}
