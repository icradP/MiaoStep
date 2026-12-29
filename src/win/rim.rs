// SPDX-License-Identifier: AGPL-3.0-only
//! Near the top edge the pointer stays at the true click location while
//! the animal reaches up with one forepaw from a lower, visible position.
use super::{Bounds, OCR_HAND, OCR_IBEAM, OCR_NORMAL, POINT, Placement, Scene, Screen, composite};
use crate::{
    pose::{Vec2, vec2},
    raster::smooth,
};

// The handle is independent of the paw once the animal lies down.
// Keep its tilt and the last body correction while the paw returns.
#[derive(Default)]
pub(super) struct Release {
    amount: f32,
    swing: f32,
    shift: Vec2,
    floor: f32,
}

impl Release {
    fn advance(&mut self, scene: &Scene, reach: f32, same_wall: bool, dt: f32) {
        let age = scene.motion.guide_age();
        let cfg = &scene.motion.settings;
        let before = cfg.edge_fold_s * 0.42;
        if reach <= 0.01 || (!same_wall && age < -before) {
            *self = Self::default();
        } else if age < -before {
            // A small nudge can wake the cat without leaving the top.
            let last = self.amount;
            self.amount = (self.amount - dt / 0.14).max(0.);
            if last > 0. {
                self.shift *= self.amount / last;
            }
        } else {
            self.amount = smooth(1. + age / before) * smooth(reach / 0.65);
            // Critically damped return. At rest the handle is vertical,
            // regardless of the cat's facing, posture or breathing phase.
            let u = 5.6 * age.max(0.) / cfg.edge_swing_s;
            self.swing = (1. + u) * (-u).exp();
        }
    }

    fn settle(
        &mut self,
        scene: &Scene,
        screen: &Screen,
        pet: &[u32],
        pt: POINT,
        at: POINT,
        b: Bounds,
    ) -> POINT {
        if self.amount == 0. {
            return at;
        }
        let n = screen.n;
        let scale = n as f32 / 152.;
        let mut count = 0usize;
        let mut center = Vec2::ZERO;
        let mut bottom = 0;
        for row in b.top..b.bottom {
            let line = &pet[row as usize * n..][..n];
            let mut ink = 0usize;
            let mut sum = 0usize;
            for (x, &v) in line
                .iter()
                .enumerate()
                .take(b.right as usize)
                .skip(b.left as usize)
            {
                if v >> 24 > 200 {
                    ink += 1;
                    sum += x;
                }
            }
            if ink > 0 {
                bottom = row;
                count += ink;
                center += vec2(sum as f32, row as f32 * ink as f32);
            }
        }
        if count == 0 {
            return at;
        }
        center = center / count as f32 + vec2((at.x - pt.x) as f32, (at.y - pt.y) as f32);
        let age = scene.motion.guide_age();
        let cfg = &scene.motion.settings;
        let r = screen.rect;
        let sleep = scene.motion.effects.sleep;
        if !cfg.reposition {
            self.shift = Vec2::ZERO;
        } else if age >= -cfg.edge_fold_s * 0.42 {
            let side = if center.x < 0. { -1. } else { 1. };
            let curl = if scene.motion.returning_to_sleep() {
                let elapsed = scene.motion.sleep_age();
                smooth((elapsed + 0.60) / 0.60) * smooth((0.48 - elapsed) / 0.38)
            } else {
                0.
            };
            let drop = (pt.y - r.top) as f32 / scale;
            let target = vec2(
                side * (35. - 2. * sleep),
                (41.5 - 7. * sleep - 3.8 * curl - drop).max(-1.),
            );
            let d = target - center / scale;
            self.shift = vec2(d.x.clamp(-9., 9.), d.y.clamp(-10., 8.)) * self.amount;
        }
        let p = POINT {
            x: (at.x + (self.shift.x * scale).round() as i32)
                .clamp(r.left - b.left, r.right - b.right),
            y: (at.y + (self.shift.y * scale).round() as i32)
                .clamp(r.top - b.top, r.bottom - b.bottom),
        };
        // The far heel projects beyond the resting paw until the
        // hindquarters are fully tucked under the belly.
        self.floor = (p.y - pt.y + bottom) as f32 - (1. - sleep) * 4. * scale;
        p
    }

    fn end(&self, mark: Vec2, held: Vec2, side: f32, scale: f32) -> Vec2 {
        let drop = self.floor - (3.5 + 7. * self.swing) * scale;
        let free = mark + vec2(side * 9. * self.swing * scale, drop.max(0.));
        held.lerp(free, self.amount)
    }
}

