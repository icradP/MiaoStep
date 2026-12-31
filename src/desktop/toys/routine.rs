// SPDX-License-Identifier: AGPL-3.0-only
//! Decisions between bouts of movement and play. Rest gestures never own
//! a desktop coordinate. They blend onto the real seated pose, so the
//! regular grooming, doze, sleep and wake clocks keep advancing.
use super::*;
use crate::{desktop::Pet, pose};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Activity {
    Sit,
    Look,
    Loaf,
    Wash,
    Stretch,
    Explore,
    Find,
}

#[derive(Default)]
pub(in crate::desktop) struct Routine {
    active: Option<Activity>,
    previous: Option<Activity>,
    time: f32,
    duration: f32,
    delay: f32,
    side: f32,
    fade: f32,
    interrupted: bool,
    was_busy: bool,
    was_carried: bool,
}

impl Routine {
    pub(in crate::desktop) fn busy(&self) -> bool {
        self.active.is_some() && !self.interrupted
    }

    pub(in crate::desktop) fn animate(&self, p: &mut Pose, settings: &Settings) {
        let Some(action) = self.active else { return };
        let k = self.fade;
        if k <= 0. {
            return;
        }
        let t = self.time;
        match action {
            Activity::Loaf => {
                let mut q = pose::loaf(self.side);
                q.eye_open = p.eye_open;
                q.look = p.look;
                q.ear_pitch = p.ear_pitch;
                *p = p.lerp(&q, k);
            }
            Activity::Wash => pose::wash(p, t * 1.85 / settings.groom_s.max(0.1), self.side, k),
            Activity::Stretch => *p = p.lerp(&pose::stretch(), k),
            Activity::Look => {
                p.head_roll += self.side * 0.12 * k;
                p.head_pitch += 0.07 * k;
                p.ear_pitch[0] += 0.09 * k;
                if settings.idle_tail {
                    p.tail_curl_up += 0.17 * (4.5 * t).sin() * k;
                }
            }
            _ => {}
        }
    }

    fn update(&mut self, dt: f32, cancel: bool) -> bool {
        if self.active.is_none() {
            return false;
        }
        self.time += dt;
        self.interrupted |= cancel;
        if self.interrupted {
            self.fade = (self.fade - dt * 5.).max(0.);
        } else {
            let blend = (self.duration * 0.36).min(0.62);
            self.fade = smooth(self.time / blend) * smooth((self.duration - self.time) / blend);
        }
        if self.fade <= 0. && (self.interrupted || self.time >= self.duration) {
            self.active = None;
            return true;
        }
        false
    }
}

impl Pet {
    pub(in crate::desktop) fn sense_activity(&mut self, dt: f32) {
        if !self.parked {
            return;
        }
        let w = &mut self.toys;
        let effort = if self.pickup.active() || self.fence.traveling() {
            0.
        } else if self.roam.active() && !self.roam.paused() {
            0.62
        } else if w.lure.committed() {
            1.6
        } else {
            match w.phase {
                Phase::Flight | Phase::Spring => 2.,
                Phase::Approach | Phase::Track | Phase::Carry | Phase::Retreat => 1.,
                Phase::Swat | Phase::Toss | Phase::Search | Phase::Stalk | Phase::Hook => 0.45,
                _ => 0.,
            }
        };
        let motion = &self.scene.motion;
        w.mind.sense(
            dt,
            self.handoff.low(),
            motion.settings.screen_gaze && self.focus.motion_point().is_some(),
            effort,
        );
        w.idle_gesture = self.routine.busy();
    }

