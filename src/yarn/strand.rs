// SPDX-License-Identifier: AGPL-3.0-only
//! A short piece of wool, in ball radii. x/y lie on the desk, z is
//! height above the desk. Project only after solving all contacts.
use super::*;
const COUNT: usize = 17;
const LENGTH: f32 = 0.1625;
const THICKNESS: f32 = 0.063;
// Use the same floor as the body rig. A length of yarn lying towards
// the viewer is foreshortened by the same angle as a planted leg.
const DEPTH: f32 = crate::motion::GROUND_Y;
pub(super) const HEIGHT: f32 = crate::motion::GROUND_HEIGHT;

pub(super) struct Strand {
    nodes: [Vec3; COUNT],
    speed: [Vec3; COUNT],
    wake: f32,
    lift: f32,
    contacts: Vec<(Vec2, f32)>,
}
impl Default for Strand {
    fn default() -> Self {
        let nodes = std::array::from_fn(|i| {
            let s = i as f32 * LENGTH;
            vec3(
                0.51 + s,
                0.23 * (s * 2.8).sin(),
                THICKNESS + (0.17 - s).max(0.),
            )
        });
        Self {
            nodes,
            speed: [Vec3::ZERO; COUNT],
            wake: 0.9,
            lift: 0.,
            contacts: Vec::new(),
        }
    }
}

fn projected(p: Vec3, lift: f32) -> Vec2 {
    vec2(p.x, p.y * DEPTH + (1. + lift - p.z) * HEIGHT)
}
fn exclude(p: &mut Vec3, center: Vec3, r: f32) {
    let d = *p - center;
    let min = r + THICKNESS;
    if d.length_squared() < min * min {
        let normal = if d.length_squared() < 1e-6 {
            Vec3::X
        } else {
            d.normalize_or_zero()
        };
        let surface = center + normal * min;
        if surface.z < THICKNESS {
            // A bead trapped between a sphere and the floor must slide
            // sideways. A plain z clamp would put it back in the sphere.
            let plane = vec3(d.x, d.y, 0.);
            let dir = if plane.length_squared() > 1e-7 {
                plane.normalize_or_zero()
            } else {
                Vec3::X
            };
            let dz = center.z - THICKNESS;
            let radius = (min * min - dz * dz).max(0.).sqrt();
            *p = center + dir * radius;
            p.z = THICKNESS;
        } else {
            *p = surface;
        }
    }
}

