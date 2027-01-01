// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

impl World {
    pub(super) fn notice(&mut self, tick: Tick, out: &mut Drive) {
        let Tick {
            ground,
            points,
            board,
            ..
        } = tick;
        let age = self.age;
        let phase = self.phase;
        let deliver = self.behavior.deliver;
        let brain = &mut self.behavior;
        let b = &mut self.balls[self.which];

        // Only an autonomous discovery needs an observation pause. A
        // nearby toy that was just watched stays in focus while aligning.
        if phase == Phase::Notice {
            out.weight = smooth(age / 0.30);
            if age < 0.28 {
                out.aim = Vec2::ZERO;
            }
        }
        if phase == Phase::Align
            || age >= 0.48
                && brain.chase.is_some()
                && (b.velocity.length() < points * 1.25 || age >= 1.25)
        {
            self.destination = if self.mind.plan == PlayPlan::Closing {
                b.pos + (b.pos - ground).normalize_or_zero() * points
            } else if deliver {
                tick.handoff(b.pos)
            } else if let Some(slot) = self.solo.target() {
                slot
            } else if self.solo.practicing() {
                b.pos + self.solo.direction(board, ground, b, points) * points
            } else {
                let angle = (self.random % 360) as f32 * std::f32::consts::TAU / 360.;
                board.limit(
                    b.pos + vec2(angle.cos(), angle.sin()) * points,
                    points * 0.5,
                )
            };
            self.dir = (self.destination - b.pos).normalize_or_zero();
            if self.dir == Vec2::ZERO {
                self.dir = vec2(1., 0.);
            }
            out.next = Some(if phase == Phase::Align {
                Phase::Approach
            } else {
                Phase::Turn
            });
        }
    }
    pub(super) fn turn_to_toy(&mut self, tick: Tick, out: &mut Drive) {
        let Tick { dt, cfg, .. } = tick;
        let age = self.age;
        let brain = &mut self.behavior;

        let angle = bearing(out.aim);
        let gaze = if cfg.gaze_enabled {
            brain.gaze_yaw.unwrap_or(self.yaw)
        } else {
            self.yaw
        };
        let seen = wrap(angle - gaze).abs() < 0.78;
        let ready = out.aim.length() < 1. || (wrap(angle - self.yaw).abs() < 0.27 && seen);
        brain.fixated = if ready { brain.fixated + dt } else { 0. };
        // Count only continuous fixation, never the time spent
        // unfolding or turning around to find the target.
        let dwell = if !cfg.toy_watch {
            0.035
        } else if brain.from != brain.landing {
            cfg.toy_watch_s.min(0.16)
        } else {
            cfg.toy_watch_s
        };
        if brain.fixated >= dwell {
            out.next = Some(Phase::Approach);
        } else if age > 4. + dwell {
            // Losing sight of the ball never authorizes a blind chase.
            out.next = Some(Phase::Finish);
        }
    }
    pub(super) fn flight(&mut self, tick: Tick, out: &mut Drive) {
        let Tick { points, cfg, .. } = tick;
        let age = self.age;
        let brain = &mut self.behavior;

        out.aim = brain.landing - brain.from;
        let duration = Chase::jump_duration(cfg, (brain.landing - brain.from).length(), points);
        let (at, done) = transit(
            &mut self.portal,
            &mut brain.flight,
            brain.from,
            brain.landing,
            age,
            duration,
            cfg.dash_brake,
            points,
        );
        out.at = at;
        if done {
            brain.fixated = 0.;
            out.next = Some(if self.fetching {
                Phase::Approach
            } else {
                Phase::Turn
            });
        }
    }
    pub(super) fn approach(&mut self, tick: Tick, out: &mut Drive) {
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
        let phase = self.phase;
        let deliver = self.behavior.deliver;
        let travel_dt = dt * cfg.follow_speed;
        let brain = &mut self.behavior;
        let b = &mut self.balls[self.which];

        // A released toy already has the cat's full attention.
        // Step and turn on the release frame, even at full speed.
        if phase == Phase::Track && age > dt {
            out.next = Some(Phase::Approach);
        }
        if deliver {
            self.destination = tick.handoff(b.pos);
        } else if self.mind.plan == PlayPlan::Closing {
            // Meet a rolling ball from this side. A destination beyond
            // the ball only makes sense after the cat decides to push.
            self.destination = b.pos + (b.pos - ground).normalize_or_zero() * points;
        }
        let scoop = tick.chalk_scoop(b.pos);
        if self.solo.recovering_push && scoop.is_none() {
            self.solo.recovering_push = false;
            out.next = Some(Phase::Next);
            return;
        }
        // Perspective changes r as the cat moves. A stationary ball near
        // a wall must not switch between circling and hooking on each step.
        let radius = b.rest_radius(points);
        let home = scoop.map_or_else(
            || board.limit(b.pos, points * 0.63 + radius),
            |(_, pull)| b.pos + pull,
        );
        let hook = scoop.is_some() || (home - b.pos).length() > radius * 0.22;
        let toward = (self.destination - b.pos).normalize_or_zero();
        if toward != Vec2::ZERO {
            self.dir = toward;
        }
        let behind = tick.stand(board, b.pos, self.dir);
        let aim_at = if let Some((stand, _)) = scoop {
            stand
        } else if hook {
            board.stance(
                b.pos + (home - b.pos).normalize_or_zero() * (radius + 0.13 * points),
                points,
            )
        } else {
            board.around(ground, b.pos, behind, points, r)
        };
        let future = if self.fetching {
            lead(b, board, cfg, 0.22)
        } else {
            b.pos
        };
        let moving = if self.fetching {
            smooth((b.velocity.length() - 65.) / points)
        } else {
            0.
        };
        let intercept = board.stance(
            future + (ground - future).normalize_or_zero() * (r + points * 0.21),
            points,
        );
        let aim_at = aim_at.lerp(intercept, moving);
        let Some(aim_at) = board.route(ground, aim_at, points) else {
            out.next = Some(Phase::Finish);
            return;
        };
        let remaining = aim_at - ground;
        let d = remaining.length();
        let face = if scoop.is_some() {
            floor(b.pos, r) - ground
        } else if hook {
            b.pos - ground
        } else {
            self.dir * (points * 0.23)
        };
        // Follow the approach tangent until close enough to turn
        // towards the ball. Ease the walk to zero on a tight bend.
        out.aim = if d < 3. {
            face
        } else {
            let t = smooth(1. - d / (points * 0.23));
            let a = bearing(remaining) + wrap(bearing(face) - bearing(remaining)) * t;
            vec2(a.sin(), a.cos() * GROUND_Y)
        };
        let yaw_error = wrap(bearing(out.aim) - self.yaw).abs();
        let style = brain.chase.unwrap_or_default();
        let near = future + (ground - future).normalize_or_zero() * (r + points * 0.26);
        let landing = style.landing(cfg, ground, board.stance(near, points), points);
        let airborne = style.can_launch(cfg, d, points) && board.ink.clear(ground, landing);
        if airborne && brain.landing == brain.from && d > points * 0.85 {
            if yaw_error < 0.16 {
                brain.from = ground;
                // Commit a point short of the ball so the landing
                // cannot pass straight through it on the way round.
                brain.landing = landing;
                if style == Chase::Portal {
                    self.portal = Some(Portal::for_toy(ground, brain.landing));
                }
                out.next = Some(Phase::Flight);
            }
        } else {
            let path_error = wrap(bearing(remaining) - self.yaw).abs();
            let alignment = if d < points * 0.24 {
                1.
            } else {
                smooth((1.13 - path_error) / 0.87)
            };
            // A miss after landing can leave a long gap to a
            // moving toy. Resume at pursuit speed until braking.
            out.running = style == Chase::Run || d > points * 0.45 && Chase::Run.allowed(cfg);
            let pace = 3.12;
            let alignment = if self.fetching {
                alignment.max(0.15)
            } else {
                alignment
            };
            let desired = (pace * points).min(0.31 * points + d * 4.6) * alignment;
            brain.speed += (desired - brain.speed).clamp(-dt * points * 12., dt * points * 7.);
            out.at = advance(ground, aim_at, brain.speed * travel_dt);
        }
        if d < 2.5
            && yaw_error < 0.22
            && (hook || (behind - ground).length() < 2.5)
            && b.velocity.length() < if scoop.is_some() { points * 0.12 } else { 65. }
        {
            if scoop.is_none() && !board.ink.clear(ground, floor(b.pos, r)) {
                out.next = Some(Phase::Finish);
                return;
            }
            if !hook && self.mind.plan == PlayPlan::Closing {
                out.next = Some(Phase::Arrive);
            } else if hook {
                b.velocity = Vec2::ZERO;
                self.release_point = b.pos;
                self.rescue = home;
                self.chalk_hook = scoop.map(|_| out.at);
                out.next = Some(Phase::Hook);
            } else if self.solo.practicing() {
                b.velocity = Vec2::ZERO;
                self.solo.prepare(out.at, self.dir, board, points, cfg);
                out.next = Some(if self.solo.game == Some(Game::Hunt) {
                    Phase::Retreat
                } else {
                    Phase::Swat
                });
            } else {
                b.velocity = Vec2::ZERO;
                out.next = Some(Phase::Reach);
            }
        }
    }
    pub(super) fn hook(&mut self, tick: Tick, out: &mut Drive) {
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
        let travel_dt = dt * cfg.follow_speed;
        let b = &mut self.balls[self.which];

        // There is no room to stand behind a ball at a wall.
        // Walk in from the open side, hook it out and step back
        // with it. Then change sides for the actual push.
        out.aim = self.release_point - self.rescue;
        let distance = (self.rescue - self.release_point).length();
        let duration = if self.chalk_hook.is_some() {
            (1.5 * distance / (points * 1.65 * cfg.follow_speed)).max(0.52)
        } else {
            0.52
        };
        let u = smooth((age - 0.18) / duration);
        let inward = (self.rescue - self.release_point).normalize_or_zero();
        b.pos = self.release_point.lerp(self.rescue, u);
        b.lift = (u * std::f32::consts::PI).sin().abs() * 0.22 * r;
        let end = duration + 0.32;
        out.paw = smooth(age / 0.16) * smooth((end - age) / 0.18);
        if let Some(start) = self.chalk_hook {
            // Keep both feet on this side while the paw tips bridge the line.
            out.at = start + (b.pos - self.release_point);
        } else {
            let space = CROUCH_ROOM * (out.paw * points);
            let local = board.local(b.pos);
            let area = Board::rect(local.min - space, local.max + vec2(space.x, 0.));
            out.at = advance(
                ground,
                tick.stand(area, b.pos, -inward),
                travel_dt * points * 1.65,
            );
        }
        if age > end {
            self.chalk_hook = None;
            b.lift = 0.;
            if self.solo.practicing() {
                self.destination = b.pos + self.solo.direction(board, out.at, b, points) * points;
            }
            out.next = Some(if self.solo.recovering_push {
                self.solo.recovering_push = false;
                Phase::Next
            } else {
                Phase::Approach
            });
        }
    }
}
