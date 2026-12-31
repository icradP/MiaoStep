// SPDX-License-Identifier: AGPL-3.0-only
//! Self-play retains a goal across several contacts. The pointer always
//! owns a grabbed ball, including ones that have already been put away.
use super::*;
use crate::panel::ToyRequest;
use std::f32::consts::TAU;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) enum Game {
    #[default]
    Push,
    Bat,
    Hunt,
    Tidy,
}

impl Game {
    fn enabled(self, s: &Settings) -> bool {
        match self {
            Self::Push => s.toy_push,
            Self::Bat => s.toy_bat && s.strike_enabled,
            Self::Hunt => s.toy_hunt,
            Self::Tidy => s.toy_tidy,
        }
    }

    pub(super) fn weights(s: &Settings, count: usize, last: Option<Self>) -> [(Self, f32); 4] {
        let choices = [
            (Self::Push, s.toy_push_weight),
            (Self::Bat, s.toy_bat_weight),
            (Self::Hunt, s.toy_hunt_weight),
            (Self::Tidy, s.toy_tidy_weight),
        ];
        choices.map(|(game, weight)| {
            // Tidy is still available on demand with one ball.
            let weight = if !game.enabled(s) || game == Self::Tidy && count < 2 {
                0.
            } else if last == Some(game) {
                weight * 0.36
            } else {
                weight
            };
            (game, weight)
        })
    }

    pub(super) fn pick(s: &Settings, count: usize, last: Option<Self>, unit: f32) -> Option<Self> {
        decision::choose(&Self::weights(s, count, last), unit)
    }
}

// Pack from the far corner outwards. Only the current ball is steered.
// Open spaces are filled in diagonal rows, with a small gap between balls.
struct Rack {
    slots: Vec<Vec2>,
    done: u32,
    size: f32,
    radius: f32,
    setting: u8,
}
impl Rack {
    fn new(area: Board, mouse: Vec2, count: usize, size: f32, r: f32, setting: u8) -> Option<Self> {
        let mid = (area.min + area.max) * 0.5;
        let right = if setting == 0 {
            mouse.x < mid.x
        } else {
            matches!(setting, 2 | 4)
        };
        let bottom = if setting == 0 {
            mouse.y <= mid.y
        } else {
            setting > 2
        };
        let span = area.max - area.min;
        let margin = vec2(
            r + size * 0.09 + 3.,
            r + size * if bottom { 0.06 } else { 0.27 } + 3.,
        );
        let stride = 2. * r + (0.19 * r).max(1.5);
        let capacity = |length: f32, start: f32| {
            if length < start + r + 2. {
                0
            } else {
                1 + ((length - start - r - 2.) / stride) as usize
            }
        };
        let cols = capacity(span.x, margin.x);
        let rows = capacity(span.y, margin.y);
        if cols * rows < count {
            return None;
        }
        let width = ((count as f32).sqrt().ceil() as usize)
            .max(count.div_ceil(rows))
            .min(cols);
        let mut cells: Vec<_> = (0..count).map(|i| (i % width, i / width)).collect();
        cells.sort_by_key(|&(x, y)| (x + y, y));
        let slots = cells
            .into_iter()
            .map(|(x, y)| {
                let off = margin + vec2(x as f32, y as f32) * stride;
                vec2(
                    if right {
                        area.max.x - off.x
                    } else {
                        area.min.x + off.x
                    },
                    if bottom {
                        area.max.y - off.y
                    } else {
                        area.min.y + off.y
                    },
                )
            })
            .collect();
        Some(Self {
            slots,
            done: 0,
            size,
            radius: r,
            setting,
        })
    }

    fn next(
        &mut self,
        balls: &[Toy],
        board: Board,
        visible: impl Fn(&Toy) -> bool,
    ) -> Option<usize> {
        while let Some(slot) = self.slots.get(self.done.count_ones() as usize) {
            let (idx, b) = balls
                .iter()
                .enumerate()
                .filter(|(i, ball)| self.done & (1 << i) == 0 && board.inside(ball.pos))
                .min_by(|(_, a), (_, b)| {
                    // Already occupied slots come first. For a free slot
                    // prefer an actual sighting before ranking by distance.
                    let rank = |ball: &Toy| {
                        if (ball.pos - *slot).length_squared() <= 0.25
                            && ball.velocity == Vec2::ZERO
                        {
                            0
                        } else if visible(ball) {
                            1
                        } else {
                            2
                        }
                    };
                    rank(a).cmp(&rank(b)).then_with(|| {
                        (a.pos - *slot)
                            .length_squared()
                            .total_cmp(&(b.pos - *slot).length_squared())
                    })
                })?;
            if (b.pos - *slot).length() > 0.5 || b.velocity != Vec2::ZERO {
                return Some(idx);
            }
            self.done |= 1 << idx;
        }
        None
    }
}