use super::Grip;

#[derive(Clone, Copy)]
pub(super) struct Entry {
    age: f32,
    path: Approach,
    strength: f32,
}

#[derive(Clone, Copy)]
enum Approach {
    Rise(f32),
    Corner,
    Across,
}

impl Placement {
    // Track a throw toward the top edge. A new stroke exhausts
    // its remaining time by distance, so it cannot tow the cat sideways.
    fn entry(
        &mut self,
        enabled: bool,
        pt: POINT,
        screen: &Screen,
        dt: f32,
        cfg: &crate::settings::Settings,
    ) -> Option<Entry> {
        let n = screen.n as f32;
        let r = screen.rect;
        let smooth = crate::raster::smooth;
        if let Some((old, _)) = self.previous.filter(|_| enabled) {
            let dx = (old.x - pt.x) as f32;
            let dy = (old.y - pt.y) as f32;
            let headroom = (pt.y - r.top) as f32 / n;
            let room = (pt.x - r.left).min(r.right - pt.x) as f32 / n;
            let strength = smooth((dy / n - 0.6) / 0.8)
                * smooth((0.40 - headroom) / 0.15)
                * smooth((room - 0.40) / 0.25)
                * smooth((1.4 - dx.abs() / dy.max(1.)) / 0.8);
            let corners = if cfg.reposition {
                cfg.corner_arc * smooth(cfg.follow_ms as f32 / 64.)
            } else {
                0.
            };
            let distance = n * cfg.corner_min;
            let corner = corners * smooth((0.40 - room) / 0.28) * smooth((0.24 - headroom) / 0.15);
            let up = corner * smooth((dy / distance - 0.75) / 0.85);
            let across = corner
                * smooth((dx.abs() / distance - 1.) / 1.4)
                * smooth((0.3 - (old.y - r.top) as f32 / n) / 0.2);
            if up > 0. || across > 0. {
                self.rim_entry = Some(Entry {
                    age: 0.,
                    path: if up > 0. {
                        Approach::Corner
                    } else {
                        Approach::Across
                    },
                    strength: up.max(across),
                });
            } else if strength > 0. {
                self.rim_entry = Some(Entry {
                    // On a full-height throw the head remains below the
                    // pointer a little longer before swinging to the side.
                    age: -0.12 * smooth((dy / n - 4.5) / 3.5),
                    path: Approach::Rise((dx / dy).clamp(-0.7, 0.7)),
                    strength,
                });
            } else if let Some(entry) = &mut self.rim_entry {
                if !matches!(entry.path, Approach::Rise(_)) {
                    entry.strength = entry.strength.min(corners);
                }
                entry.age += dt + dx.hypot(dy) / n * 0.5;
                if entry.age
                    > (if matches!(entry.path, Approach::Across) {
                        0.49
                    } else {
                        0.34
                    })
                    || (corners == 0. && !matches!(entry.path, Approach::Rise(_)))
                {
                    self.rim_entry = None;
                }
            }
        } else {
            self.rim_entry = None;
        }
        self.rim_entry
    }
}

