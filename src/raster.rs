// SPDX-License-Identifier: AGPL-3.0-only
//! Orthographic CPU renderer. Sweep short tapered segments and solve per-ray
//! depths for ellipsoids. Keep the smooth outline separate from visibility.
#[cfg(any(
    target_arch = "x86_64",
    all(target_arch = "aarch64", target_feature = "neon")
))]
#[cfg_attr(target_arch = "aarch64", path = "raster/neon.rs")]
mod wide;
use crate::pose::{Vec3 as V, vec3 as v};
#[derive(Clone, Copy)]
pub struct Frame {
    pub o: V,
    pub x: V,
    pub y: V,
    pub z: V,
}
impl Frame {
    pub fn new(o: V, transform: impl Fn(V) -> V) -> Self {
        Self {
            o,
            x: transform(V::X),
            y: transform(V::Y),
            z: transform(V::Z),
        }
    }
    pub fn dir(&self, q: V) -> V {
        self.x * q.x + self.y * q.y + self.z * q.z
    }
    pub fn pos(&self, q: V) -> V {
        self.o + self.dir(q)
    }
    pub fn local(&self, q: V) -> V {
        let p = q - self.o;
        v(self.x.dot(p), self.y.dot(p), self.z.dot(p))
    }
}
#[derive(Clone, Copy)]
#[repr(C)]
struct Sample {
    d: f32,
    z: f32,
}
const EMPTY: Sample = Sample {
    d: 1000.,
    z: -1000.,
};
#[derive(Clone, Copy)]
struct Pixel {
    d: f32,
    edge: f32,
    z: f32,
    color: u32,
}
const OUTLINE: f32 = 2.95;
const BLANK: Pixel = Pixel {
    d: 1000.,
    edge: 1000.,
    z: -1000.,
    color: 0,
};
#[inline]
fn union(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-5 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.);
    a.min(b) - 0.25 * h * h / k
}
#[inline]
pub fn clamp(t: f32) -> f32 {
    t.clamp(0., 1.)
}
#[inline]
pub fn smooth(t: f32) -> f32 {
    let u = clamp(t);
    u * u * (3. - 2. * u)
}
#[inline]
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    if t <= 0. {
        return a;
    }
    if t >= 1. {
        return b;
    }
    let t = (t * 256. + 0.5) as u32;
    let rb = ((a & 0xff00ff) * (256 - t) + (b & 0xff00ff) * t) >> 8;
    let g = ((a & 0xff00) * (256 - t) + (b & 0xff00) * t) >> 8;
    (rb & 0xff00ff) | (g & 0xff00)
}
#[derive(Clone, Copy)]
struct Box2 {
    l: usize,
    r: usize,
    t: usize,
    b: usize,
}
impl Box2 {
    fn empty(n: usize) -> Self {
        Self {
            l: n,
            t: n,
            r: 0,
            b: 0,
        }
    }
    fn include(&mut self, rect: Self) {
        if rect.l < rect.r && rect.t < rect.b {
            self.l = self.l.min(rect.l);
            self.r = self.r.max(rect.r);
            self.t = self.t.min(rect.t);
            self.b = self.b.max(rect.b);
        }
    }
    fn include_ellipse(&mut self, x: f32, y: f32, rx: f32, ry: f32, n: usize) {
        // Include partial samples at the boundary before projecting
        // back to the output resolution.
        let l = ((x - rx - 1.).max(0.) as usize).min(n);
        let r = ((x + rx + 2.).max(0.) as usize).clamp(l, n);
        let t = ((y - ry - 1.).max(0.) as usize).min(n);
        let b = ((y + ry + 2.).max(0.) as usize).clamp(t, n);
        self.include(Self { l, r, t, b });
    }
}
pub struct Raster {
    pub line: Option<(u32, f32)>,
    pub seam_width: f32,
    pub current_tag: u8,
    // Camera pitch (sine, cosine) and the skin’s vertical framing offset.
    pub(crate) light_plane: (f32, f32, f32),
    pub n: usize,
    pub scale: f32,
    ox: f32,
    oy: f32,
    touched: Box2,
    painted: Box2,
    scratch: Vec<Sample>,
    pixels: Vec<Pixel>,
    pick_tags: Vec<u8>,
}
impl Raster {
    pub fn new(n: usize, span: f32, ground: f32) -> Self {
        Self {
            n,
            line: None,
            seam_width: 0.90,
            current_tag: 255,
            light_plane: (crate::motion::GROUND_Y, crate::motion::GROUND_HEIGHT, 0.),
            scale: n as f32 / span,
            ox: n as f32 * 0.5 - 0.5,
            oy: n as f32 * ground / span - 0.5,
            touched: Box2::empty(n),
            painted: Box2::empty(n),
            scratch: vec![EMPTY; n * n],
            pixels: vec![BLANK; n * n],
            pick_tags: Vec::new(),
        }
    }
    /// Highest visible surface at an output pixel, measured above the
    /// desk plane. Undo the camera pitch for each covered subsample.
    pub(crate) fn floor_height(&self, x: usize, y: usize, out: usize, sin: f32, cos: f32) -> f32 {
        let aa = self.n / out;
        let mut height = f32::NEG_INFINITY;
        for row in y * aa..(y + 1) * aa {
            let screen_y = (self.oy - row as f32) / self.scale;
            for col in x * aa..(x + 1) * aa {
                let p = self.pixels[row * self.n + col];
                height = height.max(cos * screen_y + sin * p.z);
            }
        }
        height
    }

