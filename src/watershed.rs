//! What water does to the land. Rain runs downhill, gathers into streams and rivers, and cuts
//! valleys on its way to the sea, or to a lake if it can't get there.
//!
//! The land is split into drainage basins, each worked out as a whole. Water never crosses the
//! divide between two of them, and the land right on it stays as the plates made it, so
//! neighbouring basins always fit together.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    sync::{Arc, Mutex, OnceLock},
};

use glam::{IVec2, Vec2};

use crate::{
    chunk::HEIGHT,
    climate::{Climate, Weather, easterly},
    geology::{Column, Geology, SEA_LEVEL, smoothstep},
    noise::Noise,
    planet::Planet,
};

const SEA: f32 = SEA_LEVEL as f32;
/// Typical distance between the middles of neighbouring basins, in blocks.
const BASIN_SIZE: f32 = 1200.0;
/// Water is followed between points this far apart, in blocks.
const STEP: i32 = 8;
/// How often the land wears down a bit and the water finds new ways, and how much each time.
const ROUNDS: usize = 14;
const WEAR: f32 = 0.06;
/// Rainfall is looked up at points this far apart.
const CLIMATE_STEP: i32 = 128;
/// Water that has to come together for a stream that never runs dry. One is what runs off a
/// square of `STEP` blocks in a mild, damp climate.
const LEAST_STREAM: f32 = 170.0;
/// No water stays this close to a divide, in blocks.
const DRY_EDGE: f32 = 48.0;
/// Smallest piece of sea that rivers run to, and the largest lake, in points.
const LEAST_SEA: usize = 40;
const LARGEST_LAKE: usize = 2200;
/// Rivers are looked up in squares this wide.
const TILE: i32 = 32;
/// How far from a river its water still reaches the roots of plants.
const SEEPAGE: f32 = 17.0;
/// Number of basins to remember.
const REMEMBERED: usize = 64;

const NOWHERE: u32 = u32::MAX;

/// Works out basins, and remembers the latest ones.
#[derive(Clone, Copy)]
pub struct Watershed {
    seed: u32,
    age: f64,
    wetness: f32,
    middles: Noise,
    bends: Noise,
    meanders: Noise,
    detail: Noise,
}

/// Everything about one basin that the land needs to know.
pub struct Basin {
    /// The first point in the grid, in units of `STEP`, and the size of the grid.
    first: IVec2,
    size: IVec2,
    /// How far the ground has worn down at each point, which is negative.
    worn: Vec<f32>,
    /// Level of the lake at each point, or 0.
    lakes: Vec<u8>,
    /// Where lakes have dried up, and where wind piles up sand, from 0 to 1.
    salt: Vec<f32>,
    dunes: Vec<f32>,
    reaches: Vec<Reach>,
    /// The reaches that matter in each tile.
    tiles: HashMap<IVec2, Vec<u32>>,
}

/// A short stretch of river.
struct Reach {
    from: Vec2,
    to: Vec2,
    /// Level of the water at either end.
    high: f32,
    low: f32,
    /// Half the width of the water, and the width of the flat land beside it.
    half: f32,
    plain: f32,
    /// How coarse the bed is, from 0 to 1.
    coarse: f32,
    has_gold: bool,
}

impl Reach {
    /// Level of the water some part of the way along. Where it's steep, it falls all at once.
    fn level(&self, along: f32) -> f32 {
        let along = if self.high - self.low > 3.0 { smoothstep(0.35, 0.65, along) } else { along };
        self.high + (self.low - self.high) * along
    }

    /// How far its water changes anything, counted from its middle.
    fn extent(&self) -> f32 {
        self.half + self.plain.max(SEEPAGE)
    }
}

/// Basins that someone is working with.
#[derive(Default)]
pub struct Basins(Vec<(IVec2, Arc<OnceLock<Basin>>)>);

#[derive(Default)]
struct Memory {
    clock: u64,
    basins: HashMap<(u32, u64, IVec2), (u64, Arc<OnceLock<Basin>>)>,
}

static MEMORY: Mutex<Option<Memory>> = Mutex::new(None);

/// Volcanoes that still build themselves up don't get worn down around the vent.
fn calm(column: &Column) -> f32 {
    column.vent().map_or(1.0, |distance| smoothstep(20.0, 46.0, distance))
}

/// Divides are where they are because the land is a bit higher there.
fn swell(edge: f32, column: &Column) -> f32 {
    let height = column.exact;
    10.0 * (1.0 - smoothstep(0.0, 330.0, edge)) * smoothstep(SEA - 2.0, SEA + 8.0, height) * calm(column)
}

