//! Finds the parts of the world that could be in sight, so hidden caves aren't drawn.
//!
//! Chunks are cut into sections. For each section it's known which of its sides are
//! connected by open space. Following those connections away from the camera reaches
//! everything that can be seen, and leaves out most of what can't.

use std::collections::VecDeque;

use glam::{IVec2, IVec3, Mat4, Vec3, Vec4};

use crate::chunk::{HEIGHT, SIZE};

pub const SECTION_HEIGHT: i32 = 16;
/// Number of sections in a chunk.
pub const SECTIONS: usize = (HEIGHT / SECTION_HEIGHT) as usize;

/// The sides of a section. Opposite ones are next to each other.
const SIDES: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// Which sides of a section can see each other. Holds six bits for every side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Links(u64);

impl Links {
    pub const ALL: Self = Self((1 << 36) - 1);

    /// Follows the open space in a section. `is_open` takes positions inside it.
    pub fn new(is_open: impl Fn(IVec3) -> bool) -> Self {
        let size = IVec3::new(SIZE, SECTION_HEIGHT, SIZE);
        let index = |p: IVec3| ((p.y * SIZE + p.z) * SIZE + p.x) as usize;
        let volume = (size.x * size.y * size.z) as usize;
        let mut waiting: Vec<bool> = Vec::with_capacity(volume);
        for y in 0..size.y {
            for z in 0..size.z {
                waiting.extend((0..size.x).map(|x| is_open(IVec3::new(x, y, z))));
            }
        }
        if waiting.iter().all(|&open| open) {
            return Self::ALL;
        }

        let mut links = 0;
        let mut stack = Vec::new();
        for first in 0..volume {
            if !waiting[first] {
                continue;
            }
            waiting[first] = false;
            let i = first as i32;
            stack.push(IVec3::new(i % SIZE, i / (SIZE * SIZE), i / SIZE % SIZE));
            // Sides that this pocket of open space touches.
            let mut touched = 0u64;
            while let Some(pos) = stack.pop() {
                for (side, step) in SIDES.into_iter().enumerate() {
                    let next = pos + step;
                    if next.cmplt(IVec3::ZERO).any() || next.cmpge(size).any() {
                        touched |= 1 << side;
                    } else if waiting[index(next)] {
                        waiting[index(next)] = false;
                        stack.push(next);
                    }
                }
            }
            for side in 0..6 {
                if touched >> side & 1 == 1 {
                    links |= touched << (side * 6);
                }
            }
        }
        Self(links)
    }

    fn connects(self, from: usize, to: usize) -> bool {
        self.0 >> (from * 6 + to) & 1 == 1
    }
}

/// Whether any of a box could show up in a view.
pub fn is_box_visible(view_projection: Mat4, min: Vec3, max: Vec3) -> bool {
    let corners: [Vec4; 8] = std::array::from_fn(|i| {
        let pick = |bit: usize, low: f32, high: f32| if i >> bit & 1 == 0 { low } else { high };
        let corner = Vec3::new(
            pick(0, min.x, max.x),
            pick(1, min.y, max.y),
            pick(2, min.z, max.z),
        );
        view_projection * corner.extend(1.0)
    });
    let all = |outside: fn(Vec4) -> bool| corners.iter().all(|&c| outside(c));
    !(all(|c| c.x < -c.w)
        || all(|c| c.x > c.w)
        || all(|c| c.y < -c.w)
        || all(|c| c.y > c.w)
        || all(|c| c.z < 0.0))
}

