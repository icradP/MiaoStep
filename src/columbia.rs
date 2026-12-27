// SPDX-License-Identifier: AGPL-3.0-only
//! Columbia's relaxed, feet-forward sit. The hind feet and front paws take
//! turns carrying the load. Coordinates are in the same rig as walking.
use crate::{
    Cat,
    pose::{self, Pose, Vec3 as V, vec3 as v},
    raster::{clamp, mix, smooth},
};

mod flow;
pub(crate) use flow::Flow;

pub(crate) const SIT_LEAD: f32 = 0.36;

fn ease(time: f32, start: f32, end: f32) -> f32 {
    smooth((time - start) / (end - start))
}

pub fn sit(age: f32, time: f32) -> Pose {
    let lower = ease(age, 0., 0.49);
    let settle = ease(age, 0.42, 1.30);
    let breath = (time * 1.8).sin() * settle;
    let dip = ease(age, 0., 0.28) * (1. - ease(age, 0.28, 0.69));
    let mut p = pose::stand();
    p.pelvis = p.pelvis.lerp(v(0., 16., -5.), lower);
    p.chest = p.chest.lerp(v(0., 32.5, 4.), lower);
    p.chest.y += 1.4 * settle + 0.43 * breath;
    p.head = p.head.lerp(v(0., 63., 9.), lower);
    p.head.y -= 3.6 * dip;
    p.head.y += 3.2 * settle + 0.65 * breath;
    p.head_pitch = 0.12 * dip - 0.035 * settle;
    p.head_roll = 0.05 * (age * 6.).sin() * lower * (1. - settle);
    p.eye_open = 1. - ease(age, 0.16, 0.36);
    for (i, side) in [1., -1.].into_iter().enumerate() {
        let out = ease(age, 0.13 + 0.32 * i as f32, 0.52 + 0.32 * i as f32);
        let swing = 4. * out * (1. - out);
        let back = &mut p.paws[i + 2];
        *back = back.lerp(v(side * 15.3, 0.8, 15.6), out);
        back.x += side * 5.1 * swing;
        back.y += 3.4 * swing;
        p.paw_curl[i + 2] = -0.52 * out;

        // From the viewer's left, lift one paw off the ground and fold
        // it over the belly while the other foreleg is still planted.
        let lift = ease(
            age,
            0.51 + 0.38 * (1 - i) as f32,
            0.84 + 0.38 * (1 - i) as f32,
        );
        let arc = 4. * lift * (1. - lift);
        let front = &mut p.paws[i];
        *front = front.lerp(v(side * 6.55, 18.2 + 0.35 * breath, 22.7), lift);
        front.y += 1.8 * arc;
        front.z += 3. * arc;
        p.paw_curl[i] = 0.85 * lift;
    }
    p.tail_wave *= 1. - lower;
    p.tail_lift *= 1. - lower;
    p.tail_curl_up *= 1. - lower;
    p
}

/// Pose weights for the cheek, shoulders, paws and hair. The head volume
/// is independent of these weights.
#[derive(Clone, Copy, Default)]
pub(crate) struct Shape {
    pub profile: f32,
    pub loaf: f32,
    pub asleep: f32,
    pub standing: f32,
}

impl Shape {
    pub fn new(p: &Pose, yaw: f32, tuck: f32) -> Self {
        let free = (1. - tuck) * ease(p.root_roll.abs(), 1.1, 0.3);
        let low = ease(p.chest.y, 23., 17.) * ease(p.pelvis.y, 23., 17.) * free;
        let asleep = low * ease(p.head.y, 26., 18.);
        let standing = ease(p.pelvis.y, 16., 25.) * ease(p.chest.y, 17., 26.) * free;
        let profile = ease(yaw.sin().abs(), 0.40, 1.) * ease(yaw.cos(), -0.94, -0.10) * free;
        Self {
            profile,
            loaf: low,
            asleep,
            standing,
        }
    }

