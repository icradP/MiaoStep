// SPDX-License-Identifier: AGPL-3.0-only
//! Win32 coordinates, stock cursor roles and native caret / OLE clearance.
//! The pet, including its edge poses and pursuit, is rendered by desktop::Pet.
use super::{Bounds, Placement, Screen};
use crate::{
    Scene,
    desktop::{Frame, Input, Pet},
};
use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::*};

pub(crate) fn live() -> Pet {
    let mut pet = Pet::from_scene(Scene::new());
    if !pet.poll_settings() {
        pet.scene.select_configured();
    }
    pet
}

impl Screen {
    pub(crate) fn input(
        &self,
        pt: POINT,
        dpi: usize,
        skin: usize,
        role: Option<u32>,
        text: bool,
    ) -> Input {
        let scale = dpi.clamp(96, 768) as f32 / 96.;
        let r = self.rect;
        Input {
            x: pt.x as f32 / scale,
            y: pt.y as f32 / scale,
            left: (pt.x - r.left) as f32 / scale,
            right: (r.right - pt.x) as f32 / scale,
            top: (pt.y - r.top) as f32 / scale,
            bottom: (r.bottom - pt.y) as f32 / scale,
            points: self.n as f32 / scale,
            scale,
            skin: skin as u32,
            paint: 1,
            role: if text {
                1
            } else {
                match role {
                    Some(OCR_HAND) => 2,
                    Some(OCR_NO) => 3,
                    Some(OCR_SIZEALL) => 4,
                    Some(OCR_SIZEWE) => 5,
                    Some(OCR_SIZENS) => 6,
                    Some(OCR_SIZENWSE) => 7,
                    Some(OCR_SIZENESW) => 8,
                    _ => 0,
                }
            },
            ..Input::default()
        }
    }
}

impl Placement {
    pub(crate) fn present(
        &mut self,
        engine: &Pet,
        screen: &Screen,
        pt: POINT,
        input: &Input,
        frame: &Frame,
    ) -> POINT {
        debug_assert_eq!(frame.pixels as usize, screen.n);
        let origin = POINT {
            x: pt.x + (frame.x * input.scale).round() as i32,
            y: pt.y + (frame.y * input.scale).round() as i32,
        };
        // Only OS-owned caret and drag images require a protected lane.
        // An ordinary drag must keep both paws in contact with the pointer.
        let motion = &engine.scene.motion;
        let feedback = self.badge.space != super::badge::Insets::default();
        if !feedback && !(motion.over_text() && !motion.is_dragging()) {
            self.previous = None;
            self.initialized = false;
            return origin;
        }
        self.protect(pt);
        self.hovering = motion.hovering_text();
        self.resting_caret = motion.resting_caret();
        self.pressed_caret = motion.pressed_caret();
        self.at(
            screen,
            origin,
            (0, 0),
            Bounds::measure(&engine.pixels, screen.n),
            true,
            input.dt,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::RECT;

    #[test]
    fn win32_samples_match_logical_pointer_frames_on_negative_monitors() {
        for dpi in [96, 120, 144, 192] {
            let scale = dpi as f32 / 96.;
            let px = |v: i32| (v as f32 * scale) as i32;
            let screen = Screen {
                rect: RECT {
                    left: px(-1280),
                    top: 0,
                    right: 0,
                    bottom: px(720),
                },
                n: px(152) as usize,
            };
            let mut native = Pet::new();
            let mut logical = Pet::new();
            let mut placement = Placement::default();
            for tick in 0..165 {
                let x = -920 + tick.min(40) * 4;
                let pt = POINT {
                    x: px(x),
                    y: px(320),
                };
                let mut input = screen.input(pt, dpi, 0, Some(OCR_NORMAL), false);
                input.dt = 1. / 60.;
                input.paint = u8::from(tick % 8 == 0);
                let frame = native.sample(input);
                let reference = logical.sample(Input {
                    dt: 1. / 60.,
                    x: x as f32,
                    y: 320.,
                    left: (1280 + x) as f32,
                    top: 320.,
                    right: -x as f32,
                    bottom: 400.,
                    scale,
                    points: 152.,
                    paint: input.paint,
                    ..Input::default()
                });
                if input.paint == 0 {
                    continue;
                }
                let position = placement.present(&native, &screen, pt, &input, &frame);
                assert_eq!(position.x - pt.x, (reference.x * scale).round() as i32);
                assert_eq!(position.y - pt.y, (reference.y * scale).round() as i32);
                assert_eq!(native.pixels, logical.pixels);
            }
        }
    }
}
