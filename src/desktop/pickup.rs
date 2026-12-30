// SPDX-License-Identifier: AGPL-3.0-only
//! A suspended pet keeps the head near the grab and lets the pelvis,
//! legs and tail swing underneath. Drop has a fixed world-space anchor.
use super::{Input, Pet};
use crate::{
    motion::wrap,
    pose::{self, Pose, Vec2, vec2, vec3},
    raster::smooth,
};

#[derive(Default)]
pub(super) struct Pickup {
    down: bool,
    armed: Option<(Vec2, Vec2, f32)>,
    last_pose: Option<(Pose, f32, f32)>,
    carry: Option<Carry>,
}

struct Carry {
    start: Vec2,
    point: Vec2,
    previous: Vec2,
    ground: Vec2,
    source: Pose,
    signature: f32,
    heading: f32,
    yaw: f32,
    angle: f32,
    speed: f32,
    hang: f32,
    height: f32,
    compression: f32,
    elapsed: f32,
    release: Option<(f32, f32)>,
}

impl Pickup {
    pub fn armed(&self) -> bool {
        self.armed.is_some()
    }
    pub fn active(&self) -> bool {
        self.carry.is_some()
    }
    pub fn ground(&self) -> Option<Vec2> {
        self.carry.as_ref().map(|c| c.ground)
    }
    pub fn yaw(&self) -> Option<f32> {
        self.carry.as_ref().map(|c| c.yaw)
    }
    pub fn draw(&mut self, pose: &mut Pose, yaw: &mut f32, render: &mut crate::model::Renderer) {
        let Some(c) = self.carry.as_ref() else {
            self.last_pose = Some((*pose, *yaw, render.signature));
            return;
        };
        let k = c.hang;
        let t = c.elapsed;
        let pendulum = c.angle;
        let mut suspended = pose::stand();
        let side = (c.yaw.sin() * 2.).clamp(-1., 1.);
        suspended.pelvis = vec3(6. * pendulum, 14., -12.);
        suspended.chest = vec3(2. * pendulum, 34., 11.);
        suspended.head = vec3(0., 54., 13.);
        suspended.head_pitch = 0.03;
        suspended.head_roll = -0.05 * pendulum;
        suspended.root_roll = 0.22 * pendulum;
        suspended.squash = 1.035;
        suspended.ear_pitch = [0.08; 2];
        suspended.tail_lift = -0.84;
        suspended.tail_curl_up = 0.81;
        suspended.tail_side = -side * 0.53 + pendulum * 0.24;
        suspended.tail_curl_side = -side * 0.62;
        suspended.shadow_scale = 0.83;
        suspended.shadow_alpha = 0.64;
        for j in 0..4 {
            let flank = if j % 2 == 0 { 1. } else { -1. };
            let front = j < 2;
            let ripple = (t * 4.7 + j as f32 * 1.56).sin();
            let sway = if front { 6. } else { 12. };
            suspended.paws[j] = vec3(
                flank * if front { 11.2 } else { 11.6 } + sway * pendulum,
                if front { -0.9 } else { -18. } + 0.95 * ripple,
                if front { 17. } else { -17. } + ripple * 1.9,
            );
            suspended.paw_curl[j] = 0.56 + 0.08 * ripple;
        }
        let stand = c.source.lerp(pose, smooth(t / 0.29));
        *pose = stand.lerp(&suspended, k);
        let load = c.compression;
        pose.squash -= 0.115 * load;
        pose.pelvis.y -= 5.3 * load;
        pose.chest.y -= 6.2 * load;
        pose.head.y -= 7.4 * load;
        pose.tail_lift += 0.32 * load;
        *yaw = c.yaw;
        render.signature = c.signature * (1. - smooth(t / 0.25));
        render.flight = c.height;
        render.lift = 32. * c.height;
        render.strike = None;
        render.paw_support = 0.;
        render.drag_view = crate::motion::GROUND_Y - 0.16 * k;
        render.squint = 0.;
    }
}

