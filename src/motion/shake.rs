// SPDX-License-Identifier: AGPL-3.0-only
//! Desktop gestures are measured from physical pointer travel, in screen
//! points. Turning a corner, or following a delayed pet, isn't a reversal.
use crate::{pose::Vec2, settings::Settings};

#[derive(Clone, Copy, Default)]
struct Leg {
    offset: Vec2,
    distance: f32,
    seconds: f32,
}
impl Leg {
    fn add(&mut self, delta: Vec2, dt: f32) {
        self.offset += delta;
        self.distance += delta.length();
        self.seconds += dt;
    }
}

#[derive(Default)]
pub(super) struct Shake {
    legs: [Leg; 5],
    pending: Leg,
    pause: f32,
}

impl Shake {
    pub(super) fn step(&mut self, delta: Vec2, dt: f32, cfg: &Settings) -> u8 {
        if delta == Vec2::ZERO {
            self.pause += dt;
            if self.pause > 0.125 {
                *self = Self::default();
            }
            return 0;
        }
        let elapsed = dt + std::mem::take(&mut self.pause);
        let threshold = if cfg.soft_shake { cfg.shake_px } else { 16. };
        // A small correction at a peak is not a new stroke. Retain its
        // actual length and time so noisy curves cannot look straight.
        if self.legs[0].offset.dot(delta) < 0. {
            self.pending.add(delta, elapsed);
            if self.pending.offset.length() < threshold {
                return 0;
            }
            self.legs.rotate_right(1);
            self.legs[0] = std::mem::take(&mut self.pending);
        } else {
            let pending = std::mem::take(&mut self.pending);
            let leg = &mut self.legs[0];
            leg.offset += pending.offset;
            leg.distance += pending.distance;
            leg.seconds += pending.seconds;
            leg.add(delta, elapsed);
        }
        if self.legs[4].distance == 0. {
            return 0;
        }
        let age: f32 = self.legs.iter().map(|l| l.seconds).sum();
        if age > cfg.shake_window {
            return 0;
        }
        let lengths = self.legs.map(|l| l.offset.length());
        let axis = self.legs[4].offset.normalize_or_zero();
        let aligned = self.legs.iter().enumerate().all(|(i, l)| {
            let travel = if i % 2 == 0 { l.offset } else { -l.offset };
            travel.dot(axis) > 0.84 * l.distance
        });
        if !aligned {
            return 0;
        }
        let min = cfg.spin_px;
        if cfg.hard_shake
            && age <= 0.68
            && age >= 0.10
            && self
                .legs
                .iter()
                .zip(lengths)
                .all(|(leg, len)| len >= min && len >= leg.seconds * cfg.spin_speed * 0.59)
            && lengths.iter().map(|d| d.min(2.5 * min)).sum::<f32>()
                >= cfg.spin_speed * age.max(0.25)
        {
            return 2;
        }
        // Do not steal the start of the fifth long stroke as a gentle shake.
        if cfg.soft_shake && lengths.iter().all(|&d| d >= threshold && d < min) {
            1
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::vec2;
    fn run(v: &[Vec2], dt: f32) -> u8 {
        let cfg = Settings {
            spin_px: 96.,
            spin_speed: 1850.,
            ..Settings::default()
        };
        let mut s = Shake::default();
        v.iter()
            .map(|&x| s.step(x, dt, &cfg))
            .find(|a| *a != 0)
            .unwrap_or(0)
    }
    #[test]
    fn corners_pauses_and_one_fast_throw_are_not_a_shake() {
        let d = vec2(180., 0.);
        assert_eq!(run(&[d, -d, d, -d], 0.065), 0);
        assert_eq!(run(&[d, -d, Vec2::ZERO, d, -d, d], 0.14), 0);
        assert_eq!(
            run(&[d * 8., -d * 0.4, d * 0.4, -d * 0.4, d * 0.4], 0.06),
            0
        );
        assert_eq!(run(&[d, -d, d, -d, vec2(0., 200.)], 0.055), 0);
        assert_eq!(run(&[d, -d, d, -d, d], 0.15), 0);
        let circle = (0..60)
            .map(|i| {
                let a = i as f32 * 0.24;
                vec2(a.cos(), a.sin()) * 35.
            })
            .collect::<Vec<_>>();
        assert_eq!(run(&circle, 1. / 120.), 0);
    }
    #[test]
    fn distinct_gestures_work_along_a_diagonal_at_all_refresh_rates() {
        for hz in [30, 60, 120, 144] {
            for (length, expected) in [(43., 1), (182., 2)] {
                let frames = (hz as f32 * 0.075).round() as i32;
                let v = (0..frames * 5)
                    .map(|i| {
                        let sign = if i / frames % 2 == 0 { 1. } else { -1. };
                        vec2(0.8, 0.6) * (sign * length / frames as f32)
                    })
                    .collect::<Vec<_>>();
                assert_eq!(run(&v, 1. / hz as f32), expected, "{hz} {length}");
            }
        }
    }
}
