// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn silhouette_center(pet: &[u32], n: usize, x: i32, y: i32) -> (f32, f32) {
    let (mut sx, mut sy, mut count) = (0_f32, 0_f32, 0_f32);
    for (i, &pixel) in pet.iter().enumerate() {
        let px = x + (i % n) as i32;
        let py = y + (i / n) as i32;
        if pixel >> 24 > 200 && px * px + py * py >= 49 {
            sx += px as f32;
            sy += py as f32;
            count += 1.;
        }
    }
    (sx / count, sy / count)
}

#[test]
fn crossing_the_display_keeps_the_head_below_the_marker_before_swinging_out() {
    let mut r = Replay::new(0, 1, 96, (0, 0));
    r.screen.rect.right = 720;
    r.screen.rect.bottom = 1280;
    let n = r.screen.n;
    r.scene.motion.set_scale(n as f32 / 190.);
    for _ in 0..45 * 60 {
        r.scene.simulate(DT, 0., 0., 0, 0);
    }
    for _ in 0..90 {
        r.advance(POINT { x: 3, y: 1276 }, Some(OCR_NORMAL), 0, 0);
    }
    let target = POINT { x: 360, y: 5 };
    for tick in 0..34 {
        let (pet, _, (x, y)) = r.advance(target, Some(OCR_NORMAL), 0, 0);
        let (cx, cy) = silhouette_center(&pet, n, x, y);
        if (6..=10).contains(&tick) {
            assert!(cx < 0. && cy > 30., "{tick}: {cx} {cy}");
        }
        if tick == 25 {
            assert!(cx > 10., "{cx}");
        }
    }
    assert!(r.placement.rim_entry.is_none());
}

#[test]
fn vertical_wall_glide_returns_from_both_sides_without_spilling_across_displays() {
    for right in [false, true] {
        let mut baseline = 0.;
        let mut previous_distance = f32::INFINITY;
        for amount in [0., 0.5, 1.] {
            let mut r = Replay::new(0, 1, 96, (-720, -1280));
            r.screen.rect.right = 0;
            r.screen.rect.bottom = 0;
            let n = r.screen.n;
            r.scene.motion.settings.edge_glide = amount;
            r.scene.motion.set_scale(n as f32 / 190.);
            for _ in 0..45 * 60 {
                r.scene.simulate(DT, 0., 0., 0, 0);
            }
            let x = if right { -4 } else { -717 };
            for _ in 0..60 {
                r.advance(POINT { x, y: -1277 }, Some(OCR_NORMAL), 0, 0);
            }
            let mut distance = 0.;
            let mut previous = None::<(f32, f32)>;
            for tick in 0..54 {
                // advance also checks the complete alpha bounds, including
                // the clipped frames and either negative monitor origin.
                let (pet, _, (sx, sy)) = r.advance(POINT { x, y: -4 }, Some(OCR_NORMAL), 0, 0);
                let (cx, cy) = silhouette_center(&pet, n, sx, sy);
                if let Some((px, py)) = previous {
                    assert!(
                        (cx - px).hypot(cy - py) < 10.,
                        "t={tick} {cx} {cy} after {px} {py}"
                    );
                }
                if (6..18).contains(&tick) {
                    distance += cx.abs() / 12.;
                }
                if tick == 21 && amount == 1. {
                    assert!(cy < -58., "{cy}");
                }
                if tick >= 30 {
                    assert_eq!(r.placement.edge_blend, 0.);
                }
                previous = Some((cx, cy));
            }
            // The neutral offset depends on which side of the sleeping
            // pose faces the wall. Full glide has the same target on both.
            if amount == 0. {
                baseline = distance;
                assert!((15. ..30.).contains(&baseline));
            }
            assert!(distance < previous_distance);
            previous_distance = distance;
            let expected = baseline + (8. - baseline) * amount;
            assert!(
                (distance - expected).abs() < 5.,
                "right={right} amount={amount} dx={distance}"
            );
        }
    }
}

