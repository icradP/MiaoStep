// SPDX-License-Identifier: AGPL-3.0-only
//! Independent, click-through desktop toys. Positions and velocities live
//! in desktop points. No play action generates an OS mouse or keyboard event.
use super::{Input, layout::DisplayRect};
mod behavior;
mod board;
mod depth;
mod mood;
mod rally;
mod solo;
mod wait;
use crate::{
    model::{Renderer, Strike},
    motion::{GROUND_Y, wrap},
    pose::{Pose, Vec2, vec2, vec3},
    raster::smooth,
    settings::Settings,
    yarn::{Design, Pointer, Style},
};
use behavior::Behavior;
use solo::{Game, Solo};

// A crouched cat viewed from behind occupies less room above its feet
// than a standing one. The host and approach use the same extra space.
const CROUCH_ROOM: Vec2 = vec2(0.04, 0.18);

use board::Board;

impl Board<'_> {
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
    pub(crate) fn contains(&self, p: Vec2) -> bool {
        let (center, radius) = self.circle();
        (p - center).length_squared() <= radius * radius
    }

    pub(crate) fn circle(&self) -> (Vec2, f32) {
        (self.pos - vec2(0., self.lift), self.radius)
    }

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
    time: f32,
    tap: Option<f32>,
    start: Vec2,
    index: usize,
    offset: Vec2,
    speed: Vec2,
    quiet: f32,
    travel: f32,
}

impl Grab {
    fn classify(&mut self, p: Vec2, cfg: &Settings) {
        if self.time + 0.00001 >= cfg.hold_delay || (p - self.start).length() >= cfg.drag_px {
            self.tap = None;
        }
    }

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
    Turn,
    Flight,
    Retreat,
    Stalk,
    Spring,
    Catch,
    Swat,
    Next,
    Finish,
    Hook,
    Offer,
    Approach,
    Reach,
    Reconsider,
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
    radius: f32,
    pose: f32,
    pub gaze: Option<f32>,
    pub bubble: f32,
    pub paw_mask: u8,
    hug: f32,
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
        let (mut mid, mut offset) = crate::yarn::pads(
            foot * density - spot,
            foot.x * 2. * density,
            radius,
            1.,
            back,
        );
        if self.hug > 0. {
            // Keep the wrists over opposite sides of the ball as the
            // belly settles onto the desk and the chin comes down.
            let h = self.hug;
            let mut low = crate::pose::loaf(1.);
            let height = (radius * 95. / (foot.x * density)).clamp(10., 29.);
            low.chest = vec3(0., 14. + height * 0.28, 13.);
            low.head = vec3(0., 25. + height * 0.70, 21. - back * 10.);
            low.head_pitch = 0.22;
            low.eye_open = pose.eye_open;
            low.eye_happy = 0.25;
            low.pelvis.y = 13.;
            low.tail_lift = 0.12;
            low.tail_curl_up = 0.32;
            low.paws[2].z -= 4.;
            low.paws[3].z -= 4.;
            *pose = pose.lerp(&low, h);
            let (sn, cs) = self.yaw.sin_cos();
            mid = mid.lerp(vec2(-sn * 0.12, -0.14 + 0.44 * back) * radius, h);
            offset = offset.lerp(vec2(cs * 0.81, -sn * 0.25) * radius, h);
        }
        render.drag_view = GROUND_Y + (0.10 + 0.47 * back) * k;
        render.paw_support = k;
        render.strike = Some(Strike {
            target: spot + mid,
            pad_offset: offset,
            clip: (0., 0., 1e5, 1e5),
            mask: self.paw_mask,
            partner: if self.paw_mask == 3 { 1. } else { 0. },
            reach: k,
            up: 0.14,
            windup: (1. - k) * k * 0.8,
            edges: (-1e4, 1e4),
            raised: None,
        });
    }
}

#[derive(Default)]
pub(crate) struct World {
    pub balls: Vec<Toy>,
    pub(super) action: Option<Action>,
    pub(super) epoch: u32,
    behavior: Behavior,
    mood: mood::Mood,
    lure: behavior::Lure,
    waiting: wait::Waiting,
    solo: Solo,
    pending: Option<Game>,
    last_game: Option<Game>,
    pub(super) portal: Option<super::portal::Portal>,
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
    pub(super) fn committed(&self) -> bool {
        self.lure.committed() || matches!(self.phase, Phase::Flight | Phase::Spring)
    }

