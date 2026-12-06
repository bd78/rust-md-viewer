//! The app icon, drawn in code so there is no image file: a white page with a folded corner and
//! three blue text lines. The window uses [`rgba`]; `build.rs` includes this file and embeds
//! [`ico`] in the Windows executable.

/// Sizes stored in the `.ico`; the window takes 32.
pub const ICO_SIZES: [u32; 4] = [16, 32, 48, 64];

const CLEAR: [u8; 4] = [0, 0, 0, 0];
const INK: [u8; 4] = [0x3a, 0x3f, 0x47, 0xff];
const PAPER: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
const FOLD: [u8; 4] = [0xd0, 0xd7, 0xe2, 0xff];
const BLUE: [u8; 4] = [0x25, 0x63, 0xeb, 0xff];

/// The colour at (`u`, `v`) in the unit square, for pixels `px` wide.
fn pixel(u: f32, v: f32, px: f32) -> [u8; 4] {
    let (left, right, top, bottom, fold) = (0.16, 0.84, 0.06, 0.94, 0.26);
    let edge = px.max(0.06);
    if u < left || u > right || v < top || v > bottom {
        return CLEAR;
    }
    // Distance past the diagonal that cuts the top-right corner off.
    let cut = (u - (right - fold)) - (v - top);
    if cut > 0.0 {
        return CLEAR;
    }
    if cut > -edge * 1.4
        || u < left + edge
        || u > right - edge
        || v < top + edge
        || v > bottom - edge
    {
        return INK;
    }
    if u >= right - fold && v <= top + fold {
        if u < right - fold + edge || v > top + fold - edge {
            return INK;
        }
        return FOLD;
    }
    for (row, len) in [(0.0, 0.44), (1.0, 0.44), (2.0, 0.28)] {
        let y = 0.44 + row * 0.15;
        if v >= y && v < y + 0.09 && u >= 0.28 && u < 0.28 + len {
            return BLUE;
        }
    }
    PAPER
}

/// The icon as `size`×`size` RGBA pixels, row by row from the top.
pub fn rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let mut out = Vec::with_capacity(size as usize * size as usize * 4);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = ((x as f32 + 0.5) / n, (y as f32 + 0.5) / n);
            out.extend_from_slice(&pixel(u, v, 1.0 / n));
        }
    }
    out
}

/// One `.ico` image: a 32-bit BMP (BGRA, bottom-up) followed by an empty AND mask.
fn dib(size: u32) -> Vec<u8> {
    let mask_row = size.div_ceil(32) as usize * 4;
    let mut out = Vec::new();
    for value in [40, size, size * 2] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    out.extend_from_slice(&[0; 24]); // compression, image size, resolution, palette
    let pixels = rgba(size);
    let row = size as usize * 4;
    for line in pixels.chunks_exact(row).rev() {
        for &[r, g, b, a] in line.as_chunks::<4>().0 {
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    out.resize(out.len() + mask_row * size as usize, 0);
    out
}

/// The icon as a Windows `.ico` file holding every size in [`ICO_SIZES`].
pub fn ico() -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = ICO_SIZES.iter().map(|&s| (s, dib(s))).collect();
    let mut out = Vec::new();
    for value in [0u16, 1, images.len() as u16] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    let mut offset = 6 + 16 * images.len();
    for (size, data) in &images {
        // A width of 0 means 256.
        let side = u8::try_from(*size).unwrap_or(0);
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, data) in &images {
        out.extend_from_slice(data);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pixels: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    }

    #[test]
    fn draws_a_page_on_a_clear_background() {
        for size in ICO_SIZES {
            let p = rgba(size);
            assert_eq!(p.len(), (size * size * 4) as usize);
            assert_eq!(at(&p, size, 0, 0), CLEAR, "{size}");
            assert_eq!(at(&p, size, size - 1, 0), CLEAR, "folded corner {size}");
            assert_eq!(at(&p, size, size / 2, size - 1), CLEAR, "{size}");
            assert!(p.as_chunks::<4>().0.contains(&BLUE), "text lines {size}");
            assert!(p.as_chunks::<4>().0.contains(&PAPER), "paper {size}");
            assert!(p.as_chunks::<4>().0.contains(&INK), "outline {size}");
        }
    }

    #[test]
    fn ico_directory_points_at_every_image() {
        let ico = ico();
        let u16_at = |i: usize| u16::from_le_bytes([ico[i], ico[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes([ico[i], ico[i + 1], ico[i + 2], ico[i + 3]]);
        assert_eq!((u16_at(0), u16_at(2)), (0, 1));
        assert_eq!(u16_at(4) as usize, ICO_SIZES.len());
        let mut end = 6 + 16 * ICO_SIZES.len();
        for (i, size) in ICO_SIZES.iter().enumerate() {
            let entry = 6 + 16 * i;
            assert_eq!(u32::from(ico[entry]), *size);
            let (len, offset) = (u32_at(entry + 8) as usize, u32_at(entry + 12) as usize);
            assert_eq!(offset, end, "images follow each other");
            // BITMAPINFOHEADER: size 40, height doubled for the mask.
            assert_eq!(u32_at(offset), 40);
            assert_eq!(u32_at(offset + 4), *size);
            assert_eq!(u32_at(offset + 8), size * 2);
            let mask = size.div_ceil(32) * 4 * size;
            assert_eq!(len as u32, 40 + size * size * 4 + mask);
            end = offset + len;
        }
        assert_eq!(end, ico.len());
    }

    #[test]
    fn ico_rows_are_bottom_up_bgra() {
        let ico = ico();
        let size = ICO_SIZES[0];
        let first = 6 + 16 * ICO_SIZES.len() + 40;
        let top = rgba(size);
        // Stored row 0 is the bottom one.
        for y in 0..size {
            for x in 0..size {
                let [r, g, b, a] = at(&top, size, x, size - 1 - y);
                let i = first + ((y * size + x) * 4) as usize;
                assert_eq!(&ico[i..i + 4], &[b, g, r, a], "{x},{y}");
            }
        }
    }
}