#[test]
fn glide_clips_only_the_cat_and_keeps_empty_frames_unchanged() {
    let screen = Screen {
        rect: RECT {
            left: 0,
            top: 0,
            right: 500,
            bottom: 500,
        },
        n: 32,
    };
    let mut pixels = vec![0; 32 * 32];
    let pt = POINT { x: 3, y: 60 };
    let at = POINT { x: 2, y: 5 };
    assert_eq!(
        super::super::rim::glide(&mut pixels, &screen, pt, at, 1.).x,
        at.x
    );
    pixels.fill(0xff00_0000);
    let p = super::super::rim::glide(&mut pixels, &screen, pt, at, 1.);
    assert_eq!(p.y, at.y);
    assert_eq!(p.x, -13);
    for row in pixels.as_chunks::<32>().0 {
        assert!(row[..13].iter().all(|&v| v == 0));
        assert!(row[13..].iter().all(|&v| v == 0xff00_0000));
    }
}

#[test]
fn a_cross_screen_click_holds_the_last_stride_then_folds_the_paw_in() {
    for right in [false, true] {
        for y in [565, 1276] {
            let mut r = Replay::new(0, 1, 96, (0, 0));
            r.scene.motion.settings.dash = true;
            r.screen.rect.right = 720;
            r.screen.rect.bottom = 1280;
            let n = r.screen.n;
            r.scene.motion.set_scale(n as f32 / 190.);
            for _ in 0..80 {
                r.advance(
                    POINT {
                        x: if right { 3 } else { 716 },
                        y,
                    },
                    Some(OCR_NORMAL),
                    0,
                    0,
                );
            }
            let pt = POINT {
                x: if right { 716 } else { 3 },
                y,
            };
            let mut last = None::<(f32, f32)>;
            let mut reach = 0.;
            let mut settled = 0.;
            for tick in 0..52 {
                let (pet, _, (sx, sy)) =
                    r.advance(pt, Some(OCR_NORMAL), u8::from((2..4).contains(&tick)), 0);
                if (0..n as i32).contains(&-sx) && (0..n as i32).contains(&-sy) {
                    assert!(
                        pet[(-sy) as usize * n + (-sx) as usize] >> 24 <= 200,
                        "covered center at {tick} on right={right}, y={y}"
                    );
                }
                let (cx, cy) = silhouette_center(&pet, n, sx, sy);
                if let Some((x, y)) = last {
                    assert!(
                        (cx - x).hypot(cy - y) < 10.,
                        "{tick} {cx} {cy} after {x} {y}"
                    );
                }
                last = Some((cx, cy));
                if (6..18).contains(&tick) {
                    reach += cx.abs() / 12.;
                }
                if (33..45).contains(&tick) {
                    settled += cx.abs() / 12.;
                }
            }
            assert!(
                (35. ..52.).contains(&reach) && (16. ..32.).contains(&settled),
                "{right} y={y} reach={reach} settled={settled}"
            );
        }
    }
}

#[test]
fn a_diagonal_wall_landing_releases_the_previous_tail_width() {
    for right in [true, false] {
        let mut r = Replay::new(0, 1, 96, (0, 0));
        r.screen.rect.right = 720;
        r.screen.rect.bottom = 1280;
        let n = r.screen.n;
        r.scene.motion.set_scale(n as f32 / 190.);
        for _ in 0..45 * 60 {
            r.scene.simulate(DT, 0., 0., 0, 0);
        }
        for _ in 0..60 {
            r.advance(POINT { x: 360, y: 5 }, Some(OCR_NORMAL), 0, 0);
        }
        let pt = POINT {
            x: if right { 715 } else { 4 },
            y: 565,
        };
        let mut center = 0.;
        let mut previous = None::<f32>;
        for tick in 0..54 {
            let (pet, _, (x, y)) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
            let (cx, _) = silhouette_center(&pet, n, x, y);
            if let Some(last) = previous {
                assert!((cx - last).abs() < 9., "{tick} {cx} {last}");
            }
            previous = Some(cx);
            if (6..21).contains(&tick) {
                center += cx.abs() / 15.;
            }
        }
        assert!(
            (16. ..34.).contains(&center),
            "right {right} center {center}"
        );
    }
}

