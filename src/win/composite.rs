// SPDX-License-Identifier: AGPL-3.0-only
//! Assemble a cursor in pointer-relative coordinates. Nothing here depends on
//! monitor origins, window handles or the current system cursor.
use std::ops::Range;

struct Patch<'a> {
    rows: &'a [u32],
    stride: usize,
    columns: Range<usize>,
    x: i64,
    y: i64,
}

// Keep even a 1/255-opaque shadow pixel. Empty layers have no spatial extent,
// so moving transparent padding far off screen never forces a larger bitmap.
fn crop(pixels: &[u32], stride: usize, origin: (i64, i64)) -> Option<Patch<'_>> {
    if pixels.is_empty() {
        return None;
    }
    let (mut left, mut top, mut right, mut bottom) = (stride, stride, 0, 0);
    for (y, row) in pixels.chunks_exact(stride).enumerate() {
        let Some(first) = row.iter().position(|p| p >> 24 != 0) else {
            continue;
        };
        let last = row.iter().rposition(|p| p >> 24 != 0).unwrap_or(first);
        left = left.min(first);
        right = right.max(last + 1);
        top = top.min(y);
        bottom = y + 1;
    }
    (right > left).then(|| Patch {
        rows: &pixels[top * stride..bottom * stride],
        stride,
        columns: left..right,
        x: origin.0 + left as i64,
        y: origin.1 + top as i64,
    })
}

// Premultiplied source-over, with just one rounding of the background term.
pub(super) fn over(src: u32, dst: u32) -> u32 {
    match src >> 24 {
        0 => dst,
        255 => src,
        _ if dst == 0 => src,
        a => {
            let channel = |shift: u32| {
                let s = (src >> shift) & 255;
                let d = (dst >> shift) & 255;
                (s + (d * (255 - a) + 127) / 255).min(255) << shift
            };
            channel(24) | channel(16) | channel(8) | channel(0)
        }
    }
}

type CursorBitmap = (Vec<u32>, usize, (u32, u32));

