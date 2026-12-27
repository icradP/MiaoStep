// SPDX-License-Identifier: AGPL-3.0-only
//! In-memory WM_INPUT packets and animation samples only. No OS calls.
use super::{POINT, Raw};
use crate::motion::Motion;

const VERTICAL: u16 = 0x400;
const HORIZONTAL: u16 = 0x800;

#[test]
fn wheel_direction_is_latest_and_horizontal_right_rolls_forward() {
    for (flag, units, expected) in [
        (VERTICAL, 120, 120),
        (VERTICAL, -120, -120),
        (HORIZONTAL, 120, -120),
        (HORIZONTAL, -120, 120),
        (HORIZONTAL, i16::MIN, 32_768),
    ] {
        let mut raw = Raw::default();
        raw.mouse(flag, units as u16, false);
        let wheel = raw.take(0).2;
        assert_eq!(wheel, expected);
        let mut m = Motion::new();
        let (_, _, angle) = m.advance(1. / 60., 0., 0., 0, wheel);
        assert!(angle * (expected as f32) < 0.);
    }
    for sign in [-1i16, 1] {
        let mut raw = Raw::default();
        raw.mouse(VERTICAL, (-120 * sign) as u16, false);
        raw.mouse(VERTICAL, (120 * sign) as u16, false);
        assert_eq!(raw.take(0).2, 120 * i32::from(sign));
        for _ in 0..8_000 {
            raw.scroll(-i32::from(sign));
            raw.scroll(i32::from(sign));
        }
        raw.scroll(11 * i32::from(sign));
        raw.scroll(0);
        assert_eq!(raw.take(0).2, 12 * i32::from(sign));
        assert_eq!(raw.take(0).2, 0);
    }
}

fn tap(raw: &mut Raw, start: i32, end: i32, text: bool) {
    raw.edge(1, 0);
    raw.primary_point(true, POINT { x: start, y: -42 });
    raw.press_text(text);
    raw.edge(0, 1);
    raw.primary_point(false, POINT { x: end, y: -42 });
}

fn frame(raw: &mut Raw, m: &mut Motion, x: i32, dt: f32) -> (u8, u8, i32, bool) {
    let sample = raw.sample_at(m, POINT { x, y: -42 }, 0, false);
    let (buttons, repeat, wheel, text) = sample;
    m.context(text, false, 0, 0., 0.);
    m.repress(repeat);
    m.advance(dt, 0., 0., buttons, wheel);
    sample
}

#[test]
fn rapid_taps_keep_separate_origins_release_points_and_text_roles() {
    let mut raw = Raw::default();
    let mut m = Motion::new();
    tap(&mut raw, -960, -958, true);
    tap(&mut raw, -40, -35, false);
    tap(&mut raw, 260, 265, true);
    let dt = 1. / 60.;
    for (repeat, text, drag) in [(0, true, false), (1, false, false), (1, true, true)] {
        assert_eq!(frame(&mut raw, &mut m, 500, dt), (1, repeat, 0, text));
        assert_eq!(m.over_text(), text);
        assert_eq!(m.is_dragging(), drag);
    }
    // The real up was 235 px before the current pointer. This travel
    // belongs to the release, not to the last five-pixel selection.
    assert_eq!(frame(&mut raw, &mut m, 500, dt), (0, 0, 0, false));
    assert!(!m.needs_clearance() && !m.is_dragging());
}

#[test]
fn three_clicks_between_paints_produce_three_distinct_contacts() {
    for hz in [30, 60, 120, 144] {
        let mut raw = Raw::default();
        let mut m = Motion::new();
        for _ in 0..3 {
            tap(&mut raw, 15, 15, false);
        }
        let mut hits = 0;
        for _ in 0..2 * hz {
            let prev = m.effects.impact;
            frame(&mut raw, &mut m, 15, 1. / hz as f32);
            hits += i32::from(m.effects.impact > prev);
        }
        assert_eq!(hits, 3, "{hz} Hz");
        assert!(!m.needs_clearance());
    }
}