impl Strand {
    pub(super) fn settle(
        &mut self,
        travel: Vec2,
        angle: f32,
        lift: f32,
        dt: f32,
        bounds: [f32; 4],
        obstacles: &[(Vec2, f32)],
    ) -> bool {
        if travel.length_squared() > 0.00001
            || (lift - self.lift).abs() > 0.0001
            || self.contacts != obstacles
        {
            self.wake = 0.95;
            self.contacts.clear();
            self.contacts.extend_from_slice(obstacles);
        } else if self.wake <= 0. {
            return false;
        }
        let snapshot = self.nodes;
        let (sin, cos) = angle.sin_cos();
        let heading = vec3(cos, sin / DEPTH, 0.).normalize_or_zero();
        let root = heading * 0.54 + Vec3::Z * (0.17 + lift);
        let delta = vec3(travel.x, travel.y / DEPTH, 0.);
        let n = ((dt * 120.).ceil() as usize).clamp(1, 12);
        let h = (dt / n as f32).clamp(0.0005, 1. / 90.);
        let mut step = delta / n as f32;
        step *= 0.88 / step.length().max(0.88);
        for _ in 0..n {
            let old = self.nodes;
            for j in 1..COUNT {
                // Stick slightly on the floor. A lifted loop retains
                // its momentum, so the tail lags a change of direction.
                let friction = if old[j].z < THICKNESS + 0.008 {
                    11.
                } else {
                    4.8
                };
                self.speed[j] *= (-friction * h).exp();
                // The grazing projection makes a vertical stroke travel
                // further along the desk. Keep the loose end weighted.
                self.speed[j].z -= 74. * h;
                self.nodes[j] += self.speed[j] * h - step;
            }
            for iteration in 0..8 {
                self.nodes[0] = root;
                for j in 1..COUNT {
                    let d = self.nodes[j] - self.nodes[j - 1];
                    let len = d.length().max(0.0001);
                    let correction = d * ((len - LENGTH) / len);
                    if j > 1 {
                        self.nodes[j - 1] += correction * 0.5;
                        self.nodes[j] -= correction * 0.5;
                    } else {
                        self.nodes[j] -= correction;
                    }
                }
                // Give the fibre a small bending stiffness, not a rigid
                // direction. Non-adjacent segments have a finite gauge.
                if iteration % 2 == 0 {
                    for j in 1..COUNT - 1 {
                        let a = self.nodes[j - 1];
                        let b = self.nodes[j + 1];
                        // Wool that has been wound around a ball keeps
                        // some local curl, especially at its loose end.
                        // Distribute the bend over the three masses so it
                        // cannot drive the whole strand across the desk.
                        let tangent = b - a;
                        let curve = if j < 6 {
                            0.05
                        } else if j < 11 {
                            -0.068
                        } else {
                            0.092
                        };
                        let curl = vec3(-tangent.y, tangent.x, 0.) * curve;
                        let bend = ((a + b) * 0.5 + curl - self.nodes[j]) * 0.082;
                        self.nodes[j] += bend;
                        self.nodes[j + 1] -= bend * 0.5;
                        if j > 1 {
                            self.nodes[j - 1] -= bend * 0.5;
                        }
                        for k in j + 3..COUNT {
                            let d = self.nodes[k] - self.nodes[j];
                            let l = d.length();
                            if l > 1e-4 && l < 2. * THICKNESS {
                                let shift = d * ((THICKNESS - l * 0.5) / l);
                                self.nodes[j] -= shift;
                                self.nodes[k] += shift;
                            }
                        }
                    }
                }
                for j in 1..COUNT {
                    let p = &mut self.nodes[j];
                    exclude(p, vec3(0., 0., 1. + lift), 1.);
                    for &(center, r) in obstacles {
                        exclude(
                            p,
                            vec3(center.x, (center.y - (1. + lift - r) * HEIGHT) / DEPTH, r),
                            r,
                        );
                    }
                    p.z = p.z.clamp(THICKNESS, 1.9 + lift);
                    let xy = projected(*p, lift);
                    p.x = xy.x.clamp(bounds[0], bounds[2]);
                    p.y += (xy.y.clamp(bounds[1], bounds[3]) - xy.y) / DEPTH;
                }
            }
            for j in 1..COUNT {
                let velocity = (self.nodes[j] - old[j] + step) / h;
                self.speed[j] = velocity * (8. / velocity.length().max(8.));
                if self.nodes[j].z <= THICKNESS {
                    self.speed[j].z = self.speed[j].z.max(0.);
                }
                // A teleport can exceed the whole strand in a frame.
                // Pull the slack through progressively without stretching.
                let d = self.nodes[j] - self.nodes[j - 1];
                let limit = 1.06 * LENGTH;
                if d.length() > limit {
                    self.nodes[j] = self.nodes[j - 1] + d.normalize_or_zero() * limit;
                }
            }
        }
        self.wake = (self.wake - dt).max(0.);
        let changed = lift != self.lift
            || snapshot
                .iter()
                .zip(self.nodes)
                .any(|(a, b)| (*a - b).length_squared() > 0.0000008);
        self.lift = lift;
        changed
    }

    // Only visible loose wool outside the ball needs a lookup. Keep the
    // normal perpendicular to the moving strand and use its simulated height.
    pub(super) fn light_surface(&self, p: Vec2, r: f32) -> Option<crate::desktop::light::Surface> {
        let w = THICKNESS.max(0.76 / r.max(1.));
        let mut best = w * w;
        let mut result = None;
        let mut a = projected(self.nodes[0], self.lift);
        for pair in self.nodes.windows(2) {
            let b = projected(pair[1], self.lift);
            let d = b - a;
            let t = ((p - a).dot(d) / d.length_squared().max(1e-6)).clamp(0., 1.);
            let nearest = p - (a + d * t);
            let dist = nearest.length_squared();
            if dist < best {
                best = dist;
                let q = pair[0].lerp(pair[1], t);
                if let Some(mut sample) = crate::desktop::light::Surface::sphere(nearest / w, 0.) {
                    sample.foot = vec2(q.x, q.y);
                    sample.height = q.z + w * sample.normal.y;
                    result = Some(sample);
                }
            }
            a = b;
        }
        result
    }

