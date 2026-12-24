//! The first screen, where the player picks a world or makes a new one.

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use glam::Vec2;
use winit::keyboard::KeyCode;

use crate::{
    hud::{AMBER, FAINT, Hud, INK, LETTER_HEIGHT, Look, WARNING},
    mods, net, party,
    save::{self, SavedWorld},
};

/// Sizes in units of a letter's pixels.
const WIDTH: f32 = 200.0;
const MARGIN: f32 = 8.0;
const TITLE_HEIGHT: f32 = 24.0;
const ROW_HEIGHT: f32 = 15.0;
const ROW_PITCH: f32 = ROW_HEIGHT + 2.0;
/// Worlds on the screen at once. The rest can be scrolled to.
const ROWS: usize = 6;
/// Letters of a long name that fit next to the time.
const SHOWN_LETTERS: usize = 32;


/// What the player decided on, with the file it's about.
#[derive(Debug, PartialEq)]
pub enum Choice {
    Open(PathBuf),
    /// With whether it's for survival.
    Create(PathBuf, bool),
    /// Show the folder with the mods.
    Mods,
    /// Play in someone else's world.
    Join { code: String, name: String },
    /// Stop waiting for that.
    GiveUp,
}

/// What the player types to join someone.
struct JoinForm {
    name: String,
    code: String,
    /// Whether the code is being typed, and not the name.
    is_on_code: bool,
    /// Whether the host has been called and hasn't answered yet.
    is_waiting: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Button {
    World(usize),
    New,
    Mods,
    /// Switches between survival and creative.
    Mode,
    Create,
    Cancel,
    /// Opens the form for joining someone.
    Friends,
    NameField,
    CodeField,
    Join,
    Back,
}

pub struct Menu {
    /// Nothing if there's nowhere to keep worlds.
    folder: Option<PathBuf>,
    worlds: Vec<SavedWorld>,
    /// How many worlds are above the top of the list.
    scrolled: usize,
    /// The name being typed, while making a new world.
    naming: Option<String>,
    /// Whether the new world is only for building.
    is_creative: bool,
    joining: Option<JoinForm>,
    message: Option<String>,
}

impl Menu {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            worlds: folder.as_deref().map(save::list).unwrap_or_default(),
            message: folder.is_none().then(|| "NOWHERE TO KEEP WORLDS".to_string()),
            folder,
            scrolled: 0,
            naming: None,
            is_creative: false,
            joining: None,
        }
    }

    /// Looks at the files again and explains what went wrong.
    pub fn complain(&mut self, message: &'static str) {
        *self = Self::new(self.folder.take());
        self.message = Some(message.to_string());
    }

    /// Explains why joining didn't work, and lets the player try again.
    pub fn stop_waiting(&mut self, problem: String) {
        if let Some(form) = &mut self.joining {
            form.is_waiting = false;
        }
        self.message = Some(problem);
    }

    /// Takes a pressed key while joining someone.
    fn type_in_form(&mut self, key: KeyCode, text: Option<&str>) -> Option<Choice> {
        let form = self.joining.as_mut()?;
        match key {
            KeyCode::Escape => return self.press(Button::Back),
            _ if form.is_waiting => return None,
            KeyCode::Enter | KeyCode::NumpadEnter if form.is_on_code => {
                return self.press(Button::Join);
            }
            KeyCode::Tab | KeyCode::Enter | KeyCode::NumpadEnter => {
                form.is_on_code = !form.is_on_code;
            }
            KeyCode::Backspace if form.is_on_code => drop(form.code.pop()),
            KeyCode::Backspace => drop(form.name.pop()),
            _ => {
                let letters = text.unwrap_or_default().chars();
                for letter in letters.filter(|&letter| save::is_allowed(letter)) {
                    if !form.is_on_code && form.name.len() < party::MAX_NAME {
                        form.name.push(letter);
                    } else if form.is_on_code
                        && letter.is_ascii_alphanumeric()
                        && form.code.len() < net::CODE_LENGTH
                    {
                        form.code.push(letter.to_ascii_uppercase());
                    }
                }
            }
        }
        self.message = None;
        None
    }

    fn join(&mut self) -> Result<Choice, &'static str> {
        let form = self.joining.as_mut().ok_or("THAT DIDN'T WORK")?;
        let name = party::tidy_name(&form.name);
        if name.is_empty() {
            form.is_on_code = false;
            return Err("TYPE YOUR NAME FIRST");
        }
        form.is_on_code = true;
        let code = match net::tidy_code(&form.code) {
            Some(code) => code,
            None if form.code.len() < net::CODE_LENGTH => return Err("A CODE HAS 12 LETTERS AND DIGITS"),
            None => return Err("THAT CODE ISN'T RIGHT - CHECK EVERY LETTER"),
        };
        form.is_waiting = true;
        Ok(Choice::Join { code, name })
    }

    pub fn scroll(&mut self, notches: f32) {
        let last = self.worlds.len().saturating_sub(ROWS);
        self.scrolled = self
            .scrolled
            .saturating_add_signed(-notches.signum() as isize * (notches != 0.0) as isize)
            .min(last);
    }

    /// Takes a pressed key, along with any text it types.
    pub fn key(&mut self, key: KeyCode, text: Option<&str>) -> Option<Choice> {
        if self.joining.is_some() {
            return self.type_in_form(key, text);
        }
        let name = self.naming.as_mut()?;
        match key {
            KeyCode::Escape => self.press(Button::Cancel),
            KeyCode::Enter | KeyCode::NumpadEnter => self.press(Button::Create),
            KeyCode::Backspace => {
                name.pop();
                self.message = None;
                None
            }
            _ => {
                let letters = text.unwrap_or_default().chars();
                for letter in letters.filter(|&letter| save::is_allowed(letter)) {
                    if name.len() < save::MAX_NAME {
                        name.push(letter);
                    }
                }
                self.message = None;
                None
            }
        }
    }

    pub fn click(&mut self, hud: &Hud, mouse: Vec2) -> Option<Choice> {
        let button = self.button_at(hud, mouse)?;
        self.press(button)
    }

    fn press(&mut self, button: Button) -> Option<Choice> {
        self.message = None;
        match button {
            Button::World(i) => return Some(Choice::Open(self.worlds.get(i)?.file.clone())),
            Button::New => match &self.folder {
                Some(folder) => self.naming = Some(unused_name(folder)),
                None => self.message = Some("NOWHERE TO KEEP WORLDS".to_string()),
            },
            Button::Mods => return Some(Choice::Mods),
            Button::Friends => {
                let name = party::saved_name().unwrap_or_default();
                self.joining = Some(JoinForm {
                    is_on_code: !name.is_empty(),
                    name,
                    code: String::new(),
                    is_waiting: false,
                });
            }
            Button::NameField | Button::CodeField => {
                if let Some(form) = &mut self.joining {
                    form.is_on_code = button == Button::CodeField;
                }
            }
            Button::Join => match self.join() {
                Ok(choice) => return Some(choice),
                Err(problem) => self.message = Some(problem.to_string()),
            },
            Button::Back => {
                let form = self.joining.take();
                return form.filter(|form| form.is_waiting).map(|_| Choice::GiveUp);
            }
            Button::Cancel => self.naming = None,
            Button::Mode => self.is_creative = !self.is_creative,
            Button::Create => {
                match save::new_file(self.folder.as_deref()?, self.naming.as_deref()?) {
                    Ok(file) => return Some(Choice::Create(file, !self.is_creative)),
                    Err(problem) => self.message = Some(problem.to_string()),
                }
            }
        }
        None
    }

    /// The size of a letter's pixels, and the corner and size of the panel.
    fn layout(hud: &Hud) -> (f32, Vec2, Vec2) {
        let height = MARGIN * 2.0 + TITLE_HEIGHT + ROW_PITCH * (ROWS + 1) as f32 + 14.0;
        let size = Vec2::new(WIDTH, height);
        let fitting = (hud.size() * 0.95 / size).min_element().floor();
        let scale = (hud.scale() + 1.0).min(fitting).max(1.0);
        let size = size * scale;
        (scale, ((hud.size() - size) * 0.5).floor(), size)
    }

    /// Every button on the screen, with its corner and size.
    fn buttons(&self, hud: &Hud) -> Vec<(Button, Vec2, Vec2)> {
        let (scale, corner, _) = Self::layout(hud);
        let inner = WIDTH - MARGIN * 2.0;
        let place = |x: f32, row: usize, width: f32| {
            let offset = Vec2::new(MARGIN + x, MARGIN + TITLE_HEIGHT + row as f32 * ROW_PITCH);
            (corner + offset * scale, Vec2::new(width, ROW_HEIGHT) * scale)
        };
        let mut buttons = Vec::new();
        let half = (inner - 2.0) / 2.0;
        if let Some(form) = &self.joining {
            if form.is_waiting {
                let (corner, size) = place(0.0, ROWS, inner);
                return vec![(Button::Back, corner, size)];
            }
            for (button, row) in [(Button::NameField, 1), (Button::CodeField, 3)] {
                let (corner, size) = place(0.0, row, inner);
                buttons.push((button, corner, size));
            }
            for (button, x) in [(Button::Join, 0.0), (Button::Back, half + 2.0)] {
                let (corner, size) = place(x, ROWS, half);
                buttons.push((button, corner, size));
            }
            return buttons;
        }
        if self.naming.is_some() {
            let (corner, size) = place(0.0, 3, inner);
            buttons.push((Button::Mode, corner, size));
            for (button, x) in [(Button::Create, 0.0), (Button::Cancel, half + 2.0)] {
                let (corner, size) = place(x, ROWS, half);
                buttons.push((button, corner, size));
            }
            return buttons;
        }
        for (row, i) in (self.scrolled..self.worlds.len()).take(ROWS).enumerate() {
            let (corner, size) = place(0.0, row, inner);
            buttons.push((Button::World(i), corner, size));
        }
        let third = (inner - 4.0) / 3.0;
        for (i, button) in [Button::New, Button::Friends, Button::Mods].into_iter().enumerate() {
            let (corner, size) = place(i as f32 * (third + 2.0), ROWS, third);
            buttons.push((button, corner, size));
        }
        buttons
    }

    fn button_at(&self, hud: &Hud, mouse: Vec2) -> Option<Button> {
        let is_inside = |corner: Vec2, size: Vec2| {
            mouse.cmpge(corner).all() && mouse.cmplt(corner + size).all()
        };
        self.buttons(hud)
            .into_iter()
            .find(|&(_, corner, size)| is_inside(corner, size))
            .map(|(button, ..)| button)
    }

    pub fn draw(&self, hud: &mut Hud, mouse: Vec2) {
        let (scale, corner, size) = Self::layout(hud);
        hud.dim(0.5);
        hud.panel(corner, size, scale);

        let line = |x: f32, y: f32| corner + Vec2::new(x, y) * scale;
        hud.letters(line(MARGIN, MARGIN), scale * 2.0, "VOXEL ENGINE", INK);
        let heading = match (&self.naming, &self.joining) {
            (Some(_), _) => "NEW WORLD",
            (_, Some(_)) => "JOIN A FRIEND",
            _ => "YOUR WORLDS",
        };
        let start = WIDTH - MARGIN - Hud::text_width(1.0, heading);
        hud.letters(line(start, MARGIN + 5.0), scale, heading, FAINT);
        let wide = Vec2::new((WIDTH - MARGIN * 2.0) * scale, (scale * 0.4).max(1.0));
        hud.rectangle(line(MARGIN, MARGIN + 16.0), wide, FAINT.with_w(0.35));
        hud.rectangle(line(MARGIN, MARGIN + 16.0), wide * Vec2::new(0.16, 1.0), AMBER);

        let middle = MARGIN + TITLE_HEIGHT;
        if let Some(form) = &self.joining {
            if form.is_waiting {
                hud.letters(line(MARGIN, middle + 8.0), scale, "LOOKING FOR YOUR FRIEND...", INK);
            } else {
                let above = |row: f32| line(MARGIN, middle + row * ROW_PITCH + 9.0);
                hud.letters(above(0.0), scale, "YOUR NAME:", FAINT);
                hud.letters(above(2.0), scale, "THE CODE FROM YOUR FRIEND:", FAINT);
            }
        } else if let Some(name) = &self.naming {
            hud.letters(line(MARGIN, middle + 8.0), scale, "TYPE A NAME:", FAINT);
            let field = Vec2::new(WIDTH - MARGIN * 2.0, ROW_HEIGHT) * scale;
            hud.button(line(MARGIN, middle + 20.0), field, scale, Look::Field, true);
            hud.letters(line(MARGIN + 5.0, middle + 25.0), scale, name, INK);
            let end = MARGIN + 5.5 + Hud::text_width(1.0, name);
            let caret = Vec2::new(0.7, LETTER_HEIGHT as f32 + 2.0) * scale;
            hud.rectangle(line(end, middle + 24.0), caret, AMBER);
        } else if self.worlds.is_empty() {
            hud.letters(line(MARGIN, middle + 8.0), scale, "NO WORLDS YET", FAINT);
        }

        if self.naming.is_some() {
            let about = if self.is_creative {
                "ENDLESS BLOCKS - FLYING - NOTHING HURTS"
            } else {
                "HEALTH - HUNGER - TOOLS - MONSTERS AT NIGHT"
            };
            hud.letters(line(MARGIN, middle + 4.0 * ROW_PITCH + 5.0), scale, about, FAINT);
        }
        let pointed = self.button_at(hud, mouse);
        let now = SystemTime::now();
        for (button, corner, size) in self.buttons(hud) {
            let is_typed_in = matches!((button, &self.joining), (Button::NameField, Some(form)) if !form.is_on_code)
                || matches!((button, &self.joining), (Button::CodeField, Some(form)) if form.is_on_code);
            let look = match button {
                Button::World(_) => Look::Row,
                Button::NameField | Button::CodeField => Look::Field,
                Button::New | Button::Create | Button::Join => Look::Main,
                _ => Look::Button,
            };
            hud.button(corner, size, scale, look, pointed == Some(button) || is_typed_in);
            let left = corner + Vec2::splat(5.0) * scale;
            let label = match button {
                Button::World(i) => {
                    let world = &self.worlds[i];
                    let name: String = world.name.chars().take(SHOWN_LETTERS).collect();
                    hud.letters(left, scale, &name, INK);
                    let age = world.saved.map(|time| age(time, now)).unwrap_or_default();
                    let start = size.x - 5.0 * scale - Hud::text_width(scale, &age);
                    hud.letters(corner + Vec2::new(start, 5.0 * scale), scale, &age, FAINT);
                    continue;
                }
                Button::NameField | Button::CodeField => {
                    let Some(form) = &self.joining else {
                        continue;
                    };
                    let is_code = button == Button::CodeField;
                    let typed = if is_code { net::spaced_code(&form.code) } else { form.name.clone() };
                    hud.letters(left, scale, &typed, INK);
                    if form.is_on_code == is_code {
                        let end = Vec2::new(Hud::text_width(1.0, &typed) + 0.5, -1.0);
                        let caret = Vec2::new(0.7, LETTER_HEIGHT as f32 + 2.0) * scale;
                        hud.rectangle(left + end * scale, caret, AMBER);
                    }
                    continue;
                }
                Button::Friends => "JOIN A FRIEND",
                Button::Join => "JOIN",
                Button::Back => "BACK",
                Button::New => "NEW WORLD",
                Button::Mods => "MODS",
                Button::Mode if self.is_creative => "MODE: CREATIVE",
                Button::Mode => "MODE: SURVIVAL",
                Button::Create => "CREATE",
                Button::Cancel => "CANCEL",
            };
            let start = ((size.x - Hud::text_width(scale, label)) / 2.0).round();
            hud.letters(corner + Vec2::new(start, 5.0 * scale), scale, label, INK);
        }

        let hidden = self.worlds.len().saturating_sub(self.scrolled + ROWS);
        let (note, color) = match (&self.message, &self.naming) {
            (Some(message), _) => (message.clone(), WARNING),
            (None, None) if self.joining.is_some() => {
                ("THEY GET A CODE BY PRESSING H IN THEIR WORLD".to_string(), FAINT)
            }
            (None, Some(_)) => ("ENTER TO CREATE - ESC TO CANCEL".to_string(), FAINT),
            (None, None) if hidden > 0 => (format!("SCROLL FOR {hidden} MORE"), FAINT),
            (None, None) => match mods::note() {
                Some(note) => (format!("CLICK A WORLD - {note}"), FAINT),
                None => ("CLICK A WORLD TO PLAY".to_string(), FAINT),
            },
        };
        let below = middle + ROW_PITCH * (ROWS + 1) as f32 + 5.0;
        hud.letters(line(MARGIN, below), scale, &note, color);
    }
}

