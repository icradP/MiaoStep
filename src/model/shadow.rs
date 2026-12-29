// SPDX-License-Identifier: AGPL-3.0-only
//! Soft contact shadows on the desk plane. The final overlay is separate
//! from the silhouette used for screen placement, the paw and the handle.
use super::V;
use crate::raster::smooth;

#[derive(Default)]
pub(super) struct Shadow {
    mask: Vec<u8>,
    n: usize,
    scale: f32,
    origin: (f32, f32),
    shift: f32,
    pitch: (f32, f32),
    radius: f32,
    opacity: f32,
    rows: (usize, usize),
    dirty: (usize, usize),
}

impl Shadow {
    pub(super) fn projection(&self) -> ((f32, f32), f32, f32) {
        (self.pitch, self.scale, self.shift)
    }

    pub(super) fn contact(&self, pixels: &mut [u32], n: usize, flight: f32) {
        if self.opacity <= 0. || self.n != n {
            return;
        }
        let center = crate::pose::vec2(self.origin.0, self.origin.1 - self.shift * self.scale);
        crate::fx::ground_contact(
            pixels,
            n,
            center,
            34. * self.scale * self.radius,
            (self.opacity / 41.).min(1.3) * (1. - flight.clamp(0., 1.)),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn reset(
        &mut self,
        n: usize,
        scale: f32,
        origin: (f32, f32),
        shift: f32,
        pitch: (f32, f32),
        size: f32,
        opacity: f32,
    ) {
        let len = n * n;
        if self.mask.len() != len {
            self.mask.clear();
            self.mask.resize(len, 0);
        } else if self.dirty.0 < self.dirty.1 {
            let start = (self.dirty.0 * self.n).min(len);
            let end = (self.dirty.1 * self.n).min(len);
            if start < end {
                self.mask[start..end].fill(0);
            }
        }
        self.n = n;
        self.scale = scale;
        self.origin = origin;
        self.shift = shift;
        self.pitch = pitch;
        self.radius = size;
        self.opacity = opacity;
        self.rows = (n, 0);
        self.dirty = (n, 0);
    }

    pub(super) fn cast(&mut self, position: V, radius: f32, weight: f32) {
        if self.opacity <= 0. {
            return;
        }
        // Undo the camera pitch to recover depth, then bring this point
        // down to y=0 in world coordinates and project it a second time.
        let (sin, cos) = self.pitch;
        let depth = cos * position.z - sin * (position.y - self.shift);
        let height = sin * position.z + cos * (position.y - self.shift);
        let s = self.scale;
        let x = self.origin.0 + (position.x + height * 0.15) * s - 0.5;
        let y = self.origin.1 + (depth * sin - self.shift) * s - 0.5;
        let blur = (height - radius).clamp(0., 54.) * 0.075;
        let rx = ((radius + blur) * s * self.radius).max(1.);
        let ry = (rx * sin * 0.93 + 0.5 * s).max(0.7);
        let alpha = self.opacity * weight * (1. - 0.10 * blur);
        let soft = 1.35;
        let left = (x - rx).max(0.) as usize;
        let right = self.n.min((x + rx).ceil() as usize);
        let top = self.n.min((y - ry).max(0.) as usize);
        let bottom = self.n.min((y + ry).ceil() as usize);
        if top >= bottom || left >= right {
            return;
        }
        self.rows.0 = self.rows.0.min(top);
        self.rows.1 = self.rows.1.max(bottom);
        self.dirty.0 = self.dirty.0.min(top);
        self.dirty.1 = self.dirty.1.max(bottom);
        for j in top..bottom {
            let row = &mut self.mask[j * self.n + left..j * self.n + right];
            let room = 1. - ((j as f32 - y) / ry).powi(2);
            for (i, a) in row.iter_mut().enumerate() {
                let edge = room - (((left + i) as f32 - x) / rx).powi(2);
                if edge > 0. {
                    // Keep overlaps as a single shadow, even on a curled tail.
                    *a = (*a).max((alpha * smooth(edge * soft) + 0.5) as u8);
                }
            }
        }
    }

    pub(super) fn paint(
        &mut self,
        pixels: &mut [u32],
        delta: (i32, i32),
        visible: impl Fn(i32, i32) -> bool,
    ) {
        let n = self.n;
        if self.opacity <= 0. || n == 0 || pixels.len() != n * n {
            return;
        }
        // The projection belongs to this frame only. A subsequent placement
        // of an already-composited preview must not darken it a second time.
        let (top, bottom) = std::mem::take(&mut self.rows);
        for j in top..bottom {
            let row = j as i32 - delta.1;
            if !(0..n as i32).contains(&row) {
                continue;
            }
            let base = row as usize * n;
            for (i, &a) in self.mask[j * n..(j + 1) * n].iter().enumerate() {
                if a == 0 {
                    continue;
                }
                let col = i as i32 - delta.0;
                if !(0..n as i32).contains(&col) || !visible(col, row) {
                    continue;
                }
                let ink = &mut pixels[base + col as usize];
                // The destination is premultiplied. Behind it, pure
                // black adds only opacity, never RGB.
                let extra = (u32::from(a) * (255 - (*ink >> 24)) + 127) / 255;
                *ink += extra << 24;
            }
        }
    }
}
