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
            ground,
            points,
            board,
            cfg,
            r,
            ..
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
            hunt.start = ground;
            hunt.mark = b.pos;
            hunt.landing = if landing(b.model.size) == Landing::Pin {
                board.stance(
                    b.pos + pin_placement(bearing(self.dir), r, points).0,
                    points,
                )
            } else {
                tick.stand(board, b.pos, self.dir)
            };
            let span = (ground - hunt.landing).length() / points;
            if span > 0.04 {
                self.dir = (hunt.landing - hunt.start).normalize_or_zero();
            }
            hunt.airborne = Chase::Jump.allowed(cfg) && span > 0.32;
            hunt.duration = if hunt.airborne {
                ((0.15 + 0.16 * span) / (cfg.dash_speed * hunt.launch_speed)).clamp(0.18, 0.95)
            } else {
                // Smoothstep has a peak slope of 1.5. Keep a low ground
                // lunge inside the same speed budget as an approach.
                let pace = if cfg.run { 3.12 } else { 1.34 };
                (1.5 * span / (pace * cfg.follow_speed)).max(0.18)
            };
            out.next = Some(Phase::Spring);
        }
    }
    pub(super) fn spring(&mut self, tick: Tick, out: &mut Drive) {
        let Tick { cfg, .. } = tick;
        let age = self.age;
        let brain = &mut self.behavior;
        let b = &mut self.balls[self.which];

        // Both the paws and the hips commit at takeoff. A moved
        // target is re-acquired after landing, never magnetised.
        let hunt = &mut self.solo;
        let t;
        let done;
        if hunt.airborne {
            let (jump, pos, landed) =
                Pounce::for_toy(hunt.start, hunt.landing, age, hunt.duration, cfg.dash_brake);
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
        // Only schedule the test here. The displayed paws and
        // clipped canvas are known after the model has been posed.
        out.paw = smooth((t - 0.72) / 0.28);
        if out.paw > 0. && !hunt.landed {
            self.contact.probe = Some(contact::Probe::Hunt { last: t >= 1. });
        }
        if hunt.landed {
            let since = (age - 0.13 - hunt.duration).max(0.);
            if hunt.escaped {
                out.paw *= 1. - smooth((since - 0.065) / (cfg.dash_brake - 0.065).max(0.04));
            } else {
                out.hug = if hunt.airborne && landing(b.model.size) == Landing::Hug {
                    smooth(since / SETTLE)
                } else {
                    0.
                };
            }
        }
        if done && hunt.landed {
            brain.flight = None;
            if !hunt.escaped {
                hunt.catch_feet = out.at;
                out.next = Some(Phase::Catch);
            } else {
                out.next = Some(Phase::Watch);
            }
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

    pub(super) fn hold_ball(&mut self, tick: Tick, out: &mut Drive) {
        let b = &self.balls[self.which];
        let hold = landing(b.model.size);
        out.paw = 1.;
        let load = if self.solo.airborne {
            tick.cfg.dash_brake
        } else {
            0.
        };
        if hold == Landing::Hug {
            out.hug =
                smooth((load + self.age) / SETTLE) * smooth((HOLD_TIME - self.age) / DISMOUNT);
            out.tilt = self.dir * hug_tilt(self.age);
        }
        out.aim = self.dir;
        if self.age
            > if hold == Landing::Pin {
                0.72
            } else {
                HOLD_TIME
            }
        {
            self.release_point = b.pos;
            out.next = Some(Phase::Release);
        }
    }
}
