// SPDX-License-Identifier: AGPL-3.0-only
//! Steering and contact share one continuous path. The derivative points
//! along the rolling ball, and can point away from the cat during a retreat.
use super::*;
use std::f32::consts::TAU;

#[derive(Default, Clone, Copy, PartialEq, Debug)]
enum Route {
    #[default]
    Arc,
    Circle,
    Weave,
}

#[derive(Default)]
pub(super) struct Rally {
    from: Vec2,
    goal: Vec2,
    bend: Vec2,
    route: Route,
    selection: u8,
    orbit: Option<(Vec2, f32)>,
    sense: f32,
    progress: f32,
    retracing: bool,
    velocity: f32,
    elapsed: f32,
    pub legs: u32,
    // Decide before applying the brakes. The last arc can then finish
    // with a rolling exit, while a reversal still comes to a planted stop.
    pub release_at_end: Option<bool>,
    pub backwards: bool,
}

impl Rally {
    pub fn needs_leg(&self) -> bool {
        self.legs == 0 || self.progress >= 1.
    }

    pub fn switch_route(&mut self, selection: u8) {
        if self.selection != selection {
            *self = Self {
                selection,
                ..Self::default()
            };
        }
    }

    fn sample(&self, t: f32) -> (Vec2, Vec2) {
        let chord = self.goal - self.from;
        if self.route == Route::Circle {
            // The centre is held in bend. The first and last point are
            // identical but the tangent has a non-zero speed throughout.
            let radial = self.from - self.bend;
            let (sn, cs) = (self.sense * TAU * t).sin_cos();
            let arm = vec2(radial.x * cs - radial.y * sn, radial.x * sn + radial.y * cs);
            return (self.bend + arm, vec2(-arm.y, arm.x) * (self.sense * TAU));
        }
        // Offset a straight chord along its normal. Opposite handles
        // on a cubic produce an S with a smooth inflection halfway.
        let (offset, slope) = if self.route == Route::Weave {
            (
                3. * t * (1. - t) * (1. - 2. * t),
                3. * (1. - 6. * t * (1. - t)),
            )
        } else {
            (2. * t * (1. - t), 2. - 4. * t)
        };
        (
            self.from + chord * t + self.bend * offset,
            chord + self.bend * slope,
        )
    }

    fn bow(&self, area: Board, roll: f32) -> Vec2 {
        let chord = self.goal - self.from;
        let normal = vec2(-chord.y, chord.x).normalize_or_zero();
        let weave = self.route == Route::Weave;
        let desired = chord.length() * (0.54 + 0.28 * roll);
        // Keeping the Bezier handles in bounds keeps the entire curve
        // in bounds, including on displays with negative coordinates.
        let room = |p: Vec2, dir: Vec2| {
            let axis = |v: f32, lo: f32, hi: f32| {
                if v > 0.0001 {
                    hi / v
                } else if v < -0.0001 {
                    lo / v
                } else {
                    desired
                }
            };
            let lo = area.min - p;
            let hi = area.max - p;
            desired
                .min(axis(dir.x, lo.x, hi.x))
                .min(axis(dir.y, lo.y, hi.y))
                .max(0.)
        };
        let amount = |d: Vec2| {
            if weave {
                room(self.from + chord / 3., d).min(room(self.goal - chord / 3., -d))
            } else {
                room(self.from + chord * 0.5, d)
            }
        };
        let left = amount(normal);
        let right = amount(-normal);
        let side = if left < right * 0.66 {
            -right
        } else if right < left * 0.66 || roll < 0.5 {
            left
        } else {
            -right
        };
        normal * side
    }

    fn circle(&mut self, area: Board, n: f32, facing: Vec2, roll: f32) {
        let span = area.max - area.min;
        let r = (n * (0.68 + 0.43 * roll)).min(0.47 * span.x.min(span.y));
        let normal = vec2(-facing.y, facing.x);
        let center = area.limit(self.from + normal * (self.sense * r), r);
        let radial = self.from - center;
        let start = if radial.length() > 0.1 {
            radial.normalize_or_zero()
        } else {
            -normal * self.sense
        };
        let entry = center + start * r;
        if (entry - self.from).length() > 0.45 {
            // Walk the ball onto the circumference first. Never teleport
            // from a wall or a corner to a circle that fits elsewhere.
            self.goal = entry;
            self.route = Route::Arc;
            self.bend = self.bow(area, roll);
            self.orbit = Some((center, self.sense));
        } else {
            self.goal = self.from;
            self.bend = center;
        }
    }