/// The first of "World 1", "World 2" and so on that isn't taken.
fn unused_name(folder: &Path) -> String {
    (1..1000)
        .map(|i| format!("World {i}"))
        .find(|name| save::new_file(folder, name).is_ok())
        .unwrap_or_default()
}

fn age(time: SystemTime, now: SystemTime) -> String {
    let minutes = now.duration_since(time).map_or(0, |age| age.as_secs() / 60);
    let (count, unit) = match minutes {
        0 => return "JUST NOW".to_string(),
        1..60 => (minutes, "MIN"),
        60..1440 => (minutes / 60, "HOUR"),
        _ => (minutes / 1440, "DAY"),
    };
    let plural = if count == 1 || unit == "MIN" { "" } else { "S" };
    format!("{count} {unit}{plural} AGO")
}

#[cfg(test)]
impl Menu {
    /// A menu with made-up worlds.
    pub fn example(names: &[&str]) -> Self {
        let world = |name: &&str| SavedWorld {
            name: name.to_string(),
            file: PathBuf::from(format!("{name}.sav")),
            saved: Some(SystemTime::now() - std::time::Duration::from_secs(9000)),
        };
        Self {
            worlds: names.iter().map(world).collect(),
            ..Self::new(Some(std::env::temp_dir().join("voxel-rust-no-such-folder")))
        }
    }

