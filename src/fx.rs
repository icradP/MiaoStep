// SPDX-License-Identifier: AGPL-3.0-only
//! Small screen-facing accents on top of the 3D pass. Positions here are in
//! a 190-unit square so strokes keep their weight when the monitor DPI changes.
//! Sleep, waiting, hearts, purr, stars and speech are adapted from Mars-Sea/cat-cursor
//! 0.2.1, src/figure.rs and src/cat.rs (AGPL-3.0-only). MiaoStep uses its
//! own CPU rasterizer and cached Unicode labels for Windows.
use crate::{
    motion::Effects,
    pose::{Vec2 as P, vec2 as p},
};
use std::f32::consts::{PI, TAU};

pub(crate) const FOLLOW_NOTICE: &str = "mewo";

// A neutral outer penumbra stays readable on dark desktops. The tight
// contact core anchors both the cat and the sphere on light desktops.
// Composite underneath the art, never inside its hit mask.
pub(crate) fn ground_contact(pixels: &mut [u32], n: usize, at: P, r: f32, strength: f32) {
    if strength <= 0. || r <= 0. {
        return;
    }
    let center = at + p(0.13 * r, 0.04 * r);
    let rx = 1.55 * r;
    let ry = (rx * crate::motion::GROUND_Y).max(1.);
    for row in (center.y - ry).max(0.) as usize..((center.y + ry).ceil() as usize).min(n) {
        for col in (center.x - rx).max(0.) as usize..((center.x + rx).ceil() as usize).min(n) {
            let dst = &mut pixels[row * n + col];
            let gap = 255 - (*dst >> 24);
            if gap == 0 {
                continue;
            }
            let x = (col as f32 + 0.5 - center.x) / rx;
            let y = (row as f32 + 0.5 - center.y) / ry;
            let d = x * x + y * y;
            if d >= 1. {
                continue;
            }
            let mut shade = 0;
            over(&mut shade, 0xaba9a5, 0.18 * strength * fade(1. - d));
            over(&mut shade, 0x151421, 0.48 * strength * fade(1. - d * 2.65));
            let under = shade
                .to_le_bytes()
                .map(|v| ((v as u32 * gap + 127) / 255) as u8);
            *dst += u32::from_le_bytes(under);
        }
    }
}

const INK: u32 = 0x282334;
const PAPER: u32 = 0xfffefa;
const GOLD: u32 = 0xeab73c;
const GREY: u32 = 0x525257;

// The center is in output pixels. The other fields are model units and
// radians, independent of the monitor DPI and the pointer's hotspot.
pub(crate) struct Head {
    center: (f32, f32),
    height: f32,
    roll: f32,
    yaw: f32,
}

impl Head {
    pub(crate) fn new(
        center: (f32, f32),
        cat: &crate::Cat,
        pose: &crate::pose::Pose,
        yaw: f32,
    ) -> Self {
        Self {
            center,
            height: cat.head[1] * cat.cursor_scale,
            roll: pose.root_roll + pose.head_roll,
            yaw: yaw + pose.root_yaw + pose.head_yaw,
        }
    }

    fn forehead(&self, h: P) -> P {
        // Follow the tilt of the skull. The bundled wide-eyed kitten needs
        // the upper part of the forehead; tiny custom heads leave room above.
        let rise = (self.height - 4.75).max(11.);
        let (s, c) = self.roll.sin_cos();
        h + p(0.46 * self.yaw.sin() - s, -c) * rise
    }
}

fn inset(v: P, dx: f32, dy: f32) -> P {
    p(v.x.clamp(dx, 190. - dx), v.y.clamp(dy, 190. - dy))
}

fn fade(x: f32) -> f32 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// The backdrop is premultiplied. Round all channels the same way,
// including alpha, so a translucent edge cannot develop a light fringe.
pub(crate) fn over(dst: &mut u32, rgb: u32, a: f32) {
    let k = (a.clamp(0., 1.) * 255. + 0.5) as u32;
    if k == 0 {
        return;
    }
    let src = rgb | 0xff00_0000;
    if k == 255 {
        *dst = src;
        return;
    }
    let mix = |s: u32| {
        let v = ((src >> s) & 255) * k + ((*dst >> s) & 255) * (255 - k);
        ((v + 127) / 255) << s
    };
    *dst = mix(0) | mix(8) | mix(16) | mix(24);
}

#[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
mod lettering {
    use std::{cell::RefCell, rc::Rc};
    #[cfg(windows)]
    use std::ptr::null_mut;
    #[cfg(windows)]
    use windows_sys::{
        Win32::{Foundation::RECT, Graphics::Gdi::*},
        w,
    };

    pub(super) struct Mask {
        pub width: usize,
        pub height: usize,
        pub coverage: Vec<u8>,
    }

    impl Mask {
        pub(super) fn sample(&self, x: usize, y: usize, w: usize, h: usize) -> f32 {
            let coord = |p: usize, dst: usize, src: usize| {
                let u = ((p as f32 + 0.5) * src as f32 / dst as f32 - 0.5).max(0.);
                (u as usize, (u as usize + 1).min(src - 1), u.fract())
            };
            let (x0, x1, u) = coord(x, w, self.width);
            let (y0, y1, v) = coord(y, h, self.height);
            let row = |j: usize| {
                let k = j * self.width;
                f32::from(self.coverage[k + x0]) * (1. - u) + f32::from(self.coverage[k + x1]) * u
            };
            row(y0) * (1. - v) + row(y1) * v
        }
    }