impl Carry {
    fn tick(&mut self, dt: f32, n: f32, zoom: f32) -> bool {
        self.elapsed += dt;
        let t = self.elapsed;
        let motion = self.point - self.previous;
        let target = (-motion.x / (dt * n * 3.6)).clamp(-1., 1.);
        if self.release.is_none() {
            if motion.length() > (n * dt * 0.17).max(0.35) {
                self.heading = motion.x.atan2(motion.y / crate::motion::GROUND_Y);
            }
            let turn = wrap(self.heading - self.yaw) * (1. - (-14. * dt).exp());
            self.yaw = wrap(self.yaw + turn.clamp(-10. * dt, 10. * dt));
        }
        self.previous = self.point;
        let steps = (dt * 120.).ceil().max(1.) as u32;
        let h = dt / steps as f32;
        for _ in 0..steps {
            self.speed += ((target - self.angle) * 92. - self.speed * 10.4) * h;
            self.angle += self.speed * h;
        }
        let rise = smooth(t / 0.15);
        let anchor = self.point + vec2(0., n * zoom * 0.48);
        self.ground = self.start.lerp(anchor, rise);
        if let Some((time, level)) = self.release {
            let falling = t - time;
            let duration = 0.21 * level.sqrt().max(0.3);
            let hit = falling - duration;
            self.height = level * (1. - (falling / duration).powi(2)).max(0.);
            self.hang = level * (1. - smooth((falling / duration - 0.3) / 0.70));
            self.compression = level * smooth((hit + 0.02) / 0.095) * smooth((0.31 - hit) / 0.235);
            return hit < 0.35;
        }
        self.height = rise;
        self.hang = rise;
        true
    }
}