/// How far a warped spot is from the divide around the first of some middles. Negative outside.
fn edge_of(p: Vec2, middles: &[Vec2]) -> f32 {
    let own = middles[0];
    let distance = |other: &Vec2| ((own + *other) / 2.0 - p).dot((*other - own).normalize());
    middles[1..].iter().map(distance).fold(f32::MAX, f32::min)
}

impl Watershed {
    pub fn new(seed: u32, planet: Planet) -> Self {
        let noise = |n| Noise::new(seed.wrapping_add(n));
        Self {
            seed,
            age: planet.age(),
            wetness: planet.wetness(),
            middles: noise(60),
            bends: noise(61),
            meanders: noise(62),
            detail: noise(63),
        }
    }

    /// Bends divides, because real ones aren't straight.
    fn warp(&self, p: Vec2) -> Vec2 {
        let bend = |shift: f32| self.bends.fractal(p / 420.0 + shift, 2);
        p + Vec2::new(bend(0.0), bend(57.3)) * 160.0
    }

    /// Rivers wind a little more than the grid that they're worked out on.
    fn meander(&self, p: Vec2) -> Vec2 {
        let bend = |shift: f32| self.meanders.fractal(p / 62.0 + shift, 1);
        p + Vec2::new(bend(0.0), bend(33.9)) * 9.0
    }

    fn middle(&self, cell: IVec2) -> Vec2 {
        let [x, y, ..] = self.middles.hash(cell).to_le_bytes().map(|byte| byte as f32 / 255.0);
        (cell.as_vec2() + 0.2 + 0.6 * Vec2::new(x, y)) * BASIN_SIZE
    }

    /// The basin that a spot is in, and how far it is from the divide.
    pub fn home(&self, p: Vec2) -> (IVec2, f32) {
        let p = self.warp(p);
        let cell = (p / BASIN_SIZE).floor().as_ivec2();
        let mut middles: [(IVec2, Vec2); 25] = std::array::from_fn(|i| {
            let cell = cell + IVec2::new(i as i32 % 5, i as i32 / 5) - 2;
            (cell, self.middle(cell))
        });
        let nearest = (0..25)
            .min_by(|&a, &b| middles[a].1.distance_squared(p).total_cmp(&middles[b].1.distance_squared(p)))
            .unwrap_or(0);
        middles.swap(0, nearest);
        (middles[0].0, edge_of(p, &middles.map(|(_, middle)| middle)))
    }

    fn slot(&self, cell: IVec2) -> Arc<OnceLock<Basin>> {
        let mut memory = MEMORY.lock().unwrap_or_else(|broken| broken.into_inner());
        let memory = memory.get_or_insert_with(Memory::default);
        memory.clock += 1;
        let clock = memory.clock;
        let key = (self.seed, self.age.to_bits(), cell);
        if !memory.basins.contains_key(&key) && memory.basins.len() >= REMEMBERED {
            let oldest = memory.basins.iter().min_by_key(|(_, (used, _))| *used).map(|(&key, _)| key);
            oldest.map(|key| memory.basins.remove(&key));
        }
        let (used, slot) = memory.basins.entry(key).or_default();
        *used = clock;
        slot.clone()
    }

    /// Whether the basin around a spot has been worked out already.
    pub fn is_ready(&self, p: Vec2) -> bool {
        self.slot(self.home(p).0).get().is_some()
    }

    /// Lets water shape the land at one spot. `column` is what the plates made of it.
    pub fn shape(&self, land: &Geology, weather: &Weather, basins: &mut Basins, spot: IVec2, mut column: Column) -> Column {
        let p = spot.as_vec2();
        let (cell, edge) = self.home(p);
        let known = basins.0.iter().position(|(known, _)| *known == cell);
        let known = known.unwrap_or_else(|| {
            basins.0.push((cell, self.slot(cell)));
            basins.0.len() - 1
        });
        // This never hands work to other threads, because one that waits here can't help out.
        let basin = basins.0[known].1.get_or_init(|| self.work_out(land, weather, cell));
        basin.shape(self, land, &mut column, p, edge);
        column
    }

