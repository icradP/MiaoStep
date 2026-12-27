// SPDX-License-Identifier: AGPL-3.0-only
//! Replayed button masks, screen samples and process-private cursor handles only.
use super::*;
use crate::motion::Motion;

fn held_at(raw: &mut Raw, m: &mut Motion, x: i32, text: bool, b: u8, dt: f32) {
    let (buttons, repeat, wheel, origin) = raw.sample(b, text);
    raw.apply_points(m, buttons, POINT { x, y: 70 });
    m.context(origin, false, 0, 0., 0.);
    m.repress(repeat);
    // As in the desktop loop after a DPI transition or hidden cursor,
    // the chase sees no displacement on its first fresh screen sample.
    m.advance(dt, 0., 0., buttons, wheel);
}

#[test]
fn a_monitor_change_or_a_hidden_pointer_preserves_the_original_drag() {
    let mut broken = [0; 2];
    for hz in [30, 60, 120, 144] {
        for text in [false, true] {
            for raw_edges in [false, true] {
                for gap in [false, true] {
                    let dt = 1. / hz as f32;
                    let mut m = Motion::new();
                    let mut raw = Raw::default();
                    if raw_edges {
                        raw.edge(1, 0);
                        raw.primary_point(true, POINT { x: -17, y: 70 });
                        raw.press_text(text);
                    }
                    held_at(&mut raw, &mut m, -17, text, 1, dt);
                    assert!(!m.is_dragging());
                    if gap {
                        raw.cursor_gap(&mut m, true);
                    }
                    m.reset_chase();
                    m.set_dpi(144);
                    held_at(&mut raw, &mut m, 20, !text, 1, dt);
                    if !m.is_dragging() || m.over_text() != text {
                        broken[usize::from(gap)] += 1;
                    }
                    if raw_edges {
                        raw.edge(0, 1);
                        raw.primary_point(false, POINT { x: 20, y: 70 });
                    }
                    held_at(&mut raw, &mut m, 20, false, 0, dt);
                    assert!(!m.is_dragging() && !m.over_text());
                    for _ in 0..hz {
                        held_at(&mut raw, &mut m, 20, false, 0, dt);
                    }
                    assert!(!m.needs_clearance());
                }
            }
        }
    }
    assert_eq!(broken, [0, 0], "[monitor only, monitor plus hidden cursor]");
}

#[test]
fn a_missing_cursor_does_not_lose_a_selection_or_replay_it_after_release() {
    for cancelled in [false, true] {
        let mut m = Motion::new();
        let mut raw = Raw::default();
        held_at(&mut raw, &mut m, 20, true, 1, DT);
        m.context(false, false, 0, 0., 0.);
        m.advance(DT, 32., 0., 1, 0);
        assert!(m.over_text() && m.is_dragging());
        raw.scroll(120);
        raw.cursor_gap(&mut m, true);
        assert_eq!(raw.wheel, 0);
        held_at(&mut raw, &mut m, 52, false, 1, DT);
        assert!(m.over_text() && m.is_dragging());
        if !cancelled {
            // Actual release and a new press during the hidden interval.
            raw.edge(0, 1);
            raw.edge(1, 0);
        }
        raw.cursor_gap(&mut m, !cancelled);
        assert!(!m.needs_clearance());
        assert_eq!(raw.sample(0, false), (0, 0, 0, false));
        held_at(&mut raw, &mut m, 300, false, 1, DT);
        assert!(!m.over_text() && !m.is_dragging());
    }
}

