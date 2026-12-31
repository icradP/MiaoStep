// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn pin_lure(size: f32, hz: f32) -> (Pet, Input) {
    let mut p = teaser();
    let s = &mut p.scene.motion.settings;
    s.toy_tease_pounce = true;
    s.toy_size = size;
    s.toy_tease_seconds = 2.;
    p.sync_tracking();
    shake(&mut p);
    let i = Input {
        dt: 1. / hz,
        ..at(vec2(782., 278.), 1)
    };
    for _ in 0..(hz * 8.) as usize {
        p.sample(i);
        if p.toys.lure.holding() && p.toys.lure.caught {
            return (p, i);
        }
    }
    panic!("no paw contact at {hz} Hz, diameter {size}");
}

#[test]
fn a_still_hand_keeps_the_paws_down_until_release_then_transfers_weight_smoothly() {
    for hz in [30., 60., 120.] {
        let (mut p, mut i) = pin_lure(18., hz);
        let from = p.last_ground.unwrap();
        let b = &p.toys.balls[0];
        let goal = floor(b.pos, b.radius);
        let travel = goal - from;
        assert!(travel.length() > i.points * 0.1);
        for _ in 0..(hz * 2.5) as usize {
            p.sample(i);
            let a = p.toys.action.unwrap();
            assert_eq!((a.pose, a.hug), (1., 0.));
            assert!((from - a.ground).length() < 0.05);
            assert!(p.toys.lure.holding());
        }
        i.buttons = 0;
        let mut last = 0.;
        let mut full = 0;
        for _ in 0..(hz * 2.6) as usize {
            p.sample(i);
            let Some(a) = p.toys.action else { break };
            let progress = (a.ground - from).dot(travel) / travel.length_squared();
            // A premature idle handoff used to freeze the root for
            // 280 ms while the spine moved, then jump to catch up.
            assert!(
                (progress - a.hug).abs() < 0.06,
                "{hz} Hz: {progress} vs {}",
                a.hug
            );
            assert!((progress - last).abs() <= 6. * i.dt + 0.01);
            last = progress;
            full += usize::from(a.hug >= 0.999);
            assert_eq!(p.toys.balls[0].velocity, Vec2::ZERO);
        }
        assert!(full as f32 > hz && last.abs() < 0.025);
        assert!(!p.toys.lure.finishing());
    }
}

#[test]
fn a_release_only_kicks_a_toy_still_in_contact_and_out_of_alignment() {
    for (size, shift, slips) in [(8., 0., false), (18., 0.72, true), (35., 0., true)] {
        let (mut p, mut i) = pin_lure(size, 60.);
        i.x += shift * p.toys.balls[0].radius;
        i.left = i.x;
        i.right = 920. - i.x;
        for _ in 0..24 {
            p.sample(i);
            assert!(p.toys.lure.holding());
            assert_eq!(p.toys.action.unwrap().hug, 0.);
        }
        i.buttons = 0;
        let mut impulses = 0;
        for frame in 0..32 {
            p.sample(i);
            assert!(p.toys.action.is_none_or(|a| a.hug == 0.));
            if frame == 0 {
                assert_eq!(p.toys.balls[0].velocity != Vec2::ZERO, slips);
            }
            impulses += usize::from(p.toys.contact.flash.is_some_and(|f| f.strength == 1.));
        }
        assert_eq!(impulses, usize::from(slips));
    }
}

#[test]
fn throwing_out_of_a_pin_cannot_be_replaced_by_a_grip_or_second_kick() {
    let (mut p, i) = pin_lure(18., 60.);
    let end = vec2(i.x - 75., i.y - 22.);
    p.sample(at(end, 0));
    assert!(p.toys.fetching);
    assert!(!p.toys.lure.finishing());
    assert!(p.toys.balls[0].velocity.x < -100.);
    for _ in 0..10 {
        p.sample(at(end, 0));
        assert!(p.toys.action.is_none_or(|a| a.hug == 0.));
        assert_eq!(p.toys.balls[0].flight_left, 0.);
    }
}

fn hunt(size: f32, mark: Vec2, miss: bool) -> Pet {
    let mut p = player();
    let s = &mut p.scene.motion.settings;
    s.dash = true;
    s.toy_miss = miss;
    s.toy_miss_chance = 100.;
    s.toy_hunt_rounds = 1;
    s.toy_interest = 0.;
    s.toy_size = size;
    p.sync_tracking();
    p.toys.balls[0].pos = mark;
    p.toys.request(crate::panel::ToyRequest::Hunt);
    p
}

