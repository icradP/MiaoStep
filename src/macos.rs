// SPDX-License-Identifier: AGPL-3.0-only
//! AppKit & WKWebView bridge. All FFI boundaries catch panics so unwinding
//! can never cross into Objective-C / Swift.

use crate::{
    cat, controls,
    desktop::{Input, Pet, layout::DisplayRect},
    panel,
    settings::Settings,
};
use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::{AtomicBool, Ordering},
};

#[repr(C)]
pub struct ToyFrame {
    data: *const u32,
    x: f32,
    y: f32,
    points: f32,
    pixels: u32,
    revision: u64,
}

#[repr(C)]
#[derive(Default)]
pub struct Frame {
    data: *const u32,
    x: f32,
    y: f32,
    pixels: u32,
    fps: u32,
    points: f32,
    entry_data: *const u32,
    entry_x: f32,
    entry_y: f32,
    marker_data: *const u32,
    marker_pixels: u32,
    marker_x: f32,
    marker_y: f32,
    marker_points: f32,
    attached: u8,
    yarn: u8,
    toys: *const ToyFrame,
    toy_count: u32,
}

static PROFILE_DIRTY: AtomicBool = AtomicBool::new(false);

fn on_panel_settings_changed(_settings: &Settings) {
    PROFILE_DIRTY.store(true, Ordering::Release);
    unsafe extern "C" {
        fn miaostep_notify_settings_changed();
    }
    unsafe { miaostep_notify_settings_changed() };
}

