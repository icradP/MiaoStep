// SPDX-License-Identifier: AGPL-3.0-only
//! Ground coordinates and the pounce rig use different units. Resolve the
//! target on the desk first, then test moving joints in the cat's own frame.
use super::*;
use crate::{cat::Cat, desktop::pounce::Pounce, pose::Vec3};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Landing {
    #[default]
    Pin,
    Hug,
    Deflect,
    // A trajectory past the ball. It is only a clean miss if every
    // swept volume clears the sphere on the way to the far side.
    Overrun,
}

pub(super) fn floor(center: Vec2, radius: f32) -> Vec2 {
    center + vec2(0., radius * GROUND_HEIGHT)
}

fn desk(d: Vec2) -> Vec2 {
    vec2(d.x, d.y / GROUND_Y)
}

#[derive(Clone, Copy)]
pub(super) struct Rig {
    zoom: f32,
    body: f32,
    head: f32,
    paw: f32,
    height: f32,
    plant: f32,
}

impl Default for Rig {
    fn default() -> Self {
        Self::new(&Cat::default(), 32.)
    }
}

impl Rig {
    pub fn new(cat: &Cat, tip: f32) -> Self {
        Self {
            zoom: cat.cursor_scale,
            body: (cat.body[0] + cat.body[1]) * 0.5,
            head: cat.head[1],
            paw: cat.paw,
            height: cat.height,
            plant: (tip - 3.6 * cat.paw).clamp(23., 42.),
        }
    }

    // A narrow ball fits between the pads. A wider one can bear the
    // torso until the forelegs can no longer wrap around its equator.
    pub fn grip(self, radius: f32, n: f32) -> Landing {
        let r = radius * 190. / (n * self.zoom);
        let pad = 3.6 * self.paw;
        let arm = 21. * (1. + 0.67 * (self.height - 1.));
        // A broad belly does not move the wrists farther apart than
        // the shoulder sockets. The stance uses a ten-unit half spread.
        let wrist = (0.72 * self.body).min(10. + 0.6 * pad);
        if r < wrist + pad {
            Landing::Pin
        } else if r <= arm + pad + self.body * 0.12 {
            Landing::Hug
        } else {
            Landing::Deflect
        }
    }

    pub fn aligned(self, feet: Vec2, center: Vec2, r: f32, n: f32) -> bool {
        let belly = self.body * self.zoom * n / 190.;
        (desk(feet - floor(center, r))).length() <= (0.54 * r).min(0.78 * belly)
    }

    // Positions in the moving cat's frame. The paws and belly are sampled
    // from the very pose used for rendering, including tuck and extension.
    fn volumes(self, t: f32, power: f32) -> [(Vec3, f32); 8] {
        let height = Pounce::height(t, power);
        let p = Pounce::air_pose(t, height, self.plant);
        let lift =
            Pounce::LIFT * height + (1. / self.zoom - 1.) * p.chest.y.min(30.) / GROUND_HEIGHT;
        let tall = (self.height - 1.) * 16.;
        let stretch = p.squash.sqrt().recip();
        let sphere = |v: Vec3, r| (vec3(v.x * stretch, v.y * p.squash + lift, v.z * stretch), r);
        let pad = |i: usize| sphere(p.paws[i] + Vec3::Y * (4.8 * self.paw), 4.8 * self.paw);
        let body = |v: Vec3| sphere(v + Vec3::Y * tall, self.body);
        [
            pad(0),
            pad(1),
            sphere(p.chest.lerp(p.head, 0.89) + Vec3::Y * tall, self.head),
            body(p.chest),
            body((p.chest + p.pelvis) * 0.5),
            body(p.pelvis),
            pad(2),
            pad(3),
        ]
    }

    // Sweep each segment relative to the moving ball. A slow display must
    // not allow a low jump to tunnel through a ball between two samples.
    pub fn sweep(self, hunt: &Solo, b: &Toy, radius: f32, n: f32, t: f32) -> Option<Vec2> {
        let scale = n * self.zoom / 190.;
        let forward = desk(hunt.landing - hunt.start).normalize_or_zero();
        let side = vec2(forward.y, -forward.x);
        let ball = vec3(b.pos.x, b.pos.y, b.lift);
        let sample = |u: f32| {
            let clock = hunt.sample_t + u * (t - hunt.sample_t);
            let feet = hunt.start.lerp(hunt.landing, Pounce::travel(clock));
            let at = hunt.sample_ball.lerp(ball, u);
            let d = desk(floor(vec2(at.x, at.y), radius) - feet);
            let target = vec3(d.dot(side), radius + at.z / GROUND_HEIGHT, d.dot(forward));
            self.volumes(clock, hunt.elevation)
                .map(|(joint, r)| (joint * scale - target, r * scale + radius))
        };
        let steps = ((t - hunt.sample_t) * 32.).ceil().max(1.) as usize;
        let mut prev = sample(0.);
        for i in 1..=steps {
            let next = sample(i as f32 / steps as f32);
            for ((a, radius), (end, _)) in prev.into_iter().zip(next) {
                let d = end - a;
                let closest = a + d * (-a.dot(d) / d.length_squared().max(1e-6)).clamp(0., 1.);
                if closest.length_squared() <= radius * radius {
                    let xy = side * closest.x + forward * closest.z;
                    let normal = vec2(xy.x, xy.y * GROUND_Y - closest.y * GROUND_HEIGHT);
                    return Some(if normal.length_squared() > 0.001 {
                        normal.normalize_or_zero()
                    } else {
                        vec2(0., -1.)
                    });
                }
            }
            prev = next;
        }
        None
    }
}
