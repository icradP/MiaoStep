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
}

pub(crate) struct Toy {
    pub pos: Vec2,
    pub lift: f32,
    pub art: Pointer,
    pub size: f32,
    velocity: Vec2,
    model: Design,
    radius: f32,
}
impl Toy {
    pub fn origin(&self, point: Vec2) -> Vec2 {
        self.pos - point - Vec2::splat(self.size * 0.5) - vec2(0., self.lift)
    }
    fn kick(&mut self, at: Vec2, v: Vec2, reach: f32) {
        let delta = self.pos - at;
        let len = delta.length();
        if len >= self.radius + reach || v.length() < 3. {
            return;
        }
        let normal = if len > 0.1 {
            delta / len
        } else {
            v.normalize_or_zero()
        };
        let speed = (v - self.velocity).dot(normal);
        if speed > 0. {
            self.velocity += normal * (speed * 1.14).min(850.);
            self.pos += normal * ((self.radius + reach - len) * 0.5);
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
    pub fn paint(self, pose: &mut Pose, render: &mut Renderer, foot: Vec2, density: f32) {
        let k = self.pose;
        if k <= 0. {
            return;
        }
        pose.chest = pose.chest.lerp(vec3(0., 32., 11.), k);
        pose.head = pose.head.lerp(vec3(0., 59., 11.), k);
        pose.head_pitch += (0.2 - pose.head_pitch) * k;
        pose.tail_lift += (1.04 - pose.tail_lift) * k;
        let across = if self.yaw.sin() > 0. { -1. } else { 1. };
        let radius = self.radius * density;
        let spot = (foot + self.contact - self.ground) * density;
        render.paw_support = k;
        render.strike = Some(Strike {
            target: spot + vec2(across * 0.32, -0.85) * radius,
            pad_offset: vec2(0.33, across * 0.12) * radius,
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
        self.rest(2.2);
    }
    fn rest(&mut self, wait: f32) {
        self.phase = Phase::Rest;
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
    pub(super) fn update(&mut self, cfg: &Settings, i: Input, ground: Vec2, yaw: f32) {
        if !cfg.toys_enabled || !cfg.pet_visible || i.paint == 0 {
            if !cfg.toys_enabled || !cfg.pet_visible {
                *self = Self::default();
            }
            return;
        }
        let dt = i.dt.clamp(0.0001, 0.1);
        let point = vec2(i.x, i.y);
        let current = Board::from(i);
        // A parked cat belongs to the display where it stopped. Moving
        // the real mouse to a second display must not pull its toys over.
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
        let v = (ground - old_cat) / dt;
        let mouse = (point - old_mouse) / dt;
        let mut before = [Vec2::ZERO; 24];
        for (out, b) in before.iter_mut().zip(&self.balls) {
            *out = b.pos;
        }
        let steps = (dt * 120.).ceil() as usize;
        for b in &mut self.balls {
            b.radius = i.points * b.model.size / 200.;
        }
        for tick in 1..=steps {
            let u = tick as f32 / steps as f32;
            for b in &mut self.balls {
                if cfg.follow_enabled {
                    b.kick(old_cat.lerp(ground, u), v, i.points * 0.20);
                }
                if i.buttons != 0 {
                    b.kick(old_mouse.lerp(point, u), mouse, i.points * 0.08);
                }
                b.step(dt / steps as f32, board, 2.65 / cfg.toy_inertia);
            }
            for k in 1..self.balls.len() {
                let (left, right) = self.balls.split_at_mut(k);
                for a in left {
                    collide(a, &mut right[0]);
                }
            }
        }
        if !cfg.follow_enabled && cfg.toy_autoplay && cfg.actions_enabled && board.inside(ground) {
            self.play(dt, ground, yaw, i.points, board, point);
        } else if self.phase != Phase::Rest || self.action.is_some() {
            self.rest(2.2);
        }
        self.moving = self.action.is_some();
        for (b, old) in self.balls.iter_mut().zip(before) {
            b.pos = board.limit(b.pos, b.radius + 2.);
            b.art.roll(b.pos - old, b.radius);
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
    ) {
        self.age += dt;
        if self.phase == Phase::Rest {
            if self.age < self.delay.max(1.6) {
                return;
            }
            self.which = (self.next() * self.balls.len() as f32) as usize;
            let index = self.which.min(self.balls.len() - 1);
            self.which = index;
            // Prefer an open lane toward the interior. Select a side of
            // the ball with enough space for the paws and both rear feet.
            let b = self.balls[index].pos;
            let x = if b.x < (board.min.x + board.max.x) * 0.5 {
                1.
            } else {
                -1.
            };
            let y = self.next() * 0.52 - 0.26;
            self.dir = vec2(x, y).normalize_or_zero();
            self.yaw = prev_yaw;
            self.enter(Phase::Notice);
        }
        let phase = self.phase;
        let age = self.age;
        let b = &mut self.balls[self.which];
        let stand = board.limit(
            b.pos - self.dir * (b.radius + points * 0.16) + vec2(0., b.radius * 0.7),
            points * 0.43,
        );
        let mut at = ground;
        let mut paw = 0.;
        let mut weight = 1.;
        let mut next = None;
        let mut aim = b.pos - ground;
        // If a different collision dislodges the toy, watch it go.
        // A planted cat cannot be dragged across the desktop by a ball.
        if matches!(phase, Phase::Reach | Phase::Carry) && (stand - ground).length() > 0.17 * points
        {
            b.lift = 0.;
            self.enter(Phase::Watch);
            return;
        }
        match phase {
            Phase::Notice => {
                weight = smooth(age / 0.45);
                if age > 0.56 {
                    next = Some(Phase::Approach);
                }
            }
            Phase::Approach => {
                let delta = stand - ground;
                let d = delta.length();
                let speed = (points * 1.75).min(65. + d * 4.) * smooth(age / 0.24);
                at += delta.normalize_or_zero() * (speed * dt).min(d);
                aim = delta.lerp(b.pos - ground, smooth(1. - d / (points * 0.45)));
                if d < 1. || age > 7. {
                    next = Some(if (b.pos - at).length() < points * 0.45 {
                        Phase::Reach
                    } else {
                        Phase::Watch
                    });
                }
            }
            Phase::Reach => {
                paw = smooth(age / 0.32);
                if age > 0.34 {
                    next = Some(Phase::Carry);
                }
            }
            Phase::Carry => {
                paw = 1.;
                let u = (age / 0.50).clamp(0., 1.);
                b.lift = b.radius * 0.53 * (u * std::f32::consts::PI).sin();
                b.pos += self.dir * (points * 0.85 * dt * smooth(u * 3.));
                at = stand;
                if age > 0.5 {
                    b.lift = 0.;
                    b.velocity = self.dir * (points * 2.3).min(520.);
                    self.release_point = b.pos;
                    next = Some(Phase::Release);
                }
            }
            Phase::Release => {
                paw = smooth(1. - age / 0.19);
                if age > 0.21 {
                    next = Some(Phase::Watch);
                }
            }
            Phase::Watch => {
                weight = smooth((2.3 - age) / 0.52);
                if age > 2.3 {
                    next = Some(Phase::Rest);
                }
            }
            Phase::Rest => return,
        }
        let target = aim.x.atan2(aim.y / GROUND_Y);
        let max = dt * if phase == Phase::Watch { 2.6 } else { 6.5 };
        self.yaw = wrap(self.yaw + wrap(target - self.yaw).clamp(-max, max));
        let visible = b.pos - vec2(0., b.lift);
        let contact = if phase == Phase::Release {
            self.release_point
        } else {
            visible
        };
        let look = mouse.lerp(visible, weight);
        self.action = Some(Action {
            ground: at,
            look,
            contact,
            yaw: self.yaw,
            weight,
            radius: b.radius,
            pose: paw,
        });
        if let Some(next) = next {
            if next == Phase::Rest {
                let pause = 4. + self.next() * 9.;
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
        assert!(approached && raised && touched && watched && finished);
        pet.scene.motion.settings.follow_enabled = true;
        pet.sample(scene());
        assert!(pet.toys.action.is_none() && !pet.parked);
    }
}
