// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

impl World {
    pub(super) fn retreat(&mut self, _tick: Tick, out: &mut Drive) {
        let age = self.age;

        // Back away without turning away from the ball.
        let hunt = &mut self.solo;
        let t = (age / hunt.duration).min(1.);
        out.at = hunt.start.lerp(hunt.retreat, smooth(t));
        hunt.crouch = 0.72 * smooth(t);
        if t >= 1. {
            hunt.duration = 0.36 + 0.43 * hunt.flick;
            out.next = Some(Phase::Stalk);
        }
    }
    pub(super) fn stalk(&mut self, tick: Tick, out: &mut Drive) {
        let Tick {
            ground, points, r, ..
        } = tick;
        let age = self.age;
        if self.age >= self.solo.duration {
            self.solo.deflection = self.next();
            self.solo.power = self.next();
        }
        let b = &self.balls[self.which];

        let hunt = &mut self.solo;
        // A free ball can get knocked away during the wind-up. Reacquire
        // it on foot rather than stretching a short pounce across the desk.
        if (b.pos - hunt.start).length() > points * 1.4 + r {
            out.next = Some(Phase::Notice);
            return;
        }
        let t = (age / hunt.duration).min(1.);
        hunt.crouch = 0.72 + 0.28 * smooth(t / 0.35);
        hunt.wiggle = (TAU * (1.7 + hunt.tension) * t).sin() * (PI * t).sin();
        if t >= 1. {
            hunt.plan(tick, b, self.rig);
            if !tick.board.ink.clear(ground, hunt.landing)
                || !tick.board.ink.clear(ground, floor(b.pos, r))
            {
                out.next = Some(Phase::Finish);
                return;
            }
            if (hunt.landing - ground).length() > 0.04 * points {
                self.dir = (hunt.landing - ground).normalize_or_zero();
            }
            out.next = Some(Phase::Spring);
        }
    }
    pub(super) fn spring(&mut self, tick: Tick, out: &mut Drive) {
        let Tick { cfg, points, .. } = tick;
        let age = self.age;
        let brain = &mut self.behavior;
        let b = &self.balls[self.which];

        // Both the paws and the hips commit at takeoff. A moved
        // target is re-acquired after landing, never magnetised.
        let hunt = &mut self.solo;
        let t;
        let done;
        if hunt.airborne {
            let (jump, pos, landed) = Pounce::for_hunt(
                hunt.start,
                hunt.landing,
                age,
                hunt.duration,
                cfg.dash_brake,
                hunt.elevation,
            );
            brain.flight = Some(jump);
            out.at = pos;
            t = ((age - 0.13) / hunt.duration).clamp(0., 1.);
            hunt.crouch = smooth(1. - age / 0.085);
            done = landed;
        } else {
            t = (age / hunt.duration).min(1.);
            out.at = hunt.start.lerp(hunt.landing, smooth(t));
            hunt.crouch = 1. - smooth(t);
            out.running = cfg.run;
            done = t >= 1.;
        }
        out.aim = self.dir;
        let over = hunt.impact == Landing::Overrun;
        let belly = hunt.impact == Landing::Hug;
        let aligned =
            self.rig.aligned(hunt.landing, b.pos, b.radius, points) && b.lift < b.radius * 0.25;
        if !over {
            out.paw = smooth((t - 0.58) / 0.42);
        }
        // Fold during descent. The paws never have to stop the root at
        // a separate marker to start a second, horizontal animation.
        if belly && aligned && !hunt.escaped {
            out.hug = smooth((t - 0.64) / 0.36);
        } else if let Some(last) = self.action {
            out.hug = (last.hug - tick.dt * 7.).max(0.);
        }
        if !hunt.landed {
            let swept = if hunt.airborne
                && t > hunt.sample_t
                && (over || hunt.impact == Landing::Deflect)
            {
                self.rig.sweep(hunt, b, b.radius, points, t)
            } else {
                None
            };
            hunt.sample_t = t;
            hunt.sample_ball = vec3(b.pos.x, b.pos.y, b.lift);
            if swept.is_some() || out.paw > 0. || t >= 1. {
                self.contact.probe = Some(contact::Probe::Hunt {
                    last: t >= 1.,
                    swept,
                });
            }
        }
        if hunt.escaped {
            let since = (age - if hunt.airborne { 0.13 } else { 0. } - hunt.duration).max(0.);
            out.paw *= 1. - smooth(since / cfg.dash_brake.max(0.04));
        }
        if hunt.landed && !hunt.escaped && t >= 1. {
            brain.flight = None;
            out.next = Some(Phase::Catch);
        } else if done && hunt.landed && hunt.escaped {
            brain.flight = None;
            out.next = Some(Phase::Watch);
        }
    }
    pub(super) fn bat(&mut self, tick: Tick, out: &mut Drive) {
        let solo = &mut self.solo;
        let b = &mut self.balls[self.which];
        let toss = self.phase == Phase::Toss;
        out.paw_mask = solo.paw;
        let t = self.age / (0.24 + solo.tension * 0.14);
        solo.swipe = (PI * (t / 0.74).min(1.)).sin();
        out.paw = smooth((t - 0.43) / 0.57);
        if out.paw >= 1. {
            if toss {
                // The rendered toe, not the timer, supplies the upward impulse.
                self.contact.probe = Some(contact::Probe::Toss);
            } else {
                b.velocity = solo.bat(self.dir, tick.points, tick.cfg);
            }
            self.release_point = b.pos;
            solo.toss = toss;
            out.next = Some(Phase::Release);
        }
    }

