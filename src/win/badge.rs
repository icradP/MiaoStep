// SPDX-License-Identifier: AGPL-3.0-only
//! Reserve the visible part of an application-owned drag cursor. These
//! bitmaps belong to GetIconInfo; never retain, draw or replace the original.
use super::*;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Insets {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
}
impl Insets {
    fn read(handle: HCURSOR) -> Option<Self> {
        let mut info = ICONINFO::default();
        if handle.is_null() || unsafe { GetIconInfo(handle, &mut info) } == 0 {
            return None;
        }
        let measured = Self::measure(&info);
        unsafe {
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask);
            }
        }
        measured
    }
    fn measure(info: &ICONINFO) -> Option<Self> {
        let mono = info.hbmColor.is_null();
        let image = if mono { info.hbmMask } else { info.hbmColor };
        let mut bmp = BITMAP::default();
        if image.is_null()
            || unsafe { GetObjectW(image, size_of::<BITMAP>() as i32, (&raw mut bmp).cast()) }
                != size_of::<BITMAP>() as i32
        {
            return None;
        }
        let w = bmp.bmWidth;
        // Monochrome icons keep AND and XOR masks stacked vertically.
        let h = if mono { bmp.bmHeight / 2 } else { bmp.bmHeight };
        if !(1..=512).contains(&w)
            || !(1..=512).contains(&h)
            || info.xHotspot >= w as u32
            || info.yHotspot >= h as u32
        {
            return None;
        }
        let fallback = Bounds {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let b = if !mono && bmp.bmBitsPixel == 32 {
            Self::alpha_bounds(image, w, h).unwrap_or(fallback)
        } else {
            fallback
        };
        let x = info.xHotspot as i32;
        let y = info.yHotspot as i32;
        Some(Self {
            left: (x - b.left).max(0),
            top: (y - b.top).max(0),
            right: (b.right - x).max(0),
            bottom: (b.bottom - y).max(0),
        })
    }
    fn alpha_bounds(image: HBITMAP, w: i32, h: i32) -> Option<Bounds> {
        let mut dib = BITMAPINFO::default();
        let head = &mut dib.bmiHeader;
        head.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        head.biWidth = w;
        head.biHeight = -h;
        head.biPlanes = 1;
        head.biBitCount = 32;
        let mut pixels = vec![0u32; (w * h) as usize];
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let got = GetDIBits(
                dc,
                image,
                0,
                h as u32,
                pixels.as_mut_ptr().cast(),
                &mut dib,
                DIB_RGB_COLORS,
            );
            DeleteDC(dc);
            if got != h {
                return None;
            }
        }
        // A zero-alpha color icon can use an old-style mask. Its entire
        // canvas needs to be protected, including the off-center hot spot.
        if !pixels.iter().any(|p| *p >> 24 != 0) {
            return None;
        }
        Some(Bounds::measure(&pixels, w as usize))
    }
}
#[derive(Default)]
pub(super) struct Badge {
    last: HCURSOR,
    pub(super) space: Insets,
}
impl Placement {
    // The playground knows from IDropTarget that the pointer belongs to a
    // file drag. Explorer can remain in the foreground. Reserve its copy
    // badge without querying the system pointer from this preview window.
    pub(crate) fn ole_preview(&mut self, hovering: bool, dpi: usize) {
        self.drag_feedback(hovering, None);
        if hovering {
            let px = |v: usize| (v * dpi).div_ceil(96) as i32;
            self.badge.space = Insets {
                left: px(2),
                top: px(2),
                right: px(21),
                bottom: px(31),
            };
        }
    }
    // OLE can retire its custom feedback several frames after button-up.
    // Keep the measured lane for the existing tail, but never infer a
    // drag from an arbitrary application cursor alone.
    pub(super) fn desktop_feedback(
        &mut self,
        motion: &crate::motion::Motion,
        custom: Option<HCURSOR>,
    ) {
        self.drag_feedback(motion.reserve_drag_feedback(custom.is_some()), custom);
    }
    // Inspect a new application cursor only while dragging and only when
    // the handle changes. During one drag keep room for both kinds of
    // feedback so tapping Ctrl to toggle copy never bumps the cat back.
    pub(crate) fn drag_feedback(&mut self, dragging: bool, custom: Option<HCURSOR>) {
        if !dragging {
            self.badge = Badge::default();
            return;
        }
        let key = custom.unwrap_or(null_mut());
        if self.badge.last == key {
            return;
        }
        self.badge.last = key;
        if let Some(b) = Insets::read(key) {
            let prev = &mut self.badge.space;
            prev.left = prev.left.max(b.left);
            prev.top = prev.top.max(b.top);
            prev.right = prev.right.max(b.right);
            prev.bottom = prev.bottom.max(b.bottom);
        }
    }
}
