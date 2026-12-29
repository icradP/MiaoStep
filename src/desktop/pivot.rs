// SPDX-License-Identifier: AGPL-3.0-only
//! An about-face transfers weight to a hind foot. The two shoulders
//! reach the new line of travel before the trailing foot changes sides.
use crate::{
    motion::{GROUND_Y, Motion, wrap},
    pose::{Pose, Vec2, Vec3, vec2, vec3},
    raster::smooth,
};
use std::f32::consts::PI;

fn projected(yaw: f32, paw: Vec3, scale: f32, pitch: f32) -> Vec2 {
    let (s, c) = yaw.sin_cos();
    vec2(
        paw.x * c + paw.z * s,
        (paw.z * c - paw.x * s) * pitch - paw.y * (1. - pitch * pitch).sqrt(),
    ) * scale
}

#[derive(Clone, Copy)]
struct Plant {
    point: Vec2,
    heading: f32,
    index: usize,
    toe: Vec3,
}
#[derive(Clone, Copy)]
struct Transfer {
    plant: Plant,
    goal: f32,
    arc: f32,
    time: f32,
    duration: f32,
    axis: Vec2,
    travel: f32,
    progress: f32,
}

#[derive(Default)]
pub(super) struct Pivot {
    last: Option<Plant>,
    approach: Vec2,
    retreat: Vec2,
    still: f32,
    motion: Option<Transfer>,
}

impl Pivot {
    pub fn record(&mut self, ground: Vec2, pose: &Pose, yaw: f32, scale: f32, pitch: f32) {
        let i = if pose.paws[2].y <= pose.paws[3].y {
            2
        } else {
            3
        };
        let mut toe = pose.paws[i];
        // Carry the actual supporting side, but do not pin a hind leg
        // extended into mid-air by the previous gallop.
        toe.z = toe.z.clamp(-26., -10.);
        toe.y = 0.;
        self.last = Some(Plant {
            point: ground + projected(yaw, toe, scale, pitch),
            heading: yaw,
            index: i,
            toe,
        });
    }

