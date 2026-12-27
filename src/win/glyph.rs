// SPDX-License-Identifier: AGPL-3.0-only
//! System pointers, drawn in a 32-unit square. All shapes share the
//! same click point. Links fill in the ordinary ring without moving it.
mod area;
use std::{
    f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU},
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// The cat's rasterizer limits its own work to 200% DPI. Keep the pointer
// at its real monitor density in both modes, up to the 256 px surface cap.
pub(crate) fn marker_side(dpi: usize) -> usize {
    32 * dpi.clamp(96, 768) / 96
}

/// The two busy roles are one continuous animation, including across a DPI
/// change. Use elapsed time, not the number of rendered frames, for its phase.
#[derive(Default)]
pub(crate) struct BusyClock(Option<Instant>);

impl BusyClock {
    pub(crate) fn sample(&mut self, id: u32, now: Instant) -> u8 {
        if matches!(id, OCR_WAIT | OCR_APPSTARTING) {
            let start = *self.0.get_or_insert(now);
            Self::phase(now.saturating_duration_since(start))
        } else {
            self.0 = None;
            0
        }
    }

    pub(super) fn phase(elapsed: Duration) -> u8 {
        // The first revolution uses both even and odd 7.5-degree positions.
        // After that both recordings hold the midpoint of each 15-degree
        // sector for 1/30 s. Keep the same 800 ms period across that change.
        // The median steady offsets were 93 and 98 ms after role entry.
        const STEADY: Duration = Duration::from_millis(800 + 95);
        if let Some(t) = elapsed.checked_sub(STEADY) {
            return ((t.as_nanos() * 30 / 1_000_000_000 % 24) * 2 + 1) as u8;
        }
        let t = elapsed.saturating_sub(Duration::from_millis(90));
        ((t.as_nanos() * 60 + 500_000_000) / 1_000_000_000 % 48) as u8
    }
}

// In the busy ring, white replaces about one quarter of the black stroke.
// Only the ink changes. Preserve the ordinary ring's inner and outer alpha
// exactly, including on the asymmetrically aligned 32 px pixel grid.
struct Gap {
    x: f32,
    y: f32,
}
impl Gap {
    const HALF: f32 = 0.95;
    fn new(phase: u8) -> Self {
        let angle = Self::HALF - FRAC_PI_2 + f32::from(phase % 24) * (TAU / 48.);
        let (y, x) = angle.sin_cos();
        if phase % 48 < 24 {
            Self { x, y }
        } else {
            Self { x: -x, y: -y }
        }
    }
    // The 32 px stroke is only two pixels wide. Measuring each cap
    // radially can leave it motionless for a step, then jump a full
    // pixel at the next phase. Project onto the centerline instead.
    fn small_arc(&self, x: f32, y: f32, scale: f32) -> f32 {
        let along = self.x * x + self.y * y;
        let across = (self.y * x - self.x * y).abs();
        // Arc length from the cap, minus the radius of the ink endpoint.
        let distance = (Self::HALF - across.atan2(along)) * 3.5 - 1.;
        (0.5 + distance * scale / 0.65).clamp(0., 1.)
    }
}

// Rounded rectangle expressed by its center, half extents and corner radius.
fn rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let u = x.abs() - w + r;
    let v = y.abs() - h + r;
    (u.max(0.).powi(2) + v.max(0.).powi(2)).sqrt() + u.max(v).min(0.) - r
}

// Mirror a shaft and a filled triangular head about the click point.
// Extend the shaft under the base to avoid a seam after antialiasing.
fn arrows(x: f32, y: f32, tip: f32, base: f32, wing: f32, half_width: f32) -> f32 {
    let (x, y) = (x.abs(), y.abs());
    let shaft = (x - base - half_width).max(y - half_width);
    let length = tip - base;
    let len_sq = wing * wing + length * length;
    // Outside a triangle, offset the nearest point of the edge segment.
    // Offsetting the infinite line instead extrudes long spikes of white
    // at the tip and both corners, especially on high-DPI resize arrows.
    let along = (tip - x) * length + y * wing;
    let edge = if along < 0. {
        (x - tip).hypot(y)
    } else if along > len_sq && y > wing {
        (x - base).hypot(y - wing)
    } else {
        (wing * (x - tip) + length * y) / len_sq.sqrt()
    };
    shaft.min((base - x).max(edge))
}

