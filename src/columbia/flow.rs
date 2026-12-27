// SPDX-License-Identifier: AGPL-3.0-only
//! Secondary motion in cat-local coordinates. The shoulder and hip motion
//! drive separate locks. The ends follow the roots, including during stops.
use super::{Pose, V, ease, v};
use std::f32::consts::TAU;

#[derive(Default)]
struct Spring {
    offset: V,
    velocity: V,
}

impl Spring {
    fn advance(&mut self, target: V, rate: f32, dt: f32) {
        let pull = (target - self.offset) * rate;
        self.velocity += (pull - self.velocity * 1.32) * (dt * rate);
        self.offset += self.velocity * dt;
    }
}

#[derive(Default)]
pub(crate) struct Flow {
    front: Spring,
    shoulders: Spring,
    tips: Spring,
    previous_yaw: Option<f32>,
    travel: f32,
    dash: f32,
    phase: f32,
}

impl Flow {
    pub fn advance(&mut self, p: &Pose, yaw: f32, speed: f32, dt: f32) {
        let dt = dt.clamp(0.0001, 0.1);
        let dyaw = yaw - self.previous_yaw.replace(yaw).unwrap_or(yaw);
        let turn = (dyaw.sin().atan2(dyaw.cos()) / (dt * 9.)).clamp(-1., 1.);
        let moving = ease(speed, 3., 68.);
        let run = ease(speed, 150., 450.);
        let stride = ((p.paws[0].z - p.paws[1].z) / 19.).clamp(-1., 1.);
        let lift = ((p.paws[0].y - p.paws[1].y) / 9.).clamp(-1., 1.);
        let bounce = ((p.chest.y - 29.) * 0.67).clamp(-1.6, 1.6);
        let hip = (p.pelvis_roll * 9.).clamp(-1., 1.);
        let substeps = (dt * 120.).ceil() as i32;
        let h = dt / substeps as f32;
        for _ in 0..substeps {
            let surge = moving - self.travel;
            self.travel += surge * (1. - (-11. * h).exp());
            self.dash += (run - self.dash) * (1. - (-8. * h).exp());
            let step = self.travel;
            self.phase =
                (self.phase + h * TAU * (0.34 + 0.46 * step + 0.26 * self.dash)).rem_euclid(TAU);
            self.front.advance(
                v(
                    -4.6 * turn - step * hip * 1.5,
                    -bounce * step * 1.16,
                    (3.45 * stride - 1.21 * lift) * step - 4.8 * surge - 2.8 * self.dash,
                ),
                21.,
                h,
            );
            self.shoulders.advance(
                v(
                    6.3 * turn + 3.5 * hip * step,
                    (1.8 * lift - 1.5 * bounce) * step,
                    -5.5 * surge - 2.8 * self.dash - 1.65 * stride * step,
                ),
                23.,
                h,
            );
            self.tips.advance(
                self.shoulders.offset
                    + v(
                        turn * 3.,
                        1.8 * step * stride + 4.8 * self.dash,
                        -2.2 * step * bounce - 4. * self.dash,
                    ),
                14.5,
                h,
            );
        }
    }

    pub fn braid(&self, side: f32) -> V {
        let m = self.front.offset;
        v(m.x, m.y, side * m.z - 2.8 * self.dash)
    }

    pub fn wave(&self, t: f32) -> V {
        self.shoulders.offset.lerp(self.tips.offset, t)
    }

    // Each segment inherits the previous one's endpoint. Propagate a bend
    // along the tail instead of moving the entire tail as one rigid curve.
    pub fn tail_step(&self, u: f32, profile: f32, length: f32) -> V {
        let swing = (self.phase - 2.70 * u).sin();
        let advance = self.travel;
        let angle = 0.24 + 1.26 * u + 0.78 * u * u - self.dash * (0.38 + 0.78 * u)
            + (0.25 + 0.35 * advance) * swing * (0.31 + 0.93 * u);
        let lateral = 0.34 * (self.phase + 1. - 1.9 * u).sin()
            + 0.035 * self.tips.offset.x
            + 0.52 * (1. - profile);
        let (up, back) = angle.sin_cos();
        let swept = v(lateral.sin() * 0.72, up, -back).normalize_or_zero();
        let low = v(
            1.,
            -1.15 + 2.29 * ease(u, 0.19, 1.) + 0.38 * swing * u,
            -0.91 * (1. - u),
        )
        .normalize_or_zero();
        let raise = profile + (1. - profile) * advance * 0.48;
        low.lerp(swept, raise).normalize_or_zero() * (length / 16.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose;

    #[test]
    fn locks_follow_steps_and_lose_momentum_when_the_cat_stops() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut flow = Flow::default();
            let mut lag = 0.0_f32;
            let mut travel = 0.0_f32;
            let mut tip_low = 100f32;
            let mut tip_high = -100f32;
            for i in 0..(2 * hz) {
                let pose = pose::walk((i as f32 * dt * 1.6).fract(), 0.92);
                flow.advance(&pose, -1.57, 85., dt);
                lag = lag.max((flow.wave(1.) - flow.wave(0.)).length());
                travel = travel.max(flow.braid(1.).z.abs());
                let mut tail = V::ZERO;
                for segment in 1..=16 {
                    let step = flow.tail_step(segment as f32 / 16., 1., 47.);
                    assert!((step.length() - 47. / 16.).abs() < 0.001);
                    tail += step;
                }
                tip_high = tip_high.max(tail.z);
                tip_low = tip_low.min(tail.z);
            }
            assert!(lag > 1. && travel > 1. && tip_high - tip_low > 12.);
            for _ in 0..hz {
                flow.advance(&pose::stand(), -1.57, 0., dt);
            }
            assert!(flow.wave(1.).length() < 0.04 && flow.braid(-1.).length() < 0.04);
        }
    }
}