    // Only a small monochrome mask survives the first frame. Never retain a
    // GDI handle, allocate a font per animation tick, or cache an unbounded
    // number of old messages when the user edits their settings.
    #[derive(Default)]
    struct Cache {
        text: String,
        n: usize,
        loud: bool,
        mask: Option<Rc<Mask>>,
    }
    thread_local! {
        static LABEL: RefCell<Cache> = RefCell::new(Cache::default());
    }
    pub(super) fn label(text: &str, n: usize, loud: bool) -> Option<Rc<Mask>> {
        // The short follow cue also fits the smallest desktop canvas.
        if text.is_empty() || n < 48 || (n < 64 && text != super::FOLLOW_NOTICE) {
            return None;
        }
        LABEL.with_borrow_mut(|cache| {
            if cache.n != n || cache.text != text || cache.loud != loud {
                cache.n = n;
                cache.loud = loud;
                cache.text = text.to_owned();
                cache.mask = raster(text, n, loud).map(Rc::new);
            }
            cache.mask.clone()
        })
    }

    #[cfg(windows)]
    struct Scratch {
        dc: HDC,
        bitmap: HBITMAP,
        font: HFONT,
    }
    #[cfg(windows)]
    impl Drop for Scratch {
        fn drop(&mut self) {
            unsafe {
                // Release the DC's selections before deleting its objects.
                RestoreDC(self.dc, -1);
                DeleteDC(self.dc);
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap);
                }
                if !self.font.is_null() {
                    DeleteObject(self.font);
                }
            }
        }
    }

    #[cfg(all(target_os = "macos", feature = "macos-app"))]
    fn raster(text: &str, n: usize, loud: bool) -> Option<Mask> {
        unsafe extern "C" {
            fn miaostep_raster_label(
                text: *const std::ffi::c_char,
                px: u32,
                max_w: u32,
                max_h: u32,
                out_buf: *mut u8,
                out_w: *mut u32,
                out_h: *mut u32,
            ) -> u8;
        }
        let max_w = (n * 4 / 5).clamp(32, 512);
        let lines = text.contains('\n');
        let letters = text
            .lines()
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(1)
            .max(1);
        let target = (n as f32 * if loud { 0.096 } else { 0.081 }).round() as usize;
        let px = target
            .clamp(if loud { 13 } else { 11 }, 64)
            .min((max_w / letters).max(8));
        let max_h = (px * if lines { 4 } else { 2 }).clamp(16, 256);
        let c_text = std::ffi::CString::new(text).ok()?;
        let mut buf = vec![0u8; max_w * max_h];
        let mut out_w = 0u32;
        let mut out_h = 0u32;
        let ok = unsafe {
            miaostep_raster_label(
                c_text.as_ptr(),
                px as u32,
                max_w as u32,
                max_h as u32,
                buf.as_mut_ptr(),
                &mut out_w,
                &mut out_h,
            )
        };
        if ok == 0 || out_w == 0 || out_h == 0 {
            return None;
        }
        let w = (out_w as usize).min(max_w);
        let h = (out_h as usize).min(max_h);
        buf.truncate(w * h);
        Some(Mask {
            width: w,
            height: h,
            coverage: buf,
        })
    }

    #[cfg(windows)]
    fn raster(text: &str, n: usize, loud: bool) -> Option<Mask> {
        let width = (n * 4 / 5).min(512);
        let lines = text.contains('\n');
        let letters = text
            .lines()
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(1)
            .max(1);
        let target = (n as f32 * if loud { 0.096 } else { 0.081 }).round() as usize;
        let px = target
            .clamp(if loud { 13 } else { 11 }, 64)
            .min((width / letters).max(8));
        let height = px * if lines { 4 } else { 2 };
        let wide: Vec<_> = text.encode_utf16().collect();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut scratch = Scratch {
                dc,
                bitmap: null_mut(),
                font: null_mut(),
            };
            if SaveDC(dc) == 0 {
                return None;
            }
            let mut data = null_mut();
            scratch.bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            if scratch.bitmap.is_null() || data.is_null() {
                return None;
            }
            scratch.font = CreateFontW(
                -(px as i32),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                w!("Microsoft YaHei UI"),
            );
            if scratch.font.is_null()
                || SelectObject(dc, scratch.bitmap).is_null()
                || SelectObject(dc, scratch.font).is_null()
            {
                return None;
            }
            let pixels = data.cast::<u32>();
            pixels.write_bytes(0, width * height);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0xffffff);
            let mut area = RECT {
                right: width as i32,
                bottom: height as i32,
                ..Default::default()
            };
            if DrawTextW(
                dc,
                wide.as_ptr(),
                wide.len() as i32,
                &mut area,
                DT_NOPREFIX
                    | DT_CENTER
                    | DT_END_ELLIPSIS
                    | if lines { 0 } else { DT_VCENTER | DT_SINGLELINE },
            ) == 0
                || GdiFlush() == 0
            {
                return None;
            }
            // GDI's high byte is not alpha. Read the white-on-black coverage.
            let src = std::slice::from_raw_parts(pixels, width * height);
            let (mut left, mut right, mut top, mut bottom) = (width, 0, height, 0);
            for (i, &v) in src.iter().enumerate() {
                if v & 255 != 0 {
                    left = left.min(i % width);
                    right = right.max(i % width + 1);
                    top = top.min(i / width);
                    bottom = i / width + 1;
                }
            }
            if bottom == 0 {
                return None;
            }
            let coverage = src
                .chunks_exact(width)
                .skip(top)
                .take(bottom - top)
                .flat_map(|row| row[left..right].iter().map(|v| *v as u8))
                .collect();
            Some(Mask {
                coverage,
                width: right - left,
                height: bottom - top,
            })
        }
    }
}

struct Canvas<'a> {
    buf: &'a mut [u32],
    n: usize,
    scale: f32,
    t: f32,
    below: bool,
}

