// SPDX-License-Identifier: AGPL-3.0-only
//! Cross an interruption from the last painted stance. Keep all offsets
//! in desktop space, independent of the changing cursor and its monitor.
use crate::{
    model::{Renderer, Strike},
    motion::{GROUND_Y, wrap},
    pose::{Pose, Vec2},
    raster::smooth,
};

#[derive(Clone, Copy)]
struct Snapshot {
    pose: Pose,
    yaw: f32,
    strike: Option<Strike>,
    support: f32,
    pitch: f32,
    signature: f32,
    lift: f32,
    n: f32,
}

#[derive(Default)]
pub(super) struct Handoff {
    previous: Option<Snapshot>,
    from: Option<Snapshot>,
    age: f32,
    velocity: Vec2,
    moving: bool,
    coast: bool,
    epoch: u32,
    clearance: Vec2,
    initial_clearance: Vec2,
}
impl Handoff {
    pub fn active(&self) -> bool {
        self.from.is_some()
    }

    pub fn place(
        &mut self,
        last: Option<Vec2>,
        goal: Vec2,
        moving: bool,
        fixed: bool,
        epoch: u32,
        n: f32,
        dt: f32,
    ) -> Vec2 {
        let base = last.unwrap_or(goal);
        let dt = dt.clamp(0.0001, 0.1);
        if fixed {
            self.from = None;
            self.velocity = Vec2::ZERO;
            self.coast = false;
        } else if self.moving && (!moving || epoch != self.epoch) {
            self.from = self.previous;
            self.initial_clearance = self.clearance;
            self.age = 0.;
            self.coast = !moving;
            self.velocity *= (n * 1.6) / self.velocity.length().max(n * 1.6);
        }
        self.epoch = epoch;
        self.moving = moving;
        if self.active() {
            self.age += dt;
            if self.age >= 0.28 {
                self.from = None;
                self.coast = false;
            }
        }
        if self.coast && !moving {
            // Short braking steps, never a translation towards the mouse.
            let old = self.velocity;
            self.velocity *= (-24. * dt).exp();
            return base + (old - self.velocity) / 24.;
        }
        let speed = (goal - base) / dt;
        self.velocity = self.velocity.lerp(speed, 1. - (-36. * dt).exp());
        goal
    }

    // A crouch may put the paws nearer an edge than a standing body
    // can fit. Reclaim that space as the pose unfolds, not in one tick.
    pub fn room(&mut self, next: Vec2) -> Vec2 {
        self.clearance = if self.active() {
            self.initial_clearance.lerp(next, smooth(self.age / 0.28))
        } else {
            next
        };
        self.clearance
    }

    pub fn render(&mut self, pose: &mut Pose, yaw: &mut f32, render: &mut Renderer, n: f32) {
        if let Some(start) = self.from {
            let weight = 1. - smooth(self.age / 0.28);
            *pose = pose.lerp(&start.pose, weight);
            *yaw = wrap(*yaw + wrap(start.yaw - *yaw) * weight);
            render.signature += (start.signature - render.signature) * weight;
            render.lift += (start.lift - render.lift) * weight;
            let pitch = render.drag_view.max(GROUND_Y);
            render.drag_view = pitch + (start.pitch - pitch) * weight;
            if render.strike.is_none()
                && let Some(mut strike) = start.strike
            {
                let ratio = n / start.n;
                strike.target *= ratio;
                strike.pad_offset *= ratio;
                strike.reach *= weight;
                strike.windup *= weight;
                render.strike = Some(strike);
                render.paw_support = start.support * weight;
            }
        }
        self.previous = Some(Snapshot {
            pose: *pose,
            yaw: *yaw,
            strike: render.strike,
            support: render.paw_support,
            pitch: render.drag_view.max(GROUND_Y),
            signature: render.signature,
            lift: render.lift,
            n,
        });
    }
}
