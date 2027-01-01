// SPDX-License-Identifier: AGPL-3.0-only
//! The desktop art stays click-through. In parked mode, alpha masks own
//! clicks on the cat and balls. Attached mode uses a native cursor.
//! --smoke never installs any cursor.
// The old cursor-bitmap placement fixtures remain available to the
// historical Win32 validation suite only. Live animation uses desktop::Pet.
mod attached;
mod badge;
#[cfg(test)]
mod caption;
pub(crate) mod chalk;
#[cfg(test)]
mod composite;
pub(crate) mod desktop;
pub(crate) mod fence;
mod focus;
mod glyph;
mod hit;
mod hotkeys;
mod output;
pub(crate) mod panel_host;
mod recovery;
mod replay;
#[cfg(test)]
mod rim;
mod screens;
#[cfg(test)]
mod sleep;
pub(crate) use glyph::{BusyClock, marker_side};
#[cfg(test)]
pub(crate) use rim::Pointer;
pub(crate) fn replay(dir: &std::path::Path) -> Result<(), String> {
    replay::write(dir)
}
pub fn run_panel() -> Result<(), String> {
    panel_host::run_standalone()
}

static CURSOR_STRANDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PANEL_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static UPDATE_NOTICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn cursor_stranded() -> bool {
    CURSOR_STRANDED.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(test)]
mod validation;
use crate::{Scene, desktop::Pet as Engine};
use std::{
    io,
    process::Command,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{
            HiDpi::*,
            Input::{KeyboardAndMouse::*, *},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    w,
};
const TRAY: u32 = WM_APP + 16;
pub(crate) const CMD: u32 = WM_APP + 17;
const CURSOR_REFRESH: u32 = WM_APP + 18;
const RECORD_SHORTCUT: u32 = WM_APP + 19;
const SHORTCUT_FAILURE: u32 = WM_APP + 20;
const TOY_ROUND: u32 = WM_APP + 21;
const PANEL_TRIAL: u32 = WM_APP + 22;
const FENCE_PICK: u32 = WM_APP + 23;
const CAT: usize = 100;
pub(crate) const CLASS: *const u16 = w!("MiaoStep_NativeCursor_2");
const PET_CLASS: *const u16 = w!("MiaoStep_TransparentPet");
const END: usize = 1;
const LOCK: usize = 2;
const SLEEP: usize = 4;
const REMOTE: usize = 8;
#[link(name = "wtsapi32")]
unsafe extern "system" {
    fn WTSRegisterSessionNotification(window: HWND, flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(window: HWND) -> i32;
}
fn error() -> String {
    io::Error::last_os_error().to_string()
}
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn reload() -> bool {
    unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, null_mut(), 0) != 0 }
}
// A guard only accepts a PID with matching parent-created handshaking events.
// It has no control over the parent and does not respawn it. A clean restore
// clears "active" before exit; after a crash the unsignaled cleanup is retried.
pub fn guard(pid: u32) {
    // Keep the pin until the last recovery attempt, including after the
    // parent window and all of its handles disappear.
    let Ok((ready, active, _pin)) = recovery::Session::current().and_then(|s| s.attach(pid)) else {
        return;
    };
    unsafe {
        let parent = OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if parent.is_null() {
            return;
        }
        let parent = Owned(parent);
        let mut path = [0u16; 32768];
        let mut n = path.len() as u32;
        if QueryFullProcessImageNameW(parent.0, 0, path.as_mut_ptr(), &mut n) == 0 {
            return;
        }
        let mut self_path = [0u16; 32768];
        let mut sn = self_path.len() as u32;
        let same = if QueryFullProcessImageNameW(
            GetCurrentProcess(),
            0,
            self_path.as_mut_ptr(),
            &mut sn,
        ) != 0
        {
            String::from_utf16_lossy(&path[..n as usize])
                .eq_ignore_ascii_case(&String::from_utf16_lossy(&self_path[..sn as usize]))
        } else if let Ok(exe) = std::env::current_exe() {
            String::from_utf16_lossy(&path[..n as usize])
                .eq_ignore_ascii_case(&exe.to_string_lossy())
        } else {
            false
        };
        if !same {
            return;
        }
        if SetEvent(ready.0) == 0 {
            return;
        }
        if WaitForSingleObject(parent.0, INFINITE) == WAIT_OBJECT_0
            && WaitForSingleObject(active.0, 0) == WAIT_OBJECT_0
        {
            recovery::retry(reload, std::thread::sleep);
        }
    }
}
struct Arrow {
    active: Owned,
    child: std::process::Child,
    changed: bool,
}
impl Arrow {
    fn begin(session: &recovery::Session, desktop: bool) -> Result<Self, String> {
        let pid = std::process::id();
        let (ready, active) = session.prepare(pid, desktop)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child = Command::new(exe)
            .arg("--guard")
            .arg(pid.to_string())
            .spawn()
            .map_err(|e| e.to_string())?;
        if unsafe { WaitForSingleObject(ready.0, 5000) } != WAIT_OBJECT_0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err("未能启动光标恢复助手，已取消替换。".into());
        }
        Ok(Self {
            active,
            child,
            changed: false,
        })
    }
    fn restore(&mut self) -> Result<(), String> {
        if self.changed {
            if !reload() {
                return Err(format!("未能重新加载系统光标。{}", error()));
            }
            if unsafe { ResetEvent(self.active.0) } == 0 {
                return Err(error());
            }
            self.changed = false;
        }
        Ok(())
    }
}

