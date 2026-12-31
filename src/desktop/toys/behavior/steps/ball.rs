// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

impl World {
    pub(super) fn withdraw(&mut self, tick: Tick, out: &mut Drive) {
        let Tick { dt, .. } = tick;
        let age = self.age;
        let b = &mut self.balls[self.which];

        out.paw = smooth(1. - age / 0.24);
        b.lift *= (-dt * 20.).exp();
        if age >= 0.25 {
            b.lift = 0.;
            out.next = Some(Phase::Notice);
        }
    }
    pub(super) fn reach(&mut self, _tick: Tick, out: &mut Drive) {
        let age = self.age;

        out.aim = self.dir;
        out.paw = smooth(age / 0.28);
        if age >= 0.3 {
            self.fly_time = 0.;
            out.next = Some(Phase::Carry);
        }
    }
    pub(super) fn roll(&mut self, tick: Tick, out: &mut Drive) {
        let Tick {
            dt,
            ground,
            points,
            board,
            cfg,
            ..
        } = tick;
        let age = self.age;
        let rally = self.solo.game == Some(Game::Push) && cfg.toy_push_loop;
        let travel_dt = dt * cfg.follow_speed;
        let b = &mut self.balls[self.which];

        let remaining = self.mood.push_time(cfg) - age;
        let endless = remaining.is_infinite() && self.pending.is_none();
        // Ease the paws off the moving ball instead of braking it to
        // rest. When interrupted, keep the last completed push intact.
        let effort = 0.62 + 0.38 * smooth(remaining / 0.4);
        out.paw = 1.;
        let interrupted = !rally || self.pending.is_some();
        if !interrupted {
            self.dir = self.solo.rally.step(b, self.yaw, travel_dt, points, effort);
            b.velocity *= cfg.follow_speed;
        }
        out.aim = self.dir;
        let facing = vec2(self.yaw.sin(), self.yaw.cos() * GROUND_Y).normalize_or_zero();
        out.at = advance(
            ground,
            tick.stand(board, b.pos, facing),
            travel_dt * points * 2.1,
        );
        let end = self.solo.rally.needs_leg() && self.solo.rally.release_at_end == Some(true);
        if interrupted || end || (!endless && remaining <= 0.) {
            self.release_point = b.pos;
            out.next = Some(Phase::Release);
        }
    }
    pub(super) fn carry(&mut self, tick: Tick, out: &mut Drive) {
        let Tick {
            dt,
            ground,
            points,
            board,
            cfg,
            r,
            ..
        } = tick;
        let age = self.age;
        let deliver = self.behavior.deliver;
        let travel_dt = dt * cfg.follow_speed;
        let b = &mut self.balls[self.which];

        out.paw = 1.;
        if deliver {
            // Steer toward the real destination. A smoothed target
            // crossing the ball on a reversal must not trigger release.
            self.destination = tick.handoff(b.pos);
        }
        let to_goal = board.push(b.pos, self.destination, r) - b.pos;
        let dist = (self.destination - b.pos).length();
        if to_goal.length() > 0.1 {
            let turn = wrap(to_goal.y.atan2(to_goal.x) - self.dir.y.atan2(self.dir.x));
            let angle = self.dir.y.atan2(self.dir.x) + turn.clamp(-dt * 5.5, dt * 5.5);
            self.dir = vec2(angle.cos(), angle.sin());
        }
        // Reach pressure ramps up, keeps contact around corners
        // and eases off within a paw length of the hand-off.
        let effort = smooth(age / 0.21);
        let settle = smooth(dist / (points * 0.35));
        let placing = self.solo.target().is_some() || deliver;
        let exit = if placing { 0.47 } else { 1.1 };
        let pace = (exit + (1.85 - exit) * settle) * points;
        let alignment = if deliver {
            smooth(self.dir.dot(to_goal.normalize_or_zero()) / 0.90)
        } else {
            1.
        };
        let step = (travel_dt * pace * effort * alignment).min(to_goal.length());
        self.fly_time += step / r;
        let old = b.pos;
        b.pos = board.limit(old + self.dir * step, r + 2.);
        if !placing {
            b.velocity = (b.pos - old).normalize_or_zero() * (pace * effort * cfg.follow_speed);
        }
        b.lift = effort
            * settle
            * r
            * (0.38
                * (self.fly_time * 0.78)
                    .min(std::f32::consts::PI)
                    .sin()
                    .max(0.));
        out.at = advance(
            ground,
            tick.stand(board, b.pos, self.dir),
            travel_dt * points * 2.4,
        );
        out.aim = self.dir;
        // A moving cursor may outrun a delivery. A corner slot is
        // stationary, even across a very wide screen. Never mark a
        // ball as packed before it actually reaches its own slot.
        if dist < 3. || (!placing && (b.pos - self.destination).length() < 3.) {
            b.lift = 0.;
            if self.solo.target().is_some() {
                b.pos = self.destination;
                self.solo.park(self.which);
                b.velocity = Vec2::ZERO;
            } else if deliver {
                // Keep a short controlled roll up to the tip.
                let coast = tick.coast_distance() * 2.65 / cfg.toy_inertia;
                b.velocity = self.dir * (r * 2.).clamp(36., 48.).min(coast + 2.5);
            }
            self.release_point = b.pos;
            out.next = Some(Phase::Release);
        }
    }
    pub(super) fn release(&mut self, tick: Tick, out: &mut Drive) {
        let age = self.age;

        if self.solo.game == Some(Game::Bat) {
            out.paw_mask = self.solo.paw;
        }
        out.paw = smooth(1. - age / 0.2);
        if self.solo.toss {
            self.solo.swipe = 0.78 * (PI * (age / 0.21).min(1.)).sin();
            self.release_point.y -= self.balls[self.which].radius * 0.55 * tick.dt / 0.21;
        }
        if age > 0.21 {
            out.next = Some(Phase::Watch);
        }
    }
}
