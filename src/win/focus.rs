// SPDX-License-Identifier: AGPL-3.0-only
//! A single 96×54 read per occupied monitor feeds both light and gaze.
//! Coordinates already account for the desktop's active DPI scale.
use super::*;
use crate::desktop::{
    Pet as DesktopPet,
    focus::{CELLS, HEIGHT, WIDTH},
    layout::DisplayRect,
};

pub(super) fn observe(pet: &mut DesktopPet, scale: f32) {
    let monitor = |p: crate::pose::Vec2| {
        let pt = POINT {
            x: (p.x * scale).round() as i32,
            y: (p.y * scale).round() as i32,
        };
        unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) }
    };
    let gaze = pet.focus.wanted().map(monitor);
    let mut displays = Vec::new();
    for id in gaze
        .into_iter()
        .chain(pet.lighting.targets.iter().copied().map(monitor))
    {
        if !displays.contains(&id) {
            displays.push(id);
        }
    }
    pet.lighting.retain_occupied();
    for id in displays {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(id, &mut info) } == 0 {
            if Some(id) == gaze {
                pet.focus.access(false);
            }
            continue;
        }
        let r = info.rcMonitor;
        let rect = DisplayRect {
            left: r.left as f32 / scale,
            top: r.top as f32 / scale,
            right: r.right as f32 / scale,
            bottom: r.bottom as f32 / scale,
        };
        let light = pet.lighting.wants(rect);
        let mut colors = [0u32; CELLS];
        if !read_grid(r, &mut colors) {
            if Some(id) == gaze {
                pet.focus.access(false);
            }
            if light {
                pet.lighting.remove(rect, true);
            }
            continue;
        }
        if Some(id) == gaze {
            let mut grid = [0u8; CELLS];
            for (dst, &pixel) in grid.iter_mut().zip(&colors) {
                let [b, g, r, _] = pixel.to_le_bytes();
                *dst = ((29 * b as u32 + 150 * g as u32 + 77 * r as u32) >> 8) as u8;
            }
            pet.focus.sample(rect, &grid);
        }
        if light {
            pet.lighting.update(rect, &colors);
        }
    }
}

fn read_grid(rect: RECT, colors: &mut [u32; CELLS]) -> bool {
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
                    let data = std::slice::from_raw_parts(pixels.cast::<u32>(), CELLS);
                    colors.copy_from_slice(data);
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
