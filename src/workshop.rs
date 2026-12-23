//! The screen for wiring up a logic board. Gates get dragged onto it, and wires get pulled from
//! one pin to another, in either direction.

use glam::{IVec3, Vec2, Vec4};

use crate::{
    board::{Board, CHIP_HEIGHT, CHIP_WIDTH, Chip, Gate, HEIGHT, SIDES, Source, Target, WIDTH},
    hud::{Hud, LETTER_HEIGHT},
};

/// Sizes in units of a letter's pixels.
const CANVAS: Vec2 = Vec2::new(52.0, 17.0);
const CANVAS_SIZE: Vec2 = Vec2::new(WIDTH as f32, HEIGHT as f32);
const CHIP: Vec2 = Vec2::new(CHIP_WIDTH as f32, CHIP_HEIGHT as f32);
const PANEL: Vec2 = Vec2::new(320.0, 206.0);
const PALETTE_TOP: f32 = 154.0;
const PALETTE_PITCH: f32 = 31.0;
/// Gates in a row at the bottom, and how far apart the rows are.
const PALETTE_COLUMNS: usize = 10;
const PALETTE_ROW: f32 = 18.0;
const HELP_TOP: f32 = 195.0;
const BUTTON: Vec2 = Vec2::new(28.0, 11.0);
/// How close to a pin the mouse has to be.
const PIN_REACH: f32 = 5.0;

/// The sides from top to bottom, by their number.
const ORDER: [u8; 6] = [5, 0, 4, 1, 2, 3];
/// The colour of every side, which it also has on the block.
const COLORS: [Vec4; 6] = [
    Vec4::new(0.8, 0.24, 0.03, 1.0),
    Vec4::new(0.07, 0.23, 0.8, 1.0),
    Vec4::new(0.8, 0.76, 0.55, 1.0),
    Vec4::new(0.37, 0.12, 0.67, 1.0),
    Vec4::new(0.11, 0.58, 0.11, 1.0),
    Vec4::new(0.71, 0.05, 0.05, 1.0),
];
const GRAY: Vec4 = Vec4::new(0.45, 0.45, 0.45, 1.0);
const LIVE: Vec4 = Vec4::new(1.0, 0.72, 0.12, 1.0);
const DEAD: Vec4 = Vec4::new(0.2, 0.13, 0.06, 1.0);

/// One end of a wire.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    From(Source),
    To(Target),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Button {
    Copy,
    Paste,
    Clear,
}

const BUTTONS: [(Button, &str); 3] = [(Button::Copy, "COPY"), (Button::Paste, "PASTE"), (Button::Clear, "CLEAR")];

/// Something on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Pin(End),
    Chip(usize),
    Canvas,
    Palette(Gate),
    Button(Button),
    Elsewhere,
}

/// What the mouse is dragging.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    New(Gate),
    /// A gate, and where on it the mouse took hold.
    Move(usize, Vec2),
    Wire(End),
}

pub struct Workshop {
    pub pos: IVec3,
    drag: Option<Drag>,
    /// The last thing that went wrong.
    problem: Option<&'static str>,
}

impl Workshop {
    pub fn open(pos: IVec3) -> Self {
        Self { pos, drag: None, problem: None }
    }

    fn layout(hud: &Hud) -> (f32, Vec2) {
        let fitting = (hud.size() * 0.97 / PANEL).min_element().floor();
        let scale = (hud.scale() + 1.0).min(fitting).max(1.0);
        (scale, ((hud.size() - PANEL * scale) * 0.5).floor())
    }

    /// Where the mouse is on the panel.
    fn point(hud: &Hud, mouse: Vec2) -> Vec2 {
        let (scale, corner) = Self::layout(hud);
        (mouse - corner) / scale
    }

    fn chip_place(chip: &Chip) -> Vec2 {
        CANVAS + Vec2::new(chip.place[0] as f32, chip.place[1] as f32)
    }

