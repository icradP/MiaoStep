// SPDX-License-Identifier: AGPL-3.0-only
//! Screen-aware actions for the floating desktop pet. The system pointer
//! stays put; the pose and the visible contact are solved in the same frame.
use super::{Input, Tracking};
use crate::{
    Scene,
    pose::{self, Pose, Vec2, vec2, vec3},
    raster::smooth,
};
use std::collections::VecDeque;

fn ease(t: f32, a: f32, b: f32) -> f32 {
    smooth((t - a) / (b - a))
}

#[derive(Default)]
pub(super) struct Pounce {
    samples: VecDeque<(f64, Vec2)>,
    time: f64,
    elapsed: f32,
    duration: f32,
    power: f32,
    cooldown: f32,
}

impl Pounce {
    // Look at net pointer travel before pursuit/spacing divide it into
    // smaller steps. A shake or a steady slow stroke must not add up.
    pub fn advance(
        &mut self,
        raw: Vec2,
        dt: f32,
        tracking: &Tracking,
        blocked: bool,
        pressing: bool,
    ) {
        self.time += f64::from(dt);
        self.elapsed += dt;
        self.cooldown = (self.cooldown - dt).max(0.);
        if blocked {
            self.samples.clear();
            self.duration = 0.;
            return;
        }
        if self.elapsed < self.duration || self.cooldown > 0. {
            return;
        }
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| self.time - t >= 0.135)
        {
            self.samples.pop_front();
        }
        if raw == Vec2::ZERO {
            return;
        }
        self.samples.push_back((self.time, raw));
        let travel = self
            .samples
            .iter()
            .fold(Vec2::ZERO, |d, (_, v)| d + *v)
            .length();
        if travel < tracking.dash_min {
            return;
        }
        self.elapsed = 0.;
        self.power = 0.78 + 0.22 * smooth(travel / tracking.dash_min - 1.);
        self.duration = if pressing {
            (travel / 4400. + 0.07).clamp(0.24, 0.66)
        } else {
            ((travel / 1550. + 0.09) / (tracking.dash_speed * tracking.speed.sqrt()))
                .clamp(0.33, 0.92)
        };
        self.cooldown = self.duration + 0.12;
        self.samples.clear();
    }

    pub fn active(&self) -> bool {
        self.elapsed < self.duration
    }

    pub fn apply(&self, scene: &mut Scene, p: &mut Pose) {
        if self.elapsed >= self.duration {
            return;
        }
        let t = self.elapsed / self.duration;
        let cancel = scene
            .motion
            .strike()
            .map_or(1., |(_, u)| 1. - ease(u, 0., 0.23));
        let load = ease(t, 0., 0.085) * ease(t, 0.20, 0.085);
        let flight = ((t - 0.09) / 0.72).clamp(0., 1.);
        let height = 4. * flight * (1. - flight) * self.power;
        let land = ease(t, 0.70, 0.84) * ease(t, 1., 0.84);
        let extend = ease(t, 0.11, 0.33) * ease(t, 0.83, 0.58);
        let trail = ease(t, 0.04, 0.235) * ease(t, 0.91, 0.62);
        let mut q = pose::stand();
        q.squash = 1. - 0.13 * load - 0.11 * land - 0.035 * height;
        let pitch = height * (1. - 2. * flight);
        q.chest.y -= 8. * load + 9. * land + 2. * height - 4.2 * pitch;
        q.pelvis.y -= 6. * load + 5. * land;
        q.chest.z += 4.5 * extend;
        q.pelvis.z -= 4. * trail;
        q.head.y -= 11. * load + 13. * land + 9.5 * height - 6. * pitch;
        q.head.z += 7. * extend;
        q.head_pitch = 0.13 * (2. * flight - 1.) * height;
        // Keep the near iris visible as the eyes track a lateral throw.
        q.head_yaw = -0.34 * scene.motion.heading().sin() * extend;
        q.ear_pitch = [0.38 * height; 2];
        q.tail_lift = 0.18 - 0.35 * height - 0.93 * pitch + 1.10 * land;
        q.tail_curl_up = 0.2 - 0.88 * height;
        q.tail_side = 0.24 * p.tail_side;
        q.eye_open = p.eye_open;
        for (i, k) in [1., -1.].into_iter().enumerate() {
            q.paws[i] = vec3(
                k * (10. - 3. * extend),
                (13.7 + k * 2.2 + 5. * pitch) * extend,
                17. + (24. + k * 2.) * extend + 5. * land,
            );
            q.paws[i + 2] = vec3(
                k * 9.,
                (11. - k * 2. - 6. * pitch) * trail,
                -16. - (27. + 2. * k) * trail + 6. * land,
            );
            q.paw_curl[i] = (0.12 - pitch * 0.3) * extend;
            q.paw_curl[i + 2] = 1.37 * trail;
        }
        let blend = ease(t, 0., 0.12) * ease(t, 1., 0.78);
        *p = p.lerp(&q, blend * cancel);
        scene.render.lift = height * 25. * cancel;
        scene.render.flight = scene.render.flight.max(height * cancel);
    }
}