    pub fn start_naming(&mut self) {
        self.press(Button::New);
    }

    pub fn start_joining(&mut self) {
        self.naming = None;
        self.press(Button::Friends);
        let form = self.joining.as_mut().unwrap();
        (form.name, form.code, form.is_on_code) = ("Sam".into(), "ACDEFHJK2".into(), true);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use glam::UVec2;

    use super::*;

    #[test]
    fn worlds_can_be_picked_scrolled_and_named() {
        let mut menu = Menu::example(&["a", "b", "c", "d", "e", "f", "g", "h"]);
        for size in [UVec2::new(1280, 720), UVec2::new(3840, 2160), UVec2::new(420, 340)] {
            let hud = Hud::new(size);
            for (button, corner, size) in menu.buttons(&hud) {
                assert!(corner.min_element() >= 0.0 && (corner + size).cmple(hud.size()).all());
                assert_eq!(menu.button_at(&hud, corner + size * 0.5), Some(button));
            }
        }
        let hud = Hud::new(UVec2::new(1280, 720));
        let (_, corner, size) = menu.buttons(&hud)[0];
        let first = corner + size * 0.5;
        assert_eq!(menu.click(&hud, first), Some(Choice::Open("a.sav".into())));
        for _ in 0..5 {
            menu.scroll(-1.0);
        }
        assert_eq!(menu.click(&hud, first), Some(Choice::Open("c.sav".into())));
        for _ in 0..5 {
            menu.scroll(1.0);
        }
        assert_eq!(menu.click(&hud, first), Some(Choice::Open("a.sav".into())));
        assert_eq!(menu.click(&hud, Vec2::ZERO), None);

        menu.start_naming();
        assert_eq!(menu.naming.as_deref(), Some("World 1"));
        for _ in 0..7 {
            assert_eq!(menu.key(KeyCode::Backspace, Some("\u{8}")), None);
        }
        // Nothing isn't a name.
        assert_eq!(menu.key(KeyCode::Enter, Some("\r")), None);
        assert!(menu.message.is_some());
        for letter in ["H", "i", "/", ".", " ", "2"] {
            menu.key(KeyCode::KeyA, Some(letter));
        }
        let choice = menu.key(KeyCode::Enter, Some("\r"));
        let Some(Choice::Create(file, true)) = choice else {
            panic!("got {choice:?}");
        };
        assert_eq!(file.file_name().unwrap(), "Hi 2.sav");
        menu.key(KeyCode::Escape, None);
        assert!(menu.naming.is_none());
    }

    #[test]
    fn friends_can_be_joined_with_a_code() {
        let mut menu = Menu::example(&["a"]);
        menu.start_joining();
        for size in [UVec2::new(1280, 720), UVec2::new(420, 340)] {
            let hud = Hud::new(size);
            for (button, corner, size) in menu.buttons(&hud) {
                assert!(corner.min_element() >= 0.0 && (corner + size).cmple(hud.size()).all());
                assert_eq!(menu.button_at(&hud, corner + size * 0.5), Some(button));
            }
        }
        // Three letters are missing, and dashes don't count.
        assert_eq!(menu.key(KeyCode::Enter, Some("\r")), None);
        assert!(menu.message.is_some());
        for letter in ["-", "3", "4", "x", "y"] {
            menu.key(KeyCode::KeyA, Some(letter));
        }
        let expected = Choice::Join {
            code: "ACDEFHJK234X".to_string(),
            name: "Sam".to_string(),
        };
        assert_eq!(menu.key(KeyCode::Enter, Some("\r")), Some(expected));
        assert_eq!(menu.key(KeyCode::Escape, None), Some(Choice::GiveUp));
        assert!(menu.joining.is_none());

        menu.start_joining();
        menu.key(KeyCode::Tab, Some("\t"));
        for _ in 0..3 {
            menu.key(KeyCode::Backspace, None);
        }
        assert_eq!(menu.press(Button::Join), None);
        assert_eq!(menu.message.as_deref(), Some("TYPE YOUR NAME FIRST"));
        assert_eq!(menu.key(KeyCode::Escape, None), None);
    }

    #[test]
    fn tells_how_long_ago_a_world_was_saved() {
        let ago = |seconds| {
            let now = SystemTime::now();
            age(now - Duration::from_secs(seconds), now)
        };
        assert_eq!(ago(5), "JUST NOW");
        assert_eq!(ago(120), "2 MIN AGO");
        assert_eq!(ago(3700), "1 HOUR AGO");
        assert_eq!(ago(200_000), "2 DAYS AGO");
    }
}