#[test]
fn overlapping_buttons_chord_but_separate_taps_do_not() {
    let mut raw = Raw::default();
    raw.edge(1, 0);
    raw.edge(2, 0);
    raw.edge(0, 3);
    assert_eq!(raw.take(0), (3, 0, 0));
    assert_eq!(raw.take(0), (0, 0, 0));
    for key in [1, 2, 4] {
        raw.edge(key, 0);
        raw.edge(0, key);
    }
    for key in [1, 2, 4] {
        assert_eq!(raw.take(0), (key, 0, 0));
    }
    assert_eq!(raw.take(0), (0, 0, 0));
}

#[test]
fn wheel_and_complete_click_share_a_paint_without_losing_the_strike() {
    let mut raw = Raw::default();
    let mut m = Motion::new();
    raw.scroll(120);
    tap(&mut raw, 100, 100, true);
    let dt = 1. / 60.;
    assert_eq!(frame(&mut raw, &mut m, 400, dt), (0, 0, 120, false));
    assert_eq!(frame(&mut raw, &mut m, 400, dt), (1, 0, 0, true));
    assert!(!m.is_dragging());
    let mut hits = 0;
    for _ in 0..100 {
        let prev = m.effects.impact;
        frame(&mut raw, &mut m, 400, dt);
        hits += i32::from(m.effects.impact > prev);
    }
    assert_eq!(hits, 1);
    raw.edge(1, 0);
    raw.scroll(30);
    assert_eq!(raw.take(1), (1, 0, 30));
}

#[test]
fn input_flood_retains_the_newest_three_taps_without_a_long_backlog() {
    let mut raw = Raw::default();
    for i in 0..8_000 {
        tap(&mut raw, i, i, i % 2 == 0);
    }
    assert_eq!(raw.earlier.len(), 2);
    assert_eq!(raw.sample(0, true), (1, 0, 0, false));
    assert_eq!(raw.sample(0, false), (1, 1, 0, true));
    assert_eq!(raw.sample(0, true), (1, 1, 0, false));
    assert_eq!(raw.sample(0, false), (0, 0, 0, false));
}

fn contact_point(x: i32, y: i32) -> POINT {
    POINT {
        x: -850 + x,
        y: 162 + y,
    }
}
fn primary_tick(raw: &mut Raw, motion: &mut Motion, pt: POINT, held: bool, hz: u32) {
    let (buttons, repeat, wheel, text) = raw.sample(u8::from(held), false);
    raw.apply_points(motion, buttons, pt);
    motion.context(text, false, 0, 0., 0.);
    motion.repress(repeat);
    motion.advance(1. / hz as f32, 0., 0., buttons, wheel);
}
fn begin_at_origin(raw: &mut Raw, text: bool) {
    raw.edge(1, 0);
    raw.primary_point(true, contact_point(0, 0));
    raw.press_text(text);
}
fn end_at_origin(raw: &mut Raw) {
    raw.edge(0, 1);
    raw.primary_point(false, contact_point(0, 0));
}

#[test]
fn a_return_trip_between_paints_is_a_drag_not_a_strike() {
    let mut missed = 0;
    let mut extra = 0;
    let mut count = 0;
    for hz in [30, 60, 120, 144] {
        for dpi in [96, 120, 144, 192, 240] {
            for text in [false, true] {
                for pattern in 0..3 {
                    let mut raw = Raw::default();
                    let mut m = Motion::new();
                    m.set_dpi(dpi);
                    let pt = contact_point(0, 0);
                    m.settings.say_select = "划".into();
                    m.settings.say_drag = "拖".into();
                    begin_at_origin(&mut raw, text);
                    if pattern == 1 {
                        primary_tick(&mut raw, &mut m, pt, true, hz);
                    }
                    raw.primary_move(contact_point(18, -10));
                    raw.primary_move(pt);
                    if pattern != 2 {
                        end_at_origin(&mut raw);
                    }
                    primary_tick(&mut raw, &mut m, pt, pattern == 2, hz);
                    let label = if text { "划" } else { "拖" };
                    missed +=
                        i32::from(m.speech().map(|s| s.0) != Some(label) || !m.needs_clearance());
                    if pattern == 2 {
                        end_at_origin(&mut raw);
                    }
                    let mut impact = false;
                    for _ in 0..hz {
                        primary_tick(&mut raw, &mut m, pt, false, hz);
                        impact |= m.effects.impact > 0.;
                    }
                    extra += i32::from(impact);
                    count += 1;
                    assert!(!m.needs_clearance());
                }
            }
        }
    }
    assert_eq!((missed, extra, count), (0, 0, 120));
}

