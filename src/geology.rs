//! The shape of the land: drifting plates, the mountains and trenches where they meet,
//! wear from weather, rivers, and the layers of rock underneath.

use glam::{IVec2, IVec3, Vec2, Vec3};

use crate::{
    chunk::{Block, HEIGHT},
    climate::latitude,
    noise::Noise,
    planet::Planet,
};

/// Height of the topmost water block in rivers, lakes and seas.
pub const SEA_LEVEL: i32 = 62;
const SEA: f32 = SEA_LEVEL as f32;

/// Typical distance between the middles of neighbouring plates, in blocks.
const PLATE_SIZE: f32 = 1300.0;
/// How abruptly one plate gives way to the next.
const PLATE_SHARPNESS: f32 = 12.0;
/// Plates go round in wide circles, this big compared to `PLATE_SIZE`, and the fastest ones get
/// this far in a million years. A block across stands for a few kilometres, so that's a few
/// centimetres a year, just like the real ones.
const PLATE_ORBIT: f64 = 0.25;
const PLATE_SPEED: f64 = 0.004;
/// Continental crust is thick and light, so it floats higher than oceanic crust.
const CONTINENT_LEVEL: f32 = 11.0;
const OCEAN_LEVEL: f32 = -27.0;
/// Peaks above this height are worn down harder.
const PEAK_LEVEL: f32 = 150.0;

/// Thickness of one layer of sediment, in blocks.
const LAYER: f32 = 6.0;
/// The rock is split into cubes this wide, each with room for one lump of ore.
const LUMP_CELL: i32 = 8;
/// The land is split into squares this wide, each with room for one volcanic pipe.
const PIPE_CELL: i32 = 112;
/// Hollows lined with crystal, at most one per cube this wide, up to this height.
const GEODE_CELL: i32 = 15;
const GEODE_LEVEL: i32 = 52;
/// Diamonds only form under great pressure, so they stay below this height.
const DIAMOND_LEVEL: i32 = 46;

/// The land is split into squares this wide, each with room for one volcano.
const VENT_CELL: i32 = 220;
const VENT_REACH: i32 = 86;
/// Size of the crater at the top, and how far around it nothing grows.
const CRATER: f32 = 7.0;
const BARREN: f32 = 20.0;
/// The same for hollows where rain has dissolved limestone.
const SINK_CELL: i32 = 44;
const SINK_REACH: i32 = 13;
/// The same for hot spots deep below the plates. They stay put while a plate drifts over them,
/// so they leave a row of volcanoes behind, this far apart. Only the first is still active.
const HOTSPOT_CELL: i32 = 2300;
const HOTSPOT_REACH: i32 = 720;
const HOTSPOT_STEP: f32 = 148.0;
const HOTSPOT_RISES: [f32; 5] = [62.0, 46.0, 32.0, 20.0, 12.0];
/// How high above the sea they stand as islands. The oldest have sunk below it again.
const ISLAND_PEAKS: [f32; 5] = [36.0, 21.0, 9.0, 2.0, -5.0];

/// Where a layer of sediment settled, which decides what rock it became.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Facies {
    /// Rotting plants, which turn to coal.
    Swamp,
    Beach,
    /// Silt, a little way out.
    Shallows,
    /// Mud, which only settles in calm water.
    Offshore,
    /// Shells and corals, far from any mud.
    Reef,
    /// A cut-off sea that dried up.
    SaltPan,
}

/// What the plates do to a spot.
struct Crust {
    oceanic: f32,
    uplift: f32,
    /// How much melt rises from a plate sinking underneath.
    arc: f32,
    /// How fast plates move past each other here.
    strain: f32,
    /// Which way the plate drifts.
    drift: Vec2,
}

/// The volcanoes and sinkholes around some place.
pub struct Landmarks {
    volcanoes: Vec<Volcano>,
    /// Middle and radius of each.
    sinks: Vec<(IVec2, f32)>,
}

struct Volcano {
    middle: IVec2,
    radius: f32,
    /// Height of the land it stands on, and of its rim.
    base: f32,
    summit: f32,
    /// Whether melt still reaches it.
    is_active: bool,
}

/// A crater with lava in it.
#[derive(Clone, Copy)]
pub struct Vent {
    pub middle: IVec2,
    /// Height of the rim.
    pub summit: i32,
}

impl Vent {
    /// Number of layers of lava in a full crater, and the height of the lowest.
    pub const LAYERS: i32 = 3;
    /// Number of layers that lava can rise through before it reaches the rim.
    pub const BRIM_LAYERS: i32 = 5;
    pub fn floor(&self) -> i32 {
        self.summit - 3 - Self::LAYERS
    }

    /// Whether a position is part of the lava lake in the crater.
    pub fn holds(&self, pos: IVec3) -> bool {
        let distance = (IVec2::new(pos.x, pos.z) - self.middle).as_vec2().length();
        distance < CRATER && (self.floor()..self.floor() + Self::LAYERS).contains(&pos.y)
    }

