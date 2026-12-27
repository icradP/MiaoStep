// SPDX-License-Identifier: AGPL-3.0-only
//! Bone conventions and the rest proportions follow Mars-Sea/cat-cursor,
//! figure.rs at 0ab3c7d. Analytic renderer and editable layer system are local.
use crate::{
    cat::{Bone, Cat, Ears, Layer, Style},
    ornaments,
    pose::{Pose, Vec3 as V, vec3 as v},
    raster::{Frame, Raster, clamp, mix, smooth},
    skins,
};
const S: f32 = 0.3746066;
const C: f32 = 0.92718387;
pub const SPAN: f32 = 160.;
pub const GROUND: f32 = 112.;
const CURSOR_SPAN: f32 = 190.;
const CURSOR_GROUND: f32 = 126.;
/// Leave one paw radius below the ground plane when the paws lift.
pub(crate) fn landing_line(n: usize) -> i32 {
    ((CURSOR_GROUND + 5.) * n as f32 / CURSOR_SPAN).round() as i32
}
pub fn hotspot(n: usize, yaw: f32) -> (u32, u32) {
    let px = n as f32 / CURSOR_SPAN;
    (
        (n as f32 * 0.5 + 36. * yaw.sin() * px) as u32,
        ((CURSOR_GROUND + 36. * S * yaw.cos()) * px) as u32,
    )
}
fn rx(p: V, t: f32) -> V {
    let (s, c) = t.sin_cos();
    v(p.x, c * p.y - s * p.z, s * p.y + c * p.z)
}
fn ry(p: V, t: f32) -> V {
    let (s, c) = t.sin_cos();
    v(c * p.x + s * p.z, p.y, c * p.z - s * p.x)
}
fn rz(p: V, t: f32) -> V {
    let (s, c) = t.sin_cos();
    v(c * p.x - s * p.y, s * p.x + c * p.y, p.z)
}
fn tr([x, y, z]: [f32; 3]) -> V {
    v(x, y, z)
}
fn knee(start: V, end: V, len: f32, lower: f32, dir: f32) -> V {
    let axis = (end - start).normalize_or_zero();
    let dist = (end - start)
        .length()
        .clamp((len - lower).abs() + 0.2, len + lower - 0.15);
    let u = (dist * dist + len * len - lower * lower) / (2. * dist);
    let bend = (V::Z - axis * axis.z).normalize_or_zero();
    start + axis * u + bend * ((len * len - u * u).max(0.).sqrt() * dir)
}
fn attach(parent: Frame, layer: &Layer) -> Frame {
    let [x, y, z] = layer.rotate.map(f32::to_radians);
    Frame::new(parent.pos(tr(layer.at)), |q| {
        parent.dir(ry(rx(rz(q, z), x), y))
    })
}
struct Stamp {
    f: Frame,
    inv: V,
    color: u32,
}
fn stamps(cat: &Cat, frames: &[(Bone, Frame)]) -> Vec<Stamp> {
    cat.marks
        .iter()
        .filter_map(|m| {
            let (_, parent) = frames.iter().find(|(b, _)| *b == m.bone)?;
            Some(Stamp {
                f: attach(*parent, m),
                inv: tr(m.r.map(|x| 1. / x)),
                color: m.color.0,
            })
        })
        .collect()
}
fn pattern(marks: &[Stamp], p: V, mut base: u32, scale: f32) -> u32 {
    for m in marks {
        let q = m.f.local(p);
        let a = m.inv;
        let h = v(q.x * a.x, q.y * a.y, q.z * a.z).length_squared();
        if h < 2. {
            let gradient = v(q.x * a.x * a.x, q.y * a.y * a.y, q.z * a.z * a.z)
                .length()
                .max(0.001);
            base = mix(base, m.color, 0.5 + (1. - h) * scale / (2. * gradient))
        }
    }
    base
}
struct Eye {
    center: V,
    right: V,
    up: V,
    visibility: f32,
    open: f32,
    happy: f32,
    size: f32,
    width: f32,
}
impl Eye {
    fn project(head: Frame, cat: &Cat, pose: &Pose, idx: usize) -> Self {
        let sign = if idx == 0 { 1. } else { -1. };
        let [dx, dy, size, width] = cat.eyes;
        let [a, b, c] = cat.head;
        let x = sign * dx + pose.look.x * 1.28;
        let y = dy + pose.look.y * 1.05;
        let z = c * (1. - (x / a).powi(2) - (y / b).powi(2)).max(0.02).sqrt();
        let normal = v(x / (a * a), y / (b * b), z / (c * c)).normalize_or_zero();
        let h = V::Y.cross(normal).normalize_or_zero();
        let up = head.dir(normal.cross(h));
        let right = head.dir(h);
        let det = right.x * up.y - right.y * up.x;
        let inv = 1. / det.max(0.16);
        let center = head
            .pos(v(x, y, z))
            .lerp(head.o, 0.063 * (1. - smooth((det - 0.33) / 0.52)));
        Self {
            center,
            right: v(up.y, -up.x, 0.) * inv,
            up: v(-right.y, right.x, 0.) * inv,
            visibility: smooth((det - 0.055) / 0.20),
            open: clamp(pose.eye_open + pose.eye_delta[idx]),
            happy: pose.eye_happy,
            size,
            width,
        }
    }
    #[inline]
    fn paint(&self, p: V, scale: f32, mut color: u32, cat: &Cat) -> u32 {
        if self.visibility == 0. || self.width == 0. {
            return color;
        }
        let d = p - self.center;
        let x = self.right.dot(d);
        let y = self.up.dot(d);
        let r = self.size;
        if x.abs() > r + self.width + 1.5 || y.abs() > r + self.width + 1.5 {
            return color;
        }
        let dist = if self.happy > 0.5 || self.open < 0.20 {
            let bend = if self.happy > 0.5 { 1. } else { -1. };
            let u = (x / r).clamp(-0.9, 0.9);
            let dy = y - bend * r * (0.33 - u * u * 0.56);
            ((x - u * r).powi(2) + dy * dy).sqrt()
        } else {
            let flat = self.open.max(0.22);
            let qx = x / r;
            let qy = y / (r * flat);
            let len = (qx * qx + qy * qy).sqrt();
            if let Some(pupil) = cat.pupil {
                let mut fill = pupil.0;
                if let Some(shine) = cat.shine {
                    let d = ((qx + 0.24).powi(2) + (qy - 0.30).powi(2)).sqrt();
                    fill = mix(fill, shine.0, 0.5 + (0.31 - d) * r * scale);
                }
                color = mix(
                    color,
                    fill,
                    clamp(0.5 + (1. - len) * r * scale) * self.visibility,
                );
            }
            (len - 1.).abs() * r * len.max(0.001)
                / (qx * qx + (qy / flat).powi(2)).sqrt().max(0.001)
        };
        let aa = scale / self.right.length().max(self.up.length()).max(1.).sqrt();
        mix(
            color,
            cat.eye.0,
            clamp(0.5 + (self.width * 0.5 - dist) * aa) * self.visibility,
        )
    }
}
mod shadow;
pub struct Renderer {
    shadow: shadow::Shadow,
    pub shadow_amount: f32,
    pub flight: f32,
    buf: Raster,
    pub head_pos: (f32, f32),
    pub forepaws: [(f32, f32); 2],
    pub signature: f32,
    pub meow: f32,
}
impl Renderer {
    pub fn new() -> Self {
        Self {
            shadow: shadow::Shadow::default(),
            shadow_amount: 1.,
            flight: 0.,
            buf: Raster::new(0, SPAN, GROUND),
            head_pos: (0., 0.),
            forepaws: [(0., 0.); 2],
            signature: 0.,
            meow: 0.,
        }
    }
    pub fn shade(
        &mut self,
        pix: &mut [u32],
        shift: (i32, i32),
        visible: impl Fn(i32, i32) -> bool,
    ) {
        self.shadow.paint(pix, shift, visible);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        cat: &Cat,
        p: &Pose,
        yaw: f32,
        spin: f32,
        time: f32,
        out: usize,
        pointer: bool,
        mark: bool,
    ) -> Vec<u32> {
        let p = &skins::tweak(cat, p);
        let samples = if out <= 96 {
            3
        } else if out <= 188 || !pointer {
            2
        } else {
            1
        };
        // Keep the rig, chase and hotspot in their usual coordinates.
        let zoom = if pointer { cat.cursor_scale } else { 1. };
        let (span, ground) = if pointer {
            (CURSOR_SPAN / zoom, CURSOR_GROUND / zoom)
        } else {
            (SPAN, GROUND)
        };
        if self.buf.n != out * samples || (self.buf.scale * span - self.buf.n as f32).abs() > 0.01 {
            self.buf = Raster::new(out * samples, span, ground);
        }
        let b = &mut self.buf;
        b.clear();
        b.line = skins::line(cat.style);
        let scale = b.scale;
        let yaw = yaw + p.root_yaw;
        let somersault = (spin * 0.5).sin().abs();
        let tuck = smooth((p.ear_pitch[0].min(p.ear_pitch[1]) - 0.92) * 2.2);
        let rotation = |a: V| {
            let q = ry(rz(rx(a, p.root_pitch + spin), p.root_roll), yaw);
            v(q.x, q.y * C - q.z * S, q.y * S + q.z * C)
        };
        let sq = p.squash.clamp(0.72, 1.32);
        let stretch = 1. / sq.sqrt();
        // Scale around the torso so a compact character stays at the same
        // height above a line of text. Follow the chest down into a nap.
        let reduction = zoom.recip() - 1.;
        let shift = V::Y * (reduction * p.chest.y.clamp(0., 30.));
        let pivot = 22. + 3. * (0.5 * p.root_roll).sin().abs();
        // A tucked cat with a large head carries more mass ahead of the
        // chest. Roll around that centre instead of orbiting the marker.
        // Keep the original vertical arc on a head-on dive out of sleep.
        let (flank, facing) = yaw.sin_cos();
        let folded = smooth(p.ear_pitch[0].min(p.ear_pitch[1]) - 0.5);
        let side = smooth((flank.abs() - 0.3) * 2.) * smooth((facing - 0.08) * 2.5);
        // Load the pivot gradually through take-off and release it before landing.
        let side_roll = folded * side * (0.4 + 0.6 * smooth(1.5 * somersault));
        let forward = (cat.head[0] - cat.body[0]).clamp(0., 12.) * 0.35 * side_roll;
        let lift = 3. * somersault.powi(2) * (1. - 0.75 * side_roll) - 3.5 * side_roll;
        let offset =
            shift + v(0., C, S) * (pivot + lift) - V::X * (flank * cat.body[0] * 0.2 * side_roll);
        let world =
            |q: V| offset + rotation(v(q.x * stretch, q.y * sq - pivot, q.z * stretch - forward));
        let tall = (cat.height - 1.) * 16. * smooth((p.pelvis.y.max(p.chest.y) - 12.) / 16.);
        let hip = p.pelvis + V::Y * (tall * smooth((p.pelvis.y - 10.) / 12.));
        let chest = p.chest + V::Y * tall;
        let mut skull = chest.lerp(p.head + V::Y * tall, 0.89);
        skull.y = skull.y.max(cat.head[1] * 0.89);
        let head = Frame::new(world(skull), |q| {
            rotation(ry(rx(rz(q, p.head_roll), p.head_pitch), p.head_yaw))
        });
        let pelvis = Frame::new(world(hip), |q| rotation(rz(q, p.pelvis_roll)));
        self.head_pos = (
            out as f32 * (0.5 + head.o.x / span),
            out as f32 * (ground - head.o.y) / span,
        );
        let breast = Frame::new(world(chest), |q| rotation(rz(q, p.chest_roll)));
        let mut rig = vec![
            (Bone::Head, head),
            (Bone::Pelvis, pelvis),
            (Bone::Chest, breast),
        ];
        let ink = cat.fur.0;
        let face = stamps(cat, &rig[0..1]);
        let eyes = [0, 1].map(|i| Eye::project(head, cat, p, i));
        b.ellipsoid(head, tr(cat.head));
        b.layer(1., 0., |q| {
            let c = pattern(&face, q, ink, scale);
            if cat.style == Style::Classic {
                eyes[1].paint(q, scale, eyes[0].paint(q, scale, c, cat), cat)
            } else {
                skins::face(cat, p, head.local(q), c, scale, self.meow)
            }
        });
        for (i, bone) in [Bone::EarL, Bone::EarR].into_iter().enumerate() {
            let sx = if i == 0 { 1. } else { -1. };
            let [cx, cy, w, tx, ty, round] = cat.ear;
            let pivot = v(sx * cx, cy, -1.5);
            let base = head.pos(pivot);
            let ear = Frame::new(base, |q| {
                head.dir(rx(
                    rz(q, -sx * p.ear_splay[i]),
                    -p.ear_pitch[i] * (1. - 0.64 * tuck),
                ))
            });
            let h = (ty - cy) * (1. - 0.17 * tuck);
            let mut tip = v(sx * (tx - cx), h, -0.26);
            if cat.ear_shape == Ears::Folded {
                tip = v(tip.x + sx * w * 0.84, h * 0.58, w * 1.05);
            }
            let end = ear.pos(tip);
            if cat.style == Style::Columbia {
                rig.push((bone, ear));
                continue;
            }
            // Two intersecting, rounded wedges. Cross-sections narrow towards
            // the apex independently in profile and in front elevation.
            if cat.ear_shape == Ears::Round {
                b.ellipsoid(
                    Frame {
                        o: ear.pos(tip * 0.5),
                        ..ear
                    },
                    v(w + round * 0.45, h.abs() * 0.55 + round, 0.65 * w + round),
                );
            } else {
                let a = ear.pos(v(sx * w * 0.86, -3.3, 0.));
                let c = ear.pos(v(-sx * w, 1.1, 0.35));
                let front = ear.pos(v(0., -2.7, w * 1.22));
                let back = ear.pos(v(0., -2.8, -w));
                for (left, right) in [(a, c), (front, back)] {
                    for j in 0..=7 {
                        let u = j as f32 / 7.;
                        let base = left.lerp(right, u);
                        let force = if left == a { sx * (1. - u) * 1.25 } else { 0. };
                        let mut last = (base, round);
                        for step in 1..=5 {
                            let t = step as f32 / 5.;
                            let curve = 4. * t * (1. - t);
                            let next = base.lerp(end, t) + ear.dir(v(force * curve, 0., 0.));
                            let r = round + 0.46 * curve;
                            b.sweep(last.0, last.1, next, r, 0.10);
                            last = (next, r);
                        }
                    }
                }
            }
            rig.push((bone, ear));
            let patches = stamps(cat, &[(bone, ear)]);
            b.layer(
                3.6,
                if cat.style == Style::Classic {
                    0.31
                } else {
                    0.8
                },
                |q| {
                    let mut color = ink;
                    if let Some(inner) = cat.inner {
                        let a = ear.local(q);
                        let t = a.y / h.max(0.2);
                        let black = cat.style == Style::Black;
                        let sesame = cat.style == Style::Sesame;
                        let threshold = if black { 1.03 } else { 0.86 };
                        if a.z > 0.
                            && !(black && sx < 0.)
                            && t > if black { -0.34 } else { 0.13 }
                            && t < threshold
                            && (a.x - t * tip.x).abs()
                                < w * (threshold - t)
                                    * if black {
                                        1.46
                                    } else if sesame {
                                        0.88
                                    } else {
                                        0.86
                                    }
                        {
                            color = if black {
                                let edge = (a.x - 5.4).min(a.y * 0.31 + 4.4);
                                mix(ink, inner.0, clamp(0.5 + edge * scale))
                            } else {
                                inner.0
                            };
                        }
                    }
                    pattern(&patches, q, color, scale)
                },
            );
        }
        let dir = (chest - hip).normalize_or_zero();
        let vertical = smooth((dir.y - 0.05) / 0.80);
        let len = (chest - hip).length().max(8.);
        let bulk = (28. / len).powf(0.25).clamp(0.93, 1.13);
        let [rh, rc] = cat.body;
        let up = if cat.style == Style::Sesame {
            0.
        } else {
            vertical
        };
        let ra = rh * bulk * (1. + 0.284 * up);
        let rb = rc * bulk * (1. + 0.123 * up);
        let mid = (hip + chest) * 0.5
            + dir.cross(V::X).normalize_or_zero() * (1.5 + (28. - len) * 0.35).clamp(-2., 7.);
        let rm = (rh + rc) * 0.49 * bulk * (1. + 0.32 * up);
        let at = |t: f32| world(hip.lerp(mid, t).lerp(mid.lerp(chest, t), t));
        let rad = |t: f32| ra * (1. - t).powi(2) + rm * 2. * t * (1. - t) + rb * t * t;
        for j in 0..4 {
            let t = j as f32 * 0.25;
            b.sweep(at(t), rad(t), at(t + 0.25), rad(t + 0.25), 1.35);
        }
        let neck = (chest + dir * 6.) * 0.5 + (chest + skull) * 0.25;
        let rn = (rc * (0.725 + vertical * 0.137) * bulk).min(cat.head[2] * 0.76);
        b.sweep(world(chest), rb, world(neck), 0.3 * rb + 0.7 * rn, 1.5);
        b.sweep(world(neck), 0.3 * rb + 0.7 * rn, head.o, rn, 1.5);
        let patches = stamps(cat, &rig[1..3]);
        b.layer(
            4.,
            if cat.style == Style::Classic {
                0.34
            } else {
                0.87
            },
            |q| pattern(&patches, q, ink, scale),
        );
        if cat.style == Style::Columbia {
            ornaments::hair(b, head, breast, cat, p, time, tuck);
        }
        if cat.style == Style::Sesame && self.signature > 0.04 {
            ornaments::bowl(b, breast, self.signature);
        }
        for (i, bone) in [Bone::Fl, Bone::Fr, Bone::Bl, Bone::Br]
            .into_iter()
            .enumerate()
        {
            let front = i < 2;
            let sx = if i % 2 == 0 { 1. } else { -1. };
            let root = if front {
                chest + rz(v(sx * 8.8, -4.5, 0.5), p.chest_roll)
            } else {
                hip + rz(v(sx * 9.5, -4.5, 0.), p.pelvis_roll)
            };
            let foot = p.paws[i] + V::Y * (4.8 * cat.paw);
            let long = 1. + 0.67 * (cat.height - 1.);
            let joint = if front {
                knee(root, foot, 10.5 * long, 10.5 * long, -1.)
            } else {
                knee(root, foot, 11.5 * long, 11. * long, 1.)
            };
            let mut joint = world(joint);
            let mut paw = Frame::new(world(foot), |q| rotation(rx(q, p.paw_curl[i] * 0.85)));
            if front {
                let toe = v(0., 0., 3.6) * cat.paw;
                if zoom < 1. {
                    // As a forepaw reaches past the stance, keep the tip
                    // on its unscaled target. Share the extension across
                    // both segments, including any attached markings.
                    let reach = smooth((foot.z - 22.) / 12.);
                    let target = paw.pos(toe) - shift;
                    let extend = (target * reduction - shift) * reach;
                    paw.o += extend;
                    joint += extend * 0.5;
                }
                let grip = paw.pos(toe);
                self.forepaws[i] = (
                    out as f32 * (0.5 + grip.x / span),
                    out as f32 * (ground - grip.y) / span,
                );
            }
            rig.push((bone, paw));
            let rt = cat.leg * if front { 7.4 } else { 10.3 + 1.7 * vertical };
            let rj = cat.leg
                * if cat.style == Style::Sesame {
                    7.75
                } else if front {
                    6.2
                } else {
                    7.97 + 1.1 * vertical
                };
            let rp = 5.1 * cat.paw;
            b.sweep(world(root), rt, joint, rj, 1.5);
            b.sweep(joint, rj, paw.o, rp, 1.5);
            b.sweep(
                paw.o,
                rp,
                paw.pos(v(0., -0.5, 4.4) * cat.paw),
                4.7 * cat.paw,
                1.5,
            );
            let patches = stamps(cat, &[(bone, paw)]);
            b.layer(
                4.6 - 3.5 * tuck,
                if cat.style == Style::Classic {
                    0.23
                } else {
                    0.73
                },
                |q| {
                    let base = if let Some(s) = cat.socks {
                        mix(ink, s.0, 0.5 + (4.25 * cat.paw - paw.local(q).y) * scale)
                    } else {
                        ink
                    };
                    skins::paw(
                        cat,
                        paw.local(q),
                        pattern(&patches, q, base, scale),
                        i,
                        scale,
                    )
                },
            );
        }
        let mut start = hip + v(0., 2. - 4. * tuck, -11.5 + 5. * tuck);
        let origin = start;
        let mut drawn = start;
        let resting = self.signature;
        let mut knots = [V::ZERO; 17];
        knots[0] = world(start);
        let [length, root, tip] = cat.tail;
        let rad = |u: f32| root + (tip - root) * u.powf(0.88);
        let tail_radius = |u: f32| rad(u).max(0.1);
        let mut axis = V::Y;
        let mut join = world(start);
        for j in 0..16 {
            let t = j as f32 / 16.;
            let u = t + 1. / 16.;
            let wave = (time * 3. - t * 3.5).sin() * p.tail_wave * (0.2 + 0.8 * t);
            let pitch = p.tail_lift + p.tail_curl_up * t.powf(1.2) + wave;
            let side = p.tail_side + p.tail_curl_side * t.powf(1.15);
            let sway = (1. - tuck)
                * smooth((p.tail_lift - 0.45) * 2.4)
                * 0.39
                * (time * 1.75 + 0.9 - 1.55 * t).cos()
                * u;
            let turn = match cat.style {
                Style::Sesame => -0.46 + 0.7 * u,
                Style::Black => 0.32 - 0.4 * u,
                Style::Columbia => 0.3 - 0.32 * u,
                Style::Classic => 0.,
            } * (1. - tuck)
                * smooth((p.tail_lift - 0.2) * 2.7);
            let tangent = v(
                pitch.cos() * side.sin() + sway + turn,
                pitch.sin(),
                -pitch.cos() * side.cos(),
            )
            .normalize_or_zero();
            let next = start + tangent * (length * (1. - 0.58 * tuck) / 16.);
            let mut next = next;
            next.y = next.y.max(tail_radius(u).max(2.6) - 40. * tuck);
            let mut placed = next;
            // Wrap the tail round the near flank while somersaulting. The
            // moving tip and markings give the eye a reference for rotation.
            if tuck > 0.001 && cat.style != Style::Classic {
                let l = 1. - u;
                let side = p.tail_side.signum();
                let r = cat.body[0] + 6.;
                let around = origin * (l * l * l)
                    + v(side * 8., 30., -36.) * (3. * l * l * u)
                    + v(side * r, 0., -21.) * (3. * l * u * u)
                    + v(side * (r - 3.), 9., 5.) * (u * u * u);
                placed = placed.lerp(around, tuck);
            }
            if resting > 0.001 {
                let (m1, m2, end) = match cat.style {
                    Style::Black => (
                        v(56., 15., -30.),
                        v(56., 2., 51.),
                        v(8. + 2.6 * (time * 3.).sin(), 3.9, 46.),
                    ),
                    Style::Sesame => (
                        v(43., 3., -20.),
                        v(55., 5., 8.),
                        v(34., 19. + 2. * (time * 3.).sin(), 12.),
                    ),
                    _ => (
                        v(39., 1., -15.),
                        v(33., 2., 9.),
                        v(39. + 2. * (time * 2.).sin(), 16., -2.),
                    ),
                };
                let l = 1. - u;
                let mut curled = origin * (l * l * l)
                    + m1 * (3. * l * l * u)
                    + m2 * (3. * l * u * u)
                    + end * (u * u * u);
                curled.y = curled.y.max(tail_radius(u));
                placed = placed.lerp(curled, resting);
            }
            knots[j + 1] = world(placed);
            if length > 0.1 {
                b.sweep(
                    world(drawn),
                    tail_radius(t),
                    world(placed),
                    tail_radius(u),
                    0.2,
                );
            }
            if j == 11 {
                join = world(placed)
            }
            axis = (world(placed) - world(drawn)).normalize_or_zero();
            drawn = placed;
            start = next;
        }
        if axis.length() < 0.5 {
            axis = V::Y
        }
        let right = if axis.dot(rotation(V::X)).abs() > 0.96 {
            rotation(V::Z)
        } else {
            rotation(V::X)
        };
        let z = right.cross(axis).normalize_or_zero();
        let tail = Frame {
            o: world(drawn),
            x: axis.cross(z),
            y: axis,
            z,
        };
        rig.push((Bone::Tail, tail));
        let patches = stamps(cat, &[(Bone::Tail, tail)]);
        // Arc lengths and segment directions are constant for the whole
        // tail layer. Compute them once per pose for the ringed tail.
        let mut strips = [(V::ZERO, V::ZERO, 0., 0., 0.); 16];
        if cat.style == Style::Sesame {
            let mut walk = 0.;
            for (segment, ends) in strips.iter_mut().zip(knots.windows(2).rev()) {
                let step = ends[0] - ends[1];
                let length = step.length();
                *segment = (
                    ends[1],
                    step,
                    step.length_squared().max(0.0001),
                    length,
                    walk,
                );
                walk += length;
            }
        }
        b.layer(
            4.,
            if cat.style == Style::Classic {
                0.36
            } else {
                0.85
            },
            |q| {
                let base = if let Some(end) = cat.tip {
                    mix(ink, end.0, 0.5 + (q - join).dot(axis) * scale)
                } else {
                    ink
                };
                let mut local = tail.local(q);
                if cat.style == Style::Sesame {
                    let mut nearest = f32::MAX;
                    for &(end, step, den, length, walk) in &strips {
                        let rel = q - end;
                        let u = clamp(rel.dot(step) / den);
                        let d = (rel - step * u).length_squared();
                        if d < nearest {
                            nearest = d;
                            local.y = -(walk + length * u);
                        }
                    }
                }
                skins::tail(cat, local, pattern(&patches, q, base, scale), scale)
            },
        );
        for part in &cat.parts {
            if let Some((_, f)) = rig.iter().find(|(bone, _)| *bone == part.bone) {
                b.ellipsoid(attach(*f, part), tr(part.r));
                b.layer(0.42, 0., |_| part.color.0);
            }
        }
        let alpha = 0.16 * p.shadow_alpha;
        if pointer {
            let shadow = &mut self.shadow;
            let s = out as f32 / span;
            let air = self.flight;
            let up = smooth((p.head.y - 20.) / 20.);
            let drop = 2. - up * 3. + 10. * air;
            let size = p.shadow_scale * (1. - air * 0.21 - 0.055 * up);
            let opacity = self.shadow_amount * (1. - air * 0.21);
            shadow.reset(
                out,
                s,
                (ground + drop) * s,
                shift.y,
                size,
                255. * alpha * opacity,
            );
            shadow.cast(world(hip), ra + 4., 1.);
            shadow.cast(at(0.5), rm + 4., 1.);
            shadow.cast(world(chest), rb + 4., 1.);
            shadow.cast(head.o, cat.head[0] * 1.04, 0.81);
            for frame in rig.iter().filter_map(|(bone, frame)| {
                matches!(bone, Bone::Fl | Bone::Fr | Bone::Bl | Bone::Br).then_some(frame)
            }) {
                shadow.cast(frame.o, 8.6 * cat.paw, 1.);
            }
            if length > 0.1 {
                for (i, &point) in knots.iter().enumerate() {
                    shadow.cast(point, tail_radius(i as f32 / 16.) + 1.65, 0.68);
                }
            }
        }
        let wide = 29. * p.shadow_scale * (1. + 0.36 * yaw.sin().abs());
        b.finish(
            out,
            cat.edge.0,
            [
                wide,
                10.8 * p.shadow_scale,
                if pointer { 0. } else { alpha },
            ],
            mark.then(|| hotspot(out, yaw)),
            shift,
        )
    }
}

