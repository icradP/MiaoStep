// SPDX-License-Identifier: AGPL-3.0-only
//! Seekable toy demonstrations. Thumbnails and the 60 Hz player request
//! arbitrary frames, so travel, paw contact and spin share a single clock.
use super::*;
use crate::{cat::Cat, desktop::pounce::Pounce, pose, yarn};
use std::f32::consts::PI;

fn place(dst: &mut [u32], n: usize, src: &[u32], side: usize, at: Vec2) {
    let x = at.x.round() as isize;
    let y = at.y.round() as isize;
    let first = (-x).max(0) as usize;
    let last = (n as isize - x).clamp(0, side as isize) as usize;
    if first >= last {
        return;
    }
    for (row, line) in src.chunks_exact(side).enumerate() {
        let dy = y + row as isize;
        if !(0..n as isize).contains(&dy) {
            continue;
        }
        let start = dy as usize * n + (x + first as isize) as usize;
        for (out, &px) in dst[start..].iter_mut().zip(&line[first..last]) {
            if px != 0 {
                *out = yarn::over(px, *out);
            }
        }
    }
}

// All positions below are in the rig's native 190-point coordinates.
pub(crate) fn frame(
    renderer: &mut Renderer,
    cat: &Cat,
    cfg: &Settings,
    action: &str,
    t: f32,
    n: usize,
) -> Option<Vec<u32>> {
    // Leave room around the rig for an extended tail or an airborne ear.
    // Anchor the smaller camera at the same point on the stage mat.
    let attack = matches!(action, "pounce" | "hug");
    let scale = if cfg.toy_size > 34. || action == "pounce" {
        70
    } else {
        81
    };
    let side = (n * scale / 100).max(1);
    let density = side as f32 / 190.;
    let foot = vec2(95., 126.);
    let origin = foot * ((n - side) as f32 / 190.);
    let radius = 190. * cfg.toy_size / 200.;
    let mut yaw = -1.35;
    let mut paws = 3;
    let mut reach = 0.;
    let mut hug = 0.;
    let mut tilt = Vec2::ZERO;
    let mut pin = false;
    let mut leap = 0.;
    let mut height = 0.;
    let (feet, center, travel, mut pose) = match action {
        "push" => {
            let u = smooth((t - 0.22) / 1.35);
            let feet = vec2(127. - 56. * u, 126.);
            let coast = 10. * (1. - (-4. * (t - 1.53).max(0.)).exp());
            let ball = feet - yarn::stance(yaw, radius, 190., 0.) - vec2(coast, 0.);
            reach = smooth(t / 0.2) * smooth((1.76 - t) / 0.24);
            let walking = smooth(t / 0.28) * smooth((1.64 - t) / 0.28);
            let p = pose::stand().lerp(&pose::walk((2. * u).fract(), 0.78), walking);
            (feet, ball, vec2(-56. * u - coast, 0.), p)
        }
        "bat" => {
            yaw = -0.95;
            paws = 1;
            let u = (t / 0.87).min(1.);
            let d = 39. * (1. - (-3.6 * (t - 0.35).max(0.)).exp());
            reach = smooth((u - 0.20) / 0.18) * smooth((0.63 - u) / 0.23);
            let mut p = pose::paw_slap(paws, u, vec3(-10., 0., 38.));
            p.head_yaw -= 0.38 * smooth(d / 35.);
            (
                vec2(121., 126.),
                vec2(85. - d, 125. + d * 0.12),
                vec2(-d, d * 0.12),
                p,
            )
        }
        "chase" => {
            yaw = 1.47;
            let u = smooth((t - 0.22) / 1.33);
            let d = 52. * smooth(t / 1.43);
            let running = smooth(t / 0.4) * smooth((1.73 - t) / 0.44);
            let mut p = pose::stand().lerp(&pose::gallop((u * 2.6).fract(), 0.86), running);
            p.head_pitch += 0.21;
            p.tail_lift += 0.40 * running;
            (
                vec2(80. + 32. * u, 126.),
                vec2(106. + d, 118.),
                vec2(d, 0.),
                p,
            )
        }
        "pounce" | "hug" => {
            let pounce = action == "pounce";
            let hit = if pounce { 0.74 } else { 0.26 };
            let impact = Rig::new(cat, 32.).grip(radius, 190.);
            pin = impact == Landing::Pin;
            let release = hit + if pin { 0.72 } else { HOLD_TIME };
            let age = (t - hit).max(0.);
            let u = ((t - 0.22) / 0.52).clamp(0., 1.);
            let mut p = pose::stand();
            if pounce {
                leap = 4. * u * (1. - u);
                p = p.lerp(&pose::hop(0.76 + 0.92 * u, 1., true), leap);
                let load = smooth(t / 0.16) * smooth((0.29 - t) / 0.1);
                p.head.y -= 10. * load;
                p.chest.y -= 7. * load;
                p.pelvis.y -= 4. * load;
            }
            let x = if impact == Landing::Deflect {
                111.
            } else {
                94.
            };
            let start = vec2(x, 126. - radius * GROUND_HEIGHT);
            let landing = if pin {
                start + pin_placement(yaw, radius, 190.).0
            } else {
                vec2(x + 17. + 0.48 * radius, 126.)
            };
            let launch = if pounce { 30. * (1. - smooth(u)) } else { 0. };
            let forward = vec2(yaw.sin(), yaw.cos() * GROUND_Y).normalize_or_zero();
            let distance = if impact == Landing::Deflect {
                height = flight_height(age, 35. + radius);
                reach = smooth((t - hit + 0.17) / 0.17) * smooth((0.23 - age) / 0.23);
                68. * (1. - (-4.1 * age).exp())
            } else if pin {
                reach = smooth((t - hit + 0.19) / 0.19) * smooth((release + 0.19 - t) / 0.20);
                0.
            } else {
                tilt = forward * hug_tilt(age);
                reach = smooth((t - hit + 0.19) / 0.19) * smooth((release + 0.19 - t) / 0.20);
                hug = smooth((t - hit + 0.19) / 0.19) * smooth((release - t) / DISMOUNT);
                landing_slide(age, 190.)
            };
            let travel = if impact == Landing::Hug {
                tilt * radius
            } else {
                forward * distance
            };
            let center = start + forward * distance;
            let at = if impact == Landing::Hug {
                let belly = floor(start, radius);
                let planted = if pounce {
                    (landing - forward * 30.).lerp(belly, Pounce::travel(u))
                } else {
                    landing.lerp(belly, smooth(t / hit))
                };
                // Step back to the paw stance at the new ball position.
                // The vertical radius is already part of the floor point.
                let load = smooth((release - t) / DISMOUNT);
                landing.lerp(planted, load) + forward * distance
            } else {
                landing - forward * launch
            };
            (at, center, travel, p)
        }
        "toss" => {
            yaw = -0.82;
            let age = (t - 0.25).max(0.);
            let u = (age / 0.89).min(1.);
            let bounce = ((age - 0.89) / 0.45).clamp(0., 1.);
            height = 4. * (u * (1. - u) * 78. + bounce * (1. - bounce) * 20.);
            let mut p = pose::sit(1.);
            let raised = smooth(t / 0.21) * smooth((0.73 - t) / 0.34);
            p.paws[0] = p.paws[0].lerp(vec3(-12., 44., 39.), raised);
            p.head_pitch -= height / 123.;
            p.head_yaw -= 0.28;
            p.look.y = -height / 80.;
            let d = 25. * u + 13. * bounce;
            (vec2(119., 126.), vec2(83. - d, 119.), vec2(-d, 42. * u), p)
        }
        _ => return None,
    };
    let mut model = cfg.toy_design();
    model.tail = false;
    let mut art = Pointer::default();
    art.set_model(&model);
    art.roll(travel * density, radius * density);
    let mut out = vec![0; n * n];
    // Ball height never displaces the contact shadow on the mat.
    crate::fx::ground_contact(
        &mut out,
        n,
        origin + (center + vec2(0., radius * crate::motion::GROUND_HEIGHT)) * density,
        radius * density,
        0.55 / (1. + height / radius),
    );
    art.simulate_thread(
        &model,
        0.,
        center,
        radius,
        height,
        Vec2::ZERO,
        Vec2::splat(n as f32),
        &[],
    );
    art.raster_on_floor(&model, radius * density, Some(0.));
    let light = crate::desktop::light::Light::preview(cfg);
    light.paint(&mut out, n, |_, _| Vec2::ZERO);
    art.illuminate(light, 1., radius * density);
    let ball_origin =
        origin + (center - vec2(0., height)) * density - Vec2::splat(art.side as f32 * 0.5);
    place(&mut out, n, art.displayed(), art.side, ball_origin);
    let grip = Action {
        ground: feet,
        look: center,
        contact: center - vec2(0., height),
        yaw,
        radius,
        pose: reach,
        gaze: None,
        bubble: 0.,
        paw_mask: paws,
        hug,
        pin,
        tilt,
    };
    pose.shadow_alpha *= 0.66;
    pose.tail_side += 0.14 * (t * PI * 2.).sin();
    grip.paint(&mut pose, renderer, foot, density, cat);
    renderer.flight = leap;
    renderer.lift = 22. * leap;
    // Keep the galloping tail and the top of a leap inside the rig's
    // own raster as well. Undo this framing when placing the sprite.
    let padding = match action {
        "chase" => vec2(20., 0.),
        "pounce" => vec2(-6., 22.) * leap,
        _ => Vec2::ZERO,
    } * density;
    renderer.subpixel = padding;
    if let Some(strike) = &mut renderer.strike {
        strike.target += padding;
    }
    let cat_origin = origin + (feet - foot) * density - padding;
    let mut pixels = renderer.draw(cat, &pose, yaw, 0., t, side, attack, false);
    if attack {
        renderer.toy_floor(&mut pixels, side);
    }
    renderer.illuminate(&mut pixels, side, light);
    depth::Layer {
        art: &art,
        model: &model,
        offset: vec2(
            ball_origin.x.round() - cat_origin.x.round(),
            ball_origin.y.round() - cat_origin.y.round(),
        ),
        radius: radius * density,
        lift: height * density,
        visible: hug,
        foreground: 0.,
        action: Some(grip),
    }
    .apply(&mut pixels, &mut [], side, renderer, 100);
    renderer.flight = 0.;
    renderer.lift = 0.;
    renderer.drag_view = 0.;
    renderer.paw_support = 0.;
    renderer.strike = None;
    place(&mut out, n, &pixels, side, cat_origin);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_stays_above_the_ball_as_the_sway_settles() {
        let mut renderer = Renderer::live_preview();
        let cat = crate::cat::parse(include_str!("../../../cats/01-Black.json")).unwrap();
        let cfg = Settings::desktop();
        // Coordinates in the rig exclude the translation on the mat.
        let mut head = |t| {
            frame(&mut renderer, &cat, &cfg, "hug", t, 380).unwrap();
            renderer.head_pos
        };
        let level = head(0.26 + SETTLE);
        let mut peaks = [0_f32; 3];
        for i in 1..=80 {
            let t = i as f32 / 60.;
            let (x, y) = head(0.26 + SETTLE + t);
            assert!(x < 140. && y < 180., "head at {t}: {x} {y}");
            let slot = (t / 0.4) as usize;
            if slot < 3 {
                peaks[slot] = peaks[slot].max((y - level.1).abs());
            }
        }
        assert!(
            peaks[0] > peaks[1] && peaks[1] > peaks[2] && peaks[2] > 1.,
            "{peaks:?}"
        );
    }

    #[test]
    fn the_held_pose_keeps_the_tail_up_and_the_eyes_on_the_visible_ball() {
        // Check the spine in rig coordinates. Ears and hair can be the
        // topmost pixels of the silhouette, especially over a small toy.
        const N: usize = 380;
        let mut renderer = Renderer::live_preview();
        for json in [
            include_str!("../../../cats/01-Black.json"),
            include_str!("../../../cats/02-Columbia.json"),
            include_str!("../../../cats/03-Sesame.json"),
        ] {
            let cat = crate::cat::parse(json).unwrap();
            let mut cfg = Settings::desktop();
            cfg.toy_size = 18.;
            let contact = vec2(95., 126. - 17.1 * GROUND_HEIGHT);
            let action = Action {
                ground: vec2(95., 126.),
                look: contact,
                contact,
                yaw: -1.35,
                radius: 17.1,
                pose: 1.,
                gaze: None,
                bubble: 0.,
                paw_mask: 3,
                hug: 1.,
                tilt: Vec2::ZERO,
                pin: false,
            };
            let mut pose = pose::stand();
            action.paint(&mut pose, &mut renderer, action.ground, 1., &cat);
            assert!(pose.spine_arch > 6. && pose.tail_lift > 0.3);
            assert!(pose.eye_open > 0.8 && pose.eye_happy < 0.2);
            assert!(pose.look.y < -1. && pose.head_pitch > 0.3);
            let mut render = |style| {
                cfg.toy_style = Some(style);
                frame(&mut renderer, &cat, &cfg, "hug", 0.26 + SETTLE, N).unwrap()
            };
            let a = render(Style::Star);
            let b = render(Style::Tennis);
            // Changing only the ball skin isolates the part in view.
            let count = a
                .iter()
                .zip(&b)
                .filter(|(left, right)| left != right)
                .count();
            let radius = (cfg.toy_size * (N * 81 / 100) as f32 / 200.).round() as usize;
            let area = PI * (radius * radius) as f32;
            let visible = count as f32 / area;
            assert!((0.16..0.86).contains(&visible), "visible {visible}");
        }
    }
}