#[test]
fn a_late_ole_badge_does_not_hit_the_release_tail() {
    let mut collisions = 0;
    let mut frames = 0;
    let mut worst = 0;
    for dpi in [96, 144, 192, 240, 288] {
        let side = 32 * dpi / 96;
        for icon in ole_feedback(side as i32) {
            let ((hx, hy), pixels) = icon.read();
            for skin in 0..3 {
                let mut r = Replay::new(skin, 0, dpi, (-1920, 0));
                let pt = POINT { x: -640, y: 6 };
                for i in 0..24 {
                    let held = i < 14;
                    let buttons = u8::from(held);
                    let next = if i == 0 {
                        POINT { x: pt.x - 54, ..pt }
                    } else {
                        pt
                    };
                    let old = r.last.replace(next).unwrap_or(next);
                    r.scene.context(false, false, 0, 0., -1.);
                    r.scene.pointer_role(None);
                    let n = r.screen.n;
                    let mut pet =
                        r.scene
                            .body_frame(DT, (next.x - old.x) as f32, 0., buttons, 0, n);
                    let m = &r.scene.motion;
                    r.placement.desktop_feedback(m, Some(icon.0));
                    let at = r.scene.place(
                        &mut r.placement,
                        &r.screen,
                        &mut pet,
                        Pointer {
                            pt: next,
                            role: None,
                            avoid: m.needs_clearance(),
                        },
                        DT,
                    );
                    if held {
                        continue;
                    }
                    let m = &r.scene.motion;
                    assert!(m.needs_clearance() && !m.is_dragging());
                    let mut hit = 0;
                    for (j, color) in pixels.iter().enumerate() {
                        let x = (next.x + (j % side) as i32 - hx as i32 - at.x) as usize;
                        let y = (next.y + (j / side) as i32 - hy as i32 - at.y) as usize;
                        if color >> 24 != 0 && x < n && y < n && pet[y * n + x] >> 24 != 0 {
                            hit += 1;
                        }
                    }
                    worst = worst.max(hit);
                    collisions += usize::from(hit != 0);
                    frames += 1;
                }
                // Both returning to a stock cursor and expiring the tail
                // must remove the reserved region, even with the same handle.
                if skin == 0 {
                    r.placement.desktop_feedback(&r.scene.motion, None);
                } else {
                    for _ in 0..15 {
                        r.scene.motion.advance(DT, 0., 0., 0, 0);
                    }
                    assert!(!r.scene.motion.needs_clearance());
                    r.placement.desktop_feedback(&r.scene.motion, Some(icon.0));
                }
                assert_eq!(r.placement.badge.space, badge::Insets::default());
            }
        }
    }
    println!("release collisions {collisions}/{frames}, worst {worst} pixels");
    assert_eq!(collisions, 0);
}

#[test]
fn custom_cursor_does_not_install_an_unrelated_dot() {
    let mut frames = CursorFrames::default();
    let mut sink = PrivateSink::default();
    for role in [None, None, Some(OCR_IBEAM), None] {
        let image = CursorImage {
            role,
            side: 32,
            pixels: &[],
            n: 0,
            offset: (0, 0),
            mode: "dot",
        };
        assert!(!frames.present(&mut sink, image).unwrap());
    }
    assert!(sink.0.is_empty());
    for _ in 0..3 {
        let image = CursorImage {
            role: Some(OCR_NORMAL),
            side: 32,
            pixels: &[],
            n: 0,
            offset: (0, 0),
            mode: "dot",
        };
        assert!(!frames.present(&mut sink, image).unwrap());
    }
    assert_eq!(sink.0.len(), 1);
}

#[test]
fn retiring_an_old_role_keeps_the_current_large_frame_marker() {
    let mut frames = CursorFrames::default();
    let mut sink = PrivateSink::default();
    let draw = |frames: &mut CursorFrames, sink: &mut PrivateSink, role, x| {
        frames
            .present(
                sink,
                CursorImage {
                    role: Some(role),
                    side: 32,
                    pixels: &[0xffff_ffff; 16],
                    n: 4,
                    offset: (x, 12),
                    mode: "ring",
                },
            )
            .unwrap()
    };
    assert!(draw(&mut frames, &mut sink, OCR_NORMAL, 12));
    // Publishing the I-beam precedes removing the cat from the old arrow.
    for _ in 0..12 {
        assert!(!draw(&mut frames, &mut sink, OCR_IBEAM, 300));
    }
    let written: Vec<_> = sink.0.iter().map(|(role, _)| *role).collect();
    assert_eq!(written, [OCR_NORMAL, OCR_IBEAM, OCR_NORMAL]);
}

