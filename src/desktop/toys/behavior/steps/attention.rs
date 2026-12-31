// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

impl World {
    pub(super) fn watch(&mut self, tick: Tick, out: &mut Drive) {
        let Tick { mouse, cfg, r, .. } = tick;
        let age = self.age;
        let deliver = self.behavior.deliver;
        let b = &mut self.balls[self.which];

        if age >= self.mind.watch_seconds.max(0.18) {
            out.next = Some(
                if self.solo.game == Some(Game::Push)
                    && self.pending.is_none()
                    && tick.board.ink.enabled()
                    && b.lift < 0.5
                    && (b.pos - tick.ground).length() < tick.points * 1.2
                    && self.behavior.sees(b, tick.ground, self.yaw)
                    && tick.chalk_scoop(b.pos).is_some()
                {
                    // One recovery per push. On approach, recheck the actual
                    // rolling ball; the position at release is never a target.
                    self.solo.recovering_push = true;
                    Phase::Approach
                } else if deliver && cfg.toy_invite && (b.pos - mouse).length() < 3.5 * r + 10. {
                    Phase::Offer
                } else if self.solo.game.is_some() {
                    Phase::Next
                } else {
                    Phase::Finish
                },
            );
        }
    }
    pub(super) fn study(&mut self, _tick: Tick, out: &mut Drive) {
        let age = self.age;

        out.aim = Vec2::ZERO;
        if age >= self.mind.pause_seconds {
            out.next = Some(Phase::Next);
        }
    }
    pub(super) fn offer(&mut self, tick: Tick, out: &mut Drive) {
        let Tick {
            ground, mouse, cfg, ..
        } = tick;
        let age = self.age;
        let deliver = self.behavior.deliver;
        let brain = &mut self.behavior;

        // Look from the delivered toy up to the player before
        // calling. Each invitation emits at most one audio edge.
        out.weight = 1. - smooth(age / 0.3);
        // The call can lift the chin without spinning the torso.
        out.aim = if self.waiting.weight > 0.12 {
            Vec2::ZERO
        } else {
            mouse - ground
        };
        let call = age - 0.27;
        if !cfg.toy_invite || !deliver {
            out.next = Some(Phase::Finish);
        } else {
            if call >= 0. && !brain.called {
                brain.called = true;
                brain.invites += 1;
                brain.sound = cfg.toy_meow;
            }
            let span = cfg.say_seconds.min(cfg.toy_wait_s);
            if cfg.toy_bubble {
                out.bubble = smooth(call / 0.13) * smooth((span - call) / 0.26);
            }
            brain.call = smooth(call / 0.11) * smooth((0.65 - call) / 0.36);
            if call >= cfg.toy_wait_s {
                if brain.invites < self.mood.invitations.min(cfg.toy_tries) && self.mood.rest <= 0.
                {
                    brain.called = false;
                    out.next = Some(Phase::Offer);
                } else if self.mood.rest <= 0.
                    && cfg.toy_fallback
                    && cfg.toy_autoplay
                    && !cfg.follow_enabled
                {
                    // A solo round breaks the invitation cycle.
                    brain.deliver = false;
                    self.fetching = false;
                    out.next = Some(Phase::Next);
                } else {
                    out.next = Some(Phase::Finish);
                }
            }
        }
    }
    pub(super) fn finish(&mut self, _tick: Tick, out: &mut Drive) {
        let age = self.age;

        out.weight = 1. - smooth(age / 0.52);
        out.aim = Vec2::ZERO;
        if age > 0.58 {
            out.next = Some(Phase::Rest);
        }
    }
}
