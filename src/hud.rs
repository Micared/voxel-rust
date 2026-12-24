//! Everything flat on top of the world: text, panels, buttons, slots and bars, and the frame
//! rate counter. All screens are made of these, so they all look alike: dark stone, pale
//! letters, one warm colour for whatever matters, and the lines of a map.

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, UVec2, Vec2, Vec3, Vec4};

use crate::{chunk::Block, font};

/// The colours of all screens. INK is for text, and FAINT for text that matters less.
pub const INK: Vec4 = Vec4::new(0.86, 0.82, 0.73, 1.0);
pub const FAINT: Vec4 = Vec4::new(0.40, 0.37, 0.31, 1.0);
/// For whatever is picked or pointed at.
pub const AMBER: Vec4 = Vec4::new(0.93, 0.45, 0.07, 1.0);
pub const WARNING: Vec4 = Vec4::new(1.0, 0.28, 0.1, 1.0);
const STONE: Vec4 = Vec4::new(0.034, 0.032, 0.029, 0.97);
const DEEP_STONE: Vec4 = Vec4::new(0.013, 0.012, 0.012, 0.97);
const SHADE: Vec4 = Vec4::new(0.006, 0.006, 0.007, 1.0);
const SEAM: Vec4 = Vec4::new(0.62, 0.55, 0.42, 1.0);

/// Numbers for shapes that aren't pictures. They match hud.wgsl.
const PLAIN: i32 = -1;
const BOX: i32 = -2;
const SHADOW: i32 = -3;
const LETTER: i32 = -4;
const GLOBE: i32 = -5;
const GLOW: i32 = -6;
const CONTOURS: i32 = -7;
const VIGNETTE: i32 = -8;

/// What a button looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// One of several things in a list.
    Row,
    Button,
    /// The one that does what the screen is for.
    Main,
    /// Something to type in.
    Field,
    /// It can't be used right now.
    Off,
}

/// The blocky letters, for computers without a suitable font. They are three pixels wide and
/// five high, with a gap of one between them.
const LETTER_WIDTH: u32 = 3;
pub const LETTER_HEIGHT: u32 = 5;
const LETTER_SPACING: f32 = 4.0;
/// Seconds between updates of the frame rate, so it stays readable.
const COUNT_INTERVAL: f32 = 0.5;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct HudVertex {
    /// From -1 to 1 across the window, with Y up.
    position: Vec2,
    color: [f32; 4],
    uv: Vec2,
    /// Number of the block texture to show, or one of the numbers above.
    texture: i32,
    shape: [f32; 4],
}

impl HudVertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x2,
            1 => Float32x4,
            2 => Float32x2,
            3 => Sint32,
            4 => Float32x4,
        ],
    };
}

/// Collects shapes to draw over a window. Positions are in pixels from the top left.
pub struct Hud {
    size: Vec2,
    pub vertices: Vec<HudVertex>,
}

impl Hud {
    pub fn new(size: UVec2) -> Self {
        Self {
            size: size.as_vec2(),
            vertices: Vec::new(),
        }
    }

    /// Size of the window in pixels.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// A good size for a letter's pixels. Whole numbers keep the letters crisp, and larger
    /// screens get larger ones.
    pub fn scale(&self) -> f32 {
        (self.size.y / 360.0).round().max(2.0)
    }

    pub fn rectangle(&mut self, corner: Vec2, size: Vec2, color: Vec4) {
        let corners = [
            corner,
            corner + size.with_y(0.0),
            corner + size,
            corner + size.with_x(0.0),
        ];
        self.quad(corners, color, PLAIN);
    }