pub(super) fn strike(
    scene: &mut Scene,
    p: &mut Pose,
    yaw: f32,
    cursor: Vec2,
    input: Input,
    n: usize,
) -> bool {
    let click = scene.motion.strike();
    let grip = scene.motion.push_grip();
    if click.is_none() && grip.is_none() {
        return false;
    }
    let scale = n as f32 / 190.;
    let zoom = scene.cats[scene.index].cursor_scale;
    let delta = (cursor - vec2(95., 126.) * scale) / (scale * zoom);
    // Logical desktop distances projected onto the same axis as the rig.
    let units = input.scale / (scale * zoom);
    let edges = (delta.x - input.left * units, delta.x + input.right * units);
    let density = input.scale;
    let clip = (
        cursor.x - input.left * density,
        cursor.y - input.top * density,
        cursor.x + input.right * density,
        cursor.y + input.bottom * density,
    );
    let height = -delta.y;
    if let Some((_, weight)) = grip {
        let (sn, cs) = yaw.sin_cos();
        let px = scale * zoom;
        let radius = scene.cats[scene.index].paw;
        let spread = vec2(cs, -sn * 0.74) * ((4.65 + 3.5 * (1. - weight)) * radius * px);
        // A wall can move the torso further from the pointer. Reach up
        // at the top instead of stretching the forearms through the face.
        let away = (-cs).max(0.);
        let raised = if height > 30. + 50. * away {
            Some(if delta.x.abs() < 5. {
                if sn < -0.1 { -1. } else { 1. }
            } else {
                delta.x.signum()
            })
        } else {
            None
        };
        let limit = 65. + 15. * away;
        let target = if raised.is_none() && delta.length() > limit {
            vec2(95., 126.) * scale + delta.normalize_or_zero() * limit * px
        } else {
            cursor
        };
        scene.render.strike = Some(crate::model::Strike {
            target,
            mask: 3,
            pad_offset: spread,
            reach: weight,
            up: 0.,
            windup: 0.,
            edges,
            clip,
            raised,
        });
        return true;
    }
    let Some((mask, t)) = click else {
        return false;
    };
    let up = ease(height, 10., 38.);
    // Pick the shoulder facing the target. Directly overhead, either
    // side works, so preserve the usual left/right button preference.
    if height > 24. {
        let (sn, cs) = yaw.sin_cos();
        // A profile exposes the near foreleg; its screen direction
        // must not invert when the character turns past 90 degrees.
        let side = if delta.x.abs() >= 5. {
            delta.x.signum()
        } else if mask == 3 {
            0.
        } else if mask == 2 {
            -cs.signum()
        } else {
            cs.signum()
        };
        let paw = if mask == 3 {
            3
        } else if cs.abs() < 0.48 {
            if sn < 0. { 1 } else { 2 }
        } else if side * cs >= 0. {
            1
        } else {
            2
        };
        let weight = ease(t, 0., 0.16) * ease(t, 1., 0.67);
        let reach = ease(t, 0.045, 0.394) * ease(t, 0.956, 0.565);
        // Tip the head slightly away from the active wrist, leaving
        // the rear feet and the desktop anchor where they were.
        let mut watch = pose::stand();
        let right = vec3(cs, 0., sn);
        let high = height / delta.length();
        watch.head -= right * (side * (5. + 6. * high + 2. * sn.abs()) * reach);
        watch.head_pitch = -0.16;
        watch.head_roll = side * 0.095 * reach;
        watch.head.y += 1.5 * cs.max(0.) * reach;
        watch.chest.y += (6. + 2.5 * sn.abs()) * reach;
        watch.chest.z += 5.5 * sn.abs() * reach;
        watch.chest_roll = side * 0.13 * reach;
        watch.eye_open = p.eye_open;
        *p = p.lerp(&watch, weight);
        scene.hot = (cursor.x.round() as u32, cursor.y.round() as u32);
        scene.render.strike = Some(crate::model::Strike {
            target: cursor,
            pad_offset: Vec2::ZERO,
            clip,
            mask: paw,
            reach,
            up: 1.,
            edges,
            windup: 0.,
            raised: Some(side),
        });
        return true;
    }
    // Give the paw room to swing past the cheek. Cursor correction
    // starts on the downstroke, after the wind-up has actually finished.
    let both = mask == 3;
    let peak = if both { 0.27 } else { 0.24 };
    let wind = ease(t, 0.052, peak - 0.014) * ease(t, 0.4, peak + 0.066);
    if !both {
        let side = if mask == 1 { 1. } else { -1. };
        p.head.x -= 4.8 * side * wind;
        p.head.z -= (3. + 4. * yaw.sin().abs()) * wind;
        p.chest_roll += side * 0.05 * wind;
    }
    let fall = ((t - peak) / (0.40 - peak)).clamp(0., 1.);
    let reach = fall * fall * ease(t, 0.935, 0.58);
    // Keep the contact mark on the pointer. At the outermost pixel the
    // pad covers the target with its leading edge.
    let cat = &scene.cats[scene.index];
    let px = scale * zoom;
    let margin = cat.paw * px;
    // Keep the midpoint on the click. In profile one paw is further
    // back, so their separation projects partly onto the vertical axis.
    let pad_offset = if both {
        vec2(yaw.cos(), -0.60 * yaw.sin()) * (5.65 * margin)
    } else {
        Vec2::ZERO
    };
    let inset = |d: f32, spread: f32| (margin * 2.65 + spread.abs() - d * density).max(0.);
    let offset = vec2(
        inset(input.left, pad_offset.x) - inset(input.right, pad_offset.x),
        inset(input.top, pad_offset.y) - inset(input.bottom, pad_offset.y),
    );
    if cursor.x >= 0. && cursor.y >= 0. && cursor.x < n as f32 && cursor.y < n as f32 {
        scene.hot = (cursor.x.round() as u32, cursor.y.round() as u32);
        scene.render.strike = Some(crate::model::Strike {
            target: cursor + offset,
            pad_offset,
            clip,
            mask,
            reach,
            up,
            edges,
            windup: wind,
            raised: None,
        });
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Pet;

    fn sample(x: f32, y: f32) -> Input {
        Input {
            x,
            y,
            left: x,
            top: y,
            right: 1920. - x,
            bottom: 1080. - y,
            scale: 2.,
            points: 224.,
            paint: 1,
            dt: 1. / 60.,
            ..Input::default()
        }
    }

    #[test]
    fn rapid_pointer_travel_launches_one_pounce_and_lands() {
        let cfg = Tracking::default();
        for hz in [30, 60, 120, 144] {
            let mut jump = Pounce::default();
            let dt = 1. / hz as f32;
            for dir in [-1., 1.].into_iter().cycle().take(hz) {
                jump.advance(vec2(dir * 75., 0.), dt, &cfg, false, false);
            }
            assert_eq!(jump.duration, 0.);
            for _ in 0..hz {
                jump.advance(vec2(750. * dt, 0.), dt, &cfg, false, false);
            }
            assert_eq!(jump.duration, 0.);
            for _ in 0..hz / 10 {
                jump.advance(vec2(-5500. * dt, 2700. * dt), dt, &cfg, false, false);
            }
            assert!(jump.duration > 0.);
            let mut pet = Pet::new();
            let mut peak = 0f32;
            for _ in 0..hz {
                jump.advance(Vec2::ZERO, dt, &cfg, false, false);
                let mut p = pose::stand();
                pet.scene.render.lift = 0.;
                jump.apply(&mut pet.scene, &mut p);
                peak = peak.max(pet.scene.render.lift);
                if pet.scene.render.lift > 18. {
                    assert!(p.paws[0].z > 35. && p.paws[2].z < -40.);
                }
            }
            assert!(peak >= 18. && pet.scene.render.lift == 0.);
        }
    }

    #[test]
    fn clicks_swing_past_the_cheek_then_plant_and_release() {
        for (skin, hz, points, scale) in [
            (0, 30, 152, 1),
            (0, 60, 152, 2),
            (0, 144, 190, 1),
            (1, 60, 190, 1),
            (2, 60, 224, 1),
        ] {
            for button in [1, 2, 4] {
                let mut pet = Pet::new();
                let input = Input {
                    skin,
                    points: points as f32,
                    scale: scale as f32,
                    dt: 1. / hz as f32,
                    ..sample(800., 410.)
                };
                for _ in 0..hz / 2 {
                    pet.sample(input);
                }
                let base = pet.scene.render.forepaws;
                let px = points as f32 * scale as f32 / 190.
                    * pet.scene.cats[skin as usize].cursor_scale;
                let mut lifted = [false; 2];
                let mut hit = false;
                for tick in 0..hz {
                    let frame = pet.sample(Input {
                        buttons: if tick < hz * 2 / 5 { button } else { 0 },
                        ..input
                    });
                    if let Some((mask, t)) = pet.scene.motion.strike() {
                        let (hx, hy) = pet.scene.render.head_pos;
                        for (i, (x, y)) in pet.scene.render.forepaws.into_iter().enumerate() {
                            if mask & (1 << i) == 0 {
                                continue;
                            }
                            let side = if i == 0 { 1. } else { -1. };
                            if (0.15..0.32).contains(&t)
                                && (x - hx) * side > 33. * px
                                && y < hy + 3. * px
                                && base[i].1 - y > 37. * px
                            {
                                lifted[i] = true;
                            }
                            if (0.4..=0.55).contains(&t) {
                                assert!(
                                    lifted[i],
                                    "no wind-up for skin {skin}, button {button}, {hz}Hz"
                                );
                                let (mx, my) = if mask == 3 {
                                    let [(ax, ay), (bx, by)] = pet.scene.render.forepaws;
                                    assert!((ax - bx).hypot(ay - by) > 8. * px);
                                    ((ax + bx) * 0.5, (ay + by) * 0.5)
                                } else {
                                    (x, y)
                                };
                                let miss = (frame.x + mx / scale as f32)
                                    .hypot(frame.y + my / scale as f32);
                                assert!(miss < 1., "miss {miss} at {t}");
                                hit = true;
                            }
                        }
                    }
                }
                assert!(hit && pet.scene.motion.strike().is_none());
                for (rest, after) in base.into_iter().zip(pet.scene.render.forepaws) {
                    assert!((rest.0 - after.0).hypot(rest.1 - after.1) < 4. * px);
                }
            }
        }
    }

    #[test]
    fn middle_and_chord_share_one_paired_impact_and_holds_only_squint_after_a_delay() {
        for (first, held) in [(1, 1), (2, 2), (4, 4), (3, 3), (1, 3), (2, 3)] {
            let mut pet = Pet::new();
            let input = Input {
                points: 152.,
                scale: 1.,
                ..sample(816., 416.)
            };
            for _ in 0..35 {
                pet.sample(input);
            }
            let mut count = 0;
            let mut lit = false;
            for i in 0..76 {
                let buttons = if i < 2 {
                    first
                } else if i < 49 {
                    held
                } else {
                    0
                };
                let f = pet.sample(Input { buttons, ..input });
                let r = &pet.scene.render;
                let now = pet.scene.motion.contact().is_some();
                if now && !lit {
                    count += 1;
                    let hit = r.strike.unwrap();
                    assert!(hit.reach > 0.99 && hit.mask == held.min(3));
                    let [(x0, y0), (x1, y1)] = r.forepaws;
                    if hit.mask == 3 {
                        assert!((x1 - x0).abs() > 7.);
                        assert!((f.x + 0.5 * (x0 + x1)).hypot(f.y + 0.5 * (y0 + y1)) < 1.);
                    }
                    let n = f.pixels as usize;
                    let mut pixels = vec![0; n * n];
                    crate::fx::paw_contact(
                        &mut pixels,
                        n,
                        hit,
                        r.forepaws,
                        pet.scene.motion.contact().unwrap(),
                    );
                    let mut left = false;
                    let mut right = false;
                    for (idx, color) in pixels.iter().enumerate() {
                        if color >> 24 < 80 {
                            continue;
                        }
                        let dx = (idx % n) as f32 + f.x;
                        left |= dx < -4.;
                        right |= dx > 4.;
                    }
                    assert!(left && right);
                }
                if i < 9 {
                    assert!(r.squint < 0.01);
                }
                if i == 17 || i == 51 {
                    assert!((0.02..0.99).contains(&r.squint));
                }
                if i == 46 {
                    assert!(r.squint > 0.95 && !now);
                }
                lit = now;
            }
            assert_eq!(count, 1);
            assert!(pet.scene.render.squint < 0.01);
        }
    }

    #[test]
    fn unreachable_clicks_emit_the_pulse_at_the_pad_not_the_cursor() {
        let mut pet = Pet::new();
        let input = Input {
            points: 152.,
            scale: 2.,
            ..sample(648., 1.)
        };
        for _ in 0..48 {
            pet.sample(input);
        }
        let mut burst = false;
        for tick in 0..35 {
            let f = pet.sample(Input {
                buttons: u8::from(tick < 3),
                ..input
            });
            let r = &pet.scene.render;
            assert!(r.squint < 0.01);
            assert_eq!(r.lift, 0.);
            if let (Some(hit), Some(impact)) = (r.strike, pet.scene.motion.contact())
                && !burst
            {
                let n = f.pixels as usize;
                let mut pixels = vec![0; n * n];
                let (px, py) = r.forepaws[usize::from(hit.mask == 2)];
                crate::fx::paw_contact(&mut pixels, n, hit, r.forepaws, impact);
                for (i, color) in pixels.iter().enumerate() {
                    if color >> 24 == 0 {
                        continue;
                    }
                    let (x, y) = ((i % n) as f32, (i / n) as f32);
                    assert!((x - px).hypot(y - py) < 34.);
                    assert!((x - hit.target.x).hypot(y - hit.target.y) > 16.);
                    burst = true;
                }
            }
        }
        assert!(burst);
    }

    #[test]
    fn chasing_a_flick_squints_then_relaxes_on_landing() {
        for skin in 0..3 {
            let mut pet = Pet::new();
            let start = Input {
                skin,
                points: 152.,
                scale: 1.,
                ..sample(148., 440.)
            };
            let end = Input {
                skin,
                points: 152.,
                scale: 1.,
                ..sample(950., 440.)
            };
            for _ in 0..35 {
                pet.sample(start);
            }
            let mut middle = false;
            let mut peak = false;
            for _ in 0..75 {
                pet.sample(end);
                let r = &pet.scene.render;
                middle |= (0.02..0.98).contains(&r.squint);
                peak |= r.lift > 16. && r.squint > 0.95;
            }
            assert!(middle && peak);
            assert!(pet.scene.render.squint < 0.01);
        }
    }

    #[test]
    fn rapid_alternating_clicks_each_get_a_full_swing() {
        let mut pet = Pet::new();
        let input = Input {
            points: 152.,
            scale: 1.,
            ..sample(540., 380.)
        };
        for _ in 0..36 {
            pet.sample(input);
        }
        let mut strokes = Vec::new();
        let mut last = 0;
        for tick in 0..73 {
            let buttons = match tick {
                0..=2 => 1,
                6..=8 => 2,
                13..=15 => 1,
                _ => 0,
            };
            pet.sample(Input { buttons, ..input });
            if let Some((mask, t)) = pet.scene.motion.strike()
                && mask != last
                && (0.18..0.29).contains(&t)
            {
                let i = usize::from(mask == 2);
                let (x, y) = pet.scene.render.forepaws[i];
                let (hx, hy) = pet.scene.render.head_pos;
                assert!((x - hx).abs() > 22. && y < hy + 4.);
                last = mask;
                strokes.push(mask);
            }
        }
        assert_eq!(strokes, vec![1, 2, 1]);
    }

    #[test]
    fn a_wide_swing_keeps_the_pad_inside_both_screen_edges() {
        for (x, button) in [(0., 2), (1919., 1)] {
            let mut pet = Pet::new();
            let input = Input {
                points: 152.,
                scale: 1.,
                ..sample(x, 410.)
            };
            for _ in 0..45 {
                pet.sample(input);
            }
            let mut raised = false;
            for tick in 0..37 {
                let f = pet.sample(Input {
                    buttons: if tick < 4 { button } else { 0 },
                    ..input
                });
                if let Some(hit) = pet.scene.render.strike
                    && hit.windup > 0.85
                {
                    let paw = pet.scene.render.forepaws[usize::from(button == 2)];
                    let tx = x + f.x + paw.0;
                    assert!((3.5..=1916.5).contains(&tx), "clipped at {tx}");
                    raised = true;
                }
            }
            assert!(raised);
        }
    }

    #[test]
    fn high_pats_stay_grounded_and_normal_clicks_still_reach_the_pointer() {
        for skin in 0..3 {
            for (scale, points, x, y, mask) in [
                (1, 152, 0., 0., 1),
                (2, 224, 1919., 1., 2),
                (2, 190, 630., 0., 1),
                (1, 190, 690., 26., 3),
                (2, 224, 765., 450., 1),
            ] {
                let mut pet = Pet::new();
                let input = Input {
                    skin,
                    scale: scale as f32,
                    points: points as f32,
                    ..sample(x, y)
                };
                for i in 0..45 {
                    pet.sample(Input {
                        paint: u8::from(i >= 40),
                        ..input
                    });
                }
                let mut reached = 0;
                for tick in 0..75 {
                    let frame = pet.sample(Input {
                        buttons: if tick < 40 { mask } else { 0 },
                        ..input
                    });
                    let Some((paws, t)) = pet.scene.motion.strike() else {
                        continue;
                    };
                    if !(0.4..=0.55).contains(&t) {
                        continue;
                    }
                    reached += 1;
                    if y < 100. {
                        assert_eq!(paws, mask);
                        assert_eq!(pet.scene.render.lift, 0.);
                        assert!(
                            pet.scene
                                .render
                                .strike
                                .is_some_and(|hit| hit.raised.is_some())
                        );
                    } else {
                        assert_eq!(pet.scene.render.lift, 0.);
                        assert_eq!(paws, mask);
                        let (a, b) = pet.scene.render.forepaws[0];
                        let miss = (frame.x + a / scale as f32).hypot(frame.y + b / scale as f32);
                        assert!(miss < 5., "ground strike missed by {miss}");
                    }
                    let actual = vec2(frame.x, frame.y)
                        + vec2(pet.scene.hot.0 as f32, pet.scene.hot.1 as f32) / scale as f32;
                    assert!(actual.length() <= 0.8, "miss {actual:?} {skin} {x} {y} {t}");
                }
                assert!(reached > 6);
                assert!(pet.scene.render.strike.is_none());
                assert_eq!(pet.scene.render.lift, 0.);
            }
        }
    }

    #[test]
    fn upper_pats_sweep_toward_the_actual_cursor_then_retract() {
        for skin in 0..3 {
            for dx in [-58., 0., 58.] {
                let mut pet = Pet::new();
                if dx != 0. {
                    pet.tracking.fixed = Some(vec2(-dx, 0.).normalize_or_zero());
                    pet.tracking.gap = dx.abs();
                }
                let idle = Input {
                    skin,
                    scale: 1.,
                    points: 190.,
                    ..sample(650., 1.)
                };
                for _ in 0..55 {
                    pet.sample(idle);
                }
                let before = pet.scene.render.forepaws;
                let base = pet.sample(idle);
                let mut swung = false;
                for tick in 0..47 {
                    let f = pet.sample(Input {
                        buttons: u8::from(tick < 3),
                        ..idle
                    });
                    assert_eq!(pet.scene.render.lift, 0.);
                    if let Some(hit) = pet.scene.render.strike
                        && hit.reach > 0.98
                    {
                        let i = if hit.mask == 1 { 0 } else { 1 };
                        let (x, y) = pet.scene.render.forepaws[i];
                        let step = vec2(x - before[i].0, y - before[i].1);
                        let toward = vec2(-base.x - before[i].0, -base.y - before[i].1);
                        assert!(
                            step.y < -15. && step.dot(toward) > 0.,
                            "wrong height {skin} {dx} step {step:?}"
                        );
                        if dx != 0. {
                            assert!(step.x * dx > 0., "wrong direction {skin} {dx} {step:?}");
                        }
                        assert!((x + f.x).hypot(y + f.y) < toward.length());
                        assert!((x + f.x).hypot(y + f.y) > 5., "overextended");
                        swung = true;
                    }
                }
                assert!(swung && pet.scene.render.strike.is_none());
                for (before, after) in before.into_iter().zip(pet.scene.render.forepaws) {
                    assert!((after.1 - before.1).abs() < 10.);
                }
            }
        }
    }

    #[test]
    fn high_clicks_do_not_close_a_wide_fixed_follow_distance() {
        for position in [vec2(1., 0.), vec2(-1., 0.), vec2(0., 1.)] {
            let mut pet = Pet::new();
            pet.tracking.fixed = Some(position);
            pet.tracking.gap = 160.;
            let input = Input {
                points: 152.,
                scale: 1.,
                ..sample(810., 1.)
            };
            for _ in 0..50 {
                pet.sample(input);
            }
            let initial = pet.sample(input);
            let mut impact = false;
            for tick in 0..60 {
                let f = pet.sample(Input {
                    buttons: u8::from(tick < 3),
                    ..input
                });
                if tick < 8 {
                    assert!(
                        (f.x - initial.x).hypot(f.y - initial.y) < 0.1,
                        "edge pat slid at {tick}: {} {} vs {} {}",
                        f.x,
                        f.y,
                        initial.x,
                        initial.y
                    );
                }
                if !impact && pet.scene.motion.contact().is_some() {
                    assert!(
                        pet.scene
                            .render
                            .strike
                            .is_some_and(|hit| hit.raised.is_some())
                    );
                    assert_eq!(pet.scene.render.lift, 0.);
                    impact = true;
                }
            }
            assert!(impact);
        }
    }

    #[test]
    fn two_short_clicks_between_draws_produce_two_grounded_pats_on_every_skin() {
        for skin in 0..3 {
            let mut pet = Pet::new();
            let idle = Input {
                skin,
                points: 152.,
                scale: 1.,
                ..sample(760., 1.)
            };
            for _ in 0..32 {
                pet.sample(idle);
            }
            let mut hits = 0;
            let mut hit = false;
            let mut peak = 0f32;
            for tick in 0..122 {
                // Events from the global monitor do not draw or supply a screen.
                let event = tick == 0 || tick == 7;
                if event {
                    for buttons in [1, 0] {
                        pet.sample(Input {
                            x: idle.x,
                            y: idle.y,
                            buttons,
                            skin,
                            dt: 0.003,
                            points: idle.points,
                            scale: idle.scale,
                            ..Input::default()
                        });
                    }
                }
                pet.sample(Input {
                    dt: idle.dt - if event { 0.006 } else { 0. },
                    ..idle
                });
                peak = peak.max(pet.scene.render.lift);
                let now = pet.scene.motion.contact().is_some();
                if now && !hit {
                    hits += 1;
                    assert!(
                        pet.scene
                            .render
                            .strike
                            .is_some_and(|hit| hit.raised.is_some())
                    );
                }
                hit = now;
            }
            assert_eq!(hits, 2, "skin {skin}");
            assert_eq!(peak, 0.);
        }
    }

    #[test]
    fn switching_skins_and_fast_travel_with_an_edge_click_do_not_trigger_a_leap() {
        for skin in 0..3 {
            let mut pet = Pet::new();
            let top = Input {
                scale: 1.,
                points: 152.,
                ..sample(1500., 1.)
            };
            for _ in 0..36 {
                pet.sample(top);
            }
            for _ in 0..30 {
                pet.sample(Input { buttons: 1, ..top });
            }
            assert_eq!(pet.scene.render.lift, 0.);
            pet.sample(Input {
                skin,
                buttons: 1,
                ..top
            });
            assert_eq!(pet.scene.render.lift, 0.);
            pet.sample(Input { skin, ..top });
            for i in 0..70 {
                pet.sample(Input {
                    buttons: u8::from(i == 0),
                    skin,
                    scale: 1.,
                    points: 152.,
                    ..sample(160., 1.)
                });
                assert_eq!(pet.scene.render.lift, 0.);
            }
        }
    }

    #[test]
    fn short_taps_at_both_corners_keep_the_face_on_screen() {
        for x in [0., 1919.] {
            let mut pet = Pet::new();
            let input = Input {
                scale: 1.,
                points: 190.,
                ..sample(x, 1.)
            };
            for _ in 0..36 {
                pet.sample(input);
            }
            let mut peak = 0f32;
            for tick in 0..68 {
                let frame = pet.sample(Input {
                    buttons: u8::from(tick < 3),
                    ..input
                });
                let (hx, hy) = pet.scene.render.head_pos;
                let head = x + frame.x + hx;
                assert!(
                    head > 20. && head < 1900. && frame.y + hy > 18.,
                    "{x} {tick} {head} {}",
                    frame.y + hy
                );
                peak = peak.max(pet.scene.render.lift);
                if tick > 55 {
                    let dx = frame.x + input.points * 0.5;
                    assert!(if x < 10. { dx > 0. } else { dx < 0. });
                }
            }
            assert_eq!(peak, 0.);
        }
    }

    #[test]
    fn dragging_after_a_held_high_pat_uses_the_normal_drag_threshold() {
        let mut pet = Pet::new();
        let input = Input {
            points: 152.,
            scale: 1.,
            ..sample(810., 1.)
        };
        for tick in 0..90 {
            pet.sample(Input {
                buttons: u8::from(tick >= 30),
                ..input
            });
            assert_eq!(pet.scene.render.lift, 0.);
        }
        pet.sample(Input {
            x: 880.,
            left: 880.,
            right: 1040.,
            buttons: 1,
            peak: 70.,
            ..input
        });
        assert!(pet.scene.motion.is_dragging());
        assert!(pet.scene.motion.strike().is_none());
        assert_eq!(pet.scene.render.lift, 0.);
    }

    #[test]
    fn contact_and_roll_cancel_airborne_poses_cleanly() {
        let mut pet = Pet::new();
        pet.sample(sample(95., 450.));
        for _ in 0..13 {
            pet.sample(sample(955., 450.));
        }
        assert!(pet.scene.render.lift > 6.);
        pet.sample(Input {
            wheel: 120,
            ..sample(955., 450.)
        });
        assert_eq!(pet.scene.render.lift, 0.);
        assert!(pet.scene.render.strike.is_none());
    }
}
