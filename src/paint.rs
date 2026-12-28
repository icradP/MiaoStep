// SPDX-License-Identifier: AGPL-3.0-only
//! Per-bone 3D surface texture painting, multi-layer compositing, compact RLE+Base64
//! persistence inside character JSON files, and multi-pose 3D volumetric brush projection.

use crate::{
    pose::{Vec3 as V, vec3 as v},
    raster::{Frame, clamp, smooth},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{collections::BTreeMap, f32::consts::TAU, sync::OnceLock};

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PaintSurface {
    Head,
    Torso,
    EarL,
    EarR,
    Fl,
    Fr,
    Bl,
    Br,
    Tail,
    Hair,
}

impl PaintSurface {
    pub const ALL: [Self; 10] = [
        Self::Head,
        Self::Torso,
        Self::EarL,
        Self::EarR,
        Self::Fl,
        Self::Fr,
        Self::Bl,
        Self::Br,
        Self::Tail,
        Self::Hair,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Head => 0,
            Self::Torso => 1,
            Self::EarL => 2,
            Self::EarR => 3,
            Self::Fl => 4,
            Self::Fr => 5,
            Self::Bl => 6,
            Self::Br => 7,
            Self::Tail => 8,
            Self::Hair => 9,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Head),
            1 => Some(Self::Torso),
            2 => Some(Self::EarL),
            3 => Some(Self::EarR),
            4 => Some(Self::Fl),
            5 => Some(Self::Fr),
            6 => Some(Self::Bl),
            7 => Some(Self::Br),
            8 => Some(Self::Tail),
            9 => Some(Self::Hair),
            _ => None,
        }
    }

    #[inline]
    pub const fn dims(self) -> (usize, usize) {
        match self {
            Self::Head | Self::Torso => (128, 128),
            Self::EarL | Self::EarR => (64, 64),
            Self::Fl | Self::Fr | Self::Bl | Self::Br => (64, 96),
            Self::Tail => (64, 128),
            Self::Hair => (128, 96),
        }
    }

    #[inline]
    pub const fn mirror(self) -> Self {
        match self {
            Self::EarL => Self::EarR,
            Self::EarR => Self::EarL,
            Self::Fl => Self::Fr,
            Self::Fr => Self::Fl,
            Self::Bl => Self::Br,
            Self::Br => Self::Bl,
            other => other,
        }
    }

    #[inline]
    pub const fn wraps_u(self) -> bool {
        matches!(
            self,
            Self::Torso | Self::Fl | Self::Fr | Self::Bl | Self::Br | Self::Tail
        )
    }

    #[inline]
    pub const fn is_octahedral(self) -> bool {
        matches!(self, Self::Head | Self::EarL | Self::EarR | Self::Hair)
    }
}

/// Straight-alpha `0xAARRGGBB` texel map for a single anatomical surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceMap {
    pub width: usize,
    pub height: usize,
    pub texels: Vec<u32>,
}