    /// Adds something that hud.wgsl works out from the place in it, which is `uv` at the corner
    /// and minus that at the opposite one. The colour goes from one at the top to another.
    fn shape(&mut self, middle: Vec2, half: Vec2, uv: Vec2, colors: [Vec4; 2], kind: i32, shape: Vec4) {
        self.vertices.extend([(-1, -1), (1, -1), (1, 1), (-1, -1), (1, 1), (-1, 1)].map(|(x, y)| {
            let side = Vec2::new(x as f32, y as f32);
            HudVertex {
                position: ((middle + half * side) / self.size * 2.0 - 1.0) * Vec2::new(1.0, -1.0),
                color: colors[(y > 0) as usize].to_array(),
                uv: uv * side,
                texture: kind,
                shape: shape.to_array(),
            }
        }));
    }

    fn graded(&mut self, corner: Vec2, size: Vec2, radius: f32, border: f32, colors: [Vec4; 2]) {
        let half = size * 0.5;
        let radius = radius.min(half.min_element());
        let shape = Vec4::new(half.x, half.y, radius, border);
        self.shape(corner + half, half, half, colors, BOX, shape);
    }

    /// A rectangle with round corners.
    pub fn rounded(&mut self, corner: Vec2, size: Vec2, radius: f32, color: Vec4) {
        self.graded(corner, size, radius, 0.0, [color; 2]);
    }

    /// Only the edge of one, `width` pixels wide.
    pub fn outline(&mut self, corner: Vec2, size: Vec2, radius: f32, width: f32, color: Vec4) {
        self.graded(corner, size, radius, width, [color; 2]);
    }

    pub fn disc(&mut self, middle: Vec2, radius: f32, color: Vec4) {
        self.rounded(middle - radius, Vec2::splat(radius * 2.0), radius, color);
    }

    /// Makes the world behind a screen darker.
    pub fn dim(&mut self, amount: f32) {
        self.rectangle(Vec2::ZERO, self.size, SHADE.with_w(amount * 0.75));
        self.vignette(SHADE.with_w(amount));
    }

    /// Colours the edges of the window, and leaves the middle alone.
    pub fn vignette(&mut self, color: Vec4) {
        let corners = [Vec2::ZERO, self.size.with_y(0.0), self.size, self.size.with_x(0.0)];
        self.quad(corners, color, VIGNETTE);
    }

    /// What every screen is on. `scale` is the size of a unit.
    pub fn panel(&mut self, corner: Vec2, size: Vec2, scale: f32) {
        let (radius, blur) = (4.0 * scale, 14.0 * scale);
        let half = size * 0.5;
        let middle = corner + half;
        let shape = Vec4::new(half.x, half.y, radius, blur);
        let dark = SHADE.with_w(0.75);
        self.shape(middle + Vec2::Y * 3.0 * scale, half + blur, half + blur, [dark; 2], SHADOW, shape);
        self.graded(corner, size, radius, 0.0, [STONE, DEEP_STONE]);
        let shape = Vec4::new(half.x, half.y, radius, scale);
        self.shape(middle, half, half, [SEAM.with_w(0.13); 2], CONTOURS, shape);
        let width = (scale * 0.4).max(1.0);
        self.graded(corner, size, radius, width, [SEAM.with_w(0.42), SEAM.with_w(0.12)]);
    }

    /// The top of a screen: its name, with a line under it.
    pub fn heading(&mut self, corner: Vec2, scale: f32, width: f32, text: &str) {
        self.letters(corner, scale, text, INK);
        let below = corner + Vec2::Y * (LETTER_HEIGHT as f32 + 3.0) * scale;
        let line = (scale * 0.4).max(1.0);
        self.rectangle(below, Vec2::new(width, line), SEAM.with_w(0.2));
        self.rectangle(below, Vec2::new(Self::text_width(scale, text), line), AMBER);
    }

