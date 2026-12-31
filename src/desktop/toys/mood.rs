// SPDX-License-Identifier: AGPL-3.0-only
//! Draw intentions once per round, independently of the rendering rate.
//! A new grip may interrupt the current action but not reset fatigue.
use super::*;

#[derive(Default)]
pub(super) struct Mood {
    pub rest: f32,
    remaining: u8,
    quiet: f32,
    planned: bool,
    delivery_planned: bool,
    abandon_at: Option<f32>,
    keep_at: Option<f32>,
    time_roll: f32,
    pub invitations: u8,
}

impl Mood {
    pub fn reset_round(&mut self) {
        self.planned = false;
        self.delivery_planned = false;
        self.abandon_at = None;
        self.keep_at = None;
    }

    pub fn advance(&mut self, cfg: &Settings, dt: f32, idle: bool) {
        if !cfg.toy_random || cfg.follow_enabled {
            *self = Self::default();
            return;
        }
        if idle {
            self.rest = (self.rest - dt).max(0.);
            self.quiet += dt;
            if self.quiet > cfg.toy_rest_seconds.max(8.) {
                self.remaining = 0;
            }
        } else {
            self.quiet = 0.;
        }
    }
    pub fn count(cap: u8, roll: f32) -> u8 {
        (1 + (roll * cap as f32) as u8).min(cap).max(1)
    }
    pub fn push_time(&self, cfg: &Settings) -> f32 {
        if cfg.toy_random && cfg.toy_varied_duration {
            let multiplier = if cfg.toy_push_forever {
                0.85 + 1.65 * self.time_roll
            } else {
                0.48 + 0.52 * self.time_roll
            };
            (cfg.toy_push_seconds * multiplier).max(2.)
        } else if cfg.toy_push_forever {
            f32::INFINITY
        } else {
            cfg.toy_push_seconds
        }
    }
    pub fn delivered(&mut self, cfg: &Settings) {
        if cfg.toy_random && !cfg.follow_enabled && self.remaining > 0 {
            self.remaining -= 1;
            if self.remaining == 0 {
                self.rest = cfg.toy_rest_seconds;
            }
        }
    }
}

impl World {
    pub(super) fn consider_play(&mut self, cfg: &Settings, board: Board, mouse: Vec2, n: f32) {
        if cfg.follow_enabled || !cfg.toy_random {
            self.mood.invitations = cfg.toy_tries;
            return;
        }
        if !self.mood.planned {
            self.mood.planned = true;
            self.mood.time_roll = self.next();
            self.mood.invitations = if cfg.toy_varied_counts {
                Mood::count(cfg.toy_tries, self.next())
            } else {
                cfg.toy_tries
            };
            // Deciding to rest must never leave a half-packed corner.
            if self.solo.game != Some(Game::Tidy) && self.next() * 100. < cfg.toy_quit_chance {
                self.mood.abandon_at = Some(0.23 + 0.70 * self.next());
            }
        }
        if self.behavior.deliver && !self.mood.delivery_planned {
            self.mood.delivery_planned = true;
            if self.mood.remaining == 0 {
                self.mood.remaining = if cfg.toy_varied_counts {
                    Mood::count(cfg.toy_fetch_rounds, self.next())
                } else {
                    cfg.toy_fetch_rounds
                };
            }
            if cfg.toy_autoplay && self.next() * 100. < cfg.toy_keep_chance {
                self.mood.keep_at = Some(0.25 + 0.46 * self.next());
            }
        }
        if self.phase == Phase::Approach
            && let Some(after) = self.mood.abandon_at
        {
            let close = (self.balls[self.which].pos - self.action.map_or(mouse, |a| a.ground))
                .length()
                < n * 0.43;
            if self.age >= after || close {
                self.mood.rest = cfg.toy_rest_seconds;
                self.mood.remaining = 0;
                self.mood.abandon_at = None;
                self.enter(Phase::Finish);
            }
        }
        if self.phase == Phase::Carry
            && self.behavior.deliver
            && let Some(fraction) = self.mood.keep_at
        {
            let ball = &self.balls[self.which];
            let moved = self.fly_time * ball.radius;
            let left = (ball.pos - self.destination).length();
            if moved > n * 0.18 && moved >= (moved + left) * fraction && left > ball.radius * 1.4 {
                self.mood.keep_at = None;
                // Stay on the same ball for the change of plan. A push
                // can turn under planted paws. Other games need a release.
                let game = Game::pick(cfg, 1, self.last_game, self.next());
                if game.is_some() && self.start_solo(cfg, board, mouse, n, game) {
                    self.behavior.deliver = false;
                    self.fetching = false;
                    self.fly_time = 0.;
                    if self.solo.game == Some(Game::Push) && cfg.toy_push_loop {
                        self.enter(Phase::Carry);
                    } else {
                        self.behavior.reassess();
                        self.enter(Phase::Reconsider);
                    }
                }
            }
        }
    }
}
