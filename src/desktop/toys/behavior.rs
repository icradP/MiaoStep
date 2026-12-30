// SPDX-License-Identifier: AGPL-3.0-only
//! The cat owns one play decision at a time. Perception, committed
//! travel, returning the ball and waiting for the player have separate
//! clocks. Mouse sampling and ball contacts stay in the parent module.
use super::*;
mod lure;
mod search;
use crate::{
    Scene,
    desktop::{portal::Portal, pounce::Pounce},
    pose,
};
pub(super) use lure::Lure;
use std::f32::consts::{PI, TAU};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Chase {
    #[default]
    Run,
    Jump,
    Portal,
}

impl Chase {
    // The run-up covers long distances. Only the final stride is a jump.
    // A portal is deliberately exempt from the stride limit.
    fn can_launch(self, cfg: &Settings, distance: f32, n: f32) -> bool {
        match self {
            Self::Run => false,
            Self::Jump => distance <= cfg.dash_stride * n / 190. || !Self::Run.allowed(cfg),
            Self::Portal => distance >= cfg.portal_min * n / 190. || !Self::Run.allowed(cfg),
        }
    }

    fn landing(self, cfg: &Settings, from: Vec2, goal: Vec2, n: f32) -> Vec2 {
        if self != Self::Jump {
            return goal;
        }
        let delta = goal - from;
        from + delta.normalize_or_zero() * delta.length().min(cfg.dash_stride * n / 190.)
    }

    fn jump_duration(cfg: &Settings, distance: f32, n: f32) -> f32 {
        (distance / n / 6.).clamp(0.23, 0.63) / cfg.dash_speed
    }

    fn allowed(self, cfg: &Settings) -> bool {
        match self {
            Self::Run => cfg.run && cfg.toy_run_weight > 0.,
            Self::Jump => cfg.dash && cfg.toy_dash_weight > 0.,
            Self::Portal => cfg.portal && cfg.toy_portal_weight > 0.,
        }
    }

    // One draw per pursuit. Unavailable channels do not consume probability.
    // On a short route leave space to brake and put both feet down.
    fn choose(cfg: &Settings, distance: f32, roll: f32) -> Option<Self> {
        let far = smooth((distance - 1.) / 3.);
        let options = [
            (Self::Run, cfg.toy_run_weight * (0.72 + 0.63 * far)),
            (
                Self::Jump,
                cfg.toy_dash_weight * smooth((distance - 1.05) / 0.8),
            ),
            (
                Self::Portal,
                cfg.toy_portal_weight * smooth((distance - 2.25) / 1.4),
            ),
        ];
        let weights = options.map(|(kind, w)| {
            if kind.allowed(cfg) && (kind != Self::Portal || distance >= cfg.portal_min / 190.) {
                w
            } else {
                0.
            }
        });
        let mut pick = roll * weights.iter().sum::<f32>();
        for ((kind, _), weight) in options.into_iter().zip(weights) {
            pick -= weight;
            if pick < 0. {
                return Some(kind);
            }
        }
        // If only airborne approaches are enabled, keep the invitation
        // even when the toy is already close enough for the last step.
        options
            .into_iter()
            .map(|(kind, _)| kind)
            .find(|kind| kind.allowed(cfg))
    }
}

fn bearing(d: Vec2) -> f32 {
    d.x.atan2(d.y / GROUND_Y)
}

// Keep the takeoff bearing through the grip, even when the tilt crosses zero.
fn hug_yaw(yaw: f32, approach: Vec2, hug: f32) -> f32 {
    wrap(yaw + wrap(bearing(approach) - yaw) * hug)
}

