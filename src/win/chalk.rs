// SPDX-License-Identifier: AGPL-3.0-only
//! A temporary input window receives the drag directly, including in a
//! separate settings process. Only the tray owns the pen and floor ink.
use super::*;
use crate::{
    controls::{CHALK, CLEAR_CHALK, UNDO_CHALK},
    desktop::chalk::{Chalk, HOT, PEN, TILE},
    pose::vec2,
};
use std::collections::BTreeMap;

pub(super) const MESSAGE: u32 = WM_APP + 24;
const INPUT: *const u16 = w!("MiaoStep_ChalkInput");

pub(crate) fn request(cmd: u32) -> Result<(), String> {
    unsafe {
        let tray = FindWindowW(CLASS, null());
        if tray.is_null() || PostMessageW(tray, MESSAGE, cmd as usize, 0) == 0 {
            return Err("请先启动喵步并显示小猫。".into());
        }
    }
    Ok(())
}

unsafe extern "system" fn procedure(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => HTCLIENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_SETCURSOR => {
            let tip = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as HCURSOR;
            if !tip.is_null() {
                unsafe {
                    SetCursor(tip);
                }
            }
            1
        }
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

#[derive(Default)]
pub(super) struct Pad {
    input: HWND,
    tip: HCURSOR,
    revision: u64,
    layers: BTreeMap<(i32, i32), (Pet, u64)>,
    dirty: bool,
}

impl Pad {
    fn open(&mut self) -> Result<(), String> {
        unsafe {
            let module = GetModuleHandleW(null());
            let class = WNDCLASSW {
                hInstance: module,
                lpszClassName: INPUT,
                lpfnWndProc: Some(procedure),
                hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(error());
            }
            let window = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                INPUT,
                w!("喵步 · 粉笔"),
                WS_POPUP,
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            if window.is_null() {
                return Err(error());
            }
            self.input = window;
            if SetLayeredWindowAttributes(window, 0, 1, LWA_ALPHA) == 0 {
                return Err(error());
            }
            ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    fn close(&mut self) {
        unsafe {
            if !self.input.is_null() {
                if GetCapture() == self.input {
                    ReleaseCapture();
                }
                DestroyWindow(self.input);
                self.input = null_mut();
            }
            if !self.tip.is_null() {
                if GetCursor() == self.tip {
                    SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
                }
                DestroyCursor(self.tip);
                self.tip = null_mut();
                self.revision = 0;
            }
        }
    }

    pub fn suspend(&mut self, c: &mut Chalk) {
        if c.active {
            c.command(CHALK);
        }
        self.close();
        self.layers.clear();
        self.dirty = !c.tiles.is_empty();
    }

    pub fn command(&mut self, c: &mut Chalk, cmd: u32) -> Result<(), String> {
        if !matches!(cmd, CHALK | UNDO_CHALK | CLEAR_CHALK) {
            return Ok(());
        }
        c.command(cmd);
        self.dirty = true;
        if c.active && self.input.is_null() {
            if let Err(err) = self.open() {
                c.command(CHALK);
                self.close();
                return Err(err);
            }
        } else if !c.active {
            self.close();
        }
        self.cursor(c)
    }

    fn cursor(&mut self, c: &Chalk) -> Result<(), String> {
        if !c.active || self.revision == c.pen_revision {
            return Ok(());
        }
        let tip = Surface::new(PEN)?.cursor(&c.pen, HOT)?;
        unsafe {
            SetWindowLongPtrW(self.input, GWLP_USERDATA, tip as isize);
            SetCursor(tip);
            if !self.tip.is_null() {
                DestroyCursor(self.tip);
            }
        }
        self.tip = tip;
        self.revision = c.pen_revision;
        Ok(())
    }

    pub fn event(&mut self, c: &mut Chalk, msg: &MSG) -> bool {
        if self.input.is_null() || msg.hwnd != self.input {
            return false;
        }
        let kind = match msg.message {
            WM_LBUTTONDOWN => {
                unsafe {
                    SetCapture(self.input);
                }
                1
            }
            WM_MOUSEMOVE => {
                if unsafe { GetCapture() } == self.input {
                    2
                } else {
                    0
                }
            }
            WM_LBUTTONUP => {
                unsafe {
                    ReleaseCapture();
                }
                3
            }
            WM_RBUTTONUP => {
                let _ = self.command(c, CHALK);
                return true;
            }
            _ => return false,
        };
        c.input(vec2(msg.pt.x as f32, msg.pt.y as f32), kind);
        self.dirty |= kind != 0;
        true
    }

    pub fn present(&mut self, c: &mut Chalk, overlays: &mut Overlays) -> Result<(), String> {
        if c.active && key_down(VK_ESCAPE) {
            self.command(c, CHALK)?;
        }
        self.cursor(c)?;
        if !self.dirty {
            return Ok(());
        }
        self.dirty = false;
        self.layers.retain(|key, _| c.tiles.contains_key(key));
        let below = overlays
            .toys
            .last()
            .filter(|p| p.0.visible)
            .map(|p| p.0.h)
            .or_else(|| overlays.main.as_ref().filter(|p| p.visible).map(|p| p.h));
        for (&(x, y), tile) in &c.tiles {
            let (layer, rev) = match self.layers.entry((x, y)) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => e.insert((Pet::new(TILE)?, 0)),
            };
            if *rev != tile.revision {
                layer.draw_layer(
                    POINT {
                        x: x * TILE as i32,
                        y: y * TILE as i32,
                    },
                    &tile.pixels,
                    TILE,
                    true,
                    below,
                )?;
                *rev = tile.revision;
            }
        }
        Ok(())
    }
}

impl Drop for Pad {
    fn drop(&mut self) {
        self.close();
    }
}
