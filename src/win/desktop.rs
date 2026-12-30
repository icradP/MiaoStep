// SPDX-License-Identifier: AGPL-3.0-only
//! Win32 coordinates, stock cursor roles and OLE drag feedback.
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

pub(crate) fn portal_layer<'a>(
    engine: &'a Pet,
    pt: POINT,
    input: &Input,
) -> Option<(POINT, &'a [u32])> {
    let (pos, pixels) = engine.portal_layer()?;
    let at = POINT {
        x: pt.x + (pos.x * input.scale).round() as i32,
        y: pt.y + (pos.y * input.scale).round() as i32,
    };
    Some((at, pixels))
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
        // Hover and selection already have their full position in the
        // shared frame. Only a separate OLE image needs a Windows detour.
        if self.badge.space == super::badge::Insets::default()
            || !engine.scene.motion.settings.follow_enabled
        {
            if self.initialized {
                self.initialized = false;
                self.previous = None;
                self.silhouette = None;
                self.was_text = false;
                self.detour = None;
            }
            return origin;
        }
        self.protect(pt);
        self.pressed_caret = engine.scene.motion.pressed_caret();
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
    fn text_transitions_near_the_top_never_swap_sides_in_one_frame() {
        // Includes the 200% desktop at physical y=180 where the previous
        // full drag lane displaced a stationary pet by 203 px on exit.
        for (dpi, hz) in [(96, 30), (144, 120), (192, 60)] {
            let screen = Screen {
                rect: RECT {
                    left: -3840,
                    top: 0,
                    right: 0,
                    bottom: 2160,
                },
                n: 152 * dpi / 96,
            };
            for y in [6, 48, 90, 120, 150, 210, 540] {
                let mut pet = Pet::new();
                let mut place = Placement::default();
                let pt = POINT {
                    x: -1400,
                    y: y * dpi as i32 / 96,
                };
                let mut last = None::<POINT>;
                let mut peak = 0.;
                for tick in 0..2 * hz {
                    let text = (hz / 2..hz).contains(&tick) || (hz + 2..hz + 4).contains(&tick);
                    let role = if text { OCR_IBEAM } else { OCR_NORMAL };
                    let mut input = screen.input(pt, dpi, 0, Some(role), text);
                    input.dt = 1. / hz as f32;
                    let frame = pet.sample(input);
                    let at = place.present(&pet, &screen, pt, &input, &frame);
                    if tick >= hz / 2
                        && let Some(old) = last
                    {
                        let step = ((at.x - old.x) as f32).hypot((at.y - old.y) as f32);
                        peak = f32::max(peak, step);
                        assert!(
                            step <= 0.065 * screen.n as f32 + 2.,
                            "{dpi} dpi y={} tick={tick} step={step}",
                            pt.y
                        );
                    }
                    assert_eq!(at.x - pt.x, (frame.x * input.scale).round() as i32);
                    assert_eq!(at.y - pt.y, (frame.y * input.scale).round() as i32);
                    last = Some(at);
                }
                println!("caret {dpi} DPI y={} at {hz} Hz peak {peak:.1}px", pt.y);
            }
        }
    }

    #[test]
    fn repeated_caret_visits_after_travel_do_not_move_the_edge_anchor() {
        let screen = Screen {
            rect: RECT {
                left: 0,
                top: 0,
                right: 3840,
                bottom: 2160,
            },
            n: 304,
        };
        let mut pet = Pet::new();
        let mut place = Placement::default();
        for tick in -60..360 {
            let pt = POINT {
                x: 1000,
                y: if tick < 0 { 17 } else { 180 },
            };
            let text = tick >= 90 && (tick - 90) % 90 < 42;
            let role = if text { OCR_IBEAM } else { OCR_NORMAL };
            let mut input = screen.input(pt, 192, 0, Some(role), text);
            input.dt = 1. / 60.;
            let frame = pet.sample(input);
            let at = place.present(&pet, &screen, pt, &input, &frame);
            if tick >= 89 && (tick - 89) % 90 == 0 {
                let dx = at.x + screen.n as i32 / 2 - pt.x;
                assert!(dx.abs() < 80, "tick {tick} drifted {dx}px from the pointer");
            }
        }
    }

    #[test]
    fn a_caret_change_during_sleep_resumes_animation_without_jumping_or_waking() {
        let screen = Screen {
            rect: RECT {
                left: 0,
                top: 0,
                right: 3840,
                bottom: 2160,
            },
            n: 304,
        };
        let pt = POINT { x: 1000, y: 180 };
        let mut pet = Pet::new();
        let mut place = Placement::default();
        let mut last = None::<POINT>;
        for tick in -600..120 {
            let text = (0..60).contains(&tick);
            let role = if text { OCR_IBEAM } else { OCR_NORMAL };
            let mut input = screen.input(pt, 192, 0, Some(role), text);
            input.dt = if tick <= 0 || tick == 60 {
                0.08
            } else {
                1. / 60.
            };
            input.paint = u8::from(tick >= -12 || tick % 8 == 0);
            let frame = pet.sample(input);
            if input.paint == 0 {
                continue;
            }
            let at = place.present(&pet, &screen, pt, &input, &frame);
            if tick >= 0 {
                assert!(pet.scene.motion.effects.sleep > 0.99);
                if tick == 0 || tick == 60 {
                    assert_eq!(frame.fps, pet.scene.motion.settings.fps);
                }
                let old = last.unwrap();
                let step = ((at.x - old.x) as f32).hypot((at.y - old.y) as f32);
                assert!(step <= 20., "sleeping cat moved {step}px at tick {tick}");
            }
            last = Some(at);
        }
    }

    #[test]
    fn rapid_caret_switches_and_text_selection_use_the_unmodified_desktop_position() {
        let screen = Screen {
            rect: RECT {
                left: 0,
                top: 0,
                right: 3840,
                bottom: 2160,
            },
            n: 224, // Small pet at 200% display scaling.
        };
        for skin in 0..3 {
            let mut pet = Pet::new();
            let mut place = Placement::default();
            for tick in 0..120 {
                let text = (10..55).contains(&tick) || (60..80).contains(&tick) && tick % 2 == 0;
                let pt = POINT {
                    x: 900 + (tick - 30_i32).clamp(0, 16) * 4,
                    y: 180,
                };
                let mut input = screen.input(
                    pt,
                    192,
                    skin,
                    Some(if text { OCR_IBEAM } else { OCR_NORMAL }),
                    text,
                );
                input.buttons = u8::from((28..49).contains(&tick));
                input.dt = 1. / 60.;
                let frame = pet.sample(input);
                let at = place.present(&pet, &screen, pt, &input, &frame);
                if tick == 43 {
                    assert!(pet.scene.motion.over_text() && pet.scene.motion.is_dragging());
                }
                assert_eq!(at.x - pt.x, (frame.x * input.scale).round() as i32);
                assert_eq!(at.y - pt.y, (frame.y * input.scale).round() as i32);
            }
        }
    }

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
