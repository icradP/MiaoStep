// SPDX-License-Identifier: AGPL-3.0-only
//! The panel's little theatre shares the real rig, materials and effects.
//! Its clock and camera never mutate the desktop pet or workshop session.
use super::{Cat, Renderer, Style, premul_bgra_to_straight_rgba};
use crate::{
    fx,
    motion::{Effects, Rotation},
    pose::{self, vec2, vec3},
    raster::smooth,
};
use std::f32::consts::TAU;

pub(super) const SIZE: usize = 448;
const ICON: usize = 160;

pub(super) fn frame(
    renderer: &mut Renderer,
    cat: &Cat,
    settings: &crate::settings::Settings,
    action: &str,
    tick: i32,
    x: i32,
    y: i32,
    small: bool,
) -> Option<Vec<u8>> {
    let n = if small { ICON } else { SIZE };
    // Match the 3.5-second resting loop in the settings window. Its last
    // frame must flow back into the first without a jump in head or tail.
    let period = if action == "sit" { 210 } else { 36000 };
    let t = tick.rem_euclid(period) as f32 / 60.;
    if let Some(toy) = action.strip_prefix("toy-") {
        renderer.ball = None;
        renderer.signature = 0.;
        renderer.meow = 0.;
        renderer.dizzy = 0.;
        let pixels = crate::desktop::showcase::frame(renderer, cat, settings, toy, t, n)?;
        let mut rgba = vec![0; n * n * 4];
        premul_bgra_to_straight_rgba(&pixels, &mut rgba);
        return Some(rgba);
    }
    let aim = vec2(
        x.clamp(-100, 100) as f32 / 100.,
        y.clamp(-100, 100) as f32 / 100.,
    );
    let mut fx = Effects::default();
    let mut yaw = 0.;
    let mut spin = 0.;
    let mut signature = 0.;
    let mut ball = None;
    let mut pose = match action {
        "sit" | "portrait" => {
            let mut p = if cat.style == Style::Columbia {
                signature = 1.;
                crate::columbia::sit(1.5, t)
            } else {
                pose::sit(1.)
            };
            if action == "sit" {
                let phase = TAU * t / 3.5;
                yaw = -0.35;
                p.head_yaw += 0.64 + 0.54 * aim.x;
                p.head_pitch += -0.17 + 0.20 * aim.y;
                p.head_roll += 0.072 + 0.035 * phase.sin();
                p.head.y += 0.8 * phase.sin();
                p.look = vec2(0.38 + 0.55 * aim.x, -0.31 + 0.56 * aim.y);
                p.eye_open *= smooth((t - 3.).abs() / 0.105);
                p.ear_pitch[0] += 0.25 * smooth(1. - (t - 2.37).abs() / 0.17);
                if cat.style != Style::Columbia {
                    p.tail_side = 1.04;
                    p.tail_curl_side = 1.24 + 0.21 * phase.sin();
                    p.tail_lift = -0.37;
                    p.tail_curl_up = 0.57 + 0.12 * phase.cos();
                }
            }
            p
        }
        "move" => {
            yaw = -0.88;
            pose::walk((t * 1.65).fract(), 1.)
        }
        "tap" => {
            yaw = -0.42;
            let phase = (t / 0.62).min(1.);
            let mut p = pose::paw_slap(1, phase, vec3(-11., 0., 38.));
            let lift = smooth(phase / 0.19) * smooth((0.46 - phase) / 0.18);
            p.paws[0] = p.paws[0].lerp(vec3(32., 40., 26.), lift);
            p.head_roll += 0.18 * lift;
            p
        }
        "roll" => {
            yaw = -0.20;
            spin = TAU * t / 1.05;
            ball = Some(Rotation::from_vector(vec3(0.33, 0.20, -0.92) * spin));
            pose::ball()
        }
        "shake" => {
            yaw = -0.57;
            fx.dizzy = 1.;
            pose::fallen(|f| f * t)
        }
        "sleep" => {
            yaw = -0.48;
            fx.sleep = 1.;
            let mut p = pose::sleep(1.);
            p.chest.y += 0.9 * (t * 2.2).sin();
            p
        }
        "meow" => {
            yaw = -0.19;
            fx.meow = 0.8 + 0.2 * (t * 7.).sin();
            let mut p = pose::sit(1.);
            p.head_pitch -= 0.14;
            p.head.y += 1.8 * (t * 6.).sin();
            p.eye_happy = 0.85;
            p
        }
        _ => return None,
    };
    // Keep the cast shadow on the coloured mat rather than baking in
    // the gallery's rectangular backdrop.
    pose.shadow_alpha *= 0.66;
    renderer.ball = ball;
    renderer.signature = signature;
    renderer.meow = fx.meow;
    renderer.dizzy = fx.dizzy;
    let mut pixels = renderer.draw(cat, &pose, yaw, spin, t, n, false, false);
    if matches!(action, "shake" | "sleep" | "meow") {
        let head = fx::Head::new(renderer.head_pos, cat, &pose, yaw);
        fx::decorate(&mut pixels, n, head, t, fx, "mewo", false);
    }
    let mut rgba = vec![0; n * n * 4];
    premul_bgra_to_straight_rgba(&pixels, &mut rgba);
    Some(rgba)
}
