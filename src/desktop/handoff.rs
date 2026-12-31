// SPDX-License-Identifier: AGPL-3.0-only
//! Cross an interruption from the last painted stance. Keep all offsets
//! in desktop space, independent of the changing cursor and its monitor.
use crate::{
    model::{Renderer, Strike},
    motion::{GROUND_Y, wrap},
    pose::{Pose, Vec2},
    raster::smooth,
};

#[derive(Clone, Copy)]
struct Snapshot {
    pose: Pose,
    yaw: f32,
    strike: Option<Strike>,
    support: f32,
    pitch: f32,
    signature: f32,
    lift: f32,
    n: f32,
    feet: Vec2,
}

#[derive(Default)]
pub(super) struct Handoff {
    previous: Option<Snapshot>,
    from: Option<Snapshot>,
    age: f32,
    velocity: Vec2,
    moving: bool,
    coast: bool,
    epoch: u32,
    clearance: Vec2,
    initial_clearance: Vec2,
    dt: f32,
}
impl Handoff {
    pub fn low(&self) -> bool {
        self.previous
            .is_some_and(|f| f.pose.chest.y < 22. || f.pose.pelvis.y < 17.)
    }

    pub fn active(&self) -> bool {
        self.from.is_some()
    }

    pub fn place(
        &mut self,
        last: Option<Vec2>,
        goal: Vec2,
        moving: bool,
        fixed: bool,
        epoch: u32,
        n: f32,
        dt: f32,
        follow_speed: f32,
    ) -> Vec2 {
        let base = last.unwrap_or(goal);
        let dt = dt.clamp(0.0001, 0.1);
        self.dt = dt;
        if fixed {
            self.from = None;
            self.velocity = Vec2::ZERO;
            self.coast = false;
        } else if self.previous.is_some() && (self.moving != moving || epoch != self.epoch) {
            self.from = self.previous;
            self.initial_clearance = self.clearance;
            self.age = 0.;
            self.coast = self.moving && !moving;
            self.velocity *= (n * 1.6) / self.velocity.length().max(n * 1.6);
        }
        self.epoch = epoch;
        self.moving = moving;
        if self.active() {
            self.age += dt;
            if self.age >= 0.28 {
                self.from = None;
                self.coast = false;
            }
        }
        if self.coast && !moving {
            // Short braking steps, never a translation towards the mouse.
            let old = self.velocity;
            self.velocity *= (-24. * dt).exp();
            return base + (old - self.velocity) / 24.;
        }
        if fixed {
            // Held by the user, airborne or actually inside a portal.
            // These paths already own their entire trajectory. In
            // particular an opening's exit delta is not braking velocity.
            return goal;
        }
        // No new game, target or stance owns an absolute starting point.
        // Integrate from the last visible feet with the same ceiling as
        // the fastest ground chase, even on a delayed display tick.
        let delta = goal - base;
        let budget = n * dt * 4.55 * follow_speed;
        let goal = if delta.length_squared() > budget * budget {
            base + delta.normalize_or_zero() * budget
        } else {
            goal
        };
        let speed = (goal - base) / dt;
        self.velocity = self.velocity.lerp(speed, 1. - (-36. * dt).exp());
        goal
    }

    // A crouch may put the paws nearer an edge than a standing body
    // can fit. Reclaim that space as the pose unfolds, not in one tick.
    pub fn room(&mut self, next: Vec2) -> Vec2 {
        let desired = if self.active() {
            self.initial_clearance.lerp(next, smooth(self.age / 0.28))
        } else {
            next
        };
        let d = desired - self.clearance;
        let rate = self.dt * 1.45;
        self.clearance += Vec2::new(d.x.clamp(-rate, rate), d.y.clamp(-rate, rate));
        self.clearance
    }

