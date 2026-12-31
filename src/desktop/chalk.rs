// SPDX-License-Identifier: AGPL-3.0-only
//! Session-local marks on the desktop plane. Each press owns one polyline.
//! Hosts supply global desktop points (AppKit) or physical pixels (Win32).
//! Only pet queries use the current camera/DPI conversion.
mod brush;
mod path;
#[cfg(test)]
mod tests;
use crate::{
    controls,
    motion::GROUND_Y,
    pose::{Vec2, vec2},
};
pub(crate) use brush::{DENSITY, HOT, PEN, TILE, Tile};
pub(crate) use path::Barrier;
use std::{cell::RefCell, collections::BTreeMap};

const NIB: f32 = 4.4;
const JOIN: f32 = 11.;
const MAX_POINTS: usize = 24_000;
const MAX_TILES: usize = 384;

#[derive(Clone, Copy)]
struct Segment {
    a: Vec2,
    b: Vec2,
}
impl Segment {
    fn closest(self, p: Vec2) -> Vec2 {
        let d = self.b - self.a;
        self.a + d * ((p - self.a).dot(d) / d.length_squared().max(1e-8)).clamp(0., 1.)
    }
    fn on_desk(self) -> Self {
        Self {
            a: desk(self.a),
            b: desk(self.b),
        }
    }
}

fn desk(p: Vec2) -> Vec2 {
    vec2(p.x, p.y / GROUND_Y)
}
fn project(p: Vec2) -> Vec2 {
    vec2(p.x, p.y * GROUND_Y)
}

#[derive(Default)]
pub(crate) struct Chalk {
    pub active: bool,
    pub tiles: BTreeMap<(i32, i32), Tile>,
    // Offsets into the ordered segments let undo reconstruct overlapping
    // marks, including the pixel where two different strokes intersect.
    strokes: Vec<usize>,
    lines: Vec<Segment>,
    drawing: bool,
    revision: u64,
    previous: Option<Vec2>,
    direction: Vec2,
    pen_key: Option<(i32, bool)>,
    pub pen: Vec<u32>,
    pub pen_revision: u64,
    route: RefCell<Option<path::Route>>,
    pub(super) steps: Sidestep,
}

impl Chalk {
    pub fn command(&mut self, cmd: u32) {
        self.drawing = false;
        self.previous = None;
        match cmd {
            controls::CHALK => {
                self.active = !self.active;
                if self.active {
                    self.direction = vec2(0.86, -0.51);
                    self.update_pen();
                }
            }
            controls::UNDO_CHALK => {
                if let Some(start) = self.strokes.pop() {
                    self.lines.truncate(start);
                    self.tiles.clear();
                    for i in 0..self.lines.len() {
                        self.paint(self.lines[i], i);
                    }
                    self.changed();
                }
            }
            controls::CLEAR_CHALK => {
                self.lines.clear();
                self.strokes.clear();
                self.tiles.clear();
                self.changed();
            }
            _ => return,
        }
        if self.active {
            self.update_pen();
        }
    }
    fn changed(&mut self) {
        *self.route.get_mut() = None;
        self.revision = self.revision.wrapping_add(1);
    }

    fn snap(&self, p: Vec2, closing: bool) -> Vec2 {
        let mut best = p;
        let mut distance = JOIN * JOIN;
        let mut n = self.lines.len();
        if closing {
            let start = self.strokes.last().copied().unwrap_or(n);
            // Don't snap to the section the tip just drew.
            let mut length = 0.;
            while n > start && length < 2.5 * JOIN {
                n -= 1;
                length += (self.lines[n].b - self.lines[n].a).length();
            }
        }
        for &line in &self.lines[..n] {
            let q = line.closest(p);
            let d = (q - p).length_squared();
            if d < distance {
                best = q;
                distance = d;
            }
        }
        best
    }

