// SPDX-License-Identifier: AGPL-3.0-only
//! Unified cross-platform control panel, 3D multi-layer brush workshop, and
//! on-demand action player shared by macOS WKWebView and Windows WebView2.
mod lighting;
mod trial;

use crate::{
    atlas,
    cat::{self, Bone, Cat, Ears, Ink, Layer, Style},
    model::Renderer,
    paint::{ActiveStroke, BrushSpec, PaintLayer, PoseGeometry, TexelCloud, blend_straight},
    pose::{self, Pose},
     raster::clamp,
    settings::Settings,
    skins,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static LIVE_PREVIEW_OVER_PANEL: AtomicBool = AtomicBool::new(false);
static LAST_PING_MS: AtomicU64 = AtomicU64::new(0);
static CLOSE_SIGNAL_MS: AtomicU64 = AtomicU64::new(0);

// One-shot controls never become saved preferences. Only the live
// desktop simulation consumes them, not the panel's pose previews.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ToyRequest {
    Hunt,
    Tidy,
    Push,
}
pub(crate) fn requested_game(cfg: &Settings, game: Option<&str>) -> Result<ToyRequest, String> {
    if !cfg.toys_enabled
        || !cfg.pet_visible
        || !cfg.actions_enabled
        || !cfg.toy_autoplay
        || cfg.follow_enabled
    {
        return Err("请先显示小猫、打开动作和桌面玩具，暂停跟随并开启「小猫自己玩」。".into());
    }
    if !(cfg.run && cfg.toy_run_weight > 0.
        || cfg.dash && cfg.toy_dash_weight > 0.
        || cfg.portal && cfg.toy_portal_weight > 0.)
    {
        return Err(
            "请开启跑步、跳跃飞扑或黑洞穿梭中的至少一项，并将对应追球权重调到 0 以上。".into(),
        );
    }
    Ok(match game {
        Some("hunt") if cfg.toy_hunt => ToyRequest::Hunt,
        Some("tidy") if cfg.toy_tidy => ToyRequest::Tidy,
        Some("push") if cfg.toy_push => ToyRequest::Push,
        _ => return Err("请先打开对应的玩球方式。".into()),
    })
}

static TOY_REQUEST: Mutex<Option<ToyRequest>> = Mutex::new(None);

pub(crate) fn take_toy_request() -> Option<ToyRequest> {
    TOY_REQUEST.lock().ok()?.take()
}
static LOOPBACK: OnceLock<LoopbackEndpoint> = OnceLock::new();

#[derive(Clone)]
pub struct LoopbackEndpoint {
    pub port: u16,
    pub token: String,
}

impl LoopbackEndpoint {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/index.html#token={}", self.port, self.token)
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn generate_session_token() -> String {
    let mut seed = now_epoch_ms()
        ^ ((std::process::id() as u64) << 32)
        ^ (Instant::now().elapsed().as_nanos() as u64);
    let addr = (&raw const seed) as usize as u64;
    seed ^= addr.rotate_left(17);
    let mut next = || {
        seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    format!("{:016x}{:016x}", next(), next())
}

pub fn ensure_loopback() -> Result<LoopbackEndpoint, String> {
    try_ensure_loopback().map_err(|e| format!("无法绑定本地面板端口: {e}"))
}

fn try_ensure_loopback() -> std::io::Result<LoopbackEndpoint> {
    if let Some(ep) = LOOPBACK.get() {
        LAST_PING_MS.store(now_epoch_ms(), Ordering::Relaxed);
        CLOSE_SIGNAL_MS.store(0, Ordering::Relaxed);
        return Ok(ep.clone());
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let token = generate_session_token();
    let ep = LoopbackEndpoint {
        port,
        token: token.clone(),
    };
    LAST_PING_MS.store(now_epoch_ms(), Ordering::Relaxed);
    CLOSE_SIGNAL_MS.store(0, Ordering::Relaxed);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tk = token.clone();
            let _ = handle_http_client(stream, &tk);
        }
    });
    let _ = LOOPBACK.set(ep.clone());
    Ok(LOOPBACK.get().cloned().unwrap_or(ep))
}

pub fn wait_for_standalone_close() {
    let start = now_epoch_ms();
    let mut connected = false;
    loop {
        std::thread::sleep(Duration::from_millis(400));
        #[cfg(windows)]
        if crate::updates::install::closing() { break; }
        let now = now_epoch_ms();
        let ping = LAST_PING_MS.load(Ordering::Relaxed);
        let closed = CLOSE_SIGNAL_MS.load(Ordering::Relaxed);
        if ping > start + 50 {
            connected = true;
        }
        if closed > 0 && now.saturating_sub(closed) >= 2200 && ping <= closed {
            break;
        }
        if connected && now.saturating_sub(ping) > 15_000 {
            break;
        }
        if !connected && now.saturating_sub(start) > 35_000 {
            break;
        }
    }
}

fn handle_http_client(mut stream: TcpStream, expected_token: &str) -> Option<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = stream.try_clone().ok()?;
    handle_http_io(&mut reader, &mut stream, expected_token)
}

