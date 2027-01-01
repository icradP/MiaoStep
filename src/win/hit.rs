// SPDX-License-Identifier: AGPL-3.0-only
//! Nonactivating, shaped native input windows for parked mode. An alpha
//! of zero lets Windows route the original press to the underlying app.
//! The existing raw input path remains the sole driver of the simulation.
use super::*;

#[derive(Default)]
pub(super) struct Targets {
    cat: Option<Pet>,
    balls: Vec<(Pet, POINT, f32)>,
    circle: Vec<u32>,
}

impl Targets {
    pub(super) fn clear(&mut self) {
        self.cat = None;
        self.balls.clear();
    }

    pub(super) fn present(
        &mut self,
        engine: &Engine,
        at: POINT,
        n: usize,
        scale: f32,
    ) -> Result<(), String> {
        let mask = &engine.silhouette.pixels;
        if mask.is_empty() {
            self.cat = None;
        } else {
            let panel = match &mut self.cat {
                Some(p) => p,
                slot => slot.insert(Pet::window(n, true)?),
            };
            panel.draw(at, mask, n, true)?;
        }
        self.balls.truncate(engine.toys.balls.len());
        for (i, ball) in engine.toys.balls.iter().enumerate() {
            let (p, r) = ball.circle();
            let radius = r * scale;
            let half = radius.ceil() as i32;
            let size = (2 * half) as usize;
            let origin = POINT {
                x: (p.x * scale).round() as i32 - half,
                y: (p.y * scale).round() as i32 - half,
            };
            if i == self.balls.len() {
                self.balls.push((Pet::window(size, true)?, origin, 0.));
            }
            let (panel, old, previous) = &mut self.balls[i];
            if panel.visible
                && *previous == radius
                && panel.last_foreground == unsafe { GetForegroundWindow() }
            {
                // A rolling ball changes texture every frame, but its native
                // hit circle only translates. Keep the existing alpha mask.
                if old.x != origin.x || old.y != origin.y {
                    panel.move_to(origin)?;
                    *old = origin;
                }
                continue;
            }
            self.circle.resize(size * size, 0);
            for (idx, px) in self.circle.iter_mut().enumerate() {
                let x = (idx % size) as f32 + 0.5 - half as f32;
                let y = (idx / size) as f32 + 0.5 - half as f32;
                *px = if x * x + y * y <= radius * radius {
                    0x01000000
                } else {
                    0
                };
            }
            panel.draw(origin, &self.circle, size, true)?;
            *old = origin;
            *previous = radius;
        }
        Ok(())
    }
}
