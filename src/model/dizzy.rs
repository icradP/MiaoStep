// SPDX-License-Identifier: AGPL-3.0-only
//! Animated ink on the face, so the locks and the far cheek still occlude it.
use crate::{
    Cat,
    cat::Style,
    pose::Vec3,
    raster::{clamp, mix, smooth},
};
use std::f32::consts::TAU;

pub(super) fn eye(cat: &Cat, point: Vec3, normal: u32, amount: f32, time: f32, scale: f32) -> u32 {
    if point.z <= 0. {
        return normal;
    }
    let [x, y, r, ..] = cat.eyes;
    let (dx, dy, rx, ry, paper, ink) = match cat.style {
        Style::Columbia => (
            point.x.abs() * 25.4 / cat.head[0] - x,
            point.y * 23.6 / cat.head[1] - y + 0.6,
            r * 1.32,
            r * 1.20,
            0xfff1ea,
            0x432a5e,
        ),
        Style::Sesame => (
            point.x.abs() - x,
            point.y - y,
            r * 1.23,
            r * 1.44,
            0x191825,
            cat.eye.0,
        ),
        Style::Black => (
            point.x.abs() - x,
            point.y - y,
            r * 1.02,
            r * 1.43,
            cat.fur.0,
            cat.eye.0,
        ),
        Style::Classic => (
            point.x.abs() - x,
            point.y - y,
            r * 1.25,
            r * 1.25,
            cat.fur.0,
            cat.eye.0,
        ),
    };
    if dx.abs() > rx * 1.18 || dy.abs() > ry * 1.18 {
        return normal;
    }
    // The eye centres are mirrored; the ink rotates in the same head
    // coordinates on both sides. Positive angles are counterclockwise.
    let x = point.x.signum() * dx / rx;
    let y = dy / ry;
    let radius = x.hypot(y);
    let unit = scale * rx.min(ry);
    let aa = |d: f32| clamp(0.5 + d * unit);
    // Distance to the nearest turn of a continuous Archimedean spiral.
    // The centre dot closes its singularity on very small cursors.
    let angle = (y.atan2(x) - time * 5.1) / TAU;
    let winding = if unit < 6. { 1.48 } else { 1.96 };
    let delta = ((radius * winding - angle + 0.5).rem_euclid(1.) - 0.5).abs() / winding;
    let line = aa(0.091 - delta).max(aa(0.12 - radius)) * aa(0.96 - radius);
    let spiral = mix(paper, ink, line);
    mix(normal, spiral, aa(1.09 - radius) * smooth(amount))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::vec3;

    #[test]
    fn the_two_irises_have_the_same_phase_in_head_coordinates() {
        for json in [
            include_str!("../../cats/01-Black.json"),
            include_str!("../../cats/02-Columbia.json"),
            include_str!("../../cats/03-Sesame.json"),
        ] {
            let c = crate::cat::parse(json).unwrap();
            let (x, y) = (c.eyes[0], c.eyes[1]);
            for time in [0., 0.13, 0.35, 0.65] {
                for i in -5..=5 {
                    let offset = c.eyes[2] * i as f32 / 8.;
                    let at = |side: f32| {
                        eye(
                            &c,
                            vec3(x * side + offset, y + 1., c.head[2] * 0.7),
                            0,
                            1.,
                            time,
                            3.,
                        )
                    };
                    assert_eq!(at(1.), at(-1.));
                }
            }
        }
    }

    #[test]
    fn both_spirals_move_with_time_and_leave_no_residue() {
        for json in [
            include_str!("../../cats/01-Black.json"),
            include_str!("../../cats/02-Columbia.json"),
            include_str!("../../cats/03-Sesame.json"),
        ] {
            let c = crate::cat::parse(json).unwrap();
            for side in [-1., 1.] {
                let mut changed = 0;
                for i in 0..50 {
                    let p = vec3(
                        side * (c.eyes[0] + i as f32 * 0.02 * c.eyes[2]),
                        c.eyes[1],
                        c.head[2] * 0.7,
                    );
                    assert_eq!(eye(&c, p, 0x123456, 0., 0., 3.), 0x123456);
                    changed +=
                        usize::from(eye(&c, p, 0, 1., 0., 3.) != eye(&c, p, 0, 1., 0.32, 3.));
                }
                assert!(changed > 16, "{} {side}", c.name);
            }
        }
    }
}
