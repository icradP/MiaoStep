// SPDX-License-Identifier: AGPL-3.0-only
//! Three character rigs designed against the user's front and side references.
//! All features are in local bone coordinates. No image atlas or sprite rotation.
use crate::{
    cat::{Cat, Style},
    pose::{self, Pose, Vec3 as V, vec3 as v},
    raster::{clamp, mix, smooth},
};
fn ellipse(x: f32, y: f32, w: f32, h: f32) -> f32 {
    (1. - ((x / w).powi(2) + (y / h).powi(2)).sqrt()) * w.min(h)
}
fn cover(d: f32, s: f32) -> f32 {
    clamp(0.5 + d * s)
}
fn lid(x: f32, y: f32, r: f32, up: bool, s: f32) -> f32 {
    let u = (x / r).clamp(-0.86, 0.86);
    let bend = (0.27 - 0.64 * u * u) * r * if up { 1. } else { -1. };
    cover(
        (0.145 * r).max(0.78) - ((x - u * r).powi(2) + (y - bend).powi(2)).sqrt(),
        s,
    )
}
pub fn line(style: Style) -> Option<(u32, f32)> {
    match style {
        Style::Classic => None,
        Style::Sesame => Some((0x080d1b, 0.92)),
        Style::Black => Some((0x41282a, 1.08)),
        Style::Columbia => Some((0x241721, 0.71)),
    }
}
pub fn face(cat: &Cat, p: &Pose, q: V, base: u32, s: f32, meow: f32, squint: f32) -> u32 {
    if q.z < 0.4 {
        return base;
    }
    let sx = q.x.signum();
    let [dx, dy, r, w] = cat.eyes;
    let x = q.x.abs() - dx;
    let y = q.y - dy;
    let open = clamp(p.eye_open + p.eye_delta[usize::from(q.x < 0.)]);
    let happy = p.eye_happy > 0.44;
    let dark = cat.pupil.map_or(0x070508, |x| x.0);
    let sesame = cat.style == Style::Sesame;
    let mut c = if sesame {
        let mask = clamp(1. - (q.x / 18.).powi(2) - ((q.y + 1.) / 10.).powi(2));
        mix(base, 0x282345, 0.65 * mask)
    } else {
        base
    };
    if meow > 0.02 && q.y < -2. && q.z > cat.head[2] * 0.55 {
        let m = ellipse(q.x, q.y + if sesame { 7.7 } else { 16.2 }, 2.5, 2.3 * meow);
        c = mix(c, 0xf39891, cover(m, s) * meow);
    }
    let iris = if sesame {
        mix(0xac4b16, cat.eye.0, clamp(0.51 - y / r * 0.4))
    } else {
        cat.eye.0
    };
    if happy || open < 0.14 {
        return mix(c, cat.eye.0, lid(x, y, r, happy, s));
    }
    let a = if sesame { 1.30 } else { 1.46 };
    // Lower the upper lid over the iris without flattening the eyeball.
    // Leave the lower arc and the gaze controller active during the hold.
    let gap = ellipse(x, y, r, r * a * open);
    let top = r * a * open * (1.1 - 1.02 * squint) + 0.17 * x * squint;
    let gap = gap.min(top - y);
    let inside = ellipse(
        x - sx * p.look.x * r * 0.14,
        y - p.look.y * r * 0.12 + 0.14 * r * squint,
        (r - w).max(0.1) * (1. - 0.12 * squint),
        (r * a - w * 1.11).max(0.1) * open,
    );
    let rim = if sesame { 0x101324 } else { 0x3a2826 };
    c = mix(c, rim, cover(gap + 0.76, s));
    c = mix(c, iris, cover(gap, s));
    c = mix(c, dark, cover(inside, s) * cover(gap, s));
    if !sesame {
        c = mix(
            c,
            0x392522,
            0.8 * cover(0.44 - inside.abs(), s) * cover(gap, s),
        )
    }
    c
}
/// Sesame's gauze follows the tapered forearm from wrist to elbow.
/// Paw curl and the position of the shoulder do not define its plane.
pub struct ArmWrap {
    wrist: V,
    axis: V,
    across: V,
    radius: f32,
    slope: f32,
    cos: f32,
    center: f32,
    width: f32,
}

