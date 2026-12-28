// SPDX-License-Identifier: AGPL-3.0-only
//! Local interactive preview. This window only handles its own input messages.
//! No tray, guard, global hotkeys, raw input registration or system cursor changes.
mod filedrop;
mod input;
use crate::win::{Displays, Pacer, Placement, Raw, Screen, desktop, next_frame};
use filedrop::{FileDrop, Notice};
use input::{Keys, Route, Transfer};
use std::{
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    w,
};

const EDIT_ID: i32 = 42;
const EM_SETSEL: u32 = 0x00b1;
const EM_SETMARGINS: u32 = 0x00d3;
// Slot zero remembers EDIT focus. The three cursor slots borrow handles
// from CanvasCursor, and the final slot marks an active IME composition.
const MARK_SLOT: i32 = size_of::<isize>() as i32;
const HAND_SLOT: i32 = MARK_SLOT * 2;
const BEAM_SLOT: i32 = MARK_SLOT * 3;
const COMPOSING_SLOT: i32 = MARK_SLOT * 4;
const ENTRY_SLOT: i32 = MARK_SLOT * 5;
const WINDOW_EXTRA: i32 = MARK_SLOT * 6;

// C cycles the canvas only. The tab strip and native EDIT keep their own
// cursors and input behavior throughout the preview.
const POINTERS: [(u32, &str); 12] = [
    (OCR_NORMAL, "普通"),
    (OCR_SIZEWE, "水平调整"),
    (OCR_SIZENS, "垂直调整"),
    (OCR_SIZENWSE, "左上与右下"),
    (OCR_SIZENESW, "左下与右上"),
    (OCR_SIZEALL, "四向移动"),
    (OCR_NO, "禁止操作"),
    (OCR_HAND, "手形链接"),
    (OCR_CROSS, "准星"),
    (OCR_IBEAM, "文本 I 形"),
    (OCR_WAIT, "忙碌等待"),
    (OCR_APPSTARTING, "后台启动"),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Demo {
    index: usize,
    resume: usize,
}
impl Demo {
    fn cycle(&mut self, restore: bool) {
        self.resume = 0;
        self.index = if restore {
            0
        } else {
            (self.index + 1) % POINTERS.len()
        };
    }
    fn role(self, over_edit: bool) -> u32 {
        if over_edit {
            OCR_IBEAM
        } else {
            POINTERS[self.index].0
        }
    }
    fn loading(self) -> bool {
        matches!(self.role(false), OCR_WAIT | OCR_APPSTARTING)
    }
    fn toggle_wait(&mut self) {
        if self.loading() {
            self.index = std::mem::take(&mut self.resume);
        } else {
            self.resume = self.index;
            self.index = POINTERS.iter().position(|p| p.0 == OCR_WAIT).unwrap();
        }
    }
    fn help(
        self,
        editing: bool,
        current: usize,
        total: usize,
        compact: bool,
        cfg: &crate::settings::Settings,
    ) -> (String, String) {
        if editing {
            return (
                "输入中文或拖动选字    Ctrl + A 全选    Ctrl + C 复制".into(),
                "按 Tab 或点击空白处返回画布，恢复试玩快捷键".into(),
            );
        }
        let action = if self.loading() {
            "结束加载"
        } else {
            "模拟加载"
        };
        let tips = if compact {
            format!("L {action}   V 音量   R 重置   Tab 输入   Esc 退出")
        } else {
            format!("L {action}     V 音量反应     R 重置     Tab 输入文字     Esc 退出")
        };
        if self.index != 0 {
            let (id, name) = POINTERS[self.index];
            let active = match id {
                OCR_SIZEALL | OCR_SIZEWE | OCR_SIZENS | OCR_SIZENWSE | OCR_SIZENESW => {
                    cfg.resize_pose
                }
                OCR_NO => cfg.forbidden_pose,
                OCR_WAIT | OCR_APPSTARTING => cfg.loading,
                OCR_IBEAM => cfg.text,
                _ => true,
            };
            let note = if active { "" } else { "（动作已关）" };
            return (
                format!(
                    "指针 {}/{}   {name}{note}    C 下一种    Shift + C 还原",
                    self.index,
                    POINTERS.len() - 1
                ),
                tips,
            );
        }
        let guide = if compact && total > 3 {
            format!(
                "← → 换猫 {}/{}   1/2/3 直选   按住拖动   拖入文件只计数",
                current + 1,
                total
            )
        } else if compact {
            "1/2/3 换猫   拍爪与拖动   滚轮翻滚   拖入文件只计数".into()
        } else if total > 3 {
            format!(
                "← → 换猫  {}/{}    1 / 2 / 3 直选    长按拖动    滚轮翻滚    拖入文件只计数",
                current + 1,
                total
            )
        } else {
            "1 / 2 / 3 换猫    三键拍爪    长按拖动    滚轮翻滚    拖入文件只计数".into()
        };
        (guide, format!("C 切换指针    {tips}"))
    }
}

fn err() -> String {
    std::io::Error::last_os_error().to_string()
}
fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}
fn local(l: LPARAM) -> POINT {
    POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    }
}
fn dpi(h: HWND) -> i32 {
    unsafe { GetDpiForWindow(h).max(96) as i32 }
}
fn layout(h: HWND) -> (RECT, RECT, RECT, i32) {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(h, &mut r);
    }
    let d = dpi(h);
    let stage = rect(0, 54 * d / 96, r.right, r.bottom - 72 * d / 96);
    let y = stage.top + (stage.bottom - stage.top) * 3 / 4;
    let line = rect(
        r.right / 6,
        y - 15 * d / 96,
        r.right * 5 / 6,
        y + 15 * d / 96,
    );
    (r, stage, line, d)
}

fn neighbor(current: usize, total: usize, forward: bool) -> usize {
    if forward {
        (current + 1) % total
    } else {
        (current + total - 1) % total
    }
}

struct Tab {
    bounds: RECT,
    target: usize,
    arrow: Option<&'static str>,
}

// Drawing and hit testing use the same half-open rectangles, including the
// last partial group and widths that do not divide by three at the current DPI.
fn tabs(area: RECT, current: usize, total: usize) -> Vec<Tab> {
    let mut result = Vec::with_capacity(5);
    let first = current / 3 * 3;
    let count = (total - first).min(3) as i32;
    let pad = if total > 3 {
        area.top.min(area.right / 5)
    } else {
        0
    };
    let width = area.right - pad * 2;
    if pad > 0 {
        result.push(Tab {
            bounds: rect(0, 0, pad, area.top),
            target: neighbor(current, total, false),
            arrow: Some("←"),
        });
    }
    for i in 0..count {
        result.push(Tab {
            bounds: rect(
                pad + width * i / count,
                0,
                pad + width * (i + 1) / count,
                area.top,
            ),
            target: first + i as usize,
            arrow: None,
        });
    }
    if pad > 0 {
        result.push(Tab {
            bounds: rect(area.right - pad, 0, area.right, area.top),
            target: neighbor(current, total, true),
            arrow: Some("→"),
        });
    }
    result
}

