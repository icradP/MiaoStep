// SPDX-License-Identifier: AGPL-3.0-only
//! Exercise the actual COM callbacks with a private hidden HWND and
//! an in-memory DROPFILES list. No clipboard, real path or DoDragDrop.
use super::*;
use windows_sys::{
    Win32::{
        Graphics::Gdi::ClientToScreen,
        System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        UI::{Shell::DROPFILES, WindowsAndMessaging::*},
    },
    w,
};

struct Hidden(HWND);
impl Hidden {
    fn new() -> Self {
        unsafe {
            let h = CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                860,
                600,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!h.is_null() && IsWindowVisible(h) == 0);
            Self(h)
        }
    }
    fn at(&self, x: i32, y: i32) -> POINTL {
        let mut p = POINT { x, y };
        assert_ne!(unsafe { ClientToScreen(self.0, &mut p) }, 0);
        POINTL { x: p.x, y: p.y }
    }
}
impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

#[repr(C)]
struct Source {
    table: &'static DataTable,
    queries: Cell<u32>,
    reads: Cell<u32>,
    supported: bool,
    medium: Cell<HGLOBAL>,
}
impl Source {
    fn new(supported: bool) -> Self {
        Self {
            table: &DATA,
            queries: Cell::new(0),
            reads: Cell::new(0),
            supported,
            medium: Cell::new(null_mut()),
        }
    }
    fn raw(&self) -> Object {
        std::ptr::from_ref(self).cast_mut().cast()
    }
    fn prepare(&self) -> HGLOBAL {
        let names: Vec<_> = "a\0二\0z\0\0".encode_utf16().collect();
        let start = size_of::<DROPFILES>();
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, start + 2 * names.len());
            assert!(!h.is_null());
            let p = GlobalLock(h);
            assert!(!p.is_null());
            p.cast::<DROPFILES>().write_unaligned(DROPFILES {
                pFiles: start as u32,
                fWide: 1,
                ..Default::default()
            });
            std::ptr::copy_nonoverlapping(names.as_ptr(), p.byte_add(start).cast(), names.len());
            GlobalUnlock(h);
            self.medium.set(h);
            h
        }
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        if !self.medium.get().is_null() {
            unsafe {
                GlobalFree(self.medium.get());
            }
        }
    }
}

static DATA: DataTable = DataTable {
    unknown: [0; 3],
    get: get_data,
    get_here: 0,
    query: query_format,
};
fn accepted(f: &Format) -> bool {
    f.format == CF_HDROP
        && f.medium == HGLOBAL_MEDIUM
        && f.device.is_null()
        && f.index == -1
        && f.aspect == 1
}
unsafe extern "system" fn query_format(data: Object, format: *const Format) -> i32 {
    let source = unsafe { &*data.cast::<Source>() };
    source.queries.set(source.queries.get() + 1);
    if source.supported && accepted(unsafe { &*format }) {
        S_OK
    } else {
        DV_E_FORMATETC
    }
}
unsafe extern "system" fn get_data(data: Object, format: *const Format, out: *mut Medium) -> i32 {
    let source = unsafe { &*data.cast::<Source>() };
    source.reads.set(source.reads.get() + 1);
    if !source.supported || source.medium.get().is_null() || !accepted(unsafe { &*format }) {
        return DV_E_FORMATETC;
    }
    unsafe {
        out.write(Medium {
            kind: HGLOBAL_MEDIUM,
            handle: source.medium.replace(null_mut()),
            release: null_mut(),
        });
    }
    S_OK
}

#[test]
fn shell_drop_counts_only_on_commit_and_releases_the_medium_and_registration() {
    let window = Hidden::new();
    let target = FileDrop::new(window.0).unwrap();
    let raw = target.0.as_ptr().cast();
    let source = Source::new(true);
    let at = window.at(180, 140);
    unsafe {
        let mut object = null_mut();
        for iid in [IID_IUnknown, IID_TARGET] {
            assert_eq!((TABLE.base.QueryInterface)(raw, &iid, &mut object), S_OK);
            assert_eq!(object, raw);
            (TABLE.base.Release)(object);
        }
        assert_eq!(
            (TABLE.base.QueryInterface)(raw, &GUID::default(), &mut object),
            E_NOINTERFACE
        );
        assert!(object.is_null());
        let mut effect = 7;
        assert_eq!((TABLE.enter)(raw, source.raw(), 1, at, &mut effect), S_OK);
        assert_eq!(effect, COPY);
        assert_eq!(source.queries.get(), 1);
        for x in 190..236 {
            assert_eq!((TABLE.over)(raw, 1, window.at(x, 155), &mut effect), S_OK);
            let state = target.feedback(Instant::now());
            assert_eq!(state.notice, Notice::Hover);
            assert_eq!(state.point.unwrap().x, x);
        }
        assert_eq!((source.queries.get(), source.reads.get()), (1, 0));
        let handle = source.prepare();
        assert_eq!((TABLE.drop)(raw, source.raw(), 0, at, &mut effect), S_OK);
        assert_eq!(effect, COPY);
        assert_eq!(source.reads.get(), 1);
        assert_eq!(GlobalSize(handle), 0);
        let done = target.feedback(Instant::now());
        assert_eq!(done.notice, Notice::Count(3));
        assert_eq!(done.point.unwrap().x, 180);
        assert!(done.notice.inline(false));
        assert!(!done.notice.inline(true));
        assert_eq!(
            target.feedback(Instant::now() + NOTICE_TIME).notice,
            Notice::Idle
        );
        assert_eq!(IsWindowVisible(window.0), 0);
        // Hold one test reference and verify that both the registration
        // and the app's original reference are released on return.
        retain(raw);
        drop(target);
        assert_eq!(release(raw), 0);
    }
    assert!(FileDrop::new(window.0).is_some());
}

