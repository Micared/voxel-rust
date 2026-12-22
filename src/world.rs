use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

use glam::{IVec2, IVec3, Vec3};

use crate::{
    chunk::{Block, Chunk, HEIGHT, SIZE},
    mesh::{MeshData, Neighborhood},
    terrain::Terrain,
    water::{self, SIDES},
};

/// How far you can see, in chunks.
const VIEW_RADIUS: i32 = 12;
/// The same in blocks.
pub const VIEW_DISTANCE: f32 = (VIEW_RADIUS * SIZE) as f32;
/// Drawing a chunk needs the eight around it, so blocks load further out.
const LOAD_RADIUS: i32 = VIEW_RADIUS + 2;
/// Unloading happens further out still, so hovering on a border doesn't reload chunks.
const KEEP_RADIUS: i32 = LOAD_RADIUS + 2;
/// Finished jobs handled per frame, to keep the frame rate steady.
const MAX_RESULTS_PER_FRAME: usize = 16;

/// How far away blocks can be dug or placed.
const REACH: f32 = 12.0;
/// Seconds between steps of running water.
const FLOW_INTERVAL: f32 = 0.2;
/// Seconds between chances for running water to wash blocks away.
const EROSION_INTERVAL: f32 = 1.0;

/// The block a ray ran into.
struct Hit {
    pos: IVec3,
    /// Direction of the face that was hit, or zero if the ray began inside the block.
    normal: IVec3,
}

/// A change the renderer needs to make.
pub enum MeshUpdate {
    Upload(IVec2, MeshData),
    Remove(IVec2),
}

enum JobResult {
    Generated(IVec2, Chunk),
    Meshed(IVec2, MeshData),
}

/// Keeps the chunks around the viewer loaded, doing the heavy work on background threads.
pub struct World {
    terrain: Terrain,
    chunks: HashMap<IVec2, Arc<Chunk>>,
    /// Every changed block by chunk, so changes outlive the chunk being unloaded.
    edits: HashMap<IVec2, HashMap<IVec3, Block>>,
    /// Positions where water might be about to change.
    unsettled: HashSet<IVec3>,
    /// Every loaded block of running water.
    flowing: HashSet<IVec3>,
    flow_timer: f32,
    erosion_timer: f32,
    random: u32,
    /// Chunks whose mesh is out of date.
    dirty: HashSet<IVec2>,
    meshed: HashSet<IVec2>,
    generating: HashSet<IVec2>,
    meshing: HashSet<IVec2>,
    /// Every chunk offset within the load radius, nearest first.
    offsets: Vec<IVec2>,
    max_jobs: usize,
    sender: Sender<JobResult>,
    receiver: Receiver<JobResult>,
}

impl World {
    pub fn new(seed: u32) -> Self {
        let mut offsets: Vec<IVec2> = (-LOAD_RADIUS..=LOAD_RADIUS)
            .flat_map(|x| (-LOAD_RADIUS..=LOAD_RADIUS).map(move |z| IVec2::new(x, z)))
            .filter(|&offset| within(offset, LOAD_RADIUS))
            .collect();
        offsets.sort_by_key(|offset| offset.length_squared());

        let (sender, receiver) = mpsc::channel();
        Self {
            terrain: Terrain::new(seed),
            chunks: HashMap::new(),
            edits: HashMap::new(),
            unsettled: HashSet::new(),
            flowing: HashSet::new(),
            flow_timer: 0.0,
            erosion_timer: 0.0,
            // Xorshift can't start from zero.
            random: seed | 1,
            dirty: HashSet::new(),
            meshed: HashSet::new(),
            generating: HashSet::new(),
            meshing: HashSet::new(),
            offsets,
            max_jobs: rayon::current_num_threads() * 2,
            sender,
            receiver,
        }
    }

    /// Height of the natural ground at world position `x`, `z`.
    pub fn surface(&self, x: i32, z: i32) -> i32 {
        self.terrain.surface(x, z)
    }

    /// A dry spot to begin at, just above the ground.
    pub fn start(&self) -> Vec3 {
        let spot = self.terrain.start();
        IVec3::new(spot.x, self.surface(spot.x, spot.y) + 1, spot.y).as_vec3()
    }

    /// Removes the block being looked at.
    pub fn dig(&mut self, eye: Vec3, direction: Vec3) {
        if let Some(hit) = self.raycast(eye, direction)
            // The bottom layer stays, so nobody digs a hole out of the world.
            && hit.pos.y > 0
        {
            self.set_block(hit.pos, Block::Air);
        }
    }

