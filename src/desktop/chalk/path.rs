// SPDX-License-Identifier: AGPL-3.0-only
//! A mark has two equivalent sides. Sweep the footprint, not just its
//! destination. The same test applies to a walking step and a portal exit.
use super::*;
use std::collections::{BinaryHeap, HashMap};

#[derive(Clone, Copy, Default)]
pub(crate) struct Barrier<'a> {
    ink: Option<&'a Chalk>,
    scale: f32,
    radius: f32,
}

pub(super) struct Route {
    start: Vec2,
    goal: Vec2,
    radius: f32,
    scale: f32,
    via: Option<Vec2>,
}

impl Chalk {
    pub(crate) fn barrier(&self, input: super::super::Input, parked: bool) -> Barrier<'_> {
        if self.lines.is_empty() || !parked {
            return Barrier::default();
        }
        let scale = if cfg!(windows) {
            input.scale.max(1.)
        } else {
            1.
        };
        Barrier {
            ink: Some(self),
            scale,
            radius: input.points * 0.18 * scale + NIB,
        }
    }
}

// Ray versus the two parallel faces and round caps of one thick line.
// When ink appears directly under a foot, allow separation immediately.
fn entry(line: Segment, p: Vec2, v: Vec2, radius: f32) -> f32 {
    let nearest = p - line.closest(p);
    if nearest.length_squared() <= radius * radius {
        return if nearest.dot(v) < -0.00001 { 0. } else { 1. };
    }
    let mut t = 1_f32;
    let axis = line.b - line.a;
    let len = axis.length();
    if len > 0.001 {
        let along = axis / len;
        let normal = vec2(-along.y, along.x);
        let side = (p - line.a).dot(normal);
        let speed = v.dot(normal);
        if side.abs() > radius && side * speed < 0. {
            let time = (side.signum() * radius - side) / speed;
            if time < t {
                let d = (p + v * time - line.a).dot(along);
                if (0. ..=len).contains(&d) {
                    t = time;
                }
            }
        }
    }
    let a = v.length_squared();
    for end in [line.a, line.b] {
        let q = p - end;
        let b = q.dot(v);
        let c = q.length_squared() - radius * radius;
        let disc = b * b - a * c;
        if b < 0. && disc > 0. {
            t = t.min(c / (-b + disc.sqrt()));
        }
    }
    t.clamp(0., 1.)
}

