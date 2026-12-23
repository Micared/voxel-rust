//! Electricity: generators, batteries, cables, switches, logic and machines.
//!
//! Everything that conducts and touches forms one circuit. It's live as long as its generators
//! and batteries keep up with all that's connected. Otherwise everything on it goes dark. Logic
//! gates only have a tiny cell inside, enough for a signal or a single lamp, so anything bigger
//! needs a relay, just like real electronics.

use std::collections::{HashMap, HashSet, VecDeque};

use glam::{IVec3, Vec3};

use crate::textures::Texture;

/// Seconds between steps. A signal takes one step to get through a gate.
pub const TICK: f32 = 0.1;
/// Energy that fits in a battery, in joules, and the most power one can give, in watts.
const CAPACITY: f32 = 900.0;
const BATTERY_WATTS: f32 = 25.0;
/// A battery that ran out has to get this much back before it's any use again.
const RESTARTS_AT: f32 = 20.0;
/// Power that the cell inside a logic gate gives.
const GATE_WATTS: f32 = 1.5;
/// Seconds that a button stays in, that a delay gate waits, and that lightning is felt.
const BUTTON_TIME: f32 = 1.0;
const DELAY_TIME: f32 = 1.0;
const SURGE_TIME: f32 = 2.0;
const SURGE_WATTS: f32 = 300.0;

/// Parts of a block's state: which way it faces, whether it's on, and how full it is.
const FACING: u8 = 0b0111;
pub const ON: u8 = 0b1000;
const LEVELS: u8 = 15;

pub const DIRECTIONS: [IVec3; 6] =
    [IVec3::X, IVec3::NEG_X, IVec3::Y, IVec3::NEG_Y, IVec3::Z, IVec3::NEG_Z];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Cable,
    Switch,
    Button,
    PressurePlate,
    Battery,
    SolarPanel,
    WindTurbine,
    WaterWheel,
    SteamEngine,
    LightningRod,
    ElectricLamp,
    NotGate,
    AndGate,
    OrGate,
    XorGate,
    DelayGate,
    MemoryCell,
    /// Lets power through from back to front while there's a signal at its side.
    Relay,
    LightSensor,
    RainSensor,
    Piston,
    /// The part of a piston that sticks out.
    PistonArm,
}

pub fn facing(state: u8) -> IVec3 {
    DIRECTIONS.get((state & FACING) as usize).copied().unwrap_or(IVec3::X)
}

/// The left and right side of something that faces some way.
fn sides(front: IVec3) -> (IVec3, IVec3) {
    let right = if front.y == 0 { front.cross(IVec3::Y) } else { IVec3::X };
    (-right, right)
}

fn is_on(state: u8) -> bool {
    state & ON != 0
}

fn switched(state: u8, on: bool) -> u8 {
    if on { state | ON } else { state & !ON }
}

impl Part {
    /// In the order of their numbers in saved worlds, so new ones go at the end.
    pub const ALL: [Part; 22] = [
        Part::Cable,
        Part::Switch,
        Part::Button,
        Part::PressurePlate,
        Part::Battery,
        Part::SolarPanel,
        Part::WindTurbine,
        Part::WaterWheel,
        Part::SteamEngine,
        Part::LightningRod,
        Part::ElectricLamp,
        Part::NotGate,
        Part::AndGate,
        Part::OrGate,
        Part::XorGate,
        Part::DelayGate,
        Part::MemoryCell,
        Part::Relay,
        Part::LightSensor,
        Part::RainSensor,
        Part::Piston,
        Part::PistonArm,
    ];

    /// The state of a new one.
    pub fn fresh(self) -> u8 {
        if self == Part::Battery { LEVELS << 4 } else { 0 }
    }

    /// What's left of its state after digging it up.
    pub fn kept(self, state: u8) -> u8 {
        if self == Part::Battery { state & !(FACING | ON) } else { 0 }
    }

