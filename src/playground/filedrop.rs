// SPDX-License-Identifier: AGPL-3.0-only
//! An OLE drop target local to the playground's STA. QueryGetData asks
//! about the format only. On Drop, ask the shell for the item count once.
//! No path buffer, file I/O, clipboard access, or MOVE/LINK operation.
use super::{inside, layout};
use std::{
    cell::Cell,
    ffi::c_void,
    ptr::{NonNull, null, null_mut},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        System::Memory::GlobalSize,
        UI::{
            Shell::{DROPFILES, DragQueryFileW},
            WindowsAndMessaging::IsWindow,
        },
    },
    core::{GUID, IID_IUnknown, IUnknown_Vtbl},
};

type Object = *mut c_void;
const IID_TARGET: GUID = GUID::from_u128(0x00000122_0000_0000_c000_000000000046);
const COPY: u32 = 1;
const CF_HDROP: u16 = 15;
const HGLOBAL_MEDIUM: u32 = 1;
const NOTICE_TIME: Duration = Duration::from_secs(3);

// Minimal SDK layouts from objidl.h and oleidl.h. All STGMEDIUM union
// members are pointer-sized. We request only TYMED_HGLOBAL.
#[repr(C)]
struct Format {
    format: u16,
    device: Object,
    aspect: u32,
    index: i32,
    medium: u32,
}
const FILES: Format = Format {
    format: CF_HDROP,
    device: null_mut(),
    aspect: 1, // DVASPECT_CONTENT
    index: -1,
    medium: HGLOBAL_MEDIUM,
};
#[repr(C)]
#[derive(Default)]
struct Medium {
    kind: u32,
    handle: HGLOBAL,
    release: Object,
}
#[repr(C)]
struct DataTable {
    unknown: [usize; 3],
    get: unsafe extern "system" fn(Object, *const Format, *mut Medium) -> i32,
    get_here: usize,
    query: unsafe extern "system" fn(Object, *const Format) -> i32,
}
#[repr(C)]
struct TargetTable {
    base: IUnknown_Vtbl,
    enter: unsafe extern "system" fn(Object, Object, u32, POINTL, *mut u32) -> i32,
    over: unsafe extern "system" fn(Object, u32, POINTL, *mut u32) -> i32,
    leave: unsafe extern "system" fn(Object) -> i32,
    drop: unsafe extern "system" fn(Object, Object, u32, POINTL, *mut u32) -> i32,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn OleInitialize(reserved: *const c_void) -> i32;
    fn OleUninitialize();
    fn RegisterDragDrop(h: HWND, target: Object) -> i32;
    fn RevokeDragDrop(h: HWND) -> i32;
    fn ReleaseStgMedium(result: *mut Medium);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Notice {
    #[default]
    Idle,
    Hover,
    Cancelled,
    Count(u32),
    Failed,
}

impl Notice {
    // Explorer can keep focus after the drop. Let the pose settle into the
    // client bitmap for the full receipt time, longer than drag_tail's max.
    pub(super) fn inline(self, foreground: bool) -> bool {
        self == Self::Hover || (!foreground && self != Self::Idle)
    }