    pub fn button(&mut self, corner: Vec2, size: Vec2, scale: f32, look: Look, is_pointed: bool) {
        let radius = 2.2 * scale;
        let light = |value: f32| Vec4::new(value, value * 0.92, value * 0.8, 1.0);
        let colors = match (look, is_pointed) {
            (Look::Row, false) => [light(0.03).with_w(0.75); 2],
            (Look::Row, true) => [light(0.11), light(0.075)],
            (Look::Button, false) => [light(0.085), light(0.05)],
            (Look::Button, true) => [light(0.16), light(0.1)],
            (Look::Main, false) => [Vec4::new(0.52, 0.2, 0.02, 1.0), Vec4::new(0.36, 0.12, 0.01, 1.0)],
            (Look::Main, true) => [Vec4::new(0.78, 0.33, 0.04, 1.0), Vec4::new(0.55, 0.2, 0.02, 1.0)],
            (Look::Field, _) => [SHADE; 2],
            (Look::Off, _) => [light(0.018); 2],
        };
        self.graded(corner, size, radius, 0.0, colors);
        let edge = match (look, is_pointed) {
            (Look::Off, _) => SEAM.with_w(0.07),
            (Look::Main, _) => Vec4::new(1.0, 0.62, 0.25, 0.4),
            (_, true) => AMBER.with_w(0.85),
            (Look::Row, false) => SEAM.with_w(0.08),
            _ => SEAM.with_w(0.22),
        };
        self.outline(corner, size, radius, (scale * 0.4).max(1.0), edge);
    }

    /// The box that a block or an item goes in.
    pub fn slot(&mut self, corner: Vec2, size: Vec2, scale: f32, is_marked: bool) {
        let radius = 2.2 * scale;
        if is_marked {
            let warm = [Vec4::new(0.2, 0.11, 0.035, 0.95), Vec4::new(0.09, 0.05, 0.02, 0.95)];
            self.graded(corner, size, radius, 0.0, warm);
            self.outline(corner - scale * 0.5, size + scale, radius + scale * 0.5, scale, AMBER);
        } else {
            let hollow = [SHADE.with_w(0.72), Vec4::new(0.03, 0.028, 0.025, 0.66)];
            self.graded(corner, size, radius, 0.0, hollow);
            self.outline(corner, size, radius, (scale * 0.4).max(1.0), SEAM.with_w(0.13));
        }
    }

    /// A bar that shows how much there is of something, with a few words in it.
    pub fn meter(&mut self, corner: Vec2, size: Vec2, scale: f32, share: f32, color: Vec4, text: &str) {
        let radius = size.y * 0.5;
        self.rounded(corner, size, radius, SHADE.with_w(0.7));
        let edge = (scale * 0.5).max(1.0);
        let inner = size - edge * 2.0;
        let width = inner.x * share.clamp(0.0, 1.0);
        if width >= 1.0 {
            let filled = Vec2::new(width.max(inner.y), inner.y);
            let (top, bottom) = ((color * 1.7).with_w(color.w), (color * 0.75).with_w(color.w));
            self.graded(corner + edge, filled, inner.y * 0.5, 0.0, [top, bottom]);
        }
        self.outline(corner, size, radius, (scale * 0.35).max(1.0), SEAM.with_w(0.25));
        self.letters(corner + Vec2::new(4.0 * scale, (size.y - LETTER_HEIGHT as f32 * scale) * 0.5), scale, text, INK);
    }

    /// A planet. `shape` is described in hud.wgsl.
    pub fn globe(&mut self, middle: Vec2, radius: f32, color: Vec3, shape: Vec4) {
        const ROOM: f32 = 1.4;
        let half = Vec2::splat(radius * ROOM);
        self.shape(middle, half, Vec2::splat(ROOM), [color.extend(1.0); 2], GLOBE, shape);
    }

    /// A star with a halo that's four times as large.
    pub fn glow(&mut self, middle: Vec2, radius: f32, color: Vec4) {
        let half = Vec2::splat(radius * 4.0);
        self.shape(middle, half, Vec2::ONE, [color; 2], GLOW, Vec4::splat(0.25));
    }

