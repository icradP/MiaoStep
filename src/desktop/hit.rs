// SPDX-License-Identifier: AGPL-3.0-only
//! Native hit regions belong to the last displayed frame. Opacity is
//! applied after building the silhouette, so a translucent cat stays usable.
use super::Pet;
use crate::{
    pose::{Vec2, vec2},
    settings::Settings,
};

#[derive(Default)]
pub(crate) struct Silhouette {
    pub(crate) pixels: Vec<u32>,
    points: f32,
}

impl Silhouette {
    pub(super) fn update(&mut self, body: &[u32], points: f32, cfg: &Settings) {
        self.pixels.clear();
        if cfg.follow_enabled || !cfg.pet_visible || cfg.pet_opacity == 0 {
            return;
        }
        self.points = points;
        // A one-alpha mask can also be used directly by a Win32 layered
        // hit window. Zero pixels are native holes, including between paws.
        self.pixels.extend(
            body.iter()
                .map(|&c| if c >> 24 >= 48 { 0x01000000 } else { 0 }),
        );
    }

    pub(super) fn contains(&self, delta: Vec2) -> bool {
        if self.pixels.is_empty() {
            return false;
        }
        let p = delta / self.points + vec2(0.5, 126. / 190.);
        if !(0.0..1.).contains(&p.x) || !(0.0..1.).contains(&p.y) {
            return false;
        }
        let n = self.pixels.len().isqrt();
        let x = (p.x * n as f32) as usize;
        let y = (p.y * n as f32) as usize;
        self.pixels[y * n + x] != 0
    }
}

impl Pet {
    // AppKit updates ignoresMouseEvents on the next window-server pass.
    // Keep solid interiors armed even before the first hover arrives.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn interiors(&self, mut emit: impl FnMut(Vec2, f32)) {
        let cfg = &self.scene.motion.settings;
        if cfg.follow_enabled || !cfg.pet_visible {
            return;
        }
        let body = &self.silhouette;
        if let Some(feet) = self.last_ground
            && !body.pixels.is_empty()
            && cfg.pet_opacity > 0
        {
            let n = body.pixels.len().isqrt();
            let origin = feet - vec2(0.5, 126. / 190.) * body.points;
            let (x, y) = self.scene.render.head_pos;
            for center in [vec2(x, y), vec2(0.5, 0.575) * n as f32] {
                let x = center.x.round() as usize;
                let y = center.y.round() as usize;
                if x >= n || y >= n {
                    continue;
                }
                let mut half = 0;
                // Expand a square one ring at a time. Even custom
                // silhouettes cannot catch a click in a transparent gap.
                for r in 1..=x.min(n - x).min(y).min(n - y) {
                    let top = y - r;
                    let bottom = y + r - 1;
                    let left = x - r;
                    let right = x + r - 1;
                    if (left..=right)
                        .any(|i| body.pixels[top * n + i] == 0 || body.pixels[bottom * n + i] == 0)
                        || (top..=bottom).any(|j| {
                            body.pixels[j * n + left] == 0 || body.pixels[j * n + right] == 0
                        })
                    {
                        break;
                    }
                    half = r;
                }
                let scale = body.points / n as f32;
                if half as f32 * scale > 2. {
                    emit(
                        origin + vec2(x as f32, y as f32) * scale,
                        half as f32 * scale,
                    );
                }
            }
        }
        if cfg.toys_enabled {
            for toy in &self.toys.balls {
                let (center, radius) = toy.circle();
                emit(center, radius * std::f32::consts::FRAC_1_SQRT_2);
            }
        }
    }

    // 0 passes through, 1 is the cat, and 2 onward are individual balls.
    pub(crate) fn parked_hit(&self, p: Vec2) -> u32 {
        let cfg = &self.scene.motion.settings;
        if cfg.follow_enabled || !cfg.pet_visible {
            return 0;
        }
        let body = cfg.pet_opacity > 0
            && self
                .last_ground
                .is_some_and(|g| self.silhouette.contains(p - g));
        if cfg.toys_enabled {
            for (i, b) in self.toys.balls.iter().enumerate() {
                if b.contains(p)
                    && (!body
                        || !self.toys.wrapped(i)
                            && self
                                .last_ground
                                .is_some_and(|g| b.foreground(g, self.silhouette.points) >= 0.5))
                {
                    return 2 + i as u32;
                }
            }
        }
        u32::from(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Input;

    #[test]
    fn only_visible_parked_sprites_own_clicks_and_the_front_one_wins() {
        let mut pet = Pet::new();
        let cfg = &mut pet.scene.motion.settings;
        cfg.follow_enabled = false;
        cfg.pet_opacity = 15;
        cfg.toys_enabled = true;
        cfg.toy_count = 1;
        cfg.toy_autoplay = false;
        pet.sync_tracking();
        let input = Input {
            x: 410.,
            y: 370.,
            left: 410.,
            top: 370.,
            right: 630.,
            bottom: 450.,
            dt: 1. / 60.,
            scale: 2.,
            points: 190.,
            paint: 1,
            ..Input::default()
        };
        for _ in 0..18 {
            pet.sample(input);
        }
        let feet = pet.last_ground.unwrap();
        let h = pet.scene.render.head_pos;
        let head = feet + vec2(h.0, h.1) / 2. - vec2(95., 126.);
        let mut regions = 0;
        pet.interiors(|center, r| {
            regions += 1;
            for x in [-0.98, 0.98] {
                for y in [-0.98, 0.98] {
                    assert_ne!(pet.parked_hit(center + vec2(x, y) * r), 0);
                }
            }
        });
        assert!(regions >= 2);
        assert_eq!(pet.parked_hit(head), 1);
        assert_eq!(pet.parked_hit(feet - vec2(91., 119.)), 0);
        let b = &mut pet.toys.balls[0];
        b.pos = head;
        assert_eq!(pet.parked_hit(head), 1, "ball occluded by head");
        let b = &mut pet.toys.balls[0];
        b.pos.y = feet.y;
        b.lift = feet.y - head.y;
        assert_eq!(pet.parked_hit(head), 2, "ball lifted in front");
        let center = feet + vec2(195., 10.);
        pet.toys.balls[0].lift = 0.;
        pet.toys.balls[0].pos = center;
        assert_eq!(pet.parked_hit(center), 2);
        assert_eq!(pet.parked_hit(center + vec2(31., 0.)), 0);
        pet.scene.motion.settings.pet_opacity = 0;
        assert_eq!(pet.parked_hit(head), 0);
        assert_eq!(pet.parked_hit(center), 2);
        pet.scene.motion.settings.follow_enabled = true;
        pet.scene.motion.settings.pet_opacity = 100;
        assert_eq!(pet.parked_hit(head), 0);
        assert_eq!(pet.parked_hit(center), 0);
        pet.interiors(|_, _| panic!("following must pass through"));
        pet.sample(input);
        assert!(pet.silhouette.pixels.is_empty());
    }
}
