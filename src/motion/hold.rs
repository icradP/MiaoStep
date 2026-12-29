// SPDX-License-Identifier: AGPL-3.0-only
//! Swing the hindquarters clear of a stationary pointer. The two front
//! pads remain the pivot, including when a held drag pauses.
use super::{Motion, PI, Pose, Vec2, curve, follow, recovery::bearing, vec2, wrap};

#[derive(Default)]
pub(super) struct Hold {
    // None at a high reach, zero if either side has enough room.
    flank: Option<f32>,
    steps: Option<Steps>,
    reach: f32,
}

struct Steps {
    start: f32,
    turn: f32,
    count: f32,
    time: f32,
    drag: bool,
}

impl Motion {
    pub(crate) fn hold_room(&mut self, left: f32, right: f32, top: f32, size: f32) {
        self.hold.flank = if top < 0.34 * size {
            None
        } else if left.min(right) < size * 0.57 {
            // Positive yaw points right, placing the rump on the left.
            Some(if left > right { 1. } else { -1. })
        } else {
            Some(0.)
        };
    }

    pub(crate) fn holding_aside(&self) -> bool {
        self.hold.steps.is_some()
    }

    pub(super) fn steer_hold(&mut self, dt: f32) -> bool {
        let drag = self.pushing();
        let ready = if drag {
            self.push.paused()
                && self.press_time >= self.settings.hold_delay
                && self.settings.drag_reach > 0.
        } else {
            self.held_anchor && self.hold_stretch >= 0.035
        };
        let enabled = self.desktop_overlay
            && ready
            && self.settings.hold
            && self.buttons != 0
            && !self.moving_press
            && self.fall == 0.
            && !self.roll.active
            && !self.pouncing
            && self.purr <= 0.;
        let Some(flank) = self.hold.flank.filter(|_| enabled) else {
            self.hold.steps = None;
            follow(&mut self.hold.reach, 0., 13., dt);
            return false;
        };
        if self.hold.steps.is_none() {
            let facing = self.yaw.sin();
            let sign = if flank != 0. {
                flank
            } else if facing.abs() > 0.03 {
                facing.signum()
            } else {
                self.side
            };
            // A side-on drag already leaves the pointer clear. Don't
            // disturb its established heading, especially in reverse.
            if drag && facing * sign > 0.87 {
                self.hold.reach = 0.;
                return false;
            }
            let target = if self.settings.yarn() && self.settings.yarn_collision && !drag {
                // A slight rear three-quarter view keeps the near elbow
                // visible as the pads come to rest on the top of the yarn.
                1.78
            } else if self.yaw.cos() < 0. {
                1.51
            } else {
                1.31
            };
            let turn = wrap(sign * target - self.yaw);
            self.hold.steps = Some(Steps {
                start: self.yaw,
                turn,
                count: (turn.abs() / 0.33).ceil().max(2.),
                time: 0.,
                drag,
            });
            if drag {
                self.push.park();
            }
        }
        let steps = self.hold.steps.as_mut().unwrap();
        let duration = 0.165 * steps.count / self.settings.turn_rate.sqrt().clamp(0.85, 1.15);
        steps.time = (steps.time + dt / duration).min(1.);
        let progress = steps.progress();
        let next = wrap(steps.start + steps.turn * progress);
        self.turn = wrap(next - self.yaw) / dt;
        self.yaw = next;
        self.aim = next;
        self.turn_side = 0.;
        if !drag {
            self.strike_aim = Some(next);
            self.hold.reach = progress;
        }
        if next.sin().abs() > 0.15 {
            self.side = next.sin().signum();
        }
        follow(&mut self.turn_lag, self.turn, 12., dt);
        true
    }
}

impl Hold {
    pub(super) fn clearance(&self, zoom: f32) -> f32 {
        (52. * zoom - 36.) * self.reach
    }