    /// Where a wire meets something.
    fn pin(board: &Board, end: End) -> Vec2 {
        let side = |side: u8, x: f32| {
            let row = ORDER.iter().position(|&other| other == side).unwrap_or(0);
            Vec2::new(x, CANVAS.y + 11.0 + 22.0 * row as f32)
        };
        let chip = |i: u8| board.chips().get(i as usize).map_or(Vec2::ZERO, Self::chip_place);
        match end {
            End::From(Source::Side(i)) => side(i, CANVAS.x - 1.0),
            End::To(Target::Side(i)) => side(i, CANVAS.x + CANVAS_SIZE.x + 1.0),
            End::From(Source::Chip(i)) => chip(i) + Vec2::new(CHIP.x, CHIP.y * 0.5),
            End::To(Target::Chip(i, input)) => {
                let count = board.chips().get(i as usize).map_or(1, |chip| chip.gate.inputs());
                chip(i) + Vec2::new(0.0, if count == 1 { 8.0 } else { 4.0 + 8.0 * input as f32 })
            }
        }
    }

    fn ends(board: &Board) -> impl Iterator<Item = End> {
        let sources = (0..6).map(Source::Side).chain((0..board.chips().len()).map(|i| Source::Chip(i as u8)));
        sources.map(End::From).chain(board.targets().map(End::To))
    }

    fn button_place(i: usize) -> Vec2 {
        Vec2::new(PANEL.x - 6.0 - (3 - i) as f32 * (BUTTON.x + 2.0) + 2.0, 3.0)
    }

    fn palette_place(i: usize) -> Vec2 {
        let (column, row) = (i % PALETTE_COLUMNS, i / PALETTE_COLUMNS);
        Vec2::new(5.5 + PALETTE_PITCH * column as f32, PALETTE_TOP + PALETTE_ROW * row as f32)
    }

    fn spot(board: &Board, point: Vec2) -> Spot {
        let near = |end: &End| Self::pin(board, *end).distance(point);
        let pin = Self::ends(board).min_by(|a, b| near(a).total_cmp(&near(b)));
        if let Some(end) = pin.filter(|end| near(end) <= PIN_REACH) {
            return Spot::Pin(end);
        }
        let is_in = |place: Vec2, size: Vec2| point.cmpge(place).all() && point.cmplt(place + size).all();
        if let Some(i) = board.chips().iter().rposition(|chip| is_in(Self::chip_place(chip), CHIP)) {
            return Spot::Chip(i);
        }
        if let Some(i) = (0..Gate::ALL.len()).find(|&i| is_in(Self::palette_place(i), CHIP)) {
            return Spot::Palette(Gate::ALL[i]);
        }
        if let Some(i) = (0..BUTTONS.len()).find(|&i| is_in(Self::button_place(i), BUTTON)) {
            return Spot::Button(BUTTONS[i].0);
        }
        if is_in(CANVAS, CANVAS_SIZE) { Spot::Canvas } else { Spot::Elsewhere }
    }

    /// Takes a mouse button going down. Gives the board as it should be from now on, if that
    /// changes anything. `kept` is the design that has been copied last.
    pub fn press(
        &mut self,
        board: &Board,
        hud: &Hud,
        mouse: Vec2,
        is_right: bool,
        kept: &mut Option<Board>,
    ) -> Option<Board> {
        self.problem = None;
        let point = Self::point(hud, mouse);
        let spot = Self::spot(board, point);
        let mut new = board.clone();
        if is_right {
            if self.drag.take().is_some() {
                return None;
            }
            match spot {
                Spot::Chip(i) => new.remove(i),
                Spot::Pin(End::To(target)) => {
                    new.unwire(target);
                }
                Spot::Pin(End::From(source)) => {
                    new.unwire_all(source);
                }
                _ => {}
            }
            return (new != *board).then_some(new);
        }
        // The first click may already have taken hold of a wire.
        if let Some(Drag::Wire(end)) = self.drag {
            return self.finish_wire(board, end, spot, false);
        }
        match spot {
            Spot::Pin(End::To(target)) if board.feeder(target).is_some() => {
                // The loose end comes along, to go somewhere else.
                let source = new.unwire(target)?;
                self.drag = Some(Drag::Wire(End::From(source)));
                return Some(new);
            }
            Spot::Pin(end) => self.drag = Some(Drag::Wire(end)),
            Spot::Chip(i) => {
                self.drag = Some(Drag::Move(i, point - Self::chip_place(&board.chips()[i])));
            }
            Spot::Palette(gate) => self.drag = Some(Drag::New(gate)),
            Spot::Button(Button::Copy) => *kept = Some(board.at_rest()),
            Spot::Button(Button::Paste) => match kept {
                Some(design) => return Some(design.clone()),
                None => self.problem = Some("COPY A BOARD FIRST"),
            },
            Spot::Button(Button::Clear) => return (!board.is_empty()).then(Board::default),
            Spot::Canvas | Spot::Elsewhere => {}
        }
        None
    }