    pub(in crate::desktop) fn advance_activity(&mut self, i: Input, game_ended: bool) {
        let dt = i.dt.clamp(0.0001, 0.1);
        let was_roaming = self.roam.active();
        let motion = &self.scene.motion;
        let cfg = &motion.settings;
        if !self.parked || !cfg.pet_visible || !cfg.actions_enabled {
            self.routine = Routine::default();
            self.advance_roam(i, game_ended);
            return;
        }
        let occupied = self.toys.action.is_some()
            || self.toys.appeal.active()
            || self.pickup.active()
            || self.pickup.armed()
            || self.toys.held().is_some()
            || self.fence.traveling();
        let scripted = motion.parked_attention() < 0.1
            || !motion.ready_for_play()
            || self.scene.signature > 0.05;
        let routine = &mut self.routine;
        let just_released = routine.was_carried && !self.pickup.active();
        let just_awake = routine.was_busy && !scripted;
        routine.was_carried = self.pickup.active();
        routine.was_busy = scripted;
        let disabled = match routine.active {
            Some(Activity::Loaf) => !cfg.lie,
            Some(Activity::Wash) => !cfg.groom || !cfg.sit,
            Some(Activity::Stretch) => !cfg.stretch,
            Some(Activity::Look) => !cfg.gaze_enabled,
            _ => false,
        };
        let ended = routine.update(
            dt,
            occupied
                || scripted
                || disabled
                || !cfg.toy_random
                || !cfg.idle_fx
                || self.toys.pending.is_some(),
        );
        if !routine.busy() || occupied {
            self.advance_roam(i, game_ended);
        }
        let routine = &mut self.routine;
        let motion = &self.scene.motion;
        let cfg = &motion.settings;
        let arrived = was_roaming && !self.roam.active();
        let done = std::mem::take(&mut self.toys.mind.finished);
        if !cfg.toy_random
            || occupied
            || scripted
            || self.roam.active()
            || self.fence.traveling()
            || self.toys.pending.is_some()
        {
            routine.delay = 1.2;
            return;
        }
        // Take a breath after any committed landing; the reaction never
        // pulls the cat away from the player's release point.
        if just_released || just_awake {
            routine.delay = 1.25;
        }
        if ended {
            routine.delay = 0.75 + 1.5 * self.toys.next();
        }
        if routine.active.is_some() {
            return;
        }
        let boundary = done || arrived;
        if !boundary {
            routine.delay -= dt;
            if routine.delay > 0. || motion.rest_seconds() < 2.1 || self.handoff.active() {
                return;
            }
        }
        let sleeping_soon = cfg.sleep && cfg.sleep_after - motion.rest_seconds() < 2.8;
        let tired = self.toys.mind.fatigue();
        let quiet = self.toys.mood.rest > 0. || sleeping_soon;
        let watching = self.focus.motion_point().is_some() && cfg.screen_gaze && cfg.gaze_enabled;
        // A quiet room still offers choices. Leave room for scheduled
        // rests, and never wind back the clock to play an extra gesture.
        let rest = motion.rest_seconds();
        let settled = boundary || rest > cfg.sit_after && (!cfg.lie || rest + 1.2 < cfg.lie_after);
        let can_wash = boundary || rest > cfg.sit_after + cfg.groom_delay + cfg.groom_s;
        let can_stretch = boundary || rest > cfg.stretch_after + cfg.stretch_s;
        let explore = cfg.roam_enabled && (cfg.walk || cfg.run) && !quiet && boundary;
        let can_play = cfg.toys_enabled
            && cfg.toy_autoplay
            && !self.toys.balls.is_empty()
            && cfg.toy_interest > 0.
            && !quiet
            && arrived;
        let curious = if watching { 3. } else { 1. };
        let mut choices = [
            (Activity::Sit, 4. + tired * 3.),
            (
                Activity::Look,
                if cfg.idle_fx && cfg.gaze_enabled {
                    1.7 * curious
                } else {
                    0.
                },
            ),
            (
                Activity::Loaf,
                if cfg.idle_fx && cfg.lie && settled {
                    1.4 + 5. * tired
                } else {
                    0.
                },
            ),
            (
                Activity::Stretch,
                if cfg.stretch && cfg.idle_fx && can_stretch && settled && !sleeping_soon {
                    1.1 + tired
                } else {
                    0.
                },
            ),
            (
                Activity::Wash,
                if cfg.groom && cfg.idle_fx && cfg.sit && can_wash && settled && !sleeping_soon {
                    1.7 + tired
                } else {
                    0.
                },
            ),
            (
                Activity::Explore,
                if explore {
                    4.2 * (1. - tired) * curious
                } else {
                    0.
                },
            ),
            (
                Activity::Find,
                if can_play { 3.2 * (1. - tired) } else { 0. },
            ),
        ];
        for (c, w) in &mut choices {
            if Some(*c) == routine.previous {
                *w *= 0.28;
            }
        }
        let next = decision::choose(&choices, self.toys.next()).unwrap_or(Activity::Sit);
        routine.previous = Some(next);
        routine.delay = 2.6 + 2.8 * self.toys.next();
        if boundary {
            // A follow-up walk is now one option, not an unconditional
            // departure immediately after every toy contact.
            self.roam
                .after_decision(next == Activity::Explore, cfg, self.toys.next());
        }
        match next {
            Activity::Explore => self.toys.delay = self.toys.delay.max(self.toys.age + 1.1),
            Activity::Sit if boundary => {
                self.toys.delay = self.toys.delay.max(self.toys.age + 1.45 + tired * 1.8)
            }
            Activity::Sit => {}
            Activity::Find => {
                // Never bypass the configured interval or interest roll.
                self.toys.delay = self.toys.delay.min(self.toys.age + 0.5);
            }
            _ => {
                routine.time = 0.;
                routine.side = if self.toys.next() < 0.5 { -1. } else { 1. };
                routine.interrupted = false;
                routine.active = Some(next);
                routine.duration = match next {
                    Activity::Wash => cfg.groom_s,
                    Activity::Stretch => cfg.stretch_s,
                    Activity::Loaf => 2.45 + 1.9 * self.toys.next(),
                    _ => 1.20 + 0.65 * self.toys.next(),
                };
            }
        }
    }
}