// The presenter hands off ownership of a private cursor. Tests can inspect
// and destroy it without ever constructing the desktop guard or installing it.
trait CursorSink {
    fn changed(&self) -> bool;
    fn set(&mut self, frame: HCURSOR, id: u32) -> Result<(), String>;
}
impl CursorSink for Arrow {
    fn changed(&self) -> bool {
        self.changed
    }
    fn set(&mut self, frame: HCURSOR, id: u32) -> Result<(), String> {
        unsafe {
            if !matches!(self.child.try_wait(), Ok(None)) {
                DestroyCursor(frame);
                return Err("恢复助手已退出，已停止替换光标。".into());
            }
            if !self.changed {
                if SetEvent(self.active.0) == 0 {
                    DestroyCursor(frame);
                    return Err(error());
                }
                self.changed = true;
            }
            // SetSystemCursor consumes this non-shared private cursor on success.
            if SetSystemCursor(frame, id) == 0 {
                let err_msg = error();
                DestroyCursor(frame);
                return Err(err_msg);
            }
        }
        Ok(())
    }
}
impl Drop for Arrow {
    fn drop(&mut self) {
        if self.restore().is_err() && self.changed {
            CURSOR_STRANDED.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

// CreateIconIndirect copies both unselected bitmaps for the static pointer.
struct Surface {
    color: HBITMAP,
    mask: HBITMAP,
    bits: *mut u32,
    n: usize,
}
impl Surface {
    fn new(n: usize) -> Result<Self, String> {
        unsafe {
            let mut info = BITMAPINFO::default();
            let h = &mut info.bmiHeader;
            h.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            h.biWidth = n as i32;
            h.biHeight = -(n as i32);
            h.biPlanes = 1;
            h.biBitCount = 32;
            let mut bits = null_mut();
            let color =
                CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if color.is_null() {
                return Err(error());
            }
            // AND mask of zero bits. Windows uses the alpha channel on a 32-bit cursor.
            let mask_data = vec![0u16; n.div_ceil(16) * n];
            let mask = CreateBitmap(n as i32, n as i32, 1, 1, mask_data.as_ptr().cast());
            if mask.is_null() {
                let e = error();
                DeleteObject(color);
                return Err(e);
            }
            Ok(Self {
                color,
                mask,
                bits: bits.cast(),
                n,
            })
        }
    }
    fn cursor(&self, pix: &[u32], (x, y): (u32, u32)) -> Result<HCURSOR, String> {
        let n = self.n;
        if pix.len() != n * n {
            return Err("光标画面尺寸有误".into());
        }
        if x >= n as u32 || y >= n as u32 {
            return Err("点击中心超出光标范围".into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(pix.as_ptr(), self.bits, pix.len());
            let info = ICONINFO {
                fIcon: 0,
                xHotspot: x,
                yHotspot: y,
                hbmColor: self.color,
                hbmMask: self.mask,
            };
            let c = CreateIconIndirect(&info);
            if c.is_null() {
                return Err(error());
            }
            Ok(c)
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.color);
            DeleteObject(self.mask);
        }
    }
}

pub(crate) fn tray_running() -> bool {
    unsafe { !FindWindowW(CLASS, null()).is_null() }
}

// The WebView can live in a separate --panel process. Only a short-lived
// hover signal crosses to the tray, never the playground's coordinates.
pub(crate) fn tray_trial(hover: bool) {
    unsafe {
        let tray = FindWindowW(CLASS, null());
        if !tray.is_null() {
            PostMessageW(tray, PANEL_TRIAL, usize::from(hover), 0);
        }
    }
}

// A separately launched --panel has a different address space. The
// tray keeps ownership of all hotkeys. Only scalar status codes cross.
pub(crate) fn tray_recording(active: bool) {
    unsafe {
        let h = FindWindowW(CLASS, null());
        if !h.is_null() {
            PostMessageW(h, RECORD_SHORTCUT, usize::from(active), 0);
        }
    }
}

// The separately launched settings window forwards a single game choice
// to the running desktop. No command is persisted in the settings file.
pub(crate) fn request_tray_game(request: crate::panel::ToyRequest) -> Result<(), String> {
    use crate::panel::ToyRequest;
    let game = match request {
        ToyRequest::Hunt => 1,
        ToyRequest::Tidy => 2,
        ToyRequest::Push => 3,
    };
    unsafe {
        let h = FindWindowW(CLASS, null());
        if h.is_null() || PostMessageW(h, TOY_ROUND, game, 0) == 0 {
            return Err("请先启动喵步桌宠。".into());
        }
    }
    Ok(())
}

pub(crate) fn tray_key_failures() -> Vec<u32> {
    let mut result = Vec::new();
    unsafe {
        let h = FindWindowW(CLASS, null());
        if h.is_null() {
            return result;
        }
        for i in 0..crate::controls::MAX_BINDINGS {
            let mut id = 0;
            if SendMessageTimeoutW(h, SHORTCUT_FAILURE, i, 0, SMTO_ABORTIFHUNG, 60, &mut id) == 0
                || id == 0
            {
                break;
            }
            result.push(id as u32);
        }
    }
    result
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let suspend = |flag: usize, on: bool| {
            let changed = GetWindowLongPtrW(h, GWLP_USERDATA) as usize;
            SetWindowLongPtrW(
                h,
                GWLP_USERDATA,
                if on { changed | flag } else { changed & !flag } as isize,
            );
            // Preserve the interruption even if resume has already cleared
            // the window flags by the time this command leaves the queue.
            PostMessageW(h, CMD, 7, isize::from(on));
        };
        match m {
            SHORTCUT_FAILURE => crate::controls::failures().get(w).copied().unwrap_or(0) as isize,
            WM_NCHITTEST => HTTRANSPARENT as isize,
            WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
            WM_CLOSE => {
                PostMessageW(h, CMD, 9, 0);
                0
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DPICHANGED => {
                PostMessageW(h, CURSOR_REFRESH, 0, 0);
                0
            }
            WM_DISPLAYCHANGE => {
                PostMessageW(h, CMD, 7, 0);
                0
            }
            WM_QUERYENDSESSION => {
                suspend(END, true);
                1
            }
            WM_ENDSESSION => {
                if w != 0 {
                    PostMessageW(h, CMD, 9, 0);
                } else {
                    suspend(END, false);
                }
                0
            }
            WM_WTSSESSION_CHANGE => {
                match w {
                    1 => suspend(REMOTE, false),
                    2..=4 => suspend(REMOTE, true),
                    7 => suspend(LOCK, true),
                    8 => suspend(LOCK, false),
                    _ => {}
                }
                0
            }
            WM_POWERBROADCAST => {
                match w as u32 {
                    PBT_APMSUSPEND => suspend(SLEEP, true),
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL => {
                        suspend(SLEEP, false)
                    }
                    _ => {}
                }
                1
            }
            TRAY => {
                match l as u32 {
                    NIN_BALLOONUSERCLICK => {
                        PostMessageW(h, CMD, UPDATES, 0);
                    }
                    WM_LBUTTONUP => {
                        PostMessageW(h, CMD, 1, 0);
                    }
                    WM_CONTEXTMENU | WM_RBUTTONUP => {
                        PostMessageW(h, CMD, 0, 0);
                    }
                    _ => {}
                }
                0
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}
const AUTO_SIZE: usize = 13;
const UPDATES: usize = 18;
const SIZE_CHOICES: [(usize, u32); 6] =
    [(14, 64), (15, 88), (2, 112), (3, 152), (4, 192), (16, 224)];

fn menu(h: HWND, scene: &Scene, auto: bool) -> usize {
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        let m = CreatePopupMenu();
        if m.is_null() {
            return 0;
        }
        let add = |id: usize, label: &str, check: bool| {
            let text = label
                .replace('&', "&&")
                .encode_utf16()
                .chain([0])
                .collect::<Vec<_>>();
            let flag = if id == 0 {
                MF_SEPARATOR
            } else if check {
                MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(m, flag, id, text.as_ptr());
        };
        let cfg = &scene.motion.settings;
        add(
            1,
            if cfg.follow_enabled {
                "暂停跟随"
            } else {
                "恢复跟随"
            },
            false,
        );
        add(
            17,
            if cfg.pet_visible {
                "隐藏小猫"
            } else {
                "显示小猫"
            },
            false,
        );
        add(10, "打开控制面板…", false);
        add(UPDATES, "检查更新…", false);
        add(0, "", false);
        let names = scene.names();
        for (i, name) in names.iter().enumerate() {
            add(CAT + i, name, i == scene.current());
        }
        add(5, "重新载入角色", false);
        add(0, "", false);
        add(AUTO_SIZE, "随屏幕自动缩放", cfg.auto_size);
        for (id, points) in SIZE_CHOICES {
            add(
                id,
                &format!("角色大小 · {points} 点"),
                !cfg.auto_size && cfg.base_points() == points,
            );
        }
        for (key, label, mode) in [
            (6, "空心定位环", "ring"),
            (11, "系统指针", "native"),
            (12, "金色点击点", "dot"),
            (19, "毛线球", "yarn"),
        ] {
            add(key, label, scene.motion.settings.cursor == mode);
        }
        add(8, "全屏游戏时暂停", auto);
        add(0, "", false);
        add(9, "退出    Ctrl+Alt+Shift+Q", false);
        SetForegroundWindow(h);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, h, null());
        PostMessageW(h, WM_NULL, 0, 0);
        DestroyMenu(m);
        id as usize
    }
}
// Compact rectangle in image-space pixels, right and bottom exclusive.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}
impl Bounds {
    pub(crate) fn measure(frame: &[u32], n: usize) -> Self {
        let mut out = Self {
            left: n as i32,
            top: (frame.len() / n) as i32,
            right: 0,
            bottom: 0,
        };
        for (y, row) in frame.chunks_exact(n).enumerate() {
            let Some(x) = row.iter().position(|v| *v >> 24 != 0) else {
                continue;
            };
            let end = row.iter().rposition(|v| *v >> 24 != 0).unwrap_or(x);
            out.left = out.left.min(x as i32);
            out.right = out.right.max(end as i32 + 1);
            out.top = out.top.min(y as i32);
            out.bottom = y as i32 + 1;
        }
        if out.right == 0 {
            return Self {
                left: 0,
                top: 0,
                right: n as i32,
                bottom: (frame.len() / n) as i32,
            };
        }
        out
    }
}
/// Monitor mode and DPI queries may involve the display driver. Cache them
/// across frames, including when the pointer hugs a seam between displays.
#[derive(Clone, Copy)]
pub(crate) struct Display {
    monitor: HMONITOR,
    expires: Instant,
    rect: RECT,
    dpi: usize,
    pub(crate) interval: Duration,
}
#[derive(Default)]
pub(crate) struct Displays(Vec<Display>);
impl Displays {
    pub(crate) fn get(&mut self, monitor: HMONITOR, now: Instant) -> Result<&Display, String> {
        self.0.retain(|d| d.expires > now);
        if let Some(i) = self.0.iter().position(|d| d.monitor == monitor) {
            return Ok(&self.0[i]);
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let mut dpi = 96;
        let mut y = 96;
        unsafe {
            if monitor.is_null() || GetMonitorInfoW(monitor, (&raw mut info).cast()) == 0 {
                return Err(error());
            }
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y) < 0 {
                dpi = 96;
            }
            if EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) == 0 {
                mode.dmDisplayFrequency = 0;
            }
        }
        let i = self.0.len();
        self.0.push(Display {
            monitor,
            expires: now + Duration::from_secs(3),
            rect: info.monitorInfo.rcMonitor,
            dpi: dpi as usize,
            interval: frame_period(mode.dmDisplayFrequency),
        });
        Ok(&self.0[i])
    }
}
pub(crate) fn frame_period(hz: u32) -> Duration {
    // 0 and 1 stand for an unspecified default. Keep the render cost bounded
    // on very fast panels and during remote/virtual display transitions.
    Duration::from_secs_f64(1. / f64::from(if hz < 2 { 60 } else { hz.clamp(30, 144) }))
}
// A blocked window submission can put a long pause immediately before a
// normal paint. Don't spend the entire pause on a single roaming stride.
// Remember the actual interval too, so intentionally slow idle frames and
// machines running below the target rate keep their own clock.
#[derive(Default)]
struct AnimationClock {
    period: Duration,
    previous_free: Option<f32>,
}

impl AnimationClock {
    fn step(&mut self, elapsed: Duration, free: bool) -> f32 {
        let raw = elapsed.as_secs_f32().clamp(0.001, 0.08);
        let previous = std::mem::replace(&mut self.previous_free, free.then_some(raw));
        if free && let Some(last) = previous {
            raw.min(1.5 * last.max(self.period.as_secs_f32()))
        } else {
            raw
        }
    }
}

pub(crate) fn next_frame(due: Instant, finished: Instant, interval: Duration) -> Instant {
    // A late frame is already paid for. Render the next one immediately,
    // discarding any further backlog, instead of adding a full extra sleep.
    (due + interval).max(finished)
}
#[cfg(test)]
impl Scene {
    // Pointer traffic always gets the display-limited active period.
    // Pose changes, captions and sleep have independent idle budgets.
    pub(crate) fn frame_interval(&self, active: Duration, quiet: Duration) -> Duration {
        if quiet <= Duration::from_secs(3) {
            return active;
        }
        let mut fps = self.motion.rest_fps();
        if self.signature > 0.005 {
            fps = self.motion.settings.transition_fps;
        }
        active.max(Duration::from_secs_f64(1. / f64::from(fps)))
    }
}
// Wake a slow idle tick at the active cadence. A wheel packet or a
// button edge must not bypass the monitor or the configured FPS cap.
fn input_deadline(due: Instant, last: Instant, now: Instant, active: Duration) -> Instant {
    due.min((last + active).max(now))
}

// A cursor can disappear briefly during typing or a drag handoff. A probe
// consumes a frame slot, even when there is no bitmap to present.
fn cursor_retry(last: &mut Instant, now: Instant, suspended: bool) -> Instant {
    *last = now;
    now + Duration::from_millis(if suspended { 90 } else { 28 })
}
impl Display {
    fn render_dpi(&self) -> usize {
        self.dpi.clamp(96, 384)
    }
    pub(crate) fn short_edge(&self) -> f32 {
        let r = self.rect;
        (r.right - r.left).min(r.bottom - r.top) as f32 * 96. / self.dpi.max(96) as f32
    }
    fn screen(&self, points: usize) -> Screen {
        let rect = self.rect;
        let max_n = (rect.right - rect.left)
            .min(rect.bottom - rect.top)
            .saturating_sub(16)
            .clamp(16, crate::desktop::MAX_BITMAP as i32) as usize;
        let n = ((points * self.render_dpi() + 48) / 96).clamp(16, max_n);
        Screen { rect, n }
    }
}
pub(crate) struct Screen {
    pub(crate) rect: RECT,
    pub(crate) n: usize,
}
impl Screen {
    pub(crate) fn edges(&self, pt: POINT) -> (f32, f32) {
        self.edges_in(pt, 1.)
    }
    pub(crate) fn edges_in(&self, pt: POINT, range: f32) -> (f32, f32) {
        let near = |x: i32, lo: i32, hi: i32| {
            let ramp = |d: i32| {
                let k = (1. - d as f32 / (self.n as f32 * 0.52 * range)).clamp(0., 1.);
                k * k * (3. - 2. * k)
            };
            ramp(hi - 1 - x) - ramp(x - lo)
        };
        (
            near(pt.x, self.rect.left, self.rect.right),
            near(pt.y, self.rect.top, self.rect.bottom),
        )
    }
}
#[derive(Clone, Copy)]
struct Grip {
    x: f32,
    y: f32,
    weight: f32,
}

#[derive(Default)]
pub(crate) struct Placement {
    #[cfg(test)]
    caption: caption::Layer,
    #[cfg(test)]
    sleep: sleep::Layer,
    badge: badge::Badge,
    // Corrections relative to the real pointer, so the cat follows the pointer
    // without waiting for a position spring. Only edge and text offsets relax.
    dx: f32,
    dy: f32,
    initialized: bool,
    below: bool,
    was_text: bool,
    silhouette: Option<(usize, [f32; 4])>,
    actual: Option<POINT>,
    hovering: bool,
    // During direct manipulation the cap or ring is the only obstruction.
    // Drag images and gestures which leave the edit retain the larger lane.
    near_mark: Option<(f32, i32)>,
    custom_drag: bool,
    resting_caret: Option<i32>,
    pressed_caret: Option<i32>,
    previous_y: i32,
    previous: Option<(POINT, POINT)>,
    rim_clearance: Option<f32>,
    rim_right: bool,
    grip: Option<Grip>,
    #[cfg(test)]
    rim_entry: Option<rim::Entry>,
    #[cfg(test)]
    dangling: rim::Release,
    inset_release: f32,
    wall_landing: f32,
    crossing: f32,
    #[cfg(test)]
    edge_blend: f32,
    // Side and progress along the same route, from above (0) to below (1).
    // Reversals can retrace it without starting over on the opposite side.
    detour: Option<(bool, f32)>,
}
impl Placement {
    // Share the same exclusion area with the speech layer. During the
    // lateral part of a detour the body may be clear while a wide label
    // above or below it still crosses the cursor or the selection.
    fn protected_lane(&self, marker: POINT, n: usize) -> Bounds {
        let gap = (n as f32 * 0.12).max(18.).round() as i32;
        let pad = (n / 38).clamp(2, 7) as i32;
        if let Some(height) = self.resting_caret {
            let half = (height + 1) / 2;
            return Bounds {
                left: marker.x - half,
                right: marker.x + half,
                top: marker.y - height,
                bottom: marker.y + height,
            };
        }
        let badge = self.badge.space;
        Bounds {
            left: marker.x - gap.max(badge.left + pad),
            // The compact pet is capped at 224 px, while the I-beam
            // continues scaling with the display.
            top: marker.y
                - gap
                    .max(badge.top + pad)
                    .max(self.pressed_caret.unwrap_or(0)),
            right: marker.x + gap.max(badge.right + pad),
            bottom: marker.y + (gap * 2).max(badge.bottom + pad),
        }
    }

    /// Use the real hotspot for protecting the edit line, even when the
    /// tracking spring has the animal following several pixels behind it.
    pub(crate) fn protect(&mut self, marker: POINT) {
        self.actual = Some(marker);
    }

    pub(crate) fn at(
        &mut self,
        screen: &Screen,
        pt: POINT,
        hot: (u32, u32),
        bounds: Bounds,
        text: bool,
        dt: f32,
    ) -> POINT {
        let r = screen.rect;
        let x = pt.x - hot.0 as i32;
        let y = pt.y - hot.1 as i32;
        let marker = self.actual.take().unwrap_or(pt);
        // Window padding can leave the monitor. Every non-transparent pixel
        // must remain inside it, including the tip of a waving tail.
        let pad = (screen.n / 38).clamp(2, 7) as i32;
        // Expand immediately, relax slowly. A flicking tail must not pull
        // the whole body back towards the edge. Floating text is added later.
        let current = [-bounds.left, bounds.right, -bounds.top, bounds.bottom].map(|v| v as f32);
        let (size, extents) = self.silhouette.get_or_insert((screen.n, current));
        if *size != screen.n {
            *size = screen.n;
            *extents = current;
            self.initialized = false;
            self.below = false;
            self.was_text = false;
            self.detour = None;
            self.previous = None;
        }
        // As the turning tail leaves the wall, retire its old width
        // faster. The current silhouette remains a hard limit throughout.
        for (axis, (v, new)) in extents.iter_mut().zip(current).enumerate() {
            let release = if axis < 2 {
                self.wall_landing
            } else {
                self.crossing
            };
            let rate = 0.14 + 1.6 * release;
            *v = new.max(*v - dt * screen.n as f32 * rate);
        }
        let [l, rgt, t, b] = extents.map(|v| v.ceil() as i32);
        // Allow a settled reach to use the inset. Alpha bounds still
        // keep the entire silhouette on screen, including the tail.
        let inset = self
            .grip
            .map_or(pad, |g| ((1. - g.weight) * pad as f32).round() as i32);
        let side_inset = if text {
            pad
        } else {
            let release = crate::raster::smooth(self.inset_release.max(self.wall_landing));
            inset.min(pad - ((pad - 1) as f32 * release).round() as i32)
        };
        let left = r.left + side_inset + l;
        let right = (r.right - side_inset - rgt).max(left);
        let top = r.top + inset + t;
        let bottom = (r.bottom - side_inset - b).max(top);
        let ease = |x: i32, lo: i32, hi: i32| {
            // Smooth approach over a short range near each containment plane.
            let d = 0.11 * screen.n as f32;
            let round = |a: f32| {
                if a <= -d {
                    0.
                } else if a < d {
                    (a + d).powi(2) / (4. * d)
                } else {
                    a
                }
            };
            let l = lo as f32;
            let h = hi as f32;
            (l + round(x as f32 - l) - round(x as f32 - h)).clamp(l, h)
        };
        let mut tx = ease(x, left, right);
        tx += (x.clamp(left, right) as f32 - tx) * self.wall_landing;
        let mut ty = ease(y, top, bottom);
        let mut limit_x = (left, right);
        let mut limit_y = (top, bottom);
        let mut bypass = false;
        // Carry the displayed origin across a role change. The top-edge
        // reach and the text lift use different uncorrected origins.
        let carry = self.previous.and_then(|(last, at)| {
            let dx = marker.x - last.x;
            let dy = marker.y - last.y;
            (dx.abs().max(dy.abs()) < screen.n as i32 / 3).then_some((at.x + dx, at.y + dy))
        });
        if text {
            // Prefer the line above the I-beam, or the line below it at the
            // top of a display. Hysteresis keeps a waving ear from flipping
            // the animal repeatedly while the user is selecting text.
            // Keep the lower half of standard drag-and-drop cursors clear
            // as well. Copy/move badges are normally below the hotspot.
            let lane = self.protected_lane(marker, screen.n);
            let mut above = lane.top - bounds.bottom;
            if self.hovering {
                // While hovering the caret, reserve a full drag lane
                // progressively as the upper edge approaches. This lets
                // the same side detour run both before and after a press.
                let height = (marker.y - r.top) as f32 / screen.n as f32;
                let clear = crate::raster::smooth((height - 0.92) / 0.36);
                above += ((y - above).max(0) as f32 * clear).round() as i32;
            }
            if let Some((weight, ceiling)) = self.near_mark {
                above += ((ceiling - above) as f32 * weight).round() as i32;
            }
            let below = lane.bottom - bounds.top;
            // A contracting tail can leave more reserved width than the
            // current frame. A position even farther from the caret is
            // still valid when the cached edge clamps this route.
            let at_left = (lane.left - bounds.right).min(right);
            let at_right = (lane.right - bounds.left).max(left);
            let was_below = self.below;
            // Reserve the first quarter of the route for moving sideways.
            // A fast upward drag needs more runway than a stationary pointer.
            let approach = self.previous_y.saturating_sub(marker.y).max(0) as f32;
            let lead = (approach * 0.075 / dt.max(0.001)).ceil() as i32;
            let margin = lead.clamp(screen.n as i32 / 5, screen.n as i32 / 2);
            if above < top || (self.was_text && above < top + margin && below <= bottom) {
                self.below = true;
            } else if !self.was_text || above >= top + screen.n as i32 / 3 || below > bottom {
                self.below = false;
            }
            if self.was_text && self.below != was_below && self.detour.is_none() {
                let rightward = at_left < left || (at_right <= right && x - at_left > at_right - x);
                self.detour = Some((rightward, if was_below { 1. } else { 0. }));
            }
            // Keep enough intermediate positions for the two corners of
            // a detour even at 30 Hz or after a delayed frame.
            let step = (dt / 0.30).min(1. / 14.);
            // A newly appearing caret or the first frame of a drag can
            // already be too high to fit above. Enter the side route at
            // the current height instead of snapping below in one frame.
            if !self.was_text
                && self.below
                && self.resting_caret.is_none()
                && let Some((px, py)) = carry
            {
                let rightward =
                    at_left < left || (at_right <= right && px - at_left > at_right - px);
                let side = if rightward { at_right } else { at_left };
                if (side - px).abs() < below - py && (left..=right).contains(&side) {
                    let height =
                        ((py - above) as f32 / (below - above).max(1) as f32).clamp(0., 1.);
                    self.detour = Some((rightward, 0.25 + 0.5 * height - step));
                }
            }
            // If the original side runs out of room, finish the lateral leg
            // first. Stay beside the protected area while the monitor edge
            // clips the vertical leg, instead of teleporting to the far end.
            if let Some((rightward, t)) = self.detour {
                let mut t = if self.below { t + step } else { t - step };
                if above < top {
                    t = t.max(0.25);
                }
                if below > bottom {
                    t = t.min(0.75);
                }
                let lateral = if rightward { at_right } else { at_left };
                if t > 0. && t < 1. && (left..=right).contains(&lateral) {
                    let smooth = |u: f32| {
                        let v = u.clamp(0., 1.);
                        v * v * (3. - 2. * v)
                    };
                    let ratio = smooth((t - 0.25) * 2.);
                    let across = smooth(t.min(1. - t) * 4.);
                    tx += (lateral as f32 - tx) * across;
                    ty = above as f32 + (below - above) as f32 * ratio;
                    bypass = true;
                    self.detour = Some((rightward, t));
                } else {
                    self.detour = None;
                }
            }
            if !bypass {
                // The curled-up body often already lies beside the I-beam.
                // Keep that side if a small sideways nudge clears the cap.
                let rightward = marker.x < x + (bounds.left + bounds.right) / 2;
                let side = if rightward { at_right } else { at_left };
                let shift = if rightward {
                    side as f32 - tx
                } else {
                    tx - side as f32
                };
                if self.below
                    && self.resting_caret.is_some()
                    && (left..=right).contains(&side)
                    && shift <= screen.n as f32 * 0.077
                {
                    if rightward {
                        limit_x.0 = side;
                    } else {
                        limit_x.1 = side;
                    }
                } else if self.below && below <= bottom {
                    limit_y.0 = below.max(top);
                } else if above >= top {
                    limit_y.1 = above.min(bottom);
                } else {
                    // Tiny or unusually shaped display: keep clear horizontally.
                    if at_left >= left {
                        limit_x.1 = at_left.min(right);
                    } else {
                        limit_x.0 = at_right.min(right).max(left);
                    }
                }
                tx = tx.clamp(limit_x.0 as f32, limit_x.1 as f32);
                ty = ty.clamp(limit_y.0 as f32, limit_y.1 as f32);
            }
        } else {
            self.detour = None;
            if self.was_text
                && let Some((px, py)) = carry
            {
                self.dx = (px - x) as f32;
                self.dy = (py - y) as f32;
            }
            if let Some(clear) = self.rim_clearance {
                if (marker.y - r.top) as f32 <= screen.n as f32 * 0.13 {
                    // At the very top the head passes under the marker
                    // while the paw changes sides after a text selection.
                    // Once the paw is holding the line the head stays
                    // alongside it. Do not move the whole cat down, then
                    // bounce back as the ring crosses the top threshold.
                    let space = (marker.y - r.top - pad).max(0) as f32;
                    // A new target can already be across the head while the
                    // paw is still turning back from a text detour. Use the
                    // actual projected arm, not just the desired pose.
                    let lift = self.grip.zip(carry).map_or(0., |(g, (x, _))| {
                        let miss = (x as f32 + g.x - marker.x as f32).abs() / screen.n as f32;
                        let aligned = crate::raster::smooth((0.06 - miss) / 0.04);
                        g.weight * space * aligned
                    });
                    limit_y.0 =
                        (marker.y + inset - bounds.top - lift.round() as i32).clamp(top, bottom);
                    ty = ty.max(limit_y.0 as f32);
                }
                let flank = carry.map_or(x, |(px, _)| px);
                let a = marker.x - bounds.right - 2 * pad;
                let b = marker.x - bounds.left + 2 * pad;
                // Judge available space with the cached footprint. A
                // swinging tail must not change the chosen side by itself.
                let room = l + rgt + 3 * pad;
                // At first exposure the body is still facing forward.
                // Start on the side chosen by the reaching forepaw, not
                // the side with the shorter tail in this transient frame.
                let rightward = marker.x - r.left < room
                    || (r.right - marker.x >= room
                        && if carry.is_none() {
                            self.rim_right
                        } else {
                            flank - a >= b - flank
                        });
                let side = if rightward {
                    tx.max(b as f32)
                } else {
                    tx.min(a as f32)
                };
                tx += (side.clamp(left as f32, right as f32) - tx) * clear;
                self.dx += ((flank - x) as f32 - self.dx) * clear;
                if let Some(g) = self.grip.filter(|_| self.rim_right == rightward) {
                    let px = (marker.x as f32 - g.x).clamp(left as f32, right as f32);
                    let py = (marker.y as f32 - g.y).clamp(limit_y.0 as f32, bottom as f32);
                    tx += (px - tx) * g.weight;
                    ty += (py - ty) * g.weight;
                }
            }
        }
        let gain = if self.initialized && !bypass {
            // Moving out of a text/drag area should not throw the cat
            // back onto the pointer in a single frame.
            let relaxing = !text && self.dy.abs() > 1. && (ty - y as f32).abs() < self.dy.abs();
            let rate = if relaxing { 14. } else { 26. };
            let gain = 1. - (-dt * rate).exp();
            if self.was_text && self.rim_clearance.is_some() {
                gain.min(0.22)
            } else {
                gain
            }
        } else {
            1.
        };
        self.initialized = true;
        let clear = self.rim_clearance.unwrap_or(0.).max(self.wall_landing);
        let x_gain = gain + (1. - gain) * clear * (1. - (-dt * 21.).exp());
        let mut adjust = (tx - x as f32 - self.dx) * x_gain;
        if self.rim_clearance.is_some_and(|clear| clear > 0.) && carry.is_some() {
            let max_step = screen.n as f32 * (dt * 5.).min(0.18);
            adjust = adjust.clamp(-max_step, max_step);
        }
        self.dx += adjust;
        self.dy += (ty - y as f32 - self.dy) * gain;
        // The final containment projection has no easing. It works for
        // instantaneous cursor warps and negative-origin secondary monitors.
        let px = (x + self.dx.round() as i32).clamp(limit_x.0, limit_x.1);
        let py = (y + self.dy.round() as i32).clamp(limit_y.0, limit_y.1);
        self.dx = self
            .dx
            .clamp((limit_x.0 - x) as f32, (limit_x.1 - x) as f32);
        self.dy = self
            .dy
            .clamp((limit_y.0 - y) as f32, (limit_y.1 - y) as f32);
        self.previous_y = marker.y;
        self.was_text = text;
        self.previous = Some((marker, POINT { x: px, y: py }));
        POINT { x: px, y: py }
    }
}

// One persistent DIB and memory DC per size. UpdateLayeredWindow consumes
// premultiplied BGRA and atomically moves and redraws the whole sprite.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    saved: HGDIOBJ,
    pixels: *mut u32,
    n: usize,
}
impl Canvas {
    fn new(n: usize) -> Result<Self, String> {
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: n as i32,
                    biHeight: -(n as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(error());
            }
            let mut ptr = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
            if bitmap.is_null() {
                let e = error();
                DeleteDC(dc);
                return Err(e);
            }
            let saved = SelectObject(dc, bitmap);
            if saved.is_null() || saved as isize == -1 {
                let e = error();
                DeleteObject(bitmap);
                DeleteDC(dc);
                return Err(e);
            }
            Ok(Self {
                dc,
                bitmap,
                saved,
                pixels: ptr.cast(),
                n,
            })
        }
    }
    fn paint(&self, h: HWND, at: POINT, pixels: &[u32], side: usize) -> Result<(), String> {
        if side == 0 || side > self.n || pixels.len() != side * side {
            return Err("透明图层尺寸不一致".into());
        }
        let dims = SIZE {
            cx: side as i32,
            cy: side as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            if side == self.n {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.pixels, pixels.len());
            } else {
                // The DIB's stride stays fixed. Only the top-left side ×
                // side square is submitted, so stale padding is invisible
                // and the native hit window retains the exact logical size.
                for (y, row) in pixels.chunks_exact(side).enumerate() {
                    std::ptr::copy_nonoverlapping(row.as_ptr(), self.pixels.add(y * self.n), side);
                }
            }
            if UpdateLayeredWindow(
                h,
                null_mut(),
                &at,
                &dims,
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                return Err(error());
            }
        }
        Ok(())
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.saved);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

unsafe extern "system" fn pet_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => {
            if unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32 & WS_EX_TRANSPARENT == 0 {
                HTCLIENT as isize
            } else {
                HTTRANSPARENT as isize
            }
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            unsafe {
                SetCapture(h);
            }
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            if w & 0x13 == 0 && unsafe { GetCapture() } == h {
                unsafe {
                    ReleaseCapture();
                }
            }
            0
        }
        WM_ERASEBKGND => 1,
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}
// Each opening owns a small click-through window. Never allocate a
// desktop-wide bitmap spanning the gap between distant displays.
#[derive(Default)]
struct Overlays {
    targets: hit::Targets,
    main: Option<Pet>,
    entry: Option<Pet>,
    marker: Option<Pet>,
    toys: Vec<(Pet, u64, POINT)>,
}

impl Overlays {
    fn hide(&mut self) {
        self.targets.clear();
        for (toy, ..) in &mut self.toys {
            toy.hide();
        }
        self.hide_pet();
    }

