// SPDX-License-Identifier: AGPL-3.0-only
//! Flexible, length-preserving follow-through on the rig's tail curve.
//! Store unit tangents in the hip frame, never absolute screen positions.
use super::{V, rx, ry, smooth, v};
use crate::pose::Vec2;
use std::f32::consts::TAU;

pub(super) const SEGMENTS: usize = 16;
type Curve = [V; SEGMENTS + 1];

// The wave travels from the hips to the tuft. Bend each link of the
// existing resting curve, keeping its length and the root position.
pub(super) fn flick(curve: &mut Curve, target: V, phase: f32, axes: [V; 3]) {
    let original = *curve;
    let side = target.x.signum();
    let angle = target.x.abs().atan2(target.y).clamp(0.85, 2.2);
    for j in 1..=SEGMENTS {
        let u = j as f32 / SEGMENTS as f32;
        let t = (phase - u * 0.14).max(0.);
        let lift = smooth(t / 0.23) * smooth((0.86 - t) / 0.34);
        let reach = smooth((t - 0.12) / 0.32);
        let old = original[j] - original[j - 1];
        let local = old.normalize_or_zero();
        // Lead upward past the outline of the sleeping back. The end
        // of the raised arc then curves over the flank towards the tap.
        let swing = -0.69 * (1. - u * 0.84) * (1. - reach)
            + reach * (-0.24 + (angle + 1.18) * u.powf(1.25));
        let (sin, cos) = swing.sin_cos();
        let goal = v(side * sin, cos, 0.44 + 0.33 * u);
        let raised = v(goal.dot(axes[0]), goal.dot(axes[1]), goal.dot(axes[2])).normalize_or_zero();
        let mix = local.lerp(raised, lift) + V::Y * (0.67 * lift * (1. - lift));
        let dir = if mix.length_squared() > 0.001 {
            mix.normalize_or_zero()
        } else {
            local
        };
        curve[j] = curve[j - 1] + dir * old.length();
    }
}

#[derive(Default, Clone, Copy)]
struct Joint {
    direction: V,
    velocity: V,
    guide: V,
}

#[derive(Clone, Default)]
pub(crate) struct Tail {
    joints: [Joint; SEGMENTS],
    elapsed: f32,
    stalled: bool,
    last_yaw: Option<f32>,
    travel: V,
    wind: V,
    phase: f32,
    ripple: f32,
    amount: f32,
}

// Rotate the trailing segments toward the normal of a linked floor
// opening. Work in the hip frame shared by the two views, preserving both
// the attached root and the length of each segment. The base can peel
// away before the very tip has cleared the opening.
pub(super) fn thread(points: &mut Curve, pitch: f32, amount: f32, release: f32) {
    let guide = *points;
    for i in 0..SEGMENTS {
        let u = (i as f32 + 0.5) / SEGMENTS as f32;
        let weight = amount * (1. - smooth((release - 0.24 * u) / 0.76));
        let segment = guide[i + 1] - guide[i];
        let bend = (u * TAU - amount * 2.8).sin() * 0.36 + 0.16;
        let angle = -std::f32::consts::FRAC_PI_2 - pitch - bend;
        let normal = v(0.14 * (u * TAU).cos(), angle.sin(), -angle.cos()).normalize_or_zero();
        let direction = segment
            .normalize_or_zero()
            .lerp(normal, weight)
            .normalize_or_zero();
        points[i + 1] = points[i] + direction * segment.length();
    }
}

