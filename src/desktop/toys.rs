// SPDX-License-Identifier: AGPL-3.0-only
//! Independent, click-through desktop toys. Positions and velocities live
//! in desktop points. No play action generates an OS mouse or keyboard event.
use super::Input;
use crate::{
    model::{Renderer, Strike},
    motion::{GROUND_Y, wrap},
    pose::{Pose, Vec2, vec2, vec3},
    raster::smooth,
    settings::Settings,
    yarn::{Design, Pointer, Style},
};

// A crouched cat viewed from behind occupies less room above its feet
// than a standing one. The host and approach use the same extra space.
const CROUCH_ROOM: Vec2 = vec2(0.04, 0.18);

#[derive(Clone, Copy)]
struct Board {
    min: Vec2,
    max: Vec2,
}
impl Board {
    fn from(i: Input) -> Self {
        Self {
            min: vec2(i.x - i.left, i.y - i.top),
            max: vec2(i.x + i.right, i.y + i.bottom),
        }
    }
    fn inside(self, p: Vec2) -> bool {
        p.x >= self.min.x && p.y >= self.min.y && p.x <= self.max.x && p.y <= self.max.y
    }
    fn stance(self, p: Vec2, n: f32) -> Vec2 {
        let center = (self.min + self.max) * 0.5;
        vec2(
            p.x.clamp(
                (self.min.x + n * 0.36 + 2.).min(center.x),
                (self.max.x - n * 0.36 - 2.).max(center.x),
            ),
            p.y.clamp(
                (self.min.y + n * 0.59 + 2.).min(center.y),
                (self.max.y - n * 0.17 - 2.).max(center.y),
            ),
        )
    }
    fn limit(self, p: Vec2, margin: f32) -> Vec2 {
        let center = (self.min + self.max) * 0.5;
        let bound = |x: f32, min: f32, max: f32, mid: f32| {
            x.clamp((min + margin).min(mid), (max - margin).max(mid))
        };
        vec2(
            bound(p.x, self.min.x, self.max.x, center.x),
            bound(p.y, self.min.y, self.max.y, center.y),
        )
    }

    // Follow a short arc when the intended pushing side is behind the
    // ball. Sample only the next step of the arc so it follows a moving
    // target, with the same speed budget as an ordinary approach.
    fn around(self, from: Vec2, ball: Vec2, to: Vec2, n: f32, radius: f32) -> Vec2 {
        let here = from - ball;
        let end = to - ball;
        if here.length() > n * 0.78 || here.length() < 0.1 || end.length() < 0.1 {
            return to;
        }
        let angle = here.y.atan2(here.x);
        let arc = wrap(end.y.atan2(end.x) - angle);
        if arc.abs() < 0.84 {
            return to;
        }
        let waypoint = angle + arc.signum() * 0.78;
        // The point we steer is on the ground between the feet. When
        // passing below the ball, leave room for the head above it.
        let clearance = radius + n * (0.19 + 0.22 * waypoint.sin().max(0.));
        let next = self.stance(ball + vec2(waypoint.cos(), waypoint.sin()) * clearance, n);
        if (next - from).length() < 0.5 {
            to
        } else {
            next
        }
    }
}

pub(crate) struct Toy {
    pub pos: Vec2,
    pub lift: f32,
    pub art: Pointer,
    pub size: f32,
    velocity: Vec2,
    model: Design,
    pub(super) radius: f32,
}
impl Toy {
    pub fn origin(&self, point: Vec2) -> Vec2 {
        self.pos - point - Vec2::splat(self.size * 0.5) - vec2(0., self.lift)
    }
    fn kick(&mut self, at: Vec2, v: Vec2, reach: f32) {
        let delta = self.pos - at;
        let len = delta.length();
        if len >= self.radius + reach || v.length() < 25. {
            return;
        }
        let normal = if len > 0.1 {
            delta / len
        } else {
            v.normalize_or_zero()
        };
        let speed = (v - self.velocity).dot(normal);
        if speed > 0. {
            self.velocity += normal * (speed * 0.62).min(255.);
            self.pos += normal * ((self.radius + reach - len) * 0.18).min(self.radius * 0.22);
        }
    }
    fn step(&mut self, dt: f32, board: Board, drag: f32) {
        self.pos += self.velocity * dt;
        let clamped = board.limit(self.pos, self.radius + 2.);
        if clamped.x != self.pos.x {
            self.velocity.x *= -0.70;
        }
        if clamped.y != self.pos.y {
            self.velocity.y *= -0.70;
        }
        self.pos = clamped;
        self.velocity *= (-drag * dt).exp();
        if self.velocity.length() < 2.5 {
            self.velocity = Vec2::ZERO;
        }
    }
}

// One ball owns a press until every button is up. Pointer motion can
// displace it, but collisions never accelerate the ball being held.
struct Grab {
    index: usize,
    offset: Vec2,
    speed: Vec2,
    quiet: f32,
    travel: f32,
}

impl Grab {
    fn move_to(&mut self, b: &mut Toy, point: Vec2, board: Board, dt: f32) {
        let old = b.pos;
        let next = board.limit(point + self.offset, b.radius + 2.);
        let d = next - old;
        self.travel += d.length();
        if d.length() < 0.1 {
            self.quiet += dt;
        } else {
            self.quiet = 0.;
        }
        let velocity = d / dt;
        let bounded = velocity * (2200. / velocity.length().max(2200.));
        self.speed = self.speed.lerp(bounded, 1. - (-34. * dt).exp());
        b.pos = next;
        b.velocity = Vec2::ZERO;
        b.lift = 0.;
    }