#[test]
fn a_belly_landing_starts_folding_in_the_air_and_never_parks_at_the_paws() {
    for (hz, mark) in [
        (30., vec2(355., 320.)),
        (60., vec2(545., 365.)),
        (120., vec2(465., 180.)),
    ] {
        let mut p = hunt(18., mark, false);
        if hz == 60. {
            p.scene.motion.settings.follow_speed = 0.4;
            p.scene.motion.settings.dash_speed = 1.8;
        }
        let i = Input {
            dt: 1. / hz,
            ..scene()
        };
        let mut folded = false;
        let mut prev = None;
        let mut contact = false;
        for _ in 0..(hz * 12.) as usize {
            p.sample(i);
            let w = &p.toys;
            if w.phase == Phase::Spring {
                let a = w.action.unwrap();
                let span = (w.solo.landing - w.solo.start).normalize_or_zero();
                if let Some(at) = prev {
                    assert!((a.ground - at).dot(span) > 0.01, "paused at {hz} Hz");
                }
                if a.hug > 0. && a.hug < 1. && p.scene.render.lift > 0. {
                    folded = true;
                    prev = Some(a.ground);
                }
            }
            if w.phase == Phase::Catch {
                let a = w.action.unwrap();
                assert!(a.hug > 0.99 && w.solo.airborne);
                let center = floor(w.balls[0].pos, a.radius);
                assert!((a.ground - center).length() < a.radius * 0.1);
                assert!(w.solo.landed && !w.solo.escaped);
                // Aim at visible yarn. The near paw may obscure the
                // geometric center when landing head-on.
                let mut exposed = None;
                let mut covered = false;
                for y in -4..=4 {
                    for x in -4..=4 {
                        if x * x + y * y > 16 {
                            continue;
                        }
                        let pt = mark + vec2(x as f32, y as f32) * (a.radius * 0.21);
                        match p.parked_hit(pt) {
                            1 => covered = true,
                            2 => {
                                exposed.get_or_insert(pt);
                            }
                            other => panic!("unexpected hit {other}"),
                        }
                    }
                }
                assert!(covered, "near leg, {hz} Hz");
                p.sample(at(exposed.expect("visible ball surface"), 1));
                assert!(p.toys.held().is_some(), "ball pickup at {hz} Hz");
                contact = true;
                break;
            }
        }
        assert!(
            folded && contact,
            "{hz} Hz: folded {folded}, caught {contact}"
        );
    }
}

#[test]
fn the_same_path_clears_a_ball_at_full_height_but_not_at_low_height() {
    let mut p = player();
    let n = scene().points;
    let rig = p.toys.rig;
    let b = &mut p.toys.balls[0];
    b.radius = 0.09 * n;
    let center = floor(b.pos, b.radius);
    let mut leap = Solo::default();
    leap.sample_ball = vec3(b.pos.x, b.pos.y, 0.);
    for i in 0..8 {
        let yaw = i as f32 * std::f32::consts::FRAC_PI_4;
        let span = vec2(yaw.sin(), yaw.cos() * GROUND_Y) * n;
        leap.start = center - span;
        leap.landing = center + span;
        leap.elevation = 1.25;
        assert!(
            rig.sweep(&leap, b, b.radius, n, 1.).is_none(),
            "high, direction {i}"
        );
        leap.elevation = 0.45;
        assert!(
            rig.sweep(&leap, b, b.radius, n, 1.).is_some(),
            "low, direction {i}"
        );
    }
}

#[test]
fn an_overrun_must_clear_the_whole_ball_or_land_on_the_near_side() {
    for (size, clears) in [(9., true), (18., true), (35., false)] {
        let mark = vec2(355., 320.);
        let mut p = hunt(size, mark, true);
        let mut endpoint = None;
        let mut hits = 0;
        for _ in 0..850 {
            if p.toys.phase == Phase::Stalk {
                p.toys.solo.slip = 0.16;
            }
            p.sample(scene());
            let w = &p.toys;
            if w.phase == Phase::Spring {
                let target = *endpoint.get_or_insert(w.solo.landing);
                assert_eq!(target, w.solo.landing);
                let delta = floor(mark, w.balls[0].radius) - w.solo.start;
                assert_eq!(
                    (target - w.solo.start - delta).dot(delta) > 0.,
                    clears,
                    "diameter {size}"
                );
                assert_eq!(w.solo.impact == Landing::Overrun, clears);
                hits += usize::from(w.contact.flash.is_some_and(|f| f.strength == 1.));
                if clears {
                    assert_eq!(w.balls[0].pos, mark);
                    assert_eq!(w.balls[0].velocity, Vec2::ZERO);
                    assert!(w.contact.flash.is_none());
                }
            }
            if w.phase == Phase::Watch {
                assert!(w.solo.escaped);
                assert_eq!(hits, usize::from(!clears));
                break;
            }
        }
        assert!(endpoint.is_some() && p.toys.phase == Phase::Watch);
    }
}