#[test]
fn a_corner_entry_lowers_the_paw_then_swings_up_across_the_top() {
    for (skin, dpi, right) in [
        (0, 96, false),
        (0, 192, true),
        (1, 96, true),
        (2, 96, false),
    ] {
        let k = dpi as i32 / 96;
        let mut r = Replay::new(skin, 1, dpi, (-1500, -2600));
        let n = r.screen.n;
        let pos = |x: i32, y: i32| POINT {
            x: -1500 + x * k,
            y: -2600 + y * k,
        };
        r.screen.rect.right = pos(720, 0).x;
        r.screen.rect.bottom = pos(0, 1280).y;
        r.scene.motion.set_scale(n as f32 / 190.);
        for _ in 0..45 * 60 {
            r.scene.simulate(DT, 0., 0., 0, 0);
        }
        for _ in 0..60 {
            r.advance(pos(357, 370), Some(OCR_NORMAL), 0, 0);
        }
        for across in [false, true] {
            let target = pos(if right != across { 716 } else { 3 }, 3);
            let mut previous = None::<(f32, f32)>;
            for j in 0..32 {
                let (pet, _, (x, y)) = r.advance(target, Some(OCR_NORMAL), 0, 0);
                if (0..n as i32).contains(&-x) && (0..n as i32).contains(&-y) {
                    assert!(
                        pet[(-y) as usize * n + (-x) as usize] >> 24 <= 200,
                        "{skin} {dpi} {j} {across}"
                    );
                }
                let (u, v) = silhouette_center(&pet, n, x, y);
                let (cx, cy) = (u / k as f32, v / k as f32);
                if !across && j < 4 {
                    assert!(cy > 54., "{skin} {j} {cy}");
                }
                if across && (8..=12).contains(&j) && skin == 0 {
                    assert!((10. ..34.).contains(&cy), "{skin} {j} {cy}");
                    let far = pet
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| **v >> 24 > 200)
                        .map(|(i, _)| (x + (i % n) as i32).abs())
                        .max()
                        .unwrap()
                        / k;
                    assert!(
                        // Tail reach is in model units, before the per-skin cursor zoom.
                        far as f32 / r.scene.cats[skin].cursor_scale >= 74.,
                        "tail folded before touchdown at frame {j}: {far}"
                    );
                }
                if let Some((px, py)) = previous {
                    assert!(
                        (cx - px).hypot(cy - py) < 10.,
                        "{skin} {dpi} {j} {px} {py} -> {cx} {cy}"
                    );
                }
                previous = Some((cx, cy));
            }
            assert!(r.placement.rim_entry.is_none());
            for _ in 32..197 {
                r.scene.simulate(DT, 0., 0., 0, 0);
            }
        }
    }
}

#[test]
fn projected_shadow_tracks_the_sleeping_cat_without_moving_the_click_point() {
    for (skin, dpi) in [(0, 96), (1, 96), (2, 96), (0, 192)] {
        let mut lit = Replay::new(skin, 1, dpi, (0, 0));
        let mut clear = Replay::new(skin, 1, dpi, (0, 0));
        clear.scene.motion.settings.shadow_strength = 0.;
        let pt = POINT { x: 360, y: 5 };
        for r in [&mut lit, &mut clear] {
            let (ex, ey) = r.screen.edges(pt);
            r.scene.context(false, false, 0, ex, ey);
            r.scene.motion.set_scale(r.screen.n as f32 / 190.);
            for _ in 0..45 * 60 {
                r.scene.simulate(DT, 0., 0., 0, 0);
            }
        }
        let mut visible = 0;
        for _ in 0..30 {
            let (a, _, pos) = lit.advance(pt, Some(OCR_NORMAL), 0, 0);
            let (b, _, other) = clear.advance(pt, Some(OCR_NORMAL), 0, 0);
            assert_eq!(pos, other);
            assert_eq!(lit.scene.hot, clear.scene.hot);
            for (u, v) in a.into_iter().zip(b) {
                assert_eq!(u & 0x00ff_ffff, v & 0x00ff_ffff);
                let extra = (u >> 24) - (v >> 24);
                assert!(extra <= 41);
                if extra >= 8 {
                    visible += 1;
                }
            }
        }
        if lit.scene.cats[skin].style == crate::cat::Style::Columbia {
            // A flat-shaded coat can cover the entire small contact shadow.
            // Inspect that projection by itself as well as the composite.
            let n = lit.screen.n;
            lit.scene.body_frame(DT, 0., 0., 0, 0, n);
            let mut shadow = vec![0; n * n];
            lit.scene.render.shade(&mut shadow, (0, 0), |_, _| true);
            assert!(shadow.iter().all(|px| px >> 24 <= 12));
            assert!(shadow.iter().filter(|px| **px >> 24 > 0).count() > 30);
        } else {
            assert!(
                visible > 30,
                "missing silhouette at {dpi} DPI on skin {skin}"
            );
        }
    }
}