    fn throw_velocity(&self, radius: f32) -> Vec2 {
        if self.travel < radius.max(6.) || self.quiet > 0.065 || self.speed.length() < 145. {
            return Vec2::ZERO;
        }
        self.speed * 0.95
    }
}

fn nearest(balls: &[Toy], start: Vec2, end: Vec2) -> Option<usize> {
    let d = end - start;
    let mut best = f32::INFINITY;
    let mut found = None;
    for (index, b) in balls.iter().enumerate() {
        let center = b.pos - vec2(0., b.lift);
        let t = ((center - start).dot(d) / d.length_squared().max(0.001)).clamp(0., 1.);
        let distance = (center - start - d * t).length();
        if distance <= b.radius + 3. && distance < best {
            found = Some(index);
            best = distance;
        }
    }
    found
}

fn bump_free(held: &Toy, free: &mut Toy, dir: Vec2) {
    let diff = free.pos - held.pos;
    let length = diff.length();
    let excess = held.radius + free.radius - length;
    if excess <= 0. {
        return;
    }
    let normal = if length > 0.01 {
        diff / length
    } else if dir.length() > 0.1 {
        dir.normalize_or_zero()
    } else {
        vec2(1., 0.)
    };
    free.pos += normal * excess;
    let push = (dir - free.velocity).dot(normal).max(0.).min(210.);
    free.velocity += normal * push;
}

