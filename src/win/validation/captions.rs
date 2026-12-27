// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

#[test]
fn paw_contact_respects_real_hotspots_and_cannot_steer_the_body() {
    for (cat, dpi, x, y, role) in [
        (0, 192, 960, 650, OCR_NORMAL),
        (1, 96, 1919, 1079, OCR_HAND),
        (2, 144, 1, 2, OCR_NORMAL),
        (1, 192, 0, 1079, OCR_NORMAL),
        (0, 96, 1919, 0, OCR_HAND),
        (0, 96, 960, 540, OCR_IBEAM),
        (2, 96, 1870, 65, OCR_SIZENS),
    ] {
        let mut hit = Replay::new(cat, 1, dpi, (0, 0));
        let mut bare = Replay::new(cat, 1, dpi, (0, 0));
        bare.scene.motion.settings.impact_fx = false;
        let mut pulses = 0;
        let mut lit = false;
        let mark = glyph::pixels(hit.side, role, "ring");
        let mut outside = false;
        for tick in 0..51 {
            let pt = POINT { x, y };
            let buttons = u8::from((5..32).contains(&tick));
            let (a, _, p) = hit.advance(pt, Some(role), buttons, 0);
            let (b, _, q) = bare.advance(pt, Some(role), buttons, 0);
            assert_eq!(p, q);
            assert_eq!(hit.scene.hot, bare.scene.hot);
            let different = a != b;
            if different {
                let n = hit.screen.n;
                for (i, (va, vb)) in a.iter().zip(b.iter()).enumerate() {
                    if va == vb {
                        continue;
                    }
                    let dx = (i % n) as i32 + p.0;
                    let dy = (i / n) as i32 + p.1;
                    let xx = (dx + (hit.side / 2) as i32) as usize;
                    let yy = (dy + (hit.side / 2) as i32) as usize;
                    outside |=
                        xx >= hit.side || yy >= hit.side || mark[yy * hit.side + xx] >> 24 == 0;
                    assert!(dx.abs() <= n as i32 / 9 && dy.abs() <= n as i32 / 12);
                }
                if !lit {
                    pulses += 1;
                }
            }
            lit = different;
        }
        assert_eq!(
            pulses,
            i32::from(matches!(role, OCR_NORMAL | OCR_HAND)),
            "{cat} {dpi} {x} {y}"
        );
        assert_eq!(outside, pulses == 1, "{cat} {dpi} {x} {y}");
    }
}

#[test]
fn wide_captions_keep_the_same_contact_and_never_push_the_body_out_of_a_corner() {
    let mut worst = 0.0f32;
    for cat in 0..3 {
        let mut worst_cat = 0.0f32;
        for (x, y) in [
            (1, 1),
            (1, 540),
            (1919, 1),
            (1919, 1079),
            (960, 1),
            (960, 1079),
        ] {
            let mut base = Replay::new(cat, 1, 96, (0, 0));
            let mut shown = Replay::new(cat, 1, 96, (0, 0));
            shown.scene.motion.settings.say_left = "现在请你等一下喵".into();
            for i in 0..36 {
                let pt = POINT { x, y };
                let pressed = u8::from((6..12).contains(&i));
                let (a, _, p) = base.advance(pt, Some(OCR_NORMAL), pressed, 0);
                let (b, _, q) = shown.advance(pt, Some(OCR_NORMAL), pressed, 0);
                if i == 14 {
                    assert_ne!(a, b);
                }
                assert_eq!(base.scene.hot, shown.scene.hot);
                assert_eq!(
                    (base.placement.dx, base.placement.dy),
                    (shown.placement.dx, shown.placement.dy)
                );
                // Compare pixels in screen coordinates. A changed transparent
                // margin or cursor bitmap size is not body displacement.
                let n = base.screen.n as i32;
                let mut visible = 0;
                let mut changed = 0;
                for (k, v) in a.iter().enumerate() {
                    if v >> 24 < 200 {
                        continue;
                    }
                    let x = k as i32 % n + p.0 - q.0;
                    let y = k as i32 / n + p.1 - q.1;
                    assert!((0..n).contains(&x) && (0..n).contains(&y));
                    visible += 1;
                    if *v != b[(y * n + x) as usize] {
                        changed += 1;
                    }
                }
                assert!(visible > 0);
                let ratio = changed as f32 / visible as f32;
                if ratio > worst_cat && ratio > 0.02 {
                    println!(
                        "cat {cat} {x},{y} frame {i}: {p:?} -> {q:?} overlap {ratio} body {:?}",
                        Bounds::measure(&a, n as usize)
                    );
                }
                worst_cat = worst_cat.max(ratio);
            }
        }
        println!("skin {cat} most covered {worst_cat:.4}");
        worst = worst.max(worst_cat);
    }
    assert!(worst < 0.02, "caption covers {worst} of body");
}