const SMALL_X: f32 = 0.25;
const SMALL_Y: f32 = 0.67;
const SMALL_STROKE: f32 = 1.02;

// First distance is to the ink, second to the edge of the white backing.
fn distances(x: f32, y: f32, id: u32, gold: bool, scale: f32) -> (f32, f32) {
    match id {
        OCR_NORMAL if gold => {
            let ink = (x * x + y * y).sqrt() - 3.;
            (ink, ink - 1.38)
        }
        OCR_IBEAM => {
            // At 96 DPI the two-pixel stem straddles a pixel boundary, but
            // the seven-pixel caps are centered on the hotspot column.
            let half = 0.5 / scale;
            let ink = rect(x + half, y + half, 1., 9., 0.).min(rect(
                x,
                (y + half).abs() - 9.,
                3.5,
                1.,
                0.,
            ));
            // At 32 px the backing sits one row below the cap. Align both
            // ends to the grid so no faint row is added above either cap.
            let cap_y = y - 9. * y.signum();
            let cap = rect(x + half, cap_y, 4., 1.5, 0.85).max(cap_y - x - 4.5);
            let paper = rect(x, y + half, 1.5, 9., 0.).min(cap);
            (ink, paper)
        }
        OCR_CROSS => {
            let cross = |u: f32, v: f32, span, thickness, corner| {
                rect(u, v, span, thickness, corner).min(rect(u, v, thickness, span, corner))
            };
            let half = 0.5 / scale;
            // Keep both central pixels opaque even on a 24px preview.
            let ink = cross(x + half, y + half, 9., (2. * half).max(1.), 0.);
            let paper = cross(x + 2. * half, y, 9.5, 1.5, 0.85);
            (ink, paper)
        }
        OCR_NO => {
            let (x, y) = (x + 0.75 / scale, y + 0.25 / scale);
            let circle = (x * x + y * y).sqrt() - 7.05;
            let slash = ((x - y).abs() * FRAC_1_SQRT_2).max(circle);
            let ink = circle.abs().min(slash) - 1.43;
            (ink, ink - 0.13)
        }
        OCR_SIZEALL | OCR_SIZEWE | OCR_SIZENS | OCR_SIZENESW | OCR_SIZENWSE => {
            let vertical_edge = rect(x, y, 1.23, 5.5, 0.);
            let (x, y) = (x + 0.25 / scale, y + 0.45 / scale);
            let diag = (x + y) * FRAC_1_SQRT_2;
            let other = (x - y) * FRAC_1_SQRT_2;
            let ink = match id {
                OCR_SIZEWE => arrows(x, y, 11.35, 5.5, 4.2, 1.),
                OCR_SIZENS => arrows(y, x, 11.35, 5.5, 4.2, 1.),
                OCR_SIZENESW => arrows(other, diag, 11.35, 5.5, 4.2, 1.2),
                OCR_SIZENWSE => arrows(diag, other, 11.35, 5.5, 4.2, 1.2),
                _ => arrows(x, y, 10.8, 6., 3.7, 1.).min(arrows(y, x, 10.8, 6., 3.7, 1.)),
            };
            // Match the light edge along the right of a vertical shaft.
            let paper = if matches!(id, OCR_SIZEALL | OCR_SIZENS) {
                (ink - 0.23).min(vertical_edge)
            } else {
                ink - 0.23
            };
            (ink, paper)
        }
        // The busy gap is applied after computing this same ring.
        _ => {
            // The 32 px capture places the stroke between device pixels.
            // Match both the outer edge and aperture at that scale.
            // Fill the link with the same stroke, preserving its outline.
            let radius = ((x + SMALL_X / scale).powi(2) + (y + SMALL_Y / scale).powi(2)).sqrt();
            let d = radius - 3.5;
            let ink = (if id == OCR_HAND { d } else { d.abs() }) - SMALL_STROKE;
            (ink, ink - 0.18)
        }
    }
}

// Ring coordinates use a 64-unit square. The measured backing and ink
// have flat facets at the edge: 28 around the ring, 40 on the larger
// forbidden sign. The busy ink has its own 21 moving segments.
const RING_RADIUS: f32 = 7.04;
const RING_STROKE: f32 = 1.408;
const PAPER: [f32; 3] = [246., 246., 243.];

