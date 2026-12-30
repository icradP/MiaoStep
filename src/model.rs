// SPDX-License-Identifier: AGPL-3.0-only
//! Bone conventions and the rest proportions follow Mars-Sea/cat-cursor,
//! figure.rs at 0ab3c7d. Analytic renderer and editable layer system are local.
use crate::{
    cat::{Bone, Cat, Ears, Layer, Style},
    ornaments,
    paint::{PaintSurface, PickPixel, PoseGeometry, TubeChain, map_ellipsoid, unmap_ellipsoid},
    pose::{Pose, Vec3 as V, vec3 as v},
    raster::{Frame, Raster, clamp, mix, smooth},
    skins,
};
const S: f32 = crate::motion::GROUND_Y;
const C: f32 = crate::motion::GROUND_HEIGHT;
pub const SPAN: f32 = 160.;
pub const GROUND: f32 = 112.;
const CURSOR_SPAN: f32 = 190.;
const CURSOR_GROUND: f32 = 126.;
const BODY_PIVOT: f32 = 22.;

fn scale_shift(p: &Pose, zoom: f32) -> f32 {
    (zoom.recip() - 1.) * p.chest.y.clamp(0., 30.)
}

/// Height of the pitch pivot above the desk including the camera-space
/// compensation for smaller skins. The linked views share this plane.
pub(crate) fn floor_pivot(p: &Pose, zoom: f32) -> f32 {
    BODY_PIVOT + C * scale_shift(p, zoom)
}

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
mod dizzy;
mod gaze;
mod shadow;
mod tail;
mod toy_contact;
#[derive(Clone, Copy)]
pub(crate) struct Strike {
    pub target: crate::pose::Vec2,
    pub pad_offset: crate::pose::Vec2,
    pub clip: (f32, f32, f32, f32),
    pub mask: u8,
    // Blend the free paw into a two-pad hold without teleporting it.
    pub partner: f32,
    pub reach: f32,
    pub up: f32,
    pub windup: f32,
    pub edges: (f32, f32),
    // Signed screen direction for a raised pat, zero for a paired pat.
    pub raised: Option<f32>,
}

/// Aim in the same projected space as the mouse. An unreachable
/// target defines a direction, never a new length for the foreleg.
fn raised_paw(cat: &Cat, root: V, head: V, goal: V, side: f32, reach: f32, rest: V) -> (V, V, V) {
    let delta = goal - root;
    let distance = delta.x.hypot(delta.y).max(0.1);
    let limit = 32.5 * (1. + 0.67 * (cat.height - 1.)) + 3.6 * cat.paw;
    let length = distance.min(limit);
    // Use the outside of the cheek as a guide. Keep the tip pointing
    // back toward the cursor even when the face blocks a direct path.
    let clearance = ((head.x - root.x) * side + cat.head[0] + 7. * cat.paw).max(0.);
    let dx = (side * delta.x / distance * length)
        .max(clearance)
        .min(length * 0.93);
    let dy = (length * length - dx * dx).max(0.).sqrt();
    let raised = root + v(side * dx, dy, 9.);
    let arc = 4. * reach * (1. - reach);
    let aim = rest.lerp(raised, reach) + v(side * 16., 0., 2.) * arc;
    let toward = v(goal.x - raised.x, goal.y - raised.y, 0.).normalize_or_zero();
    let tip = v(toward.x, toward.y + 0.15, 0.34).normalize_or_zero();
    let elbow = root.lerp(raised, 0.46) + v(side * 9., -4., 3.);
    (aim, tip, elbow)
}

/// Pose-space inputs that must agree on both sides of a ground portal.
#[derive(Clone, Copy)]
pub(crate) struct Passage {
    pub pitch: f32,
    pub lift: f32,
    pub thread: f32,
    pub ground_contact: f32,
    pub release: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct ToyGrip {
    pub center: crate::pose::Vec2,
    pub load: f32,
    pub tilt: crate::motion::Rotation,
    pub radius: f32,
    pub grip: f32,
}

pub struct Renderer {
    pub(crate) ambient: crate::desktop::light::Light,
    // The large live panel canvas already has enough pixels for the
    // distance-field edge filter. Keep supersampling for icons and exports.
    live_preview: bool,
    pub(crate) passage: Option<Passage>,
    pub strike: Option<Strike>,
    pub(crate) paw_support: f32,
    pub lift: f32,
    pub(crate) subpixel: crate::pose::Vec2,
    shadow: shadow::Shadow,
    pub shadow_amount: f32,
    pub ball: Option<crate::motion::Rotation>,
    pub(crate) toy_grip: Option<ToyGrip>,
    pub flight: f32,
    pub drag_view: f32,
    pub workshop_pitch: Option<f32>,
    pub hide_parts: bool,
    buf: Raster,
    pub head_pos: (f32, f32),
    pub forepaws: [(f32, f32); 2],
    pub signature: f32,
    pub meow: f32,
    pub dizzy: f32,
    pub squint: f32,
    pub gaze: gaze::Gaze,
    pub flow: crate::columbia::Flow,
    pub tail: tail::Tail,
    pub(crate) sleep_flick: Option<(crate::pose::Vec2, f32)>,
}
impl Renderer {
    pub(crate) fn live_preview() -> Self {
        Self {
            live_preview: true,
            ..Self::new()
        }
    }

    pub fn new() -> Self {
        Self {
            live_preview: false,
            ambient: Default::default(),
            passage: None,
            sleep_flick: None,
            shadow: shadow::Shadow::default(),
            strike: None,
            paw_support: 0.,
            lift: 0.,
            subpixel: Default::default(),
            shadow_amount: 1.,
            ball: None,
            toy_grip: None,
            flight: 0.,
            drag_view: 0.,
            workshop_pitch: None,
            hide_parts: false,
            buf: Raster::new(0, SPAN, GROUND),
            head_pos: (0., 0.),
            forepaws: [(0., 0.); 2],
            signature: 0.,
            meow: 0.,
            dizzy: 0.,
            squint: 0.,
            gaze: Default::default(),
            flow: Default::default(),
            tail: Default::default(),
        }
    }
    pub(crate) fn floor_height(&self, x: usize, y: usize, n: usize) -> f32 {
        self.buf.floor_height(x, y, n, S, C)
    }

