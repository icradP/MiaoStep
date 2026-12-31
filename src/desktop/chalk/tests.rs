// SPDX-License-Identifier: AGPL-3.0-only
use super::super::{Input, Pet};
use super::*;
use controls::{CHALK, CLEAR_CHALK, UNDO_CHALK};

fn at(p: Vec2) -> Input {
    Input {
        dt: 1. / 60.,
        x: p.x,
        y: p.y,
        left: p.x,
        top: p.y,
        right: 1024. - p.x,
        bottom: 720. - p.y,
        scale: 1.,
        points: 112.,
        paint: 1,
        ..Default::default()
    }
}
fn line(c: &mut Chalk, pts: &[Vec2]) {
    if !c.active {
        c.command(CHALK);
    }
    c.input(pts[0], 1);
    for &p in &pts[1..] {
        c.input(p, 2);
    }
    c.input(*pts.last().unwrap(), 3);
}

fn enclosure(c: &mut Chalk) {
    line(c, &[vec2(260., 160.), vec2(660., 160.), vec2(660., 490.)]);
    line(c, &[vec2(657., 489.), vec2(260., 490.), vec2(260., 165.)]);
    c.command(CHALK);
}

#[test]
fn multi_stroke_closure_blocks_from_either_side_and_undo_opens_the_gap() {
    let inside = vec2(470., 310.);
    let outside = vec2(115., 310.);
    let i = at(inside);
    let mut c = Chalk::default();
    enclosure(&mut c);
    assert_eq!(c.lines.last().unwrap().b, vec2(260., 160.));
    let ink = c.barrier(i, true);
    for (a, b) in [(inside, outside), (outside, inside)] {
        assert!(!ink.clear(a, b));
        assert!(ink.waypoint(a, b, |_| true).is_none());
        assert!(c.barrier(i, false).clear(a, b));
        let stop = ink.limit(a, b);
        assert!((stop.x - 260.).abs() >= i.points * 0.18);
        assert!(ink.clear(stop, a));
    }
    c.command(UNDO_CHALK);
    assert!(c.barrier(i, true).clear(inside, outside));
    assert!(!c.barrier(i, true).clear(inside, vec2(800., 310.)));
    c.command(CLEAR_CHALK);
    assert!(c.tiles.is_empty() && c.lines.is_empty() && !c.active);
}

#[test]
fn capsule_sweep_prevents_tunneling_in_both_directions_including_diagonals() {
    let o = vec2(-23., -102.);
    for k in 0..24 {
        let a = std::f32::consts::TAU * k as f32 / 24.;
        let normal = vec2(a.sin(), a.cos());
        let side = vec2(-normal.y, normal.x);
        let mut draw = Chalk::default();
        line(
            &mut draw,
            &[o - project(side) * 170., o + project(side) * 170.],
        );
        let ink = draw.barrier(at(o), true);
        let from = o + project(normal) * 175.;
        let to = o - project(normal) * 3800.;
        let new = ink.limit(from, to);
        let d = desk(new - o).dot(normal);
        assert!((24.5..25.).contains(&d), "angle {a}: {d}");
        assert!(ink.clear(new, from));
        assert_eq!(ink.limit(from, from), from);
        assert!(!ink.clear(to, from));
    }
}

#[test]
fn walk_around_an_open_tip_without_crossing_or_oscillating() {
    let mut c = Chalk::default();
    line(&mut c, &[vec2(500., 240.), vec2(500., 505.)]);
    let mut p = vec2(320., 285.);
    let to = vec2(710., 285.);
    let ink = c.barrier(at(p), true);
    let mut bent = false;
    for _ in 0..180 {
        let via = ink
            .waypoint(p, to, |v| {
                v.y > 80. && v.y < 640. && v.x > 60. && v.x < 960.
            })
            .unwrap();
        let next = p + (via - p).normalize_or_zero() * (via - p).length().min(4.);
        assert!(ink.clear(p, next));
        bent |= next.y < 240.;
        p = next;
        if (p - to).length() < 0.01 {
            break;
        }
    }
    assert!(bent && (p - to).length() < 0.01, "{p:?}");
}

#[test]
fn a_live_line_moves_idle_feet_gently_and_writing_never_clicks_the_cat() {
    let start = vec2(452., 330.);
    let mut pet = idle(start);
    let old = pet.last_ground.unwrap();
    let c = &mut pet.chalk;
    c.command(CHALK);
    c.input(old + vec2(5., -80.), 1);
    c.input(old + vec2(5., 80.), 2);
    for _ in 0..50 {
        let prev = pet.last_ground.unwrap();
        pet.sample(Input {
            buttons: 1,
            ..at(old - vec2(0., 16.))
        });
        let now = pet.last_ground.unwrap();
        assert!(!pet.pickup.active() && pet.parked_press.is_none());
        assert!(now.x <= old.x && (now - prev).length() < 3.);
    }
    assert!(pet.last_ground.unwrap().x < old.x - 18.);
}

fn idle(start: Vec2) -> Pet {
    let mut p = Pet::new();
    let s = &mut p.scene.motion.settings;
    s.follow_enabled = false;
    s.roam_enabled = false;
    s.toys_enabled = false;
    s.pickup = true;
    p.sync_tracking();
    p.last_ground = Some(start);
    for _ in 0..12 {
        p.sample(at(start));
    }
    p
}

