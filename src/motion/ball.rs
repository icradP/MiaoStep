// SPDX-License-Identifier: AGPL-3.0-only
//! A wheel tick supplies angular momentum. Movement changes its axis in desk
//! coordinates, before camera projection. Rotations around different axes do
//! not commute: each step must act on the last orientation, not the first one.
use super::{Scroll, curve, wrap};
use crate::pose::{Vec2, Vec3, vec3};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rotation {
    v: Vec3,
    w: f32,
}

impl Rotation {
    const IDENTITY: Self = Self {
        v: Vec3::ZERO,
        w: 1.,
    };

    // Axis multiplied by angle, in radians.
    fn from_vector(turn: Vec3) -> Self {
        let length = turn.length();
        if length < 1e-7 {
            return Self::IDENTITY;
        }
        let (s, w) = (0.5 * length).sin_cos();
        Self {
            v: turn * (s / length),
            w,
        }
    }

    fn then(self, next: Self) -> Self {
        let v = self.v * next.w + next.v * self.w + next.v.cross(self.v);
        let w = next.w * self.w - next.v.dot(self.v);
        let n = (v.length_squared() + w * w).sqrt();
        Self { v: v / n, w: w / n }
    }

    pub(crate) fn rotate(self, point: Vec3) -> Vec3 {
        let t = self.v.cross(point) * 2.;
        point + t * self.w + self.v.cross(t)
    }

    fn remaining(self, velocity: Vec3) -> Vec3 {
        let axis = self.v.normalize_or_zero();
        let mut angle = wrap(-2. * self.v.length().atan2(self.w));
        // Near a half-turn prefer the arc that keeps the current momentum.
        if angle.abs() > PI - 0.65 && axis.dot(velocity) * angle < 0. {
            angle -= angle.signum() * TAU;
        }
        axis * angle
    }
}

struct Recovery {
    start: Rotation,
    arc: Vec3,
    tangent: Vec3,
    duration: f32,
}

impl Recovery {
    fn pose(&self, left: f32) -> Rotation {
        let t = (1. - left / self.duration).clamp(0., 1.);
        // Preserve entry speed and reach the feet with zero angular speed.
        let turn = self.arc * (t * t * (3. - 2. * t)) + self.tangent * (t * (1. - t).powi(2));
        self.start.then(Rotation::from_vector(turn))
    }
}

#[derive(Default)]
pub(super) struct Ball {
    pub(super) orientation: Option<Rotation>,
    velocity: Vec3,
    drift: Vec2,
    landing: Option<Recovery>,
}

impl Ball {
    pub(super) fn step(
        &mut self,
        scroll: &Scroll,
        previous: f32,
        yaw: f32,
        step: Vec2,
        moved: bool,
        dt: f32,
    ) {
        if !scroll.active {
            *self = Self::default();
            return;
        }
        if self.orientation.is_none() && !moved {
            self.drift = Vec2::ZERO;
            return;
        }
        // The contact patch of a ball cannot slip sideways. In desk units
        // y points up, z toward the viewer, so omega = up cross velocity / r.
        self.drift = self.drift.lerp(step / dt, 1. - (-38. * dt).exp());
        let speed = self.drift.length();
        let wheel_axis = vec3(yaw.cos(), 0., -yaw.sin());
        let remaining = scroll.landing.as_ref().map(|l| l.duration - l.elapsed);
        if self.orientation.is_none() {
            // Leave completely stationary wheel gestures on their original
            // forward/backward axis. Ignore a one-pixel tremor at touchdown.
            if speed < 12. || remaining.is_some_and(|t| t < 0.16) {
                return;
            }
            self.orientation = Some(Rotation::from_vector(wheel_axis * previous));
            self.velocity = wheel_axis * scroll.speed;
        }
        let current = self.orientation.unwrap();
        if let Some(left) = remaining.filter(|t| *t <= 0.19) {
            let recovery = self.landing.get_or_insert_with(|| Recovery {
                start: current,
                arc: current.remaining(self.velocity),
                tangent: self.velocity * (left + dt),
                duration: left + dt,
            });
            let t = (1. - left / recovery.duration).clamp(0., 1.);
            self.velocity = (recovery.arc * (6. * t * (1. - t))
                + recovery.tangent * ((1. - t) * (1. - 3. * t)))
                / recovery.duration;
            self.orientation = Some(recovery.pose(left));
            return;
        }
        self.landing = None;
        let wheel = wrap(scroll.angle - previous) / dt;
        let axis = vec3(self.drift.y, 0., -self.drift.x).normalize_or_zero();
        let track = curve(6., 65., speed);
        let spin = (speed / 27.).min(4. * TAU).max(wheel.abs());
        let target = (wheel_axis * wheel).lerp(axis * spin, track);
        let old = self.velocity;
        self.velocity = old.lerp(target, 1. - (-48. * dt).exp());
        let turn = target * dt + (old - self.velocity) / 48.;
        self.orientation = Some(current.then(Rotation::from_vector(turn)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{motion::Motion, pose::vec2};

    #[test]
    fn contact_patch_moves_opposite_the_direction_of_travel() {
        for hz in [30, 60, 120, 144] {
            for input in [
                vec2(1., 0.),
                vec2(0., -1.),
                vec2(1., 1.),
                vec2(-1., 0.),
                vec2(0., 1.),
            ] {
                let mut m = Motion::new();
                let dt = 1. / hz as f32;
                let movement = input * (dt * 220.);
                for i in 0..hz {
                    m.advance(
                        dt,
                        movement.x,
                        movement.y,
                        0,
                        if i % 3 == 0 { -60 } else { 0 },
                    );
                }
                let omega = m.ball.velocity;
                let bottom = omega.cross(-Vec3::Y);
                let actual =
                    vec2(-bottom.x, -bottom.z * super::super::GROUND_Y).normalize_or_zero();
                assert!(
                    actual.dot(input.normalize_or_zero()) > 0.99,
                    "hz={hz} {input:?} {actual:?}"
                );
            }
        }
    }

    #[test]
    fn corners_and_reversals_change_the_axis_and_land_upright() {
        for hz in [60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut m = Motion::new();
            let mut previous = Rotation::IDENTITY;
            for (dx, dy) in [(210., 0.), (0., -190.), (-220., 0.), (220., 0.), (0., 0.)] {
                for i in 0..hz {
                    let wheel = if (dx != 0. || dy != 0.) && i % 5 == 0 {
                        100
                    } else {
                        0
                    };
                    m.advance(dt, dx * dt, dy * dt, 0, wheel);
                    let q = m.ball_rotation().unwrap_or(Rotation::IDENTITY);
                    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                        let moved = q.rotate(axis);
                        assert!((moved.length() - 1.).abs() < 1e-4);
                        assert!((moved - previous.rotate(axis)).length() < 39. * dt);
                    }
                    previous = q;
                }
                let v = m.ball.velocity;
                if dx != 0. {
                    assert!(v.z * dx < 0.);
                }
                if dy != 0. {
                    assert!(v.x * dy > 0.);
                }
            }
            assert!(m.ball_rotation().is_none());
            assert!(!m.roll.active && m.roll.tuck == 0.);
        }
    }
}