impl Entry {
    // Swing sideways first, then close the remaining vertical distance.
    // Keep this transient projection out of the planted paw's feedback.
    fn approach(
        self,
        pt: POINT,
        at: POINT,
        screen: &Screen,
        bounds: Bounds,
        pet: &mut [u32],
    ) -> POINT {
        let n = screen.n as f32;
        let smooth = crate::raster::smooth;
        let r = screen.rect;
        let k = self.strength;
        let mix = |current: i32, goal: f32, weight: f32| {
            current + ((goal - current as f32) * weight).round() as i32
        };
        let Approach::Rise(tilt) = self.path else {
            // A tall tail or a loose braid must not steer the body.
            // Use the same opaque-pixel center for all skin sizes.
            let mut count = 0;
            let mut sum = 0;
            let mut horizontal = 0;
            for (i, line) in pet.chunks_exact(screen.n).enumerate() {
                for (j, &v) in line.iter().enumerate() {
                    if v >> 24 > 200 {
                        count += 1;
                        sum += i;
                        horizontal += j;
                    }
                }
            }
            if count == 0 {
                return at;
            }
            let center = sum as f32 / count as f32;
            let mut p = at;
            let mut limit = r.top - bounds.top;
            let (goal, offset, amount) = if matches!(self.path, Approach::Across) {
                // Only the outside of the silhouette can briefly cross
                // the top. Never draw into the adjacent display.
                let mut budget = count / 20;
                for (i, line) in pet.chunks_exact(screen.n).enumerate() {
                    let ink = line.iter().filter(|v| **v >> 24 > 200).count();
                    if ink > budget {
                        limit = r.top - i as i32;
                        break;
                    }
                    budget -= ink;
                }
                let landing = smooth((self.age - 0.16) / 0.17);
                (
                    0.27 - 0.125 * smooth((self.age - 0.04) / 0.11) + landing * 0.088,
                    0.24 + 0.09 * smooth((0.11 - self.age) / 0.06) - landing * 0.018,
                    k * smooth((0.49 - self.age) / 0.14),
                )
            } else {
                (0.47, 0.185, k * smooth((0.32 - self.age) / 0.32))
            };
            let side = if pt.x - r.left < r.right - pt.x {
                1.
            } else {
                -1.
            };
            let x = pt.x as f32 + side * offset * n - horizontal as f32 / count as f32;
            p.x = mix(at.x, x, amount).clamp(r.left - bounds.left, r.right - bounds.right);
            p.y = mix(at.y, pt.y as f32 + goal * n - center, amount)
                .clamp(limit, r.bottom - bounds.bottom);
            let rows = (r.top - p.y).clamp(0, screen.n as i32) as usize;
            pet[..rows * screen.n].fill(0);
            return p;
        };
        let x = (tilt * 0.25 - 0.49) * n;
        let y = -0.11 * n;
        POINT {
            x: mix(at.x, pt.x as f32 + x, k * smooth((0.25 - self.age) / 0.22))
                .clamp(r.left - bounds.left, r.right - bounds.right),
            y: mix(at.y, pt.y as f32 + y, k * smooth((0.34 - self.age) / 0.29))
                .clamp(r.top - bounds.top, r.bottom - bounds.bottom),
        }
    }
}

/// Let the forepaw fold beside the marker once its guide loses tension.
/// Reserve the ring's aperture against the local outline (including cuffs
/// and wider feet), not the bounding box of a tail several rows higher.
fn fold(pet: &[u32], screen: &Screen, pt: POINT, at: POINT, bounds: Bounds, amount: f32) -> POINT {
    let n = screen.n as i32;
    let dy = (amount * n as f32 * 0.075).round() as i32;
    if dy == 0 || at.y + dy + bounds.bottom > screen.rect.bottom {
        return at;
    }
    let right = at.x + (bounds.left + bounds.right) / 2 >= pt.x;
    let sign = if right { 1 } else { -1 };
    let half = (n / 60).max(1);
    let mut dx = 0;
    for row in (pt.y - at.y - dy - half).max(0)..=(pt.y - at.y - dy + half).min(n - 1) {
        for col in -half..=half + n / 18 {
            let x = pt.x - at.x - sign * col;
            if (0..n).contains(&x) && pet[(row * n + x) as usize] >> 24 > 100 {
                dx = dx.max(col + half + 1);
            }
        }
    }
    if dx > n / 18
        || at.x + sign * dx + bounds.left < screen.rect.left
        || at.x + sign * dx + bounds.right > screen.rect.right
    {
        at
    } else {
        POINT {
            x: at.x + sign * dx,
            y: at.y + dy,
        }
    }
}

pub(crate) struct Pointer {
    pub(crate) pt: POINT,
    pub(crate) role: Option<u32>,
    pub(crate) avoid: bool,
}

// Keep just the visible cap unobstructed. A foot several pixels off to
// the side is allowed below it. A gently sloping clearance at either end
// prevents the tip of a passing paw from jolting the whole cat upward.
fn mark_floor(pet: &[u32], n: usize, x: i32, half: i32) -> i32 {
    let mut bottom = 0;
    for (row, line) in pet.chunks_exact(n).enumerate().rev() {
        if row as i32 <= bottom {
            break;
        }
        for (i, &px) in line.iter().enumerate() {
            if px >> 24 > 200 {
                let outside = ((i as i32 - x).abs() - half).max(0);
                bottom = bottom.max(row as i32 + 1 - outside * 3 / 2);
            }
        }
    }
    bottom
}

