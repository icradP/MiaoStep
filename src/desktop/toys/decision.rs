// SPDX-License-Identifier: AGPL-3.0-only
//! Choose at a physical boundary, never while a foot is in the air or the
//! player has the toy. The policy returns intentions, never world positions.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PlayPlan {
    #[default]
    Free,
    Closing,
    Playing,
    Ordered,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice {
    Play(Game),
    Deliver,
    Repeat,
    Switch(usize),
    Study,
    Settle,
}

#[derive(Default)]
pub(super) struct Mind {
    pub plan: PlayPlan,
    contacts: u8,
    switches: u8,
    studied: bool,
    pub watch_seconds: f32,
    pub pause_seconds: f32,
    // These survive a short pause. Resting recovers the energy spent moving.
    fatigue: f32,
    screen: f32,
    low: bool,
    pub finished: bool,
}

// Every weight is conditional on the current scene. An empty set is safe:
// it never revives a disabled action as a fallback.
pub(super) fn choose<T: Copy>(options: &[(T, f32)], draw: f32) -> Option<T> {
    let total = options.iter().map(|(_, w)| w.max(0.)).sum::<f32>();
    let mut roll = draw * total;
    for &(item, w) in options {
        if w > 0. {
            if roll < w {
                return Some(item);
            }
            roll -= w;
        }
    }
    None
}

impl Mind {
    pub fn reset(&mut self) {
        *self = Self {
            fatigue: self.fatigue,
            screen: self.screen,
            low: self.low,
            finished: self.finished,
            ..Self::default()
        };
    }

    pub fn fatigue(&self) -> f32 {
        self.fatigue
    }

    pub fn sense(&mut self, dt: f32, low: bool, screen: bool, effort: f32) {
        self.screen = if screen {
            1.
        } else {
            (self.screen - dt * 0.15).max(0.)
        };
        self.low = low;
        let change = if effort > 0. {
            effort / 36.
        } else if low {
            -0.095
        } else {
            -0.036
        };
        self.fatigue = (self.fatigue + dt * change).clamp(0., 1.);
    }

    pub fn end(&mut self) {
        self.finished = true;
        self.plan = PlayPlan::Free;
    }
}

/// All measurements refer to one frame of the object the cat is actually
/// looking at. Distances and speeds are in cat canvases, independent of DPI.
#[derive(Clone, Copy)]
struct Situation {
    speed: f32,
    distance: f32,
    room: f32,
    catchable: bool,
    other: Option<usize>,
    count: usize,
    seen: bool,
    missed: bool,
}

impl World {
    fn situation(&self, feet: Vec2, n: f32, board: Board) -> Situation {
        let b = &self.balls[self.which];
        let mut count = 0;
        let mut other = None;
        let mut score = f32::NEG_INFINITY;
        for (i, toy) in self.balls.iter().enumerate() {
            if !board.inside(toy.pos) || self.solo.parked(i) {
                continue;
            }
            count += 1;
            if i == self.which || !self.behavior.sees(toy, feet, self.yaw) {
                continue;
            }
            let interest =
                (toy.velocity.length() / n).min(2.) - (toy.pos - feet).length() / n * 0.12;
            if interest > score {
                other = Some(i);
                score = interest;
            }
        }
        let away = (feet - b.pos).normalize_or_zero();
        let back = board.ink.limit(feet, board.stance(feet + away * n, n));
        Situation {
            speed: b.velocity.length() / n,
            distance: (b.pos - feet).length() / n,
            room: ((back - feet).dot(away) / n).clamp(0., 1.),
            catchable: self.rig.grip(b.radius, n) != Landing::Deflect,
            other,
            count,
            seen: self.behavior.sees(b, feet, self.yaw),
            missed: self.solo.escaped,
        }
    }