fn handle_http_io(
    reader: &mut impl Read,
    writer: &mut impl Write,
    expected_token: &str,
) -> Option<()> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = reader.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 32768 {
            return None;
        }
    };
    let head_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head_str.split("\r\n");
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;

    let mut content_len = 0usize;
    let mut header_token = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.parse::<usize>().ok().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("x-miao-token") {
                header_token = v.to_owned();
            }
        }
    }
    if content_len > 6 * 1024 * 1024 {
        let _ = write_http_response(writer, "413 Payload Too Large", "text/plain", b"Too large");
        return None;
    }
    while buf.len() < header_end + content_len {
        let n = reader.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = &buf[header_end..(header_end + content_len).min(buf.len())];

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query_token = query_param(query, "token").unwrap_or("");
    let authed = (!header_token.is_empty() && header_token == expected_token)
        || (!query_token.is_empty() && query_token == expected_token);

    if method == "GET" && matches!(path, "/" | "/index.html" | "/style.css" | "/app.js") {
        let (mime, data) = handle_binary_get(path)?;
        let _ = write_http_response(writer, "200 OK", mime, &data);
        return Some(());
    }
    if !authed {
        let _ = write_http_response(writer, "403 Forbidden", "text/plain", b"Forbidden");
        return None;
    }

    LAST_PING_MS.store(now_epoch_ms(), Ordering::Relaxed);
    CLOSE_SIGNAL_MS.store(0, Ordering::Relaxed);

    match (method, path) {
        ("GET", "/api/ping") => {
            let _ = write_http_response(writer, "200 OK", "application/json", br#"{"ok":true}"#);
        }
        ("POST" | "GET", "/api/close") => {
            CLOSE_SIGNAL_MS.store(now_epoch_ms(), Ordering::Relaxed);
            let _ = write_http_response(writer, "200 OK", "application/json", br#"{"ok":true}"#);
        }
        ("POST", "/api/rpc") => {
            let req_str = String::from_utf8_lossy(body);
            let resp = handle_rpc(&req_str);
            let _ = write_http_response(
                writer,
                "200 OK",
                "application/json; charset=utf-8",
                resp.as_bytes(),
            );
        }
        ("GET", _) => {
            if let Some((mime, data)) = handle_binary_get(target) {
                let _ = write_http_response(writer, "200 OK", mime, &data);
            } else {
                let _ = write_http_response(writer, "404 Not Found", "text/plain", b"Not Found");
            }
        }
        _ => {
            let _ = write_http_response(
                writer,
                "405 Method Not Allowed",
                "text/plain",
                b"Method Not Allowed",
            );
        }
    }
    Some(())
}

fn write_http_response(
    writer: &mut impl Write,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    write!(
        writer,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    writer.write_all(body)?;
    writer.flush()
}

pub fn self_check() -> Result<(), String> {
    let init: Value = serde_json::from_str(&handle_rpc(r#"{"cmd":"init"}"#))
        .map_err(|e| format!("面板初始化 JSON 解析失败: {e}"))?;
    if init["ok"] != true {
        return Err(format!("面板初始化失败: {init}"));
    }
    if init["data"]["skins"].as_array().is_none_or(|a| a.is_empty()) {
        return Err("面板未加载到任何角色".into());
    }
    if init["data"]["clips"].as_array().is_none_or(|a| a.len() != 24) {
        return Err("动作样片数量不为 24".into());
    }
    for asset in ["/index.html", "/style.css", "/app.js"] {
        let (_, bytes) = handle_binary_get(asset).ok_or_else(|| format!("缺少前端资源 {asset}"))?;
        if bytes.len() < 256 {
            return Err(format!("前端资源异常过短: {asset}"));
        }
    }
    let (_, frame) = handle_binary_get("/api/workshop/frame").ok_or("工坊画面渲染失败")?;
    if frame.len() != WORKSHOP_RES * WORKSHOP_RES * 4 {
        return Err("工坊画面尺寸不匹配".into());
    }
    let (_, thumb) = handle_binary_get("/api/skin/thumb?index=0").ok_or("角色缩略图渲染失败")?;
    if thumb.len() != THUMB_RES * THUMB_RES * 4 {
        return Err("角色缩略图尺寸不匹配".into());
    }
    let (_, preview) = handle_binary_get("/api/skin/thumb?index=0&appearance=1")
        .ok_or("外观预览渲染失败")?;
    if preview.len() != 384 * 384 * 4 || !preview.chunks_exact(4).any(|pixel| pixel[3] != 0) {
        return Err("外观预览为空或尺寸不匹配".into());
    }
    let (_, portrait) =
        handle_binary_get("/api/skin/thumb?index=0&portrait=1").ok_or("角色头像渲染失败")?;
    if portrait.len() != THUMB_RES * THUMB_RES * 4 || !portrait.chunks_exact(4).any(|p| p[3] != 0) {
        return Err("角色头像为空或尺寸不匹配".into());
    }
    let (_, gal) =
        handle_binary_get("/api/gallery/frame?skin=0&clip=1&frame=0").ok_or("样片帧渲染失败")?;
    if gal.len() != 288 * 288 * 4 {
        return Err("样片帧尺寸不匹配".into());
    }
    Ok(())
}

pub fn allow_cat_over_panel() -> bool {
    LIVE_PREVIEW_OVER_PANEL.load(Ordering::Relaxed)
}

const WORKSHOP_RES: usize = 360;
const THUMB_RES: usize = 160;
const MAX_UNDO: usize = 50;

static INDEX_HTML: &[u8] = include_bytes!("../ui/index.html");
static STYLE_CSS: &[u8] = include_bytes!("../ui/style.css");
static APP_JS: &[u8] = include_bytes!("../ui/app.js");

type NotifyHook = fn(&Settings);

static RECORDING: Mutex<Option<std::time::Instant>> = Mutex::new(None);

pub fn set_recording(active: bool) {
    if let Ok(mut slot) = RECORDING.lock() {
        *slot = active.then(std::time::Instant::now);
    }
}

fn registration_failures() -> Vec<u32> {
    #[cfg(windows)]
    if NOTIFY.get().is_none() {
        return crate::win::tray_key_failures();
    }
    crate::controls::failures()
}

pub fn recording_shortcut() -> bool {
    RECORDING
        .lock()
        .is_ok_and(|at| at.is_some_and(|t| t.elapsed().as_secs() < 20))
}

static NOTIFY: OnceLock<Mutex<Option<NotifyHook>>> = OnceLock::new();
static SERVICE: OnceLock<Mutex<PanelService>> = OnceLock::new();

pub fn set_notify_hook(hook: NotifyHook) {
    let lock = NOTIFY.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(hook);
    }
}

fn fire_notify(settings: &Settings) {
    if let Some(lock) = NOTIFY.get()
        && let Ok(guard) = lock.lock()
        && let Some(cb) = *guard
    {
        cb(settings);
    }
}

pub fn handle_rpc(request_json: &str) -> String {
    let service = SERVICE.get_or_init(|| Mutex::new(PanelService::new()));
    let result = match service.lock() {
        Ok(mut guard) => guard.dispatch(request_json),
        Err(_) => Err("面板服务繁忙，请重试".into()),
    };
    match result {
        Ok(data) => serde_json::to_string(&json!({ "ok": true, "data": data }))
            .unwrap_or_else(|_| r#"{"ok":false,"error":"序列化响应失败"}"#.into()),
        Err(err) => serde_json::to_string(&json!({ "ok": false, "error": err }))
            .unwrap_or_else(|_| r#"{"ok":false,"error":"操作失败"}"#.into()),
    }
}

pub fn handle_binary_get(raw_path: &str) -> Option<(&'static str, Vec<u8>)> {
    let (path, query) = match raw_path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_path, ""),
    };
    match path {
        "/" | "/index.html" => Some(("text/html; charset=utf-8", INDEX_HTML.to_vec())),
        "/style.css" => Some(("text/css; charset=utf-8", STYLE_CSS.to_vec())),
        "/app.js" => Some(("application/javascript; charset=utf-8", APP_JS.to_vec())),
        "/api/trial/frame" => {
            let service = SERVICE.get_or_init(|| Mutex::new(PanelService::new()));
            let mut guard = service.lock().ok()?;
            let bytes = guard.trial.as_mut()?.frame(query)?;
            Some(("application/octet-stream", bytes))
        }
        "/api/workshop/frame" => {
            let service = SERVICE.get_or_init(|| Mutex::new(PanelService::new()));
            let mut guard = service.lock().ok()?;
            Some(("application/octet-stream", guard.workshop_rgba()))
        }
        "/api/lighting" => {
            let service = SERVICE.get_or_init(|| Mutex::new(PanelService::new()));
            let guard = service.lock().ok()?;
            let idx = query_param(query, "index")?.parse::<usize>().ok()?;
            let rgba = lighting::preview(guard.cats.get(idx)?, &guard.settings, query)?;
            Some(("application/octet-stream", rgba))
        }
        "/api/skin/thumb" => {
            let idx = query_param(query, "index")?.parse::<usize>().ok()?;
            let service = SERVICE.get_or_init(|| Mutex::new(PanelService::new()));
            let mut guard = service.lock().ok()?;
            let rgba = if query_param(query, "appearance") == Some("1") {
                let cat = guard.cats.get(idx)?;
                let mut renderer = Renderer::new();
                renderer.shadow_amount = guard.settings.shadow_strength;
                let mut pix = renderer.draw(cat, &pose::stand(), -0.95, 0., 1., 384, true, false);
                renderer.shade(&mut pix, (0, 0), |_, _| true);
                renderer.illuminate(
                    &mut pix,
                    384,
                    crate::desktop::light::Light::preview(&guard.settings),
                );
                let mut rgba = vec![0; 384 * 384 * 4];
                premul_bgra_to_straight_rgba(&pix, &mut rgba);
                rgba
            } else if query_param(query, "portrait") == Some("1") {
                guard.portrait_rgba(idx)?
            } else {
                guard.skin_thumb_rgba(idx)?
            };
            Some(("application/octet-stream", rgba))
        }
        "/api/gallery/frame" => {
            let skin = query_param(query, "skin").unwrap_or("0");
            let clip = query_param(query, "clip")?;
            let frame = query_param(query, "frame")?.parse::<usize>().ok()?;
            let service = SERVICE.get_or_init(|| Mutex::new(PanelService::new()));
            let mut guard = service.lock().ok()?;
            Some((
                "application/octet-stream",
                guard.gallery_frame_rgba(skin, clip, frame)?,
            ))
        }
        _ => None,
    }
}

/// Force-refresh the panel's cached settings & skins when reopened.
pub fn refresh_from_disk() {
    if let Some(lock) = SERVICE.get()
        && let Ok(mut guard) = lock.lock()
    {
        guard.reload_disk();
    }
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(v);
        }
    }
    None
}

#[derive(Serialize)]
struct SkinSummary {
    index: usize,
    name: String,
    style: Style,
    file_name: String,
    bundled: bool,
    paint_layers: usize,
    marks: usize,
    parts: usize,
}

#[derive(Serialize)]
struct LayerSummary {
    index: usize,
    name: String,
    visible: bool,
    opacity: f32,
    empty: bool,
}

#[derive(Deserialize, Serialize, Clone)]
struct WorkshopCatDto {
    name: String,
    style: Style,
    cursor_scale: f32,
    fur: Ink,
    eye: Ink,
    edge: Ink,
    hair: Ink,
    accent: Ink,
    head: [f32; 3],
    body: [f32; 2],
    height: f32,
    leg: f32,
    paw: f32,
    ear: [f32; 6],
    eyes: [f32; 4],
    tail: [f32; 3],
    ear_shape: Ears,
    socks: Option<Ink>,
    inner: Option<Ink>,
    tip: Option<Ink>,
    pupil: Option<Ink>,
    shine: Option<Ink>,
    marks: Vec<Layer>,
    parts: Vec<Layer>,
}

impl WorkshopCatDto {
    fn from_cat(c: &Cat) -> Self {
        Self {
            name: c.name.clone(),
            style: c.style,
            cursor_scale: c.cursor_scale,
            fur: c.fur,
            eye: c.eye,
            edge: c.edge,
            hair: c.hair,
            accent: c.accent,
            head: c.head,
            body: c.body,
            height: c.height,
            leg: c.leg,
            paw: c.paw,
            ear: c.ear,
            eyes: c.eyes,
            tail: c.tail,
            ear_shape: c.ear_shape,
            socks: c.socks,
            inner: c.inner,
            tip: c.tip,
            pupil: c.pupil,
            shine: c.shine,
            marks: c.marks.clone(),
            parts: c.parts.clone(),
        }
    }

    fn apply_into(self, target: &mut Cat) -> Result<(), String> {
        let name: String = self
            .name
            .trim()
            .chars()
            .filter(|c| !c.is_control() && *c != '&')
            .take(40)
            .collect();
        if name.is_empty() {
            return Err("请填写角色名称".into());
        }
        if self.marks.len() > 128 || self.parts.len() > 96 {
            return Err("花纹最多 128 个，配饰最多 96 个".into());
        }
        for layer in self.marks.iter().chain(self.parts.iter()) {
            if layer.at.iter().any(|a| !a.is_finite() || a.abs() > 120.)
                || layer
                    .r
                    .iter()
                    .any(|a| !a.is_finite() || !(0.05..=100.).contains(a))
                || layer
                    .rotate
                    .iter()
                    .any(|a| !a.is_finite() || a.abs() > 3600.)
            {
                return Err("花纹或配饰的位置、尺寸或旋转超出范围".into());
            }
        }
        target.name = name;
        target.style = self.style;
        target.cursor_scale = self.cursor_scale.clamp(0.75, 1.0);
        target.fur = self.fur;
        target.eye = self.eye;
        target.edge = self.edge;
        target.hair = self.hair;
        target.accent = self.accent;
        target.head = self.head.map(|x| x.clamp(4., 40.));
        target.body = self.body.map(|x| x.clamp(5., 32.));
        target.height = self.height.clamp(0.35, 2.3);
        target.leg = self.leg.clamp(0.35, 2.3);
        target.paw = self.paw.clamp(0.35, 2.3);
        target.tail[0] = self.tail[0].clamp(0., 90.);
        target.tail[1] = self.tail[1].clamp(0.25, 20.);
        target.tail[2] = self.tail[2].clamp(0.25, 20.);
        target.ear = self.ear.map(|x| x.clamp(-42., 50.));
        target.ear[2] = target.ear[2].max(0.2);
        target.ear[5] = target.ear[5].clamp(0.2, 16.);
        target.eyes[0] = self.eyes[0].clamp(0., target.head[0] * 0.92);
        target.eyes[1] = self.eyes[1].clamp(-target.head[1] * 0.9, target.head[1] * 0.9);
        target.eyes[2] = self.eyes[2].clamp(0.15, 16.);
        target.eyes[3] = self.eyes[3].clamp(0., 20.);
        target.ear_shape = self.ear_shape;
        target.socks = self.socks;
        target.inner = self.inner;
        target.tip = self.tip;
        target.pupil = self.pupil;
        target.shine = self.shine;
        target.marks = self.marks;
        target.parts = self.parts;
        Ok(())
    }
}

struct WorkshopSession {
    source_index: Option<usize>,
    cat: Cat,
    active_layer: usize,
    pose_id: u32,
    yaw_deg: f32,
    pitch_deg: f32,
    show_parts: bool,
    renderer: Renderer,
    pixels: Vec<u32>,
    rgba: Vec<u8>,
    frame_dirty: bool,
    geom: Option<(PoseGeometry, TexelCloud)>,
    stroke: Option<ActiveStroke>,
    undo: Vec<Cat>,
    redo: Vec<Cat>,
    rev: u64,
}

impl WorkshopSession {
    fn new(cat: Cat, source_index: Option<usize>) -> Self {
        let mut s = Self {
            source_index,
            cat,
            active_layer: 0,
            pose_id: 0,
            yaw_deg: 0.,
            pitch_deg: 22.,
            show_parts: true,
            renderer: Renderer::new(),
            pixels: Vec::new(),
            rgba: vec![0; WORKSHOP_RES * WORKSHOP_RES * 4],
            frame_dirty: true,
            geom: None,
            stroke: None,
            undo: Vec::new(),
            redo: Vec::new(),
            rev: 1,
        };
        s.ensure_layer();
        s
    }

    fn load_cat(&mut self, cat: Cat, source_index: Option<usize>) {
        self.source_index = source_index;
        self.cat = cat;
        self.active_layer = 0;
        self.ensure_layer();
        self.stroke = None;
        self.undo.clear();
        self.redo.clear();
        self.invalidate_all();
    }

    fn ensure_layer(&mut self) {
        if self.cat.paint_layers.is_empty() {
            self.cat.paint_layers.push(PaintLayer::default());
        }
        self.active_layer = self
            .active_layer
            .min(self.cat.paint_layers.len().saturating_sub(1));
    }

    fn push_undo(&mut self) {
        if self.undo.len() >= MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(self.cat.clone());
        self.redo.clear();
    }

    fn invalidate_frame(&mut self) {
        self.cat.invalidate_paint();
        self.frame_dirty = true;
        self.rev = self.rev.wrapping_add(1);
    }

    fn invalidate_all(&mut self) {
        self.geom = None;
        self.invalidate_frame();
    }

    fn current_pose(&mut self) -> Pose {
        self.renderer.signature = 0.;
        match self.pose_id {
            1 => {
                if self.cat.style == Style::Columbia {
                    self.renderer.signature = 1.;
                    crate::columbia::sit(1.35, 1.)
                } else {
                    pose::sit(1.)
                }
            }
            2 => {
                self.renderer.signature = 1.;
                skins::signature(self.cat.style, 1.)
            }
            3 => pose::stretch(),
            4 => pose::loaf(1.),
            5 => pose::sleep(1.),
            6 => pose::walk(0.25, 1.),
            _ => {
                let mut p = pose::stand();
                p.tail_side = 0.4;
                p.tail_lift = -1.2;
                p.tail_curl_up = 2.8;
                p.tail_curl_side = 1.55;
                p
            }
        }
    }

    fn ensure_rendered(&mut self) {
        if !self.frame_dirty {
            return;
        }
        let pose = self.current_pose();
        let yaw = self.yaw_deg.to_radians();
        let pitch = self.pitch_deg.to_radians();
        self.renderer.workshop_pitch = Some(pitch);
        self.renderer.hide_parts = !self.show_parts;
        self.renderer.draw_into(
            &mut self.pixels,
            &self.cat,
            &pose,
            yaw,
            0.,
            1.,
            WORKSHOP_RES,
            false,
            false,
        );
        self.renderer.workshop_pitch = None;
        self.renderer.hide_parts = false;
        premul_bgra_to_straight_rgba(&self.pixels, &mut self.rgba);
        self.frame_dirty = false;
    }

    fn ensure_geometry(&mut self) {
        if self.geom.is_some() {
            return;
        }
        let pose = self.current_pose();
        let yaw = self.yaw_deg.to_radians();
        let pitch = self.pitch_deg.to_radians();
        let pg = self.renderer.draw_workshop(
            &mut self.pixels,
            &self.cat,
            &pose,
            yaw,
            pitch,
            WORKSHOP_RES,
            self.show_parts,
        );
        premul_bgra_to_straight_rgba(&self.pixels, &mut self.rgba);
        self.frame_dirty = false;
        let cloud = TexelCloud::build(&pg);
        self.geom = Some((pg, cloud));
    }

    fn state_json(&self) -> Value {
        let layers: Vec<LayerSummary> = self
            .cat
            .paint_layers
            .iter()
            .enumerate()
            .map(|(index, l)| LayerSummary {
                index,
                name: l.name.clone(),
                visible: l.visible,
                opacity: l.opacity,
                empty: l.surfaces.values().all(|m| m.is_empty()),
            })
            .collect();
        json!({
            "source_index": self.source_index,
            "cat": WorkshopCatDto::from_cat(&self.cat),
            "layers": layers,
            "active_layer": self.active_layer,
            "pose": self.pose_id,
            "yaw": self.yaw_deg,
            "pitch": self.pitch_deg,
            "show_parts": self.show_parts,
            "can_undo": !self.undo.is_empty(),
            "can_redo": !self.redo.is_empty(),
            "rev": self.rev,
            "res": WORKSHOP_RES,
        })
    }
}

struct GalleryCache {
    key: (String, u64, usize),
    player: atlas::ClipPlayer,
}

struct PanelService {
    settings: Settings,
    cats: Vec<Cat>,
    errors: Vec<String>,
    thumb_renderer: Renderer,
    toy_renderer: Option<Renderer>,
    trial: Option<Box<trial::Trial>>,
    thumb_cache: Vec<Option<Vec<u8>>>,
    workshop: WorkshopSession,
    gallery: Option<GalleryCache>,
    skin_rev: u64,
}

impl PanelService {
    fn new() -> Self {
        let settings = Settings::load_or_desktop();
        let (cats, errors) = cat::load(&cat::dir());
        let active_idx = cats
            .iter()
            .position(|c| c.name == settings.skin)
            .unwrap_or(0);
        let initial_cat = cats.get(active_idx).cloned().unwrap_or_default();
        let count = cats.len();
        Self {
            settings,
            cats,
            errors,
            thumb_renderer: Renderer::new(),
            toy_renderer: None,
            trial: None,
            thumb_cache: vec![None; count],
            workshop: WorkshopSession::new(initial_cat, Some(active_idx)),
            gallery: None,
            skin_rev: 1,
        }
    }

    fn reload_disk(&mut self) {
        self.settings = Settings::load_or_desktop();
        self.reload_cats();
    }

    fn reload_cats(&mut self) {
        let (cats, errors) = cat::load(&cat::dir());
        self.cats = cats;
        self.errors = errors;
        self.thumb_cache = vec![None; self.cats.len()];
        self.gallery = None;
        self.skin_rev = self.skin_rev.wrapping_add(1);
        if !self.cats.iter().any(|c| c.name == self.settings.skin)
            && let Some(first) = self.cats.first()
        {
            self.settings.skin.clone_from(&first.name);
        }
    }

    fn skins_json(&self) -> Vec<SkinSummary> {
        self.cats
            .iter()
            .enumerate()
            .map(|(index, c)| {
                let file_name = c
                    .source
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let bundled = matches!(
                    file_name.as_str(),
                    "01-Black.json" | "02-Columbia.json" | "03-Sesame.json"
                );
                let non_empty_paint = c
                    .paint_layers
                    .iter()
                    .filter(|l| l.surfaces.values().any(|m| !m.is_empty()))
                    .count();
                SkinSummary {
                    index,
                    name: c.name.clone(),
                    style: c.style,
                    file_name,
                    bundled,
                    paint_layers: non_empty_paint,
                    marks: c.marks.len(),
                    parts: c.parts.len(),
                }
            })
            .collect()
    }

    fn workshop_rgba(&mut self) -> Vec<u8> {
        self.workshop.ensure_rendered();
        self.workshop.rgba.clone()
    }

    fn skin_thumb_rgba(&mut self, idx: usize) -> Option<Vec<u8>> {
        if idx >= self.cats.len() {
            return None;
        }
        if let Some(cached) = &self.thumb_cache[idx] {
            return Some(cached.clone());
        }
        let c = &self.cats[idx];
        let pose = if c.style == Style::Black {
            let mut p = pose::stand();
            p.tail_side = 0.4;
            p.tail_lift = -1.2;
            p.tail_curl_up = 2.8;
            p.tail_curl_side = 1.55;
            self.thumb_renderer.signature = 0.;
            p
        } else {
            self.thumb_renderer.signature = 1.;
            skins::signature(c.style, 1.)
        };
        let mut pix = Vec::new();
        self.thumb_renderer
            .draw_into(&mut pix, c, &pose, 0., 0., 1., THUMB_RES, false, false);
        self.thumb_renderer.signature = 0.;
        let mut rgba = vec![0u8; THUMB_RES * THUMB_RES * 4];
        premul_bgra_to_straight_rgba(&pix, &mut rgba);
        self.thumb_cache[idx] = Some(rgba.clone());
        Some(rgba)
    }

    fn portrait_rgba(&mut self, idx: usize) -> Option<Vec<u8>> {
        let cat = self.cats.get(idx)?;
        let portrait = if cat.style == Style::Columbia {
            self.thumb_renderer.signature = 1.;
            crate::columbia::sit(1.5, 0.)
        } else {
            pose::sit(1.)
        };
        let pixels = self
            .thumb_renderer
            .draw(cat, &portrait, 0., 0., 0., THUMB_RES, false, false);
        self.thumb_renderer.signature = 0.;
        let mut rgba = vec![0; THUMB_RES * THUMB_RES * 4];
        premul_bgra_to_straight_rgba(&pixels, &mut rgba);
        Some(rgba)
    }

    fn gallery_frame_rgba(
        &mut self,
        skin_sel: &str,
        clip_id: &str,
        frame_idx: usize,
    ) -> Option<Vec<u8>> {
        let (key_tag, rev, cat) = if skin_sel == "workshop" {
            ("workshop".to_owned(), self.workshop.rev, &self.workshop.cat)
        } else {
            let idx = skin_sel.parse::<usize>().ok().unwrap_or(0);
            let c = self.cats.get(idx)?;
            (format!("skin:{idx}"), self.skin_rev, c)
        };
        if let Some(action) = clip_id.strip_prefix("toy-") {
            // The toy player is only allocated when a toy clip is requested.
            let renderer = self.toy_renderer.get_or_insert_with(Renderer::live_preview);
            let pixels = crate::desktop::showcase::frame(
                renderer,
                cat,
                &self.settings,
                action,
                frame_idx as f32 / 60.,
                288,
            )?;
            let mut rgba = vec![0; 288 * 288 * 4];
            premul_bgra_to_straight_rgba(&pixels, &mut rgba);
            return Some(rgba);
        }
        let clip = clip_id.parse::<usize>().ok()?.min(23);
        let cache_key = (key_tag, rev, clip);
        let rebuild = self
            .gallery
            .as_ref()
            .is_none_or(|g| g.key != cache_key || g.player.needs_rewind(frame_idx));
        if rebuild {
            self.gallery = Some(GalleryCache {
                key: cache_key,
                player: atlas::ClipPlayer::new(cat, clip, &self.settings),
            });
        }
        Some(self.gallery.as_mut()?.player.frame(frame_idx))
    }

    fn save_and_notify(&mut self) -> Result<(), String> {
        self.settings = self.settings.clone().validated();
        self.settings.save()?;
        fire_notify(&self.settings);
        Ok(())
    }

    fn dispatch(&mut self, request_json: &str) -> Result<Value, String> {
        #[derive(Deserialize)]
        struct Req {
            cmd: String,
            #[serde(default)]
            args: Value,
        }
        let req: Req = serde_json::from_str(request_json).map_err(|e| e.to_string())?;
        let a = &req.args;
        match req.cmd.as_str() {
            "yarn_preview" => {
                let model = serde_json::from_value::<crate::yarn::Design>(a["model"].clone())
                    .map_err(|_| "无法读取毛线球模型")?;
                let angle = |key: &str| a[key].as_f64().unwrap_or(0.).clamp(-1000., 1000.) as f32;
                Ok(Value::String(crate::yarn::preview(
                    model,
                    angle("yaw"),
                    angle("pitch"),
                )))
            }
            "update_status" => Ok(crate::updates::status()),
            "screen_status" => Ok(json!(crate::desktop::focus::status())),
            "lighting_status" => Ok(json!({
                "phase":crate::desktop::light::status(),
                "revision":crate::desktop::light::revision(),
            })),
            "check_update" => {
                crate::updates::check(false);
                Ok(crate::updates::status())
            }
            "download_update" => {
                crate::updates::download(false)?;
                Ok(crate::updates::status())
            }
            #[cfg(any(windows, all(target_os = "macos", feature = "macos-app")))]
            "install_update" => {
                crate::updates::download(true)?;
                Ok(crate::updates::status())
            }
            "show_update" => {
                open_folder_in_os(&crate::updates::folder()?)?;
                Ok(Value::Null)
            }
            "release_page" => {
                open_folder_in_os(Path::new(crate::updates::RELEASES))?;
                Ok(Value::Null)
            }
            "init" => {
                let clips = atlas::clips_info(&self.settings);
                Ok(json!({
                    "platform": if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "other" },
                    "version": env!("CARGO_PKG_VERSION"),
                    "settings": self.settings,
                    "defaults": Settings::desktop(),
                    "skins": self.skins_json(),
                    "skin_rev": self.skin_rev,
                    "errors": self.errors,
                    "workshop": self.workshop.state_json(),
                    "clips": clips,
                    "cats_dir": cat::dir().to_string_lossy(),
                }))
            }
            "shortcut_recording" => {
                let active = a["active"] == true;
                set_recording(active);
                #[cfg(windows)]
                if NOTIFY.get().is_none() {
                    crate::win::tray_recording(active);
                }
                fire_notify(&self.settings);
                Ok(Value::Null)
            }
            "toy_round" => {
                let cfg = &self.settings;
                let round = requested_game(cfg, a["game"].as_str())?;
                #[cfg(windows)]
                if NOTIFY.get().is_none() && !cfg!(test) {
                    crate::win::request_tray_game(round)?;
                    return Ok(Value::Null);
                }
                *TOY_REQUEST.lock().map_err(|_| "无法安排玩球")? = Some(round);
                Ok(Value::Null)
            }
            "desktop_state" => {
                self.settings = Settings::load_or_desktop();
                let live = &self.settings;
                Ok(json!({
                    "follow_enabled": live.follow_enabled, "pet_visible": live.pet_visible,
                    "cursor": live.cursor, "cursor_mode": live.cursor_mode,
                    "roam_enabled": live.roam_enabled, "actions_enabled": live.actions_enabled,
                    "toy_fetch": live.toy_fetch, "toy_autoplay": live.toy_autoplay,
                    "toys_enabled": live.toys_enabled, "toy_count": live.toy_count,
                    "toy_style": live.toy_style, "toy_mixed": live.toy_mixed,
                    "toy_size": live.toy_size, "toy_slots": live.toy_slots,
                    "skin": live.skin, "size_points": live.base_points(), "auto_size": live.auto_size,
                    "sit_after": live.sit_after, "nap_after": live.nap_after,
                    "hotkeys": live.hotkeys, "failed": registration_failures(),
                }))
            }
            "save_settings" => {
                let incoming: Settings =
                    serde_json::from_value(a["settings"].clone()).map_err(|e| e.to_string())?;
                crate::controls::validate(&incoming.hotkeys)?;
                let next = incoming.validated();
                if next.hold_delay != self.settings.hold_delay {
                    self.gallery = None;
                }
                let changed = next.scroll_turns != self.settings.scroll_turns
                    || next.scroll_speed != self.settings.scroll_speed
                    || next.scroll_tail != self.settings.scroll_tail;
                self.settings = next;
                self.save_and_notify()?;
                if changed {
                    self.gallery = None;
                    return Ok(json!({ "settings": self.settings, "clips": atlas::clips_info(&self.settings) }));
                }
                Ok(json!({ "settings": self.settings }))
            }
            "skin_select" => {
                let idx = a["index"].as_u64().ok_or("缺少角色索引")? as usize;
                if idx >= self.cats.len()
                    || !crate::controls::apply(
                        &mut self.settings,
                        &self.cats,
                        crate::controls::SKIN + idx as u32,
                    )
                {
                    return Err("角色不存在".into());
                }
                self.save_and_notify()?;
                Ok(json!({
                    "settings": self.settings,
                    "skins": self.skins_json(),
                }))
            }
            "skins_reload" => {
                self.reload_cats();
                fire_notify(&self.settings);
                Ok(json!({
                    "skins": self.skins_json(),
                    "skin_rev": self.skin_rev,
                    "errors": self.errors,
                    "settings": self.settings,
                }))
            }
            "skin_duplicate" => {
                let idx = a["index"].as_u64().ok_or("缺少角色索引")? as usize;
                let mut copy = self.cats.get(idx).ok_or("角色不存在")?.clone();
                if self.cats.len() >= 64 {
                    return Err("角色数量已达 64 个上限".into());
                }
                copy.name = unique_cat_name(&self.cats, &format!("{} 副本", copy.name));
                let dest = unique_cat_file(&cat::dir(), &copy.name);
                write_cat_file(&dest, &copy)?;
                self.reload_cats();
                let new_idx = self
                    .cats
                    .iter()
                    .position(|c| c.name == copy.name)
                    .unwrap_or(0);
                if let Some(loaded) = self.cats.get(new_idx).cloned() {
                    self.workshop.load_cat(loaded, Some(new_idx));
                }
                fire_notify(&self.settings);
                Ok(json!({
                    "skins": self.skins_json(),
                    "skin_rev": self.skin_rev,
                    "workshop": self.workshop.state_json(),
                }))
            }
            "skin_delete" => {
                let idx = a["index"].as_u64().ok_or("缺少角色索引")? as usize;
                let target = self.cats.get(idx).ok_or("角色不存在")?.clone();
                let file_name = target
                    .source
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let is_bundled = matches!(
                    file_name.as_str(),
                    "01-Black.json" | "02-Columbia.json" | "03-Sesame.json"
                );
                if is_bundled {
                    // Restore bundled character to its original factory JSON.
                    if let Some(b_dir) = cat::bundled_dir() {
                        let factory = b_dir.join(&file_name);
                        if let Some(dst) = &target.source
                            && factory.is_file()
                            && &factory != dst
                        {
                            std::fs::copy(&factory, dst).map_err(|e| e.to_string())?;
                        } else {
                            let default_json = match file_name.as_str() {
                                "01-Black.json" => include_str!("../cats/01-Black.json"),
                                "02-Columbia.json" => include_str!("../cats/02-Columbia.json"),
                                _ => include_str!("../cats/03-Sesame.json"),
                            };
                            if let Some(dst) = &target.source {
                                std::fs::write(dst, default_json).map_err(|e| e.to_string())?;
                            }
                        }
                    }
                } else {
                    if self.cats.len() <= 1 {
                        return Err("至少需要保留一个角色".into());
                    }
                    if let Some(path) = &target.source
                        && path.is_file()
                    {
                        std::fs::remove_file(path).map_err(|e| e.to_string())?;
                    }
                }
                self.reload_cats();
                let _ = self.save_and_notify();
                Ok(json!({
                    "skins": self.skins_json(),
                    "skin_rev": self.skin_rev,
                    "settings": self.settings,
                }))
            }
            "skin_import_json" => {
                let raw = a["json"].as_str().ok_or("缺少 JSON 内容")?;
                if raw.len() > 4 * 1024 * 1024 {
                    return Err("仅支持 4 MB 以内的角色 JSON 文件".into());
                }
                let mut imported = cat::parse(raw)?;
                let folder = cat::dir();
                std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
                let existing = self.cats.iter().find(|c| c.name == imported.name);
                let dest = if let Some(ex) = existing {
                    if a["overwrite"].as_bool() == Some(true) {
                        ex.source
                            .clone()
                            .unwrap_or_else(|| unique_cat_file(&folder, &imported.name))
                    } else {
                        imported.name = unique_cat_name(&self.cats, &imported.name);
                        unique_cat_file(&folder, &imported.name)
                    }
                } else {
                    if self.cats.len() >= 64 {
                        return Err("角色文件已达 64 个上限".into());
                    }
                    unique_cat_file(&folder, &imported.name)
                };
                write_cat_file(&dest, &imported)?;
                self.reload_cats();
                let new_idx = self
                    .cats
                    .iter()
                    .position(|c| c.name == imported.name)
                    .unwrap_or(0);
                if let Some(loaded) = self.cats.get(new_idx).cloned() {
                    self.workshop.load_cat(loaded, Some(new_idx));
                }
                self.settings.skin = imported.name;
                self.save_and_notify()?;
                Ok(json!({
                    "skins": self.skins_json(),
                    "skin_rev": self.skin_rev,
                    "settings": self.settings,
                    "workshop": self.workshop.state_json(),
                }))
            }
            "skin_export_json" => {
                let c = if let Some(idx) = a["index"].as_u64() {
                    self.cats.get(idx as usize).ok_or("角色不存在")?
                } else {
                    &self.workshop.cat
                };
                let text = serde_json::to_string_pretty(c).map_err(|e| e.to_string())?;
                let safe = sanitize_filename(&c.name);
                Ok(json!({
                    "file_name": format!("50-{safe}.json"),
                    "json": format!("{text}\n"),
                }))
            }
            "open_cats_dir" => {
                let folder = cat::dir();
                let _ = std::fs::create_dir_all(&folder);
                open_folder_in_os(&folder)?;
                Ok(json!({ "path": folder.to_string_lossy() }))
            }
            // --- 3D Workshop & Multi-Layer / Multi-Pose Brush Commands ---
            "workshop_load" => {
                if a["blank"].as_bool() == Some(true) {
                    let c = Cat {
                        name: unique_cat_name(&self.cats, "新猫咪"),
                        ..Default::default()
                    };
                    self.workshop.load_cat(c, None);
                } else {
                    let idx = a["index"].as_u64().unwrap_or(0) as usize;
                    let c = self.cats.get(idx).ok_or("角色不存在")?.clone();
                    self.workshop.load_cat(c, Some(idx));
                }
                Ok(self.workshop.state_json())
            }
            "workshop_view" => {
                let pose_changed = if let Some(p) = a["pose"].as_u64() {
                    let np = (p as u32).min(6);
                    let changed = np != self.workshop.pose_id;
                    self.workshop.pose_id = np;
                    changed
                } else {
                    false
                };
                let mut cam_changed = false;
                if let Some(yaw) = a["yaw"].as_f64() {
                    let ny = (yaw as f32).clamp(-180., 180.);
                    cam_changed |= (ny - self.workshop.yaw_deg).abs() > 0.01;
                    self.workshop.yaw_deg = ny;
                }
                if let Some(pitch) = a["pitch"].as_f64() {
                    let np = (pitch as f32).clamp(-45., 65.);
                    cam_changed |= (np - self.workshop.pitch_deg).abs() > 0.01;
                    self.workshop.pitch_deg = np;
                }
                if let Some(sp) = a["show_parts"].as_bool() {
                    cam_changed |= sp != self.workshop.show_parts;
                    self.workshop.show_parts = sp;
                }
                if pose_changed || cam_changed {
                    self.workshop.invalidate_all();
                }
                Ok(json!({
                    "pose": self.workshop.pose_id,
                    "yaw": self.workshop.yaw_deg,
                    "pitch": self.workshop.pitch_deg,
                    "show_parts": self.workshop.show_parts,
                    "rev": self.workshop.rev,
                }))
            }
            "workshop_snapshot" => {
                self.workshop.push_undo();
                Ok(json!({
                    "can_undo": !self.workshop.undo.is_empty(),
                    "can_redo": !self.workshop.redo.is_empty(),
                }))
            }
            "workshop_update_cat" => {
                if a["push_undo"].as_bool() == Some(true) {
                    self.workshop.push_undo();
                }
                let dto: WorkshopCatDto =
                    serde_json::from_value(a["cat"].clone()).map_err(|e| e.to_string())?;
                dto.apply_into(&mut self.workshop.cat)?;
                self.workshop.invalidate_all();
                Ok(self.workshop.state_json())
            }
            "workshop_stroke_begin" => {
                self.workshop.ensure_layer();
                let li = self.workshop.active_layer;
                if !self.workshop.cat.paint_layers[li].visible {
                    return Err("当前涂装图层已隐藏，请先开启显示再落笔".into());
                }
                let color_str = a["color"].as_str().unwrap_or("#ff8844");
                let color = parse_hex_color(color_str)?;
                let spec = BrushSpec {
                    color,
                    radius: (a["radius"].as_f64().unwrap_or(5.0) as f32).clamp(0.4, 42.0),
                    hardness: (a["hardness"].as_f64().unwrap_or(0.5) as f32).clamp(0., 0.98),
                    opacity: (a["opacity"].as_f64().unwrap_or(1.0) as f32).clamp(0.02, 1.0),
                    erase: a["erase"].as_bool().unwrap_or(false),
                    mirror: a["mirror"].as_bool().unwrap_or(false),
                };
                let x = (a["x"].as_f64().unwrap_or(0.) as f32) * WORKSHOP_RES as f32;
                let y = (a["y"].as_f64().unwrap_or(0.) as f32) * WORKSHOP_RES as f32;
                self.workshop.ensure_geometry();
                self.workshop.push_undo();
                let mut stroke =
                    ActiveStroke::begin(&self.workshop.cat.paint_layers[li], li, spec);
                let hit = if let Some((geom, cloud)) = &self.workshop.geom {
                    stroke.dab_screen(
                        x,
                        y,
                        geom,
                        cloud,
                        &mut self.workshop.cat.paint_layers[li],
                    )
                } else {
                    false
                };
                self.workshop.stroke = Some(stroke);
                if hit {
                    self.workshop.invalidate_frame();
                }
                Ok(json!({
                    "hit": hit,
                    "rev": self.workshop.rev,
                }))
            }
            "workshop_stroke_move" => {
                let Some(mut stroke) = self.workshop.stroke.take() else {
                    return Ok(json!({ "hit": false, "rev": self.workshop.rev }));
                };
                let li = stroke.layer_index;
                let mut hit_any = false;
                if let (Some(pts), Some((geom, cloud))) =
                    (a["points"].as_array(), &self.workshop.geom)
                    && li < self.workshop.cat.paint_layers.len()
                {
                    for pt in pts {
                        if let Some(arr) = pt.as_array()
                            && arr.len() >= 2
                        {
                            let x = (arr[0].as_f64().unwrap_or(0.) as f32) * WORKSHOP_RES as f32;
                            let y = (arr[1].as_f64().unwrap_or(0.) as f32) * WORKSHOP_RES as f32;
                            hit_any |= stroke.dab_screen(
                                x,
                                y,
                                geom,
                                cloud,
                                &mut self.workshop.cat.paint_layers[li],
                            );
                        }
                    }
                }
                self.workshop.stroke = Some(stroke);
                if hit_any {
                    self.workshop.invalidate_frame();
                }
                Ok(json!({
                    "hit": hit_any,
                    "rev": self.workshop.rev,
                }))
            }
            "workshop_stroke_end" => {
                if let Some(stroke) = self.workshop.stroke.take()
                    && !stroke.touched
                {
                    self.workshop.undo.pop();
                }
                Ok(self.workshop.state_json())
            }
            "workshop_eyedrop" => {
                self.workshop.ensure_rendered();
                let x = ((a["x"].as_f64().unwrap_or(0.5) as f32) * WORKSHOP_RES as f32)
                    .round()
                    .clamp(0., (WORKSHOP_RES - 1) as f32) as usize;
                let y = ((a["y"].as_f64().unwrap_or(0.5) as f32) * WORKSHOP_RES as f32)
                    .round()
                    .clamp(0., (WORKSHOP_RES - 1) as f32) as usize;
                let idx = (y * WORKSHOP_RES + x) * 4;
                let alpha = self.workshop.rgba[idx + 3];
                if alpha < 16 {
                    return Ok(json!({ "color": null }));
                }
                let hex = format!(
                    "#{:02x}{:02x}{:02x}",
                    self.workshop.rgba[idx],
                    self.workshop.rgba[idx + 1],
                    self.workshop.rgba[idx + 2]
                );
                Ok(json!({ "color": hex }))
            }
            "workshop_place_layer" => {
                // Drag a 3D ellipsoid mark or accessory (`parts`) in screen space.
                let group = a["group"].as_str().unwrap_or("marks");
                let idx = a["index"].as_u64().unwrap_or(0) as usize;
                let dx = a["dx"].as_f64().unwrap_or(0.) as f32;
                let dy = a["dy"].as_f64().unwrap_or(0.) as f32;
                let yaw = self.workshop.yaw_deg.to_radians();
                let (sn, cs) = yaw.sin_cos();
                let list = if group == "parts" {
                    &mut self.workshop.cat.parts
                } else {
                    &mut self.workshop.cat.marks
                };
                if let Some(item) = list.get_mut(idx) {
                    let span = crate::model::SPAN;
                    let wx = dx * span;
                    let wy = -dy * span;
                    item.at[0] = (item.at[0] + wx * cs).clamp(-100., 100.);
                    item.at[1] = (item.at[1] + wy).clamp(-100., 100.);
                    item.at[2] = (item.at[2] + wx * sn).clamp(-100., 100.);
                    self.workshop.invalidate_all();
                }
                Ok(self.workshop.state_json())
            }
            "workshop_add_preset" => {
                let kind = a["kind"].as_str().unwrap_or("mark");
                self.workshop.push_undo();
                match kind {
                    "bowtie" => {
                        if self.workshop.cat.parts.len() + 3 > 96 {
                            return Err("配饰数量已达 96 项上限".into());
                        }
                        for s in [-1., 1.] {
                            self.workshop.cat.parts.push(Layer {
                                bone: Bone::Head,
                                at: [11. + 4.2 * s, 14., 11.],
                                r: [4.7, 3.9, 2.5],
                                rotate: [0., 0., -s * 22.],
                                color: Ink(0xda435a),
                            });
                        }
                        self.workshop.cat.parts.push(Layer {
                            bone: Bone::Head,
                            at: [11., 14., 13.],
                            r: [2.4, 2.4, 2.1],
                            rotate: [0., 0., 0.],
                            color: Ink(0xffb84c),
                        });
                    }
                    "collar" => {
                        if self.workshop.cat.parts.len() + 2 > 96 {
                            return Err("配饰数量已达 96 项上限".into());
                        }
                        self.workshop.cat.parts.push(Layer {
                            bone: Bone::Chest,
                            at: [0., 9.5, 4.5],
                            r: [12.5, 2.4, 12.5],
                            rotate: [14., 0., 0.],
                            color: Ink(0xd64550),
                        });
                        self.workshop.cat.parts.push(Layer {
                            bone: Bone::Chest,
                            at: [0., 7.2, 16.2],
                            r: [3.0, 3.0, 2.8],
                            rotate: [0., 0., 0.],
                            color: Ink(0xf4c44e),
                        });
                    }
                    "part" => {
                        if self.workshop.cat.parts.len() >= 96 {
                            return Err("配饰数量已达 96 项上限".into());
                        }
                        self.workshop.cat.parts.push(Layer {
                            bone: Bone::Head,
                            at: [0., 16., 0.],
                            r: [11., 3.5, 11.],
                            rotate: [0., 0., 0.],
                            color: Ink(0xdf5548),
                        });
                    }
                    _ => {
                        if self.workshop.cat.marks.len() >= 128 {
                            return Err("椭球花纹已达 128 项上限".into());
                        }
                        self.workshop.cat.marks.push(Layer {
                            bone: Bone::Head,
                            at: [0., 6., 15.],
                            r: [5., 9., 7.],
                            rotate: [0., 0., 0.],
                            color: Ink(0xfff3dd),
                        });
                    }
                }
                self.workshop.invalidate_all();
                Ok(self.workshop.state_json())
            }
            "workshop_layer_op" => {
                let op = a["op"].as_str().unwrap_or("");
                let idx = a["index"]
                    .as_u64()
                    .map(|v| v as usize)
                    .unwrap_or(self.workshop.active_layer);
                self.workshop.ensure_layer();
                match op {
                    "select" => {
                        if idx < self.workshop.cat.paint_layers.len() {
                            self.workshop.active_layer = idx;
                        }
                    }
                    "add" => {
                        if self.workshop.cat.paint_layers.len() >= 16 {
                            return Err("涂装图层最多支持 16 层".into());
                        }
                        self.workshop.push_undo();
                        let n = self.workshop.cat.paint_layers.len() + 1;
                        self.workshop.cat.paint_layers.push(PaintLayer {
                            name: format!("涂装层 {n}"),
                            ..PaintLayer::default()
                        });
                        self.workshop.active_layer = self.workshop.cat.paint_layers.len() - 1;
                        self.workshop.invalidate_frame();
                    }
                    "toggle" => {
                        if idx < self.workshop.cat.paint_layers.len() {
                            self.workshop.push_undo();
                            self.workshop.cat.paint_layers[idx].visible =
                                !self.workshop.cat.paint_layers[idx].visible;
                            self.workshop.invalidate_frame();
                        }
                    }
                    "opacity" => {
                        let val = clamp(a["opacity"].as_f64().unwrap_or(1.) as f32);
                        if a["push_undo"].as_bool() == Some(true) {
                            self.workshop.push_undo();
                        }
                        if let Some(layer) = self.workshop.cat.paint_layers.get_mut(idx) {
                            layer.opacity = val;
                            self.workshop.invalidate_frame();
                        }
                    }
                    "rename" => {
                        if let Some(name) = a["name"].as_str()
                            && idx < self.workshop.cat.paint_layers.len()
                        {
                            let clean: String = name
                                .trim()
                                .chars()
                                .filter(|c| !c.is_control())
                                .take(32)
                                .collect();
                            if !clean.is_empty() {
                                self.workshop.push_undo();
                                self.workshop.cat.paint_layers[idx].name = clean;
                            }
                        }
                    }
                    "clear" => {
                        if idx < self.workshop.cat.paint_layers.len() {
                            self.workshop.push_undo();
                            self.workshop.cat.paint_layers[idx].surfaces.clear();
                            self.workshop.invalidate_frame();
                        }
                    }
                    "delete" => {
                        self.workshop.push_undo();
                        if self.workshop.cat.paint_layers.len() <= 1 {
                            self.workshop.cat.paint_layers[0].surfaces.clear();
                        } else if idx < self.workshop.cat.paint_layers.len() {
                            self.workshop.cat.paint_layers.remove(idx);
                            self.workshop.ensure_layer();
                        }
                        self.workshop.invalidate_frame();
                    }
                    "move_up" => {
                        if idx + 1 < self.workshop.cat.paint_layers.len() {
                            self.workshop.push_undo();
                            self.workshop.cat.paint_layers.swap(idx, idx + 1);
                            self.workshop.active_layer = idx + 1;
                            self.workshop.invalidate_frame();
                        }
                    }
                    "move_down" => {
                        if idx > 0 && idx < self.workshop.cat.paint_layers.len() {
                            self.workshop.push_undo();
                            self.workshop.cat.paint_layers.swap(idx, idx - 1);
                            self.workshop.active_layer = idx - 1;
                            self.workshop.invalidate_frame();
                        }
                    }
                    "merge_down" if idx > 0 && idx < self.workshop.cat.paint_layers.len() => {
                        self.workshop.push_undo();
                        let top = self.workshop.cat.paint_layers.remove(idx);
                        let bottom = &mut self.workshop.cat.paint_layers[idx - 1];
                        if top.visible && top.opacity > 0.001 {
                            let op = top.opacity.clamp(0., 1.);
                            for (surf, src) in top.surfaces {
                                let dst = bottom
                                    .surfaces
                                    .entry(surf)
                                    .or_insert_with(|| crate::paint::SurfaceMap::new(surf));
                                for (d, &s) in dst.texels.iter_mut().zip(&src.texels) {
                                    let sa = ((s >> 24) as f32 / 255.) * op;
                                    if sa > 0.0005 {
                                        *d = blend_straight(*d, s & 0xffffff, sa);
                                    }
                                }
                            }
                        }
                        self.workshop.active_layer = idx - 1;
                        self.workshop.invalidate_frame();
                    }
                    _ => {}
                }
                Ok(self.workshop.state_json())
            }
            "workshop_undo" => {
                if let Some(prev) = self.workshop.undo.pop() {
                    let cur = std::mem::replace(&mut self.workshop.cat, prev);
                    self.workshop.redo.push(cur);
                    self.workshop.ensure_layer();
                    self.workshop.invalidate_all();
                }
                Ok(self.workshop.state_json())
            }
            "workshop_redo" => {
                if let Some(next) = self.workshop.redo.pop() {
                    let cur = std::mem::replace(&mut self.workshop.cat, next);
                    self.workshop.undo.push(cur);
                    self.workshop.ensure_layer();
                    self.workshop.invalidate_all();
                }
                Ok(self.workshop.state_json())
            }
            "workshop_get_json" => {
                let mut clean = self.workshop.cat.clone();
                clean
                    .paint_layers
                    .retain(|l| l.surfaces.values().any(|m| !m.is_empty()));
                let text = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
                Ok(json!({ "json": text }))
            }
            "workshop_set_json" => {
                let raw = a["json"].as_str().ok_or("请输入角色 JSON")?;
                let parsed = cat::parse(raw)?;
                self.workshop.push_undo();
                let src = self.workshop.cat.source.clone();
                self.workshop.cat = parsed;
                self.workshop.cat.source = src;
                self.workshop.ensure_layer();
                self.workshop.invalidate_all();
                Ok(self.workshop.state_json())
            }
            "workshop_save" => {
                let save_as_new = a["as_new"].as_bool() == Some(true);
                let mut to_save = self.workshop.cat.clone();
                to_save
                    .paint_layers
                    .retain(|l| l.surfaces.values().any(|m| !m.is_empty()));
                let folder = cat::dir();
                std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;

                let dest = if !save_as_new
                    && let Some(src_idx) = self.workshop.source_index
                    && let Some(existing) = self.cats.get(src_idx)
                    && let Some(path) = &existing.source
                {
                    if self
                        .cats
                        .iter()
                        .enumerate()
                        .any(|(i, c)| i != src_idx && c.name == to_save.name)
                    {
                        return Err("已有另一个同名角色，请换一个角色名称或点“另存为新角色”".into());
                    }
                    path.clone()
                } else {
                    if self.cats.len() >= 64 {
                        return Err("角色数量已达 64 个上限".into());
                    }
                    if self.cats.iter().any(|c| c.name == to_save.name) {
                        to_save.name = unique_cat_name(&self.cats, &to_save.name);
                        self.workshop.cat.name.clone_from(&to_save.name);
                    }
                    unique_cat_file(&folder, &to_save.name)
                };

                write_cat_file(&dest, &to_save)?;
                self.reload_cats();
                let saved_idx = self
                    .cats
                    .iter()
                    .position(|c| c.name == to_save.name)
                    .unwrap_or(0);
                self.workshop.source_index = Some(saved_idx);
                self.workshop.cat.source = Some(dest);
                self.settings.skin = to_save.name;
                self.save_and_notify()?;
                Ok(json!({
                    "skins": self.skins_json(),
                    "skin_rev": self.skin_rev,
                    "settings": self.settings,
                    "workshop": self.workshop.state_json(),
                }))
            }
            #[cfg(windows)]
            "chalk_toggle" | "chalk_undo" | "chalk_clear" => {
                let command = match req.cmd.as_str() {
                    "chalk_toggle" => crate::controls::CHALK,
                    "chalk_undo" => crate::controls::UNDO_CHALK,
                    _ => crate::controls::CLEAR_CHALK,
                };
                crate::win::chalk::request(command)?;
                Ok(Value::Bool(true))
            }
            #[cfg(windows)]
            "fence_screens" => Ok(crate::win::fence::list()),
            #[cfg(windows)]
            "pick_fence" => crate::win::fence::begin(),
            #[cfg(windows)]
            "poll_fence" => crate::win::fence::poll(),
            "begin_trial" => {
                let cat = self
                    .cats
                    .iter()
                    .find(|c| c.name == self.settings.skin)
                    .or_else(|| self.cats.first())
                    .ok_or("请先选择一个角色。")?;
                let trial = Box::new(trial::Trial::new(cat, &self.settings));
                let id = trial.id;
                self.trial = Some(trial);
                LIVE_PREVIEW_OVER_PANEL.store(false, Ordering::Relaxed);
                Ok(json!({ "id": id }))
            }
            "end_trial" => {
                if self
                    .trial
                    .as_ref()
                    .is_some_and(|trial| Some(trial.id) == a["id"].as_u64())
                {
                    self.trial = None;
                }
                Ok(Value::Null)
            }
            "set_live_preview" => {
                let on = a["enabled"].as_bool().unwrap_or(false);
                if !on {
                    self.gallery = None;
                    self.toy_renderer = None;
                }
                LIVE_PREVIEW_OVER_PANEL.store(on, Ordering::Relaxed);
                Ok(json!({ "enabled": on }))
            }
            "launch_playground" => {
                #[cfg(windows)]
                {
                    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                    std::process::Command::new(exe)
                        .arg("--play")
                        .spawn()
                        .map_err(|e| e.to_string())?;
                }
                Ok(json!({ "launched": cfg!(windows) }))
            }
            "launch_desktop" => {
                #[cfg(windows)]
                {
                    if crate::win::tray_running() {
                        return Ok(json!({ "launched": false }));
                    }
                    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                    std::process::Command::new(exe)
                        .spawn()
                        .map_err(|e| e.to_string())?;
                }
                Ok(json!({ "launched": cfg!(windows) }))
            }
            _ => Err(format!("未知指令: {}", req.cmd)),
        }
    }
}

fn premul_bgra_to_straight_rgba(src: &[u32], dst: &mut [u8]) {
    for (px, out) in src.iter().zip(dst.as_chunks_mut::<4>().0) {
        let a = (px >> 24) & 255;
        if a == 0 {
            *out = [0, 0, 0, 0];
        } else if a == 255 {
            *out = [
                ((px >> 16) & 255) as u8,
                ((px >> 8) & 255) as u8,
                (px & 255) as u8,
                255,
            ];
        } else {
            let r = (((px >> 16) & 255) * 255 + a / 2) / a;
            let g = (((px >> 8) & 255) * 255 + a / 2) / a;
            let b = ((px & 255) * 255 + a / 2) / a;
            *out = [
                r.min(255) as u8,
                g.min(255) as u8,
                b.min(255) as u8,
                a as u8,
            ];
        }
    }
}

fn parse_hex_color(s: &str) -> Result<u32, String> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("颜色格式需为 #RRGGBB".into());
    }
    u32::from_str_radix(hex, 16).map_err(|e| e.to_string())
}