#[test]
fn corner_threshold_and_live_switches_release_the_guide() {
    for off in 0..6 {
        let mut r = Replay::new(0, 1, 96, (0, 0));
        let pt = POINT { x: 3, y: 3 };
        let settings = &mut r.scene.motion.settings;
        match off {
            0 => settings.corner_arc = 0.,
            1 => settings.corner_min = 3.,
            2 => settings.follow_ms = 0,
            3 => settings.edge = false,
            4 => settings.reposition = false,
            _ => {}
        }
        r.advance(POINT { x: 260, y: 300 }, Some(OCR_NORMAL), 0, 0);
        r.advance(pt, Some(OCR_NORMAL), 0, 0);
        assert_eq!(r.placement.rim_entry.is_some(), off == 5);
        r.scene.motion.settings.corner_arc = 0.;
        r.advance(pt, Some(OCR_NORMAL), 0, 0);
        assert!(r.placement.rim_entry.is_none());
    }
}

#[test]
fn rim_letters_rise_above_the_ear_during_a_short_nap() {
    let mut r = Replay::new(0, 1, 96, (0, 0));
    r.screen.rect.right = 720;
    r.screen.rect.bottom = 1280;
    let n = r.screen.n;
    r.scene.motion.set_scale(n as f32 / 190.);
    for _ in 0..45 * 60 {
        r.scene.simulate(DT, 0., 0., 0, 0);
    }
    for _ in 0..60 {
        r.advance(POINT { x: 357, y: 370 }, Some(OCR_NORMAL), 0, 0);
    }
    let mut count = 0;
    let mut center = 0.;
    for j in 0..390 {
        let (pet, _, (sx, sy)) = r.advance(POINT { x: 360, y: 5 }, Some(OCR_NORMAL), 0, 0);
        if j < 252 {
            continue;
        }
        // The upper band above the sleeping black cat is free of fur.
        let (mut mass, mut sum) = (0, 0);
        for y in -5..=8 {
            for x in 40..=78 {
                let col = (x - sx) as usize;
                let row = (y - sy) as usize;
                if col < n && row < n && pet[row * n + col] >> 24 >= 120 {
                    mass += 1;
                    sum += x;
                }
            }
        }
        assert!(mass > 0, "no visible letter on frame {j}");
        count += mass;
        center += sum as f32 / mass as f32;
    }
    let area = count as f32 / 138.;
    let x = center / 138.;
    assert!((18.0..=40.).contains(&area), "upper band area {area}");
    assert!((43.0..=48.).contains(&x), "upper band center {x}");
}

#[test]
fn letting_go_at_the_top_leaves_a_handle_beside_the_sleeping_cat() {
    // Negative coordinates, both corners and a middle landing.
    for (x, side) in [(3, 1), (360, 1), (716, -1)] {
        let mut r = Replay::new(0, 1, 96, (-720, -1280));
        r.screen.rect.right = 0;
        r.screen.rect.bottom = 0;
        let n = r.screen.n;
        r.scene.motion.set_scale(n as f32 / 190.);
        for _ in 0..45 * 60 {
            r.scene.simulate(DT, 0., 0., 0, 0);
        }
        let start = POINT { x: -363, y: -910 };
        let target = POINT {
            x: x - 720,
            y: -1277,
        };
        for _ in 0..60 {
            r.advance(start, Some(OCR_NORMAL), 0, 0);
        }
        let mut last = None::<(f32, f32)>;
        for j in 0..324 {
            let (pet, _, (sx, sy)) = r.advance(target, Some(OCR_NORMAL), 0, 0);
            if j < 144 {
                continue;
            }
            let sample = |u: i32, v: i32| {
                let col = (side * u - sx) as usize;
                let row = (v - sy) as usize;
                col < n && row < n && pet[row * n + col] >> 24 > 160
            };
            assert!(!sample(0, 0), "covered ring at {x} {j}");
            if j == 168 {
                assert!((6..=11).any(|u| sample(u, 50)), "{x} did not let go");
            }
            if j >= 265 {
                assert!(sample(0, 34) && sample(0, 41), "missing guide at {x} {j}");
                assert!(!sample(0, 56) && !sample(4, 28), "tilted guide at {x} {j}");
            }
            if j == 229 {
                assert!(r.scene.dream().0 < 0.01);
            }
            if j == 244 {
                assert!(r.scene.dream().0 > 0.6);
            }
            let (a, b) = silhouette_center(&pet, n, sx, sy);
            if let Some((px, py)) = last {
                assert!((px - a).hypot(py - b) < 3.5, "{x} {j} {a} {b}");
            }
            last = Some((a, b));
        }
        r.scene.motion.settings.edge_line = false;
        let (pet, _, (u, v)) = r.advance(target, Some(OCR_NORMAL), 0, 0);
        assert!(pet[(32 - v) as usize * n + (-u) as usize] >> 24 < 100);
    }
}

