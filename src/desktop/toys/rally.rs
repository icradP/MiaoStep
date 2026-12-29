// SPDX-License-Identifier: AGPL-3.0-only
//! Continuous paw contact. The direction of the cat's shoulders is
//! distinct from the ball's velocity, so it can reverse without spinning.
use super::*;
use std::f32::consts::TAU;

#[derive(Default)]
pub(super) struct Rally {
    from: Vec2,
    goal: Vec2,
    velocity: f32,
    elapsed: f32,
    pub legs: u32,
    pub backwards: bool,
}

impl Rally {
    pub fn needs_leg(&self, ball: Vec2) -> bool {
        self.legs == 0 || (self.goal - ball).length() < 0.3
    }

    pub fn plan(
        &mut self,
        b: &Toy,
        board: Board,
        n: f32,
        facing: Vec2,
        rolls: [f32; 3],
        cfg: &Settings,
    ) {
        let margin = n * 0.57 + b.radius;
        let old = self.from;
        let reverse = self.legs > 0
            && rolls[0] * 100. < cfg.toy_reverse_chance
            && (old - b.pos).length() > 0.28 * n;
        let length = n * (0.98 + 1.85 * rolls[1]);
        let mut goal = old;
        if !reverse {
            // Sample across the full circle. Reject tiny strokes into a
            // wall, favouring the original approach for the first leg.
            let angle = if self.legs == 0 {
                facing.y.atan2(facing.x)
            } else {
                rolls[2] * TAU
            };
            let mut best = -1.;
            for i in 0..12 {
                let a = angle + i as f32 * 2.399963;
                let next = board.limit(b.pos + vec2(a.cos(), a.sin()) * length, margin);
                let span = (next - b.pos).length();
                if span > best {
                    goal = next;
                    best = span;
                }
                if span >= 0.72 * length {
                    break;
                }
            }
        }
        self.backwards = cfg.backstep && (goal - b.pos).normalize_or_zero().dot(facing) < -0.64;
        self.from = b.pos;
        self.goal = goal;
        self.elapsed = 0.;
        self.legs += 1;
    }

    pub fn step(&mut self, b: &mut Toy, yaw: f32, dt: f32, n: f32, fade: f32) -> Vec2 {
        let delta = self.goal - b.pos;
        let along = delta.normalize_or_zero();
        let facing = if self.backwards { -along } else { along };
        let heading = facing.x.atan2(facing.y / GROUND_Y);
        let alignment = smooth(1. - wrap(heading - yaw).abs() / 0.68);
        let pace = if self.backwards { 0.88 } else { 1.55 };
        let brake = (delta.length() * n * 9.).sqrt();
        self.elapsed += dt;
        let desired = (pace * n).min(brake) * alignment * smooth(self.elapsed / 0.22) * fade;
        self.velocity += (desired - self.velocity).clamp(-dt * n * 8., dt * n * 5.);
        let step = (self.velocity * dt).min(delta.length());
        b.pos += along * step;
        b.lift = 0.;
        if self.needs_leg(b.pos) {
            self.velocity = 0.;
        }
        facing
    }
}
