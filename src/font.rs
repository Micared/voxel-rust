//! Smooth letters for everything on the screen. They come from a font that's part of Windows,
//! which gets turned into one picture when the game starts. Every point in it says how far away
//! the edge of the letter is, so one picture is sharp at any size. If there's no such font, the
//! screens fall back to the blocky letters in hud.rs.

use std::sync::OnceLock;

use glam::Vec2;
use rayon::prelude::*;

/// The letters in the picture, from the space to the tilde.
const FIRST: u8 = b' ';
const COUNT: usize = 95;
/// Size of the picture. Every letter has a cell of its own.
const COLUMNS: usize = 16;
const CELL: (usize, usize) = (56, 64);
pub const WIDTH: usize = COLUMNS * CELL.0;
pub const HEIGHT: usize = COUNT.div_ceil(COLUMNS) * CELL.1;
/// Height of the font in the picture, and where in a cell letters start and stand.
const SIZE: f32 = 44.0;
const LEFT: usize = 7;
const BASE: usize = 46;
/// How many times larger letters are while their edges get measured.
const FINER: usize = 4;
/// Distance from an edge where the picture stops telling how far it is, in its own pixels.
pub const REACH: f32 = 6.0;
/// How wide letters are on average, and how high capitals are, in the units of the screens.
const USUAL_ADVANCE: f32 = 3.62;
const CAPITALS: f32 = 5.0;
/// Fonts that suit it, best first.
const FILES: [&str; 4] = ["bahnschrift.ttf", "segoeui.ttf", "tahoma.ttf", "arial.ttf"];

pub struct Font {
    /// Distances to the edge: 128 is right on it, and more is inside.
    pub pixels: Vec<u8>,
    /// How far each letter moves the next one along, in units of the screens.
    advances: [f32; COUNT],
    /// Size of one pixel of the picture, in units of the screens.
    pixel: Vec2,
}

/// The font, or nothing if there isn't any that can be used.
pub fn get() -> Option<&'static Font> {
    static FONT: OnceLock<Option<Font>> = OnceLock::new();
    FONT.get_or_init(|| {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        let folder = std::path::Path::new(&windows).join("Fonts");
        FILES.iter().find_map(|file| Font::new(&std::fs::read(folder.join(file)).ok()?))
    })
    .as_ref()
}

fn number(letter: char) -> Option<usize> {
    let i = (letter as u32).checked_sub(FIRST as u32)? as usize;
    (i < COUNT).then_some(i)
}

impl Font {
    fn new(bytes: &[u8]) -> Option<Self> {
        let font = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()?;
        let capital = font.metrics('H', SIZE).height as f32;
        if capital < 10.0 {
            return None;
        }
        let high = CAPITALS / capital;
        let letters: Vec<char> = (0..COUNT).map(|i| (FIRST + i as u8) as char).collect();
        let advance = |letter: char| font.metrics(letter, SIZE).advance_width;
        // Wide fonts get squeezed a little, so that everything still fits where it should.
        let sample = "THE QUICK BROWN FOX 0123456789 - SIMPLE WORDS";
        let average = sample.chars().map(advance).sum::<f32>() / sample.len() as f32 * high;
        let pixel = Vec2::new(high * (USUAL_ADVANCE / average).min(1.0), high);
        let cells: Vec<Vec<u8>> = letters.par_iter().map(|&letter| distances(&font, letter)).collect();
        let mut pixels = vec![0; WIDTH * HEIGHT];
        for (i, cell) in cells.iter().enumerate() {
            let corner = i / COLUMNS * CELL.1 * WIDTH + i % COLUMNS * CELL.0;
            for (y, row) in cell.chunks(CELL.0).enumerate() {
                pixels[corner + y * WIDTH..][..CELL.0].copy_from_slice(row);
            }
        }
        Some(Self {
            pixels,
            advances: std::array::from_fn(|i| advance(letters[i]) * pixel.x),
            pixel,
        })
    }

    /// How far a letter moves the next one along, in units of the screens.
    pub fn advance(&self, letter: char) -> f32 {
        number(letter).map_or(4.0, |i| self.advances[i])
    }

