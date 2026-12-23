//! Logic boards: a block with gates on it that can be wired up freely. Each side of the block can
//! either listen for power or send some out, depending on how it's wired.

use crate::{
    meters::{Reading, Rule},
    save::Reader,
};

/// Most gates on one board.
const MOST_CHIPS: usize = 60;
/// Room for gates on a board, and the size of one, in units of a letter's pixels.
pub const WIDTH: u8 = 216;
pub const HEIGHT: u8 = 132;
pub const CHIP_WIDTH: u8 = 30;
pub const CHIP_HEIGHT: u8 = 16;
/// Gates snap to places that are this far apart.
const GRID: u8 = 4;
/// Seconds that a delay waits, and that a clock stays on or off.
const DELAY_TIME: f32 = 1.0;
const CLOCK_TIME: f32 = 0.5;
/// The number of a gate that hasn't had a reading yet to start from.
const UNSET: i16 = i16::MIN;
/// A reading that's this far from a gate's number must be of something else entirely.
const OTHER_KIND: f32 = 200.0;

/// Names of the sides, in the order of `circuits::DIRECTIONS`.
pub const SIDES: [&str; 6] = ["EAST", "WEST", "UP", "DOWN", "SOUTH", "NORTH"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Not,
    And,
    Or,
    Xor,
    Nand,
    Nor,
    Delay,
    Memory,
    Toggle,
    Clock,
    /// These compare the reading of a sensor with a number.
    Above,
    Below,
    Falling,
    Rising,
}

impl Gate {
    /// In the order of their numbers in saved worlds, so new ones go at the end.
    pub const ALL: [Gate; 14] = [
        Gate::Not,
        Gate::And,
        Gate::Or,
        Gate::Xor,
        Gate::Nand,
        Gate::Nor,
        Gate::Delay,
        Gate::Memory,
        Gate::Toggle,
        Gate::Clock,
        Gate::Above,
        Gate::Below,
        Gate::Falling,
        Gate::Rising,
    ];

    pub fn inputs(self) -> usize {
        match self {
            Gate::Clock => 0,
            Gate::Not | Gate::Delay | Gate::Toggle => 1,
            _ if self.reads() => 1,
            _ => 2,
        }
    }

    /// Whether it wants the reading of a sensor, and has a number to compare that with.
    pub fn reads(self) -> bool {
        matches!(self, Gate::Above | Gate::Below | Gate::Falling | Gate::Rising)
    }

    /// The number of a new one, and what it can be.
    fn numbers(self) -> (i16, std::ops::RangeInclusive<i16>) {
        match self {
            Gate::Above | Gate::Below => (UNSET, -99..=1200),
            Gate::Falling | Gate::Rising => (3, 1..=40),
            _ => (0, 0..=0),
        }
    }

    pub fn name(self) -> &'static str {
        [
            "NOT", "AND", "OR", "XOR", "NAND", "NOR", "DELAY", "MEMORY", "TOGGLE", "CLOCK", "ABOVE", "BELOW",
            "FALLING", "RISING",
        ][self as usize]
    }

    pub fn explain(self) -> &'static str {
        match self {
            Gate::Not => "NOT: ON WHILE ITS INPUT IS OFF",
            Gate::And => "AND: ON WHILE BOTH INPUTS ARE ON",
            Gate::Or => "OR: ON WHILE EITHER INPUT IS ON",
            Gate::Xor => "XOR: ON WHILE JUST ONE INPUT IS ON",
            Gate::Nand => "NAND: OFF ONLY WHILE BOTH INPUTS ARE ON",
            Gate::Nor => "NOR: ON ONLY WHILE BOTH INPUTS ARE OFF",
            Gate::Delay => "DELAY: DOES WHAT ITS INPUT DID A SECOND AGO",
            Gate::Memory => "MEMORY: TOP INPUT TURNS IT ON - BOTTOM TURNS IT OFF",
            Gate::Toggle => "TOGGLE: FLIPS EVERY TIME ITS INPUT COMES ON",
            Gate::Clock => "CLOCK: GOES ON AND OFF ONCE A SECOND BY ITSELF",
            Gate::Above => "ABOVE: ON WHILE A SENSOR READS MORE THAN ITS NUMBER",
            Gate::Below => "BELOW: ON WHILE A SENSOR READS LESS THAN ITS NUMBER",
            Gate::Falling => "FALLING: ON WHILE PRESSURE DROPS FASTER THAN ITS NUMBER PER MINUTE",
            Gate::Rising => "RISING: ON WHILE PRESSURE CLIMBS FASTER THAN ITS NUMBER PER MINUTE",
        }
    }
}

