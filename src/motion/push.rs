// SPDX-License-Identifier: AGPL-3.0-only
//! A drag is supported by the forepaws. The hind feet alternate underneath
//! the hips and take two short corrective steps when the pointer stops.
use super::{GROUND_Y, Motion, PI, Pose, TAU, Vec2, curve, envelope, follow, vec2, vec3, wrap};

#[derive(Default)]
pub(super) struct Push {
    phase: f32,
    speed: f32,
    tension: f32,
    still: f32,
    silence: f32,
    grace: f32,
    effort: f32,
    leading: usize,
    held: f32,
    grip: f32,
    pivot: f32,
    steering: GripTurn,
}

#[derive(Default)]
struct GripTurn {
    trail: Vec2,
    aligned: bool,
    backing: bool,
    committed: bool,
    reverse_speed: f32,
    reverse_span: f32,
    fast_time: f32,
    angular_speed: f32,
}

impl GripTurn {
    // Work in screen coordinates: the camera foreshortens the desk,
    // so even a diagonal retreat needs to stay behind the visible cat.
    fn guide(
        &mut self,
        dt: f32,
        step: Vec2,
        yaw: f32,
        threshold: f32,
        cfg: &crate::settings::Settings,
    ) {
        let facing = vec2(yaw.sin(), yaw.cos() * GROUND_Y).normalize_or_zero();
        let length = step.length();
        if length > 0. {
            if !self.backing && self.trail.dot(step) < -0.5 * self.trail.length() * length {
                self.trail = Vec2::ZERO;
            }
            self.trail = self.trail * (-length / 6.).exp() + step;
            self.trail *= 7. / self.trail.length().max(7.);
        }
        let along = self.trail.normalize_or_zero().dot(facing);
        if along > 0.85 {
            self.aligned = true;
            self.committed = false;
        }
        // Enter through a narrower cone than the exit. An isolated axis
        // tick from an oblique stroke cannot flip the chosen bearing.
        self.backing =
            cfg.backstep && !self.committed && along < if self.backing { -0.25 } else { -0.60 };
        if !self.backing {
            self.reverse_speed = 0.;
            self.reverse_span = 0.;
            self.fast_time = 0.;
            return;
        }
        // A diagonal and an axial pull at the same screen speed must
        // have the same threshold. Only measure the new backward leg.
        let backward = step.dot(self.trail.normalize_or_zero());
        self.reverse_span = (self.reverse_span + backward).max(0.);
        follow(
            &mut self.reverse_speed,
            (backward / dt).clamp(0., 1800.),
            16.,
            dt,
        );
        if self.reverse_speed > threshold {
            self.fast_time += dt;
        } else {
            self.fast_time = 0.;
        }
        if backward > 0. && self.fast_time >= 0.05 && self.reverse_span > cfg.drag_resume_px {
            self.committed = true;
            self.backing = false;
        }
    }
}

impl Push {
    pub(super) fn advance(
        &mut self,
        dt: f32,
        step: Vec2,
        active: bool,
        mix: f32,
        rebound: f32,
        turning: bool,
    ) {
        let v = if active {
            self.held = curve(0., 0.52, mix);
            self.grip = self.held;
            (step.length() / dt).min(2200.)
        } else if rebound > 0. && self.held > 0. {
            // Keep the same bearing as the rear feet replant. Ease out
            // from the actual amount reached even on a very short drag.
            self.grip = self.held * curve(0., 0.97, rebound);
            0.
        } else {
            *self = Self::default();
            return;
        };
        follow(&mut self.speed, v, 24., dt);
        follow(
            &mut self.pivot,
            if active && turning { 1. } else { 0. },
            24.,
            dt,
        );
        if v > 0. {
            // Allow one missing sample on sparse, one-pixel strokes.
            // Pausing while genuinely stationary still ends the stretch.
            self.grace = if self.silence <= 0.23 {
                (self.silence - 0.05).clamp(0., 0.15).max(self.grace * 0.82)
            } else {
                0.
            };
            self.silence = 0.;
            self.effort = curve(12., 96., self.speed);
        } else {
            self.silence += dt;
        }
        self.still = (self.silence - self.grace).max(0.);
        // Integrate cadence between sparse ticks. During a slow pivot
        // the hips take short steps even while the wrist stays planted.
        let stride = 68. - 22. * curve(95., 235., self.speed);
        let cadence = if self.steering.backing {
            (self.speed / 58.).min(2.25)
        } else {
            (self.speed / stride).min(4.9)
        };
        let cadence = cadence + (1.38 - cadence) * self.pivot;
        if active && self.still < 0.075 {
            let direction = if self.steering.backing { -1. } else { 1. };
            self.phase = (self.phase + direction * TAU * dt * cadence).rem_euclid(TAU);
            self.leading = usize::from(self.phase.cos() < 0.);
        }
        let tension = curve(145., 780., self.speed);
        let rate = if tension > self.tension { 22. } else { 15. };
        follow(&mut self.tension, tension, rate, dt);
    }

