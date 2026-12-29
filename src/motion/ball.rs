// SPDX-License-Identifier: AGPL-3.0-only
//! A wheel tick supplies angular momentum. Movement changes its axis in desk
//! coordinates, before camera projection. Rotations around different axes do
//! not commute: each step must act on the last orientation, not the first one.
use super::{Scroll, wrap};
use crate::pose::{Vec2, Vec3, vec3};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rotation {
    v: Vec3,
    w: f32,
}

impl Rotation {
    pub(crate) const IDENTITY: Self = Self {
        v: Vec3::ZERO,
        w: 1.,
    };

    // Axis multiplied by angle, in radians.
    pub(crate) fn from_vector(turn: Vec3) -> Self {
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

    pub(crate) fn then(self, next: Self) -> Self {
        let v = self.v * next.w + next.v * self.w + next.v.cross(self.v);
        let w = next.w * self.w - next.v.dot(self.v);
        let n = (v.length_squared() + w * w).sqrt();
        Self { v: v / n, w: w / n }
    }

    pub(crate) fn rotate(self, point: Vec3) -> Vec3 {
        let t = self.v.cross(point) * 2.;
        point + t * self.w + self.v.cross(t)
    }

    // A portal turns the local desk over around the cat's lateral axis.
    // Conjugate the accumulated spin by that half-turn so both views show
    // complementary parts of the same ball, even on a curved approach.
    pub(crate) fn opposite_view(self, yaw: f32) -> Self {
        let axis = vec3(yaw.cos(), 0., -yaw.sin());
        Self {
            v: axis * (2. * self.v.dot(axis)) - self.v,
            w: self.w,
        }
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
    // Retain the last rolling axis across a pause in mouse movement.
    axis: Vec3,
    steering: Vec3,
    wheel_sign: f32,
    landing: Option<Recovery>,
}

impl Ball {
    pub(super) fn touching_down(&self) -> bool {
        self.landing.is_some()
    }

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
        self.drift = self.drift.lerp(step / dt, 1. - (-30. * dt).exp());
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
        // Do not start the upright correction with a half turn or more
        // still to travel. At high tempo 190 ms can contain a full turn,
        // in which case the shortest quaternion arc would rewind it.
        let to_go = (scroll.goal - scroll.angle).abs();
        if let Some(left) = remaining.filter(|t| *t <= 0.19 && to_go <= 0.72 * PI) {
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
        // The wheel already has an integrated velocity profile. Smooth
        // the axis only, so a fast finish does not lose part of a turn.
        let arc = wrap(scroll.angle - previous);
        let starting = self.axis == Vec3::ZERO;
        if starting || speed >= 18. {
            self.axis = vec3(self.drift.y, 0., -self.drift.x).normalize_or_zero();
            self.wheel_sign = scroll.sign;
        }
        if starting {
            // A gesture that begins in motion has no old spin to preserve.
            self.steering = if previous.abs() < 0.03 {
                self.axis
            } else {
                wheel_axis * scroll.sign
            };
        }
        // The retained axis follows the original direction of travel.
        // A wheel reversal at rest can still reverse that direction.
        let target = if speed < 18. && arc * self.wheel_sign < 0. {
            -self.axis
        } else {
            self.axis
        };
        if self.landing.take().is_some() {
            // Another tick arrived during touchdown. Keep the tangent
            // already on screen, then steer it back onto the travel axis.
            self.steering = self.velocity / self.velocity.length().max(arc.abs() / dt).max(0.01);
        }
        let old = self.steering;
        let response = 27.;
        self.steering = old.lerp(target, 1. - (-response * dt).exp());
        let turn = (target + (old - self.steering) / (response * dt)) * arc.abs();
        self.velocity = self.steering * scroll.speed.abs();
        self.orientation = Some(current.then(Rotation::from_vector(turn)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{motion::Motion, pose::vec2};

    #[test]
    fn moving_the_pointer_during_a_flick_finishes_the_visible_3d_turn() {
        for hz in [30, 60, 120, 144] {
            for tempo in [0.5, 1., 2.] {
                for count in [1, 2, 4] {
                    let dt = 1. / hz as f32;
                    let mut m = Motion::new();
                    m.start_desktop();
                    m.settings.scroll_turns = count;
                    m.settings.scroll_speed = tempo;
                    for _ in 0..hz {
                        m.advance(dt, 120. * dt, 0., 0, 0);
                    }
                    let mut last = 0.;
                    let mut arc = 0.;
                    for frame in 0..hz * 8 {
                        let (_, _, angle) =
                            m.advance(dt, 120. * dt, 0., 0, if frame == 0 { -120 } else { 0 });
                        let phase = if let Some(q) = m.ball_rotation() {
                            let up = q.rotate(Vec3::Y);
                            up.x.atan2(up.y)
                        } else {
                            angle
                        };
                        arc += wrap(phase - last);
                        last = phase;
                        if !m.roll.active {
                            break;
                        }
                    }
                    assert!(
                        (arc / TAU - count as f32).abs() < 0.01,
                        "{hz} Hz {tempo}x expected {count}, visible {}",
                        arc / TAU
                    );
                }
            }
        }
    }

    #[test]
    fn uneven_wheel_ticks_do_not_change_cruise_speed_or_reverse_at_a_pause() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut m = Motion::new();
            m.start_desktop();
            m.settings.follow_ms = 42;
            m.settings.scroll_tail = 0.05;
            let mut old = 0.;
            let mut next = 0.;
            let mut k = 0;
            for i in -hz..5 * hz {
                let t = i as f32 * dt;
                let wheel = if t >= next && t < 4. {
                    next += [0.08, 0.17, 0.25, 0.12, 0.21][k % 5];
                    k += 1;
                    120
                } else {
                    0
                };
                let paused = (1.4..1.85).contains(&t);
                let dx = if paused { 0. } else { 360. * dt };
                m.advance(dt, dx, 0., 0, wheel);
                let foot = m.chased(0, 0).0 as f32 - m.desktop_hotspot(190).x;
                if (0.5..1.25).contains(&t) || (2.3..3.85).contains(&t) {
                    assert!(
                        (foot - old).abs() <= 1.01,
                        "lag spike at {t}: {} px",
                        foot - old
                    );
                }
                old = foot;
                if (0.5..3.85).contains(&t) {
                    assert!(m.roll.active && m.roll.tuck > 0.99 && !m.ball.touching_down());
                    assert!(m.ball.velocity.z < -5., "{hz} Hz: stalled at {t}");
                }
            }
            assert!(!m.roll.active && m.ball.orientation.is_none());
        }
    }

    #[test]
    fn a_curve_keeps_one_continuous_rotation_while_wheel_packets_are_spaced_out() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut m = Motion::new();
            m.start_desktop();
            let mut last = Vec2::ZERO;
            let mut velocity = Vec3::ZERO;
            let mut next = 0.;
            let mut index = 0;
            for tick in 0..4 * hz {
                let t = tick as f32 * dt;
                let point = vec2(85. * (t * 3.6).sin(), 45. * (1. - (t * 3.6).cos()));
                let wheel = if t >= next {
                    next += [0.09, 0.22, 0.16, 0.26][index % 4];
                    index += 1;
                    -120
                } else {
                    0
                };
                let delta = point - last;
                last = point;
                m.advance(dt, delta.x, delta.y, 0, wheel);
                let omega = m.ball.velocity;
                if t > 0.5 {
                    assert!(m.roll.active && !m.ball.touching_down());
                    assert!((5.5..11.).contains(&omega.length()), "{hz} {t} {omega:?}");
                    assert!((omega - velocity).length() < 130. * dt, "{hz} {t}");
                }
                velocity = omega;
            }
        }
    }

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
