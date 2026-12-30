// SPDX-License-Identifier: AGPL-3.0-only
//! The system moves one cursor including both the tip and the pet.
//! Keep original stock glyphs separate from the animated handle we install.
use super::*;
use std::collections::HashMap;

struct Glyph {
    pixels: Vec<u32>,
    n: usize,
    hot: (i32, i32),
}
impl Glyph {
    // Render the original on two backgrounds to recover opacity for
    // legacy monochrome AND/XOR pointers as well as modern colour cursors.
    fn stock(id: u32) -> Option<Self> {
        unsafe {
            let cursor = LoadCursorW(null_mut(), id as usize as _);
            let mut info = ICONINFO::default();
            if cursor.is_null() || GetIconInfo(cursor, &mut info) == 0 {
                return None;
            }
            let mut bmp = BITMAP::default();
            let mono = info.hbmColor.is_null();
            let src = if mono { info.hbmMask } else { info.hbmColor };
            let read = GetObjectW(src, size_of::<BITMAP>() as i32, (&raw mut bmp).cast());
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask);
            }
            let w = bmp.bmWidth;
            let h = if mono { bmp.bmHeight / 2 } else { bmp.bmHeight };
            if read == 0 || !(1..=256).contains(&w) || !(1..=256).contains(&h) {
                return None;
            }
            let n = w.max(h) as usize;
            let surf = Surface::new(n).ok()?;
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let old = SelectObject(dc, surf.color);
            let render = |bg: u32| {
                let dst = std::slice::from_raw_parts_mut(surf.bits as *mut u32, n * n);
                dst.fill(bg);
                let ok = DrawIconEx(dc, 0, 0, cursor, w, h, 0, null_mut(), DI_NORMAL);
                GdiFlush();
                (ok != 0).then(|| dst.to_vec())
            };
            let black = render(0);
            let white = render(0xffffff);
            SelectObject(dc, old);
            DeleteDC(dc);
            let mut pixels = black?;
            for (px, light) in pixels.iter_mut().zip(white?) {
                let alpha = 255 - (light & 255).saturating_sub(*px & 255);
                *px = (*px & 0xffffff) | (alpha << 24);
            }
            Some(Self {
                pixels,
                n,
                hot: (info.xHotspot as i32, info.yHotspot as i32),
            })
        }
    }
    fn place(&self, dst: &mut [u32], n: usize, hot: (u32, u32)) {
        for (idx, &px) in self.pixels.iter().enumerate() {
            if px >> 24 == 0 {
                continue;
            }
            let x = (hot.0 as i32 + (idx % self.n) as i32 - self.hot.0) as usize;
            let y = (hot.1 as i32 + (idx / self.n) as i32 - self.hot.1) as usize;
            if x < n && y < n {
                let cell = &mut dst[y * n + x];
                *cell = crate::yarn::over(px, *cell);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Attached {
    stock: HashMap<u32, Glyph>,
    last: Vec<u32>,
    last_tip: Option<(u32, (u32, u32))>,
}
impl Attached {
    pub(super) fn invalidate(&mut self) {
        self.last_tip = None;
    }
}

impl CursorFrames {
    pub(super) fn present_attached(
        &mut self,
        sink: &mut impl CursorSink,
        id: u32,
        engine: &mut Engine,
        input: &crate::desktop::Input,
        frame: &crate::desktop::Frame,
        now: Instant,
    ) -> Result<(), String> {
        let n = frame.pixels as usize;
        if n == 0 || n > 256 {
            return Err("系统光标尺寸超限".into());
        }
        let unit = n as f32 / input.points;
        let axis = |v: f32| (-v * unit).round().clamp(0., n as f32 - 1.) as u32;
        let hot = (axis(frame.x), axis(frame.y));
        let mode = engine.scene.motion.settings.cursor.as_str();
        if mode != "yarn" {
            let side = marker_side((input.scale * 96.).round() as usize);
            let phase = self.clock.sample(id, now);
            let native = mode == "native" || mode == "dot" && id != OCR_NORMAL;
            if native
                && !self.attached.stock.contains_key(&id)
                && let Some(mark) = Glyph::stock(id)
            {
                self.attached.stock.insert(id, mark);
            }
            if let Some(art) = self.attached.stock.get(&id) {
                art.place(&mut engine.pixels, n, hot);
            } else {
                let mut pixels = glyph::pixels_at(side, id, mode, phase);
                if !native {
                    engine.lighting.marker.paint(&mut pixels, side, |x, y| {
                        crate::desktop::light::radial(x, y, side, side as f32 * 0.24)
                    });
                }
                let glyph = Glyph {
                    pixels,
                    n: side,
                    hot: ((side / 2) as i32, (side / 2) as i32),
                };
                glyph.place(&mut engine.pixels, n, hot);
            }
        }
        if sink.changed()
            && self.attached.last_tip == Some((id, hot))
            && self.attached.last == engine.pixels
        {
            return Ok(());
        }
        let cursor = self.make(&engine.pixels, n, hot)?;
        sink.set(cursor, id)?;
        self.attached.last_tip = Some((id, hot));
        self.attached.last.clone_from(&engine.pixels);
        Ok(())
    }
}