impl SurfaceMap {
    pub fn new(surface: PaintSurface) -> Self {
        let (width, height) = surface.dims();
        Self {
            width,
            height,
            texels: vec![0; width * height],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.texels.iter().all(|&px| (px >> 24) == 0)
    }

    #[inline]
    fn fetch(&self, mut ix: isize, mut iy: isize, surface: PaintSurface) -> u32 {
        let w = self.width as isize;
        let h = self.height as isize;
        if surface.wraps_u() {
            ix = ix.rem_euclid(w);
            iy = iy.clamp(0, h - 1);
        } else if surface.is_octahedral() {
            // Octahedral sphere border reflection preserves continuity across seams.
            if ix < 0 {
                ix = -1 - ix;
                iy = h - 1 - iy;
            } else if ix >= w {
                ix = 2 * w - 1 - ix;
                iy = h - 1 - iy;
            }
            if iy < 0 {
                iy = -1 - iy;
                ix = w - 1 - ix;
            } else if iy >= h {
                iy = 2 * h - 1 - iy;
                ix = w - 1 - ix;
            }
            ix = ix.clamp(0, w - 1);
            iy = iy.clamp(0, h - 1);
        } else {
            ix = ix.clamp(0, w - 1);
            iy = iy.clamp(0, h - 1);
        }
        self.texels[iy as usize * self.width + ix as usize]
    }

    /// Premultiplied bilinear sample returning `(premul_r, premul_g, premul_b, alpha)` in `0..=255`.
    #[inline]
    pub fn sample_premul(&self, u: f32, v: f32, surface: PaintSurface) -> (f32, f32, f32, f32) {
        if !u.is_finite() || !v.is_finite() {
            return (0., 0., 0., 0.);
        }
        let fx = u * self.width as f32 - 0.5;
        let fy = v * self.height as f32 - 0.5;
        let x0 = fx.floor() as isize;
        let y0 = fy.floor() as isize;
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let p00 = self.fetch(x0, y0, surface);
        let p10 = self.fetch(x0 + 1, y0, surface);
        let p01 = self.fetch(x0, y0 + 1, surface);
        let p11 = self.fetch(x0 + 1, y0 + 1, surface);
        if (p00 | p10 | p01 | p11) >> 24 == 0 {
            return (0., 0., 0., 0.);
        }
        let unpack = |px: u32| -> (f32, f32, f32, f32) {
            let a = (px >> 24) as f32 * (1. / 255.);
            if a <= 0. {
                return (0., 0., 0., 0.);
            }
            (
                ((px >> 16) & 255) as f32 * a,
                ((px >> 8) & 255) as f32 * a,
                (px & 255) as f32 * a,
                a,
            )
        };
        let c00 = unpack(p00);
        let c10 = unpack(p10);
        let c01 = unpack(p01);
        let c11 = unpack(p11);
        let w00 = (1. - tx) * (1. - ty);
        let w10 = tx * (1. - ty);
        let w01 = (1. - tx) * ty;
        let w11 = tx * ty;
        (
            c00.0 * w00 + c10.0 * w10 + c01.0 * w01 + c11.0 * w11,
            c00.1 * w00 + c10.1 * w10 + c01.1 * w01 + c11.1 * w11,
            c00.2 * w00 + c10.2 * w10 + c01.2 * w01 + c11.2 * w11,
            c00.3 * w00 + c10.3 * w10 + c01.3 * w01 + c11.3 * w11,
        )
    }

    #[inline]
    pub fn apply_over(&self, u: f32, v: f32, surface: PaintSurface, base_rgb: u32) -> u32 {
        let (pr, pg, pb, a) = self.sample_premul(u, v, surface);
        if a <= 0.001 {
            return base_rgb;
        }
        let inv = 1. - a;
        let br = ((base_rgb >> 16) & 255) as f32;
        let bg = ((base_rgb >> 8) & 255) as f32;
        let bb = (base_rgb & 255) as f32;
        let r = (pr + br * inv + 0.5).clamp(0., 255.) as u32;
        let g = (pg + bg * inv + 0.5).clamp(0., 255.) as u32;
        let b = (pb + bb * inv + 0.5).clamp(0., 255.) as u32;
        (r << 16) | (g << 8) | b
    }
}

fn default_true() -> bool {
    true
}
fn default_one() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintLayer {
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    pub surfaces: BTreeMap<PaintSurface, SurfaceMap>,
}

impl Default for PaintLayer {
    fn default() -> Self {
        Self {
            name: "涂装层 1".into(),
            visible: true,
            opacity: 1.0,
            surfaces: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct RawPaintLayer {
    #[serde(default)]
    name: String,
    #[serde(default = "default_true")]
    visible: bool,
    #[serde(default = "default_one")]
    opacity: f32,
    #[serde(default)]
    surfaces: BTreeMap<PaintSurface, String>,
}

impl Serialize for PaintLayer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut encoded = BTreeMap::new();
        for (&surf, map) in &self.surfaces {
            if !map.is_empty() {
                encoded.insert(surf, encode_surface(map));
            }
        }
        RawPaintLayer {
            name: self.name.clone(),
            visible: self.visible,
            opacity: self.opacity.clamp(0., 1.),
            surfaces: encoded,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PaintLayer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawPaintLayer::deserialize(deserializer)?;
        let mut surfaces = BTreeMap::new();
        for (surf, text) in raw.surfaces {
            let map = decode_surface(surf, &text).map_err(serde::de::Error::custom)?;
            if !map.is_empty() {
                surfaces.insert(surf, map);
            }
        }
        let name: String = raw
            .name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(32)
            .collect();
        Ok(Self {
            name: if name.is_empty() {
                "涂装层".into()
            } else {
                name
            },
            visible: raw.visible,
            opacity: if raw.opacity.is_finite() {
                raw.opacity.clamp(0., 1.)
            } else {
                1.0
            },
            surfaces,
        })
    }
}

/// Flattened runtime lookup table composited from all visible `PaintLayer`s.
#[derive(Clone, Debug, Default)]
pub struct ResolvedPaint {
    maps: [Option<SurfaceMap>; 10],
}

impl ResolvedPaint {
    pub fn from_layers(layers: &[PaintLayer]) -> Self {
        let mut maps: [Option<SurfaceMap>; 10] = Default::default();
        for layer in layers {
            if !layer.visible || layer.opacity <= 0.001 {
                continue;
            }
            let op = layer.opacity.clamp(0., 1.);
            for (&surface, src) in &layer.surfaces {
                if src.is_empty() {
                    continue;
                }
                let dst = maps[surface.index()].get_or_insert_with(|| SurfaceMap::new(surface));
                if dst.texels.len() != src.texels.len() {
                    continue;
                }
                for (d, &s) in dst.texels.iter_mut().zip(&src.texels) {
                    let sa = ((s >> 24) as f32 / 255.) * op;
                    if sa <= 0.0005 {
                        continue;
                    }
                    *d = blend_straight(*d, s & 0xffffff, sa);
                }
            }
        }
        Self { maps }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.maps.iter().all(Option::is_none)
    }

    #[inline]
    pub fn sample(&self, surface: PaintSurface, u: f32, v: f32, base_rgb: u32) -> u32 {
        match &self.maps[surface.index()] {
            Some(map) => map.apply_over(u, v, surface, base_rgb),
            None => base_rgb,
        }
    }
}

/// Straight-alpha `source-over` returning `0xAARRGGBB`.
#[inline]
pub fn blend_straight(dst: u32, src_rgb: u32, src_a: f32) -> u32 {
    let sa = src_a.clamp(0., 1.);
    if sa <= 0. {
        return dst;
    }
    if sa >= 0.9995 {
        return 0xff00_0000 | (src_rgb & 0xffffff);
    }
    let da = (dst >> 24) as f32 / 255.;
    let out_a = sa + da * (1. - sa);
    if out_a <= 1e-5 {
        return 0;
    }
    let sr = ((src_rgb >> 16) & 255) as f32;
    let sg = ((src_rgb >> 8) & 255) as f32;
    let sb = (src_rgb & 255) as f32;
    let dr = ((dst >> 16) & 255) as f32;
    let dg = ((dst >> 8) & 255) as f32;
    let db = (dst & 255) as f32;
    let k = da * (1. - sa);
    let r = ((sr * sa + dr * k) / out_a + 0.5).clamp(0., 255.) as u32;
    let g = ((sg * sa + dg * k) / out_a + 0.5).clamp(0., 255.) as u32;
    let b = ((sb * sa + db * k) / out_a + 0.5).clamp(0., 255.) as u32;
    let a = (out_a * 255. + 0.5).clamp(0., 255.) as u32;
    (a << 24) | (r << 16) | (g << 8) | b
}

// --- Pure-Rust RLE + Base64 Codec ---

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(B64[b0 >> 2] as char);
        out.push(B64[((b0 & 3) << 4) | (b1 >> 4)] as char);
        out.push(if chunk.len() > 1 {
            B64[((b1 & 15) << 2) | (b2 >> 6)] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[b2 & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(s: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err("涂装数据 Base64 长度无效".into());
    }
    let val = |b: u8| -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("涂装数据包含非法 Base64 字符".into()),
        }
    };
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

fn canonical(px: u32) -> u32 {
    if (px >> 24) == 0 { 0 } else { px }
}

pub fn encode_surface(map: &SurfaceMap) -> String {
    let mut raw = Vec::with_capacity(256);
    raw.extend_from_slice(&(map.width as u16).to_le_bytes());
    raw.extend_from_slice(&(map.height as u16).to_le_bytes());
    let texels = &map.texels;
    let len = texels.len();
    let mut i = 0;
    while i < len {
        let px = canonical(texels[i]);
        if px == 0 {
            let start = i;
            while i < len && canonical(texels[i]) == 0 && (i - start) < 65535 {
                i += 1;
            }
            let count = i - start;
            if count <= 30 {
                raw.push(0xE0 + (count as u8 - 1));
            } else {
                raw.push(0xFE);
                raw.extend_from_slice(&(count as u16).to_le_bytes());
            }
            continue;
        }
        let mut run = 1;
        while i + run < len && canonical(texels[i + run]) == px && run < 65535 {
            run += 1;
        }
        if run >= 2 {
            let rgba = [
                ((px >> 16) & 255) as u8,
                ((px >> 8) & 255) as u8,
                (px & 255) as u8,
                (px >> 24) as u8,
            ];
            if run <= 97 {
                raw.push(0x80 + (run as u8 - 2));
                raw.extend_from_slice(&rgba);
            } else {
                raw.push(0xFF);
                raw.extend_from_slice(&(run as u16).to_le_bytes());
                raw.extend_from_slice(&rgba);
            }
            i += run;
            continue;
        }
        let start = i;
        i += 1;
        while i < len && (i - start) < 128 {
            let cur = canonical(texels[i]);
            if cur == 0 {
                break;
            }
            if i + 1 < len && canonical(texels[i + 1]) == cur {
                break;
            }
            i += 1;
        }
        let count = i - start;
        raw.push(count as u8 - 1);
        for &p in &texels[start..i] {
            let p = canonical(p);
            raw.extend_from_slice(&[
                ((p >> 16) & 255) as u8,
                ((p >> 8) & 255) as u8,
                (p & 255) as u8,
                (p >> 24) as u8,
            ]);
        }
    }
    let mut s = String::from("rle1:");
    s.push_str(&base64_encode(&raw));
    s
}

pub fn decode_surface(surface: PaintSurface, encoded: &str) -> Result<SurfaceMap, String> {
    let body = encoded
        .strip_prefix("rle1:")
        .ok_or_else(|| String::from("不支持的涂装编码版本"))?;
    let raw = base64_decode(body)?;
    if raw.len() < 4 {
        return Err("涂装数据头部不完整".into());
    }
    let width = u16::from_le_bytes([raw[0], raw[1]]) as usize;
    let height = u16::from_le_bytes([raw[2], raw[3]]) as usize;
    let expected = surface.dims();
    if (width, height) != expected {
        return Err(format!(
            "涂装贴图尺寸不匹配：期望 {}x{}，实际 {}x{}",
            expected.0, expected.1, width, height
        ));
    }
    let total = width * height;
    let mut texels = Vec::with_capacity(total);
    let mut pos = 4;
    let pack = |b: &[u8]| -> u32 {
        let a = b[3] as u32;
        if a == 0 {
            0
        } else {
            (a << 24) | ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32)
        }
    };
    while pos < raw.len() {
        let tag = raw[pos];
        pos += 1;
        match tag {
            0x00..=0x7F => {
                let count = tag as usize + 1;
                if pos + count * 4 > raw.len() || texels.len() + count > total {
                    return Err("涂装字面量数据越界".into());
                }
                for _ in 0..count {
                    texels.push(pack(&raw[pos..pos + 4]));
                    pos += 4;
                }
            }
            0x80..=0xDF => {
                let count = (tag - 0x80) as usize + 2;
                if pos + 4 > raw.len() || texels.len() + count > total {
                    return Err("涂装重复块越界".into());
                }
                let px = pack(&raw[pos..pos + 4]);
                pos += 4;
                texels.resize(texels.len() + count, px);
            }
            0xE0..=0xFD => {
                let count = (tag - 0xE0) as usize + 1;
                if texels.len() + count > total {
                    return Err("涂装透明块越界".into());
                }
                texels.resize(texels.len() + count, 0);
            }
            0xFE => {
                if pos + 2 > raw.len() {
                    return Err("涂装长透明块不完整".into());
                }
                let count = u16::from_le_bytes([raw[pos], raw[pos + 1]]) as usize;
                pos += 2;
                if texels.len() + count > total {
                    return Err("涂装长透明块越界".into());
                }
                texels.resize(texels.len() + count, 0);
            }
            0xFF => {
                if pos + 6 > raw.len() {
                    return Err("涂装长重复块不完整".into());
                }
                let count = u16::from_le_bytes([raw[pos], raw[pos + 1]]) as usize;
                let px = pack(&raw[pos + 2..pos + 6]);
                pos += 6;
                if texels.len() + count > total {
                    return Err("涂装长重复块越界".into());
                }
                texels.resize(texels.len() + count, px);
            }
        }
    }
    if texels.len() != total {
        return Err("涂装像素总数不完整".into());
    }
    Ok(SurfaceMap {
        width,
        height,
        texels,
    })
}

// --- Geometric Surface Parameterizations (Forward & Inverse) ---

#[inline]
pub fn oct_encode(dir: V) -> (f32, f32) {
    let l1 = (dir.x.abs() + dir.y.abs() + dir.z.abs()).max(1e-6);
    let n = dir / l1;
    let (ox, oy) = if n.z >= 0. {
        (n.x, n.y)
    } else {
        (
            (1. - n.y.abs()) * if n.x >= 0. { 1. } else { -1. },
            (1. - n.x.abs()) * if n.y >= 0. { 1. } else { -1. },
        )
    };
    (clamp(ox * 0.5 + 0.5), clamp(oy * 0.5 + 0.5))
}

#[inline]
pub fn oct_decode(u: f32, v_coord: f32) -> V {
    let ox = u * 2. - 1.;
    let oy = v_coord * 2. - 1.;
    let mut n = v(ox, oy, 1. - ox.abs() - oy.abs());
    if n.z < 0. {
        let nx = (1. - n.y.abs()) * if n.x >= 0. { 1. } else { -1. };
        let ny = (1. - n.x.abs()) * if n.y >= 0. { 1. } else { -1. };
        n.x = nx;
        n.y = ny;
    }
    n.normalize_or_zero()
}

#[inline]
pub fn map_ellipsoid(frame: Frame, radii: V, q: V) -> (f32, f32) {
    let local = frame.local(q);
    oct_encode(v(
        local.x / radii.x.max(0.2),
        local.y / radii.y.max(0.2),
        local.z / radii.z.max(0.2),
    ))
}

#[inline]
pub fn unmap_ellipsoid(frame: Frame, radii: V, u: f32, v_coord: f32) -> (V, V) {
    let d = oct_decode(u, v_coord);
    let rx = radii.x.max(0.2);
    let ry = radii.y.max(0.2);
    let rz = radii.z.max(0.2);
    let pos = frame.pos(v(d.x * rx, d.y * ry, d.z * rz));
    let norm = frame.dir(v(d.x / rx, d.y / ry, d.z / rz)).normalize_or_zero();
    (pos, norm)
}

/// Spine / Limb / Tail tubular polyline mapper with twist-free lateral frames.
#[derive(Clone)]
pub struct TubeChain<const N: usize> {
    pub knots: [V; N],
    pub radii: [f32; N],
    pub rights: [V; N],
    pub ups: [V; N],
    pub v_marks: [f32; N],
}

impl<const N: usize> TubeChain<N> {
    pub fn build(knots: [V; N], radii: [f32; N], initial_right: V, fixed_v: Option<[f32; N]>) -> Self {
        let mut tangents = [V::Y; N];
        for i in 0..N {
            let d = if i + 1 < N {
                knots[i + 1] - knots[i]
            } else if i > 0 {
                knots[i] - knots[i - 1]
            } else {
                V::Y
            };
            tangents[i] = if d.length_squared() > 1e-6 {
                d.normalize_or_zero()
            } else if i > 0 {
                tangents[i - 1]
            } else {
                V::Y
            };
        }
        let mut rights = [V::X; N];
        let mut ups = [V::Z; N];
        let mut r0 = initial_right - tangents[0] * initial_right.dot(tangents[0]);
        if r0.length_squared() < 1e-4 {
            let alt = if tangents[0].x.abs() < 0.9 { V::X } else { V::Z };
            r0 = alt - tangents[0] * alt.dot(tangents[0]);
        }
        rights[0] = r0.normalize_or_zero();
        ups[0] = rights[0].cross(tangents[0]).normalize_or_zero();
        for i in 1..N {
            // Parallel transport `rights[i - 1]` from `tangents[i - 1]` to `tangents[i]`.
            let t_prev = tangents[i - 1];
            let t_cur = tangents[i];
            let axis = t_prev.cross(t_cur);
            let transported = if axis.length_squared() > 1e-6 {
                let axis_n = axis.normalize_or_zero();
                let cos_a = t_prev.dot(t_cur).clamp(-1., 1.);
                let sin_a = (1. - cos_a * cos_a).max(0.).sqrt();
                rights[i - 1] * cos_a
                    + axis_n.cross(rights[i - 1]) * sin_a
                    + axis_n * (axis_n.dot(rights[i - 1]) * (1. - cos_a))
            } else {
                rights[i - 1]
            };
            let mut r = transported - t_cur * transported.dot(t_cur);
            if r.length_squared() < 1e-4 {
                r = rights[i - 1];
            }
            rights[i] = r.normalize_or_zero();
            ups[i] = rights[i].cross(t_cur).normalize_or_zero();
        }
        let v_marks = if let Some(marks) = fixed_v {
            marks
        } else {
            let mut marks = [0.; N];
            let mut total = 0.;
            for i in 1..N {
                total += (knots[i] - knots[i - 1]).length().max(1e-3);
                marks[i] = total;
            }
            if total > 0. {
                for m in &mut marks {
                    *m /= total;
                }
            }
            marks
        };
        Self {
            knots,
            radii,
            rights,
            ups,
            v_marks,
        }
    }

    #[inline]
    pub fn map(&self, q: V) -> (f32, f32) {
        let mut best_d2 = f32::MAX;
        let mut best_seg = 0usize;
        let mut best_t = 0f32;
        for i in 0..N.saturating_sub(1) {
            let a = self.knots[i];
            let ab = self.knots[i + 1] - a;
            let len2 = ab.length_squared().max(1e-6);
            let t = clamp((q - a).dot(ab) / len2);
            let d2 = (q - (a + ab * t)).length_squared();
            if d2 < best_d2 {
                best_d2 = d2;
                best_seg = i;
                best_t = t;
            }
        }
        let center = self.knots[best_seg].lerp(self.knots[best_seg + 1], best_t);
        let right = self.rights[best_seg]
            .lerp(self.rights[best_seg + 1], best_t)
            .normalize_or_zero();
        let up = self.ups[best_seg]
            .lerp(self.ups[best_seg + 1], best_t)
            .normalize_or_zero();
        let rel = q - center;
        let x = rel.dot(right);
        let z = rel.dot(up);
        let u = (x.atan2(z) / TAU + 0.5).rem_euclid(1.);
        let v_coord = self.v_marks[best_seg]
            + (self.v_marks[best_seg + 1] - self.v_marks[best_seg]) * best_t;
        (u, clamp(v_coord))
    }

    #[inline]
    pub fn unmap(&self, u: f32, v_coord: f32) -> (V, V) {
        let v_c = clamp(v_coord);
        let mut seg = 0usize;
        for i in 0..N.saturating_sub(1) {
            if v_c >= self.v_marks[i] && v_c <= self.v_marks[i + 1] {
                seg = i;
                break;
            }
            seg = i;
        }
        let span = (self.v_marks[seg + 1] - self.v_marks[seg]).max(1e-5);
        let t = clamp((v_c - self.v_marks[seg]) / span);
        let center = self.knots[seg].lerp(self.knots[seg + 1], t);
        let radius = self.radii[seg] + (self.radii[seg + 1] - self.radii[seg]) * t;
        let right = self.rights[seg]
            .lerp(self.rights[seg + 1], t)
            .normalize_or_zero();
        let up = self.ups[seg].lerp(self.ups[seg + 1], t).normalize_or_zero();
        let angle = (u - 0.5) * TAU;
        let (sn, cs) = angle.sin_cos();
        let norm = (right * sn + up * cs).normalize_or_zero();
        (center + norm * radius.max(0.2), norm)
    }
}

/// Captured per-pose anatomical frames emitted by `Renderer` for the 3D Workshop.
#[derive(Clone)]
pub struct PoseGeometry {
    pub out: usize,
    pub head: (Frame, V),
    pub ears: [(Frame, V); 2],
    pub hair: Option<(Frame, V)>,
    pub torso: TubeChain<5>,
    pub limbs: [TubeChain<4>; 4],
    pub tail: TubeChain<17>,
    /// Rig-space sagittal reflection plane `(point_on_plane, unit_normal)`.
    pub mirror_plane: (V, V),
    /// Per-pixel frontmost surface pick buffer (`out * out`).
    pub picks: Vec<PickPixel>,
}

#[derive(Clone, Copy, Default)]
pub struct PickPixel {
    pub surface: Option<PaintSurface>,
    pub u: f32,
    pub v: f32,
    pub pos: V,
    pub normal: V,
}

impl PoseGeometry {
    pub fn reflect(&self, p: V) -> V {
        let (o, n) = self.mirror_plane;
        p - n * (2. * (p - o).dot(n))
    }

    pub fn reflect_dir(&self, d: V) -> V {
        let (_, n) = self.mirror_plane;
        d - n * (2. * d.dot(n))
    }

    pub fn sample_surface(&self, surface: PaintSurface, u: f32, v_coord: f32) -> Option<(V, V)> {
        match surface {
            PaintSurface::Head => Some(unmap_ellipsoid(self.head.0, self.head.1, u, v_coord)),
            PaintSurface::EarL => Some(unmap_ellipsoid(self.ears[0].0, self.ears[0].1, u, v_coord)),
            PaintSurface::EarR => Some(unmap_ellipsoid(self.ears[1].0, self.ears[1].1, u, v_coord)),
            PaintSurface::Hair => self
                .hair
                .map(|(f, r)| unmap_ellipsoid(f, r, u, v_coord)),
            PaintSurface::Torso => Some(self.torso.unmap(u, v_coord)),
            PaintSurface::Fl => Some(self.limbs[0].unmap(u, v_coord)),
            PaintSurface::Fr => Some(self.limbs[1].unmap(u, v_coord)),
            PaintSurface::Bl => Some(self.limbs[2].unmap(u, v_coord)),
            PaintSurface::Br => Some(self.limbs[3].unmap(u, v_coord)),
            PaintSurface::Tail => Some(self.tail.unmap(u, v_coord)),
        }
    }
}

/// Precomputed 3D posed coordinates and normals for every texel across all surfaces.
pub struct TexelCloud {
    pub surfaces: [Vec<(V, V)>; 10],
    pub bounds: [Option<(V, f32)>; 10],
}

impl TexelCloud {
    pub fn build(geom: &PoseGeometry) -> Self {
        let mut surfaces: [Vec<(V, V)>; 10] = Default::default();
        let mut bounds: [Option<(V, f32)>; 10] = Default::default();
        for surf in PaintSurface::ALL {
            if surf == PaintSurface::Hair && geom.hair.is_none() {
                continue;
            }
            let (w, h) = surf.dims();
            let mut pts = Vec::with_capacity(w * h);
            let mut min_p = V::splat(1e9);
            let mut max_p = V::splat(-1e9);
            for iy in 0..h {
                let vc = (iy as f32 + 0.5) / h as f32;
                for ix in 0..w {
                    let uc = (ix as f32 + 0.5) / w as f32;
                    let (p, n) = geom
                        .sample_surface(surf, uc, vc)
                        .unwrap_or((V::ZERO, V::Z));
                    min_p = v(min_p.x.min(p.x), min_p.y.min(p.y), min_p.z.min(p.z));
                    max_p = v(max_p.x.max(p.x), max_p.y.max(p.y), max_p.z.max(p.z));
                    pts.push((p, n));
                }
            }
            let center = (min_p + max_p) * 0.5;
            let radius = ((max_p - min_p).length() * 0.5) + 2.0;
            bounds[surf.index()] = Some((center, radius));
            surfaces[surf.index()] = pts;
        }
        Self { surfaces, bounds }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BrushSpec {
    pub color: u32,
    pub radius: f32,
    pub hardness: f32,
    pub opacity: f32,
    pub erase: bool,
    pub mirror: bool,
}

/// Interactive single-stroke accumulator preventing intra-stroke alpha buildup.
pub struct ActiveStroke {
    pub layer_index: usize,
    pub spec: BrushSpec,
    pub base_surfaces: BTreeMap<PaintSurface, SurfaceMap>,
    pub weights: [Vec<f32>; 10],
    pub last_screen: Option<(f32, f32)>,
    pub touched: bool,
}

impl ActiveStroke {
    pub fn begin(layer: &PaintLayer, layer_index: usize, spec: BrushSpec) -> Self {
        let weights = std::array::from_fn(|i| {
            let surf = PaintSurface::from_index(i).unwrap();
            let (w, h) = surf.dims();
            vec![0.0; w * h]
        });
        Self {
            layer_index,
            spec,
            base_surfaces: layer.surfaces.clone(),
            weights,
            last_screen: None,
            touched: false,
        }
    }

    pub fn dab_screen(
        &mut self,
        sx: f32,
        sy: f32,
        geom: &PoseGeometry,
        cloud: &TexelCloud,
        layer: &mut PaintLayer,
    ) -> bool {
        let prev = self.last_screen.replace((sx, sy));
        let (x0, y0) = prev.unwrap_or((sx, sy));
        let dist_px = (sx - x0).hypot(sy - y0);
        let step_px = (self.spec.radius * 0.55).clamp(1.0, 6.0);
        let steps = (dist_px / step_px).ceil().max(1.) as usize;
        let mut hit_any = false;
        for s in 0..=steps {
            let t = if steps == 0 { 1. } else { s as f32 / steps as f32 };
            let px = x0 + (sx - x0) * t;
            let py = y0 + (sy - y0) * t;
            if let Some(pick) = pick_near(geom, px, py) {
                self.apply_3d_dab(pick, geom, cloud);
                hit_any = true;
            }
        }
        if hit_any {
            self.touched = true;
            self.materialize_into(layer);
        }
        hit_any
    }

    fn apply_3d_dab(&mut self, hit: PickPixel, geom: &PoseGeometry, cloud: &TexelCloud) {
        let r = self.spec.radius.clamp(0.4, 48.0);
        let hard = self.spec.hardness.clamp(0.0, 0.98);
        let falloff = |dist: f32| -> f32 {
            if dist >= r {
                return 0.;
            }
            let u = dist / r;
            if u <= hard {
                1.
            } else {
                1. - smooth((u - hard) / (1. - hard).max(0.02))
            }
        };

        let mut centers = [(hit.pos, hit.normal, false); 2];
        let count = if self.spec.mirror {
            centers[1] = (geom.reflect(hit.pos), geom.reflect_dir(hit.normal), true);
            2
        } else {
            1
        };

        // 1. 3D PoseCloud seamless volumetric pass across all nearby bones.
        for &(center_p, center_n, _) in &centers[..count] {
            for surf in PaintSurface::ALL {
                let idx = surf.index();
                let Some((b_center, b_rad)) = cloud.bounds[idx] else {
                    continue;
                };
                if (b_center - center_p).length() > b_rad + r {
                    continue;
                }
                let r2 = r * r;
                for (ti, &(tp, tn)) in cloud.surfaces[idx].iter().enumerate() {
                    let d2 = (tp - center_p).length_squared();
                    if d2 >= r2 {
                        continue;
                    }
                    let facing = smooth((tn.dot(center_n) + 0.20) / 0.45);
                    if facing <= 0.001 {
                        continue;
                    }
                    let w = falloff(d2.sqrt()) * facing;
                    if w > self.weights[idx][ti] {
                        self.weights[idx][ti] = w;
                    }
                }
            }
        }

        // 2. Screen G-buffer exact surface splat pass (guarantees exact fidelity on pointed ears & hair locks).
        let n = geom.out as i32;
        if n > 0 {
            // Find screen projection neighborhood around hit pixels.
            let span_px = (r * geom.out as f32 / 140. + 4.).ceil() as i32;
            for cy in 0..n {
                for cx in 0..n {
                    let p = geom.picks[cy as usize * geom.out + cx as usize];
                    let Some(surf) = p.surface else {
                        continue;
                    };
                    let d = (p.pos - hit.pos).length();
                    if d >= r {
                        continue;
                    }
                    let facing = smooth((p.normal.dot(hit.normal) + 0.20) / 0.45);
                    if facing <= 0.001 {
                        continue;
                    }
                    let _ = span_px;
                    let w = falloff(d) * facing;
                    splat_uv(&mut self.weights[surf.index()], surf, p.u, p.v, w);
                    if self.spec.mirror {
                        let m_surf = surf.mirror();
                        let mu = mirror_u(surf, p.u);
                        splat_uv(&mut self.weights[m_surf.index()], m_surf, mu, p.v, w);
                    }
                }
            }
        }
    }

    fn materialize_into(&self, layer: &mut PaintLayer) {
        let opacity = self.spec.opacity.clamp(0.01, 1.0);
        let rgb = self.spec.color & 0xffffff;
        for surf in PaintSurface::ALL {
            let idx = surf.index();
            let weights = &self.weights[idx];
            if weights.iter().all(|&w| w <= 0.0005) {
                continue;
            }
            let base = self.base_surfaces.get(&surf);
            let mut out = base.cloned().unwrap_or_else(|| SurfaceMap::new(surf));
            for (ti, &w) in weights.iter().enumerate() {
                if w <= 0.0005 {
                    continue;
                }
                let base_px = base.map_or(0, |b| b.texels[ti]);
                let strength = (w * opacity).clamp(0., 1.);
                out.texels[ti] = if self.spec.erase {
                    let old_a = (base_px >> 24) as f32 / 255.;
                    let new_a = (old_a * (1. - strength) * 255. + 0.5).clamp(0., 255.) as u32;
                    if new_a == 0 {
                        0
                    } else {
                        (new_a << 24) | (base_px & 0xffffff)
                    }
                } else {
                    blend_straight(base_px, rgb, strength)
                };
            }
            if out.is_empty() {
                layer.surfaces.remove(&surf);
            } else {
                layer.surfaces.insert(surf, out);
            }
        }
    }
}

#[inline]
fn mirror_u(surface: PaintSurface, u: f32) -> f32 {
    if surface.is_octahedral() {
        // In octahedral coordinates `ox = 2u - 1`, flipping `dir.x -> -dir.x` maps `ox -> -ox`, i.e., `u -> 1 - u`.
        1. - u
    } else {
        (1. - u).rem_euclid(1.)
    }
}

#[inline]
fn splat_uv(weights: &mut [f32], surface: PaintSurface, u: f32, v_coord: f32, w: f32) {
    let (width, height) = surface.dims();
    let fx = u * width as f32 - 0.5;
    let fy = v_coord * height as f32 - 0.5;
    let x0 = fx.floor() as isize;
    let y0 = fy.floor() as isize;
    for dy in 0..=1 {
        for dx in 0..=1 {
            let mut ix = x0 + dx;
            let mut iy = y0 + dy;
            if surface.wraps_u() {
                ix = ix.rem_euclid(width as isize);
                iy = iy.clamp(0, height as isize - 1);
            } else {
                ix = ix.clamp(0, width as isize - 1);
                iy = iy.clamp(0, height as isize - 1);
            }
            let idx = iy as usize * width + ix as usize;
            if w > weights[idx] {
                weights[idx] = w;
            }
        }
    }
}

fn pick_near(geom: &PoseGeometry, px: f32, py: f32) -> Option<PickPixel> {
    let n = geom.out as i32;
    if n <= 0 {
        return None;
    }
    let cx = px.round() as i32;
    let cy = py.round() as i32;
    if (0..n).contains(&cx) && (0..n).contains(&cy) {
        let direct = geom.picks[cy as usize * geom.out + cx as usize];
        if direct.surface.is_some() {
            return Some(direct);
        }
    }
    // Allow slight edge grazing tolerance (up to 3 px outside outline).
    let mut best: Option<(i32, PickPixel)> = None;
    for r in 1..=3 {
        for dy in -r..=r {
            for dx in -r..=r {
                let x = cx + dx;
                let y = cy + dy;
                if !(0..n).contains(&x) || !(0..n).contains(&y) {
                    continue;
                }
                let p = geom.picks[y as usize * geom.out + x as usize];
                if p.surface.is_some() {
                    let d2 = dx * dx + dy * dy;
                    if best.is_none_or(|(b, _)| d2 < b) {
                        best = Some((d2, p));
                    }
                }
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.map(|(_, p)| p)
}

/// Thread-safe lazy cache holder stored on `Cat` so runtime draws are O(1).
#[derive(Default)]
pub struct PaintCache(OnceLock<ResolvedPaint>);

impl Clone for PaintCache {
    fn clone(&self) -> Self {
        Self(OnceLock::new())
    }
}

impl std::fmt::Debug for PaintCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PaintCache")
    }
}

impl PaintCache {
    #[inline]
    pub fn get<'a>(&'a self, layers: &[PaintLayer]) -> &'a ResolvedPaint {
        self.0.get_or_init(|| ResolvedPaint::from_layers(layers))
    }

    pub fn invalidate(&mut self) {
        self.0 = OnceLock::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rle_base64_round_trips_sparse_and_dense_surfaces() {
        let mut map = SurfaceMap::new(PaintSurface::Head);
        assert!(map.is_empty());
        map.texels[0] = 0xff112233;
        for i in 400..950 {
            map.texels[i] = 0xc0e89944;
        }
        for i in 2000..2150 {
            map.texels[i] = 0x80000000 | ((i as u32 * 97) & 0xffffff);
        }
        let encoded = encode_surface(&map);
        assert!(encoded.starts_with("rle1:"));
        assert!(encoded.len() < 1500, "unexpected bloat: {} bytes", encoded.len());
        let decoded = decode_surface(PaintSurface::Head, &encoded).unwrap();
        assert_eq!(decoded, map);
        assert!(decode_surface(PaintSurface::EarL, &encoded).is_err());
    }

    #[test]
    fn octahedral_encode_decode_is_invertible_and_symmetric() {
        for i in 0..64 {
            let theta = i as f32 * 0.37;
            let phi = (i as f32 / 32. - 1.) * 1.4;
            let dir = v(phi.cos() * theta.cos(), phi.sin(), phi.cos() * theta.sin()).normalize_or_zero();
            let (u, vc) = oct_encode(dir);
            let back = oct_decode(u, vc);
            assert!((dir - back).length() < 1e-4, "dir={dir:?}, back={back:?}");
            let mirrored = v(-dir.x, dir.y, dir.z);
            let (mu, mvc) = oct_encode(mirrored);
            assert!((mu - (1. - u)).abs() < 1e-5 && (mvc - vc).abs() < 1e-5);
        }
    }

    #[test]
    fn multi_layer_composite_respects_visibility_opacity_and_erasure() {
        let mut bottom = PaintLayer {
            name: "底色".into(),
            visible: true,
            opacity: 1.0,
            surfaces: BTreeMap::new(),
        };
        let mut b_map = SurfaceMap::new(PaintSurface::EarL);
        b_map.texels.fill(0xffff0000);
        bottom.surfaces.insert(PaintSurface::EarL, b_map);

        let mut top = PaintLayer {
            name: "斑点".into(),
            visible: true,
            opacity: 0.5,
            surfaces: BTreeMap::new(),
        };
        let mut t_map = SurfaceMap::new(PaintSurface::EarL);
        t_map.texels.fill(0xff0000ff);
        top.surfaces.insert(PaintSurface::EarL, t_map);

        let resolved = ResolvedPaint::from_layers(&[bottom.clone(), top.clone()]);
        let color = resolved.sample(PaintSurface::EarL, 0.5, 0.5, 0x000000);
        let r = (color >> 16) & 255;
        let b = color & 255;
        assert!((125..=130).contains(&r) && (125..=130).contains(&b), "rgb={color:#08x}");

        top.visible = false;
        let hidden = ResolvedPaint::from_layers(&[bottom, top]);
        assert_eq!(hidden.sample(PaintSurface::EarL, 0.5, 0.5, 0x000000), 0xff0000);
    }

    #[test]
    fn brush_paints_across_poses_mirrors_symmetrically_and_round_trips_json() {
        let mut cat = crate::cat::Cat::default();
        cat.paint_layers.push(PaintLayer::default());
        let mut renderer = crate::model::Renderer::new();
        let mut pixels = Vec::new();
        let stand = crate::pose::stand();
        let geom = renderer.draw_workshop(&mut pixels, &cat, &stand, 0.0, 0.38, 192, true);
        let cloud = TexelCloud::build(&geom);

        // Find a visible pixel on the left side of the head (`ox < 92`) to brush.
        let (hx, hy) = (0..192)
            .flat_map(|y| (0..90).map(move |x| (x, y)))
            .find(|&(x, y)| geom.picks[y * 192 + x].surface == Some(PaintSurface::Head))
            .expect("left head pixel");

        let mut stroke = ActiveStroke::begin(
            &cat.paint_layers[0],
            0,
            BrushSpec {
                color: 0xe63946,
                radius: 7.5,
                hardness: 0.5,
                opacity: 1.0,
                erase: false,
                mirror: true,
            },
        );
        assert!(stroke.dab_screen(
            hx as f32,
            hy as f32,
            &geom,
            &cloud,
            &mut cat.paint_layers[0],
        ));
        cat.invalidate_paint();

        // Serialize to JSON and parse back via `cat::parse`.
        let json = serde_json::to_string(&cat).unwrap();
        let reloaded = crate::cat::parse(&json).unwrap();
        assert_eq!(reloaded.paint_layers.len(), 1);

        // Verify both left (`x < 96`) and right (`x > 96`) halves show red paint across poses.
        for pose in [
            crate::pose::stand(),
            crate::pose::sit(1.),
            crate::pose::stretch(),
            crate::pose::loaf(1.),
        ] {
            let img = renderer.draw(&reloaded, &pose, 0.0, 0.0, 0.5, 192, false, false);
            let is_red = |px: u32| (px >> 24) > 200 && ((px >> 16) & 255) > 160 && (px & 255) < 110;
            let mut left_red = 0;
            let mut right_red = 0;
            for y in 0..192 {
                for x in 0..94 {
                    if is_red(img[y * 192 + x]) {
                        left_red += 1;
                    }
                }
                for x in 98..192 {
                    if is_red(img[y * 192 + x]) {
                        right_red += 1;
                    }
                }
            }
            assert!(
                left_red > 15 && right_red > 15,
                "expected symmetric paint in pose: left={left_red}, right={right_red}"
            );
        }
    }
}