    pub fn bearing_offset(self, yaw: f32) -> f32 {
        -0.23 * yaw.sin() * self.profile * self.standing
    }

    pub fn adapt(self, p: &mut Pose, yaw: f32) {
        let side = self.profile * self.standing;
        // Let the cheek settle in front of the shoulders. The crown rides
        // higher than the chest but does not bounce with every paw strike.
        p.head.y -= 1.8 * side;
        p.head.z -= 2.8 * side;
        p.pelvis.z += 1.9 * side;
        p.chest.y -= 1.4 * side;
        // Keep a little of the near eye in view, even on a horizontal walk.
        let turn = yaw.sin() * self.profile;
        p.root_yaw += self.bearing_offset(yaw);
        p.head_yaw = p.head_yaw * (1. - 0.64 * self.profile) - turn * (0.49 - 0.23 * self.standing);
        let rest = self.loaf;
        if rest > 0. {
            // Lower the belly without folding the long back under the
            // chin. Sleep relaxes the neck, leaving the same footprint.
            p.chest.y += 5.2 * rest;
            p.pelvis.y += 5.1 * rest;
            p.pelvis.z -= 6.5 * rest;
            p.pelvis.x *= 1. - 0.72 * rest;
            p.chest.z += 3.8 * rest;
            p.head.y += 16.8 * rest - 0.75 * self.asleep;
            p.head.z += 2.1 * rest;
            p.head.x *= 1. - 0.55 * rest;
            p.head_yaw *= 1. - 0.46 * self.asleep;
            p.head_pitch -= 0.28 * rest;
            p.head_yaw -= yaw.sin() * 0.09 * (rest - self.asleep);
            p.head_roll *= 1. - 0.45 * rest;
            p.tail_side += (1.22 - p.tail_side) * rest;
            p.tail_curl_side += (1.17 - p.tail_curl_side) * rest;
            for (i, sign) in [1., -1.].into_iter().enumerate() {
                let tip = v(sign * 7.2, 2.35, 29.6);
                p.paws[i] = p.paws[i].lerp(tip, rest);
                p.paw_curl[i] += (0.26 - p.paw_curl[i]) * rest;
                p.paws[i + 2] = p.paws[i + 2].lerp(v(sign * 11.3, 1., -15.5), rest);
            }
        }
    }

    // A single, fixed head volume for every angle. Its depth is close to
    // its width so an orthographic turn doesn't inflate the face.
    pub fn skull(b: &mut crate::raster::Raster, head: crate::raster::Frame, r: V) {
        b.ellipsoid(head, r);
        for (drop, reach, width, height, depth) in [
            (0.21, 0.019, 0.99, 0.79, 0.976),
            (0.38, 0.054, 0.93, 0.62, 0.916),
            (0.52, 0.078, 0.82, 0.47, 0.841),
        ] {
            let origin = head.pos(v(0., -r.y * drop, r.z * reach));
            b.ellipsoid(
                crate::raster::Frame { o: origin, ..head },
                v(r.x * width, r.y * height, r.z * depth),
            );
        }
    }
}

fn line(d: f32, width: f32, scale: f32) -> f32 {
    clamp(0.5 + (width - d.abs()) * scale)
}
fn disc(x: f32, y: f32, rx: f32, ry: f32, s: f32) -> f32 {
    clamp(0.5 + (1. - (x / rx).hypot(y / ry)) * rx.min(ry) * s)
}