    /// Follows the water through a whole basin.
    fn work_out(&self, land: &Geology, weather: &Weather, cell: IVec2) -> Basin {
        let own = self.middle(cell);
        let around = (0..25).filter(|&i| i != 12).map(|i| self.middle(cell + IVec2::new(i % 5, i / 5) - 2));
        let middles: Vec<Vec2> = [own].into_iter().chain(around).collect();
        let edge_at = |node: IVec2| edge_of(self.warp((node * STEP).as_vec2()), &middles);

        // A coarse look first, to find out where the basin is at all.
        const BLOCK: i32 = 4;
        let reach = (BASIN_SIZE * 1.3) as i32 / STEP / BLOCK;
        let center = (own / STEP as f32).floor().as_ivec2();
        let blocks: Vec<IVec2> = (-reach..=reach)
            .flat_map(|z| (-reach..=reach).map(move |x| center + IVec2::new(x, z) * BLOCK))
            .filter(|&block| edge_at(block + BLOCK / 2) > -45.0)
            .collect();
        let first = blocks.iter().copied().fold(center, IVec2::min) - 1;
        let size = blocks.iter().copied().fold(center, IVec2::max) + BLOCK + 1 - first;

        let mut sim = Sim::new(first, size);
        let volcanoes = land.volcanoes(first * STEP, (first + size) * STEP);
        let mut climates: HashMap<IVec2, Climate> = HashMap::new();
        for block in blocks {
            for i in 0..BLOCK * BLOCK {
                let node = block + IVec2::new(i % BLOCK, i / BLOCK);
                let edge = edge_at(node);
                if edge <= 0.0 {
                    continue;
                }
                let spot = node * STEP;
                let column = land.column_among(&volcanoes, spot);
                let height = column.exact + swell(edge, &column);
                // The climate changes slowly, so everything in between gets blended.
                let grid = spot.as_vec2() / CLIMATE_STEP as f32;
                let corner = grid.floor().as_ivec2();
                let t = grid - grid.floor();
                let mut at = |x, z| {
                    let corner = corner + IVec2::new(x, z);
                    *climates
                        .entry(corner)
                        .or_insert_with(|| weather.climate(land, (corner * CLIMATE_STEP).as_vec2()))
                };
                let climate = at(0, 0).lerp(at(1, 0), t.x).lerp(at(0, 1).lerp(at(1, 1), t.x), t.y);
                sim.add(node, edge, height, calm(&column), land.weakness(&column, height), &column, climate, self.wetness);
            }
        }
        sim.find_outlets();
        let strays = |i| (self.detail.hash(sim_place(first, size, i)) & 0xFF) as f32 / 90.0;
        for _ in 0..ROUNDS {
            sim.flood(strays);
            sim.run_water();
            sim.wear_down();
        }
        sim.grind(|p| self.detail.fractal(p / 120.0, 2));
        sim.slide();
        sim.flood(|_| 0.0);
        sim.run_water();
        sim.fill_lakes();
        // Some hollows are full of mud by now, so the water has to find its way once more.
        sim.flood(strays);
        sim.run_water();
        sim.finish()
    }
}

/// A basin while water runs through it.
struct Sim {
    first: IVec2,
    size: IVec2,
    /// Distance to the divide, which is only positive for points in the basin.
    edge: Vec<f32>,
    before: Vec<f32>,
    height: Vec<f32>,
    /// How easily each point wears down, and whether there's no volcano at work.
    weakness: Vec<f32>,
    calm: Vec<f32>,
    is_mountain: Vec<bool>,
    temperature: Vec<f32>,
    /// How much more water could dry up than falls as rain.
    aridity: Vec<f32>,
    runoff: Vec<f32>,
    is_outlet: Vec<bool>,
    has_sea: bool,
    /// Height of the water if every hollow were full, and where it goes next.
    filled: Vec<f32>,
    next: Vec<u32>,
    /// Every point, from the outlets up.
    order: Vec<u32>,
    flow: Vec<f32>,
    /// Water that came down from mountains, and the size of the land above each point.
    mountain_flow: Vec<f32>,
    area: Vec<f32>,
    lakes: Vec<u8>,
    salt: Vec<f32>,
}

fn sim_place(first: IVec2, size: IVec2, i: usize) -> IVec2 {
    first + IVec2::new(i as i32 % size.x, i as i32 / size.x)
}

/// Lets heights go into a heap.
fn rank(height: f32) -> i32 {
    (height * 4096.0) as i32
}

