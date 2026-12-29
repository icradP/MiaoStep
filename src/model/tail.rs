// SPDX-License-Identifier: AGPL-3.0-only
//! A flexible rod in the hip frame. Each link stores its tangent and
//! angular velocity. Neighbours exchange bending and damping torques.
use super::{V, rx, ry, smooth, v};
use crate::pose::Vec2;
use std::f32::consts::TAU;

pub(super) const SEGMENTS: usize = 16;
type Curve = [V; SEGMENTS + 1];

// This is a muscle target. Give the rod a short lift and a sweep, then
// let the end finish moving after the root is back at rest.
pub(super) fn flick(curve: &mut Curve, target: V, phase: f32, axes: [V; 3], behind_hair: bool) {
    let original = *curve;
    let side = target.x.signum();
    let angle = target.x.abs().atan2(target.y).clamp(0.85, 2.2);
    for j in 1..=SEGMENTS {
        let u = j as f32 / SEGMENTS as f32;
        let t = (phase - u * 0.075).max(0.);
        let lift = smooth(t / 0.24) * smooth((0.915 - t) / 0.415);
        let reach = smooth((t - 0.125) / 0.395);
        let old = original[j] - original[j - 1];
        let local = old.normalize_or_zero();
        // Lead upward past the outline of the sleeping back. The end
        // of the raised arc then curves over the flank towards the tap.
        let swing = -1.37 + 1.32 * reach + (1.43 + (angle - 0.34) * reach) * u.powf(1.22);
        let (sin, cos) = swing.sin_cos();
        // The long rear locks occupy the near flank. Swing past their
        // outer edge on the far side rather than cutting across the hair.
        let depth = if behind_hair {
            -0.12 - 0.08 * u
        } else {
            0.34 + 0.46 * u
        };
        let goal = v(side * sin, cos, depth);
        let raised = v(goal.dot(axes[0]), goal.dot(axes[1]), goal.dot(axes[2])).normalize_or_zero();
        let mix = local.lerp(raised, lift) + V::Y * (0.52 * lift * (1. - lift));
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
    spin: V,
    guide: V,
}

#[derive(Clone, Default)]
pub(crate) struct Tail {
    joints: [Joint; SEGMENTS],
    elapsed: f32,
    stalled: bool,
    last_yaw: Option<f32>,
    last_root: Option<V>,
    drive: V,
    travel: V,
    momentum: V,
    hips: V,
    settling: f32,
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

// Axis and magnitude of a short rotation. Use the chord length to keep
// torques bounded at a reversal. Projecting onto the tangent plane avoids
// accumulating spin about a link's own axis.
fn bend(from: V, to: V) -> V {
    let dot = from.dot(to);
    let axis = from.cross(to);
    if dot < -0.99 && axis.length_squared() < 1e-6 {
        // An instantaneous half turn has no unique axis. Start towards
        // the open side instead of leaving the link locked backwards.
        let up = if from.y.abs() < 0.9 { V::Y } else { V::X };
        return from.cross(up).normalize_or_zero() * 2.;
    }
    axis * (2. / (1. + dot).max(0.28)).sqrt()
}

fn bound(x: V, limit: f32) -> V {
    x * (limit / x.length().max(limit))
}

impl Tail {
    /// Sub-frame mouse events contribute to the next rendered sample.
    pub fn advance(&mut self, dt: f32, speed: Vec2, sway: f32) {
        self.stalled |= dt > 0.18 || self.elapsed + dt > 0.18;
        self.elapsed = (self.elapsed + dt).min(0.19);
        self.amount = sway;
        self.settling = (self.settling - dt).max(0.);
        self.drive = v(speed.x, 0., speed.y);
    }

    // A toy chase or a held push can move the body without any cursor
    // velocity. Measure the real displacement once, in rig units.
    pub(crate) fn movement(&mut self, delta: Vec2, size: f32) {
        if self.elapsed > 0. && size > 0. {
            self.drive = v(delta.x, 0., delta.y) * (190. / (size * self.elapsed));
        }
    }

    pub(crate) fn settling(&self) -> bool {
        self.settling > 0.
    }

    pub(super) fn swishing(&mut self) {
        self.settling = 0.42;
    }

    pub(super) fn follow(
        &mut self,
        points: &mut Curve,
        yaw: f32,
        tuck: f32,
        rest: f32,
        radii: [f32; 2],
        lift: f32,
    ) {
        let dt = std::mem::take(&mut self.elapsed);
        // Static portrait or workshop render.
        if dt <= 0. {
            return;
        }
        let old_yaw = self.last_yaw.replace(yaw);
        let anchor = points[0] + V::Y * lift;
        let old_root = self.last_root.replace(anchor);
        let reset = std::mem::take(&mut self.stalled) || old_yaw.is_none() || tuck > 0.94;
        let delta = yaw - old_yaw.unwrap_or(yaw);
        let turn = delta.sin().atan2(delta.cos());
        let freedom = (1. - tuck).powi(2);
        let free = freedom * (1. - 0.82 * rest);
        let drive = self.drive / (175. + self.drive.length());
        let root_step = if reset {
            V::ZERO
        } else {
            (anchor - old_root.unwrap_or(anchor)) / dt
        };
        let hips = bound(root_step / 52., 1.);
        if reset {
            self.travel = drive;
            self.momentum = drive;
            self.hips = hips;
        }
        // The slower filter retains momentum through braking. It changes
        // sign on acceleration, so the tip trails first and then overtakes.
        // Exact solution for two coupled low-pass filters, including
        // sparse samples when waking from the reduced idle frame rate.
        let quick = (-24. * dt).exp();
        let slow = (-7.5 * dt).exp();
        self.momentum = drive
            + (self.momentum - drive) * slow
            + (self.travel - drive) * (7.5 / (24. - 7.5) * (slow - quick));
        self.travel = drive + (self.travel - drive) * quick;
        self.hips = self.hips.lerp(hips, 1. - (-13. * dt).exp());
        let lag = ry(
            (self.momentum - self.travel) * 1.16 - self.travel * 0.18,
            -yaw,
        ) - self.hips * 0.25;
        self.ripple = (self.ripple + dt * TAU * 0.23).rem_euclid(TAU);
        let tempo = 0.29 + 0.39 * self.travel.length();
        self.phase =
            (self.phase + dt * TAU * tempo * (1. + 0.17 * self.ripple.sin())).rem_euclid(TAU);

        let guide = *points;
        let mut targets = [V::ZERO; SEGMENTS];
        let mut lengths = [0.; SEGMENTS];
        for (i, joint) in self.joints.iter_mut().enumerate() {
            let link = guide[i + 1] - guide[i];
            lengths[i] = link.length();
            if lengths[i] < 0.0001 {
                *joint = Joint::default();
                continue;
            }
            let tangent = link / lengths[i];
            let u = (i + 1) as f32 / SEGMENTS as f32;
            let reach = smooth(u);
            let tip = smooth((u - 0.52) / 0.48);
            let phase = self.phase - 4.22 * u;
            let curl = (phase.sin() * 0.38 + (phase * 2. + self.ripple).sin() * 0.14) * reach
                + (0.30 + 0.17 * self.ripple.cos()) * tip;
            let wag =
                (phase + 1.16).sin() * 0.30 * reach + (self.ripple - 2.3 * u).cos() * 0.23 * tip;
            let active = self.amount * free;
            // Only transverse force bends a link. A hard stop parallel
            // to its tangent should not reverse the direction of the link.
            let muscle = rx(tangent, curl * active);
            let force = V::X * (wag * active) + lag * (reach * free);
            let desired = muscle + force - muscle * force.dot(muscle);
            let target = if desired.length_squared() < 0.01 {
                tangent
            } else {
                desired.normalize_or_zero()
            };
            targets[i] = target;
            if reset || joint.direction == V::ZERO {
                *joint = Joint {
                    direction: target,
                    guide: target,
                    spin: V::ZERO,
                };
            }
        }

        if !reset {
            self.integrate(&targets, &lengths, dt, turn * free, tuck);
        }
        let directions = self.joints.map(|joint| joint.direction);
        for (i, joint) in self.joints.iter_mut().enumerate() {
            let length = lengths[i];
            if length < 0.0001 {
                points[i + 1] = points[i];
                continue;
            }
            joint.guide = targets[i];
            let u = (i + 1) as f32 / SEGMENTS as f32;
            let tangent = (guide[i + 1] - guide[i]) / length;
            // Filter only local kinks. A symmetric stencil preserves both
            // the broad bend and the timing of a wave travelling either way.
            let left = directions[i.saturating_sub(1)];
            let right = directions[(i + 1).min(SEGMENTS - 1)];
            let bent = (joint.direction * 0.54 + (left + right) * 0.23).normalize_or_zero();
            let mut direction = tangent.lerp(bent, freedom).normalize_or_zero();
            if direction == V::ZERO {
                direction = tangent;
            }
            let radius = radii[0] + (radii[1] - radii[0]) * u.powf(0.88);
            let floor = guide[i + 1]
                .y
                .min(radius.max(2.6) - 40. * tuck - lift.max(0.));
            let min_y = ((floor - points[i].y) / length).clamp(-1., 1.);
            if direction.y < min_y {
                let flat = v(direction.x, 0., direction.z).normalize_or_zero();
                let flat = if flat == V::ZERO { -V::Z } else { flat };
                direction = flat * (1. - min_y * min_y).sqrt() + V::Y * min_y;
            }
            points[i + 1] = points[i] + direction * length;
        }
    }
    fn integrate(
        &mut self,
        targets: &[V; SEGMENTS],
        lengths: &[f32; SEGMENTS],
        dt: f32,
        turn: f32,
        tuck: f32,
    ) {
        // Substep the whole chain together. A difference of two rotation
        // errors is a bend relative to the authored arc, so a curled tail
        // can transmit a wave without straightening out.
        let n = ((dt * 360.).ceil() as usize).clamp(1, 72);
        let h = dt / n as f32;
        let mut errors = [V::ZERO; SEGMENTS];
        for step in 1..=n {
            let fraction = step as f32 / n as f32;
            for (i, joint) in self.joints.iter_mut().enumerate() {
                let u = (i + 1) as f32 / SEGMENTS as f32;
                let angle = -turn * (0.10 + 0.84 * smooth(u)) / n as f32;
                joint.direction = ry(joint.direction, angle);
                joint.spin = ry(joint.spin, angle);
                let intent = joint.guide.lerp(targets[i], fraction).normalize_or_zero();
                errors[i] = bend(joint.direction, intent);
            }
            let old = self.joints;
            for (i, joint) in self.joints.iter_mut().enumerate() {
                if lengths[i] < 0.0001 {
                    continue;
                }
                let u = i as f32 / (SEGMENTS - 1) as f32;
                let response = 8.4 + 60. * (1. - u).powi(7) + 20. * tuck;
                let drag = 1.50 * response + 0.22 * joint.spin.length_squared();
                let mut torque = errors[i] * (response * response) - joint.spin * drag;
                for j in [i.saturating_sub(1), (i + 1).min(SEGMENTS - 1)] {
                    if j != i && lengths[j] > 0. {
                        torque += (errors[i] - errors[j]) * (73. * 73.)
                            + (old[j].spin - joint.spin) * 28.;
                        // Spread a tight bend across several links. This
                        // soft stop engages only above about 15 degrees.
                        let arc = smooth((0.966 - joint.direction.dot(old[j].direction)) / 0.14);
                        torque += joint.direction.cross(old[j].direction) * (arc * 48. * 48.);
                    }
                }
                let w = bound(joint.spin + torque * h, 23.);
                let d = joint.direction;
                joint.direction = (d + w.cross(d) * h).normalize_or_zero();
                joint.spin = w - joint.direction * w.dot(joint.direction);
            }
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
            tail.follow(&mut line(V::Y), 0., 0., 0., [4., 3.], 0.);
            let bent = v(0., 0.8, -0.6);
            for i in 1..=hz {
                let mut points = line(bent);
                tail.advance(dt, Vec2::ZERO, 0.);
                tail.follow(&mut points, 0., 0., 0., [4., 3.], 0.);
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
    fn a_local_impulse_reaches_the_middle_before_the_tip() {
        for hz in [30, 60, 120, 144] {
            let mut tail = Tail::default();
            let dt = 1. / hz as f32;
            tail.advance(dt, Vec2::ZERO, 0.);
            tail.follow(&mut line(V::Y), 0., 0., 0., [4., 3.], 0.);
            // No guide motion, no sway and no travel. Only the first joint
            // receives an impulse. The rest must be driven by its neighbours.
            tail.joints[0].spin = V::Z * 14.;
            let mut peaks = [(0., 0); 3];
            for tick in 1..=hz {
                tail.advance(dt, Vec2::ZERO, 0.);
                let mut p = line(V::Y);
                tail.follow(&mut p, 0., 0., 0., [4., 3.], 0.);
                for (k, idx) in [0, 7, 15].into_iter().enumerate() {
                    let bend = tail.joints[idx].direction.x.abs();
                    if bend > peaks[k].0 {
                        peaks[k] = (bend, tick);
                    }
                }
            }
            assert!(
                peaks[2].0 > 0.001 && peaks[0].1 < peaks[1].1 && peaks[1].1 < peaks[2].1,
                "{hz} Hz {peaks:?}"
            );
            assert!(tail.joints.iter().all(|j| j.spin.length() < 0.01));
        }
    }

    #[test]
    fn independent_travel_and_braking_have_the_same_timing_at_different_scales() {
        let mut samples = Vec::new();
        for (hz, size) in [(30, 80.), (60, 190.), (120, 320.), (144, 112.)] {
            let dt = 1. / hz as f32;
            let mut tail = Tail::default();
            let mut frame = Vec::new();
            for tick in 0..=(hz * 3 / 2) {
                let speed = if tick > 0 && tick <= hz / 2 { 320. } else { 0. };
                tail.advance(dt, Vec2::ZERO, 0.);
                tail.movement(vec2(speed * size / 190. * dt, 0.), size);
                let mut p = line(V::Y);
                tail.follow(&mut p, 0., 0., 0., [4., 3.], 0.);
                if tick > 0 && tick % (hz / 6) == 0 {
                    frame.push(p[SEGMENTS].x);
                }
            }
            assert!(
                frame[0] < -2. && frame[3] > 2. && frame.last().unwrap().abs() < 0.08,
                "{hz}: {frame:?}"
            );
            samples.push(frame);
        }
        for frame in &samples[1..] {
            for (a, b) in frame.iter().zip(&samples[0]) {
                assert!((a - b).abs() < 1.6, "{samples:?}");
            }
        }
    }

    #[test]
    fn sleep_sweep_preserves_length_and_settles_after_the_drive_stops() {
        for side in [-1., 1.] {
            let mut tail = Tail::default();
            let base = line(-V::Z);
            let mut prev = base[SEGMENTS];
            let mut after = 0f32;
            let mut sweep = 0f32;
            for tick in 0..=135 {
                let mut p = base;
                let phase = tick as f32 / 50.;
                if phase < 1. {
                    flick(
                        &mut p,
                        v(30. * side, 5., 10.),
                        phase,
                        [V::X, V::Y, V::Z],
                        false,
                    );
                    tail.swishing();
                }
                tail.advance(1. / 60., Vec2::ZERO, 0.);
                tail.follow(&mut p, 0., 0., 1., [4., 3.], 0.);
                assert_eq!(p[0], base[0]);
                for pair in p.windows(2) {
                    assert!(((pair[1] - pair[0]).length() - 3.).abs() < 0.001);
                }
                let tip = p[SEGMENTS];
                assert!((tip - prev).length() < 12., "{tick} {tip:?} {prev:?}");
                if phase >= 1. {
                    after = after.max((tip - prev).length());
                }
                sweep = sweep.max(side * tip.x);
                prev = tip;
            }
            assert!(sweep > 8. && after > 0.05, "{sweep} {after}");
            assert!(
                (prev - base[SEGMENTS]).length() < 0.1 && !tail.settling(),
                "{prev:?}"
            );
        }
    }

    #[test]
    fn takeoff_and_landing_travel_down_the_tail_even_without_horizontal_motion() {
        let mut tail = Tail::default();
        let mut lag = 0f32;
        let mut rise = 0f32;
        for frame in 0..125 {
            let t = (frame as f32 / 45.).min(1.);
            let lift = 28. * 4. * t * (1. - t);
            let mut p = line(-V::Z);
            tail.advance(1. / 120., Vec2::ZERO, 0.);
            tail.follow(&mut p, 0., 0., 0., [4., 3.], lift);
            let y = p[SEGMENTS].y - p[0].y;
            if frame < 25 {
                lag = lag.min(y);
            }
            if frame > 30 {
                rise = rise.max(y);
            }
        }
        assert!(lag < -0.8 && rise > 0.8, "takeoff {lag}, landing {rise}");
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
            tail.follow(&mut points, angle, 0., 0., [4., 3.], 0.);
            assert_eq!(points[0], original[0]);
            for i in 1..=SEGMENTS {
                assert!(points[i].y >= 2.99);
                assert!(((points[i] - points[i - 1]).length() - 3.).abs() < 0.001);
            }
        }
        let mut points = line(-V::Z);
        tail.advance(1. / 60., Vec2::ZERO, 1.);
        tail.follow(&mut points, 1.5, 1., 0., [4., 3.], 0.);
        assert_eq!(points, line(-V::Z));
    }
}