/// Where a wire begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Side(u8),
    Chip(u8),
}

/// Where a wire ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Side(u8),
    /// One of the inputs of a gate.
    Chip(u8, u8),
}

/// A gate on a board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chip {
    pub gate: Gate,
    /// Top left corner.
    pub place: [u8; 2],
    pub inputs: [Option<Source>; 2],
    pub is_on: bool,
    /// Whether the first input was on in the last step.
    was_on: bool,
    timer: f32,
    /// What a reading gets compared with.
    number: i16,
}

impl Chip {
    fn rule(&self) -> Option<Rule> {
        let number = Some(f32::from(self.number)).filter(|_| self.number != UNSET)?;
        Some(match self.gate {
            Gate::Above => Rule::Above(number),
            Gate::Below => Rule::Below(number),
            Gate::Falling => Rule::Falling(number),
            Gate::Rising => Rule::Rising(number),
            _ => return None,
        })
    }

    /// What it says on it.
    pub fn label(&self) -> String {
        let sign = match self.gate {
            Gate::Above => ">",
            Gate::Below => "<",
            Gate::Falling => "FALL",
            Gate::Rising => "RISE",
            gate => return gate.name().to_string(),
        };
        if self.number == UNSET { format!("{sign} ?") } else { format!("{sign} {}", self.number) }
    }

    /// Something about it, for whoever points at it.
    pub fn explain(&self) -> String {
        let n = self.number;
        let what = match self.gate {
            Gate::Above | Gate::Below if n == UNSET => {
                return "WIRE IT TO A SIDE WITH A SENSOR - IT STARTS AT WHAT THAT READS".to_string();
            }
            Gate::Above => format!("ON WHILE THE READING IS ABOVE {n}"),
            Gate::Below => format!("ON WHILE THE READING IS BELOW {n}"),
            Gate::Falling => format!("ON WHILE PRESSURE FALLS OVER {n} A MINUTE"),
            Gate::Rising => format!("ON WHILE PRESSURE RISES OVER {n} A MINUTE"),
            gate => {
                let state = if self.is_on { "ON" } else { "OFF" };
                return format!("{} - NOW {state} - RIGHT CLICK REMOVES IT", gate.explain());
            }
        };
        format!("{what} - SCROLL TO CHANGE IT - SHIFT FOR TENS")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    chips: Vec<Chip>,
    outputs: [Option<Source>; 6],
    /// Sides where there was power in the last step, one bit each.
    heard: u8,
    /// What sensors say at every side. This isn't saved, as it's always measured again.
    readings: [Option<Reading>; 6],
}

impl Board {
    pub fn chips(&self) -> &[Chip] {
        &self.chips
    }

    pub fn is_empty(&self) -> bool {
        self.chips.is_empty() && self.outputs == [None; 6]
    }

    /// What feeds the end of a wire, if anything.
    pub fn feeder(&self, target: Target) -> Option<Source> {
        match target {
            Target::Side(side) => self.outputs[side as usize],
            Target::Chip(i, input) => self.chips.get(i as usize)?.inputs[input as usize],
        }
    }

    fn slot(&mut self, target: Target) -> Option<&mut Option<Source>> {
        match target {
            Target::Side(side) => self.outputs.get_mut(side as usize),
            Target::Chip(i, input) => {
                let chip = self.chips.get_mut(i as usize)?;
                chip.inputs[..chip.gate.inputs()].get_mut(input as usize)
            }
        }
    }

    /// Every end that a wire could have.
    pub fn targets(&self) -> impl Iterator<Item = Target> {
        let chips = self.chips.iter().enumerate();
        let inputs = chips.flat_map(|(i, chip)| (0..chip.gate.inputs()).map(move |k| Target::Chip(i as u8, k as u8)));
        (0..6).map(Target::Side).chain(inputs)
    }

    /// Whether something on the board listens to a side.
    pub fn listens(&self, side: u8) -> bool {
        self.targets().any(|target| self.feeder(target) == Some(Source::Side(side)))
    }

    /// Takes in what sensors say at every side.
    pub fn hear(&mut self, readings: [Option<Reading>; 6]) {
        self.readings = readings;
    }