#[test]
fn jitter_and_motion_outside_a_press_cannot_create_a_drag() {
    for dpi in [96, 120, 144, 192] {
        for text in [false, true] {
            for enabled in [false, true] {
                for over in [false, true] {
                    let mut raw = Raw::default();
                    let mut m = Motion::new();
                    m.set_dpi(dpi);
                    m.settings.text = enabled;
                    m.settings.drag = enabled;
                    m.settings.select_px = 4.;
                    m.settings.drag_px = 8.;
                    let edge = (if text { 4 } else { 8 }) * dpi as i32 / 96;
                    let d = edge + i32::from(over);
                    raw.primary_move(contact_point(999, -888));
                    begin_at_origin(&mut raw, text);
                    for _ in 0..100 {
                        raw.primary_move(contact_point(d, 0));
                        raw.primary_move(contact_point(-d, 0));
                    }
                    end_at_origin(&mut raw);
                    raw.primary_move(contact_point(999, -888));
                    primary_tick(&mut raw, &mut m, contact_point(100, -100), false, 60);
                    assert_eq!(
                        m.is_dragging(),
                        enabled && over,
                        "{dpi} {text} {over} {enabled}"
                    );
                    assert_eq!(m.over_text(), enabled && text);
                    primary_tick(&mut raw, &mut m, contact_point(100, -100), false, 60);
                    assert!(!m.needs_clearance());
                }
            }
        }
    }
}

#[test]
fn returning_while_held_restarts_the_pause_without_replaying_the_drag() {
    for hz in [30, 60, 120, 144] {
        for text in [false, true] {
            let mut raw = Raw::default();
            let mut m = Motion::new();
            m.settings.say_drag_pause = "等".into();
            m.settings.say_select_pause = "读".into();
            let pt = contact_point(45, 0);
            begin_at_origin(&mut raw, text);
            primary_tick(&mut raw, &mut m, pt, true, hz);
            for _ in 0..hz / 2 + 1 {
                raw.primary_move(pt);
                primary_tick(&mut raw, &mut m, pt, true, hz);
            }
            let word = if text { "读" } else { "等" };
            assert_eq!(m.speech().map(|s| s.0), Some(word));
            raw.primary_move(contact_point(18, -8));
            raw.primary_move(pt);
            primary_tick(&mut raw, &mut m, pt, true, hz);
            assert!(m.is_dragging() && m.speech().is_none());
            for _ in 0..hz / 2 + 1 {
                primary_tick(&mut raw, &mut m, pt, true, hz);
            }
            assert_eq!(m.speech().map(|s| s.0), Some(word));
        }
    }
}

#[test]
fn queued_taps_keep_each_excursion_with_its_own_origin() {
    let mut raw = Raw::default();
    let mut m = Motion::new();
    for (text, d) in [(true, 5), (false, 5), (false, 0)] {
        begin_at_origin(&mut raw, text);
        raw.primary_move(contact_point(d, 0));
        end_at_origin(&mut raw);
    }
    for (text, drag) in [(true, true), (false, false), (false, false)] {
        primary_tick(&mut raw, &mut m, contact_point(999, 0), false, 60);
        assert_eq!(m.over_text(), text);
        assert_eq!(m.is_dragging(), drag);
    }
}

#[test]
fn late_threshold_crossing_belongs_to_the_released_press_when_repressed() {
    let mut wrong = 0;
    let mut taps = 0;
    for hz in [30, 60, 120, 144] {
        for text in [false, true] {
            for roundtrip in [false, true] {
                let mut raw = Raw::default();
                let mut m = Motion::new();
                m.settings.say_drag_end = "放".into();
                m.settings.say_select_end = "选".into();
                m.settings.say_combo = "连".into();
                begin_at_origin(&mut raw, text);
                primary_tick(&mut raw, &mut m, contact_point(0, 0), true, hz);
                let far = contact_point(20, -16);
                raw.primary_move(far);
                raw.edge(0, 1);
                raw.primary_point(false, if roundtrip { contact_point(0, 0) } else { far });
                raw.edge(1, 0);
                raw.primary_point(true, contact_point(220, 220));
                raw.press_text(!text);
                primary_tick(&mut raw, &mut m, contact_point(220, 220), true, hz);
                assert!(!m.is_dragging());
                assert_eq!(m.over_text(), !text);
                let expected = if text { "选" } else { "放" };
                wrong += usize::from(m.speech().map(|s| s.0) != Some(expected));
                raw.edge(0, 1);
                raw.primary_point(false, contact_point(220, 220));
                for _ in 0..hz {
                    let prev = m.effects.impact;
                    primary_tick(&mut raw, &mut m, contact_point(220, 220), false, hz);
                    taps += usize::from(m.effects.impact > prev);
                }
                assert!(!m.needs_clearance());
            }
        }
    }
    assert_eq!((wrong, taps), (0, 16));
}