impl ArmWrap {
    pub fn new(wrist: V, elbow: V, radius: f32, upper: f32, lateral: V) -> Option<Self> {
        let delta = elbow - wrist;
        let length = delta.length();
        if length <= (upper - radius).abs() + 0.01 {
            return None;
        }
        let axis = delta / length;
        let across = (lateral - axis * lateral.dot(axis)).normalize_or_zero();
        let slope = (upper - radius) / length;
        let cos = (1. - slope * slope).sqrt();
        // Measure along the actual surface between tangent circles.
        let span = length * cos;
        let width = (radius * 0.58).min(span * 0.32);
        Some(Self {
            wrist,
            axis,
            across,
            radius,
            slope,
            cos,
            center: (radius * 1.11).min(span * 0.48),
            width,
        })
    }

    pub fn paint(&self, q: V, fur: u32, scale: f32) -> u32 {
        let offset = q - self.wrist;
        let h = offset.dot(self.axis);
        let along = (h + self.slope * self.radius) / self.cos;
        let line = along - self.center;
        let edge = self.width - line.abs();
        if edge < -0.55 - 0.5 / scale {
            return fur;
        }
        // Only paint the cone that connects the two joints. Other sweeps in
        // this layer can cross its plane when the paw folds under the chest.
        let radial = (offset - self.axis * h).length();
        let distance = radial * self.cos - h * self.slope - self.radius;
        if distance.abs() > 0.04 {
            return fur;
        }
        let x = offset.dot(self.across) / radial.max(0.01);
        let stripes = (line / self.width + 0.16 + x * 0.62)
            .abs()
            .min((line / self.width - 0.32 - x * 0.52).abs())
            * self.width;
        let gauze = mix(0xfffcf2, 0x262c3a, cover(0.27 - stripes, scale));
        let outline = mix(fur, 0x101520, cover(edge + 0.42, scale));
        mix(outline, gauze, cover(edge, scale))
    }
}

