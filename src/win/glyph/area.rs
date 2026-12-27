// SPDX-License-Identifier: AGPL-3.0-only
//! Pixel coverage at a resize-arrow edge. The white backing still uses
//! distance, but the triangle tip and both edges may share one ink pixel.
use super::*;

#[derive(Clone, Copy)]
struct Polygon {
    // Each of three half-plane cuts can add at most one vertex to a square.
    points: [(f32, f32); 7],
    len: usize,
}

impl Polygon {
    fn pixel(diagonal: bool, scale: f32) -> Self {
        let r = if diagonal { FRAC_1_SQRT_2 } else { 0.5 } / scale;
        let mut points = [(0., 0.); 7];
        points[..4].copy_from_slice(&if diagonal {
            [(-r, 0.), (0., -r), (r, 0.), (0., r)]
        } else {
            [(-r, -r), (r, -r), (r, r), (-r, r)]
        });
        Self { points, len: 4 }
    }

    fn push(&mut self, pt: (f32, f32)) {
        self.points[self.len] = pt;
        self.len += 1;
    }

    // Sutherland-Hodgman clipping, in coordinates relative to the pixel
    // center to retain precision with small pixels on very large monitors.
    fn clip(self, a: f32, b: f32, edge: f32) -> Self {
        if self.len == 0 {
            return self;
        }
        let mut out = Self {
            points: [(0., 0.); 7],
            len: 0,
        };
        let distance = |(x, y)| a * x + b * y - edge;
        let mut prev = self.points[self.len - 1];
        let mut d = distance(prev);
        for &p in &self.points[..self.len] {
            let q = distance(p);
            if (d > 0.) != (q > 0.) {
                let t = d / (d - q);
                out.push((prev.0 + (p.0 - prev.0) * t, prev.1 + (p.1 - prev.1) * t));
            }
            if q <= 0. {
                out.push(p);
            }
            prev = p;
            d = q;
        }
        out
    }

    fn area(self) -> f32 {
        if self.len < 3 {
            return 0.;
        }
        let mut prev = self.points[self.len - 1];
        let mut sum = 0.;
        for &p in &self.points[..self.len] {
            sum += prev.0 * p.1 - prev.1 * p.0;
            prev = p;
        }
        sum.abs() * 0.5
    }
}

// The shaft stops exactly at the base of the triangle, so its clipped
// area can be added to that of the head without double counting.
pub(super) fn arrow(x: f32, y: f32, id: u32, scale: f32) -> Option<(f32, f32)> {
    let (x, y, tip, base, wing, half, diagonal) = match id {
        OCR_SIZEWE => (x, y, 21.5, 11.5, 7.5, 1.5, false),
        OCR_SIZENS => (y, x, 21.5, 11.5, 7.5, 1.5, false),
        OCR_SIZEALL => (
            x.abs().max(y.abs()),
            x.abs().min(y.abs()),
            20.5,
            12.5,
            6.5,
            1.5,
            false,
        ),
        OCR_SIZENWSE | OCR_SIZENESW => {
            let y = if id == OCR_SIZENWSE { y } else { -y };
            (
                (x + y) * FRAC_1_SQRT_2,
                (x - y) * FRAC_1_SQRT_2,
                21.76,
                11.52,
                7.68,
                1.792,
                true,
            )
        }
        _ => return None,
    };
    let (x, y) = (x.abs(), y.abs());
    let d = arrows(x, y, tip, base, wing, half);
    if d.abs() * scale >= FRAC_1_SQRT_2 {
        return Some((d, if d < 0. { 1. } else { 0. }));
    }
    if id == OCR_SIZEALL && x < base - 2. {
        let bar = |v: f32| (0.5 + (half - v) * scale).clamp(0., 1.);
        return Some((d, 1. - (1. - bar(x)) * (1. - bar(y))));
    }
    let pixel = Polygon::pixel(diagonal, scale);
    let shaft = pixel
        .clip(1., 0., base - x)
        .clip(0., 1., half - y)
        .clip(0., -1., half + y);
    let slope = wing / (tip - base);
    let height = (tip - x) * slope;
    let head = pixel
        .clip(-1., 0., x - base)
        .clip(slope, 1., height - y)
        .clip(slope, -1., height + y);
    Some((
        d,
        ((head.area() + shaft.area()) * scale * scale).clamp(0., 1.),
    ))
}
