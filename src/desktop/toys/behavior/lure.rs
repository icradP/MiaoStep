// SPDX-License-Identifier: AGPL-3.0-only
//! A toy held by the player stays in the player's hand. Notice a reversal
//! or loop, make one interest decision per grip and pursue short, fixed
//! targets. Losing interest is terminal until the next grip.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Listening,
    Uninterested,
    Look,
    Travel,
    Flight,
    Ready,
    Catch,
    Recover,
    Sit,
}

#[derive(Default)]
pub(in crate::desktop::toys) struct Lure {
    stage: Stage,
    previous: Option<Vec2>,
    start: Vec2,
    path: f32,
    quiet: f32,
    window: f32,
    time: f32,
    total: f32,
    pub(in crate::desktop::toys) attempts: u8,
    mark: Vec2,
    from: Vec2,
    landing: Vec2,
    caught: bool,
    touched: bool,
    jump: bool,
    duration: f32,
    patience: f32,
    max_tries: u8,
    quit_after: Option<f32>,
}
impl Lure {
    pub(in crate::desktop::toys) fn sitting(&self) -> bool {
        self.stage == Stage::Sit
    }
    pub(in crate::desktop::toys) fn committed(&self) -> bool {
        matches!(self.stage, Stage::Flight | Stage::Catch)
    }
    fn enter(&mut self, next: Stage) {
        self.stage = next;
        self.time = 0.;
    }

    fn wiggle(&mut self, point: Vec2, size: f32, dt: f32) -> bool {
        let old = self.previous.replace(point).unwrap_or(point);
        let d = (point - old).length();
        self.quiet = if d < 0.3 { self.quiet + dt } else { 0. };
        self.window += dt;
        if self.path == 0. || self.window > 1.35 || self.quiet > 0.28 || d > 1.6 * size {
            self.start = old;
            self.window = dt;
            self.path = 0.;
        }
        self.path += d;
        // Direct motion adds equal path length and displacement. A
        // deliberate back-and-forth stroke or a circle adds excess travel.
        let excess = self.path - (point - self.start).length();
        self.path > 0.72 * size && excess > (0.27 * size).max(12.) && self.window > 0.065
    }
}