// Keep a straight downward throw on the pointer axis. Center the opaque
// part of the pose, so a swinging tail does not steer the body. The
// ordinary, fully contained placement continues to settle underneath.
pub(super) fn glide(pet: &mut [u32], screen: &Screen, pt: POINT, mut at: POINT, mix: f32) -> POINT {
    let n = screen.n;
    let r = screen.rect;
    let mut sum = 0_i64;
    let mut count = 0;
    for row in pet.chunks_exact(n) {
        for (i, &pixel) in row.iter().enumerate() {
            if pixel >> 24 > 200 {
                sum += i as i64;
                count += 1;
            }
        }
    }
    if count == 0 {
        return at;
    }
    let center = ((sum + count / 2) / count) as i32;
    at.x += ((pt.x - center - at.x) as f32 * mix).round() as i32;
    // Only the cat may leave the viewport. Prevent a spill into the
    // next monitor or the preview controls. The pointer is drawn separately.
    let left = (r.left - at.x).clamp(0, n as i32) as usize;
    let right = (r.right - at.x).clamp(0, n as i32) as usize;
    for row in pet.chunks_exact_mut(n) {
        row[..left].fill(0);
        row[right..].fill(0);
    }
    at
}

// On a long sideways approach, come level with the ring as the
// forepaw lands. Stop at the visible paw or the bottom of the display.
fn lower(pet: &[u32], screen: &Screen, pt: POINT, at: POINT, bounds: Bounds, amount: f32) -> POINT {
    let n = screen.n;
    let floor = screen.rect.bottom - bounds.bottom;
    let mut step = ((0.045 * n as f32 * amount).round() as i32).min(floor - at.y);
    let half = (n as f32 * 0.025).ceil() as i32;
    let x = pt.x - at.x;
    let left = (x - half).clamp(0, n as i32) as usize;
    let right = (x + half + 1).clamp(0, n as i32) as usize;
    while step > 0 {
        let y = pt.y - at.y - step;
        let first = (y - half).clamp(0, n as i32) as usize;
        let last = (y + half + 1).clamp(0, n as i32) as usize;
        if !(first..last).any(|j| {
            pet[j * n + left..j * n + right]
                .iter()
                .any(|v| v >> 24 > 200)
        }) {
            break;
        }
        step -= 1;
    }
    // The strike can already overlap the aperture before the downward
    // adjustment. In that case release just the last few pixels up and
    // toward the roomier side. Keep the same hotspot throughout.
    let mut pos = POINT {
        x: at.x,
        y: at.y + step,
    };
    let r = screen.rect;
    let side = if pt.x - r.left < r.right - pt.x {
        1
    } else {
        -1
    };
    for _ in 0..n.div_ceil(24) {
        let (x, y) = (pt.x - pos.x, pt.y - pos.y);
        if !(0..n as i32).contains(&x)
            || !(0..n as i32).contains(&y)
            || pet[y as usize * n + x as usize] >> 24 <= 160
        {
            break;
        }
        pos.x = (pos.x + side).clamp(r.left - bounds.left, r.right - bounds.right);
        pos.y = (pos.y - 1).max(r.top - bounds.top);
    }
    pos
}

