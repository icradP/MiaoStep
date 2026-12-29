// SPDX-License-Identifier: AGPL-3.0-only
//! Downsample only the seated cat's monitor, in the same logical units
//! used by the desktop engine on both sides of a mixed-DPI boundary.
use super::*;
use crate::desktop::{
    focus::{CELLS, Focus, HEIGHT, WIDTH},
    layout::DisplayRect,
};

pub(super) fn observe(focus: &mut Focus, scale: f32) {
    let Some(p) = focus.wanted() else {
        return;
    };
    let pt = POINT {
        x: (p.x * scale).round() as i32,
        y: (p.y * scale).round() as i32,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut info) };
    let rect = info.rcMonitor;
    let mut grid = [0u8; CELLS];
    if ok == 0 || !read_grid(rect, &mut grid) {
        focus.access(false);
        return;
    }
    focus.sample(
        DisplayRect {
            left: rect.left as f32 / scale,
            top: rect.top as f32 / scale,
            right: rect.right as f32 / scale,
            bottom: rect.bottom as f32 / scale,
        },
        &grid,
    );
}

fn read_grid(rect: RECT, grid: &mut [u8; CELLS]) -> bool {
    let (w, h) = (WIDTH as i32, HEIGHT as i32);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biBitCount: 32,
            biPlanes: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    // SRCCOPY omits the cursor and does not request layered windows.
    // The only bitmap we own is a top-down 96 by 54 DIB.
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return false;
        }
        let dc = CreateCompatibleDC(screen);
        if dc.is_null() {
            ReleaseDC(null_mut(), screen);
            return false;
        }
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        let mut ok = false;
        if !bitmap.is_null() {
            let old = SelectObject(dc, bitmap);
            if !old.is_null() && old as isize != -1 {
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, null_mut());
                ok = !pixels.is_null()
                    && StretchBlt(
                        dc,
                        0,
                        0,
                        w,
                        h,
                        screen,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SRCCOPY,
                    ) != 0
                    && GdiFlush() != 0;
                if ok {
                    let data = std::slice::from_raw_parts(pixels.cast::<u8>(), CELLS * 4);
                    for (dst, p) in grid.iter_mut().zip(data.chunks_exact(4)) {
                        *dst =
                            ((29 * p[0] as u32 + 150 * p[1] as u32 + 77 * p[2] as u32) >> 8) as u8;
                    }
                }
                SelectObject(dc, old);
            }
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        ok
    }
}
