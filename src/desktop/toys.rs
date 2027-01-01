// SPDX-License-Identifier: AGPL-3.0-only
//! Independent, click-through desktop toys. Positions and velocities live
//! in desktop points. No play action generates an OS mouse or keyboard event.
use super::{Input, layout::DisplayRect};
mod appeal;
mod behavior;
mod board;
mod contact;
mod decision;
mod depth;
mod landing;
mod mood;
mod rally;
pub(super) mod roam;
pub(super) mod routine;
pub(crate) mod showcase;
mod solo;
mod wait;
#[cfg(test)]
use crate::yarn::Style;
use crate::{
    model::{Renderer, Strike},
    motion::{GROUND_HEIGHT, GROUND_Y, wrap},
    pose::{Pose, Vec2, vec2, vec3},
    raster::smooth,
    settings::Settings,
    yarn::{Design, Pointer},
};
use behavior::Behavior;
use decision::{Mind, PlayPlan};
use solo::{Game, Solo};

// A crouched cat viewed from behind occupies less room above its feet
// than a standing one. The host and approach use the same extra space.
const CROUCH_ROOM: Vec2 = vec2(0.04, 0.18);

use board::Board;

use landing::{Landing, Rig, floor};

// Stop at the instant the chest settles onto the ball. Keeping some
// weight on the hind paws leaves the back arched and the tail raised.
const CHEST_LOAD: f32 = 0.775;

// Reuse the push stance and paired pad spacing. Move the stance by
// exactly the change in the contact midpoint so the shoulders follow
// the paws. The arm reach and the distance between pads stay unchanged.
fn pin_placement(yaw: f32, r: f32, points: f32) -> (Vec2, Vec2, Vec2) {
    let back = smooth(-yaw.cos());
    let body = crate::yarn::stance(yaw, r, points, back);
    let (push, _) = crate::yarn::pads(body, points, r, 1., back);
    let (top, pair) = crate::yarn::pads(body * 0.28, points, r, 1., 0.);
    (body + (top - push), top, pair)
}

const FLIGHT_TIME: f32 = 0.44;

fn flight_height(t: f32, peak: f32) -> f32 {
    let u = (t / FLIGHT_TIME).clamp(0., 1.);
    4. * u * (1. - u) * peak
}

// Keep the paws on top. Both the coat and the ball texture use the same
// small angle along the pounce direction, independent of the landing slide.
const SETTLE: f32 = 0.18;
const ROCK_TIME: f32 = 1.36;
const DISMOUNT: f32 = 0.28;
const HOLD_TIME: f32 = SETTLE + ROCK_TIME + DISMOUNT;

// The first compression carries the ball forward with the chest.
// The tilt is shared by the fur and ball, with no change of heading.
fn landing_slide(age: f32, points: f32) -> f32 {
    points * 0.045 * (1. - (1. - age / 0.32).clamp(0., 1.).powi(3))
}

fn hug_tilt(age: f32) -> f32 {
    let t = (age - SETTLE).clamp(0., ROCK_TIME);
    0.245
        * (std::f32::consts::TAU * t / 0.8).sin()
        * (-1.55 * t).exp()
        * smooth((ROCK_TIME - t) / 0.26)
}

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
    flight_left: f32,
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
        if self.flight_left > 0. {
            self.flight_left = (self.flight_left - dt).max(0.);
            let ceiling = (clamped.y - board.local(clamped).min.y - self.radius - 2.).max(0.);
            self.lift =
                flight_height(FLIGHT_TIME - self.flight_left, 3.4 * self.radius).min(ceiling);
        } else if self.lift > 0. {
            self.lift = (self.lift - self.radius * dt * 3.5).max(0.);
        }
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
        b.flight_left = 0.;
    }

    fn release_velocity(&self) -> Vec2 {
        // A gentle drag rolls too. Filter click jitter and a deliberate
        // stop separately from the threshold for inviting a fetch.
        if self.tap.is_some() || self.quiet > 0.065 {
            return Vec2::ZERO;
        }
        let velocity = self.speed * (0.95 * smooth((self.travel - 1.) / 4.));
        if velocity.length() < 2.5 {
            Vec2::ZERO
        } else {
            velocity
        }
    }

    fn thrown(&self, radius: f32) -> bool {
        self.travel >= radius.max(6.) && self.speed.length() >= 145.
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
    Search,
    Notice,
    Track,
    Turn,
    Flight,
    Retreat,
    Stalk,
    Spring,
    Catch,
    Swat,
    Toss,
    Next,
    Finish,
    Hook,
    Offer,
    Approach,
    Arrive,
    Align,
    Study,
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
    pin: bool,
    tilt: Vec2,
}
impl Action {
    pub fn clearance(self) -> Vec2 {
        CROUCH_ROOM * (self.pose * (1. - self.hug))
    }