impl Scene {
    pub(crate) fn place(
        &mut self,
        placement: &mut Placement,
        screen: &Screen,
        pet: &mut [u32],
        target: Pointer,
        dt: f32,
    ) -> POINT {
        let Pointer { pt, role, avoid } = target;
        // The I-beam may appear between simulation and presentation,
        // or just inside an edit box before the press becomes a drag.
        // Protect the visible mark without changing the gesture origin.
        placement.pressed_caret = if role == Some(OCR_IBEAM) {
            self.motion.pressed_caret()
        } else {
            None
        };
        let avoid = avoid || placement.pressed_caret.is_some();
        let n = screen.n;
        let bounds = Bounds::measure(pet, n);
        let (x, y) = self.motion.chased(pt.x, pt.y);
        // Hovering an I-beam lifts the sleeping cat by one cap height.
        // A real press/selection immediately reserves the full drag lane.
        // When space runs out above the marker use the ordinary detour.
        placement.hovering =
            avoid && placement.pressed_caret.is_none() && self.motion.hovering_text();
        placement.resting_caret = self.motion.resting_caret();
        let y = if placement.resting_caret.is_some() {
            y
        } else {
            y - self.motion.pointer_lift(n)
        };
        let mut lane = bounds;
        if avoid && !placement.hovering {
            // The surrounding text or file badge doesn't shrink along with
            // a compact skin. Preserve the logical footprint below its paws.
            let reduced = 1. - self.cats[self.index].cursor_scale;
            // Start a drag with room for the landing. A raised foot must
            // not let the body drop toward the caret for a single frame.
            lane.bottom = lane.bottom.max(crate::model::landing_line(n));
            lane.bottom += (n as f32 * 0.26 * reduced).round() as i32;
        }
        let reach = if avoid && placement.resting_caret.is_none() {
            0.
        } else {
            self.motion.top_reach()
        };
        let d = (pt.y - screen.rect.top).max(0) as f32;
        // When the top is too close for a standing cat and too far for
        // the hanging paw, leave the marker beside the shoulder. Let the
        // chase cross that lane freely on large sweeps.
        let smooth = crate::raster::smooth;
        let height = d / n as f32;
        let beam = role == Some(OCR_IBEAM);
        if !avoid && !self.motion.primary_down() && self.motion.drag_landing().is_none() {
            placement.custom_drag = false;
        } else if role.is_none() {
            placement.custom_drag = true;
        }
        let direct = avoid
            && !placement.custom_drag
            && placement.badge.space == super::badge::Insets::default()
            && ((beam && self.motion.over_text())
                || (role == Some(OCR_NORMAL) && self.motion.drag_at_ring()));
        // Reserve runway for the usual detour before reaching the top.
        let close = if direct {
            smooth((height - 1.45) / 0.32)
                * self.motion.settings.drag_close
                * if beam {
                    self.motion.edit_proximity()
                } else {
                    1.
                }
        } else {
            0.
        };
        let lift = self.motion.pointer_lift(n);
        let mut y = y + (close * lift as f32 * (1. - self.motion.effects.sleep)).round() as i32;
        let mut x = x;
        // A short, very fast sweep lands beside the mark, so the cat has
        // room to rise and reach the cap before its normal stance returns.
        if !placement.custom_drag
            && let Some((side, age, edit, folded)) = self.motion.drag_landing()
            && ((edit && beam) || (!edit && role == Some(OCR_NORMAL)))
            && (edit || self.motion.drag_at_ring() || age > 0.)
        {
            let weight = side.abs()
                * smooth((height - 1.45) / 0.32)
                * if edit {
                    self.motion.edit_proximity()
                } else {
                    1.
                };
            let landing = if edit {
                smooth((0.47 - age) / 0.28)
            } else {
                smooth((0.44 - age) / 0.12)
            };
            let offset = if edit {
                0.26
            } else if folded {
                0.062 + 0.22 * smooth((0.17 - age) / 0.12)
            } else {
                0.30
            };
            let arc = if edit {
                0.47 + 0.22 * smooth((age - 0.08) / 0.20)
            } else if folded {
                0.70 + 0.10 * smooth((0.16 - age) / 0.10)
            } else {
                0.64
            };
            let tx = pt.x + self.hot.0 as i32
                - ((0.5 + side.signum() * offset) * n as f32).round() as i32;
            let ty = pt.y + self.hot.1 as i32 - (arc * n as f32).round() as i32;
            x += ((tx - x) as f32 * landing * weight).round() as i32;
            y += ((ty - y) as f32 * landing * weight).round() as i32;
        }
        placement.near_mark = (close > 0.).then(|| {
            let (half, cap) = self.motion.mark_inset(beam);
            let col = pt.x - x + self.hot.0 as i32 - placement.dx.round() as i32;
            let bottom = mark_floor(pet, n, col, half);
            let mut ceiling = pt.y - cap - bottom;
            if beam && self.motion.is_dragging() {
                // Protect the selected baseline, including on a compact
                // skin. The I-beam scales with the monitor, not the cat.
                ceiling = ceiling.min(pt.y - cap * 4 / 5 - bounds.bottom);
            }
            (close, ceiling)
        });
        let drift = (pt.x - x).abs().max((pt.y - y).abs()) as f32 / n as f32;
        placement.rim_right = self.motion.reaching_paw() == 0;
        let ordinary = !avoid
            && self.motion.settings.edge
            && self.motion.settings.cursor == "ring"
            && matches!(role, Some(OCR_NORMAL | OCR_HAND));
        // Keep the travel margin while moving. Ease towards the perimeter
        // only when both pointer and chase have come to rest.
        placement.wall_landing = if ordinary {
            self.motion.wall_landing()
        } else {
            0.
        };
        placement.crossing = if ordinary { self.motion.crossing() } else { 0. };
        placement.wall_landing = placement.wall_landing.max(placement.crossing);
        // Bleed off the remaining offset over a few frames if the
        // pointer starts a new short stroke before the feet touch down.
        let cfg = &self.motion.settings;
        let same_wall = placement
            .previous
            .is_some_and(|(old, _)| (old.x - pt.x).abs().max((old.y - pt.y).abs()) < n as i32 / 6);
        placement.edge_blend = if ordinary && cfg.reposition && cfg.follow_ms > 0 && reach == 0. {
            let carry = if same_wall {
                placement.edge_blend - dt * 11.
            } else {
                0.
            };
            self.motion.side_run().max(carry).min(cfg.edge_glide)
        } else {
            0.
        };
        let parked = ordinary
            && drift < 0.02
            && placement
                .previous
                .is_some_and(|(old, _)| old.x == pt.x && old.y == pt.y);
        let rate = if parked { 4. } else { -8. };
        placement.inset_release = (placement.inset_release + dt * rate).clamp(0., 1.);
        placement.rim_clearance = if ordinary && height < 0.76 && self.motion.effects.sleep < 1. {
            // Once the ring has room to pass beneath the paws, it can
            // approach the standing cat without clearing its full width.
            let under = smooth((height - 0.38) / 0.17) * smooth(placement.inset_release);
            Some(
                smooth((height - 0.13) / 0.12)
                    * smooth((0.76 - height) / 0.22)
                    * (1. - 0.45 * under)
                    * smooth((0.32 - drift) / 0.16)
                    * (1. - self.motion.effects.sleep),
            )
        } else {
            None
        };
        // A resting forepaw hangs directly under the handle. Do not pull
        // it sideways because a toe or the tail is at the same x elsewhere.
        let hand = self.render.forepaws[self.motion.reaching_paw()];
        let scale = n as f32 / 152.;
        let weight = self.motion.rim_grasp * smooth((0.24 - drift) / 0.15);
        placement.grip = if placement.rim_clearance.is_some() && weight > 0.01 {
            let sign = if placement.rim_right { 1. } else { -1. };
            let mut x = hand.0 - sign * 2.5 * scale;
            let y = hand.1 - 19. * scale;
            // A swinging arm may still be behind the head during the turn.
            // Keep the handle outside the face and any hanging accessories,
            // using the narrow band facing the ring rather than the whole tail.
            let radius = (4.5 * scale).ceil();
            let first = (y - 2. * radius).max(0.) as usize;
            let last = ((y + 2. * radius).ceil() as usize).min(n);
            for row in first..last {
                let line = &pet[row * n..(row + 1) * n];
                let solid = |v: &u32| v >> 24 > 100;
                if placement.rim_right {
                    if let Some(left) = line.iter().position(solid) {
                        x = x.min(left as f32 - radius);
                    }
                } else if let Some(right) = line.iter().rposition(solid) {
                    x = x.max(right as f32 + radius);
                }
            }
            Some(Grip { x, y, weight })
        } else {
            None
        };
        // Calibrated at 3, 26, 51 and 80 logical pixels on a 152 px canvas.
        // Keep the entering forepaw visible before the silhouette clamps.
        let above = (0.36 * n as f32 - d).max(0.22 * n as f32);
        let drop = reach * above;
        let side = ((n as f32 * 0.5 - self.hot.0 as f32) / (n as f32 * 0.16)).clamp(-1., 1.);
        let clearance = if self.cats[self.index].style == crate::cat::Style::Columbia {
            // Her braids project farther than the forepaw. Keep the ring
            // clear of her face while still connecting it to the paw.
            0.088
        } else {
            0.038
        };
        let x = x + (side * reach * clearance * n as f32).round() as i32;
        let (sx, sy) = placement.sleep.settle(self, n, bounds, pet, dt);
        let entry = placement.entry(ordinary && !placement.was_text, pt, screen, dt, cfg);
        placement.protect(pt);
        let at = placement.at(
            screen,
            POINT {
                x: x + sx,
                y: y + drop.round() as i32 + sy,
            },
            self.hot,
            lane,
            avoid,
            dt,
        );
        // Use the displayed silhouette after edge and text corrections.
        // This one-frame hint only affects the next steering simulation.
        self.motion.next_rim_right = placement
            .rim_clearance
            .filter(|&weight| weight > 0.6 && reach > 0.5)
            .map(|_| at.x + (bounds.left + bounds.right) / 2 >= pt.x);
        let at = if placement.edge_blend > 0. {
            glide(pet, screen, pt, at, placement.edge_blend)
        } else if placement.crossing > 0. {
            lower(pet, screen, pt, at, bounds, placement.crossing)
        } else if let Some(arc) = entry {
            let mut p = arc.approach(pt, at, screen, bounds, pet);
            // On a crossing turn, wait below the ring until the head
            // passes it. Project the whole body, keeping the toes intact.
            let col = pt.x - p.x;
            if (0..n as i32).contains(&col) {
                let limit = (p.y + n as i32 / 8).min(screen.rect.bottom - bounds.bottom);
                // A curved tail can cross this column for just one frame.
                // Find the shortest clear displacement on the approach arc
                // instead of jumping the full height of that tail.
                let open = |q: POINT| {
                    let x = pt.x - q.x;
                    let y = pt.y - q.y;
                    !(0..n as i32).contains(&x)
                        || !(0..n as i32).contains(&y)
                        || pet[y as usize * n + x as usize] >> 24 <= 100
                };
                if !open(p) {
                    let mut best = p;
                    let mut dist = i32::MAX;
                    for step in 0..=n as i32 / 8 {
                        if step * step >= dist {
                            break;
                        }
                        for dx in [step, -step] {
                            let mut q = POINT {
                                x: p.x + dx,
                                y: p.y,
                            };
                            if q.x + bounds.left < screen.rect.left
                                || q.x + bounds.right > screen.rect.right
                            {
                                continue;
                            }
                            while q.y < limit && !open(q) {
                                q.y += 1;
                            }
                            let d = dx * dx + (q.y - p.y).pow(2);
                            if open(q) && d < dist {
                                best = q;
                                dist = d;
                            }
                        }
                    }
                    p = best;
                }
            }
            p
        } else if ordinary && placement.rim_clearance.is_some() && reach < 0.5 {
            let amount = smooth((height - 0.37) / 0.15)
                * smooth((0.76 - height) / 0.20)
                * smooth(placement.inset_release)
                * (1. - self.motion.effects.sleep);
            fold(pet, screen, pt, at, bounds, amount)
        } else {
            at
        };
        let release = &mut placement.dangling;
        release.advance(self, if ordinary { reach } else { 0. }, same_wall, dt);
        let at = release.settle(self, screen, pet, pt, at, bounds);
        let cfg = &self.motion.settings;
        if cfg.edge_line
            && cfg.cursor == "ring"
            && reach > 0.01
            && matches!(role, Some(OCR_NORMAL | OCR_HAND))
        {
            let mark = vec2((pt.x - at.x) as f32, (pt.y - at.y) as f32);
            let (px, py) = self.render.forepaws[self.motion.reaching_paw()];
            let paw = vec2(px, py);
            let scale = n as f32 / 152.;
            let delta = paw - mark;
            // As long as the grip is firm, draw behind the actual toe.
            let toward = if placement.rim_right { 1. } else { -1. };
            let pull =
                placement.grip.map_or(0., |g| g.weight) * smooth((9. - delta.x.abs() / scale) / 5.);
            let held = paw + vec2(-toward * 2.5, 8.) * (scale * pull);
            let mut end = release.end(mark, held, toward, scale);
            // A newly extended guide drops almost vertically. Let the
            // incoming paw take its weight as the wrist reaches the ring.
            if let Some(arc) = entry.filter(|a| !matches!(a.path, Approach::Rise(_))) {
                let slack = arc.strength * smooth((0.17 - arc.age) / 0.13);
                let lean = if matches!(arc.path, Approach::Across) {
                    toward * 0.035
                } else {
                    0.
                };
                end = end.lerp(mark + vec2(lean, 0.43) * n as f32, slack);
            }
            let start = mark + (end - mark).normalize_or_zero() * (4.8 * scale).max(3.5);
            // Let go on a long sweep before either endpoint leaves the
            // cursor bitmap. Never leave an isolated segment at its edge.
            let visibility = reach * smooth((0.5 - drift) / 0.18);
            let on_canvas = |v: f32| (0. ..n as f32).contains(&v);
            if visibility > 0.01
                && (end - mark).length() > (4.8 * scale).max(3.5) + scale
                && on_canvas(mark.x)
                && on_canvas(mark.y)
            {
                let lo = (start.x.min(end.x) - 3. * scale).floor().max(0.) as usize;
                let hi = ((start.x.max(end.x) + 3. * scale).ceil() as usize).min(n);
                let top = (start.y.min(end.y) - 3. * scale).max(0.) as usize;
                let bottom = ((start.y.max(end.y) + 3. * scale).ceil() as usize).min(n);
                let span = end - start;
                let inv = 1. / span.length_squared();
                for row in top..bottom {
                    for col in lo..hi {
                        if !screen.contains(POINT {
                            x: at.x + col as i32,
                            y: at.y + row as i32,
                        }) {
                            continue;
                        }
                        let offset = vec2(col as f32, row as f32) - start;
                        let t = (offset.dot(span) * inv).clamp(0., 1.);
                        let dist = (offset - span * t).length();
                        let outer = (1.85 * scale + 0.5 - dist).clamp(0., 1.);
                        if outer == 0. {
                            continue;
                        }
                        let inner = (0.86 * scale + 0.5 - dist).clamp(0., 1.);
                        let alpha = (outer * visibility * 255. + 0.5) as u32;
                        let white = ((outer - inner) * visibility * 255. + 0.5) as u32;
                        let pixel = &mut pet[row * n + col];
                        *pixel = composite::over(*pixel, (alpha << 24) | (white * 0x010101));
                    }
                }
            }
        }
        let impact = self
            .motion
            .contact()
            .filter(|_| !avoid && matches!(role, Some(OCR_NORMAL | OCR_HAND)));
        if let Some(pulse) = impact {
            let r = screen.rect;
            crate::fx::contact(
                pet,
                n,
                (pt.x - at.x, pt.y - at.y),
                pulse,
                (r.left - at.x, r.top - at.y, r.right - at.x, r.bottom - at.y),
            );
        }
        let (letters, time) = self.dream();
        let lane = avoid.then(|| placement.protected_lane(pt, n));
        if letters > 0.01 {
            placement.sleep.paint(
                screen,
                at,
                bounds,
                pet,
                lane,
                super::sleep::Drift {
                    head: self.render.head_pos,
                    long_hair: self.cats[self.index].style == crate::cat::Style::Columbia,
                    amount: letters,
                    time,
                },
            );
        }
        let final_at = if let Some(voice) = self.message() {
            let body = if reach > 0.01
                || impact.is_some()
                || letters > 0.01
                || placement.edge_blend > 0.
            {
                Bounds::measure(pet, n)
            } else {
                bounds
            };
            // Let the body resume its usual path when the short drag
            // clearance expires. The same visible message stays wrapped
            // and keeps clear of the pointer until it fades.
            let lane = lane.or_else(|| {
                placement.caption.continues(voice.text).then(|| {
                    let d = (n as i32 / 16).max(8);
                    Bounds {
                        left: pt.x - d,
                        top: pt.y - d,
                        right: pt.x + d,
                        bottom: pt.y + d,
                    }
                })
            });
            placement.caption.place(screen, at, body, pet, voice, lane)
        } else {
            placement.caption.finish();
            at
        };
        let offset = (final_at.x - at.x, final_at.y - at.y);
        // Preserve the same separating axis as the body. Masking just
        // the icon leaves an L-shaped shadow that straddles a selection
        // when the approach changes from above to the side.
        let mut floor = screen.rect;
        if beam && close > 0. && self.motion.is_dragging() {
            // The narrow contact lane protects both the toes and the
            // projected shadow. Retain that line across the full row.
            let (_, cap) = self.motion.mark_inset(true);
            floor.bottom = floor.bottom.min(pt.y - cap * 4 / 5);
        }
        if let Some(a) = lane {
            if at.y + bounds.bottom <= a.top {
                floor.bottom = floor.bottom.min(a.top);
            } else if at.y + bounds.top >= a.bottom {
                floor.top = floor.top.max(a.bottom);
            } else if at.x + bounds.right <= a.left {
                floor.right = floor.right.min(a.left);
            } else if at.x + bounds.left >= a.right {
                floor.left = floor.left.max(a.right);
            }
        }
        self.render.shade(pet, offset, |x, y| {
            let (x, y) = (final_at.x + x, final_at.y + y);
            (floor.left..floor.right).contains(&x)
                && (floor.top..floor.bottom).contains(&y)
                && !lane.is_some_and(|a| {
                    (a.left..a.right).contains(&x) && (a.top..a.bottom).contains(&y)
                })
        });
        final_at
    }
}