    // Coordinates come from the actual drag messages, not the pet's
    // (potentially sleeping) frame clock. A release outside a panel is OK.
    pub fn input(&mut self, p: Vec2, kind: u8) {
        if !self.active
            || !p.x.is_finite()
            || !p.y.is_finite()
            || p.x.abs() > 1e6
            || p.y.abs() > 1e6
        {
            return;
        }
        if let Some(prev) = self.previous {
            let d = p - prev;
            if d.length() >= 0.65 {
                let target = desk(-d).normalize_or_zero();
                let old = self.direction.y.atan2(self.direction.x);
                let turn = crate::motion::wrap(target.y.atan2(target.x) - old);
                let a = old + turn * (1. - (-d.length() / 9.).exp());
                self.direction = vec2(a.cos(), a.sin());
                self.previous = Some(p);
            }
        } else {
            self.previous = Some(p);
        }
        match kind {
            1 => {
                let q = self.snap(p, false);
                self.drawing = self.append(Segment { a: q, b: q }, true);
                if self.drawing && q != p {
                    self.extend(p);
                }
            }
            2 | 3 if self.drawing => {
                self.extend(p);
                if kind == 3 {
                    if self.drawing {
                        let q = self.snap(p, true);
                        self.extend(q);
                    }
                    self.drawing = false;
                }
            }
            _ => {}
        }
        self.update_pen();
    }

    fn extend(&mut self, p: Vec2) {
        let Some(prev) = self.lines.last() else {
            return;
        };
        let a = prev.b;
        if (a - p).length_squared() < 0.9 {
            return;
        }
        self.drawing = self.append(Segment { a, b: p }, false);
    }

    fn append(&mut self, line: Segment, new: bool) -> bool {
        if self.lines.len() >= MAX_POINTS || (line.b - line.a).length() > 16384. {
            return false;
        }
        if !self.paint(line, self.lines.len()) {
            return false;
        }
        if new {
            self.strokes.push(self.lines.len());
        }
        self.lines.push(line);
        self.changed();
        true
    }
}

// A new mark can approach a cat that was sitting completely still.
// Transfer the weight across diagonal pairs and resettle in the same
// posture. Keep the root exclusively in the collision solver.
#[derive(Default)]
pub(super) struct Sidestep {
    amount: f32,
    phase: f32,
    direction: Vec2,
}
impl Sidestep {
    pub fn active(&self) -> bool {
        self.amount > 0.001
    }
    pub fn update(&mut self, d: Vec2, dt: f32, n: f32) {
        let travel = desk(d);
        let moving = travel.length_squared() > 0.0001;
        let dt = dt.clamp(0., 0.08);
        if moving {
            self.direction = travel.normalize_or_zero();
            self.phase = (self.phase + (travel.length() / (n * 0.17)).min(dt * 4.)).fract();
        }
        let rate = if moving { 18. } else { 15. };
        self.amount += (f32::from(moving) - self.amount) * (1. - (-dt * rate).exp());
        if !moving && !self.active() {
            *self = Self::default();
        }
    }
    pub fn animate(&self, p: &mut crate::pose::Pose, yaw: f32) {
        if !self.active() {
            return;
        }
        let (s, c) = yaw.sin_cos();
        let side = self.direction.dot(vec2(c, -s));
        let along = self.direction.dot(vec2(s, c));
        let lift = self.amount;
        let wave = (self.phase * std::f32::consts::TAU).sin();
        let mut step = crate::pose::stand();
        step.eye_open = p.eye_open;
        step.head_yaw = p.head_yaw;
        step.head_pitch = p.head_pitch;
        step.look = p.look;
        step.tail_side = p.tail_side;
        step.tail_lift = p.tail_lift;
        *p = p.lerp(&step, 0.62 * lift);
        for (i, paw) in p.paws.iter_mut().enumerate() {
            let sign = if i == 0 || i == 3 { 1. } else { -1. };
            let phase = (self.phase * std::f32::consts::TAU).cos() * sign;
            paw.x -= phase * side * 4.6 * lift;
            paw.z -= phase * along * 5.4 * lift;
            paw.y += 7. * (sign * wave).max(0.) * lift;
        }
        p.chest.y += 1.6 * lift * wave.abs();
        p.head_pitch += 0.16 * lift;
        p.tail_side -= 0.42 * side * lift;
    }
}
