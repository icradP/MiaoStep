// SPDX-License-Identifier: AGPL-3.0-only
//! Caption edges during physical interruptions and live profile changes.
use super::*;
use crate::pose::vec2;

const RATES: [usize; 4] = [30, 60, 120, 144];

fn label(m: &Motion) -> &str {
    m.speech().map_or("", |(s, _)| s)
}

fn step(m: &mut Motion, hz: usize, buttons: u8) {
    m.advance(1. / hz as f32, 0., 0., buttons, 0);
}

#[test]
fn busy_pose_hides_idle_cues_without_restarting_the_rest_clock() {
    let mut hidden = 0;
    for hz in RATES {
        for stage in 0..4 {
            let mut m = Motion::new();
            let cfg = &mut m.settings;
            cfg.say_sit = "坐".into();
            cfg.say_stretch = "伸".into();
            cfg.say_lie = "趴".into();
            cfg.say_sleep = "睡".into();
            cfg.say_wait_end = "忙完".into();
            let at = [
                cfg.sit_after,
                cfg.stretch_after,
                cfg.lie_after,
                cfg.sleep_after + 0.6,
            ][stage];
            m.rest = at - 0.6;
            m.context(false, true, 0, 0., 0.);
            for _ in 0..hz {
                step(&mut m, hz, 0);
                hidden += usize::from(m.effects.loading > 0.98 && !label(&m).is_empty());
            }
            assert!((m.rest - at - 0.4).abs() < 0.001);
            m.context(false, false, 0, 0., 0.);
            step(&mut m, hz, 0);
            assert_eq!(label(&m), "忙完");
        }
    }
    assert_eq!(hidden, 0);
}

#[test]
fn cancelling_input_does_not_repeat_a_rest_event_or_forget_a_real_wake() {
    let mut replay = 0;
    for hz in RATES {
        for age in [6.8, 10.4, 16., 52.] {
            let mut m = Motion::new();
            m.settings.say_sit = "坐".into();
            m.settings.say_stretch = "伸".into();
            m.settings.say_lie = "趴".into();
            m.settings.say_sleep = "睡".into();
            m.settings.say_wake = "醒".into();
            m.rest = age;
            step(&mut m, hz, 0);
            m.cancel_input();
            for _ in 0..hz {
                step(&mut m, hz, 0);
                replay += usize::from(!label(&m).is_empty());
            }
            if age > 50. {
                m.advance(1. / hz as f32, 80., 0., 0, 0);
                assert_eq!(label(&m), "醒");
            }
        }
    }
    assert_eq!(replay, 0);
}

#[test]
fn a_hidden_idle_stage_cannot_flash_when_enabled_under_sleep() {
    for hz in RATES {
        let mut m = Motion::new();
        m.settings.sit = false;
        m.settings.lie = false;
        m.settings.say_sit = "坐".into();
        m.settings.say_lie = "趴".into();
        m.rest = 55.;
        step(&mut m, hz, 0);
        let mut cfg = m.settings.clone();
        cfg.sit = true;
        cfg.lie = true;
        m.apply_settings(cfg);
        step(&mut m, hz, 0);
        assert!(m.effects.sleep > 0.99);
        assert_eq!(label(&m), "");
    }
}

#[test]
fn a_release_and_repress_keep_the_old_origin_even_after_crossing_an_edit_box() {
    let mut wrong = 0;
    for hz in RATES {
        for text in [false, true] {
            let mut m = Motion::new();
            m.settings.say_select_end = "选完".into();
            m.settings.say_drag_end = "拖完".into();
            m.settings.say_release = "放开".into();
            m.context(text, false, 0, 0., 0.);
            step(&mut m, hz, 1);
            m.advance(1. / hz as f32, 30., 0., 1, 0);
            assert!(m.is_dragging());
            m.context(!text, false, 0, 0., 0.);
            m.repress(1);
            step(&mut m, hz, 1);
            wrong += usize::from(label(&m) != if text { "选完" } else { "拖完" });
            assert!(!m.is_dragging());
            step(&mut m, hz, 0);
            assert_eq!(label(&m), "放开");
        }
    }
    assert_eq!(wrong, 0);
}