    /// Whether a position is in the crater, up to as high as the lava ever rises.
    pub fn reaches(&self, pos: IVec3) -> bool {
        let distance = (IVec2::new(pos.x, pos.z) - self.middle).as_vec2().length();
        distance < CRATER && (self.floor()..self.floor() + Self::BRIM_LAYERS).contains(&pos.y)
    }

    /// Middle of the lava's surface.
    pub fn top(&self) -> Vec3 {
        Vec3::new(
            self.middle.x as f32 + 0.5,
            self.summit as f32 - 3.0,
            self.middle.y as f32 + 0.5,
        )
    }
}

/// The land at one spot, before soil and plants.
#[derive(Clone, Copy, Default)]
pub struct Column {
    /// Height of the topmost solid block.
    pub height: i32,
    /// From 0 on a continent to 1 on the ocean floor.
    oceanic: f32,
    /// How hard the plates are pushing the land up, or pulling it down if negative.
    uplift: f32,
    /// How far the rock layers have been bent up or down here, in blocks.
    fold: f32,
    /// How deep the ancient seas were here compared to elsewhere.
    basin: f32,
    /// How much melt rises from below.
    arc: f32,
    /// Height of the land before a volcano grew on it, and the distance to its vent.
    ground: i32,
    vent: Option<f32>,
    /// Height of the lava in a crater, or 0.
    pub lava: i32,
    is_extinct: bool,
    /// Height of the land before it gets rounded to whole blocks.
    pub exact: f32,
    /// Height of the topmost water block of a river or lake, or 0. The sea doesn't count.
    pub water: i32,
    pub is_lake: bool,
    /// How well rivers and lakes water the ground, from 0 to 1.
    pub damp: f32,
    /// How coarse the bed of a river is, from 0 to 1, and whether it brings gold along.
    pub coarse: f32,
    pub has_gold: bool,
    /// Whether a lake has dried up here.
    pub is_salty: bool,
}

impl Column {
    /// Distance to the middle of a volcano, if it's on one.
    pub fn vent(&self) -> Option<f32> {
        self.vent
    }

    pub fn is_mountain(&self) -> bool {
        self.uplift > 0.25
    }

    /// Lowers the land that a volcano stands on.
    pub fn sink(&mut self, by: f32) {
        self.ground += by as i32;
    }

    /// Whether it's under a river or lake.
    pub fn is_flooded(&self) -> bool {
        self.water > self.height
    }

    /// Whether it's in or right around a volcano's throat.
    pub fn is_throat(&self) -> bool {
        self.vent.is_some_and(|distance| distance < CRATER + 5.0)
    }

    /// Whether it's too hot and poisonous for soil and plants.
    pub fn is_barren(&self) -> bool {
        !self.is_extinct && self.vent.is_some_and(|distance| distance < BARREN)
    }
}

/// What a column holds besides plain rock.
#[derive(Clone, Copy)]
pub struct Deposits {
    /// Whether swamps once grew here, and turned to coal once buried.
    has_coal: bool,
    /// Whether iron rusted out of the first seas here.
    has_bands: bool,
    /// Whether an ancient volcano punched up through the rock here.
    is_pipe: bool,
}

#[derive(Clone, Copy)]
struct Plate {
    /// Middle of the plate, in units of `PLATE_SIZE`.
    center: Vec2,
    velocity: Vec2,
    is_oceanic: bool,
}

#[derive(Clone, Copy)]
pub struct Geology {
    edition: u32,
    plates: Noise,
    motion: Noise,
    warp: Noise,
    regions: Noise,
    hills: Noise,
    ridges: Noise,
    rivers: Noise,
    folds: Noise,
    layers: Noise,
    swamps: Noise,
    pipes: Noise,
    lumps: Noise,
    geodes: Noise,
    basins: Noise,
    vents: Noise,
    sinks: Noise,
    hotspots: Noise,
    /// Millions of years since the plates were where they are now, and how far the land has come
    /// up out of the sea since then.
    age: f64,
    rise: f32,
}

impl Geology {
    pub fn new(seed: u32, edition: u32, planet: Planet) -> Self {
        let age = planet.since();
        let noise = |n| Noise::new(seed.wrapping_add(n));
        // Ranges wear down as others rise. The second number is how long that takes.
        let slow = |n, time: f64| noise(n).turned(age / time);
        Self {
            edition,
            plates: noise(0),
            motion: noise(1),
            warp: slow(2, 1500.0),
            regions: slow(3, 900.0),
            hills: slow(4, 300.0),
            ridges: slow(5, 500.0),
            rivers: slow(6, 500.0),
            folds: slow(7, 600.0),
            layers: noise(8),
            swamps: noise(50),
            pipes: noise(51),
            lumps: noise(52),
            geodes: noise(53),
            basins: slow(54, 800.0),
            vents: noise(55),
            sinks: noise(56),
            hotspots: noise(57),
            age,
            rise: planet.rise(),
        }
    }

    pub fn column(&self, x: i32, z: i32) -> Column {
        let spot = IVec2::new(x, z);
        self.column_among(&self.landmarks(spot, spot), spot)
    }

