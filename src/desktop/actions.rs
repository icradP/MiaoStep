// SPDX-License-Identifier: AGPL-3.0-only
//! Screen-aware actions for the floating desktop pet. The system pointer
//! stays put; the pose and the visible contact are solved in the same frame.
use super::Input;
use crate::{
    Scene,
    pose::{self, Pose, Vec2, vec2, vec3},
    raster::smooth,
};

fn ease(t: f32, a: f32, b: f32) -> f32 {
    smooth((t - a) / (b - a))
}

#[derive(Default)]
pub(super) struct AirPat {
    start: Option<f32>,
}

pub(super) struct Swing {
    mask: u8,
    lift: f32,
    drop: f32,
}

impl AirPat {
    pub fn advance(
        &mut self,
        motion: &mut crate::motion::Motion,
        flight: Option<(Vec2, f32)>,
        cursor: Vec2,
        size: f32,
    ) -> Option<Swing> {
        // The pointer can change direction after takeoff. A click at a
        // different point must wait for that point's own approach.
        let target = flight.filter(|(at, _)| (*at - cursor).length() <= size * 0.075);
        let Some(((_, phase), mask)) = target.zip(motion.landing_paw()) else {
            self.start = None;
            return None;
        };
        if phase >= 1. {
            self.start = None;
            motion.land_press();
            return None;
        }
        // A queued click peaks at the apex. A late click uses only the
        // remaining descent; shorten its swing rather than replaying it.
        let start = *self.start.get_or_insert(phase.max(0.29));
        let u = ((phase - start) / (1. - start)).clamp(0., 1.);
        let lift = ease(u, 0., 0.30) * ease(u, 0.98, 0.43) * ease(1. - start, 0.05, 0.33);
        let drop = ((u - 0.62) / 0.38).clamp(0., 1.).powi(2);
        (u > 0.).then_some(Swing { mask, lift, drop })
    }
}