/// Chunks with something in sight from `eye`, nearest first, each with one bit for every
/// visible section. Looks at most `radius` chunks away. `links` describes a section by
/// chunk and number.
pub fn visible_sections(
    eye: Vec3,
    view_projection: Mat4,
    radius: i32,
    links: impl Fn(IVec2, usize) -> Links,
) -> Vec<(IVec2, u16)> {
    // One extra layer stands for all the air above the world.
    let layers = SECTIONS as i32 + 1;
    let width = radius * 2 + 1;
    let block = eye.floor().as_ivec3();
    let home = IVec2::new(block.x.div_euclid(SIZE), block.z.div_euclid(SIZE));
    let start = IVec3::new(
        radius,
        block.y.div_euclid(SECTION_HEIGHT).clamp(0, layers - 1),
        radius,
    );
    let chunk_at = |p: IVec3| home + IVec2::new(p.x, p.z) - radius;
    let column = |p: IVec3| (p.z * width + p.x) as usize;

    // Sides through which each section has been entered.
    let mut entered = vec![0u8; (width * width * layers) as usize];
    let mut masks = vec![0u16; (width * width) as usize];
    let mut order = Vec::new();
    let mut queue: VecDeque<(IVec3, Option<usize>)> = VecDeque::from([(start, None)]);
    while let Some((pos, entry)) = queue.pop_front() {
        let is_sky = pos.y == layers - 1;
        let chunk = chunk_at(pos);
        if !is_sky {
            let mask = &mut masks[column(pos)];
            if *mask == 0 {
                order.push(pos);
            }
            *mask |= 1 << pos.y;
        }
        let open = match entry {
            Some(_) if !is_sky => links(chunk, pos.y as usize),
            _ => Links::ALL,
        };
        for (side, step) in SIDES.into_iter().enumerate() {
            if entry.is_some_and(|entry| !open.connects(entry, side)) {
                continue;
            }
            // Lines of sight never turn back towards the camera.
            if (pos - start).dot(step) < 0 {
                continue;
            }
            let next = pos + step;
            // From below, there's nothing to see above the world.
            let top = if start.y == layers - 1 { layers } else { layers - 1 };
            if next.cmplt(IVec3::ZERO).any()
                || next.cmpge(IVec3::new(width, top, width)).any()
            {
                continue;
            }
            let through = side ^ 1;
            let seen = &mut entered[next.y as usize * (width * width) as usize + column(next)];
            if *seen >> through & 1 == 1 {
                continue;
            }
            if next.y < layers - 1 {
                let chunk = chunk_at(next);
                let min = IVec3::new(chunk.x * SIZE, next.y * SECTION_HEIGHT, chunk.y * SIZE);
                let max = min + IVec3::new(SIZE, SECTION_HEIGHT, SIZE);
                // Leaves sway a little way out of their section.
                let (min, max) = (min.as_vec3() - 0.1, max.as_vec3() + 0.1);
                if !is_box_visible(view_projection, min, max) {
                    continue;
                }
            }
            *seen |= 1 << through;
            queue.push_back((next, Some(through)));
        }
    }
    order
        .into_iter()
        .map(|pos| (chunk_at(pos), masks[column(pos)]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    #[test]
    fn links_follow_open_space() {
        assert_eq!(Links::new(|_| true), Links::ALL);
        assert_eq!(Links::new(|_| false), Links(0));
        // A tunnel along X, and a separate pit in the top.
        let links = Links::new(|p| (p.y == 3 && p.z == 9) || (p.y > 10 && p.x == 5 && p.z == 20));
        assert!(links.connects(0, 1) && links.connects(1, 0));
        assert!(!links.connects(0, 2) && !links.connects(2, 3) && links.connects(2, 2));
    }

    #[test]
    fn closed_caves_stay_hidden() {
        // Solid sections up to number 3, with open ones above.
        let look = |eye: Vec3, direction: Vec3, shaft: Option<IVec2>| {
            let camera = Camera::looking_at(eye, eye + direction);
            let links = |chunk, section| {
                if section > 3 || Some(chunk) == shaft {
                    Links::ALL
                } else {
                    Links(0)
                }
            };
            visible_sections(eye, camera.view_projection(1.6), 6, links)
        };
        let eye = Vec3::new(10.0, 70.0, 10.0);
        let ahead = Vec3::new(1.0, -0.5, 0.05);
        let find = |seen: &[(IVec2, u16)], chunk| {
            seen.iter().find(|(pos, _)| *pos == chunk).map_or(0, |(_, mask)| *mask)
        };
        let seen = look(eye, ahead, None);
        // The ground shows, but nothing underneath it does.
        assert_eq!(find(&seen, IVec2::new(1, 0)) & 0b1111, 0b1000);
        assert_eq!(find(&seen, IVec2::new(-2, 0)), 0);
        let seen = look(eye, ahead, Some(IVec2::new(1, 0)));
        assert!(find(&seen, IVec2::new(1, 0)) & 0b0100 != 0);
        // From high above the world as well.
        let seen = look(Vec3::new(10.0, 260.0, 10.0), Vec3::new(0.1, -1.0, 0.0), None);
        assert_eq!(find(&seen, IVec2::ZERO) & 0b1111, 0b1000);
    }
}