#[test]
fn a_repress_with_another_drag_in_the_same_sample_starts_the_new_caption() {
    for hz in RATES {
        for text in [false, true] {
            let mut m = Motion::new();
            m.settings.say_select = "划词".into();
            m.settings.say_drag = "拖动".into();
            m.context(text, false, 0, 0., 0.);
            step(&mut m, hz, 1);
            m.advance(1. / hz as f32, 30., 0., 1, 0);
            m.context(!text, false, 0, 0., 0.);
            m.repress(1);
            m.primary_offsets(Some(vec2(30., 0.)), None);
            step(&mut m, hz, 1);
            assert!(m.is_dragging());
            assert_eq!(label(&m), if text { "拖动" } else { "划词" });
        }
    }
}

#[test]
fn scrolling_rearms_drag_pause_even_when_the_roll_is_disabled() {
    let mut stale = 0;
    for hz in RATES {
        for text in [false, true] {
            for (enabled, delta) in [(true, 120), (true, -120), (false, 120), (false, -120)] {
                let mut m = Motion::new();
                m.settings.say_select_pause = "停选".into();
                m.settings.say_drag_pause = "停拖".into();
                m.settings.say_scroll = "滚".into();
                m.settings.scroll = enabled;
                m.settings.scroll_up = !enabled || delta < 0;
                m.settings.scroll_down = !enabled || delta > 0;
                m.context(text, false, 0, 0., 0.);
                step(&mut m, hz, 1);
                m.advance(1. / hz as f32, 30., 0., 1, 0);
                for _ in 0..hz / 2 {
                    step(&mut m, hz, 1);
                }
                let name = if text { "停选" } else { "停拖" };
                assert_eq!(label(&m), name);
                m.advance(1. / hz as f32, 0., 0., 1, delta);
                for _ in 0..hz / 2 {
                    stale += usize::from(!label(&m).is_empty());
                    assert!(m.is_dragging() && !m.roll.active);
                    step(&mut m, hz, 1);
                }
                assert_eq!(label(&m), name);
            }
        }
    }
    assert_eq!(stale, 0);
}

#[test]
fn releasing_one_button_of_a_chord_cannot_reach_its_long_press_deadline() {
    let mut late = 0;
    for hz in RATES {
        for remaining in [1, 2] {
            let mut m = Motion::new();
            m.settings.say_hold = "按住".into();
            for _ in 1..hz / 2 {
                step(&mut m, hz, 3);
            }
            assert_eq!(label(&m), "");
            for _ in 0..hz / 2 {
                step(&mut m, hz, remaining);
                late += usize::from(!label(&m).is_empty());
            }
            step(&mut m, hz, 0);
            for _ in 0..hz / 2 {
                step(&mut m, hz, remaining);
            }
            assert_eq!(label(&m), "按住");
        }
    }
    assert_eq!(late, 0);
}

#[test]
fn changing_the_sleep_switch_during_tiny_jitter_is_not_a_wake_gesture() {
    for hz in RATES {
        let mut m = Motion::new();
        m.settings.say_wake = "醒".into();
        m.rest = 52.;
        step(&mut m, hz, 0);
        let mut cfg = m.settings.clone();
        cfg.sleep = false;
        m.apply_settings(cfg);
        m.advance(1. / hz as f32, 1., 0., 0, 0);
        assert_eq!(label(&m), "");
        assert!(m.rest > 52. && m.wake == 0.);
    }
}