#[test]
fn configurable_edge_range_preserves_hard_containment_and_pointer_clearance() {
    for range in [0.5, 1., 2.] {
        let mut r = Replay::new(1, 1, 144, (-1920, 0));
        r.scene.motion.settings.edge_range = range;
        r.scene.motion.settings.say_select = "我在旁边等你喵".into();
        let n = r.screen.n;
        let pt = POINT {
            x: -480,
            y: (n as f32 * 0.4) as i32,
        };
        let (_, edge) = r.screen.edges_in(pt, range);
        if range < 1. {
            assert_eq!(edge, 0.);
        } else {
            assert!(edge < -0.1);
        }
        for tick in 0..28 {
            let p = POINT {
                x: -1850 + 3 * tick,
                y: 4,
            };
            let (_, b, _) = r.advance(p, Some(OCR_IBEAM), 1, 0);
            if tick > 3 {
                assert!(r.scene.motion.is_dragging());
                assert!(b.top > p.y + 24 || b.left > p.x + 14 || b.right < p.x - 14);
            }
        }
    }
}

#[test]
fn wrapped_selection_keeps_the_caret_clear_across_the_upper_edge_in_both_directions() {
    for (cat, dpi) in [(0, 96), (1, 144), (2, 192)] {
        for x in [-1912, -960, -8] {
            let mut r = Replay::new(cat, 0, dpi, (-1920, 0));
            r.scene.motion.settings.say_select = "我先给你让个位置".into();
            r.scene.motion.settings.say_seconds = 3.;
            let mut visible = 0;
            for i in 0i32..88 {
                let pt = POINT {
                    x,
                    y: 4 + (i - 44).abs() * 7,
                };
                r.advance(pt, Some(OCR_IBEAM), 1, 0);
                if i < 4 {
                    continue;
                }
                assert!(r.scene.motion.is_dragging());
                let lane = r.placement.protected_lane(pt, r.screen.n);
                if let Some(b) = r.placement.caption.visible {
                    assert!(
                        b.left >= lane.right
                            || b.right <= lane.left
                            || b.top >= lane.bottom
                            || b.bottom <= lane.top
                    );
                    visible += 1;
                }
            }
            assert_eq!(visible, 84, "{cat} {dpi} {x}");
        }
    }
}

#[test]
fn drop_caption_stays_wrapped_after_the_shorter_pointer_clearance_expires() {
    let mut jumps = 0;
    let mut worst = 0;
    for (dpi, size) in [(96, 0), (96, 1), (144, 1), (192, 0)] {
        for y in [4, 112, 540] {
            for skin in 0..3 {
                for select in [false, true] {
                    let mut r = Replay::new(skin, size, dpi, (-1920, 0));
                    r.scene.motion.settings.say_drag_end = "放在这里就好啦喵".into();
                    r.scene.motion.settings.say_select_end = "帮你把字都选好了".into();
                    r.scene.motion.settings.say_seconds = 1.6;
                    let mut previous: Option<Bounds> = None;
                    let mut width_change = 0;
                    for i in 0..62 {
                        let pt = POINT {
                            x: -960 + i.min(6) * 4,
                            y,
                        };
                        let id = if select && i < 4 {
                            OCR_IBEAM
                        } else {
                            OCR_NORMAL
                        };
                        r.advance(pt, Some(id), u8::from(i < 10), 0);
                        if i < 10 {
                            continue;
                        }
                        assert!(r.scene.message().is_some());
                        let b = r.placement.caption.visible.unwrap();
                        assert!(
                            b.left >= pt.x + 5
                                || b.right <= pt.x - 5
                                || b.top >= pt.y + 5
                                || b.bottom <= pt.y - 5,
                            "caption {b:?} overlaps the pointer in frame {i}"
                        );
                        if let Some(a) = previous {
                            let jump = ((b.right - b.left) - (a.right - a.left)).abs();
                            width_change = width_change.max(jump);
                        }
                        previous = Some(b);
                    }
                    assert!(!r.scene.motion.needs_clearance());
                    jumps += i32::from(width_change > 4);
                    worst = worst.max(width_change);
                }
            }
        }
    }
    println!("drag or selection: {jumps}/72 captions reflowed, largest width change {worst} px");
    assert_eq!(jumps, 0);
}