fn collide(a: &mut Toy, b: &mut Toy) {
    let d = b.pos - a.pos;
    let len = d.length();
    let depth = a.radius + b.radius - len;
    if depth <= 0. {
        return;
    }
    let axis = if len < 0.01 { vec2(1., 0.) } else { d / len };
    a.pos -= axis * (depth * 0.5);
    b.pos += axis * (depth * 0.5);
    let impulse = (a.velocity - b.velocity).dot(axis).max(0.) * 0.88;
    a.velocity -= axis * impulse;
    b.velocity += axis * impulse;
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
enum Phase {
    #[default]
    Rest,
    Notice,
    Track,
    Hook,
    Offer,
    Approach,
    Reach,
    Carry,
    Release,
    Watch,
}

#[derive(Clone, Copy)]
pub(super) struct Action {
    pub ground: Vec2,
    pub look: Vec2,
    contact: Vec2,
    pub yaw: f32,
    weight: f32,
    radius: f32,
    pose: f32,
}
impl Action {
    pub fn clearance(self) -> Vec2 {
        CROUCH_ROOM * self.pose
    }

    pub fn paint(self, pose: &mut Pose, render: &mut Renderer, foot: Vec2, density: f32) {
        let k = self.pose;
        if k <= 0. {
            return;
        }
        let back = smooth(-self.yaw.cos());
        pose.chest = pose.chest.lerp(vec3(0., 29., 12.), k);
        pose.head = pose.head.lerp(vec3(0., 56., 14. - 10. * back), k);
        pose.head_pitch += (0.2 - pose.head_pitch) * k;
        pose.tail_lift += (1.04 - pose.tail_lift) * k;
        let radius = self.radius * density;
        let spot = (foot + self.contact - self.ground) * density;
        let (mid, offset) = crate::yarn::pads(
            foot * density - spot,
            foot.x * 2. * density,
            radius,
            1.,
            back,
        );
        render.drag_view = GROUND_Y + (0.10 + 0.47 * back) * k;
        render.paw_support = k;
        render.strike = Some(Strike {
            target: spot + mid,
            pad_offset: offset,
            clip: (0., 0., 1e5, 1e5),
            mask: 3,
            partner: 1.,
            reach: k,
            up: 0.14,
            windup: (1. - k) * k * 0.8,
            edges: (-1e4, 1e4),
            raised: None,
        });
    }
    pub fn attention(self) -> f32 {
        self.weight
    }
}

#[derive(Default)]
pub(crate) struct World {
    pub balls: Vec<Toy>,
    pub(super) action: Option<Action>,
    board: Option<Board>,
    previous: Option<(Vec2, Vec2)>,
    phase: Phase,
    grab: Option<Grab>,
    down_edge: Option<Vec2>,
    up_edge: Option<Vec2>,
    down: bool,
    protected: Option<(usize, f32)>,
    fetching: bool,
    rescue: Vec2,
    destination: Vec2,
    fly_time: f32,
    age: f32,
    delay: f32,
    which: usize,
    dir: Vec2,
    release_point: Vec2,
    yaw: f32,
    random: u64,
    moving: bool,
}
impl World {
    pub fn rescale(&mut self, k: f32) {
        if let Some(area) = &mut self.board {
            area.min *= k;
            area.max *= k;
        }
        for ball in &mut self.balls {
            ball.pos *= k;
            ball.velocity *= k;
        }
        self.reset_tracking();
    }
    pub fn reset_tracking(&mut self) {
        self.previous = None;
        self.grab = None;
        self.protected = None;
        self.down = false;
        self.down_edge = None;
        self.up_edge = None;
        self.rest(2.2);
    }
    fn rest(&mut self, wait: f32) {
        self.phase = Phase::Rest;
        self.fetching = false;
        self.fly_time = 0.;
        self.age = 0.;
        self.delay = wait;
        self.action = None;
        for b in &mut self.balls {
            b.lift = 0.;
        }
    }
    fn enter(&mut self, phase: Phase) {
        self.age = 0.;
        self.phase = phase;
    }
    fn next(&mut self) -> f32 {
        if self.random == 0 {
            self.random = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64
                | 1;
        }
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        ((self.random >> 40) as u32) as f32 / 16777216.
    }
    fn design(&self, cfg: &Settings, index: usize) -> Design {
        if cfg.toy_mixed {
            cfg.yarn_model
                .preset([Style::Yarn, Style::Tennis, Style::Soccer][index % 3])
        } else {
            cfg.yarn_model.clone()
        }
    }
    pub fn sync(&mut self, cfg: &Settings) {
        for i in 0..self.balls.len() {
            let design = self.design(cfg, i);
            let toy = &mut self.balls[i];
            if toy.model != design {
                toy.art.set_model(&design);
                toy.model = design;
            }
        }
        if !cfg.toys_enabled {
            *self = Self::default();
        }
    }
    fn populate(&mut self, cfg: &Settings, i: Input, ground: Vec2, board: Board) {
        let count = usize::from(cfg.toy_count.clamp(1, 24));
        if count < self.balls.len() {
            self.balls.truncate(count);
            if self.which >= count {
                self.rest(1.);
            }
        }
        while self.balls.len() < count {
            let model = self.design(cfg, self.balls.len());
            let radius = i.points * model.size / 200.;
            let mut pos = ground;
            for k in 0..18 {
                let a = self.next() * std::f32::consts::TAU;
                let distance = i.points * (0.86 + 1.75 * self.next()) + k as f32 * radius;
                pos = board.limit(ground + vec2(a.cos(), a.sin()) * distance, i.points * 0.55);
                if self
                    .balls
                    .iter()
                    .all(|b| (b.pos - pos).length() > radius * 3.)
                    && (pos - ground).length() > radius * 4.
                {
                    break;
                }
            }
            let mut art = Pointer::default();
            art.set_model(&model);
            self.balls.push(Toy {
                pos,
                radius,
                art,
                model,
                velocity: Vec2::ZERO,
                lift: 0.,
                size: 0.,
            });
        }
    }
    pub(super) fn held(&self) -> Option<(Vec2, f32)> {
        let grab = self.grab.as_ref()?;
        let b = self.balls.get(grab.index)?;
        Some((b.pos, b.radius))
    }

    fn control(
        &mut self,
        cfg: &Settings,
        i: Input,
        board: Board,
        dt: f32,
        point: Vec2,
        old_mouse: Vec2,
        yaw: f32,
    ) {
        let down = i.buttons != 0;
        let release = self.up_edge.take().unwrap_or(point);
        let start = self
            .down_edge
            .take()
            .unwrap_or(if self.down { old_mouse } else { point });
        if self
            .grab
            .as_ref()
            .is_some_and(|g| g.index >= self.balls.len())
        {
            self.grab = None;
        }
        if down && !self.down && self.fetching {
            self.rest(1.);
        }
        if down
            && self.grab.is_none()
            && board.inside(point)
            && let Some(index) = nearest(&self.balls, start, point)
        {
            let b = &self.balls[index];
            // Preserve the initial grab location. A swept acquisition takes
            // the point of impact instead of a stale frame's displacement.
            let delta = b.pos - start;
            let offset = delta * (b.radius / delta.length().max(b.radius));
            self.rest(1.8);
            self.grab = Some(Grab {
                index,
                offset,
                speed: Vec2::ZERO,
                quiet: 0.,
                travel: 0.,
            });
        }
        self.down = down;
        if let Some(grab) = &mut self.grab {
            let index = grab.index;
            let b = &mut self.balls[index];
            if down {
                grab.move_to(b, point, board, dt);
                return;
            }
            if release != old_mouse {
                grab.move_to(b, release, board, dt);
            }
            let launch = grab.throw_velocity(b.radius);
            b.velocity = launch;
            self.grab = None;
            self.protected = Some((index, 0.42));
            self.age = 0.;
            if cfg.toy_fetch && cfg.actions_enabled && !cfg.attached() && launch != Vec2::ZERO {
                self.which = index;
                self.fetching = true;
                self.yaw = yaw;
                self.enter(Phase::Track);
            }
        }
    }

    pub(super) fn update(&mut self, cfg: &Settings, i: Input, ground: Vec2, yaw: f32) {
        if !cfg.toys_enabled || !cfg.pet_visible {
            if !self.balls.is_empty() {
                *self = Self::default();
            }
            return;
        }
        if i.paint == 0 {
            if i.buttons != 0 && !self.down && self.down_edge.is_none() {
                self.down_edge = Some(vec2(i.x, i.y));
            } else if i.buttons == 0 {
                self.down_edge = None;
                if self.grab.is_some() && self.up_edge.is_none() {
                    self.up_edge = Some(vec2(i.x, i.y));
                }
            }
            return;
        }
        let dt = i.dt.clamp(0.0001, 0.1);
        let point = vec2(i.x, i.y);
        let current = Board::from(i);
        if !cfg.follow_enabled
            && current.inside(ground)
            && self.board.is_some_and(|old| !old.inside(ground))
        {
            self.balls.clear();
            self.board = None;
            self.reset_tracking();
        }
        let board = *self.board.get_or_insert(current);
        self.populate(cfg, i, ground, board);
        let (old_cat, old_mouse) = self
            .previous
            .replace((ground, point))
            .unwrap_or((ground, point));
        let velocity = (ground - old_cat) / dt;
        let mut before = [Vec2::ZERO; 24];
        for (out, b) in before.iter_mut().zip(&mut self.balls) {
            *out = b.pos;
            b.radius = i.points * b.model.size / 200.;
        }
        self.protected = self
            .protected
            .and_then(|(id, left)| (left > dt).then_some((id, left - dt)));
        self.control(cfg, i, board, dt, point, old_mouse, yaw);
        let held = self.grab.as_ref().map(|g| g.index);
        let protected = self.protected.map(|p| p.0);
        let controlled = held.or_else(|| {
            matches!(self.phase, Phase::Hook | Phase::Carry | Phase::Reach).then_some(self.which)
        });
        let steps = (dt * 120.).ceil() as usize;
        for tick in 1..=steps {
            let u = tick as f32 / steps as f32;
            for (index, b) in self.balls.iter_mut().enumerate() {
                if controlled == Some(index) {
                    continue;
                }
                // Hovering near a ball should let the player get hold of
                // it. Do not spend the same input again as a cat impact.
                let hover = (point - b.pos).length() < b.radius + i.points * 0.18;
                if cfg.follow_enabled
                    && !self.fetching
                    && !self.down
                    && !hover
                    && Some(index) != protected
                    && (ground - old_cat).length() < i.points * 0.80
                {
                    b.kick(old_cat.lerp(ground, u), velocity, i.points * 0.12);
                }
                b.step(dt / steps as f32, board, 2.65 / cfg.toy_inertia);
            }
            for k in 1..self.balls.len() {
                let (left, right) = self.balls.split_at_mut(k);
                for (j, a) in left.iter_mut().enumerate() {
                    if controlled == Some(j) {
                        bump_free(a, &mut right[0], (a.pos - before[j]) / dt);
                    } else if controlled == Some(k) {
                        bump_free(&right[0], a, (right[0].pos - before[k]) / dt);
                    } else {
                        collide(a, &mut right[0]);
                    }
                }
            }
        }
        if held.is_none()
            && cfg.actions_enabled
            && board.inside(ground)
            && if self.fetching {
                cfg.toy_fetch && !cfg.attached()
            } else {
                !cfg.follow_enabled && cfg.toy_autoplay
            }
        {
            self.play(dt, ground, yaw, i.points, board, point, cfg);
        } else if self.phase != Phase::Rest || self.action.is_some() {
            self.rest(2.2);
        }
        self.moving = self.action.is_some() || held.is_some();
        let mut colliders = [(Vec2::ZERO, 0.); 25];
        for (j, b) in self.balls.iter_mut().enumerate() {
            b.pos = board.limit(b.pos, b.radius + 2.);
            colliders[j] = (b.pos, b.radius);
        }
        let count = self.balls.len();
        let body = (ground - vec2(0., i.points * 0.07), i.points * 0.115);
        for (index, (b, old)) in self.balls.iter_mut().zip(before).enumerate() {
            b.art.roll(b.pos - old, b.radius);
            let other = colliders[index];
            colliders[index] = body;
            self.moving |= b.art.simulate_thread(
                &b.model,
                dt,
                b.pos,
                b.radius,
                b.lift,
                board.min,
                board.max,
                &colliders[..count],
            );
            colliders[index] = other;
            self.moving |= b.velocity.length_squared() > 0.;
            b.art.raster(&b.model, b.radius * i.scale);
            b.size = b.art.side as f32 / i.scale;
        }
    }

    pub fn moving(&self) -> bool {
        self.moving
    }

    fn play(
        &mut self,
        dt: f32,
        ground: Vec2,
        prev_yaw: f32,
        points: f32,
        board: Board,
        mouse: Vec2,
        cfg: &Settings,
    ) {
        let deliver = cfg.toy_fetch;
        self.age += dt;
        if self.phase == Phase::Rest {
            if self.age < self.delay.max(1.6) {
                return;
            }
            self.which =
                ((self.next() * self.balls.len() as f32) as usize).min(self.balls.len() - 1);
            self.yaw = prev_yaw;
            self.enter(Phase::Notice);
        }
        let phase = self.phase;
        let age = self.age;
        let b = &mut self.balls[self.which];
        let r = b.radius;
        let mut at = ground;
        let mut paw = 0.;
        let mut weight = 1.;
        let mut next = None;
        let mut aim = b.pos - ground;
        let mouse = board.limit(mouse, 0.);
        let handoff = |p: Vec2| {
            // Leave the tip visible, with the nearest side of the ball
            // immediately beside it. Aim inward when the mouse is at a wall.
            let mut side = (p - mouse).normalize_or_zero();
            if side == Vec2::ZERO {
                side = vec2(-1., 0.);
            }
            let distance = r * 1.92 + 6.;
            let candidate = board.limit(mouse + side * distance, r + 3.);
            if (candidate - mouse).length() >= distance - 0.2 {
                candidate
            } else {
                let open = (board.limit(mouse, distance + r + 3.) - mouse).normalize_or_zero();
                board.limit(mouse + open * distance, r + 3.)
            }
        };
        let approach = |from: Vec2, to: Vec2, budget: f32| {
            let delta = to - from;
            from + delta * (budget / delta.length().max(budget).max(0.001))
        };
        let stand = |area: Board, p: Vec2, dir: Vec2| {
            let yaw = dir.x.atan2(dir.y / GROUND_Y);
            area.stance(
                p + crate::yarn::stance(yaw, r, points, smooth(-yaw.cos())),
                points,
            )
        };
        match phase {
            Phase::Notice | Phase::Track => {
                weight = smooth(age / 0.34);
                if age > 0.42 && (b.velocity.length() < points * 1.25 || age > 1.25) {
                    self.destination = if deliver {
                        handoff(b.pos)
                    } else {
                        let angle = (self.random % 360) as f32 * std::f32::consts::TAU / 360.;
                        board.limit(
                            b.pos + vec2(angle.cos(), angle.sin()) * points,
                            points * 0.5,
                        )
                    };
                    self.dir = (self.destination - b.pos).normalize_or_zero();
                    if self.dir == Vec2::ZERO {
                        self.dir = vec2(1., 0.);
                    }
                    next = Some(Phase::Approach);
                }
            }
            Phase::Approach => {
                if deliver {
                    self.destination = handoff(b.pos);
                }
                let home = board.limit(b.pos, points * 0.63 + r);
                let hook = (home - b.pos).length() > r * 0.22;
                let toward = (self.destination - b.pos).normalize_or_zero();
                if toward != Vec2::ZERO {
                    self.dir = toward;
                }
                let behind = stand(board, b.pos, self.dir);
                let aim_at = if hook {
                    board.stance(
                        b.pos + (home - b.pos).normalize_or_zero() * (r + 0.13 * points),
                        points,
                    )
                } else {
                    board.around(ground, b.pos, behind, points, r)
                };
                let d = (aim_at - ground).length();
                let speed = (points * 2.75).min(72. + d * 4.) * smooth(age / 0.22);
                at = approach(ground, aim_at, speed * dt);
                aim = (aim_at - ground).lerp(b.pos - ground, smooth(1. - d / (points * 0.44)));
                if d < 2.5
                    && (hook || (behind - ground).length() < 2.5)
                    && b.velocity.length() < 65.
                {
                    b.velocity = Vec2::ZERO;
                    if hook {
                        self.release_point = b.pos;
                        self.rescue = home;
                        next = Some(Phase::Hook);
                    } else {
                        next = Some(Phase::Reach);
                    }
                }
            }
            Phase::Hook => {
                // There is no room to stand behind a ball at a wall.
                // Walk in from the open side, hook it out and step back
                // with it. Then change sides for the actual push.
                let u = smooth((age - 0.18) / 0.52);
                let inward = (self.rescue - self.release_point).normalize_or_zero();
                b.pos = self.release_point.lerp(self.rescue, u);
                b.lift = (u * std::f32::consts::PI).sin().abs() * 0.22 * r;
                paw = smooth(age / 0.16) * smooth((0.84 - age) / 0.18);
                let space = CROUCH_ROOM * (paw * points);
                let area = Board {
                    min: board.min - space,
                    max: board.max + vec2(space.x, 0.),
                };
                at = approach(ground, stand(area, b.pos, -inward), dt * points * 1.65);
                if age > 0.84 {
                    b.lift = 0.;
                    next = Some(Phase::Approach);
                }
            }
            Phase::Reach => {
                paw = smooth(age / 0.28);
                if age >= 0.3 {
                    self.fly_time = 0.;
                    next = Some(Phase::Carry);
                }
            }
            Phase::Carry => {
                paw = 1.;
                if deliver {
                    let desired = handoff(b.pos);
                    self.destination = approach(self.destination, desired, points * 3. * dt);
                }
                let to_goal = self.destination - b.pos;
                let dist = to_goal.length();
                if dist > 0.1 {
                    let turn = wrap(to_goal.y.atan2(to_goal.x) - self.dir.y.atan2(self.dir.x));
                    let angle = self.dir.y.atan2(self.dir.x) + turn.clamp(-dt * 5.5, dt * 5.5);
                    self.dir = vec2(angle.cos(), angle.sin());
                }
                // Reach pressure ramps up, keeps contact around corners
                // and eases off within a paw length of the hand-off.
                let effort = smooth(age / 0.21);
                let settle = smooth(dist / (points * 0.35));
                let pace = (0.47 + 1.38 * settle) * points;
                let step = (dt * pace * effort).min(dist);
                self.fly_time += step / r;
                b.pos = board.limit(b.pos + self.dir * step, r + 2.);
                b.lift = effort
                    * settle
                    * r
                    * (0.38
                        * (self.fly_time * 0.78)
                            .min(std::f32::consts::PI)
                            .sin()
                            .max(0.));
                at = approach(ground, stand(board, b.pos, self.dir), dt * points * 2.4);
                aim = self.dir;
                if dist < 3. || age > 10. {
                    b.lift = 0.;
                    b.velocity = self.dir
                        * if deliver {
                            // Integrate the same exponential drag as step().
                            // Leave about a quarter-radius gap to the tip,
                            // even with the slipperiest toy setting.
                            let coast = (r * 0.67 + 4.) * 2.65 / cfg.toy_inertia;
                            (r * 2.).clamp(36., 48.).min(coast + 2.5)
                        } else {
                            (points * 1.4).min(420.)
                        };
                    self.release_point = b.pos;
                    next = Some(Phase::Release);
                }
            }
            Phase::Release => {
                paw = smooth(1. - age / 0.2);
                if age > 0.21 {
                    next = Some(Phase::Watch);
                }
            }
            Phase::Watch => {
                if age > 1.15 {
                    next = Some(Phase::Offer);
                }
            }
            Phase::Offer => {
                weight = smooth((1.4 - age) / 0.50);
                if age > 1.4 {
                    next = Some(Phase::Rest);
                }
            }
            Phase::Rest => return,
        }
        let target = aim.x.atan2(aim.y / GROUND_Y);
        let max = dt
            * if matches!(phase, Phase::Watch | Phase::Offer) {
                2.6
            } else {
                6.5
            };
        self.yaw = wrap(self.yaw + wrap(target - self.yaw).clamp(-max, max));
        let visible = b.pos - vec2(0., b.lift);
        let contact = if phase == Phase::Release {
            self.release_point
        } else {
            visible
        };
        self.action = Some(Action {
            ground: at,
            look: mouse.lerp(visible, weight),
            contact,
            yaw: self.yaw,
            weight,
            radius: r,
            pose: paw,
        });
        if let Some(next) = next {
            if next == Phase::Rest {
                let pause = 5. + self.next() * 9.;
                self.rest(pause);
            } else {
                self.enter(next);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Pet;
    fn config() -> Settings {
        Settings {
            toys_enabled: true,
            toy_count: 3,
            toy_mixed: true,
            ..Settings::desktop()
        }
    }
    fn scene() -> Input {
        Input {
            paint: 1,
            dt: 1. / 60.,
            x: 460.,
            y: 320.,
            left: 460.,
            top: 320.,
            right: 460.,
            bottom: 320.,
            points: 112.,
            scale: 1.,
            ..Default::default()
        }
    }
    fn world(settings: &Settings) -> World {
        let mut world = World {
            random: 17,
            ..Default::default()
        };
        world.update(settings, scene(), vec2(460., 320.), 0.);
        world
    }
    fn at(p: Vec2, buttons: u8) -> Input {
        Input {
            x: p.x,
            y: p.y,
            left: p.x,
            top: p.y,
            right: 920. - p.x,
            bottom: 640. - p.y,
            buttons,
            ..scene()
        }
    }

    #[test]
    fn held_ball_keeps_its_offset_around_turns_and_rests_after_a_pause() {
        let mut cfg = config();
        cfg.cursor_collision = true;
        cfg.toy_count = 2;
        let mut w = world(&cfg);
        let mut p = vec2(460., 320.);
        let offset = vec2(2., -1.);
        w.balls[0].pos = p + offset;
        w.balls[1].pos = p + vec2(42., 0.);
        w.balls[1].velocity = vec2(-110., 0.);
        w.update(&cfg, at(p, 0), p - vec2(5., 0.), 0.);
        assert_eq!(w.balls[0].velocity, Vec2::ZERO);
        w.update(&cfg, at(p, 1), p, 0.);
        for dir in 1..=8 {
            for _ in 0..12 {
                p += crate::settings::direction(dir).unwrap() * 4.;
                w.update(&cfg, at(p, 1 << (dir % 3)), p - vec2(4., 0.), 0.);
                assert_eq!(w.held().unwrap().0, p + offset);
                assert_eq!(w.balls[0].velocity, Vec2::ZERO);
            }
        }
        for _ in 0..8 {
            w.update(&cfg, at(p, 1), p, 0.);
        }
        w.update(&cfg, at(p, 0), p, 0.);
        assert!(w.held().is_none() && !w.fetching);
        assert_eq!(w.balls[0].velocity, Vec2::ZERO);
    }

    #[test]
    fn a_swept_grab_uses_the_first_contact_offset_not_the_whole_stroke() {
        let mut cfg = config();
        cfg.toy_count = 1;
        let mut w = world(&cfg);
        let p = vec2(460., 320.);
        w.balls[0].pos = p;
        w.update(&cfg, at(p - vec2(84., 0.), 1), p, 0.);
        w.update(&cfg, at(p + vec2(17., 0.), 1), p, 0.);
        let (center, r) = w.held().unwrap();
        assert!((center.x - p.x - 17. - r).abs() < 0.01);
        assert_eq!(w.balls[0].velocity, Vec2::ZERO);
    }

    #[test]
    fn a_moving_grip_reaches_the_near_face_on_all_eight_bearings() {
        for bearing in 1..=8 {
            let mut pet = Pet::new();
            let cfg = &mut pet.scene.motion.settings;
            cfg.cursor = "native".into();
            cfg.cursor_collision = false;
            cfg.toy_count = 1;
            cfg.toys_enabled = true;
            pet.sync_tracking();
            pet.sample(scene());
            let p = vec2(460., 320.);
            pet.toys.balls[0].pos = p;
            let axis = crate::settings::direction(bearing).unwrap();
            for t in 0..96 {
                let input = at(p + axis * (t as f32 - 41.).max(0.) * 2.8, 1);
                let f = pet.sample(input);
                if t > 91 {
                    let (center, r) = pet.toys.held().unwrap();
                    assert_eq!(center, vec2(input.x, input.y));
                    let skin = &pet.scene.render;
                    assert!(skin.paw_support > 0.9);
                    for (x, y) in skin.forepaws {
                        let contact = vec2(x + f.x, y + f.y);
                        assert!(
                            (contact.length() - r).abs() < 0.15 * r,
                            "{bearing} {contact:?}"
                        );
                        if bearing == 7 {
                            assert!(
                                contact.y > 0. && skin.head_pos.1 + f.y > 1.4 * r,
                                "upward {contact:?}, head {}, r {r}, pitch {}, heading {}",
                                skin.head_pos.1 + f.y,
                                skin.drag_view,
                                pet.scene.motion.heading()
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn edges_between_paints_use_the_release_position_and_never_throw_twice() {
        let mut cfg = config();
        cfg.toy_count = 1;
        cfg.toy_fetch = false;
        let mut w = world(&cfg);
        let p = vec2(460., 320.);
        w.balls[0].pos = p;
        w.update(
            &cfg,
            Input {
                paint: 0,
                ..at(p, 1)
            },
            p,
            0.,
        );
        w.update(&cfg, at(p + vec2(15., 0.), 1), p, 0.);
        assert!(w.held().is_some());
        w.update(
            &cfg,
            Input {
                paint: 0,
                ..at(p + vec2(31., 0.), 0)
            },
            p,
            0.,
        );
        w.update(&cfg, at(p - vec2(128., 0.), 0), p, 0.);
        let speed = w.balls[0].velocity.x;
        assert!(speed > 200. && !w.fetching && w.balls[0].pos.x > 491.);
        w.update(&cfg, at(p, 0), p, 0.);
        assert!(w.balls[0].velocity.x < speed);
    }

    #[test]
    fn fetch_after_a_throw_works_while_following_or_parked_and_can_repeat() {
        for follow in [true, false] {
            let mut pet = Pet::new();
            let cfg = &mut pet.scene.motion.settings;
            cfg.toys_enabled = true;
            cfg.toy_count = 1;
            cfg.toy_fetch = true;
            cfg.follow_enabled = follow;
            cfg.cursor_mode = false;
            cfg.toy_autoplay = false;
            cfg.cursor = "native".into();
            cfg.toy_inertia = if follow { 1. } else { 3. };
            pet.sync_tracking();
            pet.sample(scene());
            pet.toys.balls[0].pos = vec2(460., 320.);
            for dir in [vec2(1., 0.), vec2(-0.9, 0.4)] {
                let start = pet.toys.balls[0].pos;
                for tick in 0..35 {
                    pet.sample(at(start + dir * (tick as f32 - 20.).max(0.) * 8., 1));
                }
                let dest = start + dir * 112.;
                pet.sample(at(dest, 0));
                assert!(pet.toys.fetching && pet.toys.balls[0].velocity.dot(dir) > 260.);
                let mut carry = false;
                let mut last = pet.last_ground.unwrap();
                for t in 0..900 {
                    pet.sample(at(dest, 0));
                    let ground = pet.last_ground.unwrap();
                    assert!(
                        (ground - last).length() < 8.,
                        "{follow} frame {t} {:?} {last:?} {ground:?}",
                        pet.toys.phase
                    );
                    last = ground;
                    carry |= pet.toys.phase == Phase::Carry;
                    if pet.toys.phase == Phase::Offer {
                        break;
                    }
                }
                let b = &pet.toys.balls[0];
                let gap = (b.pos - dest).length();
                assert!(
                    carry
                        && pet.toys.phase == Phase::Offer
                        && gap < 3. * b.radius
                        && gap > b.radius,
                    "{follow} {:?} {gap} {carry}",
                    pet.toys.phase
                );
                if dir.x < 0. {
                    for t in 0..115 {
                        pet.sample(at(dest, 0));
                        let ground = pet.last_ground.unwrap();
                        assert!(
                            (ground - last).length() < 11.,
                            "end of fetch {follow} {t} {last:?} {ground:?}"
                        );
                        last = ground;
                    }
                    assert!(pet.toys.action.is_none());
                }
            }
        }
    }

    #[test]
    fn hook_brings_a_ball_in_from_every_edge_and_corner() {
        let mut cfg = config();
        cfg.toy_count = 1;
        cfg.follow_enabled = false;
        cfg.toy_fetch = true;
        cfg.toy_autoplay = true;
        let center = vec2(460., 320.);
        for dir in 1..=8 {
            let mut pet = Pet::new();
            pet.scene.motion.settings = cfg.clone();
            pet.sync_tracking();
            pet.sample(scene());
            let radius = pet.toys.balls[0].radius;
            let edge = Board::from(scene()).limit(
                center + crate::settings::direction(dir).unwrap() * 1000.,
                radius + 2.,
            );
            pet.toys.balls[0].pos = edge;
            pet.toys.age = 2.;
            let mut ground = pet.last_ground.unwrap();
            let mut hooked = false;
            for _ in 0..800 {
                pet.sample(scene());
                let next = pet.last_ground.unwrap();
                assert!(
                    (next - ground).length() < 6.,
                    "edge {dir}: {ground:?} {next:?}"
                );
                ground = next;
                hooked |= pet.toys.phase == Phase::Hook;
                if pet.toys.phase == Phase::Offer {
                    break;
                }
            }
            let w = &pet.toys;
            assert!(
                hooked && (w.balls[0].pos - center).length() < 3. * radius,
                "edge {dir} {:?} {:?} {ground:?}",
                w.phase,
                w.balls[0].pos
            );
        }
    }

    #[test]
    fn count_styles_and_fade_are_independent_of_the_pointer() {
        let mut cfg = config();
        cfg.cursor = "native".into();
        cfg.yarn_model.opacity = 45;
        let mut w = world(&cfg);
        assert_eq!(w.balls.len(), 3);
        for (i, style) in [Style::Yarn, Style::Tennis, Style::Soccer]
            .into_iter()
            .enumerate()
        {
            let b = &w.balls[i];
            assert_eq!(b.model.style, style);
            assert!(b.art.pixels.iter().all(|px| px >> 24 <= 116));
            assert!(b.art.pixels.iter().any(|px| px >> 24 > 104));
        }
        cfg.toy_count = 8;
        let at = w.balls[0].pos;
        w.update(&cfg, scene(), vec2(460., 320.), 0.);
        assert_eq!(w.balls.len(), 8);
        assert_eq!(at, w.balls[0].pos);
        cfg.toy_count = 1;
        w.update(&cfg, scene(), vec2(460., 320.), 0.);
        assert_eq!(w.balls.len(), 1);
        cfg.toys_enabled = false;
        w.update(&cfg, scene(), vec2(460., 320.), 0.);
        assert!(w.balls.is_empty() && w.action.is_none());
    }
    #[test]
    fn inertial_motion_transfers_momentum_and_bounces_off_walls() {
        let mut cfg = config();
        cfg.toy_count = 2;
        let mut w = world(&cfg);
        w.balls[0].pos = vec2(610., 320.);
        w.balls[1].pos = vec2(677., 320.);
        w.balls[0].velocity = vec2(310., 0.);
        for _ in 0..20 {
            w.update(&cfg, scene(), vec2(400., 210.), 0.);
        }
        assert!(w.balls[1].velocity.x > 40. && w.balls[1].pos.x > 680.);
        w.balls[1].pos.x = 907.;
        w.balls[1].velocity.x = 520.;
        w.update(&cfg, scene(), vec2(400., 210.), 0.);
        assert!(w.balls[1].velocity.x < 0. && w.balls[1].velocity.x.abs() < 520.);
        for _ in 0..180 {
            w.update(&cfg, scene(), vec2(400., 210.), 0.);
        }
        assert!(!w.moving());
    }
    #[test]
    fn a_moving_pet_can_kick_an_independent_ball() {
        let mut cfg = config();
        cfg.toy_count = 1;
        let mut w = world(&cfg);
        w.balls[0].pos = vec2(500., 320.);
        w.update(&cfg, scene(), vec2(478., 320.), 0.);
        assert!(w.balls[0].velocity.x > 0.);
        let at = w.balls[0].pos;
        for _ in 0..12 {
            w.update(&cfg, scene(), vec2(478., 320.), 0.);
        }
        assert!(w.balls[0].pos.x > at.x + 10.);
    }
    #[test]
    fn parked_cat_reaches_lifts_pushes_releases_and_tracks_the_toy() {
        let mut pet = Pet::new();
        let cfg = &mut pet.scene.motion.settings;
        cfg.toys_enabled = true;
        cfg.follow_enabled = false;
        cfg.toy_count = 1;
        pet.sync_tracking();
        pet.sample(scene());
        pet.toys.random = 1;
        pet.toys.balls[0].pos = vec2(300., 300.);
        let mut raised = false;
        let mut touched = false;
        let mut watched = false;
        let mut approached = false;
        let mut finished = false;
        let mut last = pet.last_ground.unwrap();
        for tick in 0..650 {
            let mouse = Input {
                buttons: 1,
                x: 720.,
                y: 330.,
                left: 720.,
                right: 200.,
                top: 330.,
                bottom: 310.,
                ..scene()
            };
            pet.sample(mouse);
            let ground = pet.last_ground.unwrap();
            assert!((ground - last).length() < 7., "jump on frame {tick}");
            last = ground;
            approached |= (ground - vec2(300., 300.)).length() < 52.;
            if let Some(action) = pet.toys.action {
                if pet.toys.phase == Phase::Carry {
                    raised |= pet.toys.balls[0].lift > 3.;
                    touched |= pet
                        .scene
                        .render
                        .strike
                        .is_some_and(|s| s.reach > 0.94 && s.mask == 3);
                }
                if pet.toys.phase == Phase::Watch && pet.toys.age > 0.20 && pet.toys.age < 1.5 {
                    assert!((action.look - pet.toys.balls[0].pos).length() < 0.01);
                    assert!(pet.scene.render.strike.is_none());
                    watched |= pet.toys.balls[0].velocity.length() > 10.;
                }
            } else if watched {
                finished = true;
                break;
            }
        }
        assert!(
            approached && raised && touched && watched && finished,
            "approach {approached}, raised {raised}, touched {touched}, watched {watched}, finished {finished}"
        );
        pet.scene.motion.settings.follow_enabled = true;
        pet.sample(scene());
        assert!(pet.toys.action.is_none() && !pet.parked);
    }
}
