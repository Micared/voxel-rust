//! How bodies of players and animals move through the world and bump into it.

use glam::{IVec3, Vec3};

use crate::{
    chunk::Block,
    shape::{self, CELLS, WHOLE},
};

/// Gap left between the body and whatever it bumps into.
const GAP: f32 = 0.001;
/// Longest distance moved between checks for blocks in the way. Has to be less than the
/// size of a cell of a carved block.
const MAX_STEP: f32 = 0.2;
/// Ledges up to this many cells high are walked up without jumping.
const LEDGE_CELLS: i32 = 2;

/// Seconds to get to the latest place that another computer told about. A bit more than the time
/// between those, so that nobody stops in between.
const GLIDE_TIME: f32 = 0.085;
/// Longer distances than this are jumped, in blocks.
const LONGEST_GLIDE: f32 = 12.0;

/// Moves smoothly between places that arrive one at a time.
pub struct Glide {
    from: Vec3,
    to: Vec3,
    progress: f32,
}

impl Glide {
    pub fn new(at: Vec3) -> Self {
        Self {
            from: at,
            to: at,
            progress: 1.0,
        }
    }

    fn at(&self) -> Vec3 {
        self.from.lerp(self.to, self.progress.min(1.0))
    }

    pub fn aim(&mut self, to: Vec3) {
        let now = self.at();
        self.from = if now.distance(to) > LONGEST_GLIDE { to } else { now };
        (self.to, self.progress) = (to, 0.0);
    }

    /// Moves on, and tells where that leads.
    pub fn step(&mut self, dt: f32) -> Vec3 {
        self.progress += dt / GLIDE_TIME;
        self.at()
    }
}

/// An upright box. In all of these functions, `space` looks up a block and which of its
/// cells are solid, and gives nothing where the world isn't loaded yet.
pub struct Body {
    /// Middle of the underside.
    pub position: Vec3,
    pub velocity: Vec3,
    pub on_ground: bool,
    /// How far the eyes still lag behind after stepping up a ledge.
    pub lag: f32,
    pub half_width: f32,
    pub height: f32,
    /// How high a ledge can be to get up without jumping, in cells.
    pub ledge: i32,
    /// Whether it falls up and stands on ceilings.
    pub is_upended: bool,
}

impl Body {
    pub fn new(position: Vec3, half_width: f32, height: f32) -> Self {
        Self {
            position,
            velocity: Vec3::ZERO,
            on_ground: false,
            lag: 0.0,
            half_width,
            height,
            ledge: LEDGE_CELLS,
            is_upended: false,
        }
    }

    /// Lowest and highest corners.
    pub fn corners(&self) -> (Vec3, Vec3) {
        let half = Vec3::new(self.half_width, 0.0, self.half_width);
        (self.position - half, self.position + half.with_y(self.height))
    }

    /// Whether the body is at least partly inside a block's space.
    pub fn touches(&self, block: IVec3) -> bool {
        let (first, last) = self.span();
        block.cmpge(first).all() && block.cmple(last).all()
    }

    /// Moves along each axis in turn, stopping at solid blocks. Tells whether something
    /// was in the way sideways.
    pub fn travel(
        &mut self,
        space: &impl Fn(IVec3) -> Option<(Block, u64)>,
        distance: Vec3,
        climbs: bool,
    ) -> bool {
        self.on_ground = false;
        let steps = (distance.abs().max_element() / MAX_STEP).ceil().max(1.0);
        let step = distance / steps;
        let mut bumped = false;
        for _ in 0..steps as u32 {
            for axis in [1, 0, 2] {
                // Set to zero once something is in the way.
                if step[axis] == 0.0 || self.velocity[axis] == 0.0 {
                    continue;
                }
                self.position[axis] += step[axis];
                if !self.is_blocked(space) {
                    continue;
                }
                if axis != 1 && self.on_ground && climbs && self.climb_ledge(space) {
                    continue;
                }
                // Back up against the cell that the leading side just entered.
                let cells = CELLS as f32;
                let (below, above) = if axis == 1 {
                    (0.0, self.height)
                } else {
                    (self.half_width, self.half_width)
                };
                self.position[axis] = if step[axis] > 0.0 {
                    ((self.position[axis] + above) * cells).floor() / cells - above - GAP
                } else {
                    (((self.position[axis] - below) * cells).floor() + 1.0) / cells + below + GAP
                };
                self.velocity[axis] = 0.0;
                if axis != 1 {
                    bumped = true;
                } else if (step.y < 0.0) != self.is_upended {
                    self.on_ground = true;
                }
            }
        }
        bumped
    }

    /// Steps up onto something low that's in the way, if there's room.
    fn climb_ledge(&mut self, space: &impl Fn(IVec3) -> Option<(Block, u64)>) -> bool {
        let start = self.position.y;
        for height in 1..=self.ledge {
            let rise = height as f32 / CELLS as f32;
            self.position.y = if self.is_upended { start - rise } else { start + rise };
            if !self.is_blocked(space) {
                self.lag += rise;
                return true;
            }
        }
        self.position.y = start;
        false
    }

    /// The first and last block positions the body reaches into.
    fn span(&self) -> (IVec3, IVec3) {
        let (low, high) = self.corners();
        (low.floor().as_ivec3(), high.floor().as_ivec3())
    }

    fn cells(&self) -> impl Iterator<Item = IVec3> + use<> {
        let (first, last) = self.span();
        (first.y..=last.y).flat_map(move |y| {
            (first.z..=last.z)
                .flat_map(move |z| (first.x..=last.x).map(move |x| IVec3::new(x, y, z)))
        })
    }

    pub fn is_loaded(&self, space: &impl Fn(IVec3) -> Option<(Block, u64)>) -> bool {
        self.cells().all(|pos| space(pos).is_some())
    }

    /// Whether anything solid is in the way. The edge of the loaded world counts.
    pub fn is_blocked(&self, space: &impl Fn(IVec3) -> Option<(Block, u64)>) -> bool {
        self.cells().any(|pos| match space(pos) {
            None | Some((_, WHOLE)) => true,
            Some((_, 0)) => false,
            Some((_, cells)) => self.hits_cells(pos, cells),
        })
    }

    /// Whether the body reaches into any of the solid cells of a carved block.
    fn hits_cells(&self, block: IVec3, cells: u64) -> bool {
        let cell_at = |point: Vec3| ((point - block.as_vec3()) * CELLS as f32).floor().as_ivec3();
        let (low, high) = self.corners();
        let (first, last) = (cell_at(low), cell_at(high));
        shape::all_cells()
            .filter(|cell| cell.cmpge(first).all() && cell.cmple(last).all())
            .any(|cell| cells & shape::bit(cell) != 0)
    }
}
