// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{motion::GROUND_HEIGHT, raster::smooth};
use std::collections::BTreeSet;
use std::f32::consts::TAU;

pub(crate) const TILE: usize = 256;
pub(crate) const DENSITY: usize = if cfg!(target_os = "macos") { 2 } else { 1 };
pub(crate) const PEN: usize = 104 * DENSITY;
pub(crate) const HOT: (u32, u32) = ((52 * DENSITY) as u32, (78 * DENSITY) as u32);

pub(crate) struct Tile {
    pub pixels: Vec<u32>,
    pub revision: u64,
    pub(super) segments: Vec<usize>,
}

fn grain(x: i32, y: i32) -> f32 {
    let mut m = (x as u32).wrapping_mul(0x9e3779b9) ^ (y as u32).wrapping_mul(0x85ebca6b);
    m ^= m >> 16;
    m = m.wrapping_mul(0x7feb352d);
    (m >> 24) as f32 / 255.
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let alpha = (a.clamp(0., 1.) * 255.).round();
    let c = |x: f32| (x.clamp(0., 1.) * alpha).round() as u8;
    u32::from_be_bytes([alpha as u8, c(r), c(g), c(b)])
}

// Compare in unprojected floor coordinates. A circular nib leaves a
// shallow ellipse. Grain is fixed to the floor, never to the frame clock.
fn dust(p: Vec2, line: Segment, seed: f32) -> u32 {
    let q = desk(p);
    let d = (line.closest(q) - q).length();
    let nib = NIB + 1.85 * (seed - 0.5);
    let core = 1. - smooth((d - nib + 1.) / 1.8);
    let rim = 1. - smooth((d - nib - 0.45) / 2.25);
    let fleck = if seed > 0.923 && d < NIB * 1.6 {
        0.46
    } else {
        0.
    };
    let fill = (core * (0.76 + 0.24 * seed)).max(fleck);
    let white = rgba(1., 0.994, 0.96, fill);
    let edge = rgba(0.12, 0.16, 0.2, rim * 0.38);
    crate::yarn::over(white, edge)
}

impl Chalk {
    // Only touch the tiles under this segment. Splitting a fast diagonal
    // into short spans avoids allocating the empty corners of its AABB.
    pub(super) fn paint(&mut self, line: Segment, id: usize) -> bool {
        let density = DENSITY as f32;
        let count = ((line.b - line.a).length() * density / 40.).ceil().max(1.) as usize;
        let mut boxes = Vec::with_capacity(count);
        let mut fresh = BTreeSet::new();
        let step = TILE as i32;
        for i in 0..count {
            let a = line.a.lerp(line.b, i as f32 / count as f32);
            let b = line.a.lerp(line.b, (i + 1) as f32 / count as f32);
            let x0 = ((a.x.min(b.x) - 8.) * density).floor() as i32;
            let x1 = ((a.x.max(b.x) + 8.) * density).ceil() as i32;
            let y0 = ((a.y.min(b.y) - 4.) * density).floor() as i32;
            let y1 = ((a.y.max(b.y) + 4.) * density).ceil() as i32;
            for ty in y0.div_euclid(step)..=y1.div_euclid(step) {
                for tx in x0.div_euclid(step)..=x1.div_euclid(step) {
                    if !self.tiles.contains_key(&(tx, ty)) {
                        fresh.insert((tx, ty));
                    }
                    boxes.push((tx, ty, x0, x1, y0, y1));
                }
            }
        }
        if self.tiles.len() + fresh.len() > MAX_TILES {
            return false;
        }
        let line = line.on_desk();
        for (tx, ty, x0, x1, y0, y1) in boxes {
            let tile = self.tiles.entry((tx, ty)).or_insert_with(|| Tile {
                pixels: vec![0; TILE * TILE],
                revision: 0,
                segments: vec![],
            });
            if tile.segments.last() != Some(&id) {
                tile.segments.push(id);
            }
            let left = tx * step;
            let top = ty * step;
            for y in y0.max(top)..y1.min(top + step) {
                for x in x0.max(left)..x1.min(left + step) {
                    let q = vec2(x as f32 + 0.5, y as f32 + 0.5) / density;
                    let v = dust(q, line, grain(x, y));
                    let pixel = &mut tile.pixels[((y - top) * step + x - left) as usize];
                    if (v & 255, v >> 24) > (*pixel & 255, *pixel >> 24) {
                        *pixel = v;
                    }
                }
            }
            tile.revision = self.revision.wrapping_add(1);
        }
        true
    }

    // Project a tilted cylinder, including its round near cap. Keep the
    // lower rim on the exact OS hotspot as the chalk leans into a turn.
    pub(super) fn update_pen(&mut self) {
        let index = (self.direction.y.atan2(self.direction.x) * 96. / TAU).round() as i32;
        let key = (index, self.drawing);
        if self.pen_key == Some(key) {
            return;
        }
        self.pen_key = Some(key);
        self.pen_revision = self.pen_revision.wrapping_add(1);
        let (sy, cx) = (index as f32 * TAU / 96.).sin_cos();
        let (up, flat) = if self.drawing { 0.69_f32 } else { 0.86_f32 }.sin_cos();
        let dir = vec2(cx, sy);
        let axis = project(dir * flat) - vec2(0., up * GROUND_HEIGHT);
        let z = sy * flat * GROUND_HEIGHT + up * GROUND_Y;
        let unit = axis.normalize_or_zero();
        let cross = vec2(-unit.y, unit.x);
        let len = axis.length() * 48.;
        let r = 5.6;
        let root = -project(dir * (r * up)) - vec2(0., flat * r * GROUND_HEIGHT);
        let shadow = Segment {
            a: Vec2::ZERO,
            b: project(dir * (48. * flat - r * up)) + vec2(2., 1.),
        };
        self.pen.resize(PEN * PEN, 0);
        for (i, px) in self.pen.iter_mut().enumerate() {
            let p = vec2(
                (i % PEN) as f32 + 0.5 - HOT.0 as f32,
                (i / PEN) as f32 + 0.5 - HOT.1 as f32,
            ) / DENSITY as f32;
            let t = (p - root).dot(unit);
            let offset = (p - root).dot(cross);
            let side = offset / r;
            let arc = (1. - side * side).max(0.).sqrt();
            let end = arc * r * z.abs();
            let edge = (r - offset.abs()).min(t + end).min(len + end - t);
            let d = (shadow.closest(p) - p).length();
            let mut ink = rgba(0.08, 0.11, 0.15, (1. - smooth(d / 8.)) * 0.36);
            if edge > -1.3 {
                let axial = t + r * z * arc;
                let cap = axial > len || axial < 0.;
                let grain = grain((i % PEN) as i32, (i / PEN) as i32) - 0.5;
                let shade = if cap {
                    0.91 + 0.065 * side
                } else {
                    0.78 + 0.21 * arc - 0.085 * side * unit.x
                };
                let band = axial / len;
                let color = if (0.54..0.815).contains(&band) {
                    if (0.572..0.606).contains(&band) || (0.758..0.79).contains(&band) {
                        [0.63, 0.39, 0.12]
                    } else {
                        [1., 0.79, 0.35]
                    }
                } else {
                    [1., 0.996, 0.967]
                };
                let k = shade + grain * 0.065;
                let fill = rgba(
                    color[0] * k,
                    color[1] * k,
                    color[2] * k,
                    smooth(edge + 0.45),
                );
                let stroke = rgba(0.17, 0.16, 0.15, smooth(edge + 1.32) * 0.88);
                ink = crate::yarn::over(fill, crate::yarn::over(stroke, ink));
            }
            *px = ink;
        }
    }
}