// Keep the parting and highlight on the outer surface of the hair.
// These coordinates use the same local axes as the original hairline.
fn hair_color(cat: &Cat, q: V, s: f32) -> u32 {
    let side = q.x.signum();
    let x = q.x.abs();
    let y = q.y;
    let z = q.z;
    let black = cat.hair.0;
    let wine = cat.accent.0;
    // Keep a graphic wine-red panel at the tips. Only soften the border
    // of each colour field, without modelling light across the whole head.
    let ends = if x < 7.1 {
        smooth((1.25 - y) / 4.2)
    } else {
        0.80 * smooth((-y - 6.8) / 4.)
    };
    let mut hair = mix(black, wine, 0.89 * ends * smooth((z - 5.) / 5.));
    if z > 1. {
        let root = (x - 1.4).max(0.);
        let arch = 17.2 - 0.063 * (root - 2.2).powi(2);
        let split = line(
            y - arch,
            0.18 + 0.81 * ease(x, 1., 4.) * ease(x, 12., 4.),
            s,
        ) * ease(x, 0.9, 2.)
            * ease(x, 18., 9.);
        let seam = line(x - 4.7 - 0.06 * y, 0.17, s) * ease(y, 4., -5.);
        let part = line(x - 9.7 + 0.39 * y - 0.006 * y * y, 0.19, s)
            * ease(y, -15., -5.)
            * ease(y, 17., 12.);
        hair = mix(hair, 0x0b0915, split.max(seam).max(part));
        let star = ((x - 15.4).abs() / 3.1).sqrt() + ((y - 7.1).abs() / 4.3).sqrt();
        hair = mix(
            hair,
            0x4b4b66,
            clamp((1.26 - star) * s) * if side > 0. { 0.52 } else { 0.085 },
        );
    }
    hair
}

// One contour defines both the inner hairline and the outer shell.
fn coverage(q: V, near: f32) -> f32 {
    let x = q.x.abs();
    let y = q.y;
    let z = q.z;
    // A squared-off central fringe with two loose strands; long outer
    // pieces part above the brows and curl under the cheek.
    let tip = -6.95 + 0.018 * x * x + 0.033 * q.x;
    let center = (6.25 + 0.11 * y - x).min(y - tip);
    let strand = (0.65 - (x - 6.45 - 0.10 * y).abs()).min(y + 7.35);
    let temple = 7.8 + 0.55 * (4. - y).max(0.) + 0.019 * (4. - y).max(0.).powi(2);
    let curl =
        (x - 15.6 - 0.10 * y - 0.034 * (y + 9.).powi(2)).min(y + 14.3 - 0.135 * (x - 13.).powi(2));
    // The underside of the skull is continuous with the cream throat.
    // The hairline retreats toward the nape below the ears.
    let nape = y + 13.4 + 0.003 * x * x - 0.28 * z;
    let hairline = (4.6 + 8.7 * near - z).min(nape);
    center
        .max(strand)
        .max(x - temple)
        .max(curl)
        .max(y - 2.)
        .max(hairline)
}

// The entire outer surface is a single quadric, including the fringe.
// Only the lower edge is cut away. The outline has no strand junctions.
pub fn crown(b: &mut crate::raster::Raster, head: crate::raster::Frame, cat: &Cat) {
    let [w, h, d] = cat.head;
    let s = b.scale;
    let section = |q| {
        let u = head.local(q);
        v(u.x * 25.4 / w, u.y * 23.6 / h, u.z * 21.8 / d)
    };
    let cap = crate::raster::Frame {
        o: head.pos(v(0., 0.66, -0.1)),
        ..head
    };
    b.trimmed_ellipsoid(cap, v(1.076 * w, 1.093 * h, 1.117 * d), |q| {
        let u = section(q);
        let near = smooth((head.x.z * u.x.signum() - 0.3) / 0.58);
        -coverage(u, near)
    });
    b.layer_with_distance(0.55, 0.40, |q, edge| {
        let u = section(q);
        let c = hair_color(cat, u, s);
        let crown = smooth((u.y - 4.) / 22.);
        let light = mix(c, 0x50455c, 0.24 * crown);
        let rim = clamp(0.5 + (edge + 0.40) * s) * smooth((12. - u.y) / 11.);
        mix(light, 0x1c1422, 0.84 * rim)
    });
}