    /// The same for the left button coming up again.
    pub fn release(&mut self, board: &Board, hud: &Hud, mouse: Vec2) -> Option<Board> {
        let point = Self::point(hud, mouse);
        let spot = Self::spot(board, point);
        let is_on_canvas = point.cmpge(CANVAS).all() && point.cmplt(CANVAS + CANVAS_SIZE).all();
        let mut new = board.clone();
        match self.drag? {
            Drag::Wire(end) => return self.finish_wire(board, end, spot, true),
            Drag::New(gate) => {
                self.drag = None;
                let corner = point - CANVAS - CHIP * 0.5;
                let place = match spot {
                    _ if is_on_canvas => Board::snap(corner.x, corner.y),
                    // Just a click on it.
                    Spot::Palette(_) => board.free_place(),
                    _ => return None,
                };
                if let Err(problem) = new.add(gate, place) {
                    self.problem = Some(problem);
                }
            }
            Drag::Move(i, hold) => {
                self.drag = None;
                let corner = point - CANVAS - hold;
                if is_on_canvas {
                    new.move_chip(i, Board::snap(corner.x, corner.y));
                } else {
                    new.remove(i);
                }
            }
        }
        (new != *board).then_some(new)
    }

    /// Takes a turn of the mouse wheel, which changes the number of the gate it points at.
    pub fn scroll(&mut self, board: &Board, hud: &Hud, mouse: Vec2, by: i16) -> Option<Board> {
        self.problem = None;
        let Spot::Chip(i) = Self::spot(board, Self::point(hud, mouse)) else {
            return None;
        };
        if !board.chips()[i].gate.reads() {
            return None;
        }
        let mut new = board.clone();
        if let Err(problem) = new.tune(i, by) {
            self.problem = Some(problem);
        }
        (new != *board).then_some(new)
    }

    /// Fastens the loose end of a wire to whatever is there.
    fn finish_wire(&mut self, board: &Board, end: End, spot: Spot, is_release: bool) -> Option<Board> {
        if is_release && spot == Spot::Pin(end) {
            // It was only a click, so the wire follows the mouse until the next one.
            return None;
        }
        self.drag = None;
        let other = match (end, spot) {
            (_, Spot::Pin(other)) => other,
            // Anywhere on a gate will do.
            (End::From(_), Spot::Chip(i)) => {
                let i = i as u8;
                let inputs = board.chips()[i as usize].gate.inputs() as u8;
                let free = (0..inputs).find(|&input| board.feeder(Target::Chip(i, input)).is_none());
                match free {
                    Some(input) => End::To(Target::Chip(i, input)),
                    None => {
                        self.problem = Some("THAT GATE HAS NO FREE INPUT");
                        return None;
                    }
                }
            }
            (End::To(_), Spot::Chip(i)) => End::From(Source::Chip(i as u8)),
            _ => return None,
        };
        let (from, to) = match (end, other) {
            (End::From(from), End::To(to)) | (End::To(to), End::From(from)) => (from, to),
            _ => {
                self.problem = Some("A WIRE GOES FROM AN OUTPUT TO AN INPUT");
                return None;
            }
        };
        let mut new = board.clone();
        match new.wire(from, to) {
            Ok(()) => (new != *board).then_some(new),
            Err(problem) => {
                self.problem = Some(problem);
                None
            }
        }
    }

