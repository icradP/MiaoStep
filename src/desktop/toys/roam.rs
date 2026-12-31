// SPDX-License-Identifier: AGPL-3.0-only
//! Brief walks between games. A glance fixes a destination once, so a
//! curious cat never chases the cursor continuously or needs a toy.
use super::*;
use crate::desktop::Pet;
use std::f32::consts::TAU;

#[derive(Default)]
pub(in crate::desktop) struct Roam {
    trip: Option<Trip>,
    cooldown: f32,
    reaction_delay: f32,
    ready: bool,
    after_game: bool,
    glance: Option<f32>,
    previous: Option<Pose>,
}

struct Trip {
    ground: Vec2,
    goal: Vec2,
    look: Vec2,
    yaw: f32,
    speed: f32,
    age: f32,
    pause: f32,
    running: bool,
    watching: bool,
    screen_target: bool,
    gait: Behavior,
}

impl Roam {
    pub(in crate::desktop) fn blocked(&mut self) {
        if let Some(t) = &mut self.trip {
            t.pause = t.pause.max(0.01);
            t.speed = 0.;
            t.watching = false;
        }
    }

    pub(super) fn after_decision(&mut self, walk: bool, cfg: &Settings, u: f32) {
        self.ready = true;
        self.cooldown = if walk {
            0.38 + u * 0.55
        } else {
            cfg.roam_interval * (0.72 + u * 0.64)
        };
        self.after_game = walk;
    }

    pub(in crate::desktop) fn active(&self) -> bool {
        self.trip.is_some()
    }
    pub(in crate::desktop) fn ground(&self) -> Option<Vec2> {
        self.trip.as_ref().map(|t| t.ground)
    }
    pub(in crate::desktop) fn yaw(&self) -> Option<f32> {
        self.trip.as_ref().map(|t| t.yaw)
    }
    pub(in crate::desktop) fn look(&self) -> Option<Vec2> {
        self.trip.as_ref().map(|t| t.look)
    }

    pub(in crate::desktop) fn paused(&self) -> bool {
        self.trip.as_ref().is_some_and(|t| t.pause > 0.)
    }
    pub(in crate::desktop) fn animate(&mut self, p: &mut Pose) {
        let Some(t) = &self.trip else {
            self.previous = Some(*p);
            return;
        };
        t.gait.walk_pose(p);
        if let Some(start) = self.previous {
            *p = start.lerp(p, smooth(t.age / 0.32));
        }
    }
}

// Keep the whole path away from the point of interest, including the
// cursor when a video or a notification on the other side is selected.
fn clearance(a: Vec2, b: Vec2, point: Vec2) -> f32 {
    let d = b - a;
    let u = ((point - a).dot(d) / d.length_squared().max(0.01)).clamp(0., 1.);
    (point - (a + d * u)).length()
}

impl World {
    fn outing(
        &mut self,
        area: Board,
        ground: Vec2,
        mouse: Vec2,
        screen: Option<Vec2>,
        n: f32,
        cfg: &Settings,
    ) -> Option<(Vec2, Option<Vec2>)> {
        let screen = screen.filter(|_| cfg.roam_screen);
        let pick = self.next();
        let target = match cfg.roam_interest {
            1 => None,
            2 if pick < 0.86 => Some(mouse),
            3 => screen,
            0 if pick < 0.49 && screen.is_some() => screen,
            0 if pick < 0.71 && pick > 0.32 => Some(mouse),
            _ => None,
        };
        let pointer_gap = (n * 0.78).max(68.);
        let screen_gap = (n * 1.12).max(cfg.roam_screen_gap);
        let clear = |end: Vec2| {
            (end - ground).length() > n * 0.43
                && (end - mouse).length() >= pointer_gap
                && clearance(ground, end, mouse) >= pointer_gap.min((mouse - ground).length()) - 0.1
        };
        if let Some(mark) = target.filter(|&p| area.inside(p)) {
            let watching_screen = screen == Some(mark);
            let safe = if watching_screen {
                screen_gap
            } else {
                (n * 1.12).max(96.)
            };
            let delta = mark - ground;
            if delta.length() > safe + n * 0.45 {
                let dist = if watching_screen {
                    delta.length() - safe
                } else {
                    (delta.length() - safe).min(n * (1.6 + 2.4 * self.next()))
                };
                let dir = delta.normalize_or_zero();
                let offset = vec2(-dir.y, dir.x) * (n * (self.next() - 0.5) * 0.95);
                let end = area.stance(ground + dir * dist + offset, n);
                if clear(end) && clearance(ground, end, mark) >= safe - 0.1 {
                    return Some((end, Some(mark)));
                }
            }
            if watching_screen {
                // Already close enough, or the route would cross the pointer.
                // Observe from here instead of taking an unrelated detour.
                return None;
            }
        }
        for _ in 0..8 {
            let angle = self.next() * TAU;
            let end = area.stance(
                ground + vec2(angle.cos(), angle.sin()) * (n * (0.86 + 2.15 * self.next())),
                n,
            );
            // A short stroll inside a closed loop is still useful even
            // when the original random stride would end outside it.
            let end = area.ink.limit(ground, end);
            if clear(end)
                && screen.is_none_or(|p| {
                    clearance(ground, end, p) >= screen_gap.min((p - ground).length()) - 0.1
                })
            {
                return Some((end, None));
            }
        }
        None
    }
}