pub fn face(cat: &Cat, q: V, pose: &Pose, base: u32, s: f32, meow: f32, view: f32) -> u32 {
    let open = clamp(pose.eye_open + pose.eye_delta[usize::from(q.x < 0.)]);
    let near = smooth((view * q.x.signum() - 0.3) / 0.58);
    let side = q.x.signum();
    let x = q.x.abs() * 25.4 / cat.head[0];
    let y = q.y * 23.6 / cat.head[1];
    let z = q.z * 21.8 / cat.head[2];
    let outline = 0x2c1625;

    let nape = y + 13.4 + 0.003 * x * x - 0.28 * z;
    let fringe = coverage(v(side * x, y, z), near);
    let hair = mix(
        cat.hair.0,
        cat.accent.0,
        0.62 * smooth((-y + 1.) / 7.) * smooth((z - 5.) / 5.),
    );
    if fringe > 1.5 {
        return hair;
    }
    // The chin and chest share one continuous fur fill.
    if y < -12. && z < 12. && nape < -0.8 {
        return base;
    }
    let blush = 1. - ((x - 13.) / 5.6).powi(2) - ((y + 13.) / 3.1).powi(2);
    let skin = mix(base, 0xf69d9d, 0.22 * smooth(blush));
    let mut skin = mix(skin, 0xc76e60, 0.10 * clamp(1. + fringe));
    let [dx, dy, r, _] = cat.eyes;
    let u = (x - dx) * (1. + 0.1 * near);
    let h = y - dy + 0.45 * near;
    let brow = line(h - 7.9 + 0.036 * (u + 0.8).powi(2), 0.28, s) * ease(u.abs(), 4.3, 2.9);
    skin = mix(skin, 0x542f39, brow);
    let ink = 0x321626;
    if pose.eye_happy > 0.44 || open < 0.10 {
        let arc = (0.057 * u * u - 0.65) * if pose.eye_happy > 0.44 { -1. } else { 1. };
        let lid = line(h + 1.52 - arc, 0.34 + 0.14 * ease(u, -2., 3.), s)
            * clamp(0.5 + (r - u.abs()) * s);
        let lash =
            line(h + 1.76 + 0.52 * (u - 3.4), 0.33, s) * ease(u, 2.4, 3.4) * ease(u, 4.6, 3.6);
        skin = mix(skin, ink, lid.max(lash));
    } else {
        // Raise the lid just enough to keep the catchlight visible on
        // a strong upward glance. Blinking still closes the eye fully.
        let up = smooth((pose.look.y - 0.95) / 1.65);
        let lid = -1.45 + open * (3.78 + up * 0.93) + 0.075 * u - 0.007 * u * u;
        let lower = -1.65 - open * 2.25 + 0.12 * u * u;
        let mask = clamp(0.5 + (lid - h).min(h - lower).min(4.9 - u.abs()) * s);
        let px = u - 0.75 * pose.look.x * side + 0.32;
        let py = h - 0.43 * pose.look.y - 0.23;
        let mut eye = mix(0x28213e, cat.eye.0, smooth((2.56 - py) / 5.6));
        eye = mix(eye, 0xcfc4ff, 0.45 * disc(px, py + 2.49, 2.55, 1.15, s));
        eye = mix(
            eye,
            0xfefcff,
            disc(px + 0.95 * side, py - 1.0 + 0.44 * up, 0.81, 0.93, s),
        );
        let white = mix(0xc2a5af, 0xfff6ee, smooth((lid - h) * 0.5));
        skin = mix(skin, mix(white, eye, disc(px, py, r, r * 1.14, s)), mask);
        let lid_ink = line(h - lid, 0.70 + 0.21 * ease(u, -4., 4.), s) * ease(u.abs(), 6., 4.3);
        let flick = line(h - lid - 0.34 * (u - 4.), 0.54, s) * ease(u, 3.6, 4.8) * ease(u, 6.6, 5.);
        skin = mix(skin, ink, lid_ink.max(flick));
    }
    let mouth = y + 16.1;
    let pout = line(mouth - 0.30 * (x - 1.14).powi(2), 0.24, s) * ease(x, 2.72, 2.05);
    skin = mix(skin, 0x4e3135, pout);
    if meow > 0.02 {
        let d = disc(x, mouth + 0.22, 2.65, 1.96 * meow, s) * clamp(0.55 + (0.62 - mouth) * s);
        skin = mix(skin, mix(0x5d2337, 0xe68888, smooth(-mouth * 1.1)), d);
    }
    mix(
        mix(skin, outline, clamp(0.5 + (fringe + 0.1) * s)),
        hair,
        clamp(0.5 + fringe * s),
    )
}