    /// The state for putting it down while looking some way.
    pub fn turned(self, state: u8, looking: Vec3) -> u8 {
        if !self.is_gate() && !matches!(self, Part::Relay | Part::Piston) {
            return state;
        }
        let is_steep = looking.y.abs() > 0.8 && self == Part::Piston;
        let front = if is_steep {
            IVec3::Y * looking.y.signum() as i32
        } else if looking.x.abs() > looking.z.abs() {
            IVec3::X * looking.x.signum() as i32
        } else {
            IVec3::Z * looking.z.signum() as i32
        };
        let number = DIRECTIONS.iter().position(|&direction| direction == front).unwrap_or(0);
        state & !FACING | number as u8
    }

    fn is_gate(self) -> bool {
        matches!(
            self,
            Part::NotGate | Part::AndGate | Part::OrGate | Part::XorGate | Part::DelayGate | Part::MemoryCell
        )
    }

    fn is_generator(self) -> bool {
        matches!(
            self,
            Part::SolarPanel | Part::WindTurbine | Part::WaterWheel | Part::SteamEngine | Part::LightningRod
        )
    }

    /// Whether power gets through it to all sides.
    fn conducts(self, state: u8) -> bool {
        match self {
            Part::Cable | Part::Battery => true,
            Part::Switch | Part::Button | Part::PressurePlate => is_on(state),
            Part::LightSensor | Part::RainSensor => is_on(state),
            _ => self.is_generator(),
        }
    }

    /// Power it needs, in watts.
    fn needs(self) -> f32 {
        match self {
            Part::ElectricLamp => 1.0,
            Part::Piston => 3.0,
            Part::Relay => 0.2,
            _ if self.is_gate() => 0.05,
            _ => 0.0,
        }
    }

    /// The sides where it listens for power.
    fn inputs(self, state: u8) -> Vec<IVec3> {
        let front = facing(state);
        let (left, right) = sides(front);
        match self {
            Part::ElectricLamp => DIRECTIONS.to_vec(),
            Part::Piston => DIRECTIONS.into_iter().filter(|&side| side != front).collect(),
            Part::NotGate | Part::DelayGate => vec![-front],
            Part::Relay => vec![left, right],
            _ if self.is_gate() => vec![left, right],
            _ => Vec::new(),
        }
    }

    pub fn shines(self, state: u8) -> bool {
        self == Part::ElectricLamp && is_on(state)
    }

    pub fn texture(self, state: u8, normal: IVec3) -> Texture {
        let (front, on) = (facing(state), is_on(state));
        let (left, right) = sides(front);
        let pick = |off, lit| if on { lit } else { off };
        let on_top = |top| if normal == IVec3::Y { top } else { Texture::Casing };
        let output = pick(Texture::GateOut, Texture::GateOutOn);
        match self {
            Part::Cable => pick(Texture::CableOff, Texture::CableOn),
            Part::Switch => pick(Texture::SwitchOff, Texture::SwitchOn),
            Part::Button => pick(Texture::ButtonOff, Texture::ButtonOn),
            Part::PressurePlate => on_top(Texture::PlateTop),
            Part::Battery if normal.y != 0 => Texture::BatteryTop,
            Part::Battery => match state >> 4 {
                0..=4 => Texture::BatteryLow,
                5..=10 => Texture::BatteryHalf,
                _ => Texture::BatteryFull,
            },
            Part::SolarPanel => on_top(Texture::SolarTop),
            Part::WindTurbine if normal.y == 0 => Texture::Turbine,
            Part::WaterWheel if normal.y == 0 => Texture::WaterWheel,
            Part::SteamEngine if normal.y == 0 => pick(Texture::SteamOff, Texture::SteamOn),
            Part::WindTurbine | Part::WaterWheel | Part::SteamEngine => Texture::Casing,
            Part::LightningRod if normal.y == 0 => Texture::RodSide,
            Part::LightningRod => Texture::Casing,
            Part::ElectricLamp => pick(Texture::BulbOff, Texture::BulbOn),
            Part::Relay if normal == front || normal == -front => output,
            _ if self.is_gate() && normal == front => output,
            Part::MemoryCell if normal == left => Texture::GateSet,
            Part::MemoryCell if normal == right => Texture::GateReset,
            Part::NotGate | Part::DelayGate if normal == -front => Texture::GateIn,
            Part::AndGate | Part::OrGate | Part::XorGate | Part::Relay
                if normal == left || normal == right =>
            {
                Texture::GateIn
            }
            Part::NotGate => Texture::GateNot,
            Part::AndGate => Texture::GateAnd,
            Part::OrGate => Texture::GateOr,
            Part::XorGate => Texture::GateXor,
            Part::DelayGate => Texture::GateDelay,
            Part::MemoryCell => Texture::GateLatch,
            Part::Relay => Texture::GateRelay,
            Part::LightSensor => on_top(Texture::LightSensorTop),
            Part::RainSensor => on_top(Texture::RainSensorTop),
            Part::Piston if normal == front && !on => Texture::PistonFront,
            Part::Piston if front == IVec3::Y && normal.y == 0 => Texture::PistonSide,
            Part::Piston => Texture::Casing,
            Part::PistonArm if normal == front => Texture::PistonFront,
            Part::PistonArm => Texture::ArmSide,
        }
    }
}

