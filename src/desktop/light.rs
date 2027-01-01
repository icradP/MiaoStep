// SPDX-License-Identifier: AGPL-3.0-only
//! Area lighting from the desktop plane. Display coordinates and sample widths
//! are logical points. Only a coarse palette, never a full screen, is retained.
use super::{focus, layout::DisplayRect};
use crate::{
    pose::{Vec2, Vec3, vec2, vec3},
    settings::Settings,
};
use std::{
    sync::atomic::{AtomicU8, AtomicU64, Ordering},
    time::{Duration, Instant},
};

pub(crate) const W: usize = focus::WIDTH / 3;
pub(crate) const H: usize = focus::HEIGHT / 3;
pub(crate) const CELLS: usize = W * H;
const NORMAL_HZ: u8 = 5;
const ACTIVE_HZ: u8 = 15;
const QUIET_HZ: u8 = 1;
const SMOOTH_SECONDS: f32 = 0.14;

static REVISION: AtomicU64 = AtomicU64::new(0);
static STATUS: AtomicU8 = AtomicU8::new(0);
// The panel may reuse the five incident colours at the cat, never the
// underlying grid. No sample is retained after the display feed stops.
static LAST: std::sync::Mutex<Option<[u32; 5]>> = std::sync::Mutex::new(None);

fn publish(colors: Option<[u32; 5]>) {
    if let Ok(mut last) = LAST.lock()
        && *last != colors
    {
        *last = colors;
        REVISION.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

pub(crate) fn status() -> &'static str {
    match STATUS.load(Ordering::Relaxed) {
        1 => "waiting",
        2 => "active",
        3 => "unavailable",
        _ => "off",
    }
}

impl Settings {
    pub(crate) fn ambient_screen(&self) -> bool {
        self.ambient_enabled && self.ambient_strength != 0 && self.ambient_auto
    }
}

fn rgb(color: u32) -> Vec3 {
    let [_, r, g, b] = color.to_be_bytes();
    vec3(r as f32, g as f32, b as f32) / 255.
}

fn pack(c: Vec3) -> u32 {
    let channel = |v: f32| (v * 255.).round().clamp(0., 255.) as u8;
    u32::from_be_bytes([0, channel(c.x), channel(c.y), channel(c.z)])
}

fn contains(rect: DisplayRect, p: Vec2) -> bool {
    p.x >= rect.left && p.x < rect.right && p.y >= rect.top && p.y < rect.bottom
}

struct Probe {
    point: Vec2,
    radius: f32,
    colors: [u32; 5],
}

struct Palette {
    rect: DisplayRect,
    colors: Box<[Vec3]>,
    activity: Instant,
    burst: Option<Instant>,
    points: Vec<Vec2>,
    probes: Vec<Option<Probe>>,
}

impl Palette {
    // Cadence belongs to the occupied display, not to each toy. A moving
    // object samples the cached palette at render speed even at 1 Hz.
    fn hz(&mut self, targets: &[Vec2], now: Instant) -> u8 {
        let points = targets.iter().copied().filter(|&p| contains(self.rect, p));
        let moved = points.clone().count() != self.points.len()
            || points
                .clone()
                .zip(&self.points)
                .any(|(p, &old)| (p - old).length_squared() > 4.);
        if moved {
            self.points.clear();
            self.points.extend(points);
            self.activity = now;
        }
        if self
            .burst
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(800))
        {
            ACTIVE_HZ
        } else if now.saturating_duration_since(self.activity) >= Duration::from_secs(2) {
            QUIET_HZ
        } else {
            NORMAL_HZ
        }
    }

    fn sample(&self, p: Vec2) -> Vec3 {
        let r = self.rect;
        let x = ((p.x - r.left) * W as f32 / (r.right - r.left) - 0.5).clamp(0., (W - 1) as f32);
        let y = ((p.y - r.top) * H as f32 / (r.bottom - r.top) - 0.5).clamp(0., (H - 1) as f32);
        let i = x as usize;
        let k = (i + 1).min(W - 1);
        let row = |j: usize| self.colors[j * W + i].lerp(self.colors[j * W + k], x.fract());
        row(y as usize).lerp(row((y as usize + 1).min(H - 1)), y.fract())
    }
}

#[derive(Default)]
pub(crate) struct Field {
    palettes: Vec<Palette>,
    pub(crate) targets: Vec<Vec2>,
    auto: bool,
    #[cfg(windows)]
    pub(crate) marker: Light,
}