// A short crease makes the dangling paw legible against the belly.
pub fn hanging_paw(fur: u32, edge: f32, offset: V, seated: f32, gather: f32, s: f32) -> u32 {
    let crease = clamp(0.5 + (0.61 + edge) * s) * ease(offset.y, 24. - 11. * gather, 5.5);
    let toes = line(offset.x.abs() - 1.48 + 0.05 * offset.y, 0.23, s)
        * ease(offset.y, -0.75, -2.75)
        * ease(offset.z, 0., 1.6);
    mix(fur, 0x714843, (crease * 0.78 * seated).max(toes * gather))
}

// Two short toe creases follow the rolled-under paw, including in
// three-quarter view. Fade out before reaching the wrist.
pub fn folded_paw(fur: u32, pos: V, side: f32, amount: f32, scale: f32) -> u32 {
    let x = pos.x * side;
    let tip = smooth((pos.z - 4.) / 2.4);
    let crease =
        line((x + 1.45).abs() - 1.6 - 0.12 * pos.y, 0.16, scale) * ease(pos.y, 0.45, -3.4) * tip;
    let curved = ((x + 1.7) / 5.45).powi(2) + ((pos.y + 0.65) / 5.05).powi(2);
    let seam = line(curved - 1., 0.095, scale * 2.)
        * ease(pos.z, 1.5, 4.)
        * ease(x + pos.y * 0.65, 4.0, 0.);
    mix(fur, 0x825347, amount * crease.max(seam * 0.57))
}