/// What's at the other end when looking for power on one side of something.
#[derive(Clone, Copy, PartialEq)]
enum Feed {
    Nothing,
    /// Something that conducts, at a position.
    Wire(IVec3),
    /// The front of a gate that's on.
    Gate,
}

#[derive(Clone, Copy, Debug, Default)]
struct Net {
    /// Watts from generators, from gates, and used, and the joules in its batteries.
    made: f32,
    signal: f32,
    used: f32,
    stored: f32,
    batteries: u32,
    was_live: bool,
    is_live: bool,
}

/// What a step leads to.
#[derive(Default)]
pub struct Outcome {
    /// Everything whose state is different now.
    pub states: Vec<(IVec3, u8)>,
    /// Every piston, and whether it has power.
    pub pistons: Vec<(IVec3, bool)>,
    /// Everything that's live, which sets off explosives.
    pub live: Vec<IVec3>,
}

#[derive(Default)]
pub struct Circuits {
    parts: HashMap<IVec3, (Part, u8)>,
    /// Joules in each battery.
    charges: HashMap<IVec3, f32>,
    /// Seconds left for buttons, delays and surges.
    timers: HashMap<IVec3, f32>,
    /// What each generator gives right now, in watts.
    outputs: HashMap<IVec3, f32>,
    nets: Vec<Net>,
    net_of: HashMap<IVec3, usize>,
}

impl Circuits {
    pub fn set(&mut self, pos: IVec3, part: Part, state: u8) {
        if self.parts.insert(pos, (part, state)).is_none_or(|(old, _)| old != part) {
            self.forget(pos);
        }
        if part == Part::Battery {
            let full = CAPACITY * (state >> 4) as f32 / LEVELS as f32;
            self.charges.entry(pos).or_insert(full);
        }
    }

    pub fn remove(&mut self, pos: IVec3) {
        if self.parts.remove(&pos).is_some() {
            self.forget(pos);
        }
    }

    fn forget(&mut self, pos: IVec3) {
        self.charges.remove(&pos);
        self.timers.remove(&pos);
        self.outputs.remove(&pos);
    }