impl Field {
    pub(super) fn begin(&mut self, cfg: &Settings, desktop: bool) {
        self.targets.clear();
        self.auto = desktop && cfg.ambient_screen();
        if !self.auto {
            self.palettes.clear();
            if desktop && status() != "off" {
                STATUS.store(0, Ordering::Relaxed);
                publish(None);
            }
        } else if self.palettes.is_empty() && status() == "off" {
            STATUS.store(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn wants(&self, display: DisplayRect) -> bool {
        self.auto && self.targets.iter().any(|&p| contains(display, p))
    }

    pub(crate) fn rate(&mut self, display: DisplayRect) -> u8 {
        self.rate_at(display, Instant::now())
    }

    fn rate_at(&mut self, display: DisplayRect, now: Instant) -> u8 {
        if !self.wants(display) {
            return 0;
        }
        let Some(map) = self.palettes.iter_mut().find(|m| m.rect == display) else {
            return NORMAL_HZ;
        };
        map.hz(&self.targets, now)
    }

    #[cfg(windows)]
    pub(crate) fn retain_occupied(&mut self) {
        let previous = self.palettes.len();
        self.palettes
            .retain(|map| self.targets.iter().any(|&p| contains(map.rect, p)));
        if previous > 0 && self.palettes.is_empty() {
            publish(None);
            STATUS.store(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.palettes.clear();
        self.targets.clear();
        self.auto = false;
        publish(None);
        STATUS.store(0, Ordering::Relaxed);
    }

    pub(crate) fn remove(&mut self, display: DisplayRect, unavailable: bool) {
        self.palettes.retain(|m| m.rect != display);
        if self.palettes.is_empty() {
            publish(None);
        }
        if unavailable {
            STATUS.store(3, Ordering::Relaxed);
        } else if self.palettes.is_empty() {
            STATUS.store(if self.auto { 1 } else { 0 }, Ordering::Relaxed);
        }
    }

    /// Light-only frames are already 32×18. If gaze needs more detail we
    /// use its existing grid and pool each 3×3 block. Never read twice.
    pub(crate) fn update(&mut self, display: DisplayRect, pixels: &[u32]) {
        self.update_at(display, pixels, Instant::now());
    }

    fn update_at(&mut self, display: DisplayRect, pixels: &[u32], now: Instant) {
        if !matches!(pixels.len(), CELLS | focus::CELLS) || !self.wants(display) {
            return;
        }
        let existing = self.palettes.iter().position(|m| m.rect == display);
        let idx = existing.unwrap_or_else(|| {
            if self.palettes.len() >= 16 {
                self.palettes.remove(0);
            }
            self.palettes.push(Palette {
                rect: display,
                colors: vec![Vec3::ZERO; CELLS].into_boxed_slice(),
                activity: now,
                burst: None,
                probes: Vec::new(),
                points: self
                    .targets
                    .iter()
                    .copied()
                    .filter(|&p| contains(display, p))
                    .collect(),
            });
            self.palettes.len() - 1
        });
        let map = &mut self.palettes[idx];
        let mut moving = 0;
        let mut changed = false;
        for (i, old) in map.colors.iter_mut().enumerate() {
            let next = if pixels.len() == CELLS {
                rgb(pixels[i])
            } else {
                let start = (i / W) * 3 * focus::WIDTH + (i % W) * 3;
                let mut sum = Vec3::ZERO;
                for y in 0..3 {
                    let base = start + y * focus::WIDTH;
                    for &p in &pixels[base..base + 3] {
                        sum += rgb(p);
                    }
                }
                sum / 9.
            };
            // Ignore rounding noise without losing slow fades. Compare to
            // the retained sample, not to an already rounded screen delta.
            let delta = (next - *old).length_squared();
            if existing.is_none() || delta > 0.00015 {
                *old = next;
                changed = true;
                moving += usize::from(delta > 0.006);
            }
        }
        if changed {
            map.probes.clear();
            map.activity = now;
        }
        if existing.is_some() && moving >= CELLS / 32 {
            map.burst = Some(now);
        }
        STATUS.store(2, Ordering::Relaxed);
    }

    pub(super) fn at(&mut self, cfg: &Settings, p: Vec2, spread: f32) -> Light {
        let fallback = Light::fixed(cfg);
        if !self.auto {
            return fallback;
        }
        let slot = self.targets.len();
        self.targets.push(p);
        let Some(map) = self.palettes.iter_mut().find(|m| contains(m.rect, p)) else {
            return fallback;
        };
        let r = spread.clamp(36., 150.);
        // Static objects can reuse their directional samples. A slot may
        // change owner, so neither a position nor a radius is implicit.
        if let Some(Some(probe)) = map.probes.get(slot)
            && p == probe.point
            && r == probe.radius
        {
            return Light {
                colors: probe.colors,
                ..fallback
            };
        }
        // Integrate over four sectors of the emitting floor plus the
        // contact patch. Project the desk depth along the shorter axis.
        let mut colors = [0; 5];
        let project = |d: Vec2| p + vec2(d.x, d.y * crate::motion::GROUND_Y);
        for (i, d) in [vec2(-r, 0.), vec2(r, 0.), vec2(0., -r), vec2(0., r)]
            .into_iter()
            .enumerate()
        {
            let cross = vec2(-d.y, d.x) * 0.58;
            let incident = map.sample(project(d)) * 0.5
                + (map.sample(project(d + cross)) + map.sample(project(d - cross))) * 0.25;
            colors[i] = pack(incident);
        }
        colors[4] = pack(map.sample(p));
        if map.probes.len() <= slot {
            map.probes.resize_with(slot + 1, || None);
        }
        map.probes[slot] = Some(Probe {
            point: p,
            radius: r,
            colors,
        });
        Light { colors, ..fallback }
    }
}

// Quantized samples let stationary toys skip a redraw after the light settles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Light {
    colors: [u32; 5],
    power: u8,
}

impl Light {
    pub(crate) fn preview(cfg: &Settings) -> Self {
        if cfg.ambient_screen()
            && let Some(colors) = LAST.lock().ok().and_then(|p| *p)
        {
            return Self {
                colors,
                power: cfg.ambient_strength,
            };
        }
        Self::fixed(cfg)
    }
    pub(crate) fn fixed(cfg: &Settings) -> Self {
        if !cfg.ambient_enabled || cfg.ambient_strength == 0 {
            return Self::default();
        }
        Self::color(cfg.ambient_color.0, cfg.ambient_strength)
    }

    pub(crate) fn color(rgb: u32, power: u8) -> Self {
        Self {
            colors: [rgb; 5],
            power: power.min(100),
        }
    }

    // Live sliders can be ahead of a debounced settings write.
    pub(crate) fn with_strength(self, power: u8) -> Self {
        Self {
            power: power.min(100),
            ..self
        }
    }

    pub(crate) fn active(self) -> bool {
        self.power != 0
    }

    pub(crate) fn ease(self, goal: Self, dt: f32) -> Self {
        if !self.active() || !goal.active() || self == goal {
            return goal;
        }
        let t = 1. - (-dt.clamp(0.001, 0.25) / SMOOTH_SECONDS).exp();
        let colors = std::array::from_fn(|i| {
            let a = self.colors[i].to_be_bytes();
            let b = goal.colors[i].to_be_bytes();
            u32::from_be_bytes(std::array::from_fn(|k| {
                let step = ((b[k] as f32 - a[k] as f32) * t).round();
                if step == 0. {
                    b[k]
                } else {
                    (a[k] as f32 + step) as u8
                }
            }))
        });
        Self { colors, ..goal }
    }

    pub(crate) fn shader(self) -> Shader {
        let [l, r, t, b, local] = self.colors.map(rgb);
        Shader {
            center: (l + r + t + b) * 0.25,
            local,
            dx: (r - l) * 0.43,
            dy: (b - t) * 0.43,
            power: self.power as f32 * 0.01,
        }
    }

    pub(crate) fn project(
        self,
        pixels: &mut [u32],
        side: usize,
        point: impl Fn(usize, usize) -> Option<Surface>,
    ) {
        self.apply(pixels, side, |shader, p, x, y| match point(x, y) {
            Some(surface) => shader.surface(p, surface),
            None => shader.shade(p, radial(x, y, side, side as f32 * 0.35)),
        });
    }

    pub(crate) fn paint(
        self,
        pixels: &mut [u32],
        side: usize,
        position: impl Fn(usize, usize) -> Vec2,
    ) {
        self.apply(pixels, side, |shader, p, x, y| {
            shader.shade(p, position(x, y))
        });
    }

    fn apply(
        self,
        pixels: &mut [u32],
        side: usize,
        shade: impl Fn(&Shader, u32, usize, usize) -> u32,
    ) {
        if !self.active() || side == 0 {
            return;
        }
        let shader = self.shader();
        for (y, row) in pixels.chunks_exact_mut(side).enumerate() {
            for (x, pixel) in row.iter_mut().enumerate() {
                if *pixel >> 24 != 0 {
                    *pixel = shade(&shader, *pixel, x, y);
                }
            }
        }
    }
}

/// A point on a visible surface, expressed in the same ground frame as
/// the feet. Y points up, Z points toward the viewer along the desktop.
/// Distances use the local size of the rig or the radius of the ball.
#[derive(Clone, Copy)]
pub(crate) struct Surface {
    pub normal: Vec3,
    pub foot: Vec2,
    pub height: f32,
    pub visibility: f32,
}

impl Surface {
    pub(crate) fn sphere(xy: Vec2, lift: f32) -> Option<Self> {
        let d = xy.length_squared();
        if d > 1.000001 {
            return None;
        }
        let z = (1. - d).max(0.).sqrt();
        let s = crate::motion::GROUND_Y;
        let c = crate::motion::GROUND_HEIGHT;
        let normal = vec3(xy.x, z * s - xy.y * c, z * c + xy.y * s);
        Some(Self {
            normal,
            foot: vec2(normal.x, normal.z),
            height: 1. + normal.y + lift,
            visibility: 1.,
        })
    }
}

pub(crate) struct Shader {
    center: Vec3,
    dx: Vec3,
    dy: Vec3,
    local: Vec3,
    power: f32,
}

impl Shader {
    // A diffuse emitter filling the lower hemisphere contributes
    // (1 - N.up) / 2 of a cosine-weighted hemisphere. The finite nearby
    // patch loses influence with height. Its footprint broadens as a paw
    // rises; the more distant sectors then carry more of the colour.
    pub(crate) fn surface(&self, pixel: u32, point: Surface) -> u32 {
        let Surface {
            normal: n,
            foot,
            height,
            visibility,
        } = point;
        let h = height.max(0.);
        let near = 1. / (1. + h * (0.72 + 0.85 * h));
        let face = 0.5 * (1. - n.y);
        let spread = 0.41 + 0.59 * near;
        let x = (foot.x * 0.64 * spread + n.x * 0.86).clamp(-1., 1.);
        let z = (foot.y * 0.54 * spread + n.z * 0.76).clamp(-1., 1.);
        let beam = self.center.lerp(self.local, near * 0.42) + self.dx * x + self.dy * z;
        let amount = (0.11 + 1.09 * face) * (0.09 + 0.91 * near) * visibility;
        let reflection = (0.415 + 0.095 * face) * amount;
        self.tint(pixel, beam, amount, reflection, visibility)
    }

    // Flat effects, outlines and soft shadows have no surface normal.
    // Give it some spill, without turning the whole overlay into a sphere.
    pub(crate) fn shade(&self, pixel: u32, p: Vec2) -> u32 {
        let v = p / p.length().max(1.);
        self.tint(
            pixel,
            self.center + self.dx * v.x + self.dy * v.y,
            0.31,
            0.08,
            1.,
        )
    }

    // Keep premultiplied alpha and every hit-test pixel unchanged.
    #[inline]
    fn tint(&self, pixel: u32, beam: Vec3, amount: f32, reflection: f32, visibility: f32) -> u32 {
        // Work in BGRA order so the byte lanes can be packed directly back
        // into the desktop bitmap. Preserve the scalar arithmetic order.
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            // SAFETY: SSE2 is part of the x86-64 baseline. No loads from
            // pointers, alignment assumptions or writes outside registers.
            unsafe {
                let bytes = _mm_cvtsi32_si128(pixel as i32);
                let zero = _mm_setzero_si128();
                let words = _mm_unpacklo_epi8(bytes, zero);
                let c = _mm_cvtepi32_ps(_mm_unpacklo_epi16(words, zero));
                let a = _mm_shuffle_ps::<0xff>(c, c);
                let light = _mm_setr_ps(beam.z, beam.y, beam.x, 0.);
                let light = _mm_min_ps(_mm_max_ps(light, _mm_setzero_ps()), _mm_set1_ps(1.));
                let slope = _mm_sub_ps(_mm_mul_ps(_mm_set1_ps(0.72), light), _mm_set1_ps(0.61));
                let diffuse = _mm_mul_ps(
                    c,
                    _mm_sub_ps(
                        _mm_mul_ps(_mm_set1_ps(amount), slope),
                        _mm_set1_ps(0.13 * (1. - visibility)),
                    ),
                );
                let reflected =
                    _mm_mul_ps(_mm_mul_ps(_mm_sub_ps(a, c), light), _mm_set1_ps(reflection));
                let lit = _mm_add_ps(
                    c,
                    _mm_mul_ps(_mm_set1_ps(self.power), _mm_add_ps(diffuse, reflected)),
                );
                let half = _mm_set1_ps(0.5);
                let rounded = _mm_and_ps(_mm_cmpge_ps(lit, half), _mm_add_ps(lit, half));
                let channels = _mm_cvttps_epi32(_mm_min_ps(rounded, a));
                let pairs = _mm_packs_epi32(channels, zero);
                let rgb = _mm_cvtsi128_si32(_mm_packus_epi16(pairs, zero)) as u32;
                (pixel & 0xff00_0000) | (rgb & 0x00ff_ffff)
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        self.tint_scalar(pixel, beam, amount, reflection, visibility)
    }

    #[cfg(any(test, not(target_arch = "x86_64")))]
    #[inline]
    fn tint_scalar(
        &self,
        pixel: u32,
        beam: Vec3,
        amount: f32,
        reflection: f32,
        visibility: f32,
    ) -> u32 {
        let [a, r, g, b] = pixel.to_be_bytes();
        let channel = |c: u8, l: f32| {
            let l = l.clamp(0., 1.);
            let c = c as f32;
            let diffuse = c * (amount * (0.72 * l - 0.61) - 0.13 * (1. - visibility));
            let reflected = (a as f32 - c) * l * reflection;
            (c + self.power * (diffuse + reflected))
                .round()
                .clamp(0., a as f32) as u8
        };
        u32::from_be_bytes([
            a,
            channel(r, beam.x),
            channel(g, beam.y),
            channel(b, beam.z),
        ])
    }
}

pub(crate) fn radial(x: usize, y: usize, side: usize, r: f32) -> Vec2 {
    let half = side as f32 * 0.5;
    vec2(x as f32 + 0.5 - half, y as f32 + 0.5 - half) / r.max(1.)
}

impl super::Pet {
    pub(super) fn illuminate(
        &mut self,
        input: super::Input,
        frame: &super::Frame,
        desktop: bool,
    ) -> Light {
        let cfg = &self.scene.motion.settings;
        let cursor = vec2(input.x, input.y);
        let floor =
            cursor + vec2(frame.x, frame.y) + self.scene.render.floor_anchor() * input.points;
        let goal = if desktop {
            self.lighting.at(cfg, floor, input.points * 0.56)
        } else {
            Light::preview(cfg)
        };
        let coat = self.scene.render.ambient.ease(goal, input.dt);
        if self.lighting.auto && !self.lighting.palettes.is_empty() {
            publish(Some(coat.colors));
        }
        self.scene
            .render
            .illuminate(&mut self.pixels, frame.pixels as usize, coat);
        for ball in &mut self.toys.balls {
            let radius = ball.radius;
            // The visible circle rises on a throw. The point on the
            // floor that emits light stays directly below the ball.
            let position = ball.pos + vec2(0., radius * crate::motion::GROUND_HEIGHT);
            let goal = self.lighting.at(cfg, position, radius * 2.5);
            ball.art.illuminate(goal, input.dt, radius * input.scale);
        }
        #[cfg(windows)]
        if desktop {
            let mark = if cfg.follow_enabled && cfg.cursor != "native" {
                self.lighting.at(cfg, cursor, 36.)
            } else {
                Light::default()
            };
            self.lighting.marker = self.lighting.marker.ease(mark, input.dt);
        }
        if cfg.yarn() && !desktop {
            return goal;
        }
        if cfg.yarn() {
            let radius = cfg.radius(input.points);
            self.lighting.at(
                cfg,
                cursor + self.pointer.center + vec2(0., radius * crate::motion::GROUND_HEIGHT),
                radius * 2.5,
            )
        } else {
            Light::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yarn::{Design, Pointer, Style};

    #[test]
    fn packed_lighting_keeps_the_scalar_premultiplied_bytes() {
        let mut noise = 0xc792_882bu32;
        for power in [0, 14, 74, 100] {
            let shader = Light::color(0xa047f3, power).shader();
            for i in 0..16384 {
                noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
                let [a, r, g, b] = noise.to_be_bytes();
                let p = u32::from_be_bytes([a, r.min(a), g.min(a), b.min(a)]);
                let beam = vec3(r as f32 / 145. - 0.3, g as f32 / 242., 1. - b as f32 / 213.);
                let k = (i & 127) as f32 / 110.;
                let v = (i >> 7) as f32 / 127.;
                assert_eq!(
                    shader.tint(p, beam, k, k * 0.46, v),
                    shader.tint_scalar(p, beam, k, k * 0.46, v)
                );
            }
        }
    }

    fn lit() -> Settings {
        Settings {
            ambient_enabled: true,
            ambient_strength: 90,
            ..Settings::desktop()
        }
    }

    #[test]
    fn light_only_grid_and_shared_gaze_samples_agree_across_a_monitor_seam() {
        let cfg = lit();
        let mut field = Field::default();
        let left = DisplayRect {
            left: -960.,
            top: 0.,
            right: 0.,
            bottom: 540.,
        };
        let right = DisplayRect {
            left: 0.,
            top: 0.,
            right: 960.,
            bottom: 540.,
        };
        field.begin(&cfg, true);
        let a = vec2(-608., 245.);
        let b = vec2(352., 245.);
        field.at(&cfg, a, 75.);
        field.at(&cfg, b, 75.);
        let small: Vec<_> = (0..CELLS).map(|i| (i as u32 * 16491) & 0xffffff).collect();
        let detailed: Vec<_> = (0..focus::CELLS)
            .map(|i| small[(i / focus::WIDTH / 3) * W + (i % focus::WIDTH) / 3])
            .collect();
        field.update(left, &small);
        field.update(right, &detailed);
        assert_eq!(field.at(&cfg, a, 75.), field.at(&cfg, b, 75.));
        let before = field.at(&cfg, b, 75.);
        field.update(right, &small[..CELLS - 1]);
        assert_eq!(field.at(&cfg, b, 75.), before);
        // 24 objects must still share just the two occupied palettes.
        for x in 0..24 {
            field.at(&cfg, vec2(x as f32 * 31., 150.), 53.);
        }
        assert_eq!(field.palettes.len(), 2);
    }

    #[test]
    fn a_stationary_ball_keeps_its_probe_until_light_or_position_changes() {
        let display = DisplayRect {
            left: 0.,
            top: 0.,
            right: 1600.,
            bottom: 900.,
        };
        let mut cfg = lit();
        let mut field = Field::default();
        let p = vec2(100., 290.);
        field.begin(&cfg, true);
        field.at(&cfg, p, 60.);
        let mut grid = vec![0x0033ffaa; CELLS];
        field.update(display, &grid);
        field.begin(&cfg, true);
        let first = field.at(&cfg, p, 60.);
        assert!(field.palettes[0].probes[0].is_some());
        field.update(display, &grid);
        assert!(field.palettes[0].probes[0].is_some());
        field.begin(&cfg, true);
        assert_eq!(first, field.at(&cfg, p, 60.));
        for row in grid.chunks_mut(W) {
            row[..W / 2].fill(0xe93010);
        }
        field.update(display, &grid);
        assert!(field.palettes[0].probes.is_empty());
        field.begin(&cfg, true);
        assert_ne!(first, field.at(&cfg, p, 60.));
        field.begin(&cfg, true);
        assert_eq!(first, field.at(&cfg, vec2(1200., 290.), 60.));
        cfg.ambient_strength = 10;
        field.begin(&cfg, true);
        assert_eq!(field.at(&cfg, vec2(1200., 290.), 60.).power, 10);
    }

    #[test]
    fn sampling_only_speeds_up_on_the_display_with_activity() {
        let cfg = lit();
        let mut field = Field::default();
        let t = Instant::now();
        let main = DisplayRect {
            left: 0.,
            top: 0.,
            right: 1024.,
            bottom: 768.,
        };
        let other = DisplayRect {
            left: -1600.,
            top: -720.,
            right: 0.,
            bottom: 100.,
        };
        let t1 = t + Duration::from_secs(3);
        let base = vec![0x00102030; CELLS];
        field.begin(&cfg, true);
        assert_eq!(field.rate_at(main, t), 0);
        for point in [vec2(290., 420.), vec2(-480., -230.)] {
            field.at(&cfg, point, 65.);
        }
        for area in [main, other] {
            assert_eq!(field.rate_at(area, t), 5);
            field.update_at(area, &base, t);
            field.update_at(area, &vec![0xff102031; CELLS], t1);
            assert_eq!(field.rate_at(area, t1), 1);
        }
        field.targets[0].x += 30.;
        assert_eq!(field.rate_at(main, t1), 5);
        assert_eq!(field.rate_at(other, t1), 1);
        field.update_at(main, &vec![0xff9966; CELLS], t1);
        assert_eq!(field.rate_at(main, t1), 15);
        assert_eq!(field.rate_at(main, t1 + Duration::from_secs(1)), 5);
        assert_eq!(field.rate_at(other, t1 + Duration::from_secs(1)), 1);
        assert_eq!(field.rate_at(main, t1 + Duration::from_secs(3)), 1);
        field.clear();
        assert_eq!(field.rate_at(main, t1), 0);
        assert!(field.palettes.is_empty());
    }

    #[test]
    fn smoothing_uses_elapsed_time_instead_of_sample_or_render_count() {
        let goal = Light::color(0xffffff, 90);
        for fps in [30, 60, 120] {
            let mut light = Light::color(0, 90);
            for _ in 0..fps / 5 {
                light = light.ease(goal, 1. / fps as f32);
            }
            let target = 255. * (1. - (-0.2 / SMOOTH_SECONDS).exp());
            assert!(((light.colors[0] & 255) as f32 - target).abs() < 5.);
        }
    }

    #[test]
    fn left_and_right_windows_cast_different_light_and_disabled_sampling_discards_the_grid() {
        let mut field = Field::default();
        let mut cfg = lit();
        field.begin(&cfg, true);
        let display = DisplayRect {
            left: -1440.,
            top: -900.,
            right: 0.,
            bottom: 0.,
        };
        let next = DisplayRect {
            left: 0.,
            top: -720.,
            right: 1200.,
            bottom: 80.,
        };
        let center = vec2(-720., -450.);
        assert!(!field.wants(display));
        assert_eq!(field.at(&cfg, center, 95.), Light::fixed(&cfg));
        assert!(field.wants(display) && !field.wants(next));
        let grid: Vec<_> = (0..focus::CELLS)
            .map(|i| {
                if i % focus::WIDTH < focus::WIDTH / 2 {
                    0xff2508
                } else {
                    0x1834ff
                }
            })
            .collect();
        field.update(display, &grid);
        let shader = field.at(&cfg, center, 95.).shader();
        let left = shader.shade(0xff706c6a, vec2(-1., 0.)).to_be_bytes();
        let right = shader.shade(0xff706c6a, vec2(1., 0.)).to_be_bytes();
        assert!(left[1] > right[1] + 25 && left[3] + 25 < right[3]);
        let ball = vec2(450., -112.);
        field.at(&cfg, ball, 50.);
        field.update(next, &vec![0x41ff52; focus::CELLS]);
        assert_eq!(field.at(&cfg, ball, 50.), Light::color(0x41ff52, 90));
        field.remove(next, true);
        assert_eq!(field.at(&cfg, ball, 50.), Light::fixed(&cfg));
        assert_ne!(field.at(&cfg, center, 95.), Light::fixed(&cfg));
        cfg.ambient_auto = false;
        field.begin(&cfg, true);
        field.at(&cfg, center, 95.);
        assert!(!field.wants(display) && field.palettes.is_empty());
        cfg.ambient_auto = true;
        cfg.ambient_strength = 0;
        field.begin(&cfg, true);
        assert!(!field.at(&cfg, center, 95.).active() && field.targets.is_empty());
    }

    #[test]
    fn stationary_balls_change_with_the_light_without_repainting_their_texture() {
        for style in [Style::Yarn, Style::Tennis, Style::Soccer, Style::Star] {
            let mut pointer = Pointer::default();
            let mut design = Design::default().preset(style);
            design.opacity = 61;
            pointer.set_model(&design);
            let r = 16.;
            pointer.raster_on_floor(&design, r, Some(1.));
            let raw = pointer.pixels.clone();
            let rev = pointer.revision;
            let warm = Light::color(0xff5011, 90);
            let blue = Light::color(0x245cff, 90);
            pointer.illuminate(warm, 1. / 60., r);
            assert_ne!(rev, pointer.revision);
            let original = pointer.displayed().to_owned();
            assert!(raw != original);
            let stable_rev = pointer.revision;
            pointer.illuminate(warm, 1. / 60., r);
            assert_eq!(stable_rev, pointer.revision);
            pointer.illuminate(blue, 1. / 60., r);
            assert_ne!(stable_rev, pointer.revision);
            let during = pointer.displayed().to_owned();
            for _ in 0..120 {
                pointer.illuminate(blue, 1. / 60., r);
            }
            let end = pointer.displayed();
            assert!(during != end && during != original && end != original);
            for (&x, &y) in raw.iter().zip(end) {
                let [a, b, g, r] = y.to_be_bytes();
                assert_eq!(a, x.to_be_bytes()[0]);
                assert!(b <= a && g <= a && r <= a);
            }
            assert_eq!(pointer.pixels, raw);
            pointer.illuminate(Light::default(), 1. / 60., r);
            assert!(pointer.displayed() == raw);
        }
    }
    #[test]
    fn light_from_a_flat_floor_favours_low_downward_surfaces_and_falls_off_in_air() {
        let shader = Light::color(0xffa449, 100).shader();
        let sample = |up: f32, h: f32, visible: f32| {
            let surface = Surface {
                normal: vec3(0., up, (1. - up * up).sqrt()),
                height: h,
                foot: Vec2::ZERO,
                visibility: visible,
            };
            shader.surface(0xff101010, surface).to_be_bytes()[1] as i32
        };
        let foot = sample(-0.85, 0.12, 1.);
        assert!(foot > sample(0.85, 0.12, 1.) + 60);
        assert!(foot > sample(-0.85, 1.3, 1.) + 55);
        assert!(foot > sample(-0.85, 0.12, 0.6) + 25);
        assert!(sample(-0.85, 1.3, 1.) > sample(-0.85, 2.1, 1.));
    }

    #[test]
    fn a_pose_change_reprojects_the_visible_model_above_the_same_floor() {
        use crate::{model::Renderer, pose};
        let cat = crate::cat::parse(include_str!("../../cats/01-Black.json")).unwrap();
        let n = 190;
        let draw = |p: pose::Pose, lift: f32| {
            let mut r = Renderer::new();
            r.lift = lift;
            let mut pixels = r.draw(&cat, &p, 0.4, 0., 0., n, true, false);
            let original = pixels.clone();
            r.illuminate(&mut pixels, n, Light::color(0x62cfff, 100));
            let mut gain = 0.;
            let mut area = 0.;
            // Compare the same lower face area across poses. The legs
            // are visible in a sit but largely hidden when loafing.
            let (hx, hy) = r.head_pos;
            let mut chin = 0.;
            let mut count = 0.;
            for (i, (before, after)) in original.iter().zip(pixels).enumerate() {
                assert_eq!(*before >> 24, after >> 24);
                if before >> 24 == 255 && before & 255 < 65 {
                    let reflected = (after & 255) as f32 - (before & 255) as f32;
                    gain += reflected;
                    area += 1.;
                    if ((i % n) as f32 - hx).abs() < 12.
                        && (6.0..16.0).contains(&((i / n) as f32 - hy))
                    {
                        chin += reflected;
                        count += 1.;
                    }
                }
            }
            assert!(area > 600. && count > 45.);
            (r.floor_anchor(), gain / area, chin / count)
        };
        let (foot, stand, _) = draw(pose::stand(), 0.);
        let (same, lifted, _) = draw(pose::stand(), 29.);
        assert_eq!(foot, same);
        let (_, _, sit) = draw(pose::sit(-1.), 0.);
        let (_, _, loaf) = draw(pose::loaf(-1.), 0.);
        assert!(stand > lifted * 1.5, "stand {stand}, lifted {lifted}");
        assert!(loaf > sit * 1.25, "loaf {loaf}, sit {sit}");
    }

    #[test]
    fn rolling_changes_the_texture_but_ball_light_follows_the_floor_and_height() {
        let mut ball = Pointer::default();
        let model = Design::default().preset(Style::Soccer);
        ball.set_model(&model);
        let r = 32.;
        let light = Light::color(0x38bfff, 100);
        let draw = |ball: &mut Pointer, lift: f32| {
            ball.simulate_thread(
                &model,
                1. / 60.,
                vec2(120., 120.),
                r,
                lift,
                Vec2::ZERO,
                Vec2::splat(300.),
                &[],
            );
            ball.raster_on_floor(&model, r, Some(0.));
            ball.illuminate(light, 1. / 60., r);
            let n = ball.side;
            let mut upper = 0i64;
            let mut lower = 0i64;
            for (i, (&a, &b)) in ball.pixels.iter().zip(ball.displayed()).enumerate() {
                assert_eq!(a >> 24, b >> 24);
                let normal = radial(i % n, i / n, n, r);
                if normal.length_squared() < 0.86 && normal.y.abs() > 0.35 {
                    let diff = a
                        .to_be_bytes()
                        .iter()
                        .zip(b.to_be_bytes())
                        .map(|(&a, b)| i64::from(a.abs_diff(b)))
                        .sum::<i64>();
                    if normal.y < 0. {
                        upper += diff;
                    } else {
                        lower += diff;
                    }
                }
            }
            assert!(lower > 2 * upper, "{lower} vs {upper}");
            lower
        };
        draw(&mut ball, 0.);
        ball.roll(vec2(67., -15.), r);
        let grounded = draw(&mut ball, 0.);
        let airborne = draw(&mut ball, 72.);
        assert!(grounded > airborne * 2);
    }

    #[test]
    fn opposite_floor_colours_light_opposite_hemispheres() {
        let sample = |light: Light, x: f32| {
            let point = Surface::sphere(vec2(x, 0.61), 0.).unwrap();
            light.shader().surface(0xff222222, point).to_be_bytes()
        };
        let warm = 0xff2020;
        let cool = 0x2020ff;
        let neutral = 0x585858;
        let l = Light {
            colors: [warm, cool, neutral, neutral, neutral],
            power: 100,
        };
        let r = Light {
            colors: [cool, warm, neutral, neutral, neutral],
            power: 100,
        };
        let left = sample(l, -0.6);
        let right = sample(l, 0.6);
        assert_eq!(left, sample(r, 0.6));
        assert_eq!(right, sample(r, -0.6));
        assert!(left[1] > left[3] + 25 && right[3] > right[1] + 25);
    }
}