    pub fn draw(&self, board: &Board, hud: &mut Hud, mouse: Vec2) {
        let (scale, corner) = Self::layout(hud);
        let at = |place: Vec2| corner + place * scale;
        let point = Self::point(hud, mouse);
        let pointed = Self::spot(board, point);
        hud.rectangle(Vec2::ZERO, hud.size(), Vec4::new(0.0, 0.0, 0.0, 0.4));
        let border = Vec2::splat(scale);
        hud.rectangle(corner - border, PANEL * scale + border * 2.0, Vec4::new(0.3, 0.33, 0.4, 1.0));
        hud.rectangle(corner, PANEL * scale, Vec4::new(0.025, 0.028, 0.036, 1.0));
        hud.letters(at(Vec2::splat(6.0)), scale, "IN", GRAY);
        hud.letters(at(Vec2::new(CANVAS.x, 6.0)), scale, "LOGIC BOARD", Vec4::ONE);
        for (i, (button, label)) in BUTTONS.into_iter().enumerate() {
            let light = if pointed == Spot::Button(button) { 0.16 } else { 0.07 };
            hud.rectangle(at(Self::button_place(i)), BUTTON * scale, Vec4::new(light, light, light * 1.3, 1.0));
            let start = (BUTTON.x - Hud::text_width(1.0, label)) * 0.5;
            hud.letters(at(Self::button_place(i) + Vec2::new(start, 3.0)), scale, label, Vec4::ONE);
        }

        // The board itself, with rows of holes.
        hud.rectangle(at(CANVAS), CANVAS_SIZE * scale, Vec4::new(0.008, 0.055, 0.028, 1.0));
        for y in (6..HEIGHT).step_by(12) {
            for x in (6..WIDTH).step_by(12) {
                let hole = at(CANVAS + Vec2::new(x as f32, y as f32));
                hud.rectangle(hole, border, Vec4::new(0.02, 0.1, 0.05, 1.0));
            }
        }
        self.draw_sides(board, hud, scale, corner);

        let color = |source: Source| if board.is_source_on(source) { LIVE } else { DEAD };
        for target in board.targets() {
            if let Some(source) = board.feeder(target) {
                let (a, b) = (Self::pin(board, End::From(source)), Self::pin(board, End::To(target)));
                draw_wire(hud, at(a), at(b), scale, Vec4::new(0.0, 0.0, 0.0, 1.0), 3.0);
                draw_wire(hud, at(a), at(b), scale, color(source), 1.6);
            }
        }
        for (i, chip) in board.chips().iter().enumerate() {
            let is_moving = matches!(self.drag, Some(Drag::Move(moving, _)) if moving == i);
            let is_marked = pointed == Spot::Chip(i) && self.drag.is_none();
            let opacity = if is_moving { 0.35 } else { 1.0 };
            draw_chip(hud, at(Self::chip_place(chip)), scale, &chip.label(), chip.is_on, is_marked, opacity);
        }
        for end in Self::ends(board) {
            let source = match end {
                End::From(source) => Some(source),
                End::To(target) => board.feeder(target),
            };
            let is_live = source.is_some_and(|source| board.is_source_on(source));
            let is_marked = pointed == Spot::Pin(end) && !matches!(self.drag, Some(Drag::New(_) | Drag::Move(..)));
            let size = Vec2::splat(if is_marked { 7.0 } else { 5.0 });
            let place = Self::pin(board, end) - size * 0.5;
            hud.rectangle(at(place), size * scale, if is_marked { Vec4::ONE } else { Vec4::new(0.0, 0.0, 0.0, 1.0) });
            let fill = if is_live { LIVE } else { Vec4::new(0.42, 0.26, 0.08, 1.0) };
            hud.rectangle(at(place + 1.0), (size - 2.0) * scale, fill);
        }

        for (i, gate) in Gate::ALL.into_iter().enumerate() {
            let is_marked = pointed == Spot::Palette(gate);
            draw_chip(hud, at(Self::palette_place(i)), scale, gate.name(), false, is_marked, 1.0);
        }
        // Next to the gates in the second row.
        let label = Self::palette_place(Gate::ALL.len()) + Vec2::new(5.0, 6.0);
        hud.letters(at(label), scale, "THESE COMPARE WHAT SENSORS READ", GRAY);
        match self.drag {
            Some(Drag::New(gate)) => {
                draw_chip(hud, mouse - CHIP * 0.5 * scale, scale, gate.name(), false, true, 0.8);
            }
            Some(Drag::Move(i, hold)) => {
                if let Some(chip) = board.chips().get(i) {
                    draw_chip(hud, mouse - hold * scale, scale, &chip.label(), chip.is_on, true, 0.8);
                }
            }
            Some(Drag::Wire(end)) => {
                let pin = at(Self::pin(board, end));
                let (a, b) = if matches!(end, End::From(_)) { (pin, mouse) } else { (mouse, pin) };
                draw_wire(hud, a, b, scale, Vec4::new(0.9, 0.85, 0.7, 1.0), 1.6);
            }
            None => {}
        }
        let (text, color) = match self.problem {
            Some(problem) => (problem.to_string(), Vec4::new(1.0, 0.35, 0.2, 1.0)),
            None => self.explain(board, pointed),
        };
        hud.letters(at(Vec2::new(6.0, HELP_TOP)), scale, &text, color);
    }