impl Canvas<'_> {
    // Use analytic signed distance for an approximately one-pixel ramp.
    // Restrict each operation to the pixels in its own bounds.
    fn shape(&mut self, center: P, half: P, rgb: u32, alpha: f32, sdf: impl Fn(P) -> f32) {
        if alpha <= 0.001 {
            return;
        }
        let lo = (center - half) * self.scale - P::splat(1.);
        let hi = (center + half) * self.scale + P::splat(1.5);
        let inv = self.scale.recip();
        for y in lo.y as usize..(hi.y as usize).min(self.n) {
            let row = &mut self.buf[y * self.n..][..self.n];
            let local_y = (y as f32 + 0.5) * inv - center.y;
            let x0 = (lo.x as usize).min(self.n);
            let x1 = (hi.x as usize).min(self.n);
            for (i, dst) in row[x0..x1].iter_mut().enumerate() {
                let q = p(((i + x0) as f32 + 0.5) * inv - center.x, local_y);
                let a = (0.5 - sdf(q) * self.scale).clamp(0., 1.);
                over(dst, rgb, a * alpha);
            }
        }
    }

    fn dot(&mut self, c: P, r: f32, rgb: u32, a: f32) {
        self.shape(c, P::splat(r), rgb, a, |q| q.length() - r);
    }

    // A continuous ink contour shared by platform text, the vector
    // fallback and the little thought bubbles. The pen varies with angle,
    // never with time, so a resting line does not shimmer between frames.
    fn speech_oval(&mut self, c: P, r: P, pen: f32, alpha: f32) {
        if r.x <= 0. || r.y <= 0. || alpha <= 0.001 {
            return;
        }
        let nib = pen.max((0.96 / self.scale).min(r.y * 0.22));
        let wobble = (r.y * 0.092).min(1.55);
        let inv = p(1. / r.x, 1. / r.y);
        for (layer, ink) in [(1, PAPER), (0, INK), (-1, PAPER)] {
            self.shape(c, r + P::splat(nib * 1.7 + wobble * 1.6), ink, alpha, |v| {
                let u = p(v.x * inv.x, v.y * inv.y);
                let rr = u.length_squared();
                if rr < 0.01 {
                    return -r.y;
                }
                let d = rr.sqrt();
                let x = u.x / d;
                let y = u.y / d;
                // The first and last strokes lean slightly in opposite
                // directions. Higher harmonics add a subtle pen wobble.
                let xy = x * y;
                let curve = 1.06 * xy
                    + 0.48 * x * (1. - 4. * y * y)
                    + 0.21 * y * (1. - 12. * x * x + 16. * x * x * x * x);
                let width = nib * (1. + 0.19 * x - 0.12 * y + 0.18 * xy * (x * x - y * y));
                let offset = match layer {
                    1 => width * 0.5 + nib * 0.65,
                    0 => width * 0.5,
                    _ => -width * 0.5,
                };
                let slope = p(x * inv.x, y * inv.y).length();
                (d - 1.) / slope - wobble * curve - offset
            });
        }
    }

    // A polyline is drawn as a union, so round joins don't darken when the
    // whole mark fades out. Points may be in any orientation.
    fn stroke(&mut self, line: &[P], width: f32, rgb: u32, a: f32) {
        let radius = width * 0.5;
        let mut lo = line[0];
        let mut hi = lo;
        for &v in line.iter().skip(1) {
            lo = p(lo.x.min(v.x), lo.y.min(v.y));
            hi = p(hi.x.max(v.x), hi.y.max(v.y));
        }
        let mid = (lo + hi) * 0.5;
        self.shape(mid, (hi - lo) * 0.5 + P::splat(radius), rgb, a, |q| {
            let mut best = f32::MAX;
            for edge in line.windows(2) {
                let dir = edge[1] - edge[0];
                let pos = q + mid - edge[0];
                let along = (dir.dot(pos) / dir.length_squared().max(0.0001)).clamp(0., 1.);
                best = best.min((pos - dir * along).length_squared());
            }
            best.sqrt() - radius
        });
    }

    fn sleep(&mut self, from: P, to: P, amount: f32, near_top: f32) {
        // A new Z passes the same point every ~1.136 s in the captured
        // sleep loop. The three letters grow, rotate and drift outwards.
        for i in 0..3 {
            let t = (self.t / 3.4 + i as f32 / 3.).rem_euclid(1.);
            let a = amount * ((t * PI).sin() * 1.35).min(1.);
            // The regular path rises ~6 logical pixels between letters.
            let side = ((to.x - from.x).abs() / 24.).min(1.);
            let u = t * (t + (1. - t) * side);
            let c = inset(
                p(from.x + (to.x - from.x) * u, from.y + (to.y - from.y) * t),
                12.,
                12.,
            );
            let size = 1.6 + 3.35 * t;
            let tilt = 0.29 * t;
            let glyph = [(-0.8, -1.), (0.8, -1.), (-0.8, 1.), (0.8, 1.)]
                .map(|(x, y)| c + p(x + tilt * y, y - tilt * x) * size);
            let w = 1.9_f32.max(0.94 / self.scale);
            // At the rim the letters share a narrow strip with the ears.
            // Thin only the halo to keep consecutive strokes separate.
            self.stroke(&glyph, w + (2.85 - 2.3 * near_top), 0xf6f6f3, a);
            self.stroke(&glyph, w, 0x3a3a3a, a);
        }
    }

    fn hearts(&mut self, h: P, amount: f32) {
        // Each half tapers from a round lobe to the same point. Draw their
        // union so the middle stays free of seams during the fade.
        for (i, dx) in [-17., 15., 21.].into_iter().enumerate() {
            let t = (self.t / 1.3 + i as f32 / 3.).rem_euclid(1.);
            let r = if i == 1 { 2.5 } else { 1.4 } * fade(4. * t) * amount;
            if r < 0.05 {
                continue;
            }
            let c = inset(h + p(dx, -14. - 24. * t), 10., 10.);
            let a = amount * fade((1. - t) / 0.3);
            let axis = p(-0.95, 2.5) * r;
            for (rim, color) in [(1.3, PAPER), (0., GOLD)] {
                self.shape(c, P::splat(2. * r + 2.), color, a, |q| {
                    let v = p(q.x.abs() - 0.95 * r, q.y + 0.6 * r);
                    let u = (v.dot(axis) / axis.length_squared()).clamp(0., 1.);
                    (v - axis * u).length() - r * (1. - u) - 0.2 * u - rim
                });
            }
        }
    }

    fn purr(&mut self, h: P, amount: f32) {
        let base = inset(h + p(0., 4.), 41., 15.);
        for side in [-1., 1.] {
            for (j, strength) in [0.35, 0.75, 0.35].into_iter().enumerate() {
                let d = 28. + j as f32 * 3. + 0.7 * (self.t * 40.).sin();
                let arc = [-7.5, -2.5, 2.5, 7.5].map(|y| base + p(side * (d - 0.022 * y * y), y));
                self.stroke(
                    &arc,
                    1.1_f32.max(0.85 / self.scale),
                    GREY,
                    amount * strength,
                );
            }
        }
    }

    fn orbit(&mut self, h: P, amount: f32) {
        let c = inset(h - p(0., 20. + 15. * amount), 32., 17.);
        for i in 0..5 {
            let phase = self.t * 4. + i as f32 * TAU * 0.2;
            let (sn, cs) = phase.sin_cos();
            let point = c + p(cs * 20., sn * 6.);
            // Fold into one sector of a five-point star. In the folded
            // sector the nearest boundary is one short line segment.
            let spin = PI * 0.5 + 0.2 * sn;
            for (radius, color) in [(4.4, PAPER), (2.9, GOLD)] {
                let r = radius * amount;
                let tip = p(r, 0.);
                let d = p((PI * 0.2).cos(), (PI * 0.2).sin()) * (r * 0.45) - tip;
                self.shape(point, P::splat(r), color, amount, |q| {
                    let theta =
                        ((q.y.atan2(q.x) + spin + PI * 0.2).rem_euclid(TAU * 0.2) - PI * 0.2).abs();
                    let v = p(theta.cos(), theta.sin()) * q.length() - tip;
                    let closest = d * (v.dot(d) / d.length_squared()).clamp(0., 1.);
                    (v - closest).length() * (d.y * v.x - d.x * v.y).signum()
                });
            }
        }
    }

    fn loading(&mut self, forehead: P, roll: f32, amount: f32) {
        // Both Windows busy roles show the same eight white spokes. Their
        // brightness travels counterclockwise (screen Y points down), one
        // step per 100 ms. At 256 px the resulting wheel spans ~13 px.
        let c = inset(forehead, 11., 11.);
        let outer = 4.15_f32.max(2.42 / self.scale).min(6.);
        let width = 1.4_f32.max(0.88 / self.scale);
        for i in 0..8 {
            let phase = i as f32 / 8.;
            let (s, x) = (phase * TAU - roll).sin_cos();
            let age = (self.t * 1.25 + phase).rem_euclid(1.);
            let a = (0.18 + 0.82 * age) * amount;
            let d = p(x, s) * outer;
            let line = [c + d * 0.52, c + d];
            // Keep the spokes legible on pale or patterned custom skins.
            self.stroke(&line, width + 1., 0x090811, a * 0.49);
            self.stroke(&line, width, 0xffffff, a);
        }
    }

    #[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
    fn label_bubble(&mut self, h: P, half: P, amount: f32, loud: bool) -> P {
        let ink = if loud { 2.05 } else { 1.8 };
        // Enclose the corners of the actual glyph mask in the *inner*
        // ellipse. Long labels need extra vertical room at both ends.
        // At the smallest cursor sizes the ink and paper rim still need
        // physical pixels of clearance, even when the logical box fits.
        let pad = (2.8 / self.scale).max(6.);
        let x = (half.x * 1.33 + 6.).clamp(18., 87_f32.min(95. - pad));
        let corner = ((half.x + 1.6) / (x - 2.)).min(0.93);
        let y = ((half.y + 1.8) / (1. - corner * corner).sqrt() + 2.5).clamp(11.5, 77.);
        let radius = p(x, y);
        let drift = (self.t * 9.).sin() * 1.1;
        let c = inset(
            p(
                95. + (h.x - 95.) * 0.75 + 12.,
                h.y - 47. - (y - 13.).max(0.) + drift + 3. * (1. - amount),
            ),
            x + pad,
            y + pad,
        );
        for (rise, t, sz) in [(10., 0.36, 1.7), (4., 0.18, 2.55)] {
            let offset = (h.x - c.x) * t;
            let edge = y * (1. - (offset / x).powi(2)).max(0.).sqrt();
            let dot = inset(
                c + p(
                    offset,
                    if self.below {
                        -edge - rise
                    } else {
                        edge + rise
                    },
                ),
                sz + pad,
                sz + pad,
            );
            self.speech_oval(dot, p(sz * 1.06, sz), 1.22, amount);
        }
        self.speech_oval(c, radius, ink, amount);
        c
    }

    fn speak(&mut self, h: P, amount: f32, message: &str, loud: bool) {
        #[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
        {
            if let Some(mask) = lettering::label(message.trim(), self.n, loud) {
                // Fit tall, wrapped messages as one unit. This preserves the
                // original line break and doesn't shave off the outer glyphs.
                let fit = (self.scale * 25. / mask.height as f32).min(1.);
                let width = (mask.width as f32 * fit).round().max(1.) as usize;
                let height = (mask.height as f32 * fit).round().max(1.) as usize;
                let half = p(width as f32, height as f32) / (2. * self.scale);
                let c = self.label_bubble(h, half, amount, loud);
                let x = ((c.x - half.x) * self.scale).round().max(0.) as usize;
                let y = ((c.y - half.y) * self.scale).round().max(0.) as usize;
                for dy in 0..height {
                    if y + dy >= self.n {
                        break;
                    }
                    let start = (y + dy) * self.n + x.min(self.n);
                    let avail = self.n.saturating_sub(x).min(width);
                    for (dx, dst) in self.buf[start..start + avail].iter_mut().enumerate() {
                        let v = if width == mask.width && height == mask.height {
                            f32::from(mask.coverage[dy * width + dx])
                        } else {
                            mask.sample(dx, dy, width, height)
                        };
                        over(dst, INK, amount * v / 255.);
                    }
                }
                return;
            }
        }
        #[cfg(not(any(windows, all(target_os = "macos", feature = "macos-app"))))]
        let _ = message;
        // The original automatic voice opens from its center. Scale both
        // the tail and text with it; only enlarge for tiny cursor surfaces.
        let small = (0.74 / self.scale).clamp(1., 1.46);
        let size = if loud { 1.17 } else { 1. } * small;
        let open = size * amount;
        let length = if loud { 36.8 } else { 33.1 };
        let radius = p(length * 0.42 + 5.5, 9.);
        let margin = (2.8 / self.scale).max(4.);
        let c = inset(
            p(
                95. + (h.x - 95.) * 0.75 + 12.,
                h.y - 38. - (small - 1.) * 12.,
            ),
            (radius.x + 1.) * size + margin,
            (radius.y + 1.) * size + margin,
        );
        let step = p(0.35 * (c.x - h.x), c.y - h.y);
        let alpha = fade(amount / 0.22);
        for (t, r) in [(0.50, 1.6), (0.65, 2.4)] {
            let pad = (r + 2.1) * size + margin;
            let mut dot = h + step * t;
            if self.below {
                dot.y = 2. * c.y - dot.y;
            }
            let dot = inset(dot, pad, pad);
            self.speech_oval(dot, p(r + 0.6, r + 0.45) * open, 1.15 * open, alpha);
        }
        self.speech_oval(c, radius * open, 1.55 * open, alpha);
        // Hand-lettered paths keep the label independent of installed fonts.
        let w = (1.44_f32 * size).max(0.96 / self.scale) * amount;
        let shift = if loud { 0. } else { 3. };
        let zoom = 0.66 * open;
        let mut text = |pts: &[(f32, f32)]| {
            let mut coords = [P::ZERO; 10];
            for (v, &(x, y)) in coords.iter_mut().zip(pts) {
                *v = c + p(x + shift, y + x * 0.032) * zoom;
            }
            self.stroke(&coords[..pts.len()], w, INK, alpha);
        };
        text(&[
            (-24., 4.6),
            (-24., -4.7),
            (-20.1, 0.6),
            (-16.1, -4.8),
            (-16.1, 4.7),
        ]);
        text(&[(-6.8, -4.8), (-12.1, -4.8), (-12.1, 4.7), (-6.8, 4.7)]);
        text(&[(-12., -0.4), (-7.9, -0.4)]);
        text(&[
            (-0.2, -4.8),
            (-3.1, -3.7),
            (-4.0, -0.2),
            (-3.1, 3.4),
            (-0.2, 4.65),
            (2.7, 3.4),
            (3.55, -0.2),
            (2.7, -3.7),
            (-0.2, -4.8),
        ]);
        text(&[
            (6.6, -4.7),
            (9.1, 4.6),
            (12.35, -1.3),
            (15.6, 4.6),
            (18., -4.7),
        ]);
        if loud {
            text(&[(23., -4.9), (22.6, 0.8)]);
            self.dot(c + p(22.5, 5.) * zoom, w * 0.64, INK, alpha);
        }
    }
}
/// A tight contact star on the moving ball. The streaks radiate from
/// the surface under the pad, independently of the cursor and cat layer.
pub(crate) fn toy_contact(pixels: &mut [u32], n: usize, r: f32, normal: P, strength: f32) {
    if r <= 0. || n < 4 || strength <= 0. {
        return;
    }
    let mut brush = Canvas {
        buf: pixels,
        n,
        scale: 1.,
        t: 0.,
        below: false,
    };
    let at = P::splat(n as f32 * 0.5) + normal * (r * 0.70);
    let angle = normal.y.atan2(normal.x);
    let age = 1. - strength;
    let alpha = fade(strength / 0.55);
    let width = (r * 0.1).clamp(0.85, 2.8);
    let inner = r * (0.13 + 0.39 * age);
    for j in 0..7 {
        let (sn, cs) = (angle + TAU * j as f32 / 7.).sin_cos();
        let dir = p(cs, sn);
        let len = r * (if j % 2 == 0 { 0.70 } else { 0.54 } + 0.15 * age);
        let line = [at + dir * inner, at + dir * len];
        brush.stroke(&line, 2.7 * width, 0x302538, 0.87 * alpha);
        brush.stroke(&line, 1.36 * width, 0xfff6da, alpha);
    }
    let dot = (0.17 * r).max(1.1) * strength;
    brush.shape(at, P::splat(dot + 1.), PAPER, alpha, |q| q.length() - dot);
}