    /// Finds every landmark that reaches into the area between two corners.
    pub fn landmarks(&self, first: IVec2, last: IVec2) -> Landmarks {
        if self.edition == 1 {
            return Landmarks {
                volcanoes: Vec::new(),
                sinks: Vec::new(),
            };
        }
        let cells = |size: i32| {
            let (first, last) = (first.div_euclid(IVec2::splat(size)), last.div_euclid(IVec2::splat(size)));
            (first.y..=last.y).flat_map(move |z| (first.x..=last.x).map(move |x| IVec2::new(x, z)))
        };
        let is_near = |middle: IVec2, radius: f32| {
            (middle.clamp(first, last) - middle).as_vec2().length() < radius
        };
        Landmarks {
            volcanoes: self.volcanoes(first, last).volcanoes,
            sinks: cells(SINK_CELL).filter_map(|cell| self.sink(cell, is_near)).collect(),
        }
    }

    /// The same, without the sinkholes.
    pub fn volcanoes(&self, first: IVec2, last: IVec2) -> Landmarks {
        let cells = |size: i32| {
            let (first, last) = (first.div_euclid(IVec2::splat(size)), last.div_euclid(IVec2::splat(size)));
            (first.y..=last.y).flat_map(move |z| (first.x..=last.x).map(move |x| IVec2::new(x, z)))
        };
        let is_near = |middle: IVec2, radius: f32| {
            (middle.clamp(first, last) - middle).as_vec2().length() < radius
        };
        let mut volcanoes: Vec<Volcano> =
            cells(VENT_CELL).filter_map(|cell| self.volcano(cell, is_near)).collect();
        if self.edition > 2 {
            volcanoes.extend(cells(HOTSPOT_CELL).flat_map(|cell| self.hotspot(cell, is_near)));
        }
        Landmarks { volcanoes, sinks: Vec::new() }
    }

    /// The row of volcanoes that a hot spot in a cell has made, youngest first.
    fn hotspot(&self, cell: IVec2, is_near: impl Fn(IVec2, f32) -> bool) -> Vec<Volcano> {
        let [east, south, size, chance] = self.hotspots.hash(cell).to_le_bytes().map(i32::from);
        if chance > 130 {
            return Vec::new();
        }
        let room = HOTSPOT_CELL - 2 * HOTSPOT_REACH;
        let origin = cell * HOTSPOT_CELL + HOTSPOT_REACH + IVec2::new(east, south) * room / 256;
        if !is_near(origin, HOTSPOT_REACH as f32) {
            return Vec::new();
        }
        let way = self.tectonics(origin.as_vec2()).drift.normalize_or(Vec2::X);
        (0..HOTSPOT_RISES.len())
            .filter_map(|i| {
                let middle = origin + (way * HOTSPOT_STEP * i as f32).round().as_ivec2();
                let radius = 70.0 - 4.0 * i as f32 + size as f32 / 64.0;
                if !is_near(middle, radius) {
                    return None;
                }
                let (column, base) = self.land(middle.as_vec2());
                // Those above sinking plates are made in another way.
                if column.arc > 0.1 {
                    return None;
                }
                let summit = if base < SEA { SEA + ISLAND_PEAKS[i] } else { base + HOTSPOT_RISES[i] };
                let summit = summit.min((HEIGHT - 24) as f32).floor();
                (summit > base + 10.0).then_some(Volcano { middle, radius, base, summit, is_active: i == 0 })
            })
            .collect()
    }

    /// Like `column`, for when the landmarks around it are known.
    pub fn column_among(&self, landmarks: &Landmarks, spot: IVec2) -> Column {
        let (mut column, mut height) = self.land(spot.as_vec2());
        if self.edition > 1 {
            let distance_to = |middle: IVec2| (spot - middle).as_vec2().length();
            for &(middle, radius) in &landmarks.sinks {
                let floor = SEA + 5.0;
                if height > floor {
                    let along = distance_to(middle) / radius;
                    let depth = radius * 0.75 * (1.0 - smoothstep(0.2, 1.0, along));
                    height = (height - depth).max(floor);
                }
            }
            column.ground = height as i32;
            // Where two of them meet, it's the closer one that counts.
            let volcano = landmarks
                .volcanoes
                .iter()
                .filter(|volcano| distance_to(volcano.middle) < volcano.radius)
                .min_by(|a, b| {
                    let along = |volcano: &Volcano| distance_to(volcano.middle) / volcano.radius;
                    if self.edition > 2 { along(a).total_cmp(&along(b)) } else { std::cmp::Ordering::Equal }
                });
            if let Some(&Volcano { middle, radius, base, summit, is_active }) = volcano {
                let distance = distance_to(middle);
                column.vent = Some(distance);
                column.is_extinct = !is_active;
                if distance < CRATER {
                    height = summit - 7.0;
                    if is_active && holds_lava(summit) {
                        column.lava = summit as i32 - 4;
                    }
                } else {
                    // Ash and lava pile up steepest around the vent.
                    let along = (distance - CRATER) / (radius - CRATER);
                    let cone = base + (summit - base) * (1.0 - along).powf(1.8);
                    height += (cone - height) * (1.0 - smoothstep(0.35, 1.0, along));
                }
            }
        }
        // Leave room above the peaks for trees.
        column.exact = height;
        column.height = (height as i32).clamp(4, HEIGHT - 16);
        column
    }

