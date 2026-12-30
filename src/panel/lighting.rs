// SPDX-License-Identifier: AGPL-3.0-only
//! Render the selected skin and all ball materials on a transparent strip.
//! The editor and its colour picker always keep the original texture data.
use super::{Cat, Renderer, Settings, premul_bgra_to_straight_rgba, query_param};
use crate::{
    desktop::light::Light,
    pose,
    yarn::{self, Pointer, Style},
};

const WIDTH: usize = 800;
const HEIGHT: usize = 200;

fn place(canvas: &mut [u32], pixels: &[u32], side: usize, cx: i32, cy: i32) {
    for (index, &p) in pixels.iter().enumerate() {
        if p == 0 {
            continue;
        }
        let x = cx + (index % side) as i32 - (side / 2) as i32;
        let y = cy + (index / side) as i32 - (side / 2) as i32;
        if (0..WIDTH as i32).contains(&x) && (0..HEIGHT as i32).contains(&y) {
            let dst = &mut canvas[y as usize * WIDTH + x as usize];
            *dst = yarn::over(p, *dst);
        }
    }
}

pub(super) fn preview(cat: &Cat, cfg: &Settings, query: &str) -> Option<Vec<u8>> {
    let color = u32::from_str_radix(query_param(query, "color")?, 16).ok()?;
    let strength = query_param(query, "power")?.parse::<u8>().ok()?.min(100);
    let light = if strength == 0 {
        Light::default()
    } else if query_param(query, "live") == Some("1") && cfg.ambient_screen() {
        Light::preview(cfg).with_strength(strength)
    } else {
        Light::color(color, strength)
    };
    let mut pixels = vec![0; WIDTH * HEIGHT];
    let mut renderer = Renderer::live_preview();
    let mut sitting = pose::sit(-1.);
    sitting.head_yaw = 0.22;
    sitting.head_roll = 0.05;
    sitting.tail_curl_up = 0.45;
    let mut fur = renderer.draw(cat, &sitting, 0.35, 0., 0., 272, false, false);
    renderer.shade(&mut fur, (0, 0), |_, _| true);
    renderer.illuminate(&mut fur, 272, light);
    place(&mut pixels, &fur, 272, 155, 102);
    for (i, style) in [Style::Yarn, Style::Tennis, Style::Soccer, Style::Star]
        .into_iter()
        .enumerate()
    {
        let model = cfg.yarn_model.preset(style);
        let mut ball = Pointer::default();
        ball.set_model(&model);
        let r = 39.;
        if style == Style::Yarn && model.tail {
            // Lay the loose end on the floor between the cat and the toy.
            let center = pose::vec2(318., 115.);
            ball.roll(pose::vec2(110., -28.), r);
            for _ in 0..12 {
                ball.simulate_thread(
                    &model,
                    1. / 60.,
                    center,
                    r,
                    0.,
                    pose::Vec2::ZERO,
                    pose::vec2(WIDTH as f32, HEIGHT as f32),
                    &[],
                );
            }
        }
        ball.raster_on_floor(&model, r, Some(cfg.shadow_strength));
        ball.illuminate(light, 1., r);
        place(
            &mut pixels,
            ball.displayed(),
            ball.side,
            318 + 119 * i as i32,
            115,
        );
    }
    let mut rgba = vec![0; pixels.len() * 4];
    premul_bgra_to_straight_rgba(&pixels, &mut rgba);
    Some(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_relights_every_material_without_changing_the_profile_or_alpha() {
        let cfg = Settings::desktop();
        let before = cfg.clone();
        let cats =
            crate::cat::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("cats")).0;
        for cat in &cats {
            let raw = preview(cat, &cfg, "power=0&color=ffc386").unwrap();
            let lit = preview(cat, &cfg, "power=85&color=628aff").unwrap();
            assert_eq!(raw.len(), WIDTH * HEIGHT * 4);
            let mut changed = [0; 5];
            for (i, (a, b)) in raw.chunks_exact(4).zip(lit.chunks_exact(4)).enumerate() {
                assert_eq!(a[3], b[3]);
                let x = i % WIDTH;
                let part = if x < 260 { 0 } else { 1 + (x - 260) / 119 };
                if part < 5 && a != b {
                    changed[part] += 1;
                }
            }
            assert!(
                changed.iter().all(|&n| n > 2300),
                "{} {changed:?}",
                cat.name
            );
        }
        assert_eq!(cfg, before);
    }
}
