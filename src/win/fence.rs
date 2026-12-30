// SPDX-License-Identifier: AGPL-3.0-only
//! A disposable selection window. It sees only its own events, never a
//! screen image. The panel's loopback server stays responsive while drawing.
use super::*;
use crate::desktop::fence::Fence;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    sync::{
        Mutex,
        mpsc::{self, Receiver, TryRecvError},
    },
};

type Selection = Result<Option<Vec<Fence>>, String>;
static RESULT: Mutex<Option<Receiver<Selection>>> = Mutex::new(None);
const PICKER: *const u16 = w!("MiaoStep_ActivityFence");
const ERROR: &str = "无法打开围栏选区，请重试。";

pub(super) fn active() -> bool {
    unsafe { !FindWindowW(PICKER, null()).is_null() }
}

#[derive(Clone, Copy, Default)]
struct Drag {
    start: POINT,
    monitor: RECT,
    area: RECT,
    dragging: bool,
    finished: bool,
    small: bool,
}

thread_local! {
    static DRAG:Cell<Drag>=Cell::new(Drag::default());
    static SCREENS:Vec<(u32,RECT)>=monitors();
}

pub(super) fn monitor_id(handle: HMONITOR) -> u32 {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(handle, (&raw mut info).cast()) } == 0 {
        return 0;
    }
    // Only the local display number is kept, never its device path.
    info.szDevice
        .iter()
        .filter(|&&c| (48..=57).contains(&c))
        .fold(0u32, |id, c| {
            id.saturating_mul(10).saturating_add(u32::from(*c) - 48)
        })
}

fn monitors() -> Vec<(u32, RECT)> {
    let mut handles = Vec::<HMONITOR>::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(screens::collect),
            (&raw mut handles) as LPARAM,
        );
    }
    handles
        .into_iter()
        .filter_map(|m| {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            (unsafe { GetMonitorInfoW(m, &mut info) } != 0).then(|| (monitor_id(m), info.rcMonitor))
        })
        .collect()
}

fn part(id: u32, m: RECT, box_: RECT) -> Option<Fence> {
    let mut r = RECT::default();
    if unsafe { IntersectRect(&mut r, &m, &box_) } == 0 {
        return None;
    }
    let zone = Fence {
        id,
        screen: [
            m.left as f32,
            m.top as f32,
            (m.right - m.left) as f32,
            (m.bottom - m.top) as f32,
        ],
        area: [
            (r.left - m.left) as f32,
            (r.top - m.top) as f32,
            (r.right - r.left) as f32,
            (r.bottom - r.top) as f32,
        ],
    };
    zone.valid().then_some(zone)
}

pub(crate) fn list() -> Value {
    json!(
        monitors()
            .into_iter()
            .filter_map(|(id, m)| part(id, m, m))
            .collect::<Vec<_>>()
    )
}

pub(crate) fn begin() -> Result<Value, String> {
    let mut state = RESULT.lock().map_err(|_| ERROR)?;
    if state
        .as_ref()
        .is_some_and(|rx| matches!(rx.try_recv(), Err(TryRecvError::Empty)))
    {
        return Err("已有选区正在绘制。".into());
    }
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("miaostep-fence".into())
        .spawn(move || {
            let _ = tx.send(select());
        })
        .map_err(|_| ERROR)?;
    *state = Some(rx);
    Ok(json!({"pending":true}))
}

pub(crate) fn poll() -> Result<Value, String> {
    let mut state = RESULT.lock().map_err(|_| ERROR)?;
    let result = state.as_ref().ok_or(ERROR)?.try_recv();
    if matches!(result, Err(TryRecvError::Empty)) {
        return Ok(json!({"pending":true}));
    }
    *state = None;
    Ok(json!(result.map_err(|_| ERROR)??))
}