#[test]
fn loading_masks_the_previous_caption_but_does_not_reset_the_sleep_clock() {
    for hz in RATES {
        let mut m = Motion::new();
        m.settings.say_sleep = "睡".into();
        m.rest = 52.;
        step(&mut m, hz, 0);
        assert_eq!(label(&m), "睡");
        m.context(false, true, 0, 0., 0.);
        for _ in 0..hz / 4 {
            step(&mut m, hz, 0);
        }
        assert!(m.effects.loading > 0.9 && m.effects.sleep > 0.99);
        assert_eq!(label(&m), "");
        m.context(false, false, 0, 0., 0.);
        for _ in 0..hz {
            step(&mut m, hz, 0);
            assert_eq!(label(&m), "");
        }
        assert!(m.effects.sleep > 0.99 && m.effects.loading < 0.01);
    }
}

#[test]
fn an_old_busy_message_cannot_contradict_the_current_pointer() {
    let mut stale = [0; 2];
    for hz in RATES {
        for ending in [true, false] {
            let mut m = Motion::new();
            m.settings.say_seconds = 1.2;
            if ending {
                m.settings.say_wait = "加载中".into();
            } else {
                m.settings.say_wait_end = "完成".into();
            }
            m.context(false, true, 0, 0., 0.);
            step(&mut m, hz, 0);
            if !ending {
                m.context(false, false, 0, 0., 0.);
                step(&mut m, hz, 0);
            }
            assert_ne!(label(&m), "");
            m.context(false, !ending, 0, 0., 0.);
            for _ in 0..hz {
                step(&mut m, hz, 0);
                stale[usize::from(ending)] += usize::from(!label(&m).is_empty());
            }
        }
    }
    assert_eq!(stale, [0, 0]);
}

#[test]
fn an_unlabelled_wait_end_cannot_block_a_new_movement_prompt() {
    for hz in RATES {
        let mut m = Motion::new();
        m.settings.say_wait = "加载中".into();
        m.settings.say_move = "出发".into();
        m.context(false, true, 0, 0., 0.);
        step(&mut m, hz, 0);
        assert_eq!(label(&m), "加载中");
        m.context(false, false, 0, 0., 0.);
        m.advance(1. / hz as f32, 6., 0., 0, 0);
        assert_eq!(label(&m), "出发");
    }
}

#[test]
fn staying_in_one_edit_box_does_not_reenter_it_when_selection_padding_expires() {
    let mut repeats = 0;
    for hz in RATES {
        for tail in [0., 0.05, 0.21, 0.45] {
            for leave in [false, true] {
                let mut m = Motion::new();
                m.settings.selection_tail = tail;
                m.settings.say_text = "文字区".into();
                m.settings.say_select = "划词".into();
                m.settings.say_select_end = "选完".into();
                m.settings.say_seconds = 1.2;
                m.context(true, false, 0, 0., 0.);
                step(&mut m, hz, 0);
                assert_eq!(label(&m), "文字区");
                step(&mut m, hz, 1);
                m.advance(1. / hz as f32, 35., 0., 1, 0);
                assert_eq!(label(&m), "划词");
                if leave {
                    m.context(false, false, 0, 0., 0.);
                    step(&mut m, hz, 1);
                    m.context(true, false, 0, 0., 0.);
                    step(&mut m, hz, 1);
                }
                step(&mut m, hz, 0);
                assert_eq!(label(&m), "选完");
                for _ in 0..hz / 2 {
                    step(&mut m, hz, 0);
                }
                repeats += usize::from(label(&m) != "选完");
                m.context(false, false, 0, 0., 0.);
                step(&mut m, hz, 0);
                m.context(true, false, 0, 0., 0.);
                step(&mut m, hz, 0);
                assert_eq!(label(&m), "文字区");
            }
        }
    }
    assert_eq!(repeats, 0);
}