    pub fn reading(&self, side: u8) -> Option<Reading> {
        self.readings[side as usize]
    }

    /// Changes what a gate compares readings with, and tells whether it could.
    pub fn tune(&mut self, i: usize, by: i16) -> Result<(), &'static str> {
        let chip = self.chips.get_mut(i).filter(|chip| chip.gate.reads()).ok_or("THAT GATE HAS NO NUMBER")?;
        if chip.number == UNSET {
            return Err("WIRE IT TO A SIDE WITH A SENSOR FIRST");
        }
        let range = chip.gate.numbers().1;
        chip.number = chip.number.saturating_add(by).clamp(*range.start(), *range.end());
        Ok(())
    }

    pub fn is_source_on(&self, source: Source) -> bool {
        match source {
            Source::Side(side) => self.heard >> side & 1 == 1,
            Source::Chip(i) => self.chips.get(i as usize).is_some_and(|chip| chip.is_on),
        }
    }

    /// Runs a wire, or says why that's not possible. Each end only takes one, so it replaces the
    /// one that was there.
    pub fn wire(&mut self, from: Source, to: Target) -> Result<(), &'static str> {
        match (from, to) {
            (Source::Side(side), _) if self.outputs[side as usize].is_some() => {
                return Err("THAT SIDE ALREADY SENDS POWER OUT");
            }
            (Source::Chip(_), Target::Chip(i, _)) if self.chips.get(i as usize).is_some_and(|chip| chip.gate.reads()) => {
                return Err("THAT ONE READS SENSORS - WIRE IT TO A SIDE ON THE LEFT");
            }
            (Source::Side(a), Target::Side(b)) if a == b => return Err("THAT'S THE SAME SIDE"),
            (_, Target::Side(side)) if self.listens(side) => {
                return Err("THAT SIDE ALREADY TAKES POWER IN");
            }
            _ => {}
        }
        *self.slot(to).ok_or("THERE'S NOTHING TO WIRE THERE")? = Some(from);
        Ok(())
    }

    /// Takes a wire off, and gives where it came from.
    pub fn unwire(&mut self, target: Target) -> Option<Source> {
        self.slot(target)?.take()
    }

    /// Takes off every wire that begins somewhere, and tells whether there were any.
    pub fn unwire_all(&mut self, source: Source) -> bool {
        let targets: Vec<Target> = self.targets().filter(|&target| self.feeder(target) == Some(source)).collect();
        for &target in &targets {
            self.unwire(target);
        }
        !targets.is_empty()
    }

    /// The closest place on the grid that a gate can go to.
    pub fn snap(x: f32, y: f32) -> [u8; 2] {
        let snap = |at: f32, most: u8| {
            let step = f32::from(GRID);
            ((at / step).round() * step).clamp(0.0, f32::from(most / GRID * GRID)) as u8
        };
        [snap(x, WIDTH - CHIP_WIDTH), snap(y, HEIGHT - CHIP_HEIGHT)]
    }

    /// Adds a gate, unless the board is full.
    pub fn add(&mut self, gate: Gate, place: [u8; 2]) -> Result<u8, &'static str> {
        if self.chips.len() >= MOST_CHIPS {
            return Err("THE BOARD IS FULL");
        }
        self.chips.push(Chip {
            gate,
            place,
            inputs: [None; 2],
            is_on: false,
            was_on: false,
            timer: 0.0,
            number: gate.numbers().0,
        });
        Ok(self.chips.len() as u8 - 1)
    }

    /// Somewhere that isn't covered yet.
    pub fn free_place(&self) -> [u8; 2] {
        let is_free = |place: &[u8; 2]| {
            self.chips.iter().all(|chip| {
                chip.place[0].abs_diff(place[0]) >= CHIP_WIDTH + 8 || chip.place[1].abs_diff(place[1]) >= CHIP_HEIGHT + 4
            })
        };
        // Column by column, from the inputs to the outputs.
        let spots = (0..4).flat_map(|x| (0..6).map(move |y| [16 + x * 48, 4 + y * 20]));
        spots.into_iter().find(is_free).unwrap_or([92, 56])
    }

    pub fn move_chip(&mut self, i: usize, place: [u8; 2]) {
        if let Some(chip) = self.chips.get_mut(i) {
            chip.place = place;
        }
    }

    /// Takes a gate off, along with its wires.
    pub fn remove(&mut self, i: usize) {
        if i >= self.chips.len() {
            return;
        }
        self.unwire_all(Source::Chip(i as u8));
        self.chips.remove(i);
        let inputs = self.chips.iter_mut().flat_map(|chip| chip.inputs.iter_mut());
        for source in inputs.chain(&mut self.outputs).flatten() {
            if let Source::Chip(other) = source
                && *other as usize > i
            {
                *other -= 1;
            }
        }
    }

    /// Carries on from where another version of the same board was, so that changing a wire
    /// doesn't make the rest forget anything.
    pub fn adopt(&mut self, old: &Board) {
        (self.heard, self.readings) = (old.heard, old.readings);
        for (i, chip) in self.chips.iter_mut().enumerate() {
            let before = old.chips.get(i).filter(|before| before.gate == chip.gate);
            if let Some(before) = before.filter(|_| chip.number == UNSET) {
                chip.number = before.number;
            }
            let before = before.map_or((false, false, 0.0), |old| (old.is_on, old.was_on, old.timer));
            (chip.is_on, chip.was_on, chip.timer) = before;
        }
    }

    /// The same board with nothing going on in it.
    pub fn at_rest(&self) -> Self {
        let mut board = self.clone();
        board.adopt(&Board::default());
        board
    }

    /// Moves every gate on by one step. `sides` has a bit for every side with power. Gives the
    /// same for the sides that send some out, and whether anything looks different now.
    pub fn step(&mut self, sides: u8, dt: f32) -> (u8, bool) {
        let mut has_changed = self.heard != sides;
        self.heard = sides;
        let read = |source: Option<Source>| source.is_some_and(|source| self.is_source_on(source));
        // They all look at how things were before, so the order doesn't matter.
        let inputs: Vec<[bool; 2]> = self.chips.iter().map(|chip| chip.inputs.map(read)).collect();
        let readings = self.readings;
        for (chip, [a, b]) in self.chips.iter_mut().zip(inputs) {
            let is_on = match chip.gate {
                Gate::Not => !a,
                Gate::And => a && b,
                Gate::Or => a || b,
                Gate::Xor => a != b,
                Gate::Nand => !(a && b),
                Gate::Nor => !(a || b),
                Gate::Memory => !b && (a || chip.is_on),
                Gate::Toggle => chip.is_on != (a && !chip.was_on),
                Gate::Delay | Gate::Clock => {
                    let (is_waiting, time) = match chip.gate {
                        Gate::Delay => (a != chip.is_on, DELAY_TIME),
                        _ => (true, CLOCK_TIME),
                    };
                    chip.timer = if is_waiting { chip.timer + dt } else { 0.0 };
                    let is_due = chip.timer > time - 0.5 * dt;
                    if is_due {
                        chip.timer = 0.0;
                    }
                    chip.is_on != is_due
                }
                Gate::Above | Gate::Below | Gate::Falling | Gate::Rising => {
                    let reading = match chip.inputs[0] {
                        Some(Source::Side(side)) => readings[side as usize],
                        _ => None,
                    };
                    // It starts at the first thing it reads, so that there's little left to change.
                    if let Some(reading) = reading
                        && matches!(chip.gate, Gate::Above | Gate::Below)
                        && (chip.number == UNSET || (reading.value - f32::from(chip.number)).abs() > OTHER_KIND)
                    {
                        let range = chip.gate.numbers().1;
                        chip.number = (reading.value.round() as i16).clamp(*range.start(), *range.end());
                        has_changed = true;
                    }
                    chip.rule().zip(reading).is_some_and(|(rule, reading)| reading.meets(rule, chip.is_on))
                }
            };
            has_changed |= is_on != chip.is_on;
            (chip.is_on, chip.was_on) = (is_on, a);
        }
        let sent = (0..6).filter(|&side| self.outputs[side].is_some_and(|source| self.is_source_on(source)));
        (sent.fold(0, |bits, side| bits | 1 << side), has_changed)
    }

    pub fn put(&self, bytes: &mut Vec<u8>) {
        let number = |source: Option<Source>| match source {
            None => 0,
            Some(Source::Side(side)) => 1 + side,
            Some(Source::Chip(i)) => 7 + i,
        };
        bytes.extend([self.chips.len() as u8, self.heard]);
        for chip in &self.chips {
            let state = chip.is_on as u8 | (chip.was_on as u8) << 1;
            bytes.extend([chip.gate as u8, chip.place[0], chip.place[1], state]);
            bytes.extend(chip.inputs.map(number));
            if chip.gate.reads() {
                bytes.extend(chip.number.to_le_bytes());
            }
        }
        bytes.extend(self.outputs.map(number));
    }

    /// Gives nothing if it doesn't make sense.
    pub fn read(reader: &mut Reader) -> Option<Self> {
        let [count, heard] = reader.take()?;
        if count as usize > MOST_CHIPS {
            return None;
        }
        let source = |number: u8| match number {
            0 => Some(None),
            1..=6 => Some(Some(Source::Side(number - 1))),
            _ => Some(Some(Source::Chip(number - 7))).filter(|_| number - 7 < count),
        };
        let mut board = Self { heard, ..Self::default() };
        for _ in 0..count {
            let [gate, x, y, state, a, b] = reader.take()?;
            let gate = *Gate::ALL.get(gate as usize)?;
            let inputs = [source(a)?, source(b)?];
            let (fresh, range) = gate.numbers();
            let number = if gate.reads() { i16::from_le_bytes(reader.take()?) } else { fresh };
            let is_good = (number == fresh || range.contains(&number))
                && x <= WIDTH - CHIP_WIDTH
                && y <= HEIGHT - CHIP_HEIGHT
                && inputs[gate.inputs()..].iter().all(Option::is_none);
            board.chips.push(is_good.then_some(Chip {
                gate,
                place: [x, y],
                inputs,
                is_on: state & 1 != 0,
                was_on: state & 2 != 0,
                timer: 0.0,
                number,
            })?);
        }
        for (output, number) in board.outputs.iter_mut().zip(reader.take::<6>()?) {
            *output = source(number)?;
        }
        let is_both = |side: u8| board.outputs[side as usize].is_some() && board.listens(side);
        (!(0..6).any(is_both)).then_some(board)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.1;

    /// Sends the sum of the east and west sides out at the top, and what's carried at the bottom.
    fn adder() -> Board {
        let mut board = Board::default();
        for (gate, out) in [(Gate::Xor, 2), (Gate::And, 3)] {
            let i = board.add(gate, board.free_place()).unwrap();
            board.wire(Source::Side(0), Target::Chip(i, 0)).unwrap();
            board.wire(Source::Side(1), Target::Chip(i, 1)).unwrap();
            board.wire(Source::Chip(i), Target::Side(out)).unwrap();
        }
        board
    }

    #[test]
    fn boards_can_add_up() {
        let mut board = adder();
        for (sides, sum) in [(0b00, 0b0000), (0b01, 0b0100), (0b10, 0b0100), (0b11, 0b1000)] {
            assert_eq!(board.step(sides, DT).0, sum);
        }
    }

    #[test]
    fn gates_follow_their_truth_tables() {
        for (gate, table) in [
            (Gate::Not, [true, false, true, false]),
            (Gate::And, [false, false, false, true]),
            (Gate::Or, [false, true, true, true]),
            (Gate::Xor, [false, true, true, false]),
            (Gate::Nand, [true, true, true, false]),
            (Gate::Nor, [true, false, false, false]),
            (Gate::Memory, [false, true, false, false]),
        ] {
            for (sides, wanted) in table.into_iter().enumerate() {
                let mut board = Board::default();
                let i = board.add(gate, [0, 0]).unwrap();
                for input in 0..gate.inputs() as u8 {
                    board.wire(Source::Side(input), Target::Chip(i, input)).unwrap();
                }
                board.wire(Source::Chip(i), Target::Side(5)).unwrap();
                assert_eq!(board.step(sides as u8, DT).0 != 0, wanted, "{gate:?} with {sides:02b}");
            }
        }
    }

    #[test]
    fn some_gates_know_about_time() {
        let run = |gate: Gate, sides: &[u8]| -> Vec<bool> {
            let mut board = Board::default();
            board.add(gate, [0, 0]).unwrap();
            if gate.inputs() > 0 {
                board.wire(Source::Side(0), Target::Chip(0, 0)).unwrap();
            }
            sides.iter().map(|&sides| {
                board.step(sides, DT);
                board.chips()[0].is_on
            }).collect()
        };
        assert_eq!(run(Gate::Toggle, &[0, 1, 1, 0, 1, 0]), [false, true, true, true, false, false]);
        let late = run(Gate::Delay, &[1; 12]);
        assert_eq!(late.iter().position(|&is_on| is_on), Some(9));
        let ticks = run(Gate::Clock, &[0; 100]);
        let flips = ticks.windows(2).filter(|pair| pair[0] != pair[1]).count();
        assert!((18..=20).contains(&flips), "{flips}");
    }

    #[test]
    fn some_gates_compare_what_sensors_read() {
        use crate::circuits::Part;
        let mut board = Board::default();
        for (gate, out) in [(Gate::Above, 2), (Gate::Below, 3), (Gate::Falling, 4)] {
            let i = board.add(gate, board.free_place()).unwrap();
            board.wire(Source::Side(1), Target::Chip(i, 0)).unwrap();
            board.wire(Source::Chip(i), Target::Side(out)).unwrap();
        }
        assert!(board.tune(0, 1).is_err(), "it has nothing to start from yet");
        assert_eq!(board.step(1 << 1, DT).0, 0, "power by itself isn't a reading");
        let air = |part, value, change| Some(Reading { part, value, change });
        let read = |board: &mut Board, reading: Option<Reading>| {
            board.hear([None, reading, None, None, None, None]);
            board.step(0, DT).0
        };
        // They start at the first reading, and falling starts at 3 per minute.
        assert_eq!(read(&mut board, air(Part::PressureSensor, 1013.0, Some(-5.0))), 1 << 4);
        assert_eq!(board.chips()[0].label(), "> 1013");
        board.tune(0, -10).unwrap();
        board.tune(2, 4).unwrap();
        assert_eq!(read(&mut board, air(Part::PressureSensor, 1013.0, Some(-5.0))), 1 << 2);
        assert_eq!(read(&mut board, air(Part::PressureSensor, 998.0, Some(-9.0))), 1 << 3 | 1 << 4);
        // Without a sensor they're all off, and they keep their numbers in a saved world.
        assert_eq!(read(&mut board, None), 0);
        let mut bytes = Vec::new();
        board.put(&mut bytes);
        assert_eq!(Board::read(&mut Reader::new(&bytes)), Some(board.clone()));
        assert_eq!(board.at_rest().chips()[0].label(), "> 1003");
        // A sensor of another kind makes them start over.
        read(&mut board, air(Part::TemperatureSensor, 18.0, None));
        assert_eq!(board.chips()[0].label(), "> 18");
        // They can't read what comes out of another gate.
        assert!(board.wire(Source::Chip(1), Target::Chip(0, 0)).is_err());
    }

    #[test]
    fn wires_stay_right_when_gates_go() {
        let mut board = adder();
        // A side can't listen and talk at once.
        assert!(board.wire(Source::Side(2), Target::Chip(0, 0)).is_err());
        assert!(board.wire(Source::Chip(0), Target::Side(0)).is_err());
        assert!(board.wire(Source::Side(4), Target::Side(4)).is_err());
        board.remove(0);
        assert_eq!(board.feeder(Target::Side(2)), None);
        assert_eq!(board.feeder(Target::Side(3)), Some(Source::Chip(0)));
        assert_eq!(board.step(0b11, DT).0, 0b1000);
        assert_eq!(board.unwire(Target::Side(3)), Some(Source::Chip(0)));
        // Changing a wire doesn't make a memory forget.
        let i = board.add(Gate::Memory, [40, 40]).unwrap();
        board.wire(Source::Side(4), Target::Chip(i, 0)).unwrap();
        board.step(1 << 4, DT);
        let mut edited = board.at_rest();
        edited.wire(Source::Chip(i), Target::Side(5)).unwrap();
        edited.adopt(&board);
        assert_eq!(edited.step(0, DT).0, 1 << 5);
    }

    #[test]
    fn boards_survive_being_written_down_and_nonsense_is_noticed() {
        let mut board = adder();
        board.step(0b01, DT);
        let mut bytes = Vec::new();
        board.put(&mut bytes);
        assert_eq!(Board::read(&mut Reader::new(&bytes)), Some(board));
        for i in 0..bytes.len() {
            assert_eq!(Board::read(&mut Reader::new(&bytes[..i])), None);
            for flip in [1, 8, 0xFF] {
                let mut damaged = bytes.clone();
                damaged[i] ^= flip;
                if let Some(mut strange) = Board::read(&mut Reader::new(&damaged)) {
                    strange.step(0b11, DT);
                    strange.remove(0);
                }
            }
        }
        let mut full = Board::default();
        assert_eq!((0..100).filter(|_| full.add(Gate::Or, [0, 0]).is_ok()).count(), MOST_CHIPS);
    }
}