    pub(super) fn hold_ball(&mut self, _tick: Tick, out: &mut Drive) {
        let hugging = self.solo.impact == Landing::Hug;
        out.paw = 1.;
        if hugging {
            out.hug = smooth((HOLD_TIME - self.age) / DISMOUNT);
            out.tilt = self.dir * hug_tilt(self.age);
        }
        out.aim = self.dir;
        if self.age > if hugging { HOLD_TIME } else { 0.72 } {
            self.release_point = self.balls[self.which].pos;
            out.next = Some(Phase::Release);
        }
    }
}

impl Solo {
    fn plan(&mut self, tick: Tick, b: &Toy, rig: Rig) {
        let Tick {
            ground,
            points,
            board,
            cfg,
            ..
        } = tick;
        self.start = ground;
        self.mark = b.pos;
        // A ball behind the cat looks smaller during the run-up. At
        // contact both share a floor depth. Aim for its radius there,
        // without dragging the endpoint as perspective changes in flight.
        let r = b.rest_radius(points);
        let center = floor(b.pos, r);
        let approach = (center - ground).normalize_or_zero();
        let yaw = bearing(approach);
        let paws = b.pos + pin_placement(yaw, r, points).0;
        let front = Tick { r, ..tick }.stand(board, b.pos, approach);
        self.impact = rig.grip(r, points);
        let target = match self.impact {
            Landing::Pin => paws,
            Landing::Hug => center,
            _ => front,
        };
        self.landing = board.stance(target, points);
        self.airborne =
            Chase::Jump.allowed(cfg) && (self.landing - ground).length() > points * 0.32;

        // The error changes the jump itself. Never roll for a miss
        // after a correctly aligned belly has already touched down.
        let chance = cfg.toy_miss_chance * 0.01;
        if self.airborne && cfg.toy_miss && self.slip < chance {
            let error = self.slip / chance;
            let span = (center - ground).length();
            let beyond = board.stance(center + approach * (span * 0.84).min(points * 0.86), points);
            if error < 0.35 && (beyond - center).dot(approach) > r + 0.19 * points {
                self.landing = beyond;
                self.impact = Landing::Overrun;
            } else {
                let side = vec2(-approach.y, approach.x);
                let drift = side * ((2. * self.deflection - 1.) * 0.62 * r);
                self.landing = board.stance(front + drift, points);
                self.impact = Landing::Deflect;
            }
        }
        self.sample_t = 0.;
        self.sample_ball = vec3(b.pos.x, b.pos.y, b.lift);
        let elevation = |end: Vec2| {
            let span = (ground - end).length() / points;
            (0.67 + 0.29 * span.min(2.)) * self.launch_speed
        };
        self.elevation = elevation(self.landing);
        // If the intended crossing is already blocked at takeoff,
        // land on the near side and strike it. Once airborne we still
        // sweep against the live ball, without changing the endpoint.
        if self.impact == Landing::Overrun && rig.sweep(self, b, r, points, 1.).is_some() {
            self.landing = front;
            self.impact = Landing::Deflect;
            self.elevation = elevation(front);
        }
        // A wall can shorten even a perfect jump. Classify the
        // constrained endpoint relative to the ball, not the dice roll.
        if self.impact != Landing::Overrun && rig.grip(r, points) == Landing::Hug {
            self.impact = if rig.aligned(self.landing, b.pos, r, points) {
                Landing::Hug
            } else {
                Landing::Deflect
            };
        }
        let span = (ground - self.landing).length() / points;
        self.duration = if self.airborne {
            ((0.15 + 0.16 * span) / (cfg.dash_speed * self.launch_speed)).clamp(0.18, 0.95)
        } else {
            // Smoothstep has a peak slope of 1.5. Keep a low ground
            // lunge inside the same speed budget as an approach.
            let pace = if cfg.run { 3.12 } else { 1.34 };
            (1.5 * span / (pace * cfg.follow_speed)).max(0.18)
        };
    }
}