    pub fn plan(
        &mut self,
        b: &Toy,
        board: Board,
        n: f32,
        facing: Vec2,
        rolls: [f32; 5],
        cfg: &Settings,
    ) {
        let board = board.local(b.pos);
        let span = board.max - board.min;
        let margin = (n * 0.52 + b.radius).min(span.x.min(span.y) * 0.30);
        let area = Board::rect(
            board.min + Vec2::splat(margin),
            board.max - Vec2::splat(margin),
        );
        let old = self.from;
        let next_orbit = self.orbit.take();
        let varied = cfg.toy_random && cfg.toy_varied_routes;
        let route = if varied && (cfg.toy_push_route == 0 || rolls[4] < 0.54) {
            let draw = if cfg.toy_push_route == 0 {
                rolls[4]
            } else {
                rolls[4] / 0.54
            };
            1 + (draw * 3.) as u8
        } else {
            cfg.toy_push_route
        };
        let reverse = next_orbit.is_none()
            && self.legs > 0
            && (!self.retracing || !varied && cfg.toy_reverse_chance >= 100.)
            && rolls[0] * 100. < cfg.toy_reverse_chance
            && (self.route == Route::Circle || (old - b.pos).length() > 0.28 * n);
        self.from = b.pos;
        if let Some((center, sense)) = next_orbit {
            self.goal = self.from;
            self.route = Route::Circle;
            self.bend = center;
            self.sense = sense;
        } else if reverse {
            self.goal = old;
            match self.route {
                Route::Circle => self.sense = -self.sense,
                Route::Weave => self.bend = -self.bend,
                Route::Arc => {}
            }
        } else {
            self.route = match route {
                1 => Route::Arc,
                2 => Route::Circle,
                3 => Route::Weave,
                _ if self.legs == 0 => Route::Arc,
                _ => match (self.route, rolls[1] < 0.55) {
                    (Route::Arc, true) | (Route::Circle, false) => Route::Weave,
                    (Route::Weave, true) | (Route::Arc, false) => Route::Circle,
                    _ => Route::Arc,
                },
            };
            self.sense = if rolls[3] < 0.5 { -1. } else { 1. };
            if self.route == Route::Circle {
                self.circle(area, n, facing, rolls[1]);
            } else {
                let length = n * (1.12 + 1.38 * rolls[1]);
                let angle = if self.legs == 0 {
                    facing.y.atan2(facing.x)
                } else {
                    rolls[2] * TAU
                };
                let mut best = -1.;
                let mut selected = (self.from, Vec2::ZERO);
                // Choose a route with room for both halves of the bend.
                for i in 0..12 {
                    let a = angle + i as f32 * 2.399963;
                    self.goal = area.limit(self.from + vec2(a.cos(), a.sin()) * length, 0.07 * n);
                    let span = (self.goal - self.from).length();
                    let bend = self.bow(area, rolls[3]);
                    let score = span + bend.length() * 0.8;
                    if score > best {
                        best = score;
                        selected = (self.goal, bend);
                    }
                    if span >= 0.76 * length && bend.length() > 0.35 * length {
                        break;
                    }
                }
                (self.goal, self.bend) = selected;
            }
        }
        self.retracing = reverse;
        self.progress = 0.;
        self.release_at_end = None;
        self.backwards = cfg.backstep && self.sample(0.).1.normalize_or_zero().dot(facing) < -0.64;
        self.elapsed = 0.;
        self.legs += 1;
    }

    fn remaining(&self, b: &Toy) -> f32 {
        if self.route == Route::Circle {
            self.sample(self.progress).1.length() * (1. - self.progress)
        } else {
            (self.goal - b.pos).length()
        }
    }

    pub fn approaching_end(&self, b: &Toy, n: f32) -> bool {
        self.legs > 0 && self.release_at_end.is_none() && self.remaining(b) <= 0.32 * n
    }