/// Emit one burst around the footprint of the planted paw(s). A raised
/// pat can end far short of the cursor, even outside its canvas.
pub(crate) fn paw_contact(
    pixels: &mut [u32],
    n: usize,
    hit: crate::model::Strike,
    pads: [(f32, f32); 2],
    (strength, heading): (f32, f32),
) {
    // A queued click can be winding up before the last pulse expires.
    if hit.reach < 0.86 || strength <= 0. || n < 16 || pixels.len() / n < n {
        return;
    }
    let scale = n as f32 / 190.;
    let [a, b] = pads.map(|(x, y)| p(x, y) / scale);
    let both = hit.mask == 3;
    let center = match hit.mask {
        1 => a,
        2 => b,
        _ => (a + b) * 0.5,
    };
    let above = hit.raised.is_some();
    let aim = hit.target / scale - center;
    let mut angle = if let Some(side) = hit.raised {
        // On a side view the pointer may be above the forehead. Tilt
        // those strokes away from the eyes, toward the outer wrist.
        let direction = aim.normalize_or_zero();
        let lateral = (direction.x * side).max(0.62) * side;
        lateral.atan2(direction.y.min(-0.22))
    } else {
        heading
    };
    let (l, t, r, bottom) = hit.clip;
    let low = p(l.max(0.), t.max(0.)) / scale;
    let high = p(r.min(n as f32), bottom.min(n as f32)) / scale;
    let inset = |x: f32, lo: f32, hi: f32| fade(1. - (x - lo) / 16.) - fade(1. - (hi - x) / 16.);
    let dx = inset(center.x, low.x, high.x);
    let dy = inset(center.y, low.y, high.y);
    let turn = dx.atan2(dy) - angle;
    angle += dx.abs().max(dy.abs()) * turn.sin().atan2(turn.cos());
    let phase = 1. - strength;
    let alpha = fade(strength / 0.66);
    let near = 7.5 + 8.5 * phase;
    let far = 14. + 3. * phase;
    let width = 1.75_f32.max(1.2 / scale);
    let halo = width + 2.05;
    let margin = halo * 0.5 + 0.6 / scale;
    let mut brush = Canvas {
        buf: pixels,
        n,
        scale,
        t: 0.,
        below: false,
    };
    let count = if both { 6 } else { 5 };
    let spread = if above { 0.75 } else { 1.34 } - 0.55 * dx.abs().min(dy.abs());
    for i in 0..count {
        let step = i as f32 * 2. / (count - 1) as f32 - 1.;
        let (s, c) = (angle + step * spread).sin_cos();
        let ray = p(s, c * if above { 1. } else { 0.61 + 0.25 * dy.abs() });
        let start = if !both {
            center
        } else if ray.dot(a - b) > 0. {
            a
        } else {
            b
        };
        let line = [start + ray * near, start + ray * far];
        if line.iter().any(|v| {
            v.x < low.x + margin
                || v.x > high.x - margin
                || v.y < low.y + margin
                || v.y > high.y - margin
        }) {
            continue;
        }
        brush.stroke(&line, halo, 0xfbfaf7, alpha);
        brush.stroke(&line, width, 0x353536, alpha);
    }
}