    pub fn paint(
        self,
        pose: &mut Pose,
        render: &mut Renderer,
        foot: Vec2,
        density: f32,
        cat: &crate::cat::Cat,
    ) {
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
        let (mut mid, mut offset) = if self.pin {
            pose.look.y = -1.8 * k;
            pose.head_pitch += 0.18 * k;
            pose.head_yaw -= self.yaw.sin() * 0.32 * k;
            render.gaze.toy_yaw = Some(self.yaw + pose.head_yaw);
            let (_, top, pair) = pin_placement(self.yaw, radius, foot.x * 2. * density);
            (top, pair)
        } else {
            crate::yarn::pads(
                foot * density - spot,
                foot.x * 2. * density,
                radius,
                1.,
                back,
            )
        };
        if self.hug > 0. {
            let h = self.hug * CHEST_LOAD;
            // Account for the renderer's skin scale, height adjustment and
            // chest pivot. Sink the belly slightly into the top of the ball.
            let zoom = cat.cursor_scale;
            let r = (self.radius * 95. / foot.x).clamp(10., 47.5);
            let belly = (cat.body[0] + cat.body[1]) * 0.5;
            let height = ((1.82 * r + belly * zoom).min(118. - belly * zoom) - 30. * (1. - zoom))
                / (GROUND_HEIGHT * zoom)
                - (cat.height - 1.) * 16.;
            let reach = r / zoom;
            let span = (reach * 0.75 + 6.).clamp(17., 36.);
            let mut hold = crate::pose::stand();
            hold.spine_arch = (reach * 0.4 + 3.5).clamp(9., 20.);
            let shoulder = height - hold.spine_arch - 2.;
            hold.pelvis = vec3(0., shoulder + 1., -span);
            hold.chest = vec3(0., shoulder - 2., span);
            // Let the cheek rest against the shoulder while the belly
            // carries the weight. The tilt never changes which side is near.
            hold.head = vec3(0., shoulder + 6., span + 8.);
            hold.head_pitch = 0.60;
            hold.head_yaw = -0.79 * self.yaw.sin();
            hold.head_roll = -0.16 * self.yaw.sin();
            hold.eye_open = pose.eye_open;
            hold.look = vec2(-self.yaw.sin() * 0.78, -2.4);
            hold.tail_side = 0.33;
            hold.tail_lift = 0.18;
            hold.tail_curl_up = 2.15;
            // Bring the paws inward from opposite sides, just above the
            // equator of the sphere. The elbow stays outside the wrist.
            let center = reach - 30. * (1. - zoom) / zoom;
            for (index, foot) in hold.paws.iter_mut().enumerate() {
                let side = if index < 2 { 1. } else { -1. };
                foot.x = foot.x.signum() * (0.96 * reach).max(10.);
                foot.y = center + 0.14 * reach - 4.8 * cat.paw;
                foot.z = side * (0.36 * reach).max(10.);
            }
            hold.paw_curl = [2.77, 2.77, -0.33, -0.33];
            *pose = pose.lerp(&hold, h);
            pose.eye_happy *= 1. - self.hug;
            // Pivot the whole curled pose about the centre of the ball.
            // Its diameter and the skin scale are independent.
            render.toy_grip = Some(crate::model::ToyGrip {
                tilt: crate::motion::Rotation::from_vector(vec3(self.tilt.y, 0., -self.tilt.x)),
                radius: self.radius * 95. / (foot.x * zoom),
                center: vec2(
                    self.contact.x - self.ground.x,
                    self.ground.y - self.contact.y,
                ) * (95. / (foot.x * zoom)),
                grip: h,
                load: self.hug,
            });
            let (sn, cs) = self.yaw.sin_cos();
            mid = mid.lerp(vec2(sn * 0.64, cs * GROUND_Y * 0.64 + 0.28) * radius, h);
            offset = offset.lerp(vec2(cs, -sn * GROUND_Y) * (0.80 * radius), h);
        }
        render.drag_view = GROUND_Y + (0.10 + 0.47 * back) * k * (1. - self.hug * CHEST_LOAD);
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
    contact: contact::Contact,
    pub(super) action: Option<Action>,
    pub(super) epoch: u32,
    behavior: Behavior,
    appeal: appeal::Appeal,
    rig: Rig,
    mood: mood::Mood,
    mind: Mind,
    idle_gesture: bool,
    lure: behavior::Lure,
    waiting: wait::Waiting,
    solo: Solo,
    pending: Option<Game>,
    last_game: Option<Game>,
    pub(super) portal: Option<super::portal::Portal>,
    previous: Option<(Vec2, Vec2)>,
    cursor_ball: Option<Vec2>,
    phase: Phase,
    grab: Option<Grab>,
    down_edge: Option<Vec2>,
    up_edge: Option<Vec2>,
    down: bool,
    protected: Option<(usize, f32)>,
    fetching: bool,
    // Preserve a fetch while the cat is crossing a disconnected fence.
    resume_fetch: Option<usize>,
    rescue: Vec2,
    // The ball can straddle chalk. Only the forepaws may reach over it.
    chalk_hook: Option<Vec2>,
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

    pub(super) fn fixed_ground(&self) -> bool {
        // The last jump sample may already be labelled Catch. A slow
        // walking speed must not clip it. Input is free on the next tick.
        self.committed() || (self.phase == Phase::Catch && self.age == 0. && self.solo.airborne)
    }

    pub(super) fn settling(&self) -> bool {
        self.lure.sitting()
            || matches!(self.phase, Phase::Finish | Phase::Rest)
                && self.grab.is_none()
                && !self.lure.finishing()
    }
    pub(super) fn finishing(&self) -> bool {
        self.phase == Phase::Finish
    }
    pub fn rescale(&mut self, k: f32) {
        for ball in &mut self.balls {
            ball.pos *= k;
            ball.velocity *= k;
        }
        self.reset_tracking();
    }
    pub fn reset_tracking(&mut self) {
        self.contact = Default::default();
        self.appeal.cancel();
        self.mind = Mind::default();
        self.resume_fetch = None;
        self.pending = None;
        self.previous = None;
        self.cursor_ball = None;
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
        self.mind.reset();
        self.mood.reset_round();
        self.lure = Default::default();
        self.solo = Solo::default();
        self.chalk_hook = None;
        self.portal = None;
        self.behavior.clear();
        self.phase = Phase::Rest;
        self.fetching = false;
        self.fly_time = 0.;
        self.age = 0.;
        self.delay = wait;
        self.action = None;
        // An interrupted stance never moves a free or airborne toy.
        // A slight paw lift settles through Toy::step on subsequent ticks.
    }
    fn enter(&mut self, phase: Phase) {
        if matches!(phase, Phase::Notice | Phase::Search | Phase::Track)
            && matches!(
                self.phase,
                Phase::Rest | Phase::Next | Phase::Arrive | Phase::Reconsider
            )
        {
            self.epoch = self.epoch.wrapping_add(1);
        }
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
        let slot = cfg.placed_toy(index);
        let mut model = cfg.yarn_model.preset(slot.style);
        model.size = slot.size;
        model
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
            let radius = model.radius(i.points);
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
                flight_left: 0.,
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
    pub(super) fn queued_ball_press(&self) -> bool {
        self.down_edge
            .is_some_and(|point| self.balls.iter().any(|b| b.contains(point)))
    }
    pub(super) fn waiting_for_paw(&self) -> bool {
        self.contact.waiting_ball().is_some()
    }

    pub(super) fn hand_moving(&self) -> bool {
        self.grab
            .as_ref()
            .is_some_and(|g| g.tap.is_none() && g.travel > 0.5 && g.quiet < 0.15)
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
            && let Some(index) = (if cfg.follow_enabled && !cfg.yarn() {
                nearest(&self.balls, start, release)
            } else if !self.down {
                self.balls.iter().position(|b| b.contains(start))
            } else {
                None
            })
            && !(self.fetching
                && self
                    .protected
                    .is_some_and(|(id, time)| id == index && time > 0.30)
                && index == self.which
                && self.balls[index].velocity.length() > 145.)
        {
            let b = &self.balls[index];
            self.contact.cancel_tap();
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
                if cfg.follow_enabled && grab.travel >= cfg.move_px.clamp(1., 4.) {
                    grab.tap = None;
                }
                return;
            }
            grab.classify(release, cfg);
            if release != old_mouse {
                grab.move_to(b, release, board, dt);
            }
            let tap = grab
                .tap
                .filter(|_| cfg.actions_enabled && cfg.strike_enabled && cfg.follow_enabled);
            let launch = grab.release_velocity();
            let thrown = grab.thrown(b.radius) && launch != Vec2::ZERO;
            self.grab = None;
            // Mouse-up distinguishes a tap from a drag. Only a rendered
            // paw can give a tapped ball its impulse.
            self.balls[index].velocity = launch;
            if let Some(heading) = tap {
                self.contact.arm(index, self.balls[index].pos, heading);
            }
            // A still release can transfer the load to the cat. A real
            // throw is always the player's and starts the fetch immediately.
            if launch != Vec2::ZERO {
                self.lure.caught = false;
            }
            if !(self.lure.committed() || self.lure.holding() && launch == Vec2::ZERO) {
                self.rest(1.8);
            }
            self.protected = Some((index, 0.42));
            self.age = 0.;
            if cfg.toy_fetch
                && cfg.actions_enabled
                && self.mood.rest <= 0.
                && !cfg.follow_enabled
                && !self.behavior.blocked
                && thrown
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
        self.update_on(
            cfg,
            i,
            ground,
            yaw,
            &[],
            &mut Default::default(),
            Default::default(),
            Vec2::ZERO,
        );
    }

    pub(super) fn update_on(
        &mut self,
        cfg: &Settings,
        i: Input,
        ground: Vec2,
        yaw: f32,
        areas: &[DisplayRect],
        fence: &mut super::fence::Enclosure,
        ink: super::chalk::Barrier,
        cursor_offset: Vec2,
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
        let play_board = board.activity(fence.areas()).with_ink(ink);
        self.populate(cfg, i, ground, play_board);
        self.contact.advance(cfg, self.balls.len(), dt);
        if cfg.follow_enabled || !cfg.toy_autoplay || !cfg.actions_enabled {
            self.pending = None;
        }
        let available = if fence.enabled() {
            self.balls
                .iter()
                .filter(|b| play_board.inside(b.pos))
                .count()
        } else {
            self.balls.len()
        };
        if !self.solo.valid(cfg, available, i.points)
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
            // Depth affects occlusion only. Physics, paws and rasterization
            // share the same radius even as the cat walks past the toy.
            b.radius = b.model.radius(i.points);
        }
        self.protected = self
            .protected
            .and_then(|(id, left)| (left > dt).then_some((id, left - dt)));
        self.mood
            .advance(cfg, dt, self.phase == Phase::Rest && self.action.is_none());
        self.control(cfg, i, board, dt, point, old_mouse, yaw);
        let held = self.grab.as_ref().map(|g| g.index);
        // The visible ball is kinematic. Its centre includes clipping
        // and the platform's arrow offset, independent of display mode.
        let cursor =
            (cfg.yarn() && cfg.yarn_collision && held.is_none()).then_some(point + cursor_offset);
        let previous = std::mem::replace(&mut self.cursor_ball, cursor);
        let protected = self.protected.map(|p| p.0);
        let controlled = held.or_else(|| self.contact.waiting_ball()).or_else(|| {
            (matches!(
                self.phase,
                Phase::Hook
                    | Phase::Carry
                    | Phase::Reach
                    | Phase::Catch
                    | Phase::Swat
                    | Phase::Toss
                    | Phase::Reconsider
            ) || (self.phase == Phase::Spring && self.solo.landed && !self.solo.escaped)
                || (self.lure.holding() && !self.fetching && self.lure.caught))
                .then_some(self.which)
        });
        let previous_tilt = self.action.map_or(Vec2::ZERO, |a| a.tilt);
        if held.is_none() && self.phase == Phase::Catch {
            let b = &mut self.balls[self.which];
            if self.solo.impact == Landing::Hug {
                let slide = |t| landing_slide(t, i.points);
                let delta = self.dir * (slide(self.age + dt) - slide(self.age));
                b.pos = board.limit(b.pos + delta, b.radius + 2.);
            }
        }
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
                    && !cfg.yarn()
                    && !self.down
                    && !hover
                    && Some(index) != protected
                    && (ground - old_cat).length() < i.points * 0.80
                {
                    b.kick(old_cat.lerp(ground, u), velocity, i.points * 0.12);
                }
                b.step(dt / steps as f32, board, 2.65 / cfg.toy_inertia);
                if let Some(to) = cursor
                    && Some(index) != protected
                {
                    let from = previous.unwrap_or(to);
                    b.cursor_contact(
                        from.lerp(to, (tick - 1) as f32 / steps as f32),
                        from.lerp(to, u),
                        cfg.collision(i.points),
                        dt / steps as f32,
                        board,
                    );
                }
                if !cfg.follow_enabled
                    && !self.behavior.carried
                    && (self.action.is_none() || self.phase == Phase::Search || self.which != index)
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
        // Physical toys and manual drags keep using the whole desktop.
        // Only the cat's decisions and destinations use the activity board.
        if !fence.traveling()
            && let Some(index) = self.resume_fetch.take()
            && cfg.portal
            && cfg.actions_enabled
            && cfg.toy_fetch
            && held.is_none()
            && !self.behavior.blocked
            && self
                .balls
                .get(index)
                .is_some_and(|b| play_board.inside(b.pos))
        {
            self.which = index;
            self.fetching = true;
            self.behavior.player = Some(point);
            self.behavior.deliver = true;
            self.yaw = yaw;
            self.enter(Phase::Track);
        }
        let unreachable = |index: usize| {
            fence.enabled()
                && self
                    .balls
                    .get(index)
                    .is_none_or(|ball| !play_board.inside(ball.pos))
        };
        let away = held.is_some_and(|index| unreachable(index));
        let chasing = !matches!(self.phase, Phase::Rest | Phase::Search) && unreachable(self.which);
        let mut visit = None;
        let mut scan_remote = false;
        let fetch_after_crossing = self.fetching && held.is_none();
        let pursuit = matches!(
            self.phase,
            Phase::Notice
                | Phase::Track
                | Phase::Turn
                | Phase::Approach
                | Phase::Watch
                | Phase::Next
                | Phase::Reach
                | Phase::Flight
                | Phase::Stalk
                | Phase::Hook
        )
        .then_some(self.which);
        if cfg.portal
            && fence.has_other()
            && !self.behavior.blocked
            && cfg.actions_enabled
            && self.mood.rest <= 0.
            && self.portal.is_none()
            && !self.committed()
        {
            if chasing || away && cfg.toy_tease {
                let index = held.unwrap_or(self.which);
                if let Some(b) = self.balls.get(index).filter(|b| fence.remote(b.pos)) {
                    if !self.behavior.sees(b, ground, yaw) {
                        scan_remote = true;
                    } else if ink.clear(ground, b.pos) {
                        visit = Some(b.pos);
                    }
                }
            } else if held.is_none()
                && cfg.toy_autoplay
                && matches!(self.phase, Phase::Rest | Phase::Search)
                && available == 0
                && (self.phase == Phase::Search
                    || self.pending.is_some()
                    || self.age >= self.delay.max(cfg.toy_idle_s)
                        && self.next() * 100. < cfg.toy_interest)
            {
                for b in self.balls.iter().filter(|b| fence.remote(b.pos)) {
                    if !self.behavior.sees(b, ground, yaw) {
                        scan_remote = true;
                    } else if ink.clear(ground, b.pos) {
                        visit = Some(b.pos);
                        scan_remote = false;
                        break;
                    }
                }
            }
        }
        if visit.is_some() && fetch_after_crossing {
            self.resume_fetch = Some(self.which);
        }
        if !scan_remote && visit.is_none() && (chasing || (away && self.lure.committed())) {
            self.rest(0.4);
        }
        let teasing = cfg.toy_tease
            && !away
            && self.mood.rest <= 0.
            && !cfg.follow_enabled
            && cfg.actions_enabled
            && !self.behavior.blocked
            && play_board.inside(ground);
        if scan_remote {
            if !self.behavior.searching() {
                self.yaw = yaw;
            }
            if self.phase == Phase::Rest {
                self.enter(Phase::Search);
            }
            self.scan_step(dt, ground, i.points, play_board, cfg);
        } else if let Some(mark) = visit {
            self.rest(0.4);
            fence.start(ground, mark, yaw);
        } else if (teasing && held.is_some())
            || (self.lure.finishing() && cfg.actions_enabled && !cfg.follow_enabled)
        {
            let index = held.unwrap_or(self.which);
            if index < self.balls.len() {
                self.tease(index, dt, ground, yaw, i.points, play_board, cfg);
            } else {
                self.rest(1.8);
            }
        } else if held.is_none()
            && cfg.actions_enabled
            && !cfg.follow_enabled
            && !self.behavior.blocked
            && play_board.inside(ground)
            && if self.fetching {
                cfg.toy_fetch
            } else {
                cfg.toy_autoplay
            }
        {
            // A throw locks the chase, not the return address. Let a free
            // pointer redirect the ball only once the cat has reached it.
            // Text drags, wheel gestures and unrelated clicks are not a hand-off.
            if self.behavior.deliver
                && matches!(self.phase, Phase::Reach | Phase::Carry)
                && i.buttons == 0
                && i.wheel == 0
            {
                self.behavior.player = Some(point);
            }
            self.play(dt, ground, yaw, i.points, play_board, point, cfg);
        } else if self.phase != Phase::Rest || self.action.is_some() {
            self.rest(2.2);
        }
        let play_board = board.activity(fence.areas()).with_ink(ink);
        if let Some(index) = pursuit
            && matches!(self.phase, Phase::Rest | Phase::Finish)
            && (chasing || play_board.ink.enabled())
        {
            self.ask_for_ball(index, ground, yaw, i.points, play_board, cfg);
        }
        self.update_appeal(cfg, ground, play_board, fence, i.points, dt);
        if self.phase == Phase::Study {
            self.waiting.study(self.age, self.mind.pause_seconds);
        } else if self.lure.sitting() {
            self.waiting.observe(cfg, dt);
        } else {
            self.waiting.advance(cfg, self.phase == Phase::Offer, dt);
        }
        self.moving = self.action.is_some()
            || held.is_some()
            || self.waiting.weight > 0.
            || self.appeal.active();
        let mut colliders = [(Vec2::ZERO, 0.); 25];
        let mut projected = [(Vec2::ZERO, 0.); 24];
        for (j, b) in self.balls.iter_mut().enumerate() {
            b.pos = board.limit(b.pos, b.radius + 2.);
            colliders[j] = (b.pos, b.radius);
            projected[j] = b.circle();
        }
        let count = self.balls.len();
        let body = (ground - vec2(0., i.points * 0.07), i.points * 0.115);
        for (index, (b, old)) in self.balls.iter_mut().zip(before).enumerate() {
            let travel = b.pos - old;
            // Keep the texture under the paws through the shared tilt.
            let travel = if index == self.which && self.phase == Phase::Catch {
                (self.action.map_or(Vec2::ZERO, |a| a.tilt) - previous_tilt) * b.radius
            } else {
                travel
            };
            b.art.roll(travel, b.radius);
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
            let others = projected[..index]
                .iter()
                .chain(&projected[index + 1..count])
                .copied();
            b.art.contacts(
                projected[index],
                i.scale,
                others.chain(cursor.map(|c| (c, cfg.radius(i.points)))),
            );
            self.moving |= b.velocity.length_squared() > 0.;
            b.art
                .raster_on_floor(&b.model, b.radius * i.scale, Some(cfg.shadow_strength));
            b.size = b.art.side as f32 / i.scale;
        }
    }

    pub(super) fn chalk_stop(&mut self) {
        if self.action.is_some() || self.phase != Phase::Rest || self.lure.finishing() {
            self.contact.probe = None;
            self.rest(1.25);
        }
    }

    pub fn moving(&self) -> bool {
        self.moving || self.contact.active()
    }
}

#[cfg(test)]
mod tests {
    mod appeal;
    mod coast;
    mod pounce;
    use super::*;
    use crate::desktop::Pet;
    #[test]
    fn actual_scene_lights_cat_cursor_and_multiple_toys_without_changing_geometry() {
        // The two simulations must place their balls at identical positions.
        // Otherwise a random occlusion can change a cat pixel's alpha.
        for seed in [37, 8137, 0x1995327] {
            compare_lighting(seed);
        }
    }

