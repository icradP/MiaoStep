// SPDX-License-Identifier: AGPL-3.0-only
//! AppKit bridge. Swift copies each borrowed bitmap before the next call.
use crate::{
    cat,
    desktop::{
        Input, Pet,
        options::{Behavior, Details, preview},
    },
};
use std::{
    cell::RefCell,
    ffi::{CString, c_char},
};

#[repr(C)]
#[derive(Default)]
pub struct Frame {
    data: *const u32,
    x: f32,
    y: f32,
    pixels: u32,
    fps: u32,
}

#[cfg(all(target_os = "macos", feature = "macos-app"))]
pub fn run() -> Result<(), String> {
    unsafe extern "C" {
        fn miaostep_run();
    }
    // Called exactly once, on the process main thread.
    unsafe { miaostep_run() };
    Ok(())
}

fn load() -> Pet {
    let resources = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("../Resources/cats");
    let dir = if resources.is_dir() {
        resources
    } else {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("cats")
    };
    Pet::from_cats(cat::load(&dir).0)
}

thread_local! {
    static PET: RefCell<Pet> = RefCell::new(load());
    static NAMES: Vec<CString> = PET.with_borrow(|p| p.scene.names().into_iter().map(|name| CString::new(name).unwrap_or_default()).collect());
    static PREVIEW: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_name(index: u32) -> *const c_char {
    NAMES.with(|names| {
        names
            .get(index as usize)
            .map_or(std::ptr::null(), |name| name.as_ptr())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_options(roll: u8, sit: u8, volume: u8) {
    PET.with_borrow_mut(|pet| pet.set_options(roll != 0, sit != 0, volume != 0));
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_reset() {
    PET.with_borrow_mut(Pet::reset)
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_frame(input: Input) -> Frame {
    PET.with_borrow_mut(|p| {
        let f = p.sample(input);
        Frame {
            data: if f.pixels == 0 {
                std::ptr::null()
            } else {
                p.pixels.as_ptr()
            },
            x: f.x,
            y: f.y,
            pixels: f.pixels,
            fps: f.fps,
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_configure(skin: u32, b: Behavior, d: Details) {
    PET.with_borrow_mut(|p| p.configure(skin as usize, b, d));
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_default_color(skin: u32, slot: u32) -> u32 {
    PET.with_borrow(|p| {
        p.originals
            .get(skin as usize)
            .map_or(0, |c| if slot == 0 { c.fur.0 } else { c.eye.0 })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_preview(skin: u32, d: Details, pose_id: u32, yaw: f32) -> Frame {
    let Some(pixels) = PET.with_borrow(|p| {
        p.originals
            .get(skin as usize)
            .map(|c| preview(c, d, pose_id, yaw))
    }) else {
        return Frame::default();
    };
    PREVIEW.with_borrow_mut(|buffer| {
        *buffer = pixels;
        Frame {
            data: buffer.as_ptr(),
            pixels: 256,
            ..Frame::default()
        }
    })
}