/// Both sources are top-down premultiplied BGRA squares. The glyph's hotspot
/// is at (side / 2, side / 2), including for odd side lengths. Return None
/// instead of clipping, scaling or displacing a cursor that would not fit.
pub(super) fn compose(
    pet: &[u32],
    n: usize,
    offset: (i32, i32),
    glyph: &[u32],
    side: usize,
) -> Option<CursorBitmap> {
    if n.checked_mul(n)? != pet.len() || side.checked_mul(side)? != glyph.len() {
        return None;
    }
    let center = (side / 2) as i64;
    let layers = [
        crop(pet, n, (i64::from(offset.0), i64::from(offset.1))),
        crop(glyph, side, (-center, -center)),
    ];
    if layers.iter().all(Option::is_none) {
        return None;
    }
    // Start with a single pixel at the real click location. The clickable
    // point must survive even if both visible regions are on the same side.
    let (mut left, mut top, mut right, mut bottom) = (0_i64, 0_i64, 1_i64, 1_i64);
    for layer in layers.iter().flatten() {
        left = left.min(layer.x);
        top = top.min(layer.y);
        right = right.max(layer.x + layer.columns.len() as i64);
        bottom = bottom.max(layer.y + (layer.rows.len() / layer.stride) as i64);
    }
    let (width, height) = (right - left, bottom - top);
    let span = width.max(height);
    if span > 256 {
        return None;
    }
    let edge = (span as usize).next_multiple_of(16);
    // Give odd padding to the left/top so a symmetric glyph on its own
    // retains the conventional (edge / 2, edge / 2) hotspot.
    left -= (edge as i64 - width + 1) / 2;
    top -= (edge as i64 - height + 1) / 2;
    let mut out = vec![0; edge * edge];
    for layer in layers.into_iter().flatten() {
        let x = (layer.x - left) as usize;
        let y = (layer.y - top) as usize;
        for (dy, row) in layer.rows.chunks_exact(layer.stride).enumerate() {
            let src = &row[layer.columns.clone()];
            let start = (y + dy) * edge + x;
            let target = &mut out[start..start + src.len()];
            for (dst, &pixel) in target.iter_mut().zip(src) {
                *dst = over(pixel, *dst);
            }
        }
    }
    Some((out, edge, ((-left) as u32, (-top) as u32)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at((buf, size, (x, y)): &CursorBitmap, dx: i32, dy: i32) -> u32 {
        let col = (*x as i32 + dx) as usize;
        let row = (*y as i32 + dy) as usize;
        assert!(col < *size && row < *size);
        buf[row * size + col]
    }

    #[test]
    fn trims_large_sources_and_keeps_faint_pixels_and_holes() {
        let mut cat = vec![0x0000_ffff; 320 * 320];
        cat[21 * 320 + 311] = 0x0101_0000;
        cat[29 * 320 + 319] = 0xffcc_5533;
        let mut glyph = vec![0; 32 * 32];
        glyph[16 * 32 + 12] = 0xff00_0000;
        glyph[16 * 32 + 20] = 0xffff_ffff;
        let frame = compose(&cat, 320, (-330, -51), &glyph, 32).unwrap();
        assert_eq!(frame.1, 32);
        assert_eq!(at(&frame, -19, -30), 0x0101_0000);
        assert_eq!(at(&frame, -11, -22), 0xffcc_5533);
        assert_eq!(at(&frame, -15, -24), 0);
        assert_eq!(at(&frame, -4, 0), 0xff00_0000);
        assert_eq!(at(&frame, 0, 0), 0);
        assert_eq!(at(&frame, 4, 0), 0xffff_ffff);
    }

    #[test]
    fn glyph_blends_on_top_without_multiplying_alpha_twice() {
        let mut glyph = [0; 9];
        glyph[3] = 0xffff_ffff;
        glyph[4] = 0x8080_4020;
        glyph[5] = 0x0000_ffff;
        let frame = compose(&[0x8040_2010; 9], 3, (-1, -1), &glyph, 3).unwrap();
        assert_eq!(frame.1, 16);
        assert_eq!(at(&frame, -1, 0), 0xffff_ffff);
        assert_eq!(at(&frame, 0, 0), 0xc0a0_5028);
        assert_eq!(at(&frame, 1, 0), 0x8040_2010);
    }

    #[test]
    fn all_four_edges_allow_exactly_256_and_reject_oversize() {
        for sign_x in [-1, 1] {
            for sign_y in [-1, 1] {
                let x = sign_x * 255;
                let y = sign_y * 255;
                let frame = compose(&[u32::MAX], 1, (x, y), &[0], 1).unwrap();
                assert_eq!(frame.1, 256);
                assert_eq!(at(&frame, x, y), u32::MAX);
                assert_eq!(at(&frame, 0, 0), 0);
                assert!(compose(&[u32::MAX], 1, (x + sign_x, y), &[0], 1).is_none());
                assert!(compose(&[u32::MAX], 1, (x, y + sign_y), &[0], 1).is_none());
            }
        }
    }

    #[test]
    fn malformed_buffers_empty_frames_and_extreme_offsets_are_safe() {
        let far = (i32::MIN, i32::MAX);
        assert!(compose(&[], usize::MAX, far, &[], 0).is_none());
        assert!(compose(&[0], 2, far, &[], 0).is_none());
        assert!(compose(&[], 0, far, &[u32::MAX], 3).is_none());
        assert!(compose(&[0], 1, far, &[0], 1).is_none());
        assert!(compose(&[u32::MAX], 1, far, &[0], 1).is_none());
        let frame = compose(&[0], 1, far, &[u32::MAX], 1).unwrap();
        assert_eq!(frame.2, (8, 8));
        assert_eq!(at(&frame, 0, 0), u32::MAX);
    }
}
