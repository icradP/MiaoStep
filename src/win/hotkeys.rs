// SPDX-License-Identifier: AGPL-3.0-only
use super::{HWND, MOD_NOREPEAT, RegisterHotKey, Scene, UnregisterHotKey};
use crate::controls::{self, Binding};

const FIRST: i32 = 256;

pub(super) struct Hotkeys {
    window: HWND,
    current: Vec<Binding>,
    registered: Vec<i32>,
}

impl Hotkeys {
    pub fn new(window: HWND) -> Self {
        Self {
            window,
            current: vec![],
            registered: vec![],
        }
    }

    fn clear(&mut self) {
        for id in self.registered.drain(..) {
            unsafe {
                UnregisterHotKey(self.window, id);
            }
        }
    }

    pub fn refresh(&mut self, scene: &Scene) {
        let keys = if crate::panel::recording_shortcut() {
            Vec::new()
        } else {
            controls::bindings(&scene.motion.settings, &scene.cats)
        };
        if self.current == keys {
            return;
        }
        self.clear();
        let mut failed = Vec::new();
        for entry in &keys {
            let id = FIRST + entry.action as i32;
            if unsafe { RegisterHotKey(self.window, id, entry.modifiers | MOD_NOREPEAT, entry.key) }
                != 0
            {
                self.registered.push(id);
            } else {
                failed.push(entry.action);
            }
        }
        controls::report(failed);
        self.current = keys;
    }

    pub fn action(&self, id: usize) -> Option<u32> {
        let id = i32::try_from(id).ok()?;
        self.registered.contains(&id).then(|| (id - FIRST) as u32)
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.clear();
    }
}