#[test]
fn late_drag_feedback_after_release_or_a_one_frame_role_gap() {
    let (mut overlaps, mut frames, mut worst) = ([0; 2], 0, 0);
    for dpi in [96, 144, 192, 240, 288] {
        for skin in 0..3 {
            for gap in [false, true] {
                let mut r = Replay::new(skin, 0, dpi, (-1920, 0));
                let pt = POINT { x: -650, y: 6 };
                let origin = POINT { x: pt.x - 54, ..pt };
                r.advance(origin, Some(OCR_NORMAL), 1, 0);
                if gap {
                    r.placement.ole_preview(true, dpi);
                    r.advance(pt, None, 1, 0);
                    assert!(r.scene.motion.is_dragging());
                }
                let n = r.screen.n;
                for tick in 0..10 {
                    let m = &mut r.scene.motion;
                    if tick == 0 {
                        m.primary_offsets(
                            Some(crate::pose::vec2(54., 0.)),
                            Some(crate::pose::Vec2::ZERO),
                        );
                    }
                    let custom = !gap || tick != 0;
                    r.scene.context(false, false, 0, 0., -1.);
                    r.scene.pointer_role((!custom).then_some(OCR_NORMAL));
                    let mut pet = r.scene.body_frame(
                        DT,
                        if tick == 0 && !gap { 54. } else { 0. },
                        0.,
                        0,
                        0,
                        n,
                    );
                    let m = &r.scene.motion;
                    assert!(m.needs_clearance() && !m.is_dragging());
                    // Use exactly the same decision as desktop_feedback, with
                    // the preview's OLE geometry instead of a live HCURSOR.
                    let reserve = m.reserve_drag_feedback(custom);
                    r.placement.ole_preview(reserve && custom, dpi);
                    let at = r.scene.place(
                        &mut r.placement,
                        &r.screen,
                        &mut pet,
                        Pointer {
                            pt,
                            role: (!custom).then_some(OCR_NORMAL),
                            avoid: true,
                        },
                        DT,
                    );
                    if !custom {
                        continue;
                    }
                    let mut hits = 0;
                    for (i, color) in pet.iter().enumerate() {
                        let x = (at.x + (i % n) as i32 - pt.x) * 96;
                        let y = (at.y + (i / n) as i32 - pt.y) * 96;
                        let d = dpi as i32;
                        // Solid square of a synthetic 11 x 11 copy badge.
                        if color >> 24 > 0
                            && (10 * d..21 * d).contains(&x)
                            && (20 * d..31 * d).contains(&y)
                        {
                            hits += 1;
                        }
                    }
                    worst = worst.max(hits);
                    overlaps[usize::from(gap)] += usize::from(hits != 0);
                    frames += 1;
                }
                // A subsequent ordinary text hover still needs the caret
                // lane after the release timer expires, but no badge.
                let m = &mut r.scene.motion;
                m.context(true, false, 0, 0., 0.);
                for _ in 0..12 {
                    m.advance(DT, 0., 0., 0, 0);
                }
                assert!(m.needs_clearance() && !m.reserve_drag_feedback(true));
            }
        }
    }
    println!("late badge overlaps {overlaps:?} in {frames} frames, worst {worst} px");
    assert_eq!(overlaps, [0, 0]);
}