    pub fn retain(&mut self, is_near: impl Fn(IVec3) -> bool) {
        self.parts.retain(|&pos, _| is_near(pos));
        self.charges.retain(|&pos, _| is_near(pos));
        self.timers.retain(|&pos, _| is_near(pos));
        self.outputs.retain(|&pos, _| is_near(pos));
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Everywhere that there's one of some kind, with its state.
    pub fn all(&self, wanted: Part) -> impl Iterator<Item = (IVec3, u8)> {
        let parts = self.parts.iter().filter(move |(_, (part, _))| *part == wanted);
        parts.map(|(&pos, &(_, state))| (pos, state))
    }

    /// The new state of something that has just been pressed, if it can be.
    pub fn press(&mut self, pos: IVec3) -> Option<u8> {
        match self.parts.get(&pos)? {
            (Part::Switch, state) => Some(state ^ ON),
            (Part::Button, state) => {
                self.timers.insert(pos, BUTTON_TIME);
                Some(state | ON)
            }
            _ => None,
        }
    }

    /// Lets lightning run through a lightning rod.
    pub fn surge(&mut self, pos: IVec3) {
        self.timers.insert(pos, SURGE_TIME);
    }

    fn reach(&self, from: IVec3, step: IVec3) -> Feed {
        let mut at = from + step;
        // Relays in a row pass it on.
        for _ in 0..64 {
            match self.parts.get(&at) {
                Some(&(part, state)) if part.conducts(state) => return Feed::Wire(at),
                Some(&(Part::Relay, state)) if is_on(state) && facing(state).abs() == step.abs() => {
                    at += step;
                }
                Some(&(part, state)) if part.is_gate() && is_on(state) && facing(state) == -step => {
                    return Feed::Gate;
                }
                _ => break,
            }
        }
        Feed::Nothing
    }

    /// Finds out what's connected to what.
    fn connect(&mut self) {
        let mut net_of: HashMap<IVec3, usize> = HashMap::new();
        let mut nets: Vec<Net> = Vec::new();
        for (&start, &(part, state)) in &self.parts {
            if !part.conducts(state) || net_of.contains_key(&start) {
                continue;
            }
            let number = nets.len();
            let mut net = Net::default();
            net_of.insert(start, number);
            let mut queue = VecDeque::from([start]);
            while let Some(pos) = queue.pop_front() {
                let was = self.net_of.get(&pos).and_then(|&old| self.nets.get(old));
                net.was_live |= was.is_some_and(|old| old.is_live);
                net.made += self.outputs.get(&pos).copied().unwrap_or(0.0);
                if let Some(charge) = self.charges.get(&pos) {
                    net.stored += charge;
                    net.batteries += 1;
                }
                for step in DIRECTIONS {
                    if let Feed::Wire(next) = self.reach(pos, step)
                        && !net_of.contains_key(&next)
                    {
                        net_of.insert(next, number);
                        queue.push_back(next);
                    }
                }
            }
            nets.push(net);
        }
        (self.net_of, self.nets) = (net_of, nets);
    }

    /// Moves everything on by a moment. `watts` tells what a generator gets out of its
    /// surroundings, and `senses` whether a sensor or a pressure plate notices anything.
    pub fn step(
        &mut self,
        watts: impl Fn(IVec3, Part) -> f32,
        senses: impl Fn(IVec3, Part) -> bool,
        dt: f32,
    ) -> Outcome {
        for left in self.timers.values_mut() {
            *left -= dt;
        }
        for (&pos, &(part, _)) in &self.parts {
            if !part.is_generator() {
                continue;
            }
            let now = match part {
                Part::LightningRod if self.timers.get(&pos).is_some_and(|&left| left > 0.0) => SURGE_WATTS,
                Part::LightningRod => 0.0,
                _ => watts(pos, part),
            };
            let output = self.outputs.entry(pos).or_insert(0.0);
            // Heavy things don't stop and start all at once.
            let share = if matches!(part, Part::WaterWheel | Part::WindTurbine) { 0.12 } else { 1.0 };
            *output += (now - *output) * share;
        }
        self.connect();

        // Everything that uses or adds power.
        for (&pos, &(part, state)) in &self.parts {
            if part.is_gate()
                && is_on(state)
                && let Feed::Wire(next) = self.reach(pos, facing(state))
            {
                self.nets[self.net_of[&next]].signal += GATE_WATTS;
            }
            let need = part.needs();
            if need > 0.0 {
                let feeds = part.inputs(state).into_iter().map(|step| self.reach(pos, step));
                let nets: HashSet<usize> = feeds
                    .filter_map(|feed| if let Feed::Wire(next) = feed { Some(self.net_of[&next]) } else { None })
                    .collect();
                for number in nets {
                    self.nets[number].used += need;
                }
            }
        }
        for net in &mut self.nets {
            let least = if net.was_live { 0.0 } else { RESTARTS_AT };
            let reserve = if net.stored > least { net.batteries as f32 * BATTERY_WATTS } else { 0.0 };
            let most = net.made + net.signal + reserve;
            net.is_live = most > 0.01 && most >= net.used;
        }
        self.charge_batteries(dt);

        let mut outcome = Outcome::default();
        let mut timers = std::mem::take(&mut self.timers);
        for (&pos, &(part, state)) in &self.parts {
            let is_live = |step: IVec3| match self.reach(pos, step) {
                Feed::Nothing => false,
                Feed::Gate => true,
                Feed::Wire(next) => self.nets[self.net_of[&next]].is_live,
            };
            let own = self.net_of.get(&pos).is_some_and(|&number| self.nets[number].is_live);
            if own {
                outcome.live.push(pos);
            }
            let front = facing(state);
            let (left, right) = sides(front);
            let new = match part {
                Part::Cable => switched(state, own),
                Part::SteamEngine => switched(state, self.outputs.get(&pos).is_some_and(|&w| w > 0.0)),
                Part::Button => switched(state, timers.get(&pos).is_some_and(|&left| left > 0.0)),
                Part::PressurePlate | Part::LightSensor | Part::RainSensor => {
                    switched(state, senses(pos, part))
                }
                Part::Battery => {
                    let share = self.charges.get(&pos).map_or(0.0, |charge| charge / CAPACITY);
                    let level = (share * LEVELS as f32).ceil().clamp(0.0, LEVELS as f32) as u8;
                    state & 0x0F | level << 4
                }
                Part::ElectricLamp => switched(state, DIRECTIONS.into_iter().any(is_live)),
                Part::NotGate => switched(state, !is_live(-front)),
                Part::AndGate => switched(state, is_live(left) && is_live(right)),
                Part::OrGate => switched(state, is_live(left) || is_live(right)),
                Part::XorGate => switched(state, is_live(left) != is_live(right)),
                Part::Relay => switched(state, is_live(left) || is_live(right)),
                Part::MemoryCell => {
                    switched(state, !is_live(right) && (is_on(state) || is_live(left)))
                }
                Part::DelayGate => {
                    if is_live(-front) == is_on(state) {
                        timers.remove(&pos);
                        state
                    } else if *timers.entry(pos).or_insert(DELAY_TIME) <= 0.0 {
                        timers.remove(&pos);
                        state ^ ON
                    } else {
                        state
                    }
                }
                Part::Piston => {
                    let has_power = part.inputs(state).into_iter().any(is_live);
                    outcome.pistons.push((pos, has_power));
                    state
                }
                _ => state,
            };
            if new != state {
                outcome.states.push((pos, new));
            }
        }
        self.timers = timers;
        outcome
    }

    /// Shares what's left over between batteries, or takes what's missing out of them.
    fn charge_batteries(&mut self, dt: f32) {
        for (pos, charge) in &mut self.charges {
            let Some(net) = self.net_of.get(pos).map(|&number| self.nets[number]) else {
                continue;
            };
            let used = if net.is_live { net.used } else { 0.0 };
            let missing = (used - net.signal).max(0.0) - net.made;
            let change = if missing > 0.0 {
                // Fuller ones give more, so that they all run out together.
                -missing * *charge / net.stored.max(0.001)
            } else {
                -missing / net.batteries.max(1) as f32
            };
            *charge = (*charge + change * dt).clamp(0.0, CAPACITY);
        }
    }

    /// What a meter would say about something.
    pub fn describe(&self, pos: IVec3) -> Option<String> {
        let &(part, state) = self.parts.get(&pos)?;
        let circuit = || {
            let net = self.net_of.get(&pos).map(|&number| self.nets[number])?;
            let made = net.made + net.signal;
            Some(match () {
                _ if net.is_live => format!("LIVE - {made:.0} W MADE - {:.0} W USED", net.used),
                _ if made > 0.01 || net.stored > 0.01 => {
                    format!("OVERLOADED - {made:.0} W MADE - {:.0} W NEEDED", net.used)
                }
                _ => "NO POWER".to_string(),
            })
        };
        match part {
            Part::Battery => {
                let share = self.charges.get(&pos).map_or(0.0, |charge| charge / CAPACITY);
                Some(format!("{:.0}% FULL - {}", share * 100.0, circuit()?))
            }
            _ if part.is_generator() => {
                Some(format!("MAKES {:.0} W", self.outputs.get(&pos).copied().unwrap_or(0.0)))
            }
            Part::Cable => circuit(),
            Part::PistonArm => None,
            _ => Some(if is_on(state) { "ON" } else { "OFF" }.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few parts in space, where every solar panel gives 5 watts.
    struct Bench(Circuits);

    impl Bench {
        fn new(parts: &[(i32, i32, Part, IVec3)]) -> Self {
            let mut circuits = Circuits::default();
            for &(x, z, part, front) in parts {
                let number = DIRECTIONS.iter().position(|&side| side == front).unwrap() as u8;
                circuits.set(IVec3::new(x, 0, z), part, part.fresh() | number);
            }
            Self(circuits)
        }

        fn run(&mut self, seconds: f32) {
            for _ in 0..(seconds / TICK).round() as i32 {
                let sun = |_, part| if part == Part::SolarPanel { 5.0 } else { 0.0 };
                for (pos, state) in self.0.step(sun, |_, _| false, TICK).states {
                    let part = self.0.parts[&pos].0;
                    self.0.set(pos, part, state);
                }
            }
        }

        fn is_on(&self, x: i32, z: i32) -> bool {
            is_on(self.0.parts[&IVec3::new(x, 0, z)].1)
        }

        fn press(&mut self, x: i32, z: i32) {
            let pos = IVec3::new(x, 0, z);
            let state = self.0.press(pos).unwrap();
            let part = self.0.parts[&pos].0;
            self.0.set(pos, part, state);
        }
    }

    const X: IVec3 = IVec3::X;

    #[test]
    fn switches_make_and_break_circuits() {
        let mut bench = Bench::new(&[
            (0, 0, Part::Battery, X),
            (1, 0, Part::Cable, X),
            (2, 0, Part::Switch, X),
            (3, 0, Part::Cable, X),
            (4, 0, Part::ElectricLamp, X),
        ]);
        bench.run(0.3);
        assert!(bench.is_on(1, 0) && !bench.is_on(3, 0) && !bench.is_on(4, 0));
        bench.press(2, 0);
        bench.run(0.3);
        assert!(bench.is_on(3, 0) && bench.is_on(4, 0));
        // One lamp empties a battery in as many seconds as it has joules.
        bench.run(CAPACITY - 20.0);
        assert!(bench.is_on(4, 0));
        bench.run(40.0);
        assert!(!bench.is_on(4, 0) && !bench.is_on(1, 0));
    }

    #[test]
    fn too_many_lamps_overload_a_generator_and_batteries_help_out() {
        let mut parts = vec![(0, 0, Part::SolarPanel, X)];
        for x in 1..=6 {
            parts.push((x, 0, Part::Cable, X));
            parts.push((x, 1, Part::ElectricLamp, X));
        }
        let mut bench = Bench::new(&parts[..parts.len() - 2]);
        bench.run(1.0);
        assert!((1..=5).all(|x| bench.is_on(x, 1)), "5 watts are enough for 5 lamps");
        let mut bench = Bench::new(&parts);
        bench.run(1.0);
        assert!((1..=6).all(|x| !bench.is_on(x, 1)), "but not for 6");
        assert!(bench.0.describe(X).unwrap().starts_with("OVERLOADED"));
        parts.push((0, 1, Part::Battery, X));
        let mut bench = Bench::new(&parts);
        bench.run(5.0);
        assert!((1..=6).all(|x| bench.is_on(x, 1)));
        let charge = bench.0.charges[&IVec3::Z];
        assert!((charge - (CAPACITY - 5.0)).abs() < 0.5, "it's missing 1 watt for 5 seconds: {charge}");
    }

    /// A gate that faces east, with a switch and a battery on both sides, or behind it.
    fn outcomes(gate: Part) -> [bool; 4] {
        [(false, false), (true, false), (false, true), (true, true)].map(|(left, right)| {
            let mut bench = Bench::new(&[
                (0, 0, gate, X),
                (1, 0, Part::ElectricLamp, X),
                (0, -1, Part::Switch, X),
                (0, -2, Part::Battery, X),
                (0, 1, Part::Switch, X),
                (0, 2, Part::Battery, X),
            ]);
            if left {
                bench.press(0, -1);
            }
            if right {
                bench.press(0, 1);
            }
            bench.run(0.5);
            bench.is_on(1, 0)
        })
    }

    #[test]
    fn gates_follow_their_truth_tables() {
        assert_eq!(outcomes(Part::AndGate), [false, false, false, true]);
        assert_eq!(outcomes(Part::OrGate), [false, true, true, true]);
        assert_eq!(outcomes(Part::XorGate), [false, true, true, false]);
        // Left sets it, and right clears it.
        assert_eq!(outcomes(Part::MemoryCell), [false, true, false, false]);
    }

    #[test]
    fn memory_remembers_and_delays_wait() {
        let mut bench = Bench::new(&[
            (0, 0, Part::MemoryCell, X),
            (0, -1, Part::Button, X),
            (0, -2, Part::Battery, X),
            (1, 0, Part::DelayGate, X),
            (2, 0, Part::ElectricLamp, X),
        ]);
        bench.press(0, -1);
        bench.run(0.6);
        assert!(bench.is_on(0, 0) && !bench.is_on(2, 0));
        bench.run(1.0);
        assert!(bench.is_on(2, 0) && !bench.is_on(0, -1));
        bench.run(30.0);
        assert!(bench.is_on(0, 0) && bench.is_on(2, 0));
    }

    #[test]
    fn a_gate_that_feeds_itself_is_a_clock() {
        let mut bench = Bench::new(&[
            (0, 0, Part::NotGate, X),
            (1, 0, Part::Cable, X),
            (1, 1, Part::Cable, X),
            (0, 1, Part::Cable, X),
            (-1, 1, Part::Cable, X),
            (-1, 0, Part::Cable, X),
        ]);
        let mut changes = 0;
        let mut before = false;
        for _ in 0..100 {
            bench.run(TICK);
            changes += (bench.is_on(0, 0) != before) as i32;
            before = bench.is_on(0, 0);
        }
        assert!(changes > 20, "only {changes}");
    }

    #[test]
    fn gates_are_weak_but_relays_let_them_control_more() {
        // Two lamps are too much for a gate by itself.
        let mut bench = Bench::new(&[
            (0, 0, Part::NotGate, X),
            (1, 0, Part::Cable, X),
            (2, 0, Part::ElectricLamp, X),
            (1, 1, Part::ElectricLamp, X),
        ]);
        bench.run(1.0);
        assert!(!bench.is_on(2, 0) && !bench.is_on(1, 1));
        // Through a relay, it only has to do the switching.
        let mut bench = Bench::new(&[
            (0, 0, Part::NotGate, X),
            (1, 0, Part::Relay, IVec3::Z),
            (1, -1, Part::Battery, X),
            (1, 1, Part::Cable, X),
            (0, 1, Part::ElectricLamp, X),
            (2, 1, Part::ElectricLamp, X),
            (1, 2, Part::ElectricLamp, X),
        ]);
        bench.run(1.0);
        assert!(bench.is_on(0, 1) && bench.is_on(2, 1) && bench.is_on(1, 2));
    }

    #[test]
    fn big_circuits_are_quick() {
        let mut circuits = Circuits::default();
        for i in 0..2000 {
            let part = if i % 4 == 0 { Part::ElectricLamp } else { Part::Cable };
            circuits.set(IVec3::new(i % 50, 0, i / 50), part, 0);
        }
        let clock = std::time::Instant::now();
        for _ in 0..20 {
            circuits.step(|_, _| 0.0, |_, _| false, TICK);
        }
        println!("a step of 2000 parts takes {:?}", clock.elapsed() / 20);
    }

    #[test]
    fn lightning_charges_batteries_through_a_rod() {
        let mut bench = Bench::new(&[(0, 0, Part::LightningRod, X), (1, 0, Part::Battery, X)]);
        bench.0.charges.insert(X, 0.0);
        bench.run(1.0);
        assert_eq!(bench.0.charges[&X], 0.0);
        bench.0.surge(IVec3::ZERO);
        bench.run(5.0);
        assert!((500.0..700.0).contains(&bench.0.charges[&X]));
    }
}
