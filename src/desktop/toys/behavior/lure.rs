// SPDX-License-Identifier: AGPL-3.0-only
//! The hand owns the ball. Look and travel aim at the centre of a rapid
//! wobble. Each pounce has a committed target and only touchdown spends
//! an attempt. A new close pass or an actual pause can invite another bout.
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
    Pin,
    Settle,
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
    focus: Vec2,
    intercept: Option<(Vec2, f32)>,
    nearby: bool,
    close_time: f32,
    renewed: bool,
    pause_armed: bool,
    drift: f32,
    time: f32,
    total: f32,
    pub(in crate::desktop::toys) attempts: u8,
    mark: Vec2,
    from: Vec2,
    landing: Vec2,
    pub(in crate::desktop::toys) caught: bool,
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
    pub(in crate::desktop::toys) fn holding(&self) -> bool {
        matches!(self.stage, Stage::Pin | Stage::Settle)
    }
    pub(in crate::desktop::toys) fn finishing(&self) -> bool {
        self.committed()
            || self.holding()
            || (self.stage == Stage::Recover && self.caught && self.time < 0.23)
    }
    fn enter(&mut self, next: Stage) {
        if matches!(next, Stage::Look | Stage::Ready | Stage::Sit) {
            self.intercept = None;
        }
        if next == Stage::Catch {
            self.pause_armed = false;
            self.drift = 0.;
        }
        self.stage = next;
        self.time = 0.;
    }

    fn observe(&mut self, point: Vec2, ground: Vec2, n: f32, dt: f32) -> bool {
        let old = self.previous.replace(point);
        let d = old.map_or(0., |p| (point - p).length());
        if old.is_none() {
            self.focus = point;
        }
        self.quiet = if d < (dt * n * 0.12).max(0.3) {
            self.quiet + dt
        } else {
            0.
        };
        self.focus = self.focus.lerp(
            point,
            1. - (-dt * if self.quiet > 0.08 { 29. } else { 7. }).exp(),
        );
        self.intercept = self
            .intercept
            .and_then(|(p, left)| (left > dt && self.quiet < 0.12).then_some((p, left - dt)));
        self.window += dt;
        if self.path == 0. || self.window > 1.35 || self.quiet > 0.30 {
            self.start = old.unwrap_or(point);
            self.window = dt;
            self.path = 0.;
        }
        // A large sample can be one half of a fast shake. Don't drop it.
        self.path += d;
        self.drift += d;
        if self.drift > n * 0.37 {
            self.pause_armed = true;
        }
        let dist = (point - ground).length();
        if dist > n * 1.18 {
            self.nearby = false;
            self.close_time = 0.;
        } else if dist < n * 0.82 {
            self.close_time += dt;
        } else {
            self.close_time = 0.;
        }
        let close = !self.nearby && self.close_time >= 0.12;
        if close {
            self.nearby = true;
        }
        let stopped = self.pause_armed && self.quiet >= 0.27;
        if stopped {
            self.pause_armed = false;
            self.drift = 0.;
        }
        // A still hand doesn't repeat its cue every time a timer expires.
        if self.stage == Stage::Sit || self.stage == Stage::Uninterested {
            self.renewed |= close || stopped;
            if !self.nearby && self.quiet == 0. {
                self.renewed = false;
            }
        }
        if matches!(self.stage, Stage::Catch | Stage::Pin | Stage::Recover) {
            // A dodge can finish while the cat is still landing. Save a
            // genuine pause for the next bout, but not a passing sample.
            self.renewed = (self.renewed || stopped) && self.quiet > 0.;
        }
        let excess = self.path - (point - self.start).length();
        let shake = self.path > 0.72 * n && excess > (0.27 * n).max(12.) && self.window > 0.065;
        // Passing through the near zone on a straight drag is not a pat.
        shake || stopped || (self.close_time >= 0.18 && self.quiet >= 0.15)
    }

    fn approach(&mut self, point: Vec2, ground: Vec2, board: Board, n: f32, r: f32) -> Vec2 {
        let centre = if self.quiet > 0.10 { point } else { self.focus };
        let delta = centre - ground;
        if self.intercept.is_none()
            && (point - centre).length() > n * 0.72
            && (delta.length() < n * 1.65 || (self.stage == Stage::Travel && self.time > 1.2))
        {
            // A wide circle has an empty centre. Pick a real point on
            // the path and wait there for the next pass. A stopped hand
            // cancels the prediction immediately.
            let range = (point - ground).length() / n;
            let stance = board.stance(
                point - (point - ground).normalize_or_zero() * (r + n * 0.27),
                n,
            );
            self.intercept = Some((stance, (0.95 + range * 0.68).clamp(1.2, 5.5)));
        }
        if let Some((goal, _)) = self.intercept {
            return goal;
        }
        board.stance(centre - delta.normalize_or_zero() * (r + n * 0.38), n)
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
        let point = self.balls[index].pos;
        let radius = self.balls[index].radius;
        let shaking = self.lure.observe(point, ground, n, dt);
        let reachable = board.ink.clear(ground, floor(point, radius));
        let close = (point - ground).length() < n * 0.82 && reachable;
        if self.lure.committed() && !board.ink.clear(ground, self.lure.landing) {
            self.chalk_stop();
            return;
        }
        let fresh = self.lure.stage == Stage::Listening && shaking;
        let again = matches!(self.lure.stage, Stage::Sit | Stage::Uninterested)
            && self.lure.renewed
            && self.lure.time >= 0.52;
        if fresh || again {
            let guaranteed = again || close || self.lure.quiet >= 0.15;
            if cfg.toy_tease_chance <= 0.
                || !guaranteed && self.next() * 100. >= cfg.toy_tease_chance
            {
                self.lure.renewed = false;
                self.lure.enter(Stage::Uninterested);
                return;
            }
            self.yaw = initial_yaw;
            self.behavior.reassess();
            self.behavior.speed = 0.;
            self.lure.renewed = false;
            self.lure.attempts = 0;
            self.lure.total = 0.;
            self.lure.touched = false;
            self.lure.caught = false;
            self.lure.quit_after = if cfg.toy_random && self.next() * 100. < cfg.toy_quit_chance {
                Some(0.27 + 0.64 * self.next())
            } else {
                None
            };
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
        if matches!(self.lure.stage, Stage::Listening | Stage::Uninterested) {
            self.lure.time += dt;
            return;
        }
        // Interest is already decided. Search without spending the
        // player's attempts or the chase budget on an unseen ball.
        if self.lure.stage == Stage::Look {
            if !self.behavior.sees(&self.balls[index], ground, self.yaw) {
                self.scan_step(dt, ground, n, board, cfg);
                return;
            }
            self.behavior.found();
        }
        let distance = (point - ground).length() / n;
        if !self.lure.finishing()
            && !self.lure.sitting()
            && self.behavior.chase.is_none_or(|m| !m.allowed(cfg))
        {
            self.behavior.chase = Chase::choose(cfg, distance, self.next());
            if self.behavior.chase.is_none() {
                self.lure.enter(Stage::Sit);
            }
        }
        // Only after a real attempt may a rapidly retreating hand and
        // fatigue make the cat sit out the next try. Never spend a throw.
        let tired = self.lure.stage == Stage::Recover
            && self.lure.time <= 0.
            && !self.lure.caught
            && self.lure.attempts > 0
            && cfg.toy_random
            && self.lure.quiet < 0.1
            && distance > 1.5
            && self.next() < self.mind.fatigue() * cfg.toy_quit_chance * 0.01;
        if tired {
            self.lure.max_tries = self.lure.attempts;
        }
        let brain = &mut self.behavior;
        let game = &mut self.lure;
        brain.rise += dt;
        game.time += dt;
        game.total += dt;
        self.solo.crouch = 0.;
        self.solo.wiggle = 0.;
        let out_of_time = game.total >= cfg.toy_tease_seconds.min(game.patience);
        if game.attempts > 0 && out_of_time && matches!(game.stage, Stage::Look | Stage::Travel) {
            game.enter(Stage::Sit);
        }
        let t = game.time;
        let to_ball = point + vec2(0., 0.9 * radius) - ground;
        let focus = game.focus + vec2(0., 0.9 * radius) - ground;
        let mut aim = focus;
        let mut pos = ground;
        let mut contact = point;
        let mut reach = 0.;
        let mut hug = 0.;
        let mut tilt = Vec2::ZERO;
        let grip = self.rig.grip(radius, n);
        let on_ball = (point - game.mark).length() <= radius * 0.94;
        let held = self.grab.is_some();
        let mut run = false;
        let mut next = None;
        match game.stage {
            Stage::Look => {
                if t < 0.16 {
                    aim = Vec2::ZERO;
                }
                let heading = bearing(focus);
                let seen = wrap(heading - brain.gaze_yaw.unwrap_or(self.yaw)).abs() < 1.0;
                let aligned = wrap(heading - self.yaw).abs() < 0.72;
                // Brief changes of bearing decay attention, they don't
                // restart a full observation interval on every mouse event.
                brain.fixated =
                    (brain.fixated + if seen && aligned { dt } else { -dt * 0.4 }).max(0.);
                let watch = if cfg.toy_watch {
                    cfg.toy_watch_s.min(0.42)
                } else {
                    0.05
                };
                if t > 0.39
                    && seen
                    && aligned
                    && (brain.fixated >= watch || t > 0.65 + watch || close || game.quiet > 0.25)
                {
                    game.from = ground;
                    game.landing = game.approach(point, ground, board, n, radius);
                    if distance <= 0.96 && reachable {
                        game.mark = point;
                        next = Some(Stage::Ready);
                    } else {
                        next = Some(Stage::Travel);
                    }
                }
            }
            Stage::Travel => {
                // Retarget every walking stride. Only an airborne target
                // is immutable. Upgrade the gait when a long chase stalls.
                let mut mode = brain.chase.unwrap_or_default();
                if t > 0.52 && distance > 2.6 {
                    if distance > 5.0 && Chase::Portal.allowed(cfg) {
                        mode = Chase::Portal;
                    } else if Chase::Jump.allowed(cfg) {
                        mode = Chase::Jump;
                    } else if Chase::Run.allowed(cfg) {
                        mode = Chase::Run;
                    }
                    brain.chase = Some(mode);
                }
                let goal = game.approach(point, ground, board, n, radius);
                let goal = if mode.can_launch(cfg, (goal - ground).length(), n)
                    && board.ink.clear(ground, goal)
                {
                    goal
                } else if let Some(via) = board.route(ground, goal, n) {
                    via
                } else {
                    game.enter(Stage::Sit);
                    brain.speed = 0.;
                    return;
                };
                if t < dt * 1.5 {
                    game.landing = goal;
                }
                let error = goal - game.landing;
                let retarget = (n * 3.8 + error.length() * 4.) * dt;
                game.landing += error.normalize_or_zero() * error.length().min(retarget);
                let remaining = game.landing - ground;
                let span = remaining.length();
                aim = if span > 0.05 * n { remaining } else { focus };
                let turn = wrap(bearing(aim) - self.yaw).abs();
                if distance < 0.94 && reachable {
                    game.mark = point;
                    next = Some(Stage::Ready);
                } else if game.attempts > 0 && game.quit_after.is_some_and(|delay| t >= delay) {
                    next = Some(Stage::Sit);
                } else if mode.can_launch(cfg, span, n)
                    && span > n * 0.34
                    && board.ink.clear(ground, game.landing)
                {
                    if turn < 0.32 || t > 0.85 {
                        game.from = ground;
                        game.landing = mode.landing(cfg, ground, game.landing, n);
                        if mode == Chase::Portal {
                            self.portal = Some(Portal::for_toy(ground, game.landing));
                        }
                        game.duration =
                            Chase::jump_duration(cfg, (game.landing - ground).length(), n);
                        next = Some(Stage::Flight);
                    }
                } else {
                    run = mode == Chase::Run || Chase::Run.allowed(cfg);
                    let pace = if run {
                        3.1 + smooth((distance - 2.) / 5.) * 1.45
                    } else {
                        1.38 + smooth((distance - 2.) / 5.) * 0.48
                    };
                    let alignment = smooth(1. - turn / 1.48);
                    let speed = (pace * n).min(0.55 * n + span * 5.) * alignment;
                    brain.speed += (speed - brain.speed).clamp(-dt * n * 11., dt * n * 7.);
                    pos += remaining.normalize_or_zero()
                        * (brain.speed * dt * cfg.follow_speed).min(span);
                }
            }
            Stage::Flight => {
                aim = game.landing - game.from;
                let (at, done) = steps::transit(
                    &mut self.portal,
                    &mut brain.flight,
                    game.from,
                    game.landing,
                    t,
                    game.duration,
                    cfg.dash_brake,
                    n,
                );
                pos = at;
                if done {
                    brain.speed = 0.;
                    if (point - pos).length() <= n * 0.98
                        && board.ink.clear(pos, floor(point, radius))
                    {
                        game.mark = point;
                        next = Some(Stage::Ready);
                    } else {
                        game.landing = game.approach(point, pos, board, n, radius);
                        next = Some(Stage::Travel);
                    }
                }
            }
            Stage::Ready => {
                // Reserve a point the ball actually passed through within
                // reach. A fast dodge is a miss, not a cancelled attempt.
                if distance < 1. && (game.quiet > 0.09 || (point - game.mark).length() < n * 0.22) {
                    game.mark = point;
                }
                aim = game.mark + vec2(0., radius * 0.9) - ground;
                let angle = bearing(aim);
                let aligned = wrap(angle - self.yaw).abs() < 0.36;
                let pause = if game.quiet > 0.1 || distance < 0.55 {
                    0.14
                } else {
                    0.23
                };
                self.solo.crouch = 0.68 * smooth(t / pause);
                self.solo.wiggle = 0.52 * (22. * t).sin() * self.solo.crouch;
                if t >= pause && (aligned || t > 0.88) {
                    game.from = ground;
                    let offset = if grip == Landing::Pin {
                        pin_placement(angle, radius, n).0
                    } else {
                        crate::yarn::stance(angle, radius, n, smooth(-angle.cos()))
                    };
                    game.landing = board.stance(game.mark + offset, n);
                    let span = (game.landing - ground).length() / n;
                    game.jump = cfg.toy_tease_pounce;
                    game.duration = (0.16 + 0.18 * span).clamp(0.16, 0.36);
                    if !game.jump {
                        game.duration = game.duration.max(1.5 * span / (3.12 * cfg.follow_speed));
                    }
                    game.touched = false;
                    game.caught = false;
                    next = Some(
                        if board.ink.clear(ground, game.landing)
                            && board.ink.clear(ground, floor(game.mark, radius))
                        {
                            Stage::Catch
                        } else {
                            Stage::Sit
                        },
                    );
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
                if game.caught && held && on_ball {
                    contact = point;
                }
                if reach > 0. && !game.touched && !game.caught && on_ball {
                    self.contact.probe = Some(contact::Probe::Lure);
                }
                if progress >= 1. && !game.touched {
                    game.touched = true;
                    game.attempts += 1;
                }
                if done {
                    brain.flight = None;
                    // The last pair of toes is measured after painting.
                    next = Some(Stage::Pin);
                }
            }
            Stage::Pin => {
                // The hand owns the ball for as long as it is down. Do not
                // spend a timer, slide the body or turn toward a departing hand.
                aim = floor(game.mark, radius) - game.from;
                reach = 1.;
                contact = self.action.map_or(game.mark, |a| a.contact);
                if !game.caught || !on_ball || self.fetching {
                    next = Some(Stage::Recover);
                } else if held {
                    contact = point;
                } else {
                    let target = board.stance(floor(game.mark, radius), n);
                    let aligned = self.rig.aligned(target, point, radius, n);
                    if grip == Landing::Hug && aligned && game.jump {
                        // Keep the original aim. A small wobble is absorbed
                        // by the paws, a larger one can slip past the belly.
                        game.landing = ground;
                        next = Some(Stage::Settle);
                    } else {
                        if game.jump && (grip == Landing::Deflect || !aligned) {
                            self.contact.probe = Some(contact::Probe::Slip);
                        }
                        next = Some(Stage::Recover);
                    }
                }
            }
            Stage::Settle => {
                // Roll forward from the actual planted toes on mouse-up.
                // Come back off the sphere on the same continuous path.
                aim = floor(game.mark, radius) - game.from;
                let transfer = 0.34;
                let age = t - transfer;
                let load = smooth(t / transfer) * smooth((HOLD_TIME - age) / DISMOUNT);
                let target = board.stance(floor(game.mark, radius), n);
                pos = game.landing.lerp(target, load);
                hug = load;
                reach = 1.;
                tilt = aim.normalize_or_zero() * hug_tilt(age);
                if age >= HOLD_TIME {
                    next = Some(Stage::Recover);
                }
            }
            Stage::Recover => {
                if game.touched {
                    contact = self.action.map_or(game.mark, |a| a.contact);
                    reach = smooth(1. - t / 0.22);
                    aim = (floor(game.mark, radius) - game.from).lerp(focus, 1. - reach);
                }
                if t > 0.64 {
                    if game.caught
                        || out_of_time
                        || game.attempts >= cfg.toy_tease_tries.min(game.max_tries)
                    {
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
        let step = if game.committed() || hug > 0. {
            0.
        } else {
            (pos - ground).length() / n
        };
        brain.footwork(step, wrap(self.yaw - before), dt, run, false);
        let yaw = hug_yaw(self.yaw, aim, hug);
        self.action = Some(Action {
            ground: pos,
            look: point,
            contact,
            yaw,
            radius,
            pose: reach,
            gaze: cfg.gaze_enabled.then(|| {
                if hug > 0. {
                    yaw
                } else if matches!(game.stage, Stage::Look | Stage::Travel) {
                    bearing(focus)
                } else {
                    bearing(to_ball)
                }
            }),
            bubble: 0.,
            paw_mask: 3,
            hug,
            pin: grip == Landing::Pin,
            tilt,
        });
        if let Some(stage) = next {
            if stage != Stage::Travel {
                brain.speed = 0.;
            }
            if stage == Stage::Sit {
                game.drift = 0.;
                game.renewed &= !game.caught && game.quiet >= 0.27;
                game.pause_armed = game.quiet < 0.14;
                game.close_time = 0.;
                game.nearby = (point - pos).length() < n * 1.05;
            }
            game.enter(stage);
        }
        // On release, finish any committed flight before handing control
        // back to the normal fetch state. Its throw target is independent.
        if self.grab.is_none() && !game.finishing() {
            *game = Default::default();
            brain.chase = None;
            brain.fixated = 0.;
            brain.from = Vec2::ZERO;
            brain.landing = Vec2::ZERO;
            self.solo = Default::default();
        }
    }
}