#[test]
fn tap_then_live_drag_protects_the_badge_or_caret_without_an_intermediate_paint() {
    let (mut frames, mut hits, mut worst) = ([0; 2], [0; 2], [0; 2]);
    for dpi in [96, 144, 192, 240, 288] {
        for skin in 0..3 {
            for text in [false, true] {
                for count in [1, 2] {
                    let mut r = Replay::new(skin, 0, dpi, (-1920, 0));
                    let mut raw = Raw::default();
                    let pt = POINT { x: -650, y: 6 };
                    let start = POINT { x: pt.x - 54, ..pt };
                    r.advance(start, Some(OCR_NORMAL), 0, 0);
                    for _ in 0..count {
                        raw.edge(1, 0);
                        raw.primary_point(true, start);
                        raw.press_text(false);
                        raw.edge(0, 1);
                        raw.primary_point(false, start);
                    }
                    raw.edge(1, 0);
                    raw.primary_point(true, start);
                    raw.press_text(text);
                    raw.primary_move(pt);
                    for i in 0..count {
                        let n = r.screen.n;
                        let m = &mut r.scene.motion;
                        let (b, repeat, wheel, origin) = raw.sample_at(m, pt, 1, false);
                        m.context(origin, false, 0, 0., -1.);
                        m.repress(repeat);
                        let role = text.then_some(OCR_IBEAM);
                        r.scene.pointer_role(role);
                        let mut pet =
                            r.scene
                                .body_frame(DT, if i == 0 { 54. } else { 0. }, 0., b, wheel, n);
                        let m = &r.scene.motion;
                        r.placement
                            .ole_preview(!text && m.reserve_drag_feedback(true), dpi);
                        let at = r.scene.place(
                            &mut r.placement,
                            &r.screen,
                            &mut pet,
                            Pointer {
                                pt,
                                role,
                                avoid: m.needs_clearance(),
                            },
                            DT,
                        );
                        let mut covered = 0;
                        for (j, pixel) in pet.iter().enumerate() {
                            if pixel >> 24 == 0 {
                                continue;
                            }
                            let x = (at.x + (j % n) as i32 - pt.x) * 96;
                            let y = (at.y + (j / n) as i32 - pt.y) * 96;
                            let d = dpi as i32;
                            let inside = if text {
                                x.abs() <= d && y.abs() <= 10 * d
                            } else {
                                (10 * d..21 * d).contains(&x) && (20 * d..31 * d).contains(&y)
                            };
                            covered += usize::from(inside);
                        }
                        let k = usize::from(text);
                        frames[k] += 1;
                        hits[k] += i32::from(covered > 0);
                        worst[k] = worst[k].max(covered);
                    }
                }
            }
        }
    }
    println!(
        "tap then drag: {frames:?} frames, {hits:?} collisions, worst {worst:?} pixels [badge, caret]"
    );
    assert_eq!(hits, [0; 2]);
}

#[test]
fn a_press_started_beside_the_edit_protects_the_displayed_caret_without_selecting() {
    let mut hits = [0; 3];
    let mut worst = [0; 3];
    let mut frames = [0; 3];
    for dpi in [96, 192, 288] {
        for skin in 0..3 {
            for y in [8, 540] {
                let mut r = Replay::new(skin, 0, dpi, (-1920, 0));
                let pt = POINT { x: -960, y };
                let n = r.screen.n;
                let mut raw = Raw::default();
                let beam = glyph::pixels(r.side, OCR_IBEAM, "ring");
                r.advance(pt, Some(OCR_NORMAL), 0, 0);
                raw.edge(1, 0);
                raw.primary_point(true, pt);
                raw.press_text(false);
                // The I-beam is visible on the first presentation even
                // when it was still an arrow at the input sample.
                let mut p = POINT { x: pt.x + 1, ..pt };
                for i in 0..36 {
                    let k = if i == 0 {
                        0
                    } else if i < 20 {
                        1
                    } else {
                        2
                    };
                    if i == 20 {
                        p.x += dpi as i32 / 3;
                    }
                    raw.primary_move(p);
                    let m = &mut r.scene.motion;
                    let (buttons, repeat, wheel, text) = raw.sample_at(m, p, 1, i > 0);
                    let (ex, ey) = r.screen.edges(p);
                    m.context(text, false, 0, ex, ey);
                    m.repress(repeat);
                    let old = r.last.replace(p).unwrap();
                    let mut pixels =
                        r.scene
                            .body_frame(DT, (p.x - old.x) as f32, 0., buttons, wheel, n);
                    let m = &r.scene.motion;
                    assert_eq!(m.is_dragging(), i >= 20);
                    assert!(!m.over_text());
                    let at = r.scene.place(
                        &mut r.placement,
                        &r.screen,
                        &mut pixels,
                        Pointer {
                            pt: p,
                            role: Some(OCR_IBEAM),
                            avoid: m.needs_clearance(),
                        },
                        DT,
                    );
                    let mut hit = 0;
                    for (j, &v) in beam.iter().enumerate() {
                        let x = (p.x - at.x + (j % r.side) as i32 - (r.side / 2) as i32) as usize;
                        let y = (p.y - at.y + (j / r.side) as i32 - (r.side / 2) as i32) as usize;
                        if x < n && y < n && v >> 24 > 120 && pixels[y * n + x] >> 24 > 200 {
                            hit += 1;
                        }
                    }
                    hits[k] += i32::from(hit > 0);
                    worst[k] = worst[k].max(hit);
                    frames[k] += 1;
                }
            }
        }
    }
    println!("caret hits {hits:?} of {frames:?} worst {worst:?} [entry, held, drag]");
    assert_eq!(hits, [0; 3]);
}