    // Recover the antialiased fill only where the final ink or outline
    // contributed. Kept separate from the normal resolve so a free-standing
    // cat and the editor do not pay for a second full-size texture.
    pub(crate) fn contact_fill(&self, index: usize, out: usize) -> Option<u32> {
        if out == 0 || self.n < out || !self.n.is_multiple_of(out) || index >= out * out {
            return None;
        }
        let aa = self.n / out;
        let left = (index % out) * aa;
        let top = (index / out) * aa;
        let ink = self.line.map_or(0., |(_, w)| 0.45 * w);
        let half = 0.5 / self.scale;
        let mut boundary = false;
        let mut sums = [0u32; 4];
        for y in top..top + aa {
            for x in left..left + aa {
                let p = self.pixels[y * self.n + x];
                boundary |= p.edge < OUTLINE + half && p.d > -ink - half;
                let cover = clamp(0.5 - p.d * self.scale);
                let color = (p.color | 0xff000000).to_be_bytes();
                for (sum, c) in sums.iter_mut().zip(color) {
                    *sum += (c as f32 * cover + 0.5) as u32;
                }
            }
        }
        boundary.then(|| u32::from_be_bytes(sums.map(|v| (v / (aa * aa) as u32) as u8)))
    }

    pub fn enable_picking(&mut self, enabled: bool) {
        if enabled {
            if self.pick_tags.len() != self.n * self.n {
                self.pick_tags.clear();
                self.pick_tags.resize(self.n * self.n, 255);
            }
        } else {
            self.pick_tags.clear();
        }
    }
    // Depth of the visible fur at a projected point, before the tail
    // itself is drawn. No workshop picking buffer is needed.
    pub(crate) fn surface_depth(&self, x: f32, y: f32) -> Option<f32> {
        let col = (self.ox + x * self.scale).round() as isize;
        let row = (self.oy - y * self.scale).round() as isize;
        if col < 0 || row < 0 || col >= self.n as isize || row >= self.n as isize {
            return None;
        }
        let sample = &self.pixels[row as usize * self.n + col as usize];
        (sample.d <= 0.7).then_some(sample.z)
    }

    // Ground position is independent of the head, tail and the current
    // lift. The same camera compensation that projects the shadow also
    // maps every visible surface back to its distance from the desk.
    pub(crate) fn floor_anchor(&self) -> crate::pose::Vec2 {
        let inv = 1. / (self.n.max(1) as f32);
        crate::pose::vec2(
            self.ox + 0.5,
            self.oy + 0.5 - self.light_plane.2 * self.scale,
        ) * inv
    }