// Integrate the same drag as Toy::step for a short lead. The next
// sample corrects a bounce unless the flight already has a landing.
fn lead(ball: &Toy, board: Board, cfg: &Settings, seconds: f32) -> Vec2 {
    let drag = 2.65 / cfg.toy_inertia;
    board.limit(
        ball.pos + ball.velocity * ((1. - (-drag * seconds).exp()) / drag),
        ball.radius + 2.,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distant_toys_use_a_run_up_or_several_strides_never_one_screen_wide_leap() {
        let mut cfg = Settings::desktop();
        cfg.dash_stride = 240.;
        cfg.portal_min = 1500.;
        cfg.dash = true;
        cfg.portal = true;
        let start = vec2(80., 150.);
        let mark = vec2(1520., 670.);
        let n = 95.;
        assert!(!Chase::Jump.can_launch(&cfg, 1400., n));
        assert!(Chase::Jump.can_launch(&cfg, 115., n));
        assert!(!Chase::Portal.can_launch(&cfg, 650., n));
        assert!(Chase::Portal.can_launch(&cfg, 800., n));
        cfg.run = false;
        assert!(Chase::Jump.can_launch(&cfg, 1400., n));
        let end = Chase::Jump.landing(&cfg, start, mark, n);
        assert!(((end - start).length() - 120.).abs() < 0.01);
        assert_eq!(Chase::Portal.landing(&cfg, start, mark, n), mark);
    }

    #[test]
    fn short_chases_run_and_long_chases_can_also_jump_or_use_portals() {
        let mut cfg = Settings::desktop();
        cfg.dash = true;
        cfg.portal = true;
        let distribution = |cfg: &Settings, d| {
            let mut counts = [0; 3];
            for step in 0..1000 {
                let mode = Chase::choose(cfg, d, step as f32 / 1000.).unwrap();
                counts[mode as usize] += 1;
            }
            counts
        };
        let close = distribution(&cfg, 0.8);
        let far = distribution(&cfg, 5.);
        assert_eq!(close, [1000, 0, 0]);
        assert!(far[0] > far[1] && far[1] > far[2] && far[2] > 0);
        cfg.portal = false;
        cfg.toy_dash_weight = 0.;
        assert_eq!(distribution(&cfg, 5.), [1000, 0, 0]);
        cfg.walk = true;
        cfg.run = false;
        assert_eq!(Chase::choose(&cfg, 5., 0.), None);
    }
}

#[derive(Default)]
pub(super) struct Behavior {
    pub(super) blocked: bool,
    pub(super) carried: bool,
    pub(super) deliver: bool,
    pub(super) invites: u8,
    pub(super) chase: Option<Chase>,
    pub(super) player: Option<Vec2>,
    gaze_yaw: Option<f32>,
    scan: Option<search::Scan>,
    fixated: f32,
    alert: f32,
    last_pose: Option<Pose>,
    rise: f32,
    turn_speed: f32,
    stride: f32,
    pace: f32,
    stepping: f32,
    turn_step: f32,
    speed: f32,
    from: Vec2,
    landing: Vec2,
    pub(super) flight: Option<Pounce>,
    sound: bool,
    called: bool,
    call: f32,
}

impl Behavior {
    pub(super) fn reassess(&mut self) {
        self.scan = None;
        self.chase = None;
        self.speed = 0.;
        self.fixated = 0.;
        self.from = Vec2::ZERO;
        self.landing = Vec2::ZERO;
    }

    pub(super) fn clear(&mut self) {
        *self = Self {
            blocked: self.blocked,
            carried: self.carried,
            last_pose: self.last_pose,
            gaze_yaw: self.gaze_yaw,
            ..Self::default()
        };
    }

    // Angular acceleration is limited even when the goal crosses the back
    // of the head, and the last step slows down before transferring weight.
    pub(super) fn turn(&mut self, yaw: f32, aim: Vec2, top: f32, dt: f32) -> f32 {
        let error = if aim.length_squared() > 0.00001 {
            wrap(bearing(aim) - yaw)
        } else {
            0.
        };
        let accel: f32 = 18.;
        let want = error.signum() * (2. * accel * error.abs()).sqrt().min(top);
        self.turn_speed += (want - self.turn_speed).clamp(-accel * dt, accel * dt);
        let mut arc = self.turn_speed * dt;
        if arc * error >= 0. && arc.abs() >= error.abs() {
            self.turn_speed = 0.;
            arc = error;
        }
        wrap(yaw + arc)
    }

    pub(super) fn footwork(
        &mut self,
        distance: f32,
        yaw_delta: f32,
        dt: f32,
        running: bool,
        backward: bool,
    ) {
        let turn = (yaw_delta.abs() / dt / 2.8).clamp(0., 1.);
        let moving = smooth(distance / dt / 0.52);
        let fade = 1. - (-dt * 16.).exp();
        self.turn_step += (turn * (1. - moving) - self.turn_step) * fade;
        self.stepping += (moving.max(turn * 0.72) - self.stepping) * fade;
        self.pace += (f32::from(running) * moving - self.pace) * fade;
        // Drive the planted length from actual displacement, including
        // rotation in place. Throttle animation on fast catch-up frames.
        let cycles = distance / (0.32 + self.pace * 0.38) + yaw_delta.abs() * 0.57;
        let delta = cycles.min(dt * (3.1 + 1.5 * self.pace));
        self.stride = (self.stride + if backward { -delta } else { delta }).rem_euclid(1.);
    }

    pub(super) fn walk_pose(&self, p: &mut Pose) {
        let b = self;
        if b.stepping <= 0.001 {
            return;
        }
        let mut step = pose::walk(b.stride, 0.94 - 0.62 * b.turn_step);
        if b.pace > 0.01 {
            step = step.lerp(&pose::gallop(b.stride, 0.92), b.pace);
        }
        // Alternating outer and inner paws sweep across the turning arc.
        for (i, foot) in step.paws.iter_mut().enumerate() {
            let wave = (TAU * b.stride + if i % 2 == 0 { 0. } else { PI }).sin();
            foot.x += b.turn_step * wave * b.turn_speed.signum() * if i < 2 { 4. } else { -8. };
        }
        step.eye_open = p.eye_open;
        *p = p.lerp(&step, b.stepping);
    }
}

impl World {
    pub(in crate::desktop) fn perceive(&mut self, scene: &Scene, carried: bool) {
        self.behavior.carried = carried;
        self.behavior.blocked = carried || !scene.motion.ready_for_play();
        let face = scene.render.gaze.forward;
        self.behavior.gaze_yaw =
            (scene.motion.settings.gaze_enabled && face.length_squared() > 0.5).then(|| {
                face.x
                    .atan2(face.z * (1. - GROUND_Y * GROUND_Y).sqrt() - face.y * GROUND_Y)
            });
    }

    pub(crate) fn take_invitation(&mut self) -> Option<&'static [u8]> {
        std::mem::take(&mut self.behavior.sound).then_some(include_bytes!("invite.wav"))
    }

    pub(in crate::desktop) fn animate(&mut self, scene: &mut Scene, p: &mut Pose) {
        let b = &mut self.behavior;
        let Some(action) = self.action else {
            self.waiting.apply(scene, p);
            if !self.balls.is_empty() {
                b.last_pose = Some(*p);
            }
            return;
        };
        if let Some(start) = b.last_pose {
            // Keep the current sit/loaf through the first ear movement,
            // then unfold the forelegs before moving the hips.
            let lift = smooth((b.rise - 0.09) / 0.42);
            let mut stand = start.lerp(p, lift);
            let lead = smooth(b.rise / 0.35);
            stand.head = start.head.lerp(p.head, lead);
            stand.eye_open = start.eye_open + (p.eye_open - start.eye_open) * lead;
            for i in 0..2 {
                stand.paws[i] = start.paws[i].lerp(p.paws[i], lead);
            }
            *p = stand;
            if lift >= 1. {
                b.last_pose = None;
            }
        }
        if self.portal.is_none() {
            b.walk_pose(p);
        }
        // Hold a low, attentive stance during the observation beat.
        // Release the load into the first stride instead of resetting.
        if b.alert > 0.001 {
            p.chest.y -= 5.5 * b.alert;
            p.head.y -= 4.3 * b.alert;
            p.head.z += 2. * b.alert;
            p.pelvis.y -= 3. * b.alert;
            p.tail_curl_up += 0.12 * b.alert * (scene.time as f32 * 4.).sin();
        }
        self.solo.pose(p);
        self.waiting.apply(scene, p);
        if let Some(jump) = &b.flight {
            jump.apply(scene, p);
        }
        if b.call > 0. {
            p.head.y += b.call * 3.;
            p.head_pitch -= b.call * 0.13;
            p.head_roll += b.call * if b.invites % 2 == 1 { 0.12 } else { -0.12 };
            p.tail_lift += b.call * 0.18;
            p.eye_happy += b.call * 0.46;
            scene.render.meow = scene.render.meow.max(b.call);
        }
        scene.render.gaze.toy_yaw = action.gaze;
    }

    fn decide(
        &mut self,
        cfg: &Settings,
        ground: Vec2,
        yaw: f32,
        points: f32,
        board: Board,
        mouse: Vec2,
    ) -> bool {
        let searching = self.phase == Phase::Search;
        let request = self.pending;
        if !searching
            && request.is_none()
            && (self.mood.rest > 0. || self.age < self.delay.max(cfg.toy_idle_s))
        {
            return false;
        }
        let next_wait = if searching {
            cfg.toy_idle_s
        } else {
            cfg.toy_idle_s * (1. + 0.55 * self.next())
        };
        if !searching && request.is_none() && self.next() * 100. >= cfg.toy_interest {
            self.rest(next_wait);
            return false;
        }
        if !searching {
            self.yaw = yaw;
        }
        let facing = self.behavior.gaze_yaw.unwrap_or(self.yaw);
        let mut any = false;
        let mut best = f32::NEG_INFINITY;
        for j in 0..self.balls.len() {
            if !board.inside(self.balls[j].pos) {
                continue;
            }
            any = true;
            if !self.behavior.sees(&self.balls[j], ground, self.yaw) {
                continue;
            }
            let d = self.balls[j].pos - ground;
            let score =
                self.next() + 0.3 * (bearing(d) - facing).cos() - 0.03 * d.length() / points;
            if score > best {
                best = score;
                self.which = j;
            }
        }
        if !best.is_finite()
            && any
            && [Chase::Run, Chase::Jump, Chase::Portal]
                .into_iter()
                .any(|c| c.allowed(cfg))
        {
            if !searching {
                self.enter(Phase::Search);
            }
            return true;
        }
        self.pending = None;
        if !best.is_finite() {
            self.rest(next_wait);
            return false;
        }
        self.behavior.deliver =
            request.is_none() && cfg.toy_fetch && self.next() * 100. < cfg.toy_delivery;
        if !self.behavior.deliver && !self.start_solo(cfg, board, mouse, points, request) {
            self.rest(next_wait);
            return false;
        }
        self.enter(Phase::Notice);
        true
    }

    pub(super) fn play(
        &mut self,
        dt: f32,
        ground: Vec2,
        prev_yaw: f32,
        points: f32,
        board: Board,
        mouse: Vec2,
        cfg: &Settings,
    ) {
        self.age += dt;
        if matches!(self.phase, Phase::Rest | Phase::Search)
            && !self.decide(cfg, ground, prev_yaw, points, board, mouse)
        {
            return;
        }
        // Only the push back to the player samples a new return point.
        // A committed landing, solo game and the final offer stay fixed.
        let mouse = *self.behavior.player.get_or_insert(mouse);
        if self.phase == Phase::Next {
            let more = if self.solo.game.is_none() && self.pending.is_none() {
                self.start_solo(cfg, board, mouse, points, None)
            } else {
                self.another_contact(board, ground)
            };
            if more {
                self.behavior.reassess();
                self.enter(Phase::Notice);
            } else {
                self.enter(Phase::Finish);
            }
        }
        // Tidy can choose a new toy after each delivery. Recheck before
        // every independent approach, also when a rolling ball left view.
        if self.phase == Phase::Search
            || matches!(self.phase, Phase::Notice | Phase::Turn | Phase::Track)
                && !self
                    .behavior
                    .sees(&self.balls[self.which], ground, self.yaw)
        {
            if self.phase == Phase::Turn {
                self.enter(Phase::Notice);
            }
            self.scan_step(dt, ground, points, board, cfg);
            return;
        }
        if self.behavior.searching() {
            self.behavior.found();
            self.age = 0.27;
        }
        self.consider_play(cfg, board, mouse, points);
        self.behavior.rise += dt;
        self.behavior.call = 0.;
        self.solo.crouch = 0.;
        self.solo.wiggle = 0.;
        self.solo.swipe = 0.;
        let phase = self.phase;
        if matches!(phase, Phase::Notice | Phase::Track) && self.behavior.chase.is_none() {
            let ball = &self.balls[self.which];
            let target = if phase == Phase::Track {
                lead(ball, board, cfg, 0.37)
            } else {
                ball.pos
            };
            self.behavior.chase =
                Chase::choose(cfg, (target - ground).length() / points, self.next());
            if self.behavior.chase.is_none() {
                self.rest(cfg.toy_idle_s);
                return;
            }
        }
        if !matches!(phase, Phase::Flight | Phase::Spring)
            && self.behavior.chase.is_some_and(|kind| !kind.allowed(cfg))
        {
            self.rest(cfg.toy_idle_s);
            return;
        }
        self.behavior.deliver &= cfg.toy_fetch;
        let rally = self.solo.game == Some(Game::Push) && cfg.toy_push_loop;
        if rally {
            self.solo.rally.switch_route(cfg.toy_push_route);
        }
        if phase == Phase::Carry && rally && self.solo.rally.needs_leg() {
            let rolls = [
                self.next(),
                self.next(),
                self.next(),
                self.next(),
                if cfg.toy_random && cfg.toy_varied_routes {
                    self.next()
                } else {
                    0.
                },
            ];
            self.solo
                .rally
                .plan(&self.balls[self.which], board, points, self.dir, rolls, cfg);
        }
        let deliver = self.behavior.deliver;
        let mut bubble = 0.;
        let mut running = false;
        if phase == Phase::Stalk && self.age >= self.solo.duration {
            self.solo.deflection = self.next();
            self.solo.power = self.next();
        }
        let brain = &mut self.behavior;
        let age = self.age;
        // Advance only ground travel at the configured rate. Invitations,
        // gaze, physical ball motion and airborne gestures have their own clocks.
        let travel_dt = dt * cfg.follow_speed;
        let b = &mut self.balls[self.which];
        let r = b.radius;
        let mut at = ground;
        let mut paw = 0.;
        let mut hug = 0.;
        let mut tilt = Vec2::ZERO;
        let mut weight = 1.;
        let mut paw_mask = 3;
        let mut next = None;
        // Yaw is measured on the ground plane, while the eyes pitch
        // towards the centre of the elevated sphere.
        let mut aim = b.pos + vec2(0., r * 0.9) - ground;
        let mouse = board.limit(mouse, 0.);
        // Release a small toy a little earlier. Even a light ball should
        // still be rolling when the cat lets go and watches it arrive.
        // Include that run in the target so the cursor clearance is unchanged.
        let coast_distance = 0.67 * r.max(points * 0.10) + 4.;
        let handoff = |p: Vec2| {
            // Leave the tip visible, with the nearest side of the ball
            // immediately beside it. Aim inward when the mouse is at a wall.
            let mut side = (p - mouse).normalize_or_zero();
            if side == Vec2::ZERO {
                side = vec2(-1., 0.);
            }
            let distance = 1.25 * r + 2. + coast_distance;
            let candidate = board.limit(mouse + side * distance, r + 3.);
            if (candidate - mouse).length() >= distance - 0.2 {
                candidate
            } else {
                let open = (board.limit(mouse, distance + r + 3.) - mouse).normalize_or_zero();
                board.limit(mouse + open * distance, r + 3.)
            }
        };
        let approach = |from: Vec2, to: Vec2, budget: f32| {
            let delta = to - from;
            from + delta * (budget / delta.length().max(budget).max(0.001))
        };
        let stand = |area: Board, p: Vec2, dir: Vec2| {
            let yaw = dir.x.atan2(dir.y / GROUND_Y);
            area.stance(
                p + crate::yarn::stance(yaw, r, points, smooth(-yaw.cos())),
                points,
            )
        };
        match phase {
            Phase::Notice => {
                weight = smooth(age / 0.30);
                // Only an autonomous discovery needs an observation pause.
                if age < 0.28 {
                    aim = Vec2::ZERO;
                }
                if age >= 0.48
                    && brain.chase.is_some()
                    && (b.velocity.length() < points * 1.25 || age >= 1.25)
                {
                    self.destination = if deliver {
                        handoff(b.pos)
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
                    next = Some(Phase::Turn);
                }
            }
            Phase::Turn => {
                let angle = bearing(aim);
                let gaze = if cfg.gaze_enabled {
                    brain.gaze_yaw.unwrap_or(self.yaw)
                } else {
                    self.yaw
                };
                let seen = wrap(angle - gaze).abs() < 0.78;
                let ready = aim.length() < 1. || (wrap(angle - self.yaw).abs() < 0.27 && seen);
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
                    next = Some(Phase::Approach);
                } else if age > 4. + dwell {
                    // Losing sight of the ball never authorizes a blind chase.
                    next = Some(Phase::Finish);
                }
            }
            Phase::Flight => {
                aim = brain.landing - brain.from;
                let done;
                if let Some(portal) = &mut self.portal {
                    let pos = portal.toy_step(age, brain.landing, points);
                    at = pos.unwrap_or(brain.landing);
                    done = pos.is_none();
                } else {
                    let duration =
                        Chase::jump_duration(cfg, (brain.landing - brain.from).length(), points);
                    let (jump, pos, landed) =
                        Pounce::for_toy(brain.from, brain.landing, age, duration, cfg.dash_brake);
                    at = pos;
                    brain.flight = Some(jump);
                    done = landed;
                }
                if done {
                    brain.flight = None;
                    self.portal = None;
                    brain.fixated = 0.;
                    next = Some(if self.fetching {
                        Phase::Approach
                    } else {
                        Phase::Turn
                    });
                }
            }
            Phase::Track | Phase::Approach => {
                // A released toy already has the cat's full attention.
                // Step and turn on the release frame, even at full speed.
                if phase == Phase::Track && age > dt {
                    next = Some(Phase::Approach);
                }
                if deliver {
                    self.destination = handoff(b.pos);
                }
                let home = board.limit(b.pos, points * 0.63 + r);
                let hook = (home - b.pos).length() > r * 0.22;
                let toward = (self.destination - b.pos).normalize_or_zero();
                if toward != Vec2::ZERO {
                    self.dir = toward;
                }
                let behind = stand(board, b.pos, self.dir);
                let aim_at = if hook {
                    board.stance(
                        b.pos + (home - b.pos).normalize_or_zero() * (r + 0.13 * points),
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
                let aim_at = board.chase(ground, aim_at, points);
                let remaining = aim_at - ground;
                let d = remaining.length();
                let face = if hook {
                    b.pos - ground
                } else {
                    self.dir * (points * 0.23)
                };
                // Follow the approach tangent until close enough to turn
                // towards the ball. Ease the walk to zero on a tight bend.
                aim = if d < 3. {
                    face
                } else {
                    let t = smooth(1. - d / (points * 0.23));
                    let a = bearing(remaining) + wrap(bearing(face) - bearing(remaining)) * t;
                    vec2(a.sin(), a.cos() * GROUND_Y)
                };
                let yaw_error = wrap(bearing(aim) - self.yaw).abs();
                let style = brain.chase.unwrap_or_default();
                let airborne = style.can_launch(cfg, d, points);
                if airborne && brain.landing == brain.from && d > points * 0.85 {
                    if yaw_error < 0.16 {
                        brain.from = ground;
                        // Commit a point short of the ball so the landing
                        // cannot pass straight through it on the way round.
                        let near =
                            future + (ground - future).normalize_or_zero() * (r + points * 0.26);
                        brain.landing =
                            style.landing(cfg, ground, board.stance(near, points), points);
                        if style == Chase::Portal {
                            self.portal = Some(Portal::for_toy(ground, brain.landing));
                        }
                        next = Some(Phase::Flight);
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
                    running = style == Chase::Run || d > points * 0.45 && Chase::Run.allowed(cfg);
                    let pace = 3.12;
                    let alignment = if self.fetching {
                        alignment.max(0.15)
                    } else {
                        alignment
                    };
                    let desired = (pace * points).min(0.31 * points + d * 4.6) * alignment;
                    brain.speed +=
                        (desired - brain.speed).clamp(-dt * points * 12., dt * points * 7.);
                    at = approach(ground, aim_at, brain.speed * travel_dt);
                }
                if d < 2.5
                    && yaw_error < 0.22
                    && (hook || (behind - ground).length() < 2.5)
                    && b.velocity.length() < 65.
                {
                    b.velocity = Vec2::ZERO;
                    if hook {
                        self.release_point = b.pos;
                        self.rescue = home;
                        next = Some(Phase::Hook);
                    } else if self.solo.practicing() {
                        self.solo.prepare(at, self.dir, board, points, cfg);
                        next = Some(if self.solo.game == Some(Game::Hunt) {
                            Phase::Retreat
                        } else {
                            Phase::Swat
                        });
                    } else {
                        next = Some(Phase::Reach);
                    }
                }
            }
            Phase::Hook => {
                // There is no room to stand behind a ball at a wall.
                // Walk in from the open side, hook it out and step back
                // with it. Then change sides for the actual push.
                aim = self.release_point - self.rescue;
                let u = smooth((age - 0.18) / 0.52);
                let inward = (self.rescue - self.release_point).normalize_or_zero();
                b.pos = self.release_point.lerp(self.rescue, u);
                b.lift = (u * std::f32::consts::PI).sin().abs() * 0.22 * r;
                paw = smooth(age / 0.16) * smooth((0.84 - age) / 0.18);
                let space = CROUCH_ROOM * (paw * points);
                let local = board.local(b.pos);
                let area = Board::rect(local.min - space, local.max + vec2(space.x, 0.));
                at = approach(
                    ground,
                    stand(area, b.pos, -inward),
                    travel_dt * points * 1.65,
                );
                if age > 0.84 {
                    b.lift = 0.;
                    if self.solo.practicing() {
                        self.destination =
                            b.pos + self.solo.direction(board, at, b, points) * points;
                    }
                    next = Some(Phase::Approach);
                }
            }
            Phase::Retreat => {
                // Back away without turning away from the ball.
                let hunt = &mut self.solo;
                let t = (age / hunt.duration).min(1.);
                at = hunt.start.lerp(hunt.retreat, smooth(t));
                hunt.crouch = 0.72 * smooth(t);
                if t >= 1. {
                    hunt.duration = 0.36 + 0.43 * hunt.flick;
                    next = Some(Phase::Stalk);
                }
            }
            Phase::Stalk => {
                let hunt = &mut self.solo;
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
                        stand(board, b.pos, self.dir)
                    };
                    let span = (ground - hunt.landing).length() / points;
                    if span > 0.04 {
                        self.dir = (hunt.landing - hunt.start).normalize_or_zero();
                    }
                    hunt.airborne = Chase::Jump.allowed(cfg) && span > 0.32;
                    hunt.duration = if hunt.airborne {
                        (0.15 + 0.16 * span) / (cfg.dash_speed * hunt.launch_speed)
                    } else {
                        span / if cfg.run { 2.65 } else { 1.34 }
                    };
                    hunt.duration = hunt.duration.clamp(0.18, 0.95);
                    next = Some(Phase::Spring);
                }
            }
            Phase::Spring => {
                // Both the paws and the hips commit at takeoff. A moved
                // target is re-acquired after landing, never magnetised.
                let hunt = &mut self.solo;
                let t;
                let done;
                if hunt.airborne {
                    let (jump, pos, landed) = Pounce::for_toy(
                        hunt.start,
                        hunt.landing,
                        age,
                        hunt.duration,
                        cfg.dash_brake,
                    );
                    brain.flight = Some(jump);
                    at = pos;
                    t = ((age - 0.13) / hunt.duration).clamp(0., 1.);
                    hunt.crouch = smooth(1. - age / 0.085);
                    done = landed;
                } else {
                    t = (age / hunt.duration).min(1.);
                    at = hunt.start.lerp(hunt.landing, smooth(t));
                    hunt.crouch = 1. - smooth(t);
                    running = cfg.run;
                    done = t >= 1.;
                }
                // Only schedule the test here. The displayed paws and
                // clipped canvas are known after the model has been posed.
                paw = smooth((t - 0.72) / 0.28);
                if paw > 0. && !hunt.landed {
                    self.contact.probe = Some(contact::Probe::Hunt { last: t >= 1. });
                }
                if hunt.landed {
                    let since = (age - 0.13 - hunt.duration).max(0.);
                    if hunt.escaped {
                        paw *= 1. - smooth((since - 0.065) / (cfg.dash_brake - 0.065).max(0.04));
                    } else {
                        hug = if hunt.airborne && landing(b.model.size) == Landing::Hug {
                            smooth(since / SETTLE)
                        } else {
                            0.
                        };
                    }
                }
                if done && hunt.landed {
                    brain.flight = None;
                    if !hunt.escaped {
                        hunt.catch_feet = at;
                        next = Some(Phase::Catch);
                    } else {
                        next = Some(Phase::Watch);
                    }
                }
            }
            Phase::Catch | Phase::Swat => {
                let solo = &mut self.solo;
                if phase == Phase::Swat {
                    paw_mask = solo.paw;
                    let t = age / (0.24 + solo.tension * 0.14);
                    solo.swipe = (PI * (t / 0.74).min(1.)).sin();
                    paw = smooth((t - 0.43) / 0.57);
                } else {
                    paw = 1.;
                    let load = if solo.airborne { cfg.dash_brake } else { 0. };
                    if landing(b.model.size) == Landing::Hug {
                        hug = smooth((load + age) / SETTLE) * smooth((HOLD_TIME - age) / DISMOUNT);
                        tilt = self.dir * hug_tilt(age);
                    }
                    aim = self.dir;
                }
                let hold = if landing(b.model.size) == Landing::Pin {
                    0.72
                } else {
                    HOLD_TIME
                };
                if (phase == Phase::Catch && age > hold) || phase == Phase::Swat && paw >= 1. {
                    if phase == Phase::Swat {
                        b.velocity = solo.bat(self.dir, points, cfg);
                    }
                    self.release_point = b.pos;
                    next = Some(Phase::Release);
                }
            }
            Phase::Reconsider => {
                paw = smooth(1. - age / 0.24);
                b.lift *= (-dt * 20.).exp();
                if age >= 0.25 {
                    b.lift = 0.;
                    next = Some(Phase::Notice);
                }
            }
            Phase::Reach => {
                aim = self.dir;
                paw = smooth(age / 0.28);
                if age >= 0.3 {
                    self.fly_time = 0.;
                    next = Some(Phase::Carry);
                }
            }
            Phase::Carry if rally || self.solo.rally.legs > 0 => {
                let remaining = self.mood.push_time(cfg) - age;
                let endless = remaining.is_infinite() && self.pending.is_none();
                let fade = if endless { 1. } else { smooth(remaining / 0.4) };
                paw = 1.;
                self.dir = self.solo.rally.step(b, self.yaw, travel_dt, points, fade);
                aim = self.dir;
                let facing = vec2(self.yaw.sin(), self.yaw.cos() * GROUND_Y).normalize_or_zero();
                at = approach(
                    ground,
                    stand(board, b.pos, facing),
                    travel_dt * points * 2.1,
                );
                if !rally || (!endless && remaining <= 0.) || self.pending.is_some() {
                    b.velocity = Vec2::ZERO;
                    self.release_point = b.pos;
                    next = Some(Phase::Release);
                }
            }
            Phase::Carry => {
                paw = 1.;
                if deliver {
                    // Steer toward the real destination. A smoothed target
                    // crossing the ball on a reversal must not trigger release.
                    self.destination = handoff(b.pos);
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
                let pace = (0.47 + 1.38 * settle) * points;
                let alignment = if deliver {
                    smooth(self.dir.dot(to_goal.normalize_or_zero()) / 0.90)
                } else {
                    1.
                };
                let step = (travel_dt * pace * effort * alignment).min(to_goal.length());
                self.fly_time += step / r;
                b.pos = board.limit(b.pos + self.dir * step, r + 2.);
                b.lift = effort
                    * settle
                    * r
                    * (0.38
                        * (self.fly_time * 0.78)
                            .min(std::f32::consts::PI)
                            .sin()
                            .max(0.));
                at = approach(
                    ground,
                    stand(board, b.pos, self.dir),
                    travel_dt * points * 2.4,
                );
                aim = self.dir;
                // A moving cursor may outrun a delivery. A corner slot is
                // stationary, even across a very wide screen. Never mark a
                // ball as packed before it actually reaches its own slot.
                if dist < 3. {
                    b.lift = 0.;
                    b.velocity = self.dir
                        * if self.solo.target().is_some() {
                            b.pos = self.destination;
                            // Protect this slot as soon as the paws come
                            // off, including the pause to watch the ball.
                            self.solo.park(self.which);
                            0.
                        } else if deliver {
                            // Integrate the same exponential drag as step().
                            // Leave about a quarter-radius gap to the tip,
                            // even with the slipperiest toy setting.
                            let coast = coast_distance * 2.65 / cfg.toy_inertia;
                            (r * 2.).clamp(36., 48.).min(coast + 2.5)
                        } else {
                            (points * 1.4).min(420.)
                        };
                    self.release_point = b.pos;
                    next = Some(Phase::Release);
                }
            }
            Phase::Release => {
                if self.solo.game == Some(Game::Bat) {
                    paw_mask = self.solo.paw;
                }
                paw = smooth(1. - age / 0.2);
                if age > 0.21 {
                    next = Some(Phase::Watch);
                }
            }
            Phase::Watch => {
                if age >= 0.55 {
                    next = Some(
                        if deliver && cfg.toy_invite && (b.pos - mouse).length() < 3.5 * r + 10. {
                            Phase::Offer
                        } else if self.solo.game.is_some() {
                            Phase::Next
                        } else {
                            Phase::Finish
                        },
                    );
                }
            }
            Phase::Offer => {
                // Look from the delivered toy up to the player before
                // calling. Each invitation emits at most one audio edge.
                weight = 1. - smooth(age / 0.3);
                // The call can lift the chin without spinning the torso.
                aim = if self.waiting.weight > 0.12 {
                    Vec2::ZERO
                } else {
                    mouse - ground
                };
                let call = age - 0.27;
                if !cfg.toy_invite || !deliver {
                    next = Some(Phase::Finish);
                } else {
                    if call >= 0. && !brain.called {
                        brain.called = true;
                        brain.invites += 1;
                        brain.sound = cfg.toy_meow;
                    }
                    let span = cfg.say_seconds.min(cfg.toy_wait_s);
                    if cfg.toy_bubble {
                        bubble = smooth(call / 0.13) * smooth((span - call) / 0.26);
                    }
                    brain.call = smooth(call / 0.11) * smooth((0.65 - call) / 0.36);
                    if call >= cfg.toy_wait_s {
                        if brain.invites < self.mood.invitations.min(cfg.toy_tries)
                            && self.mood.rest <= 0.
                        {
                            brain.called = false;
                            next = Some(Phase::Offer);
                        } else if self.mood.rest <= 0.
                            && cfg.toy_fallback
                            && cfg.toy_autoplay
                            && !cfg.follow_enabled
                        {
                            // A solo round breaks the invitation cycle.
                            brain.deliver = false;
                            self.fetching = false;
                            next = Some(Phase::Next);
                        } else {
                            next = Some(Phase::Finish);
                        }
                    }
                }
            }
            Phase::Finish => {
                weight = 1. - smooth(age / 0.52);
                aim = Vec2::ZERO;
                if age > 0.58 {
                    next = Some(Phase::Rest);
                }
            }
            Phase::Rest | Phase::Search | Phase::Next => return,
        }
        if phase == Phase::Catch
            || (phase == Phase::Spring && self.solo.landed && !self.solo.escaped)
        {
            let base = if phase == Phase::Catch {
                self.solo.catch_feet
            } else {
                at
            };
            let target = if phase == Phase::Catch && landing(b.model.size) == Landing::Pin {
                b.pos + pin_placement(self.yaw, r, points).0
            } else {
                hug_ground(base, b.pos, r, hug)
            };
            at = board.stance(target, points);
            aim = self.dir;
        }
        let rate = match phase {
            Phase::Flight => 0.,
            Phase::Notice | Phase::Watch | Phase::Offer => 2.6,
            _ => 4.2,
        } * cfg.turn_rate.sqrt();
        let before = self.yaw;
        self.yaw = brain.turn(before, aim, rate, dt);
        let watch = if matches!(phase, Phase::Turn | Phase::Watch) {
            smooth(age / 0.24) * (1. - smooth(brain.turn_speed.abs() / 2.))
        } else {
            0.
        };
        brain.alert += (watch - brain.alert) * (1. - (-dt * 14.).exp());
        let travel = if matches!(phase, Phase::Catch | Phase::Flight)
            || phase == Phase::Spring && self.solo.airborne
        {
            0.
        } else {
            (at - ground).length() / points
        };
        brain.footwork(
            travel,
            wrap(self.yaw - before),
            dt,
            running,
            phase == Phase::Retreat
                || phase == Phase::Hook
                || (phase == Phase::Carry && rally && self.solo.rally.backwards),
        );
        let visible = b.pos - vec2(0., b.lift);
        let contact = if phase == Phase::Spring && (!self.solo.landed || self.solo.escaped) {
            self.solo.mark
        } else if phase == Phase::Release {
            self.release_point
        } else {
            visible
        };
        let look = if phase == Phase::Offer {
            mouse.lerp(visible, weight)
        } else {
            visible
        };
        let yaw = hug_yaw(self.yaw, self.dir, hug);
        // Once the belly covers the centre the direction to the ball is
        // undefined. Keep the neck aligned with the shoulders as they fold.
        let forward = vec2(yaw.sin(), yaw.cos() * GROUND_Y);
        let toward = (look + vec2(0., (r * 0.9 + b.lift) * weight) - at).lerp(forward * r, hug);
        let gaze =
            (cfg.gaze_enabled && toward.length() > 0.5 && phase != Phase::Flight).then(|| {
                let goal = bearing(toward);
                if phase == Phase::Offer {
                    // Look up for the call, then back at the delivery point.
                    goal * (1. - brain.call * 0.38)
                } else {
                    goal
                }
            });
        self.action = Some(Action {
            ground: at,
            look,
            contact,
            yaw,
            gaze,
            bubble,
            radius: r,
            pose: paw,
            hug,
            pin: self.solo.game == Some(Game::Hunt)
                && landing(b.model.size) == Landing::Pin
                && matches!(phase, Phase::Spring | Phase::Catch | Phase::Release),
            tilt,
            paw_mask,
        });
        if let Some(next) = next {
            if phase == Phase::Carry && next == Phase::Release && deliver {
                self.mood.delivered(cfg);
            }
            if next == Phase::Offer {
                self.waiting.begin(cfg, self.random, self.behavior.invites);
            }
            if next == Phase::Rest {
                let pause = cfg.toy_idle_s * (1. + self.next() * 0.65);
                self.rest(pause);
            } else {
                if next != Phase::Approach {
                    self.behavior.speed = 0.;
                }
                self.enter(next);
            }
        }
    }
}