    /// The land without volcanoes and sinkholes, and its exact height.
    fn land(&self, p: Vec2) -> (Column, f32) {
        let Crust { oceanic, uplift, arc, .. } = self.tectonics(p);
        let rising = uplift.max(0.0);
        if self.edition > 2 {
            // Only what the plates do. Water cuts the valleys later on.
            let height = self.lowland(p, oceanic)
                + self.hills.eroded(p / 230.0, 5) * (14.0 + 24.0 * rising)
                + rising * (16.0 + 118.0 * self.ridges.ridges(p / 330.0, 5))
                + uplift.min(0.0) * 26.0;
            let mut height = shelve(height);
            if height > PEAK_LEVEL {
                height = PEAK_LEVEL + (height - PEAK_LEVEL) * 0.4;
            }
            let column = Column {
                oceanic,
                uplift,
                arc,
                fold: self.folds.fractal(p / 170.0, 3) * (14.0 + 70.0 * rising),
                basin: self.basins.fractal(p / 850.0, 2) * 1.3,
                ..Default::default()
            };
            return (column, height);
        }
        let mut column = Column {
            oceanic,
            uplift,
            fold: self.folds.fractal(p / 170.0, 3) * (14.0 + 70.0 * rising),
            ..Default::default()
        };

        let mut height = self.lowland(p, oceanic)
            + self.hills.eroded(p / 210.0, 5) * (22.0 + 26.0 * rising)
            + rising * (12.0 + 125.0 * self.ridges.ridges(p / 300.0, 6))
            + uplift.min(0.0) * 26.0;
        let mut glaciation = 0.0;
        if self.edition > 1 {
            column.basin = self.basins.fractal(p / 850.0, 2) * 1.3;
            column.arc = arc;
            glaciation = smoothstep(50.0, 62.0, latitude(p.y).to_degrees());
            height = self.wear_layers(&column, shelve(height));
        }
        height = self.carve_river(p, height, rising, glaciation);
        if height > PEAK_LEVEL {
            height = PEAK_LEVEL + (height - PEAK_LEVEL) * 0.4;
        }
        (column, height)
    }

    /// Lets the layers of rock show in land that water has shaped.
    pub fn settle(&self, column: &Column, height: f32) -> f32 {
        self.wear_layers(column, height)
    }

    /// How easily water wears down the rock at some height, compared to sandstone.
    pub fn weakness(&self, column: &Column, height: f32) -> f32 {
        match self.rock(column, height as i32) {
            Block::Quartzite => 0.35,
            Block::Granite => 0.42,
            Block::Basalt | Block::Andesite => 0.5,
            Block::Slate => 0.75,
            Block::Limestone | Block::Marble => 0.85,
            Block::Shale => 1.7,
            Block::Salt => 2.2,
            _ => 1.0,
        }
    }

    /// Hard layers stand out as cliffs, and soft ones wear back into gentle slopes.
    fn wear_layers(&self, column: &Column, height: f32) -> f32 {
        let level = height + column.fold;
        if column.oceanic > 0.6 || level < basement(column) {
            return height;
        }
        if !matches!(self.facies(column, level), Facies::Beach | Facies::Reef) {
            return height;
        }
        let along = (level / LAYER).rem_euclid(1.0);
        let stepped = (smoothstep(0.15, 0.85, along) - along) * LAYER;
        height + stepped * ((height - SEA - 2.0) / 8.0).clamp(0.0, 1.0)
    }

    /// Rain picks up carbon dioxide, and the weak acid that makes dissolves limestone. The
    /// ground over it sags into round hollows. Gives the one in a cell, if there is one.
    fn sink(&self, cell: IVec2, is_near: impl Fn(IVec2, f32) -> bool) -> Option<(IVec2, f32)> {
        let [east, south, size, chance] = self.sinks.hash(cell).to_le_bytes().map(i32::from);
        let room = SINK_CELL - 2 * SINK_REACH;
        let middle = cell * SINK_CELL + SINK_REACH + IVec2::new(east, south) * room / 256;
        let radius = 6.0 + size as f32 / 40.0;
        if chance > 150 || !is_near(middle, radius) {
            return None;
        }
        let (column, surface) = self.land(middle.as_vec2());
        let level = surface - 3.0 + column.fold;
        let is_limestone = column.oceanic < 0.6
            && column.uplift < 0.4
            && level > basement(&column)
            && self.facies(&column, level) == Facies::Reef;
        is_limestone.then_some((middle, radius))
    }