fn client_cursor(h: HWND, p: POINT) -> Option<HCURSOR> {
    let (client, area, _, _) = layout(h);
    if !inside(client, p) {
        return None;
    }
    unsafe {
        let (slot, fallback) = if p.y < area.top {
            (HAND_SLOT, IDC_HAND)
        } else if inside(area, p) {
            (MARK_SLOT, IDC_ARROW)
        } else {
            return Some(LoadCursorW(null_mut(), IDC_ARROW));
        };
        let mark = GetWindowLongPtrW(h, slot) as HCURSOR;
        Some(if mark.is_null() {
            LoadCursorW(null_mut(), fallback)
        } else {
            mark
        })
    }
}

fn edit_cursor(parent: HWND, edit: HWND, w: WPARAM, l: LPARAM) -> Option<HCURSOR> {
    if w as HWND != edit || l as i16 as i32 != HTCLIENT as i32 {
        return None;
    }
    let beam = unsafe { GetWindowLongPtrW(parent, BEAM_SLOT) as HCURSOR };
    (!beam.is_null()).then_some(beam)
}

// Let EDIT keep its own IME, selection, cursor hiding and capture behavior.
// Override just the client pointer in ring mode; all other messages go on.
unsafe extern "system" fn edit_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_SETCURSOR
            && let Some(beam) = edit_cursor(GetParent(h), h, w, l)
        {
            SetCursor(beam);
            return 1;
        }
        // Composition messages may arrive synchronously, outside PeekMessage.
        // Store only the active flag, never the input or candidate text.
        if matches!(
            m,
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION | WM_KILLFOCUS
        ) {
            SetWindowLongPtrW(
                GetParent(h),
                COMPOSING_SLOT,
                (m == WM_IME_STARTCOMPOSITION) as isize,
            );
        }
        let previous = GetWindowLongPtrW(h, GWLP_USERDATA);
        if previous == 0 {
            return DefWindowProcW(h, m, w, l);
        }
        if m == WM_NCDESTROY {
            SetWindowLongPtrW(h, GWLP_WNDPROC, previous);
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
        }
        // SAFETY: This is the original GWLP_WNDPROC of this private EDIT.
        // It may be a Windows token and must go through CallWindowProcW.
        let original = std::mem::transmute::<isize, WNDPROC>(previous);
        CallWindowProcW(original, h, m, w, l)
    }
}

// Only own the handles created by preview_mark. A partially allocated set
// is also released if creating a later mark fails.
#[derive(Default)]
struct Marks {
    normal: HCURSOR,
    hand: HCURSOR,
    beam: HCURSOR,
}
impl Drop for Marks {
    fn drop(&mut self) {
        unsafe {
            for (mark, fallback) in [
                (self.normal, IDC_ARROW),
                (self.hand, IDC_HAND),
                (self.beam, IDC_IBEAM),
            ] {
                if !mark.is_null() {
                    if GetCursor() == mark {
                        SetCursor(LoadCursorW(null_mut(), fallback));
                    }
                    DestroyCursor(mark);
                }
            }
        }
    }
}

// During capture WM_SETCURSOR is suppressed. Only advance the mark if
// this canvas owns both the capture and the currently displayed cursor.
fn can_refresh(canvas: HWND, capture: HWND, active: HCURSOR, mark: HCURSOR) -> bool {
    capture.is_null() || (capture == canvas && !mark.is_null() && active == mark)
}

