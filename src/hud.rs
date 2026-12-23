//! Text and small blocks drawn on top of the world, and the frame rate counter.

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, UVec2, Vec2, Vec4};

use crate::chunk::Block;

/// Letters are three pixels wide and five high, with a gap of one between them.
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
    /// Number of the block texture to show, or -1 for a plain colour.
    texture: i32,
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
        self.quad(corners, color, -1);
    }

    /// Draws a straight line of some width.
    pub fn line(&mut self, from: Vec2, to: Vec2, width: f32, color: Vec4) {
        let along = (to - from).normalize_or_zero() * width * 0.5;
        let across = along.perp();
        // A bit longer at both ends, so that lines which meet have no gap between them.
        let (from, to) = (from - along * 0.5, to + along * 0.5);
        self.quad([from + across, to + across, to - across, from - across], color, -1);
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
        (text.chars().count() as f32 * LETTER_SPACING - 1.0) * scale
    }

    /// Writes one line on a dark background. `scale` is the size of a letter's pixels.
    pub fn text(&mut self, corner: Vec2, scale: f32, text: &str) {
        self.faded_text(corner, scale, text, 1.0);
    }

    pub fn faded_text(&mut self, corner: Vec2, scale: f32, text: &str, opacity: f32) {
        let margin = Vec2::splat(scale * 1.5);
        self.rectangle(
            corner - margin,
            Vec2::new(Self::text_width(scale, text), LETTER_HEIGHT as f32 * scale) + margin * 2.0,
            Vec4::new(0.0, 0.0, 0.0, 0.45 * opacity),
        );
        self.letters(corner, scale, text, Vec4::ONE.with_w(opacity));
    }

    /// Writes one line without a background.
    pub fn letters(&mut self, corner: Vec2, scale: f32, text: &str, color: Vec4) {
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