impl Barrier<'_> {
    pub fn enabled(self) -> bool {
        self.ink.is_some()
    }

    // Reuse the brush tile index. A sleeping pet only visits the few
    // tiles touching its feet even if the user covered several displays.
    fn near(self, from: Vec2, to: Vec2, mut visit: impl FnMut(Segment)) {
        let Some(ink) = self.ink else { return };
        let cell = |v: f32| (v * DENSITY as f32 / TILE as f32).floor() as i32;
        let x0 = cell(from.x.min(to.x) - self.radius);
        let x1 = cell(from.x.max(to.x) + self.radius);
        let y0 = cell(from.y.min(to.y) - self.radius * GROUND_Y);
        let y1 = cell(from.y.max(to.y) + self.radius * GROUND_Y);
        let mut check = |s: Segment| {
            if s.a.x.min(s.b.x) <= to.x.max(from.x) + self.radius
                && s.a.x.max(s.b.x) >= to.x.min(from.x) - self.radius
                && s.a.y.min(s.b.y) <= to.y.max(from.y) + self.radius * GROUND_Y
                && s.a.y.max(s.b.y) >= to.y.min(from.y) - self.radius * GROUND_Y
            {
                visit(s.on_desk());
            }
        };
        if (i64::from(x1) - i64::from(x0) + 1).saturating_mul(i64::from(y1) - i64::from(y0) + 1)
            > 64
        {
            for &s in &ink.lines {
                check(s);
            }
        } else {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if let Some(tile) = ink.tiles.get(&(x, y)) {
                        for &id in &tile.segments {
                            check(ink.lines[id]);
                        }
                    }
                }
            }
        }
    }

    fn hit(self, from: Vec2, to: Vec2) -> f32 {
        if !self.enabled() || from == to {
            return 1.;
        }
        let a = from * self.scale;
        let b = to * self.scale;
        let start = desk(a);
        let v = desk(b - a);
        let mut t = 1_f32;
        self.near(a, b, |line| {
            if t > 0. {
                t = t.min(entry(line, start, v, self.radius));
            }
        });
        t
    }

    pub fn clear(self, from: Vec2, to: Vec2) -> bool {
        self.hit(from, to) >= 1.
    }

    pub fn limit(self, from: Vec2, to: Vec2) -> Vec2 {
        let t = self.hit(from, to);
        if t >= 1. {
            return to;
        }
        from.lerp(to, (t - 0.02 / (to - from).length().max(0.01)).max(0.))
    }

    // A ball may be just beyond the line, or too close to leave
    // space to walk around it. Work in the unprojected plane. Return
    // a planted foot position and an inward pull, both in screen units.
    // The near side is always chosen from the cat's current feet.
    pub(crate) fn scoop(
        self,
        feet: Vec2,
        ball: Vec2,
        r: f32,
        n: f32,
        fits: impl Fn(Vec2, Vec2) -> bool,
    ) -> Option<(Vec2, Vec2)> {
        self.ink?;
        let at = ball * self.scale;
        let p = desk(at);
        let cat = desk(feet * self.scale);
        let margin = (r + 0.26 * n) * self.scale;
        let search = Self {
            radius: margin,
            ..self
        };
        let mut best = margin;
        let mut inward = Vec2::ZERO;
        search.near(at, at, |line| {
            let q = line.closest(p);
            let gap = (q - p).length();
            if gap >= best {
                return;
            }
            let axis = line.b - line.a;
            let normal = if gap > 0.01 {
                (p - q) / gap
            } else if axis.length_squared() > 0.01 {
                vec2(-axis.y, axis.x).normalize_or_zero()
            } else {
                (cat - p).normalize_or_zero()
            };
            inward = if normal.dot(cat - q) < 0. {
                -normal
            } else {
                normal
            };
            best = gap;
        });
        if inward == Vec2::ZERO {
            return None;
        }
        let angle = inward.y.atan2(inward.x);
        // At a bend the perpendicular may meet another stroke. Look
        // for a diagonal stance with room for the entire backstep.
        for k in [0, 1, -1, 2, -2, 3, -3, 4, -4] {
            let (y, x) = (angle + k as f32 * std::f32::consts::FRAC_PI_8).sin_cos();
            let dir = project(vec2(x, y));
            for reach in [0.15, 0.20, 0.25] {
                let stance = ball + dir * (r + n * reach);
                if !self.clear(feet, stance) || self.separate(stance, 0.).is_some() {
                    continue;
                }
                let pull = dir * (r + 0.55 * n);
                if self.clear(stance, stance + pull) && fits(stance, pull) {
                    return Some((stance, pull));
                }
            }
        }
        None
    }

    // Respond even if the new stroke meets a stationary pet. The step is
    // speed limited and itself swept, so it cannot eject it through a corner.
    pub fn separate(self, from: Vec2, dt: f32) -> Option<Vec2> {
        self.ink?;
        let a = from * self.scale;
        let mut gap = self.radius - 0.1;
        let mut normal = Vec2::ZERO;
        self.near(a, a, |line| {
            let offset = desk(a) - line.closest(desk(a));
            let d = offset.length();
            if d < gap {
                gap = d;
                normal = if d > 0.0001 {
                    offset / d
                } else {
                    let axis = line.b - line.a;
                    if axis.length_squared() < 0.001 {
                        vec2(0., 1.)
                    } else {
                        vec2(-axis.y, axis.x).normalize_or_zero()
                    }
                };
            }
        });
        if normal == Vec2::ZERO {
            return None;
        }
        let step = (self.radius - gap).min(self.radius * dt.min(0.08) * 5.5);
        Some(self.limit(from, from + project(normal) * (step / self.scale)))
    }

    // Use a bounded eight-neighbour search only when the direct path
    // is cut. Fail closed in a crowded enclosure. No zone IDs, inside
    // flags or previous-side state are carried through a manual pickup.
    pub fn waypoint(self, from: Vec2, to: Vec2, inside: impl Fn(Vec2) -> bool) -> Option<Vec2> {
        let Some(ink) = self.ink else { return Some(to) };
        if self.clear(from, to) {
            return Some(to);
        }
        let step = (self.radius / self.scale * 0.82).max(9.);
        if let Some(r) = ink.route.borrow().as_ref()
            && r.radius == self.radius
            && r.scale == self.scale
            && (r.goal - to).length() < step
            && (r.start - from).length() < step * 2.
        {
            match r.via {
                Some(p)
                    if (p - from).length() > step * 0.35 && inside(p) && self.clear(from, p) =>
                {
                    return Some(p);
                }
                None => return None,
                _ => {}
            }
        }
        let via = self.search(from, to, step, inside);
        *ink.route.borrow_mut() = Some(Route {
            start: from,
            goal: to,
            radius: self.radius,
            scale: self.scale,
            via,
        });
        via
    }

    fn search(
        self,
        start: Vec2,
        goal: Vec2,
        step: f32,
        inside: impl Fn(Vec2) -> bool,
    ) -> Option<Vec2> {
        type Cell = (i32, i32);
        let at = |(x, y): Cell| start + vec2(x as f32, y as f32) * step;
        let origin = (0, 0);
        let mut known = HashMap::from([(origin, (0i32, origin))]);
        let mut queue = BinaryHeap::from([(0, 0, origin)]);
        let mut left = 1800;
        while let Some((_, cost, node)) = queue.pop() {
            if known[&node].0 != cost {
                continue;
            }
            let here = at(node);
            if (here - goal).length() < step * 2. && self.clear(here, goal) {
                let mut cursor = node;
                while cursor != origin {
                    let p = at(cursor);
                    if self.clear(start, p) {
                        return Some(p);
                    }
                    cursor = known[&cursor].1;
                }
                return None;
            }
            left -= 1;
            if left == 0 {
                break;
            }
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let next = (node.0 + dx, node.1 + dy);
                    let g = cost + if dx == 0 || dy == 0 { 10 } else { 14 };
                    if known.get(&next).is_some_and(|&(old, _)| old <= g) {
                        continue;
                    }
                    let p = at(next);
                    if !inside(p) || !self.clear(here, p) {
                        continue;
                    }
                    known.insert(next, (g, node));
                    let priority = g + ((p - goal).length() * 11. / step) as i32;
                    queue.push((-priority, g, next));
                }
            }
        }
        None
    }
}
