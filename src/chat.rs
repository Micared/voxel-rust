//! The chat in the bottom left corner: what has been said, and the line being typed.

use std::collections::VecDeque;

use glam::{Vec2, Vec4};
use winit::keyboard::KeyCode;

use crate::{commands, hotbar::Hotbar, hud::{AMBER, Hud, INK}};

/// Longest line that anyone can type, in letters.
pub const MAX_LETTERS: usize = 160;
/// Lines that are remembered, and rows on the screen while nobody types and while someone does.
const MOST_LINES: usize = 200;
const ROWS: usize = 7;
const ROWS_OPEN: usize = 14;
/// Seconds that a new line stays up, and how long it takes to fade.
const STAYS: f32 = 12.0;
const FADE: f32 = 1.0;
/// Sizes in units of a letter's pixels.
const ROW_HEIGHT: f32 = 8.0;
const LETTER_PITCH: f32 = 4.0;
const MARGIN: f32 = 5.0;
/// How far above the hotbar the lowest row is, which leaves room for the bars in survival.
const ABOVE_BAR: f32 = 44.0;
/// Share of the window's width that it takes up.
const SHARE: f32 = 0.45;

const TALK: Vec4 = INK;
const REPLY: Vec4 = Vec4::new(0.55, 0.85, 1.0, 1.0);
const PROBLEM: Vec4 = Vec4::new(1.0, 0.5, 0.35, 1.0);
const HINT: Vec4 = Vec4::new(0.58, 0.54, 0.46, 1.0);

struct Line {
    text: String,
    color: Vec4,
    /// Seconds since it came.
    age: f32,
}

/// The line being typed. It only has plain letters, so every letter is one byte.
struct Entry {
    text: String,
    cursor: usize,
    /// Which of the lines sent before is shown. One past the end is a new one.
    recalled: usize,
    /// What Tab goes through, and where it is.
    picks: Option<(Vec<String>, usize)>,
}

#[derive(Default)]
pub struct Chat {
    lines: VecDeque<Line>,
    entry: Option<Entry>,
    sent: Vec<String>,
    /// Rows scrolled back.
    scrolled: usize,
}

/// Leaves out everything that can't be shown.
pub fn tidy(text: &str) -> String {
    let letters = text.chars().filter(|letter| (' '..='~').contains(letter));
    letters.take(MAX_LETTERS).collect::<String>().trim().to_string()
}

/// Splits a text into rows, between words if possible.
fn wrap(text: &str, most: usize) -> Vec<String> {
    let mut rows = vec![String::new()];
    for word in text.split(' ') {
        let row = rows.last_mut().expect("there's always a row");
        if !row.is_empty() && row.len() + 1 + word.len() <= most {
            row.push(' ');
            row.push_str(word);
            continue;
        }
        if !row.is_empty() {
            rows.push(String::new());
        }
        let letters: Vec<char> = word.chars().collect();
        for (i, part) in letters.chunks(most).enumerate() {
            if i > 0 {
                rows.push(String::new());
            }
            rows.last_mut().expect("there's always a row").extend(part);
        }
    }
    rows
}

/// Writes one row on a dark bar as wide as the whole chat, and gives where it begins.
fn draw_row(hud: &mut Hud, y: f32, width: f32, text: &str, color: Vec4, dark: f32) -> Vec2 {
    let scale = hud.scale();
    let corner = Vec2::new(MARGIN * scale, y).round();
    let edge = Vec2::new(2.0, 1.5) * scale;
    let size = Vec2::new(width + edge.x * 2.0, ROW_HEIGHT * scale);
    hud.rectangle(corner - edge, size, Vec4::new(0.008, 0.008, 0.009, dark * color.w));
    hud.letters(corner, scale, text, color);
    corner
}

impl Chat {
    fn add(&mut self, text: String, color: Vec4) {
        self.lines.push_back(Line { text, color, age: 0.0 });
        if self.lines.len() > MOST_LINES {
            self.lines.pop_front();
        }
    }

    /// Someone said something.
    pub fn hear(&mut self, name: &str, text: &str) {
        self.add(format!("{name}: {text}"), TALK);
    }

    /// The answer to a command.
    pub fn reply(&mut self, text: &str) {
        self.add(text.to_string(), REPLY);
    }