impl Tail {
    /// Integrate every input sample, including button events between paints.
    pub fn advance(&mut self, dt: f32, speed: Vec2, sway: f32) {
        let speed = v(speed.x, 0., speed.y);
        let magnitude = speed.length();
        let drive = speed / (105. + magnitude);
        if dt > 0.18 {
            self.stalled = true;
        }
        self.elapsed = (self.elapsed + dt).min(0.12);
        self.amount = sway;
        self.travel = self.travel.lerp(drive, 1. - (-10. * dt).exp());
        self.wind = self.wind.lerp(self.travel - drive, 1. - (-16. * dt).exp());
        let tempo = 0.29 + 0.39 * self.travel.length();
        self.ripple = (self.ripple + dt * TAU * 0.23).rem_euclid(TAU);
        self.phase =
            (self.phase + dt * TAU * tempo * (1. + 0.17 * self.ripple.sin())).rem_euclid(TAU);
    }

    /// The root stays attached. Respond quickly near the pelvis and let the
    /// end coast as the body brakes or turns. Use the same local curve for
    /// the silhouette, the ground shadow and attachments to the last bone.
    pub(super) fn follow(
        &mut self,
        points: &mut Curve,
        yaw: f32,
        tuck: f32,
        rest: f32,
        radii: [f32; 2],
    ) {
        let dt = std::mem::take(&mut self.elapsed);
        let stalled = std::mem::take(&mut self.stalled);
        if dt <= 0. {
            return;
        } // One-off portrait, no active simulation.
        let previous = self.last_yaw.replace(yaw);
        let reset = previous.is_none() || stalled || dt > 0.18;
        let delta = yaw - previous.unwrap_or(yaw);
        let turn = delta.sin().atan2(delta.cos());
        let wind = ry(self.wind, -yaw);
        let freedom = (1. - tuck).powi(2);
        let airborne = freedom * (1. - 0.80 * rest);
        let n = ((dt * 180.).ceil() as u32).clamp(1, 36);
        let h = dt / n as f32;
        let guide = *points;
        let mut prior = V::ZERO;
        for (i, joint) in self.joints.iter_mut().enumerate() {
            let u = (i + 1) as f32 / SEGMENTS as f32;
            let segment = guide[i + 1] - guide[i];
            let length = segment.length();
            if length < 0.0001 {
                points[i + 1] = points[i];
                *joint = Joint::default();
                continue;
            }
            let reach = smooth(u);
            let tip = smooth((u - 0.52) / 0.48);
            let phase = self.phase - 3.45 * u;
            let curl = (phase.sin() * 0.28 + (phase * 2. + self.ripple).sin() * 0.11) * reach
                + (0.24 + 0.14 * self.ripple.cos()) * tip;
            let wag =
                (phase + 1.16).sin() * 0.30 * reach + (self.ripple - 2.3 * u).cos() * 0.23 * tip;
            let tangent = segment / length;
            let target = rx(tangent, self.amount * airborne * curl)
                + (V::X * (wag * self.amount) + wind * (0.94 * reach)) * airborne;
            let target = if target.length_squared() < 1e-8 {
                tangent
            } else {
                target.normalize_or_zero()
            };
            if reset || tuck > 0.94 || joint.direction == V::ZERO {
                *joint = Joint {
                    direction: target,
                    guide: target,
                    velocity: V::ZERO,
                };
            } else {
                let rate = 55. / (1. + 3.5 * u * u) + 35. * tuck;
                let lag = -turn * airborne * (0.12 + 0.75 * reach) / n as f32;
                for step in 1..=n {
                    let intent = joint.guide.lerp(target, step as f32 / n as f32);
                    let axis = ry(joint.direction, lag);
                    let spring = (intent - axis) * rate;
                    let speed = ry(joint.velocity, lag);
                    let speed = speed + (spring - speed * 1.55) * (h * rate);
                    joint.direction = (axis + speed * h).normalize_or_zero();
                    joint.velocity = speed - joint.direction * speed.dot(joint.direction);
                }
                joint.guide = target;
            }
            // Bound the departure from the guide during a fast U-turn.
            // Propagate a little of the preceding bend to avoid a hinge.
            let mut direction = joint.direction;
            let limit = smooth((0.35 - direction.dot(target)) / 1.28);
            direction = direction.lerp(target, 0.66 * limit).normalize_or_zero();
            if i > 0 {
                direction = direction.lerp(prior, 0.22 * airborne).normalize_or_zero();
            }
            // Blend back to the authored wrap as the cat curls up for a roll.
            direction = tangent.lerp(direction, freedom).normalize_or_zero();
            if direction == V::ZERO {
                direction = tangent;
            }
            let radius = radii[0] + (radii[1] - radii[0]) * u.powf(0.88);
            let floor = guide[i + 1].y.min(radius.max(2.6) - 40. * tuck);
            let min_y = ((floor - points[i].y) / length).clamp(-1., 1.);
            if direction.y < min_y {
                let flat = v(direction.x, 0., direction.z).normalize_or_zero();
                let flat = if flat == V::ZERO { -V::Z } else { flat };
                direction = flat * (1. - min_y * min_y).sqrt() + V::Y * min_y;
            }
            points[i + 1] = points[i] + direction * length;
            prior = direction;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::vec2;

    fn line(axis: V) -> Curve {
        std::array::from_fn(|i| v(0., 30., -24.) + axis * (3. * i as f32))
    }

    #[test]
    fn a_threaded_tail_follows_the_rim_without_pulling_away_from_the_hip() {
        for tick in 0..=60 {
            let t = tick as f32 / 60.;
            let mut chain = line(-V::Z);
            let root = chain[0];
            thread(
                &mut chain,
                -1.6 + 1.7 * t,
                smooth(4. * t),
                smooth(3. * t - 1.8),
            );
            assert_eq!(chain[0], root);
            for pair in chain.windows(2) {
                assert!(((pair[1] - pair[0]).length() - 3.).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn tip_follows_the_base_then_settles_without_stretching() {
        for hz in [30, 60, 120, 144] {
            let mut tail = Tail::default();
            let dt = 1. / hz as f32;
            tail.advance(dt, Vec2::ZERO, 0.);
            tail.follow(&mut line(V::Y), 0., 0., 0., [4., 3.]);
            let bent = v(0., 0.8, -0.6);
            for i in 1..=hz {
                let mut points = line(bent);
                tail.advance(dt, Vec2::ZERO, 0.);
                tail.follow(&mut points, 0., 0., 0., [4., 3.]);
                assert_eq!(points[0], line(V::Y)[0]);
                for pair in points.windows(2) {
                    assert!(((pair[1] - pair[0]).length() - 3.).abs() < 0.0001);
                }
                let first = (points[1] - points[0]) / 3.;
                let last = (points[SEGMENTS] - points[SEGMENTS - 1]) / 3.;
                if i == hz / 10 {
                    assert!(
                        first.z < -0.48 && last.z > -0.33,
                        "{hz}: {first:?}, {last:?}"
                    );
                }
                if i == hz {
                    assert!((last - bent).length() < 0.003);
                }
            }
        }
    }

    #[test]
    fn sharp_turns_keep_links_attached_and_the_roll_uses_its_own_curve() {
        let mut tail = Tail::default();
        for i in 0..160 {
            let sign = if (i / 30) % 2 == 0 { 1. } else { -1. };
            let angle = if sign > 0. { 3.12 } else { -3.12 };
            let mut points = line(v(0., -0.5, -0.8660254));
            for p in &mut points {
                p.y = p.y.max(4.);
            }
            let original = points;
            tail.advance(1. / 60., vec2(sign * 600., 0.), 1.);
            tail.follow(&mut points, angle, 0., 0., [4., 3.]);
            assert_eq!(points[0], original[0]);
            for i in 1..=SEGMENTS {
                assert!(points[i].y >= 2.99);
                assert!(((points[i] - points[i - 1]).length() - 3.).abs() < 0.001);
            }
        }
        let mut points = line(-V::Z);
        tail.advance(1. / 60., Vec2::ZERO, 1.);
        tail.follow(&mut points, 1.5, 1., 0., [4., 3.]);
        assert_eq!(points, line(-V::Z));
    }
}