#[cfg(test)]
mod cursor_scale_tests {
    use super::*;
    use crate::{cat, motion::Motion, pose};

    fn black() -> Cat {
        cat::parse(include_str!("../cats/01-Black.json")).unwrap()
    }

    #[test]
    fn cursor_zoom_is_opt_in_and_leaves_portraits_at_full_size() {
        for json in [
            include_str!("../cats/02-Columbia.json"),
            include_str!("../cats/03-Sesame.json"),
            r#"{"style":"black","name":"Imported"}"#,
        ] {
            assert_eq!(cat::parse(json).unwrap().cursor_scale, 1.);
        }
        let mut cat = black();
        assert_eq!(cat.cursor_scale, 0.85);
        let mut render = Renderer::new();
        let mut portrait = |c: &Cat| render.draw(c, &pose::stand(), 0.4, 0., 1., 152, false, false);
        let expected = portrait(&cat);
        cat.cursor_scale = 1.;
        assert_eq!(portrait(&cat), expected);
    }

    #[test]
    fn standing_sleeping_and_rolling_keep_the_same_camera_scale() {
        let mut render = Renderer::new();
        let mut cat = black();
        let zoom = cat.cursor_scale;
        for (p, yaw, spin) in [
            (pose::stand(), -0.65, 0.),
            (pose::sleep(1.), -0.78, 0.),
            (pose::ball(), -1.06, 2.1),
        ] {
            let mut measure = |scale| {
                cat.cursor_scale = scale;
                let img = render.draw(&cat, &p, yaw, spin, 0., 152, true, false);
                let mut area = 0;
                let mut lo = (152, 152);
                let mut hi = (0, 0);
                for (i, pixel) in img.into_iter().enumerate() {
                    if pixel >> 24 > 200 && (pixel >> 16) & 255 < 160 {
                        area += 1;
                        lo = (lo.0.min(i % 152), lo.1.min(i / 152));
                        hi = (hi.0.max(i % 152), hi.1.max(i / 152));
                    }
                }
                [
                    (hi.0 + 1 - lo.0) as f32,
                    (hi.1 + 1 - lo.1) as f32,
                    area as f32,
                ]
            };
            let full = measure(1.);
            let small = measure(zoom);
            for axis in 0..2 {
                assert!((small[axis] - zoom * full[axis]).abs() < 3.);
            }
            assert!((small[2] / full[2] - zoom * zoom).abs() < 0.05);
        }
    }

    #[test]
    fn extended_forepaw_keeps_its_projected_target_after_a_jump() {
        let mut render = Renderer::new();
        let cat = black();
        let mut full = cat.clone();
        full.cursor_scale = 1.;
        for dx in [-356., 197.] {
            let mut m = Motion::new();
            m.set_scale(0.8);
            let dt = 1. / 60.;
            for _ in 0..61 {
                m.advance(dt, 0., 0., 0, 0);
            }
            let mut contacts = 0;
            for i in 0..30 {
                let (p, yaw, spin) =
                    m.advance(dt, if i == 0 { dx } else { 0. }, 0., u8::from(i == 0), 0);
                if m.effects.impact < 0.1 || p.paws[0].z < 34. {
                    continue;
                }
                let mut grip = |c: &Cat| {
                    render.draw(c, &p, yaw, spin, i as f32 * dt, 152, true, false);
                    render.forepaws[0]
                };
                let before = grip(&full);
                let after = grip(&cat);
                assert!((after.0 - before.0).hypot(after.1 - before.1) < 0.01);
                contacts += 1;
            }
            assert!(contacts >= 2);
        }
    }
}