pub fn tail(cat: &Cat, q: V, base: u32, s: f32) -> u32 {
    match cat.style {
        Style::Sesame => {
            let dy = q.y + 11.2 + q.z * 0.09;
            let edge = 4.05 - dy.abs();
            let wrap = (dy + 0.41 * q.x - 1.5)
                .abs()
                .min((dy - 0.16 * q.x + 1.36).abs());
            let band = mix(0xfffef6, 0x1b202c, cover(0.33 - wrap, s));
            mix(
                mix(base, 0x0d111b, cover(edge + 0.55, s)),
                band,
                cover(edge, s),
            )
        }
        _ => base,
    }
}
pub fn tweak(cat: &Cat, src: &Pose) -> Pose {
    let mut p = *src;
    let upright = smooth((p.head.y - 23.) / 23.);
    // Follow the rig into and out of the curled pose. A blink alone or
    // the closed eyes of a somersault must not move the shoulders.
    let curled = smooth((25. - p.head.y) / 6.) * smooth((p.head_yaw - 0.10) / 0.34);
    match cat.style {
        Style::Black => {
            p.head_pitch -= 0.30 * upright;
            p.head.z += 2.2 * upright;
            p.head.y += 2.35 * upright;
            p.tail_side += 0.28 * upright * smooth((p.tail_lift - 0.2) * 2.);
            p.tail_curl_up += 0.08 * upright;
            p.tail_curl_side += 0.43 * upright;
        }
        Style::Columbia => {
            // Rest the cheek on the shoulder and lay the plaits to one side.
            p.root_yaw -= 0.32 * curled;
            p.head += v(0., 5.4, -3.) * curled;
            p.pelvis.y -= 3.1 * curled;
            p.head_pitch -= 0.37 * upright;
            let on_all_fours = upright * smooth((p.pelvis.y - 16.) / 12.);
            p.head.y += 1.7 * upright + 1.9 * on_all_fours;
            p.chest.y += 2.8 * on_all_fours;
            p.head.z += 3.3 * upright;
            let lifted = upright * smooth((p.tail_lift - 0.2) * 2.);
            p.tail_side += 0.68 * lifted;
            p.tail_curl_side += 0.7 * lifted;
            p.tail_lift -= 0.31 * upright;
        }
        Style::Sesame => {
            // Nestle the broad belly over the haunches, with both front
            // paws tucked below the raised chest.
            p.root_yaw -= 0.15 * curled;
            p.head += v(-3.8, 3.4, 0.) * curled;
            p.chest.y += 4.3 * curled;
            p.pelvis.y -= 3.7 * curled;
            p.head_pitch -= 0.29 * upright;
            p.head.z += 6.1 * upright;
            p.head.y -= 4.0 * upright;
            p.tail_side -= 0.71 * upright * smooth((p.tail_lift - 0.2) * 2.);
            p.tail_curl_up -= 0.20 * upright;
            for paw in &mut p.paws {
                paw.x *= 1.24;
            }
        }
        _ => (),
    }
    p
}
pub fn signature(style: Style, time: f32) -> Pose {
    let mut p = pose::sit(1.);
    match style {
        Style::Black => {
            p.head_roll = -0.18 + 0.04 * (time * 2.5).sin();
            p.head.y -= 6.;
            p.head.z += 4.;
            p.tail_side = 1.20;
            p.tail_curl_side = 3.55;
            p.tail_lift = -0.68;
            p.tail_curl_up = 0.63;
            p.paws[0].z += 7.;
            p.paws[1].z += 7.;
            p.paws[0].x = 6.;
            p.paws[1].x = -6.;
        }
        Style::Columbia => return crate::columbia::sit(1.35, time),
        Style::Sesame => {
            p.head_roll = -0.118;
            p.head.y -= 6.;
            p.head.z += 2.;
            p.paws[0] = v(-5., 25., 36.);
            p.paws[1] = v(-29., 12., 22.);
            p.tail_lift = -0.66;
            p.tail_curl_up = 1.18;
        }
        _ => (),
    }
    p
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    #[test]
    fn gauze_stays_on_the_forearm_as_it_rotates_and_extends() {
        let fur = 0x384256;
        let (base, top) = (4.65, 8.0);
        for axis in [V::Y, -V::Z, v(0.7, 0.24, 0.4).normalize_or_zero()] {
            for length in [9., 12., 19., 30.] {
                let arm = ArmWrap::new(V::ZERO, axis * length, base, top, V::X).unwrap();
                let mut coverage = 0;
                for i in 0..320 {
                    let t = i as f32 / 10.;
                    let h = t * arm.cos - base * arm.slope;
                    let r = (base + h * arm.slope) / arm.cos;
                    let p = axis * h + arm.across * r;
                    if arm.paint(p, fur, 4.) != fur {
                        coverage += 1;
                    }
                    assert_eq!(arm.paint(p + arm.across, fur, 4.), fur);
                }
                assert!((59..=66).contains(&coverage), "{coverage} tenths");
            }
        }
        assert!(ArmWrap::new(V::ZERO, V::ZERO, base, top, V::X).is_none());
    }

    #[test]
    fn black_ears_have_matching_inner_patches() {
        let cat = crate::cat::parse(include_str!("../cats/01-Black.json")).unwrap();
        let mut renderer = crate::Renderer::new();
        let pixels = renderer.draw(&cat, &pose::stand(), 0., 0., 0., 320, false, false);
        let mut count = [0usize; 2];
        for (i, px) in pixels.into_iter().enumerate() {
            if px == 0xff000000 | cat.inner.unwrap().0 {
                count[usize::from(i % 320 >= 160)] += 1;
            }
        }
        assert!(
            count[0] > 45 && count[0].abs_diff(count[1]) <= 2,
            "{count:?}"
        );
    }
}
