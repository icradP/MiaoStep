// SPDX-License-Identifier: AGPL-3.0-only
//! Integer mouse positions matter here: a 3 px/s diagonal advances both
//! coordinates once every 471 ms, whereas floating deltas arrive every frame.
use super::*;

#[test]
fn slow_corners_survive_physical_pixels_split_across_frames() {
    for (hz, dpi, rate, initial, bend, wait) in [
        (75, 168, 5, 273_f32, 86_f32, 830),
        (120, 96, 4, 190., -90., 0),
        (165, 120, 3, 136., 103., 830),
        (50, 120, 5, 176., 103., 830),
        (36, 120, 3, 136., 103., 830),
        (50, 120, 3, 176., 103., 830),
        (75, 120, 3, 325., 86., 0),
        (36, 120, 3, 225., 103., 0),
        (50, 120, 3, 2., 103., 0),
    ] {
        let mut m = Motion::new();
        let k = dpi as f32 / 96.;
        m.set_dpi(dpi);
        m.set_scale(0.8 * k);
        let dt = 1. / hz as f32;
        let incoming = forward(initial.to_radians());
        let mut outgoing = Vec2::ZERO;
        let mut point = Vec2::ZERO;
        let pause = hz * wait / 1000;
        let mut held = 0;
        for i in 1 - hz - pause..=hz * 22 / rate {
            if i == 1 {
                let bearing = m.yaw.sin().atan2(m.yaw.cos() * GROUND_Y);
                outgoing = forward(bearing + bend.to_radians());
            }
            let raw = (incoming * ((hz + (i + pause).min(0)) as f32 * dt * 93.)
                + outgoing * ((i.max(0) * rate) as f32 * dt))
                * k;
            let next = vec2(raw.x.round(), raw.y.round());
            let d = next - point;
            let prior = m.yaw;
            m.advance(dt, d.x, d.y, 0, 0);
            point = next;
            // A continuous right angle must not hold the old heading
            // through more than a second of slow, one-pixel packets.
            if wait == 0 && i > 0 {
                let goal = outgoing.x.atan2(outgoing.y / GROUND_Y);
                held = if wrap(m.yaw - goal).abs() > 0.4 && wrap(m.yaw - prior).abs() < 0.02 * dt {
                    held + 1
                } else {
                    0
                };
                assert!(held <= hz, "{hz} Hz at frame {i}");
            }
            if i == hz * 16 / rate {
                let goal = outgoing.x.atan2(outgoing.y / GROUND_Y);
                assert!(wrap(m.yaw - goal).abs() < 0.4, "{hz} Hz at 16 px");
            }
        }
        let goal = outgoing.x.atan2(outgoing.y / GROUND_Y);
        assert!(
            wrap(m.yaw - goal).abs() < 0.35,
            "{hz} Hz {dpi} DPI yaw {}, goal {goal}",
            m.yaw
        );
    }
}

#[test]
fn sparse_right_angles_keep_the_new_bearing() {
    for hz in [30, 60, 120, 144] {
        let mut m = Motion::new();
        m.set_scale(0.8);
        let dt = 1. / hz as f32;
        let mut point = Vec2::ZERO;
        for i in 1..=hz * 13 / 2 {
            let at = vec2(
                (i - hz).max(0) as f32 * dt * 4.,
                i.min(hz) as f32 * dt * 93.,
            );
            let next = vec2(at.x.round(), at.y.round());
            let delta = next - point;
            point = next;
            m.advance(dt, delta.x, delta.y, 0, 0);
        }
        assert!((m.yaw - FRAC_PI_2).abs() < 0.35, "{hz} Hz, yaw {}", m.yaw);
    }
}

#[test]
fn a_slow_restart_turns_when_the_stance_hold_ends() {
    let mut m = Motion::new();
    m.set_scale(0.8);
    let dt = 1. / 30.;
    for _ in 0..30 {
        m.advance(dt, 120. * dt, 0., 0, 0);
    }
    for _ in 0..38 {
        m.advance(dt, 0., 0., 0, 0);
    }
    let start = m.yaw;
    let dir = forward(start.sin().atan2(start.cos() * GROUND_Y) + FRAC_PI_2);
    let mut point = Vec2::ZERO;
    for i in 1..=120 {
        let at = dir * (i as f32 * dt * 6.);
        let next = vec2(at.x.round(), at.y.round());
        let d = next - point;
        point = next;
        m.advance(dt, d.x, d.y, 0, 0);
    }
    assert!(wrap(m.yaw - dir.x.atan2(dir.y / GROUND_Y)).abs() < 0.35);
}