#[test]
fn a_seated_return_to_the_rim_releases_earlier_than_a_sleeping_one() {
    for (pause, expected) in [(2.7, 2.44), (6., 2.78)] {
        for hz in [30, 60, 144] {
            let dt = 1. / hz as f32;
            let mut s = Scene::new();
            s.motion.set_dpi(96);
            s.motion.set_scale(0.8);
            for _ in 0..45 * hz {
                s.simulate(dt, 0., 0., 0, 0);
            }
            for tick in 0..(pause * hz as f32) as usize {
                s.simulate(dt, if tick == 0 { -710. } else { 0. }, 0., 0, 0);
            }
            s.context(false, false, 0, 0., -1.);
            let mut opened = None;
            for tick in 0..5 * hz {
                let (x, y) = if tick == 0 { (279., -539.) } else { (0., 0.) };
                s.simulate(dt, x, y, 0, 0);
                if s.motion.guide_age() >= 0. {
                    opened.get_or_insert(s.motion.rest_seconds());
                }
                if tick == 4 * hz + 1 {
                    assert!(s.motion.effects.sleep > 0.99);
                }
            }
            assert!(
                (opened.unwrap() - expected).abs() <= dt + 0.001,
                "{hz} {pause} {opened:?}"
            );
            s.context(false, false, 0, 0., 0.);
            s.simulate(dt, 0., 420., 0, 0);
            assert_eq!(s.motion.sit_at(), 2.);
        }
    }
}

#[test]
fn folding_time_controls_the_arm_and_a_fresh_stroke_releases_the_offset() {
    for fold in [0.15, 0.4, 1.] {
        let mut r = Replay::new(0, 1, 96, (0, 0));
        r.scene.motion.settings.edge_fold_s = fold;
        r.scene.motion.settings.lie_after = 4.;
        r.scene.motion.settings.sit_after = 2.;
        let pt = POINT { x: 410, y: 5 };
        for _ in 0..154 {
            r.scene.simulate(DT, 0., 0., 0, 0);
        }
        let mut first = None;
        let mut free = None;
        for _ in 0..130 {
            r.advance(pt, Some(OCR_NORMAL), 0, 0);
            let m = &r.scene.motion;
            if m.rest_seconds() >= 4. - fold && m.rest_seconds() < 4. {
                assert_eq!(m.rest_fps(), m.settings.transition_fps);
                if m.rim_grasp < 0.97 {
                    first.get_or_insert(m.rest_seconds());
                }
            }
            if m.guide_age() >= 0. {
                free.get_or_insert(m.rest_seconds());
            }
        }
        let started = first.unwrap();
        assert!(
            started >= 4. - fold && started < 4. - fold * 0.78,
            "{fold} {started}"
        );
        assert!((free.unwrap() - (4. - fold * 0.30)).abs() < 0.02);
        r.advance(POINT { x: 220, y: 500 }, Some(OCR_NORMAL), 0, 0);
        assert!(r.scene.motion.guide_age() < 0.);
        assert!(r.placement.rim_entry.is_none());
    }
}

#[test]
fn moving_between_upper_corners_does_not_show_a_full_canvas_of_lag() {
    let mut r = Replay::new(0, 1, 96, (0, 0));
    r.screen.rect.right = 720;
    let n = r.screen.n;
    for x in [3, 716, 3] {
        let pt = POINT { x, y: 3 };
        for tick in 0..90 {
            let (pet, _, (x, y)) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
            let (cx, _) = silhouette_center(&pet, n, x, y);
            assert!(cx.abs() < 86., "{tick} {cx}");
        }
    }
}