#[test]
fn external_hover_has_no_paw_impact_and_finishes_its_tail_without_focus() {
    for hz in [30, 60, 120, 144] {
        for enabled in [true, false] {
            let dt = 1. / hz as f32;
            let mut motion = crate::motion::Motion::new();
            motion.settings.drag = enabled;
            motion.settings.drag_px = 40.;
            motion.settings.drag_tail = 2.;
            motion.settings.say_drag = "拖".into();
            motion.settings.say_click = "点".into();
            motion.set_dpi(192);
            for _ in 0..hz / 2 {
                let b = drag_buttons(&mut motion, 192);
                motion.context(false, false, 0, 0., 0.);
                motion.advance(dt, 2., 0., b, 0);
                assert_eq!(motion.is_dragging(), enabled);
                assert_eq!(motion.effects.impact, 0.);
                assert_eq!(motion.speech().map(|s| s.0), enabled.then_some("拖"));
            }
            let receipt = Feedback::finish(Notice::Count(3));
            assert!(receipt.notice.inline(false));
            assert!(!Notice::Idle.inline(false));
            motion.primary_offsets(None, Some(crate::pose::Vec2::ZERO));
            motion.advance(dt, 80., 0., 0, 0);
            assert!(!motion.is_dragging());
            for frame in 0..hz * 5 / 2 {
                motion.advance(dt, 0., 0., 0, 0);
                assert_eq!(motion.effects.impact, 0.);
                if frame < hz * 3 / 2 {
                    assert_eq!(motion.needs_clearance(), enabled);
                }
            }
            assert!(!motion.needs_clearance());
            assert!(motion.effects.drag < 0.01);
        }
    }
}

#[test]
fn inactive_hover_can_render_in_memory_without_a_popup() {
    use super::super::Dib;
    let surface = Dib::new(64, 64).unwrap();
    let sprite = Dib::new(20, 20).unwrap();
    surface.fill(super::super::rect(0, 0, 64, 64), 0x123456);
    sprite
        .blend_into(&surface, POINT { x: 15, y: 19 }, &[0xff123abc; 400])
        .unwrap();
    unsafe {
        windows_sys::Win32::Graphics::Gdi::GdiFlush();
        assert_eq!(*surface.bits.add(20 * 64 + 16) & 0xffffff, 0x123abc);
        // GDI accepts the fill color in COLORREF order, DIB pixels are BGRA.
        assert_eq!(*surface.bits.add(4 * 64 + 3) & 0xffffff, 0x563412);
    }
}

#[test]
fn shell_drop_respects_edit_tab_footer_cancellation_and_source_permissions() {
    let window = Hidden::new();
    let target = FileDrop::new(window.0).unwrap();
    let raw = target.0.as_ptr().cast();
    let (_, area, line, _) = layout(window.0);
    let at = window.at(area.left + 40, area.top + 30);
    let state = || target.feedback(Instant::now()).notice;
    let source = Source::new(true);
    let other = Source::new(false);
    let enter = |s: &Source, mut effect| {
        assert_eq!(
            unsafe { (TABLE.enter)(raw, s.raw(), 1, at, &mut effect) },
            S_OK
        );
        effect
    };
    assert_eq!(enter(&other, 7), 0);
    assert_eq!(state(), Notice::Idle);
    assert_eq!(enter(&source, 6), 0); // MOVE or LINK only
    assert_eq!(state(), Notice::Idle);
    for outside in [
        window.at(5, 5),
        window.at(150, area.bottom + 1),
        window.at(line.left + 2, line.top + 1),
        window.at(-2, area.top + 30),
    ] {
        let mut effect = enter(&source, 7);
        assert_eq!(state(), Notice::Hover);
        unsafe {
            assert_eq!((TABLE.over)(raw, 1, outside, &mut effect), S_OK);
            assert_eq!(effect, 0);
            assert_eq!(state(), Notice::Cancelled);
            effect = 7;
            assert_eq!((TABLE.over)(raw, 1, at, &mut effect), S_OK);
            assert_eq!(state(), Notice::Hover);
            assert_eq!(
                (TABLE.drop)(raw, source.raw(), 0, outside, &mut effect),
                S_OK
            );
            assert_eq!(effect, 0);
        }
    }
    assert_eq!(enter(&source, 1), COPY);
    assert_eq!(unsafe { (TABLE.leave)(raw) }, S_OK);
    assert_eq!(state(), Notice::Cancelled);
    assert_eq!((other.reads.get(), source.reads.get()), (0, 0));
    let mut effect = enter(&source, 1);
    assert_eq!(
        unsafe { (TABLE.drop)(raw, source.raw(), 0, at, &mut effect) },
        S_OK
    );
    assert_eq!(effect, 0);
    assert_eq!(state(), Notice::Failed);
    assert_eq!(source.reads.get(), 1);
}
