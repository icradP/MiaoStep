// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::desktop::chalk::Chalk;

const FEET: Vec2 = vec2(410., 320.);
const BALL: Vec2 = vec2(700., 310.);

fn setup() -> (Settings, World, Chalk) {
    let mut s = config();
    s.toy_count = 1;
    s.toy_mixed = false;
    s.toy_autoplay = true;
    s.toy_fetch = false;
    s.toy_invite = false;
    s.toy_interest = 100.;
    s.toy_idle_s = 1.;
    s.follow_enabled = false;
    let mut w = world(&s);
    w.balls[0].pos = BALL;
    w.age = 3.;
    let mut chalk = Chalk::default();
    chalk.command(crate::controls::CHALK);
    chalk.input(vec2(540., 0.), 1);
    chalk.input(vec2(540., 640.), 3);
    chalk.command(crate::controls::CHALK);
    (s, w, chalk)
}

fn step(w: &mut World, s: &Settings, chalk: &Chalk, i: Input) {
    w.update_on(
        s,
        i,
        FEET,
        std::f32::consts::FRAC_PI_2,
        &[],
        &mut Default::default(),
        chalk.barrier(i, !s.follow_enabled),
        Vec2::ZERO,
    );
}

#[test]
fn calls_are_spaced_and_require_real_interest_not_a_timer_alone() {
    for hz in [30, 60, 120] {
        let (mut s, mut w, c) = setup();
        let i = Input {
            dt: 1. / hz as f32,
            ..scene()
        };
        let mut times = vec![];
        let mut bubble = false;
        for j in 0..hz * 55 {
            step(&mut w, &s, &c, i);
            if let Some(wav) = w.take_invitation() {
                assert_eq!(&wav[..4], b"RIFF");
                assert!(w.take_invitation().is_none());
                times.push(j as f32 * i.dt);
            }
            bubble |= w.bubble().is_some_and(|v| v > 0.85);
            assert!(w.action.is_none());
            assert_eq!(w.balls[0].pos, BALL);
            assert_eq!(w.behavior.invites, 0);
        }
        assert!(bubble && (2..=4).contains(&times.len()), "{times:?}");
        assert!((0.70..1.35).contains(&times[0]));
        assert!(times.windows(2).all(|t| t[1] - t[0] >= 13.99));
        s.toy_interest = 0.;
        for _ in 0..hz * 35 {
            step(&mut w, &s, &c, i);
            assert!(w.take_invitation().is_none());
        }
    }
}

#[test]
fn a_gap_or_a_reachable_scoop_does_not_prompt_for_help() {
    for open in [false, true] {
        let (s, mut w, mut c) = setup();
        if open {
            c.command(crate::controls::UNDO_CHALK);
            c.command(crate::controls::CHALK);
            c.input(vec2(540., 260.), 1);
            c.input(vec2(540., 390.), 3);
            c.command(crate::controls::CHALK);
        } else {
            w.balls[0].pos = vec2(545., 310.);
        }
        step(&mut w, &s, &c, scene());
        assert_eq!(w.phase, Phase::Notice);
        assert!(w.appeal_target().is_none());
    }
}

#[test]
fn a_visible_playable_alternative_wins_over_a_stranded_toy() {
    let (mut s, mut w, c) = setup();
    s.toy_count = 2;
    w.populate(&s, scene(), FEET, Board::from(scene()));
    w.balls[1].pos = vec2(492., 307.);
    step(&mut w, &s, &c, scene());
    assert_eq!(w.which, 1);
    assert!(w.appeal_target().is_none());
}

#[test]
fn a_grab_opening_the_path_or_switching_mode_cancels_a_pending_call() {
    for change in 0..7 {
        let (mut s, mut w, mut c) = setup();
        s.toy_tease = false;
        step(&mut w, &s, &c, scene());
        assert_eq!(w.appeal_target(), Some(BALL));
        let mut i = scene();
        match change {
            0 => c.command(crate::controls::CLEAR_CHALK),
            1 => w.balls[0].pos = vec2(545., 310.),
            2 => i = at(BALL, 1),
            3 => s.follow_enabled = true,
            4 => s.toy_help = false,
            5 => w.appeal.sleeping = true,
            _ => s.actions_enabled = false,
        }
        for _ in 0..100 {
            step(&mut w, &s, &c, i);
            assert!(w.appeal_target().is_none(), "change {change}");
            assert!(w.take_invitation().is_none());
            assert!(w.bubble().is_none());
        }
    }
}