struct CanvasCursor {
    h: HWND,
    marks: Marks,
    style: Option<(&'static str, usize, u32)>,
    clock: crate::win::BusyClock,
    phase: u8,
}
impl CanvasCursor {
    fn new(h: HWND) -> Self {
        Self {
            h,
            marks: Marks::default(),
            style: None,
            clock: crate::win::BusyClock::default(),
            phase: 0,
        }
    }
    fn update(&mut self, mode: &str, dpi: i32, role: u32) -> Result<(), String> {
        let side = crate::win::marker_side(dpi as usize);
        let name = match mode {
            "ring" => "ring",
            "dot" => "dot",
            _ => "native",
        };
        let style = Some((name, side, role));
        let phase = self.clock.sample(
            if name == "ring" { role } else { OCR_NORMAL },
            Instant::now(),
        );
        if self.style != style {
            let mut next = Marks::default();
            if name == "ring" || (name == "dot" && role == OCR_NORMAL) {
                next.normal = crate::win::preview_mark_at(role, side, name, phase)?;
            }
            if name == "ring" {
                next.hand = crate::win::preview_mark(OCR_HAND, side, name)?;
                next.beam = crate::win::preview_mark(OCR_IBEAM, side, name)?;
            }
            self.replace(next, role);
            self.style = style;
            self.phase = phase;
        } else if self.phase != phase
            && unsafe { can_refresh(self.h, GetCapture(), GetCursor(), self.marks.normal) }
        {
            // Replace just the animated canvas mark. Keep the text field
            // and skin tabs' handles alive, even on a stationary pointer.
            let next = Marks {
                normal: crate::win::preview_mark_at(role, side, name, phase)?,
                hand: std::mem::take(&mut self.marks.hand),
                beam: std::mem::take(&mut self.marks.beam),
            };
            self.replace(next, role);
            self.phase = phase;
        }
        Ok(())
    }
    fn replace(&mut self, next: Marks, role: u32) {
        unsafe {
            // Keep the previous set alive until every borrowed slot has been
            // updated and any stationary pointer has been refreshed.
            let previous = std::mem::replace(&mut self.marks, next);
            if IsWindow(self.h) != 0 {
                // Stock cursors belong to Windows. Borrow the shared handle
                // in native mode and for non-arrow roles in dot mode.
                let canvas = if self.marks.normal.is_null() && role != OCR_NORMAL {
                    LoadCursorW(null_mut(), role as usize as _)
                } else {
                    self.marks.normal
                };
                SetWindowLongPtrW(self.h, MARK_SLOT, canvas as isize);
                SetWindowLongPtrW(self.h, HAND_SLOT, self.marks.hand as isize);
                SetWindowLongPtrW(self.h, BEAM_SLOT, self.marks.beam as isize);
                let mut p = POINT::default();
                let capture = GetCapture();
                if !capture.is_null() {
                    if !canvas.is_null()
                        && can_refresh(self.h, capture, GetCursor(), previous.normal)
                    {
                        // Transfer before the old private handle is destroyed.
                        SetCursor(canvas);
                    }
                } else if IsWindowVisible(self.h) != 0 && GetCursorPos(&mut p) != 0 {
                    let target = WindowFromPoint(p);
                    let mut client = RECT::default();
                    if !target.is_null()
                        && (target == self.h || target == GetDlgItem(self.h, EDIT_ID))
                        && ScreenToClient(target, &mut p) != 0
                        && GetClientRect(target, &mut client) != 0
                        && inside(client, p)
                    {
                        SendMessageW(target, WM_SETCURSOR, target as WPARAM, HTCLIENT as LPARAM);
                    }
                }
            }
        }
    }
}
impl Drop for CanvasCursor {
    fn drop(&mut self) {
        if self.style.is_some() {
            self.replace(Marks::default(), OCR_NORMAL);
        }
    }
}

fn hide_sprite(h: HWND) {
    unsafe {
        for slot in [GWLP_USERDATA, ENTRY_SLOT] {
            let sprite = GetWindowLongPtrW(h, slot) as HWND;
            if !sprite.is_null() && IsWindowVisible(sprite) != 0 {
                ShowWindow(sprite, SW_HIDE);
            }
        }
    }
}

static MODAL_PAINTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                if !dc.is_null() {
                    let (r, area, line, _) = layout(h);
                    SetDCBrushColor(dc, 0xffffff);
                    FillRect(dc, &r, GetStockObject(DC_BRUSH));
                    SetDCBrushColor(dc, 0xf4f1ed);
                    FillRect(dc, &area, GetStockObject(DC_BRUSH));
                    let edit = GetDlgItem(h, EDIT_ID);
                    if !edit.is_null() {
                        SetWindowPos(
                            edit,
                            null_mut(),
                            line.left,
                            line.top,
                            line.right - line.left,
                            line.bottom - line.top,
                            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
                        );
                    }
                }
                EndPaint(h, &ps);
                MODAL_PAINTED.store(true, std::sync::atomic::Ordering::Release);
                0
            }
            WM_ACTIVATE => {
                let edit = GetDlgItem(h, EDIT_ID);
                let active = w as u16 as u32 != WA_INACTIVE;
                if !active {
                    hide_sprite(h);
                    SetWindowLongPtrW(h, 0, (!edit.is_null() && GetFocus() == edit) as isize);
                }
                let result = DefWindowProcW(h, m, w, l);
                if active && !edit.is_null() && GetWindowLongPtrW(h, 0) != 0 {
                    SetFocus(edit);
                }
                result
            }
            WM_ENTERSIZEMOVE | WM_ENTERMENULOOP | WM_WINDOWPOSCHANGING => {
                hide_sprite(h);
                DefWindowProcW(h, m, w, l)
            }
            // Leave the pump first so the OLE target can be revoked while
            // its HWND is still alive. run() destroys the window afterwards.
            WM_CLOSE => {
                PostQuitMessage(0);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(l as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: 528 * dpi(h) / 96,
                    y: 400 * dpi(h) / 96,
                };
                0
            }
            WM_DPICHANGED => {
                let r = *(l as *const RECT);
                SetWindowPos(
                    h,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                0
            }
            WM_SETCURSOR if w as HWND != h => 0,
            WM_SETCURSOR if w as HWND == h && l as i16 as i32 == HTCLIENT as i32 => {
                let mut p = POINT::default();
                if GetCursorPos(&mut p) != 0
                    && ScreenToClient(h, &mut p) != 0
                    && let Some(mark) = client_cursor(h, p)
                {
                    SetCursor(mark);
                    1
                } else {
                    DefWindowProcW(h, m, w, l)
                }
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

/// The native Unicode edit owns text, IME, caret, selection, and capture.
/// Keep its HWND and font across frames to preserve composition and selection.
struct Field {
    h: HWND,
    font: HFONT,
    dpi: i32,
    bounds: [i32; 4],
}
impl Field {
    fn new(parent: HWND) -> Result<Self, String> {
        unsafe {
            let h = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                w!("在这里输入中文，或拖动选中这段文字。"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                1,
                1,
                parent,
                EDIT_ID as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if h.is_null() {
                return Err(err());
            }
            let mut edit = Self {
                h,
                font: null_mut(),
                dpi: 0,
                bounds: [0; 4],
            };
            // Subclass only this thread's new EDIT via User32. Preview does
            // not require the common-controls v6 activation context.
            let previous = SetWindowLongPtrW(h, GWLP_WNDPROC, edit_proc as *const () as isize);
            if previous == 0 {
                return Err("无法初始化试玩窗口的文本指针。".into());
            }
            SetWindowLongPtrW(h, GWLP_USERDATA, previous);
            let (_, _, line, d) = layout(parent);
            edit.fit(line, d)?;
            Ok(edit)
        }
    }
    fn fit(&mut self, line: RECT, d: i32) -> Result<(), String> {
        let bounds = [line.left, line.top, line.right, line.bottom];
        if self.bounds == bounds && self.dpi == d {
            return Ok(());
        }
        unsafe {
            if self.dpi != d {
                let font = CreateFontW(
                    -16 * d / 96,
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    w!("Microsoft YaHei UI"),
                );
                if font.is_null() {
                    return Err(err());
                }
                SendMessageW(self.h, WM_SETFONT, font as WPARAM, 0);
                if !self.font.is_null() {
                    DeleteObject(self.font);
                }
                self.font = font;
                self.dpi = d;
                let pad = (8 * d / 96) as isize;
                SendMessageW(self.h, EM_SETMARGINS, 3, pad | (pad << 16));
            }
            if SetWindowPos(
                self.h,
                null_mut(),
                line.left,
                line.top,
                line.right - line.left,
                line.bottom - line.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
            ) == 0
            {
                return Err(err());
            }
            self.bounds = bounds;
        }
        Ok(())
    }
}
impl Drop for Field {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.h) != 0 {
                DestroyWindow(self.h);
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
    }
}

// An owned, non-topmost sprite avoids painting across the child EDIT. Even
// when text avoidance is disabled the pet can pass over the field without
// clipping, intercepting clicks, or redrawing the caret from a back buffer.
fn create_sprite(parent: HWND, slot: i32) -> Result<HWND, String> {
    unsafe {
        let sprite = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            parent,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if sprite.is_null() {
            return Err(err());
        }
        SetWindowLongPtrW(parent, slot, sprite as isize);
        Ok(sprite)
    }
}

// The GDI back buffer also stores a premultiplied sprite. Binding restoration
// is paired with each DC, including window-size or monitor-DPI changes.
struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}
impl Dib {
    fn new(w: i32, h: i32) -> Result<Self, String> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(err());
            }
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() {
                let e = err();
                DeleteDC(dc);
                return Err(e);
            }
            let old = SelectObject(dc, bmp);
            if old.is_null() || old as isize == -1 {
                let e = err();
                DeleteObject(bmp);
                DeleteDC(dc);
                return Err(e);
            }
            Ok(Self {
                dc,
                bmp,
                old,
                bits: bits.cast(),
                w,
                h,
            })
        }
    }
    fn fit(&mut self, w: i32, h: i32) -> Result<(), String> {
        if self.w != w || self.h != h {
            *self = Self::new(w, h)?;
        }
        Ok(())
    }
    fn fill(&self, r: RECT, color: u32) {
        unsafe {
            SetDCBrushColor(self.dc, color);
            FillRect(self.dc, &r, GetStockObject(DC_BRUSH));
        }
    }
    fn label_font(height: i32, bold: bool) -> HFONT {
        unsafe {
            CreateFontW(
                -height,
                0,
                0,
                0,
                if bold { 600 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                w!("Microsoft YaHei UI"),
            )
        }
    }
    fn label(&self, r: RECT, text: &str, height: i32, bold: bool, color: u32) {
        let mut place = r;
        let buf: Vec<_> = text.encode_utf16().collect();
        unsafe {
            let font = Self::label_font(height, bold);
            let old = SelectObject(self.dc, font);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                buf.as_ptr(),
                buf.len() as i32,
                &mut place,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(self.dc, old);
            DeleteObject(font);
        }
    }
    fn upload(&self, pix: &[u32]) -> Result<BLENDFUNCTION, String> {
        if pix.len() != self.w as usize * self.h as usize {
            return Err("预览尺寸不一致".into());
        }
        unsafe { std::ptr::copy_nonoverlapping(pix.as_ptr(), self.bits, pix.len()) };
        Ok(BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        })
    }
    // Explorer keeps the foreground during a drop. Composite into our own
    // client bitmap without raising the sprite or activating the playground.
    fn blend_into(&self, image: &Dib, at: POINT, pix: &[u32]) -> Result<(), String> {
        let blend = self.upload(pix)?;
        let ok = unsafe {
            GdiAlphaBlend(
                image.dc, at.x, at.y, self.w, self.h, self.dc, 0, 0, self.w, self.h, blend,
            )
        };
        if ok == 0 { Err(err()) } else { Ok(()) }
    }
    fn present(&self, popup: HWND, parent: HWND, mut at: POINT, pix: &[u32]) -> Result<(), String> {
        let blend = self.upload(pix)?;
        unsafe {
            if ClientToScreen(parent, &mut at) == 0 {
                return Err(err());
            }
            if UpdateLayeredWindow(
                popup,
                null_mut(),
                &at,
                &SIZE {
                    cx: self.w,
                    cy: self.h,
                },
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                return Err(err());
            }
            if IsWindowVisible(popup) == 0 && GetForegroundWindow() == parent {
                ShowWindow(popup, SW_SHOWNOACTIVATE);
            }
        }
        Ok(())
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

// OLE feedback and foreground reactivation can force an early draw. Use
// that draw as the new origin, not a future idle or background deadline.
fn draw_deadline(due: Instant, tick: Instant, notice: bool, resumed: bool) -> Option<Instant> {
    if notice || resumed {
        Some(tick)
    } else {
        (tick >= due).then_some(due)
    }
}

fn play(h: HWND) -> Result<(), String> {
    let files = FileDrop::new(h);
    let mut last_notice = Notice::Idle;
    let mut engine = desktop::live();
    let mut cursor = CanvasCursor::new(h);
    let mut field = Field::new(h)?;
    let popup = create_sprite(h, GWLP_USERDATA)?;
    let entry = create_sprite(h, ENTRY_SLOT)?;
    let clock = Pacer::new();
    let mut image = Dib::new(1, 1)?;
    let mut sprite = Dib::new(1, 1)?;
    let mut place = Placement::default();
    let mut pt = None::<POINT>;
    let mut prev = None::<POINT>;
    let mut now = Instant::now();
    let mut due = now;
    let mut background = false;
    let mut displays = Displays::default();
    let mut active_period = Duration::from_secs_f64(1. / 60.);
    let mut moved = now;
    let mut held = 0u8;
    let mut pending = Raw::default();
    let mut captured = 0;
    let mut local_input = false;
    let mut demo = Demo::default();
    let mut vol = 0;
    let mut chrome = None;
    unsafe {
        let mut msg = MSG::default();
        loop {
            for _ in 0..256 {
                if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
                    break;
                }
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                let in_edit = msg.hwnd == field.h;
                if !in_edit && msg.hwnd != h {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    continue;
                }
                let route = if msg.message == WM_KEYDOWN {
                    Keys {
                        edit: in_edit,
                        focus: GetFocus() == msg.hwnd,
                        ctrl: GetKeyState(VK_CONTROL as i32) < 0,
                        alt: GetKeyState(VK_MENU as i32) < 0,
                        composing: in_edit && GetWindowLongPtrW(h, COMPOSING_SLOT) != 0,
                        dragging: last_notice == Notice::Hover
                            || files.as_ref().is_some_and(|target| {
                                target.feedback(Instant::now()).notice == Notice::Hover
                            }),
                    }
                    .route(msg.wParam as u16, msg.lParam & (1 << 30) == 0)
                } else {
                    Route::Native
                };
                if matches!(route, Route::Tab | Route::Canvas) {
                    due = input::active_due(now, due, active_period, Instant::now());
                }
                match msg.message {
                    WM_PAINT if !in_edit => chrome = None,
                    WM_KEYDOWN if route == Route::Tab => {
                        SetFocus(if in_edit { h } else { field.h });
                        continue;
                    }
                    WM_KEYDOWN if route == Route::All => {
                        SendMessageW(field.h, EM_SETSEL, 0, -1);
                        continue;
                    }
                    WM_KEYDOWN if route == Route::Canvas => match msg.wParam as u16 {
                        0x1b => return Ok(()),
                        0x31..=0x33 => engine.scene.select(msg.wParam - 0x31),
                        key @ (VK_LEFT | VK_RIGHT) => {
                            engine.scene.select(neighbor(
                                engine.scene.current(),
                                engine.scene.cats.len(),
                                key == VK_RIGHT,
                            ));
                            continue;
                        }
                        0x43 if held == 0 => {
                            demo.cycle(GetKeyState(VK_SHIFT as i32) < 0);
                            moved = Instant::now();
                            continue;
                        }
                        0x4c => demo.toggle_wait(),
                        0x56 => vol = 1,
                        0x52 => {
                            let old = engine.scene.cats[engine.scene.current()].name.clone();
                            engine = desktop::live();
                            if let Some(i) =
                                engine.scene.cats.iter().position(|cat| cat.name == old)
                            {
                                engine.scene.select(i);
                            }
                            chrome = None;
                            demo = Demo::default();
                            vol = 0;
                            captured = 0;
                            local_input = false;
                            held = 0;
                            pending = Raw::default();
                            place = Placement::default();
                            engine.reset_tracking();
                            pt = None;
                            prev = None;
                            if GetCapture() == h {
                                ReleaseCapture();
                            }
                        }
                        _ => {}
                    },
                    WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                        let mut p = local(msg.lParam);
                        if ScreenToClient(h, &mut p) != 0 && inside(layout(h).1, p) {
                            pt = Some(p);
                            local_input = true;
                            let delta = (msg.wParam >> 16) as i16 as i32;
                            pending.scroll(if msg.message == WM_MOUSEWHEEL {
                                delta
                            } else {
                                -delta
                            });
                            due = input::active_due(now, due, active_period, Instant::now());
                        }
                    }
                    WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
                    | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK | WM_LBUTTONUP
                    | WM_RBUTTONUP | WM_MBUTTONUP => {
                        let mut p = local(msg.lParam);
                        if in_edit {
                            // The native control continues receiving moves
                            // outside its bounds while selecting text.
                            MapWindowPoints(field.h, h, &mut p, 1);
                        }
                        if msg.message == WM_MOUSEMOVE && held & 1 != 0 {
                            pending.primary_move(p);
                        }
                        let down = matches!(
                            msg.message,
                            WM_LBUTTONDOWN
                                | WM_RBUTTONDOWN
                                | WM_MBUTTONDOWN
                                | WM_LBUTTONDBLCLK
                                | WM_RBUTTONDBLCLK
                                | WM_MBUTTONDBLCLK
                        );
                        let mask = match msg.message {
                            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK => 1,
                            WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK => 2,
                            WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK => 4,
                            _ => 0,
                        };
                        let (_, area, _, _) = layout(h);
                        if !in_edit && down && GetFocus() != h {
                            SetFocus(h);
                        }
                        if !in_edit
                            && msg.message == WM_LBUTTONDOWN
                            && held == 0
                            && p.y >= 0
                            && p.y < area.top
                            && p.x >= 0
                            && p.x < area.right
                        {
                            if let Some(tab) =
                                tabs(area, engine.scene.current(), engine.scene.cats.len())
                                    .into_iter()
                                    .find(|tab| inside(tab.bounds, p))
                            {
                                engine.scene.select(tab.target);
                            }
                            continue;
                        }
                        let ok = inside(area, p);
                        if down && ok {
                            held |= mask;
                            captured &= !mask;
                            pending.edge(mask, 0);
                            if mask == 1 {
                                pending.primary_point(true, p);
                            }
                            pending.press_text(demo.role(in_edit) == OCR_IBEAM);
                            if !in_edit {
                                SetCapture(h);
                            }
                        }
                        if ok || held != 0 {
                            pt = Some(p);
                            local_input = true;
                            if moved.elapsed() >= Duration::from_secs(3) || mask != 0 {
                                due = input::active_due(now, due, active_period, Instant::now());
                            }
                        }
                        if !down && mask != 0 {
                            if mask & held & 1 != 0 {
                                pending.primary_point(false, p);
                            }
                            pending.edge(0, mask & held);
                            held &= !mask;
                            if held == 0 && GetCapture() == h {
                                ReleaseCapture();
                            }
                        }
                    }
                    _ => {}
                }
                // Observe native mouse messages without consuming them. The
                // Unicode message pair also handles IME and clipboard input.
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if IsWindow(h) == 0 {
                return Ok(());
            }
            let capture = GetCapture();
            let owns_capture = capture == h || capture == field.h;
            if input::lost_capture(captured, held, owns_capture) {
                held = 0;
                pending = Raw::default();
                engine.reset();
                prev = None;
            }
            captured = if capture == h {
                held
            } else if capture == field.h {
                held & 1
            } else {
                0
            };
            if !owns_capture {
                // EDIT need not capture secondary or middle buttons. Reconcile
                // only buttons seen here with this thread's queued key state.
                for (mask, key) in [(1, VK_LBUTTON), (2, VK_RBUTTON), (4, VK_MBUTTON)] {
                    if held & mask != 0 && GetKeyState(key as i32) >= 0 {
                        pending.edge(0, mask);
                        held &= !mask;
                    }
                }
            }
            let tick = Instant::now();
            let feedback = files
                .as_ref()
                .map(|target| target.feedback(tick))
                .unwrap_or_default();
            let hovering = feedback.notice == Notice::Hover;
            let notice_changed = feedback.notice != last_notice;
            let transfer = Transfer {
                last: last_notice,
                feedback,
            };
            let foreground = GetForegroundWindow() == h;
            let inline = feedback.notice.inline(foreground);
            if IsIconic(h) != 0 || (!foreground && !inline && !notice_changed) {
                hide_sprite(h);
                if capture == h || capture == field.h {
                    ReleaseCapture();
                }
                held = 0;
                captured = 0;
                local_input = false;
                pending = Raw::default();
                engine.reset();
                vol = 0;
                prev = None;
                chrome = None;
                place = Placement::default();
                engine.reset_tracking();
                now = Instant::now();
                background = true;
                due = now + Duration::from_millis(40);
                clock.wait(due)?;
                continue;
            }
            let resumed = std::mem::take(&mut background);
            let Some(anchor) = draw_deadline(due, tick, notice_changed, resumed) else {
                clock.wait(due)?;
                continue;
            };
            let dt = tick.duration_since(now).as_secs_f32().clamp(0.001, 0.08);
            now = tick;
            if notice_changed || resumed {
                moved = now;
                if hovering {
                    engine.reset();
                    engine.reset_tracking();
                    prev = None;
                }
                last_notice = feedback.notice;
            }
            if engine.poll_settings() {
                place = Placement::default();
                chrome = None;
                moved = now;
            }
            let (r, area, line, d) = layout(h);
            if MODAL_PAINTED.swap(false, std::sync::atomic::Ordering::AcqRel) {
                chrome = None;
            }
            if field.dpi > 0 && field.dpi != d {
                if let Some(p) = &mut pt {
                    p.x = p.x * d / field.dpi;
                    p.y = p.y * d / field.dpi;
                }
                prev = None;
            }
            if area.right < 32 || area.bottom - area.top < 32 {
                hide_sprite(h);
                prev = None;
                engine.reset_tracking();
                place = Placement::default();
                due = now + Duration::from_millis(40);
                continue;
            }
            field.fit(line, d)?;
            if !hovering && foreground {
                cursor.update(&engine.scene.motion.settings.cursor, d, demo.role(false))?;
            }
            let (w, b) = (r.right, r.bottom);
            let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let (short_edge, mon_interval) = displays
                .get(monitor, now)
                .map_or((1080., Duration::from_secs_f64(1. / 60.)), |disp| {
                    (disp.short_edge(), disp.interval)
                });
            let points = engine.canvas_points(short_edge, dt) as i32;
            let n = (points * 7 * d / (4 * 96))
                .min(384)
                .min(area.bottom - area.top - 16)
                .min(w - 16);
            let screen = Screen {
                rect: area,
                n: n as usize,
            };
            if let Some(point) = transfer.point(std::mem::take(&mut local_input)) {
                pt = Some(point);
            }
            let raw = pt.unwrap_or(POINT {
                x: w / 2,
                y: (area.top + area.bottom) / 2 + 24 * d / 96,
            });
            if hovering {
                held = 0;
                captured = 0;
            }
            // Keep EDIT capture and hit testing tied to the actual pointer.
            // Only the cat is constrained to the canvas during an outside drag.
            let selecting = held & 1 != 0 && GetCapture() == field.h;
            let role = (!inline).then(|| demo.role(inside(line, raw) || selecting));
            let text = role == Some(OCR_IBEAM);
            let loading = matches!(role, Some(OCR_WAIT | OCR_APPSTARTING));
            let p = POINT {
                x: raw.x.clamp(area.left, area.right - 1),
                y: raw.y.clamp(area.top, area.bottom - 1),
            };
            let old = prev.replace(p).unwrap_or(p);
            engine.scene.motion.set_dpi(d as usize);
            let (buttons, repressed, wheel, press_text) =
                transfer.sample(&mut engine.scene.motion, &mut pending, held, text, raw, d);
            if p.x != old.x || p.y != old.y || wheel != 0 || buttons != 0 || loading || vol != 0 {
                moved = now;
            }
            if repressed != 0 {
                engine.scene.motion.repress(repressed);
            }
            let mut input = screen.input(p, d as usize, engine.scene.current(), role, press_text);
            input.dt = dt;
            input.buttons = buttons;
            input.wheel = wheel;
            input.volume = std::mem::take(&mut vol);
            input.loading = u8::from(loading);
            let frame = engine.sample(input);
            let trail = desktop::portal_layer(&engine, p, &input);
            place.ole_preview(hovering, d as usize);
            let at = place.present(&engine, &screen, p, &input, &frame);
            let pixels = &engine.pixels;
            sprite.fit(n, n)?;
            // Only the sprite animates. Avoid a full-window copy, font
            // creation and text shaping on every mouse tick.
            let editing = GetFocus() == field.h;
            let ui = (
                w,
                b,
                d,
                engine.scene.current(),
                editing,
                demo,
                feedback.notice,
                inline,
            );
            let repaint = chrome != Some(ui);
            if repaint {
                image.fit(w, b)?;
                image.fill(r, 0xffffff);
                image.fill(area, 0xf4f1ed);
                for item in tabs(area, engine.scene.current(), engine.scene.cats.len()) {
                    let tab = item.bounds;
                    if let Some(arrow) = item.arrow {
                        image.fill(tab, 0xf5f7f7);
                        image.label(tab, arrow, 20 * d / 96, true, 0x654832);
                        continue;
                    }
                    let i = item.target;
                    let name = &engine.scene.cats[i].name;
                    let on = engine.scene.current() == i;
                    if on {
                        image.fill(tab, 0xd7f1ff);
                        image.fill(rect(tab.left, area.top - 3, tab.right, area.top), 0x24a0dc);
                    }
                    image.label(
                        tab,
                        &format!("{}    {name}", i + 1),
                        16 * d / 96,
                        on,
                        0x39312d,
                    );
                }
                let foot = area.bottom;
                let (guide, tip) = feedback.notice.help().unwrap_or_else(|| {
                    let (mut guide, tip) = demo.help(
                        editing,
                        engine.scene.current(),
                        engine.scene.cats.len(),
                        w < 640 * d / 96,
                        &engine.scene.motion.settings,
                    );
                    if files.is_none() {
                        guide = guide.replace("拖入文件只计数", "拖入不可用");
                    }
                    (guide, tip)
                });
                image.label(
                    rect(0, foot, w, foot + 38 * d / 96),
                    &guide,
                    14 * d / 96,
                    true,
                    0x463832,
                );
                image.label(
                    rect(0, foot + 33 * d / 96, w, b - 4 * d / 96),
                    &tip,
                    13 * d / 96,
                    false,
                    0x806f65,
                );
                chrome = Some(ui);
            }
            if inline {
                hide_sprite(h);
                image.fill(area, if hovering { 0xe6f4ef } else { 0xf4f1ed });
                let saved = SaveDC(image.dc);
                if saved == 0 {
                    return Err(err());
                }
                IntersectClipRect(image.dc, area.left, area.top, area.right, area.bottom);
                let result = (|| {
                    if let Some((from, tail)) = trail {
                        sprite.blend_into(&image, from, tail)?;
                    }
                    sprite.blend_into(&image, at, pixels)
                })();
                RestoreDC(image.dc, saved);
                result?;
            }
            if repaint || inline {
                let dc = GetDC(h);
                if dc.is_null() {
                    return Err(err());
                }
                let clip = if repaint { r } else { area };
                let ok = BitBlt(
                    dc,
                    0,
                    clip.top,
                    w,
                    clip.bottom - clip.top,
                    image.dc,
                    0,
                    clip.top,
                    SRCCOPY,
                );
                ReleaseDC(h, dc);
                if ok == 0 {
                    return Err(err());
                }
            }
            if !hovering && foreground {
                if let Some((from, tail)) = trail {
                    sprite.present(entry, h, from, tail)?;
                } else if IsWindowVisible(entry) != 0 {
                    ShowWindow(entry, SW_HIDE);
                }
                sprite.present(popup, h, at, pixels)?;
            }
            active_period = mon_interval.max(Duration::from_secs_f64(
                1. / f64::from(engine.scene.motion.settings.fps.clamp(30, 144)),
                ));
            let interval = active_period.max(frame.interval());
            due = next_frame(anchor, Instant::now(), interval);
        }
    }
}