#[test]
fn the_first_running_stride_and_cruise_keep_loaded_pads_in_place() {
    for (hz, angle, delay, slow, speed) in [
        (144, 180_f32, 0, 60, 1500),
        (144, 90., 64, 6, 900),
        (120, 90., 64, 6, 900),
        (120, 90., 0, 60, 900),
        (30, 30., 0, 60, 900),
    ] {
        let dt = 1. / hz as f32;
        let mut m = Motion::new();
        m.set_scale(0.8);
        m.settings.follow_ms = delay;
        let dir = forward(angle.to_radians());
        let mut point = Vec2::ZERO;
        let mut anchors = [None; 4];
        let mut peak = 0_f32;
        let mut touches = false;
        let mut flight = 0;
        for tick in 1..=2 * hz + 3 * hz / 5 {
            let t = tick - 2 * hz;
            let at = if t <= 0 {
                (tick * slow) as f32 * dt
            } else {
                (2 * slow) as f32 + (t * speed) as f32 * dt
            };
            let raw = dir * at;
            let next = vec2(raw.x.round(), raw.y.round());
            let d = next - point;
            point = next;
            let (p, _, _) = m.advance(dt, d.x, d.y, 0, 0);
            let slip = support_drift(&m, &p, point, &mut anchors);
            if t > 0 {
                if p.paws.iter().all(|paw| paw.y > 0.65) {
                    flight += 1;
                    assert!(
                        flight as f32 * dt <= 0.25,
                        "{hz} Hz {angle}° {flight} frames airborne"
                    );
                } else {
                    flight = 0;
                }
                peak = peak.max(slip);
                touches |= anchors.iter().any(Option::is_some);
            }
        }
        assert!(
            touches && peak < 4.,
            "{hz} Hz {angle}° peak {peak}, touched {touches}"
        );
    }
}

#[test]
fn a_loaded_walking_paw_pushes_off_before_the_fast_stride() {
    let hz = 30;
    let dt = 1. / hz as f32;
    let mut m = Motion::new();
    m.set_scale(0.8);
    m.settings.follow_ms = 0;
    let dir = forward(100_f32.to_radians());
    let mut point = Vec2::ZERO;
    let mut previous = Vec2::ZERO;
    let mut anchors = [None; 4];
    let lead = 2 * hz + hz / 7;
    for tick in 1..=lead + 1 {
        let distance = (tick.min(lead) * 9) as f32 * dt + (tick - lead).max(0) as f32 * 960. * dt;
        let raw = dir * distance;
        let next = vec2(raw.x.round(), raw.y.round());
        let d = next - point;
        point = next;
        let (p, yaw, _) = m.advance(dt, d.x, d.y, 0, 0);
        let slip = support_drift(&m, &p, point, &mut anchors);
        let paw = p.paws[0];
        let q = left(yaw) * paw.x + forward(yaw) * paw.z - m.ground.gap;
        let tip = point + 0.8 * vec2(q.x, q.y * GROUND_Y - paw.y * 0.92718387);
        if tick == lead {
            assert!(paw.y.abs() < 0.35);
            previous = tip;
        } else if tick > lead {
            // Check the projected tip even after it leaves the support set.
            let travel = (tip - previous).length();
            assert!(
                slip < 4. && paw.y > 2. && travel < 20.,
                "slip {slip}, y {}, travel {travel}",
                paw.y
            );
        }
    }
}

#[test]
fn a_sprint_releases_an_unreachable_support_across_substeps() {
    for (hz, angle, slow, sprint) in [(72, 179_f32, 92, 1700), (165, 86., 44, 1390)] {
        let dt = 1. / hz as f32;
        let mut m = Motion::new();
        m.set_scale(0.8);
        m.settings.follow_ms = 0;
        let dir = forward(angle.to_radians());
        let mut anchors = [None; 4];
        let mut point = Vec2::ZERO;
        let mut travel = 0.;
        let mut peak = 0_f32;
        let mut touches = false;
        for tick in 1..=2 * hz + 3 * hz / 5 {
            let time = (tick - 2 * hz) as f32 * dt;
            let distance = if time <= 0. {
                (slow * tick) as f32 * dt
            } else {
                let ramp = (time / 0.025).min(1.) * (0.94 + 0.17 * (33. * time).sin());
                travel += dt * (slow as f32 + (sprint - slow) as f32 * ramp);
                (2 * slow) as f32 + travel
            };
            let raw = dir * distance;
            let next = vec2(raw.x.round(), raw.y.round());
            let delta = next - point;
            point = next;
            let (p, _, _) = m.advance(dt, delta.x, delta.y, 0, 0);
            let slip = support_drift(&m, &p, point, &mut anchors);
            if time > 0. {
                peak = peak.max(slip);
                touches |= anchors.iter().any(Option::is_some);
            }
        }
        assert!(
            touches && peak < 4.,
            "{hz} Hz peak {peak}, touched {touches}"
        );
    }
}

#[test]
fn an_oblique_step_back_after_a_short_stop_is_not_a_right_angle() {
    let dt = 1. / 30.;
    let mut m = Motion::new();
    m.set_scale(0.8);
    m.set_dpi(96);
    let incoming = forward(35_f32.to_radians());
    let mut point = Vec2::ZERO;
    for i in 1..=42 {
        let pt = incoming * (120. * dt * i.min(30) as f32);
        let next = vec2(pt.x.round(), pt.y.round());
        let delta = next - point;
        point = next;
        m.advance(dt, delta.x, delta.y, 0, 0);
    }
    let start = m.yaw;
    let screen_angle = start.sin().atan2(start.cos() * GROUND_Y);
    let outgoing = forward(screen_angle + 120_f32.to_radians());
    for i in 1..=30 {
        let pt = incoming * 120. + outgoing * (12 * i) as f32 * dt;
        let next = vec2(pt.x.round(), pt.y.round());
        let delta = next - point;
        point = next;
        m.advance(dt, delta.x, delta.y, 0, 0);
        assert!(!m.ground.committed);
        assert!(wrap(m.yaw - start).abs() < 0.35);
    }
}