    fn compare_lighting(seed: u64) {
        let mut plain = Pet::new();
        let mut light = Pet::new();
        for (p, on) in [(&mut plain, false), (&mut light, true)] {
            let cfg = &mut p.scene.motion.settings;
            cfg.toys_enabled = true;
            cfg.toy_count = 4;
            cfg.toy_mixed = true;
            cfg.follow_gap = 155.;
            cfg.follow_position = 3;
            cfg.cursor = "yarn".into();
            cfg.ambient_enabled = on;
            cfg.ambient_auto = false;
            p.sync_tracking();
            p.toys.random = seed;
        }
        let input = Input {
            dt: 1. / 60.,
            points: 120.,
            scale: 1.,
            x: 610.,
            y: 440.,
            left: 610.,
            top: 440.,
            right: 590.,
            bottom: 460.,
            paint: 1,
            ..Default::default()
        };
        let mut separated = false;
        for i in 0..30 {
            let d = i as f32 * 5.;
            let sample = Input {
                x: 610. + d,
                left: 610. + d,
                right: 590. - d,
                ..input
            };
            let a = plain.sample(sample);
            let b = light.sample(sample);
            assert_eq!((a.x, a.y, a.pixels), (b.x, b.y, b.pixels));
            assert!(plain.pixels != light.pixels);
            assert!(
                plain
                    .pixels
                    .iter()
                    .zip(&light.pixels)
                    .all(|(a, b)| a >> 24 == b >> 24)
            );
            if light.pointer.extra {
                separated = true;
                assert!(light.pointer.displayed() != light.pointer.pixels);
            }
            assert_eq!(light.toys.balls.len(), 4);
            for (toy, reference) in light.toys.balls.iter().zip(&plain.toys.balls) {
                assert_eq!(toy.pos, reference.pos);
                assert_eq!(toy.radius, reference.radius);
                assert!(toy.art.displayed() != toy.art.pixels);
            }
            assert!(light.lighting.targets.is_empty());
        }
        assert!(separated);
    }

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