#[test]
fn rapid_handoff_keeps_the_caption_of_the_active_drag() {
    let mut stale = 0;
    for hz in [30, 60, 120, 144] {
        for text in [false, true] {
            for with_end in [false, true] {
                let mut raw = Raw::default();
                let mut m = Motion::new();
                m.settings.say_drag = "拖动".into();
                m.settings.say_select = "划词".into();
                if with_end {
                    m.settings.say_select_end = "选完".into();
                    m.settings.say_drag_end = "放下".into();
                }
                begin_at_origin(&mut raw, text);
                primary_tick(&mut raw, &mut m, contact_point(0, 0), true, hz);
                raw.primary_move(contact_point(40, 0));
                end_at_origin(&mut raw);
                begin_at_origin(&mut raw, !text);
                primary_tick(&mut raw, &mut m, contact_point(28, 0), true, hz);
                assert!(m.is_dragging());
                let expected = if text { "拖动" } else { "划词" };
                stale += usize::from(m.speech().map(|s| s.0) != Some(expected));
            }
        }
    }
    assert_eq!(stale, 0);
}

fn after_hide(raw: &mut Raw, m: &mut Motion, point: POINT, held: bool, text: bool, hz: u32) {
    let (buttons, repeat, wheel, origin) = raw.sample(u8::from(held), text);
    raw.apply_points(m, buttons, point);
    m.context(origin, false, 0, 0., 0.);
    m.repress(repeat);
    m.advance(1. / hz as f32, 0., 0., buttons, wheel);
}