impl World {
    pub(in crate::desktop::toys) fn tease(
        &mut self,
        index: usize,
        dt: f32,
        ground: Vec2,
        initial_yaw: f32,
        n: f32,
        board: Board,
        cfg: &Settings,
    ) {
        // Only read the held ball. Even a successful catch cannot move it,
        // replace its throw velocity or transfer the grab to a second ball.
        let point = self.balls[index].pos;
        let radius = self.balls[index].radius;
        if self.lure.stage == Stage::Listening {
            if !self.lure.wiggle(point, n, dt) {
                return;
            }
            if self.next() * 100. >= cfg.toy_tease_chance {
                self.lure.enter(Stage::Uninterested);
                return;
            }
            self.yaw = initial_yaw;
            if cfg.toy_random && self.next() * 100. < cfg.toy_quit_chance {
                self.lure.quit_after = Some(0.27 + 0.64 * self.next());
            }
            self.lure.max_tries = if cfg.toy_random && cfg.toy_varied_counts {
                super::super::mood::Mood::count(cfg.toy_tease_tries, self.next())
            } else {
                cfg.toy_tease_tries
            };
            self.lure.patience = if cfg.toy_random && cfg.toy_varied_duration {
                cfg.toy_tease_seconds * (0.55 + 0.45 * self.next())
            } else {
                cfg.toy_tease_seconds
            };
            self.which = index;
            self.lure.enter(Stage::Look);
        }
        if self.lure.stage == Stage::Uninterested {
            return;
        }
        if self.lure.stage == Stage::Look && self.behavior.chase.is_none() {
            self.behavior.chase = Chase::choose(cfg, (point - ground).length() / n, self.next());
            if self.behavior.chase.is_none() {
                self.lure.enter(Stage::Sit);
            }
        }
        let brain = &mut self.behavior;
        let game = &mut self.lure;
        brain.rise += dt;
        game.time += dt;
        game.total += dt;
        self.solo.crouch = 0.;
        self.solo.wiggle = 0.;
        self.solo.impact = (self.solo.impact - dt * 1000. / cfg.impact_ms).max(0.);
        let out_of_time = game.total >= cfg.toy_tease_seconds.min(game.patience);
        if !game.committed()
            && !game.sitting()
            && (out_of_time || brain.chase.is_some_and(|mode| !mode.allowed(cfg)))
        {
            game.enter(Stage::Sit);
        }
        let t = game.time;
        let to_ball = point + vec2(0., 0.9 * radius) - ground;
        let mut aim = to_ball;
        let mut pos = ground;
        let mut contact = point;
        let mut reach = 0.;
        let mut hug = 0.;
        let mut run = false;
        let mut next = None;
        match game.stage {
            Stage::Look => {
                if t < 0.25 {
                    aim = Vec2::ZERO;
                }
                let heading = bearing(to_ball);
                let seen = !cfg.toy_watch
                    || !cfg.gaze_enabled
                    || wrap(heading - brain.gaze_yaw.unwrap_or(self.yaw)).abs() < 0.85;
                let aligned = wrap(heading - self.yaw).abs() < 0.58;
                brain.fixated = if seen && aligned {
                    brain.fixated + dt
                } else {
                    0.
                };
                let watch = if cfg.toy_watch {
                    cfg.toy_watch_s.min(0.48)
                } else {
                    0.05
                };
                if t > 0.5 && brain.fixated >= watch {
                    game.attempts += 1;
                    game.from = ground;
                    let d = (point - ground).normalize_or_zero();
                    // Stop short, then reassess before the last paw reach.
                    game.landing = board.stance(point - d * (radius + n * 0.39), n);
                    next = Some(if to_ball.length() <= 0.85 * n {
                        Stage::Ready
                    } else {
                        Stage::Travel
                    });
                } else if t > 2.35 {
                    next = Some(Stage::Sit);
                }
            }
            Stage::Travel => {
                // A short, bounded correction on foot follows a wobble.
                // Committed jumps and portals never chase a moving target.
                if matches!(brain.chase, Some(Chase::Run | Chase::Walk)) && t < 1.25 {
                    let goal = board.stance(
                        point - (point - ground).normalize_or_zero() * (radius + 0.39 * n),
                        n,
                    );
                    let error = goal - game.landing;
                    game.landing += error.normalize_or_zero() * error.length().min(dt * n * 0.6);
                }
                let remaining = game.landing - ground;
                let distance = remaining.length();
                let mode = brain.chase.unwrap_or_default();
                aim = remaining;
                let error = wrap(bearing(aim) - self.yaw).abs();
                if game.quit_after.is_some_and(|delay| t >= delay) {
                    next = Some(Stage::Sit);
                } else if distance < 2. || t > 3.0 {
                    next = Some(Stage::Ready);
                } else if matches!(mode, Chase::Jump | Chase::Portal) && distance > 0.45 * n {
                    if error < 0.27 {
                        game.from = ground;
                        if mode == Chase::Portal {
                            self.portal = Some(Portal::for_toy(ground, game.landing));
                        }
                        game.duration = (distance / n / 6. / cfg.dash_speed).clamp(0.22, 0.62);
                        next = Some(Stage::Flight);
                    }
                } else {
                    run = mode == Chase::Run && distance > 0.42 * n;
                    let pace = if run { 3.1 } else { 1.32 };
                    let want =
                        (pace * n).min(0.32 * n + distance * 4.8) * smooth(1. - error / 1.12);
                    brain.speed += (want - brain.speed).clamp(-dt * n * 11., dt * n * 7.);
                    pos += remaining.normalize_or_zero() * (brain.speed * dt).min(distance);
                }
            }
            Stage::Flight => {
                aim = game.landing - game.from;
                let done;
                if let Some(portal) = &mut self.portal {
                    let frame = portal.toy_step(t, game.landing, n);
                    pos = frame.unwrap_or(game.landing);
                    done = frame.is_none();
                } else {
                    let (jump, at, landed) =
                        Pounce::for_toy(game.from, game.landing, t, game.duration, cfg.dash_brake);
                    brain.flight = Some(jump);
                    pos = at;
                    done = landed;
                }
                if done {
                    self.portal = None;
                    brain.flight = None;
                    next = Some(Stage::Ready);
                }
            }
            Stage::Ready => {
                let angle = bearing(to_ball);
                let aligned = wrap(angle - self.yaw).abs() < 0.34;
                if to_ball.length() > 0.98 * n || t > 1.05 {
                    game.caught = false;
                    next = Some(Stage::Recover);
                } else {
                    self.solo.crouch = 0.65 * smooth(t / 0.21);
                    self.solo.wiggle = 0.6 * (22. * t).sin() * self.solo.crouch;
                    if t > 0.25 && aligned {
                        game.from = ground;
                        game.mark = point;
                        game.landing = board.stance(
                            point + crate::yarn::stance(angle, radius, n, smooth(-angle.cos())),
                            n,
                        );
                        let span = (game.landing - ground).length() / n;
                        game.jump = Chase::Jump.allowed(cfg) && span > 0.19;
                        game.duration = (0.17 + 0.18 * span).clamp(0.18, 0.36);
                        game.touched = false;
                        game.caught = false;
                        next = Some(Stage::Catch);
                    }
                }
            }
            Stage::Catch => {
                contact = game.mark;
                aim = game.mark + vec2(0., 0.9 * radius) - game.from;
                let progress;
                let done;
                if game.jump {
                    let (jump, at, landed) =
                        Pounce::for_toy(game.from, game.landing, t, game.duration, cfg.dash_brake);
                    brain.flight = Some(jump);
                    pos = at;
                    progress = ((t - 0.13) / game.duration).clamp(0., 1.);
                    done = landed;
                } else {
                    progress = (t / game.duration).min(1.);
                    pos = game.from.lerp(game.landing, smooth(progress));
                    self.solo.crouch = 0.65 * (1. - progress);
                    done = progress >= 1.;
                }
                reach = smooth((progress - 0.42) / 0.58);
                if progress >= 1. && !game.touched {
                    game.touched = true;
                    let pad = game.landing
                        - crate::yarn::stance(self.yaw, radius, n, smooth(-self.yaw.cos()));
                    game.caught = (point - game.mark).length() < radius * 1.35
                        && (point - pad).length() < radius * 1.6;
                    if cfg.strike_enabled && cfg.impact_fx {
                        self.solo.impact = 1.;
                    }
                }
                if done {
                    brain.flight = None;
                    next = Some(Stage::Recover);
                }
            }
            Stage::Recover => {
                contact = game.mark;
                if game.touched {
                    let held = game.caught && (point - game.mark).length() < radius * 1.35;
                    let wait = if held { 0.38 } else { 0. };
                    reach = smooth(1. - (t - wait) / 0.22);
                    hug = if held { smooth(t / 0.16) * reach } else { 0. };
                }
                if t > 0.64 {
                    if game.caught || game.attempts >= cfg.toy_tease_tries.min(game.max_tries) {
                        next = Some(Stage::Sit);
                    } else {
                        brain.chase = None;
                        brain.fixated = 0.;
                        game.touched = false;
                        next = Some(Stage::Look);
                    }
                }
            }
            Stage::Sit => {
                aim = Vec2::ZERO;
            }
            Stage::Listening | Stage::Uninterested => return,
        }
        let before = self.yaw;
        self.yaw = brain.turn(before, aim, 4.1 * cfg.turn_rate.sqrt(), dt);
        let step = if game.committed() {
            0.
        } else {
            (pos - ground).length() / n
        };
        brain.footwork(step, wrap(self.yaw - before), dt, run, false);
        self.action = Some(Action {
            ground: pos,
            look: point,
            contact,
            yaw: self.yaw,
            radius,
            pose: reach,
            gaze: cfg.gaze_enabled.then(|| bearing(to_ball)),
            bubble: 0.,
            paw_mask: 3,
            hug,
        });
        if let Some(stage) = next {
            if stage != Stage::Travel {
                brain.speed = 0.;
            }
            game.enter(stage);
        }
        // On release, finish any committed flight before handing control
        // back to the normal fetch state. Its throw target is independent.
        if self.grab.is_none() && !game.committed() {
            *game = Default::default();
            brain.chase = None;
            brain.fixated = 0.;
            brain.from = Vec2::ZERO;
            brain.landing = Vec2::ZERO;
            self.solo = Default::default();
        }
    }
}
