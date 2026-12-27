// SPDX-License-Identifier: AGPL-3.0-only
//! The same local button and feedback packets as the window pump. No HWND,
//! OLE registration, IME manipulation or external mouse events.
use super::*;
const RATES: [usize; 4] = [30, 60, 120, 144];

fn file(notice: Notice) -> Transfer {
    let mut t = Transfer {
        last: Notice::Hover,
        ..Default::default()
    };
    t.feedback.notice = notice;
    if notice != Notice::Cancelled {
        t.feedback.point = Some(POINT { x: 200, y: 100 });
    }
    t
}

fn hover(hz: usize) -> Motion {
    let mut m = Motion::new();
    m.settings.say_drag_end = "放下".into();
    m.settings.say_select = "选字".into();
    m.settings.say_select_end = "选完".into();
    m.settings.drag_tail = 0.5;
    for _ in 0..hz / 4 {
        let b = filedrop::drag_buttons(&mut m, 96);
        m.context(false, false, 0, 0., 0.);
        m.advance(1. / hz as f32, 0., 0., b, 0);
    }
    assert!(m.is_dragging());
    m
}
fn paint(m: &mut Motion, hz: usize, s: (u8, u8, i32, bool)) {
    m.context(s.3, false, 0, 0., 0.);
    m.repress(s.1);
    m.advance(1. / hz as f32, 0., 0., s.0, s.2);
}
#[test]
fn cancelling_or_rejecting_an_external_drag_is_not_a_drop() {
    let mut ghost = 0;
    let mut tail = 0;
    for hz in RATES {
        for notice in [Notice::Cancelled, Notice::Failed] {
            let mut m = hover(hz);
            let mut pending = Raw::default();
            let packet = file(notice).sample(&mut m, &mut pending, 0, false, POINT::default(), 96);
            paint(&mut m, hz, packet);
            for _ in 0..hz {
                ghost += usize::from(m.speech().is_some_and(|(s, _)| s == "放下"));
                tail += usize::from(m.needs_clearance());
                paint(&mut m, hz, (0, 0, 0, false));
            }
        }
    }
    assert_eq!((ghost, tail), (0, 0));
}

#[test]
fn a_count_keeps_the_drop_event_and_tail_at_the_last_drop_point() {
    for hz in RATES {
        let mut m = hover(hz);
        let t = file(Notice::Count(3));
        let p = t.point(false).unwrap();
        assert_eq!((p.x, p.y), (200, 100));
        let s = t.sample(&mut m, &mut Raw::default(), 0, false, p, 96);
        paint(&mut m, hz, s);
        assert!(!m.is_dragging() && m.needs_clearance());
        assert_eq!(m.speech().unwrap().0, "放下");
        for _ in 0..hz {
            paint(&mut m, hz, (0, 0, 0, false));
        }
        assert!(!m.needs_clearance());
    }
}

#[test]
fn a_new_chinese_selection_after_drop_starts_a_fresh_press() {
    let mut stuck = 0;
    for hz in RATES {
        for outcome in [Notice::Count(1), Notice::Cancelled, Notice::Failed] {
            let mut m = hover(hz);
            let mut raw = Raw::default();
            let a = POINT { x: 480, y: 390 };
            let b = POINT { x: 503, y: 390 };
            raw.edge(1, 0);
            raw.primary_point(true, a);
            raw.press_text(true);
            let t = file(outcome);
            let p = t.point(true).unwrap_or(a);
            let s = t.sample(&mut m, &mut raw, 1, true, p, 96);
            paint(&mut m, hz, s);
            stuck += usize::from(!m.over_text() || m.is_dragging());
            let local = Transfer::default();
            let s = local.sample(&mut m, &mut raw, 1, true, b, 96);
            paint(&mut m, hz, s);
            stuck += usize::from(!m.is_dragging() || m.speech().map(|x| x.0) != Some("选字"));
            raw.primary_point(false, b);
            raw.edge(0, 1);
            let s = local.sample(&mut m, &mut raw, 0, false, b, 96);
            paint(&mut m, hz, s);
            stuck += usize::from(m.speech().map(|x| x.0) != Some("选完"));
        }
    }
    assert_eq!(stuck, 0);
}

#[test]
fn a_later_local_position_wins_over_the_ole_receipt() {
    assert!(file(Notice::Count(2)).point(true).is_none());
    assert!(file(Notice::Failed).point(true).is_none());
    assert_eq!(file(Notice::Hover).point(true).unwrap().x, 200);
}

