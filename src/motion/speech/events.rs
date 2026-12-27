// SPDX-License-Identifier: AGPL-3.0-only
//! Exercise event edges through Motion, including ordered input, fallbacks,
//! interrupted gestures, disabled directions and dense samples across a frame.
use super::*;
use crate::pose::vec2;

const DT: f32 = 1. / 120.;
fn caption(m: &Motion) -> &str {
    m.speech().map_or("", |s| s.0)
}
fn run(m: &mut Motion, steps: usize, dx: f32, buttons: u8, wheel: i32) {
    for _ in 0..steps {
        m.advance(DT, dx, 0., buttons, wheel);
    }
}

#[test]
fn sleep_cadence_is_continuous_when_both_live_periods_change() {
    use std::f32::consts::TAU;
    let mut scene = crate::Scene::new();
    scene.motion.rest = 50.;
    scene.simulate(DT, 0., 0., 0, 0);
    assert!(scene.motion.effects.sleep > 0.99);
    let mut breath = scene.motion.breath;
    let mut z = scene.letter_phase;
    for (period, letters, hz) in [
        (3.48, 3.4, 30),
        (2., 8., 60),
        (8., 1.5, 144),
        (3.48, 3.4, 120),
    ] {
        scene.motion.settings.sleep_breath_s = period;
        scene.motion.settings.sleep_z_s = letters;
        let dt = 1. / hz as f32;
        for _ in 0..(4 * hz) {
            scene.simulate(dt, 0., 0., 0, 0);
            breath = (breath + dt * TAU / period).rem_euclid(TAU);
            z = (z + f64::from(dt) / f64::from(letters)).rem_euclid(1.);
            assert!(super::super::wrap(scene.motion.breath - breath).abs() < 0.0004);
            assert!((scene.letter_phase - z).abs() < 1e-8);
        }
    }
    let old: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!((old.sleep_breath_s, old.sleep_z_s), (3.48, 3.4));
    let extremes: Settings =
        serde_json::from_str(r#"{"sleep_breath_s":0,"sleep_z_s":99}"#).unwrap();
    let checked = extremes.validated();
    assert_eq!((checked.sleep_breath_s, checked.sleep_z_s), (2., 8.));
}

#[test]
fn idle_captions_follow_enabled_washes_and_nods_and_cancel_on_movement() {
    for hz in [30, 60, 120, 144] {
        for (wash, text) in [(true, "洗脸"), (false, "打盹")] {
            let dt = 1. / hz as f32;
            let mut m = Motion::new();
            m.settings.say_groom = "洗脸".into();
            m.settings.say_doze = "打盹".into();
            m.settings.groom_delay = 0.9;
            m.settings.doze_delay = 1.25;
            let event = if wash {
                m.sit_at() + 0.9
            } else {
                m.lie_at() + 1.25
            };
            m.rest = event - 1.5 * dt;
            m.advance(dt, 0., 0., 0, 0);
            assert_eq!(caption(&m), "");
            m.advance(dt, 0., 0., 0, 0);
            assert_eq!(caption(&m), text);
            m.advance(dt, 60., 0., 0, 0);
            assert_eq!(caption(&m), "");
            for disabled in [false, true] {
                m.settings.idle_fx = disabled;
                m.settings.groom = !disabled;
                m.settings.doze = !disabled;
                m.rest = event - 0.5 * dt;
                m.advance(dt, 0., 0., 0, 0);
                assert_eq!(caption(&m), "");
            }
        }
    }
}

#[test]
fn starting_a_chase_from_sleep_can_speak_without_forcing_a_stretch() {
    for (dx, button, wheel, click, expected) in [
        (93., 0, 0, "", "醒"),
        (0., 1, 0, "", "醒"),
        (0., 1, 0, "按", "按"),
        (0., 0, 120, "", "醒"),
        (0., 0, 0, "", ""),
    ] {
        let mut m = Motion::new();
        m.settings.say_wake = "醒".into();
        m.settings.say_left = click.into();
        m.rest = 45.;
        run(&mut m, 2, 0., 0, 0);
        m.advance(DT, dx, 0., button, wheel);
        assert_eq!(caption(&m), expected);
        assert_eq!(m.wake, 0.);
    }
}

#[test]
fn adjustable_motion_boundaries_ignore_jitter_and_observe_dpi() {
    for dpi in [96, 144, 192] {
        for (stage, distance) in [(0., 4.), (7., 9.), (18., 14.)] {
            let mut m = Motion::new();
            m.set_dpi(dpi);
            let k = dpi as f32 / 96.;
            m.settings.move_px = 4.;
            m.settings.sit_move_px = 9.;
            m.settings.wake_px = 14.;
            m.rest = stage;
            for dx in [distance, -distance, distance] {
                run(&mut m, 1, dx * k, 0, 0);
                assert!(!m.travelled);
            }
            run(&mut m, 1, k, 0, 0);
            assert!(m.travelled);
            assert_eq!(m.wake > 0., stage > 13.);
        }
    }
}

#[test]
fn configurable_nap_interruption_and_idle_details_act_independently() {
    for (limit, drowsy) in [(0.25, false), (2., true)] {
        let mut m = Motion::new();
        m.rest = 43.;
        m.settings.nap_cancel = limit;
        run(&mut m, 4, 0., 0, 0);
        run(&mut m, 80, 0., 1, 0);
        assert_eq!(m.returning_to_sleep(), drowsy);
    }
    let mut m = Motion::new();
    let relax = |m: &Motion| {
        let mut pose = crate::pose::stand();
        m.relax(&mut pose);
        pose
    };
    m.rest = 7.;
    m.settings.groom_delay = 0.4;
    assert!(relax(&m).eye_happy > 0.7);
    m.settings.groom = false;
    assert_eq!(relax(&m).eye_happy, 0.);
    m.rest = 21.;
    m.settings.doze_delay = 0.;
    let sleepy = relax(&m).eye_open;
    m.settings.doze = false;
    assert!(relax(&m).eye_open > sleepy + 0.4);
    for (blink, ear) in [(true, false), (false, true)] {
        let mut a = Motion::new();
        let mut b = Motion::new();
        a.settings.blink_fx = blink;
        a.settings.ear_fx = ear;
        for m in [&mut a, &mut b] {
            m.blink.remaining = 0.18;
            m.ear = [0.5; 2];
            run(m, 10, 0., 0, 0);
        }
        let p = a.body.pose;
        let q = b.body.pose;
        assert_eq!(p.eye_open == q.eye_open, blink);
        assert_eq!(p.ear_pitch == q.ear_pitch, ear);
    }
}

#[test]
fn directional_bubbles_start_once_reverse_immediately_and_end_on_the_last_tick() {
    for hz in [30, 60, 120, 144] {
        let mut m = Motion::new();
        let dt = 1. / hz as f32;
        m.settings.say_scroll = "滚".into();
        m.settings.say_scroll_up = "上".into();
        m.settings.say_scroll_down = "下".into();
        m.settings.say_scroll_end = "停".into();
        for (wheel, name) in [(120, "上"), (-15, "下"), (15, "上")] {
            for i in 1..=5 {
                m.advance(dt, 0., 0., 0, wheel);
                assert_eq!(caption(&m), name);
                assert!((m.speech.age - i as f32 * dt).abs() < 1e-5);
            }
        }
        for i in 1..=hz / 4 {
            m.advance(dt, 0., 0., 0, 0);
            assert_eq!(
                caption(&m),
                if (i as f32) * dt >= 0.16 {
                    "停"
                } else {
                    "上"
                }
            );
        }
        m.settings.say_scroll_down.clear();
        m.advance(dt, 0., 0., 0, -120);
        assert_eq!(caption(&m), "滚");
        m.cancel_input();
        m.settings.scroll_up = false;
        m.advance(dt, 0., 0., 0, 120);
        assert_eq!(caption(&m), "");
        assert!(!m.roll.active);
        m.advance(dt, 0., 0., 0, -120);
        assert!(m.roll.active);
        m.cancel_input();
        m.settings.scroll_up = true;
        m.settings.scroll_down = false;
        m.advance(dt, 0., 0., 0, -120);
        assert_eq!(caption(&m), "");
        assert!(!m.roll.active);
    }
}

#[test]
fn presses_have_independent_labels_and_release_does_not_duplicate_a_drop() {
    let mut m = Motion::new();
    m.settings.say_click = "点".into();
    m.settings.say_left = "主".into();
    m.settings.say_right = "副".into();
    m.settings.say_middle = "中".into();
    m.settings.say_chord = "双".into();
    m.settings.say_release = "松".into();
    for (key, name) in [(1, "主"), (2, "副"), (3, "双"), (4, "中")] {
        run(&mut m, 1, 0., key, 0);
        assert_eq!(caption(&m), name);
        run(&mut m, 1, 0., 0, 0);
        assert_eq!(caption(&m), "松");
    }
    m.cancel_input();
    m.settings.say_left.clear();
    run(&mut m, 1, 0., 1, 0);
    assert_eq!(caption(&m), "点");
    run(&mut m, 1, 0., 3, 0);
    assert_eq!(caption(&m), "双");
    for text in [false, true] {
        for same_frame in [false, true] {
            m.cancel_input();
            m.settings.say_select_end = "选完".into();
            m.settings.say_drag_end = "放下".into();
            m.context(text, false, 0, 0., 0.);
            run(&mut m, 1, 0., 1, 0);
            m.context(false, false, 0, 0., 0.);
            if !same_frame {
                run(&mut m, 1, 25., 1, 0);
            }
            m.primary_offsets(Some(vec2(31., 0.)), Some(vec2(0., 0.)));
            run(&mut m, 1, 6., 0, 0);
            assert_eq!(caption(&m), if text { "选完" } else { "放下" });
            assert!(m.needs_clearance());
        }
    }
}

#[test]
fn custom_combo_window_separates_single_double_and_later_clicks() {
    for (limit, names) in [(80., ["点", "点", "点"]), (350., ["点", "双", "连"])] {
        let mut m = Motion::new();
        m.settings.combo_ms = limit;
        m.settings.say_click = "点".into();
        m.settings.say_combo = "双".into();
        m.settings.say_multi = "连".into();
        for name in names {
            run(&mut m, 1, 0., 1, 0);
            assert_eq!(caption(&m), name);
            run(&mut m, 17, 0., 0, 0);
        }
    }
}

#[test]
fn a_new_press_while_coasting_uses_the_physical_long_press_deadline() {
    for hz in [30, 60, 120, 144] {
        let dt = 1. / hz as f32;
        for delay in [0.12, 0.5] {
            for interrupted in [false, true] {
                let mut m = Motion::new();
                m.settings.long_press = delay;
                m.settings.say_hold = "held".into();
                m.advance(dt, 0., 0., 0, 120);
                let mut first = None;
                for frame in 1..=hz {
                    let wheel = if interrupted && frame == 2 { -120 } else { 0 };
                    m.advance(dt, 0., 0., 1, wheel);
                    if caption(&m) == "held" {
                        first.get_or_insert(frame as f32 * dt);
                    }
                }
                if interrupted {
                    assert!(first.is_none());
                } else {
                    assert!((first.unwrap() - delay).abs() < dt + 1e-5);
                }
            }
        }
    }
}

#[test]
fn press_caption_uses_its_own_clock_and_hold_does_not_replay_contact() {
    for hz in [30, 60, 120, 144] {
        let dt = 1. / hz as f32;
        for (delay, micro) in [(0.5, 0.85), (0.85, 0.15)] {
            for key in [1, 2, 3, 4] {
                let mut m = Motion::new();
                m.settings.long_press = delay;
                m.settings.hold_delay = micro;
                m.settings.say_hold = "按".into();
                let mut hits = 0;
                let mut visible = 0;
                let mut found = false;
                let mut prev = 0.;
                for frame in 1..=hz * 2 {
                    m.advance(dt, 0., 0., if frame <= hz { key } else { 0 }, 0);
                    let v = m.contact().map_or(0., |(v, _)| v);
                    hits += i32::from(v > prev);
                    visible += i32::from(v > 0.);
                    prev = v;
                    if !found && caption(&m) == "按" {
                        assert!((frame as f32 * dt - delay).abs() < dt + 1e-5);
                        found = true;
                    }
                }
                assert!(found && hits == 1, "{hz} Hz, key {key}, {hits} hits");
                assert!((visible as f32 * dt - 0.105).abs() <= dt + 0.009);
            }
        }
    }
}

#[test]
fn repeated_multi_clicks_sustain_the_same_caption_without_flashing() {
    let mut m = Motion::new();
    m.settings.say_multi = "拍".into();
    m.settings.say_seconds = 0.4;
    for count in 1..=15 {
        run(&mut m, 1, 0., 1, 0);
        if count >= 4 {
            let (line, opacity) = m.speech().unwrap();
            assert_eq!(line, "拍");
            assert!(opacity > 0.99 && m.speech.age <= 0.21);
        }
        run(&mut m, 21, 0., 0, 0);
    }
    run(&mut m, 48, 0., 0, 0);
    assert_eq!(caption(&m), "");
}

#[test]
fn event_angles_speeds_and_stop_times_are_screen_space_and_configurable() {
    for hz in [30, 60, 120, 144] {
        for dpi in [96, 192] {
            let dt = 1. / hz as f32;
            let distance = dt * 480. * dpi as f32 / 96.;
            for trigger in [true, false] {
                let mut m = Motion::new();
                m.set_dpi(dpi);
                m.settings.say_turn = "转".into();
                m.settings.say_stop = "停".into();
                m.settings.say_brake = "刹".into();
                m.settings.sharp_turn_deg = if trigger { 80. } else { 110. };
                m.settings.stop_delay = 0.25;
                m.settings.brake_speed = if trigger { 450. } else { 500. };
                for _ in 0..hz / 2 {
                    m.advance(dt, distance, 0., 0, 0);
                }
                for _ in 0..hz / 2 {
                    m.advance(dt, 0., distance, 0, 0);
                }
                assert_eq!(caption(&m), if trigger { "转" } else { "" });
                let mut at = 0;
                for i in 1..=hz {
                    m.advance(dt, 0., 0., 0, 0);
                    if matches!(caption(&m), "停" | "刹") {
                        at = i;
                        break;
                    }
                }
                assert!(
                    (at as f32 * dt - 0.25).abs() <= dt + 1e-5,
                    "stop at {at} / {hz}"
                );
                assert_eq!(caption(&m), if trigger { "刹" } else { "停" });
            }
        }
    }
}

#[test]
fn entering_forms_and_exiting_busy_are_distinct_edges() {
    let mut m = Motion::new();
    m.settings.say_text = "字".into();
    m.settings.say_resize = "调".into();
    m.settings.say_forbidden = "禁".into();
    m.settings.say_link = "链".into();
    m.settings.say_edge = "边".into();
    m.settings.say_wait = "等".into();
    m.settings.say_wait_end = "好".into();
    for (text, wait, edge, form, msg) in [
        (true, false, 0., Form::Plain, "字"),
        (false, false, 0., Form::Link, "链"),
        (false, false, 0., Form::Forbidden, "禁"),
        (false, false, 0., Form::Horizontal, "调"),
        (false, false, 0.8, Form::Plain, "边"),
        (false, true, 0., Form::Plain, "等"),
        (false, false, 0., Form::Plain, "好"),
    ] {
        for n in 1..=4 {
            m.context(text, wait, 0, edge, 0.);
            m.pointer_form(form);
            run(&mut m, 1, 0., 0, 0);
            assert_eq!(caption(&m), msg);
            assert!((m.speech.age - DT * n as f32).abs() < 1e-5);
        }
    }
    m.settings.loading = false;
    assert_eq!(caption(&m), "");
}

#[test]
fn reposition_waits_for_the_spring_and_expires_on_unlabelled_travel() {
    for hz in [30, 60, 120, 144] {
        for (speed, delay, stop) in [(3, 0.46, 0.1), (120, 0.05, 0.5), (300, 0.8, 0.1)] {
            let dt = 1. / hz as f32;
            let mut m = Motion::new();
            m.settings.say_reposition = "挪".into();
            m.settings.return_delay = delay;
            m.settings.stop_delay = stop;
            let mut prev = 0.;
            for i in 1..=4 * hz {
                let x = (i as f32 * dt * speed as f32).round();
                m.advance(dt, x - prev, 0., 0, 0);
                prev = x;
            }
            let mut ready = false;
            for _ in 0..hz * 3 {
                m.advance(dt, 0., 0., 0, 0);
                ready = !m.ground.backing
                    && !m.holding_stance()
                    && m.since_travel > delay + m.sparse_extension();
                assert_eq!(caption(&m), if ready { "挪" } else { "" });
                if ready {
                    break;
                }
            }
            assert!(ready);
            m.advance(dt, 12., 0., 0, 0);
            assert_eq!(caption(&m), "");
        }
    }
}

#[test]
fn silent_restarts_clear_stop_brake_and_reverse_captions() {
    for speed in [120., 720.] {
        let mut m = Motion::new();
        m.settings.say_stop = "停".into();
        m.settings.say_brake = "刹".into();
        m.settings.say_back = "退".into();
        run(&mut m, 90, speed * DT, 0, 0);
        run(&mut m, 25, 0., 0, 0);
        assert_eq!(caption(&m), if speed > 400. { "刹" } else { "停" });
        run(&mut m, 6, 2., 0, 0);
        assert_eq!(caption(&m), "");
        run(&mut m, 5, -1., 0, 0);
        assert_eq!(caption(&m), "退");
        run(&mut m, 5, 3., 0, 0);
        assert_eq!(caption(&m), "");
    }
}

#[test]
fn actual_walk_turn_brake_and_settle_emit_their_own_captions() {
    let mut m = Motion::new();
    m.settings.say_move = "起".into();
    m.settings.say_walk = "走".into();
    m.settings.say_turn = "转".into();
    m.settings.say_brake = "刹".into();
    m.settings.say_reposition = "挪".into();
    m.settings.say_stop = "停".into();
    run(&mut m, 1, 3., 0, 0);
    assert_eq!(caption(&m), "起");
    run(&mut m, 60, 0.55, 0, 0);
    assert_eq!(caption(&m), "走");
    run(&mut m, 35, -2., 0, 0);
    assert_eq!(caption(&m), "转");
    run(&mut m, 60, -6., 0, 0);
    run(&mut m, 25, 0., 0, 0);
    assert_eq!(caption(&m), "刹");
    run(&mut m, 35, 0., 0, 0);
    assert_eq!(caption(&m), "挪");
}

#[test]
fn rest_edges_and_volume_variants_follow_settings_without_changing_the_rig() {
    let mut m = Motion::new();
    let mut plain = Motion::new();
    m.settings.say_stretch = "伸".into();
    m.settings.say_lie = "趴".into();
    for (start, msg) in [
        (m.settings.stretch_after, "伸"),
        (m.settings.lie_after, "趴"),
    ] {
        m.rest = start - 0.02;
        plain.rest = m.rest;
        for _ in 0..12 {
            assert_eq!(m.advance(DT, 0., 0., 0, 0), plain.advance(DT, 0., 0., 0, 0));
        }
        assert_eq!(caption(&m), msg);
    }
    m.settings.say_volume_up = "大".into();
    m.settings.say_volume_down = "小".into();
    m.settings.say_mute = "静".into();
    m.settings.say_unmute = "开".into();
    for (signal, msg) in [(1, "大"), (-1, "小"), (2, "静"), (3, "开")] {
        m.context(false, false, signal, 0., 0.);
        plain.context(false, false, signal, 0., 0.);
        assert_eq!(m.volume_caption(), msg);
        assert_eq!(m.advance(DT, 0., 0., 0, 0), plain.advance(DT, 0., 0., 0, 0));
    }
    m.settings.say_unmute.clear();
    m.settings.bubble_text = "喵".into();
    assert_eq!(m.volume_caption(), "喵");
    for (step, expected) in [(8., "轻"), (36., "重")] {
        let mut m = Motion::new();
        m.settings.say_soft_shake = "轻".into();
        m.settings.say_hard_shake = "重".into();
        for i in 0..5 {
            run(&mut m, 5, if i % 2 == 0 { step } else { -step }, 0, 0);
        }
        assert_eq!(caption(&m), expected);
    }
}

#[test]
fn a_pause_is_not_a_drop_a_click_or_a_walking_stop() {
    for hz in [30, 60, 120, 144] {
        for text in [false, true] {
            let mut m = Motion::new();
            let cfg = &mut m.settings;
            cfg.say_drag_pause = "拖动停顿".into();
            cfg.say_select_pause = "划词停顿".into();
            cfg.say_drag_end = "放下".into();
            cfg.say_select_end = "选好了".into();
            cfg.say_stop = "停步".into();
            cfg.drag_pause_s = 0.23;
            let dt = 1. / hz as f32;
            let delay = (cfg.drag_pause_s / dt).ceil() as usize;
            let name = if text { "划词停顿" } else { "拖动停顿" };
            m.context(text, false, 0, 0., 0.);
            for _ in 0..hz {
                m.advance(dt, 0., 0., 1, 0);
                assert_eq!(caption(&m), "");
            }
            // Cross the I-beam boundary while staying in the original gesture.
            m.context(!text, false, 0, 0., 0.);
            m.advance(dt, 30., 0., 1, 0);
            assert!(m.is_dragging() && m.needs_clearance());
            for _ in 0..2 {
                for _ in 1..delay {
                    m.advance(dt, 0., 0., 1, 0);
                    assert_eq!(caption(&m), "");
                }
                m.advance(dt, 0., 0., 1, 0);
                assert_eq!(caption(&m), name);
                for _ in 0..2 * hz {
                    m.advance(dt, 0., 0., 1, 0);
                }
                assert_eq!(caption(&m), "");
                assert!(m.is_dragging() && m.needs_clearance());
                m.advance(dt, 0., 1., 1, 0);
            }
            for exit in [0, 1, 2] {
                for _ in 0..delay {
                    m.advance(dt, 0., 0., 1, 0);
                }
                assert_eq!(caption(&m), name);
                match exit {
                    0 => {
                        m.advance(dt, -1., 0., 1, 0);
                        assert_eq!(caption(&m), "");
                    }
                    1 => {
                        m.advance(dt, 0., 0., 1, 120);
                        assert_eq!(caption(&m), "");
                        for _ in 0..hz {
                            m.advance(dt, 1., 0., 1, 0);
                        }
                    }
                    _ => {
                        m.advance(dt, 0., 0., 0, 0);
                        assert_eq!(caption(&m), if text { "选好了" } else { "放下" });
                    }
                }
            }
        }
    }
}

#[test]
fn scroll_end_times_the_last_tick_without_changing_the_roll() {
    for hz in [30, 60, 120, 144] {
        for (tail, stop) in [(0.5, 0.16), (0.05, 0.71), (0.43, 0.), (0.05, 1.)] {
            let mut m = Motion::new();
            m.settings.scroll_tail = tail;
            m.settings.scroll_stop_s = stop;
            m.settings.say_scroll_down = "下".into();
            m.settings.say_scroll_up = "上".into();
            m.settings.say_scroll_end = "停".into();
            m.settings.say_scroll = "滚".into();
            let mut plain = Motion::new();
            plain.settings.scroll_tail = tail;
            let dt = 1. / hz as f32;
            let limit = if stop == 0. { tail } else { stop };
            let last = hz / 5;
            for frame in 0..=last + hz {
                let wheel = if frame == 0 {
                    -120
                } else if frame == last {
                    120
                } else {
                    0
                };
                let (_, _, a) = m.advance(dt, 0., 0., 0, wheel);
                let (_, _, b) = plain.advance(dt, 0., 0., 0, wheel);
                assert_eq!((a, m.roll.active), (b, plain.roll.active));
                let elapsed = (frame - last) as f32 * dt;
                if frame == 0 {
                    assert_eq!(caption(&m), "下");
                } else if frame >= last {
                    assert_eq!(
                        caption(&m),
                        if elapsed + 1e-6 >= limit {
                            "停"
                        } else {
                            "上"
                        }
                    );
                }
            }
        }
    }
}

#[test]
fn older_profiles_keep_quiet_drag_pauses_and_the_reference_stop_time() {
    let mut m = Motion::new();
    m.settings = serde_json::from_str(r#"{"scroll_tail":0.45}"#).unwrap();
    assert_eq!(m.settings.scroll_stop_s, 0.16);
    assert_eq!(m.settings.drag_pause_s, 0.5);
    run(&mut m, 1, 0., 1, 0);
    run(&mut m, 1, 20., 1, 0);
    run(&mut m, 64, 0., 1, 0);
    assert!(m.is_dragging() && m.speech().is_none());
    m.settings.drag_pause_s = 0.;
    m.settings.scroll_stop_s = 9.;
    let s = m.settings.validated();
    assert_eq!((s.drag_pause_s, s.scroll_stop_s), (0.1, 1.));
}

#[test]
fn a_rounded_diagonal_only_signals_a_turn_at_the_corner() {
    for hz in [30, 60, 120, 144] {
        for dpi in [96, 144, 192] {
            let dt = 1. / hz as f32;
            let scale = dpi as f32 / 96.;
            for speed in [12., 24., 60., 240., 480.] {
                let mut m = Motion::new();
                m.set_dpi(dpi);
                m.set_scale(0.8 * scale);
                m.settings.say_turn = "转".into();
                m.settings.sharp_turn_deg = 80.;
                let mut last = vec2(0., 0.);
                let mut turns = 0;
                for n in 1..=hz * 3 {
                    let step = scale * dt * speed * std::f32::consts::FRAC_1_SQRT_2;
                    let x = (n.min(hz * 2) - (n - hz * 2).max(0)) as f32 * step;
                    let point = vec2(x.round(), (n as f32 * step).round());
                    let d = point - last;
                    last = point;
                    m.advance(dt, d.x, d.y, 0, 0);
                    if caption(&m) == "转" && m.speech.age <= dt + 1e-6 {
                        assert!(n > hz * 2);
                        turns += 1;
                    }
                }
                assert_eq!(turns, 1, "{speed} {hz} {dpi}");
            }
        }
    }
}

#[test]
fn high_refresh_pixel_rounding_cannot_turn_an_ordinary_stop_into_a_brake() {
    for hz in [30, 60, 120, 144] {
        for dpi in [96, 120, 192] {
            let dt = 1. / hz as f32;
            let scale = dpi as f32 / 96.;
            for speed in [330., 390., 400., 410., 480.] {
                let mut m = Motion::new();
                m.set_dpi(dpi);
                m.set_scale(0.8 * scale);
                m.settings.say_brake = "刹".into();
                m.settings.say_stop = "停".into();
                let mut last = vec2(0., 0.);
                for n in 1..=hz * 2 {
                    let d = n as f32 * dt * scale * speed;
                    let point = vec2((0.8 * d).round(), (0.6 * d).round());
                    let delta = point - last;
                    last = point;
                    m.advance(dt, delta.x, delta.y, 0, 0);
                }
                for _ in 0..hz / 3 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                assert_eq!(
                    caption(&m),
                    if speed > 400. { "刹" } else { "停" },
                    "{speed} {hz} {dpi}"
                );
            }
        }
    }
}

#[test]
fn a_pixel_of_tremor_never_announces_a_retreat() {
    for hz in [30, 60, 120, 144] {
        let mut m = Motion::new();
        m.settings.say_back = "退".into();
        let dt = 1. / hz as f32;
        for _ in 0..hz {
            m.advance(dt, 180. * dt, 0., 0, 0);
        }
        for _ in 0..hz / 10 {
            for dx in [-1., 0., 1., 0.] {
                m.advance(dt, dx, 0., 0, 0);
                assert_eq!(caption(&m), "");
            }
        }
        for _ in 0..5 {
            m.advance(dt, -1., 0., 0, 0);
        }
        assert_eq!(caption(&m), "退");
    }
}

#[test]
fn small_adjustments_after_a_sidestep_continue_from_the_visible_stance() {
    for hz in [30, 60, 120, 144] {
        let dt = 1. / hz as f32;
        for pause in [0.50, 0.75, 1.5] {
            for samples in [1, 3] {
                for side in [-1., 1.] {
                    let mut m = Motion::new();
                    for _ in 0..hz * 2 {
                        m.advance(dt, 120. * dt, 0., 0, 0);
                    }
                    for _ in 0..(pause * hz as f32).round() as usize {
                        m.advance(dt, 0., 0., 0, 0);
                    }
                    let settled = m.yaw;
                    for _ in 0..samples {
                        m.advance(dt, 0., 3. * side / samples as f32, 0, 0);
                    }
                    for _ in 0..hz / 3 {
                        m.advance(dt, 0., 0., 0, 0);
                    }
                    assert!(
                        (settled - m.yaw).abs() < 0.22,
                        "{pause} {samples} {side} {hz}: {settled} vs {}",
                        m.yaw
                    );
                    for _ in 0..hz {
                        m.advance(dt, 0., side * 60. * dt, 0, 0);
                    }
                    // An upward restart against the settled flank can
                    // still be completing the backward step at one second.
                    assert!(m.yaw.cos() * side > 0.8);
                    for _ in 0..hz {
                        m.advance(dt, 0., side * 60. * dt, 0, 0);
                    }
                    assert!(m.yaw.cos() * side > 0.99);
                }
            }
        }
    }
}

#[test]
fn the_volume_bubble_has_its_own_envelope_and_releases_the_wait_label() {
    let mut late = 0;
    for hz in [30, 60, 120, 144] {
        let dt = 1. / hz as f32;
        for repeat in [false, true] {
            let mut scene = crate::Scene::new();
            scene.motion.settings.say_wait = "wait".into();
            scene.motion.settings.say_seconds = 2.;
            let again = hz * 3 / 4;
            let remaining = if repeat { 0.6 } else { 1.1 - again as f32 * dt };
            let mut unlocked = None;
            for i in 0..2 * hz {
                let signal = if i == 0 {
                    1
                } else if repeat && i == again {
                    -1
                } else {
                    0
                };
                scene.context(false, i >= again, signal, 0., 0.);
                scene.motion.advance(dt, 0., 0., 0, 0);
                if i + 1 == hz / 10 {
                    let amount = scene.message().unwrap().amount;
                    late += usize::from(amount < 0.99);
                }
                if scene.message().is_some_and(|v| v.text == "wait") {
                    unlocked.get_or_insert((i + 1) as f32 * dt);
                }
            }
            let deadline = again as f32 * dt + remaining;
            let at = unlocked.unwrap();
            println!(
                "volume {hz} Hz repeat={repeat} wait visible at {at:.3}, target {deadline:.3}"
            );
            late += usize::from((at - deadline).abs() > dt + 0.016);
        }
    }
    assert_eq!(late, 0);
}