    #[test]
    fn fence_keeps_toys_free_and_only_chooses_reachable_targets() {
        let mut p = player();
        let s = &mut p.scene.motion.settings;
        s.activity_fence = vec![super::super::fence::Fence {
            id: 0,
            screen: [0., 0., 920., 640.],
            area: [200., 140., 460., 360.],
        }];
        s.fence_enabled = true;
        s.roam_enabled = false;
        let outside = p.toys.balls[0].pos;
        p.sample(scene());
        p.toys.age = 12.;
        for _ in 0..180 {
            p.sample(scene());
            assert!(p.toys.action.is_none());
            assert_eq!(p.toys.balls[0].pos, outside);
        }
        p.scene.motion.settings.toy_count = 2;
        p.sample(scene());
        let inside = p.toys.balls[1].pos;
        assert!(inside.x > 200. && inside.x < 660. && inside.y > 140. && inside.y < 500.);
        p.toys.age = 12.;
        // The first steps of a scan don't have a selected ball yet.
        for _ in 0..300 {
            p.sample(scene());
            if p.toys.phase == Phase::Notice {
                break;
            }
        }
        assert_eq!(p.toys.phase, Phase::Notice);
        assert!(p.toys.action.is_some());
        assert_eq!(p.toys.which, 1);
        p.toys.balls[1].pos = vec2(760., 410.);
        p.sample(scene());
        assert!(p.toys.action.is_none());
        assert!(p.toys.balls[1].pos.x > 660.);
    }

    #[test]
    fn a_fetch_crosses_disconnected_fences_by_portal_and_keeps_the_same_ball() {
        use crate::desktop::fence::Fence;
        for portal in [false, true] {
            let mut p = player();
            let s = &mut p.scene.motion.settings;
            s.activity_fence = vec![
                Fence {
                    id: 11,
                    screen: [0., 0., 920., 640.],
                    area: [120., 100., 490., 400.],
                },
                Fence {
                    id: 12,
                    screen: [920., 0., 920., 640.],
                    area: [310., 120., 440., 390.],
                },
            ];
            s.fence_enabled = true;
            s.roam_enabled = false;
            s.toy_autoplay = false;
            s.portal = portal;
            s.portal_min = 2400.;
            p.displays.update_named([
                (
                    11,
                    DisplayRect {
                        left: 0.,
                        top: 0.,
                        right: 920.,
                        bottom: 640.,
                    },
                ),
                (
                    12,
                    DisplayRect {
                        left: 920.,
                        top: 0.,
                        right: 1840.,
                        bottom: 640.,
                    },
                ),
            ]);
            p.sample(scene());
            p.toys.balls[0].pos = vec2(1480., 315.);
            p.toys.which = 0;
            p.toys.fetching = true;
            p.toys.enter(Phase::Track);
            let mut layered = false;
            let mut resumed = false;
            for _ in 0..165 {
                let frame = p.sample(scene());
                let left = frame.x + scene().x;
                assert!(left < 500. || left >= 1229.99);
                layered |= p.portal_layer().is_some();
                if layered && p.toys.action.is_some() && p.toys.fetching && p.toys.which == 0 {
                    resumed = true;
                    break;
                }
            }
            assert_eq!(layered, portal);
            assert_eq!(resumed, portal);
        }
    }

    #[test]
    fn rear_ball_cannot_repaint_the_head_during_an_uphill_push() {
        let mut p = player();
        let feet = p.last_ground.unwrap();
        let n = p.pixels.len().isqrt();
        let (x, y) = p.scene.render.head_pos;
        let head = feet + vec2(x, y) - vec2(0.5, 126. / 190.) * n as f32;
        let b = &mut p.toys.balls[0];
        b.pos = head;
        b.art.pixels.fill(0xffff0000);
        assert!(head.y + b.radius < feet.y);
        let mut canvas = p.pixels.clone();
        p.toys.depth(
            &mut canvas,
            &mut [],
            n,
            feet,
            n as f32,
            &p.scene.render,
            100,
        );
        assert!(canvas == p.pixels);
    }

    #[test]
    fn toy_sizes_follow_each_setting_independently_of_cat_depth() {
        use crate::yarn::ToySlot;
        let mut cfg = Settings {
            toy_count: 2,
            toy_mixed: false,
            toy_autoplay: false,
            toy_slots: vec![
                ToySlot {
                    style: Style::Yarn,
                    size: 18.,
                },
                ToySlot {
                    style: Style::Tennis,
                    size: 35.,
                },
            ],
            ..config()
        };
        let input = Input {
            points: 123.,
            scale: 2.,
            ..scene()
        };
        for follow in [false, true] {
            cfg.follow_enabled = follow;
            cfg.toy_slots[0].size = 18.;
            let mut w = world(&cfg);
            w.balls[0].pos = vec2(240., 320.);
            w.balls[1].pos = vec2(680., 320.);
            let mut sides = None;
            for y in [100., 320., 570., 440., 100.] {
                w.update(&cfg, input, vec2(460., y), 0.);
                for (b, slot) in w.balls.iter().zip(&cfg.toy_slots) {
                    assert_eq!(b.radius, input.points * slot.size / 200.);
                }
                let sizes = [w.balls[0].size, w.balls[1].size];
                assert_eq!(*sides.get_or_insert(sizes), sizes);
            }
            cfg.toy_slots[0].size = 25.;
            w.sync(&cfg);
            w.update(&cfg, input, vec2(460., 570.), 0.);
            assert_eq!(w.balls[0].radius, input.points * 25. / 200.);
            assert!(w.balls[0].size > sides.unwrap()[0]);
            assert_eq!(w.balls[1].size, sides.unwrap()[1]);
        }
    }