pub fn run() -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(null());
        let class = w!("MiaoStep_Playground");
        let wc = WNDCLASSW {
            cbWndExtra: WINDOW_EXTRA,
            hInstance: inst,
            lpszClassName: class,
            lpfnWndProc: Some(proc),
            hIcon: LoadIconW(inst, 1usize as _),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(err());
        }
        let d = GetDpiForSystem().max(96) as i32;
        let h = CreateWindowExW(
            0,
            class,
            w!("MiaoStep · 窗口内试玩"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            (880 * d / 96).min(GetSystemMetrics(SM_CXSCREEN) * 9 / 10),
            (620 * d / 96).min(GetSystemMetrics(SM_CYSCREEN) * 9 / 10),
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        if h.is_null() {
            return Err(err());
        }
        ShowWindow(h, SW_SHOWNORMAL);
        let result = play(h);
        if IsWindow(h) != 0 {
            DestroyWindow(h);
        }
        UnregisterClassW(class, inst);
        result
    }
}

#[test]
fn forced_draws_cannot_stack_old_background_deadlines() {
    let start = Instant::now();
    for hz in [30., 60., 120., 144.] {
        let dt = Duration::from_secs_f64(1. / hz);
        for (notice, resumed) in [(false, true), (true, false), (true, true)] {
            let mut due = start + Duration::from_millis(40);
            for ms in 1..=40 {
                let tick = start + Duration::from_millis(ms);
                let anchor = draw_deadline(due, tick, notice, resumed).unwrap();
                due = next_frame(anchor, tick + Duration::from_micros(500), dt);
                assert_eq!(due, tick + dt);
            }
            assert!(draw_deadline(due, due - Duration::from_micros(1), false, false).is_none());
            assert_eq!(
                draw_deadline(due, due + Duration::from_millis(2), false, false),
                Some(due)
            );
        }
    }
}