    pub(crate) fn contact_fill(&self, index: usize, size: usize) -> Option<u32> {
        let pixel = self.buf.contact_fill(index, size)?;
        Some(if self.ambient.active() {
            let shader = self.ambient.shader();
            let x = index % size;
            let y = index / size;
            if let Some(pt) = self.buf.light_surface(x, y, size) {
                shader.surface(pixel, pt)
            } else {
                shader.shade(
                    pixel,
                    crate::desktop::light::radial(x, y, size, size as f32 * 0.35),
                )
            }
        } else {
            pixel
        })
    }

    pub(crate) fn illuminate(
        &mut self,
        pixels: &mut [u32],
        side: usize,
        light: crate::desktop::light::Light,
    ) {
        self.ambient = light;
        self.project_light(pixels, side, light);
    }

    pub(crate) fn project_light(
        &self,
        pixels: &mut [u32],
        side: usize,
        light: crate::desktop::light::Light,
    ) {
        light.project(pixels, side, |x, y| self.buf.light_surface(x, y, side));
    }

    pub(crate) fn floor_anchor(&self) -> crate::pose::Vec2 {
        self.buf.floor_anchor()
    }

    pub(crate) fn toy_depth(&self, x: usize, y: usize, n: usize, hug: f32) -> f32 {
        let (pitch, scale, shift) = self.shadow.projection();
        // The draped pose already compensates for the skin's screen shift
        // when solving the belly height. Do not subtract it a second time.
        let adjust = shift * pitch.1 * (1. - hug);
        (self.buf.floor_height(x, y, n, pitch.0, pitch.1) - adjust) * scale
    }

    pub(crate) fn toy_floor(&self, pixels: &mut [u32], n: usize) {
        self.shadow.contact(pixels, n, self.flight);
    }

