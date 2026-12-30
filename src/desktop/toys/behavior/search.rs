// SPDX-License-Identifier: AGPL-3.0-only
//! Acquire a toy in the rendered head's field of view before chasing it.
//! The search path deliberately receives no position of an unseen ball.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Scan {
    origin: f32,
    initial: f32,
    side: f32,
    elapsed: f32,
}

impl Behavior {
    pub(in crate::desktop::toys) fn sees(&self, ball: &Toy, feet: Vec2, yaw: f32) -> bool {
        // Unproject the ball's footprint onto the same floor as the paws.
        // Looking up at a bouncing ball must not reverse its bearing.
        let v = ball.pos + vec2(0., ball.radius * GROUND_HEIGHT) - feet;
        let distance = v.x.hypot(v.y / GROUND_Y);
        if distance <= ball.radius.max(1.) {
            return true;
        }
        let heading = self.gaze_yaw.unwrap_or(yaw);
        let half_angle = 0.94 + (ball.radius / distance).min(0.24);
        wrap(bearing(v) - heading).abs() <= half_angle
    }

    pub(in crate::desktop::toys) fn searching(&self) -> bool {
        self.scan.is_some()
    }

    pub(super) fn found(&mut self) {
        if self.scan.take().is_some() {
            self.fixated = 0.;
            self.speed = 0.;
        }
    }
}

impl World {
    pub(in crate::desktop::toys) fn scan_step(
        &mut self,
        dt: f32,
        ground: Vec2,
        n: f32,
        board: Board,
        cfg: &Settings,
    ) {
        let brain = &mut self.behavior;
        let scan = brain.scan.get_or_insert_with(|| {
            let initial = wrap(brain.gaze_yaw.unwrap_or(self.yaw) - self.yaw).clamp(-0.86, 0.86);
            // First check the side the head was already tending towards.
            // Then let the shoulders follow the opposite sweep.
            let side = if initial.abs() > 0.17 {
                -initial.signum()
            } else if self.random & 1 == 0 {
                1.
            } else {
                -1.
            };
            Scan {
                origin: self.yaw,
                initial,
                side,
                elapsed: 0.,
            }
        });
        scan.elapsed += dt;
        if scan.elapsed > 6.5 {
            self.pending = None;
            self.rest(cfg.toy_idle_s.max(1.));
            return;
        }
        let rate = cfg.turn_rate.sqrt().clamp(0.72, 1.35);
        let t = (scan.elapsed - 0.26).max(0.) * rate;
        let side = scan.side;
        let axis = |yaw: f32| vec2(yaw.sin(), yaw.cos() * GROUND_Y);
        // Two distinct glances before the wider turning walk. This also
        // works against a wall, where only the turning steps fit.
        let first = scan.initial + (-side * 0.74 - scan.initial) * smooth(scan.elapsed / 0.38);
        let sweep = smooth((t - 0.14) / 0.60);
        let head = first + (side * 0.80 - first) * sweep;
        let from = scan.origin;
        let shoulder = if t < 0.40 {
            from - side * 0.23 * smooth(t / 0.40)
        } else {
            self.yaw + side * 0.68 * smooth((t - 0.40) / 0.26)
        };
        let before = self.yaw;
        self.yaw = brain.turn(before, axis(shoulder), 2.45 * rate, dt);
        let glance = wrap(self.yaw + head);
        let step = if cfg.walk {
            n * 0.28 * cfg.follow_speed * dt * smooth(t / 0.25)
        } else {
            0.
        };
        let desired = ground + axis(self.yaw) * step;
        let target = board.stance(desired, n);
        let shift = target - ground;
        let at = ground + shift * (step / shift.length().max(0.0001)).min(1.);
        brain.footwork(
            (at - ground).length() / n,
            wrap(self.yaw - before),
            dt,
            false,
            false,
        );
        brain.rise += dt;
        brain.alert *= (-dt * 14.).exp();
        brain.fixated = 0.;
        brain.call = 0.;
        brain.speed = 0.;
        let look = at + axis(glance) * n * 1.55;
        self.action = Some(Action {
            ground: at,
            look,
            contact: look,
            yaw: self.yaw,
            gaze: cfg.gaze_enabled.then_some(glance),
            pose: 0.,
            radius: 0.,
            bubble: 0.,
            tilt: Vec2::ZERO,
            paw_mask: 0,
            hug: 0.,
            pin: false,
        });
    }
}