    pub fn render(
        &mut self,
        pose: &mut Pose,
        yaw: &mut f32,
        render: &mut Renderer,
        n: f32,
        feet: Vec2,
        density: f32,
    ) {
        if let Some(start) = self.from {
            let weight = 1. - smooth(self.age / 0.28);
            *pose = pose.lerp(&start.pose, weight);
            *yaw = wrap(*yaw + wrap(start.yaw - *yaw) * weight);
            render.signature += (start.signature - render.signature) * weight;
            render.lift += (start.lift - render.lift) * weight;
            let pitch = render.drag_view.max(GROUND_Y);
            render.drag_view = pitch + (start.pitch - pitch) * weight;
            if render.strike.is_none()
                && let Some(mut strike) = start.strike
            {
                let ratio = n / start.n;
                strike.target *= ratio;
                // Preserve a releasing paw in desktop coordinates while
                // the body brakes under it, including a density change.
                strike.target += (start.feet - feet) * density;
                strike.pad_offset *= ratio;
                strike.reach *= weight;
                strike.windup *= weight;
                render.strike = Some(strike);
                render.paw_support = start.support * weight;
            }
        }
        self.previous = Some(Snapshot {
            pose: *pose,
            yaw: *yaw,
            strike: render.strike,
            support: render.paw_support,
            pitch: render.drag_view.max(GROUND_Y),
            signature: render.signature,
            lift: render.lift,
            n,
            feet,
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::desktop::{Input, Pet};
    use crate::{motion::wrap, pose::vec2};

    #[test]
    fn parked_rest_gathers_each_foot_before_sitting_without_a_heading_reset() {
        for hz in [30, 60, 120] {
            for skin in 0..3 {
                let mut pet = Pet::new();
                let cfg = &mut pet.scene.motion.settings;
                cfg.follow_enabled = false;
                cfg.roam_enabled = false;
                cfg.toys_enabled = false;
                cfg.custom_rest_schedule = true;
                cfg.sit_after = 18.;
                cfg.stretch = false;
                cfg.sleep = false;
                cfg.lie = false;
                cfg.idle_fx = false;
                cfg.signature = false;
                pet.sync_tracking();
                let input = Input {
                    skin,
                    x: 420.,
                    y: 340.,
                    left: 420.,
                    top: 340.,
                    right: 480.,
                    bottom: 300.,
                    paint: 1,
                    points: 92.,
                    scale: 1.,
                    dt: 1. / hz as f32,
                    ..Default::default()
                };
                pet.sample(input);
                let ground = pet.last_ground.unwrap();
                let yaw = 2.5;
                pet.scene.motion.step_around_heel(yaw, yaw);
                let mut lifted = [None; 2];
                let mut last = pet.handoff.previous.unwrap().pose;
                let mut halfway = false;
                for tick in 1..=hz * 2 {
                    let f = pet.sample(input);
                    let frame = pet.handoff.previous.unwrap();
                    let p = frame.pose;
                    assert!(wrap(frame.yaw - yaw).abs() < 0.01);
                    assert!(
                        (vec2(input.x + f.x, input.y + f.y)
                            + vec2(95., 126.) * (input.points / 190.)
                            - ground)
                            .length()
                            < 0.05
                    );
                    assert!((p.pelvis.y - last.pelvis.y).abs() < 2.);
                    if tick < hz / 5 {
                        assert!(p.pelvis.y > 24.);
                    }
                    halfway |= (17.0..23.0).contains(&p.pelvis.y);
                    for j in 0..2 {
                        if p.paws[2 + j].y > 1. && lifted[j].is_none() {
                            lifted[j] = Some(tick);
                        }
                    }
                    last = p;
                }
                assert!(
                    lifted[0].unwrap() < lifted[1].unwrap(),
                    "skin={skin} hz={hz} lifted={lifted:?}"
                );
                assert!(halfway && last.pelvis.y < 16. && last.chest.y > 28.);
                assert_eq!(pet.scene.motion.settings.sit_after, 18.);
            }
        }
    }
}
