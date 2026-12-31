// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::desktop::Pet;

fn frame(x: f32, y: f32, n: f32, hz: f32) -> Input {
    Input {
        paint: 1,
        dt: 1. / hz,
        x,
        y,
        left: x,
        right: 920. - x,
        top: y,
        bottom: 640. - y,
        scale: 1.,
        points: n,
        ..Default::default()
    }
}

fn pet(seed: u64, count: u8) -> Pet {
    let mut p = Pet::new();
    let cfg = &mut p.scene.motion.settings;
    cfg.follow_enabled = false;
    cfg.toys_enabled = true;
    cfg.toy_random = true;
    cfg.toy_count = count;
    cfg.toy_idle_s = 1.;
    cfg.toy_interest = 100.;
    cfg.toy_quit_chance = 0.;
    cfg.toy_delivery = 0.;
    cfg.toy_push_seconds = 3.;
    cfg.toy_watch_s = 0.16;
    cfg.toy_tidy = false;
    cfg.toy_miss = false;
    cfg.portal = false;
    cfg.dash = false;
    cfg.roam_enabled = false;
    cfg.sleep = false;
    cfg.stretch = false;
    cfg.groom = false;
    cfg.signature = false;
    cfg.toy_size = 18.;
    cfg.yarn_model.tail = false;
    p.sync_tracking();
    p.toys.random = seed;
    p.sample(frame(460., 320., 112., 60.));
    p.toys.age = 3.;
    p.toys.balls[0].pos = vec2(480., 495.);
    p
}

#[test]
fn selects_at_arrival_using_the_live_switches_and_keeps_its_feet() {
    let mut p = pet(35, 1);
    let i = frame(850., 50., 112., 60.);
    let mut arrived = false;
    for _ in 0..450 {
        p.sample(i);
        if p.toys.phase == Phase::Arrive {
            arrived = true;
            break;
        }
        assert!(p.toys.solo.game.is_none());
    }
    assert!(arrived && p.toys.solo.game.is_none());
    let before = p.last_ground;
    let cfg = &mut p.scene.motion.settings;
    cfg.toy_push = false;
    cfg.toy_hunt = false;
    p.sample(i);
    assert_eq!(p.toys.solo.game, Some(Game::Bat));
    assert_eq!(p.last_ground, before);
}

#[test]
fn decisions_depend_on_posture_room_motion_and_the_last_contact() {
    let mut p = pet(51, 2);
    let s = &mut p.scene.motion.settings;
    s.toy_tidy = true;
    let cfg = s.clone();
    let w = &mut p.toys;
    let mut env = w.situation(
        vec2(460., 320.),
        112.,
        Board::from(frame(460., 320., 112., 60.)),
    );
    env.other = Some(1);
    env.seen = true;
    env.distance = 1.;
    let mut tally = |env: Situation, fatigue: f32, low: bool, arrival: bool| {
        w.random = 5555;
        w.mind.fatigue = fatigue;
        w.mind.low = low;
        let mut stats = [0; 8];
        for _ in 0..1000 {
            let idx = match w.select(env, &cfg, arrival) {
                Choice::Play(Game::Hunt) => 0,
                Choice::Play(Game::Bat) => 1,
                Choice::Play(Game::Push) => 2,
                Choice::Play(Game::Tidy) => 3,
                Choice::Switch(_) => 4,
                Choice::Study => 5,
                Choice::Settle => 6,
                _ => 7,
            };
            stats[idx] += 1;
        }
        stats
    };
    let crowded = tally(
        Situation {
            room: 0.,
            speed: 0.,
            ..env
        },
        0.,
        false,
        true,
    );
    let running = tally(
        Situation {
            room: 1.,
            speed: 1.,
            ..env
        },
        0.,
        false,
        true,
    );
    assert!(running[0] > crowded[0] + 160);
    assert!(
        tally(
            Situation {
                room: 0.,
                speed: 0.,
                ..env
            },
            0.,
            true,
            true
        )[1] > crowded[1]
    );
    let awake = tally(env, 0., false, false);
    assert!(awake[..7].iter().all(|&v| v != 0), "{awake:?}");
    assert!(tally(env, 0.9, true, false)[6] > awake[6]);
    assert_eq!(
        tally(Situation { other: None, ..env }, 0., false, false)[4],
        0
    );
}

