// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

#[test]
fn a_short_slow_push_coasts_without_inviting_a_fetch() {
    for follow in [true, false] {
        for hz in [30, 60, 120] {
            let mut previous = 0.;
            for inertia in [0.3, 1., 3.] {
                let mut cfg = config();
                cfg.toys_enabled = true;
                cfg.toy_count = 1;
                cfg.toy_size = 28.;
                cfg.toy_fetch = true;
                cfg.toy_autoplay = false;
                cfg.follow_enabled = follow;
                cfg.toy_inertia = inertia;
                let mut w = world(&cfg);
                let origin = vec2(390., 330.);
                w.balls[0].pos = origin;
                let feet = vec2(170., 160.);
                let dt = 1. / hz as f32;
                let dir = vec2(0.8, -0.6);
                let end = origin + dir * 8.;
                for j in 0..=hz / 10 {
                    w.update(
                        &cfg,
                        Input {
                            dt,
                            ..at(origin + dir * (80. * j as f32 * dt), 1)
                        },
                        feet,
                        0.,
                    );
                }
                assert!((w.balls[0].pos - end).length() < 0.01);
                assert!(w.balls[0].radius > 8.);
                w.update(&cfg, Input { dt, ..at(end, 0) }, feet, 0.);
                let mut speed = w.balls[0].velocity.dot(dir);
                assert!(
                    speed > 35. && !w.fetching,
                    "{hz} Hz, {follow}, {inertia}x {speed}"
                );
                for _ in 0..hz {
                    w.update(&cfg, Input { dt, ..at(end, 0) }, feet, 0.);
                    let next = w.balls[0].velocity.dot(dir);
                    assert!(next <= speed && next >= 0.);
                    speed = next;
                    assert!(!w.fetching);
                }
                let distance = (w.balls[0].pos - end).dot(dir);
                assert!(
                    distance > previous + 4.,
                    "{hz}, {inertia}, {distance} vs {previous}"
                );
                previous = distance;
            }
        }
    }
}

fn wall_game(k: i32, gap: f32) -> (Pet, Vec2, Vec2) {
    let mut p = player();
    let s = &mut p.scene.motion.settings;
    s.toy_random = false;
    s.toy_interest = 0.;
    s.toy_hunt_rounds = 1;
    s.dash = false;
    s.portal = false;
    s.roam_enabled = false;
    let center = vec2(460., 320.);
    let angle = k as f32 * std::f32::consts::FRAC_PI_4;
    let normal = vec2(angle.cos(), angle.sin());
    let tangent = vec2(-normal.y, normal.x * GROUND_Y);
    let projected = vec2(normal.x, normal.y * GROUND_Y);
    p.last_ground = Some(center + projected * 208.);
    p.toys.balls[0].pos =
        center + projected * gap - vec2(0., p.toys.balls[0].radius * GROUND_HEIGHT);
    let c = &mut p.chalk;
    c.command(crate::controls::CHALK);
    c.input(center - tangent * 900., 1);
    c.input(center + tangent * 900., 3);
    c.command(crate::controls::CHALK);
    p.toys.request(crate::panel::ToyRequest::Hunt);
    (p, center, normal)
}

#[test]
fn edge_scoop_in_eight_directions_only_the_paws_can_reach_through_chalk() {
    for k in 0..8 {
        for gap in [10., -5.] {
            let (mut p, center, n) = wall_game(k, gap);
            let side = |pt: Vec2| {
                let v = pt - center;
                vec2(v.x, v.y / GROUND_Y).dot(n)
            };
            let start = p.toys.balls[0].pos;
            let mut last = p.last_ground.unwrap();
            let mut hook = false;
            let mut paw = false;
            let mut lifted = false;
            for tick in 0..540 {
                p.sample(scene());
                let w = &p.toys;
                let feet = p.last_ground.unwrap();
                assert!(
                    side(feet) > 23.,
                    "{k} {gap} {tick} stepped over chalk {feet:?}"
                );
                assert!((feet - last).length() < 7., "{k} {gap} {tick} jumped");
                last = feet;
                if w.phase == Phase::Hook {
                    hook = true;
                    let a = w.action.unwrap();
                    paw |= a.pose > 0.95 && (w.balls[0].pos - start).length() < 0.5;
                    lifted |= w.balls[0].lift > 0.5;
                } else if hook {
                    break;
                }
            }
            let b = &p.toys.balls[0];
            let final_gap = side(floor(b.pos, b.radius));
            assert!(
                hook && paw && lifted && final_gap > 40.,
                "direction {k} at {gap}: hooked {hook}, paws {paw}, lifted {lifted}, final {final_gap}, phase {:?}",
                p.toys.phase
            );
        }
    }
}