#[inline]
fn segment_distance(r: f32, theta: f32, radius: f32, half: f32) -> f32 {
    let offset = (theta % (2. * half) - half).abs();
    let (sa, ca) = offset.sin_cos();
    let (s, c) = half.sin_cos();
    let d = r * ca - radius * c;
    let extra = r * sa - radius * s;
    if extra > 0. { d.hypot(extra) } else { d }
}

fn polygon(x: f32, y: f32, radius: f32, sides: f32) -> f32 {
    segment_distance(
        x.hypot(y),
        y.abs().atan2(x.abs()),
        radius,
        TAU / (2. * sides),
    )
}

impl Gap {
    fn moving_ink(&self, x: f32, y: f32) -> f32 {
        let along = self.x * x + self.y * y;
        let across = (self.y * x - self.x * y).abs();
        let theta = across.atan2(along) - Self::HALF;
        let d = if theta < 0. {
            let (s, c) = Self::HALF.sin_cos();
            (along - RING_RADIUS * c).hypot(across - RING_RADIUS * s)
        } else {
            segment_distance(
                x.hypot(y),
                theta,
                RING_RADIUS,
                (TAU * 0.5 - Self::HALF) / 21.,
            )
            .abs()
        };
        d - RING_STROKE
    }
}

// Distances on the high-resolution grid. At 200% the I-beam is centered
// *on* a column, not between two columns. Retain its three-pixel shaft and
// the pale surround on both sides even where the marker overlaps dark fur.
fn fine_ink(x: f32, y: f32, id: u32) -> f32 {
    let bar = |x, y| rect(x, y, 17.5, 1.5, 0.);
    match id {
        OCR_IBEAM => rect(x, y, 1.5, 18., 0.).min(rect(x, y.abs() - 18., 6.5, 1.5, 0.)),
        OCR_CROSS => bar(x, y).min(bar(y, x)),
        OCR_NO => {
            let d = polygon(x, y, 14.08, 40.);
            (d.abs() - 2.304).min(((x - y).abs() * FRAC_1_SQRT_2 - 2.304).max(d))
        }
        OCR_HAND => polygon(x, y, RING_RADIUS, 28.) - RING_STROKE,
        _ => polygon(x, y, RING_RADIUS, 28.).abs() - RING_STROKE,
    }
}

fn fine_pixel(x: f32, y: f32, id: u32, scale: f32, gap: Option<&Gap>) -> u32 {
    // Empty space around the ring dominates the cursor canvas. Avoid
    // solving for both closest segments when even the halo cannot reach it.
    if matches!(id, OCR_NORMAL | OCR_HAND | OCR_WAIT | OCR_APPSTARTING) && x * x + y * y > 12. * 12.
    {
        return 0;
    }
    let (d, ink) = area::arrow(x, y, id, scale).unwrap_or_else(|| {
        let d = fine_ink(x, y, id);
        let stroke = gap.map_or(d, |g| g.moving_ink(x, y));
        (d, (0.5 - stroke * scale).clamp(0., 1.))
    });
    let border = 1.728;
    let alpha = (0.5 - (d - border) * scale).clamp(0., 1.);
    // Assemble in premultiplied form before passing the bitmap to Windows.
    let color = if id == OCR_NO {
        [217., 58., 43.]
    } else {
        [5.; 3]
    };
    let [r, g, b] = std::array::from_fn(|i| {
        let edge = PAPER[i];
        // The translucent outer rim is neutral white; retain the warm
        // paper tone only where its alpha can carry that much color.
        (color[i] * ink + (1. - ink) * edge)
            .min(alpha * 255.)
            .round() as u32
    });
    ((alpha * 255.).round() as u32) << 24 | r << 16 | g << 8 | b
}

/// Top-down, premultiplied BGRA pixels. Use (n / 2, n / 2) as the hotspot.
pub(super) fn pixels(n: usize, id: u32, mode: &str) -> Vec<u32> {
    pixels_at(n, id, mode, 0)
}