    pub fn step(&mut self, b: &mut Toy, yaw: f32, dt: f32, n: f32, effort: f32) -> Vec2 {
        let tangent = self.sample(self.progress).1;
        let along = tangent.normalize_or_zero();
        let facing = if self.backwards { -along } else { along };
        let heading = facing.x.atan2(facing.y / GROUND_Y);
        let alignment = smooth(1. - wrap(heading - yaw).abs() / 1.14);
        let pace = if self.backwards { 1.1 } else { 1.65 };
        let exit = if self.release_at_end == Some(true) {
            0.65 * pace * n
        } else {
            0.
        };
        let brake = (self.remaining(b) * n * 9. + exit * exit).sqrt();
        self.elapsed += dt;
        let desired = (pace * n).min(brake) * alignment * smooth(self.elapsed / 0.22) * effort;
        self.velocity += (desired - self.velocity).clamp(-dt * n * 8., dt * n * 5.);
        let step = self.velocity * dt;
        let mid = (self.progress + 0.5 * step / tangent.length().max(0.01)).min(1.);
        self.progress = (self.progress + step / self.sample(mid).1.length().max(0.01)).min(1.);
        let (at, derivative) = self.sample(self.progress);
        b.pos = at;
        // While held, the solver skips free integration. Preserve the
        // outgoing tangent before clamping the last fraction of a step.
        // Facing reverses on a backstep, this velocity must not.
        b.velocity = derivative.normalize_or_zero() * self.velocity;
        b.lift = 0.;
        if self.needs_leg() {
            self.velocity = 0.;
            b.pos = self.goal;
        }
        facing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yarn::{Design, Pointer};
    fn toy(p: Vec2) -> Toy {
        Toy {
            pos: p,
            lift: 0.,
            flight_left: 0.,
            art: Pointer::default(),
            size: 0.,
            velocity: Vec2::ZERO,
            model: Design::default(),
            radius: 13.,
        }
    }
    #[test]
    fn circles_roll_through_a_full_turn_inside_the_playable_area() {
        let area = Board::rect(vec2(-920., 0.), vec2(0., 640.));
        let mut cfg = Settings::desktop();
        cfg.toy_random = false;
        cfg.toy_push_route = 2;
        cfg.toy_reverse_chance = 0.;
        for initial in [vec2(-480., 290.), vec2(-802., 530.), vec2(-122., 123.)] {
            let mut b = toy(initial);
            let mut rally = Rally::default();
            let mut yaw = 0f32;
            let mut start = None;
            let mut arc = 0.;
            for _ in 0..1400 {
                let prev = b.pos;
                if rally.needs_leg() {
                    rally.plan(
                        &b,
                        area,
                        120.,
                        vec2(1., 0.),
                        [0.5, 0.72, 0.62, 0.8, 0.],
                        &cfg,
                    );
                }
                let aim = rally.step(&mut b, yaw, 1. / 60., 120., 1.);
                yaw = aim.x.atan2(aim.y / GROUND_Y);
                assert!((b.pos - prev).length() < 3.4 && area.inside(b.pos));
                if rally.route == Route::Circle {
                    let first = *start.get_or_insert(prev);
                    let r = b.pos - rally.bend;
                    let old = prev - rally.bend;
                    arc += wrap(r.y.atan2(r.x) - old.y.atan2(old.x));
                    assert!(((first - rally.bend).length() - r.length()).abs() < 0.005);
                    if rally.needs_leg() {
                        assert!((first - b.pos).length() < 0.01);
                        break;
                    }
                }
            }
            assert!((arc.abs() - TAU).abs() < 0.01, "incomplete circle {arc}");
        }
    }
    #[test]
    fn s_paths_bend_both_ways_with_continuous_forward_motion() {
        let area = Board::rect(vec2(0., 0.), vec2(1000., 730.));
        let mut cfg = Settings::desktop();
        cfg.toy_random = false;
        cfg.toy_push_route = 3;
        cfg.toy_reverse_chance = 100.;
        let mut rally = Rally::default();
        for i in 1..=8 {
            let mut b = toy(vec2(490., 365.));
            rally.legs = 0;
            let dir = crate::settings::direction(i).unwrap();
            rally.plan(&b, area, 128., dir, [0.12, 0.53, 0.76, 0.19, 0.], &cfg);
            let a = rally.sample(0.22).0;
            let c = rally.sample(0.78).0;
            let normal = vec2(-dir.y, dir.x);
            let excursion = (a - b.pos).dot(normal);
            assert!(excursion.abs() > 20. && (c - b.pos).dot(normal) * excursion < 0.);
            for t in 0..=100 {
                let (at, tangent) = rally.sample(t as f32 * 0.01);
                assert!(area.inside(at) && tangent.dot(dir) > 1.);
            }
            b.pos = rally.goal;
            rally.plan(&b, area, 128., dir, [0.1; 5], &cfg);
            assert!(
                (rally.sample(0.22).0 - c).length() < 0.01
                    && (rally.sample(0.78).0 - a).length() < 0.01
            );
        }
    }
}