#[test]
fn an_unassigned_button_cannot_delay_or_replay_release() {
    let (mut missing, mut late, mut cases) = (0, 0, 0);
    for hz in RATES {
        for key in [1, 2, 4] {
            for extra in [1, 2, 4] {
                if key == extra {
                    continue;
                }
                let mut m = Motion::new();
                m.settings.chord = false;
                m.settings.left_click = key == 1;
                m.settings.right_click = key == 2;
                m.settings.middle_click = key == 4;
                m.settings.say_hold = "按".into();
                m.settings.say_release = "松".into();
                m.settings.say_seconds = 0.4;
                for _ in 0..hz / 2 {
                    step(&mut m, hz, key);
                }
                assert_eq!(label(&m), "按");
                step(&mut m, hz, key | extra);
                step(&mut m, hz, extra);
                missing += usize::from(label(&m) != "松");
                for _ in 0..hz / 2 {
                    step(&mut m, hz, extra);
                }
                step(&mut m, hz, 0);
                late += usize::from(label(&m) == "松");
                cases += 1;
            }
        }
    }
    println!("unassigned overlap: {cases} cases, missed {missing}, delayed {late}");
    assert_eq!((cases, missing, late), (24, 0, 0));
}

#[test]
fn coasting_after_a_wheel_tick_cannot_erase_new_clicks() {
    let mut wrong = 0;
    for hz in RATES {
        for wheel in [-120, 0, 120] {
            for key in [1, 2, 3, 4] {
                for limit in [80., 350.] {
                    let mut m = Motion::new();
                    m.settings.combo_ms = limit;
                    m.settings.say_click = "one".into();
                    m.settings.say_combo = "two".into();
                    m.settings.say_multi = "more".into();
                    // Also test an isolated long jump. The captions belong
                    // to the input edges, even when paws have yet to land.
                    let dx = if wheel == 0 { 640. } else { 0. };
                    m.advance(1. / hz as f32, dx, 0., 0, wheel);
                    for expected in ["one", "two", "more"] {
                        step(&mut m, hz, key);
                        assert_eq!(m.roll.active, wheel != 0);
                        wrong +=
                            usize::from(label(&m) != if limit == 80. { "one" } else { expected });
                        for _ in 1..hz / 10 {
                            step(&mut m, hz, 0);
                        }
                    }
                    // A new detent, unlike inertia, interrupts the sequence.
                    m.advance(
                        1. / hz as f32,
                        0.,
                        0.,
                        0,
                        if wheel > 0 { -120 } else { 120 },
                    );
                    step(&mut m, hz, key);
                    assert_eq!(label(&m), "one");
                }
            }
        }
    }
    println!("coasting: wrong captions {wrong}");
    assert_eq!(wrong, 0);
}

#[test]
fn disabled_hold_cannot_shorten_the_configured_double_click_window() {
    let mut wrong = 0;
    for hz in RATES {
        for key in [1, 2, 3, 4] {
            let mut m = Motion::new();
            m.settings.long_press = 0.12;
            m.settings.hold = false;
            m.settings.say_click = "one".into();
            m.settings.say_combo = "two".into();
            for _ in 0..hz / 5 {
                step(&mut m, hz, key);
            }
            step(&mut m, hz, 0);
            step(&mut m, hz, key);
            wrong += usize::from(label(&m) != "two");
        }
    }
    println!("disabled hold: wrong captions {wrong}");
    assert_eq!(wrong, 0);
}

#[test]
fn unlabelled_scroll_restarts_and_reversals_retire_obsolete_status() {
    let (mut stale, mut reversed) = (0, 0);
    for hz in RATES {
        let dt = 1. / hz as f32;
        for wheel in [-120, 120] {
            for stop in [0., 0.16, 0.71, 1.] {
                for next in [wheel, -wheel] {
                    let mut m = Motion::new();
                    m.settings.scroll_stop_s = stop;
                    m.settings.scroll_tail = 0.23;
                    m.settings.say_scroll_end = "stop".into();
                    m.advance(dt, 0., 0., 0, wheel);
                    for _ in 0..hz {
                        step(&mut m, hz, 0);
                    }
                    assert_eq!(label(&m), "stop");
                    m.advance(dt, 0., 0., 0, next);
                    stale += usize::from(!label(&m).is_empty());
                    for _ in 0..hz {
                        step(&mut m, hz, 0);
                    }
                    assert_eq!(label(&m), "stop");
                }
            }
            let mut m = Motion::new();
            if wheel > 0 {
                m.settings.say_scroll_up = "up".into();
            } else {
                m.settings.say_scroll_down = "down".into();
            }
            m.advance(dt, 0., 0., 0, wheel);
            assert!(!label(&m).is_empty());
            m.advance(dt, 0., 0., 0, -wheel);
            reversed += usize::from(!label(&m).is_empty());
        }
    }
    println!("scroll: stale stops {stale}, wrong directions {reversed}");
    assert_eq!((stale, reversed), (0, 0));
}

