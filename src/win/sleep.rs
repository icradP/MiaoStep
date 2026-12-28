// SPDX-License-Identifier: AGPL-3.0-only
//! Letters rise from behind the head. A short vertical runway turns the
//! entire stream toward free space, without moving the head or the hotspot.
use super::{Bounds, POINT, Screen, composite};
use crate::{
    Scene, fx,
    pose::{Vec2, vec2},
    raster::smooth,
};

#[derive(Default)]
pub(super) struct Layer {
    ink: Vec<u32>,
    left: bool,
    locked: Option<(usize, usize)>,
    offset: Vec2,
    release: f32,
    lift: f32,
}

pub(super) struct Drift {
    pub head: (f32, f32),
    pub long_hair: bool,
    pub amount: f32,
    pub time: f32,
}

impl crate::Scene {
    // Character-only clips have no pointer and use an unclipped square.
    // Keep the same occlusion, scale and letter paths as desktop frames.
    pub(crate) fn stationary_letters(&self, pet: &mut [u32], n: usize, amount: f32, time: f32) {
        let screen = Screen {
            rect: windows_sys::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: n as i32,
                bottom: n as i32,
            },
            n,
        };
        let body = Bounds::measure(pet, n);
        Layer::default().paint(
            &screen,
            POINT::default(),
            body,
            pet,
            None,
            Drift {
                head: self.render.head_pos,
                long_hair: self.cats[self.index].style == crate::cat::Style::Columbia,
                amount,
                time,
            },
        );
    }
}

impl Layer {
    // Lowest opaque pixel in the narrow strip under the moving chin.
    fn chin(n: usize, body: Bounds, pet: &[u32], column: i32) -> Option<i32> {
        let radius = (n as f32 / 152.).round().max(1.) as i32;
        let left = (column - radius).max(body.left);
        let right = (column + radius + 1).min(body.right);
        (body.top..body.bottom).rev().find(|&y| {
            let row = &pet[y as usize * n..];
            (left..right).any(|x| row[x as usize] >> 24 > 200)
        })
    }

    // Derive the anchor from the curled, unadorned silhouette. Fur, braids
    // and the tail change its centre, and a nudge changes the ground gap.
    fn anchor(n: usize, body: Bounds, pet: &[u32], hot: (u32, u32)) -> Vec2 {
        let mut mass = 0;
        let mut total = (0, 0);
        for y in body.top..body.bottom {
            let row = &pet[y as usize * n..];
            for x in body.left..body.right {
                if row[x as usize] >> 24 > 200 {
                    mass += 1;
                    total.0 += x;
                    total.1 += y;
                }
            }
        }
        if mass == 0 {
            return Vec2::ZERO;
        }
        let scale = n as f32 / 152.;
        let hot = vec2(hot.0 as f32, hot.1 as f32);
        let centre = vec2(total.0 as f32, total.1 as f32) / mass as f32;
        // Normal-pointer recordings at 200% DPI, in logical px.
        let diff = vec2(15.5, -18.) - (centre - hot) / scale;
        let dx = diff.x.clamp(-10., 10.);
        let mut dy = diff.y.clamp(-4., 4.);
        // Keep the hollow centre of the click ring clear even when a
        // larger head or an accessory extends below the usual chin line.
        let column = (hot.x - dx * scale).round() as i32;
        if let Some(y) = Self::chin(n, body, pet, column) {
            // Leave room for the low point of the breathing cycle.
            let gap = (hot.y - y as f32) / scale;
            if gap - dy < 1.5 {
                dy = gap - 2.;
            }
        }
        vec2(dx, dy.max(-2.25))
    }

