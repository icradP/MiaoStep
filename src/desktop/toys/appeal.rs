// SPDX-License-Identifier: AGPL-3.0-only
//! A short reaction to a failed play decision. This has no locomotion,
//! does not own a toy, and never spends a delivery invitation.
use super::*;
use crate::desktop::fence::Enclosure;

#[derive(Default)]
pub(super) struct Appeal {
    target: Option<usize>,
    elapsed: f32,
    cooldown: f32,
    bubble: f32,
    pub(super) sleeping: bool,
    pub(super) sound: bool,
}

impl Appeal {
    pub(super) fn active(&self) -> bool {
        self.target.is_some()
    }

    pub(super) fn cancel(&mut self) {
        self.target = None;
        self.sound = false;
        self.bubble = 0.;
    }

    pub(super) fn call(&self) -> f32 {
        smooth(self.elapsed / 0.11) * smooth((0.65 - self.elapsed) / 0.36)
    }
}

impl World {
    pub(in crate::desktop) fn appeal_target(&self) -> Option<Vec2> {
        self.balls.get(self.appeal.target?).map(|b| b.circle().0)
    }

    pub(in crate::desktop) fn bubble(&self) -> Option<f32> {
        let k = self.action.map_or(self.appeal.bubble, |a| a.bubble);
        (k > 0.01).then_some(k)
    }

    fn can_ask(&self, cfg: &Settings) -> bool {
        cfg.toy_help
            && !cfg.follow_enabled
            && cfg.actions_enabled
            && (cfg.toy_meow || cfg.toy_bubble)
            && (cfg.toy_autoplay || cfg.toy_fetch)
            && !self.appeal.sleeping
            && !self.behavior.blocked
            && self.mood.rest <= 0.
            && self.grab.is_none()
            && behavior::Chase::available(cfg)
    }

    pub(super) fn ask_for_ball(
        &mut self,
        index: usize,
        ground: Vec2,
        yaw: f32,
        n: f32,
        board: Board,
        cfg: &Settings,
    ) {
        if self.appeal.active() || self.appeal.cooldown > 0. || !self.can_ask(cfg) {
            return;
        }
        let Some(b) = self.balls.get(index) else {
            return;
        };
        if !self.behavior.sees(b, ground, yaw) || board.reachable(ground, b, n) {
            return;
        }
        self.appeal.target = Some(index);
        // Let the gaze land and the feet settle before raising the head.
        self.appeal.elapsed = -0.75 - self.next() * 0.55;
    }

    pub(super) fn update_appeal(
        &mut self,
        cfg: &Settings,
        ground: Vec2,
        board: Board,
        fence: &Enclosure,
        n: f32,
        dt: f32,
    ) {
        self.appeal.cooldown = (self.appeal.cooldown - dt).max(0.);
        let Some(index) = self.appeal.target else {
            return;
        };
        if !self.can_ask(cfg)
            || self.pending.is_some()
            || fence.traveling()
            || !matches!(self.phase, Phase::Rest | Phase::Finish)
            || self.balls.get(index).is_none_or(|b| {
                (cfg.portal && fence.remote(b.pos) && board.ink.clear(ground, b.pos))
                    || board.reachable(ground, b, n)
            })
        {
            self.appeal.cancel();
            return;
        }
        if self.phase == Phase::Finish {
            return;
        }
        let before = self.appeal.elapsed;
        self.appeal.elapsed += dt;
        if before < 0. && self.appeal.elapsed >= 0. {
            self.appeal.sound = cfg.toy_meow;
            // A fresh failed attempt is required even after the cooldown.
            self.appeal.cooldown = 14. + 12. * self.next();
        }
        let a = &mut self.appeal;
        let duration = cfg.say_seconds.clamp(0.8, 2.);
        if a.elapsed >= duration {
            a.cancel();
        } else if cfg.toy_bubble {
            a.bubble = smooth(a.elapsed / 0.13) * smooth((duration - a.elapsed) / 0.26);
        } else {
            a.bubble = 0.;
        }
    }
}