    /// The volcano in a cell, if there is one. They stand in rows, over plates that sink
    /// deep enough for the water in them to melt the rock above.
    fn volcano(&self, cell: IVec2, is_near: impl Fn(IVec2, f32) -> bool) -> Option<Volcano> {
        let [east, south, size, chance] = self.vents.hash(cell).to_le_bytes().map(i32::from);
        // Fewer of them with more room to be anywhere look less like a grid.
        let is_new = self.edition > 2;
        let reach = if is_new { 68 } else { VENT_REACH };
        let room = VENT_CELL - 2 * reach;
        let middle = cell * VENT_CELL + reach + IVec2::new(east, south) * room / 256;
        let radius = if is_new { 46.0 + size as f32 / 12.0 } else { 55.0 + size as f32 / 8.6 };
        if chance > if is_new { 125 } else { 215 } || !is_near(middle, radius) {
            return None;
        }
        let (column, base) = self.land(middle.as_vec2());
        if column.arc < 0.16 {
            return None;
        }
        let summit = (base + 45.0 + size as f32 / 7.0).min((HEIGHT - 24) as f32).floor();
        (summit - base > 25.0).then_some(Volcano {
            middle,
            radius,
            base,
            summit,
            is_active: true,
        })
    }

    /// Every crater with lava within some distance of a spot.
    pub fn vents(&self, spot: Vec2, radius: f32) -> Vec<Vent> {
        if self.edition == 1 {
            return Vec::new();
        }
        if self.edition > 2 {
            let (first, last) = ((spot - radius).as_ivec2(), (spot + radius).as_ivec2());
            let found = self.volcanoes(first, last).volcanoes.into_iter();
            return found
                .filter(|volcano| volcano.is_active && holds_lava(volcano.summit))
                .filter(|volcano| volcano.middle.as_vec2().distance(spot) < radius)
                .map(|volcano| Vent { middle: volcano.middle, summit: volcano.summit as i32 })
                .collect();
        }
        let cell_at = |p: Vec2| p.as_ivec2().div_euclid(IVec2::splat(VENT_CELL));
        let (first, last) = (cell_at(spot - radius), cell_at(spot + radius));
        (first.y..=last.y)
            .flat_map(|z| (first.x..=last.x).map(move |x| IVec2::new(x, z)))
            .filter_map(|cell| {
                self.volcano(cell, |middle, _| middle.as_vec2().distance(spot) < radius)
            })
            .filter(|volcano| holds_lava(volcano.summit))
            .map(|volcano| Vent {
                middle: volcano.middle,
                summit: volcano.summit as i32,
            })
            .collect()
    }

    /// How hard plates grind past each other here, from 0 in the middle of one up to about 2.
    pub fn strain(&self, p: Vec2) -> f32 {
        self.tectonics(p).strain
    }

    /// Height without local detail, which is all the weather cares about.
    pub fn rough_height(&self, p: Vec2) -> f32 {
        let Crust { oceanic, uplift, .. } = self.tectonics(p);
        self.lowland(p, oceanic) + uplift.max(0.0) * 60.0 + uplift.min(0.0) * 26.0
    }

    /// Height above the sea counts from here.
    pub fn sea_level() -> f32 {
        SEA
    }

    fn lowland(&self, p: Vec2, oceanic: f32) -> f32 {
        let crust = CONTINENT_LEVEL + (OCEAN_LEVEL - CONTINENT_LEVEL) * oceanic;
        SEA + crust + self.regions.fractal(p / 520.0, 4) * 34.0 + self.rise
    }