    /// Adds a block against the face being looked at.
    pub fn place(&mut self, eye: Vec3, direction: Vec3, block: Block) {
        if let Some(hit) = self.raycast(eye, direction) {
            let pos = hit.pos + hit.normal;
            let is_free = self.block(pos).is_some_and(Block::is_see_through);
            if is_free && pos != eye.floor().as_ivec3() {
                self.set_block(pos, block);
            }
        }
    }

    /// The block at a world position, or nothing if that chunk isn't loaded.
    fn block(&self, pos: IVec3) -> Option<Block> {
        if !(0..HEIGHT).contains(&pos.y) {
            return Some(Block::Air);
        }
        let (chunk_pos, local) = split(pos);
        Some(self.chunks.get(&chunk_pos)?.get(local))
    }

    fn set_block(&mut self, pos: IVec3, block: Block) {
        if !(0..HEIGHT).contains(&pos.y) {
            return;
        }
        let (chunk_pos, local) = split(pos);
        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            return;
        };
        Arc::make_mut(chunk).set(local, block);
        self.edits.entry(chunk_pos).or_default().insert(local, block);
        if matches!(block, Block::Flow(_)) {
            self.flowing.insert(pos);
        } else {
            self.flowing.remove(&pos);
        }
        self.unsettle(pos);