#[derive(Default)]
pub(super) struct Solo {
    pub rally: super::rally::Rally,
    pub recovering_push: bool,
    pub slip: f32,
    pub stride_roll: f32,
    pub speed_roll: f32,
    pub launch_speed: f32,
    pub deflection: f32,
    pub power: f32,
    pub landed: bool,
    pub escaped: bool,
    pub mark: Vec2,
    pub impact: Landing,
    pub elevation: f32,
    pub sample_t: f32,
    pub sample_ball: crate::pose::Vec3,
    pub game: Option<Game>,
    rack: Option<Rack>,
    pub remaining: u8,
    pub paw: u8,
    pub start: Vec2,
    pub retreat: Vec2,
    pub landing: Vec2,
    pub duration: f32,
    pub airborne: bool,
    pub crouch: f32,
    pub wiggle: f32,
    pub tension: f32,
    pub swipe: f32,
    pub toss: bool,
    pub flick: f32,
}

impl Solo {
    pub fn valid(&self, cfg: &Settings, count: usize, size: f32) -> bool {
        self.game.is_none_or(|game| game.enabled(cfg))
            && self.rack.as_ref().is_none_or(|r| {
                r.slots.len() == count
                    && r.setting == cfg.toy_corner
                    && (size - r.size).abs() < 0.5
                    && (r.radius - size * cfg.largest_toy() / 200.).abs() < 0.1
            })
    }
    pub fn parked(&self, i: usize) -> bool {
        self.rack
            .as_ref()
            .is_some_and(|rack| rack.done & (1 << i) != 0)
    }
    pub fn park(&mut self, i: usize) {
        if let Some(rack) = &mut self.rack {
            rack.done |= 1 << i;
        }
    }
    pub fn target(&self) -> Option<Vec2> {
        let rack = self.rack.as_ref()?;
        rack.slots.get(rack.done.count_ones() as usize).copied()
    }
    pub fn practicing(&self) -> bool {
        matches!(self.game, Some(Game::Hunt | Game::Bat))
    }
    // Face the ball and leave enough floor behind the hips for a short
    // backwards walk. Prefer the current approach over going around it.
    pub fn direction(&self, area: Board, ground: Vec2, b: &Toy, points: f32) -> Vec2 {
        let look = (b.pos + vec2(0., b.radius * 0.85) - ground).normalize_or_zero();
        let axis = if look == Vec2::ZERO {
            vec2(1., 0.)
        } else {
            look
        };
        let mut best = (f32::NEG_INFINITY, axis);
        for n in 0..12 {
            let a = axis.y.atan2(axis.x) + n as f32 * TAU / 12.;
            let dir = vec2(a.cos(), a.sin());
            let behind = b.pos - dir * points * 0.98;
            let space = area.ink.limit(ground, area.stance(behind, points));
            let room = (space - behind).length() / points;
            let score = dir.dot(axis) - room * 2.35;
            if score > best.0 {
                best = (score, dir);
            }
        }
        best.1
    }
    pub fn prepare(&mut self, ground: Vec2, dir: Vec2, area: Board, n: f32, cfg: &Settings) {
        self.start = ground;
        self.landed = false;
        self.escaped = false;
        let varied = cfg.toy_random && cfg.toy_varied_motion;
        let distance = if varied {
            0.42 + 1.0 * self.stride_roll
        } else {
            0.8
        };
        self.retreat = area
            .ink
            .limit(ground, area.stance(ground - dir * n * distance, n));
        if !cfg.backstep {
            self.retreat = ground;
        }
        let tempo = if varied {
            0.76 + 0.58 * self.speed_roll
        } else {
            1.
        };
        self.launch_speed = if varied {
            0.84 + 0.30 * self.tension
        } else {
            1.
        };
        self.duration =
            (0.32 + 0.58 * (self.retreat - ground).length() / n) / (tempo * cfg.follow_speed);
    }
    pub fn pose(&self, p: &mut Pose) {
        let k = self.crouch;
        if k > 0. {
            p.chest.y -= 11. * k;
            p.pelvis.y -= 5.5 * k;
            p.pelvis.x += self.wiggle * 3.1;
            p.pelvis_roll += self.wiggle * 0.075;
            p.head.y -= 11.5 * k;
            p.head.z += 3. * k;
            p.head_pitch += 0.05 * k;
            p.squash -= 0.07 * k;
            p.tail_lift -= 0.49 * k;
            p.tail_side += self.wiggle * 0.44;
            p.tail_curl_side += self.wiggle * 0.35;
            p.eye_open += (1. - p.eye_open) * k;
            for (i, side) in [1., -1.].into_iter().enumerate() {
                p.ear_pitch[i] += k * 0.16;
                p.paws[i + 2].y += (side * self.wiggle).max(0.) * 2.45;
                p.paws[i + 2].z -= (side * self.wiggle) * 2.1;
            }
        }
        if self.swipe > 0. {
            let i = usize::from(self.paw == 2);
            let side = if i == 0 { 1. } else { -1. };
            p.chest_roll -= side * self.swipe * 0.15;
            p.head_roll += side * self.swipe * 0.09;
            p.paw_curl[i] += self.swipe * 0.51;
            p.paws[i].y += self.swipe * 12.;
            p.paws[i].z -= self.swipe * 5.;
            p.paws[i].x += side * self.swipe * 4.;
        }
    }