    pub(super) fn feet(&self, p: &mut Pose, yaw: f32, columbia: bool, zoom: f32, center: Vec2) {
        let Some(steps) = &self.steps else { return };
        if steps.time >= 1. {
            return;
        }
        let phase = steps.progress() * steps.count;
        let index = phase.floor();
        let first = usize::from(steps.turn > 0.);
        let t = (phase - index).clamp(0., 1.);
        // Each paw keeps its last ground contact until the other one
        // lands. Compute its local offset around the planted front pads.
        let contact = |step: f32| {
            if step < 0. {
                0.
            } else if step >= steps.count - 2. {
                steps.count
            } else {
                step + 1.5
            }
        };
        let center = if steps.drag { vec2(0., 43.) } else { center };
        for i in 0..2 {
            let (place, lift) = if i == (index as usize + first) % 2 {
                let start = contact(index - 2.);
                let end = contact(index);
                (
                    start + (end - start) * curve(0., 1., t),
                    (PI * t).sin().max(0.),
                )
            } else {
                (contact(index - 1.), 0.)
            };
            let angle = steps.start + steps.turn * place / steps.count;
            let (sn, cs) = (bearing(angle, columbia) - bearing(yaw, columbia)).sin_cos();
            let paw = &mut p.paws[2 + i];
            let distance = if steps.drag {
                43.
            } else {
                36. / zoom + (52. - 36. / zoom) * place / steps.count
            };
            let r = vec2(paw.x, paw.z - distance);
            let target = center + vec2(cs * r.x + sn * r.y, cs * r.y - sn * r.x);
            paw.x = target.x;
            paw.z = target.y + 3. * lift;
            paw.y = 7. * lift;
            p.paw_curl[2 + i] = 0.38 * lift;
            let lean = if i == 0 { -1. } else { 1. };
            p.pelvis.x += lean * 1.8 * lift;
            p.pelvis_roll += lean * 0.055 * lift;
        }
    }
}
impl Steps {
    fn progress(&self) -> f32 {
        // Ease into the first and out of the final step only.
        let t = self.time;
        let ramp = 0.6 / self.count;
        let edge = t.min(1. - t);
        let distance = if edge < ramp {
            edge * edge / (2. * ramp)
        } else {
            edge - 0.5 * ramp
        };
        let progress = distance / (1. - ramp);
        if t < 0.5 { progress } else { 1. - progress }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holding_moves_the_rear_pair_in_turn_then_stays_put_until_release() {
        for hz in [30, 60, 144] {
            for key in [1, 2, 3, 4] {
                let dt = 1. / hz as f32;
                let mut m = Motion::new();
                m.start_desktop();
                m.hold_room(700., 900., 500., 152.);
                for _ in 0..hz {
                    m.advance(dt, 0., -180. * dt, 0, 0);
                }
                let mut lifts = [0f32; 2];
                let mut last = m.heading();
                for i in 0..2 * hz {
                    let (p, angle, _) = m.advance(dt, 0., 0., key, 0);
                    if m.press_time < m.settings.hold_delay {
                        assert!(!m.holding_aside());
                    }
                    if m.holding_aside() {
                        assert!(wrap(angle - last).abs() < 3.5 * dt);
                        for j in 0..2 {
                            lifts[j] = lifts[j].max(p.paws[j + 2].y);
                        }
                        assert!(p.paws[2].y.min(p.paws[3].y) < 0.1);
                    }
                    if i > hz * 3 / 2 {
                        assert!(angle.sin().abs() > 0.94);
                        assert!(wrap(angle - last).abs() < 0.0001);
                        assert!(p.paws[2].y.max(p.paws[3].y) < 0.01);
                    }
                    last = angle;
                }
                assert!(lifts.into_iter().all(|height| height > 5.));
                m.advance(dt, 0., 0., 0, 0);
                assert!(!m.holding_aside());
            }
        }
    }

    #[test]
    fn drag_pause_yields_to_the_next_pointer_sample_and_never_replays_a_tap() {
        for key in [1, 2, 3, 4] {
            let mut m = Motion::new();
            m.start_desktop();
            m.hold_room(700., 900., 500., 112.);
            let dt = 1. / 60.;
            for _ in 0..65 {
                m.advance(dt, 0., 0., key, 0);
            }
            for _ in 0..65 {
                m.advance(dt, 0., -5., key, 0);
            }
            assert!(!m.holding_aside());
            for _ in 0..95 {
                m.advance(dt, 0., 0., key, 0);
            }
            assert!(m.holding_aside() && m.heading().sin().abs() > 0.95);
            let yaw = m.heading();
            m.advance(dt, -1., 0., key, 0);
            assert!(!m.holding_aside() && m.push_grip().is_some());
            assert!(wrap(m.heading() - yaw).abs() < 0.04);
            assert!(m.strike().is_none());
        }
    }
}