fn select() -> Selection {
    unsafe {
        let module = GetModuleHandleW(null());
        let class = WNDCLASSW {
            hInstance: module,
            lpszClassName: PICKER,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(ERROR.into());
        }
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            PICKER,
            w!("喵步 · 划定活动范围"),
            WS_POPUP,
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
            null_mut(),
            null_mut(),
            module,
            null_mut(),
        );
        if window.is_null() {
            return Err(ERROR.into());
        }
        if SetLayeredWindowAttributes(window, 0, 120, LWA_ALPHA) == 0
            || SetTimer(window, 1, 120_000, None) == 0
        {
            DestroyWindow(window);
            return Err(ERROR.into());
        }
        let panel = FindWindowW(panel_host::window::CLASS, null());
        let mut pid = 0;
        let restore = !panel.is_null()
            && IsWindowVisible(panel) != 0
            && GetWindowThreadProcessId(panel, &mut pid) != 0
            && pid == GetCurrentProcessId();
        let tray = FindWindowW(CLASS, null());
        if !tray.is_null() {
            PostMessageW(tray, FENCE_PICK, 0, 0);
        }
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        SetFocus(window);
        if restore {
            ShowWindowAsync(panel, SW_HIDE);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if IsWindow(window) != 0 {
            DestroyWindow(window);
        }
        if !tray.is_null() {
            PostMessageW(tray, FENCE_PICK, 0, 0);
        }
        if restore && IsWindow(panel) != 0 {
            ShowWindowAsync(panel, SW_SHOW);
            SetForegroundWindow(panel);
        }
        let d = DRAG.get();
        if !d.finished {
            return Ok(None);
        }
        Ok(Some(SCREENS.with(|screens| {
            screens
                .iter()
                .filter_map(|&(id, m)| part(id, m, d.area))
                .collect()
        })))
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_LBUTTONDOWN => {
                let mut d = Drag::default();
                if GetCursorPos(&mut d.start) == 0 {
                    return 0;
                }
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(
                    MonitorFromPoint(d.start, MONITOR_DEFAULTTONEAREST),
                    &mut info,
                ) != 0
                {
                    d.monitor = info.rcMonitor;
                    d.dragging = true;
                    DRAG.set(d);
                    SetCapture(hwnd);
                }
                return 0;
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if DRAG.get().dragging => {
                let mut d = DRAG.get();
                let mut p = POINT::default();
                if GetCursorPos(&mut p) == 0 {
                    return 0;
                }
                d.area = RECT {
                    left: d.start.x.min(p.x),
                    top: d.start.y.min(p.y),
                    right: d.start.x.max(p.x),
                    bottom: d.start.y.max(p.y),
                };
                d.small = !SCREENS
                    .with(|screens| screens.iter().any(|&(id, m)| part(id, m, d.area).is_some()));
                d.dragging = message != WM_LBUTTONUP;
                d.finished = !d.dragging && !d.small;
                DRAG.set(d);
                if !d.dragging {
                    ReleaseCapture();
                }
                if d.finished {
                    DestroyWindow(hwnd);
                } else {
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            WM_KILLFOCUS => {
                // Avoid nested destruction when the window loses focus
                // during normal mouse-up teardown.
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                return 0;
            }
            WM_RBUTTONDOWN | WM_DISPLAYCHANGE | WM_TIMER | WM_CLOSE => {
                DestroyWindow(hwnd);
                return 0;
            }
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                DestroyWindow(hwnd);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut window = RECT::default();
                GetWindowRect(hwnd, &mut window);
                let d = DRAG.get();
                let brush = GetStockObject(DC_BRUSH) as HBRUSH;
                SetDCBrushColor(dc, 0x15110e);
                FillRect(dc, &ps.rcPaint, brush);
                SCREENS.with(|screens| {
                    for &(id, m) in screens {
                        let mut r = RECT::default();
                        if IntersectRect(&mut r, &m, &d.area) == 0 {
                            continue;
                        }
                        let valid = part(id, m, d.area).is_some();
                        OffsetRect(&mut r, -window.left, -window.top);
                        SetDCBrushColor(dc, 0xace8f5);
                        FillRect(dc, &r, brush);
                        SetDCBrushColor(dc, if !valid { 0x3535ff } else { 0x00beff });
                        for _ in 0..4 {
                            FrameRect(dc, &r, brush);
                            InflateRect(&mut r, -1, -1);
                        }
                    }
                });
                let mut band = if d.monitor.right > d.monitor.left {
                    d.monitor
                } else {
                    RECT {
                        left: 0,
                        top: 0,
                        right: GetSystemMetrics(SM_CXSCREEN),
                        bottom: 0,
                    }
                };
                OffsetRect(&mut band, -window.left, -window.top);
                band.top += 36;
                band.bottom = band.top + 48;
                let middle = (band.left + band.right) / 2;
                band.left = middle - 238;
                band.right = middle + 238;
                SetDCBrushColor(dc, 0x000000);
                FillRect(dc, &band, brush);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0xffffff);
                let label = if d.small {
                    "每屏至少 96 × 96，红色部分不计入".to_owned()
                } else if d.dragging {
                    format!(
                        "{} × {}",
                        d.area.right - d.area.left,
                        d.area.bottom - d.area.top
                    )
                } else {
                    "拖动划定活动范围，可跨屏".to_owned()
                };
                let mut text: Vec<u16> = format!("喵步     {label}      ·     Esc 或右键取消")
                    .encode_utf16()
                    .collect();
                DrawTextW(
                    dc,
                    text.as_mut_ptr(),
                    text.len() as i32,
                    &mut band,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                EndPaint(hwnd, &ps);
                return 0;
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, wp, lp)
    }
}