    pub(super) fn settling(&self) -> bool {
        self.lure.sitting()
            || matches!(self.phase, Phase::Finish | Phase::Rest) && self.grab.is_none()
    }
    pub fn rescale(&mut self, k: f32) {
        for ball in &mut self.balls {
            ball.pos *= k;
            ball.velocity *= k;
        }
        self.reset_tracking();
    }
    pub fn reset_tracking(&mut self) {
        self.pending = None;
        self.previous = None;
        self.grab = None;
        self.protected = None;
        self.down = false;
        self.down_edge = None;
        self.up_edge = None;
        self.rest(2.2);
    }
    fn rest(&mut self, wait: f32) {
        if self.action.is_some() {
            self.epoch = self.epoch.wrapping_add(1);
        }
        self.mood.reset_round();
        self.lure = Default::default();
        self.solo = Solo::default();
        self.portal = None;
        self.behavior.clear();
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

    pub(super) fn pending_tap(&self) -> bool {
        self.grab.as_ref().is_some_and(|g| g.tap.is_some())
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
        let queued_release = self.up_edge.take();
        let release = queued_release.unwrap_or(point);
        let pressed = self.down_edge.take();
        let start = pressed.unwrap_or(if self.down { old_mouse } else { point });
        if self
            .grab
            .as_ref()
            .is_some_and(|g| g.index >= self.balls.len())
        {
            self.grab = None;
        }
        // In parked mode a press belongs to what was under it at mouse
        // down. Dragging text across a toy cannot take over a round.
        // Following retains the swept push through a moving ball.
        if (down || pressed.is_some() && queued_release.is_some())
            && self.grab.is_none()
            && !self.committed()
            && (!self.down
                || cfg.follow_enabled
                    && (!self.fetching || (point - start).length_squared() > 0.01))
            && board.inside(if pressed.is_some() { start } else { point })
            && let Some(index) = (if cfg.follow_enabled {
                nearest(&self.balls, start, release)
            } else {
                self.balls.iter().position(|b| b.contains(start))
            })
            && !(self.fetching
                && self
                    .protected
                    .is_some_and(|(id, time)| id == index && time > 0.30)
                && index == self.which
                && self.balls[index].velocity.length() > 145.)
        {
            let b = &self.balls[index];
            // Preserve the initial grab location. A swept acquisition takes
            // the point of impact instead of a stale frame's displacement.
            let delta = b.pos - vec2(0., b.lift) - start;
            let direct = !self.down && delta.length() <= b.radius + 3.;
            let offset = if direct {
                delta
            } else {
                delta * (b.radius / delta.length().max(b.radius))
            };
            let tap = (cfg.follow_enabled && direct).then_some(yaw);
            self.rest(1.8);
            self.grab = Some(Grab {
                time: 0.,
                start,
                tap,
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
            // Mouse-up and the next down can both precede the next
            // display frame. Release at the original throw position.
            if down && queued_release.is_none() {
                grab.time += dt;
                grab.classify(point, cfg);
                grab.move_to(b, point, board, dt);
                return;
            }
            grab.classify(release, cfg);
            if release != old_mouse {
                grab.move_to(b, release, board, dt);
            }
            let tap = grab
                .tap
                .filter(|_| cfg.actions_enabled && cfg.strike_enabled && cfg.follow_enabled);
            let launch = if grab.tap.is_some() {
                Vec2::ZERO
            } else {
                grab.throw_velocity(b.radius)
            };
            self.grab = None;
            self.balls[index].velocity = if let Some(heading) = tap {
                // Use the projected facing direction at contact. Jitter
                // only the bearing, never the strength of the swat.
                let angle = (heading.cos() * GROUND_Y).atan2(heading.sin())
                    + (2. * self.next() - 1.) * std::f32::consts::FRAC_PI_6;
                vec2(angle.cos(), angle.sin()) * 420.
            } else {
                launch
            };
            if !self.lure.committed() {
                self.rest(1.8);
            }
            self.protected = Some((index, 0.42));
            self.age = 0.;
            if cfg.toy_fetch
                && cfg.actions_enabled
                && self.mood.rest <= 0.
                && !cfg.attached()
                && !self.behavior.blocked
                && launch != Vec2::ZERO
            {
                self.which = index;
                self.fetching = true;
                self.behavior.player = Some(release);
                self.behavior.deliver = true;
                self.yaw = yaw;
                self.enter(Phase::Track);
            }
        }
    }

    #[cfg(test)]
    fn update(&mut self, cfg: &Settings, i: Input, ground: Vec2, yaw: f32) {
        self.update_on(cfg, i, ground, yaw, &[]);
    }

    pub(super) fn update_on(
        &mut self,
        cfg: &Settings,
        i: Input,
        ground: Vec2,
        yaw: f32,
        areas: &[DisplayRect],
    ) {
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
                if !cfg.follow_enabled {
                    self.down_edge = None;
                }
                if (self.grab.is_some() || self.down_edge.is_some()) && self.up_edge.is_none() {
                    self.up_edge = Some(vec2(i.x, i.y));
                }
            }
            return;
        }
        let dt = i.dt.clamp(0.0001, 0.1);
        let point = vec2(i.x, i.y);
        // The live layout is independent of which panel owns the mouse.
        // Crossing an internal seam must preserve the same ball and grab.
        let board = Board::desktop(i, areas);
        self.populate(cfg, i, ground, board);
        if cfg.follow_enabled || !cfg.toy_autoplay || !cfg.actions_enabled {
            self.pending = None;
        }
        if !self.solo.valid(cfg, self.balls.len(), i.points)
            && !matches!(self.phase, Phase::Flight | Phase::Spring)
        {
            self.rest(1.);
        }
        let (old_cat, old_mouse) = self
            .previous
            .replace((ground, point))
            .unwrap_or((ground, point));
        let velocity = (ground - old_cat) / dt;
        let mut before = [Vec2::ZERO; 24];
        for (out, b) in before.iter_mut().zip(&mut self.balls) {
            *out = b.pos;
            let nominal = i.points * b.model.size / 200.;
            let depth =
                (b.pos.y + nominal * crate::motion::GROUND_HEIGHT - ground.y) / i.points.max(1.);
            let projected = nominal * (1. - 0.15 * smooth(-depth / 0.68));
            let delta = projected - b.radius;
            b.radius += if delta.abs() < 0.01 {
                delta
            } else {
                delta * (1. - (-12. * dt).exp())
            };
        }
        self.protected = self
            .protected
            .and_then(|(id, left)| (left > dt).then_some((id, left - dt)));
        self.mood
            .advance(cfg, dt, self.phase == Phase::Rest && self.action.is_none());
        self.control(cfg, i, board, dt, point, old_mouse, yaw);
        let held = self.grab.as_ref().map(|g| g.index);
        let protected = self.protected.map(|p| p.0);
        let controlled = held.or_else(|| {
            (matches!(
                self.phase,
                Phase::Hook
                    | Phase::Carry
                    | Phase::Reach
                    | Phase::Catch
                    | Phase::Swat
                    | Phase::Reconsider
            ) || (self.phase == Phase::Spring && self.solo.landed && !self.solo.escaped))
                .then_some(self.which)
        });
        // A forceful miss can cross a small ball between rendered
        // frames. Keep individual collision steps within one radius.
        let steps = self
            .balls
            .iter()
            .map(|b| (b.velocity.length() * dt / b.radius.max(1.)).ceil() as usize)
            .fold((dt * 120.).ceil() as usize, usize::max)
            .clamp(1, 64);
        for tick in 1..=steps {
            let u = tick as f32 / steps as f32;
            for (index, b) in self.balls.iter_mut().enumerate() {
                if controlled == Some(index) || self.solo.parked(index) {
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
                if !cfg.follow_enabled
                    && !self.behavior.carried
                    && (self.action.is_none() || self.which != index)
                    && self.portal.is_none()
                    && self.behavior.flight.is_none()
                    && (ground - old_cat).length() < i.points * 0.35
                {
                    b.body_contact(
                        old_cat.lerp(ground, u),
                        velocity,
                        i.points,
                        dt / steps as f32,
                        board,
                    );
                }
            }
            for k in 1..self.balls.len() {
                let (left, right) = self.balls.split_at_mut(k);
                for (j, a) in left.iter_mut().enumerate() {
                    let fixed_a = self.solo.parked(j);
                    let fixed_b = self.solo.parked(k);
                    if (fixed_a && fixed_b)
                        || (fixed_a && controlled == Some(k))
                        || (fixed_b && controlled == Some(j))
                    {
                        continue;
                    }
                    if controlled == Some(j) || fixed_a {
                        bump_free(a, &mut right[0], (a.pos - before[j]) / dt);
                    } else if controlled == Some(k) || fixed_b {
                        bump_free(&right[0], a, (right[0].pos - before[k]) / dt);
                    } else {
                        collide(a, &mut right[0]);
                    }
                }
            }
        }
        let teasing = cfg.toy_tease
            && self.mood.rest <= 0.
            && !cfg.follow_enabled
            && cfg.actions_enabled
            && !self.behavior.blocked
            && board.inside(ground);
        if (teasing && held.is_some())
            || (self.lure.committed() && cfg.actions_enabled && !cfg.follow_enabled)
        {
            let index = held.unwrap_or(self.which);
            if index < self.balls.len() {
                self.tease(index, dt, ground, yaw, i.points, board, cfg);
            } else {
                self.rest(1.8);
            }
        } else if held.is_none()
            && cfg.actions_enabled
            && !self.behavior.blocked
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
        if self.lure.sitting() {
            self.waiting.observe(cfg, dt);
        } else {
            self.waiting.advance(cfg, self.phase == Phase::Offer, dt);
        }
        self.moving = self.action.is_some() || held.is_some() || self.waiting.weight > 0.;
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
            let local = board.local(b.pos);
            self.moving |= b.art.simulate_thread(
                &b.model,
                dt,
                b.pos,
                b.radius,
                b.lift,
                local.min,
                local.max,
                &colliders[..count],
            );
            colliders[index] = other;
            self.moving |= b.velocity.length_squared() > 0.;
            b.art
                .raster_on_floor(&b.model, b.radius * i.scale, Some(cfg.shadow_strength));
            b.size = b.art.side as f32 / i.scale;
        }
    }

    pub fn moving(&self) -> bool {
        self.moving
    }

    pub(super) fn paint_impact(&self, pixels: &mut [u32], n: usize, render: &Renderer) {
        if self.solo.impact > 0.
            && let Some(action) = self.action
            && let Some(hit) = render.strike
        {
            crate::fx::paw_contact(
                pixels,
                n,
                hit,
                render.forepaws,
                (self.solo.impact, action.yaw),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Pet;
    fn config() -> Settings {
        Settings {
            toy_random: false,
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

    fn player() -> Pet {
        let mut pet = Pet::new();
        let s = &mut pet.scene.motion.settings;
        s.toy_random = false;
        s.follow_enabled = false;
        s.toys_enabled = true;
        s.toy_count = 1;
        s.toy_fetch = true;
        s.toy_autoplay = true;
        s.toy_interest = 100.;
        s.toy_delivery = 100.;
        s.toy_idle_s = 1.;
        s.toy_wait_s = 1.;
        s.toy_tries = 2;
        s.toy_fallback = true;
        pet.sync_tracking();
        pet.sample(scene());
        pet.toys.random = 37;
        pet.toys.balls[0].pos = vec2(782., 278.);
        pet.toys.age = 2.5;
        pet
    }

    fn teaser() -> Pet {
        let mut p = player();
        let s = &mut p.scene.motion.settings;
        s.toy_tease = true;
        s.toy_tease_chance = 100.;
        s.toy_tease_tries = 2;
        s.toy_tease_seconds = 12.;
        s.toy_watch_s = 0.17;
        s.toy_autoplay = false;
        s.toy_interest = 0.;
        p
    }

    fn shake(p: &mut Pet) {
        for t in 0..=32 {
            p.sample(at(
                vec2(
                    782.,
                    278. + 55. * (t as f32 * std::f32::consts::TAU / 32.).sin(),
                ),
                1,
            ));
        }
    }

    #[test]
    fn a_straight_drag_only_invites_a_pounce_once_the_hand_stops() {
        for mode in 0..3 {
            let mut p = teaser();
            if mode == 1 {
                p.scene.motion.settings.toy_tease_chance = 0.;
            }
            if mode == 2 {
                p.scene.motion.settings.toy_tease = false;
            }
            let start = p.last_ground.unwrap();
            for t in 0..255 {
                let target = if mode == 0 {
                    vec2(782. - (t as f32 * 5.).min(556.), 278.)
                } else {
                    vec2(782., 278. + 55. * (t as f32 * 0.31).sin())
                };
                p.sample(at(target, 1));
                if mode == 0 && t >= 127 {
                    continue;
                }
                assert!((p.last_ground.unwrap() - start).length() < 0.02);
                assert!(p.toys.action.is_none() && p.toys.held().is_some());
            }
            if mode == 0 {
                assert!((p.last_ground.unwrap() - start).length() > 100.);
                assert!(p.toys.held().is_some());
            }
        }
    }

    #[test]
    fn a_distant_fast_lure_gets_a_real_attempt_before_timeout_or_quitting() {
        use super::behavior::Chase::*;
        for (gait, pattern) in [(Run, 0), (Jump, 0), (Portal, 0), (Run, 1), (Run, 2)] {
            let mut p = teaser();
            let s = &mut p.scene.motion.settings;
            s.toy_random = true;
            s.toy_quit_chance = 100.;
            s.toy_tease_seconds = 2.;
            s.run = gait == Run;
            s.dash = gait == Jump;
            s.portal = gait == Portal;
            let center = vec2(1740., 450.);
            let start = vec2(180., 418.);
            let mut input = at(start, 0);
            input.right = 2100. - start.x;
            input.bottom = 900. - start.y;
            p.toys = World::default();
            p.last_ground = Some(start);
            p.sample(input);
            p.toys.balls[0].pos = center;
            let mut closest = f32::MAX;
            let mut paw = false;
            let mut prev = start;
            for k in 0..1100 {
                let a = k as f32 * 0.43;
                let ball = if k == 0 {
                    center
                } else {
                    center
                        + match pattern {
                            1 => vec2(a.cos(), a.sin()) * 215.,
                            2 => vec2(0., if k % 2 == 0 { 265. } else { -265. }),
                            _ => vec2(0., a.sin() * 103.),
                        }
                };
                p.sample(Input {
                    right: 2100. - ball.x,
                    bottom: 900. - ball.y,
                    ..at(ball, 1)
                });
                let ground = p.last_ground.unwrap();
                if gait == Run {
                    assert!((ground - prev).length() < 12., "{gait:?} teleported");
                }
                prev = ground;
                closest = closest.min((ground - ball).length());
                assert!(p.toys.held().is_some());
                if p.toys.lure.attempts > 0 {
                    let action = p.toys.action.unwrap();
                    paw = action.pose > 0.85
                        && (action.contact - ground).length() < 0.62 * input.points;
                    break;
                }
                assert!(!p.toys.lure.sitting());
            }
            assert!(
                closest < 1.01 * input.points && paw,
                "{gait:?} path {pattern} closest {closest}, paw {paw}"
            );
        }
    }

    #[test]
    fn a_pause_or_near_pass_renews_interest_without_releasing_or_repeating() {
        for near in [false, true] {
            let mut p = teaser();
            p.scene.motion.settings.toy_tease_tries = 1;
            shake(&mut p);
            let far = vec2(782., 278.);
            for _ in 0..550 {
                p.sample(at(far, 1));
                if p.toys.lure.sitting() {
                    break;
                }
            }
            assert!(p.toys.lure.sitting());
            let ground = p.last_ground.unwrap();
            for _ in 0..85 {
                p.sample(at(far, 1));
                assert!(p.toys.lure.sitting());
            }
            for i in 0..60 {
                p.sample(at(vec2(140., 290. + 80. * (i as f32 * 0.34).sin()), 1));
                assert!(p.toys.lure.sitting());
            }
            let next = if near {
                ground - vec2(40., 20.)
            } else {
                vec2(140., 290.)
            };
            let mut reached = false;
            let mut air = false;
            for t in 0..540 {
                let target = if near && t < 15 {
                    next + vec2(0., (t as f32 * 0.6).sin() * 14.)
                } else {
                    next
                };
                p.sample(at(target, 1));
                if t == 14 && near {
                    assert!(!p.toys.lure.sitting());
                }
                air |= p.scene.render.lift > 3.;
                reached |= p
                    .toys
                    .action
                    .is_some_and(|a| a.pose > 0.85 && (a.contact - next).length() < 20.);
                if reached && p.toys.lure.sitting() {
                    break;
                }
            }
            assert!(reached && air && p.toys.held().is_some());
        }
    }

    #[test]
    fn lure_uses_each_enabled_mode_and_never_steals_a_caught_ball() {
        use super::behavior::Chase::*;
        for style in [Run, Jump, Portal] {
            let mut p = teaser();
            let s = &mut p.scene.motion.settings;
            s.run = style == Run;
            s.dash = style == Jump;
            s.portal = style == Portal;
            shake(&mut p);
            let mark = vec2(782., 278.);
            let mut paw = false;
            let mut caught = false;
            let mut through = false;
            let mut air = false;
            for _ in 0..850 {
                p.sample(at(mark, 1));
                let w = &p.toys;
                assert!((w.held().unwrap().0 - mark).length() < 0.1);
                through |= p.portal_layer().is_some();
                air |= p.scene.render.lift > 4.;
                if let Some(a) = w.action {
                    paw |= a.pose > 0.85;
                    caught |= a.hug > 0.32;
                    assert_eq!(a.bubble, 0.);
                }
                if w.lure.sitting() {
                    break;
                }
            }
            assert_eq!(p.toys.behavior.chase, Some(style));
            assert!(
                p.toys.lure.sitting() && paw && caught,
                "{style:?}: paw {paw}, hold {caught}"
            );
            assert_eq!(through, style == Portal);
            if style == Jump {
                assert!(air);
            }
        }
    }

    #[test]
    fn repeated_misses_end_in_a_stationary_sit_and_a_new_grip_can_restart_play() {
        let mut pet = teaser();
        shake(&mut pet);
        let mut target = vec2(782., 278.);
        let mut attempts = 0;
        let mut airborne = false;
        for _ in 0..800 {
            pet.sample(at(target, 1));
            // Dodge on takeoff. The approach itself no longer consumes
            // an attempt, so waiting for touchdown would be a catch.
            if pet.toys.lure.committed() && !airborne {
                attempts += 1;
                target = if attempts == 1 {
                    vec2(147., 334.)
                } else {
                    vec2(777., 320.)
                };
            }
            airborne = pet.toys.lure.committed();
            if pet.toys.lure.sitting() {
                break;
            }
        }
        assert_eq!(attempts, 2);
        assert_eq!(pet.toys.lure.attempts, 2);
        assert!(pet.toys.lure.sitting());
        let stopped = pet.last_ground.unwrap();
        for t in 0..245 {
            let at_ball = target + vec2(0., (t as f32 * 0.17).sin() * 95.);
            pet.sample(at(at_ball, 1));
            assert!((pet.last_ground.unwrap() - stopped).length() < 0.02);
            assert!((pet.toys.action.unwrap().look - at_ball).length() < 0.05);
        }
        assert_eq!(pet.toys.waiting.choice, 2);
        assert!(pet.toys.waiting.weight > 0.99);
        for _ in 0..12 {
            pet.sample(at(target, 1));
        }
        pet.sample(at(target, 0));
        assert!(!pet.toys.fetching && !pet.toys.lure.sitting());
        pet.toys.balls[0].pos = vec2(782., 278.);
        shake(&mut pet);
        assert!(pet.toys.action.is_some() && !pet.toys.lure.sitting());
    }

    #[test]
    fn throwing_during_an_airborne_tease_completes_the_locked_jump_then_fetches() {
        let mut pet = teaser();
        let s = &mut pet.scene.motion.settings;
        s.walk = false;
        s.run = false;
        s.dash = true;
        s.portal = false;
        shake(&mut pet);
        let a = vec2(782., 278.);
        for _ in 0..200 {
            pet.sample(at(a, 1));
            if pet.toys.lure.committed() {
                break;
            }
        }
        assert!(pet.toys.lure.committed());
        for tick in 1..=5 {
            pet.sample(at(a - vec2(12. * tick as f32, 0.), 1));
        }
        let end = a - vec2(60., 0.);
        pet.sample(at(end, 0));
        assert!(pet.toys.lure.committed() && pet.toys.fetching);
        pet.scene.motion.settings.run = true;
        for _ in 0..1000 {
            pet.sample(at(end, 0));
            if pet.toys.phase == Phase::Offer {
                break;
            }
        }
        assert_eq!(pet.toys.phase, Phase::Offer);
    }

    #[test]
    fn a_tired_cat_stops_on_the_way_and_observes_a_rest_interval() {
        let mut p = player();
        let s = &mut p.scene.motion.settings;
        s.toy_random = true;
        s.toy_quit_chance = 100.;
        s.toy_rest_seconds = 4.;
        s.run = true;
        let first = p.last_ground.unwrap();
        let ball = p.toys.balls[0].pos;
        for _ in 0..610 {
            p.sample(scene());
            if p.toys.phase == Phase::Rest {
                break;
            }
        }
        let stopped = p.last_ground.unwrap();
        assert!(p.toys.mood.rest > 3.9 && (first - stopped).length() > 1.);
        assert!((stopped - ball).length() > 80.);
        for _ in 0..175 {
            p.sample(scene());
            assert!(p.toys.action.is_none());
            assert_eq!(p.toys.balls[0].pos, ball);
        }
        assert!(p.toys.mood.rest > 0.);
    }

    #[test]
    fn midway_change_of_plan_keeps_contact_and_the_same_ball() {
        let mut p = player();
        let s = &mut p.scene.motion.settings;
        s.toy_random = true;
        s.toy_quit_chance = 0.;
        s.toy_keep_chance = 100.;
        s.toy_bat = false;
        s.toy_hunt = false;
        s.toy_push_forever = true;
        s.toy_push_seconds = 3.;
        let mut changed = false;
        let mut frames = 0;
        for _ in 0..1500 {
            let was = p.toys.behavior.deliver;
            let before = p.toys.balls[0].pos;
            p.sample(scene());
            let w = &p.toys;
            if was && !w.behavior.deliver {
                assert_eq!(w.solo.game, Some(Game::Push));
                assert!(w.balls[0].pos.x > 490. && w.balls[0].pos.x < 768.);
                assert!((before - w.balls[0].pos).length() < 4.);
                assert!(w.action.unwrap().pose > 0.98);
                changed = true;
            }
            if changed && w.phase == Phase::Carry {
                frames += 1;
            }
            if w.phase == Phase::Rest {
                break;
            }
        }
        assert!(changed && (148..460).contains(&frames), "{frames}");
        assert_eq!(p.toys.phase, Phase::Rest);
    }

    #[test]
    fn random_rounds_and_retreats_vary_even_with_a_manual_request() {
        let mut cfg = config();
        cfg.follow_enabled = false;
        cfg.toy_count = 1;
        cfg.toy_random = true;
        cfg.toy_hunt_rounds = 5;
        cfg.toy_push_forever = true;
        let mut w = world(&cfg);
        let board = Board::from(scene());
        let at = vec2(460., 320.);
        let mut counts = 0u32;
        let mut tempos = Vec::new();
        let mut distances = Vec::new();
        for _ in 0..100 {
            w.rest(0.);
            assert!(w.start_solo(&cfg, board, at, 112., Some(Game::Hunt)));
            assert!((1..=5).contains(&w.solo.remaining));
            counts |= 1 << w.solo.remaining;
            w.solo.prepare(at, vec2(1., 0.), board, 112., &cfg);
            let span = (at - w.solo.retreat).length();
            distances.push(span);
            tempos.push(span / w.solo.duration);
        }
        let variation = |values: Vec<f32>| {
            values.iter().copied().fold(f32::MIN, f32::max)
                - values.iter().copied().fold(f32::MAX, f32::min)
        };
        assert_eq!(counts.count_ones(), 5);
        assert!(variation(distances) > 80. && variation(tempos) > 45.);
    }

    #[test]
    fn consecutive_deliveries_exhaust_a_budget_even_when_the_player_regrabs() {
        let mut cfg = config();
        cfg.follow_enabled = false;
        cfg.toy_random = true;
        cfg.toy_varied_counts = false;
        cfg.toy_fetch_rounds = 2;
        cfg.toy_quit_chance = 0.;
        cfg.toy_keep_chance = 0.;
        let mut w = world(&cfg);
        let board = Board::from(scene());
        for i in 1..=2 {
            w.rest(0.);
            w.behavior.deliver = true;
            w.consider_play(&cfg, board, vec2(460., 320.), 112.);
            w.mood.delivered(&cfg);
            assert_eq!(w.mood.rest > 0., i == 2);
        }
        w.mood.advance(&cfg, cfg.toy_rest_seconds + 0.1, true);
        assert_eq!(w.mood.rest, 0.);
    }

    #[test]
    fn a_ball_behind_the_cat_requires_an_actual_look_and_a_planted_turn() {
        for skin in 0..3 {
            let mut p = player();
            let i = Input { skin, ..scene() };
            let cfg = &mut p.scene.motion.settings;
            cfg.toy_idle_s = 30.;
            cfg.custom_rest_schedule = true;
            cfg.sit_after = 0.5;
            cfg.groom = false;
            for _ in 0..115 {
                p.sample(i);
            }
            let ground = p.last_ground.unwrap();
            let yaw = p.scene.motion.heading();
            let ball = ground - vec2(yaw.sin(), yaw.cos() * GROUND_Y).normalize_or_zero() * 210.;
            p.toys.balls[0].pos = ball;
            p.toys.age = 31.;
            let mut turned = false;
            let mut moved = false;
            let mut prev = yaw;
            for t in 0..220 {
                p.sample(i);
                let a = p.toys.action.unwrap();
                if t < 13 {
                    assert!((a.ground - ground).length() < 0.02 && wrap(a.yaw - yaw).abs() < 0.002);
                }
                assert!(wrap(a.yaw - prev).abs() < 0.102);
                prev = a.yaw;
                turned |= wrap(a.yaw - yaw).abs() > 1.5;
                if (a.ground - ground).length() > 0.2 {
                    let face = p.scene.render.gaze.forward;
                    let head = face
                        .x
                        .atan2(face.z * (1. - GROUND_Y * GROUND_Y).sqrt() - face.y * GROUND_Y);
                    let aim = (ball.x - ground.x).atan2((ball.y - ground.y) / GROUND_Y);
                    assert!(
                        turned && wrap(head - aim).abs() < 0.82,
                        "{skin} t{t} {head} {aim}"
                    );
                    moved = true;
                    break;
                }
            }
            assert!(moved);
        }
    }

    #[test]
    fn hunting_backs_up_then_grabs_the_same_ball_for_the_selected_number_of_rounds() {
        for (dash, backstep) in [(true, true), (false, true), (true, false)] {
            let mut p = player();
            let s = &mut p.scene.motion.settings;
            s.toy_hunt_rounds = 3;
            s.toy_miss = false;
            s.toy_hunt_weight = 0.;
            s.toy_interest = 0.;
            s.backstep = backstep;
            s.dash = dash;
            s.toy_dash_weight = 19.;
            p.toys.balls[0].pos = vec2(355., 320.);
            p.toys.request(crate::panel::ToyRequest::Hunt);
            let mut contacts = 0;
            let mut lifted = false;
            let mut distance = 0f32;
            let mut retreat = 0f32;
            let mut stance = false;
            for _ in 0..2400 {
                let old = p.toys.phase;
                p.sample(scene());
                let w = &p.toys;
                assert!(!w.behavior.deliver && w.action.is_none_or(|act| act.bubble == 0.));
                if old == Phase::Retreat {
                    let a = w.action.unwrap();
                    let facing = vec2(a.yaw.sin(), a.yaw.cos() * GROUND_Y).normalize_or_zero();
                    let to_ball = w.balls[0].pos - a.ground;
                    assert!(
                        facing.dot(to_ball.normalize_or_zero()) > 0.1,
                        "facing {facing:?}, target {to_ball:?}"
                    );
                    distance = distance.max((a.ground - w.solo.start).length());
                    retreat = retreat.max((w.solo.start - a.ground).dot(facing));
                }
                if old == Phase::Stalk && w.solo.crouch > 0.9 && w.solo.wiggle.abs() > 0.35 {
                    stance = true;
                }
                if old == Phase::Spring {
                    lifted |= p.scene.render.lift > 10.;
                }
                if old != Phase::Catch && w.phase == Phase::Catch {
                    contacts += 1;
                }
                if old == Phase::Catch {
                    let arm = p.scene.render.strike.unwrap();
                    assert!(arm.reach >= 0.98 && arm.mask == 3);
                }
                if w.phase == Phase::Rest {
                    break;
                }
            }
            assert_eq!(contacts, 3, "{dash} {backstep} {:?}", p.toys.phase);
            assert!(stance);
            if backstep {
                assert!(distance > 45. && retreat > 30.);
            } else {
                assert!(distance < 0.1);
            }
            assert_eq!(lifted, dash && backstep);
            assert_eq!(p.toys.phase, Phase::Rest);
        }
    }

    #[test]
    fn each_swat_has_one_paw_and_no_invitation_or_teleport() {
        let mut p = player();
        let cfg = &mut p.scene.motion.settings;
        cfg.toy_delivery = 0.;
        cfg.toy_push = false;
        cfg.toy_hunt = false;
        cfg.toy_tidy = false;
        let mut paws = Vec::new();
        let mut before = p.toys.balls[0].pos;
        for _ in 0..2400 {
            let old = p.toys.phase;
            p.sample(scene());
            assert!(p.toys.take_invitation().is_none());
            let b = &p.toys.balls[0];
            assert!((b.pos - before).length() < 7.);
            before = b.pos;
            if old == Phase::Swat && p.toys.phase == Phase::Release {
                let strike = p.scene.render.strike.unwrap();
                assert!(matches!(strike.mask, 1 | 2) && strike.partner == 0.);
                assert!(b.velocity.length() > 40.);
                paws.push(strike.mask);
            }
            if p.toys.phase == Phase::Rest {
                break;
            }
        }
        assert!(!paws.is_empty() && paws.len() <= 3);
        assert!(paws.windows(2).all(|p| p[0] != p[1]));
    }

    #[test]
    fn tidying_every_corner_moves_each_toy_in_turn_and_keeps_the_previous_ones_still() {
        for corner in 0..=4 {
            let mut cfg = config();
            cfg.toy_count = if corner == 0 { 24 } else { 5 };
            cfg.follow_enabled = false;
            cfg.toy_corner = corner;
            cfg.toy_tidy_weight = 0.;
            cfg.toy_interest = 0.;
            cfg.toy_idle_s = 30.;
            cfg.toy_mixed = false;
            cfg.yarn_model.tail = false;
            let mut w = world(&cfg);
            let mut ground = vec2(460., 320.);
            let mut stable = vec![None; w.balls.len()];
            let mut moved = 0;
            w.request(crate::panel::ToyRequest::Tidy);
            for _ in 0..(cfg.toy_count as usize * 1450) {
                let old = w.phase;
                w.update(&cfg, scene(), ground, 0.);
                if let Some(act) = w.action {
                    assert!(act.bubble == 0. && !w.behavior.deliver);
                    assert!((act.ground - ground).length() < 6.);
                    ground = act.ground;
                }
                if old == Phase::Carry && w.phase == Phase::Release {
                    stable[w.which] = Some(w.balls[w.which].pos);
                    moved += 1;
                }
                for (i, slot) in stable.iter().enumerate() {
                    if let Some(pos) = slot {
                        assert!((w.balls[i].pos - *pos).length() < 0.1);
                    }
                }
                if w.phase == Phase::Rest {
                    break;
                }
            }
            assert_eq!(
                w.phase,
                Phase::Rest,
                "{corner} placed {moved}, ball {} at {:?} going to {:?}, cat {ground:?}",
                w.which,
                w.balls[w.which].pos,
                w.destination
            );
            assert_eq!(moved, cfg.toy_count as i32);
            for (i, b) in w.balls.iter().enumerate() {
                let dx = if matches!(corner, 2 | 4) {
                    920. - b.pos.x
                } else {
                    b.pos.x
                };
                let dy = if matches!(corner, 0 | 3 | 4) {
                    640. - b.pos.y
                } else {
                    b.pos.y
                };
                assert!(
                    dx < 169. && dy < 179. && b.velocity == Vec2::ZERO,
                    "{corner} {i} {dx} {dy}"
                );
                for other in &w.balls[..i] {
                    assert!((other.pos - b.pos).length() >= other.radius + b.radius);
                }
            }
        }
    }

    #[test]
    fn a_small_cat_finishes_packing_even_when_the_push_lasts_over_ten_seconds() {
        let mut cfg = config();
        cfg.toy_count = 1;
        cfg.follow_enabled = false;
        cfg.toy_corner = 4;
        cfg.toy_interest = 0.;
        cfg.yarn_model.tail = false;
        cfg.toy_mixed = false;
        let i = Input {
            right: 3380.,
            bottom: 580.,
            points: 72.,
            ..scene()
        };
        let mut w = World::default();
        let mut at = vec2(460., 320.);
        w.update(&cfg, i, at, 0.);
        w.balls[0].pos = vec2(600., 320.);
        w.request(crate::panel::ToyRequest::Tidy);
        let mut travel = 0.;
        for _ in 0..3600 {
            w.update(&cfg, i, at, 0.);
            if let Some(a) = w.action {
                at = a.ground;
            }
            if w.phase == Phase::Carry {
                travel += i.dt;
            }
            if w.phase == Phase::Rest {
                break;
            }
        }
        let toy = &w.balls[0];
        assert!(
            travel > 10. && toy.pos.x > 3800. && toy.pos.y > 860. && toy.velocity == Vec2::ZERO
        );
        assert_eq!(w.phase, Phase::Rest);
    }

    #[test]
    fn taking_a_ball_overrides_a_hunt_or_corner_round() {
        for request in [
            crate::panel::ToyRequest::Tidy,
            crate::panel::ToyRequest::Hunt,
        ] {
            let mut p = player();
            p.toys.request(request);
            for _ in 0..620 {
                p.sample(scene());
                if matches!(p.toys.phase, Phase::Carry | Phase::Stalk) {
                    break;
                }
            }
            assert!(matches!(p.toys.phase, Phase::Carry | Phase::Stalk));
            let ball = p.toys.balls[0].pos;
            p.sample(at(ball, 1));
            assert_eq!(p.toys.phase, Phase::Rest);
            assert!(p.toys.held().is_some() && !p.toys.solo.parked(0));
            p.sample(at(ball - vec2(21., 0.), 1));
            assert!(p.toys.balls[0].pos.x < ball.x - 19.);
            assert_eq!(p.toys.balls[0].velocity, Vec2::ZERO);
        }
    }

    #[test]
    fn a_long_rally_keeps_both_paws_and_backs_up_without_releasing() {
        let mut p = player();
        let s = &mut p.scene.motion.settings;
        s.toy_interest = 0.;
        s.toy_push_loop = true;
        s.toy_push_forever = true;
        s.toy_push_seconds = 3.;
        s.toy_reverse_chance = 100.;
        s.backstep = true;
        p.toys.balls[0].pos = vec2(318., 320.);
        p.toys.request(crate::panel::ToyRequest::Push);
        let mut carrying = 0;
        let mut forward = 0;
        let mut reverse = 0;
        for _ in 0..1550 {
            let phase = p.toys.phase;
            let here = p.toys.balls[0].pos;
            p.sample(scene());
            if phase == Phase::Carry {
                let act = p.toys.action.unwrap();
                let d = p.toys.balls[0].pos - here;
                let against =
                    d.dot(vec2(act.yaw.sin(), act.yaw.cos() * GROUND_Y).normalize_or_zero());
                carrying += 1;
                forward += usize::from(against > 0.45);
                reverse += usize::from(against < -0.45);
                let hit = p.scene.render.strike.unwrap();
                assert_eq!(hit.mask, 3);
                assert!(hit.reach >= 0.98);
                assert!(d.length() < 3.1);
            } else if carrying > 0 {
                panic!("rally stopped at {carrying}");
            }
        }
        assert!(
            carrying > 980 && forward > 100 && reverse > 100 && p.toys.solo.rally.legs > 6,
            "{carrying} {forward} {reverse}"
        );
        let ball = p.toys.balls[0].pos;
        p.sample(at(ball, 1));
        assert!(p.toys.action.is_none() && p.toys.held().is_some());
    }

    #[test]
    fn a_timed_rally_changes_bearing_and_releases_on_time() {
        let mut p = player();
        let s = &mut p.scene.motion.settings;
        s.toy_push_seconds = 9.;
        s.toy_push_loop = true;
        s.toy_reverse_chance = 0.;
        s.toy_push_forever = false;
        p.toys.request(crate::panel::ToyRequest::Push);
        let mut carry = 0;
        let mut legs = 0;
        let mut bearings = Vec::new();
        for _ in 0..1400 {
            let old = p.toys.phase;
            p.sample(scene());
            if old == Phase::Carry {
                carry += 1;
                if p.toys.solo.rally.legs != legs {
                    legs = p.toys.solo.rally.legs;
                    bearings.push(p.toys.dir);
                }
            }
            if p.toys.phase == Phase::Release {
                break;
            }
        }
        assert!((539..=542).contains(&carry), "{carry} {legs}");
        assert!(legs >= 3 && bearings.iter().any(|d| d.dot(bearings[0]).abs() < 0.85));
        assert_eq!(p.toys.balls[0].velocity, Vec2::ZERO);
    }

    #[test]
    fn a_second_press_before_the_next_paint_cannot_drag_the_throw_to_a_new_app() {
        let mut cfg = config();
        cfg.toy_count = 1;
        cfg.toy_autoplay = false;
        let mut w = world(&cfg);
        let p = vec2(460., 320.);
        w.balls[0].pos = p;
        for i in 0..10 {
            w.update(&cfg, at(p + vec2(i as f32 * 8., 0.), 1), p, 0.);
        }
        let release = p + vec2(80., 0.);
        let other = vec2(122., 75.);
        w.update(
            &cfg,
            Input {
                paint: 0,
                ..at(release, 0)
            },
            p,
            0.,
        );
        w.update(
            &cfg,
            Input {
                paint: 0,
                ..at(other, 1)
            },
            p,
            0.,
        );
        w.update(&cfg, at(other, 1), p, 0.);
        assert!(w.fetching && w.held().is_none());
        assert!(w.balls[0].pos.x >= release.x && w.balls[0].velocity.x > 180.);
        w.update(&cfg, at(other, 0), p, 0.);
        assert!(w.fetching);
    }

    #[test]
    fn unrelated_pointer_travel_and_clicks_leave_the_whole_round_unchanged() {
        let mut quiet = player();
        let mut busy = player();
        let mut offered = 0;
        let mut carried = false;
        for t in 0..1000 {
            quiet.sample(scene());
            let input = if t < 3 {
                scene()
            } else {
                // A text drag begins outside the toy and crosses its path.
                let (pos, buttons) = match t % 8 {
                    0 => (vec2(18., 24.), 1),
                    1 => (busy.toys.balls[0].pos, 1),
                    2 => (vec2(884., 615.), 1),
                    3 => (vec2(90., 580.), 0),
                    4 => (vec2(30., 25.), 2),
                    5 => (vec2(888., 37.), 0),
                    6 => (vec2(45., 38.), 4),
                    _ => (vec2(877., 608.), 0),
                };
                Input {
                    wheel: 1,
                    role: 1,
                    ..at(pos, buttons)
                }
            };
            busy.sample(input);
            assert!(busy.toys.held().is_none());
            assert_eq!(busy.toys.phase, quiet.toys.phase, "{t}");
            assert!(
                (busy.parked_ground().unwrap() - quiet.parked_ground().unwrap()).length() < 0.05,
                "{t}"
            );
            assert!(
                (busy.scene.render.gaze.forward - quiet.scene.render.gaze.forward).length() < 0.01,
                "{t}"
            );
            assert!((busy.toys.balls[0].pos - quiet.toys.balls[0].pos).length() < 0.05);
            carried |= busy.toys.phase == Phase::Carry;
            if busy.toys.phase == Phase::Offer {
                offered += 1;
            }
            if offered >= 48 {
                break;
            }
        }
        assert!(carried && offered >= 48);
    }

    #[test]
    fn taking_the_toy_blends_out_the_paws_and_brakes_in_place() {
        let mut p = player();
        for _ in 0..750 {
            p.sample(scene());
            if p.toys.phase == Phase::Carry && p.scene.render.paw_support > 0.95 {
                break;
            }
        }
        assert_eq!(p.toys.phase, Phase::Carry);
        let origin = p.parked_ground().unwrap();
        let b = &p.toys.balls[0];
        let grab = b.pos - vec2(0., b.lift);
        p.sample(at(grab, 1));
        assert!(p.toys.held().is_some() && p.handoff.active());
        assert!(p.scene.render.paw_support > 0.9);
        let mut last = origin;
        p.scene.motion.settings.toy_tease = false;
        for t in 0..25 {
            p.sample(at(vec2(40., 580.), 1));
            let current = p.parked_ground().unwrap();
            assert!((current - last).length() < 3.5, "{t}");
            assert!((current - origin).length() < 8.);
            last = current;
        }
        assert!(!p.handoff.active());
        assert_eq!(p.scene.render.paw_support, 0.);
    }

    #[test]
    fn unrelated_mouse_edges_during_a_throw_never_cancel_retrieval() {
        for following in [false, true] {
            let mut p = player();
            p.scene.motion.settings.follow_enabled = following;
            p.scene.motion.settings.toy_autoplay = false;
            p.sample(scene());
            let start = vec2(460., 320.);
            p.toys.balls[0].pos = start;
            for t in 0..16 {
                p.sample(at(start + vec2(7. * t as f32, 0.), 1));
            }
            let dest = vec2(565., 320.);
            p.sample(at(dest, 0));
            assert!(p.toys.fetching);
            let mut saw = [false; 3];
            for t in 0..950 {
                if p.toys.phase == Phase::Offer {
                    break;
                }
                if matches!(p.toys.phase, Phase::Track | Phase::Approach | Phase::Carry) {
                    let slot = if p.toys.phase == Phase::Track {
                        0
                    } else if p.toys.phase == Phase::Approach {
                        1
                    } else {
                        2
                    };
                    if !saw[slot] {
                        let button = 1 << slot;
                        p.sample(Input {
                            paint: 0,
                            ..at(dest, button)
                        });
                        p.sample(at(dest, button));
                        p.sample(Input {
                            paint: 0,
                            ..at(dest, 0)
                        });
                        saw[slot] = true;
                    }
                }
                p.sample(at(dest, 0));
                assert!(
                    p.toys.fetching && p.toys.held().is_none(),
                    "{following} {t} {:?}",
                    p.toys.phase
                );
            }
            assert_eq!(saw, [true; 3]);
            assert_eq!(p.toys.phase, Phase::Offer);
            let b = p.toys.balls[0].pos;
            p.sample(at(b, 1));
            assert!(p.toys.held().is_some() && !p.toys.fetching);
        }
    }

    #[test]
    fn a_miss_uses_screen_bearing_and_power_independently() {
        let cfg = config();
        for d in 1..=8 {
            let dir = crate::settings::direction(d).unwrap();
            let yaw = dir.x.atan2(dir.y / GROUND_Y);
            for t in 0..=20 {
                let mut shot = Solo::default();
                shot.deflection = t as f32 / 20.;
                let light = shot.miss_velocity(yaw, 112., &cfg);
                shot.power = 1.;
                let heavy = shot.miss_velocity(yaw, 112., &cfg);
                assert!(heavy.length() > light.length() * 20.);
                let aim = dir.y.atan2(dir.x);
                for v in [light, heavy] {
                    let angle = wrap(v.y.atan2(v.x) - aim).to_degrees();
                    assert!((angle - (-30. + 3. * t as f32)).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn waiting_has_idle_sit_and_loaf_options_without_ground_motion() {
        for choice in 1..=3 {
            let mut pet = player();
            pet.scene.motion.settings.toy_wait_pose = choice;
            pet.scene.motion.settings.toy_wait_s = 3.;
            let mut last = None;
            let mut held = false;
            for _ in 0..990 {
                pet.sample(scene());
                if pet.toys.phase == Phase::Offer {
                    let ground = pet.last_ground.unwrap();
                    let first = *last.get_or_insert(ground);
                    assert!((ground - first).length() < 0.1);
                    if pet.toys.age > 0.87 {
                        let w = &pet.toys.waiting;
                        assert_eq!(w.choice, choice);
                        assert!(w.weight > 0.98);
                        let mut p = crate::pose::stand();
                        w.apply(&mut pet.scene, &mut p);
                        match choice {
                            2 => assert!(p.pelvis.y < 16. && p.head.y > 56.),
                            3 => assert!(p.head.y < 35. && p.chest.y < 19.),
                            _ => assert!(p.pelvis.y > 23.),
                        }
                        held = true;
                        break;
                    }
                }
            }
            assert!(held);
        }
    }

    #[test]
    fn a_missed_pounce_hits_the_fixed_mark_once_and_deflects_the_toy() {
        for (miss, fx) in [(true, true), (true, false), (false, true)] {
            let mut p = player();
            let s = &mut p.scene.motion.settings;
            s.toy_hunt_rounds = 2;
            s.dash = true;
            s.toy_miss = true;
            s.toy_miss_chance = if miss { 100. } else { 0. };
            s.impact_fx = fx;
            s.toy_interest = 0.;
            p.toys.balls[0].pos = vec2(355., 320.);
            p.toys.request(crate::panel::ToyRequest::Hunt);
            let mut flashes = 0;
            let mut landings = 0;
            let mut escaped = 0;
            let mut catches = 0;
            for _ in 0..1950 {
                let phase = p.toys.phase;
                let last = p.toys.solo.landed;
                let previous = p.toys.solo.impact;
                p.sample(scene());
                let w = &p.toys;
                if w.solo.impact > previous {
                    flashes += 1;
                    let mut ink = vec![0; 112 * 112];
                    w.paint_impact(&mut ink, 112, &p.scene.render);
                    assert!(ink.iter().any(|px| *px != 0));
                }
                if phase == Phase::Spring && w.solo.landed {
                    if !last {
                        landings += 1;
                        assert_eq!(w.solo.escaped, miss);
                        if w.balls[0].velocity.length() > 20. {
                            assert!((w.balls[0].pos - w.solo.mark).length() > 0.1);
                            escaped += 1;
                        }
                    }
                    assert_eq!(w.action.unwrap().contact, w.solo.mark);
                }
                if phase == Phase::Spring && w.phase == Phase::Catch {
                    assert!(w.action.unwrap().hug > 0.95);
                    assert_eq!(w.balls[0].velocity, Vec2::ZERO);
                    catches += 1;
                }
                if w.phase == Phase::Rest {
                    break;
                }
            }
            assert_eq!(
                (landings, escaped, catches, flashes),
                (
                    2,
                    if miss { 2 } else { 0 },
                    if miss { 0 } else { 2 },
                    if fx { 2 } else { 0 }
                )
            );
        }
    }

    #[test]
    fn observation_timer_starts_when_the_head_has_acquired_the_ball() {
        let launch = |watch, duration| {
            let mut p = player();
            let cfg = &mut p.scene.motion.settings;
            cfg.toy_watch = watch;
            cfg.toy_watch_s = duration;
            for t in 0..360 {
                p.sample(scene());
                if p.toys.phase == Phase::Approach {
                    return t;
                }
            }
            panic!("target never acquired");
        };
        let short = launch(true, 0.15);
        let long = launch(true, 1.15);
        assert!((59..=61).contains(&(long - short)));
        assert!(launch(false, 1.15) < short);
    }

    #[test]
    fn a_throw_starts_the_chase_at_release_even_with_a_long_watch_setting() {
        for follow in [false, true] {
            let mut p = player();
            let s = &mut p.scene.motion.settings;
            s.follow_enabled = follow;
            s.toy_autoplay = false;
            s.toy_tease = false;
            s.toy_watch = true;
            s.toy_watch_s = 2.;
            s.walk = false;
            s.dash = false;
            s.portal = false;
            s.run = true;
            s.toy_inertia = 2.;
            p.sample(scene());
            let start = vec2(460., 320.);
            p.toys.balls[0].pos = start;
            for k in 0..9 {
                p.sample(at(start + vec2(0., k as f32 * 8.), 1));
            }
            let end = start + vec2(0., 64.);
            let old = p.last_ground.unwrap();
            p.sample(at(end, 0));
            let frame = p
                .toys
                .action
                .expect("a throw must not wait for a new interest roll");
            assert!(p.toys.fetching && p.toys.balls[0].velocity.length() > 200.);
            assert!((frame.ground - old).length() > 0.01, "no step on release");
            assert!((frame.look - p.toys.balls[0].pos).length() < 0.01);
            for _ in 0..10 {
                p.sample(at(end, 0));
            }
            assert_eq!(p.toys.phase, Phase::Approach);
            assert!((p.last_ground.unwrap() - old).length() > 5.);
            assert!(p.toys.balls[0].velocity.length() > 100.);
        }
    }

    #[test]
    fn the_doze_preference_is_independent_of_sleep_and_admits_real_throws() {
        for allow in [true, false] {
            let mut p = player();
            let s = &mut p.scene.motion.settings;
            s.toy_autoplay = false;
            s.custom_rest_schedule = true;
            s.sit = false;
            s.stretch = false;
            s.lie = true;
            s.lie_after = 0.5;
            s.doze = true;
            s.doze_delay = 0.9;
            s.sleep_after = 12.;
            s.toy_no_wake = true;
            s.toy_play_dozing = allow;
            for _ in 0..185 {
                p.sample(scene());
            }
            assert_eq!(p.scene.motion.parked_attention(), 0.);
            assert_eq!(p.scene.motion.ready_for_play(), allow);
            let ball = p.toys.balls[0].pos;
            for k in 0..12 {
                p.sample(at(ball - vec2(k as f32 * 6., 0.), 1));
            }
            p.sample(at(ball - vec2(66., 0.), 0));
            assert_eq!(p.toys.fetching, allow);
            assert_eq!(p.toys.action.is_some(), allow);
        }
    }

    #[test]
    fn free_balls_bounce_at_the_body_and_pass_behind_the_head() {
        for behind in [false, true] {
            let mut p = teaser();
            let feet = p.last_ground.unwrap();
            let ball = &mut p.toys.balls[0];
            ball.pos = feet - vec2(111., ball.radius + if behind { 47. } else { 0. });
            ball.velocity = vec2(1280., 0.);
            for _ in 0..10 {
                p.sample(scene());
            }
            let ball = &p.toys.balls[0];
            if behind {
                assert!(ball.velocity.x > 0. && ball.pos.x > feet.x);
            } else {
                assert!(ball.velocity.x < 0. && ball.pos.x < feet.x);
            }
            assert!((feet - p.last_ground.unwrap()).length() < 0.01);
        }
    }

    #[test]
    fn a_sleeping_cat_ignores_both_autoplay_and_an_actual_throw() {
        let mut p = player();
        let cfg = &mut p.scene.motion.settings;
        cfg.custom_rest_schedule = true;
        cfg.toy_idle_s = 30.;
        cfg.sit = false;
        cfg.lie = false;
        cfg.stretch = false;
        cfg.sleep_after = 1.;
        for _ in 0..220 {
            p.sample(scene());
        }
        assert!(p.scene.motion.effects.sleep > 0.95);
        let ground = p.last_ground.unwrap();
        p.toys.age = 50.;
        p.toys.balls[0].pos = vec2(460., 320.);
        for t in 0..230 {
            let cursor = vec2(460. + (t as f32).min(11.) * 9., 320.);
            p.sample(at(cursor, u8::from(t <= 11)));
            if t == 13 {
                assert!(p.toys.balls[0].velocity.length() > 200.);
            }
            assert!(p.toys.action.is_none() && p.toys.take_invitation().is_none());
            assert!(
                p.scene.motion.effects.sleep > 0.95
                    && (p.last_ground.unwrap() - ground).length() < 0.1
            );
        }
        p.scene.motion.settings.toy_no_wake = false;
        // A sleeping throw was discarded. Only a new scheduled decision
        // may wake the cat after the player changes this preference.
        p.sample(scene());
        assert_eq!(p.toys.phase, Phase::Rest);
        p.toys.age = 31.;
        p.sample(scene());
        assert_eq!(p.toys.phase, Phase::Notice);
    }

    #[test]
    fn all_three_chases_use_their_own_gait_and_fixed_flight_landing() {
        use super::behavior::Chase::*;
        for mode in [Run, Jump, Portal] {
            let mut pet = player();
            let cfg = &mut pet.scene.motion.settings;
            cfg.run = mode == Run;
            cfg.dash = mode == Jump;
            cfg.portal = mode == Portal;
            let mut took_off = false;
            let mut entry = None;
            let mut max = 0f32;
            let mut had_ball = false;
            for t in 0..820 {
                let last = pet.last_ground.unwrap();
                pet.sample(scene());
                let ground = pet.last_ground.unwrap();
                max = max.max((last - ground).length());
                if let Some((pos, pixels)) = pet.portal_layer() {
                    assert!(mode == Portal && pixels.iter().any(|px| *px != 0));
                    if let Some(first) = entry {
                        assert!((pos - first).length() < 35.);
                    } else {
                        entry = Some(pos);
                    }
                }
                if pet.toys.phase == Phase::Flight && pet.scene.render.lift > 3. {
                    if !took_off {
                        pet.toys.balls[0].pos.y += 22.;
                    }
                    took_off = true;
                }
                if pet.toys.phase == Phase::Approach {
                    assert_eq!(pet.toys.behavior.chase, Some(mode));
                }
                if pet.toys.phase == Phase::Carry {
                    had_ball = true;
                    break;
                }
                assert!(pet.toys.action.is_some(), "{mode:?} frame {t}");
            }
            assert!(
                had_ball,
                "{mode:?} stuck at {:?} {:?}",
                pet.toys.phase, pet.last_ground
            );
            assert_eq!(took_off, matches!(mode, Jump | Portal));
            assert_eq!(entry.is_some(), mode == Portal);
            match mode {
                Run => assert!(max > 4. && max < 6.),
                Jump => assert!(max > 7. && max < 22.),
                Portal => assert!(max > 180.),
            }
        }
    }

    #[test]
    fn unattended_offers_call_once_each_then_solo_play_and_reroll() {
        let mut pet = player();
        pet.scene.motion.settings.toy_push_loop = false;
        let mut calls = 0;
        let mut bubbles = 0;
        let mut saw_solo = false;
        let mut rested = false;
        let mut next_round = false;
        for _ in 0..1900 {
            pet.sample(scene());
            let w = &mut pet.toys;
            if let Some(sound) = w.take_invitation() {
                assert_eq!(&sound[..4], b"RIFF");
                assert_eq!(w.phase, Phase::Offer);
                assert!(w.take_invitation().is_none());
                assert!((w.balls[0].pos - vec2(460., 320.)).length() < 34.);
                calls += 1;
            }
            if w.action.is_some_and(|a| a.bubble > 0.6) {
                bubbles += 1;
            }
            saw_solo |= !w.behavior.deliver && w.phase == Phase::Carry;
            rested |= saw_solo && w.phase == Phase::Rest;
            if rested && w.phase == Phase::Notice {
                next_round = w.behavior.deliver && w.behavior.invites == 0;
                break;
            }
        }
        assert_eq!(calls, 2);
        assert!(
            bubbles > 48 && saw_solo && rested && next_round,
            "{bubbles} {saw_solo} {rested} {next_round} {:?}",
            pet.toys.phase
        );
    }

    #[test]
    fn invitation_controls_are_independent_and_grabbing_stops_reminders() {
        for (enabled, sound, text) in [
            (true, false, true),
            (true, true, false),
            (false, true, true),
        ] {
            let mut pet = player();
            let s = &mut pet.scene.motion.settings;
            s.toy_invite = enabled;
            s.toy_bubble = text;
            s.toy_meow = sound;
            let mut heard = false;
            let mut seen = false;
            for _ in 0..1050 {
                pet.sample(scene());
                heard |= pet.toys.take_invitation().is_some();
                seen |= pet.toys.action.is_some_and(|a| a.bubble > 0.2);
                if pet.toys.phase == Phase::Offer && pet.toys.age > 0.7 {
                    break;
                }
                if pet.toys.phase == Phase::Finish {
                    break;
                }
            }
            assert_eq!((heard, seen), (enabled && sound, enabled && text));
            let pos = pet.toys.balls[0].pos;
            for _ in 0..145 {
                pet.sample(at(pos, 1));
                assert!(pet.toys.held().is_some());
                // A player may hold the ball close enough to invite a
                // new pounce, but the old delivery must not call again.
                assert!(
                    pet.toys.action.is_none_or(|a| a.bubble == 0.)
                        && pet.toys.take_invitation().is_none()
                );
            }
        }
    }

    #[test]
    fn every_enabled_chase_can_put_the_toy_down_after_turning() {
        let mut cfg = config();
        cfg.toy_count = 1;
        cfg.follow_enabled = false;
        cfg.toy_interest = 100.;
        cfg.toy_delivery = 100.;
        cfg.toy_idle_s = 1.;
        cfg.dash = true;
        cfg.portal = true;
        let area = Board::from(scene());
        let center = vec2(460., 320.);
        let mut w = world(&cfg);
        let mut misses = Vec::new();
        for hz in [30, 60, 120] {
            let dt = 1. / hz as f32;
            for case in 0..96 {
                w.rest(0.);
                w.age = 3.;
                let margin = w.balls[0].radius + 2.;
                let p = area.limit(vec2(w.next() * 990. - 32., w.next() * 710. - 32.), margin);
                let mouse = area.limit(vec2(w.next() * 980. - 30., w.next() * 700. - 30.), 0.);
                w.balls[0].pos = p;
                w.balls[0].velocity = Vec2::ZERO;
                let mut at = center;
                let mut released = false;
                for _ in 0..hz * 20 {
                    w.play(dt, at, 0., 112., area, mouse, &cfg);
                    if let Some(a) = w.action {
                        at = a.ground;
                    }
                    if w.phase == Phase::Release {
                        released = true;
                        break;
                    }
                    if w.phase == Phase::Rest {
                        break;
                    }
                }
                if !released {
                    misses.push((hz, case, w.phase, w.behavior.chase, p, mouse, at));
                }
            }
        }
        assert!(
            misses.is_empty(),
            "{} failed, first {:?}",
            misses.len(),
            misses.first()
        );
    }

    #[test]
    fn zero_interest_and_all_disabled_weights_never_start_a_chase() {
        let mut cfg = config();
        cfg.toy_count = 1;
        cfg.follow_enabled = false;
        cfg.toy_idle_s = 1.;
        cfg.toy_interest = 0.;
        let mut w = world(&cfg);
        for _ in 0..420 {
            w.update(&cfg, scene(), vec2(460., 320.), 0.);
            assert!(w.action.is_none());
        }
        cfg.toy_interest = 100.;
        cfg.toy_run_weight = 0.;
        cfg.walk = true;
        for _ in 0..420 {
            w.update(&cfg, scene(), vec2(460., 320.), 0.);
            assert!(w.action.is_none());
        }
    }

    #[test]
    fn a_follow_tap_gives_one_fixed_impulse_inside_the_facing_cone() {
        let mut cfg = config();
        cfg.toy_count = 1;
        cfg.follow_enabled = true;
        cfg.toy_fetch = true;
        let mut w = world(&cfg);
        let pos = vec2(460., 320.);
        let mut low = 1f32;
        let mut high = -1f32;
        for k in 0..48 {
            let yaw = k as f32 * std::f32::consts::TAU / 8.;
            w.balls[0].pos = pos;
            w.balls[0].velocity = Vec2::ZERO;
            let mut press = at(pos, 1 << (k % 3));
            if k % 2 == 0 {
                press.paint = 0;
                w.update(&cfg, press, pos, yaw);
                w.update(
                    &cfg,
                    Input {
                        buttons: 0,
                        ..press
                    },
                    pos,
                    yaw,
                );
            } else {
                for _ in 0..1 + k % 6 {
                    w.update(&cfg, press, pos, yaw);
                }
            }
            w.update(&cfg, at(pos, 0), pos, yaw);
            let velocity = w.balls[0].velocity;
            let forward = vec2(yaw.sin(), yaw.cos() * GROUND_Y);
            let angle = wrap(velocity.y.atan2(velocity.x) - forward.y.atan2(forward.x));
            let expected = 420. * (-2.65 * scene().dt / cfg.toy_inertia).exp();
            assert!(
                (velocity.length() - expected).abs() < 0.01,
                "{k} {velocity:?}"
            );
            assert!(angle.abs() <= std::f32::consts::FRAC_PI_6 + 0.0001);
            low = low.min(angle);
            high = high.max(angle);
            assert!(!w.fetching && w.held().is_none());
            w.update(&cfg, at(pos, 0), pos, yaw);
            assert!(w.balls[0].velocity.length() < velocity.length());
        }
        assert!(low < -0.20 && high > 0.20);
        for (follow, ticks) in [(true, 40), (false, 3)] {
            cfg.follow_enabled = follow;
            w.balls[0].pos = pos;
            w.balls[0].velocity = Vec2::ZERO;
            let ground = pos - vec2(155., 0.);
            for _ in 0..ticks {
                w.update(&cfg, at(pos, 1), ground, 0.);
            }
            w.update(&cfg, at(pos, 0), ground, 0.);
            assert_eq!(w.balls[0].velocity, Vec2::ZERO);
        }
    }

    #[test]
    fn pressing_an_overlapping_toy_starts_on_the_visible_feet() {
        for skin in 0..3 {
            let mut p = Pet::new();
            let s = &mut p.scene.motion.settings;
            s.follow_enabled = true;
            s.toys_enabled = true;
            s.toy_count = 1;
            s.cursor = "native".into();
            s.cursor_collision = false;
            s.hold_delay = 0.35;
            p.sync_tracking();
            for _ in 0..90 {
                p.sample(Input { skin, ..scene() });
            }
            let original = p.last_ground.unwrap();
            let point = vec2(scene().x, scene().y);
            p.toys.balls[0].pos = point;
            let mut prev = original;
            let mut planted = false;
            for frame in 0..90 {
                p.sample(Input {
                    skin,
                    ..at(point, 1)
                });
                let feet = p.last_ground.unwrap();
                if frame < 19 {
                    assert!(
                        (feet - original).length() < 0.2,
                        "{skin} {frame}: {feet:?} {original:?}"
                    );
                }
                assert!(
                    (feet - prev).length() < 5.2,
                    "{skin} {frame}: {feet:?} {prev:?}"
                );
                assert!((p.toys.balls[0].pos - point).length() < 0.01);
                prev = feet;
                planted |= p.scene.render.paw_support > 0.95;
            }
            assert!(planted);
            p.sample(Input {
                skin,
                ..at(point, 0)
            });
            assert_eq!(p.toys.balls[0].velocity, Vec2::ZERO);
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
            cfg.toy_random = false;
            cfg.toys_enabled = true;
            cfg.toy_count = 1;
            cfg.toy_fetch = true;
            cfg.follow_enabled = follow;
            cfg.cursor_mode = false;
            cfg.toy_autoplay = false;
            cfg.toy_wait_s = 1.;
            cfg.toy_tries = 1;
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
        cfg.toy_idle_s = 1.;
        cfg.toy_interest = 100.;
        cfg.toy_delivery = 100.;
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
        cfg.toy_random = false;
        cfg.toys_enabled = true;
        cfg.follow_enabled = false;
        cfg.toy_idle_s = 1.;
        cfg.toy_interest = 100.;
        cfg.toy_delivery = 100.;
        cfg.toy_wait_s = 1.;
        cfg.toy_tries = 1;
        cfg.toy_fallback = false;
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
