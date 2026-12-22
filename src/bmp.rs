//! Saves pictures made by tests.

use std::path::Path;

/// Writes a BMP file. `pixel` gives the red, green and blue at a position, with the first
/// row at the top. The width has to be a multiple of 4.
pub fn write(path: &Path, width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) {
    assert!(width.is_multiple_of(4));
    let mut bytes = Vec::new();
    bytes.extend(b"BM");
    let size = 54 + width * height * 3;
    bytes.extend([size, 0, 54, 40, width, height].map(u32::to_le_bytes).concat());
    bytes.extend([1u16, 24].map(u16::to_le_bytes).concat());
    bytes.extend([0; 24]);
    // Rows run from the bottom up, with blue first.
    for y in (0..height).rev() {
        for x in 0..width {
            let [r, g, b] = pixel(x, y);
            bytes.extend([b, g, r]);
        }
    }
    std::fs::write(path, bytes).unwrap();
}