#[test]
fn forward_wake_lands_above_the_mark_and_steps_in_before_turning() {
    // Direct and diagonal downward throws in the same short wake.
    for (dx, dy) in [(69, 616), (186, 522)] {
        let mut r = Replay::new(0, 1, 96, (0, 0));
        let n = r.screen.n;
        r.scene.motion.set_scale(n as f32 / 190.);
        for _ in 0..45 * 60 {
            r.scene.simulate(DT, 0., 0., 0, 0);
        }
        let mut pt = POINT { x: 460, y: 100 };
        r.advance(pt, Some(OCR_NORMAL), 0, 0);
        pt.x += dx;
        pt.y += dy;
        let mut prev = None::<f32>;
        for frame in 0..48 {
            let (pet, _, (x, y)) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
            let (_, cy) = silhouette_center(&pet, n, x, y);
            if let Some(last) = prev {
                assert!(
                    (cy - last).abs() < 14.,
                    "dy {dy} frame {frame}: {last} -> {cy}"
                );
            }
            if (8..18).contains(&frame) {
                assert!((-75. ..-56.).contains(&cy), "dy {dy} frame {frame}: {cy}");
            } else if frame >= 29 {
                assert!((-45. ..-26.).contains(&cy), "dy {dy} frame {frame}: {cy}");
            }
            prev = Some(cy);
        }
    }
}

#[test]
fn parked_cat_steps_up_beside_the_marker_on_either_wall_and_lower_corner() {
    let mut r = Replay::new(0, 1, 96, (0, 0));
    let n = r.screen.n;
    r.advance(POINT { x: 960, y: 530 }, Some(OCR_NORMAL), 0, 0);
    for (x, y) in [(1916, 540), (3, 540), (3, 1076), (1916, 1076)] {
        let mut error = 0.;
        for tick in 0..96 {
            let (pet, _, (sx, sy)) = r.advance(POINT { x, y }, Some(OCR_NORMAL), 0, 0);
            if tick >= 60 {
                let (cx, cy) = silhouette_center(&pet, n, sx, sy);
                // The measured flank stays about 23 px inside the screen,
                // with its forepaws close to the baseline of the marker.
                let inside = if x > 960 { -cx } else { cx };
                error += (inside - 23.).hypot(cy + 29.) / 36.;
            }
        }
        assert!(error < 5., "at ({x},{y}) mean error {error}");
    }
}

#[test]
fn stationary_roll_center_stays_close_to_the_hotspot_on_both_turns() {
    // Wake on a fast vertical move, stop, then roll once in each direction.
    let mut r = Replay::new(0, 1, 96, (0, 0));
    let n = r.screen.n;
    r.scene.motion.set_scale(n as f32 / 190.);
    r.scene.motion.settings.sleep_fx = false;
    for _ in 0..45 * 60 {
        r.scene.simulate(DT, 0., 0., 0, 0);
    }
    let mut error = [0.; 2];
    for tick in -5..365 {
        let pt = if tick < 0 {
            POINT { x: 900, y: 770 }
        } else {
            POINT { x: 903, y: 520 }
        };
        let wheel = match tick {
            0 => -120,
            180 => 120,
            340 => -720,
            _ => 0,
        };
        let (pet, _, (x, y)) = r.advance(pt, Some(OCR_NORMAL), 0, wheel);
        let turn = match tick {
            187..=204 => 0,
            347..=364 => 1,
            _ => continue,
        };
        let (cx, cy) = silhouette_center(&pet, n, x, y);
        // Measured centre of the tucked silhouette, excluding the marker.
        error[turn] += (cx - 24.).hypot(cy + 21.) / 18.;
    }
    assert!(error.iter().all(|&e| e < 3.5), "{error:?}");
}

#[test]
fn sleeping_hover_clears_the_cap_on_compact_and_high_density_displays() {
    let pt = POINT { x: 960, y: 540 };
    for (skin, size, dpi) in [(1, 0, 96), (2, 1, 192), (1, 0, 288)] {
        let mut r = Replay::new(skin, size, dpi, (0, 0));
        let n = r.screen.n;
        r.scene.motion.set_scale(n as f32 / 190.);
        r.scene.motion.settings.sleep_fx = false;
        for _ in 0..45 * 60 {
            r.scene.simulate(DT, 0., 0., 0, 0);
        }
        let beam = glyph::pixels(r.side, OCR_IBEAM, "ring");
        r.advance(pt, Some(OCR_NORMAL), 0, 0);
        for frame in 0..240 {
            if frame > 24 && frame % 6 != 0 {
                r.scene.simulate(DT, 0., 0., 0, 0);
                continue;
            }
            let (pet, _, (x, y)) = r.advance(pt, Some(OCR_IBEAM), 0, 0);
            if frame < 24 {
                continue;
            }
            for (i, &pixel) in beam.iter().enumerate() {
                if pixel >> 24 <= 120 {
                    continue;
                }
                let px = ((i % r.side) as i32 - (r.side / 2) as i32 - x) as usize;
                let py = ((i / r.side) as i32 - (r.side / 2) as i32 - y) as usize;
                assert!(
                    px >= n || py >= n || pet[py * n + px] >> 24 <= 200,
                    "skin {skin} size {size} DPI {dpi} frame {frame}"
                );
            }
        }
    }
}