    /// At arrival the cat may finally choose what to do with the ball.
    /// Once the paws are free, the same actions compete with looking,
    /// another visible ball, or leaving to do something else.
    fn select(&mut self, s: Situation, cfg: &Settings, arrival: bool) -> Choice {
        use Choice::*;
        let old = self.solo.game;
        let fatigue = self.mind.fatigue;
        let momentum = s.speed.min(1.);
        let curiosity = if s.missed { 1.85 } else { 1. };
        let near = s.distance < 0.78;
        if self.pending.is_some()
            || !cfg.toy_autoplay
            || self.mood.rest > 0.
            || (!arrival && fatigue >= 0.97)
        {
            return Settle;
        }
        let can_send = cfg.toy_fetch && !self.fetching && self.behavior.invites == 0;
        if arrival && can_send && self.next() * 100. < cfg.toy_delivery {
            return Deliver;
        }
        let mut weights = Game::weights(cfg, s.count, self.last_game);
        let low = self.mind.low;
        for (game, w) in &mut weights {
            // Completed counts cannot immediately restart the same sequence.
            if Some(*game) == old {
                *w = 0.;
                continue;
            }
            *w *= match game {
                Game::Push => (1. - 0.55 * momentum) * (if near { 1.3 } else { 0.9 }),
                Game::Bat => {
                    if low || near {
                        1.55
                    } else {
                        0.82
                    }
                }
                Game::Hunt => {
                    (0.52 + s.room)
                        * (1. + 0.8 * momentum)
                        * curiosity
                        * (if s.catchable { 1.18 } else { 0.84 })
                        * (1. - 0.65 * fatigue)
                }
                Game::Tidy => {
                    if s.count > 2 {
                        1.3
                    } else {
                        0.7
                    }
                }
            };
        }
        let active = weights.iter().map(|x| x.1).sum::<f32>();
        let repeat = if self.solo.practicing() && self.solo.remaining > 1 {
            if s.missed { 110. } else { 64. }
        } else {
            0.
        };
        let change = if s.other.is_some() && self.mind.switches < 2 {
            if s.seen { 14. } else { 55. }
        } else {
            0.
        };
        let wait = if self.mind.studied || !s.seen {
            0.
        } else {
            12. + momentum * 16. + fatigue * 18.
        };
        let deliver = if can_send && s.seen {
            cfg.toy_delivery * 0.32
        } else {
            0.
        };
        let settle = 14. + fatigue * 75. + self.mind.screen * 39. + self.mind.contacts as f32 * 6.;
        if !arrival {
            // Do not synthesize another round when the only enabled game
            // has already completed its last repetition.
            if active + repeat == 0. && change == 0. {
                return Settle;
            }
            let pick = choose(
                &[
                    (Repeat, repeat),
                    (Switch(s.other.unwrap_or(self.which)), change),
                    (Study, wait),
                    (Deliver, deliver),
                    (Settle, settle),
                    (Play(weights[0].0), weights[0].1),
                    (Play(weights[1].0), weights[1].1),
                    (Play(weights[2].0), weights[2].1),
                    (Play(weights[3].0), weights[3].1),
                ],
                self.next(),
            );
            return pick.unwrap_or(Settle);
        }
        choose(&weights, self.next()).map(Play).unwrap_or(Settle)
    }