    fn draw_sides(&self, board: &Board, hud: &mut Hud, scale: f32, corner: Vec2) {
        let out = "OUT";
        let start = PANEL.x - 6.0 - Hud::text_width(1.0, out);
        // Right under the buttons there's no room for a heading, so it goes below the last side.
        hud.letters(corner + Vec2::new(start, CANVAS.y + CANVAS_SIZE.y - 1.0) * scale, scale, out, GRAY);
        for (row, side) in ORDER.into_iter().enumerate() {
            let (sends, listens) = (board.feeder(Target::Side(side)).is_some(), board.listens(side));
            let top = CANVAS.y + 11.0 + 22.0 * row as f32;
            for (is_left, is_used, is_taken) in [(true, listens, sends), (false, sends, listens)] {
                let name = SIDES[side as usize];
                let width = Hud::text_width(1.0, name);
                let (patch, text) = if is_left { (5.0, 11.0) } else { (PANEL.x - 9.0, PANEL.x - 11.0 - width) };
                // What's in use on the other side of the board isn't free here.
                let fade = match () {
                    _ if is_used => 1.0,
                    _ if is_taken => 0.12,
                    _ => 0.5,
                };
                let mut color = COLORS[side as usize] * fade;
                color.w = 1.0;
                hud.rectangle(corner + Vec2::new(patch, top - 5.0) * scale, Vec2::new(4.0, 10.0) * scale, color);
                let place = corner + Vec2::new(text, top - 2.0) * scale;
                hud.letters(place, scale, name, Vec4::new(fade, fade, fade, 1.0));
                if let Some(reading) = board.reading(side).filter(|_| is_left) {
                    let color = Vec4::new(0.25, 0.85, 1.0, 1.0);
                    hud.letters(place + Vec2::Y * 7.0 * scale, scale, &format!("{:.0}", reading.value), color);
                }
            }
        }
    }