    #[test]
    fn different_sizes_and_styles_survive_adding_and_removing_toys() {
        use crate::controls::{ADD_TOY, REMOVE_TOY, apply};
        let mut cfg = Settings::desktop();
        let pointer = cfg.yarn_model.clone();
        cfg.toys_enabled = false;
        cfg.toy_size = 9.;
        cfg.toy_style = Some(Style::Tennis);
        apply(&mut cfg, &[], ADD_TOY);
        cfg.toy_size = 35.;
        cfg.toy_style = Some(Style::Soccer);
        apply(&mut cfg, &[], ADD_TOY);
        let saved = serde_json::to_string(&cfg).unwrap();
        let mut cfg: Settings = serde_json::from_str(&saved).unwrap();
        let mut w = world(&cfg);
        assert_eq!(
            (w.balls[0].model.size, w.balls[0].model.style),
            (9., Style::Tennis)
        );
        assert_eq!(
            (w.balls[1].model.size, w.balls[1].model.style),
            (35., Style::Soccer)
        );
        cfg.toy_slots[0].size = 13.;
        w.sync(&cfg);
        assert_eq!(w.balls[0].model.size, 13.);
        assert_eq!(w.balls[1].model.size, 35.);
        apply(&mut cfg, &[], REMOVE_TOY);
        assert_eq!(cfg.toy_slots.len(), 1);
        assert_eq!(cfg.toy_slots[0].size, 13.);
        assert_eq!(cfg.yarn_model, pointer);
    }

    #[test]
    fn support_depends_on_the_rig_and_real_radius_at_every_scale() {
        let cat = crate::cat::parse(include_str!("../../cats/01-Black.json")).unwrap();
        let rig = Rig::new(&cat, 32.);
        for n in [72., 112., 190., 360.] {
            for (size, grip) in [
                (8., Landing::Pin),
                (17., Landing::Hug),
                (18., Landing::Hug),
                (19., Landing::Hug),
                (42., Landing::Deflect),
            ] {
                assert_eq!(rig.grip(n * size / 200., n), grip);
            }
        }
        let mut big = cat;
        big.cursor_scale *= 1.5;
        assert_eq!(Rig::new(&big, 32.).grip(17.1, 190.), Landing::Pin);
    }

    #[test]
    fn pinning_preserves_the_push_reach_and_spacing() {
        for i in 0..24 {
            let yaw = std::f32::consts::TAU * i as f32 / 24.;
            let back = smooth(-yaw.cos());
            for r in [4.75, 8., 11.4] {
                let push = crate::yarn::stance(yaw, r, 190., back);
                let (pad, spacing) = crate::yarn::pads(push, 190., r, 1., back);
                let (body, top, pair) = pin_placement(yaw, r, 190.);
                assert!((body - top - (push - pad)).length() < 0.001);
                assert!((spacing.length() - pair.length()).abs() < 0.001);
                assert!(top.y + pair.y.abs() < -0.79 * r);
                assert!(top.x.abs() < pair.x.abs());
            }
        }
    }

    #[test]
    fn both_front_paws_pin_a_tiny_ball_on_the_upper_arc() {
        for size in [5., 8., 12.] {
            let mut p = player();
            let s = &mut p.scene.motion.settings;
            s.toy_size = size;
            s.toy_miss = false;
            s.toy_hunt_rounds = 1;
            s.toy_interest = 0.;
            p.sync_tracking();
            let start = vec2(355., 320.);
            p.toys.balls[0].pos = start;
            p.toys.request(crate::panel::ToyRequest::Hunt);
            let mut frames = 0;
            for _ in 0..800 {
                let i = scene();
                let out = p.sample(i);
                let w = &p.toys;
                if w.phase == Phase::Catch && w.age > 0. {
                    let a = w.action.unwrap();
                    assert!(a.pin && a.hug == 0.);
                    assert_eq!(w.balls[0].pos, start);
                    assert_eq!(w.balls[0].velocity, Vec2::ZERO);
                    let hit = p.scene.render.strike.unwrap();
                    assert_eq!((hit.mask, hit.partner), (3, 1.));
                    let origin = vec2(i.x + out.x, i.y + out.y);
                    let pads =
                        p.scene.render.forepaws.map(|(x, y)| {
                            origin + vec2(x, y) * (i.points / out.pixels as f32) - start
                        });
                    for pad in pads {
                        assert!(pad.y < -0.5 * a.radius, "size {size} {pad:?}");
                        assert!((pad.length() - a.radius).abs() < 1.2, "size {size} {pad:?}");
                    }
                    assert!(pads[0].x > pads[1].x);
                    frames += 1;
                }
                if w.phase == Phase::Release {
                    break;
                }
            }
            assert!(frames > 10, "size {size}, frames {frames}");
        }
    }

    #[test]
    fn oversized_balls_deflect_on_contact_without_a_hug() {
        for size in [35., 50.] {
            let mut p = player();
            let s = &mut p.scene.motion.settings;
            s.toy_size = size;
            s.toy_miss = false;
            s.toy_hunt_rounds = 1;
            s.toy_interest = 0.;
            s.dash = true;
            p.sync_tracking();
            p.toys.balls[0].pos = vec2(355., 320.);
            p.toys.request(crate::panel::ToyRequest::Hunt);
            let mut flew = false;
            for _ in 0..800 {
                p.sample(scene());
                let w = &p.toys;
                assert!(w.phase != Phase::Catch && w.action.is_none_or(|a| a.hug == 0.));
                let b = &w.balls[0];
                if b.lift > 0.5 && !flew {
                    let incoming = (w.solo.landing - w.solo.start).normalize_or_zero();
                    assert!(
                        b.velocity.normalize_or_zero().dot(incoming)
                            >= 30_f32.to_radians().cos() - 0.01
                    );
                    flew = true;
                }
                if flew && b.lift == 0. {
                    break;
                }
            }
            assert!(flew && p.toys.balls[0].lift == 0., "size {size}");
        }
    }

    #[test]
    fn a_catch_rocks_on_top_without_turning_back() {
        let size = 18.;
        let mut p = player();
        let s = &mut p.scene.motion.settings;
        s.toy_hunt_rounds = 1;
        s.toy_miss = false;
        s.toy_interest = 0.;
        s.toy_size = size;
        p.sync_tracking();
        p.toys.balls[0].pos = vec2(355., 320.);
        p.toys.request(crate::panel::ToyRequest::Hunt);
        let mut contact = None;
        let mut peaks = [0.0_f32; 3];
        let mut heading = None;
        let mut released = None;
        let mut strolled = false;
        for _ in 0..800 {
            p.sample(scene());
            let w = &p.toys;
            if w.phase == Phase::Catch {
                let start = *contact.get_or_insert(w.balls[0].pos);
                let center = start + w.dir * landing_slide(w.age, scene().points);
                assert!((w.balls[0].pos - center).length() < 0.01);
                assert_eq!(w.balls[0].velocity, Vec2::ZERO);
                let a = w.action.unwrap();
                let tilt = a.tilt.dot(w.dir);
                assert!(a.tilt.length() < 0.20);
                if tilt.abs() > 0.001 {
                    assert!(a.hug > 0.999);
                    let yaw = *heading.get_or_insert(a.yaw);
                    assert!(wrap(yaw - a.yaw).abs() < 0.001);
                    let half_wave = ((w.age - SETTLE) / 0.4) as usize;
                    if half_wave < 3 {
                        let sign = if half_wave == 1 { -1. } else { 1. };
                        peaks[half_wave] = peaks[half_wave].max(sign * tilt);
                    }
                }
                if a.hug >= 0.999 {
                    let floor = floor(center, a.radius);
                    assert!((a.ground - floor).length() < 0.1);
                }
            }
            if w.phase == Phase::Release && released.is_none() {
                assert_eq!(w.balls[0].velocity, Vec2::ZERO);
                released = Some(w.balls[0].pos);
            }
            if p.roam.active() {
                strolled = true;
                break;
            }
        }
        let distance = (contact.unwrap() - released.unwrap()).length();
        let expected = scene().points * 0.045;
        assert!((distance - expected).abs() < 0.01, "{size}: {distance}");
        assert!(
            peaks[0] > peaks[1] && peaks[1] > peaks[2] && peaks[2] > 0.02,
            "{peaks:?}"
        );
        assert!(strolled);
    }