    /// How oceanic the crust is here, and what colliding plates do to it.
    fn tectonics(&self, p: Vec2) -> Crust {
        // Bend the borders, because real plates don't have straight edges.
        let bend = Vec2::new(
            self.warp.fractal(p / 380.0, 3),
            self.warp.fractal(p / 380.0 + Vec2::new(91.7, 43.1), 3),
        );
        let p = (p + bend * 420.0) / PLATE_SIZE;
        let cell = p.floor().as_ivec2();

        // Each nearby plate's share of this spot. Near a border two plates share it,
        // and because the shares change smoothly, so does the land.
        let mut plates = [(0.0, None); 25];
        let mut total = 0.0;
        for (i, slot) in plates.iter_mut().enumerate() {
            let offset = IVec2::new(i as i32 % 5 - 2, i as i32 / 5 - 2);
            let plate = self.plate(cell + offset);
            let share = (-PLATE_SHARPNESS * plate.center.distance(p)).exp();
            total += share;
            *slot = (share, Some(plate));
        }
        let nearby: Vec<(f32, Plate)> = plates
            .into_iter()
            .filter_map(|(share, plate)| Some((share / total, plate?)))
            .filter(|&(share, _)| share > 0.0005)
            .collect();

        let mut oceanic = 0.0;
        let mut uplift = 0.0;
        let mut arc = 0.0;
        let mut strain = 0.0;
        let mut drift = Vec2::ZERO;
        for (i, &(share, plate)) in nearby.iter().enumerate() {
            drift += plate.velocity * share;
            if plate.is_oceanic {
                oceanic += share;
            }
            for &(other_share, other) in &nearby[i + 1..] {
                // Peaks at 1 on the border between the two.
                let contact = 4.0 * share * other_share;
                let toward_other = (other.center - plate.center).normalize_or_zero();
                let closing = (plate.velocity - other.velocity).dot(toward_other);
                strain += contact * plate.velocity.distance(other.velocity);
                // The sea floor goes down at an angle, so melt only rises some way inland.
                let melting = match (plate.is_oceanic, other.is_oceanic) {
                    (false, false) => 0.0,
                    (true, true) => 0.8,
                    (true, false) => ((other_share - share) * 2.5).clamp(0.0, 1.0),
                    (false, true) => ((share - other_share) * 2.5).clamp(0.0, 1.0),
                };
                arc += contact * closing.max(0.0) * melting;
                uplift += contact
                    * match (plate.is_oceanic, other.is_oceanic) {
                        // Two continents crumple into high ranges, or tear into a rift.
                        (false, false) if closing > 0.0 => closing * 0.85,
                        (false, false) => closing * 0.6,
                        // Sea floor makes volcanic islands, or a low ridge.
                        (true, true) if closing > 0.0 => closing * 0.45,
                        (true, true) => -closing * 0.12,
                        // Sea floor dives under a continent, which leaves a trench
                        // offshore and raises mountains just inland.
                        (is_oceanic, _) if closing > 0.0 => {
                            let inland = if is_oceanic {
                                other_share - share
                            } else {
                                share - other_share
                            };
                            closing * (0.25 + 1.9 * inland).max(-0.8)
                        }
                        _ => 0.0,
                    };
            }
        }
        Crust {
            oceanic,
            uplift: uplift.min(1.25),
            arc,
            strain,
            drift,
        }
    }

    fn plate(&self, cell: IVec2) -> Plate {
        let [x, y, crust, _] = self.plates.hash(cell).to_le_bytes().map(|b| b as f32 / 255.0);
        let [heading, speed, side, _] = self.motion.hash(cell).to_le_bytes().map(|b| b as f32 / 255.0);
        let mut plate = Plate {
            center: cell.as_vec2() + 0.15 + 0.7 * Vec2::new(x, y),
            velocity: Vec2::from_angle(heading * std::f32::consts::TAU) * (0.3 + 0.7 * speed),
            is_oceanic: crust < 0.42,
        };
        if self.age != 0.0 {
            // It turns as it goes, so what collides now tears apart later on.
            let speed = plate.velocity.length();
            let way = plate.velocity / speed;
            let turned = self.age * speed as f64 * PLATE_SPEED / PLATE_ORBIT;
            let turned = (turned % std::f64::consts::TAU) as f32;
            let hand = if side < 0.5 { -1.0 } else { 1.0 };
            let gone = way * turned.sin() + way.perp() * hand * (1.0 - turned.cos());
            plate.center += gone * PLATE_ORBIT as f32;
            plate.velocity = Vec2::from_angle(turned * hand).rotate(plate.velocity);
        }
        plate
    }

    /// Cuts winding valleys down to the sea, except through high ground. Where there have
    /// been glaciers, they're wide, reach far up, and flood as deep fjords.
    fn carve_river(&self, p: Vec2, height: f32, rising: f32, glaciation: f32) -> f32 {
        let bed = SEA - 4.0 - 14.0 * glaciation * rising.min(1.0);
        if height <= bed {
            return height;
        }
        let from_river = self.rivers.fractal(p / 1100.0, 4).abs();
        let valley_width = 0.04 + 0.06 * rising;
        let valley = 1.0 - smoothstep(0.004, valley_width, from_river);
        // Ice grinds a flat floor between steep walls, where water cuts a V.
        let valley = valley + (valley.sqrt() - valley) * glaciation;
        // Rivers die out on high ground, and in places on the plains, so they
        // don't join up into endless loops.
        let source = smoothstep(-0.12, 0.0, self.rivers.fractal(p / 800.0 + 500.0, 2));
        let reach = source * (1.0 - smoothstep(SEA + 28.0, SEA + 60.0 + 30.0 * glaciation, height));
        height + (bed - height) * valley * reach
    }

    /// What settled at a level. Each layer is from a time with its own sea level, and the
    /// further out a spot was then, the finer the grains that reached it.
    fn facies(&self, column: &Column, level: f32) -> Facies {
        let layer = (level / LAYER).floor() as i32;
        let hash = self.layers.hash(IVec2::new(layer, 1));
        let random = (hash & 0xFFFF) as f32 / 65535.0;
        // The sea came and went about every six layers.
        let tide = ((layer * 7).rem_euclid(40) - 20).abs() as f32 / 20.0 - 0.5;
        let depth = tide + 1.1 * (random - 0.5) + column.basin;
        if (hash >> 16) % 7 == 0 && column.basin > 0.05 {
            return Facies::SaltPan;
        }
        match depth {
            d if d < -0.5 => Facies::Swamp,
            d if d < -0.1 => Facies::Beach,
            d if d < 0.15 => Facies::Shallows,
            d if d < 0.45 => Facies::Offshore,
            _ => Facies::Reef,
        }
    }