#[test]
fn pointer_demo_held_busy_marker_tracks_the_desktop_clock() {
    use crate::win::BusyClock;
    let mut tokens = [0_u8; 3];
    let [canvas, mark, other] = tokens.each_mut().map(|b| std::ptr::from_mut(b).cast());
    assert!(can_refresh(canvas, null_mut(), other, mark));
    for (capture, active, owned) in [
        (other, mark, mark),              // EDIT owns selection
        (canvas, other, mark),            // another cursor took over
        (canvas, null_mut(), mark),       // hidden cursor
        (canvas, null_mut(), null_mut()), // no private mark
    ] {
        assert!(!can_refresh(canvas, capture, active, owned));
    }
    let start = Instant::now();
    for hz in [30, 60, 120, 144] {
        for role in [OCR_WAIT, OCR_APPSTARTING] {
            let mut clock = BusyClock::default();
            let mut displayed = 0;
            let mut missed = 0;
            // Hold across the first and subsequent revolutions.
            for frame in 0..2 * hz {
                let now = start + Duration::from_secs_f64(frame as f64 / hz as f64);
                let expected = clock.sample(role, now);
                if can_refresh(canvas, canvas, mark, mark) {
                    displayed = expected;
                }
                missed += usize::from(displayed != expected);
            }
            assert_eq!(missed, 0, "{hz} Hz");
        }
    }
}