    /// Return a phase that starts at the current feet. All repositioning,
    /// even to the other side of the same toy, goes through approach.
    pub(super) fn next_contact(
        &mut self,
        cfg: &Settings,
        ground: Vec2,
        n: f32,
        board: Board,
        mouse: Vec2,
    ) -> Phase {
        let arrival = self.phase == Phase::Arrive;
        if self.pending.is_some() {
            return Phase::Finish;
        }
        let old = self.solo.game;
        if old == Some(Game::Tidy) {
            // Do not abandon a half-packed corner or disturb a stored toy.
            return if self.another_contact(board, ground) {
                Phase::Notice
            } else {
                Phase::Finish
            };
        }
        if !cfg.toy_random || self.mind.plan == PlayPlan::Ordered {
            if old.is_none() && !arrival {
                return if self.start_solo(cfg, board, mouse, n, None) {
                    Phase::Notice
                } else {
                    Phase::Finish
                };
            }
            if old.is_some() && (!cfg.toy_random || !cfg.toy_varied_counts) {
                return if self.another_contact(board, ground) {
                    Phase::Notice
                } else {
                    Phase::Finish
                };
            }
        }
        if !cfg.toy_varied_counts
            && self.solo.practicing()
            && self.solo.remaining > 1
            && self.another_contact(board, ground)
        {
            return Phase::Notice;
        }
        let context = self.situation(ground, n, board);
        if arrival && !context.seen {
            // A last-second roll can put the ball behind the cat.
            return Phase::Notice;
        }
        // After an unanswered invitation, honour the promise to play
        // alone before considering another delivery.
        let fallback = old.is_none() && self.behavior.invites > 0;
        let choice = self.select(context, cfg, arrival || fallback);
        let index = self.which;
        match choice {
            Choice::Settle => return Phase::Finish,
            Choice::Study => {
                self.mind.studied = true;
                self.mind.pause_seconds = 1.25 + 1.20 * self.next();
                return Phase::Study;
            }
            Choice::Switch(next) => {
                self.mind.switches += 1;
                self.mind.plan = PlayPlan::Closing;
                self.which = next;
                self.solo = Solo::default();
                self.fetching = false;
                self.behavior.deliver = false;
                return Phase::Notice;
            }
            Choice::Repeat => {
                return if self.another_contact(board, ground) {
                    Phase::Notice
                } else {
                    Phase::Finish
                };
            }
            Choice::Deliver => {
                self.solo = Solo::default();
                self.behavior.deliver = true;
                self.behavior.player = Some(mouse);
            }
            Choice::Play(kind) => {
                self.behavior.deliver = false;
                self.fetching = false;
                if !self.start_solo(cfg, board, mouse, n, Some(kind)) {
                    return Phase::Finish;
                }
            }
        }
        self.mind.plan = PlayPlan::Playing;
        if index == self.which
            && context.seen
            && (arrival || context.distance < 0.7 && context.speed < 0.38)
        {
            Phase::Align
        } else {
            Phase::Notice
        }
    }

    /// A leg is a complete arc, circle or S-curve. A turn never breaks
    /// contact in the middle of one. Respect an explicitly endless push.
    pub(super) fn finish_leg(
        &mut self,
        cfg: &Settings,
        ground: Vec2,
        n: f32,
        board: Board,
    ) -> bool {
        if !cfg.toy_random
            || !cfg.toy_varied_duration
            || self.mind.plan != PlayPlan::Playing
            || self.solo.rally.legs == 0
            || self.age < 1.35
        {
            return false;
        }
        let elapsed = (self.age / self.mood.push_time(cfg)).clamp(0., 1.);
        let s = self.situation(ground, n, board);
        let interest = if s.other.is_some() { 0.22 } else { 0. };
        let threshold = 0.14 + 0.46 * elapsed + 0.3 * self.mind.fatigue + interest;
        self.next() < threshold
    }

    // A held ball, a large ball and a ball against the upper edge cannot
    // be flicked upwards. A generous radius avoids a clipped midair arc.
    pub(super) fn strike_kind(&mut self, cfg: &Settings, board: Board) -> Phase {
        let b = &self.balls[self.which];
        if cfg.toy_random
            && cfg.toy_varied_motion
            && self.grab.is_none()
            && b.model.size <= 24.
            && b.pos.y - board.local(b.pos).min.y > 4.5 * b.radius
            && self.next() < 0.34 * (1. - self.mind.fatigue)
        {
            Phase::Toss
        } else {
            Phase::Swat
        }
    }

    pub(super) fn record_contact(&mut self, cfg: &Settings) {
        self.mind.contacts = self.mind.contacts.saturating_add(1);
        if cfg.toy_random {
            let effort = match self.solo.game {
                Some(Game::Hunt) => 0.13,
                Some(Game::Bat) => 0.045,
                _ => 0.075,
            };
            self.mind.fatigue = (self.mind.fatigue + effort).min(1.);
        }
        self.mind.studied = false;
        self.mind.watch_seconds = if cfg.toy_random {
            let rolling = self.balls[self.which].velocity.length() > 20.;
            let base = if rolling { 0.28 } else { 0.46 };
            base + 0.38 * self.next()
        } else {
            0.55
        };
    }
}