    fn extension(&self) -> f32 {
        // Use up the last bit of forward travel once. The rest of the
        // impact is absorbed by the spine and the hind legs.
        self.tension * curve(0.125, 0.04, self.still)
    }

    fn brake(&self) -> f32 {
        self.effort * envelope(self.still, 0.025, 0.105, 0.11, 0.215)
    }

    fn rebound(&self) -> f32 {
        self.effort * envelope(self.still, 0.105, 0.23, 0.242, 0.40)
    }

    fn distance(&self) -> f32 {
        43. + 12. * self.extension()
    }

    pub(super) fn paused(&self) -> bool {
        self.still >= 0.38 && self.grip > 0.99
    }

    pub(super) fn park(&mut self) {
        self.steering = GripTurn::default();
    }

    pub(super) fn braced(&self) -> bool {
        self.still >= 0.135 && self.grip > 0.99 && self.effort > 0.
    }

    pub(super) fn weight(&self) -> f32 {
        self.grip
    }

    pub(super) fn pose(&self, p: &mut Pose, target: Vec2, strength: f32, bounce: bool) {
        let tension = self.extension();
        let brake = if bounce { self.brake() } else { 0. };
        let back = if bounce { self.rebound() } else { 0. };
        // A slow stroke and a sprint carry the same raised hindquarters.
        // Allow sparse packets and direction changes before settling.
        let raised = curve(0.265, 0.12, self.still);
        let stride = curve(0., 52., self.speed).max(0.8 * self.pivot)
            * (1. - curve(0.02, 0.126, self.still));
        let mut q = *p;
        q.root_yaw = 0.;
        q.root_pitch = 0.;
        q.root_roll = 0.;
        q.chest_roll = 0.032 * self.phase.sin() * stride;
        q.pelvis_roll = -0.045 * self.phase.sin() * stride;
        q.squash = 1.;
        q.chest_load = 0.80 * brake - 0.39 * back;
        // Let the shoulders lead the arc. The hips and their supporting
        // feet follow together, with a slightly wider arc for the toes.
        let lag = (self.steering.angular_speed / 8.).clamp(-1., 1.) * stride;
        q.pelvis = vec3(
            4.5 * lag,
            27. + 10. * raised + 0.55 * stride * (2. * self.phase).sin(),
            -16.5 - 3. * raised - 5. * tension,
        );
        q.chest = vec3(
            0.,
            24. - 7. * raised + tension,
            15. - 4. * raised + 5. * tension,
        );
        q.head = vec3(
            0.,
            47. - 10. * raised + 3. * tension - 7. * brake + 2. * back,
            19. + raised + 3. * tension,
        );
        q.head_pitch = 0.18 + 0.10 * tension + 0.13 * brake - 0.10 * back;
        q.head_roll *= 0.4;
        q.tail_lift = 0.96 + 0.04 * raised - 0.24 * tension + 0.53 * brake - 0.20 * back;
        q.tail_curl_up = 0.50 + 1.16 * raised - 0.46 * tension;
        q.tail_side = 0.11 * self.phase.sin() * stride + p.tail_side * 0.30;
        for (i, k) in [1., -1.].into_iter().enumerate() {
            q.paws[i] = vec3(target.x + k * 5., 0., target.y);
            q.paw_curl[i] = -0.14;
            let phase = self.phase + i as f32 * PI;
            let z = (9.8 + 4.6 * tension) * phase.cos() * stride;
            let lift = phase.sin().max(0.) * stride;
            // The first foot steps back under the hip before the
            // second unloads. The forepaws stay on the pointer.
            let start = if i == self.leading { 0.145 } else { 0.268 };
            let t = ((self.still - start) / 0.108).clamp(0., 1.);
            let catch = (PI * t).sin().max(0.) * self.effort;
            let forward = curve(0.03, 0.115, self.still) * curve(1., 0., t) * self.effort;
            q.paws[i + 2] = vec3(
                k * (9. + 1.5 * forward) + 6.5 * lag,
                (9.5 + 3.8 * tension) * lift + 4.2 * catch,
                -17. - 20. * tension - z + 5. * forward,
            );
            q.paw_curl[i + 2] = 0.52 * lift + 0.75 * tension + 0.26 * catch;
        }
        *p = p.lerp(&q, strength);
    }
}

