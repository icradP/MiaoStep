// SPDX-License-Identifier: AGPL-3.0-only
//! Offline checks for quick drags, using only simulated input coordinates.
use super::*;
use crate::{motion::Motion, pose::vec2};

// Work in desktop coordinates, independent of the transparent margins
// which Windows trims when composing the final cursor.
fn dark_distance(pet: &[u32], n: usize, (ox, oy): (i32, i32)) -> f32 {
    pet.iter()
        .enumerate()
        .filter(|(_, v)| **v >> 24 > 200 && (**v >> 16) & 255 < 160)
        .map(|(i, _)| ((i % n) as f32 + ox as f32).hypot((i / n) as f32 + oy as f32))
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn both_slow_drags_follow_the_marker_until_real_drag_feedback_appears() {
    for role in [OCR_IBEAM, OCR_NORMAL] {
        for close in [0., 1.] {
            let mut r = Replay::new(0, 1, 96, (-1920, 0));
            r.scene.motion.settings.drag_close = close;
            let mut pt = POINT { x: -1160, y: 460 };
            for _ in 0..12 {
                r.advance(pt, Some(role), 0, 0);
            }
            for tick in 0..128 {
                if tick > 0 {
                    pt.x += if tick < 64 { 2 } else { -2 };
                }
                let (pet, _, offset) = r.advance(pt, Some(role), 1, 0);
                if (40..64).contains(&tick) || tick >= 110 {
                    let reach = dark_distance(&pet, r.screen.n, offset);
                    let range = if close == 0. {
                        18. ..70.
                    } else if role == OCR_IBEAM {
                        10. ..16.
                    } else {
                        4. ..11.
                    };
                    assert!(range.contains(&reach), "{tick} {role} {close} {reach}");
                }
            }
            r.placement.ole_preview(true, 96);
            let (_, b, _) = r.advance(pt, None, 1, 0);
            assert!(b.bottom <= pt.y - 18);
        }
    }
}

#[test]
fn a_short_selection_inside_the_field_lands_on_the_cap_from_the_approach_side() {
    // Two Chrome sweeps. The second stroke folds almost completely back
    // across its approach. Both end inside the edit, with the I-beam visible.
    for (prev, x, end) in [((240, 780), 90, 596), ((128, 482), 589, 106)] {
        let mut r = Replay::new(0, 1, 96, (0, 0));
        r.screen.rect.right = 720;
        r.screen.rect.bottom = 1280;
        r.scene.motion.set_scale(0.8);
        for _ in 0..2100 {
            r.scene.simulate(DT, 0., 0., 0, 0);
        }
        r.advance(
            POINT {
                x: prev.0,
                y: prev.1,
            },
            Some(OCR_NORMAL),
            0,
            0,
        );
        let y = if x == 90 { 308 } else { 311 };
        let pt = POINT { x: end, y };
        for _ in 0..2 {
            r.scene.motion.primary_offsets(Some(vec2(0., 0.)), None);
            r.advance(POINT { x, y }, Some(OCR_IBEAM), 1, 0);
        }
        let mut near = 0;
        for i in 0..80 {
            r.scene.motion.primary_offsets(
                (i < 2).then_some(vec2((end - x) as f32, 0.)),
                (i == 1).then_some(vec2(0., 0.)),
            );
            let (pet, _, offset) = r.advance(pt, Some(OCR_IBEAM), u8::from(i == 0), 0);
            if i == 6 {
                let mut count = 0;
                let mut sum = 0;
                for (j, v) in pet.iter().enumerate() {
                    if *v >> 24 > 200 {
                        sum += (j % r.screen.n) as i32 + offset.0;
                        count += 1;
                    }
                }
                assert!((-55..-24).contains(&(sum / count)));
            }
            if i >= 30 && (10. ..15.).contains(&dark_distance(&pet, r.screen.n, offset)) {
                near += 1;
            }
        }
        assert!(near >= 42, "{x} {near}");
    }
}

#[test]
fn quick_selection_then_card_drop_preserves_the_observed_flank() {
    let mut run = Replay::new(0, 1, 96, (0, 0));
    run.scene.motion.set_scale(0.8);
    for _ in 0..2700 {
        run.scene.simulate(DT, 0., 0., 0, 0);
    }
    run.advance(POINT { x: 966, y: 454 }, Some(OCR_NORMAL), 0, 0);
    // Windows Chrome capture. The I-beam became a ring about 70 ms
    // after the selection. The grab cursor disappeared on the same sample
    // as the card movement. Exact hardware release times were unavailable.
    for (start, end, role, release, ticks, high, low) in [
        (
            POINT { x: 600, y: 740 },
            POINT { x: 1212, y: 728 },
            Some(OCR_IBEAM),
            4,
            173,
            (-26.2, -54.0),
            (-7.0, -32.4),
        ),
        (
            POINT { x: 618, y: 938 },
            POINT { x: 981, y: 943 },
            None,
            0,
            42,
            (33.0, -57.5),
            (5.9, -32.8),
        ),
    ] {
        for _ in 0..2 {
            run.scene.motion.primary_offsets(Some(vec2(0., 0.)), None);
            run.advance(start, role, 1, 0);
        }
        let held = vec2((end.x - start.x) as f32, (end.y - start.y) as f32);
        for tick in 0..ticks {
            run.scene.motion.primary_offsets(
                (tick <= release).then_some(held),
                (tick == release).then_some(vec2(0., 0.)),
            );
            let id = if tick < release {
                role
            } else {
                Some(OCR_NORMAL)
            };
            let (pet, _, (ox, oy)) = run.advance(end, id, u8::from(tick < release), 0);
            assert_eq!(run.scene.motion.effects.impact, 0.);
            let target = match tick {
                5..=8 => high,
                29..=38 => low,
                _ => continue,
            };
            let mut center = vec2(0., 0.);
            let mut area = 0;
            for (i, pixel) in pet.into_iter().enumerate() {
                let x = (i % run.screen.n) as i32 + ox;
                let y = (i / run.screen.n) as i32 + oy;
                if pixel >> 24 > 200 && (pixel >> 16) & 255 < 160 && x * x + y * y > 49 {
                    center += vec2(x as f32, y as f32);
                    area += 1;
                }
            }
            assert!(area > 0);
            let center = center / area as f32;
            assert!(
                (center.x - target.0).abs() < 9. && (center.y - target.1).abs() < 8.,
                "role={role:?} tick={tick} center={center:?}"
            );
        }
    }
}

#[test]
fn segmented_drag_uses_the_whole_approach_and_latest_press() {
    for hz in [30, 60, 120, 144] {
        let dt = 1. / hz as f32;
        for (approach, held) in [(-330., 570.), (-570., 330.), (330., -570.), (570., -330.)] {
            let mut m = Motion::new();
            m.set_scale(0.8);
            m.primary_offsets(Some(vec2(0., 0.)), None);
            m.advance(dt, approach, 170., 1, 0);
            assert!(!m.is_dragging());
            let steps = hz / 15;
            let dx = held / steps as f32;
            for tick in 1..=steps {
                m.primary_offsets(Some(vec2(dx * tick as f32, 0.)), None);
                m.advance(dt, dx, 0., 1, 0);
            }
            for _ in 0..hz / 8 {
                m.advance(dt, 0., 0., 1, 0);
            }
            let flank = m.hotspot(152).0 as f32 - 76.;
            assert!(flank * (approach + held).signum() > 22., "{hz} Hz {flank}");
            m.cancel_input();
            m.primary_offsets(Some(vec2(0., 0.)), None);
            m.advance(dt, 0., 0., 1, 0);
            assert!(!m.is_dragging() && !m.needs_clearance());
        }
    }
}

#[test]
fn previous_click_does_not_supply_the_approach_for_a_new_drag() {
    let mut m = Motion::new();
    m.settings.drag_tail = 0.;
    m.set_scale(0.8);
    let zero = vec2(0., 0.);
    m.primary_offsets(Some(zero), None);
    m.advance(DT, -620., 165., 1, 0);
    m.primary_offsets(Some(zero), Some(zero));
    m.advance(DT, 0., 0., 0, 0);
    // Press again in place. Only the second gesture travels while held.
    m.primary_offsets(Some(zero), None);
    m.advance(DT, 0., 0., 1, 0);
    m.primary_offsets(Some(vec2(360., 0.)), None);
    m.advance(DT, 360., 0., 1, 0);
    for _ in 0..21 {
        m.advance(DT, 0., 0., 1, 0);
    }
    assert!(m.is_dragging() && m.hotspot(152).0 > 76);
    m.primary_offsets(Some(vec2(360., 0.)), Some(zero));
    m.advance(DT, 0., 0., 0, 0);
    assert!(!m.is_dragging() && !m.needs_clearance());
}

#[test]
fn release_distance_uses_net_post_release_pixels_for_both_gestures() {
    for dpi in [96, 144, 192] {
        for text in [true, false] {
            for threshold in [0., 4., 12., 30., 60.] {
                let mut m = Motion::new();
                m.set_dpi(dpi);
                m.settings.release_px = threshold;
                let k = dpi as f32 / 96.;
                m.context(text, false, 0, 0., 0.);
                m.advance(DT, 0., 0., 1, 0);
                m.advance(DT, 40. * k, 0., 1, 0);
                m.context(false, false, 0, 0., 0.);
                // A long move up to the release point is part of the drag.
                m.primary_offsets(Some(vec2(200. * k, 0.)), Some(vec2(0., 0.)));
                m.advance(DT, 160. * k, 0., 0, 0);
                for dx in [threshold, -threshold, threshold] {
                    m.advance(1. / 120., dx * k, 0., 0, 0);
                    assert!(m.needs_clearance());
                }
                m.advance(1. / 120., k, 0., 0, 0);
                assert!(!m.needs_clearance());
            }
        }
    }
}

#[test]
fn drag_and_selection_tails_are_independent_and_cancel_on_new_input() {
    for text in [true, false] {
        for (dx, button, wheel) in [(0., 0, 0), (13., 0, 0), (0., 1, 0), (0., 0, -120)] {
            let mut m = Motion::new();
            m.settings.text = text;
            m.settings.drag = !text;
            m.settings.drag_tail = if text { 0. } else { 0.2 };
            m.settings.selection_tail = if text { 0.2 } else { 0. };
            m.context(text, false, 0, 0., 0.);
            m.advance(DT, 0., 0., 1, 0);
            m.advance(DT, 25., 0., 1, 0);
            m.context(false, false, 0, 0., 0.);
            m.advance(DT, 0., 0., 0, 0);
            assert!(!m.is_dragging() && !m.over_text() && m.needs_clearance());
            m.advance(DT, dx, 0., button, wheel);
            assert_eq!(m.needs_clearance(), dx == 0. && button == 0 && wheel == 0);
            for _ in 0..13 {
                m.advance(DT, 0., 0., 0, 0);
            }
            assert!(!m.needs_clearance());
        }
    }
}

#[test]
fn upper_edge_keeps_the_same_side_as_text_and_drag_clearance_start() {
    // Real renderer, protected lanes and a negative monitor origin. An
    // I-beam can appear under a stationary pointer after the page changes.
    for (skin, dpi) in [(0, 96), (1, 144), (2, 192)] {
        let k = dpi as f32 / 96.;
        for drag in [false, true] {
            let mut r = Replay::new(skin, 1, dpi, (-1800, -120));
            let n = r.screen.n;
            r.screen.rect.right = r.screen.rect.left + (880. * k) as i32;
            let mut last = None::<(i32, i32)>;
            let mut tick = 0;
            let mut segment = |start: (f32, f32), end: (f32, f32), count: i32, role, button| {
                for j in 1..=count {
                    let t = j as f32 / count as f32;
                    let pt = POINT {
                        x: -1800 + ((start.0 + (end.0 - start.0) * t) * k).round() as i32,
                        y: -120 + ((start.1 + (end.1 - start.1) * t) * k).round() as i32,
                    };
                    let (pet, b, (x, y)) = r.advance(pt, Some(role), button, 0);
                    let at = (x + pt.x, y + pt.y);
                    if let Some((px, py)) = last {
                        let step = ((at.0 - px) as f32).hypot((at.1 - py) as f32) / k;
                        assert!(
                            step < 42.,
                            "skin={skin}, drag={drag}, tick={tick}, step={step}"
                        );
                    }
                    if role == OCR_IBEAM || r.scene.motion.is_dragging() {
                        let lane = r.placement.protected_lane(pt, n);
                        assert!(
                            b.left >= lane.right
                                || b.right <= lane.left
                                || b.top >= lane.bottom
                                || b.bottom <= lane.top
                        );
                    } else if j == count && start == end {
                        assert!(
                            pet[(-y) as usize * n + (-x) as usize] >> 24 <= 200,
                            "skin={skin}, drag={drag}, tick={tick} covered the ring"
                        );
                    }
                    last = Some(at);
                    tick += 1;
                }
            };
            if drag {
                let p = (300., 52.);
                segment(p, p, 6, OCR_NORMAL, 0);
                segment(p, p, 38, OCR_NORMAL, 1);
                segment(p, (430., 52.), 12, OCR_NORMAL, 1);
            } else {
                let mut p = (420., 50.);
                for (to, steps, hold) in [
                    ((420., 50.), 8, 30),
                    ((500., 72.), 20, 30),
                    ((430., 7.), 16, 24),
                    ((873., 70.), 22, 25),
                ] {
                    segment(p, to, steps, OCR_NORMAL, 0);
                    segment(to, to, hold, OCR_IBEAM, 0);
                    segment(to, to, if steps == 8 { 28 } else { 24 }, OCR_NORMAL, 0);
                    p = to;
                }
            }
        }
    }
}

#[test]
fn the_top_guide_reaches_the_front_paw_after_side_clearance() {
    for skin in 0..3 {
        for dpi in [96, 192] {
            let k = dpi as i32 / 96;
            for left in [20, 350, 630] {
                let height = 52;
                let mut r = Replay::new(skin, 1, dpi, (0, 0));
                let n = r.screen.n;
                let pt = POINT {
                    x: left * k,
                    y: height * k,
                };
                r.screen.rect.right = 650 * k;
                let (ex, ey) = r.screen.edges(pt);
                r.scene.context(false, false, 0, ex, ey);
                r.scene.motion.set_scale(n as f32 / 190.);
                for _ in 0..30 {
                    r.advance(pt, Some(OCR_NORMAL), 0, 0);
                }
                let (pixels, _, (x, y)) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
                let (a, b) = r.scene.render.forepaws[r.scene.motion.reaching_paw()];
                // Flood from the actual toe. A short, disconnected stroke near
                // the marker must not satisfy this check. Ignore faint shadow.
                let mut seen = vec![false; pixels.len()];
                let mut stack = vec![(a.round() as i32, b.round() as i32)];
                let mut nearest = f32::MAX;
                while let Some((u, v)) = stack.pop() {
                    if !(0..n as i32).contains(&u) || !(0..n as i32).contains(&v) {
                        continue;
                    }
                    let idx = v as usize * n + u as usize;
                    if seen[idx] || pixels[idx] >> 24 < 120 {
                        continue;
                    }
                    seen[idx] = true;
                    nearest = nearest.min(((u + x) as f32).hypot((v + y) as f32) / k as f32);
                    stack.extend([(u + 1, v), (u - 1, v), (u, v + 1), (u, v - 1)]);
                }
                assert!(
                    nearest <= 5.,
                    "detached guide at {left}, skin {skin}, {dpi} dpi: {nearest}"
                );
                assert!(pixels[(-y) as usize * n + (-x) as usize] >> 24 <= 200);
            }
        }
    }
}

#[test]
fn a_top_selection_returns_with_the_paw_facing_the_ring() {
    for skin in 0..3 {
        let mut r = Replay::new(skin, 1, 96, (0, 0));
        for j in 0i32..266 {
            // Start beside the marker. Sweep an I-beam to the right,
            // release it, then change back to the ring without moving.
            let x = 200 + ((j - 116).clamp(0, 47) * 94) / 47;
            let pt = POINT { x, y: 52 };
            let role = if (56..194).contains(&j) {
                OCR_IBEAM
            } else {
                OCR_NORMAL
            };
            let (pet, _, (sx, sy)) =
                r.advance(pt, Some(role), u8::from((112..168).contains(&j)), 0);
            if j >= 220 {
                let idx = r.scene.motion.reaching_paw();
                let (ax, ay) = r.scene.render.forepaws[idx];
                let (px, py) = (ax + sx as f32, ay + sy as f32);
                assert!(
                    px.abs() < 22. && py.abs() < 24.,
                    "skin {skin} after selection, tick {j}: paw ({px},{py})"
                );
                assert!(pet[(-sy) as usize * r.screen.n + (-sx) as usize] >> 24 <= 200);
            }
        }
    }
}

#[test]
fn settled_paw_hangs_below_the_ring_until_the_arm_folds() {
    // These locations are within the top reach (26, 51) then just
    // beyond it (80). A rectangular side margin used to pull the paw
    // outwards as the ring approached eye height.
    for skin in 0..3 {
        for dpi in [96, 192] {
            let mut r = Replay::new(skin, 1, dpi, (-1250, -180));
            let n = r.screen.n;
            let k = dpi as i32 / 96;
            let mut prev = 26;
            for y in [26, 51, 80] {
                let mut last = None;
                for j in 1..=58 {
                    let offset = prev + (y - prev) * j.min(15) / 15;
                    let pt = POINT {
                        x: -1250 + 310 * k,
                        y: -180 + offset * k,
                    };
                    let (pet, _, (sx, sy)) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
                    if j < 48 {
                        continue;
                    }
                    let paw = r.scene.render.forepaws[r.scene.motion.reaching_paw()];
                    let x = (sx as f32 + paw.0) / k as f32;
                    let h = (sy as f32 + paw.1) / k as f32;
                    assert!(
                        pet[(-sy) as usize * n + (-sx) as usize] >> 24 <= 200,
                        "skin={skin}, dpi={dpi}, y={y} blocked the marker"
                    );
                    if y == 80 {
                        assert_eq!(r.scene.motion.top_reach(), 0.);
                    } else {
                        let allowance = if skin == 0 { 5. } else { 12. };
                        assert!(
                            x.abs() <= allowance && (15. ..=34.).contains(&h),
                            "skin={skin}, dpi={dpi}, y={y}, paw=({x}, {h})"
                        );
                        if let Some((px, py)) = last {
                            let dx: f32 = x - px;
                            assert!(
                                dx.hypot(h - py) <= 2.5,
                                "unsteady paw after the pointer stopped"
                            );
                        }
                        last = Some((x, h));
                    }
                }
                prev = y;
            }
        }
    }
}

#[test]
fn a_slow_slide_down_the_guide_keeps_the_arm_extended() {
    for (skin, dpi) in [(0, 96), (1, 96), (2, 96), (0, 192)] {
        let mut r = Replay::new(skin, 1, dpi, (0, 0));
        let k = dpi as i32 / 96;
        for j in 0..175 {
            let ramp = |start| crate::raster::smooth((j as f32 - start) / 24.);
            let height = 5. + 21. * ramp(42.) + 25. * ramp(110.);
            let pt = POINT {
                x: 310 * k,
                y: (height * k as f32).round() as i32,
            };
            let (pet, _, (sx, sy)) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
            if j < 42 {
                continue;
            }
            let (x, y) = r.scene.render.forepaws[r.scene.motion.reaching_paw()];
            let dx = (x + sx as f32).abs() / k as f32;
            let dy = (y + sy as f32) / k as f32;
            let limit = if skin == 0 { 4. } else { 12. };
            assert!(
                dx <= limit && (14. ..=58.).contains(&dy),
                "skin={skin}, dpi={dpi}, tick={j}, claw=({dx}, {dy})"
            );
            assert!(pet[(-sy) as usize * r.screen.n + (-sx) as usize] >> 24 <= 200);
        }
        // A rapid sweep must free the paw for running even on the same edge.
        for j in 1..=8 {
            r.advance(
                POINT {
                    x: (310 + 16 * j) * k,
                    y: 51 * k,
                },
                Some(OCR_NORMAL),
                0,
                0,
            );
        }
        assert!(r.scene.motion.rim_grasp < 0.01);
    }
}

#[test]
fn turning_back_after_leaving_a_selection_protects_the_top_marker() {
    for (skin, dpi) in [(0, 96), (1, 144), (2, 192)] {
        let mut r = Replay::new(skin, 1, dpi, (-1800, -120));
        let k = dpi as f32 / 96.;
        let rc = &mut r.screen.rect;
        rc.right = rc.left + (880. * k) as i32;
        rc.bottom = rc.top + (512. * k) as i32;
        // Drag outside the edit control, release at the right border
        // and stop near the top while the body is still turning.
        let mut from = (300, 220);
        for (to, ticks, button, role) in [
            ((300, 220), 8, 0, OCR_IBEAM),
            ((300, 220), 30, 1, OCR_IBEAM),
            ((30, 48), 14, 1, OCR_IBEAM),
            ((0, 0), 7, 1, OCR_IBEAM),
            ((185, 20), 12, 1, OCR_IBEAM),
            ((325, 182), 11, 1, OCR_IBEAM),
            ((879, 66), 16, 1, OCR_IBEAM),
            ((879, 1), 7, 1, OCR_IBEAM),
            ((878, 195), 14, 1, OCR_NORMAL),
            ((878, 12), 15, 1, OCR_NORMAL),
            ((878, 12), 3, 0, OCR_NORMAL),
            ((784, 12), 9, 0, OCR_NORMAL),
            ((784, 12), 24, 0, OCR_NORMAL),
        ] {
            for j in 1..=ticks {
                let pos = |u: i32, v: i32| {
                    ((u as f32 + (v - u) as f32 * j as f32 / ticks as f32) * k).round() as i32
                };
                let pt = POINT {
                    x: -1800 + pos(from.0, to.0),
                    y: -120 + pos(from.1, to.1),
                };
                let (pet, _, (x, y)) = r.advance(pt, Some(role), button, 0);
                if from == (784, 12) && j >= 8 {
                    let n = r.screen.n;
                    let visible = ((-x) as usize) < n && ((-y) as usize) < n;
                    assert!(
                        visible && pet[(-y) as usize * n + (-x) as usize] >> 24 <= 200,
                        "skin={skin}, dpi={dpi}, frame={j}"
                    );
                }
            }
            from = to;
        }
    }
}

#[test]
fn upward_sweeps_round_the_marker_before_grasping_the_guide() {
    // A throw from either flank lands below the marker first. Following
    // the ordinary spring directly used to sweep the head across its hole.
    for (skin, dpi) in [(0, 96), (1, 96), (2, 192)] {
        let k = dpi as i32 / 96;
        let mut r = Replay::new(skin, 1, dpi, (-1800, -120));
        let n = r.screen.n;
        r.screen.rect.bottom = r.screen.rect.top + 980 * k;
        let pos = |x: i32, y: i32| POINT {
            x: -1800 + x * k,
            y: -120 + y * k,
        };
        for (from, to) in [(pos(80, 562), pos(358, 26)), (pos(525, 640), pos(340, 26))] {
            for _ in 0..64 {
                r.advance(from, Some(OCR_NORMAL), 0, 0);
            }
            let mut last = None::<(i32, i32)>;
            for j in 0..32 {
                let (pet, _, (x, y)) = r.advance(to, Some(OCR_NORMAL), 0, 0);
                if (0..n as i32).contains(&-y) && (0..n as i32).contains(&-x) {
                    assert!(
                        pet[(-y) as usize * n + (-x) as usize] >> 24 <= 200,
                        "skin={skin}, frame={j}, dpi={dpi}"
                    );
                }
                if let Some((px, py)) = last {
                    // Each endpoint was rounded to a whole screen pixel.
                    // Measure the minimum travel between the two pixel cells.
                    let dx = ((x - px).abs() - 1).max(0);
                    let dy = ((y - py).abs() - 1).max(0);
                    let step = (dx as f32).hypot(dy as f32);
                    assert!(
                        step < 0.08 * n as f32,
                        "skin={skin}, frame={j}, step={step}"
                    );
                }
                last = Some((x, y));
            }
            assert!(r.placement.rim_entry.is_none());
        }
    }
}
