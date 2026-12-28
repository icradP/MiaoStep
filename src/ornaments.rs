// SPDX-License-Identifier: AGPL-3.0-only
//! Plumage, hanging locks and handheld accessories.
use crate::{
    cat::Cat,
    paint::{PaintSurface, map_ellipsoid},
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

#[allow(clippy::too_many_arguments)]
pub fn hair(
    b: &mut Raster,
    head: Frame,
    chest: Frame,
    hip: Frame,
    cat: &Cat,
    p: &Pose,
    time: f32,
    tuck: f32,
    shape: crate::columbia::Shape,
    flow: &crate::columbia::Flow,
) {
    let s = b.scale;
    b.current_tag = PaintSurface::Hair.index() as u8;
    let painted = cat.painted();
    let hair_frame = Frame {
        o: head.pos(v(0., -6., -4.)),
        ..head
    };
    let hair_radii = v(cat.head[0] * 1.55, cat.head[1] * 1.75, cat.head[2] * 1.55);
    let tint_hair = |q: V, base_col: u32| -> u32 {
        if let Some(p_map) = painted {
            let (u, vc) = map_ellipsoid(hair_frame, hair_radii, q);
            p_map.sample(PaintSurface::Hair, u, vc, base_col)
        } else {
            base_col
        }
    };
    // Fixed local anchors for the fringe, wings and plaits, independent of view.
    let width = cat.head[0] / 25.4;
    let height = cat.head[1] / 23.6;
    let depth = cat.head[2] / 21.8;
    let anchor_at = |q: V| head.pos(v(q.x * width, q.y * height, q.z * depth));
    let head_local = |q| {
        let u = head.local(q);
        v(u.x / width, u.y / height, u.z / depth)
    };
    let profile = shape.profile;
    let black = cat.hair.0;
    let red = cat.accent.0;
    let cream = cat.inner.map_or(0xfff7e9, |a| a.0);
    let sw =
        (p.head_roll * 0.82 + p.head_yaw * 0.39 + (time * 2.3).sin() * 0.055).clamp(-0.34, 0.34);
    let compact = 1. - tuck * 0.58;
    let down = smooth((p.head.y - 18.) / 32.);
    crate::columbia::crown(b, head, cat);
    // An upper pair of swept wings and two tiers of shorter feathers.
    for (i, k) in [1., -1.].into_iter().enumerate() {
        let near = profile * smooth(k * head.x.z * 1.4);
        let flutter = 0.035 * (time * 3. + k * 0.34).sin() - p.ear_splay[i] * 0.78;
        let bend = p.ear_pitch[i].min(1.4);
        let feather = |x: f32, y: f32, z: f32| {
            let x = (x - 15.) * compact;
            let y = (y - 11.) * compact;
            let (sn, cs) = flutter.sin_cos();
            let (sp, cp) = bend.sin_cos();
            anchor_at(v(
                k * (15. + x * cs - y * sn),
                11. + (y * cs + x * sn) * cp - near * (5.6 + smooth((y - 4.) / 12.) * 1.7),
                z - y * sp - (0.64 + profile * 0.41) * x + near * 6.2,
            ))
        };
        let outer = (cat.ear[3] - 27.) * 0.75;
        let lift = cat.ear[4] - 29.3;
        if near > 0.01 {
            let behind = |z| feather(27., 29., z);
            lock(
                b,
                feather(15., 13., -7.),
                feather(24., 19., -8.),
                behind(-7.3),
                4. * near,
                5.1 * near,
                1.18 * near,
            );
            b.layer(0.41, 0.9, |_| cream);
            lock(
                b,
                feather(16., 14., -6.),
                feather(22., 20., -6.),
                behind(-5.4),
                4. * near,
                4.8 * near,
                0.73 * near,
            );
            b.layer(0.32, 0.8, |_| 0x342025);
        }
        for (a, h, m, n, x, y, r) in [
            (12., 13., 16.4, 26.8, 26.6, 31.6, 6.4),
            (12., 12., 19.5, 18.8, 25.2, 23.9, 4.94),
            (13., 11., 19., 16., 23.8, 19.3, 4.3),
            (15., 9., 26., 10.6, 34.3, 14.4, 4.65),
            (16., 8., 22., 8., 30.1, 9.1, 3.67),
        ] {
            lock(
                b,
                feather(a, h, -4.),
                feather(m, n, -4.5),
                feather(x + outer, y + lift, -3.6 + 2.0 * near),
                3.6 * compact,
                r * compact,
                1.08,
            );
        }
        b.layer(0.68, 0.83, |q| {
            let u = head_local(q);
            let d = u.x.abs() - 0.51 * u.y;
            let stripe = clamp(1. - (d - 11.9).abs() * 1.42) * smooth((u.y - 13.) * 0.35);
            tint_hair(q, mix(cream, 0xcbaea6, stripe * 0.30))
        });
        // Layered side wings, dark above and warm at the ends.
        let side = |x: f32, y: f32, z: f32| {
            let side = (x - 15.) * compact;
            let tip = smooth(side / 21.);
            anchor_at(v(
                k * (15. + side),
                y - 6.3 * near * tip,
                z - (0.46 + 0.19 * profile) * (x - 17.) + near * 6.9,
            ))
        };
        lock(
            b,
            side(18., 3., 1.),
            side(25., -4., 2.),
            side(37.3, -2.4, 1.),
            4.8,
            4.45,
            0.42,
        );
        lock(
            b,
            side(18., 1.8, 0.),
            side(24., -5.3, 2.),
            side(33.3, -6.1, 2.),
            4.4,
            3.25,
            0.38,
        );
        lock(
            b,
            side(18., 0., 4.),
            side(23., -10.5, 4.),
            side(30.8, -10., 3.),
            4.,
            3.85,
            0.36,
        );
        b.layer(0.6, 0.92, |q| {
            let u = head_local(q);
            let x = u.x.abs();
            let ink = mix(black, red, smooth((x - 24.5) * 0.24));
            let y = u.y + 6.3 * near * smooth((x - 15.) / 21.);
            tint_hair(
                q,
                mix(
                    ink,
                    0xc08883,
                    clamp((-y - 4.5 + 0.12 * (x - 27.)) * s + 0.5) * smooth((y + 8.) * 1.2),
                ),
            )
        });
    }
    // Shoulder mantle and long locks. The spine controls the silhouette in
    // profile. Tips lag behind the hips and spread onto the ground as she sits.
    // In a bow the shoulders are low but the hindquarters still
    // support the full length of the hair, clear of the rear legs.
    let bow = smooth((p.pelvis.y - p.chest.y - 10.) / 9.) * smooth((p.pelvis.y - 30.) / 5.);
    let stand = shape.standing.max(bow);
    let sit = (1. - stand) * down * (1. - shape.loaf);
    let rest = shape.loaf;
    // The ends are supported by the back and floor, not by the height
    // of the skull. Retain the full length as the chin drops in sleep.
    let mantle = (0.54 + 0.46 * down.max(rest).max(bow)) * (1. - tuck);
    if mantle > 0.001 {
        let anchor = anchor_at(v(0., 1., -8.));
        let follow = |target: V| anchor.lerp(target, mantle);
        let root = anchor_at(v(0., -0.5, -11.));
        let shoulder = follow(chest.pos(v(0., 11., -6.)));
        let back = follow(hip.pos(v(0., 12. + 3. * stand, -8.)));
        lock(
            b,
            root,
            shoulder,
            back,
            15. * compact,
            15.2 * mantle,
            6.5 * mantle,
        );
        // Give the long hair an underlayer following the back and rump.
        // The outer tips retain their independent springs.
        let weight = mantle * smooth((sit + rest).min(1.));
        if weight > 0.01 {
            let nape = head.pos(v(0., 0., -12.5));
            let drop = hip.pos(v(0., -2.2 + 3.7 * rest, -11. - 1.5 * rest));
            let curve = chest.pos(v(0., 3. + 10.5 * rest, -14.5));
            lock(
                b,
                nape,
                curve - chest.z * 4.,
                drop - hip.z * 1.5,
                12.4 * weight,
                14.2 * weight,
                11.15 * weight,
            );
            for k in [-1., 1.] {
                let shift = hip.x * k;
                lock(
                    b,
                    nape + shift * 6.,
                    curve + shift * 9.4,
                    drop + shift * (10.7 + 1.9 * rest),
                    11.8 * weight,
                    12.5 * weight,
                    10.45 * weight,
                );
            }
        }
        b.layer(1.2, 0.43, |q| {
            let u = hip.local(q);
            let border = 0.81 * (u.x * 0.34).cos();
            let glow = 0.16 * smooth((border + 0.22) * 0.84) * weight;
            tint_hair(
                q,
                mix(
                    mix(black, 0x473b53, glow),
                    red,
                    0.9 * weight * smooth((-u.y + 3.6 + 2.4 * border) / 16.),
                ),
            )
        });
        for k in [-1., 1.] {
            for layer in 0..2 {
                let d = layer as f32;
                let sway =
                    ((time * 2.8 + k * 0.6 - d * 0.92).sin() * 0.95 + 6. * sw) * (0.14 + stand);
                let move_tip = |t: f32| {
                    let mut m = flow.wave(t) * stand;
                    m.y += m.x * k * 0.36;
                    hip.dir(m) * (0.7 + 0.3 * d)
                };
                let from = anchor_at(v(k * (12. + 3. * d), 2., -9.));
                let bridge =
                    follow(chest.pos(v(k * (10. + 5. * d + 3. * sit), 12. - 6. * d, -10.)));
                let middle = follow(hip.pos(v(
                    k * (8. + 5.5 * d + 8. * sit) + sway * 0.40,
                    12. + 5. * stand - 6.0 * d,
                    -3. - 5. * sit,
                )));
                let curl = follow(hip.pos(v(
                    k * (7. + 5. * d + 11. * sit) + sway,
                    8. - 3. * d,
                    -23. + 17. * sit,
                )));
                let fall = follow(hip.pos(v(
                    k * (8.5 + 5. * d + 11. * sit) + sway,
                    -7. - 3. * d,
                    -17. + 13. * sit,
                )));
                let bend = follow(hip.pos(v(
                    k * (11. + 4.5 * d + 17. * sit) + sway,
                    -13.7,
                    -13. + 14. * sit,
                )));
                let tip = follow(hip.pos(v(
                    k * (13. + 3. * d + 14. * sit) + sway,
                    -9. - 2. * d - 2. * sit,
                    -8. + 12. * sit,
                )));
                // Fan both side locks across the rump. Each tip turns out
                // on the floor instead of diving through it as the cat lies.
                let bridge = bridge.lerp(chest.pos(v(k * (12. + 5. * d), 14. - 6. * d, -9.)), rest);
                let middle = middle.lerp(hip.pos(v(k * (11. + 6. * d), 14. - 5. * d, 2.)), rest);
                let curl = curl.lerp(hip.pos(v(k * (16. + 5.5 * d), 11. - 5. * d, -18.)), rest);
                let fall = fall.lerp(hip.pos(v(k * (19. + 6. * d), -4., -16. + 3. * d)), rest);
                let bend = bend.lerp(hip.pos(v(k * (26. + 7. * d), -14., -8. + 4. * d)), rest);
                let tip = tip.lerp(
                    hip.pos(v(k * (28. + 7. * d), -13. - 1. * d, 4. + 11. * d)),
                    rest,
                );
                let r = (9.3 - d * 2.3) * mantle;
                let middle =
                    middle + move_tip(0.32) * 0.55 + hip.dir(v(k * 3.1 * d, 1.2 * d, 1.5)) * stand;
                let outer = profile * stand;
                let fall =
                    fall + move_tip(0.86) + hip.dir(v(k * 3.65 * d, 3. - 2. * d, 1.)) * outer;
                let bend = bend + hip.dir(v(k * 4.2 * d, -1., -1.)) * outer;
                let tip = tip + hip.dir(v(k * 4.65 * d, -3.4, 3.1 * d)) * outer;
                lock(
                    b,
                    from,
                    bridge + move_tip(0.) * 0.35,
                    middle,
                    8. * compact,
                    r * 1.23,
                    r,
                );
                lock(b, middle, curl + move_tip(0.58), fall, r, r * 1.2, r * 0.77);
                lock(
                    b,
                    fall,
                    bend + move_tip(1.),
                    tip + move_tip(1.) * 1.18,
                    r * 0.77,
                    r * 0.69,
                    0.52,
                );
                b.layer(1., 0.65, |q| {
                    let u = hip.local(q);
                    let edge = 0.92 * (0.32 * u.x + 0.21 * u.z + d).sin() - u.y + 3.5;
                    let layer = if d == 0. {
                        black
                    } else {
                        mix(black, 0x41374c, 0.20)
                    };
                    tint_hair(q, mix(layer, red, 0.90 * smooth(edge * 0.11)))
                });
            }
            // A shorter pointed lock passes above the shoulder; the tip
            // trails the longer curtain by a different fraction of a step.
            let visible = stand * profile;
            if visible > 0.01 {
                let root = anchor_at(v(k * 17., -2., -9.));
                let bend = chest.pos(v(k * 22., 3.5, -2.)) + hip.dir(flow.wave(0.14)) * 0.4;
                let end = hip.pos(v(k * 19.5, 6.2, 0.8)) + hip.dir(flow.wave(0.72)) * 0.73;
                lock(
                    b,
                    root,
                    bend,
                    end,
                    4.4 * visible,
                    3.5 * visible,
                    0.42 * visible,
                );
                b.layer(0.5, 0.96, |q| {
                    let t = (q - root).dot(end - root) / (end - root).length_squared().max(0.01);
                    mix(0x181420, red, 0.86 * smooth((t - 0.75) * 8.))
                });
            }
            // Twin finished plaits over the top of the coat.
            let start = anchor_at(v(k * 9., 3., -15.));
            let braid = follow(chest.pos(v(k * (8. + 4. * stand), 26., -4.)));
            let tip = follow(hip.pos(v(k * (8. + 4.8 * stand), 22.8 - 7. * sit, -6.)));
            let path = |t: f32| {
                start.lerp(braid, t).lerp(braid.lerp(tip, t), t)
                    + hip.dir(flow.wave(t)) * (stand * t * 0.68)
            };
            for j in 0..6 {
                let f = j as f32 / 6.;
                let sign = if j % 2 == 0 { 1. } else { -1. };
                let a = path(f);
                let m = path(f + 1. / 12.) + hip.x * (sign * 2. * mantle);
                let c = path(f + 1. / 6.);
                lock(b, a, m, c, 2.8 * mantle, 4.75 * mantle, 2.61 * mantle);
                b.layer(0.3, 0.8, |q| {
                    let along = (q - a).dot(c - a) / (c - a).length_squared().max(0.001);
                    let t = f + along / 6.;
                    let x = (q - a.lerp(c, along)).dot(hip.x);
                    let above = hip.local(q).y - hip.local(a.lerp(c, along)).y;
                    let across = x * (1. - 0.4 * profile) - k * above * profile * 0.73;
                    let stripe = clamp(
                        0.5 + (0.58 - ((t - 0.81).abs() * 40. - across.abs() * 0.79).abs()) * s,
                    );
                    mix(
                        mix(black, red, 0.89 * smooth((t - 0.35) * 4.6)),
                        cream,
                        stripe,
                    )
                });
            }
            let tip_end = follow(hip.pos(v(k * (9. + 4. * stand), 15., -18. + 9. * sit)))
                + hip.dir(flow.wave(1.)) * stand;
            let tip = path(1.);
            lock(
                b,
                tip,
                follow(hip.pos(v(8. * k, 25., -13. + 6. * sit))),
                tip_end,
                1.6 * mantle,
                4.8 * mantle,
                0.5,
            );
            b.layer(0.42, 0.92, |_| mix(black, red, 0.85));
        }
    }
    // Braids and their crossing ivory ribbon, each with a free tassel.
    for k in [1., -1.] {
        let far = profile * smooth(-head.x.z * k * 1.4);
        let near = profile * smooth(head.x.z * k * 1.4);
        let fade = compact * (0.44 + 0.56 * down) * (1. - 0.17 * shape.loaf - 0.32 * far);
        let swing = flow.braid(k) * stand;
        let braid = |x: f32, y: f32, z: f32| {
            let drop = smooth((-y - 1.) / 18.);
            let depth = z - far * (3. + 6. * drop) + near * (2.35 - 3.0 * drop);
            anchor_at(
                v(k * (x + near * 1.9) + sw * y * 0.43, y * fade, depth)
                    + swing * (-y / 29.).clamp(0., 1.25).powi(2),
            )
        };
        // Raised side locks curl inward over each cheek. Keep their
        // roots on the crown and the tips clear of the eye corners.
        let cheek = |x: f32, y: f32, z: f32| anchor_at(v(k * x, y * fade, z - far * 2.7));
        lock(
            b,
            cheek(17., 6., 10.),
            cheek(23.8, -8.4, 12.25),
            cheek(13.3, -14.86, 18.25),
            4.5,
            4.43,
            0.31,
        );
        b.layer_with_distance(0.33, 0.42, |q, edge| {
            let u = head_local(q);
            let base = mix(black, red, 0.85 * smooth((-u.y - 6.) / 7.));
            let rim = clamp(0.5 + (edge + 0.33) * s) * smooth((4. - u.y) / 10.);
            mix(base, 0x150d1e, 0.73 * rim)
        });
        let root = braid(18.5, 1.8, 7.6);
        let mid = braid(22.4, -11., 11.8);
        let low = braid(17., -22.9, 12.8);
        lock(
            b,
            root,
            mid,
            low,
            4.93,
            6.65 + 1.6 * near,
            4.23 + 1.05 * near,
        );
        b.layer(0.3, 0.74, |q| {
            let mut u = head_local(q);
            u -= swing * (-u.y / (29. * fade)).clamp(0., 1.25).powi(2);
            let y = u.y / fade.max(0.12);
            let x = (u.x - sw * y * 0.43) * k - 18.6;
            let across = x * (1. - near * 0.54) - (u.z - 14.4) * near * 0.87;
            let stripes = ((y + 19.2).abs() - across.abs() * 0.65).abs();
            let c = mix(black, red, 0.92 * smooth((-y - 9.) / 4.5));
            mix(
                c,
                0xffeee4,
                clamp(0.5 + (0.79 - stripes) * s) * smooth((-y - 11.) / 3.4),
            )
        });
        let bead = braid(16.7, -26.9, 14.2 - near * 1.6);
        let end = braid(16.1, -31.2, 14.5 - near * 2.2);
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
        b.layer(0.42, 0.92, |_| red);
        b.ellipsoid(
            Frame {
                o: bead + head.z * 1.54,
                ..head
            },
            v(1.46, 1.51, 0.97),
        );
        b.layer(0.18, 0.96, |q| {
            let a = head_local(q) - head_local(bead);
            if a.x.abs() + 0.8 * a.y.abs() < 0.86 {
                0x69392b
            } else {
                0xc5a69b
            }
        });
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