impl Pet {
    pub(in crate::desktop) fn advance_roam(&mut self, input: Input, finished: bool) {
        let motion = &self.scene.motion;
        let cfg = &motion.settings;
        let roam = &mut self.roam;
        let can_watch = cfg.roam_screen
            && cfg.screen_gaze
            && cfg.gaze_enabled
            && matches!(cfg.roam_interest, 0 | 3);
        if !self.parked
            || !cfg.pet_visible
            || !cfg.actions_enabled
            || !cfg.roam_enabled
            || !(cfg.walk || cfg.run || cfg.portal && self.fence.has_other())
            || self.pickup.active()
            || self.pickup.armed()
            || self.toys.held().is_some()
            || self.toys.action.is_some()
            || self.toys.appeal.active()
            || self.portal.is_some()
            || self.fence.traveling()
            || self.parked_press == Some(1)
            || !can_watch && roam.trip.as_ref().is_some_and(|t| t.screen_target)
        {
            *roam = Roam::default();
            return;
        }
        let Some(ground) = self.last_ground else {
            return;
        };
        let n = input.points.max(1.);
        let dt = input.dt.clamp(0.0001, 0.1);
        let mouse = vec2(input.x, input.y);
        let board = Board::desktop(input, self.displays.play_areas());
        let area = if self.fence.enabled() {
            board.activity(self.fence.areas())
        } else {
            board.local(ground)
        };
        let area = area.with_ink(self.chalk.barrier(input, true));
        if finished {
            roam.after_game = true;
            roam.cooldown = 0.35 + self.toys.next() * 0.46;
            roam.ready = true;
        }
        if !roam.ready {
            roam.cooldown = cfg.roam_interval * (0.64 + 0.50 * self.toys.next());
            roam.ready = true;
        }
        // A groom or a stretch can straddle the moment a walk is due.
        // Let the gesture finish without restarting the whole idle timer.
        roam.reaction_delay = (roam.reaction_delay - dt).max(0.);
        if motion.parked_attention() < 0.1 || !motion.ready_for_play() {
            roam.trip = None;
            roam.glance = None;
            roam.cooldown = (roam.cooldown - dt).max(0.35);
            return;
        }
        if roam.trip.is_none() {
            // Keep a possible early departure tied to the live fixation.
            // Losing screen access or switching off gaze cancels it without
            // changing the ordinary walk timer or retaining a screen point.
            let screen = self.focus.motion_point().filter(|_| can_watch);
            roam.glance = screen.map(|_| {
                roam.glance.unwrap_or_else(|| {
                    if roam.reaction_delay <= 0.
                        && (cfg.roam_interest == 3 || self.toys.next() < 0.40)
                    {
                        0.98 + self.toys.next() * 0.22
                    } else {
                        f32::INFINITY
                    }
                }) - dt
            });
            roam.cooldown -= dt;
            let interested = roam.glance.is_some_and(|delay| delay <= 0.);
            if (roam.cooldown > 0. && !interested) || input.buttons != 0 || self.handoff.active() {
                return;
            }
            roam.glance = None;
            // An isolated island has no continuous walking path. Transit
            // uses the ordinary portal rig and locks a legal landing.
            if cfg.portal && self.fence.has_other() {
                let interest = match cfg.roam_interest {
                    3 => screen,
                    2 => Some(mouse),
                    0 => screen.or(Some(mouse)),
                    _ => None,
                };
                let target = interest.filter(|&p| self.fence.remote(p)).or_else(|| {
                    if !(cfg.walk || cfg.run) || self.toys.next() < 0.38 {
                        self.fence.elsewhere(self.toys.next())
                    } else {
                        None
                    }
                });
                if let Some(target) = target
                    && area.ink.clear(ground, target)
                {
                    self.fence.start(ground, target, motion.heading());
                    return;
                }
            }
            if !(cfg.walk || cfg.run) {
                return;
            }
            let Some((goal, watch)) = self.toys.outing(area, ground, mouse, screen, n, cfg) else {
                roam.cooldown = 2.;
                return;
            };
            let viewing = watch.is_some() && watch == screen;
            let running = cfg.run
                && (!cfg.walk
                    || viewing && (goal - ground).length() > 2.5 * n
                    || self.toys.next() < if roam.after_game { 0.5 } else { 0.32 });
            roam.after_game = false;
            roam.trip = Some(Trip {
                ground,
                goal,
                look: watch.unwrap_or(goal),
                yaw: motion.heading(),
                speed: 0.,
                age: 0.,
                pause: 0.,
                running,
                watching: watch.is_some(),
                screen_target: viewing,
                gait: Behavior::default(),
            });
        }

        let t = roam.trip.as_mut().unwrap();
        t.age += dt;
        let via = area.route(ground, t.goal, n);
        let delta = via.unwrap_or(ground) - ground;
        let distance = delta.length();
        let toward = delta.normalize_or_zero();
        let near_mouse = (mouse - ground).length() < n * 0.78 && (mouse - ground).dot(delta) > 0.;
        // Reaching a seam waypoint does not end the outing.
        let done = via.is_none()
            || (t.goal - ground).length() < n * 0.025
            || near_mouse
            || t.pause > 0.
            || t.age * cfg.follow_speed.min(1.) > 6.5;
        let aim = if done && t.watching {
            t.look - ground
        } else if done {
            Vec2::ZERO
        } else {
            delta
        };
        let old = t.yaw;
        t.yaw = t.gait.turn(old, aim, 4.5 * cfg.turn_rate.sqrt(), dt);
        let heading = vec2(t.yaw.sin(), t.yaw.cos() * GROUND_Y).normalize_or_zero();
        let run = t.running && cfg.run || !cfg.walk;
        let pace = if run { 2.12 } else { 0.88 };
        let accel = n * 4.6;
        let desired = if done {
            0.
        } else {
            (n * pace).min((2. * accel * distance).sqrt())
                * smooth((heading.dot(toward) - 0.34) / 0.61)
                * smooth((t.age - 0.09) / 0.27)
        };
        t.speed += (desired - t.speed).clamp(-accel * dt, accel * dt);
        let step = if done {
            0.
        } else {
            (t.speed * dt * cfg.follow_speed).min(distance)
        };
        t.ground = ground + toward * step;
        t.gait.footwork(step / n, wrap(t.yaw - old), dt, run, false);
        if !t.watching {
            t.look = t.goal + heading * (0.5 * n);
        }
        // Let a short stroll finish before autoplay chooses the next
        // ball. Explicit requests, throws and pickup still take priority.
        if self.toys.phase == Phase::Rest && cfg.toys_enabled {
            self.toys.delay = self.toys.delay.max(self.toys.age + 0.35);
        }
        if done {
            t.pause += dt;
            if t.pause >= if t.watching { 1.7 } else { 0.32 } {
                roam.trip = None;
                roam.cooldown = cfg.roam_interval * (0.8 + 0.64 * self.toys.next());
                // Leave some quiet periods long enough to nap.
                if cfg.sleep && self.toys.next() < 0.22 {
                    roam.cooldown = roam.cooldown.max(cfg.sleep_after + 8.);
                }
                // A video keeps changing as soon as sampling resumes.
                // Allow a look from here before another change can lure us.
                roam.reaction_delay = roam.cooldown * 0.65;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::focus::{CELLS, WIDTH};

    #[test]
    fn screen_observation_keeps_the_selected_clearance_and_can_be_gaze_only() {
        let mut world = World::default();
        let mut cfg = Settings {
            roam_interest: 3,
            roam_screen_gap: 240.,
            ..Settings::desktop()
        };
        let area = Board::rect(Vec2::ZERO, vec2(1600., 900.));
        let start = vec2(200., 320.);
        let mark = vec2(1140., 380.);
        let mouse = vec2(710., 720.);
        let (end, look) = world
            .outing(area, start, mouse, Some(mark), 112., &cfg)
            .unwrap();
        assert_eq!(look, Some(mark));
        assert!(clearance(start, end, mark) >= 239.9);
        assert!((mark - end).length() < 255.);
        assert!(
            world
                .outing(area, end, mouse, Some(mark), 112., &cfg)
                .is_none()
        );
        cfg.roam_screen = false;
        for _ in 0..20 {
            let next = world.outing(area, start, mouse, Some(mark), 112., &cfg);
            assert!(next.is_none_or(|(_, target)| target.is_none()));
        }
        assert!(cfg.screen_gaze);
    }

    #[test]
    fn strolling_and_running_share_the_selected_movement_rate() {
        for run in [false, true] {
            for rate in [0.4, 1., 2.] {
                let mut pet = Pet::new();
                let cfg = &mut pet.scene.motion.settings;
                cfg.follow_enabled = false;
                cfg.follow_speed = rate;
                cfg.roam_enabled = true;
                cfg.sleep = false;
                cfg.idle_fx = false;
                pet.sync_tracking();
                let ground = vec2(140., 225.);
                let goal = vec2(850., 225.);
                let input = Input {
                    paint: 1,
                    dt: 1. / 60.,
                    x: 90.,
                    y: 410.,
                    left: 90.,
                    right: 910.,
                    top: 410.,
                    bottom: 130.,
                    points: 110.,
                    scale: 1.,
                    ..Default::default()
                };
                pet.sample(input);
                pet.last_ground = Some(ground);
                let pace = if run { 2.12 } else { 0.88 };
                pet.roam.trip = Some(Trip {
                    ground,
                    goal,
                    look: goal,
                    yaw: std::f32::consts::FRAC_PI_2,
                    speed: 110. * pace,
                    age: 1.,
                    pause: 0.,
                    running: run,
                    watching: false,
                    screen_target: false,
                    gait: Behavior::default(),
                });
                pet.advance_roam(input, false);
                let step = (pet.roam.ground().unwrap() - ground).length();
                assert!(
                    (step - pace * 110. * input.dt * rate).abs() < 0.01,
                    "pace={pace}, rate={rate}, step={step}"
                );
            }
        }
    }

    #[test]
    fn a_changing_region_attracts_one_walk_then_the_cat_watches_from_a_distance() {
        let mut p = Pet::new();
        let cfg = &mut p.scene.motion.settings;
        cfg.follow_enabled = false;
        cfg.toys_enabled = false;
        cfg.roam_enabled = true;
        cfg.roam_interest = 3;
        cfg.roam_interval = 25.;
        cfg.screen_gaze = true;
        cfg.gaze_enabled = true;
        cfg.idle_fx = false;
        cfg.sleep = false;
        p.sync_tracking();
        p.toys.random = 37;
        let display = DisplayRect {
            left: 0.,
            top: 0.,
            right: 960.,
            bottom: 540.,
        };
        let input = Input {
            paint: 1,
            dt: 1. / 30.,
            x: 210.,
            y: 320.,
            left: 210.,
            top: 320.,
            right: 750.,
            bottom: 220.,
            points: 120.,
            scale: 1.,
            ..Default::default()
        };
        let mut grid = [0; CELLS];
        let target = vec2(730., 190.);
        let mut started = false;
        let mut stopped = None;
        for tick in 0..510 {
            p.sample(input);
            if tick % 4 == 0 {
                for y in 16..22 {
                    for x in 70..76 {
                        grid[y * WIDTH + x] ^= 255;
                    }
                }
                p.focus.sample(display, &grid);
            }
            let at = p.last_ground.unwrap();
            assert!((at - target).length() >= input.points * 1.1);
            if p.roam.active() {
                assert!(
                    stopped.is_none(),
                    "a continuous video triggered another walk"
                );
                assert_eq!(p.roam.look(), Some(target));
                started = true;
            } else if started {
                assert!(at.x > 350.);
                stopped.get_or_insert(tick);
            }
        }
        assert!(stopped.is_some_and(|t| t < 330));
    }

    #[test]
    fn a_walk_toward_the_pointer_does_not_follow_it_or_cross_it() {
        let mut w = World {
            random: 37,
            ..Default::default()
        };
        let cfg = Settings {
            roam_interest: 2,
            ..Settings::desktop()
        };
        let area = Board::rect(Vec2::ZERO, vec2(960., 540.));
        let start = vec2(210., 320.);
        let mouse = vec2(780., 230.);
        let (end, look) = w.outing(area, start, mouse, None, 120., &cfg).unwrap();
        assert_eq!(look, Some(mouse));
        assert!(clearance(start, end, mouse) >= 120. * 1.12 - 0.1);
        assert!((end - mouse).length() < (start - mouse).length());
    }
}