impl Motion {
    pub(super) fn steer_grip(&mut self, dt: f32, step: Vec2) {
        let threshold = self.backstep_speed(self.push.steering.aligned);
        let turn = &mut self.push.steering;
        turn.guide(dt, step, self.yaw, threshold, &self.settings);
        self.turn_side = 0.;
        if turn.backing || self.push.silence > 0.065 || turn.trail == Vec2::ZERO {
            self.aim = self.yaw;
            self.turn = 0.;
            turn.angular_speed = 0.;
            follow(&mut self.turn_lag, 0., 12., dt);
            return;
        }
        // Limit the visible sweep around the fixed forepaws. Interpolating
        // the desk yaw directly gives a burst of speed near a front view.
        let screen = self.yaw.sin().atan2(self.yaw.cos() * GROUND_Y);
        let target = turn.trail.x.atan2(turn.trail.y);
        let mut error = wrap(target - screen);
        if error.abs() > PI - 0.17 && turn.angular_speed * error < 0. {
            error += TAU * turn.angular_speed.signum();
        }
        let pace = curve(50., 400., self.push.speed);
        let limit = (4.8 + 2.7 * pace) * self.settings.turn_rate.sqrt();
        let accel = limit / 0.105;
        let stop = (2. * accel * error.abs()).sqrt();
        let wanted = error.signum() * limit.min(stop);
        turn.angular_speed += (wanted - turn.angular_speed).clamp(-accel * dt, accel * dt);
        let mut advance = turn.angular_speed * dt;
        if advance * error >= 0. && advance.abs() >= error.abs() {
            advance = error;
            turn.angular_speed = 0.;
        }
        let angle = screen + advance;
        let next = angle.sin().atan2(angle.cos() / GROUND_Y);
        self.turn = wrap(next - self.yaw) / dt;
        self.yaw = next;
        self.aim = turn.trail.x.atan2(turn.trail.y / GROUND_Y);
        if self.yaw.sin().abs() > 0.15 {
            self.side = self.yaw.sin().signum();
        }
        follow(&mut self.turn_lag, self.turn.clamp(-7., 7.), 12., dt);
    }

    pub(crate) fn pushing(&self) -> bool {
        self.dragging && !self.moving_press
    }

    pub(crate) fn drag_focus(&self) -> f32 {
        if !self.pushing() || !self.settings.hold {
            return 0.;
        }
        let delay = self.settings.hold_delay;
        curve(0.52 * delay, delay.max(0.01), self.press_time)
    }