impl Sim {
    fn new(first: IVec2, size: IVec2) -> Self {
        let count = (size.x * size.y) as usize;
        let zeros = || vec![0.0; count];
        Self {
            first,
            size,
            edge: vec![-1.0; count],
            before: zeros(),
            height: zeros(),
            weakness: zeros(),
            calm: zeros(),
            is_mountain: vec![false; count],
            temperature: zeros(),
            aridity: zeros(),
            runoff: zeros(),
            is_outlet: vec![false; count],
            has_sea: false,
            filled: zeros(),
            next: vec![NOWHERE; count],
            order: Vec::new(),
            flow: zeros(),
            mountain_flow: zeros(),
            area: zeros(),
            lakes: vec![0; count],
            salt: zeros(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, node: IVec2, edge: f32, height: f32, calm: f32, weakness: f32, column: &Column, climate: Climate, wetness: f32) {
        let local = node - self.first;
        let i = (local.y * self.size.x + local.x) as usize;
        let temperature = climate.temperature(height);
        let rain = climate.rainfall.max(0.0);
        // Warm air takes back more of the rain before it gets anywhere (after Budyko).
        let thirst = 28.0 + 4.2 * temperature.max(0.0);
        let aridity = (thirst / rain.max(1.0)).min(12.0);
        self.edge[i] = edge;
        (self.before[i], self.height[i]) = (height, height);
        self.calm[i] = calm;
        self.weakness[i] = weakness * calm * smoothstep(8.0, 110.0, edge);
        self.is_mountain[i] = column.is_mountain();
        self.temperature[i] = temperature;
        self.aridity[i] = aridity;
        self.runoff[i] = rain / (1.0 + aridity.powf(1.5)) / 45.0 * wetness;
    }

    fn place(&self, i: usize) -> IVec2 {
        sim_place(self.first, self.size, i)
    }

    /// The points around one that are part of the basin, with the distance to each.
    fn around(&self, i: usize) -> impl Iterator<Item = (usize, f32)> + use<'_> {
        const SIDES: [(i32, i32); 8] = [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)];
        let (x, y) = (i as i32 % self.size.x, i as i32 / self.size.x);
        SIDES.into_iter().filter_map(move |(dx, dy)| {
            let (x, y) = (x + dx, y + dy);
            if x < 0 || y < 0 || x >= self.size.x || y >= self.size.y {
                return None;
            }
            let other = (y * self.size.x + x) as usize;
            let distance = if dx != 0 && dy != 0 { std::f32::consts::SQRT_2 } else { 1.0 };
            (self.edge[other] > 0.0).then_some((other, distance * STEP as f32))
        })
    }