pub(super) fn strike(
    scene: &mut Scene,
    p: &mut Pose,
    yaw: f32,
    cursor: Vec2,
    input: Input,
    n: usize,
    swing: Option<Swing>,
) -> bool {
    let click = scene.motion.strike();
    let grip = scene.motion.push_grip();
    if click.is_none() && grip.is_none() && swing.is_none() {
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
        // The grip can still be easing in when the preceding long press
        // already put both pads on the pointer. Keep that contact.
        let reach = weight.max(scene.motion.press_extension() * scene.motion.settings.drag_reach);
        let spread = vec2(cs, -sn * 0.74) * ((4.65 + 3.5 * (1. - reach)) * radius * px);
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
            partner: 0.,
            pad_offset: spread,
            reach,
            up: 0.,
            windup: 0.,
            edges,
            clip,
            raised,
        });
        return true;
    }
    if let Some(Swing { mask, lift, drop }) = swing {
        let side = match mask {
            1 => 1.,
            2 => -1.,
            _ => 0.,
        };
        p.head.x -= 4. * side * lift;
        p.head.z -= 7. * lift;
        p.head.y += 4. * lift;
        p.chest_roll += side * 0.08 * lift;
        for (i, k) in [1., -1.].into_iter().enumerate() {
            if mask & (1 << i) == 0 {
                continue;
            }
            p.paws[i] = p.paws[i].lerp(vec3(16. * k, 33., 29.), lift);
            p.paw_curl[i] += (0.62 - p.paw_curl[i]) * lift;
        }
        // Keep the elbow bent while the marker is still far ahead. Only
        // pull the pad toward the exact hotspot when it comes within reach.
        let reach = drop * ease(delta.length(), 73., 41.);
        let pad_offset = if mask == 3 {
            vec2(yaw.cos(), -0.60 * yaw.sin()) * (5.65 * scene.cats[scene.index].paw * scale * zoom)
        } else {
            Vec2::ZERO
        };
        scene.render.strike = Some(crate::model::Strike {
            target: cursor,
            mask,
            partner: 0.,
            pad_offset,
            reach,
            up: 0.,
            windup: lift * 0.82,
            edges,
            clip,
            raised: None,
        });
        return true;
    }
    let Some((mask, t)) = click else {
        return false;
    };
    // From a clear spot the real pointer can be outside the sprite.
    // Swing in its direction within arm's reach without pulling the
    // body back onto the control or stretching a paw across the face.
    let cursor = if scene.motion.clear_spot.is_some() && delta.length() > 48. {
        vec2(95., 126.) * scale + delta.normalize_or_zero() * (48. * scale * zoom)
    } else {
        cursor
    };
    let extension = scene.motion.press_extension();
    let partner = if mask == 3 { 0. } else { extension };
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
        // Preserve the high reach while transferring the same load
        // to the hindquarters as on a ground-level press.
        watch.pelvis = watch.pelvis.lerp(p.pelvis, extension);
        watch.tail_lift += (p.tail_lift - watch.tail_lift) * extension;
        watch.eye_open = p.eye_open;
        *p = p.lerp(&watch, weight);
        let max_px = n.saturating_sub(1) as f32;
        scene.hot = (
            cursor.x.round().clamp(0., max_px) as u32,
            cursor.y.round().clamp(0., max_px) as u32,
        );
        scene.render.strike = Some(crate::model::Strike {
            target: cursor,
            pad_offset: Vec2::ZERO,
            clip,
            mask: paw,
            partner,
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
    let spread = if both { 1. } else { partner };
    let pad_offset = vec2(yaw.cos(), -0.60 * yaw.sin()) * (5.65 * margin * spread);
    let inset = |d: f32, spread: f32| (margin * 2.65 + spread.abs() - d * density).max(0.);
    let offset = vec2(
        inset(input.left, pad_offset.x) - inset(input.right, pad_offset.x),
        inset(input.top, pad_offset.y) - inset(input.bottom, pad_offset.y),
    );
    if cursor.x >= 0. && cursor.y >= 0. && cursor.x < n as f32 && cursor.y < n as f32 {
        let max_px = n.saturating_sub(1) as f32;
        scene.hot = (
            cursor.x.round().clamp(0., max_px) as u32,
            cursor.y.round().clamp(0., max_px) as u32,
        );
        scene.render.strike = Some(crate::model::Strike {
            target: cursor + offset,
            pad_offset,
            clip,
            mask,
            partner,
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
    fn long_bows_bring_both_pads_together_at_the_pointer() {
        for skin in 0..3 {
            for button in [1, 2, 3, 4] {
                let mut pet = Pet::new();
                for tick in 0..130 {
                    let x = 590. + tick.min(32) as f32 * 3.;
                    let f = pet.sample(Input {
                        skin,
                        points: 152.,
                        scale: 2.,
                        paint: u8::from(tick > 60),
                        buttons: if tick >= 48 { button } else { 0 },
                        ..sample(x, 490.)
                    });
                    if tick < 85 {
                        continue;
                    }
                    let [left, right] = pet.scene.render.forepaws;
                    let contact = ((left.0 + right.0) * 0.5, (left.1 + right.1) * 0.5);
                    assert!((left.0 - right.0).hypot(left.1 - right.1) > 5.);
                    let miss = (f.x + contact.0 * 0.5).hypot(f.y + contact.1 * 0.5);
                    assert!(
                        miss < 0.1,
                        "skin {skin}, key {button}, frame {tick}, drift {miss}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_stationary_hold_clears_the_cursor_and_chooses_the_inside_at_each_wall() {
        for (skin, points) in [(0, 48.), (1, 112.), (2, 256.)] {
            for x in [1., 780., 1919.] {
                let mut pet = Pet::new();
                let input = Input {
                    skin,
                    points,
                    buttons: 1,
                    ..sample(x, 410.)
                };
                for tick in 0..120 {
                    let f = pet.sample(Input {
                        paint: u8::from(tick % 6 == 0 || tick == 119),
                        ..input
                    });
                    if f.pixels == 0 || tick < 50 {
                        continue;
                    }
                    if x == 780. {
                        let [a, b] = pet.scene.render.forepaws;
                        let at = vec2(f.x, f.y) + vec2(a.0 + b.0, a.1 + b.1) / 4.;
                        assert!(at.length() < 0.1, "skin {skin}, tick {tick}, drift {at:?}");
                    }
                    if tick == 119 {
                        let dx = f.x + points * 0.5;
                        assert!(dx.abs() > 0.20 * points && dx.abs() < 0.31 * points + 2.);
                        assert!(if x < 10. {
                            dx > 0.
                        } else {
                            x < 1900. || dx < 0.
                        });
                    }
                }
            }
        }
    }

    #[test]
    fn a_held_pair_stays_at_the_pointer_through_drag_start_stop_and_restart() {
        for skin in 0..3 {
            let mut pet = Pet::new();
            for tick in 0..135 {
                let x = 560.
                    + 4. * (tick as f32 - 65.).clamp(0., 24.)
                    + 2. * (tick as f32 - 112.).max(0.);
                let f = pet.sample(Input {
                    skin,
                    buttons: 1,
                    paint: u8::from(tick >= 55),
                    ..sample(x, 440.)
                });
                if tick >= 55 {
                    let [a, b] = pet.scene.render.forepaws;
                    let at = vec2(f.x, f.y) + vec2(a.0 + b.0, a.1 + b.1) / 4.;
                    assert!(at.length() < 0.1, "skin {skin}, tick {tick}, drift {at:?}");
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

    fn landing_case(portal: bool) -> Pet {
        let mut pet = Pet::new();
        let cfg = &mut pet.scene.motion.settings;
        cfg.dash = !portal;
        cfg.portal = portal;
        cfg.bubble = false;
        pet
    }

    fn air_phase(pet: &Pet) -> Option<f32> {
        pet.portal
            .as_ref()
            .and_then(|portal| portal.landing())
            .or_else(|| pet.pounce.landing())
            .map(|(_, phase)| phase)
    }

    #[test]
    fn a_landing_click_swings_on_the_descent_and_hits_exactly_once() {
        for portal in [false, true] {
            for (key, hz, skin) in [(1, 60, 0), (2, 30, 1), (3, 120, 2), (4, 144, 0)] {
                let mut pet = landing_case(portal);
                let input = Input {
                    skin,
                    points: 112.,
                    scale: 1.,
                    dt: 1. / hz as f32,
                    ..sample(230., 450.)
                };
                pet.sample(input);
                let end = Input {
                    x: 1120.,
                    left: 1120.,
                    right: 800.,
                    ..input
                };
                let mut raised = 0f32;
                let mut hits = 0;
                let mut active = false;
                let mut visited = false;
                for tick in 0..2 * hz {
                    let f = pet.sample(Input {
                        buttons: if tick < 2 { key } else { 0 },
                        ..end
                    });
                    let phase = air_phase(&pet);
                    if let Some(t) = phase {
                        visited = true;
                        if t < 1. {
                            assert!(pet.scene.motion.pending_strike());
                            assert!(pet.scene.motion.contact().is_none());
                            if (0.40..0.66).contains(&t) {
                                let swing = pet.scene.render.strike.unwrap();
                                assert_eq!(swing.mask, key.min(3));
                                assert_eq!(swing.reach, 0.);
                                raised = raised.max(swing.windup);
                            }
                        }
                    }
                    let hit = pet.scene.motion.contact().is_some();
                    if hit && !active {
                        hits += 1;
                        assert_eq!(phase, Some(1.), "portal {portal}, key {key}, tick {tick}");
                        assert!(!pet.scene.motion.pending_strike());
                        assert_eq!(pet.scene.render.lift, 0.);
                        let strike = pet.scene.render.strike.unwrap();
                        assert!(strike.windup == 0. && strike.reach > 0.99);
                        let [l, r] = pet
                            .scene
                            .render
                            .forepaws
                            .map(|(x, y)| vec2(x + f.x, y + f.y));
                        let at = match key {
                            1 => l,
                            2 => r,
                            _ => (l + r) * 0.5,
                        };
                        assert!(at.length() < 0.1, "portal {portal}, key {key}, miss {at:?}");
                    }
                    if hits > 0 {
                        assert!(pet.scene.motion.strike().is_none_or(|(_, t)| t >= 0.40));
                    }
                    active = hit;
                }
                assert!(
                    visited && raised > 0.65 && hits == 1,
                    "portal {portal}, key {key}, raised {raised}, hits {hits}"
                );
            }
        }
    }

    #[test]
    fn late_button_edges_survive_between_paints_and_obey_effect_switches() {
        for portal in [false, true] {
            for fx in [false, true] {
                let mut pet = landing_case(portal);
                pet.scene.motion.settings.impact_fx = fx;
                let input = Input {
                    points: 152.,
                    scale: 1.,
                    ..sample(164., 560.)
                };
                pet.sample(input);
                let end = Input {
                    x: 1150.,
                    left: 1150.,
                    right: 770.,
                    ..input
                };
                let mut down = false;
                let mut landed = false;
                for _ in 0..120 {
                    let press = !down && air_phase(&pet).is_some_and(|t| t > 0.68);
                    pet.sample(Input {
                        paint: u8::from(!press),
                        buttons: u8::from(press),
                        ..end
                    });
                    down |= press;
                    if air_phase(&pet) == Some(1.) {
                        landed = true;
                        assert!(down && !pet.scene.motion.pending_strike());
                        assert_eq!(pet.scene.motion.contact().is_some(), fx);
                        let hit = pet.scene.render.strike.unwrap();
                        assert_eq!((hit.mask, hit.reach), (1, 1.));
                    }
                }
                assert!(landed && pet.scene.motion.strike().is_none());
            }
        }
    }

    #[test]
    fn only_the_first_physical_click_is_spent_on_touchdown() {
        for portal in [false, true] {
            for held in [false, true] {
                let mut pet = landing_case(portal);
                let input = Input {
                    points: 152.,
                    scale: 1.,
                    paint: 0,
                    ..sample(205., 440.)
                };
                pet.sample(input);
                let mut count = 0;
                let mut last = 0.;
                let mut saw_hold = false;
                for tick in 0..140 {
                    let buttons = u8::from(if held {
                        tick < 95
                    } else {
                        tick == 0 || tick == 6
                    });
                    pet.sample(Input {
                        x: 1260.,
                        buttons,
                        ..input
                    });
                    let m = &pet.scene.motion;
                    if m.effects.impact > last {
                        count += 1;
                        assert_eq!(air_phase(&pet) == Some(1.), count == 1);
                    }
                    last = m.effects.impact;
                    saw_hold |= m.press_extension() > 0.9;
                }
                assert_eq!(count, if held { 1 } else { 2 });
                assert_eq!(saw_hold, held);
            }
        }
    }

    #[test]
    fn a_click_far_beyond_the_committed_landing_waits_for_its_own_target() {
        for portal in [false, true] {
            let mut pet = landing_case(portal);
            let input = Input {
                points: 152.,
                scale: 1.,
                paint: 0,
                ..sample(140., 390.)
            };
            pet.sample(input);
            let mut clicked = false;
            let mut first = false;
            let mut hit = false;
            for _ in 0..240 {
                let down = !clicked && air_phase(&pet).is_some_and(|t| t > 0.30);
                clicked |= down;
                pet.sample(Input {
                    x: if clicked { 1820. } else { 925. },
                    buttons: u8::from(down),
                    ..input
                });
                if air_phase(&pet) == Some(1.) && !first {
                    assert!(pet.scene.motion.contact().is_none());
                    first = true;
                }
                if pet.scene.motion.contact().is_some() {
                    assert!(first && pet.pursuit.behind.length() < 13.);
                    hit = true;
                }
            }
            assert!(clicked && first && hit);
        }
    }

    #[test]
    fn chasing_a_flick_squints_then_relaxes_on_landing() {
        for skin in 0..3 {
            let mut pet = Pet::new();
            pet.scene.motion.settings.dash = true;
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
                        let [first, second] = pet.scene.render.forepaws;
                        let hit = pet.scene.render.strike.unwrap();
                        let at = if hit.partner >= 0.999 {
                            vec2(first.0 + second.0, first.1 + second.1) * 0.5
                        } else {
                            vec2(first.0, first.1) - hit.pad_offset
                        };
                        let miss = (vec2(frame.x, frame.y) + at / scale as f32).length();
                        assert!(miss < 0.1, "ground strike missed by {miss}");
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
            pet.scene.motion.settings.dash = true;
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
        pet.scene.motion.settings.dash = true;
        pet.sample(sample(95., 450.));
        for _ in 0..60 {
            pet.sample(sample(955., 450.));
            if pet.scene.render.lift > 6. {
                break;
            }
        }
        assert!(pet.pounce.airborne() && pet.scene.render.lift > 6.);
        pet.sample(Input {
            wheel: 120,
            ..sample(955., 450.)
        });
        assert_eq!(pet.scene.render.lift, 0.);
        assert!(pet.scene.render.strike.is_none());
    }
}
