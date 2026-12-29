// SPDX-License-Identifier: AGPL-3.0-only
//! A top-level Win32 frame with a WebView2 client. The thin, uncovered rim
//! belongs to Windows so dragging any edge uses the system sizing loop.
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
    sync::mpsc,
};
use webview2_com::{
    CoTaskMemPWSTR, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, WebMessageReceivedEventHandler,
};
use windows::{
    Win32::{
        Foundation as com,
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    },
    core::{HSTRING, Interface, PCWSTR, PWSTR},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::MARGINS, HiDpi::*, WindowsAndMessaging::*},
    },
    w,
};

pub(crate) const CLASS: *const u16 = w!("MiaoStep_Settings_WebView2");
const FINISH: u32 = WM_APP + 41;
const READY: u32 = WM_APP + 42;
const THEME: u32 = WM_APP + 43;
const CLOSE_TIMER: usize = 1;

thread_local! {
    static VIEW: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
    static DARK: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn activate() -> bool {
    unsafe {
        let hwnd = FindWindowW(CLASS, null());
        if hwnd.is_null() {
            return false;
        }
        if IsIconic(hwnd) != 0 {
            ShowWindowAsync(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        true
    }
}

fn environment() -> webview2_com::Result<ICoreWebView2Environment> {
    let path = super::panel_profile_dir().with_file_name("WebView2");
    let folder = HSTRING::from(path.as_os_str());
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, None, &handler)
                .map_err(Into::into)
        }),
        Box::new(move |hr, env| {
            hr?;
            let _ = tx.send(env);
            Ok(())
        }),
    )?;
    rx.try_recv()
        .ok()
        .flatten()
        .ok_or(webview2_com::Error::TaskCanceled)
}

fn attach(hwnd: HWND, url: &str) -> webview2_com::Result<ICoreWebView2Controller> {
    let env = environment()?;
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            env.CreateCoreWebView2Controller(com::HWND(hwnd), &handler)
                .map_err(Into::into)
        }),
        Box::new(move |hr, view| {
            hr?;
            let _ = tx.send(view);
            Ok(())
        }),
    )?;
    let controller = rx
        .try_recv()
        .ok()
        .flatten()
        .ok_or(webview2_com::Error::TaskCanceled)?;
    unsafe {
        let web = controller.CoreWebView2()?;
        let settings = web.Settings()?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings9>()?
            .SetIsNonClientRegionSupportEnabled(true)?;
        if let Ok(v) = controller.cast::<ICoreWebView2Controller4>() {
            v.SetAllowExternalDrop(false)?;
        }
        // Only the original loopback document can send window commands.
        let page = url.split('#').next().unwrap_or(url).to_owned();
        let allowed = page.clone();
        let mut cookie = 0;
        web.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let target = CoTaskMemPWSTR::from(uri).to_string();
                    if target.split('#').next() != Some(&allowed) {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            })),
            &mut cookie,
        )?;
        web.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut cookie,
        )?;
        web.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut source = PWSTR::null();
                args.Source(&mut source)?;
                if CoTaskMemPWSTR::from(source).to_string().split('#').next() != Some(&page) {
                    return Ok(());
                }
                let mut message = PWSTR::null();
                args.TryGetWebMessageAsString(&mut message)?;
                let (msg, param) = match CoTaskMemPWSTR::from(message).to_string().as_str() {
                    "ready" => (READY, 0),
                    "dark" => (THEME, 1),
                    "light" => (THEME, 0),
                    "minimize" => (WM_SYSCOMMAND, SC_MINIMIZE as usize),
                    "maximize" => (
                        WM_SYSCOMMAND,
                        if IsZoomed(hwnd) != 0 {
                            SC_RESTORE
                        } else {
                            SC_MAXIMIZE
                        } as usize,
                    ),
                    "close" => (FINISH, 0),
                    _ => return Ok(()),
                };
                PostMessageW(hwnd, msg, param, 0);
                Ok(())
            })),
            &mut cookie,
        )?;
        web.Navigate(&HSTRING::from(format!("{url}&host=win32")))?;
    }
    Ok(controller)
}

fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi.max(96) as i32 + 48) / 96
}

fn edge(x: i32, y: i32, width: i32, height: i32, rim: i32) -> u32 {
    match (x < rim, x >= width - rim, y < rim, y >= height - rim) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (_, _, _, true) => HTBOTTOM,
        _ => HTCLIENT,
    }
}

fn work_area(monitor: HMONITOR) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        GetMonitorInfoW(monitor, &mut info);
    }
    info.rcWork
}