#[test]
fn sound_and_text_are_independent_of_delivering_an_invitation() {
    for (help, sound, bubble) in [
        (true, true, false),
        (true, false, true),
        (false, true, true),
    ] {
        let (mut s, mut w, c) = setup();
        s.toy_help = help;
        s.toy_meow = sound;
        s.toy_bubble = bubble;
        let mut count = 0;
        let mut text = false;
        for _ in 0..220 {
            step(&mut w, &s, &c, scene());
            count += usize::from(w.take_invitation().is_some());
            text |= w.bubble().is_some();
        }
        assert_eq!((count, text), (usize::from(help && sound), help && bubble));
    }
}

#[test]
fn rectangular_fence_prompts_without_moving_the_feet_or_starting_a_game() {
    let mut p = player();
    let s = &mut p.scene.motion.settings;
    s.fence_enabled = true;
    s.activity_fence = vec![crate::desktop::fence::Fence {
        id: 0,
        screen: [0., 0., 920., 640.],
        area: [200., 140., 460., 340.],
    }];
    s.roam_enabled = false;
    s.sleep = false;
    s.toy_invite = false;
    s.toy_fetch = false;
    s.toy_autoplay = true;
    s.toy_interest = 100.;
    s.gaze_enabled = false;
    p.sample(scene());
    let feet = p.last_ground.unwrap();
    let angle = p.scene.motion.heading();
    let axis = vec2(angle.sin(), angle.cos() * GROUND_Y).normalize_or_zero();
    let pos = Board::from(scene()).limit(feet + axis * 520., 20.);
    p.toys.balls[0].pos = pos;
    p.toys.age = 5.;
    let mut heard = 0;
    let mut gesture = false;
    let mut seen = false;
    for _ in 0..200 {
        p.sample(scene());
        assert!((p.last_ground.unwrap() - feet).length() < 0.1);
        assert_eq!(p.toys.balls[0].pos, pos);
        assert!(p.toys.action.is_none());
        heard += usize::from(p.toys.take_invitation().is_some());
        gesture |= p.scene.render.meow > 0.5;
        seen |= p.toys.bubble().is_some();
    }
    assert_eq!((heard, gesture, seen), (1, true, true));
}

#[test]
fn a_clear_portal_has_priority_and_chalk_across_the_crossing_can_block_it() {
    use crate::desktop::{
        fence::{Enclosure, Fence},
        layout::Layout,
    };
    let a = DisplayRect {
        left: 0.,
        top: 0.,
        right: 920.,
        bottom: 640.,
    };
    let b = DisplayRect {
        left: 920.,
        top: 0.,
        right: 1840.,
        bottom: 640.,
    };
    let mut layout = Layout::default();
    layout.update_named([(11, a), (12, b)]);
    for (portal, ink, expected) in [
        (true, false, false),
        (true, true, true),
        (false, false, true),
    ] {
        let (mut s, mut w, mut c) = setup();
        s.toy_fetch = true;
        s.toy_autoplay = false;
        s.portal = portal;
        s.fence_enabled = true;
        s.activity_fence = vec![
            Fence {
                id: 11,
                screen: [0., 0., 920., 640.],
                area: [80., 80., 580., 430.],
            },
            Fence {
                id: 12,
                screen: [920., 0., 920., 640.],
                area: [40., 80., 640., 430.],
            },
        ];
        if !ink {
            c.command(crate::controls::CLEAR_CHALK);
        }
        let mut fence = Enclosure::default();
        let i = scene();
        fence.sync(&layout, &s, Some(i));
        fence.select(FEET - vec2(95., 126.) * (i.points / 190.), i.points);
        w.balls[0].pos = vec2(1420., 310.);
        assert!(fence.remote(w.balls[0].pos));
        w.which = 0;
        w.fetching = true;
        w.enter(Phase::Track);
        let mut heard = false;
        for _ in 0..170 {
            w.update_on(
                &s,
                i,
                FEET,
                std::f32::consts::FRAC_PI_2,
                layout.play_areas(),
                &mut fence,
                c.barrier(i, true),
                Vec2::ZERO,
            );
            heard |= w.take_invitation().is_some();
        }
        assert_eq!(fence.traveling(), portal && !ink);
        assert_eq!(heard, expected, "portal {portal} chalk {ink}");
    }
}