#[test]
fn hidden_before_first_paint_preserves_a_continuous_selection_or_file_drag() {
    let mut failures = [0; 4];
    let mut cases = 0;
    for hz in [30, 60, 120, 144] {
        for dpi in [96, 120, 144, 192, 240] {
            for text in [false, true] {
                for back in [false, true] {
                    for gaps in [1, 4] {
                        let mut raw = Raw::default();
                        let mut m = Motion::new();
                        m.set_dpi(dpi);
                        m.settings.say_click = "点".into();
                        m.settings.say_drag = "拖".into();
                        m.settings.say_select = "选".into();
                        m.settings.say_hold = "按".into();
                        begin_at_origin(&mut raw, text);
                        let far = contact_point(60, -22);
                        raw.primary_move(far);
                        for _ in 0..gaps {
                            raw.scroll(120);
                            raw.cursor_gap(&mut m, true);
                        }
                        let end = if back { contact_point(0, 0) } else { far };
                        raw.primary_move(end);
                        m.reset_chase();
                        after_hide(&mut raw, &mut m, end, true, !text, hz);
                        failures[0] += i32::from(
                            !m.is_dragging() || m.over_text() != text || !m.needs_clearance(),
                        );
                        failures[1] += i32::from(
                            m.speech().map(|s| s.0) != Some(if text { "选" } else { "拖" }),
                        );
                        let mut hit = false;
                        for _ in 0..hz * 3 / 4 {
                            after_hide(&mut raw, &mut m, end, true, !text, hz);
                            hit |= m.effects.impact > 0.;
                        }
                        failures[2] += i32::from(hit);
                        failures[3] += i32::from(m.speech().map(|s| s.0) == Some("按"));
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!((failures, cases), ([0; 4], 160));
}

#[test]
fn hidden_before_first_paint_never_replays_an_ended_press_or_scroll() {
    for up_packet in [true, false] {
        for text in [true, false] {
            let mut raw = Raw::default();
            let mut m = Motion::new();
            m.settings.say_click = "点".into();
            m.settings.say_select_end = "选完".into();
            m.settings.say_drag_end = "放".into();
            m.settings.say_scroll = "滚".into();
            begin_at_origin(&mut raw, text);
            raw.primary_move(contact_point(42, 16));
            raw.scroll(-120);
            raw.cursor_gap(&mut m, true);
            if up_packet {
                end_at_origin(&mut raw);
            }
            for _ in 0..120 {
                after_hide(&mut raw, &mut m, contact_point(25, 70), false, !text, 120);
                assert_eq!(m.over_text(), !text);
                assert!(!m.is_dragging() && m.effects.impact == 0. && m.speech().is_none());
            }
        }
    }
}

#[test]
fn hidden_before_first_paint_new_press_has_its_own_origin() {
    let mut raw = Raw::default();
    let mut m = Motion::new();
    begin_at_origin(&mut raw, true);
    raw.primary_move(contact_point(57, 0));
    raw.cursor_gap(&mut m, true);
    end_at_origin(&mut raw);
    raw.edge(1, 0);
    let other = contact_point(93, 200);
    raw.primary_point(true, other);
    raw.press_text(false);
    after_hide(&mut raw, &mut m, other, true, false, 120);
    assert!(!m.over_text() && !m.is_dragging());
}

fn at_pointer(
    raw: &mut Raw,
    m: &mut Motion,
    pt: POINT,
    held: u8,
    text: bool,
    hz: u32,
) -> (u8, bool) {
    let (buttons, repeat, wheel, origin) = raw.sample_at(m, pt, held, text);
    m.context(origin, false, 0, 0., 0.);
    m.repress(repeat);
    m.advance(1. / hz as f32, 0., 0., buttons, wheel);
    (buttons, origin)
}

#[test]
fn a_live_drag_takes_precedence_over_queued_taps_on_the_first_frame() {
    let (mut late, mut wrong, mut waiting, mut misses, mut cases) = (0, 0, 0, 0, 0);
    for hz in [30, 60, 120, 144] {
        for dpi in [96, 120, 144, 192, 240] {
            for text in [false, true] {
                for count in [1, 2] {
                    for back in [false, true] {
                        let mut raw = Raw::default();
                        let mut m = Motion::new();
                        m.set_dpi(dpi);
                        m.settings.say_select = "选".into();
                        m.settings.say_drag = "拖".into();
                        m.settings.say_click = "点".into();
                        m.settings.say_hold = "按".into();
                        for _ in 0..count {
                            tap(&mut raw, -960, -959, !text);
                        }
                        begin_at_origin(&mut raw, text);
                        let far = contact_point(54, -16);
                        let pt = if back { contact_point(0, 0) } else { far };
                        if back {
                            raw.primary_move(far);
                            raw.primary_move(pt);
                        }
                        for tick in 0..=2 {
                            // The old click and the current pointer are both
                            // outside the original field of the live press.
                            at_pointer(&mut raw, &mut m, pt, 1, !text, hz);
                            if tick == 0 {
                                late += usize::from(!m.is_dragging());
                                wrong += usize::from(m.over_text() != text);
                                let expected = if text { "选" } else { "拖" };
                                misses += usize::from(m.speech().map(|s| s.0) != Some(expected));
                            }
                            waiting += usize::from(!m.reserve_drag_feedback(true));
                        }
                        assert!(m.is_dragging() && m.over_text() == text);
                        for _ in 0..hz * 3 / 4 {
                            at_pointer(&mut raw, &mut m, pt, 1, !text, hz);
                            assert!(
                                m.effects.impact == 0. && m.speech().is_none_or(|v| v.0 != "按")
                            );
                        }
                        raw.edge(0, 1);
                        raw.primary_point(false, pt);
                        for _ in 0..hz {
                            at_pointer(&mut raw, &mut m, pt, 0, false, hz);
                            assert_eq!(m.effects.impact, 0.);
                        }
                        assert!(!m.needs_clearance());
                        cases += 1;
                    }
                }
            }
        }
    }
    println!(
        "live press: {cases} cases, late {late}, wrong origin {wrong}, wrong first caption {misses}, unprotected frames {waiting}"
    );
    assert_eq!((cases, late, wrong, misses, waiting), (160, 0, 0, 0, 0));
}

#[test]
fn queued_taps_survive_a_short_or_disabled_held_span() {
    for dpi in [96, 120, 144, 192, 240] {
        for text in [false, true] {
            for enabled in [true, false] {
                for beyond in [true, false] {
                    let mut raw = Raw::default();
                    let mut m = Motion::new();
                    m.set_dpi(dpi);
                    m.settings.drag_px = 8.;
                    m.settings.select_px = 4.;
                    m.settings.drag = enabled;
                    m.settings.text = enabled;
                    tap(&mut raw, -960, -959, !text);
                    begin_at_origin(&mut raw, text);
                    let distance = if text { 4 } else { 8 } * dpi as i32 / 96 + i32::from(beyond);
                    let pt = contact_point(distance, 0);
                    let priority = beyond && enabled;
                    let (_, origin) = at_pointer(&mut raw, &mut m, pt, 1, !text, 60);
                    assert_eq!(origin, if priority { text } else { !text });
                    assert_eq!(m.is_dragging(), priority);
                    if !priority {
                        assert_eq!(at_pointer(&mut raw, &mut m, pt, 1, !text, 60).1, text);
                        assert!(!m.is_dragging());
                    }
                }
            }
        }
    }
}

#[test]
fn disabled_wheel_input_cannot_postpone_a_tap_or_a_completed_selection() {
    let mut delayed = 0;
    for hz in [30, 60, 120, 144] {
        for wheel in [-120, 120] {
            for all_off in [false, true] {
                for text in [false, true] {
                    for span in [0, 25] {
                        let mut raw = Raw::default();
                        let mut m = Motion::new();
                        m.settings.scroll = !all_off;
                        if !all_off {
                            m.settings.scroll_up = wheel < 0;
                            m.settings.scroll_down = wheel > 0;
                        }
                        m.settings.say_click = "tap".into();
                        m.settings.say_select = "select".into();
                        m.settings.say_drag = "drag".into();
                        let dt = 1. / hz as f32;
                        raw.scroll(wheel);
                        tap(&mut raw, 100, 100 + span, text);
                        let s = frame(&mut raw, &mut m, 100 + span, dt);
                        assert_eq!(s.2, wheel);
                        let expected = if span == 0 {
                            "tap"
                        } else if text {
                            "select"
                        } else {
                            "drag"
                        };
                        delayed += usize::from(
                            s.0 != 1 || s.3 != text || m.speech().map(|v| v.0) != Some(expected),
                        );
                        if s.0 == 1 {
                            assert_eq!(frame(&mut raw, &mut m, 100 + span, dt).0, 0);
                        }
                    }
                }
            }
        }
    }
    println!("disabled wheel: delayed {delayed}");
    assert_eq!(delayed, 0);
}

#[test]
fn a_real_press_after_the_last_wheel_packet_survives_the_same_paint() {
    let (mut missed, mut unheld, mut early, mut replayed, mut labels) = (0, 0, 0, 0, 0);
    let pt = POINT { x: -170, y: 200 };
    for hz in [30, 60, 120, 144] {
        for delta in [-120, 120] {
            for key in [1, 2, 3, 4] {
                for held in [false, true] {
                    for after in [false, true] {
                        let mut raw = Raw::default();
                        let mut m = Motion::new();
                        m.settings.long_press = 0.12;
                        m.settings.say_hold = "hold".into();
                        if after {
                            raw.scroll(delta);
                        }
                        raw.edge(key, 0);
                        if key & 1 != 0 {
                            raw.primary_point(true, pt);
                        }
                        if !after {
                            raw.scroll(delta);
                        }
                        let mut impacts = 0;
                        for i in 0..2 * hz {
                            if !held && i == 1 {
                                raw.edge(0, key);
                                if key & 1 != 0 {
                                    raw.primary_point(false, pt);
                                }
                            }
                            let down = if held || i == 0 { key } else { 0 };
                            let old = m.effects.impact;
                            let (seen, _) = at_pointer(&mut raw, &mut m, pt, down, false, hz);
                            assert_eq!(seen, down);
                            if m.effects.impact > old {
                                impacts += 1;
                                early += usize::from(i < hz / 3);
                            }
                            if held && i == hz / 4 {
                                labels += usize::from(m.speech().is_some() != after);
                            }
                        }
                        if after {
                            missed += usize::from(impacts != 1);
                            unheld += usize::from(held && m.effects.hold < 0.95);
                        } else {
                            replayed += usize::from(impacts != 0 || m.effects.hold > 0.01);
                        }
                    }
                }
            }
        }
    }
    println!(
        "wheel ordering: missed {missed}, unheld {unheld}, early {early}, replayed {replayed}, wrong hold labels {labels}"
    );
    assert_eq!((missed, unheld, early, replayed, labels), (0, 0, 0, 0, 0));
}

#[test]
fn a_same_paint_post_wheel_press_can_start_a_drag_or_a_new_double_click() {
    let pt = POINT { x: 90, y: -20 };
    let mut wrong = 0;
    for hz in [30, 60, 120, 144] {
        for text in [false, true] {
            for drag in [false, true] {
                let mut raw = Raw::default();
                let mut m = Motion::new();
                m.settings.say_combo = "two".into();
                m.settings.say_click = "one".into();
                tap(&mut raw, 25, 25, false);
                frame(&mut raw, &mut m, 25, 1. / hz as f32);
                frame(&mut raw, &mut m, 25, 1. / hz as f32);
                raw.scroll(120);
                raw.edge(1, 0);
                raw.primary_point(true, pt);
                raw.press_text(text);
                at_pointer(&mut raw, &mut m, pt, 1, !text, hz);
                wrong += usize::from(m.speech().map(|s| s.0) != Some("one"));
                if drag {
                    let end = POINT {
                        x: pt.x + 20,
                        y: pt.y,
                    };
                    raw.primary_move(end);
                    for _ in 0..hz {
                        at_pointer(&mut raw, &mut m, end, 1, !text, hz);
                        assert!(m.is_dragging() && m.over_text() == text);
                        assert_eq!(m.effects.impact, 0.);
                    }
                } else {
                    raw.edge(0, 1);
                    raw.primary_point(false, pt);
                    at_pointer(&mut raw, &mut m, pt, 0, !text, hz);
                    raw.edge(1, 0);
                    raw.primary_point(true, pt);
                    at_pointer(&mut raw, &mut m, pt, 1, !text, hz);
                    wrong += usize::from(m.speech().map(|s| s.0) != Some("two"));
                }
            }
        }
    }
    println!("wrong pre/post-wheel combo edges: {wrong}");
    assert_eq!(wrong, 0);
}

#[test]
fn four_ms_phase_sweep() {
    // Place a wheel tick at 100 evenly spaced phases of the first display
    // interval. A 60 ms physical click begins 4 ms later. Work in millionths
    // of a frame to keep the packet and display boundaries exact.
    for hz in [30u32, 60, 120, 144] {
        let mut missed = 0;
        let mut duplicate = 0;
        let mut count = 0;
        for phase in 0..100u32 {
            let unit = 1_000_000u64;
            let tick = unit * u64::from(phase) / 100;
            let down = tick + 4_000 * u64::from(hz);
            let release = down + 60_000 * u64::from(hz);
            let mut m = Motion::new();
            let mut raw = Raw::default();
            let pt = POINT { x: 120, y: 360 };
            let swapped = phase % 2 != 0;
            let flag = if swapped { 4 } else { 1 };
            let mut hits = 0;
            for i in 0..hz {
                let frame = u64::from(i) * unit;
                if i == 0 {
                    raw.mouse(VERTICAL, 120, swapped);
                }
                if (frame..frame + unit).contains(&down) {
                    raw.mouse(flag, 0, swapped);
                    raw.primary_point(true, pt);
                }
                if (frame..frame + unit).contains(&release) {
                    raw.mouse(flag << 1, 0, swapped);
                    raw.primary_point(false, pt);
                }
                let old = m.effects.impact;
                let held = u8::from(frame + unit > down && frame + unit <= release);
                at_pointer(&mut raw, &mut m, pt, held, false, hz);
                hits += usize::from(m.effects.impact > old);
            }
            missed += usize::from(hits == 0);
            duplicate += usize::from(hits > 1);
            count += 1;
        }
        println!("{hz} Hz {count} phases, missed {missed}, duplicate {duplicate}");
        assert_eq!((missed, duplicate), (0, 0));
    }
}