#[test]
fn chaining_uses_actual_visible_feet_and_turns_without_target_snaps() {
    let mut switched = false;
    let mut changed = false;
    let mut visits = 0;
    let mut chained = 0;
    for (seed, hz, n, rate) in [
        (17, 30., 92., 0.6),
        (753, 60., 112., 1.),
        (431, 120., 86., 1.8),
        (37, 60., 128., 1.),
    ] {
        let mut p = pet(seed, 3);
        p.toys.balls[1].pos = vec2(612., 465.);
        p.toys.balls[2].pos = vec2(270., 461.);
        let cfg = &mut p.scene.motion.settings;
        cfg.roam_enabled = true;
        cfg.roam_interval = 7.;
        cfg.follow_speed = rate;
        p.sync_tracking();
        let mut last_kind = None;
        let mut prev = p.last_ground.unwrap();
        let mut repeats = 0;
        for tick in 0..(hz * 42.) as usize {
            let old = p.toys.phase;
            let prior = p.toys.which;
            let (x, y) = if tick % 3 == 0 {
                (40., 35.)
            } else {
                (870., 580.)
            };
            let i = frame(x, y, n, hz);
            let f = p.sample(i);
            let feet = vec2(x + f.x, y + f.y) + vec2(95., 126.) * (n / 190.);
            assert!((p.last_ground.unwrap() - feet).length() < 0.002);
            let delta = (feet - prev).length();
            assert!(
                delta <= 4.56 * n * rate / hz + 0.04,
                "seed {seed} tick {tick} {old:?} -> {:?} jump {delta}, {prev:?} -> {feet:?}",
                p.toys.phase
            );
            if matches!(
                old,
                Phase::Watch | Phase::Study | Phase::Next | Phase::Arrive
            ) {
                assert!(delta < 0.05, "{old:?} slid {delta}");
            }
            if old == Phase::Next && prior != p.toys.which {
                switched = true;
            }
            if p.toys.phase == Phase::Rest {
                last_kind = None;
                repeats = 0;
            }
            if old != Phase::Watch && p.toys.phase == Phase::Watch {
                visits += 1;
                repeats += 1;
                if repeats > 1 {
                    chained += 1;
                }
                if let (Some(a), Some(b)) = (last_kind, p.toys.solo.game) {
                    changed |= a != b;
                }
                last_kind = p.toys.solo.game;
            }
            prev = feet;
        }
    }
    assert!(
        visits >= 8 && chained > 0 && changed,
        "{visits} {chained} changed={changed}, switched={switched}"
    );
}

#[test]
fn switch_candidate_must_be_visible_and_reachable_and_a_grab_wins() {
    let mut p = pet(218, 3);
    let feet = p.last_ground.unwrap();
    p.toys.yaw = 0.;
    p.scene.motion.settings.gaze_enabled = false;
    p.toys.perceive(&p.scene, false);
    p.toys.balls[1].pos = feet + vec2(10., 90.);
    p.toys.balls[2].pos = feet - vec2(0., 180.);
    let i = frame(60., 460., 112., 60.);
    let s = p.toys.situation(feet, 112., Board::from(i));
    assert_eq!(s.other, Some(1));
    assert_eq!(
        p.toys
            .situation(feet, 112., Board::rect(feet, feet + vec2(300., 60.)))
            .other,
        None
    );
    p.toys.enter(Phase::Next);
    let at = p.toys.balls[1].pos;
    p.sample(Input {
        buttons: 1,
        ..frame(at.x, at.y, 112., 60.)
    });
    assert!(p.toys.held().is_some() && p.toys.action.is_none());
}

#[test]
fn disabling_all_play_options_does_not_launch_an_empty_chase() {
    let mut p = pet(203, 1);
    let cfg = &mut p.scene.motion.settings;
    cfg.toy_push = false;
    cfg.toy_bat = false;
    cfg.toy_hunt = false;
    cfg.toy_tidy = true;
    let feet = p.last_ground.unwrap();
    for _ in 0..220 {
        p.sample(frame(23., 60., 112., 60.));
        assert!(p.toys.action.is_none());
        assert!((p.last_ground.unwrap() - feet).length() < 0.01);
    }
}

