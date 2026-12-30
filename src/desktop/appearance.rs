// SPDX-License-Identifier: AGPL-3.0-only
//! Desktop sizing is in logical screen points. Rendering density affects
//! the bitmap resolution only, including while crossing a monitor seam.
use super::Pet;

impl Pet {
    pub(crate) fn canvas_points(&mut self, short_edge: f32, dt: f32) -> u32 {
        // A parked cat stays on its own display when the real pointer
        // crosses to a smaller or higher-density screen.
        if self.scene.motion.settings.follow_enabled || self.last_short_edge == 0. {
            self.last_short_edge = short_edge;
        }
        let target = self.scene.motion.settings.canvas_target(self.last_short_edge);
        let remaining = target - self.canvas_size;
        if self.canvas_size == 0. || remaining.abs() < 0.5 {
            self.canvas_size = target;
        } else if dt.is_finite() && dt > 0. {
            self.canvas_size += remaining * (1. - (-14. * dt.min(0.1)).exp());
        }
        self.fence
            .sync(&self.displays, &self.scene.motion.settings, None);
        self.fence.canvas(self.canvas_size.round()) as u32
    }
}

// Scale alpha and colour together on the final premultiplied bitmap.
// Each pair of byte lanes has enough space for the multiply and rounding.
pub(crate) fn fade(pixels: &mut [u32], percent: u8) {
    if percent >= 100 {
        return;
    }
    if percent == 0 {
        pixels.fill(0);
        return;
    }
    let k = (u32::from(percent) * 256 + 50) / 100;
    const MASK: u32 = 0x00ff00ff;
    let dim = |v: u32| (((v & MASK) * k + 0x00800080) >> 8) & MASK;
    for pixel in pixels {
        *pixel = dim(*pixel) | (dim(*pixel >> 8) << 8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Input;

    #[test]
    fn crossing_screens_changes_the_logical_size_gradually_and_manual_size_stays_fixed() {
        for hz in [30, 60, 144] {
            let dt = 1. / hz as f32;
            let mut pet = Pet::new();
            assert_eq!(pet.canvas_points(1080., dt), 112);
            let mut last = pet.canvas_points(820., dt);
            assert!(last > 85 && last < 112);
            for _ in 0..hz {
                let current = pet.canvas_points(820., dt);
                assert!((85..=last).contains(&current));
                last = current;
            }
            assert_eq!(last, 85);
            pet.scene.motion.settings.choose_size(73);
            for _ in 0..hz {
                pet.canvas_points(820., dt);
            }
            assert_eq!(pet.canvas_points(2160., dt), 73);
        }
    }

    #[test]
    fn pinning_keeps_the_size_on_the_original_monitor() {
        let mut cat = Pet::new();
        let dt = 1. / 60.;
        assert_eq!(cat.canvas_points(1080., dt), 112);
        cat.scene.motion.settings.follow_enabled = false;
        for _ in 0..60 {
            assert_eq!(cat.canvas_points(820., dt), 112);
        }
        cat.scene.motion.settings.follow_enabled = true;
        for _ in 0..60 {
            cat.canvas_points(820., dt);
        }
        assert_eq!(cat.canvas_points(820., dt), 85);
    }

    #[test]
    fn large_manual_sizes_preserve_their_logical_width_on_high_dpi_screens() {
        let mut pet = Pet::new();
        for enabled in [true, false] {
            pet.scene.motion.settings.actions_enabled = enabled;
            let f = pet.sample(Input {
                points: 256.,
                scale: 4.,
                left: 600.,
                top: 420.,
                right: 600.,
                bottom: 420.,
                dt: 1. / 60.,
                paint: 1,
                ..Default::default()
            });
            assert_eq!(f.pixels, 1024);
            assert_eq!(pet.pixels.len(), 1024 * 1024);
        }
    }

    #[test]
    fn opacity_scales_every_premultiplied_channel_once() {
        let mut pixels = [0x80402010, 0x00000000, 0xffff00ff];
        fade(&mut pixels, 100);
        assert_eq!(pixels, [0x80402010, 0, 0xffff00ff]);
        fade(&mut pixels, 50);
        assert_eq!(pixels, [0x40201008, 0, 0x80800080]);
        fade(&mut pixels, 0);
        assert_eq!(pixels, [0; 3]);
    }

    #[test]
    fn fading_never_moves_the_canvas_or_paws_even_at_the_smallest_size() {
        for (points, scale, skin) in [(48., 1., 0), (85., 2., 1), (256., 2., 2)] {
            for actions in [true, false] {
                let mut pet = Pet::new();
                let mut dim = Pet::new();
                for cat in [&mut pet, &mut dim] {
                    cat.scene.motion.settings.actions_enabled = actions;
                }
                for i in 0..70 {
                    let input = Input {
                        x: 5.,
                        y: 500.,
                        left: 5.,
                        right: 1500.,
                        top: 500.,
                        bottom: 440.,
                        dt: 1. / 60.,
                        points,
                        scale,
                        skin,
                        buttons: u8::from(i >= 4),
                        paint: u8::from(i % 8 == 0),
                        ..Default::default()
                    };
                    let alpha = if i > 48 { 0 } else { 50 };
                    dim.scene.motion.settings.pet_opacity = alpha;
                    let frame = pet.sample(input);
                    let faint = dim.sample(input);
                    if input.paint == 0 {
                        continue;
                    }
                    assert_eq!(
                        (frame.x, frame.y, frame.pixels),
                        (faint.x, faint.y, faint.pixels)
                    );
                    assert_eq!(frame.pixels, (points * scale) as u32);
                    assert_eq!(pet.scene.render.forepaws, dim.scene.render.forepaws);
                    let mut expected = pet.pixels.clone();
                    assert!(expected.iter().any(|p| *p != 0));
                    fade(&mut expected, alpha);
                    assert!(expected == dim.pixels);
                }
            }
        }
    }
}