    fn show_toys(&mut self, engine: &Engine, scale: f32) -> Result<(), String> {
        self.toys.truncate(engine.toys.balls.len());
        for (index, toy) in engine.toys.balls.iter().enumerate() {
            if self.toys.len() <= index {
                self.toys
                    .push((Pet::new(toy.art.side)?, 0, POINT::default()));
                if let Some(cat) = &mut self.main {
                    cat.last_foreground = null_mut();
                }
            }
            let (panel, revision, previous) = &mut self.toys[index];
            let at = toy.origin(crate::pose::Vec2::ZERO) * scale;
            let point = POINT {
                x: at.x.round() as i32,
                y: at.y.round() as i32,
            };
            if !panel.visible || *revision != toy.art.revision {
                // A stationary toy can miss a foreground change. Its next
                // repaint must stay under the cat's per-pixel depth pass.
                let below = self.main.as_ref().filter(|p| p.visible).map(|p| p.h);
                panel.draw_layer(point, toy.art.displayed(), toy.art.side, true, below)?;
                *revision = toy.art.revision;
            } else if point.x != previous.x || point.y != previous.y {
                // During a catch the texture follows the shared tilt. Its
                // revision need not change when the projected center moves.
                panel.move_to(point)?;
            }
            *previous = point;
        }
        Ok(())
    }

    fn hide_pet(&mut self) {
        if let Some(main) = &mut self.main {
            main.hide();
        }
        if let Some(marker) = &mut self.marker {
            marker.hide();
        }
        if let Some(entry) = &mut self.entry {
            entry.hide();
        }
    }

    fn draw(
        &mut self,
        at: POINT,
        pixels: &[u32],
        n: usize,
        trail: Option<(POINT, &[u32])>,
    ) -> Result<(), String> {
        if let Some((point, tail)) = trail {
            let entry = match &mut self.entry {
                Some(entry) => entry,
                slot => slot.insert(Pet::new(n)?),
            };
            entry.draw(point, tail, n, true)?;
        } else if let Some(entry) = &mut self.entry {
            entry.hide();
        }
        let main = match &mut self.main {
            Some(main) => main,
            slot => slot.insert(Pet::new(n)?),
        };
        main.draw(at, pixels, n, true)
    }

    fn yarn(&mut self, pt: POINT, ball: &crate::yarn::Pointer, scale: f32) -> Result<(), String> {
        if !ball.extra {
            if let Some(marker) = &mut self.marker {
                marker.hide();
            }
            return Ok(());
        }
        let marker = match &mut self.marker {
            Some(overlay) => overlay,
            slot => slot.insert(Pet::new(ball.side)?),
        };
        let half = ball.side as i32 / 2;
        let pos = POINT {
            x: pt.x + (ball.center.x * scale).round() as i32 - half,
            y: pt.y + (ball.center.y * scale).round() as i32 - half,
        };
        marker.draw(pos, ball.displayed(), ball.side, true)
    }
}

struct Pet {
    h: HWND,
    canvas: Canvas,
    visible: bool,
    last_foreground: HWND,
}
impl Pet {
    fn new(n: usize) -> Result<Self, String> {
        Self::window(n, false)
    }
    fn window(n: usize, interactive: bool) -> Result<Self, String> {
        let canvas = Canvas::new(n)?;
        unsafe {
            let inst = GetModuleHandleW(null());
            let class = WNDCLASSW {
                hInstance: inst,
                lpszClassName: PET_CLASS,
                lpfnWndProc: Some(pet_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(error());
            }
            let h = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | if interactive { 0 } else { WS_EX_TRANSPARENT },
                PET_CLASS,
                w!("MiaoStep Pet"),
                WS_POPUP,
                0,
                0,
                n as i32,
                n as i32,
                null_mut(),
                null_mut(),
                inst,
                null(),
            );
            if h.is_null() {
                return Err(error());
            }
            Ok(Self {
                h,
                canvas,
                visible: false,
                last_foreground: null_mut(),
            })
        }
    }
    fn hide(&mut self) {
        if self.visible {
            unsafe {
                ShowWindow(self.h, SW_HIDE);
            }
            self.visible = false;
        }
    }
    fn move_to(&self, pos: POINT) -> Result<(), String> {
        unsafe {
            if SetWindowPos(
                self.h,
                null_mut(),
                pos.x,
                pos.y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER | SWP_NOSIZE,
            ) == 0
            {
                return Err(error());
            }
        }
        Ok(())
    }
    fn draw(&mut self, pos: POINT, pixels: &[u32], n: usize, show: bool) -> Result<(), String> {
        self.draw_layer(pos, pixels, n, show, None)
    }
    fn draw_layer(
        &mut self,
        pos: POINT,
        pixels: &[u32],
        n: usize,
        show: bool,
        below: Option<HWND>,
    ) -> Result<(), String> {
        // Perspective changes a ball's projected diameter by a few
        // pixels per frame. Reuse the DC and bitmap through those changes,
        // but let a large size reduction release the old backing store.
        let capacity = self.canvas.n;
        if n > capacity || n * 2 < capacity {
            let gradual = n > capacity && n - capacity < capacity / 4;
            self.canvas = Canvas::new(if gradual { n + n / 8 } else { n })?;
        }
        self.canvas.paint(self.h, pos, pixels, n)?;
        if show {
            unsafe {
                let app = GetForegroundWindow();
                if !self.visible || app != self.last_foreground {
                    if SetWindowPos(
                        self.h,
                        below.unwrap_or(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE
                            | SWP_NOOWNERZORDER
                            | SWP_NOSIZE
                            | SWP_NOMOVE
                            | SWP_SHOWWINDOW,
                    ) == 0
                    {
                        return Err(error());
                    }
                    self.visible = true;
                    self.last_foreground = app;
                }
            }
        }
        Ok(())
    }
}
impl Drop for Pet {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.h);
        }
    }
}