#[test]
fn sleep_letters_do_not_displace_the_cat_along_the_rim() {
    for skin in 0..3 {
        for (x, y, role) in [
            (0, 0, OCR_NORMAL),
            (960, 0, OCR_NORMAL),
            (1919, 0, OCR_NORMAL),
            (960, 40, OCR_NORMAL),
            (960, 58, OCR_NORMAL),
            (960, 540, OCR_NORMAL),
            (960, 2, OCR_IBEAM),
        ] {
            let mut on = Replay::new(skin, 1, 96, (0, 0));
            let mut off = Replay::new(skin, 1, 96, (0, 0));
            let pt = POINT { x, y };
            off.scene.motion.settings.sleep_fx = false;
            for r in [&mut on, &mut off] {
                let (ex, ey) = r.screen.edges(pt);
                r.scene.context(role == OCR_IBEAM, false, 0, ex, ey);
                r.scene.pointer_role(Some(role));
                r.scene.motion.set_scale(r.screen.n as f32 / 190.);
                for _ in 0..(45 * 60) {
                    r.scene.simulate(DT, 0., 0., 0, 0);
                }
            }
            // Three letters, one 3.4 second cycle. Check every phase.
            for tick in 0..204 {
                let (a, _, p) = on.advance(pt, Some(role), 0, 0);
                let (b, _, q) = off.advance(pt, Some(role), 0, 0);
                assert_eq!(p, q, "{skin} ({x},{y}) {role} frame {tick}");
                assert_eq!(on.scene.hot, off.scene.hot);
                assert!(
                    a != b,
                    "invisible Z on skin={skin} ({x},{y}) {role} frame {tick}"
                );
                for (i, (&u, &v)) in a.iter().zip(&b).enumerate() {
                    if u == v {
                        continue;
                    }
                    assert!(v >> 24 < 200);
                    if role == OCR_IBEAM {
                        let lane = on.placement.protected_lane(pt, on.screen.n);
                        let px = x + p.0 + (i % on.screen.n) as i32;
                        let py = y + p.1 + (i / on.screen.n) as i32;
                        assert!(
                            !(lane.left..lane.right).contains(&px)
                                || !(lane.top..lane.bottom).contains(&py)
                        );
                    }
                }
            }
        }
    }
}
#[test]
fn sleeping_hover_keeps_the_same_flank_and_the_ibeam_clear() {
    let mut worst = 0.0_f32;
    let mut hits = 0;
    let mut flip = 0.0_f32;
    for (dpi, skin) in [(96, 0), (96, 1), (96, 2), (192, 0), (192, 1), (192, 2)] {
        let mut r = Replay::new(skin, 1, dpi, (0, 0));
        let k = dpi as f32 / 96.;
        let pt = POINT {
            x: 960,
            y: (18. * k) as i32,
        };
        let n = r.screen.n;
        let (ex, ey) = r.screen.edges(pt);
        r.scene.context(false, false, 0, ex, ey);
        r.scene.motion.set_scale(n as f32 / 190.);
        r.scene.motion.settings.sleep_fx = false;
        for _ in 0..2700 {
            r.scene.simulate(DT, 0., 0., 0, 0);
        }
        let beam = glyph::pixels(r.side, OCR_IBEAM, "ring");
        let mut prev = None::<(i32, i32)>;
        let mut first = None;
        for j in 0..72 {
            let id = if (10..49).contains(&j) {
                OCR_IBEAM
            } else {
                OCR_NORMAL
            };
            let (p, _, ofs) = r.advance(pt, Some(id), 0, 0);
            if let Some((px, py)) = prev {
                worst = worst.max(((ofs.0 - px) as f32).hypot((ofs.1 - py) as f32) / k);
            }
            prev = Some(ofs);
            let h = r.scene.render.head_pos;
            let (hx, hy) = *first.get_or_insert(h);
            flip = flip.max((h.0 - hx).hypot(h.1 - hy) / k);
            assert!(r.scene.motion.effects.sleep > 0.99);
            if id == OCR_IBEAM {
                for (idx, v) in beam.iter().enumerate() {
                    let x = ((idx % r.side) as i32 - ofs.0 - (r.side / 2) as i32) as usize;
                    let y = ((idx / r.side) as i32 - ofs.1 - (r.side / 2) as i32) as usize;
                    if x < n && y < n && *v >> 24 > 0 && p[y * n + x] >> 24 > 0 {
                        hits += 1;
                    }
                }
            }
        }
    }
    eprintln!("shift = {worst}, head = {flip}, hits = {hits}");
    assert_eq!(hits, 0);
    assert!(worst <= 14.);
    assert!(flip < 3.);
}