fn sanitize_filename(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .take(32)
        .collect();
    if s.is_empty() { "CustomCat".into() } else { s }
}

fn unique_cat_name(cats: &[Cat], desired: &str) -> String {
    let base: String = desired
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '&')
        .take(34)
        .collect();
    let base = if base.is_empty() { "自定义喵" } else { &base };
    if !cats.iter().any(|c| c.name == base) {
        return base.to_owned();
    }
    for n in 2..=99 {
        let candidate = format!("{base} {n}");
        if !cats.iter().any(|c| c.name == candidate) {
            return candidate;
        }
    }
    format!("{base} {}", std::process::id() % 1000)
}

fn unique_cat_file(folder: &Path, name: &str) -> PathBuf {
    let safe = sanitize_filename(name);
    let first = folder.join(format!("50-{safe}.json"));
    if !first.exists() {
        return first;
    }
    for n in 2..=999 {
        let candidate = folder.join(format!("50-{safe}-{n}.json"));
        if !candidate.exists() {
            return candidate;
        }
    }
    folder.join(format!("50-{safe}-{}.json", std::process::id()))
}

fn write_cat_file(dest: &Path, cat: &Cat) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut json = serde_json::to_string_pretty(cat).map_err(|e| e.to_string())?;
    json.push('\n');
    if let Err(e) = std::fs::write(&tmp, json.as_bytes()).and_then(|_| std::fs::rename(&tmp, dest))
    {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("写入角色文件失败: {e}"));
    }
    Ok(())
}