#[test]
fn long_press_is_over_on_drag_and_release_is_over_on_a_new_press() {
    let (mut drag, mut press) = (0, 0);
    for hz in RATES {
        for text in [false, true] {
            let mut m = Motion::new();
            m.settings.say_hold = "hold".into();
            m.settings.say_release = "up".into();
            m.context(text, false, 0, 0., 0.);
            step(&mut m, hz, 1);
            step(&mut m, hz, 0);
            assert_eq!(label(&m), "up");
            step(&mut m, hz, 1);
            press += usize::from(!label(&m).is_empty());
            for _ in 1..hz / 2 {
                step(&mut m, hz, 1);
            }
            assert_eq!(label(&m), "hold");
            m.context(!text, false, 0, 0., 0.);
            m.advance(1. / hz as f32, 45., 0., 1, 0);
            assert!(m.is_dragging());
            drag += usize::from(!label(&m).is_empty());
        }
    }
    println!("gesture: stale hold {drag}, stale release {press}");
    assert_eq!((drag, press), (0, 0));
}

#[test]
fn a_silent_cursor_change_cannot_keep_the_previous_pointer_hint() {
    let mut stale = 0;
    for hz in RATES {
        for (text, form, edge) in [
            (true, Form::Plain, 0.),
            (false, Form::Link, 0.),
            (false, Form::Forbidden, 0.),
            (false, Form::Horizontal, 0.),
            (false, Form::Plain, 0.8),
        ] {
            for busy in [false, true] {
                let mut m = Motion::new();
                m.settings.say_text = "text".into();
                m.settings.say_link = "link".into();
                m.settings.say_forbidden = "blocked".into();
                m.settings.say_resize = "resize".into();
                m.settings.say_edge = "edge".into();
                m.settings.say_move = "go".into();
                m.context(text, false, 0, edge, 0.);
                m.pointer_form(form);
                step(&mut m, hz, 0);
                assert!(!label(&m).is_empty());
                m.context(false, busy, 0, 0., 0.);
                m.advance(1. / hz as f32, 6., 0., 0, 0);
                stale += usize::from(label(&m) != if busy { "" } else { "go" });
            }
        }
    }
    println!("stale pointer hints: {stale}");
    assert_eq!(stale, 0);
}

#[test]
fn a_silent_new_drag_retires_the_old_selection_or_drop() {
    let mut stale = 0;
    for hz in RATES {
        for text in [false, true] {
            for ended in [false, true] {
                let mut m = Motion::new();
                let cfg = &mut m.settings;
                let prompt = match (text, ended) {
                    (true, false) => &mut cfg.say_select,
                    (true, true) => &mut cfg.say_select_end,
                    (false, false) => &mut cfg.say_drag,
                    (false, true) => &mut cfg.say_drag_end,
                };
                *prompt = "old".into();
                m.context(text, false, 0, 0., 0.);
                step(&mut m, hz, 1);
                m.advance(1. / hz as f32, 40., 0., 1, 0);
                step(&mut m, hz, 0);
                assert_eq!(label(&m), "old");
                m.context(!text, false, 0, 0., 0.);
                step(&mut m, hz, 1);
                m.advance(1. / hz as f32, 40., 0., 1, 0);
                assert!(m.is_dragging() && m.over_text() != text);
                stale += usize::from(!label(&m).is_empty());
            }
        }
    }
    println!("stale drag hints: {stale}");
    assert_eq!(stale, 0);
}
