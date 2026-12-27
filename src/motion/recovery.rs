// SPDX-License-Identifier: AGPL-3.0-only
//! Weight transfer, paw placement and the short turn back to a rest pose.
use super::{Motion, PI, Pose, curve, follow, wrap};
use crate::pose;

// The side-view correction also rotates the feet. Resolve both the
// anchor and the hind contacts using the same bearing as the renderer.
pub(super) fn bearing(yaw: f32, columbia: bool) -> f32 {
    if columbia {
        yaw + crate::columbia::Shape::new(&pose::stand(), yaw, 0.).bearing_offset(yaw)
    } else {
        yaw
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    busy: bool,
    phase: Option<f32>,
    landing: Pose,
    lead: usize,
    force: f32,
    after_turn: bool,
    arc: f32,
    span: f32,
    pub(super) yaw_step: f32,
    pub(super) pivoting: bool,
    pub(super) gentle: bool,
}

impl Recovery {
    pub(super) fn collecting(&self) -> bool {
        self.phase.is_some()
    }

    pub(super) fn start(&mut self, landing: Pose, after_turn: bool) {
        self.landing = landing;
        let feet = landing.paws;
        let home = pose::stand().paws;
        let gap = |i: usize| (feet[i] - home[i]).length();
        // Transfer the more displaced diagonal first, preserving the
        // weight-bearing pair until the first pair has landed.
        self.lead = usize::from(gap(1) + gap(2) > gap(0) + gap(3));
        self.after_turn = after_turn;
        self.phase = Some(0.);
        self.busy = false;
        self.arc = 0.;
    }

    // Each hind paw stays at its last angle on the desk while its partner
    // swings around the planted forepaws. The final two steps both land
    // on the destination bearing. A short turn needs fewer steps.
    pub(super) fn pivot_feet(&self, p: &mut Pose, radius: f32, yaw: f32, columbia: bool) {
        if !self.pivoting || self.span < 0.001 {
            return;
        }
        let count = 2. * (self.span / 0.72).ceil();
        let unit = self.span / count;
        let phase = (self.arc / unit).min(count);
        let step = phase.floor().min(count - 1.);
        let t = phase - step;
        let sign = self.yaw_step.signum();
        let swing = (step as usize + usize::from(sign > 0.)) % 2;
        let contact = |step: f32| {
            if step < 0. {
                0.
            } else if step >= count - 2. {
                count
            } else {
                step + 1.45
            }
        };
        let weight = curve(0.015, 0.135, self.span);
        for i in 0..2 {
            let (angle, lift) = if i == swing {
                let from = contact(step - 2.);
                let to = contact(step);
                (
                    from + (to - from) * curve(0., 1., t),
                    (PI * t).sin().max(0.) * weight,
                )
            } else {
                (contact(step - 1.), 0.)
            };
            let planted_yaw = yaw + (angle - phase) * unit * sign;
            let (s, c) = (bearing(planted_yaw, columbia) - bearing(yaw, columbia)).sin_cos();
            let foot = &mut p.paws[i + 2];
            let (x, z) = (foot.x, foot.z - radius);
            foot.x = c * x + s * z;
            foot.z = radius - s * x + c * z;
            foot.y = 8.7 * lift;
            p.paw_curl[i + 2] = 0.46 * lift;
        }
    }

    pub(super) fn plant(&self, p: &mut Pose) {
        let Some(age) = self.phase else {
            return;
        };
        let stand = pose::stand();
        let scale = if self.after_turn { 0.70 } else { 1. };
        let time = age / scale;
        // Absorb the last running stride once. The hips descend to the
        // standing height monotonically, then stay there for the rebound.
        let land = curve(0., 0.055, time);
        let from = &self.landing;
        p.pelvis = from.pelvis.lerp(p.pelvis, land);
        p.pelvis_roll = from.pelvis_roll * (1. - land);
        p.squash = 1. + (from.squash - 1.) * (1. - land);
        for i in 0..4 {
            let first = i == self.lead || i == 3 - self.lead;
            let start = if first { 0.072 } else { 0.196 };
            let t = ((time - start) / 0.112).clamp(0., 1.);
            let foot = from.paws[i];
            let home = stand.paws[i];
            // An airborne paw can already aim for home on the way
            // down. Only step again if there is still ground to cover.
            let aim = curve(0.5, 6., foot.y);
            let touch = foot.lerp(home, aim);
            let gap = (touch.x - home.x).hypot(touch.z - home.z);
            let lift = (PI * t).sin().max(0.) * curve(0.8, 7., gap) * scale;
            let mut at = foot.lerp(touch, land).lerp(home, curve(0., 1., t));
            at.y = foot.y.max(0.) * (1. - land) + 3.7 * lift;
            p.paws[i] = at;
            p.paw_curl[i] = from.paw_curl[i] * (1. - land) + 0.18 * lift;
        }
        // The elastic wave is local to the spine. The head has a slower
        // joint spring and follows through while the chest is rising.
        let pulse = |delay: f32| {
            let t = (time - delay).max(0.);
            (t * 32.).sin() * (-8.4 * t).exp() * curve(0.34, 0.245, time)
        };
        let strength = if self.after_turn { 0.12 } else { self.force };
        p.chest_load = pulse(0.) * strength;
        p.head.y -= 8.2 * p.chest_load;
        p.head.z += 3.2 * p.chest_load;
        p.head_pitch += 0.12 * p.chest_load;
        p.tail_lift += 0.24 * pulse(0.041) * strength;
        for ear in &mut p.ear_pitch {
            *ear += 0.16 * pulse(0.025) * strength;
        }
    }
}

impl Motion {
    pub(super) fn recover_step(&mut self, dt: f32) {
        if !self.desktop_overlay {
            return;
        }
        // Slow reverse strokes arrive as spaced-out one-pixel packets.
        // Do not play a separate landing between consecutive packets.
        let speed = self.travel_speed();
        let moving = self.since_travel < 0.037
            // Decaying speed crosses the slow-walk threshold on every fast
            // stop. Only a new stroke can interrupt an ongoing landing.
            || (!self.recovery.collecting() && speed < 135. && self.since_travel < 0.48 && self.ground.guide_age < 0.145);
        let error = wrap(self.aim - self.yaw).abs();
        let gentle = moving
            && self.travelled
            && self.tap >= 1.
            && !self.roll.active
            && self.fall <= 0.
            && self.purr <= 0.
            && !self.pouncing
            && speed < if self.recovery.gentle { 175. } else { 130. }
            && (self.ground.backing || error > if self.recovery.gentle { 0.12 } else { 1.62 });
        self.recovery.gentle = gentle;
        let busy = self.tap < 1.
            || self.dragging
            || self.roll.active
            || self.roll.tuck > 0.1
            || self.purr > 0.
            || self.fall > 0.
            || self.wake > 0.
            || self.loading
            || self.voice > 0.
            || self.ground.rush.active()
            || self.pouncing;
        let seated = self.resting_on_ground();
        let r = &mut self.recovery;
        r.pivoting = false;
        if busy || moving {
            r.busy = true;
            r.phase = None;
            r.arc = 0.;
            if self.since_travel == 0. {
                r.force = 0.10 + 1.10 * curve(55., 500., speed);
            } else if busy {
                r.force = 0.34;
            }
        } else if seated {
            r.busy = false;
            r.phase = None;
        } else if r.busy {
            if self.drag_rebound > 0. {
                r.force = 0.33;
            }
            r.start(self.body.pose, false);
        } else if let Some(age) = &mut r.phase {
            // A fresh click can hurry the last step without cutting from
            // crossed legs straight to the new contact pose.
            *age += dt * if self.pending.is_empty() { 1. } else { 3. };
            let duration = if r.after_turn { 0.218 } else { 0.346 };
            if *age >= duration {
                r.phase = None;
            }
        }
    }

    // A speed limit and a braking distance give every turn the same
    // angular cruise speed. Short arcs never inherit a full turn's time.
    pub(super) fn turn_home(&mut self, goal: f32, dt: f32) {
        let error = wrap(goal - self.yaw);
        let limit = self.home_rate;
        let accel = limit / 0.145;
        let stop = (2. * accel * error.abs()).sqrt();
        let mut speed = (self.turn * error.signum()).clamp(0., limit);
        speed += (stop.min(limit) - speed).clamp(-accel * dt, accel * dt);
        let change = error.signum() * (speed * dt).min(error.abs());
        self.yaw = wrap(self.yaw + change);
        self.turn_side = 0.;
        let finished = change.abs() >= error.abs();
        self.turn = if finished { 0. } else { change / dt };
        self.recovery.pivoting = change.abs() > 0.00001;
        self.recovery.yaw_step = change;
        self.recovery.span = self.recovery.arc + error.abs();
        self.recovery.arc += change.abs();
        if finished && self.recovery.arc > 0.11 && !self.resting_on_ground() {
            self.recovery.start(self.body.pose, true);
        }
        follow(&mut self.turn_lag, self.turn, 12., dt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_slow_reverse_takes_small_steps_without_replaying_the_stop_on_every_pixel() {
        for button in [0, 1, 2, 3, 4] {
            let mut m = Motion::new();
            m.desktop_overlay = true;
            m.settings.turn_rate = 1.71;
            m.settings.sit = false;
            m.set_scale(0.8);
            let dt = 1. / 60.;
            for _ in 0..46 {
                m.advance(dt, 3., 0., button, 0);
            }
            let mut up = false;
            let mut steps = 0;
            let mut turning = 0;
            for tick in 0..170 {
                let delta = if tick % 2 == 0 { -1. } else { 0. };
                let old = m.yaw;
                let (p, angle, _) = m.advance(dt, delta, 0., button, 0);
                if m.recovery.gentle && !m.ground.backing {
                    assert!(
                        wrap(angle - old).abs() < 4.4 * dt,
                        "{button} {tick}: {old} to {angle}"
                    );
                    assert!(!m.recovery.collecting());
                    let raised = p.paws[2].y > 2.5;
                    if !up && raised {
                        steps += 1;
                    }
                    up = raised;
                    turning += 1;
                }
            }
            assert!(
                turning > 48 && (1..=5).contains(&steps),
                "{button} {steps} steps in {turning} frames"
            );
            assert!(m.yaw.sin() < -0.97);
            if button == 0 {
                let mut quick = false;
                for _ in 0..20 {
                    m.advance(dt, 12., 0., 0, 0);
                    quick |= m.turn.abs() > 7.;
                }
                assert!(quick);
            }
        }
    }
    #[test]
    fn the_short_arc_has_a_constant_cruise_and_brakes_without_overshoot() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut lengths = vec![];
            for (from, to) in [(0., 45.), (180., 0.), (170., -170.), (-170., 170.)] {
                let mut m = Motion::new();
                m.desktop_overlay = true;
                m.yaw = f32::to_radians(from);
                let target = f32::to_radians(to);
                let sign = wrap(target - m.yaw).signum();
                let mut total = 0.;
                let mut cruise = 0;
                let mut n = 0;
                while wrap(target - m.yaw).abs() > 0.00005 {
                    let old = m.yaw;
                    m.turn_home(target, dt);
                    let d = wrap(m.yaw - old);
                    assert!(d * sign >= -0.00001 && d.abs() <= m.home_rate * dt + 0.00001);
                    if (d.abs() / dt - m.home_rate).abs() < 0.001 {
                        cruise += 1;
                    }
                    total += d.abs();
                    n += 1;
                    assert!(n < hz * 3);
                }
                assert!((total - wrap(target - f32::to_radians(from)).abs()).abs() < 0.0001);
                if from == 180. {
                    assert!(cruise > hz);
                }
                lengths.push(n);
            }
            assert!(lengths[1] > lengths[0] * 3 && lengths[0] > lengths[2]);
            assert_eq!(lengths[2], lengths[3]);
        }
    }

    #[test]
    fn rear_steps_alternate_and_support_the_entire_turn_in_both_directions() {
        for sign in [-1., 1.] {
            let mut m = Motion::new();
            m.desktop_overlay = true;
            let mut last = None;
            let mut steps = 0;
            for _ in 0..180 {
                m.turn_home(sign * 2.35, 1. / 60.);
                if m.recovery.collecting() {
                    break;
                }
                let mut p = pose::stand();
                m.recovery
                    .pivot_feet(&mut p, m.forepaw_radius, m.yaw, false);
                assert_eq!(p.paws[..2], pose::stand().paws[..2]);
                assert!(p.paws[2].y == 0. || p.paws[3].y == 0.);
                for i in 2..4 {
                    if p.paws[i].y > 4. && last != Some(i) {
                        steps += 1;
                        last = Some(i);
                    }
                }
            }
            assert!(m.recovery.collecting() && steps >= 6, "{steps} steps");
        }
    }

    #[test]
    fn fast_stops_keep_a_diagonal_planted_while_the_spine_rebounds() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for direction in 0..8 {
                let angle = direction as f32 * PI / 4.;
                let mut m = Motion::new();
                m.desktop_overlay = true;
                for _ in 0..hz {
                    let speed = 520. * dt;
                    m.advance(dt, speed * angle.sin(), speed * angle.cos(), 0, 0);
                }
                let mut previous = None;
                let mut frames = 0;
                let mut min = 0f32;
                let mut max = 0f32;
                for _ in 0..hz / 2 {
                    let (p, _, _) = m.advance(dt, 0., 0., 0, 0);
                    let Some(age) = m.recovery.phase else {
                        continue;
                    };
                    if let Some(last) = previous {
                        assert!(age > last, "stop restarted at {age} after {last}");
                    }
                    previous = Some(age);
                    if age < 0.055 {
                        continue;
                    }
                    assert_eq!(p.squash, 1.);
                    assert!((p.pelvis - pose::stand().pelvis).length() < 0.001);
                    assert!(p.pelvis_roll.abs() < 0.001);
                    assert!(
                        [0, 1]
                            .into_iter()
                            .any(|i| p.paws[i].y == 0. && p.paws[3 - i].y == 0.),
                        "{hz} {direction} {age} {:?}",
                        p.paws
                    );
                    frames += 1;
                    max = max.max(p.chest_load);
                    min = min.min(p.chest_load);
                }
                assert!(
                    frames >= hz / 4 && max > 0.42 && min < -0.22,
                    "{hz} {direction} {frames} {max} {min}"
                );
            }
        }
    }

    #[test]
    fn a_fast_stop_rebounds_during_replant_and_the_last_pair_lands_before_sitting() {
        let mut m = Motion::new();
        m.desktop_overlay = true;
        m.settings.sit_after = 1.;
        for _ in 0..40 {
            m.advance(1. / 60., 0., -7., 0, 0);
        }
        let mut placed = false;
        let mut pivot = false;
        let mut lifts = [0f32; 2];
        let mut minimum = 0.;
        let mut maximum = 0.;
        let mut settled = false;
        for i in 0..190 {
            let (p, _, _) = m.advance(1. / 60., 0., 0., 0, 0);
            if m.recovery.collecting() && !pivot {
                minimum = f32::min(minimum, p.chest_load);
                maximum = f32::max(maximum, p.chest_load);
                placed = true;
            }
            if m.recovery.pivoting {
                assert!(placed && !m.resting_on_ground());
                pivot = true;
                for (j, v) in lifts.iter_mut().enumerate() {
                    assert_eq!(p.paws[j], pose::stand().paws[j]);
                    *v = v.max(p.paws[j + 2].y);
                }
            }
            if m.resting_on_ground() && !settled {
                assert!(pivot && !m.recovery.collecting(), "tick {i}");
                for (q, std) in p.paws.iter().zip(pose::stand().paws) {
                    assert!((std - *q).length() < 2., "leg {q:?} vs {std:?}");
                }
                settled = true;
            }
        }
        assert!(minimum < -0.20 && maximum > 0.45, "{minimum} {maximum}");
        assert!(settled && lifts.iter().all(|v| *v > 4.));
    }
}