#[test]
fn a_ball_outside_paw_range_is_never_pulled_through_chalk() {
    let (mut p, _, _) = wall_game(0, -50.);
    let at = p.toys.balls[0].pos;
    for _ in 0..380 {
        p.sample(scene());
        assert_ne!(p.toys.phase, Phase::Hook);
        assert_eq!(p.toys.balls[0].pos, at);
        assert!(p.last_ground.unwrap().x > 460.);
    }
}

#[test]
fn perspective_cannot_flip_the_edge_decision_during_approach() {
    // At this distance the projected radius changes sides of the hook
    // threshold as the cat steps forward and back. The ball stays still.
    for (hz, y, expected_hooks) in [
        (60, 86.05, 1),
        (30, 86.05, 1),
        (120, 86.05, 1),
        (60, 86.2, 0),
    ] {
        let ball = vec2(707., y);
        let mut p = player();
        let input = Input {
            points: 123.,
            dt: 1. / hz as f32,
            ..scene()
        };
        p.scene.motion.settings.toy_size = 18.;
        p.sync_tracking();
        let w = &mut p.toys;
        w.balls[0].pos = ball;
        w.balls[0].radius = w.balls[0].rest_radius(input.points);
        w.solo.game = Some(Game::Push);
        w.mind.plan = PlayPlan::Playing;
        w.behavior.chase = Some(behavior::Chase::Run);
        w.destination = ball - vec2(input.points, 0.);
        w.yaw = 2.8;
        w.enter(Phase::Approach);
        p.last_ground = Some(ball + vec2(11., 23.));
        let mut hooks = 0;
        for _ in 0..hz * 6 {
            let before = p.toys.phase;
            let last = p.last_ground.unwrap();
            p.sample(input);
            let w = &p.toys;
            assert!(
                (p.last_ground.unwrap() - last).length() <= input.points * input.dt * 4.55 + 0.01
            );
            if before != Phase::Hook && w.phase == Phase::Hook {
                hooks += 1;
            }
            if w.phase == Phase::Carry {
                break;
            }
        }
        assert_eq!(p.toys.phase, Phase::Carry, "{hz} Hz, {hooks} hooks");
        assert_eq!(hooks, expected_hooks);
        assert_eq!(p.toys.balls[0].pos.y > ball.y, expected_hooks != 0);
    }
}

fn pushing(inertia: f32) -> Pet {
    let mut p = player();
    let s = &mut p.scene.motion.settings;
    s.toy_inertia = inertia;
    s.toy_push_loop = false;
    s.toy_interest = 0.;
    s.toy_random = false;
    s.roam_enabled = false;
    let w = &mut p.toys;
    w.balls[0].pos = vec2(379., 310.);
    w.solo.game = Some(Game::Push);
    w.mind.plan = PlayPlan::Playing;
    w.which = 0;
    w.dir = vec2(1., 0.);
    w.yaw = std::f32::consts::FRAC_PI_2;
    w.destination = vec2(750., 310.);
    w.enter(Phase::Carry);
    p.last_ground = Some(vec2(342., 318.));
    p
}