    pub fn advance(
        &mut self,
        motion: &mut Motion,
        delta: Vec2,
        dt: f32,
        scale: f32,
        allow: bool,
    ) -> Option<Step> {
        if !allow {
            *self = Self::default();
            return None;
        }
        if delta == Vec2::ZERO {
            self.still += dt;
            if self.still > 0.42 && self.motion.is_none() {
                self.approach = Vec2::ZERO;
                self.retreat = Vec2::ZERO;
            }
        } else {
            self.still = 0.;
            let prior = self.approach.normalize_or_zero();
            let axis = delta.normalize_or_zero();
            let away = prior.dot(axis);
            if away < -0.77 && self.approach.length() > 5. * scale {
                self.retreat += delta;
                let pace = delta.length() / dt;
                // Keep gentle backwards nudges as backwards steps. A
                // sustained reversal qualifies by distance in every bearing.
                let threshold = if motion.settings.backstep && pace < 90. {
                    (motion.settings.reverse_px * 1.8).max(32. * scale)
                } else {
                    (4. * scale).max(2.)
                };
                if self.retreat.length() >= threshold {
                    let dir = self.retreat.normalize_or_zero();
                    if let Some(plant) = self.last {
                        let from = plant.heading;
                        let goal = dir.x.atan2(dir.y / GROUND_Y);
                        let mut arc = wrap(goal - from);
                        // Exactly opposite bearings have two equal routes.
                        // Pass through the near side for a lateral handoff.
                        if arc.abs() > PI - 0.21
                            && (from - goal).abs() <= PI + 0.21
                            && prior.x.abs() > 0.65
                        {
                            arc = goal - from;
                        }
                        if arc.abs() > 1.05 {
                            let duration = (95. * scale / pace.max(1.)).clamp(0.16, 0.36)
                                / motion.settings.turn_rate.sqrt().clamp(0.85, 1.35);
                            self.motion = Some(Transfer {
                                plant,
                                goal,
                                arc,
                                time: 0.,
                                duration,
                                axis: dir,
                                travel: 0.,
                                progress: 0.,
                            });
                        }
                    }
                    self.approach = self.retreat;
                    self.retreat = Vec2::ZERO;
                }
            } else {
                self.retreat = Vec2::ZERO;
                self.approach = self.approach * (-delta.length() / 12.).exp() + delta;
            }
            self.approach *= 16. / self.approach.length().max(16.);
        }
        let turn = self.motion.as_mut()?;
        turn.time += dt;
        // The pointer has to pass the haunches before the chest can
        // face the opposite way. The time bounds let a stopped gesture
        // settle without forcing a fast flick through a single frame.
        turn.travel += delta.dot(turn.axis);
        let span = if motion.pushing() { 138. } else { 98. } * scale;
        let clock = turn.time / turn.duration;
        let desired = (turn.travel / span).clamp(clock - 0.46, clock).min(1.);
        let t = desired.clamp(turn.progress, turn.progress + dt / 0.145);
        turn.progress = t;
        let yaw = wrap(turn.plant.heading + turn.arc * smooth(t));
        motion.step_around_heel(yaw, turn.goal);
        let step = Step {
            turn: *turn,
            t,
            yaw,
            scale,
        };
        if t >= 1. {
            self.motion = None;
        }
        Some(step)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Step {
    turn: Transfer,
    t: f32,
    pub yaw: f32,
    scale: f32,
}
impl Step {
    pub fn weight(self) -> f32 {
        smooth(self.t / 0.19) * smooth((1. - self.t) / 0.27)
    }

    // Retreat a fraction of a paw length along the incoming line before
    // crossing the shoulders. The second rear foot takes over the load.
    fn retreat(self) -> Vec2 {
        let t = smooth((self.t - 0.05) / 0.38);
        self.turn.axis * (5.6 * self.scale * t)
    }

    pub fn place(self, goal: Vec2, tip: Vec2, foot: Vec2, pitch: f32, held: bool) -> Vec2 {
        let pivot = self.turn.plant;
        let heel = projected(self.yaw, pivot.toe, self.scale, pitch);
        let origin = pivot.point + self.retreat() - tip - heel - foot;
        let correction = origin - goal;
        // During a grip the regular contact solution changes sides at
        // mid-turn. Let the heel own that interval in full. Bound the
        // actual arm reach below, independently of the contact solution.
        let bound = (if held { 148. } else { 60. }) * self.scale;
        let amount = smooth((1. - self.t) / 0.43);
        let at = goal + correction * (amount * bound / correction.length().max(bound));
        if !held {
            return at;
        }
        let mut reach = at + foot;
        reach.y = reach.y.min(self.scale * 23.);
        let limit = 61. * self.scale;
        reach * (limit / reach.length().max(limit)) - foot
    }

    pub fn pose(self, p: &mut Pose, held: bool) {
        let w = self.weight();
        let sign = self.turn.arc.signum();
        let plant = self.turn.plant;
        let transfer = smooth((1. - self.t) / 0.42);
        let lift = (((self.t - 0.05) / 0.38).clamp(0., 1.) * PI).sin().max(0.);
        let toe = plant.toe + Vec3::Y * (2.8 * lift);
        p.paws[plant.index] = p.paws[plant.index].lerp(toe, transfer);
        let other = 5 - plant.index;
        let set_down = (((self.t - 0.43) / 0.42).clamp(0., 1.) * PI).sin().max(0.);
        p.paws[other] = p.paws[other].lerp(vec3(-plant.toe.x, 4.2 * set_down, -16.), w);
        p.root_yaw *= 1. - w;
        p.pelvis.x -= sign * w * 3.;
        p.chest.x += sign * w * 5.6;
        p.chest_roll -= sign * w * 0.10;
        p.head.x += sign * w * 7.;
        p.head.y += w * if held { 7. } else { 2. };
        p.chest.y += w * 2.;
        p.tail_side -= sign * w * 0.60;
        p.tail_curl_side -= sign * w * 0.36;
        if !held {
            for i in 0..2 {
                let lift = self.lift(i);
                let side = if i == 0 { 1. } else { -1. };
                let step = vec3(side * 9. + sign * lift * 8., lift * 9., 15. + lift * 8.);
                p.paws[i] = p.paws[i].lerp(step, w);
                p.paw_curl[i] += 0.42 * lift;
            }
        }
    }

    fn lift(self, i: usize) -> f32 {
        let first = usize::from(self.turn.arc > 0.);
        let start = if first == i { 0.04 } else { 0.47 };
        (((self.t - start) / 0.43).clamp(0., 1.) * PI).sin().max(0.)
    }

    pub fn reach(self, hit: &mut crate::model::Strike) {
        let a = self.lift(0);
        let b = self.lift(1);
        // Alternate the load without moving the midpoint of a text
        // selection or allowing both paws to let go of a held object.
        let span = hit.pad_offset.length();
        let change = vec2(-self.turn.arc.signum() * 1.6, -2.9) * (self.scale * (a - b));
        hit.pad_offset = (hit.pad_offset + change).normalize_or_zero() * span;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Input, Pet};
    #[test]
    fn all_eight_reversals_load_one_heel_then_move_the_front_pair() {
        for i in 1..=8 {
            let axis = crate::settings::direction(i).unwrap();
            let mut pivot = Pivot::default();
            let mut m = Motion::new();
            m.start_desktop();
            let yaw = axis.x.atan2(axis.y / GROUND_Y);
            let pose = crate::pose::stand();
            pivot.record(vec2(0., 0.), &pose, yaw, 1., GROUND_Y);
            let anchor = pivot.last.unwrap().point;
            for _ in 0..12 {
                pivot.advance(&mut m, axis * 5., 1. / 60., 1., true);
            }
            let mut swings = [0f32; 2];
            let mut seen = 0;
            for _ in 0..40 {
                let Some(step) = pivot.advance(&mut m, -axis * 5., 1. / 60., 1., true) else {
                    continue;
                };
                seen += 1;
                let mut p = pose;
                step.pose(&mut p, false);
                let org = step.place(Vec2::ZERO, Vec2::ZERO, Vec2::ZERO, GROUND_Y, false);
                let support =
                    org + projected(step.yaw, p.paws[step.turn.plant.index], 1., GROUND_Y);
                if step.t < 0.5 {
                    let floor = support
                        + vec2(
                            0.,
                            p.paws[step.turn.plant.index].y * (1. - GROUND_Y * GROUND_Y).sqrt(),
                        );
                    let delta = floor - anchor;
                    assert!((delta - step.retreat()).length() < 0.02);
                    assert!(delta.length() < 5.61);
                    if step.t > 0.4 {
                        assert!(delta.dot(axis) < -4.8);
                    }
                }
                for k in 0..2 {
                    swings[k] = swings[k].max(p.paws[k].y);
                }
                assert!(p.paws[0].y.min(p.paws[1].y) < 0.01);
            }
            assert!(
                seen >= 7 && swings.iter().all(|v| *v > 3.),
                "direction={i} swings={swings:?}"
            );
            let exit = vec2(m.heading().sin(), m.heading().cos() * GROUND_Y).normalize_or_zero();
            assert!(exit.dot(axis) < -0.99);
        }
    }

    #[test]
    fn a_drag_selection_and_free_walk_use_the_same_reversal() {
        for (role, buttons) in [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2), (0, 4)] {
            let mut pet = Pet::new();
            let mut transfers = 0;
            let mut facing = 0;
            for tick in -45..105 {
                let x = 500.
                    + if tick < 0 {
                        0.
                    } else if tick < 55 {
                        tick as f32 * 5.
                    } else {
                        (110 - tick) as f32 * 5.
                    };
                let f = pet.sample(Input {
                    x,
                    y: 380.,
                    left: x,
                    right: 1380. - x,
                    top: 380.,
                    bottom: 380.,
                    buttons,
                    role,
                    dt: 1. / 60.,
                    paint: 1,
                    points: 112.,
                    scale: 1.,
                    ..Input::default()
                });
                let gaze = &pet.scene.render.gaze;
                if gaze.pivot > 0.85 {
                    transfers += 1;
                    let dx = -f.x - pet.scene.render.head_pos.0;
                    if dx.abs() > 4. && gaze.forward.x * dx > 0. {
                        facing += 1;
                    }
                }
            }
            assert!(
                transfers > 3 && facing > 1,
                "{role} {buttons} {transfers} {facing}"
            );
            assert!(pet.scene.motion.heading().sin() < -0.92);
        }
    }

    #[test]
    fn small_backsteps_and_nearby_bearings_do_not_start_a_turn() {
        let mut tracker = Pivot::default();
        let mut m = Motion::new();
        m.start_desktop();
        tracker.record(Vec2::ZERO, &crate::pose::stand(), PI / 2., 1., GROUND_Y);
        for d in [vec2(25., 0.), vec2(-1., 0.), vec2(0.5, 0.), vec2(1., 1.)] {
            assert!(tracker.advance(&mut m, d, 1. / 60., 1., true).is_none());
        }
        assert!(
            tracker
                .advance(&mut m, vec2(-45., 0.), 1. / 60., 1., false)
                .is_none()
        );
    }
}