    /// The rock at height `y` in a column.
    pub fn rock(&self, column: &Column, y: i32) -> Block {
        if self.edition == 1 {
            return self.first_rock(column, y);
        }
        if let Some(distance) = column.vent
            && (y > column.ground || distance < CRATER + 3.0)
        {
            // Sticky lava and ash took turns, sloping down from the vent.
            let bed = (y as f32 + distance * 0.7) / 5.0;
            let is_runny = self.layers.hash(IVec2::new(bed.floor() as i32, 2)) % 4 == 0;
            return if is_runny { Block::Basalt } else { Block::Andesite };
        }
        if column.oceanic > 0.6 {
            return Block::Basalt;
        }
        let level = y as f32 + column.fold;
        let above_granite = level - basement(column);
        if above_granite < 0.0 {
            return Block::Granite;
        }
        let facies = self.facies(column, level);
        // Heat from the granite and the squeeze of colliding plates turn rock into other
        // rock without melting it.
        if above_granite < 7.0 + 28.0 * column.uplift.max(0.0) + 12.0 * column.arc.min(1.0) {
            return match facies {
                Facies::Beach => Block::Quartzite,
                Facies::Reef => Block::Marble,
                _ => Block::Slate,
            };
        }
        match facies {
            Facies::Swamp | Facies::Shallows => Block::Stone,
            Facies::Beach => Block::Sandstone,
            Facies::Offshore => Block::Shale,
            Facies::Reef => Block::Limestone,
            Facies::SaltPan if level.rem_euclid(LAYER) < 3.5 => Block::Salt,
            Facies::SaltPan => Block::Shale,
        }
    }

    /// The rock in worlds from before layers followed the ancient seas.
    fn first_rock(&self, column: &Column, y: i32) -> Block {
        if column.oceanic > 0.6 {
            return Block::Basalt;
        }
        // Collisions bring up granite that cooled deep inside the crust.
        let level = y as f32 + column.fold;
        if level < 26.0 + 75.0 * column.uplift.max(0.0) {
            return Block::Granite;
        }
        // Above it lie sediments, settled one layer at a time.
        match self.layer_kind(level) {
            0 | 1 => Block::Sandstone,
            2 => Block::Limestone,
            _ => Block::Stone,
        }
    }

    /// A number from 0 to 4 for the layer of sediment at a level.
    fn layer_kind(&self, level: f32) -> u32 {
        let layer = (level / LAYER).floor() as i32;
        self.layers.hash(IVec2::new(layer, 0)) % 5
    }

    pub fn deposits(&self, column: &Column, x: i32, z: i32) -> Deposits {
        let spot = IVec2::new(x, z);
        let cell = spot.div_euclid(IVec2::splat(PIPE_CELL));
        let [east, south, size, chance] = self.pipes.hash(cell).to_le_bytes().map(i32::from);
        // Far enough from the cell's edges for the whole pipe to fit.
        let middle = cell * PIPE_CELL + 6 + IVec2::new(east, south) * (PIPE_CELL - 12) / 256;
        let radius = 2.5 + size as f32 / 128.0;
        Deposits {
            has_coal: self.edition == 1 && self.swamps.fractal(spot.as_vec2() / 120.0, 3) > 0.08,
            // Only the oldest, calmest crust still has it.
            has_bands: self.edition > 1
                && column.uplift < 0.1
                && column.arc < 0.1
                && self.swamps.fractal(spot.as_vec2() / 160.0 + 300.0, 2) > 0.16,
            // Only old, thick continents have them.
            is_pipe: chance < 110
                && column.oceanic < 0.3
                && (spot - middle).as_vec2().length() < radius,
        }
    }

    /// Swaps plain rock for ore, wherever ore would have formed.
    pub fn enrich(&self, column: &Column, deposits: Deposits, pos: IVec3, rock: Block) -> Block {
        let grain = self.lumps.hash3(pos) % 100;
        if deposits.is_pipe {
            // The dark rock of the pipe reaches the surface, which gives away the spot.
            return if pos.y < DIAMOND_LEVEL && grain < 9 {
                Block::DiamondOre
            } else {
                Block::Basalt
            };
        }

        // Crystals grow slowly in old gas bubbles, inside a dark shell.
        if pos.y < GEODE_LEVEL {
            let size = IVec3::splat(GEODE_CELL);
            let hash = self.geodes.hash3(pos.div_euclid(size));
            if hash % 100 < 30 {
                let place = (hash >> 8) as i32;
                let middle = IVec3::new(place & 7, place >> 3 & 7, place >> 6 & 7) + 4;
                let distance = (pos.rem_euclid(size) - middle).as_vec3().length();
                if distance < 2.3 {
                    return Block::Crystal;
                } else if distance < 3.3 {
                    return Block::Basalt;
                }
            }
        }

        if self.edition > 1 {
            return self.enrich_modern(column, deposits, pos, rock);
        }

        // Coal lies in flat seams at the bottom of some layers, folded along with them.
        let level = pos.y as f32 + column.fold;
        if rock == Block::Stone
            && deposits.has_coal
            && level.rem_euclid(LAYER) < 2.0
            && self.layer_kind(level) == 3
            && grain < 85
        {
            return Block::CoalOre;
        }

        let Some(metal) = self.lump(pos, grain, 90) else {
            return rock;
        };
        let is_mountain = column.uplift > 0.15;
        match (metal, rock) {
            (0..125, Block::Stone | Block::Sandstone | Block::Granite) => Block::IronOre,
            // Copper comes from magma, so look in sea floor and under mountains.
            (125..215, Block::Basalt | Block::Limestone) => Block::CopperOre,
            (125..215, Block::Granite) if is_mountain || metal < 160 => Block::CopperOre,
            (215.., Block::Granite) if is_mountain || pos.y < 30 => Block::GoldOre,
            _ => rock,
        }
    }