#[test]
fn pickup_reanchors_outside_then_only_follow_can_walk_back_through() {
    let mut p = idle(vec2(455., 320.));
    enclosure(&mut p.chalk);
    let head = p.scene.render.head_pos;
    let press = p.last_ground.unwrap() + vec2(head.0, head.1) - vec2(95., 126.) * (112. / 190.);
    assert_eq!(p.parked_hit(press), 1);
    for _ in 0..30 {
        p.sample(Input {
            buttons: 1,
            ..at(press)
        });
    }
    assert!(p.pickup.active());
    let away = vec2(860., 320.);
    for t in 0..90 {
        p.sample(Input {
            buttons: u8::from(t < 30),
            ..at(away)
        });
    }
    assert!(!p.pickup.active());
    let out = p.last_ground.unwrap();
    assert!(out.x > 700.);
    let center = vec2(395., 320.);
    assert!(!p.chalk.barrier(at(center), true).clear(out, center));
    p.scene.motion.settings.follow_enabled = true;
    for _ in 0..140 {
        p.sample(at(center));
    }
    assert!((260. ..660.).contains(&p.last_ground.unwrap().x));
    p.scene.motion.settings.follow_enabled = false;
    for _ in 0..12 {
        p.sample(at(away));
    }
    assert!((260. ..660.).contains(&p.last_ground.unwrap().x));
    assert!(!p.chalk.tiles.is_empty());
}

#[test]
fn brush_is_foreshortened_and_ink_spans_negative_desktop_coordinates() {
    let mut c = Chalk::default();
    c.command(CHALK);
    let mut poses = std::collections::BTreeSet::new();
    for n in 0..8 {
        let a = std::f32::consts::FRAC_PI_4 * n as f32;
        c.input(Vec2::ZERO, 0);
        c.input(vec2(a.cos(), a.sin()) * 120., 0);
        let mut sum = (0i64, 0i64);
        for (i, p) in c.pen.iter().enumerate() {
            if *p >> 24 > 180 {
                sum.0 += (i % PEN) as i64;
                sum.1 += (i / PEN) as i64;
            }
        }
        poses.insert(sum);
    }
    assert_eq!(poses.len(), 8);
    line(&mut c, &[vec2(-400., -19.), vec2(390., -19.)]);
    assert!(c.tiles.keys().any(|&(x, y)| x < 0 && y < 0));
    assert!(c.tiles.keys().any(|&(x, y)| x > 0 && y < 0));
    let first = c
        .tiles
        .iter()
        .map(|(k, t)| (*k, t.pixels.clone()))
        .collect::<BTreeMap<_, _>>();
    line(&mut c, &[vec2(85., -165.), vec2(85., 90.)]);
    c.command(UNDO_CHALK);
    assert_eq!(first.len(), c.tiles.len());
    for (k, tile) in first {
        assert_eq!(tile, c.tiles[&k].pixels);
    }
}

#[test]
fn toy_on_other_side_cannot_pull_a_cat_through_a_closed_line() {
    for mode in 0..3 {
        let start = vec2(410., 300.);
        let mut p = idle(start);
        enclosure(&mut p.chalk);
        let cfg = &mut p.scene.motion.settings;
        cfg.toys_enabled = true;
        cfg.toy_random = false;
        cfg.toy_count = 1;
        cfg.toy_interest = 0.;
        cfg.toy_autoplay = true;
        cfg.run = mode == 0;
        cfg.portal = mode == 1;
        cfg.dash = mode == 2;
        cfg.portal_min = 80.;
        cfg.toy_hunt_rounds = 1;
        cfg.roam_enabled = true;
        cfg.roam_interval = 1.;
        p.sync_tracking();
        let i = at(vec2(85., 360.));
        p.sample(i);
        let target = vec2(833., 300.);
        p.toys.balls[0].pos = target;
        p.toys.request(crate::panel::ToyRequest::Hunt);
        for _ in 0..450 {
            p.sample(i);
            let v = p.last_ground.unwrap();
            assert!(
                v.x > 260. && v.x < 660. && v.y > 160. && v.y < 490.,
                "{mode} {v:?}"
            );
            assert_eq!(p.toys.balls[0].pos, target);
            assert!(p.portal_layer().is_none());
        }
    }
}

#[test]
fn ink_is_live_before_mouse_up_and_removing_it_restores_reachability() {
    let mut c = Chalk::default();
    c.command(CHALK);
    let a = vec2(-300., -270.);
    let b = vec2(430., -270.);
    let i = at(a);
    c.input(vec2(0., -720.), 1);
    c.input(vec2(0., -450.), 2);
    assert!(c.barrier(i, true).clear(a, b));
    c.input(vec2(0., -120.), 2);
    assert!(!c.barrier(i, true).clear(a, b));
    c.command(UNDO_CHALK);
    assert!(c.barrier(i, true).clear(a, b));
    c.input(vec2(0., 10.), 3);
    assert!(c.tiles.is_empty());
}

#[test]
fn an_in_progress_stroke_does_not_block_a_rolling_ball() {
    let mut p = idle(vec2(250., 300.));
    p.scene.motion.settings.toys_enabled = true;
    p.scene.motion.settings.toy_count = 1;
    p.scene.motion.settings.toy_autoplay = false;
    p.scene.motion.settings.toy_fetch = false;
    p.sync_tracking();
    let pos = vec2(465., 340.);
    p.sample(at(pos));
    p.toys.balls[0].pos = pos;
    p.sample(Input {
        buttons: 1,
        ..at(pos)
    });
    for dx in 1..=5 {
        p.sample(Input {
            buttons: 1,
            ..at(pos + vec2(12. * dx as f32, 0.))
        });
    }
    p.sample(at(pos + vec2(72., 0.)));
    line(&mut p.chalk, &[vec2(600., 100.), vec2(600., 600.)]);
    for _ in 0..36 {
        p.sample(at(pos));
    }
    assert!(p.toys.balls[0].pos.x > 630.);
}
