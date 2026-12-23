//! Works out how far daylight and the glow of lava find their way through caves and under
//! overhangs.

use std::collections::VecDeque;

use glam::IVec3;

use crate::chunk::{Block, HEIGHT, SIZE};

/// Light level in the open. It drops by one with every step away from there.
const FULL: u8 = 15;
/// Furthest a changed block can affect the light, in blocks.
pub const REACH: i32 = FULL as i32 + 1;
/// Blocks looked at around the chunk, because light also comes in from next door.
pub const MARGIN: i32 = FULL as i32;
pub const WIDTH: i32 = SIZE + 2 * MARGIN;

const STEPS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// Light in and just around one chunk.
pub struct Light {
    levels: Vec<u8>,
    /// Everything from this height up is open air, with light of level `above`.
    top: i32,
    above: u8,
}

impl Light {
    /// Light from the blocks that `is_source` picks, which starts at a level of at most 15.
    /// `block` looks up a block by its position relative to the chunk, and `passes` tells
    /// whether light gets from there to the next block along a step. `top` has to be out of
    /// reach of the light.
    pub fn glow(
        is_source: impl Fn(IVec3) -> bool,
        level: u8,
        top: i32,
        block: impl Fn(IVec3) -> Block,
        passes: impl Fn(IVec3, IVec3) -> bool,
    ) -> Self {
        let mut light = Self {
            levels: vec![0; (WIDTH * WIDTH * top) as usize],
            top,
            above: 0,
        };
        let mut queue = VecDeque::new();
        for y in 0..top {
            for z in -MARGIN..SIZE + MARGIN {
                for x in -MARGIN..SIZE + MARGIN {
                    let pos = IVec3::new(x, y, z);
                    if is_source(pos) {
                        light.levels[index(pos)] = level;
                        queue.push_back(pos);
                    }
                }
            }
        }
        light.spread(queue, block, passes);
        light
    }

    /// Light from the sky. Everything from the height `top` up has to be air.
    pub fn daylight(
        top: i32,
        block: impl Fn(IVec3) -> Block,
        passes: impl Fn(IVec3, IVec3) -> bool,
    ) -> Self {
        let mut light = Self {
            levels: vec![0; (WIDTH * WIDTH * top) as usize],
            top,
            above: FULL,
        };

        // Straight down from the sky at full strength. `floors` holds the lowest lit
        // height of each column.
        let mut floors = vec![top; (WIDTH * WIDTH) as usize];
        let column = |x: i32, z: i32| ((z + MARGIN) * WIDTH + x + MARGIN) as usize;
        let span = -MARGIN..SIZE + MARGIN;
        for z in span.clone() {
            for x in span.clone() {
                let floor = &mut floors[column(x, z)];
                while *floor > 0
                    && block(IVec3::new(x, *floor - 1, z)).is_see_through()
                    && passes(IVec3::new(x, *floor, z), IVec3::NEG_Y)
                {
                    *floor -= 1;
                    light.levels[index(IVec3::new(x, *floor, z))] = FULL;
                }
            }
        }

        // From there it spreads into the shade, starting next to anything unlit.
        let mut queue = VecDeque::new();
        for z in span.clone() {
            for x in span.clone() {
                let floor = floors[column(x, z)];
                let highest = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .into_iter()
                    .map(|(dx, dz)| (x + dx, z + dz))
                    .filter(|(x, z)| span.contains(x) && span.contains(z))
                    .map(|(x, z)| floors[column(x, z)])
                    .fold(floor + 1, i32::max);
                queue.extend((floor..highest.min(top)).map(|y| IVec3::new(x, y, z)));
            }
        }
        light.spread(queue, block, passes);
        light
    }

    /// Carries light onwards from the queued positions, losing one level per step.
    fn spread(
        &mut self,
        mut queue: VecDeque<IVec3>,
        block: impl Fn(IVec3) -> Block,
        passes: impl Fn(IVec3, IVec3) -> bool,
    ) {
        while let Some(pos) = queue.pop_front() {
            let next_level = self.levels[index(pos)] - 1;
            if next_level == 0 {
                continue;
            }
            for step in STEPS {
                let next = pos + step;
                if next.y < self.top
                    && contains(next)
                    && self.levels[index(next)] < next_level
                    && lets_light_through(block(next))
                    && passes(pos, step)
                {
                    self.levels[index(next)] = next_level;
                    queue.push_back(next);
                }
            }
        }
    }

    /// Light from 0 to 1, at most one step outside the chunk.
    pub fn get(&self, pos: IVec3) -> f32 {
        if pos.y >= self.top {
            return self.above as f32 / FULL as f32;
        }
        if !contains(pos) {
            return 0.0;
        }
        self.levels[index(pos)] as f32 / FULL as f32
    }
}

pub fn lets_light_through(block: Block) -> bool {
    block.is_see_through() || block.is_leaves() || block == Block::Ice
}

fn contains(pos: IVec3) -> bool {
    let span = -MARGIN..SIZE + MARGIN;
    span.contains(&pos.x) && (0..HEIGHT).contains(&pos.y) && span.contains(&pos.z)
}

/// Where a block in or just around the chunk goes in a list of all of them.
pub fn index(pos: IVec3) -> usize {
    ((pos.y * WIDTH + pos.z + MARGIN) * WIDTH + pos.x + MARGIN) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daylight_fades_inside_a_tunnel() {
        // Solid ground up to 50, with a shaft at x = 0 and a tunnel leading off it.
        let block = |pos: IVec3| {
            let is_shaft = pos.x == 0 && pos.z == 5 && pos.y >= 20;
            let is_tunnel = pos.x >= 0 && pos.z == 5 && pos.y == 20;
            if pos.y > 50 || is_shaft || is_tunnel {
                Block::Air
            } else {
                Block::Stone
            }
        };
        let light = Light::daylight(60, block, |_, _| true);
        assert_eq!(light.get(IVec3::new(8, 51, 8)), 1.0);
        assert_eq!(light.get(IVec3::new(0, 20, 5)), 1.0);
        assert_eq!(light.get(IVec3::new(5, 20, 5)), 10.0 / 15.0);
        assert_eq!(light.get(IVec3::new(20, 20, 5)), 0.0);
        assert_eq!(light.get(IVec3::new(5, 21, 5)), 0.0);
        // Something thin across the shaft shuts the light out.
        let light = Light::daylight(60, block, |from, step| from.y != 30 || step.y == 0);
        assert_eq!(light.get(IVec3::new(0, 30, 5)), 1.0);
        assert_eq!(light.get(IVec3::new(0, 29, 5)), 0.0);
    }
}
