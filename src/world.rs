use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

use glam::{IVec2, IVec3, Vec2, Vec3};

use crate::{
    board::Board,
    chunk::{Block, Chunk, HEIGHT, SIZE},
    circuits::{self, Circuits, Part},
    cosmos::Address,
    climate::Climate,
    geology::{SEA_LEVEL, Vent},
    heat::{self, Heat},
    lava::{self, Bed},
    light::{self, lets_light_through},
    meters,
    mesh::{MeshData, Neighborhood},
    planet::Planet,
    shape::{self, CELLS, Remains, WHOLE},
    sound::{Chorus, Source},
    techniques::Shove,
    terrain::{EDITION, Terrain},
    water::{self, Basin, SIDES},
};

/// How far you can see, in chunks.
pub const VIEW_RADIUS: i32 = 12;
/// The same in blocks.
pub const VIEW_DISTANCE: f32 = (VIEW_RADIUS * SIZE) as f32;
/// Drawing a chunk needs the eight around it, so blocks load further out.
const LOAD_RADIUS: i32 = VIEW_RADIUS + 2;
/// Unloading happens further out still, so hovering on a border doesn't reload chunks.
const KEEP_RADIUS: i32 = LOAD_RADIUS + 2;
/// How far the land is kept loaded around others who play in this world, in chunks.
const GUEST_RADIUS: i32 = 8;
/// Finished jobs handled per frame, to keep the frame rate steady.
const MAX_RESULTS_PER_FRAME: usize = 16;

/// How far away blocks can be dug or placed.
const REACH: f32 = 12.0;
/// Seconds between steps of running water.
const FLOW_INTERVAL: f32 = 0.1;
/// Seconds between chances for changes in running water to show.
const RIPPLE_INTERVAL: f32 = 0.2;
/// Smallest change in an amount of water worth showing.
const VISIBLE_AMOUNT: i32 = 3;
/// Keeps the work per step within reason when something big floods.
const MAX_FLOWING: usize = 5000;
/// Seconds between chances for running water to wash bits of blocks away.
const EROSION_INTERVAL: f32 = 0.5;
/// How far from the cell that the chisel hits others come off as well, in cells.
const CHISEL_RADIUS: f32 = 1.2;
/// How far an explosion reaches, in blocks.
const BLAST_RADIUS: f32 = 4.5;
/// Seconds that a fuse burns, and the most it has left after another explosion sets it off.
const FUSE_SECONDS: f32 = 4.0;
const CHAIN_SECONDS: f32 = 0.4;
/// Seconds for a burning fuse to flash once.
const FLASH_SECONDS: f32 = 0.5;
/// Explosions handled per frame. The rest of a big chain waits its turn.
const MAX_BLASTS_PER_FRAME: usize = 3;
/// Seconds between steps of spreading fire, and how often a flame licks at something nearby.
const FIRE_INTERVAL: f32 = 0.25;
const LICKS_PER_SECOND: f32 = 4.0;
/// Most blocks on fire at once.
const MAX_FIRES: usize = 500;
/// How far flames lean over per block per second of wind, in blocks.
const LEANS: f32 = 0.08;
/// Less lava than this leaves nothing behind when it sets.
const LEAST_ROCK: i32 = 4;
/// Most puffs of steam worth keeping track of.
const MAX_STEAMS: usize = 60;
/// Seconds between steps of spreading heat, of flowing lava, and of water freezing over.
const HEAT_INTERVAL: f32 = 0.25;
const LAVA_INTERVAL: f32 = 0.15;
const FREEZE_INTERVAL: f32 = 1.0;
/// Chance that exposed water in a frosty place freezes, or ice in a warm one thaws, each
/// time.
const FREEZE_CHANCE: f32 = 0.12;
/// How far from the viewer lakes freeze and thaw with the weather, in blocks, and the
/// number of random spots tried each time.
const SURFACE_RADIUS: i32 = 56;
const SURFACE_TRIES: u32 = 260;
/// Weather can't be felt further below sea level than this.
const WEATHER_DEPTH: f32 = 12.0;
/// Most blocks that a piston can push at once.
const MOST_PUSHED: usize = 10;
/// How far a lightning rod protects, in blocks.
const ROD_REACH: f32 = 45.0;
/// Watts of a wind turbine for each cube of the wind's speed, the most it gives, and the wind
/// in which it has to stop before it falls apart.
const WIND_POWER: f32 = 0.024;
const MOST_WIND_POWER: f32 = 40.0;
const TOO_MUCH_WIND: f32 = 28.0;
/// Watts of a solar panel at noon, of a steam engine, and of a water wheel.
const SUN_POWER: f32 = 5.0;
const STEAM_POWER: f32 = 25.0;
const MOST_WATER_POWER: f32 = 12.0;
/// Warming per block below sea level, from the heat inside the planet.
const GEOTHERMAL: f32 = 0.6;

/// Most lumps of soil that one push can throw, and how far along the ground they go, in blocks.
const MOST_FLUNG: usize = 14;
const FLUNG_FAR: i32 = 4;
/// Water and fire only move on every so many steps where time is slow.
const SLOW_STEPS: u32 = 4;
/// Chunks of untouched land worth keeping around for mending what's there now.
const MOST_NATURAL: usize = 16;

/// A place where water, fire and erosion don't follow the usual rules.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    pub middle: Vec3,
    pub radius: f32,
    /// Whether time is slow there. Otherwise nothing wears away.
    pub is_slow: bool,
}

impl Zone {
    fn contains(&self, pos: IVec3) -> bool {
        (pos.as_vec3() + 0.5).distance(self.middle) < self.radius
    }
}

/// Who decides what happens in a world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Nobody else is there.
    Alone,
    /// It all happens here, and others are told about it.
    Host,
    /// It happens on the host's computer. Here, only what the player does takes effect at once.
    Guest,
}

/// What's at a position now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub pos: IVec3,
    pub block: Block,
    pub remains: Option<Remains>,
}

/// What someone is looking at.
#[derive(Clone, Copy, Debug)]
pub struct Aim {
    pub pos: IVec3,
    /// In cells instead of blocks.
    pub cell: IVec3,
    /// Where a block would go if it were placed there.
    pub beside: IVec3,
}

/// Something that glows, as one number: how brightly it does from heat, and whether it's on fire
/// or has a burning fuse.
pub const ON_FIRE: u8 = 0x80;
pub const LIT_FUSE: u8 = 0x40;

/// The cell of a block that a ray ran into.
struct Hit {
    /// In cells instead of blocks.
    cell: IVec3,
    /// Direction of the face that was hit, or zero if the ray began inside the block.
    normal: IVec3,
}

impl Hit {
    fn pos(&self) -> IVec3 {
        block_of(self.cell)
    }
}

/// The block that a cell is part of.
fn block_of(cell: IVec3) -> IVec3 {
    cell.div_euclid(IVec3::splat(CELLS))
}

/// The cells that one bite of the chisel takes, by block.
pub fn bite(cell: IVec3) -> HashMap<IVec3, u64> {
    let mut pieces: HashMap<IVec3, u64> = HashMap::new();
    for x in -1..=1 {
        for y in -1..=1 {
            for z in -1..=1 {
                let offset = IVec3::new(x, y, z);
                if offset.as_vec3().length() <= CHISEL_RADIUS {
                    let cell = cell + offset;
                    let pos = block_of(cell);
                    *pieces.entry(pos).or_default() |= shape::bit(cell - pos * CELLS);
                }
            }
        }
    }
    pieces
}

/// Where land has to stay loaded, as chunks to stay close to.
struct Near {
    viewer: IVec2,
    guests: Vec<IVec2>,
}

impl Near {
    fn contains(&self, pos: IVec2) -> bool {
        let is_close = |guest: &IVec2| within(pos - guest, GUEST_RADIUS + 2);
        within(pos - self.viewer, KEEP_RADIUS) || self.guests.iter().any(is_close)
    }
}

/// A change the renderer needs to make.
pub enum MeshUpdate {
    Upload(IVec2, MeshData),
    Remove(IVec2),
}

enum JobResult {
    /// With how often the planet had changed its age by then.
    Generated(IVec2, Chunk, u32),
    Meshed(IVec2, MeshData),
}

/// Everything that's different from how the land came to be, by chunk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub edits: HashMap<IVec2, HashMap<IVec3, Block>>,
    pub carvings: HashMap<IVec2, HashMap<IVec3, Remains>>,
    /// What's on every logic board, by its position in the world.
    pub boards: HashMap<IVec3, Board>,
}