    // Release in a shallow arc away from the active paw. Inertia and
    // wall rebounds are handled by the same solver as a player's throw.
    pub fn miss_velocity(&self, yaw: f32, points: f32, cfg: &Settings) -> Vec2 {
        // Spread is measured on the screen, after projecting yaw onto
        // the desk. Power is independent of the side that missed.
        let forward = vec2(yaw.sin(), yaw.cos() * super::GROUND_Y);
        let angle =
            forward.y.atan2(forward.x) + (2. * self.deflection - 1.) * std::f32::consts::FRAC_PI_6;
        let distance = points * (0.18 + 6.8 * self.power.powi(2));
        let speed = (distance * 2.65 / cfg.toy_inertia.sqrt()).clamp(28., 2600.);
        vec2(angle.cos(), angle.sin()) * speed
    }

    pub fn bat(&self, dir: Vec2, points: f32, cfg: &Settings) -> Vec2 {
        let angle = dir.y.atan2(dir.x)
            + (if self.paw == 1 { 1. } else { -1. }) * (0.28 + self.flick * 0.65);
        let push = if self.game == Some(Game::Bat) {
            0.42 + 0.48 * self.flick
        } else {
            0.26 + 0.29 * self.flick
        };
        vec2(angle.cos(), angle.sin()) * (points * push * 2.65 / cfg.toy_inertia.sqrt()).min(540.)
    }
}

impl World {
    pub(crate) fn request(&mut self, request: ToyRequest) {
        self.pending = Some(match request {
            ToyRequest::Push => Game::Push,
            ToyRequest::Hunt => Game::Hunt,
            ToyRequest::Tidy => Game::Tidy,
        });
    }
    pub(super) fn start_solo(
        &mut self,
        cfg: &Settings,
        board: Board,
        mouse: Vec2,
        n: f32,
        request: Option<Game>,
    ) -> bool {
        let count = self.balls.iter().filter(|b| board.inside(b.pos)).count();
        if count == 0 {
            return false;
        }
        let game = request.or_else(|| Game::pick(cfg, count, self.last_game, self.next()));
        let Some(kind) = game.filter(|m| m.enabled(cfg)) else {
            return false;
        };
        let mut solo = Solo {
            game: Some(kind),
            paw: if self.next() < 0.5 { 1 } else { 2 },
            tension: self.next(),
            flick: self.next(),
            ..Solo::default()
        };
        if kind == Game::Hunt {
            solo.slip = self.next();
            solo.stride_roll = self.next();
            solo.speed_roll = self.next();
        }
        solo.remaining = match kind {
            Game::Hunt if cfg.toy_random && cfg.toy_varied_counts => {
                super::mood::Mood::count(cfg.toy_hunt_rounds, self.next())
            }
            Game::Hunt => cfg.toy_hunt_rounds,
            Game::Bat => 1 + (self.next() * 3.) as u8,
            Game::Tidy => {
                let Some(mut rack) = Rack::new(
                    board.local(self.balls[self.which].pos),
                    mouse,
                    count,
                    n,
                    n * cfg.largest_toy() / 200.,
                    cfg.toy_corner,
                ) else {
                    return false;
                };
                let feet = self.previous.map_or(mouse, |p| p.0);
                let Some(index) = rack.next(&self.balls, board, |b| {
                    self.behavior.sees(b, feet, self.yaw)
                }) else {
                    return false;
                };
                self.which = index;
                solo.rack = Some(rack);
                count as u8
            }
            Game::Push => 1,
        };
        self.solo = solo;
        self.last_game = Some(kind);
        true
    }

    pub(super) fn another_contact(&mut self, board: Board, feet: Vec2) -> bool {
        if self.pending.is_some() {
            return false;
        }
        if let Some(rack) = &mut self.solo.rack {
            let Some(index) = rack.next(&self.balls, board, |b| {
                self.behavior.sees(b, feet, self.yaw)
            }) else {
                return false;
            };
            self.which = index;
        } else if self.solo.practicing() && self.solo.remaining > 1 {
            self.solo.remaining -= 1;
            self.solo.paw = 3 - self.solo.paw;
            self.solo.tension = self.next();
            self.solo.flick = self.next();
            if self.solo.game == Some(Game::Hunt) {
                self.solo.slip = self.next();
                self.solo.stride_roll = self.next();
                self.solo.speed_roll = self.next();
            }
        } else {
            return false;
        }
        true
    }
}
