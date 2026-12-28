// SPDX-License-Identifier: AGPL-3.0-only
//! Editable character documents. All distances are measured in rig units.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::path::{Path, PathBuf};
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink(pub u32);
impl Serialize for Ink {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("#{:06x}", self.0 & 0xffffff))
    }
}
impl<'de> Deserialize<'de> for Ink {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.strip_prefix('#')
            .filter(|c| c.len() == 6 && c.bytes().all(|x| x.is_ascii_hexdigit()))
            .and_then(|c| u32::from_str_radix(c, 16).ok())
            .map(Ink)
            .ok_or_else(|| serde::de::Error::custom("expected #RRGGBB"))
    }
}
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Bone {
    Head,
    Chest,
    Pelvis,
    Fl,
    Fr,
    Bl,
    Br,
    Tail,
    EarL,
    EarR,
}
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Ears {
    Pointed,
    Round,
    Folded,
}
fn zero_rot(r: &[f32; 3]) -> bool {
    r.iter().all(|v| v.abs() < 1e-6)
}
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct Layer {
    pub bone: Bone,
    pub at: [f32; 3],
    pub r: [f32; 3],
    pub color: Ink,
    #[serde(default, skip_serializing_if = "zero_rot")]
    pub rotate: [f32; 3],
}
#[derive(Deserialize, Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    #[default]
    Classic,
    Black,
    Columbia,
    Sesame,
}
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(default)]
pub struct Cat {
    /// Only a file we loaded may be reread on profile application. Never
    /// take an arbitrary source path from an imported JSON document.
    #[serde(skip)]
    pub(crate) source: Option<PathBuf>,
    pub style: Style,
    /// Camera scale for the pointer only. Keep the editing canvas at full size.
    pub cursor_scale: f32,
    pub hair: Ink,
    pub accent: Ink,
    pub name: String,
    pub fur: Ink,
    pub eye: Ink,
    pub edge: Ink,
    pub head: [f32; 3],
    pub body: [f32; 2],
    pub height: f32,
    pub leg: f32,
    pub paw: f32,
    pub ear: [f32; 6],
    pub eyes: [f32; 4],
    pub tail: [f32; 3],
    pub ear_shape: Ears,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub socks: Option<Ink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inner: Option<Ink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip: Option<Ink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pupil: Option<Ink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shine: Option<Ink>,
    pub marks: Vec<Layer>,
    pub parts: Vec<Layer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint_layers: Vec<crate::paint::PaintLayer>,
    #[serde(skip)]
    pub(crate) paint_cache: crate::paint::PaintCache,
}
impl Cat {
    #[inline]
    pub fn painted(&self) -> Option<&crate::paint::ResolvedPaint> {
        if self.paint_layers.is_empty() {
            return None;
        }
        let resolved = self.paint_cache.get(&self.paint_layers);
        (!resolved.is_empty()).then_some(resolved)
    }
    pub fn invalidate_paint(&mut self) {
        self.paint_cache.invalidate();
    }
}
impl Default for Cat {
    fn default() -> Self {
        Self {
            source: None,
            style: Style::Classic,
            cursor_scale: 1.,
            hair: Ink(0x332f3c),
            accent: Ink(0x984a3d),
            name: "墨 • 黑猫".into(),
            fur: Ink(0x050505),
            eye: Ink(0xebb73b),
            edge: Ink(0xf6f6f3),
            head: [20.8, 16., 17.2],
            body: [14.8, 14.6],
            height: 1.,
            leg: 1.,
            paw: 1.,
            tail: [52., 4.3, 1.6],
            ear: [11.2, 9.6, 6.8, 12., 30.4, 1.86],
            eyes: [7.9, 1.6, 4.15, 1.45],
            ear_shape: Ears::Pointed,
            socks: None,
            inner: None,
            tip: None,
            pupil: None,
            shine: None,
            marks: vec![],
            parts: vec![],
            paint_layers: vec![],
            paint_cache: Default::default(),
        }
    }
}
pub fn parse(data: &str) -> Result<Cat, String> {
    let mut c: Cat =
        serde_json::from_str(data.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    c.name = c
        .name
        .trim()
        .chars()
        .filter(|x| !x.is_control() && *x != '&')
        .take(40)
        .collect();
    if c.name.is_empty() {
        return Err("请填写角色名".into());
    }
    c.cursor_scale = c.cursor_scale.clamp(0.75, 1.);
    if c.marks.len() > 128 || c.parts.len() > 96 {
        return Err("花纹最多 128 个，配件最多 96 个".into());
    }
    if c.paint_layers.len() > 16 {
        return Err("手绘涂装最多 16 个图层".into());
    }
    for layer in c.marks.iter().chain(c.parts.iter()) {
        if layer.at.iter().any(|a| a.abs() > 120.)
            || layer.r.iter().any(|a| !(0.05..=100.).contains(a))
            || layer.rotate.iter().any(|a| a.abs() > 3600.)
        {
            return Err("部件位置、半径或旋转角超出范围".into());
        }
    }
    for i in &mut c.head {
        *i = i.clamp(4., 40.)
    }
    for i in &mut c.body {
        *i = i.clamp(5., 32.)
    }
    for i in [&mut c.height, &mut c.leg, &mut c.paw] {
        *i = i.clamp(0.35, 2.3)
    }
    c.tail[0] = c.tail[0].clamp(0., 90.);
    for x in &mut c.tail[1..] {
        *x = x.clamp(0.25, 20.)
    }
    for x in &mut c.ear {
        *x = x.clamp(-42., 50.)
    }
    c.ear[2] = c.ear[2].max(0.2);
    c.ear[5] = c.ear[5].clamp(0.2, 16.);
    c.eyes[0] = c.eyes[0].clamp(0., c.head[0] * 0.92);
    c.eyes[1] = c.eyes[1].clamp(-c.head[1] * 0.9, c.head[1] * 0.9);
    c.eyes[2] = c.eyes[2].clamp(0.15, 16.);
    c.eyes[3] = c.eyes[3].clamp(0., 20.);
    Ok(c)
}
pub fn read(file: &Path) -> Result<Cat, String> {
    let meta = file.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return Err("仅支持 4 MB 以内的 JSON 文件".into());
    }
    let mut cat = parse(&std::fs::read_to_string(file).map_err(|e| e.to_string())?)?;
    cat.source = Some(file.to_owned());
    Ok(cat)
}
pub fn bundled_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let bundle = parent.join("../Resources/cats");
        if bundle.is_dir() {
            return Some(bundle);
        }
        let beside = parent.join("cats");
        if beside.is_dir() {
            return Some(beside);
        }
    }
    let local = PathBuf::from("cats");
    local.is_dir().then_some(local)
}
pub fn dir() -> PathBuf {
    if cfg!(test) {
        let d = std::env::current_exe()
            .unwrap_or_default()
            .parent()
            .unwrap_or(Path::new("."))
            .join("cats");
        if !d.exists() {
            return PathBuf::from("cats");
        }
        return d;
    }
    let user = crate::settings::data_dir().join("cats");
    if let Some(bundled) = bundled_dir() {
        if bundled == user {
            return user;
        }
        if !user.is_dir() {
            let _ = std::fs::create_dir_all(&user);
        }
        if user.is_dir() {
            let has_json = std::fs::read_dir(&user)
                .into_iter()
                .flatten()
                .flatten()
                .any(|e| {
                    e.path()
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("json"))
                });
            if !has_json {
                for entry in std::fs::read_dir(&bundled).into_iter().flatten().flatten() {
                    let src = entry.path();
                    if src
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("json"))
                        && let Some(name) = src.file_name()
                    {
                        let dst = user.join(name);
                        if !dst.exists() {
                            let _ = std::fs::copy(&src, &dst);
                        }
                    }
                }
            }
            return user;
        }
        return bundled;
    }
    if !user.exists() && cfg!(debug_assertions) {
        return PathBuf::from("cats");
    }
    user
}
pub fn load(dir: &Path) -> (Vec<Cat>, Vec<String>) {
    let mut list = vec![];
    let mut errors = vec![];
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
        })
        .collect();
    paths.sort();
    for path in paths.iter().take(64) {
        match read(path) {
            Ok(cat) => list.push(cat),
            Err(e) => errors.push(format!(
                "{}  {}",
                path.file_name().unwrap_or_default().to_string_lossy(),
                e
            )),
        }
    }
    if list.is_empty() {
        list.push(Cat::default())
    }
    (list, errors)
}
#[test]
fn validates_geometry() {
    assert!(parse(r##"{"eye":"#ff00aa","parts":[{"at":[0,0,1],"bone":"ear_l","color":"#ffffff","r":[1,2,3]}]}"##).is_ok());
    assert!(parse(r##"{"eye":"#fezzzz"}"##).is_err());
    assert!(
        parse(r##"{"marks":[{"at":[0,0,1],"bone":"head","color":"#ffffff","r":[1,-2,3]}]}"##)
            .is_err()
    );
}
