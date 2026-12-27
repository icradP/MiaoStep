// SPDX-License-Identifier: AGPL-3.0-only
//! A drag is supported by the forepaws. The hind feet alternate underneath
//! the hips and take two short corrective steps when the pointer stops.
use super::{Motion, PI, Pose, TAU, Vec2, curve, envelope, follow, vec3};

#[derive(Default)]
pub(super) struct Push {
    phase: f32,
    speed: f32,
    tension: f32,
    still: f32,
    effort: f32,
    leading: usize,
    held: f32,
    grip: f32,
    pivot: f32,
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
        if v > 1. {
            self.still = 0.;
            self.effort = curve(12., 96., self.speed);
        } else {
            self.still += dt;
        }
        // Integrate cadence between sparse ticks. During a slow pivot
        // the hips take short steps even while the wrist stays planted.
        let stride = 68. - 22. * curve(95., 235., self.speed);
        let cadence = (self.speed / stride).min(4.9);
        let cadence = cadence + (1.38 - cadence) * self.pivot;
        if active && self.still < 0.075 {
            self.phase = (self.phase + TAU * dt * cadence).rem_euclid(TAU);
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

    #[cfg(any(test, all(target_os = "macos", feature = "macos-app")))]
    fn distance(&self) -> f32 {
        43. + 12. * self.extension()
    }

    pub(super) fn braced(&self) -> bool {
        self.still >= 0.135 && self.grip > 0.99 && self.effort > 0.
    }

    pub(super) fn weight(&self) -> f32 {
        self.grip
    }

    pub(super) fn pose(&self, p: &mut Pose, target: Vec2, strength: f32) {
        let tension = self.extension();
        let brake = self.brake();
        let back = self.rebound();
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
        q.pelvis = vec3(
            0.,
            27. - 2.5 * tension + 0.9 * stride * (2. * self.phase).sin(),
            -16.5 - 8. * tension,
        );
        q.chest = vec3(0., 24. - 5.5 * tension, 15. + 4.5 * tension);
        q.head = vec3(
            0.,
            47. - 7. * tension - 7. * brake + 2. * back,
            19. + 3. * tension,
        );
        q.head_pitch = 0.18 + 0.10 * tension + 0.13 * brake - 0.10 * back;
        q.head_roll *= 0.4;
        q.tail_lift = 0.96 - 0.53 * tension + 0.53 * brake - 0.20 * back;
        q.tail_curl_up = 0.50 - 0.94 * tension;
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
                k * (9. + 1.5 * forward),
                (9.5 + 3.8 * tension) * lift + 4.2 * catch,
                -17. - 20. * tension - z + 5. * forward,
            );
            q.paw_curl[i + 2] = 0.52 * lift + 0.75 * tension + 0.26 * catch;
        }
        *p = p.lerp(&q, strength);
    }
}

impl Motion {
    #[cfg(any(test, all(target_os = "macos", feature = "macos-app")))]
    pub(crate) fn drag_focus(&self) -> f32 {
        if !self.dragging || !self.settings.hold {
            return 0.;
        }
        let delay = self.settings.hold_delay;
        curve(0.52 * delay, delay.max(0.01), self.press_time)
    }

    #[cfg(any(test, all(target_os = "macos", feature = "macos-app")))]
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
                    assert!((p.pelvis - vec3(0., 27., -16.5)).length() < 0.001);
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