    // This offset is visual only. Leave the ground, pose and actual
    // pointer alone, and finish releasing it before a new paw lands.
    pub(super) fn settle(
        &mut self,
        scene: &Scene,
        n: usize,
        body: Bounds,
        pet: &[u32],
        dt: f32,
    ) -> (i32, i32) {
        let sleep = scene.motion.effects.sleep;
        let cfg = &scene.motion.settings;
        let waking = scene.motion.waking_from_nudge() && cfg.reposition && cfg.sit;
        if sleep > 0. && cfg.reposition && cfg.sit {
            let key = (scene.index, n);
            // Freeze at full sleep so a breath or a pixel of hand tremor
            // never pulls the sleeping cat along with the cursor.
            if self.locked != Some(key) || sleep < 1. {
                self.offset = Self::anchor(n, body, pet, scene.hot) * sleep;
                self.locked = (sleep >= 1.).then_some(key);
            }
            self.release = 0.;
        } else {
            self.locked = None;
            if self.offset == Vec2::ZERO && !waking {
                self.lift = 0.;
                return (0, 0);
            }
            self.release = (self.release + dt * cfg.click_speed.max(1.) / 0.15).min(1.);
            // A leap across the pointer or a queued strike already has
            // its own placement. Do not carry the old sleeping flank over.
            if self.release >= 1.
                || (!waking && scene.hot.0 > n as u32 / 2)
                || scene.motion.rolling_from_sleep()
                || scene.motion.effects.impact > 0.
            {
                self.offset = Vec2::ZERO;
            }
        }
        let weight =
            n as f32 / 152. * (1. - smooth(self.release)) * (1. - scene.motion.top_reach());
        let x = (self.offset.x * weight).round() as i32;
        let y = (self.offset.y * weight).round() as i32;
        if (waking || (0. < sleep && sleep < 1. && cfg.reposition && cfg.sit))
            && scene.motion.top_reach() == 0.
            && !scene.motion.needs_clearance()
        {
            // A nudge can put the real pointer directly under the chin
            // before the chase spring has caught up. Relax as it rises.
            let (u, v) = scene.motion.chased(0, 0);
            let col = scene.hot.0 as i32 - u - x;
            let row = scene.hot.1 as i32 - v - y;
            let scale = n as f32 / 152.;
            let need = Self::chin(n, body, pet, col).map_or(0., |bottom| {
                ((bottom - row) as f32 / scale + 1.).clamp(0., 5.)
            });
            self.lift = need.clamp(self.lift - 24. * dt, self.lift + 2.5);
            (x, y - (self.lift * scale).round() as i32)
        } else {
            self.lift = 0.;
            (x, y)
        }
    }

    pub(super) fn paint(
        &mut self,
        screen: &Screen,
        at: POINT,
        body: Bounds,
        pet: &mut [u32],
        lane: Option<Bounds>,
        drift: Drift,
    ) {
        let n = screen.n;
        let s = n as f32 / 190.;
        let r = screen.rect;
        let pad = (n as i32 / 60).clamp(1, 6);
        // Coordinates of the usable part of the local bitmap, also when
        // its transparent margins straddle a monitor seam.
        let l = (r.left + pad - at.x).max(0);
        let t = (r.top + pad - at.y).max(0);
        let w = (r.right - pad - at.x).min(n as i32);
        let b = (r.bottom - pad - at.y).min(n as i32);
        let (x, y) = drift.head;
        // Do not change sides repeatedly as the head bobs by one pixel.
        let right = w as f32 - x;
        let left = x - l as f32;
        if right < 43. * s && left > right + 6. * s {
            self.left = true;
        } else if right > 53. * s || left < 43. * s && right > left + 6. * s {
            self.left = false;
        }
        let side = if self.left { -1. } else { 1. };
        let wall = if self.left { l } else { w } as f32;
        let ceiling = lane
            .filter(|a| body.top + at.y >= a.bottom)
            .map_or(t, |a| t.max(a.bottom - at.y)) as f32;
        let top = (y - 36. * s).min(body.top as f32 - 11. * s);
        let near_top = smooth((ceiling + 12. * s - top) / (9. * s));
        let from = vec2(x + 20. * side * s, top + 24. * s);
        let to = vec2(x + 28. * side * s, top);
        // Keep short-haired cats' letters above the ear, independent of
        // the tail. Columbia's long hair can obscure that entire path.
        let mut reach_limit = 29. * s;
        if drift.long_hair {
            let extent = if self.left {
                x - body.left as f32
            } else {
                body.right as f32 - x
            };
            reach_limit = reach_limit.max(extent + 7. * s);
        }
        let reach = (side * (wall - x) - 12. * s).clamp(0., reach_limit);
        let end = vec2(
            x + side * reach,
            (y - 33. * s).clamp(ceiling + 4. * s, ceiling + 18. * s),
        );
        let start = vec2(x + side * (reach - 8. * s), end.y + 24. * s);
        self.ink.resize(n * n, 0);
        self.ink.fill(0);
        fx::letters(
            &mut self.ink,
            n,
            drift.time,
            drift.amount,
            from.lerp(start, near_top),
            to.lerp(end, near_top),
            near_top,
        );
        for row in t..b {
            for col in l..w {
                let i = (row as usize) * n + col as usize;
                if self.ink[i] == 0 || pet[i] >> 24 >= 200 {
                    continue;
                }
                if lane.is_some_and(|a| {
                    (a.left..a.right).contains(&(at.x + col))
                        && (a.top..a.bottom).contains(&(at.y + row))
                }) {
                    continue;
                }
                pet[i] = composite::over(pet[i], self.ink[i]);
            }
        }
    }
}