    pub fn complain(&mut self, text: &str) {
        self.add(text.to_string(), PROBLEM);
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.scrolled = 0;
    }

    #[cfg(test)]
    pub fn last(&self) -> &str {
        self.lines.back().map_or("", |line| &line.text)
    }

    pub fn is_open(&self) -> bool {
        self.entry.is_some()
    }

    /// Starts a new line, with something already in it.
    pub fn open(&mut self, text: &str) {
        self.scrolled = 0;
        self.entry = Some(Entry {
            text: text.to_string(),
            cursor: text.len(),
            recalled: self.sent.len(),
            picks: None,
        });
    }

    pub fn close(&mut self) {
        self.entry = None;
        self.scrolled = 0;
    }

    /// Goes back through what has been said.
    pub fn scroll(&mut self, notches: f32) {
        let most = self.lines.len().saturating_sub(1);
        self.scrolled = if notches > 0.0 {
            (self.scrolled + 1).min(most)
        } else {
            self.scrolled.saturating_sub(1)
        };
    }

    pub fn update(&mut self, dt: f32) {
        for line in &mut self.lines {
            line.age += dt;
        }
    }

    /// Takes a key, and gives the line once it's finished. `players` are names to pick from.
    pub fn key(&mut self, key: KeyCode, text: Option<&str>, players: &[String]) -> Option<String> {
        let entry = self.entry.as_mut()?;
        if key != KeyCode::Tab {
            entry.picks = None;
        }
        match key {
            KeyCode::Escape => self.close(),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let line = tidy(&entry.text);
                self.close();
                if line.is_empty() || line == "/" {
                    return None;
                }
                if self.sent.last() != Some(&line) {
                    self.sent.push(line.clone());
                }
                return Some(line);
            }
            KeyCode::Tab => {
                let (picks, i) = match entry.picks.take() {
                    Some((picks, i)) => (picks, i + 1),
                    None => (commands::complete(&entry.text, players), 0),
                };
                if !picks.is_empty() {
                    let i = i % picks.len();
                    entry.text = picks[i].chars().take(MAX_LETTERS).collect();
                    entry.cursor = entry.text.len();
                    entry.picks = Some((picks, i));
                }
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                let next = if key == KeyCode::ArrowUp {
                    entry.recalled.saturating_sub(1)
                } else {
                    (entry.recalled + 1).min(self.sent.len())
                };
                if next != entry.recalled {
                    entry.recalled = next;
                    entry.text = self.sent.get(next).cloned().unwrap_or_default();
                    entry.cursor = entry.text.len();
                }
            }
            KeyCode::ArrowLeft => entry.cursor = entry.cursor.saturating_sub(1),
            KeyCode::ArrowRight => entry.cursor = (entry.cursor + 1).min(entry.text.len()),
            KeyCode::Home => entry.cursor = 0,
            KeyCode::End => entry.cursor = entry.text.len(),
            KeyCode::Backspace => {
                if entry.cursor > 0 {
                    entry.cursor -= 1;
                    entry.text.remove(entry.cursor);
                }
            }
            KeyCode::Delete => {
                if entry.cursor < entry.text.len() {
                    entry.text.remove(entry.cursor);
                }
            }
            _ => {
                let letters = text.unwrap_or_default().chars();
                for letter in letters.filter(|letter| (' '..='~').contains(letter)) {
                    if entry.text.len() < MAX_LETTERS {
                        entry.text.insert(entry.cursor, letter);
                        entry.cursor += 1;
                    }
                }
            }
        }
        None
    }

    pub fn draw(&self, hud: &mut Hud, players: &[String]) {
        let (_, bar) = Hotbar::layout(hud);
        let scale = hud.scale();
        let pitch = LETTER_PITCH * scale;
        let most = ((hud.size().x * SHARE / pitch) as usize).max(20);
        let width = most as f32 * pitch;
        let mut y = bar.y - ABOVE_BAR * scale;


        if let Some(entry) = &self.entry {
            // Long lines move along with the cursor.
            let hidden = (entry.cursor + 1).saturating_sub(most);
            let end = entry.text.len().min(hidden + most);
            let corner = draw_row(hud, y, width, &entry.text[hidden..end], TALK, 0.8);
            let hint = commands::hint(&entry.text, players);
            y -= ROW_HEIGHT * scale;
            draw_row(hud, y, width, &hint.chars().take(most).collect::<String>(), HINT, 0.65);
            y -= ROW_HEIGHT * scale;
            let before = Hud::text_width(scale, &entry.text[hidden..entry.cursor]);
            hud.rectangle(corner + Vec2::new(before, -scale), Vec2::new(0.7 * scale, 7.0 * scale), AMBER);
            // A warm edge along the line that's being typed.
            let left = corner - Vec2::new(2.0, 1.5) * scale;
            hud.rectangle(left, Vec2::new(0.8, ROW_HEIGHT) * scale, AMBER);
        }

        let rows = if self.is_open() { ROWS_OPEN } else { ROWS };
        let shown = self.lines.iter().rev().skip(self.scrolled);
        let shown = shown.take_while(|line| self.is_open() || line.age < STAYS).flat_map(|line| {
            let opacity = if self.is_open() { 1.0 } else { ((STAYS - line.age) / FADE).min(1.0) };
            let color = line.color.with_w(opacity);
            wrap(&line.text, most).into_iter().rev().map(move |text| (text, color))
        });
        for (text, color) in shown.take(rows) {
            draw_row(hud, y, width, &text, color, 0.5);
            y -= ROW_HEIGHT * scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_in(chat: &mut Chat, text: &str) {
        for letter in text.chars() {
            assert_eq!(chat.key(KeyCode::KeyA, Some(&letter.to_string()), &[]), None);
        }
    }

    #[test]
    fn lines_can_be_typed_changed_and_brought_back() {
        let mut chat = Chat::default();
        assert_eq!(chat.key(KeyCode::KeyA, Some("a"), &[]), None);
        chat.open("/");
        type_in(&mut chat, "tme\u{8}\u{e9}");
        for _ in 0..2 {
            chat.key(KeyCode::ArrowLeft, None, &[]);
        }
        type_in(&mut chat, "ix");
        chat.key(KeyCode::Backspace, Some("\u{8}"), &[]);
        chat.key(KeyCode::End, None, &[]);
        type_in(&mut chat, " night");
        assert_eq!(chat.key(KeyCode::Enter, Some("\r"), &[]).as_deref(), Some("/time night"));
        assert!(!chat.is_open());

        chat.open("");
        chat.key(KeyCode::ArrowUp, None, &[]);
        assert_eq!(chat.key(KeyCode::Enter, None, &[]).as_deref(), Some("/time night"));
        // A slash and nothing else is no command.
        chat.open("/");
        assert_eq!(chat.key(KeyCode::Enter, None, &[]), None);
        // Tab goes round everything that fits.
        chat.open("/weather s");
        let mut seen = Vec::new();
        for _ in 0..4 {
            chat.key(KeyCode::Tab, Some("\t"), &[]);
            seen.push(chat.entry.as_ref().unwrap().text.clone());
        }
        assert_eq!(seen[..3], ["/weather storm", "/weather snow", "/weather sandstorm"]);
        assert_eq!(seen[3], seen[0]);
        chat.key(KeyCode::Escape, None, &[]);
        assert!(!chat.is_open());
        // Nothing is ever too long.
        chat.open("");
        type_in(&mut chat, &"w".repeat(400));
        assert_eq!(chat.key(KeyCode::Enter, None, &[]).unwrap().len(), MAX_LETTERS);
    }

    #[test]
    fn long_lines_are_split_and_everything_fits_on_the_screen() {
        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij k", 4), ["abcd", "efgh", "ij k"]);
        for size in [glam::UVec2::new(1280, 720), glam::UVec2::new(3840, 2160), glam::UVec2::new(400, 300)] {
            let mut hud = Hud::new(size);
            let mut chat = Chat::default();
            for _ in 0..300 {
                chat.hear("Sam", &"something long ".repeat(9));
            }
            assert_eq!(chat.lines.len(), MOST_LINES);
            chat.open("/give iron");
            chat.scroll(1.0);
            chat.draw(&mut hud, &[]);
            assert!(!hud.vertices.is_empty());
        }
    }
}