fn open_folder_in_os(folder: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(folder)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::{Win32::UI::Shell::ShellExecuteW, w};
        let wide: Vec<u16> = folder
            .to_string_lossy()
            .encode_utf16()
            .chain([0])
            .collect();
        ShellExecuteW(
            std::ptr::null_mut(),
            w!("open"),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = folder;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_rpc_and_binary_endpoints_work_end_to_end() {
        let init: Value = serde_json::from_str(&handle_rpc(r#"{"cmd":"init"}"#)).unwrap();
        assert_eq!(init["ok"], true);
        assert!(init["data"]["skins"].as_array().unwrap().len() >= 3);
        assert_eq!(init["data"]["clips"].as_array().unwrap().len(), 24);

        let (ct, html) = handle_binary_get("/index.html").unwrap();
        assert!(ct.starts_with("text/html") && html.len() > 500);
        let (_, frame) = handle_binary_get("/api/workshop/frame").unwrap();
        assert_eq!(frame.len(), WORKSHOP_RES * WORKSHOP_RES * 4);
        let (_, thumb) = handle_binary_get("/api/skin/thumb?index=0").unwrap();
        assert_eq!(thumb.len(), THUMB_RES * THUMB_RES * 4);
        let (_, gal) = handle_binary_get("/api/gallery/frame?skin=0&clip=1&frame=0").unwrap();
        assert_eq!(gal.len(), 288 * 288 * 4);
    }

    #[test]
    fn portraits_and_toy_demos_are_available_without_a_home_stage() {
        for index in 0..3 {
            let path = format!("/api/skin/thumb?index={index}&portrait=1");
            let (_, pixels) = handle_binary_get(&path).unwrap();
            assert_eq!(pixels.len(), THUMB_RES * THUMB_RES * 4);
            assert!(pixels.chunks_exact(4).any(|p| p[3] == 0));
            assert!(pixels.chunks_exact(4).any(|p| p[3] > 0));
        }
        for skin in ["0", "1", "2", "workshop"] {
            for action in ["push", "bat", "chase", "pounce", "hug", "toss"] {
                let url = format!("/api/gallery/frame?skin={skin}&clip=toy-{action}");
                let (_, pixels) = handle_binary_get(&format!("{url}&frame=12")).unwrap();
                assert_eq!(pixels.len(), 288 * 288 * 4);
                assert!(pixels.chunks_exact(4).any(|p| p[3] > 0));
                let (_, later) = handle_binary_get(&format!("{url}&frame=43")).unwrap();
                assert!(pixels != later);
            }
        }
        assert!(handle_binary_get("/api/gallery/frame?skin=0&clip=toy-unknown&frame=0").is_none());
        assert!(handle_binary_get("/api/skin/thumb?index=99999&portrait=1").is_none());
    }

    #[test]
    fn loopback_server_enforces_token_and_serves_rpc_and_frames() {
        let split_http = |out: Vec<u8>| -> (String, Vec<u8>) {
            let sep = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            (
                String::from_utf8_lossy(&out[..sep]).into_owned(),
                out[sep..].to_vec(),
            )
        };
        let verify_with = |token: &str, send: &dyn Fn(&str) -> (String, Vec<u8>)| {
            // Static UI shell loads without token (token arrives via URL hash).
            let (h_ui, b_ui) = send("GET /index.html HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
            assert!(h_ui.starts_with("HTTP/1.1 200") && b_ui.len() > 500);

            // Unauthenticated RPC must return 403 Forbidden.
            let (h403, _) = send(
                "POST /api/rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 14\r\n\r\n{\"cmd\":\"init\"}",
            );
            assert!(h403.starts_with("HTTP/1.1 403"));

            // Authenticated RPC succeeds.
            let body = r#"{"cmd":"init"}"#;
            let req = format!(
                "POST /api/rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Miao-Token: {}\r\nContent-Length: {}\r\n\r\n{}",
                token,
                body.len(),
                body
            );
            let (h200, b200) = send(&req);
            assert!(h200.starts_with("HTTP/1.1 200"));
            let parsed: Value = serde_json::from_slice(&b200).unwrap();
            assert_eq!(parsed["ok"], true);

            // Authenticated binary frame succeeds.
            let (hf, bf) = send(&format!(
                "GET /api/workshop/frame?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                token
            ));
            assert!(hf.starts_with("HTTP/1.1 200"));
            assert_eq!(bf.len(), WORKSHOP_RES * WORKSHOP_RES * 4);
        };

        // 1. Always verify full HTTP framing, auth headers, and binary responses in-memory.
        let mem_token = "test-session-token-0123456789abcdef";
        verify_with(mem_token, &|raw: &str| {
            let mut reader = std::io::Cursor::new(raw.as_bytes());
            let mut out = Vec::new();
            let _ = handle_http_io(&mut reader, &mut out, mem_token);
            split_http(out)
        });

        // 2. Also verify live TCP loopback socket whenever the environment permits loopback networking.
        match try_ensure_loopback() {
            Ok(ep) => match TcpStream::connect(("127.0.0.1", ep.port)) {
                Ok(_) => verify_with(&ep.token, &|raw: &str| {
                    let mut s = TcpStream::connect(("127.0.0.1", ep.port)).unwrap();
                    s.write_all(raw.as_bytes()).unwrap();
                    let mut out = Vec::new();
                    s.read_to_end(&mut out).unwrap();
                    split_http(out)
                }),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
                Err(e) => panic!("unexpected loopback connect error: {e}"),
            },
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(e) => panic!("unexpected loopback bind error: {e}"),
        }
    }
}
