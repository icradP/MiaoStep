// SPDX-License-Identifier: AGPL-3.0-only
//! Paused-mode sleep listens for a pat on the previous visible frame,
//! without taking focus or forwarding the click to the cat's action rig.
use super::{Input, Pet};
use crate::pose::{Vec2, vec2};

#[derive(Default)]
pub(super) struct Nap {
    down: bool,
    tap: Option<Vec2>,
    asleep: f32,
    flick: Option<(Vec2, f32)>,
    seed: u32,
}

impl Nap {
    fn wants_to_wake(&mut self, chance: f32) -> bool {
        if self.seed == 0 {
            self.seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos()
                | 1;
        }
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 * (100. / 16777216.) < chance
    }
}

pub(super) fn hit(pixels: &[u32], relative: Vec2, opacity: u8) -> bool {
    let n = pixels.len().isqrt();
    if n == 0 || opacity == 0 {
        return false;
    }
    let p = relative + vec2(0.5, 126. / 190.);
    // Exclude letters, the translucent floor shadow and transparent
    // pixels inside the rectangular overlay.
    if !(0.0..1.0).contains(&p.x) || !(0.24..0.78).contains(&p.y) {
        return false;
    }
    let x = (p.x * n as f32) as usize;
    let y = (p.y * n as f32) as usize;
    (pixels[y * n + x] >> 24) > opacity as u32
}