    /// Every group of connected points that all pass a test.
    fn groups(&self, is_in: impl Fn(usize) -> bool) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.edge.len()];
        let mut groups = Vec::new();
        for start in 0..self.edge.len() {
            if seen[start] || self.edge[start] <= 0.0 || !is_in(start) {
                continue;
            }
            seen[start] = true;
            let mut group = vec![start];
            let mut done = 0;
            while done < group.len() {
                for (other, _) in self.around(group[done]) {
                    if !seen[other] && is_in(other) {
                        seen[other] = true;
                        group.push(other);
                    }
                }
                done += 1;
            }
            groups.push(group);
        }
        groups
    }

    /// Water leaves through the sea. Without any, it all ends up at the lowest place.
    fn find_outlets(&mut self) {
        let seas = self.groups(|i| self.height[i] < SEA - 1.0);
        for i in seas.into_iter().filter(|sea| sea.len() >= LEAST_SEA).flatten() {
            self.is_outlet[i] = true;
            self.has_sea = true;
        }
        if self.has_sea {
            return;
        }
        let inside = (0..self.edge.len()).filter(|&i| self.edge[i] > 170.0 && self.calm[i] == 1.0);
        let lowest = inside
            .min_by(|&a, &b| self.height[a].total_cmp(&self.height[b]))
            .or_else(|| (0..self.edge.len()).max_by(|&a, &b| self.edge[a].total_cmp(&self.edge[b])));
        if let Some(i) = lowest {
            self.is_outlet[i] = true;
            // The ground sinks below all the mud that gathers there.
            self.height[i] -= 8.0;
        }
    }

    /// Finds the way out from everywhere, over the lowest edge of every hollow. Water that `strays`
    /// up to some blocks winds its way over flat land instead of running straight across.
    fn flood(&mut self, strays: impl Fn(usize) -> f32) {
        let count = self.edge.len();
        let mut heap = BinaryHeap::new();
        let mut seen = vec![false; count];
        let mut turn = vec![NOWHERE; count];
        self.order.clear();
        self.next.fill(NOWHERE);
        self.filled.copy_from_slice(&self.height);
        for i in 0..count {
            if self.is_outlet[i] {
                seen[i] = true;
                heap.push(Reverse((rank(self.height[i]), i as u32)));
            }
        }
        while let Some(Reverse((_, i))) = heap.pop() {
            let i = i as usize;
            turn[i] = self.order.len() as u32;
            self.order.push(i as u32);
            let around: [Option<usize>; 8] = {
                let mut found = self.around(i).map(|(other, _)| other);
                std::array::from_fn(|_| found.next())
            };
            for other in around.into_iter().flatten().filter(|&other| !seen[other]).collect::<Vec<_>>() {
                seen[other] = true;
                self.filled[other] = self.height[other].max(self.filled[i]);
                self.next[other] = i as u32;
                heap.push(Reverse((rank(self.filled[other] + strays(other)), other as u32)));
            }
        }
        // Out of a hollow it's the way the flood came in. Everywhere else it's straight down.
        for k in 0..self.order.len() {
            let i = self.order[k] as usize;
            if self.is_outlet[i] {
                continue;
            }
            let mut steepest = 0.0;
            let mut next = self.next[i];
            for (other, distance) in self.around(i) {
                let slope = (self.filled[i] - self.filled[other]) / distance;
                if turn[other] < turn[i] && slope > steepest {
                    (steepest, next) = (slope, other as u32);
                }
            }
            self.next[i] = next;
        }
    }

    /// Adds up the water that comes down to every point.
    fn run_water(&mut self) {
        self.flow.copy_from_slice(&self.runoff);
        self.area.fill(1.0);
        for i in 0..self.flow.len() {
            self.mountain_flow[i] = if self.is_mountain[i] { self.runoff[i] } else { 0.0 };
        }
        for &i in self.order.iter().rev() {
            let next = self.next[i as usize];
            if next == NOWHERE {
                continue;
            }
            let (i, next) = (i as usize, next as usize);
            // Rivers lose some of it on their way through dry land.
            let left = 1.0 - 0.0012 * self.aridity[i];
            self.flow[next] += self.flow[i] * left;
            self.mountain_flow[next] += self.mountain_flow[i] * left;
            self.area[next] += self.area[i];
        }
    }

    /// Cuts into the ground, more where there's more water, a steeper way down and softer rock.
    fn wear_down(&mut self) {
        for &i in &self.order {
            let next = self.next[i as usize];
            if next == NOWHERE {
                continue;
            }
            let (i, next) = (i as usize, next as usize);
            if self.height[i] <= self.height[next] {
                continue;
            }
            // Even deserts get a cloudburst now and then.
            let water = self.flow[i] + 0.12 * self.area[i];
            let force = WEAR * self.weakness[i] * water.sqrt();
            self.height[i] = (self.height[i] + force * self.height[next]) / (1.0 + force);
        }
    }

    /// How much ice there was in the last ice age, from 0 to 1.
    fn ice(&self, i: usize) -> f32 {
        1.0 - smoothstep(-3.0, 5.0, self.temperature[i])
    }

    /// Glaciers dig unevenly, which leaves hollows for lakes and fjords along their valleys.
    fn grind(&mut self, roughness: impl Fn(Vec2) -> f32) {
        for i in 0..self.edge.len() {
            if self.edge[i] <= 0.0 || self.is_outlet[i] || self.area[i] < 90.0 {
                continue;
            }
            let deep = (roughness((self.place(i) * STEP).as_vec2()) + 0.08).max(0.0) * 26.0;
            self.height[i] -= deep * self.ice(i) * self.calm[i] * smoothstep(40.0, 130.0, self.edge[i]);
        }
    }

    /// Slopes that got too steep come down. Hard rock stands steeper than soft rock.
    fn slide(&mut self) {
        let count = self.edge.len();
        for i in (0..count).chain((0..count).rev()).chain(0..count).chain((0..count).rev()) {
            if self.edge[i] <= 0.0 || self.weakness[i] <= 0.0 {
                continue;
            }
            let share = self.calm[i] * smoothstep(8.0, 110.0, self.edge[i]);
            let hardness = share / self.weakness[i];
            let steepest = 0.45 + 0.42 * hardness;
            let limit = self
                .around(i)
                .map(|(other, distance)| self.height[other] + steepest * distance)
                .fold(f32::MAX, f32::min);
            if limit < self.height[i] {
                self.height[i] += (limit - self.height[i]) * share;
            }
        }
    }

    /// Water that a point of a lake loses to the air.
    fn loss(&self, i: usize) -> f32 {
        0.06 + 0.75 * (self.aridity[i] - 0.45).clamp(0.0, 7.0)
    }

    /// Fills hollows with as much water as reaches them, and leaves salt where that dries up.
    fn fill_lakes(&mut self) {
        let hollows = self.groups(|i| self.filled[i] > self.height[i] + 0.4 && !self.is_outlet[i]);
        for hollow in hollows {
            let level = hollow.iter().map(|&i| self.filled[i]).fold(f32::MAX, f32::min).floor();
            let deepest = hollow.iter().map(|&i| level - self.height[i]).fold(0.0, f32::max);
            let is_inside = hollow.iter().all(|&i| self.edge[i] > DRY_EDGE && self.calm[i] == 1.0);
            if !is_inside || hollow.len() < 4 || deepest < 1.5 || level <= SEA {
                self.fill_with_mud(&hollow);
                continue;
            }
            let inflow = hollow.iter().map(|&i| self.flow[i]).fold(0.0, f32::max);
            let loss: f32 = hollow.iter().map(|&i| self.loss(i)).sum();
            let is_full = inflow > loss;
            if !is_full {
                self.fill_with_mud(&hollow);
            }
            for &i in &hollow {
                if is_full && self.height[i] < level {
                    self.lakes[i] = level as u8;
                } else if !is_full && self.aridity[i] > 2.6 {
                    self.salt[i] = 1.0;
                }
            }
        }
        if !self.has_sea {
            self.fill_last_lake();
        }
    }

    /// Rivers drop what they carry where they slow down, until a hollow is level.
    fn fill_with_mud(&mut self, hollow: &[usize]) {
        for &i in hollow {
            let share = self.calm[i] * smoothstep(0.0, 44.0, self.edge[i]);
            self.height[i] += (self.filled[i] - self.height[i]) * share;
        }
    }

    /// The lake that everything runs to when there's no way to the sea. It grows until as much
    /// water dries up as comes in.
    fn fill_last_lake(&mut self) {
        let Some(outlet) = (0..self.edge.len()).find(|&i| self.is_outlet[i]) else {
            return;
        };
        if self.edge[outlet] < 2.0 * DRY_EDGE {
            return;
        }
        let inflow = self.flow[outlet];
        let mut heap = BinaryHeap::from([Reverse((rank(self.height[outlet]), outlet as u32))]);
        let mut seen = vec![false; self.edge.len()];
        seen[outlet] = true;
        let (mut level, mut lost) = (self.height[outlet], 0.0);
        let mut wet = Vec::new();
        let mut dry = Vec::new();
        while let Some(Reverse((_, i))) = heap.pop() {
            let i = i as usize;
            // It can't rise above the lowest way out.
            if self.edge[i] < DRY_EDGE + 12.0 || self.calm[i] < 1.0 {
                break;
            }
            lost += self.loss(i);
            if lost < inflow && wet.len() < LARGEST_LAKE {
                level = level.max(self.height[i]);
                wet.push(i);
            } else if dry.len() < 60 + 3 * wet.len() && self.height[i] < level + 3.5 {
                dry.push(i);
            } else {
                break;
            }
            let around: Vec<usize> = self.around(i).map(|(other, _)| other).collect();
            for other in around {
                if !seen[other] {
                    seen[other] = true;
                    heap.push(Reverse((rank(self.height[other]), other as u32)));
                }
            }
        }
        let level = level.floor();
        if wet.len() >= 8 && level > SEA {
            for &i in &wet {
                if self.height[i] < level {
                    self.lakes[i] = level as u8;
                }
            }
        }
        for i in dry {
            if self.aridity[i] > 2.6 {
                self.salt[i] = 1.0;
                self.height[i] = level + (self.height[i] - level) * 0.3;
            }
        }
    }

    fn finish(self) -> Basin {
        let count = self.edge.len();
        // Level of the water everywhere, never lower than further downstream.
        let mut level = vec![SEA; count];
        for &i in &self.order {
            let i = i as usize;
            level[i] = if self.lakes[i] > 0 {
                self.lakes[i] as f32
            } else if self.is_outlet[i] && self.has_sea {
                SEA
            } else {
                let next = self.next[i];
                let below = if next == NOWHERE { SEA } else { level[next as usize] };
                self.height[i].max(below)
            };
        }
        // Where water leaves a lake, it has cut down to the level of the lake.
        for &i in self.order.iter().rev() {
            let next = self.next[i as usize];
            if next != NOWHERE {
                level[next as usize] = level[next as usize].min(level[i as usize]);
            }
        }
        let is_river = |i: usize| {
            self.flow[i] > LEAST_STREAM && self.edge[i] > DRY_EDGE && self.calm[i] == 1.0 && !self.is_outlet[i]
        };

        // Corners get cut, so rivers don't show the grid they came from.
        let mut places: Vec<Vec2> = (0..count).map(|i| (self.place(i) * STEP).as_vec2()).collect();
        let mut source = vec![NOWHERE; count];
        for &i in &self.order {
            let next = self.next[i as usize];
            if next == NOWHERE || !is_river(i as usize) {
                continue;
            }
            let best = source[next as usize];
            if best == NOWHERE || self.flow[best as usize] < self.flow[i as usize] {
                source[next as usize] = i;
            }
        }
        for _ in 0..3 {
            let old = places.clone();
            for i in (0..count).filter(|&i| is_river(i) && source[i] != NOWHERE && self.next[i] != NOWHERE) {
                places[i] = old[i] * 0.5 + (old[source[i] as usize] + old[self.next[i] as usize]) * 0.25;
            }
        }

        let mut reaches = Vec::new();
        let mut tiles: HashMap<IVec2, Vec<u32>> = HashMap::new();
        for i in (0..count).filter(|&i| is_river(i) && self.next[i] != NOWHERE) {
            let next = self.next[i] as usize;
            if self.lakes[i] > 0 && self.lakes[i] == self.lakes[next] {
                continue;
            }
            let size = self.flow[i].sqrt();
            let slope = (level[i] - level[next]) / STEP as f32;
            let ice = self.ice(i);
            let reach = Reach {
                from: places[i],
                to: places[next],
                high: level[i],
                low: level[next],
                half: (0.7 + 0.05 * size).min(11.0),
                plain: (4.0 + 0.11 * size) * (1.0 + 1.6 * ice) * (1.0 - smoothstep(0.1, 0.6, slope) * 0.6),
                coarse: smoothstep(0.02, 0.14, slope).max(ice),
                has_gold: self.mountain_flow[i] > 0.25 * self.flow[i],
            };
            let reach_size = reach.extent();
            let tile = |p: Vec2| (p / TILE as f32).floor().as_ivec2();
            let (a, b) = (tile(reach.from.min(reach.to) - reach_size), tile(reach.from.max(reach.to) + reach_size));
            for z in a.y..=b.y {
                for x in a.x..=b.x {
                    tiles.entry(IVec2::new(x, z)).or_default().push(reaches.len() as u32);
                }
            }
            reaches.push(reach);
        }

        let worn = (0..count).map(|i| self.height[i] - self.before[i]).collect();
        let dunes = (0..count)
            .map(|i| {
                if self.edge[i] <= 0.0 || self.lakes[i] > 0 || self.salt[i] > 0.0 {
                    return 0.0;
                }
                let steepest = self
                    .around(i)
                    .map(|(other, distance)| (self.height[i] - self.height[other]).abs() / distance)
                    .fold(0.0, f32::max);
                smoothstep(3.2, 5.5, self.aridity[i])
                    * smoothstep(9.0, 15.0, self.temperature[i])
                    * (1.0 - smoothstep(0.12, 0.45, steepest))
                    * smoothstep(8.0, 110.0, self.edge[i])
            })
            .collect();
        Basin { first: self.first, size: self.size, worn, lakes: self.lakes, salt: self.salt, dunes, reaches, tiles }
    }
}