    /// Metals gather in lumps, left behind by hot water seeping through cracks. Gives a
    /// number that decides which metal, if there's a lump here.
    fn lump(&self, pos: IVec3, grain: u32, most: u8) -> Option<u8> {
        let cell_size = IVec3::splat(LUMP_CELL);
        let cell = pos.div_euclid(cell_size);
        let [chance, metal, place, size] = self.lumps.hash3(cell).to_le_bytes();
        if chance > most || grain >= 80 {
            return None;
        }
        let place = place as i32;
        let middle = IVec3::new(place & 3, place >> 2 & 3, place >> 4 & 3) + 2;
        let radius = 1.2 + size as f32 / 230.0;
        let distance = (pos.rem_euclid(cell_size) - middle).as_vec3().length();
        (distance <= radius).then_some(metal)
    }

    fn enrich_modern(
        &self,
        column: &Column,
        deposits: Deposits,
        pos: IVec3,
        rock: Block,
    ) -> Block {
        let grain = self.lumps.hash3(pos) % 100;
        // Volcanic gas leaves sulfur behind where it reaches the air.
        if let Some(distance) = column.vent
            && !column.is_extinct
            && (CRATER - 1.5..CRATER + 8.0).contains(&distance)
            && pos.y > column.height - 3
            && grain < 45
        {
            return Block::Sulfur;
        }
        let level = pos.y as f32 + column.fold;
        if rock == Block::Stone {
            // Swamps that got buried, one flat seam for each.
            let is_seam = level.rem_euclid(LAYER) < 2.5 && grain < 88;
            if is_seam && self.facies(column, level) == Facies::Swamp {
                return Block::CoalOre;
            }
        }
        // When the first living things made oxygen, the iron in the seas rusted and sank,
        // season after season.
        if rock == Block::Granite && deposits.has_bands {
            let depth = basement(column) - level;
            if (2.0..12.0).contains(&depth) && depth.rem_euclid(4.0) < 2.5 {
                return Block::BandedIron;
            }
        }

        // Melt brings hot, salty water along, so there's more metal above sinking plates.
        let is_arc = column.arc > 0.15;
        let Some(metal) = self.lump(pos, grain, if is_arc { 125 } else { 85 }) else {
            return rock;
        };
        let is_mountain = column.uplift > 0.15;
        match (metal, rock) {
            (0..110, Block::Stone | Block::Sandstone | Block::Shale) => Block::IronOre,
            (0..110, Block::Granite | Block::Slate | Block::Quartzite) => Block::IronOre,
            // Copper comes from magma, and gathers where that meets carbonate rock.
            (110..210, Block::Basalt | Block::Andesite) => Block::CopperOre,
            (110..210, Block::Limestone | Block::Marble) => Block::CopperOre,
            (110..210, Block::Granite) if is_arc || metal < 140 => Block::CopperOre,
            // Gold travels further, into cracks in the rock around the granite.
            (210.., Block::Granite) if is_mountain || pos.y < 30 => Block::GoldOre,
            (210.., Block::Quartzite | Block::Slate | Block::Andesite) if is_mountain => {
                Block::GoldOre
            }
            _ => rock,
        }
    }
}

/// Whether a crater is far enough above the sea to stay full of lava.
fn holds_lava(summit: f32) -> bool {
    summit - 4.0 > SEA + 3.0
}

/// Level of the top of the granite. Collisions bring it up from deep inside the crust.
fn basement(column: &Column) -> f32 {
    26.0 + 75.0 * column.uplift.max(0.0)
}

/// Continents carry on under water as a shallow shelf, and then drop off steeply.
fn shelve(height: f32) -> f32 {
    match SEA - height {
        depth if (0.0..16.0).contains(&depth) => SEA - depth * 0.55,
        depth if (16.0..30.0).contains(&depth) => SEA - 8.8 - (depth - 16.0) * 21.2 / 14.0,
        _ => height,
    }
}

/// Rises smoothly from 0 at `low` to 1 at `high`.
pub fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
