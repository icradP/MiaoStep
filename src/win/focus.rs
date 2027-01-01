// SPDX-License-Identifier: AGPL-3.0-only
//! One desktop reader shared by all sprites. A single in-flight job bounds
//! memory and guarantees that desktop presentation never waits on GDI.
use super::*;
use crate::desktop::{Pet as DesktopPet, focus, layout::DisplayRect, light};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

#[derive(Clone, Copy)]
struct Request {
    bounds: RECT,
    area: DisplayRect,
    gaze: bool,
    color: bool,
}

struct Reading {
    request: Request,
    pixels: Option<Vec<u32>>,
}

struct Worker {
    queue: SyncSender<Vec<Request>>,
    result: Receiver<Vec<Reading>>,
    pending: bool,
}

impl Worker {
    fn start() -> Option<Self> {
        let (queue, jobs) = mpsc::sync_channel::<Vec<Request>>(1);
        let (results, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("miaostep-display-grid".into())
            .spawn(move || {
                // All GDI objects belong exclusively to this worker and are
                // released on the same thread when the sender disconnects.
                let mut small: Option<SurfaceGrid> = None;
                let mut detailed: Option<SurfaceGrid> = None;
                while let Ok(requests) = jobs.recv() {
                    let mut batch = Vec::with_capacity(requests.len());
                    for r in requests {
                        let (slot, w, h) = if r.gaze {
                            (&mut detailed, focus::WIDTH, focus::HEIGHT)
                        } else {
                            (&mut small, light::W, light::H)
                        };
                        // A mode change can invalidate the cached DIB. Try
                        // a fresh surface on this worker before dropping the
                        // light and gaze for a whole sampling interval.
                        let mut pixels = slot.as_mut().and_then(|grid| grid.read(r.bounds));
                        if pixels.is_none() {
                            *slot = SurfaceGrid::new(w, h);
                            pixels = slot.as_mut().and_then(|grid| grid.read(r.bounds));
                            if pixels.is_none() {
                                *slot = None;
                            }
                        }
                        batch.push(Reading { request: r, pixels });
                    }
                    if results.send(batch).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            queue,
            result,
            pending: false,
        })
    }
}

#[derive(Default)]
pub(super) struct Sampler {
    worker: Option<Worker>,
    sent: Vec<(DisplayRect, bool, bool, Instant)>,
    next: Option<Instant>,
    scale: f32,
}

impl Sampler {
    pub(super) fn pause(&mut self) {
        self.worker = None;
        self.sent.clear();
        self.next = None;
    }

    pub(super) fn poll(&mut self, pet: &mut DesktopPet, scale: f32, now: Instant) {
        if self.scale != scale {
            self.pause();
            self.scale = scale;
        }
        let target = pet.focus.wanted();
        if target.is_none() && pet.lighting.targets.is_empty() {
            self.pause();
            return;
        }
        if let Some(worker) = &mut self.worker
            && worker.pending
        {
            match worker.result.try_recv() {
                Ok(batch) => {
                    worker.pending = false;
                    for sample in batch {
                        let req = sample.request;
                        let rect = req.area;
                        let gaze = req.gaze
                            && target.is_some_and(|p| {
                                p.x >= rect.left
                                    && p.x < rect.right
                                    && p.y >= rect.top
                                    && p.y < rect.bottom
                            });
                        let light = req.color && pet.lighting.wants(rect);
                        let Some(colors) = sample.pixels else {
                            if gaze {
                                pet.focus.access(false);
                            }
                            if light {
                                pet.lighting.remove(rect, true);
                            }
                            continue;
                        };
                        if gaze {
                            let mut grid = [0u8; focus::CELLS];
                            for (dst, &pixel) in grid.iter_mut().zip(&colors) {
                                let [b, g, r, _] = pixel.to_le_bytes();
                                *dst =
                                    ((29 * b as u32 + 150 * g as u32 + 77 * r as u32) >> 8) as u8;
                            }
                            pet.focus.sample(rect, &grid);
                        }
                        if light {
                            pet.lighting.update(rect, &colors);
                        }
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.pause(),
            }
        }
        if self.next.is_some_and(|time| now < time) {
            return;
        }
        // Refresh the occupied monitor list regularly, but only read a
        // display when that display's independent deadline has arrived.
        let monitor = |p: crate::pose::Vec2| {
            let pt = POINT {
                x: (p.x * scale).round() as i32,
                y: (p.y * scale).round() as i32,
            };
            unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) }
        };
        let gaze_id = target.map(monitor);
        let mut displays = Vec::new();
        for id in gaze_id
            .into_iter()
            .chain(pet.lighting.targets.iter().copied().map(monitor))
        {
            if !displays.contains(&id) {
                displays.push(id);
            }
        }
        pet.lighting.retain_occupied();
        let mut next = now + Duration::from_millis(100);
        let mut requests = Vec::new();
        let mut current = Vec::new();
        for id in displays {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(id, &mut info) } == 0 {
                if Some(id) == gaze_id {
                    pet.focus.access(false);
                }
                continue;
            }
            let bounds = info.rcMonitor;
            let area = DisplayRect {
                left: bounds.left as f32 / scale,
                top: bounds.top as f32 / scale,
                right: bounds.right as f32 / scale,
                bottom: bounds.bottom as f32 / scale,
            };
            let gaze = Some(id) == gaze_id;
            let rate = pet.lighting.rate(area);
            let color = rate > 0;
            if !gaze && !color {
                continue;
            }
            let interval = Duration::from_secs_f64(1. / if gaze { 5. } else { rate as f64 });
            let last = self
                .sent
                .iter()
                .find(|(a, g, c, _)| *a == area && *g == gaze && *c == color)
                .map(|v| v.3);
            let time = if let Some(previous) = last
                && now < previous + interval
            {
                previous
            } else {
                requests.push(Request {
                    bounds,
                    area,
                    gaze,
                    color,
                });
                now
            };
            current.push((area, gaze, color, time));
            next = next.min(time + interval);
        }
        self.sent = current;
        self.next = Some(next);
        if requests.is_empty() {
            return;
        }
        if self.worker.is_none() {
            self.worker = Worker::start();
        }
        if let Some(worker) = &mut self.worker
            && worker.queue.try_send(requests).is_ok()
        {
            worker.pending = true;
        } else {
            self.pause();
            if target.is_some() {
                pet.focus.access(false);
            }
            self.next = Some(now + Duration::from_secs(1));
        }
    }
}

// A reusable top-down DIB. SRCCOPY omits the cursor and does not request
// layered windows. Never materialize a full-resolution desktop bitmap.
struct SurfaceGrid {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pixels: *mut u32,
    w: i32,
    h: i32,
}

impl SurfaceGrid {
    fn new(w: usize, h: usize) -> Option<Self> {
        let (w, h) = (w as i32, h as i32);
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
        unsafe {
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(screen);
            ReleaseDC(null_mut(), screen);
            if dc.is_null() {
                return None;
            }
            let mut ptr = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
            if bitmap.is_null() || ptr.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            if old.is_null() || old as isize == -1 {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, null_mut());
            Some(Self {
                dc,
                bitmap,
                old,
                pixels: ptr.cast(),
                w,
                h,
            })
        }
    }

    fn read(&mut self, rect: RECT) -> Option<Vec<u32>> {
        unsafe {
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return None;
            }
            let ok = StretchBlt(
                self.dc,
                0,
                0,
                self.w,
                self.h,
                screen,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SRCCOPY,
            ) != 0
                && GdiFlush() != 0;
            ReleaseDC(null_mut(), screen);
            // GdiFlush completes the writes before copying just this grid.
            ok.then(|| std::slice::from_raw_parts(self.pixels, (self.w * self.h) as usize).to_vec())
        }
    }
}

impl Drop for SurfaceGrid {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