    /// Where a letter goes, from the top left corner of a capital that starts there, how large
    /// it is, and the corners of its part of the picture.
    pub fn place(&self, letter: char) -> Option<(Vec2, Vec2, Vec2, Vec2)> {
        let i = number(letter).filter(|&i| i > 0)?;
        let cell = Vec2::new(CELL.0 as f32, CELL.1 as f32);
        let corner = -Vec2::new(LEFT as f32, BASE as f32) * self.pixel + Vec2::Y * CAPITALS;
        let from = Vec2::new((i % COLUMNS) as f32, (i / COLUMNS) as f32) * cell;
        let sheet = Vec2::new(WIDTH as f32, HEIGHT as f32);
        Some((corner, cell * self.pixel, from / sheet, (from + cell) / sheet))
    }

    /// How much of a change from one pixel of the picture to the next there is, in units.
    pub fn sharpness(&self) -> f32 {
        self.pixel.min_element()
    }
}

/// How far every pixel of a cell is from the edge of a letter.
fn distances(font: &fontdue::Font, letter: char) -> Vec<u8> {
    let (wide, high) = (CELL.0 * FINER, CELL.1 * FINER);
    let (metrics, picture) = font.rasterize(letter, SIZE * FINER as f32);
    let mut is_inside = vec![false; wide * high];
    let left = (LEFT * FINER) as i32 + metrics.xmin;
    let top = (BASE * FINER) as i32 - metrics.ymin - metrics.height as i32;
    for y in 0..metrics.height {
        for x in 0..metrics.width {
            let (cx, cy) = (left + x as i32, top + y as i32);
            if (0..wide as i32).contains(&cx) && (0..high as i32).contains(&cy) {
                is_inside[cy as usize * wide + cx as usize] = picture[y * metrics.width + x] > 127;
            }
        }
    }
    // First along the rows, and then from row to row, which is much quicker than looking all
    // around every pixel.
    let reach = (REACH as usize * FINER) as i32;
    let along: Vec<[i32; 2]> = (0..high)
        .flat_map(|y| {
            let row = &is_inside[y * wide..][..wide];
            let mut found = vec![[reach * 2; 2]; wide];
            for (kind, wanted) in [false, true].into_iter().enumerate() {
                let mut away = reach * 2;
                for x in 0..wide {
                    away = if row[x] == wanted { 0 } else { away + 1 };
                    found[x][kind] = away.min(found[x][kind]);
                }
                away = reach * 2;
                for x in (0..wide).rev() {
                    away = if row[x] == wanted { 0 } else { away + 1 };
                    found[x][kind] = away.min(found[x][kind]);
                }
            }
            found
        })
        .collect();
    let mut cell = Vec::with_capacity(CELL.0 * CELL.1);
    for y in 0..CELL.1 {
        for x in 0..CELL.0 {
            let (fx, fy) = (x * FINER + FINER / 2, (y * FINER + FINER / 2) as i32);
            let nearest = |kind: usize| {
                let rows = (fy - reach).max(0)..(fy + reach + 1).min(high as i32);
                let away = rows.map(|row| {
                    let across = along[row as usize * wide + fx][kind];
                    across * across + (row - fy) * (row - fy)
                });
                (away.min().unwrap_or(i32::MAX) as f32).sqrt()
            };
            let signed = (nearest(0) - nearest(1)) / FINER as f32;
            cell.push((128.0 + signed / REACH * 127.0).clamp(0.0, 255.0) as u8);
        }
    }
    cell
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_solid_inside_and_fit_their_cells() {
        // Computers without these fonts use the blocky letters.
        let Some(font) = get() else {
            return;
        };
        assert_eq!(font.pixels.len(), WIDTH * HEIGHT);
        let at = |letter: char, x: usize, y: usize| {
            let i = number(letter).unwrap();
            font.pixels[(i / COLUMNS * CELL.1 + y) * WIDTH + i % COLUMNS * CELL.0 + x]
        };
        for letter in ('!'..='~').filter(|letter| letter.is_ascii_graphic()) {
            let cell = (0..CELL.1).flat_map(|y| (0..CELL.0).map(move |x| (x, y)));
            let (mut most, mut edge) = (0, 0);
            for (x, y) in cell {
                most = most.max(at(letter, x, y));
                if x == 0 || y == 0 || x == CELL.0 - 1 || y == CELL.1 - 1 {
                    edge = edge.max(at(letter, x, y));
                }
            }
            assert!(most > 145, "{letter} is empty");
            assert!(edge < 90, "{letter} is cut off");
        }
        assert!(font.advance('W') > font.advance('I'));
        let line = "CLICK A BLOCK TO USE IT - SCROLL FOR MORE";
        let width: f32 = line.chars().map(|letter| font.advance(letter)).sum();
        println!("a line of {} letters is {width} wide", line.len());
        assert!(width <= line.len() as f32 * 4.0);
    }
}