#[cfg(all(target_os = "macos", feature = "macos-app"))]
pub fn run() -> Result<(), String> {
    crate::updates::start(|tag| {
        unsafe extern "C" {
            fn miaostep_update_available(version: *const c_char);
        }
        if let Ok(tag) = CString::new(tag) {
            // Swift copies the string before hopping to the main thread.
            unsafe { miaostep_update_available(tag.as_ptr()) };
        }
    });
    panel::set_notify_hook(on_panel_settings_changed);
    unsafe extern "C" {
        fn miaostep_run();
    }
    // Called once on the process main thread.
    unsafe { miaostep_run() };
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_show_updates() {
    let _ = catch_unwind(crate::updates::request_panel);
}

struct HostState {
    pet: Pet,
    names: Vec<CString>,
    toys: Vec<ToyFrame>,
}

impl HostState {
    fn new() -> Self {
        let cats = cat::load(&cat::dir()).0;
        let mut pet = Pet::from_cats(cats);
        let cfg = Settings::load_or_desktop();
        pet.scene.apply_settings(cfg);
        pet.sync_tracking();
        let names = Self::build_names(&pet);
        Self {
            pet,
            names,
            toys: Vec::new(),
        }
    }

    fn build_names(pet: &Pet) -> Vec<CString> {
        pet.scene
            .names()
            .into_iter()
            .map(|n| CString::new(n).unwrap_or_default())
            .collect()
    }

    fn reload(&mut self) {
        let (cats, _) = cat::load(&cat::dir());
        self.pet.scene.cats = cats;
        self.pet.originals.clone_from(&self.pet.scene.cats);
        let cfg = Settings::load_or_desktop();
        self.pet.scene.apply_settings(cfg);
        self.pet.sync_tracking();
        self.names = Self::build_names(&self.pet);
    }
}

thread_local! {
    static STATE: RefCell<HostState> = RefCell::new(HostState::new());
    static MIME_CACHE: RefCell<CString> = RefCell::new(CString::new("application/octet-stream").unwrap());
}

fn sync_if_dirty(st: &mut HostState) {
    if PROFILE_DIRTY.swap(false, Ordering::AcqRel) {
        st.reload();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_skin_count() -> u32 {
    catch_unwind(|| {
        STATE.with_borrow_mut(|st| {
            sync_if_dirty(st);
            st.names.len() as u32
        })
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_name(index: u32) -> *const c_char {
    catch_unwind(|| {
        STATE.with_borrow(|st| {
            st.names
                .get(index as usize)
                .map_or(std::ptr::null(), |name| name.as_ptr())
        })
    })
    .unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_current_skin() -> u32 {
    catch_unwind(|| STATE.with_borrow(|st| st.pet.scene.current() as u32)).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_size_choice() -> u32 {
    catch_unwind(|| {
        STATE.with_borrow(|st| {
            let s = &st.pet.scene.motion.settings;
            if s.auto_size { 0 } else { s.base_points() }
        })
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_volume_enabled() -> u8 {
    catch_unwind(|| STATE.with_borrow(|st| u8::from(st.pet.scene.motion.settings.volume)))
        .unwrap_or(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_roll_enabled() -> u8 {
    catch_unwind(|| {
        STATE.with_borrow(|st| u8::from(st.pet.scene.motion.settings.accepts_scroll(0)))
    })
    .unwrap_or(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_roll_mode() -> u8 {
    catch_unwind(|| {
        STATE.with_borrow(|st| {
            let s = &st.pet.scene.motion.settings;
            match (s.scroll_up, s.scroll_down) {
                (true, false) => 1,
                (false, true) => 2,
                _ => 0,
            }
        })
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_auto_pause() -> u8 {
    catch_unwind(|| STATE.with_borrow(|st| u8::from(st.pet.scene.motion.settings.auto_pause)))
        .unwrap_or(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_allow_cat_over_panel() -> u8 {
    u8::from(panel::allow_cat_over_panel())
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_follow_enabled() -> u8 {
    STATE.with_borrow(|st| u8::from(st.pet.scene.motion.settings.follow_enabled))
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_pet_visible() -> u8 {
    STATE.with_borrow(|st| u8::from(st.pet.scene.motion.settings.pet_visible))
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_binding_capacity() -> usize {
    controls::MAX_BINDINGS
}

/// AppKit lends an array of the stated capacity for this call only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn miaostep_bindings(out: *mut controls::Binding, capacity: usize) -> usize {
    if out.is_null() || panel::recording_shortcut() {
        return 0;
    }
    STATE.with_borrow(|st| {
        let keys = controls::bindings(&st.pet.scene.motion.settings, &st.pet.scene.cats);
        let n = keys.len().min(capacity);
        // SAFETY: the caller owns a writable MiaoBinding array of capacity entries.
        unsafe { std::ptr::copy_nonoverlapping(keys.as_ptr(), out, n) };
        n
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn miaostep_report_keys(ids: *const u32, count: usize) {
    let failed = if ids.is_null() {
        Vec::new()
    } else {
        // SAFETY: Swift keeps the entire contiguous buffer alive for this call.
        unsafe { std::slice::from_raw_parts(ids, count.min(controls::MAX_BINDINGS)) }.to_vec()
    };
    controls::report(failed);
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_command(action: u32) -> u8 {
    catch_unwind(|| {
        STATE.with_borrow_mut(|st| {
            let mut next = Settings::load_or_desktop();
            if let Some(game) = controls::game(action) {
                let Ok(round) = panel::requested_game(&next, Some(game)) else {
                    return 0;
                };
                st.pet.toys.request(round);
                return 1;
            }
            if !controls::apply(&mut next, &st.pet.scene.cats, action) || next.save().is_err() {
                return 0;
            }
            st.pet.scene.apply_settings(next);
            st.pet.sync_tracking();
            panel::refresh_from_disk();
            1
        })
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_select_skin(index: u32) {
    miaostep_command(controls::SKIN.saturating_add(index));
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_select_size(points: u32) {
    let _ = catch_unwind(|| {
        STATE.with_borrow_mut(|st| {
            st.pet.scene.motion.settings.choose_size(points);
            let _ = st.pet.scene.motion.settings.save();
            panel::refresh_from_disk();
        });
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_reload_profile() {
    let _ = catch_unwind(|| {
        PROFILE_DIRTY.store(false, Ordering::Release);
        STATE.with_borrow_mut(HostState::reload);
    });
}

/// The main-thread AppKit host lends a contiguous array for this call.
/// Copy the geometry so no Cocoa storage survives a display change.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn miaostep_set_displays(
    displays: *const DisplayRect,
    ids: *const u32,
    count: usize,
) {
    let _ = catch_unwind(|| {
        let frames = if displays.is_null() || count == 0 {
            &[]
        } else {
            // SAFETY: Swift keeps the buffer alive through withUnsafeBufferPointer.
            unsafe { std::slice::from_raw_parts(displays, count) }
        };
        let keys = if ids.is_null() || frames.is_empty() {
            &[]
        } else {
            // SAFETY: the host provides one screen number for each frame.
            unsafe { std::slice::from_raw_parts(ids, count) }
        };
        STATE.with_borrow_mut(|st| {
            st.pet.displays.update_named(
                frames
                    .iter()
                    .enumerate()
                    .map(|(i, &frame)| (keys.get(i).copied().unwrap_or_default(), frame)),
            )
        });
    });
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn miaostep_parked_hit(x: f32, y: f32) -> u32 {
    catch_unwind(|| STATE.with_borrow(|st| st.pet.parked_hit(crate::pose::vec2(x, y)))).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn miaostep_hit_boxes(
    boxes: *mut DisplayRect,
    capacity: usize,
) -> usize {
    if boxes.is_null() {
        return 0;
    }
    catch_unwind(|| {
        STATE.with_borrow(|st| {
            let mut used = 0;
            st.pet.interiors(|p, r| {
                if used < capacity {
                    // SAFETY: the host lends capacity writable, aligned rects.
                    unsafe {
                        boxes.add(used).write(DisplayRect {
                            left: p.x - r,
                            top: p.y - r,
                            right: p.x + r,
                            bottom: p.y + r,
                        });
                    }
                    used += 1;
                }
            });
            used
        })
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn miaostep_screen_mode(x: *mut f32, y: *mut f32) -> u8 {
    catch_unwind(|| {
        STATE.with_borrow(|st| {
            let Some(p) = st.pet.focus.wanted() else {
                return u8::from(st.pet.check_screen_access());
            };
            // SAFETY: The main-thread caller supplies two writable floats.
            unsafe {
                *x = p.x;
                *y = p.y;
            }
            2
        })
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn miaostep_screen_access(available: u8) {
    let _ = catch_unwind(|| STATE.with_borrow_mut(|st| st.pet.focus.access(available != 0)));
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn miaostep_screen_grid(
    display: DisplayRect,
    luma: *const u8,
    count: usize,
) {
    if luma.is_null() || count != crate::desktop::focus::CELLS {
        return;
    }
    let _ = catch_unwind(|| {
        // SAFETY: Swift lends the grid for this main-thread callback only.
        let grid = unsafe { std::slice::from_raw_parts(luma, count) };
        STATE.with_borrow_mut(|st| st.pet.focus.sample(display, grid));
    });
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn miaostep_light_rate(display: DisplayRect) -> u8 {
    STATE.with_borrow_mut(|st| st.pet.lighting.rate(display))
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn miaostep_light_grid(
    display: DisplayRect,
    rgb: *const u32,
    count: usize,
) {
    if rgb.is_null() || !matches!(count, crate::desktop::light::CELLS | crate::desktop::focus::CELLS) {
        return;
    }
    let _ = catch_unwind(|| {
        // SAFETY: ScreenCaptureKit's delegate lends exactly one coarse RGB grid.
        let grid = unsafe { std::slice::from_raw_parts(rgb, count) };
        STATE.with_borrow_mut(|st| st.pet.lighting.update(display, grid));
    });
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn miaostep_light_remove(display: DisplayRect, unavailable: u8) {
    let _ = catch_unwind(|| {
        STATE.with_borrow_mut(|st| st.pet.lighting.remove(display, unavailable != 0))
    });
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn miaostep_light_stop() {
    let _ = catch_unwind(|| STATE.with_borrow_mut(|st| st.pet.lighting.clear()));
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_reset_tracking() {
    let _ = catch_unwind(|| {
        STATE.with_borrow_mut(|st| st.pet.reset_tracking());
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_reset() {
    let _ = catch_unwind(|| {
        STATE.with_borrow_mut(|st| st.pet.reset());
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_frame(mut input: Input, short_edge: f32, keep_arrow: u8) -> Frame {
    catch_unwind(AssertUnwindSafe(|| {
        STATE.with_borrow_mut(|st| {
            sync_if_dirty(st);
            input.points = st.pet.canvas_points(short_edge, input.dt) as f32;
            input.skin = st.pet.scene.current() as u32;
            st.pet.pointer.keep_arrow = keep_arrow != 0;
            let f = st.pet.sample(input);
            if input.paint != 0 {
                st.pet.focus.report();
            }
            if f.pixels != 0
                && let Some(wav) = st.pet.toys.take_invitation()
            {
                unsafe extern "C" {
                    fn miaostep_play_invitation(bytes: *const u8, count: usize);
                }
                unsafe { miaostep_play_invitation(wav.as_ptr(), wav.len()) };
            }
            let ball = &st.pet.pointer;
            let side = ball.side as f32 * input.points / f.pixels.max(1) as f32;
            st.toys.clear();
            if f.pixels != 0 {
                let pointer = crate::pose::vec2(input.x, input.y);
                for toy in &st.pet.toys.balls {
                    let at = toy.origin(pointer);
                    st.toys.push(ToyFrame {
                        data: toy.art.displayed().as_ptr(),
                        x: at.x,
                        y: at.y,
                        points: toy.size,
                        pixels: toy.art.side as u32,
                        revision: toy.art.revision,
                    });
                }
            }
            let (entry_data, entry_x, entry_y) = st
                .pet
                .portal_layer()
                .filter(|_| f.pixels != 0)
                .map_or((std::ptr::null(), 0., 0.), |(pos, pixels)| {
                    (pixels.as_ptr(), pos.x, pos.y)
                });
            Frame {
                data: if f.pixels == 0 {
                    std::ptr::null()
                } else {
                    st.pet.pixels.as_ptr()
                },
                x: f.x,
                y: f.y,
                pixels: f.pixels,
                fps: f.fps,
                points: input.points,
                entry_data,
                entry_x,
                entry_y,
                marker_data: if ball.extra && f.pixels != 0 {
                    ball.displayed().as_ptr()
                } else {
                    std::ptr::null()
                },
                marker_pixels: ball.side as u32,
                marker_x: ball.center.x - side * 0.5,
                marker_y: ball.center.y - side * 0.5,
                marker_points: side,
                attached: st.pet.scene.motion.settings.attached() as u8,
                yarn: st.pet.scene.motion.settings.yarn() as u8,
                toys: st.toys.as_ptr(),
                toy_count: st.toys.len() as u32,
            }
        })
    }))
    .unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_panel_rpc(request_json: *const c_char) -> *mut c_char {
    if request_json.is_null() {
        return std::ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let req = unsafe { CStr::from_ptr(request_json) }.to_string_lossy();
        let resp = panel::handle_rpc(&req);
        CString::new(resp)
            .unwrap_or_else(|_| CString::new(r#"{"ok":false,"error":"编码错误"}"#).unwrap())
            .into_raw()
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_panel_get(
    path: *const c_char,
    out_mime: *mut *const c_char,
    out_len: *mut usize,
) -> *mut u8 {
    if path.is_null() || out_mime.is_null() || out_len.is_null() {
        return std::ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let raw_path = unsafe { CStr::from_ptr(path) }.to_string_lossy();
        let Some((mime, bytes)) = panel::handle_binary_get(&raw_path) else {
            return std::ptr::null_mut();
        };
        MIME_CACHE.with_borrow_mut(|slot| {
            *slot = CString::new(mime).unwrap_or_default();
            unsafe {
                *out_mime = slot.as_ptr();
            }
        });
        let mut boxed = bytes.into_boxed_slice();
        let len = boxed.len();
        let ptr = boxed.as_mut_ptr();
        std::mem::forget(boxed);
        unsafe {
            *out_len = len;
        }
        ptr
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_free_bytes(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        unsafe {
            let _ = Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len));
        }
    }
}

// Independent of pet frames. AppKit copies changed tiles before the next
// mutable call and can keep the others on its compositor indefinitely.
#[unsafe(no_mangle)]
pub extern "C" fn miaostep_chalk_command(cmd: u32) -> u8 {
    STATE.with_borrow_mut(|st| {
        st.pet.chalk.command(cmd);
        st.pet.chalk.active as u8
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_chalk_input(x: f32, y: f32, kind: u8) -> ToyFrame {
    use crate::desktop::chalk::{DENSITY, HOT, PEN};
    STATE.with_borrow_mut(|st| {
        let c = &mut st.pet.chalk;
        c.input(crate::pose::vec2(x, y), kind);
        ToyFrame {
            data: if c.pen.is_empty() {
                std::ptr::null()
            } else {
                c.pen.as_ptr()
            },
            x: HOT.0 as f32 / DENSITY as f32,
            y: HOT.1 as f32 / DENSITY as f32,
            points: (PEN / DENSITY) as f32,
            pixels: PEN as u32,
            revision: c.pen_revision,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn miaostep_chalk_tiles(out: *mut ToyFrame, capacity: usize) -> usize {
    use crate::desktop::chalk::{DENSITY, TILE};
    STATE.with_borrow(|st| {
        let tiles = &st.pet.chalk.tiles;
        if out.is_null() {
            return tiles.len();
        }
        let size = (TILE / DENSITY) as f32;
        for (slot, (&(x, y), tile)) in tiles.iter().take(capacity).enumerate() {
            // SAFETY: caller supplies a writable buffer with capacity entries.
            unsafe {
                out.add(slot).write(ToyFrame {
                    data: tile.pixels.as_ptr(),
                    x: x as f32 * size,
                    y: y as f32 * size,
                    points: size,
                    pixels: TILE as u32,
                    revision: tile.revision,
                });
            }
        }
        capacity.min(tiles.len())
    })
}