        // A change on the border also affects the faces and shading next door.
        for z in -1..=1 {
            for x in -1..=1 {
                let (nearby, _) = split(pos + IVec3::new(x, 0, z));
                self.mark_dirty(nearby);
            }
        }
    }

    /// Whether a point is inside water.
    pub fn is_underwater(&self, point: Vec3) -> bool {
        self.block(point.floor().as_ivec3())
            .is_some_and(Block::is_water)
    }

    /// Has the water rules look again at everywhere a change at `pos` could matter.
    fn unsettle(&mut self, pos: IVec3) {
        self.unsettled.extend([pos, pos - IVec3::Y]);
        self.unsettled.extend(SIDES.map(|side| pos + side));
        // Water one layer up may start or stop falling, which changes what it feeds.
        for z in -2..=2i32 {
            for x in -2..=2i32 {
                if x.abs() + z.abs() <= 2 {
                    self.unsettled.insert(pos + IVec3::new(x, 1, z));
                }
            }
        }
    }

    fn update_water(&mut self, dt: f32) {
        self.flow_timer += dt;
        if self.flow_timer >= FLOW_INTERVAL {
            self.flow_timer = 0.0;
            // Work out every change before making any, so the order doesn't matter.
            let changes: Vec<(IVec3, Block)> = std::mem::take(&mut self.unsettled)
                .into_iter()
                .filter_map(|pos| Some((pos, water::next_state(pos, |p| self.block(p))?)))
                .collect();
            for (pos, block) in changes {
                self.set_block(pos, block);
            }
        }

        self.erosion_timer += dt;
        if self.erosion_timer >= EROSION_INTERVAL {
            self.erosion_timer = 0.0;
            let mut random = self.random;
            let washed_away: Vec<IVec3> = self
                .flowing
                .iter()
                .filter_map(|&pos| {
                    water::erode(pos, |p| self.block(p), || next_random(&mut random))
                })
                .collect();
            self.random = random;
            for pos in washed_away {
                self.set_block(pos, Block::Air);
            }
        }
    }

    /// Wakes up the water in and around a chunk that has just loaded.
    fn wake_water(&mut self, chunk_pos: IVec2) {
        let origin = IVec3::new(chunk_pos.x, 0, chunk_pos.y) * SIZE;
        let mut awake = Vec::new();
        for (&local, &block) in self.edits.get(&chunk_pos).into_iter().flatten() {
            awake.push(origin + local);
            if matches!(block, Block::Flow(_)) {
                self.flowing.insert(origin + local);
            }
        }
        // Water next door may have been waiting at the edge of the loaded world.
        awake.extend(self.flowing.iter().filter(|&&pos| {
            let offset = split(pos).0 - chunk_pos;
            offset.x.abs() + offset.y.abs() == 1
        }));
        for pos in awake {
            self.unsettle(pos);
        }
    }

    fn mark_dirty(&mut self, chunk_pos: IVec2) {
        // Chunks without a mesh will pick up the change when they first get one.
        if self.meshed.contains(&chunk_pos) || self.meshing.contains(&chunk_pos) {
            self.dirty.insert(chunk_pos);
        }
    }

    /// Finds the first solid block along a ray by stepping from block to block.
    fn raycast(&self, origin: Vec3, direction: Vec3) -> Option<Hit> {
        let direction = direction.normalize();
        let mut pos = origin.floor().as_ivec3();
        let mut normal = IVec3::ZERO;
        let mut step = IVec3::ZERO;
        // Distance along the ray to the next block border on each axis, and between borders.
        let mut next = Vec3::INFINITY;
        let mut spacing = Vec3::INFINITY;
        for axis in 0..3 {
            if direction[axis] != 0.0 {
                step[axis] = direction[axis].signum() as i32;
                let border = pos[axis] + step[axis].max(0);
                next[axis] = (border as f32 - origin[axis]) / direction[axis];
                spacing[axis] = 1.0 / direction[axis].abs();
            }
        }

        loop {
            if !self.block(pos)?.is_see_through() {
                return Some(Hit { pos, normal });
            }
            let axis = if next.x <= next.y && next.x <= next.z {
                0
            } else if next.y <= next.z {
                1
            } else {
                2
            };
            if next[axis] > REACH {
                return None;
            }
            pos[axis] += step[axis];
            next[axis] += spacing[axis];
            normal = IVec3::ZERO;
            normal[axis] = -step[axis];
        }
    }

    /// Moves water and loads and unloads chunks around the viewer. Call once per frame,
    /// with the seconds since the last one.
    pub fn update(&mut self, viewer: Vec3, dt: f32) -> Vec<MeshUpdate> {
        let viewer = viewer.floor().as_ivec3();
        let center = IVec2::new(viewer.x.div_euclid(SIZE), viewer.z.div_euclid(SIZE));

        let mut updates = Vec::new();
        self.unload_far(center, &mut updates);
        self.collect_results(center, &mut updates);
        self.update_water(dt);
        self.start_jobs(center);
        updates
    }

    fn unload_far(&mut self, center: IVec2, updates: &mut Vec<MeshUpdate>) {
        self.chunks
            .retain(|&pos, _| within(pos - center, KEEP_RADIUS));
        self.dirty
            .retain(|&pos| within(pos - center, KEEP_RADIUS));
        self.flowing
            .retain(|&pos| within(split(pos).0 - center, KEEP_RADIUS));
        self.meshed.retain(|&pos| {
            let keep = within(pos - center, KEEP_RADIUS);
            if !keep {
                updates.push(MeshUpdate::Remove(pos));
            }
            keep
        });
    }

    fn collect_results(&mut self, center: IVec2, updates: &mut Vec<MeshUpdate>) {
        let mut loaded = Vec::new();
        for result in self.receiver.try_iter().take(MAX_RESULTS_PER_FRAME) {
            // The viewer may have moved away while a job was running.
            match result {
                JobResult::Generated(pos, mut chunk) => {
                    self.generating.remove(&pos);
                    if within(pos - center, KEEP_RADIUS) {
                        for (&local, &block) in self.edits.get(&pos).into_iter().flatten() {
                            chunk.set(local, block);
                        }
                        self.chunks.insert(pos, Arc::new(chunk));
                        loaded.push(pos);
                    }
                }
                JobResult::Meshed(pos, mesh) => {
                    self.meshing.remove(&pos);
                    if within(pos - center, KEEP_RADIUS) {
                        self.meshed.insert(pos);
                        updates.push(MeshUpdate::Upload(pos, mesh));
                    }
                }
            }
        }
        for pos in loaded {
            self.wake_water(pos);
        }
    }

    fn start_jobs(&mut self, center: IVec2) {
        // Changed chunks jump the queue. One already being meshed waits for that to
        // finish, so an older mesh can never replace a newer one.
        let ready: Vec<IVec2> = self.dirty.difference(&self.meshing).copied().collect();
        for pos in ready {
            self.start_mesh(pos);
        }

        for i in 0..self.offsets.len() {
            let offset = self.offsets[i];
            if self.generating.len() + self.meshing.len() >= self.max_jobs {
                break;
            }
            let pos = center + offset;

            if !self.chunks.contains_key(&pos) {
                if self.generating.insert(pos) {
                    let terrain = self.terrain;
                    let sender = self.sender.clone();
                    // Sending only fails when the world is gone, and then nobody needs the result.
                    rayon::spawn(move || {
                        let _ = sender.send(JobResult::Generated(pos, terrain.generate(pos)));
                    });
                }
            } else if within(offset, VIEW_RADIUS)
                && !self.meshed.contains(&pos)
                && !self.meshing.contains(&pos)
            {
                self.start_mesh(pos);
            }
        }
    }

    /// Builds a chunk's mesh in the background, if its neighbours are loaded.
    fn start_mesh(&mut self, pos: IVec2) {
        let Some(neighborhood) = neighborhood(&self.chunks, pos) else {
            return;
        };
        self.dirty.remove(&pos);
        self.meshing.insert(pos);
        let sender = self.sender.clone();
        rayon::spawn(move || {
            let _ = sender.send(JobResult::Meshed(pos, neighborhood.mesh(pos)));
        });
    }
}