#[test]
fn right_angles_on_a_pixel_grid_do_not_get_stuck_backing_up() {
    for hz in [30, 60, 120, 144] {
        for dpi in [96, 192] {
            for speed in [12, 30, 60] {
                for (x, y) in [
                    (0.8, -0.6),
                    (0.6, -0.8),
                    (0.8, 0.6),
                    (-0.8, 0.6),
                    (-0.8, -0.6),
                ] {
                    for turn in [-1., 1.] {
                        let mut m = Motion::new();
                        let dt = 1. / hz as f32;
                        let k = dpi as f32 / 96.;
                        m.set_scale(0.8 * k);
                        m.set_dpi(dpi);
                        let incoming = vec2(x, y);
                        let outgoing = vec2(-y * turn, x * turn);
                        let mut last = Vec2::ZERO;
                        for i in 1..=4 * hz {
                            let pt = (incoming * i.min(hz * 2) as f32
                                + outgoing * (i - hz * 2).max(0) as f32)
                                * (speed as f32 * dt * k);
                            let p = vec2(pt.x.round(), pt.y.round());
                            let d = p - last;
                            m.advance(dt, d.x, d.y, 0, 0);
                            last = p;
                        }
                        let goal = outgoing.x.atan2(outgoing.y / GROUND_Y);
                        assert!(
                            wrap(m.yaw - goal).abs() < 0.4,
                            "{hz} Hz, {dpi} DPI, {speed} px/s, ({x}, {y}) turn {turn}, yaw {} expected {goal}",
                            m.yaw
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_sudden_acceleration_releases_the_loaded_walk_before_the_gallop() {
    for hz in [30, 60, 120, 144] {
        for angle in [0_f32, 45., 90.] {
            let dt = 1. / hz as f32;
            let mut m = Motion::new();
            m.set_scale(0.8);
            m.settings.follow_ms = 0;
            let dir = forward(angle.to_radians());
            let mut anchors = [None; 4];
            let mut point = Vec2::ZERO;
            let mut worst = 0_f32;
            let mut loaded = false;
            let mut landed = false;
            for i in 1..=hz * 3 {
                let t = i - 2 * hz;
                let distance = 15 * i.min(2 * hz) + 1500 * t.clamp(0, hz / 2);
                let raw = dir * (distance as f32 / hz as f32);
                let next = vec2(raw.x.round(), raw.y.round());
                let delta = next - point;
                point = next;
                let (p, _, _) = m.advance(dt, delta.x, delta.y, 0, 0);
                let slip = support_drift(&m, &p, point, &mut anchors);
                let contact = anchors.iter().any(Option::is_some);
                loaded |= t <= 0 && t > -hz / 4 && contact;
                landed |= t > hz / 2 && t <= hz * 3 / 4 && contact;
                if t > 0 {
                    worst = worst.max(slip);
                }
            }
            assert!(loaded && landed);
            assert!(worst < 6., "{hz} Hz, {angle} degrees, drift {worst}");
        }
    }
}

#[test]
fn eight_headings_keep_their_support_through_turns_and_stops() {
    for hz in [60, 120, 144] {
        for octant in 0..8 {
            for speed in [3, 6, 12, 15, 30, 60, 90, 120, 180, 240] {
                exercise(hz, speed, octant, false);
                exercise(hz, speed, octant, true);
            }
        }
    }
}

fn exercise(hz: i32, speed: i32, octant: i32, stop_early: bool) {
    let dt = 1. / hz as f32;
    let dir = forward(std::f32::consts::FRAC_PI_4 * octant as f32);
    let mut m = Motion::new();
    m.set_scale(0.8);
    let mut point = Vec2::ZERO;
    let mut anchors = [None::<Vec2>; 4];
    let mut drift = [0.0_f32; 3];
    let mut arc = 0.;
    let mut airborne = 0;
    let mut longest = 0;
    let stop = if stop_early {
        hz / 3
    } else {
        18 * hz / speed + 3 * hz / 2
    };
    // The initial bearing faces down. Even the slowest diagonal stroke
    // must first travel far enough to turn away from that bearing.
    let start = (5 * hz).max(36 * hz / speed);
    for i in 1..=start + stop + 2 * hz {
        let t = i - start;
        let ticks = if t <= 0 { i } else { start - t.min(stop) };
        let raw = dir * (ticks * speed) as f32 / hz as f32;
        let next = vec2(raw.x.round(), raw.y.round());
        let d = next - point;
        point = next;
        let prior = m.yaw;
        let (p, yaw, _) = m.advance(dt, d.x, d.y, 0, 0);
        if t <= -hz {
            continue;
        }
        if t == 0 {
            let expected = dir.x.atan2(dir.y / GROUND_Y);
            assert!(
                wrap(yaw - expected).abs() < 0.12,
                "{hz} Hz, {speed} px/s, {octant}: bearing {yaw} vs {expected}"
            );
        }
        if t > 0 && t <= stop {
            arc += wrap(yaw - prior).abs();
        }
        if p.paws.iter().all(|paw| paw.y > 0.65) {
            airborne += 1;
            longest = longest.max(airborne);
        } else {
            airborne = 0;
        }
        // Retain the anchor across boundaries. A support contact can
        // begin before the hand reverses and end after it has stopped.
        let stage = usize::from(t > 0) + usize::from(t > stop);
        drift[stage] = drift[stage].max(support_drift(&m, &p, point, &mut anchors));
    }
    let [straight, reversal, stopped] = drift;
    assert!(
        straight < 4. && reversal < 6.5 && stopped < 4.5,
        "{hz} Hz, {speed} px/s, {octant}, early={stop_early}: {drift:?}"
    );
    if !stop_early {
        assert!(
            (arc - PI).abs() < 0.45,
            "{hz} Hz, {speed} px/s, {octant}: arc {arc}"
        );
    }
    let flight_limit = if speed <= 60 { 0.105 } else { 0.28 };
    assert!(
        longest as f32 * dt < flight_limit,
        "{hz} Hz, {speed} px/s, {octant}: airborne {longest}"
    );
}

fn support_drift(m: &Motion, p: &Pose, point: Vec2, anchors: &mut [Option<Vec2>; 4]) -> f32 {
    let mut drift = 0.0_f32;
    let yaw = m.yaw;
    let (cx, cy) = m.chased(point.x as i32, point.y as i32);
    for (anchor, paw) in anchors.iter_mut().zip(p.paws) {
        if paw.y.abs() >= 0.35 {
            *anchor = None;
            continue;
        }
        let v = forward(yaw) * paw.z + left(yaw) * paw.x - m.ground.gap;
        let pos = vec2(cx as f32, cy as f32) + 0.8 * vec2(v.x, v.y * GROUND_Y - paw.y * 0.92718387);
        let slip = (*anchor.get_or_insert(pos) - pos).length();
        drift = drift.max(slip);
    }
    drift
}

#[test]
fn staggered_axis_ticks_do_not_reopen_a_turn_or_reverse_a_short_retreat() {
    for hz in [60, 120, 144] {
        for (speed, degrees) in [
            (2, 120),
            (2, 135),
            (3, 120),
            (6, 150),
            (9, 120),
            (18, 120),
            (60, 150),
        ] {
            let mut m = Motion::new();
            m.set_scale(0.8);
            let dir = forward((degrees as f32).to_radians());
            let target = dir.x.atan2(dir.y / GROUND_Y);
            let start = (4 * hz).max(40 * hz / speed);
            let leg: i32 = 15 * hz / speed;
            let mut point = Vec2::ZERO;
            let mut arc = 0.;
            for tick in 1..=start + 2 * leg {
                let distance = if tick <= start {
                    tick
                } else {
                    start - leg + (tick - start - leg).abs()
                };
                let raw = dir * (distance * speed) as f32 / hz as f32;
                let next = vec2(raw.x.round(), raw.y.round());
                let d = next - point;
                point = next;
                let prior = m.yaw;
                m.advance(1. / hz as f32, d.x, d.y, 0, 0);
                if tick >= start - hz {
                    let err = wrap(m.yaw - target).abs();
                    assert!(
                        err < 0.38,
                        "{hz} Hz, {degrees}°, {speed} px/s at {tick}: {err}"
                    );
                }
                if tick > start {
                    arc += wrap(m.yaw - prior).abs();
                }
            }
            assert!(arc < 2.6, "{hz} Hz, {degrees}°, {speed} px/s: {arc}");
        }
    }
}

#[test]
fn a_slow_circle_turns_once_with_support_through_the_sides() {
    for hz in [60, 120, 144] {
        for speed in [6, 9, 12] {
            let mut m = Motion::new();
            m.set_scale(0.8);
            let dt = 1. / hz as f32;
            let n = (TAU * 24. / speed as f32 * hz as f32) as i32;
            let warmup = (hz * 4).max(40 * hz / speed);
            let mut anchors = [None::<Vec2>; 4];
            let mut point = Vec2::ZERO;
            let mut arc = 0.;
            let mut slip = 0.0_f32;
            for t in 1 - warmup..=n + 2 * hz {
                let raw = if t <= 0 {
                    vec2(-24., t as f32 * dt * speed as f32)
                } else {
                    -24. * left(t.min(n) as f32 * TAU / n as f32)
                };
                let next = vec2(raw.x.round(), raw.y.round());
                let d = next - point;
                point = next;
                let prior = m.yaw;
                let (p, yaw, _) = m.advance(dt, d.x, d.y, 0, 0);
                if t <= 0 {
                    continue;
                }
                if t <= n {
                    arc += wrap(yaw - prior).abs();
                }
                slip = slip.max(support_drift(&m, &p, point, &mut anchors));
            }
            assert!((arc - TAU).abs() < 0.6, "{hz} Hz, {speed} px/s: {arc}");
            assert!(slip < 5., "{hz} Hz, {speed} px/s: {slip} px");
        }
    }
}

#[test]
fn short_oblique_retreat_preserves_contact_through_the_return_and_stop() {
    for hz in [60, 120, 144] {
        for (pace, angle) in [(9, 120), (18, 135), (60, 75), (90, 15), (90, 45)] {
            let mut m = Motion::new();
            m.set_scale(0.8);
            let dt = 1. / hz as f32;
            let dir = forward((angle as f32).to_radians());
            let warmup = (4 * hz).max(40 * hz / pace);
            let leg: i32 = 15 * hz / pace;
            let mut point = Vec2::ZERO;
            let mut anchors = [None; 4];
            let mut worst = [0.0_f32; 2];
            let mut steps = [0; 2];
            for t in 1 - warmup..=2 * leg + 2 * hz {
                let at = if t <= 0 {
                    warmup + t
                } else {
                    warmup - (leg - (t - leg).abs()).max(0)
                };
                let raw = dir * (at * pace) as f32 * dt;
                let next = vec2(raw.x.round(), raw.y.round());
                let d = next - point;
                point = next;
                let (p, _, _) = m.advance(dt, d.x, d.y, 0, 0);
                if t <= 0 {
                    continue;
                }
                let stage = usize::from(t > 2 * leg);
                worst[stage] = worst[stage].max(support_drift(&m, &p, point, &mut anchors));
                steps[stage] += i32::from(anchors.iter().any(Option::is_some));
            }
            assert!(
                worst.into_iter().all(|w| w < 2.) && steps[0] >= leg && steps[1] >= hz,
                "{hz} Hz, {pace} px/s, {angle}: {worst:?} in {steps:?}"
            );
        }
    }
}

#[test]
fn sprint_pivots_touch_down_without_snapping_the_landing_paw() {
    for (hz, delay, speed, pre, reverse) in [
        (144, 140, 660, 151, true),
        (144, 140, 360, 0, true),
        (144, 0, 900, 151, false),
        (120, 64, 1500, 151, true),
        (60, 140, 360, 151, false),
    ] {
        let (touched, worst, transfer) = pivot(hz, delay, speed, pre, reverse, 90);
        assert!(
            touched[1]
                && (!reverse || touched[0])
                && worst.into_iter().all(|d| d < 4.5)
                && transfer < 11.,
            "{hz} Hz, {delay} ms, {speed}: contact {touched:?}, drift {worst:?}, transfer {transfer}"
        );
    }
}

// Exercise the same paths at three approach phases. A run which never
// touches down is not evidence of solid contact. Report it separately.
#[test]
fn reversals_and_abrupt_stops_across_speeds_and_input_delays() {
    let mut airborne = 0;
    let mut seen = 0;
    let mut max_transfer = [0_f32; 3];
    let mut slip = [0_f32; 3];
    for (j, hz) in [60, 120, 144].into_iter().enumerate() {
        for delay in [0, 64, 140] {
            for angle in [0, 45, 90] {
                for speed in [90, 180, 240, 360, 480, 660, 900, 1200, 1500, 2400] {
                    for pre in [0, 73, 151] {
                        for reverse in [false, true] {
                            let (contact, drift, transfer) =
                                pivot(hz, delay, speed, pre, reverse, angle);
                            let i = 1 + usize::from(reverse);
                            slip[0] = slip[0].max(drift[0]);
                            slip[i] = slip[i].max(drift[1]);
                            max_transfer[j] = max_transfer[j].max(transfer);
                            seen += 1;
                            airborne += i32::from(reverse && !contact[0]);
                            assert!(
                                contact[1]
                                    && (!reverse || (delay == 0 && speed > 360) || contact[0]),
                                "contact {contact:?} at {hz} Hz, {delay} ms, {angle} deg, {speed} px/s, offset {pre}"
                            );
                        }
                    }
                }
            }
        }
    }
    println!(
        "{seen} paths, peak slip [reverse, stop, reverse then stop] {slip:?}, no contact during reversal {airborne}, peak transfers [60,120,144 Hz] {max_transfer:?}"
    );
    assert_eq!(seen, 1620);
    assert!(airborne <= 3 && slip[0] < 4.5 && slip[1] < 4. && slip[2] < 3.);
    assert!(max_transfer[0] < 18. && max_transfer[1] < 10. && max_transfer[2] < 8.);
}

fn pivot(
    hz: i32,
    delay: u32,
    speed: i32,
    pre: i32,
    reverse: bool,
    angle: i32,
) -> ([bool; 2], [f32; 2], f32) {
    let mut m = Motion::new();
    m.set_scale(0.8);
    m.settings.follow_ms = delay;
    let dir = forward((angle as f32).to_radians());
    let dt = 1. / hz as f32;
    let warmup = 3 * hz + pre * hz / 1000;
    let back = if reverse { hz / 3 } else { 0 };
    let mut anchors = [None; 4];
    let mut previous = pose::stand().paws;
    let mut point = Vec2::ZERO;
    let mut touched = [false; 2];
    let mut worst = [0.0_f32; 2];
    let mut transfer = 0.0_f32;
    for t in 1 - warmup..=back + hz * 2 / 5 {
        let at = if t <= 0 {
            warmup + t
        } else {
            warmup - t.min(back)
        };
        let raw = dir * (at * speed) as f32 / hz as f32;
        let next = vec2(raw.x.round(), raw.y.round());
        let (p, yaw, _) = m.advance(dt, next.x - point.x, next.y - point.y, 0, 0);
        point = next;
        if t >= -hz {
            let slip = support_drift(&m, &p, point, &mut anchors);
            if t > 0 {
                let phase = usize::from(t > back);
                worst[phase] = worst[phase].max(slip);
                touched[phase] |= anchors.iter().any(Option::is_some);
                if t <= back {
                    for (a, b) in previous.into_iter().zip(p.paws) {
                        if (a.y.abs() < 0.35) != (b.y.abs() < 0.35) {
                            let d = b - a;
                            let v = left(yaw) * d.x + forward(yaw) * d.z;
                            transfer =
                                transfer.max(0.8 * v.x.hypot(v.y * GROUND_Y - d.y * 0.92718387));
                        }
                    }
                }
            }
        }
        previous = p.paws;
    }
    (touched, worst, transfer)
}

// A gallop can cover the entire length of the leg in a single sample.
// Test the brief landing stride even with no chase delay to decelerate.
#[test]
fn the_trailing_paw_can_land_after_a_fast_turn() {
    for (hz, angle, speed, pre) in [
        (60, 45, 900, 73),
        (60, 0, 1500, 151),
        (120, 45, 1500, 0),
        (144, 0, 1500, 151),
        (144, 45, 2400, 0),
    ] {
        let (contact, slip, transfer) = pivot(hz, 0, speed, pre, true, angle);
        assert!(contact[0] && contact[1] && slip[0] < 4.5 && slip[1] < 3.);
        assert!(
            transfer < 1020. / hz as f32,
            "{hz} Hz, {angle}°, {speed}: {transfer}"
        );
    }
}

// When the chase changes direction the body really does slow down.
// A supporting paw must come down near the pivot, not just at the stop.
#[test]
fn a_delayed_sprint_braces_before_resuming_the_gallop() {
    for hz in [60i32, 120, 144] {
        for speed in [900, 1500, 2400] {
            let mut m = Motion::new();
            m.set_scale(0.8);
            m.settings.follow_ms = 140;
            let mut last = 0;
            let mut planted = false;
            for t in 1 - 3 * hz..=hz / 6 {
                let distance = ((3 * hz - t.abs()) * speed) as f32 / hz as f32;
                let next = distance.round() as i32;
                let (pose, _, _) = m.advance(1. / hz as f32, 0., (next - last) as f32, 0, 0);
                last = next;
                if t >= hz / 15 {
                    planted |= pose.paws.iter().any(|p| p.y.abs() < 0.35);
                }
            }
            assert!(planted, "{hz} Hz, {speed} px/s");
        }
    }
}

#[test]
fn an_oblique_landing_holds_until_braking_finishes() {
    let (contact, slip, transfer) = pivot(120, 140, 850, 28, true, 65);
    assert!(
        contact[0] && contact[1] && slip[1] < 3. && transfer < 10.,
        "contact {contact:?}, drift {slip:?}, transfer {transfer}"
    );
}

// A diagonal transfer can touch down between two ordinary gallop poses.
// Bound the leg's own travel, with body translation and yaw removed.
#[test]
fn braking_does_not_snap_the_leg_into_the_next_stride() {
    for (delay, angle, speed, pre) in [(64, 30, 850, 28), (64, 30, 850, 97), (0, 90, 2400, 151)] {
        let (contact, drift, transfer) = pivot(60, delay, speed, pre, true, angle);
        assert!(
            contact[0] && contact[1] && drift[0] < 4.5 && transfer < 18.,
            "offset {pre}: {contact:?} {drift:?} {transfer}"
        );
    }
}

// Compare physical integer ticks with the visible bearing at restart.
// A steady diagonal can produce several apparently lateral packets in a row.
#[test]
fn sustained_lateral_ticks_do_not_trap_the_body_between_rear_steps() {
    for (hz, dpi, first, bend, rate, wait, ox, oy) in [
        (100, 96, 245_f32, 110_f32, 30, 700, 0.37, 0.19),
        (240, 96, 195., 125., 30, 880, 0.93, 0.09),
        (60, 192, 263., -115., 20, 0, 0.90, 0.99),
        (60, 192, 159., -125., 45, 880, 0.48, 0.59),
        (60, 192, 168., 120., 120, 880, 0.38, 0.60),
        (60, 96, 120., 120., 12, 0, 0., 0.),
        (60, 96, 235., 120., 12, 1300, 0., 0.),
        (240, 168, 309., 70., 12, 350, 0.84, 0.64),
        (144, 120, 114., -95., 8, 1450, 0.27, 0.30),
        (75, 144, 337., 120., 12, 450, 0.24, 0.55),
        (144, 96, 349., 120., 8, 220, 0.37, 0.43),
        (90, 96, 285., -120., 8, 350, 0.58, 0.18),
        (60, 96, 245., 120., 8, 540, 0.59, 0.08),
        (100, 96, 219., 120., 20, 540, 0.12, 0.83),
        (75, 144, 151., -120., 16, 540, 0.74, 0.98),
        (90, 168, 114., -120., 30, 220, 0.57, 0.60),
        (240, 144, 24., -120., 30, 80, 0.74, 0.04),
        (165, 144, 23., -120., 12, 80, 0.23, 0.69),
        (144, 168, 118., -120., 8, 450, 0.99, 0.82),
    ] {
        let mut m = Motion::new();
        let k = dpi as f32 / 96.;
        m.set_dpi(dpi);
        m.set_scale(0.8 * k);
        let dt = 1. / hz as f32;
        let incoming = forward(first.to_radians());
        let mut outgoing = Vec2::ZERO;
        let mut point = Vec2::ZERO;
        let mut start = 0.;
        let coast = wait * hz / 1000;
        for tick in 1 - hz - coast..=65 * hz / rate + hz {
            if tick == 1 {
                start = m.yaw;
                let screen = start.sin().atan2(start.cos() * GROUND_Y);
                outgoing = forward(screen + bend.to_radians());
            }
            let at = if tick <= 0 {
                incoming * (120. * dt * ((tick + coast).min(0) + hz) as f32)
            } else {
                incoming * 120. + outgoing * (tick * rate) as f32 * dt
            };
            let next = vec2((at.x * k + ox).round(), (at.y * k + oy).round());
            let d = next - point;
            point = next;
            m.advance(dt, d.x, d.y, 0, 0);
            if tick > 0 && bend.abs() >= 120. && tick * rate <= 12 * hz {
                assert!(
                    wrap(m.yaw - start).abs() < 0.35,
                    "premature turn {first} at {tick}"
                );
            }
        }
        let goal = outgoing.x.atan2(outgoing.y / GROUND_Y);
        assert!(
            wrap(m.yaw - goal).abs() < 0.35,
            "{first} at {hz} Hz, {dpi} DPI"
        );
    }
}

#[test]
fn restart_distance_changes_the_bearing_only_after_a_real_movement() {
    for hz in [30, 60, 120, 144] {
        for dpi in [96, 144, 192] {
            for distance in [0., 3.5, 6., 12.] {
                let mut m = Motion::new();
                let k = dpi as f32 / 96.;
                m.set_dpi(dpi);
                m.set_scale(0.8 * k);
                m.settings.resume_turn_px = distance;
                let dt = 1. / hz as f32;
                for _ in 0..hz * 2 {
                    m.advance(dt, 120. * k * dt, 0., 0, 0);
                }
                for _ in 0..hz * 3 / 2 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                let start = m.yaw;
                for _ in 0..6 {
                    m.advance(dt, 0., k, 0, 0);
                }
                for _ in 0..hz / 4 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                let change = wrap(m.yaw - start).abs();
                if distance >= 6. {
                    assert!(change < 0.06, "{hz} {dpi} {distance} {change}");
                } else {
                    assert!(change > 0.35, "{hz} {dpi} {distance} {change}");
                }
                m.apply_settings(crate::settings::Settings {
                    resume_turn_px: 0.,
                    ..m.settings.clone()
                });
                let at = m.yaw;
                m.advance(dt, 0., 0., 0, 0);
                assert!(wrap(m.yaw - at).abs() < 0.06);
                for _ in 0..hz {
                    m.advance(dt, 0., 60. * dt * k, 0, 0);
                }
                assert!(m.yaw.abs() < 0.07);
            }
        }
    }
}

#[test]
fn separate_nudges_start_from_the_new_rest_position() {
    for hz in [30, 60, 120, 144] {
        let dt = 1. / hz as f32;
        for dpi in [96, 192] {
            let k = dpi as f32 / 96.;
            for gap in [0, hz * 3 / 2] {
                let mut m = Motion::new();
                m.set_dpi(dpi);
                m.set_scale(0.8 * k);
                for _ in 0..hz * 2 {
                    m.advance(dt, 120. * k * dt, 0., 0, 0);
                }
                for _ in 0..hz * 3 / 2 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                m.advance(dt, 0., 3. * k, 0, 0);
                for _ in 0..gap {
                    m.advance(dt, 0., 0., 0, 0);
                }
                let start = m.yaw;
                m.advance(dt, 0., 3. * k, 0, 0);
                for _ in 0..hz / 4 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                let change = wrap(m.yaw - start).abs();
                if gap == 0 {
                    assert!(change > 0.35, "{hz} Hz {dpi} DPI {change}");
                } else {
                    assert!(change < 0.06, "{hz} Hz {dpi} DPI {change}");
                }
            }
        }
    }
}

#[test]
fn restart_hold_pauses_an_idle_turn_and_still_allows_it_to_finish() {
    for hz in [30, 60, 120, 144] {
        let dt = 1. / hz as f32;
        let mut change = [0.; 2];
        for (index, hold) in [0., 0.5].into_iter().enumerate() {
            let mut m = Motion::new();
            m.settings.resume_hold_s = hold;
            for _ in 0..hz * 2 {
                m.advance(dt, 0., -120. * dt, 0, 0);
            }
            for _ in 0..hz * 4 / 5 {
                m.advance(dt, 0., 0., 0, 0);
            }
            let start = m.yaw;
            m.advance(dt, 1., 0., 0, 0);
            for _ in 0..hz / 4 {
                m.advance(dt, 0., 0., 0, 0);
            }
            change[index] = wrap(m.yaw - start).abs();
            for _ in 0..hz * 2 {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert!((m.yaw.abs() - 0.65).abs() < 0.03);
        }
        assert!(change[0] > change[1] + 0.25, "{hz} Hz {change:?}");
    }
}

#[test]
fn the_first_walk_can_head_away_without_an_artificial_retreat() {
    for hz in [30, 60, 120, 144] {
        for angle in [120_f32, 180., 217.] {
            let mut m = Motion::new();
            m.set_scale(0.8);
            let dt = 1. / hz as f32;
            let mut point = Vec2::ZERO;
            let dir = forward(angle.to_radians());
            for tick in 1..=hz * 2 {
                let pt = dir * (tick * 9) as f32 * dt;
                let next = vec2(pt.x.round(), pt.y.round());
                let d = next - point;
                m.advance(dt, d.x, d.y, 0, 0);
                point = next;
            }
            let goal = dir.x.atan2(dir.y / GROUND_Y);
            assert!(
                wrap(m.yaw - goal).abs() < 0.22,
                "{hz} {angle} first {}",
                m.yaw
            );
            let facing = m.yaw;
            for tick in 1..=hz {
                let pt = dir * ((2 * hz - tick) * 9) as f32 * dt;
                let next = vec2(pt.x.round(), pt.y.round());
                let d = next - point;
                m.advance(dt, d.x, d.y, 0, 0);
                point = next;
            }
            assert!(
                m.ground.backing && wrap(m.yaw - facing).abs() < 0.22,
                "{hz} {angle} rear {}",
                m.yaw
            );
        }
    }
}

#[test]
fn walking_a_slow_square_finds_the_next_side_before_the_stroke_expires() {
    for (hz, degrees) in [(45, 44_f32), (165, 44.), (165, 157.)] {
        let mut m = Motion::new();
        m.set_scale(0.8);
        let dt = 1. / hz as f32;
        let heading = degrees.to_radians();
        let mut pos = Vec2::ZERO;
        let mut point = Vec2::ZERO;
        let mut behind = 0;
        for tick in 1 - hz * 30 / 8..=hz * 34 * 5 / 8 {
            let time = tick as f32 * dt;
            let angle = heading + FRAC_PI_2 * (time * 8. / 34.).floor();
            if tick <= 0 {
                pos = forward(heading) * (time * 8.);
            } else {
                pos += forward(angle) * (dt * 8.);
            }
            let next = vec2(pos.x.round(), pos.y.round());
            let delta = next - point;
            point = next;
            m.advance(dt, delta.x, delta.y, 0, 0);
            let bearing = m.yaw.sin().atan2(m.yaw.cos() * GROUND_Y);
            behind = if tick > 0 && wrap(bearing - angle).abs() > FRAC_PI_2 {
                behind + 1
            } else {
                0
            };
            assert!(behind as f32 * dt <= 0.4, "{hz} Hz, {degrees}° at {time}");
        }
    }
}

#[test]
fn rearward_ticks_straddling_the_idle_turn_keep_the_original_bearing() {
    for (hz, dpi, first, bend, rate, wait, ox, oy) in [
        (75, 168, 226_f32, 125_f32, 4, 450, 0.81, 0.54),
        (165, 168, 153., -135., 4, 350, 0.03, 0.04),
        (50, 168, 230., 135., 3, 350, 0.99, 0.42),
        (165, 240, 172., -120., 4, 450, 0.30, 0.70),
        (30, 96, 248., -135., 5, 350, 0.28, 0.40),
        (50, 96, 139., 120., 5, 350, 0.86, 0.89),
        // Physical packets alternate between 57 and 58 frames (0.8 logical px each).
        (144, 120, 134., 135., 2, 220, 0.39, 0.79),
        // A sparse stroke can begin on either side of the idle turn.
        (165, 168, 112., -135., 2, 450, 0.69, 0.08),
        (144, 144, 215., -180., 2, 540, 0.20, 0.29),
        (75, 96, 354., 135., 2, 0, 0.41, 0.16),
    ] {
        let mut m = Motion::new();
        let k = dpi as f32 / 96.;
        m.set_dpi(dpi);
        m.set_scale(0.8 * k);
        let dt = 1. / hz as f32;
        let incoming = forward(first.to_radians());
        let mut outgoing = Vec2::ZERO;
        let mut point = Vec2::ZERO;
        let mut before = None;
        let coast = wait * hz / 1000;
        for tick in 1 - hz - coast..=65 * hz / rate + hz {
            if tick == 1 {
                let angle = m.yaw.sin().atan2(m.yaw.cos() * GROUND_Y);
                outgoing = forward(angle + bend.to_radians());
            }
            let at = if tick <= 0 {
                incoming * (93. * dt * ((tick + coast).min(0) + hz) as f32)
            } else {
                incoming * 93. + outgoing * (tick * rate) as f32 * dt
            };
            let next = vec2((at.x * k + ox).round(), (at.y * k + oy).round());
            let delta = next - point;
            point = next;
            // Until the first input packet, an idle turn is legitimate.
            if tick > 0 && delta != Vec2::ZERO {
                before.get_or_insert(m.yaw);
            }
            m.advance(dt, delta.x, delta.y, 0, 0);
            if tick == 36 * hz / rate + hz {
                let goal = outgoing.x.atan2(outgoing.y / GROUND_Y);
                assert!(wrap(m.yaw - goal).abs() < 0.4, "{hz} Hz after 36 px");
            }
            if let Some(yaw) = before
                && tick * rate <= 12 * hz
            {
                assert!(wrap(m.yaw - yaw).abs() < 0.35, "{hz} Hz at {tick}");
            }
        }
        let goal = outgoing.x.atan2(outgoing.y / GROUND_Y);
        assert!(wrap(m.yaw - goal).abs() < 0.35, "{hz} Hz, {dpi} DPI");
    }
}

#[test]
fn high_dpi_retreat_holds_between_pixels_but_releases_after_stopping() {
    for hz in [60, 120, 144] {
        let mut m = Motion::new();
        m.set_dpi(240);
        m.set_scale(2.);
        let dt = 1. / hz as f32;
        let mut point = Vec2::ZERO;
        let incoming = forward(195_f32.to_radians());
        for tick in 1..=hz + 540 * hz / 1000 {
            let raw = incoming * (110. * 2.5 * dt * tick.min(hz) as f32);
            let next = vec2(raw.x.round(), raw.y.round());
            let delta = next - point;
            point = next;
            m.advance(dt, delta.x, delta.y, 0, 0);
        }
        // Eight downward physical pixels, 250 ms apart. Three packets
        // can be needed for a single logical step at this density.
        let start = m.yaw;
        for tick in 0..=7 * (hz / 4) {
            let dy = if tick % (hz / 4) == 0 { 1. } else { 0. };
            m.advance(dt, 0., dy, 0, 0);
            assert!(wrap(m.yaw - start).abs() < 0.35, "{hz} Hz at {tick}");
        }
        for _ in 0..hz * 3 / 2 {
            m.advance(dt, 0., 0., 0, 0);
        }
        assert!((m.yaw.abs() - 0.65).abs() < 0.35, "{hz} Hz");
    }
}