/// Five short strokes in the ground plane, centred at the *actual* pointer.
/// The compositor draws the cursor glyph last. Do not feed these pixels
/// into the spring that positions the cat near a monitor edge.
pub(crate) fn contact(
    pixels: &mut [u32],
    n: usize,
    mark: (i32, i32),
    (strength, yaw): (f32, f32),
    clip: (i32, i32, i32, i32),
) {
    if n < 16 || pixels.len() / n < n || strength <= 0. {
        return;
    }
    let scale = n as f32 / 190.;
    let c = p(mark.0 as f32, mark.1 as f32) / scale;
    let mut brush = Canvas {
        buf: pixels,
        n,
        scale,
        t: 0.,
        below: false,
    };
    // The tips move out a few pixels, then the dashes shorten from the
    // inside. Sampled at 200% the complete pulse spans about six frames.
    let u = 1. - strength;
    let alpha = fade(strength / 0.54);
    let near = 6.2 + 9.2 * u;
    let far = 13. + 3.5 * u;
    let w = 1.85_f32.max(1.15 / scale);
    let halo = w + 2.2;
    let margin = halo * scale * 0.5 + 0.6;
    // At an outer corner the normal fan can point entirely off screen.
    // Pivot it around the same fixed mark and narrow the spread so that
    // the inner rays still have room inside both edges of the monitor.
    let inward = |m: i32, lo: i32, hi: i32| {
        let reach = 15. * scale;
        fade(1. - (m - lo) as f32 / reach) - fade(1. - (hi - m) as f32 / reach)
    };
    let dx = inward(mark.0, clip.0, clip.2);
    let dy = inward(mark.1, clip.1, clip.3);
    let amount = dx.abs().max(dy.abs());
    let delta = dx.atan2(dy) - yaw;
    let yaw = yaw + amount * delta.sin().atan2(delta.cos());
    let step = 0.715 - 0.395 * dx.abs().min(dy.abs());
    for i in -2..=2 {
        let (s, d) = (yaw + i as f32 * step).sin_cos();
        let out = p(s, d * (0.40 + 0.39 * dy.abs()));
        let line = [c + out * near, c + out * far];
        // Skip rays heading off the monitor. Never shift the click point
        // to make space for an effect.
        if line.iter().any(|q| {
            let m = *q * scale;
            m.x < clip.0.max(0) as f32 + margin
                || m.y < clip.1.max(0) as f32 + margin
                || m.x > clip.2.min(n as i32) as f32 - margin
                || m.y > clip.3.min(n as i32) as f32 - margin
        }) {
            continue;
        }
        brush.stroke(&line, halo, 0xfbfaf7, alpha);
        brush.stroke(&line, w, 0x353536, alpha);
    }
}