#[test]
fn a_push_releases_at_chalk_then_scoops_only_if_the_ball_stays_close() {
    for (inertia, expected) in [(0.3, true), (2., false)] {
        let mut p = pushing(inertia);
        p.chalk.command(crate::controls::CHALK);
        p.chalk.input(vec2(530., 0.), 1);
        p.chalk.input(vec2(530., 640.), 3);
        p.chalk.command(crate::controls::CHALK);
        let mut release = None;
        let mut far = 0f32;
        let mut hooks = 0;
        for _ in 0..400 {
            let old = p.toys.phase;
            p.sample(scene());
            let w = &p.toys;
            let b = &w.balls[0];
            if w.phase == Phase::Release && old == Phase::Carry {
                assert!(b.velocity.x > 90.);
                release = Some(b.pos);
            }
            if w.phase == Phase::Hook && old != Phase::Hook {
                hooks += 1
            }
            assert!(p.last_ground.unwrap().x < 506.);
            far = far.max(b.pos.x);
            if w.phase == Phase::Rest {
                break;
            }
        }
        let at = release.expect("paws must come off the moving ball");
        assert!(far > at.x + 12.);
        assert_eq!(
            hooks,
            usize::from(expected),
            "inertia {inertia} max {far} final {:?}",
            p.toys.balls[0].pos
        );
        if expected {
            assert!(p.toys.balls[0].pos.x < 490.);
        }
    }
}

#[test]
fn curved_releases_use_the_last_rolling_tangent_at_different_refresh_rates() {
    for hz in [30., 60., 120.] {
        for route in 1..=3 {
            let mut p = pushing(1.);
            let s = &mut p.scene.motion.settings;
            s.toy_push_loop = true;
            s.toy_push_seconds = 3.;
            s.toy_push_forever = false;
            s.toy_push_route = route;
            s.toy_reverse_chance = 100.;
            let mut released = false;
            let i = Input {
                dt: 1. / hz,
                ..scene()
            };
            for _ in 0..(hz as usize * 5) {
                let prev = p.toys.balls[0].pos;
                p.sample(i);
                if p.toys.phase != Phase::Release {
                    continue;
                }
                let b = &p.toys.balls[0];
                let velocity = b.velocity;
                let at = b.pos;
                let actual = (at - prev) * hz;
                assert!(
                    velocity.length() > 15.,
                    "route {route} {hz} Hz {actual:?} -> {velocity:?}"
                );
                assert!(velocity.normalize_or_zero().dot(actual.normalize_or_zero()) > 0.94);
                assert!((actual.length() - velocity.length()).abs() < 4.);
                p.sample(i);
                let b = &p.toys.balls[0];
                assert!((b.pos - at).dot(velocity) > 0. && b.velocity.length() < velocity.length());
                released = true;
                break;
            }
            assert!(released, "route={route}, hz={hz}");
        }
    }
}

#[test]
fn a_random_end_of_leg_continues_at_the_exit_speed() {
    let mut p = pushing(1.);
    let cfg = &mut p.scene.motion.settings;
    cfg.toy_push_loop = true;
    cfg.toy_push_seconds = 20.;
    cfg.toy_random = true;
    cfg.toy_varied_duration = true;
    cfg.toy_varied_routes = false;
    cfg.toy_push_route = 2;
    cfg.toy_reverse_chance = 0.;
    cfg.toy_quit_chance = 0.;
    for _ in 0..720 {
        if p.toys.age > 1.3 && p.toys.solo.rally.release_at_end.is_none() {
            p.toys.random = 1;
        }
        p.sample(scene());
        if p.toys.phase == Phase::Release {
            let b = &p.toys.balls[0];
            let (v, at) = (b.velocity, b.pos);
            assert!(v.length() > 50. && p.toys.solo.rally.needs_leg());
            for _ in 0..12 {
                p.sample(scene());
            }
            assert!((p.toys.balls[0].pos - at).dot(v.normalize_or_zero()) > 10.);
            return;
        }
    }
    panic!("unexpected endless push");
}
