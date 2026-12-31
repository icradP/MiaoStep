// SPDX-License-Identifier: AGPL-3.0-only
//! The cat owns one play decision at a time. Perception, committed
//! travel, returning the ball and waiting for the player have separate
//! clocks. Mouse sampling and ball contacts stay in the parent module.
use super::*;
mod lure;
mod search;
mod steps;
use crate::{
    Scene,
    desktop::{portal::Portal, pounce::Pounce},
    pose,
};
pub(super) use lure::Lure;
use std::f32::consts::{PI, TAU};
use steps::{Drive, Tick};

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

    pub(super) fn available(cfg: &Settings) -> bool {
        [Self::Run, Self::Jump, Self::Portal]
            .into_iter()
            .any(|mode| mode.allowed(cfg))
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

fn call_pose(scene: &mut Scene, p: &mut Pose, k: f32, left: bool) {
    if k <= 0. {
        return;
    }
    p.head.y += k * 3.;
    p.head_pitch -= k * 0.13;
    p.head_roll += k * if left { 0.12 } else { -0.12 };
    p.tail_lift += k * 0.18;
    p.eye_happy += k * 0.46;
    scene.render.meow = scene.render.meow.max(k);
}

impl World {
    pub(in crate::desktop) fn perceive(&mut self, scene: &Scene, carried: bool) {
        self.rig = Rig::new(&scene.cats[scene.index], scene.motion.paw_target().z);
        self.appeal.sleeping = scene.motion.effects.sleep > 0.01
            || scene.motion.settings.sleep && scene.motion.sleep_age() >= 0.;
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
        let invitation = std::mem::take(&mut self.behavior.sound);
        let help = std::mem::take(&mut self.appeal.sound);
        (invitation || help).then_some(include_bytes!("invite.wav"))
    }

    pub(in crate::desktop) fn animate(&mut self, scene: &mut Scene, p: &mut Pose) {
        let b = &mut self.behavior;
        let Some(action) = self.action else {
            self.waiting.apply(scene, p);
            if self.appeal.active() {
                call_pose(scene, p, self.appeal.call(), self.random & 1 == 0);
            }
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
        call_pose(scene, p, b.call, b.invites % 2 == 1);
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
        if !searching && self.pending.is_none() && (self.idle_gesture || self.appeal.active()) {
            return false;
        }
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
        if !searching && request.is_none() && !(cfg.toy_fetch && cfg.toy_delivery > 0.) {
            let count = self.balls.iter().filter(|b| board.inside(b.pos)).count();
            if !Game::weights(cfg, count, self.last_game)
                .iter()
                .any(|&(_, weight)| weight > 0.)
            {
                self.rest(next_wait);
                return false;
            }
        }
        if !searching {
            self.yaw = yaw;
        }
        let facing = self.behavior.gaze_yaw.unwrap_or(self.yaw);
        let mut unseen = false;
        let mut best = f32::NEG_INFINITY;
        // Only an actual interest roll or an explicit request may lead
        // to a call. Try other visible toys before asking for help.
        let mut stranded = None;
        for j in 0..self.balls.len() {
            let b = &self.balls[j];
            if !self.behavior.sees(b, ground, self.yaw) {
                unseen |= board.inside(b.pos);
                continue;
            }
            if !board.reachable(ground, b, points) {
                stranded = Some(j);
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
            && let Some(index) = stranded
        {
            self.pending = None;
            self.ask_for_ball(index, ground, self.yaw, points, board, cfg);
            self.rest(next_wait);
            return false;
        }
        if !best.is_finite() && unseen && Chase::available(cfg) {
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
        // An unsolicited visit has no pre-selected game. Get within
        // reach, then inspect the ball and the room around the cat again.
        if cfg.toy_random && request.is_none() {
            self.mind.plan = PlayPlan::Closing;
        } else {
            self.mind.plan = PlayPlan::Ordered;
            self.behavior.deliver =
                request.is_none() && cfg.toy_fetch && self.next() * 100. < cfg.toy_delivery;
            if !self.behavior.deliver && !self.start_solo(cfg, board, mouse, points, request) {
                self.rest(next_wait);
                return false;
            }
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
        if board.ink.enabled() {
            let ball = &self.balls[self.which];
            let mark = match self.phase {
                Phase::Flight => Some(self.behavior.landing),
                Phase::Spring => Some(self.solo.landing),
                Phase::Hook if self.chalk_hook.is_some() => self
                    .chalk_hook
                    .map(|start| start + (self.rescue - self.release_point)),
                Phase::Carry if self.solo.game == Some(Game::Push) => None,
                Phase::Carry
                | Phase::Hook
                | Phase::Reach
                | Phase::Stalk
                | Phase::Swat
                | Phase::Toss => Some(floor(ball.pos, ball.radius)),
                _ => None,
            };
            if mark.is_some_and(|p| !board.ink.clear(ground, p)) {
                self.chalk_stop();
                return;
            }
        }
        // Only the push back to the player samples a new return point.
        // A committed landing, solo game and the final offer stay fixed.
        if matches!(self.phase, Phase::Arrive | Phase::Next) {
            let next = self.next_contact(cfg, ground, points, board, mouse);
            if next == Phase::Notice {
                self.behavior.reassess();
            }
            if next == Phase::Study {
                self.waiting.choice = if cfg.lie && self.next() < 0.23 + 0.48 * self.mind.fatigue()
                {
                    3
                } else {
                    1
                };
            }
            self.enter(next);
        }
        let mouse = *self.behavior.player.get_or_insert(mouse);
        // Tidy can choose a new toy after each delivery. Recheck before
        // every independent approach, also when a rolling ball left view.
        if self.phase == Phase::Search
            || matches!(
                self.phase,
                Phase::Notice | Phase::Turn | Phase::Track | Phase::Align
            ) && !self
                .behavior
                .sees(&self.balls[self.which], ground, self.yaw)
        {
            if matches!(self.phase, Phase::Turn | Phase::Align) {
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
        if phase == Phase::Carry
            && rally
            && self.age >= 1.35
            && self
                .solo
                .rally
                .approaching_end(&self.balls[self.which], points)
        {
            let release = self.finish_leg(cfg, ground, points, board);
            self.solo.rally.release_at_end = Some(release);
        }
        let tick = Tick {
            dt,
            ground,
            points,
            board,
            mouse: board.limit(mouse, 0.),
            cfg,
            r: self.balls[self.which].radius,
        };
        let Some(mut drive) = self.execute(tick, rally) else {
            return;
        };
        if drive.next == Some(Phase::Swat) {
            drive.next = Some(self.strike_kind(cfg, board));
        }
        self.compose(tick, drive, rally);
    }

    // Keep a common footwork clock, shortest-path yaw and gaze across
    // every choice, including switching games while keeping the same toy.
    fn compose(&mut self, tick: Tick, drive: Drive, rally: bool) {
        let Tick {
            dt,
            ground,
            points,
            board,
            mouse,
            cfg,
            r,
        } = tick;
        let Drive {
            mut at,
            mut aim,
            running,
            paw,
            paw_mask,
            hug,
            tilt,
            weight,
            bubble,
            next,
        } = drive;
        let phase = self.phase;
        let brain = &mut self.behavior;
        let b = &self.balls[self.which];
        if phase == Phase::Catch {
            // The same root arrived here in flight. Only the ball's actual
            // travel and the gradual step backwards may move it now.
            let planted = self.solo.landing + (b.pos - self.release_point);
            let target = if self.solo.impact == Landing::Hug {
                let back =
                    b.pos + crate::yarn::stance(self.yaw, r, points, smooth(-self.yaw.cos()));
                planted.lerp(back, 1. - hug)
            } else {
                planted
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
            smooth(self.age / 0.24) * (1. - smooth(brain.turn_speed.abs() / 2.))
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
        let contact = if phase == Phase::Toss {
            visible + vec2(0., r * 0.48 * (1. - paw))
        } else if phase == Phase::Spring && (!self.solo.landed || self.solo.escaped) {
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
        // Look back at a missed ball after the rear feet clear it. A
        // bearing flip above the ball must not turn the neck mid-flight.
        let crossing = phase == Phase::Spring && self.solo.impact == Landing::Overrun;
        let neck = if crossing { 1. } else { hug };
        let toward = (look + vec2(0., (r * 0.9 + b.lift) * weight) - at).lerp(forward * r, neck);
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
                && self.solo.impact == Landing::Pin
                && matches!(phase, Phase::Spring | Phase::Catch | Phase::Release),
            tilt,
            paw_mask,
        });
        if let Some(next) = next {
            self.complete_step(next, cfg);
        }
    }

    fn complete_step(&mut self, next: Phase, cfg: &Settings) {
        let phase = self.phase;
        let deliver = self.behavior.deliver;

        if next == Phase::Watch {
            self.record_contact(cfg);
        }
        if next == Phase::Notice && phase == Phase::Stalk {
            self.epoch = self.epoch.wrapping_add(1);
            self.behavior.reassess();
        }
        if phase == Phase::Carry && next == Phase::Release && deliver {
            self.mood.delivered(cfg);
        }
        if next == Phase::Offer {
            self.waiting.begin(cfg, self.random, self.behavior.invites);
        }
        if next == Phase::Rest {
            self.mind.end();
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