    /// Something about whatever the mouse points at.
    fn explain(&self, board: &Board, pointed: Spot) -> (String, Vec4) {
        let text = match (self.drag, pointed) {
            (Some(Drag::Wire(End::From(_))), _) => "NOW LET GO ON AN INPUT - OR ANYWHERE ON A GATE".to_string(),
            (Some(Drag::Wire(End::To(_))), _) => "NOW LET GO ON AN OUTPUT - OR ANYWHERE ON A GATE".to_string(),
            (Some(Drag::New(_)), _) => "DROP IT ON THE BOARD".to_string(),
            (Some(Drag::Move(..)), _) => "DROP IT OUTSIDE THE BOARD TO REMOVE IT".to_string(),
            (None, Spot::Palette(gate)) => return (gate.explain().to_string(), Vec4::ONE),
            (None, Spot::Chip(i)) => {
                let chip = &board.chips()[i];
                return (chip.explain(), if chip.gate.reads() { Vec4::ONE } else { GRAY });
            }
            (None, Spot::Pin(End::From(Source::Side(side)))) => {
                let name = SIDES[side as usize];
                match board.reading(side) {
                    Some(reading) => format!("THE {name} SIDE HEARS {} - DRAG A WIRE FROM HERE", reading.text()),
                    None => format!("POWER OR A SIGNAL ON THE {name} SIDE - DRAG A WIRE FROM HERE"),
                }
            }
            (None, Spot::Pin(End::To(Target::Side(side)))) => {
                format!("SENDS POWER OUT OF THE {} SIDE - DRAG A WIRE TO HERE", SIDES[side as usize])
            }
            (None, Spot::Pin(_)) => "DRAG TO WIRE IT UP - RIGHT CLICK TAKES WIRES OFF".to_string(),
            (None, Spot::Button(Button::Copy)) => "REMEMBERS THIS DESIGN FOR OTHER BOARDS".to_string(),
            (None, Spot::Button(Button::Paste)) => "REPLACES THIS BOARD WITH THE COPIED DESIGN".to_string(),
            (None, Spot::Button(Button::Clear)) => "TAKES EVERYTHING OFF THIS BOARD".to_string(),
            _ if board.is_empty() => "DRAG A GATE ONTO THE BOARD - THEN DRAG WIRES BETWEEN THE PINS".to_string(),
            _ => "SIDES ARE NAMED ON THE BLOCK - E CLOSES THIS".to_string(),
        };
        (text, GRAY)
    }
}

fn draw_chip(hud: &mut Hud, corner: Vec2, scale: f32, label: &str, is_on: bool, is_marked: bool, opacity: f32) {
    let size = CHIP * scale;
    let border = if is_marked { Vec4::ONE } else { Vec4::new(0.25, 0.27, 0.32, 1.0) };
    hud.rectangle(corner, size, border.with_w(opacity));
    let body = if is_on { Vec4::new(0.3, 0.17, 0.02, 1.0) } else { Vec4::new(0.02, 0.022, 0.03, 1.0) };
    hud.rectangle(corner + scale, size - 2.0 * scale, body.with_w(opacity));
    let start = (CHIP.x - Hud::text_width(1.0, label)) * 0.5;
    let place = Vec2::new(start.floor(), (CHIP.y - LETTER_HEIGHT as f32) * 0.5).floor();
    hud.letters(corner + place * scale, scale, label, Vec4::ONE.with_w(opacity));
}

/// A wire that leaves and arrives sideways.
fn draw_wire(hud: &mut Hud, from: Vec2, to: Vec2, scale: f32, color: Vec4, width: f32) {
    const PIECES: usize = 20;
    let bend = ((to.x - from.x).abs() * 0.5).max(14.0 * scale) * Vec2::X;
    let at = |t: f32| {
        let s = 1.0 - t;
        from * s * s * s + (from + bend) * 3.0 * s * s * t + (to - bend) * 3.0 * s * t * t + to * t * t * t
    };
    for i in 0..PIECES {
        let (a, b) = (at(i as f32 / PIECES as f32), at((i + 1) as f32 / PIECES as f32));
        hud.line(a, b, width * scale, color);
    }
}

#[cfg(test)]
pub mod tests {
    use glam::UVec2;

    use super::*;

    /// Where on the screen something is, for pretending to use the mouse.
    pub struct Hand {
        pub hud: Hud,
        pub board: Board,
        pub shop: Workshop,
        pub kept: Option<Board>,
    }

    impl Hand {
        pub fn new(size: UVec2) -> Self {
            Self {
                hud: Hud::new(size),
                board: Board::default(),
                shop: Workshop::open(IVec3::ZERO),
                kept: None,
            }
        }

        fn at(&self, place: Vec2) -> Vec2 {
            let (scale, corner) = Workshop::layout(&self.hud);
            corner + place * scale
        }

        fn press(&mut self, place: Vec2, is_right: bool) {
            let mouse = self.at(place);
            let new = self.shop.press(&self.board, &self.hud, mouse, is_right, &mut self.kept);
            self.board = new.unwrap_or(self.board.clone());
        }

        fn release(&mut self, place: Vec2) {
            let new = self.shop.release(&self.board, &self.hud, self.at(place));
            self.board = new.unwrap_or(self.board.clone());
        }

        fn drag(&mut self, from: Vec2, to: Vec2) {
            self.press(from, false);
            self.release(to);
        }