#[test]
fn curled_silhouette_settles_again_after_a_small_wake_without_covering_the_ring() {
    // 040625947 and 041012109 have an opaque centre about (+15, -18)
    // relative to the normal pointer at 96 DPI. Leave room for a larger
    // chin or accessories above the ring on the bundled custom skins.
    for skin in 0..3 {
        for dpi in [96, 192] {
            let mut r = Replay::new(skin, 1, dpi, (0, 0));
            let n = r.screen.n;
            let k = dpi as f32 / 96.;
            r.scene.motion.set_scale(n as f32 / 190.);
            r.scene.motion.settings.sleep_fx = false;
            let mut pt = POINT { x: 960, y: 540 };
            for _ in 0..(42 * 60) {
                r.scene.simulate(DT, 0., 0., 0, 0);
            }
            for nap in 0..2 {
                if nap == 1 {
                    pt.x += (8. * k) as i32;
                    let mut last = None;
                    // Include the stretch: the forepaws can cross the
                    // ring well after the initial wake-up has finished.
                    for tick in 0..(4 * 60 + 8) {
                        let (pet, _, (x, y)) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
                        assert!(
                            pet[(-y) as usize * n + (-x) as usize] >> 24 <= 200,
                            "skin {skin}, DPI {dpi}, wake frame {tick} covered the ring centre"
                        );
                        if tick >= 12 {
                            continue;
                        }
                        let (u, v) = r.scene.motion.chased(pt.x, pt.y);
                        let correction = x + pt.x - u + r.scene.hot.0 as i32;
                        if let Some(previous) = last {
                            assert!(((correction - previous) as f32).abs() <= 2. * k);
                        }
                        last = Some(correction);
                        assert!((y + pt.y - v + r.scene.hot.1 as i32).abs() <= (4. * k) as i32);
                    }
                    assert_eq!(last, Some(0));
                }
                let mut first = None;
                for _ in 0..8 {
                    let (pet, _, (x, y)) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
                    assert!(r.scene.motion.effects.sleep > 0.99);
                    assert_eq!(*first.get_or_insert((x, y)), (x, y));
                    let mut sum = (0, 0);
                    let mut count = 0;
                    for (i, &pixel) in pet.iter().enumerate() {
                        if pixel >> 24 > 200 {
                            sum.0 += x + (i % n) as i32;
                            sum.1 += y + (i / n) as i32;
                            count += 1;
                        }
                    }
                    let cx = sum.0 as f32 / count as f32 / k;
                    let cy = sum.1 as f32 / count as f32 / k;
                    // The long-haired directional pose has a higher opaque
                    // centre. It stays on the desk during the eight-pixel nudge.
                    let expected = if r.scene.cats[skin].style == crate::cat::Style::Columbia {
                        (10.25 - 8. * nap as f32, -31.)
                    } else {
                        (15.5, -18.)
                    };
                    assert!(
                        (cx - expected.0).abs() < 1.3 && (cy - expected.1).abs() < 3.,
                        "skin {skin}, DPI {dpi}, nap {nap}: ({cx}, {cy})"
                    );
                    assert!(
                        pet[(-y) as usize * n + (-x) as usize] >> 24 <= 200,
                        "skin {skin}, DPI {dpi}, nap {nap} covered the ring centre"
                    );
                }
            }
        }
    }
}