    /// Recover the actual front surface of this frame after depth testing,
    /// including poses where the cat, its head or the camera has rotated.
    pub(crate) fn light_surface(
        &self,
        x: usize,
        y: usize,
        out: usize,
    ) -> Option<crate::desktop::light::Surface> {
        let aa = self.n / out;
        let col = x * aa + aa / 2;
        let row = y * aa + aa / 2;
        if aa == 0 || col < aa || row < aa || col + aa >= self.n || row + aa >= self.n {
            return None;
        }
        let i = row * self.n + col;
        let p = self.pixels[i];
        if p.d > 0. || p.z <= -999. {
            return None;
        }
        let (s, c, shift) = self.light_plane;
        let up = (self.oy - row as f32) / self.scale - shift;
        let h = up * c + s * p.z;
        // Difference inside the same piece only. At a depth discontinuity
        // prefer the one-sided derivative to mixing a limb with the chest.
        let inv_step = self.scale / aa as f32;
        let slope = |before: usize, after: usize| {
            let a = self.pixels[before];
            let b = self.pixels[after];
            let da = (a.z - p.z) * inv_step;
            let db = (p.z - b.z) * inv_step;
            match (a.d <= 0. && da.abs() < 3.7, b.d <= 0. && db.abs() < 3.7) {
                (true, true) => (da + db) * 0.5,
                (true, false) => da,
                (false, true) => db,
                _ => 0.,
            }
        };
        let nx = slope(i - aa, i + aa);
        let ny = slope(i - aa * self.n, i + aa * self.n);
        let inv = (1. + nx * nx + ny * ny).sqrt().recip();
        let normal = v(nx, s - c * ny, c + s * ny) * inv;
        let foot = crate::pose::vec2((col as f32 - self.ox) / self.scale, p.z * c - up * s);
        // A closer surface between this point and the ground screens off
        // part of the emitter, e.g. a paw tucked under the chin.
        let reach = (self.scale * 6.).round().max(1.) as usize;
        let visibility = if row + reach < self.n && col >= reach && col + reach < self.n {
            let j = i + reach * self.n;
            let blocked = |at: usize| {
                let q = self.pixels[at];
                if q.d > 0. {
                    0.
                } else {
                    smooth((q.z - p.z - 2.) / 13.)
                }
            };
            1. - (0.18 * blocked(j) + 0.11 * (blocked(j - reach) + blocked(j + reach)))
        } else {
            1.
        };
        Some(crate::desktop::light::Surface {
            normal,
            foot: foot * (1. / 43.),
            height: h / 39.,
            visibility,
        })
    }
    pub fn sample_pick(&self, out: usize, ox_px: usize, oy_px: usize) -> Option<(u8, V)> {
        if out == 0 || self.pick_tags.len() != self.n * self.n {
            return None;
        }
        let aa = (self.n / out).max(1);
        let inv = 1. / self.scale;
        let mut best: Option<(f32, u8, V)> = None;
        for y in oy_px * aa..((oy_px + 1) * aa).min(self.n) {
            for x in ox_px * aa..((ox_px + 1) * aa).min(self.n) {
                let idx = y * self.n + x;
                let tag = self.pick_tags[idx];
                let p = self.pixels[idx];
                if tag < 10 && p.d <= 0.6 && best.is_none_or(|(bz, _, _)| p.z > bz) {
                    let pos = v((x as f32 - self.ox) * inv, (self.oy - y as f32) * inv, p.z);
                    best = Some((p.z, tag, pos));
                }
            }
        }
        best.map(|(_, tag, pos)| (tag, pos))
    }
    pub fn reconfigure(&mut self, n: usize, span: f32, ground: f32, offset: crate::pose::Vec2) {
        if self.n != n {
            *self = Self::new(n, span, ground);
        }
        self.scale = n as f32 / span;
        self.ox = n as f32 * 0.5 - 0.5 + offset.x;
        self.oy = n as f32 * ground / span - 0.5 + offset.y;
    }
    pub fn clear(&mut self) {
        // Only the previous silhouette can contain nonblank depth.
        let rect = std::mem::replace(&mut self.painted, Box2::empty(self.n));
        let has_picks = self.pick_tags.len() == self.n * self.n;
        for j in rect.t..rect.b {
            self.pixels[j * self.n + rect.l..j * self.n + rect.r].fill(BLANK);
            if has_picks {
                self.pick_tags[j * self.n + rect.l..j * self.n + rect.r].fill(255);
            }
        }
    }
    fn bounds(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> Box2 {
        let s = self.scale;
        let l = ((self.ox + (x0 - 10.) * s).max(0.) as usize).min(self.n);
        let r = ((self.ox + (x1 + 10.) * s + 2.).max(0.) as usize).clamp(l, self.n);
        let t = ((self.oy - (y1 + 10.) * s).max(0.) as usize).min(self.n);
        let b = ((self.oy - (y0 - 10.) * s + 2.).max(0.) as usize).clamp(t, self.n);
        let rect = Box2 { l, r, t, b };
        self.touched.include(rect);
        rect
    }
    #[inline]
    fn plot(s: &mut Sample, d: f32, z: f32, k: f32) {
        if s.d > 0. && d < s.d {
            s.z = z;
        } else if d <= 0. {
            s.z = s.z.max(z);
        }
        s.d = union(s.d, d, k);
    }
    pub fn ellipsoid(&mut self, f: Frame, r: V) {
        self.trimmed_ellipsoid(f, r, |_| f32::NEG_INFINITY);
    }
    // Intersect an analytic ellipsoid with a trim line on its surface.
    // The closure returns a signed distance (negative inside), in rig units.
    pub fn trimmed_ellipsoid(&mut self, f: Frame, r: V, cut: impl Fn(V) -> f32) {
        let (a, b, c) = (f.x / r.x, f.y / r.y, f.z / r.z);
        let xx = a.x * a.x + b.x * b.x + c.x * c.x;
        let yy = a.y * a.y + b.y * b.y + c.y * c.y;
        let zz = a.z * a.z + b.z * b.z + c.z * c.z;
        let xy = a.x * a.y + b.x * b.y + c.x * c.y;
        let xz = a.x * a.z + b.x * b.z + c.x * c.z;
        let yz = a.y * a.z + b.y * b.z + c.y * c.z;
        let iz = 1. / zz;
        let (aa, ab, bb) = (xx - xz * xz * iz, xy - xz * yz * iz, yy - yz * yz * iz);
        let rad = r.x.max(r.y).max(r.z);
        let rect = self.bounds(f.o.x - rad, f.o.y - rad, f.o.x + rad, f.o.y + rad);
        let inv = 1. / self.scale;
        for j in rect.t..rect.b {
            let y = (self.oy - j as f32) * inv - f.o.y;
            for i in rect.l..rect.r {
                let x = (i as f32 - self.ox) * inv - f.o.x;
                let gx = aa * x + ab * y;
                let gy = ab * x + bb * y;
                let q = (gx * x + gy * y).max(0.);
                let d = if q < 0.0001 {
                    -rad
                } else {
                    (q - q.sqrt()) / (gx * gx + gy * gy).sqrt()
                };
                let idx = j * self.n + i;
                let mid = f.o.z - (xz * x + yz * y) * iz;
                let half = ((1. - q) * iz).max(0.).sqrt();
                let mut z = mid + half;
                let trim = |depth| cut(v(x + f.o.x, y + f.o.y, depth));
                let mut edge = trim(z);
                // At grazing angles the cut can expose a side wall. Trace
                // only the missing portion up to the previous solid surface.
                if edge > 0. && half > 0. {
                    let prev = self.pixels[idx];
                    let stop = if prev.d < 0. {
                        prev.z.max(mid - half)
                    } else {
                        mid - half
                    };
                    let mut last = z;
                    for _ in 0..16 {
                        if last <= stop {
                            break;
                        }
                        let next = (last - (edge * 0.72).clamp(0.38, 2.6)).max(stop);
                        let value = trim(next);
                        if value <= 0. {
                            z = last - (last - next) * edge / (edge - value);
                            edge = stop - z;
                            break;
                        }
                        edge = value;
                        last = next;
                    }
                }
                Self::plot(&mut self.scratch[idx], d.max(edge), z, 0.25);
            }
        }
    }
    // Project the conical envelope, then maximize z(t)+sqrt(r(t)^2-distance(t)^2)
    // along the segment, including the two ball caps. This keeps a paw above
    // the floor and hides the far half of the tail when the cat turns.
    pub fn sweep(&mut self, a: V, ra: f32, b: V, rb: f32, k: f32) {
        self.sweep_rays::<true>(a, ra, b, rb, k)
    }

    fn sweep_rays<const PACKED: bool>(&mut self, a: V, ra: f32, b: V, rb: f32, k: f32) {
        let k = k.max(1e-5);
        let rect = self.bounds(
            (a.x - ra).min(b.x - rb),
            (a.y - ra).min(b.y - rb),
            (a.x + ra).max(b.x + rb),
            (a.y + ra).max(b.y + rb),
        );
        let inv = 1. / self.scale;
        let delta = b - a;
        let dr = rb - ra;
        let l2 = delta.x * delta.x + delta.y * delta.y;
        let c = l2 - dr * dr;
        let il = 1. / l2.max(0.000001);
        let tilt = dr / c.max(0.000001).sqrt();
        let slope = delta.z / (c * (c + delta.z * delta.z)).max(0.000001).sqrt();
        #[cfg(target_arch = "x86_64")]
        let avx = PACKED && c > 0.00001 && std::is_x86_feature_detected!("avx");
        #[cfg(target_arch = "x86_64")]
        let rect = if avx && rect.l < rect.r {
            // bounds() adds ten model units, beyond the 9.6 distance
            // cutoff. Finish the row in full vectors when there is room
            // in the canvas, even for short, overlapping ear segments.
            let r = rect.l + (rect.r - rect.l).next_multiple_of(8);
            let rect = Box2 {
                r: r.min(self.n),
                ..rect
            };
            self.touched.include(rect);
            rect
        } else {
            rect
        };
        for j in rect.t..rect.b {
            let y = (self.oy - j as f32) * inv - a.y;
            let start = rect.l;
            #[cfg(any(
                target_arch = "x86_64",
                all(target_arch = "aarch64", target_feature = "neon")
            ))]
            let start = if PACKED && c > 0.00001 {
                let row = &mut self.scratch[j * self.n + start..j * self.n + rect.r];
                #[cfg(target_arch = "x86_64")]
                let (row, start) = if avx {
                    let (groups, rest) = row.as_chunks_mut::<8>();
                    // SAFETY: AVX support (including OS context switching) was
                    // checked above. Only complete groups are passed here.
                    unsafe {
                        wide::sweep8(
                            groups, start, self.ox, inv, a, ra, delta, dr, y, l2, c, il, tilt,
                            slope, k,
                        );
                    }
                    (rest, start + groups.len() * 8)
                } else {
                    (row, start)
                };
                let groups = row.as_chunks_mut::<4>().0;
                // SAFETY: SSE2 is baseline on x86-64. ARM requires NEON above.
                if !groups.is_empty() {
                    unsafe {
                        wide::sweep(
                            groups, start, self.ox, inv, a, ra, delta, dr, y, l2, c, il, tilt,
                            slope, k,
                        );
                    }
                }
                start + 4 * groups.len()
            } else {
                start
            };
            for i in start..rect.r {
                let x = (i as f32 - self.ox) * inv - a.x;
                let p2 = x * x + y * y;
                let dot = x * delta.x + y * delta.y;
                let t = if c > 0.00001 {
                    clamp((dot + tilt * (p2 * l2 - dot * dot).max(0.).sqrt()) * il)
                } else if dr > 0. {
                    1.
                } else {
                    0.
                };
                let d = (p2 + t * (l2 * t - 2. * dot)).max(0.).sqrt() - ra - dr * t;
                if d > 9.6 {
                    continue;
                }
                let mut z = a.z + delta.z * t;
                if d <= 0. {
                    let base = ra * ra - p2;
                    let bb = dot + ra * dr;
                    if c > 0.00001 {
                        let mid = bb / c;
                        let h2 = (base + mid * bb).max(0.);
                        let u = clamp(mid + slope * h2.sqrt());
                        z = a.z + delta.z * u + (base + u * (2. * bb - u * c)).max(0.).sqrt();
                    } else {
                        let end = base + 2. * bb - c;
                        if base >= 0. {
                            z = a.z + base.sqrt();
                        }
                        if end >= 0. {
                            let far = b.z + end.sqrt();
                            z = if base < 0. { far } else { z.max(far) };
                        }
                    }
                }
                Self::plot(&mut self.scratch[j * self.n + i], d, z, k);
            }
        }
    }
    // "seam" controls the subtle interior line where two volumes at different depths overlap.
    pub fn layer(&mut self, k: f32, seam: f32, paint: impl Fn(V) -> u32) {
        self.layer_with_distance(k, seam, |p, _| paint(p));
    }

    // Signed distance to this layer's visible contour, before merging it
    // with the body. This allows short creases where two limbs touch.
    pub fn layer_with_distance(&mut self, k: f32, seam: f32, paint: impl Fn(V, f32) -> u32) {
        let rect = std::mem::replace(&mut self.touched, Box2::empty(self.n));
        self.painted.include(rect);
        let inv = 1. / self.scale;
        let has_picks = self.pick_tags.len() == self.n * self.n;
        let tag = self.current_tag;
        for j in rect.t..rect.b {
            for i in rect.l..rect.r {
                let idx = j * self.n + i;
                let s = std::mem::replace(&mut self.scratch[idx], EMPTY);
                if s.d > 9.8 {
                    continue;
                }
                let p = &mut self.pixels[idx];
                let near = if p.d > 0. {
                    s.d < p.d
                } else {
                    s.d <= 0. && s.z > p.z
                };
                let (fd, bd, dz) = if near {
                    (s.d, p.d, s.z - p.z)
                } else {
                    (p.d, s.d, p.z - s.z)
                };
                if near {
                    p.z = s.z;
                    p.color = paint(
                        v((i as f32 - self.ox) * inv, (self.oy - j as f32) * inv, s.z),
                        s.d,
                    );
                    if has_picks {
                        self.pick_tags[idx] = tag;
                    }
                }
                if fd.abs() < 1.4 && bd < -0.5 && dz > 2.5 && seam > 0. {
                    let t = clamp(0.5 + (self.seam_width - fd.abs()) * self.scale)
                        * smooth((-bd - 0.5) * 0.35)
                        * smooth((dz - 2.5) * 0.12);
                    let line = if let Some((color, _)) = self.line {
                        color
                    } else if (p.color >> 8) & 255 > 105 {
                        0x251c27
                    } else {
                        0x8e8e8e
                    };
                    p.color = mix(p.color, line, t * seam);
                }
                p.d = union(p.d, s.d, k);
                p.edge = union(p.edge, s.d, k + 1.65);
            }
        }
    }
    pub fn finish(
        &self,
        out: usize,
        edge: u32,
        shadow: [f32; 3],
        mark: Option<(u32, u32)>,
        shift: V,
    ) -> Vec<u32> {
        let mut buf = Vec::new();
        self.finish_into(&mut buf, out, edge, shadow, mark, shift);
        buf
    }
    pub fn finish_into(
        &self,
        buf: &mut Vec<u32>,
        out: usize,
        edge: u32,
        shadow: [f32; 3],
        mark: Option<(u32, u32)>,
        shift: V,
    ) {
        if out == 0 {
            buf.clear();
            return;
        }
        let aa = (self.n / out).max(1);
        match aa {
            1 => self.resolve_into(buf, out, 1, edge, shadow, mark, shift),
            2 => self.resolve_into(buf, out, 2, edge, shadow, mark, shift),
            _ => self.resolve_into(buf, out, aa, edge, shadow, mark, shift),
        }
    }
    fn resolve_body(&self, buf: &mut [u32], edge: u32) {
        let rect = self.painted;
        if rect.l >= rect.r {
            return;
        }
        let scale = self.scale;
        let ink = self.line.map_or(0., |(_, width)| width * 0.45);
        for y in rect.t..rect.b {
            let range = y * self.n + rect.l..y * self.n + rect.r;
            for (dst, p) in buf[range.clone()].iter_mut().zip(&self.pixels[range]) {
                if p.edge > 4.1 {
                    continue;
                }
                let alpha = clamp(0.5 + (OUTLINE - p.edge) * scale);
                if alpha == 0. {
                    continue;
                }
                if alpha == 1. && (p.d + ink) * scale <= -0.5 {
                    *dst = p.color | 0xff00_0000;
                    continue;
                }
                let rgb = self.edge_color(*p, edge);
                if alpha == 1. {
                    *dst = rgb | 0xff00_0000;
                } else {
                    let byte = |c: u32| (c as f32 * alpha + 0.5) as u32;
                    *dst = byte(255) << 24
                        | byte(rgb >> 16 & 255) << 16
                        | byte(rgb >> 8 & 255) << 8
                        | byte(rgb & 255);
                }
            }
        }
    }

    #[inline]
    fn edge_color(&self, p: Pixel, edge: u32) -> u32 {
        if let Some((ink, w)) = self.line {
            mix(
                edge,
                mix(ink, p.color, 0.5 - (p.d + w * 0.45) * self.scale),
                0.5 + (w * 0.55 - p.d) * self.scale,
            )
        } else {
            mix(edge, p.color, 0.5 - p.d * self.scale)
        }
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn resolve_into(
        &self,
        buf: &mut Vec<u32>,
        out: usize,
        aa: usize,
        edge: u32,
        shadow: [f32; 3],
        mark: Option<(u32, u32)>,
        shift: V,
    ) {
        let len = out * out;
        if buf.len() == len {
            buf.fill(0);
        } else {
            buf.clear();
            buf.resize(len, 0);
        }
        let [rx, ry, opacity] = shadow;
        // Native-size desktop images have a separate floor shadow and
        // pointer. Resolve them directly without marker distance, shadow
        // geometry or sample accumulation on every pixel.
        if aa == 1 && self.n == out && self.scale >= 0.5 && opacity == 0. && mark.is_none() {
            self.resolve_body(buf, edge);
            return;
        }
        let (mx, my) = mark.map_or((-1000., -1000.), |(x, y)| {
            (
                (x as f32 + 0.5) * aa as f32 - 0.5,
                (y as f32 + 0.5) * aa as f32 - 0.5,
            )
        });
        let dot = (2.45 * self.scale).max(1.45 * aa as f32);
        let inv = 1. / self.scale;
        // Everything outside the silhouette, shadow and optional marker
        // is transparent. A tall cursor often has more than 70% padding.
        let mut rect = self.painted;
        rect.include_ellipse(
            self.ox + shift.x * self.scale,
            self.oy - shift.y * self.scale,
            rx.max(0.1) * self.scale,
            ry.max(0.1) * self.scale,
            self.n,
        );
        if mark.is_some() {
            rect.include_ellipse(mx, my, 2. * dot, 2. * dot, self.n);
        }
        for j in rect.t / aa..rect.b.div_ceil(aa).min(out) {
            for i in rect.l / aa..rect.r.div_ceil(aa).min(out) {
                let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
                for y in j * aa..(j + 1) * aa {
                    let sy = ((self.oy - y as f32) * inv - shift.y) / ry.max(0.1);
                    for x in i * aa..(i + 1) * aa {
                        let p = self.pixels[y * self.n + x];
                        let sx = ((x as f32 - self.ox) * inv - shift.x) / rx.max(0.1);
                        let md = (x as f32 - mx).powi(2) + (y as f32 - my).powi(2);
                        if p.edge > 4.1 && sx * sx + sy * sy > 1. && md > (dot * 2.).powi(2) {
                            continue;
                        }
                        let shade = opacity * clamp(1. - sx * sx - sy * sy).powi(2);
                        let stroke = clamp(0.5 + (OUTLINE - p.edge) * self.scale);
                        let mut rgb = self.edge_color(p, edge);
                        let mut alpha = stroke + shade * (1. - stroke);
                        if stroke < 1. && alpha > 0. {
                            rgb = mix(0, rgb, stroke / alpha)
                        }
                        if md < (dot * 2.).powi(2) {
                            let dist = md.sqrt() - dot;
                            let w = clamp(0.5 + 1.1 * self.scale - dist);
                            let new_a = alpha + w * (1. - alpha);
                            rgb = mix(
                                rgb,
                                mix(0xffffff, 0xe9b637, 0.5 - dist),
                                w / new_a.max(0.0001),
                            );
                            alpha = new_a;
                        }
                        a += (alpha * 255. + 0.5) as u32;
                        r += (((rgb >> 16) & 255) as f32 * alpha + 0.5) as u32;
                        g += (((rgb >> 8) & 255) as f32 * alpha + 0.5) as u32;
                        b += ((rgb & 255) as f32 * alpha + 0.5) as u32;
                    }
                }
                let div = (aa * aa) as u32;
                buf[j * out + i] =
                    ((a / div) << 24) | ((r / div) << 16) | ((g / div) << 8) | (b / div);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimmed_ellipsoid_has_a_solid_cut_surface() {
        let mut raster = Raster::new(97, 48.5, 24.25);
        let f = Frame::new(V::ZERO, |p| p);
        raster.trimmed_ellipsoid(f, v(12., 10., 9.), |p| p.z - 2.);
        raster.layer(0.2, 0., |_| 0x391224);
        for i in (48 - 16)..=(48 + 16) {
            let p = raster.pixels[48 * 97 + i];
            assert!(p.d < 0. && (p.z - 2.).abs() < 0.001);
        }
    }

    #[test]
    fn packed_rays_match_individual_rays_in_depth_and_distance() {
        for n in [64, 96, 152, 227, 304, 320, 448] {
            let mut packed = Raster::new(n, 120., 83.);
            let mut individual = Raster::new(n, 120., 83.);
            for i in 0..30 {
                let t = i as f32 * 0.463;
                let a = v(56. * t.sin(), 18. + 41. * (t * 2.).cos(), -10. * t.cos());
                let b = a + v(21. * t.cos(), 29. * t.sin(), 14. * t.sin());
                for (p, rp, q, rq) in [
                    (a, 5.25, b, 1.25),
                    (b, 2., a, 2.),
                    (b, 3., a, 6.),
                    (a, 2., a + V::Z, 5.),
                ] {
                    packed.sweep_rays::<true>(p, rp, q, rq, 1.45);
                    individual.sweep_rays::<false>(p, rp, q, rq, 1.45);
                }
                for (j, (p, s)) in packed.scratch.iter().zip(&individual.scratch).enumerate() {
                    assert_eq!((p.d, p.z), (s.d, s.z), "canvas {n}, turn {i}, sample {j}");
                }
            }
        }
    }

    #[test]
    fn native_body_resolve_matches_full_composition_at_every_edge() {
        for n in [96, 189, 256, 512] {
            let mut r = Raster::new(n, 190., 126.);
            for line in [None, Some((0xc08060, 0.9))] {
                r.line = line;
                for x in [-93., 9.25, 84.75] {
                    r.clear();
                    let a = v(x, 12., 5.);
                    r.sweep(a, 22., a + v(13., 37., -4.), 9., 1.2);
                    r.layer(4., 1., |_| 0x182af0);
                    r.sweep(a, 10., a + v(-21., 10., 17.), 3., 1.5);
                    r.layer(1., 0.9, |_| 0xf8a256);
                    let body = r.finish(n, 0xfff9ed, [30., 15., 0.], None, V::ZERO);
                    // An off-canvas marker selects the general compositor
                    // while contributing no samples.
                    let full = r.finish(n, 0xfff9ed, [30., 15., 0.], Some((2048, 2048)), V::ZERO);
                    assert!(body == full, "size {n}, ink {line:?}, x={x}");
                }
            }
        }
    }

    #[test]
    fn cropped_resolve_preserves_shadow_and_marker_and_clear_removes_the_last_pose() {
        for (n, out) in [
            (64, 64),
            (152, 76),
            (227, 227),
            (304, 152),
            (315, 105),
            (320, 320),
        ] {
            let mut raster = Raster::new(n, 159., 110.);
            for i in 0..16 {
                raster.clear();
                assert!(raster.pixels.iter().all(|p| p.d == BLANK.d
                    && p.z == BLANK.z
                    && p.edge == BLANK.edge
                    && p.color == 0));
                let t = 2.1 * i as f32;
                let a = v(t.cos() * 78., 42. + t.sin() * 73., 0.);
                if i % 4 != 0 {
                    raster.sweep(a, 9., a + V::Y * 15., 5., 1.);
                    raster.layer(1., 1., |_| 0xaabb55);
                }
                let shift = v(t.sin() * 110., 15. + t.cos() * 70., 0.);
                let mark =
                    (i % 3 != 1).then_some((i * (out as u32 - 1) / 15, (i % 2) * (out as u32 - 1)));
                let render = |r: &Raster| r.finish(out, 0x112233, [14., 5., 0.35], mark, shift);
                let cropped = render(&raster);
                let bounds = std::mem::replace(
                    &mut raster.painted,
                    Box2 {
                        l: 0,
                        t: 0,
                        r: n,
                        b: n,
                    },
                );
                assert!(cropped == render(&raster), "canvas {n} to {out}, turn {i}");
                raster.painted = bounds;
            }
        }
    }
}
