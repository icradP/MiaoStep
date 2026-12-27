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
fn soft(x: f32, c: f32, r: f32) -> f32 {
    smooth(1. - (x - c).abs() / r)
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
        Style::Columbia => Some((0x3a2427, 0.79)),
    }
}
pub fn face(cat: &Cat, p: &Pose, q: V, base: u32, s: f32, meow: f32) -> u32 {
    if q.z < 0.4 && cat.style != Style::Columbia {
        return base;
    }
    let sx = q.x.signum();
    let [dx, dy, r, w] = cat.eyes;
    let x = q.x.abs() - dx;
    let y = q.y - dy;
    let open = clamp(p.eye_open + p.eye_delta[usize::from(q.x < 0.)]);
    let happy = p.eye_happy > 0.44;
    if cat.style == Style::Columbia {
        return portrait(cat, q, p, base, s, meow, open, happy);
    }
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
    let gap = ellipse(x, y, r, r * a * open);
    let inside = ellipse(
        x - sx * p.look.x * r * 0.14,
        y - p.look.y * r * 0.12,
        (r - w).max(0.1),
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
// The fringe is split into locks with a curved side part. Coordinates are
// normalized by the skull so highlights and the lashes rotate out of sight.
#[allow(clippy::too_many_arguments)]
fn portrait(
    cat: &Cat,
    q: V,
    p: &Pose,
    base: u32,
    s: f32,
    meow: f32,
    open: f32,
    happy: bool,
) -> u32 {
    let sx = q.x.signum();
    let x = q.x.abs() * 24. / cat.head[0];
    let y = q.y * 21.3 / cat.head[1];
    let z = q.z * 20.4 / cat.head[2];
    let low = 0x37201f;
    let mut c = mix(
        base,
        0xedae9b,
        0.45 * soft(x, 12.2, 5.) * soft(y, -10.7, 2.9),
    );
    // Arched brows and a tiny nose.
    c = mix(
        c,
        low,
        cover(0.42 - (y - 3.7 + 0.049 * (x - 8.).powi(2)).abs(), s)
            * smooth((5.8 - (x - 9.).abs()) * 1.2),
    );
    c = mix(
        c,
        0x784b4a,
        cover(0.27 - (x * x + (y + 8.7).powi(2)).sqrt(), s),
    );
    let [dx, dy, r, _] = cat.eyes;
    let u = x - dx;
    let h = y - dy;
    let radius = r * 1.07;
    if happy || open < 0.17 {
        c = mix(c, low, lid(u, h, r * 1.24, happy, s))
    } else {
        let pupil_x = u - p.look.x * sx * 0.86;
        let pupil_y = h - p.look.y * 0.46;
        let line = 3.35 * open - 0.075 * (u + 0.24).powi(2) - 0.08 * u;
        let eye = ellipse(pupil_x, pupil_y, radius, r * 1.36 * open)
            .min(line - h)
            .min(h + 4.05 * open);
        if eye > -1.5 {
            let grad = clamp((-pupil_y + 0.8) / 4.8);
            let mut iris = mix(0x422928, cat.eye.0, grad);
            iris = mix(
                iris,
                0xefab8c,
                cover(ellipse(pupil_x, pupil_y + 3.45, 2.42, 1.8), s) * 0.93,
            );
            iris = mix(
                iris,
                0x2c191c,
                cover(ellipse(pupil_x, pupil_y + 0.12, 1.47, 2.28), s),
            );
            iris = mix(
                iris,
                0xfff9f1,
                cover(ellipse(pupil_x + 0.36 * sx, pupil_y - 1.03, 1.44, 1.68), s),
            );
            c = mix(c, 0x432325, cover(eye + 0.31, s));
            c = mix(c, iris, cover(eye, s));
        }
        let lash = (1.03 - (h - line - 0.31).abs()).min((6.12 - u).min(u + 5.34) * 0.75);
        let flick = (0.62 - (u - 5.67 - 0.38 * (h - line)).abs()).min(1.1 - (h - line).abs());
        c = mix(c, 0x321c1b, cover(lash.max(flick), s));
    }
    let ly = y + 12.8;
    let mouth = ellipse(x, ly - 1.05, 2.85 + meow * 0.6, 3.85 + meow * 1.4)
        .min(1.95 + 0.17 * x - ly + meow * 0.65);
    c = mix(c, 0x502324, cover(mouth + 0.31, s));
    c = mix(
        c,
        mix(
            0x854338,
            0xee997a,
            cover(ellipse(x, ly + 1.84, 2.94, 2.48), s),
        ),
        cover(mouth - 0.2, s),
    );
    let part = 6.3 - 0.067 * y;
    let crown = -1.65 + 0.032 * (x - 3.).powi(2) + 0.10 * sx;
    let fringe = (part - x).min(y - crown);
    let wing = (x - 6.1 - 0.49 * (7.3 - y).max(0.) - 0.028 * (7.3 - y).max(0.).powi(2)).min(y + 6.);
    let side = (x - 17.0 + 0.038 * (y + 4.3).powi(2)).min(y + 10.6 - 0.087 * (x - 15.3).powi(2));
    let cut = fringe.max(wing).max(side).max(5.2 - z).max(y - 8.9);
    let strand = x + 0.028 * (y - 7.).powi(2) * if x > 7. { -1. } else { 0.55 };
    let mut hair = mix(
        cat.hair.0,
        0x151521,
        0.27 * clamp(0.5 + 0.5 * (strand * 1.48).cos()),
    );
    let grad = if x < 6.6 && z > 8.0 {
        smooth((8.2 - y) / 10.)
    } else {
        smooth((-y - 2.4) / 14.)
    };
    hair = mix(hair, cat.accent.0, 0.77 * grad);
    let rays = soft(strand, 1.45, 1.72)
        + soft(strand, 4.95, 0.86)
        + soft(strand, 9.55, 2.07)
        + soft(strand, 16., 1.74);
    let light = soft(y, 11.26 - 0.008 * x * x, 1.93) * clamp(rays * 1.58);
    hair = mix(hair, 0xa2a9cb, 0.47 * light);
    hair = mix(
        hair,
        0xf2c3ad,
        smooth((y - 13. + x * 0.35) / 7.) * smooth((-q.x - 3.) / 15.) * 0.48,
    );
    if z > 9. {
        let div = (x - 3.73 + 0.055 * y).abs().min((strand - 12.5).abs());
        hair = mix(
            hair,
            0x19131c,
            cover(0.21 - div, s) * smooth((12. - y) * 0.18),
        );
    }
    c = mix(c, 0x362022, cover(cut + 0.51, s));
    mix(c, hair, cover(cut, s))
}
pub fn paw(cat: &Cat, local: V, base: u32, index: usize, s: f32) -> u32 {
    match cat.style {
        Style::Sesame if index == 0 => {
            let line = local.y - 4.4;
            let edge = (2.97 - line.abs()).min(2.9 - line.abs() + 0.045 * local.x);
            let stripes = (line + 0.32 + local.x * 0.33)
                .abs()
                .min((line - 0.9 - local.x * 0.22).abs());
            let color = mix(0xfffcf2, 0x262c3a, cover(0.29 - stripes, s));
            let c = mix(base, 0x101520, cover(edge + 0.48, s));
            mix(c, color, cover(edge, s))
        }
        Style::Columbia if local.z > 4.9 => {
            let x = local.x / cat.paw;
            let y = local.y / cat.paw;
            let mut d = ellipse(x, y + 0.78, 2.2, 1.73);
            for i in -1..=1 {
                d = d.max(ellipse(
                    x - i as f32 * 2.26,
                    y - 2.13 + 0.56 * (i * i) as f32,
                    0.9,
                    1.06,
                ))
            }
            mix(base, 0xdfaa9b, cover(d, s) * smooth((local.z - 4.9) * 0.91))
        }
        _ => base,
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
        Style::Columbia => mix(
            cat.hair.0,
            cat.accent.0,
            smooth((q.y + 11. + 2. * (q.x * 0.62).sin()) * 0.34),
        ),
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
            p.head_pitch -= 0.33 * upright;
            p.head.y += 4.8 * upright;
            p.head.z += 3.3 * upright;
            p.tail_side += 0.55 * upright * smooth((p.tail_lift - 0.2) * 2.);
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
        Style::Columbia => {
            p.head.y += 3.;
            p.chest.y += 4.2;
            p.head_roll = 0.03 * (time * 2.).sin();
            for (i, sign) in [1., -1.].into_iter().enumerate() {
                p.paws[i] = v(26. * sign, 25. + (time * 3.).sin() * sign * 1.4, 15.);
                p.paws[i + 2] = v(14. * sign, 0., 7.);
            }
            p.tail_lift = 0.08;
            p.tail_curl_up = 0.58;
        }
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
