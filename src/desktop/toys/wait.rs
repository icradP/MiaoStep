// SPDX-License-Identifier: AGPL-3.0-only
//! Idle at the ball without advancing the sleep clock or moving the feet.
use super::{Pose, Settings, smooth};
use crate::{Scene, cat::Style, pose};

#[derive(Default)]
pub(super) struct Waiting {
    pub choice: u8,
    pub weight: f32,
    seconds: f32,
}

impl Waiting {
    pub fn observe(&mut self, cfg: &Settings, dt: f32) {
        self.seconds += dt;
        self.choice = if cfg.sit { 2 } else { 1 };
        self.weight = (self.weight + dt / 0.56).min(1.);
    }

    pub fn study(&mut self, age: f32, duration: f32) {
        self.seconds = age;
        self.weight = smooth(age / 0.56) * smooth((duration - age) / 0.36);
    }

    pub fn begin(&mut self, cfg: &Settings, seed: u64, invitations: u8) {
        let pick = if cfg.toy_wait_pose == 0 {
            let choices = [2, 3, 1];
            choices[(((seed >> 17) % 3) as usize + invitations as usize) % 3]
        } else {
            cfg.toy_wait_pose
        };
        self.choice = match pick {
            2 if cfg.sit => 2,
            3 if cfg.lie => 3,
            _ => 1,
        };
        self.seconds = 0.;
    }

    pub fn advance(&mut self, cfg: &Settings, waiting: bool, dt: f32) {
        if waiting {
            self.seconds += dt;
            let left = cfg.toy_wait_s + 0.27 - self.seconds;
            self.weight = smooth((self.seconds - 0.10) / 0.58) * smooth(left / 0.46);
        } else {
            // A player can take the toy before the next reminder.
            self.weight = (self.weight - dt * 3.8).max(0.);
        }
    }

    pub fn apply(&self, scene: &mut Scene, p: &mut Pose) {
        let k = self.weight;
        if k <= 0. {
            return;
        }
        let cfg = &scene.motion.settings;
        let t = self.seconds;
        let columbia = scene.cats[scene.index].style == Style::Columbia && cfg.columbia_sit;
        let mut pose = match self.choice {
            2 if cfg.sit && columbia => {
                scene.render.signature = k;
                crate::columbia::sit(1.35 + t, if cfg.breathing { scene.time as f32 } else { 0. })
            }
            2 if cfg.sit => pose::sit(1.),
            3 if cfg.lie => pose::loaf(1.),
            1 if cfg.sit => {
                let mut watch = pose::sit(1.);
                watch.head_roll = 0.12 * (1.9 * t).sin();
                watch.head_pitch -= 0.09;
                watch.chest.z += 1.8;
                watch
            }
            _ if cfg.lie => pose::loaf(1.),
            _ => *p,
        };
        pose.eye_open = p.eye_open;
        pose.ear_pitch = p.ear_pitch;
        if cfg.idle_fx {
            let curious = (t * 1.85).sin();
            pose.head_roll += 0.08 * curious * cfg.idle_sway;
            pose.head.y += 0.82 * (t * 2.4).sin() * cfg.idle_sway;
            if cfg.idle_tail {
                pose.tail_curl_side += 0.30 * (t * 2.05).sin() * cfg.tail_sway;
            }
        }
        *p = p.lerp(&pose, k);
    }
}
