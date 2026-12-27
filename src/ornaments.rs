// SPDX-License-Identifier: AGPL-3.0-only
//! Volumetric plumage, hanging locks, and a bowl held between the paws.
use crate::{
    cat::Cat,
    pose::{Pose, Vec3 as V, vec3 as v},
    raster::{Frame, Raster, clamp, mix, smooth},
};

fn lock(b: &mut Raster, a: V, m: V, c: V, ra: f32, rm: f32, rc: f32) {
    let mut old = a;
    let mut r = ra;
    for j in 1..=5 {
        let t = j as f32 / 5.;
        let u = 1. - t;
        let next = a * (u * u) + m * (u * t * 2.) + c * (t * t);
        let width = ra * u * u + rm * (u * t * 2.) + rc * t * t;
        b.sweep(old, r, next, width, 0.43);
        old = next;
        r = width;
    }
}
fn half(q: f32) -> f32 {
    (q * 0.5).sin()
}
pub fn hair(b: &mut Raster, head: Frame, chest: Frame, cat: &Cat, p: &Pose, time: f32, tuck: f32) {
    let s = b.scale;
    let black = cat.hair.0;
    let red = cat.accent.0;
    let cream = cat.inner.map_or(0xfff7e9, |a| a.0);
    let sw =
        (p.head_roll * 0.82 + p.head_yaw * 0.39 + (time * 2.3).sin() * 0.055).clamp(-0.34, 0.34);
    let compact = 1. - tuck * 0.58;
    let down = smooth((p.head.y - 18.) / 32.);
    // An upper pair of swept wings and two tiers of shorter feathers.
    for (i, k) in [1., -1.].into_iter().enumerate() {
        let flutter = 0.035 * (time * 3. + k * 0.34).sin() - p.ear_splay[i] * 0.78;
        let bend = p.ear_pitch[i].min(1.4);
        let feather = |x: f32, y: f32, z: f32| {
            let x = (x - 15.) * compact;
            let y = (y - 11.) * compact;
            let (sn, cs) = flutter.sin_cos();
            let (sp, cp) = bend.sin_cos();
            head.pos(v(
                k * (15. + x * cs - y * sn),
                11. + (y * cs + x * sn) * cp,
                z - y * sp,
            ))
        };
        let outer = (cat.ear[3] - 27.) * 0.75;
        let lift = cat.ear[4] - 29.3;
        for (a, h, m, n, x, y, r) in [
            (12., 13., 16., 24., 25.8, 30.2, 5.8),
            (12., 12., 21., 21., 25., 22., 4.6),
            (13., 11., 19., 17., 23., 17., 3.9),
            (15., 9., 24., 13.4, 32.4, 13.8, 4.5),
            (16., 8., 24., 9.1, 28.6, 9.2, 3.4),
        ] {
            lock(
                b,
                feather(a, h, -4.),
                feather(m, n, -4.5),
                feather(x + outer, y + lift, -3.6),
                3.6 * compact,
                r * compact,
                0.48,
            );
        }
        b.layer(0.68, 0.83, |q| {
            let u = head.local(q);
            let d = u.x.abs() - 0.51 * u.y;
            let stripe = clamp(1. - (d - 11.9).abs() * 1.42) * smooth((u.y - 13.) * 0.35);
            mix(
                mix(0xd0c4bd, cream, clamp(0.26 + u.y * 0.023 - 0.09 * k)),
                0xcbaea6,
                stripe * 0.56,
            )
        });
        // Layered side wings, dark above and warm at the ends.
        let side = |x: f32, y: f32, z: f32| head.pos(v(k * (15. + (x - 15.) * compact), y, z));
        lock(
            b,
            side(18., 3., 1.),
            side(25., -4., 2.),
            side(34., -2.8, 1.),
            4.8,
            4.45,
            0.42,
        );
        lock(
            b,
            side(18., 1.8, 0.),
            side(24., -5.3, 2.),
            side(31., -5.7, 2.),
            4.4,
            3.25,
            0.38,
        );
        lock(
            b,
            side(18., 0., 4.),
            side(23., -10.5, 4.),
            side(29., -10., 3.),
            4.,
            3.85,
            0.36,
        );
        b.layer(0.6, 0.92, |q| {
            let u = head.local(q);
            let x = u.x.abs();
            let ink = mix(black, red, smooth((x - 20.) * 0.103));
            mix(
                ink,
                0xffdbc6,
                clamp((-u.y - 4.5 + 0.12 * (x - 27.)) * s + 0.5) * smooth((u.y + 8.) * 1.2),
            )
        });
    }
    // Hair behind the body. The ends follow the shoulders, not the head, so
    // the silhouette shortens naturally when lying down or curling up.
    let a = head.pos(v(0., 0., -7.));
    let dest = chest.pos(v(0., -8., -15.));
    let end = a.lerp(dest, compact * (0.62 + 0.38 * down));
    lock(
        b,
        a,
        head.pos(v(0., -17. * compact, -11.)),
        end,
        16.2,
        16.1,
        13. * compact,
    );
    for k in [1., -1.] {
        for i in 0..3 {
            let u = i as f32;
            let start = head.pos(v(k * (14. + 2.1 * u), 0., -4. + u));
            let middle = head.pos(v(k * (16. + 4.2 * u) + sw * 4., -19. * compact, -5.5));
            let tip = chest.pos(v(
                k * (12. + 4.4 * u) + sw * 15.,
                -15. - 2.5 * u + half(time * 4. + u),
                -11. + 3. * u,
            ));
            let tail = start.lerp(tip, compact * (0.60 + 0.40 * down));
            lock(b, start, middle, tail, 5.8 - u, 9.6 - 0.9 * u, 0.78);
        }
    }
    b.layer(1.4, 0.72, |q| {
        let d = head.local(q);
        let lower = clamp((a - q).dot(a - end) / (a - end).length_squared().max(0.01));
        let tint = smooth((lower - 0.35) * 1.5);
        let x = d.x.abs() + lower * 4.;
        let part = (0.52 + 0.48 * (x * 0.75).sin()).powi(5);
        let streak = clamp(1. - ((x - 6.5).abs() - lower * 6.6).abs() * 1.8);
        let hair = mix(black, red, tint * (0.78 - 0.30 * part));
        mix(mix(hair, 0x16141e, 0.36 * part), 0x211722, streak * 0.64)
    });
    // Braids and their crossing ivory ribbon, each with a free tassel.
    for k in [1., -1.] {
        let fade = compact * (0.49 + 0.51 * down);
        let braid = |x: f32, y: f32, z: f32| head.pos(v(k * x + sw * y * 0.43, y * fade, z));
        let root = braid(18.1, 1.8, 7.6);
        let mid = braid(21., -11., 11.7);
        let low = braid(16.7, -21.2, 13.2);
        lock(b, root, mid, low, 4.65, 6.1, 4.16);
        b.layer(0.3, 0.74, |q| {
            let u = head.local(q);
            let y = u.y / fade.max(0.12);
            let x = (u.x - sw * u.y * 0.43) * k - 18.6;
            let stripes = ((y + 17.2).abs() - x.abs() * 0.65).abs();
            let c = mix(black, red, smooth((-y - 3.) / 16.));
            let c = mix(
                c,
                0xf99e7b,
                clamp(-x * 0.19) * smooth((-y - 9.) / 12.) * 0.73,
            );
            mix(
                c,
                0xffe5cc,
                clamp(0.5 + (0.52 - stripes) * s) * smooth((-y - 11.) / 3.4),
            )
        });
        let bead = braid(16.1, -25.1, 14.);
        let end = braid(15.5, -30., 14.5);
        let drift = head.x * ((time * 3. + k).sin() * 0.85 + sw * 5.4);
        lock(b, low, bead, end + drift, 1.55, 1.3, 2.3);
        for dir in [-1., 1.] {
            lock(
                b,
                bead,
                end + drift + head.x * (dir * 3.7),
                end + drift + head.x * (dir * 2.75) - head.y * 1.62,
                1.4,
                2.92,
                0.36,
            );
        }
        lock(
            b,
            bead,
            end + drift,
            end + drift - head.y * 3.62,
            1.35,
            3.51,
            0.3,
        );
        b.layer(0.42, 0.92, |q| {
            let rel = head.local(q) - head.local(bead);
            let glow = smooth(1. - (rel.x + 1.4).abs() / 2.66);
            mix(mix(red, 0x522326, 0.24), 0xf99776, glow * 0.74)
        });
        b.ellipsoid(
            Frame {
                o: bead + head.z * 1.54,
                ..head
            },
            v(1.46, 1.51, 0.97),
        );
        b.layer(0.18, 0.96, |q| {
            let a = head.local(q) - head.local(bead);
            if a.x.abs() + 0.8 * a.y.abs() < 0.86 {
                0x69392b
            } else {
                0xffddae
            }
        });
        // Two metallic diamond clips riding on the temple.
        for i in 0..2 {
            let t = i as f32;
            let pin = braid(21.2 + 1.58 * t, -0.1 - 1.66 * t, 12.35 - 1.1 * t);
            let h = head.y * (1.74 + t * 0.42);
            let w = head.x * (1.13 + t * 0.23);
            for (a, z) in [(h, w), (w, -h), (-h, -w), (-w, h)] {
                b.sweep(pin + a, 0.26, pin + z, 0.26, 0.21);
            }
        }
        b.layer(0.2, 0., |_| 0xfce6d6);
    }
}
pub fn bowl(b: &mut Raster, chest: Frame, t: f32) {
    let f = Frame {
        o: chest.pos(v(-18., -17., 26.)),
        ..chest
    };
    let scale = t.max(0.01);
    let scale_at = |x: f32, y: f32, z: f32| f.pos(v(x * scale, y * scale, z * scale));
    b.ellipsoid(f, v(16.9, 15.4, 15.8) * scale);
    for i in 0..7 {
        let theta = std::f32::consts::PI * (i as f32 + 0.5) / 7.;
        let o = scale_at(13.5 * theta.cos(), 10.8 * theta.sin(), 2.);
        b.ellipsoid(Frame { o, ..f }, v(3.79, 4.24, 4.9) * scale);
    }
    b.layer(0.62, 0.97, |q| {
        let a = f.local(q) / scale;
        if a.y > 0.8 {
            let grains = [(-4., 8.), (6., 6.), (-9., 3.), (2., 12.), (9., 3.)]
                .into_iter()
                .map(|(x, y)| {
                    let radius = ((a.x - x) * (a.x - x) + (a.y - y) * (a.y - y)).sqrt();
                    smooth((a.y - y) * 0.8) * smooth(1. - (radius - 2.1).abs() * 2.3)
                })
                .fold(0f32, f32::max);
            mix(0xfefbf5, 0xc1b8b5, 0.54 * grains)
        } else if a.y > 0.0 || (a.y + 1.0).abs() < 0.18 {
            0x417592
        } else {
            mix(0xa4d8ed, 0x71bdda, 0.8 * smooth((a.x + 2.) / 15.))
        }
    });
    b.ellipsoid(
        Frame {
            o: scale_at(0., -14.72, 0.),
            ..f
        },
        v(9., 1.45, 8.) * scale,
    );
    b.layer(0.32, 0.76, |_| 0x67accb);
}