impl Pet {
    pub(super) fn pickup_input(&mut self, i: Input, on_cat: bool) {
        let cfg = &self.scene.motion.settings;
        let down = i.buttons & 1 != 0;
        if !self.parked || !cfg.pickup || !cfg.actions_enabled || !cfg.pet_visible {
            self.pickup = Pickup {
                down,
                ..Pickup::default()
            };
            return;
        }
        let point = vec2(i.x, i.y);
        let n = i.points.max(1.);
        let can_start =
            !self.fence.traveling() && self.portal_layer().is_none() && !self.toys.committed();
        let lift = &mut self.pickup;
        let fresh = down && !lift.down;
        lift.down = down;
        if fresh
            && on_cat
            && lift.carry.is_none()
            && self.toys.held().is_none()
            && can_start
            && let Some(ground) = self.last_ground
        {
            let at = (point - ground) / n;
            let head = self.scene.render.head_pos;
            let head = vec2(head.0, head.1) / (self.pixels.len().isqrt().max(1) as f32)
                - vec2(0.5, 126. / 190.);
            let body = at.x.abs() < 0.18 && (-0.26..=0.035).contains(&at.y);
            if body || (at - head).length() < 0.16 {
                lift.armed = Some((ground, point, 0.));
            }
        }
        let dt = i.dt.clamp(0.0001, 0.1);
        if !down {
            lift.armed = None;
        }
        if i.paint != 0
            && let Some((ground, press, held)) = &mut lift.armed
        {
            if !fresh {
                *held += dt;
            }
            let dragging = (point - *press).length() >= (n * 0.045).max(4.);
            if (*held >= cfg.pickup_delay || dragging && *held >= 0.08) && can_start {
                let (source, yaw, signature) =
                    lift.last_pose
                        .unwrap_or((pose::stand(), self.scene.motion.heading(), 0.));
                let start = self.last_ground.unwrap_or(*ground);
                lift.carry = Some(Carry {
                    start,
                    point,
                    previous: *press,
                    ground: start,
                    source,
                    signature,
                    heading: yaw,
                    yaw,
                    angle: 0.,
                    speed: 0.,
                    hang: 0.,
                    height: 0.,
                    compression: 0.,
                    elapsed: 0.,
                    release: None,
                });
                lift.armed = None;
                self.scene.sleep_letters = 0.;
                self.scene.signature = 0.;
                self.scene.motion.cancel_input();
                self.placement = Default::default();
            }
        }
        if let Some(c) = &mut lift.carry {
            if c.release.is_none() {
                c.point = point;
                if !down {
                    c.release = Some((c.elapsed, c.height));
                    // Even a release early in the lift keeps the last
                    // visible ground instead of completing a second rise.
                    if c.height < 1. {
                        c.point = c.ground
                            - vec2(
                                0.,
                                n * self.scene.cats[self.scene.index].cursor_scale * 0.48,
                            );
                        c.start = c.ground;
                    }
                }
            }
            if i.paint != 0 && !c.tick(dt, n, self.scene.cats[self.scene.index].cursor_scale) {
                lift.carry = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pos: Vec2, down: bool, skin: u32) -> Input {
        Input {
            skin,
            paint: 1,
            buttons: u8::from(down),
            dt: 1. / 60.,
            points: 148.,
            scale: 1.5,
            x: pos.x,
            y: pos.y,
            left: pos.x,
            right: 1280. - pos.x,
            top: pos.y,
            bottom: 780. - pos.y,
            ..Input::default()
        }
    }
    fn pet_at_rest(skin: u32) -> (Pet, Vec2) {
        let mut p = Pet::new();
        p.scene.motion.settings.follow_enabled = false;
        p.sync_tracking();
        for _ in 0..35 {
            p.sample(sample(vec2(425., 360.), false, skin));
        }
        let h = p.scene.render.head_pos;
        let head = p.last_ground.unwrap() + vec2(h.0, h.1) / 1.5 - vec2(95., 126.) * (148. / 190.);
        (p, head)
    }
    #[test]
    fn dragging_and_releasing_outside_a_fence_keeps_the_whole_cat_inside() {
        let (mut pet, head) = pet_at_rest(0);
        let cfg = &mut pet.scene.motion.settings;
        cfg.fence_enabled = true;
        cfg.activity_fence = vec![crate::desktop::fence::Fence {
            id: 0,
            screen: [0., 0., 1280., 780.],
            area: [200., 130., 520., 460.],
        }];
        pet.sample(sample(head, false, 0));
        for _ in 0..32 {
            pet.sample(sample(head, true, 0));
        }
        assert!(pet.pickup.active());
        let outside = vec2(1120., 42.);
        for tick in 0..90 {
            let f = pet.sample(sample(outside, tick < 25, 0));
            let o = outside + vec2(f.x, f.y);
            assert!(o.x >= 199.99 && o.y >= 129.99 && o.x + 148. <= 720.01 && o.y + 148. <= 590.01);
        }
        assert!(!pet.pickup.active());
        assert!(pet.last_ground.unwrap().x > 600.);
    }

    #[test]
    fn a_held_body_hangs_and_lands_at_release_despite_later_pointer_travel() {
        for skin in 0..3 {
            let (mut p, at) = pet_at_rest(skin);
            for t in 0..56 {
                p.sample(sample(at, true, skin));
                if t < 10 {
                    assert!(!p.pickup.active());
                }
                if t == 12 {
                    assert!(p.pickup.active());
                }
            }
            assert!(p.pickup.active());
            let mut pose = pose::stand();
            let mut yaw = 0.;
            p.pickup.draw(&mut pose, &mut yaw, &mut p.scene.render);
            assert!(pose.paws[..2].iter().all(|f| f.y < pose.chest.y - 25.));
            assert!(pose.paws[2..].iter().all(|f| f.y < pose.pelvis.y - 25.));
            for t in 1..=50 {
                p.sample(sample(at + vec2(7., -1.) * t as f32, true, skin));
            }
            assert!(p.pickup.carry.as_ref().unwrap().angle.abs() > 0.3);
            let landing = p.last_ground.unwrap();
            p.sample(Input {
                paint: 0,
                ..sample(at + vec2(350., -50.), false, skin)
            });
            let mut impact = false;
            for _ in 0..65 {
                p.sample(sample(vec2(100., 46.), false, skin));
                assert!((p.last_ground.unwrap() - landing).length() < 0.05);
                impact |= p.pickup.carry.as_ref().is_some_and(|c| c.compression > 0.6);
            }
            assert!(impact && !p.pickup.active() && p.scene.render.lift == 0.);
            assert!(!p.scene.motion.settings.follow_enabled);
        }
    }

    #[test]
    fn a_deliberate_drag_lifts_early_and_turns_in_all_four_directions() {
        let (mut p, mut at) = pet_at_rest(0);
        p.scene.motion.settings.pickup_delay = 0.30;
        p.sample(sample(at, true, 0));
        for (index, dir) in [vec2(1., 0.), vec2(0., -1.), vec2(-1., 0.), vec2(0., 1.)]
            .into_iter()
            .enumerate()
        {
            for tick in 0..32 {
                at += dir * 3.;
                p.sample(sample(at, true, 0));
                if index == 0 && tick == 6 {
                    assert!(p.pickup.active());
                }
            }
            let yaw = p.pickup.yaw().unwrap();
            assert!(vec2(yaw.sin(), yaw.cos()).dot(dir) > 0.96);
        }
    }

    #[test]
    fn pickup_requires_a_direct_paused_press_and_respects_ball_priority() {
        for scenario in 0..5 {
            let (mut p, head) = pet_at_rest(0);
            let mut press = head;
            match scenario {
                0 => p.scene.motion.settings.follow_enabled = true,
                1 => p.scene.motion.settings.pickup = false,
                2 => press += vec2(67., 0.),
                3 => {
                    p.scene.motion.settings.toys_enabled = true;
                    p.scene.motion.settings.toy_count = 1;
                    p.sample(sample(head, false, 0));
                    // A raised ball can cover the face while its floor
                    // contact is in front of the cat.
                    let feet = p.last_ground.unwrap();
                    p.toys.balls[0].pos = vec2(head.x, feet.y);
                    p.toys.balls[0].lift = feet.y - head.y;
                }
                _ => {}
            }
            for t in 0..66 {
                p.sample(sample(
                    if t == 0 { press } else { head },
                    t < 9 || scenario != 4,
                    0,
                ));
                assert!(!p.pickup.active(), "scenario {scenario}");
            }
            if scenario == 3 {
                assert!(p.toys.held().is_some());
            }
        }
    }
}