    #[test]
    fn free_walk_needs_no_toys_and_can_be_disabled() {
        let mut p = Pet::new();
        let s = &mut p.scene.motion.settings;
        s.follow_enabled = false;
        s.toys_enabled = false;
        s.roam_enabled = true;
        s.roam_interval = 4.;
        s.roam_interest = 1;
        p.sync_tracking();
        p.sample(scene());
        let start = p.last_ground.unwrap();
        for _ in 0..450 {
            p.sample(at(vec2(840., 500.), 0));
            if (p.last_ground.unwrap() - start).length() > 35. {
                break;
            }
        }
        assert!(p.toys.balls.is_empty() && p.roam.active());
        assert!((p.last_ground.unwrap() - start).length() > 35.);
        p.scene.motion.settings.roam_enabled = false;
        for _ in 0..35 {
            p.sample(scene());
        }
        let end = p.last_ground.unwrap();
        for _ in 0..310 {
            p.sample(scene());
        }
        assert!(!p.roam.active() && (p.last_ground.unwrap() - end).length() < 0.1);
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
                if p.toys.lure.holding() {
                    break;
                }
            }
            assert!(p.toys.lure.caught && p.toys.lure.holding());
            let ground = p.last_ground.unwrap();
            for _ in 0..85 {
                p.sample(at(far, 1));
                assert!(p.toys.lure.holding());
            }
            // Pull the toy out from under the planted toes. Only now
            // should the cat withdraw, sit and wait for another cue.
            for i in 0..48 {
                p.sample(at(vec2(140., 290. + 80. * (i as f32 * 0.34).sin()), 1));
                assert!(p.toys.action.is_none_or(|a| a.hug == 0.));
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
            let mut pinned = 0;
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
                    assert_eq!(a.hug, 0.);
                    if w.lure.holding() && w.lure.caught {
                        assert_eq!(a.pose, 1.);
                        pinned += 1;
                    }
                    assert_eq!(a.bubble, 0.);
                }
                if pinned > 180 {
                    break;
                }
            }
            assert_eq!(p.toys.behavior.chase, Some(style));
            assert!(
                paw && pinned > 180 && !p.toys.lure.sitting(),
                "{style:?}: paw {paw}, pinned frames {pinned}"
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
    fn a_ball_behind_the_cat_requires_a_sweep_and_small_steps_before_the_chase() {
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
            let mut searched = false;
            let mut glances = [false; 2];
            let mut prior = ground;
            let mut prev = yaw;
            for t in 0..300 {
                p.sample(i);
                let a = p.toys.action.unwrap();
                if t < 13 {
                    assert!((a.ground - ground).length() < 0.02 && wrap(a.yaw - yaw).abs() < 0.002);
                }
                assert!(wrap(a.yaw - prev).abs() < 0.102);
                prev = a.yaw;
                turned |= wrap(a.yaw - yaw).abs() > 1.5;
                if p.toys.phase == Phase::Search {
                    let step = a.ground - prior;
                    assert!(step.length() <= i.points * 0.28 * i.dt + 0.01);
                    assert!(step.dot(vec2(a.yaw.sin(), a.yaw.cos() * GROUND_Y)) >= -0.01);
                    assert!((a.look - ball).length() > 5.);
                    let face = p.scene.render.gaze.forward;
                    let head = face.x.atan2(face.z * GROUND_HEIGHT - face.y * GROUND_Y);
                    let glance = wrap(head - a.yaw);
                    glances[0] |= glance < -0.22;
                    glances[1] |= glance > 0.22;
                    searched |= step.length() > 0.1;
                    assert!(p.toys.portal.is_none() && p.toys.behavior.chase.is_none());
                }
                prior = a.ground;
                if p.toys.phase == Phase::Approach {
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
            assert!(
                moved && searched && glances == [true, true],
                "{skin} moved={moved} searched={searched} glances={glances:?}"
            );
        }
    }

    #[test]
    fn a_visible_toy_wins_even_when_a_hidden_toy_is_closer() {
        let mut cfg = config();
        cfg.follow_enabled = false;
        cfg.toy_count = 2;
        cfg.toy_random = false;
        cfg.toy_delivery = 100.;
        cfg.toy_interest = 100.;
        cfg.toy_watch = false;
        let mut w = world(&cfg);
        let feet = vec2(460., 320.);
        let surface = Board::from(scene());
        for seed in 1..65 {
            w.rest(0.);
            w.age = 100.;
            w.random = seed * 0x987321;
            let front = seed as usize % 2;
            w.balls[front].pos = feet + vec2(9., 227.);
            w.balls[1 - front].pos = feet - vec2(0., 85.);
            w.play(1. / 60., feet, 0., 112., surface, feet, &cfg);
            assert_eq!(w.phase, Phase::Notice);
            assert_eq!(w.which, front);
        }
    }

    #[test]
    fn scanning_does_not_aim_at_an_unseen_ball_or_spend_the_watch_timer() {
        let mut cfg = config();
        cfg.toy_count = 1;
        cfg.follow_enabled = false;
        cfg.toy_watch = false;
        cfg.gaze_enabled = false;
        cfg.toy_interest = 0.;
        let surface = Board::from(scene());
        let mut a = world(&cfg);
        let mut b = world(&cfg);
        for (w, x) in [(&mut a, 412.), (&mut b, 508.)] {
            w.balls[0].pos = vec2(x, 80.);
            w.random = 161;
            w.request(crate::panel::ToyRequest::Hunt);
        }
        let mut feet = vec2(460., 320.);
        for t in 0..45 {
            for w in [&mut a, &mut b] {
                w.play(1. / 60., feet, 0., 112., surface, feet, &cfg);
                assert_eq!(w.phase, Phase::Search, "frame {t}");
                assert_eq!(w.pending, Some(Game::Hunt));
                assert!(w.action.unwrap().gaze.is_none());
            }
            let x = a.action.unwrap();
            let y = b.action.unwrap();
            assert_eq!((x.look, x.ground, x.yaw), (y.look, y.ground, y.yaw));
            feet = x.ground;
        }
        // The head is disabled. Entering the body's view still acquires
        // a new position immediately, without rolling interest again.
        let yaw = a.action.unwrap().yaw;
        a.balls[0].pos = feet + vec2(yaw.sin(), yaw.cos() * GROUND_Y) * 179.;
        a.play(1. / 60., feet, yaw, 112., surface, feet, &cfg);
        assert_eq!(a.phase, Phase::Notice);
        assert_eq!(a.solo.game, Some(Game::Hunt));
        assert!(a.pending.is_none());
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
        let at = p.toys.balls[0].pos;
        let momentum = p.toys.balls[0].velocity;
        assert!(momentum.length() > 25.);
        for _ in 0..12 {
            p.sample(scene());
        }
        let b = &p.toys.balls[0];
        assert!((b.pos - at).dot(momentum.normalize_or_zero()) > b.radius * 0.5);
        assert!(b.velocity.length() > 0. && b.velocity.length() < momentum.length());
    }

    #[test]
    fn a_second_press_before_the_next_paint_cannot_drag_the_throw_to_a_new_app() {
        let mut cfg = config();
        cfg.follow_enabled = false;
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
    fn a_thrown_ball_returns_to_the_new_pointer_even_if_it_moved_during_the_chase() {
        let mut pet = player();
        pet.scene.motion.settings.toy_autoplay = false;
        pet.sample(scene());
        let start = vec2(460., 320.);
        pet.toys.balls[0].pos = start;
        for i in 0..16 {
            pet.sample(at(start + vec2(7. * i as f32, 0.), 1));
        }
        pet.sample(at(vec2(565., 320.), 0));
        assert!(pet.toys.fetching);
        let next = vec2(240., 125.);
        for _ in 0..1000 {
            pet.sample(at(next, 0));
            if pet.toys.phase == Phase::Offer {
                break;
            }
        }
        assert_eq!(pet.toys.phase, Phase::Offer);
        assert!((pet.toys.balls[0].pos - next).length() < 40.);
    }

    #[test]
    fn moving_the_pointer_during_delivery_steers_the_ball_to_the_new_location() {
        for target in [vec2(165., 118.), vec2(836., 488.), vec2(372., 544.)] {
            let mut pet = player();
            for _ in 0..800 {
                pet.sample(scene());
                if pet.toys.phase == Phase::Carry {
                    break;
                }
            }
            assert_eq!(pet.toys.phase, Phase::Carry);
            let old = vec2(scene().x, scene().y);
            for _ in 0..170 {
                if (pet.toys.balls[0].pos - old).length() < 60. {
                    break;
                }
                pet.sample(scene());
            }
            assert_eq!(pet.toys.phase, Phase::Carry);
            let mut previous = pet.toys.balls[0].pos;
            for _ in 0..820 {
                pet.sample(at(target, 0));
                let ball = pet.toys.balls[0].pos;
                assert!((ball - previous).length() < 5., "ball jumped to {ball:?}");
                previous = ball;
                if pet.toys.phase == Phase::Offer {
                    break;
                }
            }
            assert_eq!(
                pet.toys.phase,
                Phase::Offer,
                "target={target:?}, ball={previous:?}"
            );
            assert!((previous - target).length() < 40.);
        }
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
        for cursor_mode in [false, true] {
            let mut p = player();
            p.scene.motion.settings.cursor_mode = cursor_mode;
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
                    "{cursor_mode} {t} {:?}",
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
                            _ => assert!(p.pelvis.y < 16. && p.chest.z > 4.),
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
    fn a_pounce_at_a_vacated_mark_never_hits_or_flashes_on_empty_floor() {
        let mut p = player();
        let s = &mut p.scene.motion.settings;
        s.dash = true;
        s.toy_hunt_rounds = 1;
        s.toy_miss = false;
        s.toy_interest = 0.;
        p.toys.balls[0].pos = vec2(355., 320.);
        p.toys.request(crate::panel::ToyRequest::Hunt);
        for _ in 0..850 {
            p.sample(scene());
            if p.toys.phase == Phase::Spring && p.scene.render.lift > 3. {
                break;
            }
        }
        assert_eq!(p.toys.phase, Phase::Spring);
        let elsewhere = vec2(820., 120.);
        p.toys.balls[0].pos = elsewhere;
        for _ in 0..90 {
            p.sample(scene());
            assert!(p.toys.contact.flash.is_none());
            assert_eq!(p.toys.balls[0].pos, elsewhere);
            assert_eq!(p.toys.balls[0].velocity, Vec2::ZERO);
            if p.toys.phase != Phase::Spring {
                break;
            }
        }
        assert_eq!(p.toys.phase, Phase::Watch);
        assert!(p.toys.solo.escaped);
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
            let mut passed = 0;
            let mut catches = 0;
            for _ in 0..1950 {
                let phase = p.toys.phase;
                let last = p.toys.solo.landed;
                let frame = p.sample(scene());
                let w = &p.toys;
                if let Some(flash) = w.contact.flash.filter(|f| f.strength == 1.) {
                    flashes += 1;
                    assert!(!last && w.solo.landed);
                    assert_eq!(flash.index, 0);
                    let origin = vec2(frame.x + scene().x, frame.y + scene().y);
                    let gap = p
                        .scene
                        .render
                        .forepaws
                        .into_iter()
                        .map(|(x, y)| (origin + vec2(x, y) - w.solo.mark).length())
                        .fold(f32::MAX, f32::min);
                    assert!(gap <= w.balls[0].radius + 3., "pounce hit at {gap}");
                    let b = &w.balls[0];
                    assert!(flash.normal.length() > 0.99);
                    let mut ink = vec![0; b.art.side * b.art.side];
                    crate::fx::toy_contact(
                        &mut ink,
                        b.art.side,
                        b.radius,
                        flash.normal,
                        flash.strength,
                    );
                    assert!(ink.iter().any(|px| *px != 0));
                }
                if phase == Phase::Spring && w.solo.landed {
                    if !last {
                        landings += 1;
                        assert_eq!(w.solo.escaped, miss);
                        if w.solo.impact == Landing::Overrun {
                            assert_eq!(w.balls[0].velocity, Vec2::ZERO);
                            assert_eq!(w.balls[0].pos, w.solo.mark);
                            assert!(w.contact.flash.is_none());
                            passed += 1;
                        } else if w.solo.escaped && w.balls[0].velocity.length() > 20. {
                            assert!((w.balls[0].pos - w.solo.mark).length() > 0.1);
                            escaped += 1;
                        }
                    }
                    if w.solo.escaped {
                        assert_eq!(w.action.unwrap().contact, w.solo.mark);
                    }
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
                    if miss { 2 - passed } else { 0 },
                    if miss { 0 } else { 2 },
                    if fx { 2 - passed } else { 0 }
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
        for cursor_mode in [false, true] {
            let mut p = player();
            let s = &mut p.scene.motion.settings;
            s.cursor_mode = cursor_mode;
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
        assert!(matches!(p.toys.phase, Phase::Search | Phase::Notice));
        assert!(p.toys.action.is_some() && !p.toys.fetching);
    }

    #[test]
    fn ground_pursuit_obeys_follow_speed_without_skipping_the_run_up() {
        for rate in [0.4, 1., 2.] {
            let mut pet = player();
            let cfg = &mut pet.scene.motion.settings;
            cfg.follow_speed = rate;
            cfg.portal = false;
            cfg.dash = false;
            cfg.run = true;
            let mut peak = 0.0f32;
            let mut reached = false;
            for _ in 0..900 {
                let before = pet.last_ground.unwrap();
                pet.sample(scene());
                let step = (pet.last_ground.unwrap() - before).length();
                if pet.toys.phase == Phase::Approach {
                    peak = peak.max(step);
                    assert!(
                        step <= 3.12 * scene().points * scene().dt * rate + 0.01,
                        "{rate}x step={step}"
                    );
                }
                if pet.toys.phase == Phase::Carry {
                    reached = true;
                    break;
                }
            }
            assert!(
                reached && peak > 3. * scene().points * scene().dt * rate,
                "{rate}x peak={peak}"
            );
        }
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
        cfg.cursor = "native".to_string();
        cfg.cursor_collision = false;
        let pos = vec2(460., 320.);
        let mut low = 1f32;
        let mut high = -1f32;
        for k in 0..48 {
            let yaw = k as f32 * std::f32::consts::TAU / 8.;
            let mut p = Pet::new();
            p.scene.motion.settings = cfg.clone();
            p.scene.motion.settings.impact_fx = k % 4 != 3;
            p.sync_tracking();
            let sample = Input {
                skin: (k % 3) as u32,
                ..at(pos, 0)
            };
            p.sample(sample);
            p.toys.random = 0x9e3779b97f4a7c15u64.wrapping_mul((k + 13) as u64);
            p.toys.balls[0].pos = pos;
            let mut press = Input {
                buttons: 1 << (k % 3),
                ..sample
            };
            p.scene.motion.step_around_heel(yaw, yaw);
            if k % 2 == 0 {
                press.paint = 0;
                p.sample(press);
                p.sample(Input {
                    buttons: 0,
                    ..press
                });
                p.scene.motion.step_around_heel(yaw, yaw);
            } else {
                for _ in 0..1 + k % 6 {
                    p.sample(press);
                }
            }
            let mut velocity = Vec2::ZERO;
            for tick in 0..60 {
                let frame = p.sample(sample);
                let b = &p.toys.balls[0];
                if tick == 0 {
                    assert_eq!(b.pos, pos, "kick on mouse up {k}");
                }
                if b.velocity == Vec2::ZERO {
                    assert!(p.toys.contact.flash.is_none());
                    assert_eq!(b.pos, pos);
                    continue;
                }
                velocity = b.velocity;
                let hit = p.scene.render.strike.expect("must be a rendered strike");
                let origin = pos + vec2(frame.x, frame.y);
                let gap = p
                    .scene
                    .render
                    .forepaws
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| hit.mask & (1 << j) != 0)
                    .map(|(_, &(x, y))| (origin + vec2(x, y) - pos).length())
                    .fold(f32::MAX, f32::min);
                assert!(hit.reach > 0. && gap <= b.radius + 4., "{k} gap={gap}");
                assert_eq!(p.toys.contact.flash.is_some(), k % 4 != 3);
                break;
            }
            let forward = vec2(yaw.sin(), yaw.cos() * GROUND_Y);
            let angle = wrap(velocity.y.atan2(velocity.x) - forward.y.atan2(forward.x));
            let expected = 420.;
            assert!(
                (velocity.length() - expected).abs() < 0.01,
                "{k} {velocity:?}"
            );
            assert!(angle.abs() <= std::f32::consts::FRAC_PI_6 + 0.0001);
            low = low.min(angle);
            high = high.max(angle);
            assert!(!p.toys.fetching && p.toys.held().is_none());
            p.sample(sample);
            assert!(p.toys.balls[0].velocity.length() < velocity.length());
        }
        assert!(low < -0.20 && high > 0.20);
        let mut w = world(&cfg);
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
    fn all_eight_drags_free_the_legs_and_only_plant_the_pads_after_stopping() {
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
            for t in 0..185 {
                let input = at(p + axis * (t as f32 - 41.).clamp(0., 54.) * 2.8, 1);
                let f = pet.sample(input);
                if (62..94).contains(&t) {
                    assert!(pet.following_hand && pet.scene.render.paw_support < 0.01);
                    assert!(!pet.scene.motion.is_dragging());
                }
                if t > 180 {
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
    fn a_manual_ball_drag_uses_the_same_travel_and_turns_as_an_empty_pointer() {
        for cursor_mode in [false, true] {
            let mut reference = Pet::new();
            let mut p = Pet::new();
            for pet in [&mut reference, &mut p] {
                let s = &mut pet.scene.motion.settings;
                s.cursor_mode = cursor_mode;
                s.follow_enabled = true;
                s.toys_enabled = true;
                s.toy_count = 1;
                s.cursor = "native".into();
                s.cursor_collision = false;
                s.follow_gap = 48.;
                s.follow_ms = 85;
                s.follow_speed = 0.7;
                s.toy_autoplay = true;
                s.toy_fetch = true;
                pet.sync_tracking();
                for _ in 0..32 {
                    pet.sample(scene());
                }
            }
            let start = vec2(460., 320.);
            p.toys.balls[0].pos = start;
            reference.toys.balls[0].pos = vec2(80., 80.);
            // The first move can arrive between two painted samples.
            p.sample(Input {
                paint: 0,
                ..at(start, 1)
            });
            reference.sample(Input {
                paint: 0,
                ..at(start, 0)
            });
            let mut pos = start;
            let mut max_delta = 0f32;
            let mut max_turn = 0f32;
            for t in 0..260 {
                pos += match t {
                    0..=49 => vec2(5., 0.),
                    50..=139 => vec2(-5., 1.1),
                    140..=199 => vec2(1., -3.),
                    _ => vec2(1.5, 0.4),
                };
                p.sample(at(pos, 1));
                reference.sample(at(pos, 0));
                assert!(p.toys.held().is_some() && !p.toys.fetching);
                if t > 8 {
                    max_delta = max_delta
                        .max((reference.last_ground.unwrap() - p.last_ground.unwrap()).length());
                    max_turn = max_turn.max(
                        wrap(reference.scene.motion.heading() - p.scene.motion.heading()).abs(),
                    );
                    assert!(!p.scene.motion.is_dragging() && p.scene.render.paw_support < 0.01);
                }
            }
            assert!(
                max_delta < 2. && max_turn < 0.07,
                "{cursor_mode} {max_delta} {max_turn}"
            );
        }
    }

    #[test]
    fn following_never_fetches_or_chooses_an_autonomous_round() {
        for cursor_mode in [false, true] {
            let mut p = Pet::new();
            let s = &mut p.scene.motion.settings;
            s.cursor_mode = cursor_mode;
            s.follow_enabled = true;
            s.toys_enabled = true;
            s.toy_count = 1;
            s.toy_autoplay = true;
            s.toy_interest = 100.;
            s.toy_tease = true;
            s.toy_fetch = true;
            s.toy_idle_s = 1.;
            p.sync_tracking();
            p.sample(scene());
            let start = vec2(460., 320.);
            p.toys.balls[0].pos = start;
            for tick in 0..14 {
                p.sample(at(start + vec2(tick as f32 * 10., 0.), 1));
                assert!(p.toys.action.is_none());
            }
            let release = start + vec2(130., 0.);
            p.sample(at(release, 0));
            assert!(p.toys.balls[0].velocity.x > 220.);
            for tick in 0..191 {
                p.sample(at(release - vec2((tick as f32 * 9.).min(400.), 0.), 0));
                assert!(!p.toys.fetching && p.toys.action.is_none() && p.toys.phase == Phase::Rest);
                assert!(p.toys.take_invitation().is_none());
            }
            assert!(p.last_ground.unwrap().x < 300.);
        }
    }

    #[test]
    fn the_cursor_ball_sweeps_free_toys_only_when_collision_is_on() {
        for mode in [false, true] {
            for enabled in [false, true] {
                for keep_arrow in [false, true] {
                    let mut pet = Pet::new();
                    let s = &mut pet.scene.motion.settings;
                    s.cursor_mode = mode;
                    s.follow_enabled = true;
                    s.cursor = "yarn".into();
                    s.toys_enabled = true;
                    s.toy_count = 1;
                    s.yarn_collision = enabled;
                    s.toy_autoplay = false;
                    pet.sync_tracking();
                    pet.pointer.keep_arrow = keep_arrow;
                    let start = vec2(230., 320.);
                    pet.sample(at(start, 0));
                    let ball = vec2(435., 320.) + pet.pointer.center;
                    pet.toys.balls[0].pos = ball;
                    pet.sample(at(vec2(627., 320.), 0));
                    let b = &pet.toys.balls[0];
                    if enabled {
                        assert!(
                            b.velocity.x > 150. && b.velocity.x < 540. && b.velocity.y.abs() < 0.01,
                            "{mode} {keep_arrow} {:?}",
                            b.velocity
                        );
                    } else {
                        assert_eq!(b.velocity, Vec2::ZERO);
                        assert_eq!(b.pos, ball);
                    }
                    pet.sample(at(vec2(627., 320.), 0));
                    assert_eq!(pet.toys.balls[0].pos.x > ball.x, enabled);
                    assert!(pet.toys.held().is_none() && !pet.toys.fetching);
                }
            }
        }
    }

    #[test]
    fn only_a_parked_pet_retrieves_throws_in_either_presentation_mode() {
        for cursor_mode in [true, false] {
            let mut pet = Pet::new();
            let cfg = &mut pet.scene.motion.settings;
            cfg.toy_random = false;
            cfg.toys_enabled = true;
            cfg.toy_count = 1;
            cfg.toy_fetch = true;
            cfg.follow_enabled = false;
            cfg.cursor_mode = cursor_mode;
            cfg.toy_autoplay = false;
            cfg.toy_wait_s = 1.;
            cfg.toy_tries = 1;
            cfg.cursor = "native".into();
            cfg.toy_inertia = if cursor_mode { 1. } else { 3. };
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
                        "{cursor_mode} frame {t} {:?} {last:?} {ground:?}",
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
                    "{cursor_mode} {:?} {gap} {carry}",
                    pet.toys.phase
                );
                if dir.x < 0. {
                    for t in 0..115 {
                        pet.sample(at(dest, 0));
                        let ground = pet.last_ground.unwrap();
                        assert!(
                            (ground - last).length() < 11.,
                            "end of fetch {cursor_mode} {t} {last:?} {ground:?}"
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
        assert_eq!(w.balls[3].model.style, Style::Star);
        assert_eq!(at, w.balls[0].pos);
        cfg.toy_style = Some(Style::Tennis);
        cfg.toy_mixed = false;
        cfg.yarn_model = cfg.yarn_model.preset(Style::Soccer);
        w.sync(&cfg);
        assert!(w.balls.iter().all(|b| b.model.style == Style::Tennis));
        assert_eq!(cfg.yarn_model.style, Style::Soccer);
        assert_eq!(cfg.cursor, "native");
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