pub(super) fn pixels_at(n: usize, id: u32, mode: &str, phase: u8) -> Vec<u32> {
    let gold = id == OCR_NORMAL && mode == "dot";
    let gap = matches!(id, OCR_WAIT | OCR_APPSTARTING).then(|| Gap::new(phase));
    let color = match id {
        OCR_NORMAL if gold => [233., 182., 55.],
        OCR_NO => [217., 58., 43.],
        OCR_NORMAL | OCR_WAIT | OCR_APPSTARTING => [0.; 3],
        _ => [5.; 3],
    };
    let mut out = vec![0; n * n];
    let scale = n as f32 / 32.;
    let center = (n / 2) as f32;
    // Preserve the crisp outline of small circles at normal DPI while
    // smoothing diagonal edges at higher resolutions.
    let ink_width = match id {
        OCR_NORMAL if gold => 1.,
        OCR_NORMAL | OCR_WAIT | OCR_APPSTARTING | OCR_HAND | OCR_NO => (0.2 * scale).clamp(0.2, 1.),
        OCR_IBEAM | OCR_CROSS => 1.,
        OCR_SIZENWSE | OCR_SIZENESW => (0.6 * scale).clamp(0.6, 1.),
        _ => (0.5 * scale).clamp(0.5, 1.),
    };
    let paper_opacity = if matches!(id, OCR_IBEAM | OCR_CROSS) {
        0.73
    } else {
        1.
    };
    let coverage = |d: f32| (0.5 - d * scale).clamp(0., 1.);
    for (i, pixel) in out.iter_mut().enumerate() {
        let x = ((i % n) as f32 - center) / scale;
        let y = ((i / n) as f32 - center) / scale;
        if !gold && n > 32 {
            *pixel = fine_pixel(2. * x, 2. * y, id, scale * 0.5, gap.as_ref());
            continue;
        }
        let (ink, paper) = distances(x, y, id, gold, scale);
        let base = coverage(ink / ink_width);
        // The small ring has a subpixel alpha transition. The same
        // backing stays still while the busy stroke moves above it.
        let edge = if !gold && matches!(id, OCR_NORMAL | OCR_HAND | OCR_WAIT | OCR_APPSTARTING) {
            paper / 0.7
        } else {
            paper
        };
        let alpha = base + (coverage(edge) - base).max(0.) * paper_opacity;
        let white = (alpha - base) * 255.;
        let [r, g, b] = if let Some(g) = &gap {
            // Tint only the displaced ink. The white section has the
            // same warm tone as at high DPI, with an unchanged rim.
            // Align the sweep midway between the two central rows.
            // Neither the paper edge nor the hit point moves with it.
            let arc = if base == 0. {
                0.
            } else {
                base * g.small_arc(x + SMALL_X / scale, y + 0.5 / scale, scale)
            };
            PAPER.map(|ch| (ch * arc + white).round() as u32)
        } else {
            color.map(|ch| (ch * base + white).round() as u32)
        };
        *pixel = ((alpha * 255.).round() as u32) << 24 | r << 16 | g << 8 | b;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: [u32; 12] = [
        OCR_NORMAL,
        OCR_IBEAM,
        OCR_HAND,
        OCR_CROSS,
        OCR_NO,
        OCR_WAIT,
        OCR_APPSTARTING,
        OCR_SIZEALL,
        OCR_SIZENESW,
        OCR_SIZENWSE,
        OCR_SIZEWE,
        OCR_SIZENS,
    ];

    #[test]
    fn pointer_size_is_independent_of_the_pet_render_limit() {
        for (dpi, side) in [
            (0, 32),
            (96, 32),
            (120, 40),
            (144, 48),
            (168, 56),
            (192, 64),
            (240, 80),
            (288, 96),
            (384, 128),
            (768, 256),
            (usize::MAX, 256),
        ] {
            assert_eq!(marker_side(dpi), side);
            let c = (side + 1) * (side / 2);
            let ring = pixels(side, OCR_NORMAL, "ring");
            let hand = pixels(side, OCR_HAND, "ring");
            let beam = pixels(side, OCR_IBEAM, "ring");
            assert_eq!(ring[c], 0);
            assert_eq!(hand[c], 0xff05_0505);
            assert_eq!(beam[c], 0xff05_0505);
            for i in [side / 8, side / 8 * side] {
                assert!(ring[c - i] >> 24 > 180);
                assert_eq!(ring[c - i] >> 24, hand[c - i] >> 24);
            }
        }
    }

    #[test]
    fn the_resize_tip_has_two_sloping_edges_inside_one_pixel() {
        // At 2x, the last axial pixel is 2/3 ink. A strip based only on
        // the nearest edge misses the second side of the triangle.
        let c = 32 * 64 + 32;
        for (id, step, tick, expected) in [
            (OCR_SIZEWE, 1, 21, 85),
            (OCR_SIZENS, 64, 21, 85),
            (OCR_SIZEALL, 64, 20, 79),
            (OCR_SIZENWSE, 65, 15, 84),
            (OCR_SIZENESW, 63, 15, 84),
        ] {
            let v = pixels(64, id, "ring");
            let pixel = v[c + step * tick];
            assert_eq!(pixel, v[c - step * tick]);
            let [a, r, g, _] = pixel.to_be_bytes();
            assert_eq!((a, r, g), (255, expected, expected));
        }
    }

    #[test]
    fn the_ring_and_link_keep_the_same_edge_on_the_device_grid() {
        for side in [33, 40, 48, 56, 64, 80, 96, 128, 256] {
            let ring = pixels(side, OCR_NORMAL, "ring");
            let link = pixels(side, OCR_HAND, "ring");
            let c = side as i32 / 2;
            for (i, (a, b)) in ring.into_iter().zip(link).enumerate() {
                let (x, y) = ((i % side) as i32 - c, (i / side) as i32 - c);
                // The link fills the inner half. Check the outer half from
                // the stroke center, without flooring odd cursor sizes.
                if (x * x + y * y) as f32 >= (RING_RADIUS * side as f32 / 64.).powi(2) {
                    assert_eq!(a, b, "{side}, {x},{y}");
                }
            }
        }
        let v = pixels(64, OCR_NORMAL, "ring");
        let c = 32 * 64 + 32;
        assert_eq!(v[c + 8] >> 16 & 255, 18);
        assert_eq!(v[c + 6] >> 16 & 255, 35);
        assert_eq!(v[c + 10] >> 24, 172);
    }

    #[test]
    fn rounded_arrow_corners_and_neutral_edges_at_two_hundred_percent() {
        let c = 32 * 64 + 32;
        for (id, x, y) in [(OCR_SIZEWE, 1, 64), (OCR_SIZENS, 64, 1)] {
            let arrow = pixels(64, id, "ring");
            assert_eq!(arrow[c + x * 10 + y * 10], 0);
            assert_eq!(arrow[c + x * 11 + y * 10], 0);
            assert!((25..=30).contains(&(arrow[c + x * 10 + y * 9] >> 24)));
            assert_eq!(arrow[c + x * 12 + y * 9], 0xa5a5_a5a5);
            assert_eq!(arrow[c + x * 23], 0xbaba_baba);
        }
        let all = pixels(64, OCR_SIZEALL, "ring");
        assert_eq!(all[c + 12 + 9 * 64], 0);
        let beam = pixels(64, OCR_IBEAM, "ring");
        assert_eq!(beam[c + 3], 0xbaba_baba);
        assert_eq!(beam[c + 8 + 20 * 64], 0xa5a5_a5a5);
        let no = pixels(64, OCR_NO, "ring");
        assert!((110..=130).contains(&(no[c - 8 + 6 * 64] >> 24)));
    }

    #[test]
    fn glyphs_have_clear_borders_and_premultiplied_edges() {
        for n in [24, 32, 40, 48, 64, 96, 128] {
            for id in IDS {
                let image = pixels(n, id, "ring");
                assert_eq!(image.len(), n * n);
                assert!(image.iter().any(|&v| v >> 24 == 255), "{id} at {n}px");
                for (index, &v) in image.iter().enumerate() {
                    let (x, y) = (index % n, index / n);
                    if x == 0 || y == 0 || x + 1 == n || y + 1 == n {
                        assert_eq!(v, 0, "clipped {id} at {x},{y} in {n}");
                    }
                    let [a, r, g, b] = v.to_be_bytes();
                    assert!(r.max(g).max(b) <= a);
                }
            }
        }
    }

    #[test]
    fn high_dpi_center_strokes_and_visible_halo_over_dark_fur() {
        let c = 32 * 64 + 32;
        let beam = pixels(64, OCR_IBEAM, "ring");
        let ink = 0xff05_0505;
        let rim = 0xfff6_f6f3;
        assert_eq!(beam[c - 2..=c + 2], [rim, ink, ink, ink, rim]);
        for y in [-18, 18] {
            let row = (c as i32 + y * 64) as usize;
            assert!(beam[row - 6..=row + 6].iter().all(|v| *v == ink));
            assert_eq!(beam[row + 7], rim);
        }
        let ring = pixels(64, OCR_NORMAL, "ring");
        let link = pixels(64, OCR_HAND, "ring");
        for d in [1, 64] {
            assert_eq!(ring[c], 0);
            assert_eq!(link[c], ink);
            assert_eq!(ring[c + 5 * d], rim);
            assert_eq!(ring[c - 7 * d], ink);
            assert_eq!(ring[c + 9 * d], rim);
            assert_eq!(link[c - 9 * d], rim);
            assert_eq!(ring[c - 11 * d], 0);
        }
        for id in IDS {
            let glyph = pixels(64, id, "ring");
            // The moving gap is opposite itself after half a turn.
            let opposite = pixels_at(64, id, "ring", 24);
            for y in -28..=28 {
                for x in -28..=28 {
                    let i = y * 64 + x;
                    assert_eq!(
                        glyph[(c as i32 + i) as usize],
                        opposite[(c as i32 - i) as usize],
                        "{id} at {x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn ring_and_dot_metrics() {
        let c = 16 * 32 + 16;
        let ring = pixels(32, OCR_NORMAL, "ring");
        assert_eq!(ring[c], 0);
        assert_eq!(ring[c + 32], 0);
        for p in [
            c - 4,
            c - 3,
            c + 3,
            c + 4,
            c - 5 * 32,
            c - 4 * 32,
            c + 2 * 32,
            c + 3 * 32,
        ] {
            assert_eq!(ring[p], 0xff00_0000);
        }
        assert!((100..150).contains(&(ring[c + 4 * 32] >> 24)));
        assert_eq!(pixels(32, OCR_NORMAL, "dot")[c], 0xffe9_b637);
        let busy = pixels(32, OCR_WAIT, "ring");
        assert!(busy != ring);
        assert_eq!(pixels(32, OCR_APPSTARTING, "ring"), busy);
        for id in IDS.into_iter().skip(1) {
            assert_eq!(pixels(32, id, "dot"), pixels(32, id, "ring"));
        }
    }

    #[test]
    fn the_small_ring_and_solid_link_share_a_crisp_outer_rim() {
        let ring = pixels(32, OCR_NORMAL, "ring");
        let link = pixels(32, OCR_HAND, "ring");
        let c = 16 * 32 + 16;
        assert_eq!(ring[c], 0);
        assert_eq!(link[c], 0xff05_0505);
        // Small translucent edge samples on both sides of the stroke.
        // The upper-left halo should not stretch into a second pixel.
        assert_eq!(ring[c - 5 * 32 - 3], 0);
        assert_eq!(ring[c - 2], 0);
        assert_eq!(ring[c - 3 * 32 - 4] >> 24, 255);
        assert!((65..=85).contains(&(ring[c - 3 * 32 + 4] >> 24)));
        assert!((170..=200).contains(&(ring[c - 3 * 32 - 1] >> 24)));
        for i in 0..ring.len() {
            let x = (i % 32) as i32 - 16;
            let y = (i / 32) as i32 - 16;
            if x * x + y * y >= 16 {
                assert_eq!(ring[i] >> 24, link[i] >> 24, "{x},{y}");
            }
        }
    }

    #[test]
    fn low_dpi_busy_arc_replaces_black_with_the_measured_paper_tone() {
        let ring = pixels(32, OCR_NORMAL, "ring");
        for frame in 0..48 {
            let mark = pixels_at(32, OCR_WAIT, "ring", frame);
            let mut white = 0;
            for (&v, &base) in mark.iter().zip(&ring) {
                if base == 0xff00_0000 {
                    let [_, r, g, b] = v.to_be_bytes();
                    assert!(r == g && r <= 246 && b <= 243);
                    white += usize::from(v == 0xfff6_f6f3);
                } else if base >> 24 == base & 255 {
                    assert_eq!(v, base);
                }
            }
            assert!(white > 0, "missing arc in frame {frame}");
        }
    }

    #[test]
    fn small_busy_arc_advances_evenly_across_pixel_boundaries() {
        let ring = pixels(32, OCR_NORMAL, "ring");
        let angles: Vec<_> = (0..48)
            .map(|phase| {
                let arc = pixels_at(32, OCR_WAIT, "ring", phase);
                let (mut x, mut y) = (0., 0.);
                for (i, (&a, &r)) in arc.iter().zip(&ring).enumerate() {
                    let light = f32::from(a.to_be_bytes()[2]) - f32::from(r.to_be_bytes()[2]);
                    x += light * ((i % 32) as f32 - 16. + SMALL_X);
                    y += light * ((i / 32) as f32 - 16. + SMALL_Y);
                }
                y.atan2(x)
            })
            .collect();
        // Measure the visible white sector, including the wrap to zero.
        // The first turn advances by one phase and subsequent turns by two.
        for (first, stride) in [(0, 1), (1, 2)] {
            for i in (first..48).step_by(stride) {
                let step = (angles[(i + stride) % 48] - angles[i])
                    .rem_euclid(TAU)
                    .to_degrees();
                assert!(
                    (step - 7.5 * stride as f32).abs() < 5.0 * stride as f32,
                    "phase {i}: {step}"
                );
            }
        }
    }

    #[test]
    fn busy_ring_has_one_clockwise_gap_and_a_fixed_hotspot() {
        for side in [32, 40, 48, 56, 64, 80, 96] {
            let ring = pixels(side, OCR_NORMAL, "ring");
            let center = side / 2;
            let mut previous = None;
            for frame in 0..48 {
                let marker = pixels_at(side, OCR_WAIT, "ring", frame);
                assert_eq!(marker, pixels_at(side, OCR_APPSTARTING, "ring", frame));
                let (mut x, mut y) = (0., 0.);
                for (i, (&v, &base)) in marker.iter().zip(&ring).enumerate() {
                    let [a, r, g, b] = v.to_be_bytes();
                    assert!(r.max(g).max(b) <= a);
                    assert_eq!(v >> 24, base >> 24);
                    let weight = f32::from(g) - f32::from(base.to_be_bytes()[2]);
                    x += weight * ((i % side) as f32 - center as f32);
                    y += weight * ((i / side) as f32 - center as f32);
                }
                assert_eq!(marker[center * side + center], 0);
                let angle = y.atan2(x);
                let expected = Gap::HALF - FRAC_PI_2 + f32::from(frame) * TAU / 48.;
                assert!((angle - expected).cos() > 0.94);
                if let Some((old_x, old_y)) = previous {
                    assert!(old_x * y > old_y * x, "{frame} at {side} px");
                }
                previous = Some((x, y));
            }
        }
    }

    #[test]
    fn busy_roles_share_an_eight_hundred_ms_cycle_at_every_frame_rate() {
        let now = Instant::now();
        for hz in [30, 60, 120, 144] {
            let mut clock = BusyClock::default();
            for i in 0..=hz * 4 {
                let id = if i < hz { OCR_WAIT } else { OCR_APPSTARTING };
                let elapsed = Duration::from_secs_f64(i as f64 / hz as f64);
                let phase = clock.sample(id, now + elapsed);
                let steady = elapsed >= Duration::from_millis(895);
                let start = if steady { 0.095 } else { 0.09 };
                let expected = ((i as f64 / hz as f64 - start) * 60.).max(0.);
                let delta = (f64::from(phase) - expected + 24.).rem_euclid(48.) - 24.;
                let half_step = if steady { 1. } else { 0.5 };
                assert!(delta.abs() <= half_step + 0.00001, "{i} at {hz} Hz");
                if steady {
                    assert_eq!(phase % 2, 1);
                    assert_eq!(
                        phase,
                        BusyClock::phase(elapsed + Duration::from_millis(800))
                    );
                }
            }
            assert_eq!(clock.sample(OCR_NORMAL, now + Duration::from_secs(5)), 0);
            assert_eq!(clock.sample(OCR_WAIT, now + Duration::from_secs(6)), 0);
        }
    }

    #[test]
    fn busy_transition_never_reverses_or_restarts_at_a_role_change() {
        let now = Instant::now();
        let mut clock = BusyClock::default();
        let mut previous = 0;
        let mut updates = 0;
        for ms in 0..=1695 {
            let id = if ms < 1030 { OCR_WAIT } else { OCR_APPSTARTING };
            let phase = clock.sample(id, now + Duration::from_millis(ms));
            let step = (phase + 48 - previous) % 48;
            if ms <= 895 {
                assert!(step <= 1, "unexpected jump at {ms} ms");
            } else if step != 0 {
                assert_eq!(step, 2, "unexpected steady step at {ms} ms");
                updates += 1;
            }
            match ms {
                90 | 894 => assert_eq!(phase, 0),
                110 => assert_eq!(phase, 1),
                125 => assert_eq!(phase, 2),
                895 | 928 | 1695 => assert_eq!(phase, 1),
                929 => assert_eq!(phase, 3),
                _ => {}
            }
            previous = phase;
        }
        assert_eq!(updates, 24);
    }

    #[test]
    fn ibeam_stem_caps_and_translucent_backing() {
        let beam = pixels(32, OCR_IBEAM, "ring");
        let c = 16 * 32 + 16;
        for (i, &pixel) in beam.iter().enumerate() {
            let (x, y) = ((i % 32) as i32 - 16, (i / 32) as i32 - 16);
            let stem = (-1..=0).contains(&x) && (-10..=9).contains(&y);
            let cap = (-3..=3).contains(&x) && matches!(y, -10 | -9 | 8 | 9);
            assert_eq!(pixel == 0xff05_0505, stem || cap, "at {x},{y}");
        }
        assert_eq!(beam[c - 2], 0);
        assert_eq!(beam[c + 1], 0xbaba_baba);
        assert_eq!(beam[c + 11 * 32], 0);
        assert!((150..190).contains(&(beam[c - 10 * 32 - 4] >> 24)));
        for y in [-9, 9] {
            let row = (c as i32 + y * 32) as usize;
            assert_eq!(beam[row - 2 * 32 - 3], 0);
            assert_eq!(beam[row + 32 - 3], 0xbaba_baba);
            assert_eq!(beam[row + 32 - 4], 0);
            assert!((150..=170).contains(&(beam[row + 32 + 3] >> 24)));
        }
    }

    #[test]
    fn links_fill_the_ring_at_the_same_hotspot() {
        let c = 16 * 32 + 16;
        let link = pixels(32, OCR_HAND, "ring");
        let ring = pixels(32, OCR_NORMAL, "ring");
        assert!(link[c - 4..=c + 4].iter().all(|&v| v == 0xff05_0505));
        for (i, &v) in link.iter().enumerate() {
            let (x, y) = ((i % 32) as i32 - 16, (i / 32) as i32 - 16);
            if x * x + y * y >= 16 {
                assert_eq!(v >> 24, ring[i] >> 24);
            }
        }
    }

    #[test]
    fn crosshair_has_two_pixel_strokes_and_square_ends() {
        let cross = pixels(32, OCR_CROSS, "ring");
        let bar = |x, y| (-9..=8).contains(&x) && (-1..=0).contains(&y);
        for (i, &v) in cross.iter().enumerate() {
            let (x, y) = ((i % 32) as i32 - 16, (i / 32) as i32 - 16);
            assert_eq!(v == 0xff05_0505, bar(x, y) || bar(y, x));
        }
    }

    #[test]
    fn forbidden_marker_has_a_red_circle_and_descending_slash() {
        let no = pixels(32, OCR_NO, "ring");
        let c = 16 * 32 + 16;
        for i in [c - 8, c + 6, c, c - 3 * 33, c + 3 * 33] {
            assert_eq!(no[i], 0xffd9_3a2b);
        }
        assert_eq!(no[c - 3 * 31], 0);
        assert_eq!(no[c + 3 * 31], 0);
    }

    #[test]
    fn arrow_heads_are_filled_and_follow_the_resize_axis() {
        let c = 16 * 32 + 16;
        for (id, axis, perpendicular) in [
            (OCR_SIZEWE, 8, 8 * 32),
            (OCR_SIZENS, 8 * 32, 8),
            (OCR_SIZENWSE, 6 * 33, 6 * 31),
            (OCR_SIZENESW, 6 * 31, 6 * 33),
        ] {
            let image = pixels(32, id, "ring");
            for i in [c, c - axis, c + axis] {
                assert_eq!(image[i], 0xff05_0505);
            }
            assert_eq!(image[c + perpendicular], 0);
            assert_eq!(image[c - perpendicular], 0);
        }
        let all = pixels(32, OCR_SIZEALL, "ring");
        for i in [c - 8, c + 8, c - 8 * 32, c + 8 * 32] {
            assert_eq!(all[i], 0xff05_0505);
        }
    }
}