        pub fn add(&mut self, gate: Gate, x: f32, y: f32) {
            let i = Gate::ALL.iter().position(|&other| other == gate).unwrap();
            self.drag(Workshop::palette_place(i) + CHIP * 0.5, CANVAS + CHIP * 0.5 + Vec2::new(x, y));
        }

        pub fn wire(&mut self, from: Source, to: Target) {
            let (from, to) = (End::From(from), End::To(to));
            self.drag(Workshop::pin(&self.board, from), Workshop::pin(&self.board, to));
        }
    }

    #[test]
    fn boards_get_wired_with_the_mouse() {
        for size in [UVec2::new(1280, 720), UVec2::new(3840, 2160), UVec2::new(700, 420)] {
            let mut hand = Hand::new(size);
            hand.add(Gate::And, 60.0, 20.0);
            hand.add(Gate::Not, 120.0, 60.0);
            assert_eq!(hand.board.chips().len(), 2);
            hand.wire(Source::Side(0), Target::Chip(0, 0));
            hand.wire(Source::Side(1), Target::Chip(0, 1));
            hand.wire(Source::Chip(0), Target::Chip(1, 0));
            hand.wire(Source::Chip(1), Target::Side(2));
            for (sides, wanted) in [(0b11, 0), (0b01, 1 << 2)] {
                hand.board.step(sides, 0.1);
                hand.board.step(sides, 0.1);
                assert_eq!(hand.board.step(sides, 0.1).0, wanted);
            }

            // Wires can also be pulled backwards, dropped on a gate, or made with two clicks.
            hand.press(Workshop::pin(&hand.board, End::To(Target::Side(2))), true);
            assert_eq!(hand.board.feeder(Target::Side(2)), None);
            let (out, side) = (End::From(Source::Chip(0)), End::To(Target::Side(2)));
            let (out, side) = (Workshop::pin(&hand.board, out), Workshop::pin(&hand.board, side));
            hand.drag(side, out);
            assert_eq!(hand.board.feeder(Target::Side(2)), Some(Source::Chip(0)));
            hand.press(Workshop::pin(&hand.board, End::To(Target::Chip(1, 0))), true);
            hand.drag(out, CANVAS + Vec2::new(120.0, 60.0) + CHIP * 0.5);
            assert_eq!(hand.board.feeder(Target::Chip(1, 0)), Some(Source::Chip(0)));
            let north = Workshop::pin(&hand.board, End::To(Target::Side(5)));
            hand.drag(out, out);
            hand.drag(north, north);
            assert_eq!(hand.board.feeder(Target::Side(5)), Some(Source::Chip(0)));

            // Scrolling changes the number of a gate that reads a sensor, but not of others.
            hand.add(Gate::Rising, 160.0, 100.0);
            let on_chip = |x: f32, y: f32| CANVAS + Vec2::new(x, y) + CHIP * 0.5;
            for (place, label) in [(on_chip(160.0, 100.0), "RISE 13"), (on_chip(60.0, 20.0), "RISE 13")] {
                let new = hand.shop.scroll(&hand.board, &hand.hud, hand.at(place), 10);
                hand.board = new.unwrap_or(hand.board.clone());
                assert_eq!(hand.board.chips()[2].label(), label);
            }
            hand.press(on_chip(160.0, 100.0), true);
            assert_eq!(hand.board.chips().len(), 2);

            // Copying, clearing and pasting, and dragging a gate off.
            for i in 0..2 {
                hand.press(Workshop::button_place(i * 2) + 4.0, false);
            }
            assert!(hand.board.is_empty());
            hand.press(Workshop::button_place(1) + 4.0, false);
            assert_eq!(hand.board.chips().len(), 2);
            hand.drag(CANVAS + Vec2::new(60.0, 20.0) + CHIP * 0.5, Vec2::new(100.0, HELP_TOP));
            assert_eq!(hand.board.chips().len(), 1);
            let mut hud = Hud::new(size);
            hand.shop.draw(&hand.board, &mut hud, Vec2::ZERO);
            assert!(!hud.vertices.is_empty());
        }
    }
}