#[test]
fn a_toss_starts_on_contact_and_survives_a_change_of_activity() {
    let mut p = pet(57, 1);
    let cfg = &mut p.scene.motion.settings;
    cfg.toy_push = false;
    cfg.toy_hunt = false;
    let i = frame(810., 22., 112., 60.);
    let mut fired = false;
    for _ in 0..380 {
        p.sample(i);
        if p.toys.phase == Phase::Swat {
            p.toys.phase = Phase::Toss;
        }
        if p.toys.phase == Phase::Toss {
            assert_eq!(p.toys.balls[0].flight_left, 0.);
        }
        if p.toys.phase == Phase::Release {
            let b = &p.toys.balls[0];
            assert!(b.flight_left > 0. && p.toys.contact.flash.is_some());
            let height = b.lift;
            p.toys.rest(1.);
            assert_eq!(p.toys.balls[0].lift, height);
            p.sample(i);
            assert!(p.toys.balls[0].lift > height);
            fired = true;
            break;
        }
    }
    assert!(fired);
}

#[test]
fn a_toy_against_the_top_edge_and_fixed_motion_never_toss() {
    let mut p = pet(200, 1);
    let board = Board::from(frame(80., 90., 112., 60.));
    let cfg = &mut p.scene.motion.settings;
    let w = &mut p.toys;
    w.balls[0].pos.y = w.balls[0].radius + 2.;
    for _ in 0..60 {
        assert_eq!(w.strike_kind(cfg, board), Phase::Swat);
    }
    w.balls[0].pos.y = 300.;
    cfg.toy_varied_motion = false;
    for _ in 0..60 {
        assert_eq!(w.strike_kind(cfg, board), Phase::Swat);
    }
    cfg.toy_varied_motion = true;
    assert!((0..60).any(|_| w.strike_kind(cfg, board) == Phase::Toss));
}

#[test]
fn a_disabled_or_unseen_target_never_becomes_an_instant_move() {
    let mut p = pet(118, 2);
    let i = frame(41., 80., 112., 60.);
    let feet = p.last_ground.unwrap();
    p.scene.motion.settings.gaze_enabled = false;
    p.scene.motion.settings.toy_delivery = 0.;
    p.scene.motion.settings.toy_push = false;
    p.scene.motion.settings.toy_bat = false;
    let mut switched = false;
    for seed in 1..=80 {
        let w = &mut p.toys;
        w.rest(0.);
        w.random = seed * 0x7432ead;
        w.which = 0;
        w.balls[0].pos = feet - vec2(0., 135.);
        w.balls[1].pos = feet + vec2(45., 150.);
        w.yaw = 0.;
        w.solo.game = Some(Game::Hunt);
        w.solo.remaining = 1;
        w.mind.plan = PlayPlan::Playing;
        w.enter(Phase::Next);
        w.play(
            i.dt,
            feet,
            0.,
            i.points,
            Board::from(i),
            vec2(i.x, i.y),
            &p.scene.motion.settings,
        );
        let step = w.action.unwrap();
        assert_eq!(step.ground, feet);
        if w.which == 1 {
            assert_eq!(w.phase, Phase::Notice);
            assert_eq!(step.look, w.balls[1].pos);
            assert!(w.solo.game.is_none() && w.portal.is_none());
            switched = true;
            break;
        }
    }
    assert!(switched);
}

#[test]
fn tiredness_comes_from_elapsed_exertion_not_the_number_of_frames() {
    for hz in [30, 60, 120] {
        let mut mind = Mind::default();
        let dt = 1. / hz as f32;
        for _ in 0..hz * 18 {
            mind.sense(dt, false, false, 1.);
        }
        assert!((mind.fatigue() - 0.5).abs() < 0.002);
        mind.reset();
        for _ in 0..hz * 3 {
            mind.sense(dt, true, false, 0.);
        }
        assert!((mind.fatigue() - 0.215).abs() < 0.002);
    }
}