#[test]
fn modifiers_or_an_ime_session_do_not_trigger_preview_commands() {
    let canvas = Keys {
        focus: true,
        ..Default::default()
    };
    let edit = Keys {
        edit: true,
        ..canvas
    };
    for k in [0x31, 0x4c, 0x56, 0x52, 0x25, 0x27] {
        assert_eq!(canvas.route(k, true), Route::Canvas);
        assert_eq!(
            Keys {
                ctrl: true,
                ..canvas
            }
            .route(k, true),
            Route::Native
        );
        assert_eq!(
            Keys {
                alt: true,
                ..canvas
            }
            .route(k, true),
            Route::Native
        );
        assert_eq!(edit.route(k, true), Route::Native);
    }
    assert_eq!(edit.route(VK_TAB, true), Route::Tab);
    assert_eq!(Keys { ctrl: true, ..edit }.route(0x41, true), Route::All);
    assert_eq!(
        Keys {
            ctrl: true,
            composing: true,
            ..edit
        }
        .route(0x41, true),
        Route::Native
    );
    assert_eq!(
        Keys {
            composing: true,
            ..edit
        }
        .route(VK_TAB, true),
        Route::Native
    );
    assert_eq!(
        Keys {
            dragging: true,
            ..canvas
        }
        .route(0x1b, true),
        Route::Native
    );
    assert_eq!(
        Keys {
            focus: false,
            ..edit
        }
        .route(VK_TAB, true),
        Route::Native
    );
    assert_eq!(
        Keys {
            focus: false,
            ctrl: true,
            ..edit
        }
        .route(0x41, true),
        Route::Native
    );
    assert_eq!(canvas.route(0x1b, true), Route::Canvas);
}

#[test]
fn capture_loss_only_interrupts_a_still_held_captured_selection() {
    assert!(lost_capture(1, 1, false));
    assert!(lost_capture(1, 3, false));
    assert!(lost_capture(2, 2, false));
    assert!(lost_capture(4, 4, false));
    assert!(!lost_capture(1, 2, false));
    assert!(!lost_capture(1, 0, false));
    assert!(!lost_capture(0, 2, false));
    assert!(!lost_capture(1, 1, true));
}

#[test]
fn wheel_packets_owned_by_ole_do_not_replay_after_return_to_edit() {
    for hz in RATES {
        let mut motion = hover(hz);
        let mut raw = Raw::default();
        raw.scroll(-120);
        let at = POINT { x: 201, y: 144 };
        let s = file(Notice::Hover).sample(&mut motion, &mut raw, 0, false, at, 96);
        paint(&mut motion, hz, s);
        let s = file(Notice::Cancelled).sample(&mut motion, &mut raw, 0, false, at, 96);
        assert_eq!(s.2, 0);
        raw.scroll(40);
        let s = Transfer::default().sample(&mut motion, &mut raw, 0, false, at, 96);
        assert_eq!(s.2, 40);
    }
}

#[test]
fn a_single_frame_selection_and_return_keep_the_edit_origin_after_a_drop() {
    for hz in RATES {
        for scale in [96, 144, 192] {
            for text in [false, true] {
                let mut motion = hover(hz);
                motion.set_dpi(scale);
                motion.settings.say_drag = "拖卡片".into();
                let mut raw = Raw::default();
                let at = POINT { x: 320, y: 290 };
                raw.edge(1, 0);
                raw.primary_point(true, at);
                raw.press_text(text);
                raw.primary_move(POINT { x: 270, y: 183 });
                raw.primary_move(at);
                raw.primary_point(false, at);
                raw.edge(0, 1);
                let s =
                    file(Notice::Count(4)).sample(&mut motion, &mut raw, 0, text, at, scale as i32);
                paint(&mut motion, hz, s);
                assert!(motion.is_dragging());
                assert_eq!(motion.over_text(), text);
                let name = if text { "选字" } else { "拖卡片" };
                assert_eq!(motion.speech().unwrap().0, name);
                let s =
                    Transfer::default().sample(&mut motion, &mut raw, 0, false, at, scale as i32);
                paint(&mut motion, hz, s);
                assert!(!motion.is_dragging());
                assert_eq!(
                    motion.speech().unwrap().0,
                    if text { "选完" } else { "放下" }
                );
            }
        }
    }
}

#[test]
fn keyboard_input_does_not_wait_out_the_full_idle_period() {
    let last = Instant::now();
    let idle = last + Duration::from_secs_f64(1. / 30.);
    for hz in RATES {
        let period = Duration::from_secs_f64(1. / hz as f64);
        let early = last + Duration::from_millis(1);
        let late = last + Duration::from_millis(23);
        assert_eq!(active_due(last, idle, period, early), last + period);
        assert_eq!(
            active_due(last, idle, period, late),
            (last + period).max(late)
        );
        assert_eq!(active_due(last, last + period, period, late), last + period);
    }
}