impl Basin {
    /// The four points around a spot, and how much each of them counts.
    fn corners(&self, p: Vec2) -> Option<[(usize, f32); 4]> {
        let grid = p / STEP as f32;
        let corner = grid.floor();
        let t = grid - corner;
        let local = corner.as_ivec2() - self.first;
        if local.cmplt(IVec2::ZERO).any() || (local + 1).cmpge(self.size).any() {
            return None;
        }
        let i = (local.y * self.size.x + local.x) as usize;
        let row = self.size.x as usize;
        Some([
            (i, (1.0 - t.x) * (1.0 - t.y)),
            (i + 1, t.x * (1.0 - t.y)),
            (i + row, (1.0 - t.x) * t.y),
            (i + row + 1, t.x * t.y),
        ])
    }

    fn shape(&self, shed: &Watershed, land: &Geology, column: &mut Column, p: Vec2, edge: f32) {
        let calm = calm(column);
        let mut height = column.exact + swell(edge, column);
        let bent = shed.meander(p);
        let (mut worn, mut dune, mut salt, mut share) = (0.0, 0.0, 0.0, 0.0);
        let mut lake = (0.0, 0);
        for (i, weight) in self.corners(bent).into_iter().flatten() {
            worn += self.worn[i] * weight;
            dune += self.dunes[i] * weight;
            salt += self.salt[i] * weight;
            if self.lakes[i] > 0 {
                share += weight;
                if weight > lake.0 {
                    lake = (weight, self.lakes[i]);
                }
            }
        }
        column.sink(worn * calm + height - column.exact);
        height += worn * calm;
        if calm > 0.0 {
            height = land.settle(column, height);
        }
        if dune > 0.0 && height > SEA + 1.0 {
            height += dune * shed.dune(p);
        }
        column.is_salty = salt > 0.5;

        let is_calm = calm == 1.0;
        if share > 0.0 && is_calm {
            let level = lake.1 as f32;
            if share < 0.5 {
                height = height.max(level + 1.2);
            } else if height < level {
                column.water = lake.1 as i32;
                column.is_lake = true;
            }
            column.damp = (share * 2.0).min(1.0);
        }
        if is_calm {
            height = self.run_by(column, bent, height);
        }

        column.exact = height;
        column.height = (height as i32).clamp(4, HEIGHT - 16);
        if column.water <= column.height {
            column.water = 0;
        }
    }