    pub(crate) fn push_grip(&self) -> Option<(f32, f32)> {
        let amount = self.push.grip * self.settings.drag_reach;
        (self.tap >= 1. && self.fall == 0. && !self.roll.active && amount > 0.)
            .then_some((self.push.distance(), amount))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_backward_drag_keeps_the_grip_heading_in_all_eight_directions() {
        for hz in [30, 60, 120, 144] {
            for i in 0..8 {
                let mut m = Motion::new();
                m.start_desktop();
                m.set_scale(0.8);
                m.settings.turn_rate = 1.8;
                let dt = 1. / hz as f32;
                let angle = i as f32 * PI / 4.;
                let direction = vec2(angle.cos(), angle.sin());
                let key = [1, 2, 3, 4][i % 4];
                for _ in 0..hz {
                    let d = direction * (320. * dt);
                    m.advance(dt, d.x, d.y, 0, 0);
                }
                for _ in 0..hz * 3 / 4 {
                    m.advance(dt, 0., 0., key, 0);
                }
                let original = m.heading();
                let mut prev = Vec2::ZERO;
                let mut lifts = [0f32; 2];
                for tick in 1..=2 * hz {
                    // Quantized motion with a little transverse jitter.
                    let p = direction * (-tick as f32 * 53. * dt);
                    let next = vec2(
                        p.x.round(),
                        p.y.round() + if tick % 19 == 0 { 1. } else { 0. },
                    );
                    let d = next - prev;
                    prev = next;
                    let (pose, yaw, _) = m.advance(dt, d.x, d.y, key, 0);
                    assert!(
                        wrap(yaw - original).abs() < 0.05,
                        "{hz} Hz dir {i} at {tick}: {yaw} vs {original}"
                    );
                    if tick > hz / 2 {
                        assert!(m.push_grip().is_some() && pose.pelvis.y > 34.);
                        for j in 0..2 {
                            lifts[j] = lifts[j].max(pose.paws[j + 2].y);
                        }
                    }
                }
                assert!(lifts.iter().all(|v| *v > 3.));
                for _ in 0..hz / 2 {
                    m.advance(dt, 0., 0., key, 0);
                    assert!(wrap(m.heading() - original).abs() < 0.05);
                }
                let mut last = original;
                let screen = |y: f32| y.sin().atan2(y.cos() * GROUND_Y);
                for tick in 0..hz {
                    let d = direction * (-720. * dt);
                    m.advance(dt, d.x, d.y, key, 0);
                    let yaw = m.heading();
                    if (tick + 1) as f32 * dt < 0.05 {
                        assert!(wrap(yaw - original).abs() < 0.05);
                    }
                    assert!(wrap(screen(yaw) - screen(last)).abs() <= 10.2 * dt);
                    last = yaw;
                }
                assert!(wrap(screen(last) - screen(original)).abs() > PI - 0.08);
            }
        }
    }

    #[test]
    fn backstep_switch_and_sideways_input_release_the_previous_heading() {
        for enabled in [true, false] {
            let mut m = Motion::new();
            m.start_desktop();
            m.settings.backstep = enabled;
            for _ in 0..60 {
                m.advance(1. / 60., 5., 0., 0, 0);
            }
            for _ in 0..40 {
                m.advance(1. / 60., 0., 0., 1, 0);
            }
            for _ in 0..130 {
                m.advance(1. / 60., -1., 0., 1, 0);
            }
            assert_eq!(m.heading().sin() > 0.97, enabled);
            for _ in 0..80 {
                m.advance(1. / 60., 0., 1., 1, 0);
            }
            assert!(m.heading().cos() > 0.995);
        }
    }

    #[test]
    fn raised_hips_follow_slow_and_fast_dragging_through_a_pause_and_restart() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for button in [1, 2, 3, 4] {
                let mut m = Motion::new();
                m.start_desktop();
                for _ in 0..hz {
                    m.advance(dt, 0., 0., button, 0);
                }
                let mut last = 0.;
                let mut high = [0f32; 2];
                let mut low = [999f32; 2];
                for i in 0..hz * 3 {
                    let dx = if i < hz {
                        360. * dt
                    } else if i < 2 * hz {
                        -860. * dt
                    } else if (i % (hz / 10)) == 0 {
                        -1.
                    } else {
                        0.
                    };
                    let (p, _, _) = m.advance(dt, dx, 0., button, 0);
                    if i > hz / 4 {
                        assert!(
                            p.pelvis.y > 34.5 && p.pelvis.y - p.chest.y > 13.,
                            "{hz}, key {button}, {i}: {:?} {:?}",
                            p.pelvis,
                            p.chest
                        );
                        for j in 0..2 {
                            high[j] = high[j].max(p.paws[2 + j].y);
                            low[j] = low[j].min(p.paws[2 + j].y);
                        }
                    }
                    last = p.pelvis.y;
                }
                for j in 0..2 {
                    assert!(high[j] - low[j] > 6.);
                }
                for _ in 0..hz / 2 {
                    let (p, _, _) = m.advance(dt, 0., 0., button, 0);
                    assert!((last - p.pelvis.y).abs() < 130. * dt + 0.2);
                    last = p.pelvis.y;
                }
                assert!(last < 28.);
                for _ in 0..hz / 3 {
                    last = m.advance(dt, 0., 120. * dt, button, 0).0.pelvis.y;
                }
                assert!(last > 35.);
            }
        }
    }

    #[test]
    fn held_stops_step_back_with_the_hind_feet_only() {
        for hz in [30, 60, 144] {
            let dt = 1. / hz as f32;
            for button in [1, 2, 3, 4] {
                let mut m = Motion::new();
                m.desktop_overlay = true;
                for _ in 0..hz {
                    m.advance(dt, 950. * dt, 0., button, 0);
                }
                let mut rear = [0f32; 2];
                let mut lift = [0f32; 2];
                for i in 0..hz {
                    let (p, _, _) = m.advance(dt, 0., 0., button, 0);
                    let time = (i + 1) as f32 * dt;
                    if time < 0.15 {
                        continue;
                    }
                    assert!(p.paws[2].y.abs().min(p.paws[3].y.abs()) < 0.001);
                    if time >= 0.27 {
                        assert!((p.pelvis - vec3(0., 27., -16.5)).length() < 0.001);
                    }
                    for (j, foot) in p.paws[2..].iter().enumerate() {
                        rear[j] = rear[j].max(foot.z + 17.);
                        lift[j] = lift[j].max(foot.y);
                        if time > 0.55 {
                            assert!(
                                foot.y.abs() < 0.1 && (foot.z + 17.).abs() < 0.1,
                                "{button} {foot:?}"
                            );
                        }
                    }
                }
                assert!(rear.iter().all(|z| *z > 1.5), "{button} {hz} {rear:?}");
                assert!(lift.iter().all(|y| *y > 2.), "{button} {hz} {lift:?}");
            }
        }
    }
}