    pub(super) fn help(self) -> Option<(String, String)> {
        let lead = match self {
            Self::Idle => return None,
            Self::Hover => "松开鼠标查看数量    移出画布或按 Esc 取消".into(),
            Self::Cancelled => "已取消拖入".into(),
            Self::Count(n) => format!("已放下 {n} 项"),
            Self::Failed => "无法取得数量，请从文件夹重新拖入".into(),
        };
        Some((lead, "只计数，不打开、复制、移动或上传文件".into()))
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Feedback {
    pub(super) notice: Notice,
    pub(super) point: Option<POINT>,
    until: Option<Instant>,
}
impl Feedback {
    fn finish(notice: Notice) -> Self {
        Self {
            notice,
            point: None,
            until: Some(Instant::now() + NOTICE_TIME),
        }
    }
}

/// OLE recognizes a drag before it enters our window. Mark the threshold
/// as crossed on entry so the animation never inserts an artificial tap.
pub(super) fn drag_buttons(motion: &mut crate::motion::Motion, dpi: i32) -> u8 {
    if !motion.settings.drag {
        return 0;
    }
    if !motion.is_dragging() {
        let crossed = (motion.settings.drag_px + 1.) * dpi as f32 / 96.;
        motion.primary_offsets(Some(crate::pose::vec2(crossed, 0.)), None);
    }
    1
}

#[repr(C)]
struct Target {
    table: &'static TargetTable,
    refs: AtomicU32,
    h: HWND,
    supported: Cell<bool>,
    feedback: Cell<Feedback>,
}
impl Target {
    fn cancel(&self) {
        if self.feedback.get().notice == Notice::Hover {
            self.feedback.set(Feedback::finish(Notice::Cancelled));
        }
    }
    fn canvas(&self, p: POINTL) -> Option<POINT> {
        let mut local = POINT { x: p.x, y: p.y };
        if unsafe { ScreenToClient(self.h, &mut local) } == 0 {
            return None;
        }
        let (_, area, edit, _) = layout(self.h);
        (inside(area, local) && !inside(edit, local)).then_some(local)
    }
}

static TABLE: TargetTable = TargetTable {
    base: IUnknown_Vtbl {
        QueryInterface: query,
        AddRef: retain,
        Release: release,
    },
    enter,
    over,
    leave,
    drop: receive,
};

unsafe extern "system" fn query(this: Object, id: *const GUID, out: *mut Object) -> i32 {
    unsafe {
        if out.is_null() || id.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        let equal = |g: GUID| {
            (*id).data1 == g.data1
                && (*id).data2 == g.data2
                && (*id).data3 == g.data3
                && (*id).data4 == g.data4
        };
        if !equal(IID_IUnknown) && !equal(IID_TARGET) {
            return E_NOINTERFACE;
        }
        retain(this);
        *out = this;
        S_OK
    }
}
unsafe extern "system" fn retain(this: Object) -> u32 {
    unsafe {
        (*this.cast::<Target>())
            .refs
            .fetch_add(1, Ordering::Relaxed)
            + 1
    }
}
unsafe extern "system" fn release(this: Object) -> u32 {
    unsafe {
        let ptr = this.cast::<Target>();
        let remaining = (*ptr).refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if remaining == 0 {
            drop(Box::from_raw(ptr));
        }
        remaining
    }
}

unsafe extern "system" fn enter(
    this: Object,
    data: Object,
    keys: u32,
    p: POINTL,
    effect: *mut u32,
) -> i32 {
    unsafe {
        let target = &*this.cast::<Target>();
        let files =
            !data.is_null() && ((**data.cast::<*const DataTable>()).query)(data, &FILES) == S_OK;
        target.supported.set(files);
        over(this, keys, p, effect)
    }
}
unsafe extern "system" fn over(this: Object, _: u32, p: POINTL, effect: *mut u32) -> i32 {
    unsafe {
        let Some(effect) = effect.as_mut() else {
            return E_POINTER;
        };
        let target = &*this.cast::<Target>();
        if target.supported.get()
            && *effect & COPY != 0
            && let Some(point) = target.canvas(p)
        {
            target.feedback.set(Feedback {
                notice: Notice::Hover,
                point: Some(point),
                until: None,
            });
            *effect = COPY;
        } else {
            target.cancel();
            *effect = 0;
        }
        S_OK
    }
}
unsafe extern "system" fn leave(this: Object) -> i32 {
    let target = unsafe { &*this.cast::<Target>() };
    target.supported.set(false);
    target.cancel();
    S_OK
}
unsafe extern "system" fn receive(
    this: Object,
    data: Object,
    _: u32,
    p: POINTL,
    effect: *mut u32,
) -> i32 {
    unsafe {
        let Some(effect) = effect.as_mut() else {
            return E_POINTER;
        };
        let target = &*this.cast::<Target>();
        let allowed = *effect & COPY != 0;
        *effect = 0;
        let point = target.canvas(p);
        if !target.supported.replace(false) || !allowed || data.is_null() || point.is_none() {
            target.cancel();
            return S_OK;
        }
        let mut medium = Medium::default();
        let mut count = 0;
        if ((**data.cast::<*const DataTable>()).get)(data, &FILES, &mut medium) == S_OK {
            if medium.kind == HGLOBAL_MEDIUM
                && !medium.handle.is_null()
                && GlobalSize(medium.handle) >= size_of::<DROPFILES>() + 2
            {
                // UINT_MAX requests only the count, never a filename.
                count = DragQueryFileW(medium.handle, u32::MAX, null_mut(), 0);
            }
            ReleaseStgMedium(&mut medium);
        }
        let mut receipt = Feedback::finish(if count > 0 {
            *effect = COPY;
            Notice::Count(count)
        } else {
            Notice::Failed
        });
        receipt.point = point;
        target.feedback.set(receipt);
        S_OK
    }
}

pub(super) struct FileDrop(NonNull<Target>);
impl FileDrop {
    pub(super) fn new(h: HWND) -> Option<Self> {
        unsafe {
            if OleInitialize(null()) < 0 {
                return None;
            }
            let ptr = NonNull::from(Box::leak(Box::new(Target {
                table: &TABLE,
                refs: AtomicU32::new(1),
                h,
                supported: Cell::new(false),
                feedback: Cell::default(),
            })));
            let raw = ptr.as_ptr().cast();
            if RegisterDragDrop(h, raw) < 0 {
                release(raw);
                OleUninitialize();
                return None;
            }
            Some(Self(ptr))
        }
    }
    pub(super) fn feedback(&self, now: Instant) -> Feedback {
        let state = unsafe { self.0.as_ref() };
        if state.feedback.get().until.is_some_and(|t| now >= t) {
            state.feedback.set(Feedback::default());
        }
        state.feedback.get()
    }
}
impl Drop for FileDrop {
    fn drop(&mut self) {
        unsafe {
            let h = self.0.as_ref().h;
            if IsWindow(h) != 0 {
                RevokeDragDrop(h);
            }
            release(self.0.as_ptr().cast());
            OleUninitialize();
        }
    }
}

#[cfg(test)]
mod tests;