/// Keeps the chunks around the viewer loaded, doing the heavy work on background threads.
pub struct World {
    terrain: Terrain,
    chunks: HashMap<IVec2, Arc<Chunk>>,
    /// Every changed block by chunk, so changes outlive the chunk being unloaded.
    edits: HashMap<IVec2, HashMap<IVec3, Block>>,
    /// The same for what's left of carved blocks.
    carvings: HashMap<IVec2, HashMap<IVec3, Remains>>,
    /// Positions where water might be about to change.
    unsettled: HashSet<IVec3>,
    /// Every loaded block of running water.
    flowing: HashSet<IVec3>,
    /// Water that a big wave moves about, which doesn't flow by itself. Keeps what was there
    /// before, and whether that was still as it came to be.
    held: HashMap<IVec3, (Block, bool)>,
    /// How much water left each position in the last step.
    currents: HashMap<IVec3, i32>,
    /// Amount of running water in each position as it was last drawn, and the chunks where
    /// that has changed since.
    drawn_water: HashMap<IVec3, i32>,
    rippling: HashSet<IVec2>,
    flow_timer: f32,
    ripple_timer: f32,
    erosion_timer: f32,
    zones: Vec<Zone>,
    flow_steps: u32,
    /// Land as it came to be at this age of the planet, for a few chunks.
    natural: HashMap<IVec2, Chunk>,
    /// Climate in the middle of every loaded chunk.
    climates: HashMap<IVec2, Climate>,
    heat: Heat,
    /// How much the weather changes the temperature at the surface.
    chill: f32,
    /// Lava that might be about to move, and water or ice that might be about to freeze
    /// or thaw.
    restless: HashSet<IVec3>,
    chilling: HashSet<IVec3>,
    heat_timer: f32,
    lava_timer: f32,
    freeze_timer: f32,
    /// Seconds left on every burning fuse, and the explosions nobody has looked at yet.
    fuses: HashMap<IVec3, f32>,
    blasts: Vec<Vec3>,
    /// Seconds until each burning block is gone, and those that have just caught fire.
    fires: HashMap<IVec3, f32>,
    kindled: Vec<Vec3>,
    fire_timer: f32,
    /// What the weather does to fires.
    wind: Vec2,
    rainfall: f32,
    wetness: f32,
    /// What sensors measure.
    air: meters::Air,
    circuits: Circuits,
    circuit_timer: f32,
    /// Logic boards that others haven't heard about yet: those that were wired differently, and
    /// those that only do something else now.
    rewired: HashSet<IVec3>,
    running: HashSet<IVec3>,
    /// How bright the sun is, from 0 to 1, and where pistons have just moved.
    sun: f32,
    clanks: Vec<Vec3>,
    /// Where water has just boiled away.
    steams: Vec<Vec3>,
    random: u32,
    /// Chunks whose mesh is out of date.
    dirty: HashSet<IVec2>,
    meshed: HashSet<IVec2>,
    generating: HashSet<IVec2>,
    meshing: HashSet<IVec2>,
    /// How often the planet has changed its age, and what's still from before the last time: land,
    /// and meshes. Those stay until there's something to take their place.
    turns: u32,
    old_land: HashSet<IVec2>,
    old_meshes: HashSet<IVec2>,
    /// Every chunk offset within the load radius, nearest first.
    offsets: Vec<IVec2>,
    max_jobs: usize,
    /// Chunk the viewer was in when far ones were last unloaded.
    tidied_from: Option<IVec2>,
    sender: Sender<JobResult>,
    receiver: Receiver<JobResult>,
    role: Role,
    /// Positions that others haven't heard about yet, for the host.
    changed: HashSet<IVec3>,
    /// Where the others are.
    guests: Vec<IVec3>,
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
            terrain: Terrain::new(seed, EDITION),
            chunks: HashMap::new(),
            edits: HashMap::new(),
            carvings: HashMap::new(),
            unsettled: HashSet::new(),
            flowing: HashSet::new(),
            held: HashMap::new(),
            currents: HashMap::new(),
            drawn_water: HashMap::new(),
            rippling: HashSet::new(),
            flow_timer: 0.0,
            ripple_timer: 0.0,
            erosion_timer: 0.0,
            zones: Vec::new(),
            flow_steps: 0,
            natural: HashMap::new(),
            climates: HashMap::new(),
            heat: Heat::default(),
            chill: 0.0,
            restless: HashSet::new(),
            chilling: HashSet::new(),
            heat_timer: 0.0,
            lava_timer: 0.0,
            freeze_timer: 0.0,
            fuses: HashMap::new(),
            blasts: Vec::new(),
            fires: HashMap::new(),
            kindled: Vec::new(),
            fire_timer: 0.0,
            wind: Vec2::ZERO,
            rainfall: 0.0,
            wetness: 0.0,
            steams: Vec::new(),
            air: meters::Air::default(),
            circuits: Circuits::default(),
            circuit_timer: 0.0,
            rewired: HashSet::new(),
            running: HashSet::new(),
            sun: 0.0,
            clanks: Vec::new(),
            // Xorshift can't start from zero.
            random: seed | 1,
            dirty: HashSet::new(),
            meshed: HashSet::new(),
            generating: HashSet::new(),
            meshing: HashSet::new(),
            turns: 0,
            old_land: HashSet::new(),
            old_meshes: HashSet::new(),
            offsets,
            max_jobs: rayon::current_num_threads() * 2,
            tidied_from: None,
            sender,
            receiver,
            role: Role::Alone,
            changed: HashSet::new(),
            guests: Vec::new(),
        }
    }

    pub fn set_role(&mut self, role: Role) {
        self.role = role;
        self.changed.clear();
    }

    /// Keeps the land loaded around others as well.
    pub fn set_guests(&mut self, guests: Vec<IVec3>) {
        let chunks = |spots: &[IVec3]| -> Vec<IVec2> { spots.iter().map(|&pos| split(pos).0).collect() };
        if chunks(&guests) != chunks(&self.guests) {
            // Look again at what can be unloaded.
            self.tidied_from = None;
        }
        self.guests = guests;
    }

    fn near(&self, viewer: IVec2) -> Near {
        Near {
            viewer,
            guests: self.guests.iter().map(|&pos| split(pos).0).collect(),
        }
    }

    /// Remembers to tell others about a position.
    fn note(&mut self, pos: IVec3) {
        if self.role == Role::Host {
            self.changed.insert(pos);
        }
    }

    /// Everything that has changed since the last time this was asked. Without liquids, those
    /// wait for the next time, because they never stop changing.
    pub fn take_changes(&mut self, with_liquids: bool) -> Vec<Change> {
        let mut changes = Vec::new();
        for pos in std::mem::take(&mut self.changed) {
            match self.change_at(pos) {
                Some(change)
                    if !with_liquids
                        && matches!(change.block, Block::Flow(_) | Block::LavaFlow(_)) =>
                {
                    self.changed.insert(pos);
                }
                change => changes.extend(change),
            }
        }
        changes
    }

    /// What's at a position, unless it's neither loaded nor different from how it came to be.
    pub fn change_at(&self, pos: IVec3) -> Option<Change> {
        let (chunk_pos, local) = split(pos);
        let (block, remains) = match self.chunks.get(&chunk_pos) {
            _ if !(0..HEIGHT).contains(&pos.y) => return None,
            Some(chunk) => (chunk.get(local), chunk.remains().get(&local).copied()),
            None => {
                let carvings = self.carvings.get(&chunk_pos);
                let remains = carvings.and_then(|carvings| carvings.get(&local));
                (*self.edits.get(&chunk_pos)?.get(&local)?, remains.copied())
            }
        };
        Some(Change { pos, block, remains })
    }

    /// Takes over what the host says is at a position.
    pub fn apply(&mut self, change: Change) {
        let Change { pos, block, remains } = change;
        if !(0..HEIGHT).contains(&pos.y) {
            return;
        }
        if !matches!(block, Block::Part(Part::LogicBoard, _)) {
            self.circuits.boards.remove(&pos);
        }
        let (chunk_pos, local) = split(pos);
        self.edits.entry(chunk_pos).or_default().insert(local, block);
        let carvings = self.carvings.entry(chunk_pos).or_default();
        match remains {
            Some(remains) => carvings.insert(local, remains),
            None => carvings.remove(&local),
        };
        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            return;
        };
        let old = (chunk.get(local), chunk.remains().get(&local).copied());
        if old == (block, remains) {
            return;
        }
        let chunk = Arc::make_mut(chunk);
        chunk.set(local, block);
        chunk.set_remains(local, remains);
        self.redraw(pos, changes_light(old.0, block) || old.1 != remains);
    }

    /// Everything that glows with heat, burns, or is about to blow up.
    pub fn embers(&self) -> HashMap<IVec3, u8> {
        let mut embers: HashMap<IVec3, u8> = self.heat.glow_levels().collect();
        for &pos in self.fires.keys() {
            *embers.entry(pos).or_default() |= ON_FIRE;
        }
        for &pos in self.fuses.keys() {
            *embers.entry(pos).or_default() |= LIT_FUSE;
        }
        embers
    }

    /// Takes over what the host says about something that glows, or no longer does.
    pub fn set_ember(&mut self, pos: IVec3, ember: u8) {
        self.heat.set_glow(pos, ember & !(ON_FIRE | LIT_FUSE));
        let was_burning = self.fires.contains_key(&pos);
        if ember & ON_FIRE != 0 {
            self.fires.insert(pos, f32::INFINITY);
        } else {
            self.fires.remove(&pos);
        }
        if ember & LIT_FUSE != 0 {
            self.fuses.entry(pos).or_insert(FUSE_SECONDS);
        } else {
            self.fuses.remove(&pos);
        }
        if was_burning != (ember & ON_FIRE != 0) {
            self.relight(pos);
        }
        self.mark_dirty(split(pos).0);
    }

    /// A world that has been changed before, on land made by the rules of some edition.
    pub fn with_changes(seed: u32, edition: u32, changes: Changes) -> Self {
        Self {
            terrain: Terrain::new(seed, edition),
            edits: changes.edits,
            carvings: changes.carvings,
            circuits: Circuits::with_boards(changes.boards),
            ..Self::new(seed)
        }
    }

    /// The same world on some planet, this many million years from now.
    pub fn on(mut self, address: Address, age: f64) -> Self {
        self.terrain = self.terrain.on(address, age);
        self
    }

    /// The seed that everything on this planet comes from.
    pub fn land_seed(&self) -> u32 {
        self.terrain.land_seed()
    }

    pub fn planet(&self) -> Planet {
        self.terrain.planet()
    }

    /// Changes the age of the planet, along with everything that anyone did to the land. What's
    /// loaded gets replaced bit by bit, starting with what's closest.
    #[cfg(test)]
    pub fn turn_age(&mut self, age: f64, changes: Changes) {
        self.turn_to(self.planet().nature().address, age, changes);
    }

    /// The same for any planet.
    pub fn turn_to(&mut self, address: Address, age: f64, changes: Changes) {
        self.terrain = self.terrain.on(address, age);
        self.climates.clear();
        self.natural.clear();
        self.turns += 1;
        self.old_land = self.chunks.keys().copied().collect();
        self.old_meshes = self.meshed.union(&self.meshing).copied().collect();
        (self.edits, self.carvings) = (changes.edits, changes.carvings);
        self.circuits = Circuits::with_boards(changes.boards);
        for spots in [&mut self.unsettled, &mut self.flowing, &mut self.restless, &mut self.chilling, &mut self.running] {
            spots.clear();
        }
        self.held.clear();
        self.currents.clear();
        self.drawn_water.clear();
        self.rippling.clear();
        self.fuses.clear();
        self.fires.clear();
        self.dirty.clear();
        self.heat.retain(|_| false);
        self.changed.clear();
        self.rewired.clear();
        if self.role == Role::Host {
            // Others only know the bare land of that time.
            let spots = |(chunk, edits): (&IVec2, &HashMap<IVec3, Block>)| {
                let origin = IVec3::new(chunk.x, 0, chunk.y) * SIZE;
                edits.keys().map(|&local| origin + local).collect::<Vec<_>>()
            };
            self.changed.extend(self.edits.iter().flat_map(spots));
            let carved = |(chunk, carvings): (&IVec2, &HashMap<IVec3, Remains>)| {
                let origin = IVec3::new(chunk.x, 0, chunk.y) * SIZE;
                carvings.keys().map(|&local| origin + local).collect::<Vec<_>>()
            };
            self.changed.extend(self.carvings.iter().flat_map(carved));
            self.rewired.extend(self.circuits.boards.keys());
        }
    }

    /// Whether some of the land is still from before the planet last changed its age.
    pub fn is_settling(&self) -> bool {
        !self.old_land.is_empty() || !self.old_meshes.is_empty()
    }

    pub fn is_old_land(&self, pos: IVec3) -> bool {
        self.old_land.contains(&split(pos).0)
    }

    /// Height of the lowest place where someone can stand or float in the open, or nothing if
    /// it isn't loaded.
    pub fn landing(&self, spot: IVec3) -> Option<f32> {
        self.block(spot.with_y(0))?;
        let water = if self.planet().wetness() > 0.0 { self.terrain.top(spot.x, spot.z) } else { 0 };
        let water = if water > SEA_LEVEL { water } else { 0 };
        let ground = self.surface(spot.x, spot.z).max(self.planet().sea().1).max(water) + 1;
        let is_free = |y: i32| self.space(spot.with_y(y)).is_some_and(|(_, cells)| cells == 0);
        (ground..HEIGHT + 1).find(|&y| is_free(y) && is_free(y + 1)).map(|y| y as f32 + 0.05)
    }

    /// Lets go of old land and meshes that are too far away to be replaced.
    fn drop_old_land(&mut self, center: IVec2, updates: &mut Vec<MeshUpdate>) {
        if !self.is_settling() {
            return;
        }
        let guests = self.near(center).guests;
        let stays = |pos: &IVec2| {
            within(*pos - center, LOAD_RADIUS) || guests.iter().any(|guest| within(*pos - guest, GUEST_RADIUS))
        };
        let lost: Vec<IVec2> = self.old_land.iter().filter(|pos| !stays(pos)).copied().collect();
        for pos in lost {
            self.old_land.remove(&pos);
            self.chunks.remove(&pos);
        }
        let is_lost = |pos: &&IVec2| !within(**pos - center, VIEW_RADIUS) && !self.meshing.contains(*pos);
        let lost: Vec<IVec2> = self.old_meshes.iter().filter(is_lost).copied().collect();
        for pos in lost {
            self.old_meshes.remove(&pos);
            if self.meshed.remove(&pos) {
                updates.push(MeshUpdate::Remove(pos));
            }
        }
    }

    pub fn changes(&self) -> Changes {
        let mut edits = self.edits.clone();
        // A wave passes, so it isn't worth remembering.
        for (&pos, &(before, was_untouched)) in &self.held {
            let (chunk_pos, local) = split(pos);
            let edits = edits.entry(chunk_pos).or_default();
            if was_untouched {
                edits.remove(&local);
            } else {
                edits.insert(local, before);
            }
        }
        Changes {
            edits,
            carvings: self.carvings.clone(),
            boards: self.circuits.boards.clone(),
        }
    }

    /// Height of the natural ground at world position `x`, `z`.
    pub fn surface(&self, x: i32, z: i32) -> i32 {
        self.terrain.surface(x, z)
    }

    /// Height of the topmost block of natural ground or water. Only roughly, for land that hasn't
    /// been worked out yet.
    pub fn top(&self, x: i32, z: i32) -> i32 {
        self.terrain.quick_top(x, z)
    }

    /// Volcanoes with lava in them, within some distance of a point.
    pub fn vents_near(&self, point: Vec3, radius: f32) -> Vec<Vent> {
        self.terrain.vents(Vec2::new(point.x, point.z), radius)
    }

    pub fn is_loaded(&self, chunk_pos: IVec2) -> bool {
        self.chunks.contains_key(&chunk_pos)
    }

    /// Whether a point is inside something that can't be seen through, or nothing if it
    /// isn't loaded.
    pub fn is_solid_at(&self, point: Vec3) -> Option<bool> {
        let cell = (point * CELLS as f32).floor().as_ivec3();
        self.is_cell_open(cell).map(|is_open| !is_open)
    }

    /// Every position in a crater, lowest first, or nothing if any of them isn't loaded.
    fn crater(&self, vent: &Vent) -> Option<Vec<IVec3>> {
        let corner = IVec3::new(vent.middle.x, vent.floor(), vent.middle.y);
        let spots: Vec<IVec3> = (0..Vent::BRIM_LAYERS)
            .flat_map(|y| (-7..=7).map(move |z| (y, z)))
            .flat_map(|(y, z)| (-7..=7).map(move |x| corner + IVec3::new(x, y, z)))
            .filter(|&pos| vent.reaches(pos))
            .collect();
        spots.iter().all(|&pos| self.block(pos).is_some()).then_some(spots)
    }

    /// Pushes up to `supply` parts of lava into a crater until it reaches a level, which is
    /// the amount in one of its columns. Crusts melt again. Tells how much went in.
    pub fn fill_crater(&mut self, vent: &Vent, level: i32, supply: i32) -> i32 {
        if self.role == Role::Guest {
            return 0;
        }
        let mut left = supply;
        for pos in self.crater(vent).unwrap_or_default() {
            let wanted = (level - (pos.y - vent.floor()) * water::CAPACITY).min(water::CAPACITY);
            if wanted <= 0 || left <= 0 {
                break;
            }
            match self.solid_block(pos) {
                Some(Block::Basalt | Block::Obsidian) => self.carve(pos, WHOLE),
                _ => {}
            }
            let Some((block, 0)) = self.space(pos) else {
                continue;
            };
            if !(block == Block::Air || block.is_lava() || block.is_water()) {
                continue;
            }
            let held = block.lava_amount();
            let added = (wanted - held).min(left);
            if added > 0 {
                self.set_lava(pos, held + added, heat::LAVA_TEMPERATURE);
                self.restless.insert(pos);
                left -= added;
            }
            // Heat keeps rising from below here, so it never cools.
            self.heat.remove(pos);
        }
        supply - left
    }

    /// Lets the lake in a crater sink to a level. Tells whether it's loaded, because
    /// otherwise nothing happens.
    pub fn drain_crater(&mut self, vent: &Vent, level: i32) -> bool {
        if self.role == Role::Guest {
            return false;
        }
        let Some(spots) = self.crater(vent) else {
            return false;
        };
        for pos in spots {
            let wanted = (level - (pos.y - vent.floor()) * water::CAPACITY).clamp(0, water::CAPACITY);
            if self.block(pos).is_some_and(|block| block.lava_amount() > wanted) {
                self.set_block(pos, Block::lava(wanted));
            }
        }
        true
    }

    /// Breaks a gap through the rim of a crater, down to where its lake usually stands.
    pub fn breach(&mut self, vent: &Vent, direction: Vec2) {
        if self.role == Role::Guest {
            return;
        }
        let mut gap = HashSet::new();
        for along in (12..=23).map(|i| i as f32 * 0.5) {
            for across in (-3..=3).map(|i| i as f32 * 0.5) {
                let spot = vent.middle.as_vec2() + direction * along + direction.perp() * across;
                gap.insert(spot.round().as_ivec2());
            }
        }
        for spot in gap {
            for y in vent.summit - 3..=vent.summit + 3 {
                self.carve(IVec3::new(spot.x, y, spot.y), WHOLE);
            }
        }
    }

    /// Leaves some lava where a lump of it came down.
    pub fn land_lava(&mut self, point: Vec3, amount: i32, temperature: f32) {
        if self.role == Role::Guest {
            return;
        }
        let pos = point.floor().as_ivec3();
        lava::splash(self, pos, amount, temperature);
        self.restless.extend([pos, pos + IVec3::Y]);
    }

    /// Height of the land without its details, which is what steers the wind.
    pub fn rough_height(&self, spot: Vec2) -> f32 {
        self.terrain.rough_height(spot)
    }

    /// How hard plates grind past each other below a spot, from 0 up to about 2.
    pub fn strain(&self, spot: Vec2) -> f32 {
        self.terrain.strain(spot)
    }

    /// Average temperature at a point, and how humid the climate is there.
    pub fn climate(&self, point: Vec3) -> (f32, f32) {
        let climate = self.terrain.climate(Vec2::new(point.x, point.z));
        (climate.temperature(point.y), climate.humidity())
    }

    /// Height where rain would land in a column, or nothing if it isn't loaded.
    pub fn roof(&self, x: i32, z: i32) -> Option<i32> {
        let (chunk_pos, local) = split(IVec3::new(x, 0, z));
        let chunk = self.chunks.get(&chunk_pos)?;
        let top = (0..HEIGHT)
            .rev()
            .find(|&y| chunk.get(local.with_y(y)) != Block::Air)
            .map_or(0, |y| y + 1);
        // What's left of carved blocks can stick out above that.
        if chunk.remains().is_empty() {
            return Some(top);
        }
        let highest = (top..HEIGHT)
            .take_while(|&y| y < top + 8)
            .filter(|&y| chunk.remains().contains_key(&local.with_y(y)))
            .last();
        Some(highest.map_or(top, |y| y + 1))
    }

    /// A dry spot to begin at, just above the ground.
    pub fn start(&self) -> Vec3 {
        let spot = self.terrain.start();
        IVec3::new(spot.x, self.surface(spot.x, spot.y) + 1, spot.y).as_vec3()
    }

    /// What someone is looking at, if it's close enough to touch.
    pub fn aim(&self, eye: Vec3, direction: Vec3) -> Option<Aim> {
        let hit = self.raycast(eye, direction)?;
        Some(Aim {
            pos: hit.pos(),
            cell: hit.cell,
            beside: block_of(hit.cell + hit.normal),
        })
    }

    /// Removes a block, and gives what it was.
    pub fn dig_at(&mut self, pos: IVec3) -> Option<Block> {
        let is_there = |block: &Block| *block != Block::Air && !block.is_water();
        let block = self.solid_block(pos).filter(is_there)?;
        // The bottom layer stays, so nobody digs a hole out of the world.
        if pos.y == 0 {
            return None;
        }
        if self.remains(pos).is_some() {
            self.carve(pos, WHOLE);
        } else {
            self.set_block(pos, Block::Air);
        }
        Some(block)
    }

    /// The kind of block somewhere, even if it's carved.
    pub fn solid_block(&self, pos: IVec3) -> Option<Block> {
        match self.remains(pos) {
            Some(remains) => Some(remains.block),
            None => self.block(pos),
        }
    }

    /// Rips a block out, however hard it is, and gives what it was. Explosives go off instead.
    pub fn tear(&mut self, pos: IVec3) -> Option<Block> {
        if self.role == Role::Guest || pos.y <= 0 {
            return None;
        }
        let block = self.solid_block(pos).filter(|block| block.is_solid())?;
        if block == Block::Tnt {
            self.light_fuse(pos, CHAIN_SECONDS);
            return None;
        }
        if self.remains(pos).is_some() {
            self.carve(pos, WHOLE);
        } else {
            self.set_block(pos, Block::Air);
        }
        Some(block)
    }

    /// Changes where the usual rules don't hold.
    pub fn set_zones(&mut self, zones: Vec<Zone>) {
        self.zones = zones;
    }

    fn is_slowed(&self, pos: IVec3) -> bool {
        self.zones.iter().any(|zone| zone.is_slow && zone.contains(pos))
    }

    /// Wears down everything exposed around a point, as many seconds of running water would. Frost
    /// and heat crack rock, so it goes faster where it's freezing or very hot.
    pub fn corrode(&mut self, middle: Vec3, radius: f32, seconds: f32) {
        if self.role == Role::Guest {
            return;
        }
        let (center, reach) = (middle.floor().as_ivec3(), radius.ceil() as i32);
        let wide = 2 * reach + 1;
        let mut random = self.random;
        let mut worn = Vec::new();
        for i in 0..wide.pow(3) {
            let pos = center + IVec3::new(i % wide, i / (wide * wide), i / wide % wide) - reach;
            if pos.y <= 0 || (pos.as_vec3() + 0.5).distance(middle) > radius {
                continue;
            }
            let Some((_, cells)) = self.space(pos).filter(|(_, cells)| *cells != 0) else {
                continue;
            };
            let chance = self.solid_block(pos).map_or(0.0, Block::erosion_chance);
            if chance == 0.0 {
                continue;
            }
            let temperature = self.heat.get(pos).unwrap_or_else(|| self.natural_temperature(pos));
            let frost = (-(temperature / 5.0).powi(2)).exp();
            let heat = ((temperature - 30.0) / 25.0).clamp(0.0, 3.0);
            if next_random(&mut random) < (-chance * seconds * (1.0 + 2.0 * frost + heat)).exp() {
                continue;
            }
            let is_open = |cell| self.is_cell_open(pos * CELLS + cell).unwrap_or(false);
            worn.push((pos, shape::wash(cells, is_open, || next_random(&mut random))));
        }
        self.random = random;
        for (pos, cells) in worn.into_iter().filter(|(_, cells)| *cells != 0) {
            self.carve(pos, cells);
        }
    }

    /// Whatever would be at a position if nothing had ever happened there.
    fn natural_block(&mut self, pos: IVec3) -> Block {
        let (chunk_pos, local) = split(pos);
        if self.natural.len() >= MOST_NATURAL && !self.natural.contains_key(&chunk_pos) {
            self.natural.clear();
        }
        let terrain = &self.terrain;
        self.natural.entry(chunk_pos).or_insert_with(|| terrain.generate(chunk_pos)).get(local)
    }

    /// Brings back some of the land around a point where it's gone or worn, from the bottom up, and
    /// tells how many blocks that were. Whatever someone built stays, and treasure doesn't come back.
    pub fn mend(&mut self, middle: Vec3, radius: f32, most: usize, is_taken: impl Fn(IVec3) -> bool) -> usize {
        if self.role == Role::Guest {
            return 0;
        }
        let (first, _) = split((middle - radius).floor().as_ivec3());
        let (last, _) = split((middle + radius).floor().as_ivec3());
        let wide = last.x - first.x + 1;
        let mut spots = Vec::new();
        for i in 0..wide * (last.y - first.y + 1) {
            let chunk_pos = first + IVec2::new(i % wide, i / wide);
            if !self.chunks.contains_key(&chunk_pos) || self.old_land.contains(&chunk_pos) {
                continue;
            }
            let origin = IVec3::new(chunk_pos.x, 0, chunk_pos.y) * SIZE;
            let edits = self.edits.get(&chunk_pos).into_iter().flat_map(HashMap::keys);
            let carvings = self.carvings.get(&chunk_pos).into_iter().flat_map(HashMap::keys);
            let all = edits.chain(carvings).map(|&local| origin + local);
            spots.extend(all.filter(|pos| pos.y > 0 && (pos.as_vec3() + 0.5).distance(middle) <= radius));
        }
        spots.sort_unstable_by_key(|pos| (pos.y, pos.x, pos.z));
        spots.dedup();
        let mut count = 0;
        for pos in spots {
            if count >= most {
                break;
            }
            let remains = self.remains(pos);
            let is_gone = matches!(self.block(pos), Some(Block::Air | Block::Flow(_)));
            if !(remains.is_some() || is_gone) || self.held.contains_key(&pos) || is_taken(pos) {
                continue;
            }
            let natural = self.natural_block(pos);
            if !natural.is_solid() {
                continue;
            }
            let plain = match natural {
                Block::CoalOre | Block::IronOre | Block::CopperOre | Block::GoldOre | Block::DiamondOre => Block::Stone,
                Block::Crystal | Block::BandedIron | Block::Sulfur | Block::Mod(_) => Block::Stone,
                other => other,
            };
            let block = match remains {
                Some(remains) if remains.block == natural || remains.block == plain => remains.block,
                Some(_) => continue,
                None => plain,
            };
            self.set_block(pos, block);
            count += 1;
        }
        count
    }

    /// Throws loose soil that a push reaches along the ground, and tells how much of it moved.
    pub fn fling(&mut self, shove: &Shove, is_taken: impl Fn(IVec3) -> bool) -> usize {
        if self.role == Role::Guest {
            return 0;
        }
        let (center, reach) = (shove.from.floor().as_ivec3(), shove.range.ceil() as i32);
        let wide = 2 * reach + 1;
        let is_free = |world: &Self, pos: IVec3| world.space(pos) == Some((Block::Air, 0));
        let mut loose = Vec::new();
        for i in 0..wide.pow(3) {
            let pos = center + IVec3::new(i % wide, i / (wide * wide), i / wide % wide) - reach;
            let middle = pos.as_vec3() + 0.5;
            let Some(speed) = shove.on(middle) else {
                continue;
            };
            if pos.y > 0 && self.block(pos).is_some_and(Block::is_loose) && is_free(self, pos + IVec3::Y) {
                loose.push((middle.distance(shove.from), pos, speed));
            }
        }
        loose.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut count = 0;
        for (_, pos, speed) in loose {
            if count >= MOST_FLUNG {
                break;
            }
            let way = speed.with_y(0.0).normalize_or_zero();
            let mut target = pos + IVec3::Y;
            for step in 1..=FLUNG_FAR {
                let next = (pos.as_vec3() + Vec3::new(0.5, 1.5, 0.5) + way * step as f32).floor().as_ivec3();
                if !is_free(self, next) {
                    break;
                }
                target = next;
            }
            if (target.x, target.z) == (pos.x, pos.z) {
                continue;
            }
            while target.y > 1 && is_free(self, target - IVec3::Y) {
                target.y -= 1;
            }
            if is_taken(target) || !is_free(self, pos + IVec3::Y) {
                continue;
            }
            if let Some(block) = self.tear(pos) {
                self.place_at(target, block, |_| false);
                count += 1;
            }
        }
        count
    }

    /// Whether what's at a position is different from how it came to be.
    pub fn is_changed(&self, pos: IVec3) -> bool {
        let (chunk_pos, local) = split(pos);
        self.edits.get(&chunk_pos).is_some_and(|edits| edits.contains_key(&local))
    }

    /// Every column where something may have been built, with some room around them.
    pub fn built_columns(&self) -> HashSet<IVec2> {
        let mut columns = HashSet::new();
        for (chunk_pos, edits) in &self.edits {
            let solid = edits.iter().filter(|(_, block)| block.is_solid()).map(|(pos, _)| pos);
            let carved = self.carvings.get(chunk_pos).into_iter().flat_map(HashMap::keys);
            columns.extend(solid.chain(carved).map(|pos| *chunk_pos * SIZE + IVec2::new(pos.x, pos.z)));
        }
        let near = |column: IVec2| (-2..=2).flat_map(move |x| (-2..=2).map(move |z| column + IVec2::new(x, z)));
        columns.into_iter().flat_map(near).collect()
    }

    /// Sets how much water is in a position while a wave passes, if there's room for any. The
    /// sea can be drained like this too. Once it's back to how it was, that's the end of it.
    pub fn hold_water(&mut self, pos: IVec3, amount: i32) {
        if self.role == Role::Guest {
            return;
        }
        let (before, was_untouched) = match self.held.get(&pos) {
            Some(&held) => held,
            None => match self.space(pos) {
                Some((block @ (Block::Air | Block::Flow(_) | Block::Water), 0)) => {
                    (block, !self.is_changed(pos))
                }
                _ => return,
            },
        };
        let is_back = match before {
            Block::Water => amount >= (water::LAKE_LEVEL * water::CAPACITY as f32) as i32,
            _ => amount == 0,
        };
        if !is_back {
            self.held.entry(pos).or_insert((before, was_untouched));
            self.set_amount(pos, amount);
            return;
        }
        if self.held.remove(&pos).is_none() {
            return;
        }
        let block = if before == Block::Water { before } else { Block::Air };
        self.set_liquid(pos, block);
        // Everything is as it was before the wave, so there's nothing to save.
        let (chunk_pos, local) = split(pos);
        if was_untouched && let Some(edits) = self.edits.get_mut(&chunk_pos) {
            edits.remove(&local);
        }
    }

    /// How much water a wave is moving about, in blocks, and how much of the sea is missing.
    #[cfg(test)]
    pub fn held_water(&self) -> (i32, i32) {
        let (mut there, mut gone) = (0, 0);
        for (&pos, &(before, _)) in &self.held {
            let amount = match self.block(pos) {
                Some(Block::Flow(amount)) => amount as i32,
                _ => 0,
            };
            if before == Block::Water {
                gone += water::CAPACITY - amount;
            } else {
                there += amount;
            }
        }
        (there / water::CAPACITY, gone / water::CAPACITY)
    }
    /// Leaves some of that water behind, which flows like any other from now on.
    pub fn release_water(&mut self, pos: IVec3, amount: i32) {
        if self.held.contains_key(&pos) {
            self.hold_water(pos, amount);
            self.held.remove(&pos);
            self.unsettle(pos);
        }
    }

    /// What feet at some point are standing on, or wading through.
    pub fn footing(&self, feet: Vec3) -> Option<Block> {
        let here = self.block((feet + Vec3::Y * 0.05).floor().as_ivec3())?;
        if here.is_water() || here.is_lava() {
            return Some(here);
        }
        self.solid_block((feet - Vec3::Y * 0.1).floor().as_ivec3())
            .filter(|&block| block != Block::Air)
    }

    /// Chips a small piece off around a cell, and gives what it was.
    pub fn chisel_at(&mut self, cell: IVec3) -> Option<Block> {
        let block = self.solid_block(block_of(cell));
        // The piece may be part of several blocks.
        for (pos, cells) in bite(cell) {
            self.carve(pos, cells);
        }
        block
    }

    /// Lights an explosive, and tells whether there was one.
    pub fn ignite_at(&mut self, pos: IVec3) -> bool {
        let is_explosive = self.block(pos) == Some(Block::Tnt);
        if is_explosive {
            self.light_fuse(pos, FUSE_SECONDS);
        }
        is_explosive
    }
    /// Makes an explosive go off within some seconds.
    fn light_fuse(&mut self, pos: IVec3, seconds: f32) {
        let left = self.fuses.entry(pos).or_insert(seconds);
        *left = left.min(seconds);
        self.mark_dirty(split(pos).0);
    }

    /// Where things blew up since the last time this was asked.
    pub fn take_blasts(&mut self) -> Vec<Vec3> {
        std::mem::take(&mut self.blasts)
    }

    /// Where water boiled away since the last time this was asked.
    pub fn take_steams(&mut self) -> Vec<Vec3> {
        std::mem::take(&mut self.steams)
    }

    fn add_steam(&mut self, pos: IVec3) {
        if self.steams.len() < MAX_STEAMS {
            self.steams.push(pos.as_vec3() + Vec3::new(0.5, 0.8, 0.5));
        }
    }

    /// The nearest burning fuse, if any.
    pub fn nearest_fuse(&self, point: Vec3) -> Option<Vec3> {
        let away = |fuse: &Vec3| fuse.distance_squared(point);
        self.fuses
            .keys()
            .map(|pos| pos.as_vec3() + 0.5)
            .min_by(|a, b| away(a).total_cmp(&away(b)))
    }

    /// How much of the way from one point to another is through something solid, from 0 to 1.
    /// Sound also gets over the top of things, if that's open.
    pub fn muffle(&self, ears: Vec3, at: Vec3) -> f32 {
        const STEP: f32 = 0.5;
        // Only what's near the ears counts. Sound finds its way around the rest.
        const FURTHEST: f32 = 40.0;
        let thickness = |from: Vec3, to: Vec3, spare: f32| {
            let away = to - from;
            let distance = away.length();
            let way = away / distance.max(0.001);
            let count = ((distance - spare).min(FURTHEST) / STEP).max(0.0) as i32;
            let solid = (1..=count).filter(|&i| self.is_solid_at(from + way * (i as f32 * STEP)) == Some(true));
            solid.count() as f32 * STEP
        };
        let straight = thickness(ears, at, 1.0);
        if straight <= 0.0 {
            return 0.0;
        }
        let over = (ears + at) * 0.5 + Vec3::Y * (3.0 + ears.distance(at) * 0.15);
        let around = 0.7 + thickness(ears, over, 0.0) + thickness(at + Vec3::Y, over, 0.0);
        1.0 - (-0.55 * straight.min(around)).exp()
    }

    /// The moving water and the lava that can be heard from a point.
    pub fn liquids_near(&self, point: Vec3) -> [Source; 2] {
        let nearness = |pos: IVec3| {
            let distance = (pos.as_vec3() + 0.5).distance_squared(point);
            1.0 / (1.0 + distance * 0.08)
        };
        let (mut water, mut lava) = (Chorus::default(), Chorus::default());
        let offset = |pos: IVec3| pos.as_vec3() + 0.5 - point;
        for (&pos, &current) in &self.currents {
            if pos.as_vec3().distance_squared(point) < 600.0 {
                water.add(offset(pos), nearness(pos) * current as f32 * 0.02);
            }
        }
        let middle = point.floor().as_ivec3();
        for y in -5..=4 {
            for z in -7..=7 {
                for x in -7..=7 {
                    let pos = middle + IVec3::new(x, y, z);
                    match self.block(pos) {
                        Some(block) if block.is_lava() => lava.add(offset(pos), nearness(pos) * 0.05),
                        // Guests don't know how fast it runs, only that it does.
                        Some(Block::Flow(_)) if self.role == Role::Guest => {
                            water.add(offset(pos), nearness(pos) * 0.05);
                        }
                        // Small waves lap at the surface.
                        Some(Block::Water) if self.block(pos + IVec3::Y) == Some(Block::Air) => {
                            water.add(offset(pos), nearness(pos) * 0.008);
                        }
                        _ => {}
                    }
                }
            }
        }
        [water, lava].map(|chorus| {
            let source = chorus.source();
            let muffle = if source.level > 0.0 { self.muffle(point, point + source.offset) } else { 0.0 };
            Source { muffle, ..source }
        })
    }

    /// Tells what the weather is like for fires.
    pub fn set_weather(&mut self, wind: Vec2, rainfall: f32, wetness: f32) {
        (self.wind, self.rainfall, self.wetness) = (wind, rainfall, wetness);
    }

    /// Tells what there is to measure in the air.
    pub fn set_air(&mut self, air: meters::Air) {
        self.air = air;
    }

    /// Burning blocks within some distance of a point.
    pub fn fires_near(&self, point: Vec3, reach: f32) -> Vec<(IVec3, Block)> {
        self.fires
            .keys()
            .filter(|pos| pos.as_vec3().distance(point) < reach)
            .filter_map(|&pos| Some((pos, self.solid_block(pos)?)))
            .collect()
    }

    /// How loud the fires around a point are, and where.
    pub fn fire_noise(&self, point: Vec3) -> Source {
        let mut chorus = Chorus::default();
        for pos in self.fires.keys() {
            let offset = pos.as_vec3() + 0.5 - point;
            chorus.add(offset, 0.25 / (1.0 + offset.length_squared() * 0.04));
        }
        let source = chorus.source();
        let muffle = if source.level > 0.01 { self.muffle(point, point + source.offset) } else { 0.0 };
        Source { muffle, ..source }
    }

    /// Where things caught fire since the last time this was asked.
    pub fn take_kindled(&mut self) -> Vec<Vec3> {
        std::mem::take(&mut self.kindled)
    }

    /// Sets a block on fire, if it burns.
    pub fn kindle(&mut self, pos: IVec3) {
        if self.role == Role::Guest {
            return;
        }
        let Some(fuel) = self.solid_block(pos).and_then(Block::fuel) else {
            return;
        };
        if self.fires.contains_key(&pos) {
            return;
        }
        let around = SIDES.into_iter().chain([IVec3::Y, IVec3::NEG_Y]);
        let has_air = around.into_iter().any(|step| {
            let space = self.space(pos + step);
            space.is_some_and(|(block, cells)| block == Block::Air && cells != WHOLE)
        });
        if !has_air {
            // Buried under lava it only chars.
            if fuel.leaves != Block::Air {
                self.burn_up(pos, fuel.leaves);
            }
            return;
        }
        if self.fires.len() < MAX_FIRES {
            let seconds = fuel.seconds * (0.7 + 0.6 * next_random(&mut self.random));
            self.fires.insert(pos, seconds);
            self.kindled.push(pos.as_vec3() + 0.5);
            self.relight(pos);
        }
    }

    fn burn_up(&mut self, pos: IVec3, leaves: Block) {
        if self.remains(pos).is_some() {
            self.carve(pos, WHOLE);
        } else {
            self.set_block(pos, leaves);
        }
    }

    /// Redraws everything that firelight at a position reaches.
    fn relight(&mut self, pos: IVec3) {
        let reach = IVec3::new(light::REACH, 0, light::REACH);
        let ((first, _), (last, _)) = (split(pos - reach), split(pos + reach));
        for z in first.y..=last.y {
            for x in first.x..=last.x {
                self.mark_dirty(IVec2::new(x, z));
            }
        }
    }

    fn update_fires(&mut self, dt: f32) {
        self.fire_timer += dt;
        if self.fire_timer < FIRE_INTERVAL {
            return;
        }
        self.fire_timer = 0.0;
        let mut licked = Vec::new();
        for (pos, left) in std::mem::take(&mut self.fires) {
            // It may have been dug up, or be too far away by now.
            if self.is_slowed(pos) && next_random(&mut self.random) > 1.0 / SLOW_STEPS as f32 {
                self.fires.insert(pos, left);
                continue;
            }
            let Some(fuel) = self.solid_block(pos).and_then(Block::fuel) else {
                self.relight(pos);
                continue;
            };
            let mut sides = SIDES.into_iter().chain([IVec3::Y]);
            let is_soaked = sides.any(|step| self.block(pos + step).is_some_and(Block::is_water));
            let is_rained_out = self.rainfall > 0.05
                && next_random(&mut self.random) < self.rainfall * FIRE_INTERVAL
                && self.roof(pos.x, pos.z).is_some_and(|roof| roof <= pos.y + 1);
            if is_soaked || is_rained_out {
                self.add_steam(pos);
                self.relight(pos);
                continue;
            }
            let left = left - FIRE_INTERVAL;
            if left <= 0.0 {
                self.burn_up(pos, fuel.leaves);
                self.relight(pos);
                continue;
            }
            self.fires.insert(pos, left);
            if next_random(&mut self.random) < LICKS_PER_SECOND * FIRE_INTERVAL {
                // Flames reach up, and lean with the wind.
                let mut near = |low: f32, high: f32| {
                    low + (high - low) * next_random(&mut self.random)
                };
                let lean = (self.wind * LEANS).clamp_length_max(1.2);
                let away = Vec3::new(near(-1.5, 1.5) + lean.x, near(-1.5, 2.5), near(-1.5, 1.5) + lean.y);
                licked.push(pos + away.round().as_ivec3());
            }
        }
        for pos in licked {
            let block = self.solid_block(pos);
            if block == Some(Block::Tnt) {
                self.light_fuse(pos, FUSE_SECONDS);
            }
            let catches = block.and_then(Block::fuel).map_or(0.0, |fuel| fuel.catches);
            if next_random(&mut self.random) < catches * (1.0 - 0.85 * self.wetness) {
                self.kindle(pos);
            }
        }
    }

    fn update_fuses(&mut self, dt: f32) {
        let mut fuses = std::mem::take(&mut self.fuses);
        let (mut due, mut changed) = (Vec::new(), Vec::new());
        fuses.retain(|&pos, left| {
            // It may have been dug up, or be too far away by now.
            if self.block(pos) != Some(Block::Tnt) {
                return false;
            }
            let was_bright = is_flashing(*left);
            *left -= dt;
            if is_flashing(*left) != was_bright {
                changed.push(split(pos).0);
            }
            let explodes = *left <= 0.0 && due.len() < MAX_BLASTS_PER_FRAME;
            if explodes {
                due.push(pos);
            }
            !explodes
        });
        self.fuses = fuses;
        for chunk_pos in changed {
            self.mark_dirty(chunk_pos);
        }
        for pos in due {
            self.explode(pos);
        }
    }

    /// Blows a rough hole in the ground. Springs, lakes and lava stay, and flow into it.
    fn explode(&mut self, center: IVec3) {
        self.set_block(center, Block::Air);
        self.blasts.push(center.as_vec3() + 0.5);
        let reach = BLAST_RADIUS.ceil() as i32;
        for y in -reach..=reach {
            for z in -reach..=reach {
                for x in -reach..=reach {
                    let offset = IVec3::new(x, y, z);
                    let pos = center + offset;
                    let random = next_random(&mut self.random);
                    if self.block(pos) == Some(Block::Tnt) {
                        if offset.as_vec3().length() <= BLAST_RADIUS {
                            self.light_fuse(pos, CHAIN_SECONDS * (0.25 + 0.75 * random));
                        }
                        continue;
                    }
                    let radius = BLAST_RADIUS * (0.85 + 0.15 * random);
                    let blasted = shape::all_cells()
                        .filter(|cell| {
                            let inside = (cell.as_vec3() + 0.5) / CELLS as f32 - 0.5;
                            (offset.as_vec3() + inside).length() <= radius
                        })
                        .fold(0, |cells, cell| cells | shape::bit(cell));
                    if blasted != 0 {
                        self.carve(pos, blasted);
                    }
                }
            }
        }
    }

    /// Takes some cells off a block.
    fn carve(&mut self, pos: IVec3, removed: u64) {
        if !(1..HEIGHT).contains(&pos.y) {
            return;
        }
        let (chunk_pos, local) = split(pos);
        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            return;
        };
        let block = chunk.get(local);
        let before = match chunk.remains().get(&local) {
            Some(&remains) => remains,
            None if block.is_solid() => Remains {
                block,
                cells: WHOLE,
            },
            None => return,
        };
        // Half an explosive is no use to anyone, so it comes off whole.
        let removed = if before.block == Block::Tnt { WHOLE } else { removed };
        let cells = before.cells & !removed;
        if cells == before.cells {
            return;
        }
        let chunk = Arc::make_mut(chunk);
        if before.cells == WHOLE && block.is_solid() {
            // The hollow part starts out empty. Any water around will find its way in.
            chunk.set(local, Block::Air);
            self.circuits.remove(pos);
            self.edits
                .entry(chunk_pos)
                .or_default()
                .insert(local, Block::Air);
            self.heat.remove(pos);
        }
        let carvings = self.carvings.entry(chunk_pos).or_default();
        if cells == 0 {
            chunk.set_remains(local, None);
            carvings.remove(&local);
        } else {
            let remains = Remains { cells, ..before };
            chunk.set_remains(local, Some(remains));
            carvings.insert(local, remains);
        }
        self.note(pos);
        let changes_light = cells == 0 || shape::opens_side(before.cells, cells);
        self.wake(pos, changes_light || before.cells == WHOLE);
    }

    /// What's left of a block, if it's carved.
    fn remains(&self, pos: IVec3) -> Option<Remains> {
        let (chunk_pos, local) = split(pos);
        self.chunks.get(&chunk_pos)?.remains().get(&local).copied()
    }

    /// A block, or whatever fills the hollow part if it's carved, and which of its cells
    /// are solid.
    pub fn space(&self, pos: IVec3) -> Option<(Block, u64)> {
        let block = self.block(pos)?;
        let cells = match self.remains(pos) {
            Some(remains) => remains.cells,
            None if block.is_solid() => WHOLE,
            None => 0,
        };
        Some((block, cells))
    }

    /// Whether anything can be seen through at a cell, or nothing if it isn't loaded.
    fn is_cell_open(&self, cell: IVec3) -> Option<bool> {
        let pos = block_of(cell);
        let (block, cells) = self.space(pos)?;
        if let Block::LavaFlow(amount) = block {
            let height = shape::surface(cells, amount as i32) * CELLS as f32;
            if ((cell.y - pos.y * CELLS) as f32) < height {
                return Some(false);
            }
        }
        Some(block.is_see_through() && cells & shape::bit(cell - pos * CELLS) == 0)
    }

    /// Puts a block somewhere, or fills up a carved one. `is_taken` tells where someone is
    /// standing, which only water can share. Tells whether it worked.
    pub fn place_at(&mut self, pos: IVec3, block: Block, is_taken: impl Fn(IVec3) -> bool) -> bool {
        let is_free = self.block(pos).is_some_and(Block::is_see_through);
        if !is_free || block.is_kit() || !(block.is_water() || !is_taken(pos)) {
            return false;
        }
        self.set_block(pos, block);
        match block {
            _ if self.role == Role::Guest => {}
            Block::Lava => self.heat.set(pos, heat::LAVA_TEMPERATURE),
            Block::Ice => self.heat.set(pos, heat::PLACED_ICE_TEMPERATURE),
            _ => {}
        }
        true
    }
    /// The block at a world position, or nothing if that chunk isn't loaded.
    pub fn block(&self, pos: IVec3) -> Option<Block> {
        if !(0..HEIGHT).contains(&pos.y) {
            return Some(Block::Air);
        }
        let (chunk_pos, local) = split(pos);
        Some(self.chunks.get(&chunk_pos)?.get(local))
    }

    /// The block being looked at and its temperature.
    pub fn inspect(&self, eye: Vec3, direction: Vec3) -> Option<(Block, f32)> {
        let pos = self.raycast(eye, direction)?.pos();
        let block = match self.remains(pos) {
            Some(remains) => remains.block,
            None => self.block(pos)?,
        };
        // Nobody needs to know how much of it there is.
        let block = if block.is_lava() { Block::Lava } else { block };
        let natural = heat::at_rest(block, self.natural_temperature(pos));
        Some((block, self.heat.get(pos).unwrap_or(natural)))
    }

    /// Sets how much warmer or colder the weather makes the surface.
    pub fn set_chill(&mut self, chill: f32) {
        self.chill = chill;
    }

    /// Temperature somewhere before anything heats or cools it.
    fn natural_temperature(&self, pos: IVec3) -> f32 {
        let climate = self.climates.get(&split(pos).0).copied().unwrap_or_default();
        let depth = (SEA_LEVEL - pos.y).max(0) as f32;
        climate.temperature(pos.y as f32)
            + depth * GEOTHERMAL
            + self.chill * (1.0 - depth / WEATHER_DEPTH).max(0.0)
    }

    /// Freezes or thaws random spots of open water around the viewer, if it's cold or warm
    /// enough there.
    fn weather_surface(&mut self, viewer: IVec3) {
        for _ in 0..SURFACE_TRIES {
            let mut offset = || {
                let random = next_random(&mut self.random) * 2.0 - 1.0;
                (random * SURFACE_RADIUS as f32) as i32
            };
            let (x, z) = (viewer.x + offset(), viewer.z + offset());
            let Some(roof) = self.roof(x, z) else {
                continue;
            };
            let pos = IVec3::new(x, roof - 1, z);
            if self.can_freeze_over(pos) {
                self.set_block(pos, Block::Ice);
            } else if self.can_thaw(pos) {
                self.thaw(pos);
            }
        }
    }

    fn thaw(&mut self, pos: IVec3) {
        let is_lake = SIDES
            .into_iter()
            .chain([IVec3::NEG_Y])
            .any(|step| self.block(pos + step) == Some(Block::Water));
        let melted = if is_lake {
            Block::Water
        } else {
            Block::Flow(heat::MELTED_ICE)
        };
        self.set_block(pos, melted);
    }

    /// Heats up the spot where lightning lands.
    pub fn strike(&mut self, target: Vec3) {
        if self.role == Role::Guest {
            return;
        }
        let top = target.floor().as_ivec3() - IVec3::Y;
        if matches!(self.block(top), Some(Block::Part(Part::LightningRod, _))) {
            // It goes through the rod without heating anything.
            self.circuits.surge(top);
            return;
        }
        let mut spots = vec![(top, 3500.0), (top - IVec3::Y, 2600.0)];
        // The heat branches out unevenly, so every scar has its own shape.
        for z in -2..=2i32 {
            for x in -2..=2i32 {
                let distance = (x * x + z * z) as f32;
                if distance > 0.0 && distance < 6.0 {
                    let reach = 0.35 + 1.3 * next_random(&mut self.random);
                    let temperature = 1900.0 * reach / distance.sqrt();
                    spots.push((top + IVec3::new(x, 0, z), temperature));
                    spots.push((top + IVec3::new(x, -1, z), temperature * 0.6));
                }
            }
        }
        for (pos, temperature) in spots {
            // Carved blocks are too thin to melt, so they shatter.
            self.carve_remains_away(pos);
            if self.block(pos).is_some_and(|block| block != Block::Air) {
                let hottest = self.heat.get(pos).unwrap_or(temperature).max(temperature);
                self.heat.set(pos, hottest);
            }
        }
    }

    fn carve_remains_away(&mut self, pos: IVec3) {
        if self.remains(pos).is_some() {
            self.carve(pos, WHOLE);
        }
    }

    fn update_heat(&mut self, viewer: IVec3, dt: f32) {
        self.heat_timer += dt;
        if self.heat_timer >= HEAT_INTERVAL {
            self.heat_timer = 0.0;
            let mut heat = std::mem::take(&mut self.heat);
            let (changes, glowing) =
                heat.step(&|pos| self.block(pos), &|pos| self.natural_temperature(pos));
            self.heat = heat;
            for (pos, block) in changes {
                if block == Block::Tnt {
                    self.light_fuse(pos, FUSE_SECONDS);
                    continue;
                }
                if block.fuel().is_some() {
                    self.kindle(pos);
                    continue;
                }
                let old = self.block(pos).unwrap_or(Block::Air);
                if old.is_water() && block == Block::Air || block == Block::Obsidian {
                    self.add_steam(pos);
                }
                if matches!(old, Block::LavaFlow(_)) && block.is_solid() {
                    self.set_as_rock(pos, block);
                    continue;
                }
                // Water in a carved block can't freeze, as there's only room for one solid.
                if block.is_see_through() || self.remains(pos).is_none() {
                    self.change_block(pos, block);
                }
            }
            for pos in glowing {
                self.mark_dirty(split(pos).0);
            }
        }

        self.lava_timer += dt;
        if self.lava_timer >= LAVA_INTERVAL {
            self.lava_timer = 0.0;
            self.step_lava();
        }

        self.freeze_timer += dt;
        if self.freeze_timer >= FREEZE_INTERVAL {
            self.freeze_timer = 0.0;
            self.weather_surface(viewer);
            for i in 0..self.guests.len() {
                self.weather_surface(self.guests[i]);
            }
            for pos in std::mem::take(&mut self.chilling) {
                let freezes = self.can_freeze_over(pos);
                if !freezes && !self.can_thaw(pos) {
                    continue;
                }
                if next_random(&mut self.random) >= FREEZE_CHANCE {
                    self.chilling.insert(pos);
                } else if freezes {
                    self.set_block(pos, Block::Ice);
                } else {
                    self.thaw(pos);
                }
            }
        }
    }

    /// Moves lava on by one step.
    fn step_lava(&mut self) {
        let mut positions = Vec::new();
        for pos in std::mem::take(&mut self.restless) {
            if !self.block(pos).is_some_and(Block::is_lava) {
                continue;
            }
            let is_wet = SIDES
                .into_iter()
                .chain([IVec3::Y, IVec3::NEG_Y])
                .any(|step| self.block(pos + step).is_some_and(Block::is_water));
            if is_wet && self.heat.get(pos).is_none() {
                // Water chills the skin of a pool to glass, which protects the rest.
                self.add_steam(pos);
                self.set_as_rock(pos, Block::Obsidian);
            } else {
                positions.push(pos);
            }
        }
        // Lowest first, so that it moves down one block at a time. Taking turns with the rest
        // of the order stops it from preferring one direction.
        let turn = if next_random(&mut self.random) < 0.5 { 1 } else { -1 };
        positions.sort_unstable_by_key(|pos| (pos.y, pos.x * turn, pos.z * turn));
        if positions.len() > MAX_FLOWING {
            let waiting = positions.split_off(MAX_FLOWING);
            self.restless.extend(waiting);
        }
        let mut random = self.random;
        let awake = lava::step(self, &positions, LAVA_INTERVAL, || next_random(&mut random));
        self.random = random;
        self.restless.extend(awake);
    }

    /// Turns the lava in a position into rock that takes up as much room as the lava did, to
    /// the nearest layer of cells.
    fn set_as_rock(&mut self, pos: IVec3, rock: Block) {
        let Some((block, cells)) = self.space(pos) else {
            return;
        };
        let amount = block.lava_amount();
        let mut left = amount;
        let mut filled = cells;
        for layer in (0..CELLS).map(|y| 0xFFFF << (y * 16)) {
            let open = (!filled & layer).count_ones() as i32;
            if open == 0 {
                continue;
            }
            let is_first = left == amount && amount >= LEAST_ROCK;
            if left <= 0 || left * 2 < open && !is_first {
                break;
            }
            filled |= layer;
            left -= open;
        }
        if filled == WHOLE {
            self.change_block(pos, rock);
            return;
        }
        self.set_block(pos, Block::Air);
        if filled != 0 {
            let (chunk_pos, local) = split(pos);
            let remains = Remains {
                block: rock,
                cells: filled,
            };
            if let Some(chunk) = self.chunks.get_mut(&chunk_pos) {
                Arc::make_mut(chunk).set_remains(local, Some(remains));
                self.carvings
                    .entry(chunk_pos)
                    .or_default()
                    .insert(local, remains);
            }
            self.wake(pos, true);
        }
    }

    fn can_freeze_over(&self, pos: IVec3) -> bool {
        self.block(pos) == Some(Block::Water)
            && self.block(pos + IVec3::Y) == Some(Block::Air)
            && self.natural_temperature(pos) < -2.0
            && self.heat.get(pos).is_none()
            && self.remains(pos).is_none()
    }

    fn can_thaw(&self, pos: IVec3) -> bool {
        self.block(pos) == Some(Block::Ice)
            && self.block(pos + IVec3::Y) == Some(Block::Air)
            && self.natural_temperature(pos) > 1.0
            && self.heat.get(pos).is_none()
    }

    /// Changes a block to one at its natural temperature.
    fn set_block(&mut self, pos: IVec3, block: Block) {
        self.heat.remove(pos);
        self.change_block(pos, block);
    }

    /// Changes a block without changing its temperature.
    fn change_block(&mut self, pos: IVec3, block: Block) {
        if !(0..HEIGHT).contains(&pos.y) {
            return;
        }
        let (chunk_pos, local) = split(pos);
        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            return;
        };
        let old = chunk.get(local);
        Arc::make_mut(chunk).set(local, block);
        self.edits.entry(chunk_pos).or_default().insert(local, block);
        if !block.is_see_through()
            && let Some(carvings) = self.carvings.get_mut(&chunk_pos)
        {
            carvings.remove(&local);
        }
        if matches!(block, Block::Flow(_)) {
            self.flowing.insert(pos);
        } else {
            self.flowing.remove(&pos);
        }
        match block {
            Block::Part(part, state) => self.circuits.set(pos, part, state),
            _ => self.circuits.remove(pos),
        }
        self.note(pos);
        self.wake(pos, changes_light(old, block));
    }

    /// Has everything around a changed block respond to it.
    fn wake(&mut self, pos: IVec3, changes_light: bool) {
        // On a guest's computer, whatever comes of it is up to the host.
        if self.role != Role::Guest {
            self.react(pos);
        }
        self.redraw(pos, changes_light);
    }

    fn react(&mut self, pos: IVec3) {
        self.unsettle(pos);
        let mut scorched = Vec::new();
        for y in -1..=1 {
            for step in SIDES.into_iter().chain([IVec3::ZERO]) {
                let nearby = pos + step.with_y(y);
                match self.block(nearby) {
                    Some(block) if block.is_lava() => {
                        self.restless.insert(nearby);
                    }
                    Some(Block::Water) if self.can_freeze_over(nearby) => {
                        self.chilling.insert(nearby);
                    }
                    Some(Block::Ice) if self.can_thaw(nearby) => {
                        self.chilling.insert(nearby);
                    }
                    Some(Block::Tnt) if self.touches_lava(nearby) => {
                        self.light_fuse(nearby, FUSE_SECONDS);
                    }
                    _ => {
                        let burns = self.solid_block(nearby).is_some_and(|b| b.fuel().is_some());
                        if burns && self.touches_lava(nearby) {
                            scorched.push(nearby);
                        }
                    }
                }
            }
        }
        for nearby in scorched {
            self.kindle(nearby);
        }
    }

    /// Updates the meshes that show a changed block or its light.
    fn redraw(&mut self, pos: IVec3, changes_light: bool) {
        // A change on the border also affects the faces and shading next door, and
        // letting in or blocking daylight reaches further still.
        let reach = if changes_light { light::REACH } else { 1 };
        let (first, _) = split(pos - IVec3::new(reach, 0, reach));
        let (last, _) = split(pos + IVec3::new(reach, 0, reach));
        for z in first.y..=last.y {
            for x in first.x..=last.x {
                self.mark_dirty(IVec2::new(x, z));
            }
        }
    }

    fn touches_lava(&self, pos: IVec3) -> bool {
        SIDES
            .into_iter()
            .chain([IVec3::Y, IVec3::NEG_Y])
            .any(|step| self.block(pos + step).is_some_and(Block::is_lava))
    }

    pub fn is_in_lava(&self, point: Vec3) -> bool {
        let height = point.y - point.y.floor();
        let space = self.space(point.floor().as_ivec3());
        space.is_some_and(|(block, cells)| {
            block.is_lava() && height < shape::surface(cells, block.lava_amount())
        })
    }

    /// Whether a point is inside water.
    pub fn is_underwater(&self, point: Vec3) -> bool {
        let pos = point.floor().as_ivec3();
        match self.space(pos) {
            Some((Block::Flow(amount), cells)) => {
                point.y - point.y.floor() < shape::surface(cells, amount as i32)
                    || self.block(pos + IVec3::Y).is_some_and(Block::is_water)
            }
            Some((block, _)) => block.is_water(),
            None => false,
        }
    }

    /// How far one can see from a point before something solid gets in the way, up to a
    /// limit, less a little room to spare.
    pub fn clear_distance(&self, from: Vec3, direction: Vec3, limit: f32) -> f32 {
        const STEP: f32 = 0.05;
        const MARGIN: f32 = 0.25;
        let is_clear = |distance: f32| {
            let point = (from + direction * distance) * CELLS as f32;
            self.is_cell_open(point.floor().as_ivec3()).unwrap_or(true)
        };
        let end = limit + MARGIN;
        let blocked = (0..)
            .map(|i| i as f32 * STEP)
            .take_while(|&distance| distance < end)
            .find(|&distance| !is_clear(distance));
        (blocked.unwrap_or(end) - MARGIN).max(0.0)
    }

    /// Daylight at one point from 0 to 1, worked out the same way as for blocks.
    pub fn daylight(&self, point: Vec3) -> f32 {
        const FULL: i32 = 15;
        let start = point.floor().as_ivec3();
        // Lowest height the sky shines down to, for each column.
        let mut floors: HashMap<IVec2, i32> = HashMap::new();
        let mut seen = HashSet::from([start]);
        let mut queue = VecDeque::from([(start, FULL)]);
        while let Some((pos, level)) = queue.pop_front() {
            let floor = *floors.entry(IVec2::new(pos.x, pos.z)).or_insert_with(|| {
                (0..HEIGHT)
                    .rev()
                    .find(|&y| {
                        let block = self.block(IVec3::new(pos.x, y, pos.z));
                        !block.is_some_and(Block::is_see_through)
                    })
                    .map_or(0, |y| y + 1)
            });
            if pos.y >= floor {
                return level as f32 / FULL as f32;
            }
            if level == 1 {
                continue;
            }
            let steps = SIDES.into_iter().chain([IVec3::Y, IVec3::NEG_Y]);
            for next in steps.map(|step| pos + step) {
                if self.block(next).is_some_and(lets_light_through) && seen.insert(next) {
                    queue.push_back((next, level - 1));
                }
            }
        }
        0.0
    }

    /// Has the water rules look again at everywhere a change at `pos` could matter.
    fn unsettle(&mut self, pos: IVec3) {
        self.unsettled
            .extend([pos, pos - IVec3::Y, pos + IVec3::Y]);
        self.unsettled.extend(SIDES.map(|side| pos + side));
    }

    /// Moves running water on by one step.
    fn step_water(&mut self) {
        let mut positions: Vec<IVec3> = std::mem::take(&mut self.unsettled)
            .into_iter()
            .filter(|pos| !self.held.contains_key(pos))
            .filter(|&pos| self.block(pos).is_some_and(Block::is_water))
            .collect();
        if positions.len() > MAX_FLOWING {
            let waiting = positions.split_off(MAX_FLOWING);
            self.unsettled.extend(waiting);
        }
        self.flow_steps = self.flow_steps.wrapping_add(1);
        if self.zones.iter().any(|zone| zone.is_slow) && !self.flow_steps.is_multiple_of(SLOW_STEPS) {
            let (waiting, moving): (Vec<IVec3>, Vec<IVec3>) = positions.into_iter().partition(|&pos| self.is_slowed(pos));
            self.unsettled.extend(waiting);
            positions = moving;
        }
        // Lowest first, so that falling water moves one block at a time. Taking turns with
        // the rest of the order stops it from preferring one direction.
        let turn = if next_random(&mut self.random) < 0.5 { 1 } else { -1 };
        positions.sort_unstable_by_key(|pos| (pos.y, pos.x * turn, pos.z * turn));
        let mut random = self.random;
        let outcome = water::step(self, &positions, || next_random(&mut random));
        self.random = random;
        self.unsettled.extend(outcome.awake);
        self.currents = outcome.currents;
    }

    fn update_water(&mut self, dt: f32) {
        self.flow_timer += dt;
        if self.flow_timer >= FLOW_INTERVAL {
            self.flow_timer = 0.0;
            self.step_water();
        }

        self.ripple_timer += dt;
        if self.ripple_timer >= RIPPLE_INTERVAL {
            self.ripple_timer = 0.0;
            for chunk_pos in std::mem::take(&mut self.rippling) {
                self.mark_dirty(chunk_pos);
            }
        }

        self.erosion_timer += dt;
        if self.erosion_timer >= EROSION_INTERVAL {
            self.erosion_timer = 0.0;
            let mut random = self.random;
            let washed: Vec<(IVec3, u64)> = self
                .flowing
                .iter()
                .filter_map(|&pos| {
                    let carved = |p| self.remains(p);
                    let block = |p| self.block(p);
                    let current = self.currents.get(&pos).copied().unwrap_or(0);
                    let random_number = || next_random(&mut random);
                    let target = water::erode(pos, current, block, carved, random_number)?;
                    let (_, cells) = self.space(target)?;
                    let is_open =
                        |cell| self.is_cell_open(target * CELLS + cell).unwrap_or(false);
                    let washed = shape::wash(cells, is_open, || next_random(&mut random));
                    Some((target, washed))
                })
                .collect();
            let crumbled: Vec<(IVec3, u64)> = self
                .flowing
                .iter()
                .filter_map(|&pos| {
                    let solid = |p| match self.remains(p) {
                        Some(remains) => Some(remains.block),
                        None => self.block(p),
                    };
                    let current = self.currents.get(&pos).copied().unwrap_or(0);
                    let target =
                        water::crumble(pos, current, solid, || next_random(&mut random))?;
                    let (_, cells) = self.space(target)?;
                    let is_open =
                        |cell| self.is_cell_open(target * CELLS + cell).unwrap_or(false);
                    let crumbled = shape::crumble(cells, is_open, || next_random(&mut random));
                    Some((target, crumbled))
                })
                .collect();
            self.random = random;
            for (pos, cells) in washed.into_iter().chain(crumbled) {
                if self.zones.iter().any(|zone| !zone.is_slow && zone.contains(pos)) {
                    continue;
                }
                self.carve(pos, cells);
            }
        }
    }

    /// Wakes up the water in and around a chunk that has just loaded.
    fn wake_water(&mut self, chunk_pos: IVec2) {
        if self.role == Role::Guest {
            return;
        }
        let origin = IVec3::new(chunk_pos.x, 0, chunk_pos.y) * SIZE;
        let mut awake = Vec::new();
        let edits = self.edits.get(&chunk_pos);
        let has_lava = edits.is_some_and(|edits| edits.values().any(|block| block.is_lava()));
        let vents = if has_lava {
            self.vents_near(origin.as_vec3() + SIZE as f32 / 2.0, 40.0)
        } else {
            Vec::new()
        };
        for (&local, &block) in edits.into_iter().flatten() {
            awake.push(origin + local);
            match block {
                Block::Part(part, state) => self.circuits.set(origin + local, part, state),
                Block::Flow(_) => {
                    self.flowing.insert(origin + local);
                }
                // Lava that got here later on is still cooling down, unless it's in a crater,
                // where heat keeps rising from below.
                Block::Lava | Block::LavaFlow(_) => {
                    self.restless.insert(origin + local);
                    if !vents.iter().any(|vent| vent.holds(origin + local)) {
                        self.heat.set(origin + local, heat::LAVA_TEMPERATURE);
                    }
                }
                _ => {}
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

    /// Finds the first solid cell along a ray by stepping from cell to cell.
    fn raycast(&self, origin: Vec3, direction: Vec3) -> Option<Hit> {
        let direction = direction.normalize();
        let origin = origin * CELLS as f32;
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
            if !self.is_cell_open(pos)? {
                return Some(Hit { cell: pos, normal });
            }
            let axis = if next.x <= next.y && next.x <= next.z {
                0
            } else if next.y <= next.z {
                1
            } else {
                2
            };
            if next[axis] > REACH * CELLS as f32 {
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
        if self.role == Role::Guest {
            self.flash_fuses(dt);
        } else {
            self.update_water(dt);
            self.update_heat(viewer, dt);
            self.update_fuses(dt);
            self.update_fires(dt);
        }
        self.drop_old_land(center, &mut updates);
        self.start_jobs(center);
        updates
    }

    /// Has everything sent again, because whoever draws it has started over.
    pub fn forget_meshes(&mut self) {
        self.meshed.clear();
    }

    /// Keeps burning fuses flashing until the host says what became of them.
    fn flash_fuses(&mut self, dt: f32) {
        let mut changed = Vec::new();
        for (&pos, left) in &mut self.fuses {
            let was_bright = is_flashing(*left);
            *left -= dt;
            if is_flashing(*left) != was_bright {
                changed.push(split(pos).0);
            }
        }
        for chunk_pos in changed {
            self.mark_dirty(chunk_pos);
        }
    }

    fn unload_far(&mut self, center: IVec2, updates: &mut Vec<MeshUpdate>) {
        if self.tidied_from == Some(center) {
            return;
        }
        self.tidied_from = Some(center);
        let near = self.near(center);
        self.chunks.retain(|&pos, _| near.contains(pos));
        self.dirty
            .retain(|&pos| within(pos - center, KEEP_RADIUS));
        self.flowing.retain(|&pos| near.contains(split(pos).0));
        self.drawn_water.retain(|&pos, _| near.contains(split(pos).0));
        self.climates.retain(|&pos, _| near.contains(pos));
        self.old_land.retain(|&pos| near.contains(pos));
        self.old_meshes.retain(|&pos| within(pos - center, KEEP_RADIUS));
        self.circuits.retain(|pos| near.contains(split(pos).0));
        // The host only tells guests about these once.
        if self.role != Role::Guest {
            self.heat.retain(|pos| near.contains(split(pos).0));
            self.fires.retain(|&pos, _| near.contains(split(pos).0));
        }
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
        let near = self.near(center);
        for result in self.receiver.try_iter().take(MAX_RESULTS_PER_FRAME) {
            // The viewer may have moved away while a job was running.
            match result {
                JobResult::Generated(pos, mut chunk, turns) => {
                    self.generating.remove(&pos);
                    // Land from another time is of no use any more.
                    if near.contains(pos) && turns == self.turns {
                        self.old_land.remove(&pos);
                        for (&local, &block) in self.edits.get(&pos).into_iter().flatten() {
                            chunk.set(local, block);
                        }
                        for (&local, &remains) in self.carvings.get(&pos).into_iter().flatten() {
                            chunk.set_remains(local, Some(remains));
                        }
                        self.chunks.insert(pos, Arc::new(chunk));
                        let middle = (pos * SIZE + SIZE / 2).as_vec2();
                        self.climates.insert(pos, self.terrain.climate(middle));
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

            if !self.chunks.contains_key(&pos) || self.old_land.contains(&pos) {
                self.start_generating(pos);
            } else if within(offset, VIEW_RADIUS)
                && (!self.meshed.contains(&pos) || self.old_meshes.contains(&pos))
                && !self.meshing.contains(&pos)
                // Next to old land there would be a gap.
                && !self.is_next_to_old_land(pos)
            {
                self.start_mesh(pos);
                if self.meshing.contains(&pos) {
                    self.old_meshes.remove(&pos);
                }
            }
        }

        // Others need the land around them as well, but nobody has to see it from here.
        for guest in self.near(center).guests {
            for i in 0..self.offsets.len() {
                let offset = self.offsets[i];
                let is_busy = self.generating.len() + self.meshing.len() >= self.max_jobs;
                if is_busy || !within(offset, GUEST_RADIUS) {
                    break;
                }
                if !self.chunks.contains_key(&(guest + offset)) || self.old_land.contains(&(guest + offset)) {
                    self.start_generating(guest + offset);
                }
            }
        }
    }

    fn is_next_to_old_land(&self, pos: IVec2) -> bool {
        !self.old_land.is_empty()
            && (-1..=1).any(|x| (-1..=1).any(|z| self.old_land.contains(&(pos + IVec2::new(x, z)))))
    }

    /// Makes a chunk's land in the background, unless that's already happening.
    fn start_generating(&mut self, pos: IVec2) {
        if self.generating.insert(pos) {
            let (terrain, turns) = (self.terrain, self.turns);
            let sender = self.sender.clone();
            // Sending only fails when the world is gone, and then nobody needs the result.
            rayon::spawn(move || {
                let _ = sender.send(JobResult::Generated(pos, terrain.generate(pos), turns));
            });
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
        let hot: HashMap<IVec3, f32> = self
            .heat
            .glowing()
            .chain(
                self.fuses
                    .iter()
                    .filter(|&(_, &left)| is_flashing(left))
                    .map(|(&block_pos, _)| (block_pos, 0.8)),
            )
            // Whatever is on fire glows like embers.
            .chain(self.fires.keys().map(|&block_pos| (block_pos, 0.5)))
            .filter(|&(block_pos, _)| split(block_pos).0 == pos)
            .map(|(block_pos, brightness)| (split(block_pos).1, brightness))
            .collect();
        let origin = IVec3::new(pos.x, 0, pos.y) * SIZE;
        let span = -light::MARGIN..SIZE + light::MARGIN;
        let fires: HashSet<IVec3> = self
            .fires
            .keys()
            .map(|&fire| fire - origin)
            .filter(|fire| span.contains(&fire.x) && span.contains(&fire.z))
            .collect();
        rayon::spawn(move || {
            let _ = sender.send(JobResult::Meshed(pos, neighborhood.mesh(pos, &hot, &fires)));
        });
    }
}

/// Everything electric.
impl World {
    /// Tells how bright the sun is, from 0 to 1.
    pub fn set_sun(&mut self, sun: f32) {
        self.sun = sun;
    }

    /// Flips a switch or presses a button, and tells whether there is one.
    pub fn press_at(&mut self, pos: IVec3) -> bool {
        let Some(Block::Part(part @ (Part::Switch | Part::Button), _)) = self.block(pos) else {
            return false;
        };
        if self.role != Role::Guest
            && let Some(state) = self.circuits.press(pos)
        {
            self.set_part(pos, part, state);
        }
        true
    }

    /// Turns a sensor to its next setting or the one before, and tells whether there is one.
    pub fn tune_at(&mut self, pos: IVec3, is_back: bool) -> bool {
        match self.block(pos) {
            Some(Block::Part(part, state)) if part.is_meter() => {
                if self.role != Role::Guest {
                    self.set_part(pos, part, meters::turned(state, is_back));
                }
                true
            }
            _ => false,
        }
    }

    /// The usual temperature at a block.
    fn usual_at(&self, pos: IVec3) -> f32 {
        self.climate(pos.as_vec3() + 0.5).0
    }

    /// What a sensor measures.
    fn measure(&self, pos: IVec3, part: Part) -> meters::Reading {
        let reading = self.air.reading(part, self.usual_at(pos));
        // Wind doesn't get below a roof.
        let is_sheltered = part == Part::WindSensor && !self.is_under_sky(pos);
        meters::Reading { value: if is_sheltered { 0.0 } else { reading.value }, ..reading }
    }

    /// What's on a logic board, if there is one.
    pub fn board_at(&self, pos: IVec3) -> Option<Board> {
        let is_there = matches!(self.block(pos), Some(Block::Part(Part::LogicBoard, _)));
        is_there.then(|| self.circuits.boards.get(&pos).cloned().unwrap_or_default())
    }

    /// Wires up a logic board, and tells whether there is one.
    pub fn rewire(&mut self, pos: IVec3, mut board: Board) -> bool {
        let Some(old) = self.board_at(pos) else {
            return false;
        };
        board.adopt(&old);
        self.circuits.boards.insert(pos, board);
        if self.role == Role::Host {
            self.rewired.insert(pos);
        }
        true
    }

    /// Takes over what the host says is on a logic board.
    pub fn follow_board(&mut self, pos: IVec3, board: Board) {
        self.circuits.boards.insert(pos, board);
    }

    /// Logic boards that were wired differently since the last time this was asked, and with
    /// `with_running` also those that only do something else now.
    pub fn take_boards(&mut self, with_running: bool) -> [Vec<(IVec3, Board)>; 2] {
        let rewired = std::mem::take(&mut self.rewired);
        let running = if with_running { std::mem::take(&mut self.running) } else { HashSet::new() };
        let look_up = |spots: HashSet<IVec3>| {
            spots.into_iter().filter_map(|pos| Some((pos, self.board_at(pos)?))).collect()
        };
        [rewired, running].map(look_up)
    }

    /// Where pistons moved since the last time this was asked.
    pub fn take_clanks(&mut self) -> Vec<Vec3> {
        std::mem::take(&mut self.clanks)
    }

    /// What a meter says about the part that someone looks at, if it's one.
    pub fn reading(&self, eye: Vec3, direction: Vec3) -> Option<String> {
        let pos = self.raycast(eye, direction)?.pos();
        match self.block(pos) {
            Some(Block::Part(Part::WindSensor, _)) if !self.is_under_sky(pos) => {
                Some("OFF - NO WIND GETS TO IT".to_string())
            }
            Some(Block::Part(part, state)) if part.is_meter() => {
                self.air.describe(part, state, self.usual_at(pos))
            }
            _ => self.circuits.describe(pos),
        }
    }

    /// The top of the closest lightning rod that protects a spot.
    pub fn rod_near(&self, spot: Vec3) -> Option<Vec3> {
        let away = |top: &Vec3| Vec2::new(top.x - spot.x, top.z - spot.z).length();
        self.circuits
            .all(Part::LightningRod)
            .filter(|&(pos, _)| self.is_under_sky(pos))
            .map(|(pos, _)| pos.as_vec3() + Vec3::new(0.5, 1.0, 0.5))
            .filter(|top| away(top) < ROD_REACH)
            .min_by(|a, b| away(a).total_cmp(&away(b)))
    }

    fn is_under_sky(&self, pos: IVec3) -> bool {
        self.roof(pos.x, pos.z) == Some(pos.y + 1)
    }

    /// Lets electricity do its work. `is_taken` tells where someone is standing.
    pub fn power(&mut self, dt: f32, is_taken: impl Fn(IVec3) -> bool) {
        if self.circuits.is_empty() {
            return;
        }
        self.circuit_timer += dt;
        if self.circuit_timer < circuits::TICK {
            return;
        }
        self.circuit_timer = (self.circuit_timer - circuits::TICK).min(circuits::TICK);
        let mut circuits = std::mem::take(&mut self.circuits);
        if self.role == Role::Guest {
            // The host does the work, but this is what the wires and boards say.
            circuits.trace(|pos, part| self.measure(pos, part));
            self.circuits = circuits;
            return;
        }
        let outcome = circuits.step(
            |pos, part| self.watts(pos, part),
            |pos, part, state| match part {
                Part::WindSensor if !self.is_under_sky(pos) => false,
                _ if part.is_meter() => self.air.notices(part, state, self.usual_at(pos)),
                Part::PressurePlate => is_taken(pos + IVec3::Y),
                Part::LightSensor => self.sun > 0.2 && self.is_under_sky(pos),
                _ => self.rainfall > 0.1 && self.is_under_sky(pos),
            },
            |pos, part| self.measure(pos, part),
            circuits::TICK,
        );
        let arms: Vec<(IVec3, u8)> = circuits.all(Part::PistonArm).collect();
        self.circuits = circuits;
        for (pos, state) in outcome.states {
            if let Some(Block::Part(part, _)) = self.block(pos) {
                self.set_part(pos, part, state);
            }
        }
        if self.role == Role::Host {
            self.running.extend(outcome.boards);
        }
        for pos in outcome.live {
            for next in circuits::DIRECTIONS.map(|step| pos + step) {
                if self.block(next) == Some(Block::Tnt) && !self.fuses.contains_key(&next) {
                    self.light_fuse(next, FUSE_SECONDS);
                }
            }
        }
        for (pos, state) in arms {
            // Without its piston, an arm falls apart.
            let is_held = |block| {
                matches!(block, Block::Part(Part::Piston, other)
                    if other & circuits::ON != 0 && circuits::facing(other) == circuits::facing(state))
            };
            let holder = self.block(pos - circuits::facing(state));
            if holder.is_some_and(|block| !is_held(block)) {
                self.set_block(pos, Block::Air);
            }
        }
        for (pos, has_power) in outcome.pistons {
            self.drive_piston(pos, has_power, &is_taken);
        }
    }

    /// Power that a generator gets out of its surroundings, in watts.
    fn watts(&self, pos: IVec3, part: Part) -> f32 {
        let around = || circuits::DIRECTIONS.map(|step| pos + step).into_iter();
        match part {
            Part::SolarPanel if self.is_under_sky(pos) => SUN_POWER * self.sun,
            // There's eight times as much power in wind that's twice as fast.
            Part::WindTurbine if self.is_under_sky(pos) => match self.wind.length() {
                TOO_MUCH_WIND.. => 0.0,
                speed => (WIND_POWER * speed.powi(3)).min(MOST_WIND_POWER),
            },
            Part::WaterWheel => {
                let current = |pos| self.currents.get(&pos).copied().unwrap_or(0) as f32;
                (around().map(current).sum::<f32>() * 0.4).min(MOST_WATER_POWER)
            }
            // Something hot to boil the water, and something cold to turn it back.
            Part::SteamEngine => {
                let is_hot = |pos: IVec3| {
                    self.fires.contains_key(&pos) || self.block(pos).is_some_and(Block::is_lava)
                };
                let is_wet = |pos: IVec3| self.block(pos).is_some_and(Block::is_water);
                if around().any(is_hot) && around().any(is_wet) { STEAM_POWER } else { 0.0 }
            }
            _ => 0.0,
        }
    }

    /// Changes the state of an electric part, without disturbing anything around it.
    fn set_part(&mut self, pos: IVec3, part: Part, state: u8) {
        let (chunk_pos, local) = split(pos);
        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            return;
        };
        let (old, new) = (chunk.get(local), Block::Part(part, state));
        if old == new {
            return;
        }
        Arc::make_mut(chunk).set(local, new);
        self.edits.entry(chunk_pos).or_default().insert(local, new);
        self.circuits.set(pos, part, state);
        self.note(pos);
        self.redraw(pos, changes_light(old, new));
    }

    /// Whether a piston can move what's somewhere.
    fn is_movable(&self, pos: IVec3) -> bool {
        let Some((block, WHOLE)) = self.space(pos) else {
            return false;
        };
        let is_stuck = match block {
            Block::Obsidian | Block::Part(Part::PistonArm, _) => true,
            Block::Part(Part::Piston, state) => state & circuits::ON != 0,
            _ => !block.is_solid(),
        };
        !is_stuck && (1..HEIGHT - 1).contains(&pos.y) && !self.fuses.contains_key(&pos)
    }

    /// Keeps the wiring of a logic board that a piston has moved.
    fn put_board(&mut self, pos: IVec3, board: Option<Board>) {
        if let Some(board) = board {
            self.circuits.boards.insert(pos, board);
            if self.role == Role::Host {
                self.rewired.insert(pos);
            }
        }
    }

    fn drive_piston(&mut self, pos: IVec3, has_power: bool, is_taken: &impl Fn(IVec3) -> bool) {
        let Some(Block::Part(Part::Piston, state)) = self.block(pos) else {
            return;
        };
        let front = circuits::facing(state);
        let head = pos + front;
        let is_out = state & circuits::ON != 0;
        let is_arm = |block| matches!(block, Block::Part(Part::PistonArm, _));
        if is_out && self.block(head).is_some_and(|block| !is_arm(block)) {
            self.set_part(pos, Part::Piston, state & !circuits::ON);
            return;
        }
        if has_power == is_out {
            return;
        }
        if has_power {
            let mut pushed = Vec::new();
            let mut end = head;
            while self.is_movable(end) {
                pushed.push(end);
                end += front;
                if pushed.len() > MOST_PUSHED {
                    return;
                }
            }
            // It never squashes anyone. It waits for them to get out of the way.
            let is_free = matches!(self.space(end), Some((block, 0)) if block == Block::Air || block.is_water());
            if !is_free || !(1..HEIGHT).contains(&end.y) || is_taken(end) {
                return;
            }
            for from in pushed.into_iter().rev() {
                if let Some(block) = self.block(from) {
                    let board = self.board_at(from);
                    self.set_block(from + front, block);
                    self.put_board(from + front, board);
                }
            }
            self.set_block(head, Block::Part(Part::PistonArm, state & !circuits::ON));
            self.set_part(pos, Part::Piston, state | circuits::ON);
        } else {
            self.set_block(head, Block::Air);
            self.set_part(pos, Part::Piston, state & !circuits::ON);
            // The arm holds on to what's in front of it.
            if self.is_movable(head + front)
                && let Some(block) = self.block(head + front)
            {
                let board = self.board_at(head + front);
                self.set_block(head + front, Block::Air);
                self.set_block(head, block);
                self.put_board(head, board);
            }
        }
        self.clanks.push(pos.as_vec3() + 0.5);
    }
}

impl Basin for World {
    fn block(&self, pos: IVec3) -> Option<Block> {
        // Nothing runs into a passing wave, or out of it.
        if self.held.contains_key(&pos) {
            return None;
        }
        World::block(self, pos)
    }

    fn solid_cells(&self, pos: IVec3) -> u64 {
        self.remains(pos).map_or(0, |remains| remains.cells)
    }

    fn set_amount(&mut self, pos: IVec3, amount: i32) {
        self.set_liquid(pos, if amount == 0 { Block::Air } else { Block::Flow(amount as u8) });
    }

    fn join_lake(&mut self, pos: IVec3) {
        self.drawn_water.remove(&pos);
        self.set_block(pos, Block::Water);
    }
}

impl World {
    /// Changes the water in a position, which can also be none at all or part of the sea.
    fn set_liquid(&mut self, pos: IVec3, block: Block) {
        let amount = if let Block::Flow(amount) = block { amount as i32 } else { 0 };
        let (chunk_pos, local) = split(pos);
        if !(0..HEIGHT).contains(&pos.y) {
            return;
        }
        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            return;
        };
        let old = chunk.get(local);
        if old == block {
            return;
        }
        Arc::make_mut(chunk).set(local, block);
        self.edits.entry(chunk_pos).or_default().insert(local, block);
        if amount == 0 {
            self.flowing.remove(&pos);
            self.heat.remove(pos);
        } else {
            self.flowing.insert(pos);
        }
        if old == Block::Air {
            // Lava reacts to water that has just arrived.
            for next in SIDES.map(|side| pos + side).into_iter().chain([pos - IVec3::Y]) {
                if World::block(self, next).is_some_and(Block::is_lava) {
                    self.restless.insert(next);
                }
            }
        }

        // Rivers change a little all the time, which nobody would notice.
        let drawn = self.drawn_water.get(&pos).copied().unwrap_or(0);
        let is_sea = old == Block::Water || block == Block::Water;
        if !is_sea && (amount == 0) == (drawn == 0) && (amount - drawn).abs() < VISIBLE_AMOUNT {
            return;
        }
        if amount == 0 {
            self.drawn_water.remove(&pos);
        } else {
            self.drawn_water.insert(pos, amount);
        }
        self.note(pos);
        for z in [-1, 1] {
            for x in [-1, 1] {
                self.rippling.insert(split(pos + IVec3::new(x, 0, z)).0);
            }
        }
    }
}

impl Bed for World {
    fn temperature(&self, pos: IVec3) -> f32 {
        self.heat.get(pos).unwrap_or(heat::LAVA_TEMPERATURE)
    }

    fn set_lava(&mut self, pos: IVec3, amount: i32, temperature: f32) {
        let block = Block::lava(amount);
        let Some(old) = World::block(self, pos) else {
            return;
        };
        if old.is_water() {
            self.add_steam(pos);
        }
        let is_minor = matches!((old, block), (Block::LavaFlow(_), Block::LavaFlow(_)));
        if !is_minor {
            self.set_block(pos, block);
        } else if old != block {
            self.note(pos);
            // Only its height changes, which can wait for the next ripple.
            let (chunk_pos, local) = split(pos);
            if let Some(chunk) = self.chunks.get_mut(&chunk_pos) {
                Arc::make_mut(chunk).set(local, block);
                self.edits.entry(chunk_pos).or_default().insert(local, block);
            }
            for z in [-1, 1] {
                for x in [-1, 1] {
                    self.rippling.insert(split(pos + IVec3::new(x, 0, z)).0);
                }
            }
        }
        if block.is_lava() {
            self.heat.set(pos, temperature);
        }
    }
}

/// Whether swapping one block for another changes the light around it.
fn changes_light(old: Block, new: Block) -> bool {
    old.is_see_through() != new.is_see_through()
        || lets_light_through(old) != lets_light_through(new)
        || old.is_lava() != new.is_lava()
        || old.shine() != new.shine()
}

/// Whether a burning explosive is in the bright half of a flash.
fn is_flashing(seconds_left: f32) -> bool {
    (seconds_left / FLASH_SECONDS).rem_euclid(1.0) < 0.5
}

/// The next number from 0 to 1 in a random sequence (xorshift).
pub fn next_random(state: &mut u32) -> f32 {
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

/// The same things done to whatever is being looked at.
#[cfg(test)]
impl World {
    pub fn dig(&mut self, eye: Vec3, direction: Vec3) -> Option<Block> {
        self.dig_at(self.aim(eye, direction)?.pos)
    }

    pub fn chisel(&mut self, eye: Vec3, direction: Vec3) -> Option<Block> {
        self.chisel_at(self.aim(eye, direction)?.cell)
    }

    pub fn ignite(&mut self, eye: Vec3, direction: Vec3) -> bool {
        self.aim(eye, direction).is_some_and(|aim| self.ignite_at(aim.pos))
    }

    pub fn place(
        &mut self,
        eye: Vec3,
        direction: Vec3,
        block: Block,
        is_taken: impl Fn(IVec3) -> bool,
    ) -> bool {
        let aim = self.aim(eye, direction);
        aim.is_some_and(|aim| self.place_at(aim.beside, block, is_taken))
    }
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
    fn electricity_moves_blocks_lights_lamps_and_sets_off_explosives() {
        let mut world = World::new(crate::SEED);
        let start = world.start();
        settle(&mut world, start);
        let base = start.floor().as_ivec3() + IVec3::Y * 40;
        let part = |part: Part| Block::Part(part, part.fresh());
        let put = |world: &mut World, x: i32, y: i32, block: Block| {
            assert!(world.place_at(base + IVec3::new(x, y, 0), block, |_| false));
        };
        let at = |world: &World, x: i32, y: i32| world.block(base + IVec3::new(x, y, 0)).unwrap();
        let run = |world: &mut World, seconds: f32, is_taken: &dyn Fn(IVec3) -> bool| {
            for _ in 0..(seconds / 0.05) as i32 {
                world.update(start, 0.05);
                world.power(0.05, is_taken);
            }
        };
        let nobody = |_: IVec3| false;
        put(&mut world, 0, 0, part(Part::Battery));
        put(&mut world, 1, 0, part(Part::Switch));
        put(&mut world, 2, 0, part(Part::Piston).turned(Vec3::Y));
        put(&mut world, 2, 1, Block::Stone);
        put(&mut world, 2, 2, Block::Planks);
        put(&mut world, 1, 1, part(Part::ElectricLamp));
        run(&mut world, 0.5, &nobody);
        assert_eq!(at(&world, 2, 1), Block::Stone);
        assert!(world.press_at(base + IVec3::X));
        // It won't move while someone is in the way.
        let above = base + IVec3::new(2, 3, 0);
        run(&mut world, 0.5, &|pos| pos == above);
        assert_eq!(at(&world, 2, 1), Block::Stone);
        assert!(at(&world, 1, 1).shine().is_some());
        run(&mut world, 0.5, &nobody);
        assert!(matches!(at(&world, 2, 1), Block::Part(Part::PistonArm, _)));
        assert_eq!((at(&world, 2, 2), at(&world, 2, 3)), (Block::Stone, Block::Planks));
        assert_eq!(world.take_clanks().len(), 1);
        // Back in, it pulls one block along.
        world.press_at(base + IVec3::X);
        run(&mut world, 0.5, &nobody);
        assert_eq!((at(&world, 2, 1), at(&world, 2, 2)), (Block::Stone, Block::Air));
        assert_eq!(at(&world, 2, 3), Block::Planks);
        assert!(at(&world, 1, 1).shine().is_none());

        // Everything is still there after saving, and no arm is left without its piston.
        world.press_at(base + IVec3::X);
        run(&mut world, 0.5, &nobody);
        let mut again = World::with_changes(crate::SEED, EDITION, world.changes());
        settle(&mut again, start);
        run(&mut again, 0.5, &nobody);
        assert!(matches!(at(&again, 2, 1), Block::Part(Part::PistonArm, _)));
        assert!(again.dig_at(base + IVec3::X * 2).is_some());
        run(&mut again, 0.5, &nobody);
        assert_eq!(at(&again, 2, 1), Block::Air);

        // Someone who steps on a plate sets off what's next to it.
        put(&mut world, 0, 1, part(Part::PressurePlate));
        put(&mut world, -1, 1, Block::Tnt);
        run(&mut world, 0.5, &nobody);
        assert!(world.fuses.is_empty());
        run(&mut world, 0.5, &|pos| pos == base + IVec3::Y * 2);
        assert_eq!(world.fuses.len(), 1);
        world.dig_at(base + IVec3::new(-1, 1, 0));

        // Lightning goes for the rod.
        put(&mut world, 0, 6, part(Part::LightningRod));
        let top = world.rod_near(base.as_vec3() + Vec3::new(20.0, 0.0, 9.0)).unwrap();
        assert_eq!(top, base.as_vec3() + Vec3::new(0.5, 7.0, 0.5));
        world.strike(top);
        run(&mut world, 0.3, &nobody);
        assert!(world.circuits.describe(base + IVec3::Y * 6).unwrap().contains("300"));

        // The sun and the wind only get to what's outside.
        world.set_sun(1.0);
        world.set_weather(Vec2::new(10.0, 0.0), 0.0, 0.0);
        let (panel, turbine) = (base + IVec3::X * 4, base + IVec3::X * 6);
        put(&mut world, 4, 0, part(Part::SolarPanel));
        put(&mut world, 6, 0, part(Part::WindTurbine));
        assert_eq!(world.watts(panel, Part::SolarPanel), SUN_POWER);
        assert!((world.watts(turbine, Part::WindTurbine) - 24.0).abs() < 0.1);
        put(&mut world, 4, 2, Block::Stone);
        assert_eq!(world.watts(panel, Part::SolarPanel), 0.0);

        // Falling pressure lights a lamp, until the sensor is set to rising pressure.
        let sensor = base + IVec3::X * 9;
        for (x, kind) in [(8, Part::Battery), (9, Part::PressureSensor), (10, Part::ElectricLamp)] {
            put(&mut world, x, 0, part(kind));
        }
        put(&mut world, 9, 3, part(Part::WindSensor));
        let falling = meters::Air { tendency: -6.0, wind: 17.0, ..Default::default() };
        let is_lit = |world: &World| at(world, 10, 0).shine().is_some();
        run(&mut world, 0.5, &nobody);
        assert!(!is_lit(&world));
        world.set_air(falling);
        run(&mut world, 0.5, &nobody);
        assert!(is_lit(&world));
        assert_eq!(at(&world, 9, 3), Block::Part(Part::WindSensor, circuits::ON));
        assert!(world.tune_at(sensor, false) && world.tune_at(sensor, false));
        run(&mut world, 0.5, &nobody);
        assert!(!is_lit(&world));
        assert_eq!(at(&world, 9, 0), Block::Part(Part::PressureSensor, 2 << 4));
        assert!(world.tune_at(sensor, true) && world.tune_at(sensor, true));
        run(&mut world, 0.5, &nobody);
        assert!(is_lit(&world) && !world.tune_at(base, true));
        // Its reading goes through a wire to a board, which decides by itself.
        put(&mut world, 9, -1, part(Part::SignalWire));
        put(&mut world, 9, -2, part(Part::LogicBoard));
        put(&mut world, 9, -3, part(Part::SignalWire));
        put(&mut world, 9, -4, part(Part::ElectricLamp));
        let spot = base + IVec3::new(9, -2, 0);
        let mut board = Board::default();
        use crate::board::{Gate, Source, Target};
        let i = board.add(Gate::Falling, [0, 0]).unwrap();
        board.wire(Source::Side(2), Target::Chip(i, 0)).unwrap();
        board.wire(Source::Chip(i), Target::Side(3)).unwrap();
        assert!(world.rewire(spot, board));
        run(&mut world, 1.0, &nobody);
        assert!(at(&world, 9, -4).shine().is_some());
        let heard = world.board_at(spot).unwrap().reading(2).unwrap();
        assert_eq!((heard.part, heard.change), (Part::PressureSensor, Some(-6.0)));
        world.set_air(meters::Air { tendency: 1.0, ..falling });
        run(&mut world, 1.0, &nobody);
        assert!(at(&world, 9, -4).shine().is_none());
        world.set_air(falling);
        // No wind gets below a roof.
        put(&mut world, 9, 5, Block::Stone);
        run(&mut world, 0.5, &nobody);
        assert_eq!(at(&world, 9, 3), Block::Part(Part::WindSensor, 0));
    }

    #[test]
    fn lakes_freeze_in_snowy_weather_and_thaw_after() {
        let mut world = World::new(crate::SEED);
        let start = world.start().as_ivec3();
        let (x, z) = (1..300)
            .flat_map(|r| [(r, 0), (-r, 0), (0, r), (0, -r)])
            .map(|(x, z)| (start.x + x, start.z + z))
            .find(|&(x, z)| world.surface(x, z) < SEA_LEVEL - 4)
            .unwrap();
        let shore = IVec3::new(x, SEA_LEVEL + 1, z);
        settle(&mut world, shore.as_vec3());
        let usual = world.natural_temperature(shore);
        let mut ice_after = |chill| {
            world.set_chill(chill);
            for _ in 0..90 {
                world.update_heat(shore, FREEZE_INTERVAL);
            }
            world
                .edits
                .values()
                .flat_map(HashMap::values)
                .filter(|&&block| block == Block::Ice)
                .count()
        };
        let (frozen, thawed) = (ice_after(-7.0 - usual), ice_after(0.0));
        println!("usually {usual:.0} degrees, {frozen} frozen, {thawed} left after thawing");
        assert!(frozen > 100 && thawed < frozen / 4);
    }

    #[test]
    fn lightning_leaves_a_pool_of_lava_that_sets() {
        let mut world = World::new(crate::SEED);
        let spot = world.start().as_ivec3();
        settle(&mut world, spot.as_vec3());
        let top = world.roof(spot.x, spot.z).unwrap();
        world.strike(IVec3::new(spot.x, top, spot.z).as_vec3() + 0.01);
        let count = |world: &World, kind| {
            world
                .edits
                .values()
                .flat_map(HashMap::values)
                .filter(|&&block| block == kind)
                .count()
        };
        let (mut most, mut seconds) = (0, 0.0);
        let molten = |world: &World| {
            let blocks = world.edits.values().flat_map(HashMap::values);
            blocks.filter(|block| block.is_lava()).count()
        };
        while seconds < 5.0 || molten(&world) > 0 {
            world.update_heat(spot, HEAT_INTERVAL);
            most = most.max(molten(&world));
            seconds += HEAT_INTERVAL;
            assert!(seconds < 600.0, "still molten");
        }
        println!("strike melted {most} blocks, which set after {seconds} seconds");
        // Thin puddles leave less than a whole block behind.
        let carvings = world.carvings.values().flat_map(HashMap::values);
        let layers = carvings.filter(|remains| remains.block == Block::Basalt).count();
        assert!(most > 0 && count(&world, Block::Basalt) + layers > 0);
    }

    #[test]
    fn a_spring_carves_a_channel() {
        for edition in 1..=EDITION {
            carve_a_channel(World::with_changes(crate::SEED, edition, Changes::default()));
        }
    }

    fn carve_a_channel(mut world: World) {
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
        for _ in 0..3000 {
            let start = Instant::now();
            world.update_water(FLOW_INTERVAL);
            slowest = slowest.max(start.elapsed());
        }

        let washed_away = world
            .edits
            .iter()
            .flat_map(|(&chunk_pos, edits)| {
                // Water running through a natural cave doesn't count.
                let natural = world.terrain.generate(chunk_pos);
                edits.iter().filter(move |&(&local, &block)| {
                    block.is_see_through() && !natural.get(local).is_see_through()
                })
            })
            .count();
        println!(
            "after 5 minutes: {} flowing, {washed_away} washed away, slowest step {slowest:?}",
            world.flowing.len()
        );
        assert!(washed_away > 0, "nothing eroded");
        let worn = world.carvings.values().map(HashMap::len).sum::<usize>();
        println!("{worn} of those are only partly gone");
        assert!(worn > 0);
    }

    #[test]
    fn explosives_dig_craters_and_set_each_other_off() {
        let mut world = World::new(crate::SEED);
        let start = world.start();
        settle(&mut world, start);
        let top = start.as_ivec3() - IVec3::Y;
        let above = top.as_vec3() + Vec3::new(0.5, 3.0, 0.5);
        assert!(!world.ignite(above, Vec3::NEG_Y), "lit the grass");

        let (deeper, spring) = (top - IVec3::Y * 3, top + IVec3::X * 2);
        world.set_block(top, Block::Tnt);
        world.set_block(deeper, Block::Tnt);
        world.set_block(spring, Block::Water);
        assert!(world.ignite(above, Vec3::NEG_Y));
        let mut seconds = 0.0;
        while !world.fuses.is_empty() {
            world.update_fuses(0.1);
            seconds += 0.1;
            assert!(seconds < 10.0, "never went off");
        }
        assert!(seconds > FUSE_SECONDS - 0.2);
        assert_eq!(world.take_blasts().len(), 2);
        assert_eq!(world.block(spring), Some(Block::Water));
        for y in 1..=6 {
            let (block, cells) = world.space(top - IVec3::Y * y).unwrap();
            assert!(block.is_see_through() && cells == 0, "{y} down is still there");
        }

        // Lava lights it as well, and so does heat.
        let (bomb, other) = (top + IVec3::Y * 12, top + IVec3::Y * 16);
        world.set_block(bomb, Block::Tnt);
        world.set_block(other, Block::Tnt);
        assert!(world.fuses.is_empty());
        world.set_block(bomb + IVec3::X, Block::Lava);
        assert!(world.fuses.contains_key(&bomb) && !world.fuses.contains_key(&other));
        world.heat.set(other, 1000.0);
        world.update_heat(top, HEAT_INTERVAL);
        assert!(world.fuses.contains_key(&other));
    }

    #[test]
    fn lava_sets_trees_on_fire_and_rain_puts_them_out() {
        let mut world = World::new(crate::SEED);
        let start = world.start();
        settle(&mut world, start);
        // A stack of wood up in the air, with lava at one end.
        let corner = start.as_ivec3() + IVec3::Y * 40;
        let beam = |x: i32| corner + IVec3::X * x;
        let stack = |i: i32| corner + IVec3::new(i % 6, i / 18, i / 6 % 3);
        let build = |world: &mut World| {
            (0..54).for_each(|i| world.set_block(stack(i), Block::Wood));
            world.set_block(beam(6), Block::Stone);
        };
        let count_left = |world: &World| {
            (0..54).filter(|&i| world.block(stack(i)) == Some(Block::Wood)).count()
        };
        build(&mut world);
        assert!(world.fires.is_empty());
        world.set_block(beam(-1), Block::Lava);
        assert!(world.fires.contains_key(&beam(0)) && !world.fires.contains_key(&beam(2)));
        assert_eq!(world.take_kindled().len(), 1);
        world.set_block(beam(-1), Block::Air);
        let mut seconds = 0.0;
        while !world.fires.is_empty() {
            world.update_fires(FIRE_INTERVAL);
            seconds += FIRE_INTERVAL;
            assert!(seconds < 300.0, "never burnt out");
        }
        let left = count_left(&world);
        println!("burnt for {seconds} s, with {left} pieces of wood left");
        assert!(left < 27 && world.block(beam(6)) == Some(Block::Stone));

        build(&mut world);
        world.set_weather(Vec2::ZERO, 1.0, 1.0);
        for x in 0..6 {
            world.kindle(beam(x));
        }
        assert_eq!(world.fires.len(), 6);
        for _ in 0..80 {
            world.update_fires(FIRE_INTERVAL);
        }
        let left = count_left(&world);
        println!("rain saved {left} of 54");
        assert!(left > 40);
    }

    #[test]
    fn chiselling_takes_small_pieces_and_lets_water_in() {
        let mut world = World::new(crate::SEED);
        let start = world.start();
        settle(&mut world, start);
        let top = start.as_ivec3() - IVec3::Y;
        let above = top.as_vec3() + Vec3::new(0.6, 3.0, 0.6);
        let natural = world.block(top).unwrap();

        world.chisel(above, Vec3::NEG_Y);
        let remains = world.remains(top).unwrap();
        assert_eq!(remains.block, natural);
        // The cell that was hit, the one below it and four beside it.
        assert_eq!(remains.cells.count_ones(), 64 - 6);
        assert_eq!(world.block(top), Some(Block::Air));
        assert_eq!(world.inspect(above, Vec3::NEG_Y).unwrap().0, natural);

        // Water flows into the hollow, and leaves again.
        world.set_block(top + IVec3::Y, Block::Water);
        world.update_water(FLOW_INTERVAL);
        assert_eq!(world.block(top), Some(Block::Flow(3)));
        assert_eq!(world.remains(top), Some(remains));
        world.set_block(top + IVec3::Y, Block::Air);
        while !world.flowing.is_empty() {
            world.step_water();
        }
        assert_eq!(world.block(top), Some(Block::Air));

        // Carvings outlive the chunk being unloaded.
        settle(&mut world, Vec3::new(5000.0, 80.0, 5000.0));
        assert_eq!(world.remains(top), None);
        settle(&mut world, start);
        assert_eq!(world.remains(top), Some(remains));

        // Keep going, and it cuts right through into the next block.
        for _ in 0..4 {
            world.chisel(above, Vec3::NEG_Y);
        }
        assert!(world.remains(top - IVec3::Y).is_some());
        // Placing a block there fills it up again.
        while world.remains(top).is_some() {
            world.place(above, Vec3::NEG_Y, Block::Stone, |_| false);
        }
        assert!(world.block(top + IVec3::Y).unwrap().is_see_through());
        assert_eq!(world.block(top), Some(Block::Stone));
        assert_eq!(world.remains(top), None);
        // Digging takes whatever is left in one go.
        world.chisel(above, Vec3::NEG_Y);
        world.dig(above, Vec3::NEG_Y);
        assert_eq!(world.space(top), Some((Block::Air, 0)));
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

        world.place(eye, Vec3::NEG_Y, Block::Dirt, |pos| pos == top);
        assert_eq!(world.block(top), Some(Block::Air), "built inside the player");
        world.place(eye, Vec3::NEG_Y, Block::Snow, |_| false);
        world.place(eye, Vec3::NEG_Y, Block::Wood, |_| false);
        assert_eq!(world.block(top), Some(Block::Snow));
        assert_eq!(world.block(top + IVec3::Y), Some(Block::Wood));

        settle(&mut world, far_away);
        assert_eq!(world.block(top), None, "chunk should have unloaded");
        settle(&mut world, probe);
        assert_eq!(world.block(top), Some(Block::Snow));
        assert_eq!(world.block(top + IVec3::Y), Some(Block::Wood));

        // The same goes for starting over with those changes.
        world.chisel(eye, Vec3::NEG_Y);
        let remains = world.remains(top + IVec3::Y);
        let mut world = World::with_changes(crate::SEED, EDITION, world.changes());
        settle(&mut world, probe);
        assert_eq!(world.block(top), Some(Block::Snow));
        assert!(remains.is_some());
        assert_eq!(world.remains(top + IVec3::Y), remains);
    }
}