// Keep the compositor's external shadow despite removing the standard
// caption. The system squares the corners again when maximized or snapped.
fn frame_effects(hwnd: HWND) {
    unsafe {
        let corners = DWMWCP_ROUND;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const corners).cast(),
            size_of_val(&corners) as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

fn layout(hwnd: HWND) {
    let Some(view) = VIEW.with_borrow(Clone::clone) else {
        return;
    };
    unsafe {
        let visible = IsIconic(hwnd) == 0;
        let _ = view.SetIsVisible(visible);
        if !visible {
            return;
        }
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        let max = IsZoomed(hwnd) != 0;
        let rim = if max { 0 } else { px(6, GetDpiForWindow(hwnd)) };
        let _ = view.SetBounds(com::RECT {
            left: rim,
            top: rim,
            right: r.right - rim,
            bottom: r.bottom - rim,
        });
        if let Ok(web) = view.CoreWebView2() {
            let _ = web.PostWebMessageAsString(if max {
                windows::core::w!("maximized")
            } else {
                windows::core::w!("restored")
            });
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // Keep WS_THICKFRAME and the native system commands but draw the
            // caption in the document. Maximize to the current work area.
            WM_NCCALCSIZE => {
                if wp != 0 && IsZoomed(hwnd) != 0 {
                    // Windows may extend the invisible resize borders past
                    // rcWork. Keep them out of the maximized WebView.
                    let rect = &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                    let work = work_area(MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST));
                    if work.right > work.left && work.bottom > work.top {
                        *rect = work;
                    }
                }
                return 0;
            }
            WM_DWMCOMPOSITIONCHANGED => {
                frame_effects(hwnd);
                return 0;
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lp as *mut MINMAXINFO);
                let mut monitor = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(
                    MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut monitor,
                ) != 0
                {
                    let w = monitor.rcWork;
                    let m = monitor.rcMonitor;
                    let dpi = GetDpiForWindow(hwnd);
                    info.ptMaxPosition = POINT {
                        x: w.left - m.left,
                        y: w.top - m.top,
                    };
                    info.ptMaxSize = POINT {
                        x: w.right - w.left,
                        y: w.bottom - w.top,
                    };
                    info.ptMinTrackSize = POINT {
                        x: px(720, dpi).min(w.right - w.left),
                        y: px(510, dpi).min(w.bottom - w.top),
                    };
                }
                return 0;
            }
            WM_NCHITTEST if IsZoomed(hwnd) == 0 => {
                let mut r = RECT::default();
                GetWindowRect(hwnd, &mut r);
                let x = lp as i16 as i32 - r.left;
                let y = (lp >> 16) as i16 as i32 - r.top;
                return edge(
                    x,
                    y,
                    r.right - r.left,
                    r.bottom - r.top,
                    px(6, GetDpiForWindow(hwnd)),
                ) as isize;
            }
            WM_ERASEBKGND => {
                let mut r = RECT::default();
                GetClientRect(hwnd, &mut r);
                let dc = wp as HDC;
                SetDCBrushColor(dc, if DARK.get() { 0x222525 } else { 0xeef1f1 });
                FillRect(dc, &r, GetStockObject(DC_BRUSH) as HBRUSH);
                return 1;
            }
            THEME => {
                DARK.set(wp != 0);
                InvalidateRect(hwnd, null(), 1);
                return 0;
            }
            WM_DPICHANGED => {
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                layout(hwnd);
                return 0;
            }
            WM_SIZE | READY => {
                layout(hwnd);
                return 0;
            }
            WM_MOVE => {
                if let Some(view) = VIEW.with_borrow(Clone::clone) {
                    let _ = view.NotifyParentWindowPositionChanged();
                }
            }
            WM_SETFOCUS => {
                if let Some(view) = VIEW.with_borrow(Clone::clone) {
                    let _ = view.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
            }
            WM_CLOSE => {
                // Alt+F4 and the system menu also flush the debounced edit.
                if let Some(view) = VIEW.with_borrow(Clone::clone)
                    && let Ok(web) = view.CoreWebView2()
                    && web
                        .PostWebMessageAsString(windows::core::w!("closing"))
                        .is_ok()
                {
                    SetTimer(hwnd, CLOSE_TIMER, 1500, None);
                    return 0;
                }
            }
            FINISH | WM_TIMER if msg == FINISH || wp == CLOSE_TIMER => {
                DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                if let Some(view) = VIEW.with_borrow_mut(Option::take) {
                    let _ = view.Close();
                    PostQuitMessage(0);
                }
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn create_frame() -> Result<HWND, String> {
    unsafe {
        let module = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpszClassName: CLASS,
            hInstance: module,
            lpfnWndProc: Some(procedure),
            hIcon: LoadIconW(module, 1usize as _),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let area = work_area(monitor);
        let mut dpi = 96;
        let mut dy = 96;
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let w = px(1232, dpi).min(area.right - area.left);
        let h = px(808, dpi).min(area.bottom - area.top);
        let hwnd = CreateWindowExW(
            0,
            CLASS,
            w!("喵步 MiaoStep"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            area.left + (area.right - area.left - w) / 2,
            area.top + (area.bottom - area.top - h) / 2,
            w,
            h,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        frame_effects(hwnd);
        Ok(hwnd)
    }
}

pub(super) fn run(url: &str) -> Result<(), String> {
    unsafe {
        let old_dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = (|| {
            let hwnd = create_frame()?;
            let view = match attach(hwnd, url) {
                Ok(v) => v,
                Err(e) => {
                    DestroyWindow(hwnd);
                    return Err(e.to_string());
                }
            };
            VIEW.set(Some(view));
            layout(hwnd);
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            let mut message = MSG::default();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            Ok(())
        })();
        CoUninitialize();
        if !old_dpi.is_null() {
            SetThreadDpiAwarenessContext(old_dpi);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_edges_resize_at_each_scale_and_leave_the_center_to_the_page() {
        for dpi in [96, 144, 192] {
            let margin = px(6, dpi);
            for (i, y) in [0, 300, 599].into_iter().enumerate() {
                for (j, x) in [0, 450, 899].into_iter().enumerate() {
                    let wanted = [
                        [HTTOPLEFT, HTTOP, HTTOPRIGHT],
                        [HTLEFT, HTCLIENT, HTRIGHT],
                        [HTBOTTOMLEFT, HTBOTTOM, HTBOTTOMRIGHT],
                    ];
                    assert_eq!(edge(x, y, 900, 600, margin), wanted[i][j]);
                }
            }
        }
    }
}