    /// Lets the closest river cut its bed, and level the land beside it.
    fn run_by(&self, column: &mut Column, p: Vec2, mut height: f32) -> f32 {
        let near = self.tiles.get(&(p / TILE as f32).floor().as_ivec2());
        let mut closest: Option<(f32, f32, &Reach)> = None;
        for &i in near.into_iter().flatten() {
            let reach = &self.reaches[i as usize];
            let way = reach.to - reach.from;
            let along = ((p - reach.from).dot(way) / way.length_squared().max(0.01)).clamp(0.0, 1.0);
            let beside = (reach.from + way * along).distance(p) - reach.half;
            if closest.is_none_or(|(other, ..)| beside < other) {
                closest = Some((beside, along, reach));
            }
        }
        let Some((beside, along, reach)) = closest.filter(|(beside, _, reach)| reach.half + beside < reach.extent()) else {
            return height;
        };
        let level = reach.level(along).max(SEA);
        column.damp = column.damp.max(1.0 - smoothstep(0.0, SEEPAGE, beside));
        if beside < 0.0 {
            let middle = 1.0 - ((reach.half + beside) / reach.half).powi(2);
            let bed = level.floor() - (1.0 + reach.half * 0.32 * middle).round();
            column.coarse = reach.coarse;
            column.has_gold = reach.has_gold;
            if column.water > 0 {
                // It's in a lake already.
                return height.min(bed);
            }
            if height < SEA - 1.0 && level < SEA + 1.0 {
                return height;
            }
            column.water = level as i32;
            return bed;
        }
        if column.water > 0 {
            return height;
        }
        let bank = level + 1.1;
        if height > bank {
            // Floods leave flat land behind.
            let rise = smoothstep(0.0, 1.0, beside / reach.plain);
            height = bank + (height - bank) * rise;
        } else if level >= SEA + 1.0 {
            // They also drop their sand right beside the river, which builds up its banks.
            // Beside a waterfall there's only bare rock.
            let (flat, fall) = if reach.high - reach.low > 2.0 { (0.5, 2.5) } else { (3.0, 0.5) };
            height = height.max(bank - (beside - flat).max(0.0) * fall);
        }
        height
    }
}