const ROLES: [u32; 12] = [
    OCR_NORMAL,
    OCR_IBEAM,
    OCR_HAND,
    OCR_WAIT,
    OCR_APPSTARTING,
    OCR_CROSS,
    OCR_NO,
    OCR_SIZEALL,
    OCR_SIZEWE,
    OCR_SIZENS,
    OCR_SIZENWSE,
    OCR_SIZENESW,
];
/// Private handle for the preview window only. The caller owns this cursor.
pub(crate) fn preview_mark(id: u32, side: usize, mode: &str) -> Result<HCURSOR, String> {
    preview_mark_at(id, side, mode, 0)
}
pub(crate) fn preview_mark_at(
    id: u32,
    side: usize,
    mode: &str,
    phase: u8,
) -> Result<HCURSOR, String> {
    let pixels = glyph::pixels_at(side, id, mode, phase);
    let half = (side / 2) as u32;
    Surface::new(side)?.cursor(&pixels, (half, half))
}
fn role(cursor: HCURSOR) -> Option<u32> {
    ROLES
        .into_iter()
        .find(|&id| unsafe { LoadCursorW(null_mut(), id as usize as _) == cursor })
}

fn cursor_sample() -> Option<CURSORINFO> {
    let mut sample = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    (unsafe { GetCursorInfo(&mut sample) } != 0).then_some(sample)
}
fn visible_cursor(info: &CURSORINFO) -> bool {
    info.flags & CURSOR_SHOWING != 0
        && info.flags & CURSOR_SUPPRESSED == 0
        && !info.hCursor.is_null()
}

// ShowCursor(false) and SetCursor(NULL) are common while typing or
// replacing drag feedback. Neither invalidates the desktop coordinates.
// A parked pet has its own timeline and never needs a cursor bitmap.
#[derive(PartialEq, Debug)]
enum Presentation {
    Paint,
    Retain,
    Hide,
}

#[derive(Default)]
struct CursorGap(Option<Instant>);