impl Pet {
    pub(super) fn nap_input(&mut self, input: Input) {
        let s = &self.scene.motion.settings;
        let down = input.buttons & 1 != 0;
        if !self.parked
            || self.pickup.active()
            || !s.pet_visible
            || !s.actions_enabled
            || !s.sleep
            || self.scene.motion.effects.sleep < 0.5
        {
            self.nap = Nap {
                down,
                seed: self.nap.seed,
                ..Nap::default()
            };
            self.scene.render.sleep_flick = None;
            return;
        }
        let nap = &mut self.nap;
        if down && !nap.down && s.parked_pat && nap.flick.is_none() {
            let point = vec2(input.x, input.y);
            if let Some(ground) = self.last_ground {
                let offset = (point - ground) / input.points.max(1.);
                if hit(&self.pixels, offset, s.pet_opacity)
                    && !self
                        .toys
                        .balls
                        .iter()
                        .any(|b| (point - b.pos).length() <= b.radius + 3.)
                {
                    nap.tap = Some(offset * 190.);
                }
            }
        }
        nap.down = down;
        if input.paint == 0 || self.pickup.armed() {
            return;
        }
        let dt = input.dt.clamp(0.0001, 0.1);
        if self.scene.motion.effects.sleep >= 0.99 {
            nap.asleep += dt;
        }
        let due = s.parked_sleep_timer && nap.asleep >= s.parked_sleep_s;
        let tap = nap.tap.take();
        if due || (tap.is_some() && nap.wants_to_wake(s.parked_wake_chance)) {
            self.scene.motion.wake_parked();
            nap.asleep = 0.;
            nap.flick = None;
        } else if s.parked_tail_reply {
            if let Some(target) = tap {
                nap.flick = Some((target, 0.));
            } else {
                nap.flick = nap.flick.and_then(|(mut at, t)| {
                    // Follow a retreating hand during wind-up. Commit the
                    // stroke at contact so the return is never steered.
                    if t < 0.39
                        && let Some(ground) = self.last_ground
                    {
                        let live =
                            (vec2(input.x, input.y) - ground) * (190. / input.points.max(1.));
                        let d = live - at;
                        at += d * (1. - (-21. * dt).exp()).min(255. * dt / d.length().max(0.1));
                    }
                    (t + dt < 0.84).then_some((at, t + dt))
                });
            }
        } else {
            nap.flick = None;
        }
        self.scene.render.sleep_flick = nap.flick.map(|(at, t)| (at, t / 0.84));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mouse(at: Vec2, buttons: u8) -> Input {
        Input {
            x: at.x,
            y: at.y,
            left: at.x,
            top: at.y,
            right: 1400. - at.x,
            bottom: 930. - at.y,
            buttons,
            points: 146.,
            scale: 1.,
            dt: 1. / 60.,
            paint: 1,
            ..Input::default()
        }
    }
    fn sleeping(skin: u32) -> Pet {
        let mut pet = Pet::new();
        let cfg = &mut pet.scene.motion.settings;
        cfg.custom_rest_schedule = true;
        cfg.follow_enabled = false;
        cfg.parked_sleep_timer = false;
        cfg.sleep = true;
        cfg.sleep_after = 1.;
        cfg.sleep_blend_s = 0.6;
        cfg.sit = false;
        cfg.lie = false;
        cfg.groom = false;
        cfg.stretch = false;
        pet.sync_tracking();
        for _ in 0..155 {
            pet.sample(Input {
                skin,
                ..mouse(vec2(650., 461.), 0)
            });
        }
        assert!(pet.scene.motion.effects.sleep > 0.99);
        pet
    }
    fn face(p: &Pet) -> Vec2 {
        let h = p.scene.render.head_pos;
        p.last_ground.unwrap() + vec2(h.0, h.1) - vec2(95., 126.) * (146. / 190.)
    }
    #[test]
    fn sleep_timer_counts_full_sleep_then_wakes_in_place() {
        let mut p = sleeping(0);
        let ground = p.last_ground.unwrap();
        p.scene.motion.settings.parked_sleep_timer = true;
        p.scene.motion.settings.parked_sleep_s = 3.;
        let mut time = p.nap.asleep;
        while time < 3. - 0.021 {
            p.sample(mouse(vec2(90., 60.), 0));
            assert!(p.scene.motion.effects.sleep > 0.98);
            time += 1. / 60.;
        }
        for _ in 0..3 {
            p.sample(mouse(vec2(90., 60.), 0));
        }
        assert!(p.scene.motion.effects.sleep < 0.1);
        assert!((ground - p.last_ground.unwrap()).length() < 0.1);
        assert!(!p.scene.motion.ready_for_play());
        assert!(p.scene.motion.strike().is_none());
    }

    #[test]
    fn only_a_real_pat_wakes_a_parked_pet_including_edges_between_frames() {
        for skin in 0..3 {
            let mut pet = sleeping(skin);
            let ground = pet.last_ground.unwrap();
            pet.scene.motion.settings.parked_wake_chance = 100.;
            for t in 0..40 {
                pet.sample(Input {
                    skin,
                    ..mouse(ground + vec2(62., -57.), u8::from(t % 2 == 0))
                });
                assert!(pet.scene.motion.effects.sleep > 0.99);
            }
            let tip = face(&pet);
            for buttons in [1, 0] {
                pet.sample(Input {
                    skin,
                    paint: 0,
                    ..mouse(tip, buttons)
                });
            }
            pet.sample(Input {
                skin,
                ..mouse(vec2(100., 110.), 0)
            });
            assert!(pet.scene.motion.effects.sleep < 0.1, "skin {skin}");
            assert!((pet.last_ground.unwrap() - ground).length() < 0.1);
            assert!(pet.scene.motion.strike().is_none());
        }
    }
    #[test]
    fn refusing_a_pat_moves_the_tail_once_without_moving_the_sleeper() {
        for skin in 0..3 {
            let mut pet = sleeping(skin);
            let at = face(&pet);
            let ground = pet.last_ground.unwrap();
            pet.scene.motion.settings.parked_wake_chance = 0.;
            // With pickup disabled even a sustained press is one pat.
            pet.scene.motion.settings.pickup = false;
            let mut sweeps = 0;
            for t in 0..120 {
                let f = pet.sample(Input {
                    skin,
                    ..mouse(at, 1)
                });
                if let Some((offset, _)) = pet.scene.render.sleep_flick {
                    assert!((offset - (at - ground) * (190. / 146.)).length() < 0.01);
                    assert!(f.fps >= 60);
                    sweeps += 1;
                }
                assert!(pet.scene.motion.effects.sleep > 0.98);
                assert!(
                    (pet.last_ground.unwrap() - ground).length() < 0.1,
                    "{skin} {t}"
                );
            }
            assert!((47..=51).contains(&sweeps), "{sweeps}");
            pet.scene.motion.settings.parked_tail_reply = false;
            for button in [0, 1, 0] {
                pet.sample(Input {
                    skin,
                    ..mouse(at, button)
                });
                assert!(pet.scene.render.sleep_flick.is_none());
            }
        }
    }
}