impl Watershed {
    /// Height of a dune. The wind pushes sand up a long slope, and it slides down a short one.
    fn dune(&self, p: Vec2) -> f32 {
        let from_east = easterly(p.y) > 0.5;
        let downwind = if from_east { -p.x } else { p.x };
        let along = downwind / 34.0 + self.detail.fractal(p / 110.0 + 9.0, 2) * 2.6;
        let t = along.rem_euclid(1.0);
        let crest = if t < 0.76 { t / 0.76 } else { (1.0 - t) / 0.24 };
        let size = 0.55 + 0.9 * self.detail.fractal(p / 90.0 + 40.0, 1);
        crest * crest * (3.0 - 2.0 * crest) * size.max(0.1) * 7.5
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use rayon::prelude::*;

    use super::*;

    #[test]
    fn rivers_run_downhill_to_the_sea_or_a_lake() {
        let planet = Planet::default();
        let (land, weather) = (Geology::new(crate::SEED, 3, planet), Weather::new(crate::SEED, 3, planet));
        let shed = Watershed::new(crate::SEED, planet);
        let results: Vec<(usize, usize, usize, usize, f32, f32)> = (0..8 * 8)
            .into_par_iter()
            .map(|i| {
                let clock = Instant::now();
                let basin = shed.work_out(&land, &weather, IVec2::new(i % 8 - 4, i / 8 - 4));
                let took = clock.elapsed().as_secs_f32();
                for reach in &basin.reaches {
                    assert!(reach.high >= reach.low && reach.low >= SEA, "a river runs uphill");
                }
                let falls = basin.reaches.iter().filter(|reach| reach.high - reach.low > 3.0).count();
                let lakes = basin.lakes.iter().filter(|&&level| level > 0).count();
                let salt = basin.salt.iter().filter(|&&salt| salt > 0.0).count();
                let widest = basin.reaches.iter().map(|reach| reach.half * 2.0).fold(0.0, f32::max);
                (basin.reaches.len(), falls, lakes, salt, widest, took)
            })
            .collect();
        let count = |f: fn(&(usize, usize, usize, usize, f32, f32)) -> usize| results.iter().map(f).sum::<usize>();
        let basins = |f: fn(&(usize, usize, usize, usize, f32, f32)) -> bool| results.iter().filter(|r| f(r)).count();
        println!(
            "64 basins: {} stretches of river in {} of them, {} waterfalls, {} lake points in {}, {} salt points in {}",
            count(|r| r.0), basins(|r| r.0 > 0), count(|r| r.1), count(|r| r.2), basins(|r| r.2 > 0), count(|r| r.3), basins(|r| r.3 > 0),
        );
        let widest = results.iter().map(|r| r.4).fold(0.0, f32::max);
        println!("widest river {widest:.0} blocks, slowest basin {:.3} s", results.iter().map(|r| r.5).fold(0.0, f32::max));
        assert!(basins(|r| r.0 > 0) > 20 && count(|r| r.1) > 0 && basins(|r| r.2 > 0) > 3 && widest > 8.0);
    }
}
