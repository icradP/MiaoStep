// SPDX-License-Identifier: AGPL-3.0-only
//! Local diffuse light for all sprites. Display coordinates and beam widths
//! are logical points. Only a coarse palette, never a full screen, is retained.
use super::{focus, layout::DisplayRect};
use crate::{
    pose::{Vec2, Vec3, vec2, vec3},
    settings::Settings,
};
use std::sync::atomic::{AtomicU8, Ordering};

const W: usize = focus::WIDTH / 3;
const H: usize = focus::HEIGHT / 3;
static STATUS: AtomicU8 = AtomicU8::new(0);
// The panel may reuse the four incident colours at the cat, never the
// underlying grid. No sample is retained after the display feed stops.
static LAST: std::sync::Mutex<Option<[u32; 4]>> = std::sync::Mutex::new(None);

fn publish(colors: Option<[u32; 4]>) {
    if let Ok(mut last) = LAST.lock() {
        *last = colors;
    }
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

struct Palette {
    rect: DisplayRect,
    colors: Box<[Vec3]>,
}

impl Palette {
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
    pub(super) entry: Light,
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

    #[cfg(windows)]
    pub(crate) fn retain_occupied(&mut self) {
        self.palettes
            .retain(|map| self.targets.iter().any(|&p| contains(map.rect, p)));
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

    /// Both platform samplers supply the same 96×54 RGB grid. Reduce each
    /// 3×3 block before retaining it so small text and moving edges average out.
    pub(crate) fn update(&mut self, display: DisplayRect, pixels: &[u32]) {
        if pixels.len() != focus::CELLS || !self.wants(display) {
            return;
        }
        let idx = self
            .palettes
            .iter()
            .position(|m| m.rect == display)
            .unwrap_or_else(|| {
                if self.palettes.len() >= 16 {
                    self.palettes.remove(0);
                }
                self.palettes.push(Palette {
                    rect: display,
                    colors: vec![Vec3::ZERO; W * H].into_boxed_slice(),
                });
                self.palettes.len() - 1
            });
        let palette = &mut self.palettes[idx];
        for (i, color) in palette.colors.iter_mut().enumerate() {
            let start = (i / W) * 3 * focus::WIDTH + (i % W) * 3;
            let mut sum = Vec3::ZERO;
            for y in 0..3 {
                let base = start + y * focus::WIDTH;
                for &pixel in &pixels[base..base + 3] {
                    sum += rgb(pixel);
                }
            }
            *color = sum / 9.;
        }
        STATUS.store(2, Ordering::Relaxed);
    }

    pub(super) fn at(&mut self, cfg: &Settings, p: Vec2, spread: f32) -> Light {
        let fallback = Light::fixed(cfg);
        if !self.auto {
            return fallback;
        }
        self.targets.push(p);
        let Some(map) = self.palettes.iter().find(|m| contains(m.rect, p)) else {
            return fallback;
        };
        let r = spread.clamp(36., 150.);
        // Four broad, world-aligned lobes. An object between two windows
        // receives a different reflection on either side as it turns.
        let center = map.sample(p);
        let colors = [vec2(-r, 0.), vec2(r, 0.), vec2(0., -r), vec2(0., r)].map(|d| {
            let cross = vec2(-d.y, d.x) * 0.58;
            let local = map.sample(p + d) * 0.5
                + (map.sample(p + d + cross) + map.sample(p + d - cross)) * 0.25;
            pack(center.lerp(local, 0.78))
        });
        Light { colors, ..fallback }
    }
}

// Quantized samples let stationary toys skip a redraw after the light settles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Light {
    colors: [u32; 4],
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
            colors: [rgb; 4],
            power: power.min(100),
        }
    }

    pub(crate) fn active(self) -> bool {
        self.power != 0
    }

    pub(crate) fn ease(self, goal: Self, dt: f32) -> Self {
        if !self.active() || !goal.active() || self == goal {
            return goal;
        }
        let t = 1. - (-10. * dt.clamp(0.001, 0.25)).exp();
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
        let [l, r, t, b] = self.colors.map(rgb);
        Shader {
            center: (l + r + t + b) * 0.25,
            dx: (r - l) * 0.43,
            dy: (b - t) * 0.43,
            power: self.power as f32 * 0.01,
        }
    }

    pub(crate) fn paint(
        self,
        pixels: &mut [u32],
        side: usize,
        normal: impl Fn(usize, usize) -> Vec2,
    ) {
        if !self.active() || side == 0 {
            return;
        }
        let shader = self.shader();
        for (y, row) in pixels.chunks_exact_mut(side).enumerate() {
            for (x, pixel) in row.iter_mut().enumerate() {
                if *pixel >> 24 != 0 {
                    *pixel = shader.shade(*pixel, normal(x, y));
                }
            }
        }
    }
}

pub(crate) struct Shader {
    center: Vec3,
    dx: Vec3,
    dy: Vec3,
    power: f32,
}

impl Shader {
    /// Diffuse reflection preserves painted markings. A softer grazing
    /// reflection picks up light on dark fur and at the rim of the sphere.
    /// Work directly in premultiplied RGB so transparency and hit tests stay exact.
    pub(crate) fn shade(&self, pixel: u32, normal: Vec2) -> u32 {
        let [a, r, g, b] = pixel.to_be_bytes();
        if a == 0 {
            return 0;
        }
        let norm = normal.length_squared();
        let n = if norm > 1. {
            normal / norm.sqrt()
        } else {
            normal
        };
        let light = self.center + self.dx * n.x + self.dy * n.y;
        let key = (-0.6 * n.x - 0.8 * n.y).max(0.);
        let rim = n.length_squared();
        let bounce = 0.085 + 0.105 * key + 0.155 * rim;
        let channel = |c: u8, l: f32| {
            let l = l.clamp(0., 1.);
            let c = c as f32;
            let diffuse = c * (0.57 + 0.51 * l + 0.075 * key);
            let reflected = (a as f32 - c) * l * bounce;
            (c + self.power * (diffuse + reflected - c))
                .round()
                .clamp(0., a as f32) as u8
        };
        u32::from_be_bytes([
            a,
            channel(r, light.x),
            channel(g, light.y),
            channel(b, light.z),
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
        self.lighting.begin(cfg, desktop);
        let cursor = vec2(input.x, input.y);
        let center = cursor + vec2(frame.x, frame.y) + Vec2::splat(input.points * 0.5);
        let goal = if desktop {
            self.lighting.at(cfg, center, input.points * 0.56)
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
            let (position, radius) = ball.circle();
            let goal = self.lighting.at(cfg, position, radius * 2.5);
            ball.art.illuminate(goal, input.dt, radius * input.scale);
        }
        if let Some(portal) = self.portal.as_mut().or(self.toys.portal.as_mut())
            && let Some((pos, _)) = portal.layer()
        {
            let point = cursor + pos + Vec2::splat(input.points * 0.5);
            let goal = self.lighting.at(cfg, point, input.points * 0.56);
            self.lighting.entry = self.lighting.entry.ease(goal, input.dt);
            portal.illuminate_entry(self.lighting.entry);
        } else {
            self.lighting.entry = Light::default();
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
            self.lighting.at(
                cfg,
                cursor + self.pointer.center,
                cfg.radius(input.points) * 2.5,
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

    fn lit() -> Settings {
        Settings {
            ambient_enabled: true,
            ambient_strength: 90,
            ..Settings::desktop()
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
}