#[test]
fn pointer_demo_cycles_every_role_and_gives_the_native_edit_priority() {
    let mut demo = Demo::default();
    let mut visited = std::collections::HashSet::new();
    for (id, _) in POINTERS {
        assert!(visited.insert(id));
        assert_eq!(demo.role(false), id);
        assert_eq!(demo.role(true), OCR_IBEAM);
        let mut copy = demo;
        if !copy.loading() {
            copy.toggle_wait();
            assert_eq!(copy.role(false), OCR_WAIT);
            assert_eq!(copy.role(true), OCR_IBEAM);
            copy.toggle_wait();
            assert_eq!(copy.role(false), id);
        }
        copy.cycle(true);
        assert_eq!(copy.role(false), OCR_NORMAL);
        demo.cycle(false);
    }
    assert_eq!(demo.role(false), OCR_NORMAL);
    assert_eq!(visited.len(), 12);
}

#[test]
fn pointer_help_fits_the_smallest_canvas_at_common_scalings() {
    let image = Dib::new(1, 1).unwrap();
    for d in [96, 120, 144, 168, 192, 240, 288] {
        for (height, bold) in [(14, true), (13, false)] {
            let font = Dib::label_font(height * d / 96, bold);
            assert!(!font.is_null());
            let old = unsafe { SelectObject(image.dc, font) };
            for active in [true, false] {
                let cfg = crate::settings::Settings {
                    resize_pose: active,
                    forbidden_pose: active,
                    loading: active,
                    text: active,
                    ..Default::default()
                };
                for (index, (_, name)) in POINTERS.into_iter().enumerate() {
                    let demo = Demo { index, resume: 0 };
                    for (editing, total) in [(false, 3), (false, 64), (true, 64)] {
                        for compact in [true, false] {
                            let (guide, tip) = demo.help(editing, total - 1, total, compact, &cfg);
                            if editing {
                                assert!(guide.contains("复制") && tip.contains("返回画布"));
                            } else if index == 0 {
                                assert!(tip.contains("C 切换指针"));
                            } else {
                                assert!(guide.contains(name));
                            }
                            let line = if bold { guide } else { tip };
                            let text: Vec<_> = line.encode_utf16().collect();
                            let mut dims = SIZE::default();
                            unsafe {
                                assert_ne!(
                                    GetTextExtentPoint32W(
                                        image.dc,
                                        text.as_ptr(),
                                        text.len() as i32,
                                        &mut dims,
                                    ),
                                    0
                                );
                            }
                            let limit = if compact { 480 } else { 612 } * d / 96;
                            assert!(dims.cx <= limit, "{line}: {} exceeds {limit}", dims.cx);
                        }
                    }
                }
            }
            unsafe {
                SelectObject(image.dc, old);
                DeleteObject(font);
            }
        }
    }
}