    /// Draws a straight line of some width.
    pub fn line(&mut self, from: Vec2, to: Vec2, width: f32, color: Vec4) {
        let (middle, length) = ((from + to) * 0.5, from.distance(to));
        let along = (to - from).normalize_or(Vec2::X);
        // Round at both ends, with a pixel to spare on every side for a smooth edge.
        let half = Vec2::new(length + width, width) * 0.5;
        let shape = Vec4::new(half.x, half.y, width * 0.5, 0.0);
        let first = self.vertices.len();
        self.shape(Vec2::ZERO, half + 1.0, half + 1.0, [color; 2], BOX, shape);
        for vertex in &mut self.vertices[first..] {
            let place = middle + along * vertex.uv.x + along.perp() * vertex.uv.y;
            vertex.position = (place / self.size * 2.0 - 1.0) * Vec2::new(1.0, -1.0);
        }
    }

    /// Adds a shape with four corners, starting at the top left of its texture and going
    /// round clockwise.
    fn quad(&mut self, corners: [Vec2; 4], color: Vec4, texture: i32) {
        const UVS: [Vec2; 4] = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y];
        self.vertices.extend([0, 1, 2, 0, 2, 3].map(|i| HudVertex {
            position: (corners[i] / self.size * 2.0 - 1.0) * Vec2::new(1.0, -1.0),
            color: color.to_array(),
            uv: UVS[i],
            texture,
            shape: [0.0; 4],
        }));
    }

    /// Draws a small block seen from above one of its edges.
    pub fn block(&mut self, middle: Vec2, radius: f32, block: Block) {
        let at = |x: f32, y: f32| middle + Vec2::new(x * 0.866, y) * radius;
        let (left, right) = (at(-1.0, -0.5), at(1.0, -0.5));
        let bottom = at(0.0, 1.0);
        let faces = [
            (IVec3::Y, 1.0, [left, at(0.0, -1.0), right, middle]),
            (IVec3::X, 0.65, [left, middle, bottom, at(-1.0, 0.5)]),
            (IVec3::Z, 0.4, [middle, right, at(1.0, 0.5), bottom]),
        ];
        for (normal, light, corners) in faces {
            if let Some(texture) = block.texture(normal) {
                let color = Vec4::new(light, light, light, 1.0);
                self.quad(corners, color, texture.number() as i32);
            }
        }
    }

    /// Width of a line of text in pixels.
    pub fn text_width(scale: f32, text: &str) -> f32 {
        match font::get() {
            Some(font) => text.chars().map(|letter| font.advance(letter)).sum::<f32>() * scale,
            None => (text.chars().count() as f32 * LETTER_SPACING - 1.0) * scale,
        }
    }

    /// Writes one line on a dark background. `scale` is the size of a letter's pixels.
    pub fn text(&mut self, corner: Vec2, scale: f32, text: &str) {
        self.faded_text(corner, scale, text, 1.0);
    }

    pub fn faded_text(&mut self, corner: Vec2, scale: f32, text: &str, opacity: f32) {
        let margin = Vec2::new(3.0, 1.9) * scale;
        let size = Vec2::new(Self::text_width(scale, text), LETTER_HEIGHT as f32 * scale) + margin * 2.0;
        self.rounded(corner - margin, size, 2.6 * scale, SHADE.with_w(0.58 * opacity));
        self.letters(corner, scale, text, INK.with_w(opacity));
    }

    /// Writes one line without a background.
    pub fn letters(&mut self, corner: Vec2, scale: f32, text: &str, color: Vec4) {
        if let Some(font) = font::get() {
            let mut along = 0.0;
            for letter in text.chars() {
                if let Some((offset, size, from, to)) = font.place(letter) {
                    let place = corner + (offset + Vec2::X * along) * scale;
                    let first = self.vertices.len();
                    let corners = [place, place + size.with_y(0.0) * scale, place + size * scale, place + size.with_x(0.0) * scale];
                    self.quad(corners, color, LETTER);
                    // How quickly it goes from the edge to solid, in pixels of the screen.
                    let sharpness = font::REACH * 2.0 * font.sharpness() * scale;
                    for vertex in &mut self.vertices[first..] {
                        vertex.uv = from + (to - from) * vertex.uv;
                        vertex.shape = [sharpness.max(1.0); 4];
                    }
                }
                along += font.advance(letter);
            }
            return;
        }
        for (i, letter) in text.chars().enumerate() {
            let rows = glyph(letter);
            for bit in 0..LETTER_WIDTH * LETTER_HEIGHT {
                if rows >> (LETTER_WIDTH * LETTER_HEIGHT - 1 - bit) & 1 == 1 {
                    let pixel = UVec2::new(bit % LETTER_WIDTH, bit / LETTER_WIDTH).as_vec2();
                    let offset = pixel + Vec2::X * i as f32 * LETTER_SPACING;
                    self.rectangle(corner + offset * scale, Vec2::splat(scale), color);
                }
            }
        }
    }
}