pub(crate) fn letters(
    pixels: &mut [u32],
    n: usize,
    time: f32,
    amount: f32,
    from: P,
    to: P,
    near_top: f32,
) {
    if n < 16 || n > pixels.len() / n {
        return;
    }
    let scale = n as f32 / 190.;
    let mut canvas = Canvas {
        buf: pixels,
        n,
        scale,
        t: time,
        below: false,
    };
    canvas.sleep(from / scale, to / scale, amount, near_top);
}

pub(crate) struct Message<'a> {
    pub head: (f32, f32),
    pub time: f32,
    pub amount: f32,
    pub text: &'a str,
    pub loud: bool,
}
impl Message<'_> {
    pub(crate) fn paint(&self, pixels: &mut [u32], n: usize, below: bool) {
        if n < 16 || n > pixels.len() / n {
            return;
        }
        let mut canvas = Canvas {
            buf: pixels,
            n,
            scale: n as f32 / 190.,
            t: self.time,
            below,
        };
        let mut h = p(self.head.0, self.head.1) / canvas.scale;
        // The screen compositor positions the entire speech layer below
        // the body. Reverse just the tail. Glyphs must stay upright.
        if below {
            h.y = 128.;
        }
        canvas.speak(h, self.amount, self.text, self.loud);
    }
}
pub fn decorate(
    pixels: &mut [u32],
    n: usize,
    head: Head,
    time: f32,
    fx: Effects,
    text: &str,
    loud: bool,
) {
    if n < 16 || n > pixels.len() / n {
        return;
    }
    let mut b = Canvas {
        buf: pixels,
        n,
        scale: n as f32 / 190.,
        t: time,
        below: false,
    };
    let h = p(head.center.0, head.center.1) / b.scale;
    if fx.sleep > 0.01 {
        let side = if h.x < 148. { 1. } else { -1. };
        b.sleep(
            h + p(side * 20., -16.),
            h + p(side * 28., -40.),
            fx.sleep,
            0.,
        );
    }
    if fx.happy > 0.01 {
        b.hearts(h, fx.happy);
        b.purr(h, fx.happy);
    }
    if fx.dizzy > 0.01 {
        b.orbit(h, fx.dizzy);
    }
    if fx.loading > 0.01 && fx.meow < 0.98 {
        b.loading(head.forehead(h), head.roll, fx.loading * (1. - fx.meow));
    }
    if fx.meow > 0.01 {
        b.speak(h, fx.meow, text, loud);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(center: (f32, f32)) -> Head {
        Head {
            center,
            height: 20.,
            roll: 0.,
            yaw: 0.,
        }
    }

    fn still(fx: Effects, time: f32, text: &str, loud: bool) -> Vec<u32> {
        let mut frame = vec![0; 190 * 190];
        decorate(&mut frame, 190, head((95., 100.)), time, fx, text, loud);
        frame
    }

    #[test]
    fn sleep_letters_rise_and_repeat_every_three_point_four_seconds() {
        let fx = Effects {
            sleep: 1.,
            ..Effects::default()
        };
        let first = still(fx, 0., "", false);
        assert_eq!(first, still(fx, 3.4, "", false));
        assert!(first != still(fx, 0.53, "", false));
        assert!(
            first
                .iter()
                .enumerate()
                .filter(|(_, v)| **v != 0)
                .all(|(i, _)| i % 190 > 95 && i / 190 < 100)
        );
    }

    #[test]
    fn busy_wheel_sweeps_eight_forehead_spokes_in_eight_tenths() {
        let spinner = |t| {
            let mut frame = vec![0; 256 * 256];
            let fx = Effects {
                loading: 1.,
                ..Default::default()
            };
            // Center the wheel on the pixel at (128, 110).
            let h = head((128.5, 110.5 + 15.25 * 256. / 190.));
            decorate(&mut frame, 256, h, t, fx, "", false);
            frame
        };
        let first = spinner(0.);
        assert_eq!(first, spinner(0.8));
        assert_eq!(first[110 * 256 + 128], 0);
        for (i, &v) in first.iter().enumerate().filter(|(_, v)| **v != 0) {
            assert!((i % 256).abs_diff(128) <= 7);
            assert!((i / 256).abs_diff(110) <= 7);
            assert!(v & 255 >= (v >> 16) & 255);
        }
        for i in 0..8 {
            let frame = spinner(0.05 + i as f32 * 0.1);
            let brightness = [132, 131, 128, 125, 124, 125, 128, 131]
                .into_iter()
                .zip([110, 113, 114, 113, 110, 107, 106, 107])
                .map(|(x, y)| frame[y * 256 + x] & 255)
                .collect::<Vec<_>>();
            assert!(brightness.iter().all(|&a| a > 35));
            assert_eq!(brightness[7 - i], *brightness.iter().max().unwrap());
        }
    }

    #[test]
    fn loading_moves_with_the_head_and_yields_to_speech() {
        let mut h = head((95., 100.));
        let center = p(95., 100.);
        let front = h.forehead(center);
        h.roll = 0.17;
        assert!(h.forehead(center).x < front.x);
        h.roll = -0.17;
        assert!(h.forehead(center).x > front.x);
        let mut fx = Effects {
            meow: 1.,
            ..Default::default()
        };
        let speech = still(fx, 0.25, "", false);
        fx.loading = 1.;
        assert_eq!(speech, still(fx, 0.25, "", false));
        fx.loading = 0.;
        fx.meow = 0.5;
        let half = still(fx, 0.25, "", false);
        let area = |frame: &[u32]| frame.iter().filter(|&&v| v != 0).count();
        assert!(area(&half) * 2 < area(&speech));
    }

    #[test]
    fn gentle_shake_has_rising_hearts_and_two_sided_purr_hard_shake_has_five_stars() {
        let gentle = still(
            Effects {
                happy: 1.,
                ..Effects::default()
            },
            0.6,
            "",
            false,
        );
        assert!(gentle[..90 * 190].contains(&(0xff00_0000 | GOLD)));
        for columns in [58..71, 119..132] {
            assert!((99..107).any(|y| columns.clone().any(|x| gentle[y * 190 + x] != 0)));
        }
        let stars = still(
            Effects {
                dizzy: 1.,
                ..Effects::default()
            },
            0.,
            "",
            false,
        );
        for i in 0..5 {
            let (s, c) = (TAU * i as f32 / 5.).sin_cos();
            let x = (95. + 20. * c) as usize;
            let y = (65. + 6. * s) as usize;
            assert_eq!(stars[y * 190 + x], 0xff00_0000 | GOLD);
        }
    }

    #[test]
    fn louder_vector_voice_adds_an_exclamation_point() {
        let fx = Effects {
            meow: 1.,
            ..Effects::default()
        };
        let quiet = still(fx, 0., "", false);
        let loud = still(fx, 0., "", true);
        assert!(
            loud.iter().filter(|&&v| v != 0).count() > quiet.iter().filter(|&&v| v != 0).count()
        );
        let stem = 60 * 190 + 124;
        assert!(quiet[stem] & 255 > 200);
        assert!(loud[stem] & 255 < 100);
    }

    #[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
    #[test]
    fn speech_ovals_keep_a_transparent_margin_and_stable_ink() {
        for n in [48, 64, 112, 190, 320] {
            for text in ["mewo", "今天也一起玩吧！", "文件我先\n给你让开", ""] {
                for below in [false, true] {
                    let mut a = vec![0; n * n];
                    let mut b = a.clone();
                    let message = Message {
                        head: if below { (0., 0.) } else { (n as f32, 0.) },
                        text,
                        loud: true,
                        amount: 1.,
                        time: 0.4,
                    };
                    message.paint(&mut a, n, below);
                    message.paint(&mut b, n, below);
                    assert!(a == b && a.iter().any(|&v| v != 0));
                    for (i, &v) in a.iter().enumerate() {
                        if i % n == 0 || i / n == 0 || i % n == n - 1 || i / n == n - 1 {
                            assert_eq!(v, 0, "{text} at {n}px, below={below}, index={i}");
                        }
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn wrapped_drag_message_keeps_both_lines_using_full_glyphs() {
        for n in [112, 152, 168, 192, 224, 320] {
            let a = lettering::label("文件我先\n给你让开", n, true).unwrap();
            let b = lettering::label("文件我先", n, true).unwrap();
            let c = lettering::label("给你让开", n, true).unwrap();
            assert!(a.width <= n * 3 / 5);
            assert!(a.height >= b.height + c.height);
            let ink = |m: &lettering::Mask| m.coverage.iter().filter(|&&v| v > 0).count();
            assert_eq!(ink(&a), ink(&b) + ink(&c));
        }
    }

    #[cfg(windows)]
    #[test]
    fn unicode_voice_reuses_coverage_and_releases_old_messages() {
        use std::rc::Rc;
        let weak = {
            let a = lettering::label("你好喵！", 152, true).unwrap();
            let b = lettering::label("你好喵！", 152, true).unwrap();
            assert!(Rc::ptr_eq(&a, &b));
            assert!(a.coverage.iter().any(|&v| v > 160));
            Rc::downgrade(&a)
        };
        lettering::label("我在这里", 152, true).unwrap();
        assert!(weak.upgrade().is_none());
        let fx = Effects {
            meow: 1.,
            ..Effects::default()
        };
        let a = still(fx, 0., "喵喵！", false);
        assert!(a != still(fx, 0., "喵喵", false));
        assert!(still(fx, 0., "Hey!", false) != still(fx, 0., "Hey", false));
        assert!(a != still(fx, 0., "你好", false));
        assert!(a != still(fx, 0., "", false));
        for n in [64, 96, 112, 152, 192, 320] {
            for center in [(0., 0.), (n as f32, n as f32)] {
                let mut buf = vec![0; n * n];
                decorate(&mut buf, n, head(center), 0.4, fx, "测试八个中文文字", true);
                assert!(buf.iter().any(|&v| v != 0));
                for (i, &v) in buf.iter().enumerate() {
                    let [a, r, g, b] = v.to_be_bytes();
                    assert!(a >= r.max(g).max(b));
                    if i % n == 0 || i / n == 0 || i % n == n - 1 || i / n == n - 1 {
                        assert_eq!(v, 0, "clipped label at {n}px");
                    }
                }
            }
        }
    }

    #[test]
    fn inactive_effects_are_free_of_side_effects() {
        let mut buf = vec![0x51391301; 96 * 96];
        decorate(
            &mut buf,
            96,
            head((46., 38.)),
            1.,
            Effects::default(),
            "喵",
            true,
        );
        assert!(buf.iter().all(|&v| v == 0x51391301));
    }

    #[test]
    fn effects_keep_valid_alpha_and_clear_margins() {
        for n in [96usize, 152, 256] {
            for i in 1..=5 {
                let mut fx = Effects::default();
                match i {
                    1 => fx.meow = 1.,
                    2 => fx.happy = 1.,
                    3 => fx.loading = 1.,
                    4 => fx.sleep = 1.,
                    5 => fx.dizzy = 1.,
                    _ => unreachable!(),
                };
                for t in [0.1, 0.38, 1.1] {
                    let mut buf = vec![0; n * n];
                    decorate(&mut buf, n, head((0., 1.)), t, fx, "", true);
                    assert!(buf.iter().any(|v| v >> 24 > 20));
                    for (j, q) in buf.into_iter().enumerate() {
                        let [a, r, g, b] = q.to_be_bytes();
                        assert!(a >= r && a >= g && a >= b);
                        if j / n == 0 || j / n == n - 1 || j % n == 0 || j % n == n - 1 {
                            assert_eq!(q, 0, "effect {i} at {n}px intersects the surface border");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn dragging_and_clicking_do_not_draw_accessories() {
        let mut pixels = vec![0; 152 * 152];
        let fx = Effects {
            hold: 1.,
            impact: 1.,
            drag: 1.,
            text: 1.,
            ..Default::default()
        };
        decorate(&mut pixels, 152, head((76., 44.)), 1., fx, "", false);
        assert!(pixels.iter().all(|&v| v == 0));
    }
}