impl CursorGap {
    fn presentation(
        &mut self,
        sample: Option<&CURSORINFO>,
        following: bool,
        suspended: bool,
        have_frame: bool,
        now: Instant,
    ) -> Presentation {
        if suspended || sample.is_some_and(|s| s.flags & CURSOR_SUPPRESSED != 0) {
            self.0 = None;
            return Presentation::Hide;
        }
        if sample.is_some_and(|s| !following || visible_cursor(s)) {
            self.0 = None;
            return Presentation::Paint;
        }
        // Keep the last complete composition briefly, including its toy
        // layers. Never extrapolate the pointer or re-arm a hidden window.
        if have_frame
            && now.saturating_duration_since(*self.0.get_or_insert(now)) < Duration::from_millis(64)
        {
            Presentation::Retain
        } else {
            Presentation::Hide
        }
    }
}
#[cfg(test)]
impl Scene {
    /// Capture the pointer form alongside the button sample, before simulation.
    /// A private application cursor must not inherit the last stock role.
    pub(crate) fn pointer_role(&mut self, role: Option<u32>) {
        use crate::motion::Form;
        self.motion.pointer_form(match role {
            Some(OCR_SIZEALL) => Form::Move,
            Some(OCR_SIZENS) => Form::Vertical,
            Some(OCR_SIZEWE) => Form::Horizontal,
            Some(OCR_SIZENWSE) => Form::DownRight,
            Some(OCR_SIZENESW) => Form::DownLeft,
            Some(OCR_NO) => Form::Forbidden,
            Some(OCR_HAND) => Form::Link,
            _ => Form::Plain,
        });
    }
}
// Keep the cat out of the cursor cache. The three common static glyphs
// are installed together so the first hover can't flash a native hand.
#[derive(Default)]
struct CursorFrames {
    attached: attached::Attached,
    bitmap: Option<Surface>,
    clock: BusyClock,
    installed: [Option<(usize, u8)>; ROLES.len()],
    marker_light: crate::desktop::light::Light,
    last_light: Option<Instant>,
}
impl CursorFrames {
    fn refresh(&mut self) {
        self.attached.invalidate();
        self.installed.fill(None);
    }
    fn make(&mut self, pixels: &[u32], n: usize, hot: (u32, u32)) -> Result<HCURSOR, String> {
        if self.bitmap.as_ref().is_none_or(|b| b.n != n) {
            self.bitmap = Some(Surface::new(n)?);
        }
        self.bitmap.as_ref().unwrap().cursor(pixels, hot)
    }
    fn light_marker(&mut self, light: crate::desktop::light::Light, now: Instant) {
        // A system cursor replacement is more expensive than an overlay
        // redraw. Refresh custom marks at the display sampler's cadence.
        if light != self.marker_light
            && (!light.active()
                || self
                    .last_light
                    .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(200)))
        {
            self.marker_light = light;
            self.last_light = Some(now);
            self.installed.fill(None);
        }
    }
    fn present_at(
        &mut self,
        arrow: &mut impl CursorSink,
        role: Option<u32>,
        side: usize,
        mode: &str,
        now: Instant,
    ) -> Result<(), String> {
        let Some(index) = ROLES.iter().position(|&id| Some(id) == role) else {
            // Custom application and OLE cursors keep their original hotspot.
            self.clock = BusyClock::default();
            return Ok(());
        };
        let id = ROLES[index];
        if mode == "native" || (matches!(mode, "dot" | "yarn") && id != OCR_NORMAL) {
            return Ok(());
        }
        // In desktop mode the rolling ball is part of the overlay.
        // Keep a small visible hotspot while the pet catches up.
        let mode = if mode == "yarn" { "dot" } else { mode };
        // The tray can restore the whole scheme when reloading a skin.
        // Mode changes recreate CursorFrames in the desktop loop.
        if !arrow.changed() {
            self.refresh();
        }
        let phase = self.clock.sample(id, now);
        if self.installed[index] == Some((side, phase)) {
            return Ok(());
        }
        let common = [OCR_NORMAL, OCR_IBEAM, OCR_HAND];
        let prepare_hover = mode == "ring" && common.contains(&id);
        for (slot, target) in ROLES.into_iter().enumerate() {
            if target != id && !(prepare_hover && common.contains(&target)) {
                continue;
            }
            let mut pixels = glyph::pixels_at(side, target, mode, phase);
            self.marker_light.paint(&mut pixels, side, |x, y| {
                crate::desktop::light::radial(x, y, side, side as f32 * 0.24)
            });
            let half = (side / 2) as u32;
            let mark = self.make(&pixels, side, (half, half))?;
            arrow.set(mark, target)?;
            self.installed[slot] = Some((side, phase));
        }
        Ok(())
    }
}
fn other_cursor_active() -> bool {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let snapshot = Owned(snap);
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot.0, &mut e);
        while ok != 0 {
            let end = e
                .szExeFile
                .iter()
                .position(|v| *v == 0)
                .unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..end]).eq_ignore_ascii_case("my-cat.exe") {
                return true;
            }
            ok = Process32NextW(snapshot.0, &mut e);
        }
        false
    }
}
// A one-shot high-resolution deadline replaces WM_TIMER's coarse ticks.
// Posted messages still wake this thread immediately. No global timer
// resolution changes and no busy waits, with a timeout fallback on old builds.
pub(crate) struct Pacer {
    timer: Option<Owned>,
    armed: std::cell::Cell<Option<Instant>>,
}
impl Pacer {
    pub(crate) fn new() -> Self {
        let h = unsafe {
            CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        Self {
            timer: (!h.is_null()).then(|| Owned(h)),
            armed: Default::default(),
        }
    }
    pub(crate) fn wait(&self, until: Instant) -> Result<(), String> {
        let Some(left) = until.checked_duration_since(Instant::now()) else {
            return Ok(());
        };
        let millis = left.as_millis().min(1000) as u32 + 1;
        let ticks = -(left.as_nanos().div_ceil(100) as i64).max(1);
        unsafe {
            // Raw input can wake us many times within a single frame.
            // A message does not consume the auto-reset timer signal.
            let success = if let Some(t) = &self.timer
                && (self.armed.get() == Some(until)
                    || SetWaitableTimer(t.0, &ticks, 0, None, null(), 0) != 0)
            {
                let result = MsgWaitForMultipleObjectsEx(
                    1,
                    &t.0,
                    millis + 4,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                self.armed
                    .set((result == WAIT_OBJECT_0 + 1).then_some(until));
                result
            } else {
                self.armed.set(None);
                MsgWaitForMultipleObjectsEx(0, null(), millis, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
            };
            if success == WAIT_FAILED {
                return Err(error());
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod raw_tests;

// A complete press can be followed by another before the next paint.
// Keep its actual endpoints with its input type, even across edit fields.
#[derive(Default)]
struct ShortPress {
    buttons: u8,
    repressed: u8,
    text: Option<bool>,
    start: Option<POINT>,
    end: Option<POINT>,
    peak_sq: f32,
}

#[derive(Default)]
pub(crate) struct Raw {
    buttons: u8,
    released: u8,
    repressed: u8,
    wheel: i32,
    press_after_wheel: bool,
    pressed_text: Option<bool>,
    press_at: Option<POINT>,
    release_at: Option<POINT>,
    last_primary: Option<POINT>,
    replaced_peak: f32,
    peak_sq: f32,
    physical: u8,
    delivered: u8,
    earlier: std::collections::VecDeque<ShortPress>,
    sampled: Option<ShortPress>,
    deferred: bool,
}
impl Raw {
    // A window can briefly hide its pointer while handing off a selection
    // or switching drag feedback. Only an uninterrupted physical hold may
    // survive. Never replay clicks or wheel input from a hidden window.
    fn cursor_gap(&mut self, motion: &mut crate::motion::Motion, primary_held: bool) {
        if primary_held
            && self.delivered == 1
            && self.buttons | self.released == 0
            && self.earlier.is_empty()
        {
            self.wheel = 0;
            return;
        }
        // A drag source can change its feedback before the very first
        // paint. Preserve only a single uninterrupted primary origin, not
        // a queued button. The next visible sample must confirm the hold.
        let unpainted = primary_held
            && self.delivered == 0
            && self.physical == 1
            && self.buttons & !1 == 0
            && self.released | self.repressed == 0
            && self.earlier.is_empty()
            && self.press_at.is_some();
        *self = if unpainted {
            Self {
                physical: 1,
                press_at: self.press_at,
                last_primary: self.last_primary,
                pressed_text: self.pressed_text,
                peak_sq: self.peak_sq,
                ..Self::default()
            }
        } else {
            Self::default()
        };
        motion.cancel_input();
    }

    pub(crate) fn primary_point(&mut self, down: bool, pt: POINT) {
        if down {
            // A previously delivered press may have crossed the threshold
            // since the last paint and then ended just before this press.
            // Keep its travel separate even when no up-only frame exists.
            if self.delivered == 1
                && self.repressed & 1 != 0
                && let (Some(start), Some(end)) = (self.press_at, self.release_at)
            {
                let x = end.x.saturating_sub(start.x) as f32;
                let y = end.y.saturating_sub(start.y) as f32;
                self.replaced_peak = (x * x + y * y).max(self.peak_sq).sqrt();
            }
            self.press_at = Some(pt);
            self.last_primary = Some(pt);
            self.peak_sq = 0.;
            self.release_at = None;
            self.pressed_text = None;
        } else {
            self.release_at = Some(pt);
        }
    }

    /// Track only the farthest excursion since the previous sample.
    /// A drag can leave and return to its exact origin in one frame.
    /// A synthetic WM_MOUSEMOVE at an unchanged point is not activity.
    pub(crate) fn primary_move(&mut self, pt: POINT) {
        let Some(start) = self.press_at else { return };
        if self.physical != 1
            || self.release_at.is_some()
            || self
                .last_primary
                .is_some_and(|last| last.x == pt.x && last.y == pt.y)
        {
            return;
        }
        self.last_primary = Some(pt);
        let x = pt.x.saturating_sub(start.x) as f32;
        let y = pt.y.saturating_sub(start.y) as f32;
        self.peak_sq = self.peak_sq.max(x * x + y * y);
    }

    /// Both a down and an up can arrive in the middle of one display
    /// frame. Never include the trip to a click or the movement after it
    /// in the distance used for a text selection or file drag.
    pub(crate) fn apply_points(
        &mut self,
        motion: &mut crate::motion::Motion,
        buttons: u8,
        pt: POINT,
    ) {
        let offset = |to: POINT, from: POINT| {
            crate::pose::vec2(
                to.x.saturating_sub(from.x) as f32,
                to.y.saturating_sub(from.y) as f32,
            )
        };
        let replaced = std::mem::take(&mut self.replaced_peak);
        // A queued tap must not borrow points from a later gesture. In
        // particular the current pointer may already be far past button-up.
        if let Some(press) = self.sampled.take() {
            let span = press
                .start
                .map(|start| offset(press.end.unwrap_or(pt), start));
            motion.primary_offsets(span, None);
            motion.primary_peaks(press.peak_sq.sqrt(), replaced);
            return;
        }
        // If raw input is unavailable, the first sampled held position is
        // the earliest safe origin. Never count travel before that sample.
        if self.press_at.is_none() && buttons & self.physical & 1 != 0 {
            self.primary_point(true, pt);
        }
        // Keep the origin until the simulated release. The release packet
        // can be the first position outside the drag threshold.
        let span = self
            .press_at
            .map(|start| offset(self.release_at.unwrap_or(pt), start));
        // Keep the up position for the following tick if a very brief
        // click was stretched to one frame by take().
        let up = if buttons & 1 == 0 {
            self.press_at = None;
            self.release_at.take().map(|end| offset(pt, end))
        } else {
            None
        };
        self.last_primary = self.press_at.map(|_| self.release_at.unwrap_or(pt));
        motion.primary_offsets(span, up);
        motion.primary_peaks(std::mem::take(&mut self.peak_sq).sqrt(), replaced);
    }

    // Both the playground and WM_INPUT preserve the ordering of edges. An
    // unchanged held state alone can never manufacture a second press.
    pub(crate) fn edge(&mut self, down: u8, up: u8) {
        if down != 0 && self.buttons & self.released != 0 {
            // Only separate presses that really ended. Overlapping buttons
            // remain a chord. Motion can display three pending strikes, so
            // retain two completed presses plus the current one at most.
            if self.earlier.len() == 2 {
                self.earlier.pop_front();
            }
            self.earlier.push_back(ShortPress {
                buttons: self.buttons | self.physical,
                repressed: std::mem::take(&mut self.repressed),
                text: self.pressed_text.take(),
                start: self.press_at,
                end: self.release_at,
                peak_sq: std::mem::take(&mut self.peak_sq),
            });
            if self.released & 1 != 0 {
                self.press_at = None;
                self.release_at = None;
            }
            self.buttons = 0;
        }
        // Only the next delivered edge can share this wheel packet.
        // A second press behind a queued tap belongs to a later paint.
        if down != 0 && self.wheel != 0 && self.earlier.is_empty() {
            self.press_after_wheel = true;
        }
        self.physical = (self.physical | down) & !up;
        self.repressed |= self.released & down;
        self.released = (self.released & !down) | up;
        self.buttons |= down;
    }
    pub(crate) fn scroll(&mut self, delta: i32) {
        // Keep high-resolution ticks in the latest uninterrupted direction.
        // A reversal takes effect this frame, even after an equal impulse.
        if delta != 0 {
            self.press_after_wheel = false;
            self.wheel = if self.wheel.signum() == delta.signum() {
                self.wheel.saturating_add(delta)
            } else {
                delta
            };
        }
    }
    pub(crate) fn press_text(&mut self, text: bool) {
        self.pressed_text.get_or_insert(text);
    }

    pub(crate) fn sample_at(
        &mut self,
        motion: &mut crate::motion::Motion,
        pt: POINT,
        held: u8,
        text: bool,
    ) -> (u8, u8, i32, bool) {
        // A live drag cancels pending strikes (cat-cursor, Cat::react).
        // Do this before replaying old taps so a drag badge or selection
        // gets its lane on the first paint. Ordinary clicks stay ordered.
        if held == 1
            && self.buttons == 1
            && !self.earlier.is_empty()
            && self.release_at.is_none()
            && let Some(start) = self.press_at
            && motion.starts_drag(
                self.pressed_text.unwrap_or(text),
                crate::pose::vec2(
                    pt.x.saturating_sub(start.x) as f32,
                    pt.y.saturating_sub(start.y) as f32,
                ),
                self.peak_sq.sqrt(),
            )
        {
            self.earlier.clear();
            self.repressed |= self.delivered & 1;
        }
        // Delay a completed tap by one frame only for a wheel input that
        // actually cancels strikes. A disabled direction still reaches the
        // pause and clearance logic without displacing the button edges.
        let sample = if self.wheel != 0
            && held == 0
            && self.buttons != 0
            && !self.deferred
            && motion.settings.accepts_scroll(self.wheel)
        {
            self.physical = 0;
            self.deferred = true;
            self.sampled = Some(ShortPress::default());
            self.delivered = 0;
            (0, 0, std::mem::take(&mut self.wheel), text)
        } else {
            self.sample(held, text)
        };
        motion.press_after_wheel =
            std::mem::take(&mut self.press_after_wheel) && sample.2 != 0 && sample.0 != 0;
        self.apply_points(motion, sample.0, pt);
        sample
    }
    pub(crate) fn sample(&mut self, held: u8, text: bool) -> (u8, u8, i32, bool) {
        let (buttons, repressed, wheel) = self.take(held);
        let kind = match &self.sampled {
            Some(press) => press.text,
            // No surviving primary button means its saved origin cannot
            // override the current pointer, even if the up packet was lost.
            None => self
                .pressed_text
                .take()
                .filter(|_| buttons & 1 != 0 || self.press_at.is_none()),
        };
        (buttons, repressed, wheel, kind.unwrap_or(text))
    }
    fn take(&mut self, held: u8) -> (u8, u8, i32) {
        self.physical = held;
        let wheel = std::mem::take(&mut self.wheel);
        let previous = self.delivered;
        self.deferred = false;
        self.sampled = self.earlier.pop_front();
        if let Some(press) = &self.sampled {
            self.delivered = press.buttons;
            return (press.buttons, press.repressed & previous, wheel);
        }
        let buttons = self.buttons | held;
        // A complete short click can be latched for this frame even though
        // its release was already received. Carry that release until either a
        // fresh down arrives or the simulation sees a frame with that bit up.
        self.released &= buttons;
        self.buttons = 0;
        self.delivered = buttons;
        (
            buttons,
            std::mem::take(&mut self.repressed) & previous,
            wheel,
        )
    }
    fn mouse(&mut self, flags: u16, data: u16, swapped: bool) {
        let primary = if swapped { 4 } else { 1 };
        let secondary = if swapped { 1 } else { 4 };
        let mask = |f: u16| {
            u8::from(f & primary != 0)
                | (u8::from(f & secondary != 0) << 1)
                | (u8::from(f & 16 != 0) << 2)
        };
        // Left/right/middle up flags sit one bit above their down flags.
        self.edge(mask(flags), mask(flags >> 1));
        if flags & 0x400 != 0 {
            self.scroll(data as i16 as i32);
        } else if flags & 0x800 != 0 {
            // Horizontal positive = right, while vertical positive = up.
            // Negate after extending to preserve -32768 and partial ticks.
            self.scroll(-(data as i16 as i32));
        }
    }
    fn read(&mut self, msg: &MSG, swapped: bool, previous: Option<(POINT, bool)>) -> bool {
        unsafe {
            let mut data = RAWINPUT::default();
            let mut len = size_of::<RAWINPUT>() as u32;
            if GetRawInputData(
                msg.lParam as _,
                RID_INPUT,
                (&mut data as *mut RAWINPUT).cast(),
                &mut len,
                size_of::<RAWINPUTHEADER>() as u32,
            ) != u32::MAX
                && data.header.dwType == RIM_TYPEMOUSE
            {
                let e = data.data.mouse.Anonymous.Anonymous;
                self.mouse(e.usButtonFlags, e.usButtonData, swapped);
                let primary = if swapped { 4 } else { 1 };
                if e.usButtonFlags & primary != 0 {
                    self.primary_point(true, msg.pt);
                }
                if e.usButtonFlags & (primary << 1) != 0 {
                    self.primary_point(false, msg.pt);
                }
                self.primary_move(msg.pt);
                if e.usButtonFlags & 0x15 != 0 {
                    // Read the shape on delivery of the press, not after the
                    // rest of a burst of WM_INPUT messages has been drained.
                    let mut info = CURSORINFO {
                        cbSize: size_of::<CURSORINFO>() as u32,
                        ..Default::default()
                    };
                    let current =
                        (GetCursorInfo(&mut info) != 0 && !info.hCursor.is_null()).then(|| {
                            (
                                info.ptScreenPos,
                                info.hCursor == LoadCursorW(null_mut(), IDC_IBEAM),
                            )
                        });
                    if let Some(text) = text_on_press(msg.pt, previous, current) {
                        self.press_text(text);
                    }
                }
                return e.usButtonFlags != 0;
            }
        }
        false
    }
}
fn text_on_press(
    at: POINT,
    previous: Option<(POINT, bool)>,
    current: Option<(POINT, bool)>,
) -> Option<bool> {
    let at_press = |(p, _): &(POINT, bool)| p.x == at.x && p.y == at.y;
    // The cursor may already have left the field. An exact match from
    // the previous sample beats a shape sampled at another location.
    current
        .filter(at_press)
        .or_else(|| previous.filter(at_press))
        .or(current)
        .map(|(_, text)| text)
}
fn key_down(v: u16) -> bool {
    unsafe { GetAsyncKeyState(v as i32) < 0 }
}
fn volume_key(previous: &mut i32) -> i32 {
    let now = if key_down(VK_VOLUME_MUTE) {
        2
    } else if key_down(VK_VOLUME_UP) {
        1
    } else if key_down(VK_VOLUME_DOWN) {
        -1
    } else {
        0
    };
    let new = now != *previous;
    *previous = now;
    if new { now } else { 0 }
}

fn smoke_test() -> Result<(), String> {
    // Validate the recovery helper handshake without arming restoration.
    let _guard = Arrow::begin(&recovery::Session::current()?, false)?;
    let mut engine = Engine::from_scene(Scene::new());
    let mut pet = Pet::new(112)?;
    let mut place = Placement::default();
    let timer = Pacer::new();
    timer.wait(Instant::now() + Duration::from_millis(1))?;
    for n in [112usize, 152, 192, 288] {
        let mon = Screen {
            rect: RECT {
                left: -1920,
                top: -1080,
                right: 0,
                bottom: 0,
            },
            n,
        };
        for step in 0..4 {
            engine
                .scene
                .select(step % engine.scene.names().len().max(1));
            let pt = POINT {
                x: if step & 1 != 0 { -1920 } else { -1 },
                y: if step & 2 != 0 { -1080 } else { -1 },
            };
            let mut input = mon.input(pt, 96, engine.scene.current(), None, step % 2 != 0);
            input.dt = 0.016;
            input.loading = u8::from(step == 1);
            input.buttons = step as u8;
            input.wheel = if step == 3 { 120 } else { 0 };
            let frame = engine.sample(input);
            let pos = place.present(&engine, &mon, pt, &input, &frame);
            pet.draw(pos, &engine.pixels, n, false)?;
            if unsafe { IsWindowVisible(pet.h) } != 0 {
                return Err("测试窗口意外可见".into());
            }
        }
        let side = n / 4;
        let cursor = preview_mark(OCR_NORMAL, side, "ring")?;
        let mut info = ICONINFO::default();
        unsafe {
            let ok = GetIconInfo(cursor, &mut info) != 0;
            DestroyCursor(cursor);
            if !ok {
                return Err(error());
            }
            DeleteObject(info.hbmMask);
            DeleteObject(info.hbmColor);
            if info.fIcon != 0
                || info.xHotspot != ((n / 4) / 2) as u32
                || info.yHotspot != info.xHotspot
            {
                return Err("点击位置不一致".into());
            }
        }
    }
    Ok(())
}
pub fn run(smoke: bool) -> Result<(), String> {
    if smoke {
        return smoke_test();
    }
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if !FindWindowW(CLASS, null()).is_null() {
            return Err("猫咪光标正在运行，请使用通知区域的托盘菜单。".into());
        }
        // FindWindow also recognizes older versions, but it is not atomic.
        let session = recovery::Session::current()?;
        let _owner = session.claim()?;
        if other_cursor_active() {
            return Err(
                "my-cat 正在使用系统光标。请先从托盘退出 my-cat，或打开控制面板选择「窗口试玩」。"
                    .into(),
            );
        }
        let inst = GetModuleHandleW(null());
        let mut icon = LoadIconW(inst, 1usize as _);
        if icon.is_null() {
            icon = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        let wc = WNDCLASSW {
            hInstance: inst,
            lpszClassName: CLASS,
            lpfnWndProc: Some(proc),
            hIcon: icon,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(error());
        }
        // Keep a non-visible top-level window so TaskbarCreated, broadcast
        // and user-session messages still arrive.
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("MiaoStep"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        if h.is_null() {
            return Err(error());
        }
        let mut tray = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: h,
            uID: 1,
            uFlags: NIF_TIP | NIF_ICON | NIF_MESSAGE,
            hIcon: icon,
            uCallbackMessage: TRAY,
            ..Default::default()
        };
        for (i, c) in "MiaoStep  ·  左击暂停，右击切换角色"
            .encode_utf16()
            .enumerate()
        {
            tray.szTip[i] = c;
        }
        if Shell_NotifyIconW(NIM_ADD, &tray) == 0 {
            DestroyWindow(h);
            return Err("无法创建托盘图标。".into());
        }
        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        let hotkey =
            RegisterHotKey(h, 1, MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x51) != 0;
        let sessions = WTSRegisterSessionNotification(h, 0) != 0;
        if GetSystemMetrics(SM_REMOTESESSION) != 0 && sessions {
            SetWindowLongPtrW(h, GWLP_USERDATA, REMOTE as isize);
        }
        let mut raw = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: h,
        };
        let registered = RegisterRawInputDevices(&raw, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0;
        if !registered || !hotkey {
            let mut warnings = Vec::new();
            if !registered {
                warnings.push("未能接收鼠标原始输入。猫咪仍会跟随和拍爪，滚轮翻滚暂不可用，快速连点也可能漏拍。");
            }
            if !hotkey {
                warnings.push("退出快捷键 Ctrl + Alt + Shift + Q 无法启用。请右击任务栏通知区的猫咪图标，选择“退出”。");
            }
            crate::alert(&warnings.join("\n\n"));
        }
        let result = (|| -> Result<(), String> {
            let mut engine = desktop::live();
            let mut sampler = focus::Sampler::default();
            crate::updates::start(|_| UPDATE_NOTICE.store(true, std::sync::atomic::Ordering::Release));
            let mut frames = CursorFrames::default();
            let mut coordinate_dpi = 0;
            let mut cursor_mode = engine.scene.motion.settings.cursor.clone();
            let mut attached = engine.scene.motion.settings.attached();
            let mut pet = Overlays::default();
            let mut chalk_pad = chalk::Pad::default();
            let mut place = Placement::default();
            let mut arrow = Arrow::begin(&session, true)?;
            let clock = Pacer::new();
            let mut last = Instant::now();
            let mut next = last;
            let mut active_period = frame_period(engine.scene.motion.settings.fps);
            let mut animation = AnimationClock::default();
            let mut prev = None::<POINT>;
            let mut cursor_gap = CursorGap::default();
            let mut last_text = false;
            let mut displays = Displays::default();
            let mut shortcuts = hotkeys::Hotkeys::new(h);
            shortcuts.refresh(&engine.scene);
            let mut paused = !engine.scene.motion.settings.pet_visible;
            let mut preview_until = last;
            let mut drawing_fence = false;
            let mut auto = engine.scene.motion.settings.auto_pause;
            let mut fullscreen = false;
            let mut next_scan = last;
            let mut pending = Raw::default();
            let mut volume = 0;
            let mut sound = output::Watch::new();
            let mut swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
            let mut msg = MSG::default();
            'frames: loop {
                if UPDATE_NOTICE.swap(false, std::sync::atomic::Ordering::AcqRel) {
                    let mut notice = NOTIFYICONDATAW {
                        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: h,
                        uID: 1,
                        uFlags: NIF_INFO,
                        dwInfoFlags: NIIF_INFO,
                        ..Default::default()
                    };
                    for (dst, c) in notice.szInfoTitle.iter_mut().zip("喵步有新版本".encode_utf16()) {
                        *dst = c;
                    }
                    for (dst, c) in notice.szInfo.iter_mut().zip("点击查看 GitHub 正式版并下载更新。".encode_utf16()) {
                        *dst = c;
                    }
                    Shell_NotifyIconW(NIM_MODIFY, &notice);
                }
                // Drain bounded batches. High-rate gaming mice must not starve
                // drawing by filling the thread queue with WM_INPUT messages.
                for _ in 0..384 {
                    if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
                        break;
                    }
                    if chalk_pad.event(&mut engine.chalk, &msg) {
                        next = input_deadline(next, last, Instant::now(), active_period);
                        continue;
                    }
                    match msg.message {
                        chalk::MESSAGE => {
                            if !(paused || fullscreen || drawing_fence) {
                                pet.targets.clear();
                                pending = Raw::default();
                                arrow.restore()?;
                                frames = CursorFrames::default();
                                if chalk_pad
                                    .command(&mut engine.chalk, msg.wParam as u32)
                                    .is_err()
                                {
                                    chalk_pad.suspend(&mut engine.chalk);
                                }
                                next = Instant::now();
                            }
                        }
                        WM_QUIT => break 'frames,
                        WM_HOTKEY if msg.wParam == 1 => break 'frames,
                        TOY_ROUND => {
                            let game = match msg.wParam {
                                1 => crate::panel::ToyRequest::Hunt,
                                2 => crate::panel::ToyRequest::Tidy,
                                3 => crate::panel::ToyRequest::Push,
                                _ => continue,
                            };
                            PANEL_DIRTY.store(true, std::sync::atomic::Ordering::Release);
                            engine.toys.request(game);
                        }
                        FENCE_PICK => {
                            // The picker can be owned by a separate --panel
                            // process. Its drag must never become a pet grab.
                            drawing_fence = fence::active();
                            pending = Raw::default();
                            next = Instant::now();
                        }
                        PANEL_TRIAL => {
                            let now = Instant::now();
                            preview_until = if msg.wParam != 0 {
                                now + Duration::from_millis(700)
                            } else {
                                now
                            };
                            next = now;
                        }
                        RECORD_SHORTCUT => {
                            crate::panel::set_recording(msg.wParam != 0);
                            shortcuts.refresh(&engine.scene);
                        }
                        CURSOR_REFRESH => {
                            chalk_pad.suspend(&mut engine.chalk);
                            // Keep a live selection and its movement history.
                            frames.refresh();
                            displays.0.clear();
                            next = Instant::now();
                            next_scan = next;
                        }
                        CMD | WM_HOTKEY => {
                            let command = if msg.message == WM_HOTKEY {
                                let Some(id) = shortcuts.action(msg.wParam) else {
                                    continue;
                                };
                                if matches!(
                                    id,
                                    crate::controls::CHALK
                                        | crate::controls::UNDO_CHALK
                                        | crate::controls::CLEAR_CHALK
                                ) {
                                    PostMessageW(h, chalk::MESSAGE, id as usize, 0);
                                    continue;
                                }
                                if engine.chalk.active {
                                    chalk_pad.command(&mut engine.chalk, crate::controls::CHALK)?;
                                }
                                if id == crate::controls::SETTINGS {
                                    PostMessageW(h, CMD, 10, 0);
                                    continue;
                                }
                                if let Some(game) = crate::controls::game(id) {
                                    if let Ok(round) = crate::panel::requested_game(
                                        &engine.scene.motion.settings,
                                        Some(game),
                                    ) {
                                        engine.toys.request(round);
                                        next = Instant::now();
                                    }
                                    continue;
                                }
                                Some(id)
                            } else {
                                None
                            };
                            let action = if command.is_some() {
                                0
                            } else if msg.wParam == 0 {
                                // TrackPopupMenu runs a nested message loop.
                                // A visible pet would be frozen over the menu.
                                pet.hide();
                                arrow.restore()?;
                                frames = CursorFrames::default();
                                menu(h, &engine.scene, auto)
                            } else {
                                msg.wParam
                            };
                            let command = command.or(match action {
                                1 => Some(crate::controls::FOLLOW),
                                17 => Some(crate::controls::VISIBLE),
                                id if id >= CAT => Some(crate::controls::SKIN + (id - CAT) as u32),
                                _ => None,
                            });
                            match action {
                                5 => {
                                    pet.hide();
                                    arrow.restore()?;
                                    engine.scene.reload();
                                }
                                6 | 11 | 12 | 19 => {
                                    engine.scene.motion.settings.cursor = match action {
                                        19 => "yarn",
                                        6 => "ring",
                                        11 => "native",
                                        _ => "dot",
                                    }
                                    .into();
                                }
                                10 | UPDATES => {
                                    if action == UPDATES {
                                        crate::updates::request_panel();
                                    }
                                    crate::panel::set_notify_hook(|_| {
                                        PANEL_DIRTY.store(true, std::sync::atomic::Ordering::Release);
                                    });
                                    if let Err(e) = panel_host::open_from_tray() {
                                        crate::alert(&format!("控制面板启动失败。{e}"));
                                    }
                                }
                                7 => {
                                    frames.refresh();
                                    displays.0.clear();
                                }
                                8 => auto = !auto,
                                9 => break 'frames,
                                _ => {}
                            }
                            let size_choice = SIZE_CHOICES.iter().find(|(id, _)| *id == action);
                            if matches!(action, 5 | 6 | 8 | 11 | 12 | 19 | AUTO_SIZE)
                                || size_choice.is_some()
                                || command.is_some()
                            {
                                let selected_skin = engine.scene.motion.settings.skin.clone();
                                let selected_cursor = engine.scene.motion.settings.cursor.clone();
                                let mut merged = engine
                                    .scene
                                    .profile
                                    .latest_or(&engine.scene.motion.settings);
                                if action == AUTO_SIZE {
                                    merged.choose_size(0);
                                } else if let Some(&(_, points)) = size_choice {
                                    merged.choose_size(points);
                                }
                                merged.auto_pause = auto;
                                if matches!(action, 6 | 11 | 12 | 19) {
                                    merged.cursor = selected_cursor;
                                }
                                if action == 5 {
                                    merged.skin = selected_skin;
                                }
                                if let Some(id) = command {
                                    crate::controls::apply(&mut merged, &engine.scene.cats, id);
                                }
                                if let Err(e) = engine.scene.profile.save(&merged) {
                                    crate::alert(&e);
                                }
                                engine.scene.apply_settings(merged);
                                engine.sync_tracking();
                                crate::panel::refresh_from_disk();
                                paused = !engine.scene.motion.settings.pet_visible;
                                shortcuts.refresh(&engine.scene);
                            }
                            let interrupted = paused
                                || GetWindowLongPtrW(h, GWLP_USERDATA) != 0
                                || (msg.wParam == 7 && msg.lParam != 0);
                            if interrupted {
                                pet.hide();
                                arrow.restore()?;
                                frames = CursorFrames::default();
                            }
                            prev = None;
                            place = Placement::default();
                            // The tray's nested menu and suspension can both
                            // lose releases. Display changes alone cannot.
                            if interrupted || msg.wParam == 0 {
                                pending = Raw::default();
                                engine.reset();
                            }
                            last = Instant::now();
                            next = last;
                            next_scan = last;
                        }
                        WM_INPUT => {
                            if !paused
                                && !engine.chalk.active
                                && !drawing_fence
                                && (engine.scene.motion.settings.follow_enabled
                                    || engine.scene.motion.settings.parked_pat
                                    || engine.scene.motion.settings.pickup
                                    || engine.scene.motion.settings.toys_enabled)
                                && !fullscreen
                                && GetWindowLongPtrW(h, GWLP_USERDATA) == 0
                            {
                                let edge =
                                    pending.read(&msg, swapped, prev.map(|p| (p, last_text)));
                                // An idle tick or a hidden-pointer probe can both
                                // be slower than the active cadence. A single
                                // movement packet must wake either of them.
                                if edge
                                    || engine.scene.motion.settings.follow_enabled
                                        && next > last + active_period
                                {
                                    next =
                                        input_deadline(next, last, Instant::now(), active_period);
                                }
                            }
                            DispatchMessageW(&msg);
                        }
                        m if m == taskbar && m != 0 => {
                            if Shell_NotifyIconW(NIM_ADD, &tray) == 0 {
                                let _ = Shell_NotifyIconW(NIM_MODIFY, &tray);
                            }
                        }
                        _ => {
                            DispatchMessageW(&msg);
                        }
                    }
                }
                let now = Instant::now();
                if PANEL_DIRTY.swap(false, std::sync::atomic::Ordering::AcqRel) {
                    let latest = engine
                        .scene
                        .profile
                        .latest_or(&engine.scene.motion.settings);
                    engine.scene.apply_settings(latest);
                    engine.sync_tracking();
                    auto = engine.scene.motion.settings.auto_pause;
                    paused = !engine.scene.motion.settings.pet_visible;
                    shortcuts.refresh(&engine.scene);
                    next_scan = now;
                }
                if now < next {
                    clock.wait(next)?;
                    continue;
                }
                if engine.poll_settings() {
                    auto = engine.scene.motion.settings.auto_pause;
                    paused = !engine.scene.motion.settings.pet_visible;
                    shortcuts.refresh(&engine.scene);
                    next_scan = now;
                }
                if cursor_mode != engine.scene.motion.settings.cursor
                    || attached != engine.scene.motion.settings.attached()
                {
                    attached = engine.scene.motion.settings.attached();
                    pet.hide();
                    arrow.restore()?;
                    frames = CursorFrames::default();
                    cursor_mode.clone_from(&engine.scene.motion.settings.cursor);
                }
                if now >= next_scan {
                    shortcuts.refresh(&engine.scene);
                    let mut s = 0;
                    fullscreen = auto
                        && SHQueryUserNotificationState(&mut s) >= 0
                        && matches!(s, QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE);
                    swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
                    next_scan = now + Duration::from_millis(350);
                    if arrow.changed && !matches!(arrow.child.try_wait(), Ok(None)) {
                        return Err("恢复助手已退出，已停用猫咪光标。".into());
                    }
                }
                let trial = now < preview_until && engine.scene.motion.settings.follow_enabled;
                if drawing_fence {
                    drawing_fence = fence::active();
                }
                let suspended = paused
                    || fullscreen
                    || trial
                    || drawing_fence
                    || GetWindowLongPtrW(h, GWLP_USERDATA) != 0;
                if suspended {
                    chalk_pad.suspend(&mut engine.chalk);
                } else {
                    chalk_pad.present(&mut engine.chalk, &mut pet)?;
                }
                let sample = (!suspended).then(cursor_sample).flatten();
                let following = engine.scene.motion.settings.follow_enabled;
                let presentation = cursor_gap.presentation(
                    sample.as_ref(),
                    following,
                    suspended,
                    prev.is_some(),
                    now,
                );
                let Some(info) = sample.filter(|_| presentation == Presentation::Paint) else {
                    // Even a short interruption may hide a release. Do not
                    // replay queued edges when the pointer becomes visible.
                    let held = sample.is_some_and(|s| s.flags & CURSOR_SUPPRESSED == 0)
                        && key_down(if swapped { VK_RBUTTON } else { VK_LBUTTON });
                    pending.cursor_gap(&mut engine.scene.motion, held);
                    if presentation == Presentation::Retain {
                        last = now;
                        next = now + active_period.min(Duration::from_millis(17));
                        continue;
                    }
                    sampler.pause();
                    engine.lighting.clear();
                    pet.hide();
                    if suspended {
                        arrow.restore()?;
                        frames = CursorFrames::default();
                    } else {
                        frames.clock = BusyClock::default();
                    }
                    prev = None;
                    place = Placement::default();
                    sound.clear();
                    next = cursor_retry(&mut last, now, suspended);
                    continue;
                };
                let pt = info.ptScreenPos;
                let active_role = if following { role(info.hCursor) } else { None };
                // A pointer crossing a DPI boundary must not rescale or
                // reset a stationary pet's toys, gaze or current chase.
                let anchor = engine
                    .parked_ground()
                    .filter(|_| coordinate_dpi != 0)
                    .map_or(pt, |p| POINT {
                        x: (p.x * coordinate_dpi as f32 / 96.).round() as i32,
                        y: (p.y * coordinate_dpi as f32 / 96.).round() as i32,
                    });
                let mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
                let Ok((mut display, refreshed)) = displays.desktop(mon, now) else {
                    pet.hide();
                    displays.0.clear();
                    prev = None;
                    next = cursor_retry(&mut last, now, true);
                    continue;
                };
                display.dpi = engine.play_dpi(coordinate_dpi, display.dpi);
                let dpi = display.dpi.clamp(96, 768);
                if prev.is_none() {
                    engine.reset_tracking();
                    place = Placement::default();
                } else if coordinate_dpi != dpi {
                    // The native position is global in pixels. Re-express
                    // both ends of the chase before measuring the next step.
                    engine.change_pixel_scale(coordinate_dpi as f32 / dpi as f32);
                    place = Placement::default();
                }
                if refreshed || coordinate_dpi != dpi || prev.is_none() {
                    displays.sync_desktop(&mut engine, dpi);
                    coordinate_dpi = dpi;
                }
                frames.light_marker(engine.lighting.marker, now);
                if engine.chalk.active || !engine.scene.motion.settings.follow_enabled {
                    arrow.restore()?;
                    frames = CursorFrames::default();
                    // Preserve short button edges between low-rate sleep
                    // frames. Only a real pat or toy grab consumes them.
                    pending.wheel = 0;
                    pending.press_after_wheel = false;
                } else if !attached
                    && frames
                        .present_at(
                            &mut arrow,
                            active_role,
                            marker_side(display.dpi),
                            &cursor_mode,
                            now,
                        )
                        .is_err()
                {
                    pet.hide();
                    prev = None;
                    next = cursor_retry(&mut last, now, true);
                    continue;
                }
                let text = active_role == Some(OCR_IBEAM);
                last_text = text;
                let loading = matches!(active_role, Some(OCR_WAIT | OCR_APPSTARTING));
                let vol = sound.poll(volume_key(&mut volume));
                let keys = if swapped {
                    [VK_RBUTTON, VK_LBUTTON, VK_MBUTTON]
                } else {
                    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
                };
                let held = if engine.chalk.active {
                    0
                } else {
                    keys.into_iter()
                        .enumerate()
                        .fold(0u8, |a, (i, k)| a | ((key_down(k) as u8) << i))
                };
                engine.scene.motion.set_dpi(display.dpi);
                let (buttons, repressed, wheel, press_text) =
                    pending.sample_at(&mut engine.scene.motion, pt, held, text);
                let dt = if prev.is_none() {
                    animation = AnimationClock::default();
                    1. / 60.
                } else {
                    let free = !following
                        && !engine.chalk.active
                        && buttons | held | repressed == 0
                        && wheel == 0;
                    animation.step(now.duration_since(last), free)
                };
                prev = Some(pt);
                last = now;
                if repressed != 0 && engine.scene.motion.settings.follow_enabled {
                    engine.scene.motion.repress(repressed);
                }
                let points = engine.canvas_points(display.short_edge(), dt);
                let mut screen = displays.connected(display, anchor, points as usize);
                if attached {
                    screen.n = screen.n.min(256);
                }
                let mut input = screen.input(
                    pt,
                    display.dpi,
                    engine.scene.current(),
                    active_role,
                    press_text,
                );
                input.dt = dt;
                input.loading = u8::from(loading);
                input.volume = vol;
                input.buttons = buttons;
                input.wheel = wheel;
                let frame = engine.sample(input);
                if engine.check_screen_access() {
                    engine.focus.access(true);
                }
                if frame.pixels != 0 {
                    sampler.poll(&mut engine, input.scale, now);
                }
                engine.focus.report();
                if frame.pixels != 0
                    && let Some(wav) = engine.toys.take_invitation()
                {
                    #[link(name = "winmm")]
                    unsafe extern "system" {
                        fn PlaySoundW(
                            bytes: *const u8,
                            module: *mut std::ffi::c_void,
                            flags: u32,
                        ) -> i32;
                    }
                    // SND_MEMORY | SND_NODEFAULT | SND_ASYNC. Embedded
                    // bytes remain valid until asynchronous playback ends.
                    PlaySoundW(wav.as_ptr(), std::ptr::null_mut(), 0x04 | 0x02 | 0x01);
                }
                if following {
                    pet.targets.clear();
                    pet.show_toys(&engine, input.scale)?;
                }
                if !engine.chalk.active
                    && attached
                    && let Some(id) = active_role
                {
                    match frames.present_attached(&mut arrow, id, &mut engine, &input, &frame, now)
                    {
                        Ok(()) => {
                            pet.hide_pet();
                            let interval = display.interval.max(frame.interval());
                            next = next_frame(next, Instant::now(), interval);
                            continue;
                        }
                        Err(_) => {
                            // A rejected size must never strand a missing cursor.
                            arrow.restore()?;
                            frames = CursorFrames::default();
                        }
                    }
                }
                pet.yarn(pt, &engine.pointer, input.scale)?;
                // The frame origin is relative to the exact sample that drove
                // pursuit. Re-sampling here would add a second pointer delta.
                if following {
                    place.desktop_feedback(
                        &engine.scene.motion,
                        active_role.is_none().then_some(info.hCursor),
                    );
                }
                let position = place.present(&engine, &screen, pt, &input, &frame);
                let trail = desktop::portal_layer(&engine, pt, &input);
                if !following {
                    if !engine.chalk.active {
                        pet.targets
                            .present(&engine, position, screen.n, input.scale)?;
                    }
                    // Keep the two visible submissions adjacent. Updating
                    // input masks between them can split a contact pose.
                    pet.show_toys(&engine, input.scale)?;
                }
                if pet.draw(position, &engine.pixels, screen.n, trail).is_err() {
                    pet.hide();
                    prev = None;
                    next = cursor_retry(&mut last, now, true);
                    continue;
                }
                active_period = display
                    .interval
                    .max(frame_period(engine.scene.motion.settings.fps));
                let interval = if engine.chalk.active {
                    active_period
                } else {
                    active_period.max(frame.interval())
                };
                animation.period = interval;
                next = next_frame(next, Instant::now(), interval);
            }
            pet.hide();
            arrow.restore()
        })();
        if hotkey {
            UnregisterHotKey(h, 1);
        }
        if sessions {
            WTSUnRegisterSessionNotification(h);
        }
        if registered {
            raw.dwFlags = RIDEV_REMOVE;
            raw.hwndTarget = null_mut();
            RegisterRawInputDevices(&raw, 1, size_of::<RAWINPUTDEVICE>() as u32);
        }
        Shell_NotifyIconW(NIM_DELETE, &tray);
        DestroyWindow(h);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_visibility_does_not_reset_a_parked_cat_or_its_toys() {
        let mut gap = CursorGap::default();
        let start = Instant::now();
        let mut mouse = CURSORINFO::default();
        // Both a hidden cursor and a visible cursor without an image.
        for flags in [0, CURSOR_SHOWING] {
            mouse.flags = flags;
            for ms in [0, 16, 130, 3000] {
                let t = start + Duration::from_millis(ms);
                assert_eq!(
                    gap.presentation(Some(&mouse), false, false, true, t),
                    Presentation::Paint
                );
            }
        }
        mouse.flags = CURSOR_SUPPRESSED;
        assert_eq!(
            gap.presentation(Some(&mouse), false, false, true, start),
            Presentation::Hide
        );
        assert_eq!(
            gap.presentation(None, false, true, true, start),
            Presentation::Hide
        );
    }

    #[test]
    fn brief_cursor_handoffs_retain_one_frame_but_never_override_suspension() {
        use Presentation::*;
        let t = Instant::now();
        let mut gap = CursorGap::default();
        let hidden = CURSORINFO::default();
        let visible = CURSORINFO {
            flags: CURSOR_SHOWING,
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            ..Default::default()
        };
        let mut sample = |info, ms, suspended, have_frame| {
            gap.presentation(
                info,
                true,
                suspended,
                have_frame,
                t + Duration::from_millis(ms),
            )
        };
        assert_eq!(sample(None, 0, false, false), Hide);
        assert_eq!(sample(Some(&visible), 16, false, false), Paint);
        assert_eq!(sample(Some(&hidden), 32, false, true), Retain);
        assert_eq!(sample(None, 48, false, true), Retain);
        assert_eq!(sample(Some(&visible), 64, false, true), Paint);
        assert_eq!(sample(None, 105, false, true), Retain);
        assert_eq!(sample(Some(&hidden), 169, false, true), Hide);
        assert_eq!(sample(Some(&visible), 185, false, false), Paint);
        assert_eq!(sample(None, 201, false, true), Retain);
        assert_eq!(sample(None, 202, true, true), Hide);
    }

    #[test]
    fn resizing_a_hidden_toy_keeps_its_pixels_and_reuses_the_dib() {
        let mut layer = Pet::new(342).unwrap();
        let bitmap = layer.canvas.bitmap;
        for n in [342, 330, 311, 290, 312, 342] {
            let pixels: Vec<_> = (0..n * n).map(|i| 0xff00_0000 | i as u32).collect();
            layer.draw(POINT::default(), &pixels, n, false).unwrap();
            assert_eq!(bitmap, layer.canvas.bitmap);
            let mut rect = RECT::default();
            unsafe {
                assert_eq!(IsWindowVisible(layer.h), 0);
                assert_ne!(GetWindowRect(layer.h, &mut rect), 0);
                assert_eq!(rect.right - rect.left, n as i32);
                assert_eq!(rect.bottom - rect.top, n as i32);
                GdiFlush();
                for (y, row) in pixels.chunks_exact(n).enumerate() {
                    let ptr = layer.canvas.pixels.add(y * layer.canvas.n);
                    assert_eq!(std::slice::from_raw_parts(ptr, n), row);
                }
            }
        }
    }

    #[test]
    fn input_wakes_reuse_a_timer_until_the_frame_deadline_changes() {
        let clock = Pacer::new();
        if clock.timer.is_none() {
            return; // The timeout fallback does not arm a timer.
        }
        let due = Instant::now() + Duration::from_secs(5);
        let mut msg = MSG::default();
        const PING: u32 = WM_APP + 777;
        // Only the caller's test queue is touched. No cursor or global
        // input injection is needed to exercise the native wait path.
        unsafe {
            PeekMessageW(&mut msg, null_mut(), PING, PING, PM_NOREMOVE);
            for deadline in [due, due, due - Duration::from_secs(1)] {
                assert_ne!(PostThreadMessageW(GetCurrentThreadId(), PING, 0, 0), 0);
                clock.wait(deadline).unwrap();
                assert_ne!(PeekMessageW(&mut msg, null_mut(), PING, PING, PM_REMOVE), 0);
                assert_eq!(clock.armed.get(), Some(deadline));
            }
        }
    }

    #[test]
    fn a_single_stall_cannot_become_a_full_roaming_leap() {
        for ms in [39, 62, 120] {
            let mut clock = AnimationClock {
                period: frame_period(60),
                ..Default::default()
            };
            let dt = clock.period;
            assert_eq!(clock.step(dt, true), dt.as_secs_f32());
            let step = clock.step(Duration::from_millis(ms), true);
            assert!((step - 0.025).abs() < 0.00001);
            for _ in 0..4 {
                assert_eq!(clock.step(dt, true), dt.as_secs_f32());
            }
        }
    }

    #[test]
    fn idle_cadence_sustained_load_and_input_keep_elapsed_time() {
        let mut clock = AnimationClock {
            period: frame_period(120),
            ..Default::default()
        };
        clock.step(clock.period, true);
        let idle = |fps| {
            crate::desktop::Frame {
                fps,
                ..Default::default()
            }
            .interval()
        };
        clock.period = idle(24);
        assert_eq!(clock.step(clock.period, true), clock.period.as_secs_f32());
        clock.period = idle(12);
        assert_eq!(clock.step(clock.period, true), 0.08);
        clock.period = frame_period(60);
        clock.step(clock.period, true);
        let slow = Duration::from_millis(50);
        assert!(clock.step(slow, true) < 0.05);
        assert_eq!(clock.step(slow, true), 0.05);
        clock.step(clock.period, true);
        assert_eq!(clock.step(slow, false), 0.05);
        assert_eq!(clock.step(slow, true), 0.05);
    }

    #[test]
    fn active_refresh_and_frame_overruns() {
        assert_eq!(frame_period(0), frame_period(60));
        assert_eq!(frame_period(240), frame_period(144));
        assert_eq!(frame_period(75), Duration::from_nanos(13_333_333));
        let start = Instant::now();
        let dt = frame_period(120);
        assert_eq!(next_frame(start, start + dt / 2, dt), start + dt);
        let late = start + dt * 7;
        assert_eq!(next_frame(start, late, dt), late);
        assert_eq!(next_frame(late, late + dt / 2, dt), late + dt);
    }
    #[test]
    fn idle_input_wakes_at_the_active_rate_without_overdriving_it() {
        let last = Instant::now();
        let idle = last + frame_period(30);
        for (display, cap, fps) in [(60, 144, 60), (144, 30, 30), (75, 90, 75), (144, 144, 144)] {
            let active = frame_period(display).max(frame_period(cap));
            let first = input_deadline(idle, last, last + Duration::from_millis(1), active);
            assert_eq!(first, last + frame_period(fps));
            // More packets before the same tick must neither advance nor defer it.
            for ms in 2..=33 {
                let packet = last + Duration::from_millis(ms);
                assert_eq!(input_deadline(first, last, packet, active), first);
            }
        }
        let late = last + Duration::from_millis(20);
        assert_eq!(input_deadline(idle, last, late, frame_period(60)), late);
    }

    #[test]
    fn a_hidden_cursor_rechecks_on_one_pixel_but_not_on_every_input_packet() {
        let start = Instant::now();
        for hz in [30u32, 60, 120, 144] {
            let period = frame_period(hz);
            let mut last = start - Duration::from_secs(4);
            let due = cursor_retry(&mut last, start, false);
            let first = input_deadline(due, last, start + Duration::from_millis(1), period);
            let retry = period.min(Duration::from_millis(28));
            assert_eq!(first, start + retry);
            for rate in [1000, 8000] {
                let mut next = due;
                last = start;
                let mut checks = 0;
                for i in 1..=rate {
                    let t = start + Duration::from_secs_f64(i as f64 / rate as f64);
                    // High-resolution timers also fire between input packets.
                    if t >= next {
                        checks += 1;
                        next = cursor_retry(&mut last, next, false);
                    }
                    next = input_deadline(next, last, t, period);
                }
                assert_eq!(
                    checks,
                    (1. / retry.as_secs_f64()).floor() as i32,
                    "{hz} Hz, {rate} inputs, {checks} probes"
                );
            }
            assert_eq!(
                cursor_retry(&mut last, start, true),
                start + Duration::from_millis(90)
            );
        }
    }

    #[test]
    fn down_uses_cursor_at_press_and_does_not_leak_to_other_samples() {
        let a = POINT { x: 7, y: 9 };
        let b = POINT { x: 9, y: 21 };
        assert_eq!(
            text_on_press(a, Some((a, true)), Some((b, false))),
            Some(true)
        );
        assert_eq!(
            text_on_press(a, Some((a, true)), Some((a, false))),
            Some(false)
        );
        assert_eq!(text_on_press(a, Some((b, false)), None), None);
        let mut raw = Raw::default();
        raw.edge(1, 0);
        raw.press_text(true);
        raw.edge(0, 1);
        assert_eq!(raw.sample(0, false), (1, 0, 0, true));
        assert_eq!(raw.sample(0, false), (0, 0, 0, false));
    }
    #[test]
    fn first_frame_drag_counts_only_travel_between_the_actual_mouse_edges() {
        use crate::motion::Motion;
        let pt = |x| POINT { x, y: -79 };
        for hz in [30, 60, 120, 144] {
            for (text, distance, expected) in [
                (true, 3, false),
                (true, 4, true),
                (false, 6, false),
                (false, 7, true),
            ] {
                let mut raw = Raw::default();
                let mut m = Motion::new();
                let dt = 1. / hz as f32;
                raw.edge(1, 0);
                raw.primary_point(true, pt(-440));
                raw.press_text(text);
                let (b, _, _, kind) = raw.sample(1, false);
                m.context(kind, false, 0, 0., 0.);
                raw.apply_points(&mut m, b, pt(-440 + distance));
                m.advance(dt, 192., 33., b, 0);
                assert_eq!(m.is_dragging(), expected);
                assert_eq!(m.over_text(), text);
                m.context(false, false, 0, 0., 0.);
                m.advance(dt, 0., 0., b, 0);
                assert_eq!(m.is_dragging(), expected);
                raw.edge(0, 1);
                raw.primary_point(false, pt(-329));
                raw.apply_points(&mut m, 0, pt(-328));
                m.advance(dt, (112 - distance) as f32, 0., 0, 0);
                // The up edge is 111 px from the press even when the first
                // held sample was still below the selection threshold.
                assert!(m.needs_clearance());
                m.advance(dt, 15., 0., 0, 0);
                assert!(!m.needs_clearance());
            }
        }
    }
    #[test]
    fn release_can_finish_a_fast_drag_without_an_intermediate_held_frame() {
        let pt = |x| POINT { x, y: 64 };
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (text, end, after, drag, clear) in [
                (true, 180, 0, true, true),
                (true, 104, 12, true, true),
                (true, 104, 13, true, false),
                (true, 103, 10, false, false),
                (false, 180, 0, true, true),
                (false, 180, 13, true, false),
                (false, 106, 10, false, false),
            ] {
                for intermediate in [false, true] {
                    let mut raw = Raw::default();
                    let mut m = crate::motion::Motion::new();
                    m.settings.say_select = "选".into();
                    m.settings.say_drag = "拖".into();
                    m.settings.say_click = "点".into();
                    raw.edge(1, 0);
                    raw.primary_point(true, pt(100));
                    raw.press_text(text);
                    let (b, _, _, kind) = raw.sample(1, false);
                    m.context(kind, false, 0, 0., 0.);
                    raw.apply_points(&mut m, b, pt(100));
                    m.advance(dt, 0., 0., b, 0);
                    m.context(false, false, 0, 0., 0.);
                    if intermediate {
                        raw.apply_points(&mut m, 1, pt(end));
                        m.advance(dt, (end - 100) as f32, 0., 1, 0);
                    }
                    raw.edge(0, 1);
                    raw.primary_point(false, pt(end));
                    let (b, _, _, _) = raw.sample(0, false);
                    raw.apply_points(&mut m, b, pt(end + after));
                    let old = if intermediate { end } else { 100 };
                    m.advance(dt, (end + after - old) as f32, 0., b, 0);
                    assert!(raw.press_at.is_none() && raw.release_at.is_none());
                    assert!(!m.is_dragging() && !m.over_text());
                    assert_eq!(m.needs_clearance(), clear);
                    let label = match (drag, text) {
                        (false, _) => "点",
                        (true, true) => "选",
                        (true, false) => "拖",
                    };
                    assert_eq!(m.speech().map(|s| s.0), Some(label));
                    let mut impact = false;
                    for _ in 0..hz {
                        m.advance(dt, 0., 0., 0, 0);
                        impact |= m.effects.impact > 0.;
                    }
                    assert_eq!(impact, !drag);
                    assert!(!m.needs_clearance());
                }
            }
        }
    }
    #[test]
    fn interrupted_text_selection_does_not_claim_a_new_press_after_focus_returns() {
        let pt = |x| POINT { x, y: 32 };
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut raw = Raw::default();
            let mut m = crate::motion::Motion::new();
            raw.primary_point(true, pt(100));
            raw.apply_points(&mut m, 1, pt(100));
            m.context(true, false, 0, 0., 0.);
            m.advance(dt, 0., 0., 1, 0);
            raw.apply_points(&mut m, 1, pt(120));
            m.context(false, false, 0, 0., 0.);
            m.advance(dt, 20., 0., 1, 0);
            m.reset_chase(); // monitor change alone
            assert!(m.over_text() && m.is_dragging());
            m.cancel_input(); // the release was lost during focus loss
            assert!(!m.needs_clearance());
            raw = Raw::default();
            raw.primary_point(true, pt(250));
            raw.apply_points(&mut m, 1, pt(250));
            m.context(false, false, 0, 0., 0.);
            m.advance(dt, 130., 0., 1, 0);
            assert!(!m.over_text() && !m.is_dragging() && !m.needs_clearance());
            raw.apply_points(&mut m, 1, pt(257));
            m.advance(dt, 7., 0., 1, 0);
            assert!(m.is_dragging() && !m.over_text());
        }
    }
    #[test]
    fn a_complete_tap_then_a_jump_between_ticks_is_still_a_tap() {
        let mut raw = Raw::default();
        let mut m = crate::motion::Motion::new();
        let a = POINT { x: 500, y: 17 };
        let b = POINT { x: 713, y: 31 };
        raw.edge(1, 0);
        raw.primary_point(true, a);
        raw.press_text(true);
        raw.edge(0, 1);
        raw.primary_point(false, a);
        let (held, _, _, text) = raw.sample(0, false);
        m.context(text, false, 0, 0., 0.);
        raw.apply_points(&mut m, held, b);
        m.advance(1. / 30., 213., 14., held, 0);
        assert!(m.over_text() && !m.is_dragging());
        m.context(false, false, 0, 0., 0.);
        raw.apply_points(&mut m, 0, b);
        m.advance(1. / 30., 0., 0., 0, 0);
        assert!(!m.needs_clearance());
        assert!(raw.release_at.is_none());
    }
    #[test]
    fn disappearing_effect_does_not_bounce_the_cat_at_the_top_edge() {
        let mut screen = Screen {
            rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            n: 152,
        };
        let mut place = Placement::default();
        let sample = |place: &mut Placement, s: &Screen, top| {
            place
                .at(
                    s,
                    POINT { x: 530, y: 0 },
                    (76, 100),
                    Bounds {
                        left: 30,
                        top,
                        right: 110,
                        bottom: 130,
                    },
                    false,
                    1. / 60.,
                )
                .y
        };
        let initial = sample(&mut place, &screen, 15);
        for _ in 0..18 {
            assert_eq!(sample(&mut place, &screen, 38), initial);
            assert_eq!(sample(&mut place, &screen, 15), initial);
        }
        for _ in 0..90 {
            sample(&mut place, &screen, 38);
        }
        assert_eq!(sample(&mut place, &screen, 38), initial - 23);
        sample(&mut place, &screen, 5);
        screen.n = 190;
        assert_eq!(sample(&mut place, &screen, 38), 5 - 38);
    }

    #[test]
    fn selection_and_file_drag_clear_badges_at_top_and_in_center() {
        let screen = Screen {
            rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            n: 152,
        };
        let bounds = Bounds {
            left: 20,
            top: 25,
            right: 130,
            bottom: 123,
        };
        let mut place = Placement::default();
        let sample = |place: &mut Placement, y| {
            place.at(&screen, POINT { x: 100, y }, (76, 100), bounds, true, 0.016)
        };
        assert!(sample(&mut place, 10).y + bounds.top >= 10 + 36);
        // Avoid oscillating at the threshold while dragging along the edge.
        assert!(sample(&mut place, 122).y + bounds.top >= 122 + 36);
        for _ in 0..25 {
            let pos = sample(&mut place, 500);
            assert!(
                pos.y + bounds.bottom <= 500 - 18
                    || pos.y + bounds.top >= 500 + 36
                    || pos.x + bounds.left >= 100 + 18
                    || pos.x + bounds.right <= 100 - 18
            );
        }
        assert!(sample(&mut place, 500).y + bounds.bottom <= 500 - 18);
        place.protect(POINT { x: 100, y: 350 });
        assert!(sample(&mut place, 500).y + bounds.bottom <= 350 - 18);
    }
    #[test]
    fn preserves_wheel_deltas_and_short_clicks() {
        let mut raw = Raw::default();
        raw.mouse(0x401, 30, false);
        raw.mouse(0x402, 60, false);
        assert_eq!(raw.wheel, 90);
        raw.mouse(0x400, (-120i16) as u16, false);
        assert_eq!(raw.wheel, -120);
        raw.mouse(0x800, 90, false);
        assert_eq!(raw.wheel, -210);
        raw.mouse(0x800, (-240i16) as u16, false);
        assert_eq!(raw.wheel, 240);
        assert_eq!(raw.buttons, 1);
        raw.mouse(0x10, 0, false);
        // The primary was already up when the middle button went down.
        assert_eq!(raw.take(4), (1, 0, 240));
        assert_eq!(raw.take(4), (4, 0, 0));
        let mut left = Raw::default();
        left.mouse(4, 0, true);
        assert_eq!(left.buttons, 1);
    }
    #[test]
    fn raw_repress_requires_ordered_edges_on_the_same_button() {
        for (down, key, swap) in [
            (1, 1, false),
            (4, 2, false),
            (16, 4, false),
            (1, 2, true),
            (4, 1, true),
        ] {
            let mut raw = Raw::default();
            raw.mouse(down, 0, swap);
            assert_eq!(raw.take(key), (key, 0, 0));
            raw.mouse(down, 0, swap);
            assert_eq!(raw.take(key), (key, 0, 0));
            raw.mouse(down << 1, 0, swap);
            raw.mouse(down, 0, swap);
            assert_eq!(raw.take(key), (key, key, 0));
            assert_eq!(raw.take(key), (key, 0, 0));
            raw.mouse(down << 1, 0, swap);
            assert_eq!(raw.take(0), (0, 0, 0));
            raw.mouse(down, 0, swap);
            assert_eq!(raw.take(key), (key, 0, 0));
        }
        let mut raw = Raw::default();
        raw.mouse(2, 0, false);
        raw.mouse(4, 0, false);
        assert_eq!(raw.take(2), (2, 0, 0));
    }
    #[test]
    fn consecutive_short_clicks_keep_the_release_across_samples() {
        let mut raw = Raw::default();
        for expected in [0, 1, 1] {
            raw.mouse(1, 0, false);
            raw.mouse(2, 0, false);
            assert_eq!(raw.take(0), (1, expected, 0));
        }
        assert_eq!(raw.take(0), (0, 0, 0));
        raw.edge(1, 0);
        assert_eq!(raw.take(1), (1, 0, 0));
    }
    #[test]
    fn alpha_bounds_ignore_rgb_in_transparent_padding() {
        let mut img = vec![0x000033ff; 100];
        img[14] = 0x01000000;
        img[59] = 0xff000000;
        img[72] = 0x73000000;
        let b = Bounds::measure(&img, 10);
        assert_eq!((b.left, b.top, b.right, b.bottom), (2, 1, 10, 8));
    }
    #[test]
    fn contains_every_pose_at_edges_and_across_monitors() {
        let mut place = Placement::default();
        for (x, y, w, h) in [
            (0, 0, 1920, 1080),
            (-1024, -200, 1024, 768),
            (315, -1440, 2560, 1440),
        ] {
            let mon = Screen {
                rect: RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                n: 288,
            };
            assert_eq!(mon.edges(POINT { x, y }), (-1., -1.));
            assert_eq!(
                mon.edges(POINT {
                    x: x + w - 1,
                    y: y + h - 1
                }),
                (1., 1.)
            );
            assert_eq!(
                mon.edges(POINT {
                    x: x + w / 2,
                    y: y + h / 2
                }),
                (0., 0.)
            );
            for i in 0..800 {
                let pt = POINT {
                    x: x + if i % 3 == 0 {
                        0
                    } else if i % 3 == 1 {
                        w - 1
                    } else {
                        i * w / 800
                    },
                    y: y + if (i / 3) % 3 == 0 {
                        0
                    } else if (i / 3) % 3 == 1 {
                        h - 1
                    } else {
                        i * h / 800
                    },
                };
                let b = Bounds {
                    left: i % 35,
                    top: i % 18,
                    right: 288 - i % 60,
                    bottom: 288 - i % 56,
                };
                let at = place.at(
                    &mon,
                    pt,
                    ((i % 288) as u32, (i % 281) as u32),
                    b,
                    i % 4 <= 1,
                    0.016,
                );
                assert!(at.x + b.left >= x && at.x + b.right <= x + w);
                assert!(at.y + b.top >= y && at.y + b.bottom <= y + h);
            }
        }
    }
    #[test]
    fn text_clears_selection_and_relaxes_after_exit() {
        let mut place = Placement::default();
        let mon = Screen {
            rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            n: 152,
        };
        let b = Bounds {
            left: 30,
            top: 10,
            right: 110,
            bottom: 118,
        };
        let hot = (76, 102);
        for y in [200, 8, 720, 1078] {
            let pt = POINT { x: 600, y };
            for _ in 0..30 {
                place.at(&mon, pt, hot, b, true, 0.016);
            }
            let at = place.at(&mon, pt, hot, b, true, 0.016);
            assert!(at.y + b.top >= y + 12 || at.y + b.bottom <= y - 12);
        }
        for _ in 0..30 {
            place.at(&mon, POINT { x: 600, y: 480 }, hot, b, false, 0.016);
        }
        let at = place.at(&mon, POINT { x: 600, y: 480 }, hot, b, false, 0.016);
        assert_eq!((at.x, at.y), (524, 378));
    }
}
