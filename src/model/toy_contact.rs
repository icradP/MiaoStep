// SPDX-License-Identifier: AGPL-3.0-only
//! Local contact in the same three-dimensional coordinates as the rig.
//! The stage can seek to any frame, so every solve starts at the animated
//! pose. No velocity, frame history or screen-space silhouette is required.
use super::{Frame, V, v};

#[derive(Clone, Copy)]
pub(super) struct Sphere {
    pub center: V,
    pub radius: f32,
    pub load: f32,
}

impl Sphere {
    fn normal(self, p: V) -> V {
        let d = p - self.center;
        if d.length_squared() < 1e-8 {
            V::Y
        } else {
            d.normalize_or_zero()
        }
    }

    fn project(self, p: V, pad: f32) -> V {
        let d = p - self.center;
        let overlap = (self.radius + pad - d.length()).max(0.);
        p + self.normal(p) * (self.load * overlap)
    }

    // Compress along the surface normal and spread into both tangents.
    // Keeping the product of the three axes constant preserves the local
    // volume. Project the resulting inner face onto the contact surface.
    pub fn belly(self, p: V, radius: f32) -> (Frame, V) {
        let d = p - self.center;
        let n = self.normal(p);
        let depth = (self.radius + radius - d.length()).max(0.);
        let squeeze = (depth * 0.52).min(radius * 0.28);
        let flat = radius - self.load * squeeze;
        let width = radius * (radius / flat).sqrt();
        let x = if n.z.abs() < 0.9 {
            n.cross(V::Z)
        } else {
            n.cross(V::X)
        }
        .normalize_or_zero();
        let frame = Frame {
            o: self.project(p, radius - squeeze),
            x,
            y: n,
            z: x.cross(n),
        };
        (frame, v(width, flat, width))
    }

    // Fit the shoulder, elbow and wrist to the outside of the ball.
    // The elbow guides the bend, and the wrist stops when the two
    // original bone lengths have been spent. The paw turns tangentially.
    pub fn foreleg(
        self,
        root: V,
        elbow: V,
        wrist: Frame,
        axes: Frame,
        radii: V,
        length: f32,
    ) -> [V; 9] {
        let origin = self.center;
        let start = self.project(root, radii.x);
        let side = axes.x;
        let up = axes.y;
        let forward = axes.z;
        let a = self.normal(start);
        let guide = (forward * 0.72 + side * 0.76 - up * 0.16).normalize_or_zero();
        let end = (side + up * 0.19 - forward * 0.03).normalize_or_zero();
        let mut curve = [start; 9];
        // Preserve the incoming animation at zero pressure. As the paw
        // settles, limit the entire arc to the two bones' combined length.
        let reach = (elbow - root).length() + (wrist.o - elbow).length();
        let mut left = length + (1. - self.load) * (reach - length).max(0.);
        for i in 1..=8 {
            let t = i as f32 / 8.;
            let normal = a
                .lerp(guide, t)
                .lerp(guide.lerp(end, t), t)
                .normalize_or_zero();
            let (from, to, f, r0, r1) = if i <= 4 {
                (root, elbow, t * 2., radii.x, radii.y)
            } else {
                (elbow, wrist.o, t * 2. - 1., radii.y, radii.z)
            };
            let r = r0 + (r1 - r0) * f;
            let goal = origin + normal * (self.radius + r);
            let point = self.project(from.lerp(to, f).lerp(goal, self.load), r);
            let delta = point - curve[i - 1];
            let len = delta.length();
            curve[i] = if len > left {
                curve[i - 1] + delta * (left / len)
            } else {
                point
            };
            left = (left - len).max(0.);
        }
        curve
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BALL: Sphere = Sphere {
        center: V::ZERO,
        radius: 20.,
        load: 1.,
    };

    #[test]
    fn belly_compresses_at_contact_and_recovers_without_losing_local_volume() {
        let p = v(0., 26., 0.);
        for load in [0., 0.25, 0.5, 0.75, 1.] {
            let (frame, r) = Sphere { load, ..BALL }.belly(p, 12.);
            let gap = frame.o.y - r.y - BALL.radius;
            assert!((gap + 6. * (1. - load)).abs() < 0.001);
            assert!((r.x * r.y * r.z - 12_f32.powi(3)).abs() < 0.02);
            assert!(r.x >= 12. && r.y <= 12. && r.x == r.z);
            if load > 0. {
                assert!(r.y < 12. && r.x > 12.);
            }
        }
        let outside = v(16., 35., 4.);
        let (frame, r) = BALL.belly(outside, 12.);
        assert_eq!(frame.o, outside);
        assert_eq!(r, V::splat(12.));
    }

    #[test]
    fn foreleg_curls_on_each_side_without_exceeding_the_bone_length() {
        for side in [-1., 1.] {
            let root = v(-16., 12., side * 14.);
            let axes = Frame {
                o: root,
                x: V::Z * side,
                y: V::Y,
                z: -V::X,
            };
            let wrist = Frame::new(v(0., 0., side * 25.), |q| q);
            let arm = BALL.foreleg(
                root,
                root.lerp(wrist.o, 0.5),
                wrist,
                axes,
                v(7., 5.8, 5.3),
                21.,
            );
            let arc: f32 = arm
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).length())
                .sum();
            assert!(arc <= 21.001 && arc > (arm[8] - arm[0]).length() + 0.2);
            assert!(
                arm.iter()
                    .all(|p| p.length() >= BALL.radius + 4.9 && p.z * side > 0.)
            );
        }
    }
}