    pub(crate) fn near_leg(&self, x: usize, y: usize, n: usize, left: bool) -> bool {
        let Some((tag, _)) = self.buf.sample_pick(n, x, y) else {
            return false;
        };
        match PaintSurface::from_index(tag as usize) {
            Some(PaintSurface::Fl | PaintSurface::Bl) => left,
            Some(PaintSurface::Fr | PaintSurface::Br) => !left,
            _ => false,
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
        let mut pixels = Vec::new();
        self.draw_into(&mut pixels, cat, p, yaw, spin, time, out, pointer, mark);
        pixels
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_into(
        &mut self,
        pixels: &mut Vec<u32>,
        cat: &Cat,
        p: &Pose,
        yaw: f32,
        spin: f32,
        time: f32,
        out: usize,
        pointer: bool,
        mark: bool,
    ) {
        let _ = self.render_pass(pixels, cat, p, yaw, spin, time, out, pointer, mark, false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_workshop(
        &mut self,
        pixels: &mut Vec<u32>,
        cat: &Cat,
        p: &Pose,
        yaw: f32,
        pitch_rad: f32,
        out: usize,
        show_parts: bool,
    ) -> PoseGeometry {
        self.workshop_pitch = Some(pitch_rad);
        self.hide_parts = !show_parts;
        let geom = self.render_pass(pixels, cat, p, yaw, 0., 1., out, false, false, true);
        self.workshop_pitch = None;
        self.hide_parts = false;
        geom.unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_pass(
        &mut self,
        pixels: &mut Vec<u32>,
        cat: &Cat,
        p: &Pose,
        yaw: f32,
        spin: f32,
        time: f32,
        out: usize,
        pointer: bool,
        mark: bool,
        capture_geometry: bool,
    ) -> Option<PoseGeometry> {
        let columbia = cat.style == Style::Columbia;
        let tuck = smooth((p.ear_pitch[0].min(p.ear_pitch[1]) - 0.92) * 2.2);
        let shape = if columbia {
            crate::columbia::Shape::new(p, yaw + p.root_yaw, tuck)
        } else {
            Default::default()
        };
        let mut styled = skins::tweak(cat, p);
        // Keep the contact marker on the physical heading. Only the painted
        // torso turns to reveal the far pair of feet.
        let marker_yaw = yaw + styled.root_yaw;
        if columbia {
            shape.adapt(&mut styled, yaw + p.root_yaw);
            // Settle into the shoulders while folding the paws.
            styled.head.y -= 2.7 * self.signature;
            styled.head.z += 1.6 * self.signature;
        }
        let p = &styled;
        let samples = if out <= 96 {
            3
        } else if out <= 188 || (!pointer && !self.live_preview) {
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
        let subpixel = std::mem::take(&mut self.subpixel);
        self.buf
            .reconfigure(out * samples, span, ground, subpixel * samples as f32);
        self.buf
            .enable_picking(capture_geometry || p.spine_arch > 0.);
        let painted = cat.painted();
        let need_uv = painted.is_some() || capture_geometry;
        let b = &mut self.buf;
        b.clear();
        b.current_tag = 255;
        b.line = skins::line(cat.style);
        b.seam_width = if cat.style == Style::Columbia {
            0.48
        } else {
            0.90
        };
        let scale = b.scale;
        let heading = yaw;
        let yaw = yaw + p.root_yaw;
        let ball = self.ball;
        let held = self.toy_grip.take();
        let somersault = ball.map_or_else(
            || (spin * 0.5).sin().abs(),
            |q| (0.5 - 0.5 * q.rotate(V::Y).y).max(0.).sqrt(),
        );
        let (pitch_s, pitch_c) = if let Some(wp) = self.workshop_pitch {
            wp.clamp(-0.85, 1.15).sin_cos()
        } else if self.drag_view > 0. {
            let s = self.drag_view;
            (s, (1. - s * s).max(0.).sqrt())
        } else {
            (S, C)
        };
        let rotation = |a: V| {
            let q = if let Some(orientation) = ball {
                orientation.rotate(ry(rz(rx(a, p.root_pitch), p.root_roll), yaw))
            } else {
                ry(rz(rx(a, p.root_pitch + spin), p.root_roll), yaw)
            };
            let q = held.map_or(q, |t| t.tilt.rotate(q));
            v(
                q.x,
                q.y * pitch_c - q.z * pitch_s,
                q.y * pitch_s + q.z * pitch_c,
            )
        };
        let sq = p.squash.clamp(0.72, 1.32);
        let stretch = 1. / sq.sqrt();
        // Scale around the torso so a compact character stays at the same
        // height above a line of text. Follow the chest down into a nap.
        let reduction = zoom.recip() - 1.;
        let shift = V::Y * scale_shift(p, zoom);
        b.light_plane = (pitch_s, pitch_c, shift.y);
        let pivot = BODY_PIVOT + 3. * (0.5 * p.root_roll).sin().abs();
        let pivot = held.map_or(pivot, |t| t.radius - shift.y / pitch_c.max(0.1));
        // A tucked cat with a large head carries more mass ahead of the
        // chest. Roll around that centre instead of orbiting the marker.
        // Keep the original vertical arc on a head-on dive out of sleep.
        let (flank, facing) = yaw.sin_cos();
        let folded = smooth(p.ear_pitch[0].min(p.ear_pitch[1]) - 0.5);
        let side = smooth((flank.abs() - 0.3) * 2.) * smooth((facing - 0.08) * 2.5);
        // Only a ball bearing weight on the ground needs a rocking pivot.
        // The two halves of a portal must meet at exactly the same height.
        let grounded = self.passage.map_or(1., |pass| pass.ground_contact);
        let side_roll = grounded * folded * side * (0.4 + 0.6 * smooth(1.5 * somersault));
        let forward = (cat.head[0] - cat.body[0]).clamp(0., 12.) * 0.35 * side_roll;
        let lift = 3. * grounded * somersault.powi(2) * (1. - 0.75 * side_roll) - 3.5 * side_roll;
        let offset = shift + v(0., pitch_c, pitch_s) * (pivot + lift + self.lift)
            - V::X * (flank * cat.body[0] * 0.2 * side_roll);
        // Unproject the measured centre at the known height of the ball.
        let sphere = held.map(|h| toy_contact::Sphere {
            center: v(
                h.center.x,
                h.center.y,
                pivot * pitch_s + (h.radius * pitch_c - h.center.y) * pitch_c / pitch_s.max(0.1),
            ),
            radius: h.radius,
            load: smooth(h.load),
        });
        let world =
            |q: V| offset + rotation(v(q.x * stretch, q.y * sq - pivot, q.z * stretch - forward));
        let tall = (cat.height - 1.) * 16. * smooth((p.pelvis.y.max(p.chest.y) - 12.) / 16.);
        let hip = p.pelvis + V::Y * (tall * smooth((p.pelvis.y - 10.) / 12.));
        // Bend the spine forward from the hips. Apply the load *after*
        // the camera pivot and floor have been resolved, so the paws and
        // tail root keep their positions and the face keeps its size.
        let load = p.chest_load.clamp(-0.65, 1.);
        let rest_chest = p.chest + V::Y * tall;
        let chest = rest_chest + v(0., -7.2, 4.2) * load;
        let mut skull = chest.lerp(p.head + V::Y * tall, 0.89);
        skull.y = skull.y.max(cat.head[1] * 0.89);
        let head = Frame::new(world(skull), |q| {
            let level = 0.37 * shape.profile;
            let axis = rotation(ry(rx(rz(q, p.head_roll), p.head_pitch + level), p.head_yaw));
            if level > 0. {
                rz(rx(axis, -level), -yaw.sin() * shape.profile * 0.108)
            } else {
                axis
            }
        });
        let (head, fixation) = if held.is_some_and(|t| t.grip > 0.60) {
            // A stable gaze keeps a small tilt from triggering a head turn.
            self.gaze.toy_yaw = None;
            (head, None)
        } else {
            self.gaze.apply(head, cat, ground, span, out, tuck)
        };
        let portraits = fixation.unwrap_or([p.look; 2]).map(|look| {
            let mut portrait = Pose { look, ..styled };
            // Columbia and the classic rig have their own eyelid geometry.
            if columbia || cat.style == Style::Classic {
                portrait.eye_open *= 1. - 0.46 * self.squint;
            }
            portrait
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
        let eyes = [0, 1].map(|i| Eye::project(head, cat, &portraits[i], i));
        let head_radii = tr(cat.head);
        b.current_tag = PaintSurface::Head.index() as u8;
        if columbia {
            crate::columbia::Shape::skull(b, head, head_radii);
        } else {
            b.ellipsoid(head, head_radii);
        }
        b.layer(1., 0., |q| {
            let mut c = pattern(&face, q, ink, scale);
            if let Some(p_map) = painted {
                let (u, vc) = map_ellipsoid(head, head_radii, q);
                c = p_map.sample(PaintSurface::Head, u, vc, c);
            }
            let normal = if cat.style == Style::Classic {
                eyes[1].paint(q, scale, eyes[0].paint(q, scale, c, cat), cat)
            } else {
                let local = head.local(q);
                let portrait = &portraits[usize::from(local.x < 0.)];
                if columbia {
                    crate::columbia::face(cat, local, portrait, c, scale, self.meow, head.x.z)
                } else {
                    skins::face(cat, portrait, local, c, scale, self.meow, self.squint)
                }
            };
            if self.dizzy > 0.01 {
                dizzy::eye(cat, head.local(q), normal, self.dizzy, time, scale)
            } else {
                normal
            }
        });
        let mut ear_geoms = [(head, V::splat(1.)); 2];
        for (i, bone) in [Bone::EarL, Bone::EarR].into_iter().enumerate() {
            let ear_surf = if i == 0 {
                PaintSurface::EarL
            } else {
                PaintSurface::EarR
            };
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
            let ear_map_frame = Frame {
                o: ear.pos(tip * 0.45),
                ..ear
            };
            let ear_map_radii = v(
                (w + round * 0.45).max(1.5),
                (h.abs() * 0.55 + round).max(1.5),
                (0.65 * w + round).max(1.5),
            );
            ear_geoms[i] = (ear_map_frame, ear_map_radii);
            let end = ear.pos(tip);
            if cat.style == Style::Columbia {
                rig.push((bone, ear));
                continue;
            }
            b.current_tag = ear_surf.index() as u8;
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
                                let edge = (sx * a.x - 5.4).min(a.y * 0.31 + 4.4);
                                mix(ink, inner.0, clamp(0.5 + edge * scale))
                            } else {
                                inner.0
                            };
                        }
                    }
                    let c = pattern(&patches, q, color, scale);
                    if let Some(p_map) = painted {
                        let (u, vc) = map_ellipsoid(ear_map_frame, ear_map_radii, q);
                        p_map.sample(ear_surf, u, vc, c)
                    } else {
                        c
                    }
                },
            );
        }
        let dir = (chest - hip).normalize_or_zero();
        let vertical = smooth((dir.y - 0.05) / 0.80);
        let len = (chest - hip).length().max(8.);
        let bulk = (28. / (rest_chest - hip).length().max(8.))
            .powf(0.25)
            .clamp(0.93, 1.13);
        let [rh, rc] = cat.body;
        let passage = self.passage.take();
        let lift = passage.map_or(self.lift, |pass| pass.lift);
        let airborne = if cat.style == Style::Black {
            smooth(lift / 18.)
        } else {
            0.
        };
        let squash = 1. - 0.18 * airborne;
        let (rh, rc) = (rh * squash, rc * squash);
        let up = if cat.style == Style::Sesame {
            0.
        } else {
            vertical
        };
        let seated = if columbia { self.signature } else { 0. };
        let ra = rh * bulk * (1. + 0.284 * up);
        // As the shoulders dip, let the belly round out between the
        // fixed haunch and the moving chest. Reverse it on the rebound.
        let rb = rc * bulk * (1. + 0.123 * up) * (1. + 0.09 * load);
        // At t = 1/2 the quadratic control point has weight 1/2. Carry
        // the bend through the fur mapping and shadow via the same curve.
        let mid = (hip + chest) * 0.5
            + dir.cross(V::X).normalize_or_zero() * (1.5 + (28. - len) * 0.35).clamp(-2., 7.)
            + V::Y * (2. * p.spine_arch);
        let rm = (rh + rc) * 0.49 * bulk * (1. + 0.32 * up) * (1. + 0.15 * load);
        let rest = |t: f32| world(hip.lerp(mid, t).lerp(mid.lerp(chest, t), t));
        let rad = |t: f32| ra * (1. - t).powi(2) + rm * 2. * t * (1. - t) + rb * t * t;
        let at = |t: f32| sphere.map_or_else(|| rest(t), |s| s.belly(rest(t), rad(t)).0.o);
        b.current_tag = PaintSurface::Torso.index() as u8;
        if let Some(s) = sphere {
            let mut last = None;
            for j in 0..=10 {
                let t = j as f32 / 10.;
                let (frame, radii) = s.belly(rest(t), rad(t));
                b.ellipsoid(frame, radii);
                if let Some((o, r)) = last {
                    b.sweep(o, r, frame.o, radii.y, 1.35);
                }
                last = Some((frame.o, radii.y));
            }
        } else {
            for j in 0..4 {
                let t = j as f32 / 4.;
                let end = (j + 1) as f32 / 4.;
                b.sweep(rest(t), rad(t), rest(end), rad(end), 1.35);
            }
        }
        // Spread the ribcage over the folded paws.
        if shape.loaf > 0.001 {
            let center = hip.lerp(chest, 0.44);
            let waist = Frame::new(world(center), rotation);
            let belly = v(
                rh * 1.42,
                center.y + 0.6,
                (chest.z - hip.z) * 0.5 + rh * 1.12,
            );
            b.ellipsoid(waist, belly * shape.loaf);
        }
        let neck = (chest + dir * 6.) * 0.5 + (chest + skull) * 0.25;
        let rn = (rc * (0.725 + vertical * 0.137) * bulk).min(cat.head[2] * 0.76);
        let shoulder_radius = sphere.map_or(rb, |s| s.belly(world(chest), rb).1.y);
        b.sweep(
            at(1.),
            shoulder_radius,
            world(neck),
            0.3 * rb + 0.7 * rn,
            1.5,
        );
        b.sweep(world(neck), 0.3 * rb + 0.7 * rn, head.o, rn, 1.5);
        let torso_chain = need_uv.then(|| {
            TubeChain::build(
                [at(0.), at(0.333), at(0.667), at(1.), world(neck)],
                [
                    ra + rh * 0.25 * shape.loaf,
                    rad(0.333) + rh * 0.35 * shape.loaf,
                    rad(0.667) + rh * 0.22 * shape.loaf,
                    rb,
                    0.3 * rb + 0.7 * rn,
                ],
                pelvis.x,
                Some([0., 0.28, 0.56, 0.82, 1.]),
            )
        });
        let patches = stamps(cat, &rig[1..3]);
        let neck_seam = match cat.style {
            Style::Columbia => 0.,
            Style::Classic => 0.34,
            _ => 0.87,
        };
        b.layer(4., neck_seam, |q| {
            let c = pattern(&patches, q, ink, scale);
            if let (Some(p_map), Some(chain)) = (painted, &torso_chain) {
                let (u, vc) = chain.map(q);
                p_map.sample(PaintSurface::Torso, u, vc, c)
            } else {
                c
            }
        });
        if cat.style == Style::Columbia {
            ornaments::hair(
                b, head, breast, pelvis, cat, p, time, tuck, shape, &self.flow,
            );
        }
        if cat.style == Style::Sesame && self.signature > 0.04 {
            b.current_tag = 255;
            ornaments::bowl(b, breast, self.signature);
        }
        let dummy_limb = || {
            TubeChain::build(
                [V::ZERO, V::Y, V::Y * 2., V::Y * 3.],
                [1.; 4],
                V::X,
                Some([0., 0.44, 0.84, 1.]),
            )
        };
        let mut limb_chains = [dummy_limb(), dummy_limb(), dummy_limb(), dummy_limb()];
        for (i, bone) in [Bone::Fl, Bone::Fr, Bone::Bl, Bone::Br]
            .into_iter()
            .enumerate()
        {
            let limb_surf = match i {
                0 => PaintSurface::Fl,
                1 => PaintSurface::Fr,
                2 => PaintSurface::Bl,
                _ => PaintSurface::Br,
            };
            let front = i < 2;
            let sx = if i % 2 == 0 { 1. } else { -1. };
            let gather = if front {
                seated * smooth(p.paws[i].y / 14.)
            } else {
                0.
            };
            let pads = if front {
                0.
            } else {
                seated * clamp(p.paw_curl[i] / -0.52)
            };
            let quarter = flank * flank;
            let root = if front {
                chest
                    + rz(
                        // Brace on the forelegs while the hind feet slide
                        // out. Keep the shoulders ahead of the round belly.
                        v(
                            sx * (8.8 + 2.0 * seated + 1.4 * gather),
                            -4.5,
                            0.5 + 10.8 * seated + 1.4 * gather,
                        ),
                        p.chest_roll,
                    )
            } else {
                hip + rz(v(sx * 9.5, -4.5, 0.), p.pelvis_roll)
            };
            // Fan the feet forward in profile while keeping the knees tucked.
            let spread = v(2.1 * sx, 0., 5.4) * (pads * quarter);
            let foot = p.paws[i] + V::Y * (4.8 * cat.paw) + spread;
            let long = 1. + 0.67 * (cat.height - 1.);
            let joint = if front {
                knee(root, foot, 10.5 * long, 10.5 * long, -1.)
            } else {
                knee(root, foot, 11.5 * long, 11. * long, 1.)
            };
            let joint = if front {
                joint.lerp(root.lerp(foot, 0.5) + v(sx * 0.35, -0.5, 2.5), seated)
            } else {
                joint.lerp(v(15.9 * sx, 10.5, 5.), pads)
            };
            let stride = shape.standing * shape.profile;
            let mid_leg = root.lerp(foot, 0.51) + v(0., 0., if front { -1.2 } else { 2.4 });
            let folded = if front {
                v(sx * 11.35, 8.2, 17.8)
            } else {
                v(sx * 10., 12., -11.)
            };
            let joint = joint.lerp(mid_leg, stride * 0.54).lerp(folded, shape.loaf);
            // Fold the elbows and hocks round the outer arc, leaving the
            // paws pointing towards each other. A straight reach solver
            // otherwise locks out the legs on a larger ball.
            let joint = if let Some(grip) = held {
                let r = grip.radius;
                let bend = v(
                    sx * 0.63 * r,
                    pivot + 0.22 * r,
                    if front { 0.84 * r } else { -0.86 * r },
                );
                joint.lerp(bend, grip.grip)
            } else {
                joint
            };
            let mut joint = world(joint);
            let mut paw = Frame::new(world(foot), |q| {
                let toe = rx(rz(q, -sx * 0.33 * pads), p.paw_curl[i] * 0.85);
                rotation(if front && shape.loaf > 0. {
                    ry(toe, -sx * 0.56 * shape.loaf)
                } else if pads > 0. {
                    ry(toe, sx * 0.54 * pads * quarter)
                } else {
                    toe
                })
            });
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
                // Correct foreshortening only during the backswing. The
                // arm swings to the outside of the cheek, then folds
                // toward the target with the shoulder still attached.
                if let Some(hit) = self.strike
                    && hit.mask & (1 << i) != 0
                    && hit.windup > 0.
                {
                    let (sn, cs) = heading.sin_cos();
                    let profile = smooth((sn.abs() - 0.79) / 0.20);
                    let side = (sx * cs / 0.53).clamp(-1., 1.) * (1. - profile) + sn * profile;
                    let root = world(root);
                    let extent = cat.head[0] * (1.76 - 0.35 * profile);
                    // In profile the airborne shoulder is hidden by the
                    // cheek. Let the elbow sweep underneath it, with the
                    // wrist curling up beyond the muzzle.
                    let bound = profile * smooth(self.lift / 17.);
                    let span = 42. + 6. * bound;
                    let x = (head.o.x + side * (extent + 5. * bound))
                        .clamp(root.x - span, root.x + span);
                    let y = head.o.y + 4. - 19. * profile - 4. * bound;
                    let arc = 4. * hit.reach * (1. - hit.reach);
                    let tip = v(x + 7. * side * arc, y, head.o.z - 6.);
                    let raised = tip - paw.z * toe.z;
                    let bend = root.lerp(raised, 0.52) + v(side * 3., -5. - 11. * bound, 2.);
                    paw.o = paw.o.lerp(raised, hit.windup);
                    joint = joint.lerp(bend, hit.windup);
                }
                let contact = self.strike.map(|mut hit| {
                    if let Some(held) = held {
                        // Release the screen-space wrist constraint when
                        // all four paws have locked onto the moving sphere.
                        hit.reach *= 1. - held.grip;
                    }
                    if hit.mask & (1 << i) == 0 {
                        hit.reach *= hit.partner;
                    }
                    if hit.partner > 0. {
                        hit.mask = 3;
                    }
                    hit
                });
                if let Some(hit) = contact
                    && hit.reach > 0.
                {
                    let root = world(root);
                    let target = hit.target + hit.pad_offset * sx;
                    let mut goal = v(
                        (target.x / out as f32 - 0.5) * span,
                        ground - target.y * span / out as f32,
                        (root.z + 9.).max(head.o.z + cat.head[2] + 5.) * hit.up
                            + (root.z + 9.) * (1. - hit.up),
                    );
                    // Ball contact cannot lengthen an arm. For a remote
                    // target leave the remaining gap for the next step.
                    if self.paw_support > 0. && hit.raised.is_none() {
                        let delta = goal - root;
                        let span = delta.x.hypot(delta.y);
                        let reach = 26. * long + 4. * cat.paw;
                        if span > reach {
                            let amount = 1. - self.paw_support * (1. - reach / span);
                            goal.x = root.x + delta.x * amount;
                            goal.y = root.y + delta.y * amount;
                        }
                    }
                    if self.drag_view > 0. && hit.raised.is_none() && self.paw_support == 0. {
                        // Rest each pad on the same desk plane as its shadow.
                        let depth = (4.8 * cat.paw - (goal.y - shift.y) * pitch_c) / pitch_s;
                        goal.z = depth.clamp(root.z - 48., root.z + 48.);
                    }
                    let (aim, toward, bend) = if let Some(dir) = hit.raised {
                        let direction = if dir == 0. { sx * facing.signum() } else { dir };
                        let paired = hit.mask == 3 && dir != 0.;
                        let shoulder = if paired {
                            breast.o - v(0., 4.5, 0.)
                        } else {
                            root
                        };
                        let (mut aim, tip, mut elbow) = raised_paw(
                            cat,
                            shoulder,
                            head.o,
                            goal,
                            direction,
                            hit.reach,
                            paw.pos(toe),
                        );
                        if paired {
                            let spread = v(dir * 0.44, -0.90, 0.35) * (sx * cat.paw * 5.5);
                            aim += spread * hit.reach;
                            elbow += spread * 0.72;
                        }
                        (aim, tip, Some(elbow))
                    } else {
                        (
                            paw.pos(toe).lerp(goal, hit.reach),
                            (goal - root).normalize_or_zero(),
                            None,
                        )
                    };
                    let mut z = paw
                        .z
                        .lerp(toward, 0.89 * hit.reach * hit.up)
                        .normalize_or_zero();
                    if z.length_squared() < 0.5 {
                        z = paw.z;
                    }
                    let ref_x = if paw.x.dot(z).abs() > 0.96 {
                        paw.y
                    } else {
                        paw.x
                    };
                    let mut x = (ref_x - z * ref_x.dot(z)).normalize_or_zero();
                    if x.length_squared() < 0.5 {
                        let fallback = if z.x.abs() < 0.9 { V::X } else { V::Y };
                        x = (fallback - z * fallback.dot(z)).normalize_or_zero();
                    }
                    paw = Frame {
                        o: aim - z * toe.z,
                        x,
                        y: z.cross(x),
                        z,
                    };
                    let side = if hit.mask == 3 {
                        sx * facing.signum()
                    } else if (goal.x - head.o.x).abs() > 1. {
                        (goal.x - head.o.x).signum()
                    } else {
                        sx
                    };
                    let elbow = bend.unwrap_or_else(|| {
                        root.lerp(paw.o, 0.54) + v(side * 9.4, -1.8, 5.) * hit.up
                    });
                    // Rest the near wrist over the curve of the ball while
                    // letting the elbow hang slightly below the wrist.
                    let bend = v(side * 1.6, -5.2, 1.5) * self.paw_support;
                    joint = joint.lerp(elbow + bend, hit.reach);
                }
                // Keep the outer pad in view without moving the body. At
                // impact the ground paw uses the original pointer inset.
                if let Some(hit) = contact
                    && hit.mask & (1 << i) != 0
                {
                    let pad = if hit.raised.is_some() {
                        hit.reach
                    } else {
                        hit.windup
                    };
                    if pad > 0. {
                        let radius = (2.65 + 3.7 * pad) * cat.paw;
                        let (lo, hi) = (hit.edges.0 + radius, hit.edges.1 - radius);
                        if lo < hi {
                            let x = paw.pos(toe).x;
                            let correction = x.clamp(lo, hi) - x;
                            paw.o.x += correction;
                            joint.x += correction * 0.55;
                        }
                    }
                }
            }
            let rt = cat.leg
                * (1. - 0.17 * airborne)
                * if front {
                    7.4 - 0.68 * gather - 0.58 * stride
                } else {
                    10.3 + 1.7 * vertical - 1.95 * stride
                };
            let rj = cat.leg
                * (1. - 0.14 * airborne)
                * if cat.style == Style::Sesame {
                    7.75
                } else if front {
                    6.2 - 0.57 * stride + 0.45 * shape.loaf - 0.33 * gather
                } else {
                    7.97 + 1.1 * vertical - 1.78 * stride
                };
            let rp =
                (5.1 + 0.20 * pads + 0.19 * gather - 0.53 * stride + 0.32 * shape.loaf) * cat.paw;
            let rp_tip = (4.7 - 0.36 * stride) * cat.paw;
            b.current_tag = limb_surf.index() as u8;
            let mut shoulder = world(root);
            if let Some(s) = sphere
                && front
            {
                let axes = Frame {
                    o: shoulder,
                    x: rotation(V::X) * sx,
                    y: rotation(V::Y),
                    z: rotation(V::Z),
                };
                let arm = s.foreleg(shoulder, joint, paw, axes, v(rt, rj, rp), 21. * long);
                shoulder = arm[0];
                joint = arm[4];
                paw.o = arm[8];
                let normal = (paw.o - s.center).normalize_or_zero();
                let tangent = (normal * normal.dot(axes.z) - axes.z).normalize_or_zero();
                let z = paw.z.lerp(tangent, s.load).normalize_or_zero();
                let x = paw.y.lerp(normal, s.load).cross(z).normalize_or_zero();
                if x.length_squared() > 0.5 {
                    paw = Frame {
                        o: paw.o,
                        x,
                        y: z.cross(x),
                        z,
                    };
                }
                let radius = |i: usize| {
                    if i <= 4 {
                        rt + (rj - rt) * i as f32 / 4.
                    } else {
                        rj + (rp - rj) * (i - 4) as f32 / 4.
                    }
                };
                for j in 0..8 {
                    b.sweep(arm[j], radius(j), arm[j + 1], radius(j + 1), 1.5);
                }
            } else {
                b.sweep(shoulder, rt, joint, rj, 1.5);
                b.sweep(joint, rj, paw.o, rp, 1.5);
            }
            if front {
                let grip = paw.pos(v(0., 0., 3.6) * cat.paw);
                self.forepaws[i] = (
                    out as f32 * (0.5 + grip.x / span),
                    out as f32 * (ground - grip.y) / span,
                );
            }
            rig.push((bone, paw));
            let tip = paw.pos(v(0., -0.5, 4.4 - 1.55 * stride - 0.86 * shape.loaf) * cat.paw);
            b.sweep(paw.o, rp, tip, rp_tip, 1.5);
            let limb_chain = need_uv.then(|| {
                let chain = TubeChain::build(
                    [shoulder, joint, paw.o, tip],
                    [rt, rj, rp, rp_tip],
                    rotation(V::X),
                    Some([0., 0.44, 0.84, 1.]),
                );
                limb_chains[i] = chain.clone();
                chain
            });
            let patches = stamps(cat, &[(bone, paw)]);
            let wrist = Frame { o: tip, ..breast };
            let wrap = if cat.style == Style::Sesame && i == 0 {
                skins::ArmWrap::new(paw.o, joint, rp, rj, rotation(V::X))
            } else {
                None
            };
            b.layer_with_distance(
                (4.6 - 3.5 * tuck - 3.7 * shape.loaf - 3.6 * gather).max(0.4),
                if cat.style == Style::Classic {
                    0.23
                } else {
                    0.73 - 0.48 * gather
                },
                |q, edge| {
                    let base = if let Some(s) = cat.socks {
                        mix(ink, s.0, 0.5 + (4.25 * cat.paw - paw.local(q).y) * scale)
                    } else {
                        ink
                    };
                    let apply_limb_paint = |col: u32| -> u32 {
                        if let (Some(p_map), Some(chain)) = (painted, &limb_chain) {
                            let (u, vc) = chain.map(q);
                            p_map.sample(limb_surf, u, vc, col)
                        } else {
                            col
                        }
                    };
                    if cat.style == Style::Columbia {
                        let far = smooth(-sx * rotation(V::X).z * 1.5);
                        let mut fur = mix(base, 0xe5bfae, 0.48 * stride * far);
                        // A single warm fill keeps the near foreleg legible
                        // when it crosses the belly in a side view.
                        let warmth = if front { 0.13 } else { 0.09 };
                        fur = mix(fur, 0xe8bda6, (warmth + 0.30 * far) * seated * quarter);
                        if front && seated > 0. {
                            fur = crate::columbia::hanging_paw(
                                fur,
                                edge,
                                wrist.local(q),
                                seated,
                                gather,
                                scale,
                            );
                        }
                        if front && shape.loaf > 0. {
                            let local = pelvis.local(q) - pelvis.local(paw.o);
                            fur = crate::columbia::folded_paw(
                                fur,
                                local / cat.paw,
                                sx,
                                shape.loaf,
                                scale,
                            );
                        }
                        return crate::columbia::toes(
                            paw.local(q),
                            apply_limb_paint(pattern(&patches, q, fur, scale)),
                            cat.paw,
                            pads,
                            scale,
                        );
                    }
                    let fur = apply_limb_paint(pattern(&patches, q, base, scale));
                    wrap.as_ref().map_or(fur, |band| band.paint(q, fur, scale))
                },
            );
        }
        let mut start = hip + v(0., 2. - 4. * tuck, -11.5 + 5. * tuck);
        start.z -= 3.6 * shape.standing * shape.profile;
        let origin = start;
        let mut curve = [start; tail::SEGMENTS + 1];
        let mut plume = start;
        let resting = self.signature;

        let [length, root, tip] = cat.tail;
        let length = length * (1. + airborne * 0.13);
        let rad = |u: f32| root + (tip - root) * u.powf(0.88);
        let tail_radius = |u: f32| rad(u).max(0.1);
        let step = 1. / tail::SEGMENTS as f32;
        for j in 0..tail::SEGMENTS {
            let t = j as f32 * step;
            let u = t + step;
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
            next.y = next
                .y
                .max(tail_radius(u).max(2.6) - 40. * tuck - lift.max(0.));
            let mut placed = next;
            if columbia {
                let profile = smooth((flank.abs() - 0.26) / 0.67);
                plume += self.flow.tail_step(u, profile, length);
                placed = placed.lerp(
                    plume,
                    shape.standing * (1. - smooth((self.drag_view - 0.52) / 0.30)),
                );
                if shape.loaf > 0. {
                    // Wrap the tail around the flank and rest its tip by the belly.
                    let t = u * 2.31;
                    let arc = v(
                        23.2 * t.sin(),
                        0.95 * (t * 2. + time).sin(),
                        22. * (1. - t.cos()) - 4. * (u * std::f32::consts::PI).sin(),
                    );
                    let mut tucked = origin + arc * (length / 47.);
                    tucked.y =
                        (origin.y - 14.5 * smooth(u * 2.5) + arc.y + 2.2 * smooth((u - 0.8) * 5.))
                            .max(tail_radius(u));
                    placed = placed.lerp(tucked, shape.loaf);
                }
            }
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
                    Style::Columbia => (
                        v(20., 7., -31.),
                        v(28., 5., -25.),
                        v(
                            35. + 2. * (time * 1.8).sin(),
                            10. + 2. * (time * 2.1).sin(),
                            -21.,
                        ),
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
            curve[j + 1] = placed;
            start = next;
        }
        let rest = resting.max(shape.loaf).max(smooth((20. - hip.y) / 7.));
        let mut sweep = None;
        if let Some((offset, phase)) = self.sleep_flick {
            self.tail.swishing();
            let target = v(offset.x / zoom, -offset.y / zoom, head.o.z);
            let reach = curve
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).length())
                .sum();
            let delta = tail::sweep(
                world(origin),
                world((hip + chest) * 0.5),
                target,
                reach,
                phase,
            );
            let axes = [rotation(V::X), rotation(V::Y), rotation(V::Z)];
            tail::flick(&mut curve, delta, phase, axes, columbia);
            sweep = Some((curve, phase));
        }
        self.tail
            .follow(&mut curve, yaw, tuck, rest, [root, tip], self.lift);
        if let Some((guide, phase)) = sweep {
            tail::follow_through(&mut curve, &guide, phase);
        }
        if let Some(pass) = passage
            && pass.thread > 0.
        {
            tail::thread(&mut curve, pass.pitch, pass.thread, pass.release);
        }
        let mut knots = curve.map(world);
        if pointer && self.sleep_flick.is_none() && self.passage.is_none() {
            tail::clear_wall(&mut knots, self.tail.wall, span);
        }
        let mut visible = knots;
        if let Some((_, phase)) = self.sleep_flick {
            // Drape the visible stroke over the fur in the depth buffer.
            // Keep the solved centreline and its ground shadow unchanged.
            let touch = smooth((phase - 0.10) / 0.26) * smooth((0.82 - phase) / 0.21);
            for (index, knot) in visible.iter_mut().enumerate().skip(1) {
                let u = index as f32 * step;
                if let Some(z) = b.surface_depth(knot.x, knot.y) {
                    knot.z +=
                        (z + 0.35 * tail_radius(u) - knot.z).max(0.) * touch * smooth(u / 0.40);
                }
            }
        }
        b.current_tag = PaintSurface::Tail.index() as u8;
        if length > 0.1 {
            for (j, pair) in visible.windows(2).enumerate() {
                let t = j as f32 * step;
                b.sweep(pair[0], tail_radius(t), pair[1], tail_radius(t + step), 0.2);
            }
        }
        let tail_chain = need_uv.then(|| {
            let mut radii = [0.; tail::SEGMENTS + 1];
            let mut marks = [0.; tail::SEGMENTS + 1];
            for j in 0..=tail::SEGMENTS {
                let u = j as f32 * step;
                radii[j] = tail_radius(u);
                marks[j] = u;
            }
            TubeChain::build(visible, radii, pelvis.x, Some(marks))
        });
        let end = visible[tail::SEGMENTS];
        let join = visible[12];
        let mut axis = (end - visible[tail::SEGMENTS - 1]).normalize_or_zero();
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
            o: end,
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
            for (segment, ends) in strips.iter_mut().zip(visible.windows(2).rev()) {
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
        let swipe_edge = self.sleep_flick.map_or(0., |(_, t)| {
            smooth((t - 0.12) / 0.20) * smooth((0.84 - t) / 0.25)
        });
        b.layer_with_distance(
            4.,
            if cat.style == Style::Classic {
                0.36
            } else {
                0.85
            },
            |q, distance| {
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
                let base = mix(base, 0xe7bca7, shape.loaf * 0.12);
                let ringed = skins::tail(cat, local, pattern(&patches, q, base, scale), scale);
                let color = if let (Some(p_map), Some(chain)) = (painted, &tail_chain) {
                    let (u, vc) = chain.map(q);
                    p_map.sample(PaintSurface::Tail, u, vc, ringed)
                } else {
                    ringed
                };
                // Keep the moving edge legible over an identically dyed flank.
                let rim = if cat.style == Style::Black {
                    0.63
                } else {
                    0.27
                };
                mix(
                    color,
                    cat.edge.0,
                    swipe_edge * rim * smooth((distance + 1.4) * scale),
                )
            },
        );
        b.current_tag = 255;
        if !self.hide_parts {
            for part in &cat.parts {
                if let Some((_, f)) = rig.iter().find(|(bone, _)| *bone == part.bone) {
                    b.ellipsoid(attach(*f, part), tr(part.r));
                    b.layer(0.42, 0., |_| part.color.0);
                }
            }
        }
        // Keep a small contact shadow under Columbia, with no cast shadow
        // sweeping over the desktop when the head or the tail moves.
        let alpha = (if columbia { 0.045 } else { 0.16 }) * p.shadow_alpha;
        if pointer {
            let shadow = &mut self.shadow;
            let s = out as f32 / span;
            let air = self.flight;
            let up = smooth((p.head.y - 20.) / 20.);
            let drop = 2. - up * 3. + 10. * air;
            let size =
                p.shadow_scale * (1. - air * 0.21 - 0.055 * up) * if columbia { 0.83 } else { 1. };
            let opacity = self.shadow_amount * (1. - air * 0.21);
            shadow.reset(
                out,
                s,
                (
                    out as f32 * 0.5 + subpixel.x,
                    (ground + drop) * s + subpixel.y,
                ),
                shift.y,
                (pitch_s, pitch_c),
                size,
                255. * alpha * opacity,
            );
            shadow.cast(world(hip), ra + 4., 1.);
            shadow.cast(at(0.5), rm + 4., 1.);
            shadow.cast(world(chest), rb + 4., 1.);
            if !columbia {
                shadow.cast(head.o, cat.head[0] * 1.04, 0.81);
            }
            for frame in rig.iter().filter_map(|(bone, frame)| {
                matches!(bone, Bone::Fl | Bone::Fr | Bone::Bl | Bone::Br).then_some(frame)
            }) {
                shadow.cast(frame.o, 8.6 * cat.paw, 1.);
            }
            if length > 0.1 && !columbia {
                for (i, &point) in knots.iter().enumerate() {
                    shadow.cast(point, tail_radius(i as f32 / 16.) + 1.65, 0.68);
                }
            }
        }
        let wide = 29. * p.shadow_scale * (1. + 0.36 * yaw.sin().abs());
        b.finish_into(
            pixels,
            out,
            cat.edge.0,
            [
                wide,
                10.8 * p.shadow_scale,
                if pointer { 0. } else { alpha },
            ],
            mark.then(|| hotspot(out, marker_yaw)),
            shift,
        );
        if !capture_geometry {
            return None;
        }
        let torso = torso_chain.unwrap();
        let tail = tail_chain.unwrap();
        let hair = columbia.then(|| {
            (
                Frame {
                    o: head.pos(v(0., -6., -4.)),
                    ..head
                },
                v(cat.head[0] * 1.55, cat.head[1] * 1.75, cat.head[2] * 1.55),
            )
        });
        let mirror_plane = (world(V::ZERO), rotation(V::X).normalize_or_zero());
        let mut picks = vec![PickPixel::default(); out * out];
        for oy in 0..out {
            for ox in 0..out {
                if let Some((tag, pos)) = b.sample_pick(out, ox, oy)
                    && let Some(surface) = PaintSurface::from_index(tag as usize)
                {
                    let ((u, vc), normal) = match surface {
                        PaintSurface::Head => {
                            let uv = map_ellipsoid(head, head_radii, pos);
                            (uv, unmap_ellipsoid(head, head_radii, uv.0, uv.1).1)
                        }
                        PaintSurface::EarL => {
                            let uv = map_ellipsoid(ear_geoms[0].0, ear_geoms[0].1, pos);
                            (
                                uv,
                                unmap_ellipsoid(ear_geoms[0].0, ear_geoms[0].1, uv.0, uv.1).1,
                            )
                        }
                        PaintSurface::EarR => {
                            let uv = map_ellipsoid(ear_geoms[1].0, ear_geoms[1].1, pos);
                            (
                                uv,
                                unmap_ellipsoid(ear_geoms[1].0, ear_geoms[1].1, uv.0, uv.1).1,
                            )
                        }
                        PaintSurface::Hair => {
                            let (hf, hr) = hair.unwrap_or((head, head_radii));
                            let uv = map_ellipsoid(hf, hr, pos);
                            (uv, unmap_ellipsoid(hf, hr, uv.0, uv.1).1)
                        }
                        PaintSurface::Torso => {
                            let uv = torso.map(pos);
                            (uv, torso.unmap(uv.0, uv.1).1)
                        }
                        PaintSurface::Fl => {
                            let uv = limb_chains[0].map(pos);
                            (uv, limb_chains[0].unmap(uv.0, uv.1).1)
                        }
                        PaintSurface::Fr => {
                            let uv = limb_chains[1].map(pos);
                            (uv, limb_chains[1].unmap(uv.0, uv.1).1)
                        }
                        PaintSurface::Bl => {
                            let uv = limb_chains[2].map(pos);
                            (uv, limb_chains[2].unmap(uv.0, uv.1).1)
                        }
                        PaintSurface::Br => {
                            let uv = limb_chains[3].map(pos);
                            (uv, limb_chains[3].unmap(uv.0, uv.1).1)
                        }
                        PaintSurface::Tail => {
                            let uv = tail.map(pos);
                            (uv, tail.unmap(uv.0, uv.1).1)
                        }
                    };
                    picks[oy * out + ox] = PickPixel {
                        surface: Some(surface),
                        u,
                        v: vc,
                        pos,
                        normal,
                    };
                }
            }
        }
        Some(PoseGeometry {
            out,
            head: (head, head_radii),
            ears: ear_geoms,
            hair,
            torso,
            limbs: limb_chains,
            tail,
            mirror_plane,
            picks,
        })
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
    fn local_compression_changes_the_outline_without_moving_the_contact_points() {
        for json in [
            include_str!("../cats/01-Black.json"),
            include_str!("../cats/02-Columbia.json"),
            include_str!("../cats/03-Sesame.json"),
        ] {
            let cat = cat::parse(json).unwrap();
            for yaw in [0., 0.79, 1.57, std::f32::consts::PI] {
                let mut render = Renderer::new();
                let mut p = pose::stand();
                let rest = render.draw(&cat, &p, yaw, 0., 0., 304, true, false);
                let planted = render.forepaws;
                for load in [0.8, -0.4] {
                    p.chest_load = load;
                    let frame = render.draw(&cat, &p, yaw, 0., 0., 304, true, false);
                    assert_eq!(render.forepaws, planted);
                    assert!(frame.iter().zip(&rest).filter(|(a, b)| a != b).count() > 40);
                }
            }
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