/// The next number from 0 to 1 in a random sequence (xorshift).
fn next_random(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state as f32 / u32::MAX as f32
}

/// Splits a world position into a chunk and a position inside that chunk.
fn split(pos: IVec3) -> (IVec2, IVec3) {
    let chunk_pos = IVec2::new(pos.x.div_euclid(SIZE), pos.z.div_euclid(SIZE));
    let local = IVec3::new(pos.x.rem_euclid(SIZE), pos.y, pos.z.rem_euclid(SIZE));
    (chunk_pos, local)
}

/// Gathers a chunk and its neighbours, or nothing if any of them isn't loaded yet.
fn neighborhood(chunks: &HashMap<IVec2, Arc<Chunk>>, pos: IVec2) -> Option<Neighborhood> {
    Neighborhood::gather(|offset| chunks.get(&(pos + offset)).cloned())
}

fn within(offset: IVec2, radius: i32) -> bool {
    offset.length_squared() <= radius * radius
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Runs the world until the chunk the viewer is in has an up-to-date mesh.
    fn settle(world: &mut World, viewer: Vec3) {
        let (chunk_pos, _) = split(viewer.floor().as_ivec3());
        let start = Instant::now();
        loop {
            world.update(viewer, 0.0);
            if world.meshed.contains(&chunk_pos)
                && !world.meshing.contains(&chunk_pos)
                && !world.dirty.contains(&chunk_pos)
            {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "world is stuck");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_spring_carves_a_channel() {
        let mut world = World::new(crate::SEED);
        // The highest open ground near the start, so the water has a slope to run down.
        let start = world.start().as_ivec3();
        let (x, z) = (start.z - 40..start.z + 40)
            .flat_map(|z| (start.x - 40..start.x + 40).map(move |x| (x, z)))
            .max_by_key(|&(x, z)| world.surface(x, z))
            .unwrap();
        let spring = IVec3::new(x, world.surface(x, z) + 1, z);
        let viewer = spring.as_vec3();
        settle(&mut world, viewer);
        world.set_block(spring, Block::Water);

        let mut slowest = Duration::ZERO;
        for _ in 0..1500 {
            let start = Instant::now();
            world.update_water(FLOW_INTERVAL);
            slowest = slowest.max(start.elapsed());
        }

        let washed_away = world
            .edits
            .iter()
            .flat_map(|(&chunk_pos, edits)| {
                let origin = IVec3::new(chunk_pos.x, 0, chunk_pos.y) * SIZE;
                edits.iter().map(move |(&local, &block)| (origin + local, block))
            })
            .filter(|&(pos, block)| {
                block.is_see_through() && pos.y <= world.surface(pos.x, pos.z)
            })
            .count();
        println!(
            "after 5 minutes: {} flowing, {washed_away} washed away, slowest step {slowest:?}",
            world.flowing.len()
        );
        assert!(washed_away > 0, "nothing eroded");
    }

    #[test]
    fn digging_and_placing_change_the_world_for_good() {
        let mut world = World::new(crate::SEED);
        let far_away = Vec3::new(5000.0, 80.0, 5000.0);
        // On a chunk corner, so the neighbours are involved too.
        let probe = Vec3::new(0.5, HEIGHT as f32 - 1.0, 0.5);
        settle(&mut world, probe);

        let top = (0..HEIGHT)
            .rev()
            .map(|y| IVec3::new(0, y, 0))
            .find(|&pos| !world.block(pos).unwrap().is_see_through())
            .unwrap();
        let eye = top.as_vec3() + Vec3::new(0.5, 5.5, 0.5);

        world.dig(eye, Vec3::NEG_Y);
        assert_eq!(world.block(top), Some(Block::Air));
        settle(&mut world, probe);

        world.place(eye, Vec3::NEG_Y, Block::Snow);
        world.place(eye, Vec3::NEG_Y, Block::Wood);
        assert_eq!(world.block(top), Some(Block::Snow));
        assert_eq!(world.block(top + IVec3::Y), Some(Block::Wood));

        settle(&mut world, far_away);
        assert_eq!(world.block(top), None, "chunk should have unloaded");
        settle(&mut world, probe);
        assert_eq!(world.block(top), Some(Block::Snow));
        assert_eq!(world.block(top + IVec3::Y), Some(Block::Wood));
    }
}