pub fn toes(local: V, base: u32, size: f32, pads: f32, scale: f32) -> u32 {
    let v = local / size;
    let color = 0xce7b78;
    let s = scale * size;
    let x = v.x;
    let y = v.y + 0.52;
    let d = x.hypot(y);
    let zone = smooth((v.z - 3.) / 1.7);
    // The soles face forward only at the end of each outward swing.
    let pads = ease(pads, 0.48, 0.94);
    let ring = line(d - 4.28, 0.23, s) * zone;
    let mut out = mix(base, 0x945f54, ring * pads * 0.73);
    let mut beans = disc(x, y + 1.34, 2.13, 1.8, s);
    for i in [-1f32, 0., 1.] {
        beans = beans.max(disc(x - i * 2.38, y - 2.14 + 0.90 * i * i, 0.94, 1.1, s));
    }
    out = mix(out, color, beans * pads * zone * 0.90);
    let middle = smooth((v.z - 8.65) / 0.7) * smooth((1. - v.y) * 0.9);
    let split = line(x.abs() - 1.51 - y * 0.10, 0.17, s) * ease(y, -1.4, -3.7).max(middle) * zone;
    mix(out, 0x84564d, split * (1. - pads) * 0.85)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scene;

    fn scene() -> Scene {
        let mut s = Scene::new();
        s.cats = vec![
            crate::cat::parse(include_str!("../cats/02-Columbia.json")).unwrap(),
            Cat::default(),
        ];
        s.select(0);
        s.motion.settings.sit_after = 3.2;
        s
    }

    #[test]
    fn raised_chin_exposes_cream_fur_but_keeps_the_nape_dark() {
        let cat = crate::cat::parse(include_str!("../cats/02-Columbia.json")).unwrap();
        let p = pose::stand();
        for side in [-1., 1.] {
            let paint = |q| face(&cat, q, &p, cat.fur.0, 2., 0., side * 0.89);
            // Front of the throat, then the same patch below either ear.
            for q in [v(0., -23.6, 0.), v(side * 15., -18.3, 5.6)] {
                let [_, r, g, b] = paint(q).to_be_bytes();
                assert!(r > 235 && g > 218 && b > 205, "throat {q:?}");
            }
            for i in 0..=20 {
                let z = i as f32 * 0.45;
                let y = -cat.head[1] * (1. - (z / cat.head[2]).powi(2)).sqrt();
                assert_eq!(paint(v(0., y, z)), cat.fur.0, "chin seam at {z}");
            }
            assert_eq!(paint(v(side * 14., -7., -17.)), cat.hair.0);
        }
    }

    #[test]
    fn feet_slide_out_before_each_supporting_paw_is_lifted() {
        let first = sit(0.46, 0.);
        assert_eq!(first.eye_open, 0.);
        assert!(first.paws[2].z > 12. && first.paws[3].z < -14.);
        assert!(first.paws[0].y == 0. && first.paws[1].y == 0.);
        let next = sit(0.86, 0.);
        assert!(next.paws[1].y > 16. && next.paws[0].y == 0.);
        let done = sit(1.35, 0.);
        for i in 0..2 {
            assert!(done.paws[i].x.abs() < 7. && done.paws[i].y > 16.);
            assert!(done.paws[i + 2].x.abs() > 14. && done.paw_curl[i + 2] < -0.48);
        }
    }

    #[test]
    fn seated_cat_keeps_knees_tucked_and_paw_pads_visible() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
        let mut scene = scene();
        scene.render.signature = 1.;
        let pose = sit(1.35, 1.);
        // Two pixels per rig unit. In front view the tucked knees stay
        // inside the head's width, with hair and tail outside that span.
        let width = scene.cats[0].head[0];
        for yaw in [0., -FRAC_PI_4, FRAC_PI_4, -FRAC_PI_2, FRAC_PI_2] {
            let image = scene
                .render
                .draw(&scene.cats[0], &pose, yaw, 0., 1., 380, true, false);
            let mut bell = 0;
            let mut knees = [0; 2];
            let mut beans = 0;
            for (i, px) in image.into_iter().enumerate() {
                let x = (i % 380) as f32 / 2. - 95.;
                let y = 126. - (i / 380) as f32 / 2.;
                let [a, r, g, b] = px.to_be_bytes();
                if a < 240 {
                    continue;
                }
                if (11.0..37.).contains(&y) && r > 238 && g > 170 && b < 136 {
                    bell += 1;
                }
                if (width..width + 2.).contains(&x.abs())
                    && (7.0..14.).contains(&y)
                    && r > 245
                    && g > 230
                    && b > 218
                    && b < 239
                {
                    knees[usize::from(x > 0.)] += 1;
                }
                if y < 11. && r > 190 && r < 225 && g > 110 && g < 157 && b < 156 {
                    beans += 1;
                }
            }
            assert_eq!(bell, 0, "unexpected bell at {yaw}");
            if yaw == 0. {
                assert!(knees.iter().all(|&n| n < 12), "knees protrude: {knees:?}");
            }
            if yaw.abs() <= FRAC_PI_4 {
                assert!(beans > 48, "pads hidden at {yaw}: {beans}");
            }
        }
    }

    #[test]
    fn seated_cat_keeps_the_incoming_bearing_and_releases_on_input() {
        for hz in [30, 60, 120] {
            for (x, y) in [
                (-150., 0.),
                (150., 0.),
                (0., 150.),
                (120., 70.),
                (-120., 70.),
            ] {
                let mut s = scene();
                assert!(!s.motion.settings.signature);
                let dt = 1. / hz as f32;
                let mut before = 0.;
                for i in 0..hz * 6 {
                    let (dx, dy) = if i < hz { (x * dt, y * dt) } else { (0., 0.) };
                    let (p, yaw, _) = s.simulate(dt, dx, dy, 0, 0);
                    if i == hz * 3 {
                        before = yaw;
                    }
                    if i >= hz * 11 / 2 {
                        assert!(
                            s.signature > 0.99 && (yaw - before).abs() < 0.03,
                            "{x} {y}: {before} -> {yaw}"
                        );
                        if x == 0. {
                            assert!(yaw.abs() < 0.01);
                        } else if y == 0. {
                            assert!(yaw * x.signum() > 1.0, "{x} {y}: {yaw}");
                        } else {
                            assert!((0.12..0.85).contains(&(yaw * x.signum())));
                        }
                        assert!(p.eye_open < 0.01 && p.paws[0].y > 15.);
                    }
                }
                for _ in 0..hz / 4 {
                    s.simulate(dt, 240. * dt, 0., 1, 0);
                }
                assert!(s.signature < 0.01 && s.motion.is_dragging());
            }
        }
    }

    #[test]
    fn crown_stays_round_and_clear_of_the_skull_while_turning() {
        use crate::raster::{Frame, Raster};
        let cat = scene().cats.remove(0);
        let mut b = Raster::new(256, 80., 40.);
        for i in 0..36 {
            let (sn, cs) = (std::f32::consts::TAU * i as f32 / 36.).sin_cos();
            let head = Frame::new(V::ZERO, |p| {
                v(cs * p.x + sn * p.z, p.y, cs * p.z - sn * p.x)
            });
            b.clear();
            crown(&mut b, head, &cat);
            let pixels = b.finish(256, cat.edge.0, [0.; 3], None, V::ZERO);
            let top = |x: usize| (0..128).find(|y| pixels[y * 256 + x] >> 24 > 127).unwrap();
            // At this scale, two units of extra hair height are six pixels.
            let scalp = 128. - (cat.head[1] + 2.95) * b.scale;
            assert!(scalp - top(128) as f32 >= 6., "flat crown at {i}");
            for x in 60..196 {
                let a = top(x - 3) as isize;
                let c = top(x + 3) as isize;
                let m = top(x) as isize;
                assert!((a + c - 2 * m).abs() <= 2, "uneven crown at {i}, x={x}");
            }
        }
    }

    #[test]
    fn head_keeps_its_size_through_a_full_turn() {
        use crate::raster::{Frame, Raster};
        let cat = scene().cats.remove(0);
        let [x, y, z] = cat.head;
        let mut bounds = (usize::MAX, 0, usize::MAX, 0);
        let mut b = Raster::new(256, 80., 40.);
        for i in 0..72 {
            let yaw = std::f32::consts::TAU * i as f32 / 72.;
            let (s, c) = yaw.sin_cos();
            let head = Frame::new(V::ZERO, |q| v(c * q.x + s * q.z, q.y, c * q.z - s * q.x));
            b.clear();
            Shape::skull(&mut b, head, v(x, y, z));
            b.layer(1., 0., |_| 0xffffff);
            let pixels = b.finish(256, 0xffffff, [0., 0., 0.], None, V::ZERO);
            let (mut l, mut r, mut t, mut b) = (256, 0, 256, 0);
            for (j, &px) in pixels.iter().enumerate() {
                if px >> 24 > 128 {
                    l = l.min(j % 256);
                    r = r.max(j % 256);
                    t = t.min(j / 256);
                    b = b.max(j / 256);
                }
            }
            bounds = (
                bounds.0.min(r - l),
                bounds.1.max(r - l),
                bounds.2.min(b - t),
                bounds.3.max(b - t),
            );
        }
        assert!(
            bounds.1 - bounds.0 <= 4 && bounds.3 - bounds.2 <= 1,
            "{bounds:?}"
        );
    }

    #[test]
    fn changing_skin_or_disabling_sit_does_not_transfer_a_pose() {
        let mut s = scene();
        for _ in 0..300 {
            s.simulate(1. / 60., 0., 0., 0, 0);
        }
        assert!(s.signature > 0.99);
        s.select(1);
        assert_eq!(s.signature, 0.);
        s.select(0);
        s.motion.settings.sit = false;
        for _ in 0..30 {
            s.simulate(1. / 60., 0., 0., 0, 0);
        }
        assert_eq!(s.render.signature, 0.);
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;
    use crate::Renderer;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn both_profiles_show_the_violet_eye_without_changing_the_front() {
        let cat = crate::cat::parse(include_str!("../cats/02-Columbia.json")).unwrap();
        let pose = pose::walk(0.18, 0.94);
        let mut front = pose;
        Shape::new(&pose, 0., 0.).adapt(&mut front, 0.);
        assert_eq!(pose, front);
        let mut renderer = Renderer::new();
        for yaw in [-FRAC_PI_2, FRAC_PI_2, -1.2, 1.2] {
            let image = renderer.draw(&cat, &pose, yaw, 0., 1., 384, true, false);
            let eye = image
                .iter()
                .filter(|&&p| {
                    let [a, r, g, b] = p.to_be_bytes();
                    a > 230 && b > 165 && b.saturating_sub(r) > 42 && b.saturating_sub(g) > 32
                })
                .count();
            assert!(eye > 46, "yaw={yaw} eye={eye}");
        }
    }

    #[test]
    fn resting_locks_drape_over_the_rump_even_when_asleep() {
        let cat = crate::cat::parse(include_str!("../cats/02-Columbia.json")).unwrap();
        for pose in [pose::loaf(1.), pose::sleep(1.)] {
            let mut rig = pose;
            Shape::new(&pose, 1.57, 0.).adapt(&mut rig, 1.57);
            assert!(rig.head.z - rig.pelvis.z > 42.);
            let mut renderer = crate::model::Renderer::new();
            let n = 190;
            let frame = renderer.draw(
                &cat,
                &pose,
                std::f32::consts::FRAC_PI_2,
                0.,
                1.,
                n,
                true,
                false,
            );
            let mut back = 0;
            let mut red = 0;
            for y in 80..126 {
                for x in 38..82 {
                    let [a, r, g, b] = frame[y * n + x].to_be_bytes();
                    if a > 180 && g < 76 && b < 125 {
                        back += 1;
                        if r > g + 35 {
                            red += 1;
                        }
                    }
                }
            }
            assert!(back > 650 && red > 32, "missing hair: {back} px, {red} red");
        }
    }

    #[test]
    fn loaf_rolls_the_paws_in_and_leaves_clicks_and_tumbles_alone() {
        let mut p = pose::loaf(1.);
        let form = Shape::new(&p, -0.8, 0.);
        form.adapt(&mut p, -0.8);
        assert!(form.loaf > 0.99 && p.head.y > 41.);
        assert!(p.paw_curl[0] > 0.2 && p.paws[1].x.abs() < 8.);
        assert_eq!(Shape::new(&pose::ball(), 0., 1.).loaf, 0.);
        assert_eq!(Shape::new(&pose::stretch(), 0., 0.).loaf, 0.);
        assert_eq!(Shape::new(&pose::stand(), 1., 0.).loaf, 0.);
    }
}

#[test]
fn light_contact_shadow_is_local_to_columbia() {
    let columbia = crate::cat::parse(include_str!("../cats/02-Columbia.json")).unwrap();
    let black = crate::cat::parse(include_str!("../cats/01-Black.json")).unwrap();
    let mut r = crate::Renderer::new();
    let mut peak = |skin: &Cat, strength| {
        r.shadow_amount = strength;
        let _ = r.draw(skin, &pose::stand(), 1.4, 0., 1., 224, true, false);
        let mut blank = vec![0u32; 224 * 224];
        r.shade(&mut blank, (0, 0), |_, _| true);
        blank.into_iter().map(|pixel| pixel >> 24).max().unwrap()
    };
    assert!((1..=12).contains(&peak(&columbia, 1.)));
    assert_eq!(peak(&columbia, 0.), 0);
    assert!(peak(&black, 1.) > 30);
}