#[test]
fn every_imported_cat_has_a_tab_and_cycles_in_both_directions() {
    for total in 1..=64 {
        let mut current = 0;
        for expected in 0..total {
            assert_eq!(current, expected);
            let area = rect(0, 81, 911, 540);
            let strip = tabs(area, current, total);
            let mut edge = 0;
            for t in &strip {
                assert_eq!(t.bounds.left, edge);
                assert!(t.bounds.right > edge && t.target < total);
                edge = t.bounds.right;
            }
            assert_eq!(edge, area.right);
            assert!(
                strip
                    .iter()
                    .any(|t| t.target == current && t.arrow.is_none())
            );
            if total > 3 {
                assert_eq!(strip[0].target, neighbor(current, total, false));
                assert_eq!(strip.last().unwrap().target, neighbor(current, total, true));
            } else {
                assert_eq!(strip.len(), total);
            }
            let next = neighbor(current, total, true);
            assert_eq!(neighbor(next, total, false), current);
            current = next;
        }
        assert_eq!(current, 0);
    }
}

#[test]
fn hidden_canvas_changes_only_its_private_pointer() {
    unsafe {
        let inst = GetModuleHandleW(null());
        let class = w!("MiaoStep_PlaygroundCursorTest");
        let wc = WNDCLASSW {
            cbWndExtra: WINDOW_EXTRA,
            hInstance: inst,
            lpszClassName: class,
            lpfnWndProc: Some(DefWindowProcW),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let h = CreateWindowExW(
            0,
            class,
            null(),
            WS_POPUP,
            0,
            0,
            800,
            600,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        assert!(!h.is_null() && IsWindowVisible(h) == 0);
        let p = POINT { x: 250, y: 280 };
        let arrow = LoadCursorW(null_mut(), IDC_ARROW);
        let hand = LoadCursorW(null_mut(), IDC_HAND);
        let beam = LoadCursorW(null_mut(), IDC_IBEAM);
        let original = GetCursor();
        let field = Field::new(h).unwrap();
        assert_eq!(GetParent(field.h), h);
        assert_eq!(
            GetWindowLongPtrW(field.h, GWLP_WNDPROC),
            edit_proc as *const () as isize
        );
        assert_ne!(GetWindowLongPtrW(field.h, GWLP_USERDATA), 0);
        let tab = POINT { x: 24, y: 2 };
        let edit_hit = |code| edit_cursor(h, field.h, field.h as WPARAM, code);
        let mut cursor = CanvasCursor::new(h);
        assert_eq!(client_cursor(h, p), Some(arrow));
        assert_eq!(edit_hit(HTCLIENT as LPARAM), None);
        for (mode, dpi) in [
            ("ring", 96),
            ("ring", 144),
            ("dot", 144),
            ("native", 144),
            ("ring", 192),
        ] {
            let old = cursor.marks.normal;
            cursor.update(mode, dpi, OCR_NORMAL).unwrap();
            let mark = cursor.marks.normal;
            assert_ne!(mark, old);
            assert_eq!(
                client_cursor(h, p),
                Some(if mode == "native" { arrow } else { mark })
            );
            assert!(client_cursor(h, POINT { x: 5, y: -1 }).is_none());
            assert!(client_cursor(h, POINT { x: 800, y: 0 }).is_none());
            assert_eq!(client_cursor(h, POINT { x: 2, y: 599 }), Some(arrow));
            assert_eq!(edit_hit(HTBORDER as LPARAM), None);
            assert_eq!(
                edit_cursor(h, field.h, h as WPARAM, HTCLIENT as LPARAM),
                None
            );
            if mode == "ring" {
                let custom_hand = cursor.marks.hand;
                let custom_beam = cursor.marks.beam;
                assert_ne!(custom_hand, hand);
                assert_ne!(custom_beam, beam);
                assert_eq!(client_cursor(h, tab), Some(custom_hand));
                assert_eq!(edit_hit(HTCLIENT as LPARAM), Some(custom_beam));
                for private in [mark, custom_hand, custom_beam] {
                    let mut info = ICONINFO::default();
                    assert_ne!(GetIconInfo(private, &mut info), 0);
                    DeleteObject(info.hbmMask);
                    DeleteObject(info.hbmColor);
                    assert_eq!(info.fIcon, 0);
                    assert_eq!(info.xHotspot, 16 * dpi as u32 / 96);
                    assert_eq!(info.yHotspot, info.xHotspot);
                }
            } else {
                assert_eq!(client_cursor(h, tab), Some(hand));
                assert!(cursor.marks.hand.is_null() && cursor.marks.beam.is_null());
                assert_eq!(edit_hit(HTCLIENT as LPARAM), None);
            }
            SendMessageW(field.h, EM_SETSEL, 1, 4);
            cursor.update(mode, dpi, OCR_NORMAL).unwrap();
            assert_eq!(SendMessageW(field.h, 0x00b0, 0, 0), (4 << 16) | 1);
            assert_eq!(cursor.marks.normal, mark);
            assert_eq!(GetCursor(), original);
        }
        for mode in ["ring", "native", "dot"] {
            for (role, _) in POINTERS {
                cursor.update(mode, 144, role).unwrap();
                let actual = client_cursor(h, p).unwrap();
                assert!(!actual.is_null());
                if mode == "ring" || (mode == "dot" && role == OCR_NORMAL) {
                    assert_eq!(actual, cursor.marks.normal);
                } else {
                    assert!(cursor.marks.normal.is_null());
                    assert_eq!(actual, LoadCursorW(null_mut(), role as usize as _));
                }
                if mode == "ring" {
                    assert_eq!(client_cursor(h, tab), Some(cursor.marks.hand));
                    assert_eq!(edit_hit(HTCLIENT as LPARAM), Some(cursor.marks.beam));
                } else {
                    assert_eq!(client_cursor(h, tab), Some(hand));
                    assert_eq!(edit_hit(HTCLIENT as LPARAM), None);
                }
                assert_eq!(GetCursor(), original);
            }
        }
        drop(cursor);
        assert_eq!(client_cursor(h, p), Some(arrow));
        assert_eq!(client_cursor(h, tab), Some(hand));
        assert_eq!(edit_hit(HTCLIENT as LPARAM), None);
        assert_eq!(GetCursor(), original);
        drop(field);
        DestroyWindow(h);
        UnregisterClassW(class, inst);
    }
}

#[test]
fn hidden_edit_accepts_unicode_and_keeps_selection_on_resize() {
    unsafe {
        let parent = CreateWindowExW(
            0,
            w!("STATIC"),
            null(),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            860,
            600,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!parent.is_null());
        let mut field = Field::new(parent).unwrap();
        let popup = create_sprite(parent, GWLP_USERDATA).unwrap();
        let sprite = Dib::new(24, 24).unwrap();
        sprite
            .present(popup, parent, POINT { x: 15, y: 24 }, &[0u32; 24 * 24])
            .unwrap();
        assert_eq!(IsWindowVisible(popup), 0);
        let ex = GetWindowLongPtrW(popup, GWL_EXSTYLE) as u32;
        assert_ne!(ex & WS_EX_TRANSPARENT, 0);
        assert_ne!(ex & WS_EX_NOACTIVATE, 0);
        assert_eq!(ex & WS_EX_TOPMOST, 0);
        SendMessageW(field.h, EM_SETSEL, 0, -1);
        for ch in "喵步LVR123".encode_utf16() {
            SendMessageW(field.h, WM_CHAR, ch as WPARAM, 0);
        }
        let mut buf = [0u16; 32];
        let n = GetWindowTextW(field.h, buf.as_mut_ptr(), buf.len() as i32);
        assert_eq!(String::from_utf16_lossy(&buf[..n as usize]), "喵步LVR123");
        SendMessageW(field.h, EM_SETSEL, 0, 2);
        let line = rect(60, 400, 560, 434);
        field.fit(line, 120).unwrap();
        assert_eq!(SendMessageW(field.h, 0x00b0, 0, 0), 2 << 16);
        let mut p = POINT { x: -35, y: -48 };
        MapWindowPoints(field.h, parent, &mut p, 1);
        assert!(p.x < line.left && p.y < line.top);
        drop(field);
        DestroyWindow(parent);
        assert_eq!(IsWindow(popup), 0);
    }
}