/// The shape of a letter, with one octal digit per row.
fn glyph(letter: char) -> u32 {
    match letter.to_ascii_uppercase() {
        'A' => 0o25755,
        'B' => 0o65656,
        'C' => 0o34443,
        'D' => 0o65556,
        'E' => 0o74647,
        'F' => 0o74644,
        'G' => 0o34553,
        'H' => 0o55755,
        'I' => 0o72227,
        'J' => 0o11152,
        'K' => 0o55655,
        'L' => 0o44447,
        'M' => 0o57755,
        'N' => 0o65555,
        'O' => 0o25552,
        'P' => 0o65644,
        'Q' => 0o25563,
        'R' => 0o65655,
        'S' => 0o34216,
        'T' => 0o72222,
        'U' => 0o55557,
        'V' => 0o55552,
        'W' => 0o55775,
        'X' => 0o55255,
        'Y' => 0o55222,
        'Z' => 0o71247,
        '0' => 0o75557,
        '1' => 0o26227,
        '2' => 0o71747,
        '3' => 0o71717,
        '4' => 0o55711,
        '5' => 0o74717,
        '6' => 0o74757,
        '7' => 0o71122,
        '8' => 0o75757,
        '9' => 0o75717,
        '.' => 0o00002,
        '\'' => 0o22000,
        ':' => 0o02020,
        '-' => 0o00700,
        '=' => 0o07070,
        '/' => 0o11244,
        '%' => 0o51245,
        '+' => 0o02720,
        '>' => 0o42124,
        '<' => 0o12421,
        '?' => 0o61202,
        ',' => 0o00024,
        '!' => 0o22202,
        ';' => 0o02024,
        '"' => 0o55000,
        '(' => 0o12221,
        ')' => 0o42224,
        '[' => 0o64446,
        ']' => 0o31113,
        '{' => 0o32623,
        '}' => 0o62326,
        '_' => 0o00007,
        '~' => 0o03600,
        '*' => 0o05250,
        '#' => 0o57575,
        '@' => 0o25543,
        '&' => 0o25253,
        '$' => 0o36236,
        '^' => 0o25000,
        '\\' => 0o44211,
        '|' => 0o22222,
        '`' => 0o42000,
        _ => 0,
    }
}

/// Measures how smoothly the game runs.
#[derive(Default)]
pub struct FrameCounter {
    frames: u32,
    elapsed: f32,
    slowest: f32,
    text: String,
}

impl FrameCounter {
    /// Counts a frame that took `seconds`.
    pub fn add(&mut self, seconds: f32) {
        self.frames += 1;
        self.elapsed += seconds;
        self.slowest = self.slowest.max(seconds);
        if self.elapsed >= COUNT_INTERVAL {
            self.text = format!(
                "{:.0} FPS  SLOWEST {:.1} MS",
                self.frames as f32 / self.elapsed,
                self.slowest * 1000.0
            );
            (self.frames, self.elapsed, self.slowest) = (0, 0.0, 0.0);
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_frames() {
        let mut counter = FrameCounter::default();
        for _ in 0..49 {
            counter.add(0.01);
        }
        counter.add(0.03);
        assert_eq!(counter.text(), "96 FPS  SLOWEST 30.0 MS");
    }
}