    pub(super) fn paint(&self, buf: &mut [u32], side: usize, center: Vec2, r: f32, model: &Design) {
        let radius = (THICKNESS * r).max(0.76);
        let body = mix(model.base.0, model.thread.0, 0.27);
        // Rounded capsules, with a contact shadow on the desk and a thin
        // light rim along the top surface. Depth foreshortens the turns.
        for shadow in [true, false] {
            for pair in self.nodes.windows(2) {
                let xy = |mut v: Vec3| {
                    if shadow {
                        v.z = 0.;
                        v.x += 0.04;
                    }
                    center + projected(v, self.lift) * r
                };
                let a = xy(pair[0]);
                let b = xy(pair[1]);
                let d = b - a;
                let w = if shadow { radius * 1.7 } else { radius };
                let margin = w + 1.5;
                let left = (a.x.min(b.x) - margin).max(0.) as usize;
                let top = (a.y.min(b.y) - margin).max(0.) as usize;
                let bottom = ((a.y.max(b.y) + margin).ceil() as usize).min(side);
                let right = ((a.x.max(b.x) + margin).ceil() as usize).min(side);
                for y in top..bottom {
                    for x in left..right {
                        let q = vec2(x as f32 + 0.5, y as f32 + 0.5) - a;
                        let nearest =
                            q - d * (q.dot(d) / d.length_squared().max(0.01)).clamp(0., 1.);
                        let distance = nearest.length();
                        let cell = &mut buf[y * side + x];
                        if shadow {
                            fx::over(cell, 0x543522, 0.14 * smooth(1. - distance / w));
                        } else {
                            let light =
                                (0.24 - 0.53 * (nearest.y + nearest.x * 0.4) / w).clamp(0., 1.);
                            let color =
                                mix(mix(model.thread.0, body, 0.73), 0xfff4d6, light * 0.54);
                            fx::over(cell, 0xfff7dc, (w + 0.80 - distance).clamp(0., 1.) * 0.65);
                            fx::over(cell, color, (w + 0.45 - distance).clamp(0., 1.));
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn shadow(buf: &mut [u32], side: usize, center: Vec2, r: f32, lift: f32) {
    let at = center + vec2(0.15, 0.90 + lift) * r;
    let w = vec2(1.21, 0.32 + 0.08 * lift) * r;
    for y in (at.y - w.y).max(0.) as usize..((at.y + w.y).ceil() as usize).min(side) {
        for x in (at.x - w.x).max(0.) as usize..((at.x + w.x).ceil() as usize).min(side) {
            let d = vec2((x as f32 - at.x) / w.x, (y as f32 - at.y) / w.y);
            fx::over(
                &mut buf[y * side + x],
                0x312335,
                (0.19 - 0.12 * lift).max(0.) * smooth(1. - d.length_squared()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DESK: [f32; 4] = [-4., -4., 4., 4.];

    #[test]
    fn free_end_lags_a_turn_and_sags_when_lifted_without_stretching() {
        let mut yarn = Strand::default();
        let before = yarn.nodes[COUNT - 1];
        for t in 0..45 {
            let travel = if t == 20 {
                vec2(13., 0.)
            } else {
                vec2(0., -0.12)
            };
            yarn.settle(travel, PI * 0.5, 0.35, 1. / 60., DESK, &[]);
            if t == 0 {
                assert!((yarn.nodes[COUNT - 1] - before).length() < 0.62);
            }
            for pair in yarn.nodes.windows(2) {
                assert!((pair[0] - pair[1]).length() <= LENGTH * 1.061);
                assert!(pair[1].z >= THICKNESS - 0.0001);
            }
        }
        assert!(yarn.nodes[0].z > 0.5 && yarn.nodes[COUNT - 1].z < 0.10);
    }

    #[test]
    fn a_resting_thread_wakes_for_contacts_then_lies_inside_the_wall() {
        let mut yarn = Strand::default();
        let bounds = [-3., -2., 2.2, 1.2];
        for _ in 0..80 {
            yarn.settle(Vec2::ZERO, 0., 0., 1. / 60., bounds, &[]);
        }
        let p = yarn.nodes[7];
        let size = 0.40;
        let physical = vec3(p.x, p.y, size);
        let other = [(projected(physical, 0.), size)];
        assert!(yarn.settle(Vec2::ZERO, 0., 0., 1. / 60., bounds, &other));
        for _ in 0..80 {
            yarn.settle(Vec2::ZERO, 0., 0., 1. / 60., bounds, &other);
        }
        for node in yarn.nodes {
            let xy = projected(node, 0.);
            assert!(xy.x <= bounds[2] + 0.001 && xy.y <= bounds[3] + 0.001);
            assert!(
                (node - physical).length() > size + THICKNESS - 0.01,
                "{node:?} {physical:?}"
            );
        }
        assert!(!yarn.settle(Vec2::ZERO, 0., 0., 1. / 60., bounds, &other));
    }
}
