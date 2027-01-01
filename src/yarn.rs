// SPDX-License-Identifier: AGPL-3.0-only
//! A rolling sphere with wrapped yarn and a small editable longitude/latitude
//! texture. The same surface sampler drives the editor and both desktop hosts.
mod contact;
mod strand;
use crate::{
    cat::Ink,
    fx,
    motion::Rotation,
    paint,
    pose::{Vec2, Vec3, vec2, vec3},
    raster::{mix, smooth},
    settings::Settings,
};
pub(crate) use contact::Contact;
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

const W: usize = 128;
const H: usize = 64;
const BYTES: usize = W * H * 4;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(crate) struct Layer {
    pub pixels: String,
    visible: bool,
    opacity: f32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Style {
    #[default]
    Yarn,
    Tennis,
    Soccer,
    Star,
}
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub(crate) struct ToySlot {
    pub style: Style,
    pub size: f32,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Design {
    pub style: Style,
    pub opacity: u8,
    pub size: f32,
    pub base: Ink,
    pub thread: Ink,
    turns: f32,
    pub tail: bool,
    layers: Vec<Layer>,
}
impl Default for Design {
    fn default() -> Self {
        Self {
            style: Style::Yarn,
            opacity: 100,
            size: 20.,
            base: Ink(0xefbd48),
            thread: Ink(0xa76b15),
            turns: 10.,
            tail: true,
            layers: vec![],
        }
    }
}
impl Design {
    // The configured size is a diameter in percent of the logical canvas.
    pub(crate) fn radius(&self, points: f32) -> f32 {
        points * self.size / 200.
    }

    pub(crate) fn preset(&self, style: Style) -> Self {
        if self.style == style {
            return self.clone();
        }
        let mut d = Self {
            style,
            size: self.size,
            opacity: self.opacity,
            tail: self.tail,
            ..Self::default()
        };
        match style {
            Style::Tennis => {
                d.base = Ink(0xc5db39);
                d.thread = Ink(0xfffdeb);
            }
            Style::Soccer => {
                d.base = Ink(0xf8f8f1);
                d.thread = Ink(0x21242b);
            }
            Style::Star => {
                d.base = Ink(0xe4473d);
                d.thread = Ink(0xfff6df);
            }
            Style::Yarn => {}
        }
        d
    }
    pub(crate) fn validate(&mut self) {
        self.opacity = self.opacity.clamp(10, 100);
        self.size = self.size.clamp(12., 30.);
        self.turns = self.turns.clamp(6., 16.);
        self.layers.truncate(4);
        self.layers.retain_mut(|l| {
            l.opacity = l.opacity.clamp(0., 1.);
            l.pixels.is_empty()
                || l.pixels.len() == BYTES.div_ceil(3) * 4
                    && paint::base64_decode(&l.pixels).is_ok_and(|data| data.len() == BYTES)
        });
    }

    fn flatten(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for layer in self
            .layers
            .iter()
            .filter(|l| l.visible && l.opacity > 0. && !l.pixels.is_empty())
        {
            let Ok(bytes) = paint::base64_decode(&layer.pixels) else {
                continue;
            };
            if bytes.len() != BYTES {
                continue;
            }
            out.resize(W * H, 0);
            for (d, c) in out.iter_mut().zip(bytes.chunks_exact(4)) {
                *d = paint::blend_straight(
                    *d,
                    u32::from_be_bytes([0, c[0], c[1], c[2]]),
                    c[3] as f32 / 255. * layer.opacity,
                );
            }
        }
        out
    }
}

impl Settings {
    pub(crate) fn selected_toy(&self) -> ToySlot {
        ToySlot {
            style: self.toy_style.unwrap_or(self.yarn_model.style),
            size: self.toy_size,
        }
    }

    pub(crate) fn placed_toy(&self, index: usize) -> ToySlot {
        let mut slot = self
            .toy_slots
            .get(index)
            .copied()
            .unwrap_or_else(|| self.selected_toy());
        if self.toy_mixed {
            slot.style = [Style::Yarn, Style::Tennis, Style::Soccer, Style::Star][index % 4];
        }
        slot
    }

    pub(crate) fn set_toy_count(&mut self, next: u8) {
        let next = next.min(24);
        if !self.toys_enabled || next == 0 {
            self.toy_slots.clear();
        }
        self.toy_slots.resize(next as usize, self.selected_toy());
        self.toys_enabled = next != 0;
        self.toy_count = next.max(1);
    }

    pub(crate) fn largest_toy(&self) -> f32 {
        (0..self.toy_count as usize)
            .map(|i| self.placed_toy(i).size)
            .fold(0., f32::max)
    }

    pub(crate) fn toy_design(&self) -> Design {
        let mut model = self.yarn_model.preset(self.selected_toy().style);
        model.size = self.toy_size;
        model
    }

    pub(crate) fn attached(&self) -> bool {
        self.cursor_mode && self.follow_enabled && self.pet_visible
    }
    pub(crate) fn yarn(&self) -> bool {
        self.cursor == "yarn" && self.follow_enabled && self.pet_visible
    }
    pub(crate) fn radius(&self, points: f32) -> f32 {
        if self.yarn() {
            self.yarn_model.radius(points)
        } else {
            self.cursor_radius.min(0.16 * points)
        }
    }
    pub(crate) fn collision(&self, points: f32) -> f32 {
        if !self.follow_enabled || !self.pet_visible {
            return 0.;
        }
        let enabled = if self.yarn() {
            self.yarn_collision
        } else {
            self.cursor_collision
        };
        if enabled { self.radius(points) } else { 0. }
    }
}

// Unwrap the visible normal in the same coordinate convention as the editor.
// Wrap the east/west seam and clamp the poles. Sample premultiplied colours so
// erased texels cannot add a dark fringe to fine painted marks.
fn texture_at(map: &[u32], q: Vec3, base: u32) -> u32 {
    if map.is_empty() {
        return base;
    }
    let x = (0.5 + q.x.atan2(q.z) / TAU) * W as f32 - 0.5;
    let y = (0.5 + q.y.clamp(-1., 1.).asin() / PI) * H as f32 - 0.5;
    let mut alpha = 0.;
    let mut channels = [0.; 3];
    for j in 0..2 {
        for i in 0..2 {
            let u = x.floor() as i32 + i;
            let v = y.floor() as i32 + j;
            let c = map[v.clamp(0, H as i32 - 1) as usize * W + u.rem_euclid(W as i32) as usize];
            let wt =
                (1. - (u as f32 - x).abs()) * (1. - (v as f32 - y).abs()) * (c >> 24) as f32 / 255.;
            for (k, val) in channels.iter_mut().enumerate() {
                *val += ((c >> (8 * k)) & 255) as f32 * wt;
            }
            alpha += wt;
        }
    }
    let mut rgb = 0;
    for (i, component) in channels.iter().enumerate() {
        let ch = component + ((base >> (8 * i)) & 255) as f32 * (1. - alpha);
        rgb |= (ch.round().clamp(0., 255.) as u32) << (8 * i);
    }
    rgb
}

// Planes of a truncated icosahedron. The closest face is either a
// pentagon or a hexagon. A narrow valley separates neighbouring panels.
fn soccer(q: Vec3, r: f32) -> (f32, f32) {
    let (x, y, z) = (q.x.abs(), q.y.abs(), q.z.abs());
    let phi = 1.618_034;
    let pent = (x + phi * y).max(y + phi * z).max(z + phi * x) * 3. / (2. * (1. + phi * phi) + phi);
    let hex = [
        x + y + z,
        x + y + z - 2. * x.min(y).min(z),
        x / phi + phi * z,
        phi * x + y / phi,
        phi * y + z / phi,
    ];
    let mut hi = 0f32;
    let mut runner = 0f32;
    for h in hex {
        let v = h / (1. + phi);
        runner = runner.max(v.min(hi));
        hi = hi.max(v);
    }
    (
        smooth(0.5 + (pent - hi) * r * 1.7),
        smooth(1. - (hi - runner) * r * 1.4) * 0.42,
    )
}

// A curved brass seam and a four-point enamel clasp, in object space so
// rolling a desktop toy turns the decoration along with its shell.
fn star_shell(model: &Design, q: Vec3, r: f32) -> u32 {
    let seam = q.y + 0.13 * q.x - 0.14 * q.z;
    let mut color = mix(model.base.0, model.thread.0, smooth(0.5 + seam * r));
    color = mix(color, 0x723637, smooth(0.5 + (0.093 - seam.abs()) * r));
    color = mix(color, 0xf4b346, smooth(0.5 + (0.042 - seam.abs()) * r));
    if q.z > 0.65 {
        let x = q.x.abs();
        let y = (q.y - 0.12).abs();
        let d = x.max(y) + 1.8 * x.min(y);
        color = mix(color, 0x73383b, smooth(0.5 + (0.43 - d) * r * 0.6));
        color = mix(color, 0xffbb38, smooth(0.5 + (0.33 - d) * r * 0.6));
        color = mix(color, 0xfff4b0, smooth(0.5 + (0.16 - d) * r * 0.6));
    }
    color
}

fn surface(model: &Design, map: &[u32], rot: Rotation, normal: Vec3, r: f32) -> u32 {
    let q = rot.rotate(normal);
    if model.style != Style::Yarn {
        let light = (0.86 * normal.z - 0.31 * normal.x - 0.38 * normal.y).clamp(-1., 1.);
        let stripe = match model.style {
            Style::Tennis => {
                let seam = (q.y - 0.72 * (q.x * q.x - q.z * q.z)).abs();
                smooth(0.5 + (0.083 - seam) * r * 0.95)
            }
            Style::Soccer => {
                let (panel, line) = soccer(q, r);
                panel.max(line)
            }
            _ => 0.,
        };
        let shell = if model.style == Style::Star {
            star_shell(model, q, r)
        } else {
            mix(model.base.0, model.thread.0, stripe)
        };
        let raw = texture_at(map, q, shell);
        let shaded = mix(raw, 0x1a1622, 0.24 * (1. - light).max(0.));
        return mix(shaded, 0xffffff, 0.12 * light.max(0.).powi(4));
    }
    // Three overlapping wraps on the same sphere. A strand curves over
    // the back and meets itself, so reversing the motion unwinds it.
    let a = 0.95 * q.x - 0.20 * q.y + 0.24 * q.z;
    let b = 0.36 * q.x + 0.87 * q.y - 0.32 * q.z;
    let c = 0.64 * q.x - 0.69 * q.y + 0.33 * q.z;
    let (axis, border) = if a.abs() < 0.39 {
        (a, 0.39 - a.abs())
    } else if c > 0.56 {
        (0.71 * q.x + 0.69 * q.y, c - 0.56)
    } else {
        (b, (a.abs() - 0.39).min(0.56 - c))
    };
    let turns = model.turns;
    let wave = (axis.clamp(-0.995, 0.995).asin() * turns * PI + 0.34 * q.z).cos();
    let line = smooth((wave - 0.18) * 1.6).max(smooth(1. - border * r / 1.25));
    let light = 0.76 * normal.z - 0.40 * normal.y - 0.21 * normal.x;
    let dyed = texture_at(map, q, model.base.0);
    let warm = mix(
        dyed,
        0xffffff,
        (0.09 * light + 0.09 * (-wave).max(0.)).max(0.),
    );
    let yarn = mix(
        warm,
        model.thread.0,
        0.72 * line * (r / turns).clamp(0.45, 1.),
    );
    // Give all wraps a common, camera-stable light and a shaded underside.
    let shade = (0.19 * (1. - light) + 0.14 * normal.y.max(0.).powi(2)).clamp(0., 0.40);
    mix(
        mix(yarn, 0x321907, shade),
        0xffefba,
        0.10 * light.max(0.).powi(5),
    )
}

fn rim_width(r: f32) -> f32 {
    (r * 0.065).clamp(0.8, 4.)
}

fn sphere(
    buf: &mut [u32],
    n: usize,
    neighbors: &[(Vec2, f32)],
    r: f32,
    model: &Design,
    map: &[u32],
    rotation: Rotation,
) {
    let center = Vec2::splat(n as f32 * 0.5);
    let rim = rim_width(r);
    let end = r + rim + 1.;
    for y in ((center.y - end).max(0.) as usize)..((center.y + end).ceil() as usize).min(n) {
        for x in ((center.x - end).max(0.) as usize)..((center.x + end).ceil() as usize).min(n) {
            let delta = vec2(x as f32 + 0.5, y as f32 + 0.5) - center;
            let d = delta.length();
            if d > end {
                continue;
            }
            let p = &mut buf[y * n + x];
            // A shared edge belongs to neither outline. Measure the space
            // left for both strokes along the arc, including tangencies.
            let exposed = if d < r - rim {
                1.
            } else {
                neighbors.iter().fold(1_f32, |k, &(offset, other)| {
                    let gap = (delta - offset).length() - other + d - r;
                    k.min(smooth(gap / (rim + rim_width(other))))
                })
            };
            fx::over(p, 0xfff9df, exposed * (r + rim + 0.5 - d).clamp(0., 1.));
            if d > r + 0.5 {
                continue;
            }
            let xy = delta / d.max(r);
            let z = (1. - xy.length_squared()).max(0.).sqrt();
            let mut color = surface(model, map, rotation, vec3(xy.x, xy.y, z), r);
            let edge = if model.style == Style::Yarn {
                model.thread.0
            } else {
                0x373331
            };
            color = mix(color, edge, exposed * 0.65 * smooth(1. - (r - d) / rim));
            fx::over(p, color, (r + 0.5 - d).clamp(0., 1.));
        }
    }
}

pub(crate) fn preview(mut model: Design, yaw: f32, pitch: f32) -> String {
    model.validate();
    let map = model.flatten();
    let mut pixels = vec![0; 256 * 256];
    let rot = Rotation::from_vector(Vec3::X * pitch).then(Rotation::from_vector(Vec3::Y * yaw));
    sphere(&mut pixels, 256, &[], 111., &model, &map, rot);
    let mut bytes = Vec::with_capacity(pixels.len() * 4);
    for px in pixels {
        let [a, r, g, b] = px.to_be_bytes();
        // Canvas ImageData expects unassociated colour.
        let straight = |c: u8| ((c as u32 * 255) / (a as u32).max(1)).min(255) as u8;
        bytes.extend_from_slice(&[
            straight(r),
            straight(g),
            straight(b),
            (a as u16 * model.opacity as u16 / 100) as u8,
        ]);
    }
    paint::base64_encode(&bytes)
}

// Blend two premultiplied BGRA texels without converting through straight alpha.
pub(crate) fn over(top: u32, bottom: u32) -> u32 {
    let inv = 255 - (top >> 24);
    if inv == 0 {
        return top;
    }
    if inv == 255 {
        return bottom;
    }
    let part = |shift: u32| ((((bottom >> shift) & 255) * inv + 127) / 255) << shift;
    top + part(0) + part(8) + part(16) + part(24)
}

// All placement vectors are expressed relative to the actual OS hotspot.
// A separate frame is only needed while the pet is too far behind the ball.
pub(crate) struct Pointer {
    map: Vec<u32>,
    orientation: Rotation,
    previous: Option<Vec2>,
    strand: strand::Strand,
    move_by: Vec2,
    lift: f32,
    tail_angle: f32,
    cached: Option<(f32, f32, f32)>,
    neighbors: Vec<(Vec2, f32)>,
    push: Vec2,
    pub keep_arrow: bool,
    pub held: Option<f32>,
    pub center: Vec2,
    pub extra: bool,
    pub side: usize,
    has_strand: bool,
    // Keep the unlit raster intact for texture caching, collision and
    // opacity. The same frozen ball can move between light sources.
    ambient: crate::desktop::light::Light,
    lit_revision: u64,
    lit: Vec<u32>,
    pub pixels: Vec<u32>,
    pub revision: u64,
}
impl Default for Pointer {
    fn default() -> Self {
        Self {
            map: vec![],
            orientation: Rotation::IDENTITY,
            previous: None,
            strand: Default::default(),
            move_by: Vec2::ZERO,
            lift: 0.,
            tail_angle: 0.,
            cached: None,
            neighbors: Vec::new(),
            push: Vec2::ZERO,
            keep_arrow: false,
            held: None,
            center: Vec2::ZERO,
            extra: false,
            side: 0,
            has_strand: false,
            ambient: Default::default(),
            lit_revision: 0,
            lit: Vec::new(),
            pixels: vec![],
            revision: 0,
        }
    }
}

// Keep the ball beyond the muzzle when seen from behind. The far
// hemisphere is visible in that view, so the pads meet its lower edge.
pub(crate) fn stance(yaw: f32, r: f32, size: f32, back: f32) -> Vec2 {
    let (sn, cs) = yaw.sin_cos();
    vec2(-sn, -cs * crate::motion::GROUND_Y) * (0.85 * r + 0.119 * size)
        + vec2(0., r * 0.64 + back * (size * 0.116 + r * 0.42))
}

pub(crate) fn pads(body: Vec2, size: f32, r: f32, separation: f32, back: f32) -> (Vec2, Vec2) {
    let side = (body.x / (0.22 * size)).clamp(-1., 1.);
    let start = (side * 0.78).atan();
    let angle = start + (side.signum() * PI - 2. * start) * back;
    let normal = vec2(angle.sin(), -angle.cos());
    let across = vec2(-normal.y, normal.x);
    let span = 0.30 * r * separation;
    (
        normal * (r * r - span * span).max(0.).sqrt() * 0.94,
        across * span,
    )
}

impl Pointer {
    fn rear_view(&self, cfg: &Settings, pitch: f32) -> f32 {
        if self.held.is_none() && !cfg.yarn() {
            return 0.;
        }
        smooth((pitch - crate::motion::GROUND_Y - 0.10) / 0.47)
    }

    pub fn sync(&mut self, cfg: &Settings) {
        self.set_model(&cfg.yarn_model);
    }
    pub(crate) fn set_model(&mut self, design: &Design) {
        self.map = design.flatten();
        self.reset();
    }
    pub fn reset(&mut self) {
        self.held = None;
        self.move_by = Vec2::ZERO;
        self.strand = Default::default();
        self.neighbors.clear();
        self.cached = None;
        self.previous = None;
        self.extra = false;
        self.push = Vec2::ZERO;
    }

    pub fn prepare(&mut self, cfg: &Settings, input: crate::desktop::Input) {
        self.extra = false;
        self.center = Vec2::ZERO;
        if !cfg.yarn() {
            self.previous = None;
            return;
        }
        let point = vec2(input.x, input.y);
        let radius = cfg.radius(input.points).max(1.);
        // Where another Mac app owns the arrow, put the yarn just before
        // its tip. The physical click stays exactly at the original point.
        if self.keep_arrow {
            self.center = Vec2::splat(-0.70 * radius);
        }
        if !cfg.attached() {
            let pad = radius + 1.5;
            self.center.x = self
                .center
                .x
                .clamp((pad - input.left).min(0.), (input.right - pad).max(0.));
            self.center.y = self
                .center
                .y
                .clamp((pad - input.top).min(0.), (input.bottom - pad).max(0.));
            if input.left < pad {
                self.center.x = pad - input.left;
            }
            if input.top < pad {
                self.center.y = pad - input.top;
            }
            if input.right < pad {
                self.center.x = input.right - pad;
            }
            if input.bottom < pad {
                self.center.y = input.bottom - pad;
            }
        }
        let point = point + self.center;
        if let Some(old) = self.previous.replace(point)
            && point != old
        {
            self.roll(point - old, radius);
        }
    }

    pub(crate) fn roll(&mut self, d: Vec2, radius: f32) {
        if d.length_squared() < 0.000001 {
            return;
        }
        self.cached = None;
        // The loose end trails the velocity on the desk with a little
        // slack, including oblique throws and wall rebounds.
        let target = (-d.y).atan2(-d.x);
        self.tail_angle += crate::motion::wrap(target - self.tail_angle)
            * (1. - (-d.length() / (0.95 * radius)).exp());
        // No-slip rolling about the desk's transverse axis. Camera
        // pitch sends most horizontal rotation into the image plane,
        // so the stitches roll visibly under both planted paws.
        let pitch = crate::motion::GROUND_Y;
        let along_screen = (1. - pitch * pitch).sqrt();
        let spin = Rotation::from_vector(vec3(d.y, -d.x * pitch, -d.x * along_screen) / radius);
        self.orientation = spin.then(self.orientation);
        self.move_by += d / radius;
    }

    // Each obstacle is a physical centre and radius in logical desktop
    // points. Normalizing here keeps the solver independent of display DPI.
    pub(crate) fn simulate_thread(
        &mut self,
        model: &Design,
        dt: f32,
        at: Vec2,
        r: f32,
        lift: f32,
        min: Vec2,
        max: Vec2,
        obstacles: &[(Vec2, f32)],
    ) -> bool {
        let movement = std::mem::replace(&mut self.move_by, Vec2::ZERO);
        let height = lift / (r * strand::HEIGHT);
        if self.lift != height {
            self.lift = height;
            self.cached = None;
        }
        if !model.tail || model.style != Style::Yarn {
            return false;
        }
        let lo = (min - at) / r;
        let hi = (max - at) / r;
        let mut local = [(Vec2::ZERO, 0.); 26];
        let mut count = 0;
        for &(p, rad) in obstacles {
            if (at - p).length() < r * 3.7 + rad && count < local.len() {
                local[count] = ((p - at + vec2(0., lift)) / r, rad / r);
                count += 1;
            }
        }
        let changed = self.strand.settle(
            movement,
            self.tail_angle,
            height,
            dt,
            [
                lo.x + 0.075,
                lo.y + 0.075,
                (hi.x - 0.075).max(lo.x + 0.075),
                (hi.y - 0.075).max(lo.y + 0.075),
            ],
            &local[..count],
        );
        if changed {
            self.cached = None;
        }
        changed
    }

    // Keep a clearance circle around the target. The torso projects much
    // further above the feet than below them. The paws can reach into that
    // gap while the body stays outside, even with no visible yarn.
    pub fn resolve(
        &mut self,
        cfg: &Settings,
        origin: Vec2,
        foot: Vec2,
        heading: f32,
        size: f32,
        dt: f32,
        zoom: f32,
        support: f32,
        pitch: f32,
    ) -> Vec2 {
        let r = self.held.unwrap_or_else(|| cfg.collision(size));
        if r <= 0. {
            // Release an independent toy without dropping the last
            // shoulder offset in one frame on a plain system cursor.
            self.push *= (-24. * dt).exp();
            if self.push.length_squared() < 0.0001 {
                self.push = Vec2::ZERO;
            }
            return origin + self.push;
        }
        let away = origin + foot - self.center;
        let d = away.length();
        let dir = if d > 0.5 {
            away / d
        } else {
            vec2(-heading.sin(), -heading.cos()).normalize_or_zero()
        };
        let reach = size * zoom * (0.055 + 0.13 * dir.x.abs() + 0.30 * dir.y.max(0.));
        // An independent toy may already be under the cat when pressed.
        // Applying pointer clearance first sends the hips one way and
        // the later contact solution back the other way.
        let mut goal = if self.held.is_some() {
            Vec2::ZERO
        } else {
            dir * (reach + r - d).max(0.)
        };
        // Seen from the side, the ball sits on the same floor as the
        // hind feet. The mouse marks the sphere, not its point of support.
        if support > 0. && d < 0.60 * size {
            // Keep the shoulders close enough that the forearms can
            // bend. Project depth onto the desk rather than stretching
            // both arms to span a fixed screen-space distance.
            let at = stance(heading, r, size * zoom, self.rear_view(cfg, pitch));
            goal = goal.lerp(at - away, support);
        }
        let amount = if cfg.attached() {
            1.
        } else {
            1. - (-dt * 28.).exp()
        };
        self.push = self.push.lerp(goal, amount);
        origin + self.push
    }

    // Aim the pads at two points on the top arc, in projected pixels.
    // The strike system still supplies wind-up, elbow bend and release.
    pub fn contact(
        &self,
        scene: &mut crate::Scene,
        pose: &mut crate::pose::Pose,
        cursor: Vec2,
        input: crate::desktop::Input,
        n: usize,
    ) {
        let density = n as f32 / input.points;
        let r = self
            .held
            .unwrap_or_else(|| scene.motion.settings.collision(input.points))
            * density;
        if r < 0.5 {
            return;
        }
        let Some(hit) = scene.render.strike.as_mut() else {
            return;
        };
        if hit.raised.is_some() {
            return;
        }
        let center = cursor + self.center * density;
        if (center - hit.target).length() > r + input.points * density * 0.17 {
            return;
        }
        // Keep the chest behind the shoulders and the chin clear of
        // both wrists. Only the upper body changes during a moving grip.
        let moving = scene.motion.push_grip().map_or(0., |(_, amount)| amount);
        let k = scene.motion.press_extension().max(moving).min(hit.reach);
        let height = (r * 190. / n as f32).min(26.);
        let back = self.rear_view(&scene.motion.settings, scene.render.drag_view);
        scene.render.paw_support = k;
        pose.chest = pose.chest.lerp(vec3(0., 17. + 0.68 * height, 12.), k);
        pose.head = pose
            .head
            .lerp(vec3(0., 46. + 0.57 * height, 13. - 12. * back), k);
        pose.pelvis.y += k * (1. - moving) * (25. - pose.pelvis.y);
        pose.head_pitch += k * (0.13 - pose.head_pitch);
        pose.root_pitch *= 1. - k;
        pose.squash += k * (1. - pose.squash);
        let spread = if hit.mask == 3 { 1. } else { hit.partner };
        // Project the separation continuously as the cat turns through
        // profile. Flipping a sign here would exchange the wrists in a frame.
        let facing = (hit.pad_offset.normalize_or_zero().x * 5.).clamp(-1., 1.);
        let body = vec2(95., 126.) * (n as f32 / 190.) - center;
        let (mid, offset) = pads(body, n as f32, r, spread * facing, back);
        hit.target = center + mid;
        hit.pad_offset = offset;
        hit.up = 0.14;
        // The hand must emerge from behind the ball and settle on top,
        // never through it. Preserve the high-edge reach when out of range.
        hit.target.x = hit.target.x.clamp(0., n as f32 - 1.);
        hit.target.y = hit.target.y.clamp(0., n as f32 - 1.);
    }

    pub(crate) fn raster(&mut self, model: &Design, r: f32) {
        self.raster_on_floor(model, r, None);
    }
    pub(crate) fn raster_on_floor(&mut self, model: &Design, r: f32, shadow: Option<f32>) {
        let has_tail = model.tail && model.style == Style::Yarn;
        self.has_strand = has_tail;
        let width = 2 * ((if has_tail { r * 3.65 } else { r * 1.58 }) + 2.).ceil() as usize;
        let mid = Vec2::splat(width as f32 / 2.);
        let key = (r, self.tail_angle, shadow.unwrap_or(-1.));
        if self.cached != Some(key) {
            self.pixels.resize(width * width, 0);
            self.pixels.fill(0);
            self.side = width;
            if let Some(strength) = shadow {
                let floor = mid + vec2(0., strand::HEIGHT * (1. + self.lift) * r);
                fx::ground_contact(
                    &mut self.pixels,
                    width,
                    floor,
                    r,
                    strength / (1. + 1.7 * self.lift),
                );
            } else {
                strand::shadow(&mut self.pixels, width, mid, r, self.lift);
            }
            if has_tail {
                self.strand.paint(&mut self.pixels, width, mid, r, model);
            }
            sphere(
                &mut self.pixels,
                width,
                &self.neighbors,
                r,
                model,
                &self.map,
                self.orientation,
            );
            crate::desktop::appearance::fade(&mut self.pixels, model.opacity);
            self.cached = Some(key);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub(crate) fn hit_flash(&mut self, r: f32, normal: Vec2, strength: f32) {
        fx::toy_contact(&mut self.pixels, self.side, r, normal, strength);
        // The next raster must start with clean stitches even for a
        // captured ball which does not move while the flash fades.
        self.cached = None;
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn illuminate(&mut self, goal: crate::desktop::light::Light, dt: f32, radius: f32) {
        let next = self.ambient.ease(goal, dt);
        if next == self.ambient && (!next.active() || self.lit_revision == self.revision) {
            return;
        }
        self.ambient = next;
        if next.active() {
            let n = self.side;
            self.lit.clone_from(&self.pixels);
            let lift = self.lift;
            next.project(&mut self.lit, n, |x, y| {
                let uv = crate::desktop::light::radial(x, y, n, radius);
                crate::desktop::light::Surface::sphere(uv, lift).or_else(|| {
                    if self.has_strand && self.pixels[y * n + x] >> 24 > 38 {
                        self.strand.light_surface(uv, radius)
                    } else {
                        None
                    }
                })
            });
        } else {
            self.lit = Vec::new();
        }
        // Updating only the light must invalidate the OS's cached surface too.
        self.revision = self.revision.wrapping_add(1);
        self.lit_revision = self.revision;
    }

    pub(crate) fn displayed(&self) -> &[u32] {
        if self.ambient.active() && self.lit_revision == self.revision {
            &self.lit
        } else {
            &self.pixels
        }
    }

    pub fn compose(
        &mut self,
        cfg: &Settings,
        frame: &crate::desktop::Frame,
        input: crate::desktop::Input,
        cat: &mut [u32],
        render: &crate::model::Renderer,
        grasp: bool,
        light: crate::desktop::light::Light,
    ) {
        let points = input.points.clamp(16., 512.);
        if !cfg.yarn() || frame.pixels == 0 || self.held.is_some() && !cfg.attached() {
            self.extra = false;
            return;
        }
        let n = frame.pixels as usize;
        let scale = n as f32 / points;
        let center = (self.center - vec2(frame.x, frame.y)) * scale;
        let r = cfg.radius(points) * scale;
        let pad = r + ((r * 0.065).max(1.)) + 1.;
        let inside = center
            .x
            .min(center.y)
            .min(n as f32 - center.x)
            .min(n as f32 - center.y)
            >= pad;
        self.raster(&cfg.yarn_model, r);
        self.illuminate(light, input.dt, r);
        let width = self.side;
        let mid = Vec2::splat(width as f32 / 2.);
        self.extra = !inside && !cfg.attached();
        if self.extra {
            return;
        }
        let left = (center.x - mid.x).round() as isize;
        let top = (center.y - mid.y).round() as isize;
        let behind = center.y + r * crate::motion::GROUND_HEIGHT < n as f32 * (126. / 190.);
        let contact = Contact {
            render,
            size: n,
            opacity: cfg.pet_opacity,
            art: self,
            model: &cfg.yarn_model,
            radius: r,
        };
        for (k, &px) in self.displayed().iter().enumerate() {
            if px == 0 {
                continue;
            }
            let x = (left + (k % width) as isize) as usize;
            let y = (top + (k / width) as isize) as usize;
            if x >= n || y >= n {
                continue;
            }
            let at = y * n + x;
            let dest = &mut cat[at];
            let q = vec2((k % width) as f32 + 0.5, (k / width) as f32 + 0.5) - mid;
            let back = behind || grasp;
            *dest = if *dest != 0 && q.length_squared() <= contact.extent().powi(2) {
                let fur = contact.composite(at, *dest, px, q, if back { 0. } else { 1. });
                over(fur, px)
            } else if back || q.length_squared() > pad * pad {
                over(*dest, px)
            } else {
                over(px, *dest)
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Input, Pet};
    fn pointer(x: f32) -> Input {
        Input {
            x,
            y: 540.,
            left: x,
            top: 540.,
            right: 1920. - x,
            bottom: 540.,
            scale: 1.5,
            points: 152.,
            paint: 1,
            dt: 1. / 60.,
            ..Default::default()
        }
    }
    fn cat(mode: bool, style: &str) -> Pet {
        let mut pet = Pet::new();
        let cfg = &mut pet.scene.motion.settings;
        cfg.cursor_mode = mode;
        cfg.cursor = style.into();
        pet.sync_tracking();
        pet
    }
    #[test]
    fn a_held_pair_rests_on_the_upper_arc_for_every_cat_and_native_pointer() {
        for skin in 0..3 {
            for (mode, style, keep_arrow) in [
                (true, "yarn", false),
                (false, "yarn", true),
                (false, "native", false),
                (true, "native", false),
            ] {
                let mut pet = cat(mode, style);
                pet.pointer.keep_arrow = keep_arrow;
                pet.scene.motion.settings.cursor_collision = true;
                let i = Input {
                    skin,
                    buttons: 1,
                    ..pointer(960.)
                };
                for tick in 0..115 {
                    let f = pet.sample(Input {
                        paint: u8::from(tick >= 100),
                        ..i
                    });
                    if tick < 100 {
                        continue;
                    }
                    let r = pet.scene.motion.settings.collision(i.points) * i.scale;
                    let center = (pet.pointer.center - vec2(f.x, f.y)) * i.scale;
                    let pads = pet.scene.render.forepaws.map(|(x, y)| vec2(x, y) - center);
                    for pad in pads {
                        assert!(
                            pad.y < -0.5 * r && (pad.length() - r).abs() < 0.12 * r,
                            "{style} {skin} {mode} {keep_arrow} pad {pad:?} r{r}"
                        );
                    }
                    assert!(
                        (pads[1] - pads[0]).length() > 0.55 * r,
                        "{style} {skin} {mode} {keep_arrow} pads {pads:?} r{r}"
                    );
                    assert!(pet.scene.render.paw_support > 0.95);
                }
                for _ in 0..36 {
                    pet.sample(Input { buttons: 0, ..i });
                }
                assert_eq!(pet.scene.render.paw_support, 0.);
            }
        }
    }

    #[test]
    fn native_volume_and_yarn_volume_are_independent() {
        let old: Settings = serde_json::from_str(r#"{"cursor":"native"}"#).unwrap();
        assert_eq!(old.collision(112.), 0.);
        assert!(!old.attached());
        let mut cfg = old;
        cfg.cursor_collision = true;
        cfg.cursor_radius = 11.;
        cfg.yarn_collision = false;
        assert_eq!(cfg.collision(112.), 11.);
        cfg.cursor = "yarn".into();
        assert_eq!(cfg.collision(112.), 0.);
        cfg.yarn_collision = true;
        assert!((cfg.collision(112.) - 11.2).abs() < 0.001);
        cfg.follow_enabled = false;
        assert!(!cfg.yarn() && !cfg.attached() && cfg.collision(112.) == 0.);
    }

    #[test]
    fn long_flick_detaches_the_yarn_only_in_desktop_mode() {
        for attached in [false, true] {
            let mut pet = cat(attached, "yarn");
            let c = &mut pet.scene.motion.settings;
            c.follow_speed = 0.4;
            c.follow_ms = 140;
            c.follow_gap = 150.;
            c.dash = attached;
            c.portal = attached;
            pet.sync_tracking();
            pet.sample(pointer(150.));
            for x in [1630., 320., 1700.] {
                let p = pointer(x);
                let f = pet.sample(p);
                let n = f.pixels as usize;
                assert_eq!(pet.pointer.extra, !attached);
                assert!(pet.portal_layer().is_none());
                assert_eq!(n * n, pet.pixels.len());
                if attached {
                    let u = (-f.x * p.scale).round() as usize;
                    let v = (-f.y * p.scale).round() as usize;
                    assert!(u < n && v < n);
                    assert_eq!(pet.pixels[v * n + u] >> 24, 255);
                }
            }
        }
    }

    #[test]
    fn a_texture_rolls_with_the_sphere_and_reversing_returns_to_the_same_texel() {
        let mut cfg = Settings::desktop();
        cfg.cursor = "yarn".into();
        let mut runtime = Pointer::default();
        let mut p = pointer(440.);
        runtime.prepare(&cfg, p);
        let start = runtime.orientation.rotate(Vec3::X);
        p.x += 20.;
        runtime.prepare(&cfg, p);
        assert!(runtime.orientation.rotate(Vec3::X).y < -0.7);
        p.x -= 20.;
        runtime.prepare(&cfg, p);
        assert!((runtime.orientation.rotate(Vec3::X) - start).length() < 0.0001);
        let img = preview(cfg.yarn_model, 0., 0.);
        let bytes = paint::base64_decode(&img).unwrap();
        assert_eq!(bytes.len(), 256 * 256 * 4);
        assert_eq!(bytes[3], 0);
        assert_eq!(bytes[(128 * 256 + 128) * 4 + 3], 255);
    }

    #[test]
    fn trailing_end_tracks_all_bearings_and_can_be_disabled() {
        let cfg = Settings::desktop();
        let mut directions = vec![];
        for index in 1..=8 {
            let heading = crate::settings::direction(index).unwrap();
            let mut runtime = Pointer::default();
            runtime.roll(heading * 120., 12.);
            let end = vec2(runtime.tail_angle.cos(), runtime.tail_angle.sin());
            assert!(end.dot(-heading) > 0.999);
            assert!(directions.iter().all(|p: &Vec2| end.dot(*p) < 0.9));
            directions.push(end);
        }
        let mut model = cfg.yarn_model;
        let mut runtime = Pointer::default();
        runtime.raster(&model, 12.);
        let with_thread = runtime.side;
        model.tail = false;
        runtime.set_model(&model);
        runtime.raster(&model, 12.);
        assert!(runtime.side * 2 < with_thread);
    }

    #[test]
    fn painted_layers_wrap_and_round_trip_without_breaking_settings() {
        let color = |rgb: [u8; 4]| Layer {
            visible: true,
            opacity: 1.,
            pixels: paint::base64_encode(&rgb.repeat(W * H)),
        };
        let mut cfg = Settings::desktop();
        let model = &mut cfg.yarn_model;
        model.layers = vec![
            color([255, 0, 0, 255]),
            color([20, 30, 40, 255]),
            color([1, 2, 3, 255]),
            color([51, 53, 52, 255]),
        ];
        model.layers[2].visible = false;
        model.layers[3].opacity = 0.;
        let tex = model.flatten();
        for dir in [Vec3::Y, -Vec3::Y, -Vec3::Z, Vec3::Z] {
            assert_eq!(texture_at(&tex, dir, 0), 0x141e28);
        }
        let bytes = serde_json::to_vec_pretty(&cfg).unwrap();
        assert!(bytes.len() > 65536 && bytes.len() < 320 * 1024);
        let saved = serde_json::from_slice::<Settings>(&bytes)
            .unwrap()
            .validated();
        assert_eq!(saved.yarn_model, cfg.yarn_model);
    }

    #[test]
    fn a_fully_faded_cat_cannot_hide_the_pointer_at_the_edges() {
        let mut pet = cat(true, "yarn");
        pet.scene.motion.settings.pet_opacity = 0;
        for size in [48., 112., 256.] {
            for x in [0., 960., 1919.] {
                for y in [0., 540., 1079.] {
                    let input = Input {
                        points: size,
                        y,
                        top: y,
                        bottom: 1080. - y,
                        ..pointer(x)
                    };
                    let f = pet.sample(input);
                    assert!(!pet.pointer.extra);
                    let ax = (-f.x * input.scale).round() as usize;
                    let ay = (-f.y * input.scale).round() as usize;
                    assert!(ax < f.pixels as usize && ay < f.pixels as usize);
                    assert_eq!(pet.pixels[ay * f.pixels as usize + ax] >> 24, 255);
                    for &p in &pet.pixels {
                        let a = p >> 24;
                        assert!((p >> 16 & 255) <= a && (p >> 8 & 255) <= a && (p & 255) <= a);
                    }
                }
            }
        }
    }
}
