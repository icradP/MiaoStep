// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

#[test]
fn event_bubbles_decorate_without_moving_the_hotspot_or_mimicking_volume() {
    let mut base = Scene::new();
    let mut custom = Scene::new();
    custom.motion.settings.bubble = false;
    custom.motion.settings.say_click = "你好喵！".into();
    let mut decorated = 0;
    for i in 0..110 {
        let down = u8::from(i == 2);
        let a = base.frame(1. / 60., 0., 0., down, 0, 152);
        let b = custom.frame(1. / 60., 0., 0., down, 0, 152);
        assert_eq!(base.hot, custom.hot);
        assert_eq!(custom.motion.effects.meow, 0.);
        assert_eq!(base.motion.rest_seconds(), custom.motion.rest_seconds());
        if a != b {
            decorated += 1;
            assert!((2..77).contains(&i));
        }
    }
    assert!(decorated > 40);
}

#[test]
fn rest_views_and_occlusion() {
    let mut r = Renderer::new();
    let c = Cat::default();
    let mut p = pose::stand();
    p.tail_side = 0.48;
    let mut stats = Vec::new();
    for yaw in [0., -FRAC_PI_2, PI] {
        let image = r.draw(&c, &p, yaw, 0., 1., 320, false, false);
        let mut min = 320;
        let mut max = 0;
        let mut gold = 0;
        for (i, &pixel) in image.iter().enumerate() {
            if pixel >> 24 > 245 && (pixel & 255) < 60 {
                min = min.min(i % 320);
                max = max.max(i % 320);
            }
            if pixel >> 24 > 245 && (pixel >> 16) & 255 > 175 && (pixel & 255) < 94 {
                gold += 1
            }
        }
        stats.push((max - min + 1, gold));
    }
    assert!((80..=89).contains(&stats[0].0), "{stats:?}");
    assert!((149..=181).contains(&stats[1].0), "{stats:?}");
    assert!(
        stats[0].1 > stats[1].1 * 3 && stats[1].1 > 5 && stats[2].1 == 0,
        "{stats:?}"
    );
}
#[test]
fn all_characters_are_distinct_without_color() {
    let (cats, errors) = cat::load(Path::new("cats"));
    assert!(errors.is_empty(), "{errors:?}");
    assert!(cats.len() >= 3);
    let mut r = Renderer::new();
    let frames: Vec<_> = cats
        .iter()
        .map(|c| r.draw(c, &pose::stand(), 0.55, 0., 0., 132, true, false))
        .collect();
    for v in frames[1..].iter() {
        let diff = frames[0]
            .iter()
            .zip(v)
            .filter(|(a, b)| (**a >> 24 > 127) != (**b >> 24 > 127))
            .count();
        assert!(diff > 180, "changed silhouette pixels {diff}");
    }
}
#[test]
fn native_bounds_hotspot_and_premultiplied_color() {
    let mut r = Renderer::new();
    let n = 96;
    for c in cat::load(Path::new("cats")).0 {
        for i in 0..48 {
            let t = i as f32 / 48.;
            let yaw = TAU * t;
            let phase = (t * 5.).fract();
            let p = match i % 4 {
                0 => pose::stand(),
                1 => pose::walk(phase, 1.),
                2 => pose::gallop(phase, 1.),
                _ => pose::sit(1.),
            };
            let f = r.draw(&c, &p, yaw, 0., t * 8., n, true, true);
            let (x, y) = hotspot(n, yaw);
            let pt = f[y as usize * n + x as usize];
            assert_eq!(pt, 0xffe9b637);
            for (j, q) in f.iter().enumerate() {
                let a = q >> 24;
                if j % n == 0 || j % n == n - 1 || j / n == 0 || j / n == n - 1 {
                    assert!(a < 40, "clipped character {} on {i}, pixel {j}", c.name);
                }
                assert!(a >= ((q >> 16) & 255) && a >= ((q >> 8) & 255) && a >= (q & 255));
            }
        }
    }
}
#[test]
fn motion_to_pointer() {
    let mut scene = Scene::new();
    let start = std::time::Instant::now();
    for i in 0..120 {
        let t = i as f32 * TAU / 120.;
        scene.select(i / 40);
        let pix = scene.frame(
            1. / 60.,
            t.cos() * 9.,
            t.sin() * 7.,
            if i == 50 { 1 } else { 0 },
            if i == 72 { -120 } else { 0 },
            132,
        );
        assert_eq!(pix.len(), 132 * 132);
        assert!(scene.hot.0 < 132 && scene.hot.1 < 132);
        assert!(pix.iter().any(|x| x >> 24 > 200));
    }
    println!("132px, 120 frames: {:?}", start.elapsed());
}
#[test]
fn default_skin_is_resolved_by_name_even_after_an_import_sorts_first() {
    let mut scene = crate::Scene::new();
    let first = crate::cat::Cat {
        name: "00 自定义".into(),
        ..Default::default()
    };
    let black = crate::cat::parse(include_str!("../cats/01-Black.json")).unwrap();
    scene.cats = vec![first, black];
    scene.select_configured();
    assert_eq!(scene.current(), 1);
    scene.motion.settings.skin = "已移除".into();
    scene.select_configured();
    assert_eq!(scene.current(), 1);
    assert_eq!(scene.motion.settings.skin, scene.cats[1].name);
}

#[test]
fn reapplying_a_profile_rereads_its_same_named_skin_and_keeps_other_settings() {
    let folder = std::env::temp_dir().join(format!("MiaoStep-skin-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let skin = folder.join("50-大橘🐾.json");
    let profile = settings::Settings {
        skin: "大橘🐾".into(),
        fps: 75,
        say_text: "划词啦".into(),
        ..Default::default()
    };
    let save = |color: &str| {
        std::fs::write(&skin, format!(r##"{{"name":"大橘🐾","fur":"#{color}"}}"##)).unwrap();
    };
    save("778899");
    let mut scene = Scene::new();
    scene.cats = vec![Cat::default(), cat::read(&skin).unwrap()];
    scene.apply_settings(profile.clone());
    assert_eq!(scene.current(), 1);
    save("ee9933");
    scene.apply_settings(profile.clone());
    let updated = scene.cats[scene.current()].fur;
    // If an editor is part-way through a save, retain the last good skin.
    std::fs::write(&skin, "{").unwrap();
    scene.apply_settings(profile.clone());
    let retained = scene.cats[scene.current()].fur;
    save("123456");
    scene.apply_settings(profile.clone());
    std::fs::remove_file(&skin).unwrap();
    std::fs::remove_dir(&folder).unwrap();
    assert_eq!(updated, cat::Ink(0xee9933));
    assert_eq!(retained, updated);
    assert_eq!(scene.cats[scene.current()].fur, cat::Ink(0x123456));
    assert_eq!(scene.motion.settings, profile);
    assert_eq!(scene.current(), 1);
}
