// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    Renderer,
    cat::{self, Cat},
    motion::Motion,
    pose::{self, Pose, vec3},
};
use std::{
    f32::consts::{PI, TAU},
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};
pub(crate) fn composite(p: u32, bg: u32) -> [u8; 3] {
    [16, 8, 0].map(|s| {
        (((p >> s) & 255) + (((bg >> s) & 255) * (255 - (p >> 24)) + 127) / 255).min(255) as u8
    })
}
fn views() -> [(Pose, f32); 8] {
    [
        (pose::stand(), 0.),
        (pose::stand(), PI * 0.25),
        (pose::stand(), -PI * 0.5),
        (pose::stand(), PI),
        (pose::walk(0.19, 1.), -1.04),
        (pose::paw_slap(1, 0.39, vec3(0., 0., 36.)), 0.22),
        (pose::sit(1.), -0.32),
        (pose::sleep(1.), 0.62),
    ]
}
pub fn sheet(c: &Cat, path: &Path) -> Result<(), String> {
    const N: usize = 320;
    let (w, h) = (4 * N, 2 * N);
    let mut img = vec![0u8; 54 + w * h * 3];
    img[0..2].copy_from_slice(b"BM");
    for (idx, n) in [
        (2, img.len()),
        (10, 54),
        (14, 40),
        (18, w),
        (22, h),
        (26, 1 + 24 * 65536),
        (34, w * h * 3),
    ] {
        img[idx..idx + 4].copy_from_slice(&(n as u32).to_le_bytes());
    }
    let mut r = Renderer::new();
    for (i, (mut p, yaw)) in views().into_iter().enumerate() {
        if i < 4 {
            p.tail_side = 0.48;
        }
        r.signature = if i == 6 {
            p = crate::skins::signature(c.style, 1.);
            1.
        } else {
            0.
        };
        let frame = r.draw(
            c,
            &p,
            if i == 6 { 0. } else { yaw },
            0.,
            1.,
            N,
            false,
            false,
        );
        for (k, &pixel) in frame.iter().enumerate() {
            let x = k % N + i % 4 * N;
            let y = k / N + i / 4 * N;
            let off = 54 + ((h - 1 - y) * w + x) * 3;
            let [red, g, b] = composite(pixel, if i < 4 { 0xeaeaea } else { 0xdfe5ed });
            img[off..off + 3].copy_from_slice(&[b, g, red]);
        }
    }
    std::fs::write(path, img).map_err(|e| e.to_string())
}
pub fn export(args: &[String]) -> Result<(), String> {
    let dest = args.get(1).ok_or("missing output filename")?;
    let mut file = BufWriter::new(File::create(dest).map_err(|e| e.to_string())?);
    let (cats, err) = cat::load(Path::new(args.get(2).map_or("cats", String::as_str)));
    if !err.is_empty() {
        return Err(err.join("\n"));
    }
    let mut renderer = Renderer::new();
    let mut dump = |frame: Vec<u32>| -> Result<(), String> {
        let pixels = frame
            .into_iter()
            .flat_map(|v| composite(v, 0xeaeaea))
            .collect::<Vec<u8>>();
        file.write_all(&pixels).map_err(|e| e.to_string())
    };
    match args[0].as_str() {
        "--poses" => {
            for cat in &cats {
                for (i, (mut p, yaw)) in views().into_iter().enumerate() {
                    if i < 4 {
                        p.tail_side = 0.48;
                    }
                    renderer.signature = if i == 6 {
                        p = crate::skins::signature(cat.style, 1.);
                        1.
                    } else {
                        0.
                    };
                    dump(renderer.draw(
                        cat,
                        &p,
                        if i == 6 { 0. } else { yaw },
                        0.,
                        1.,
                        480,
                        false,
                        false,
                    ))?;
                }
            }
        }
        "--icon" => {
            let pixels = renderer.draw(&cats[0], &pose::stand(), 0.45, 0., 0., 480, false, false);
            for p in pixels {
                let [a, r, g, b] = p.to_be_bytes();
                file.write_all(&[r, g, b, a]).map_err(|e| e.to_string())?
            }
        }
        "--test-motion" => {
            let mut m = Motion::new();
            for j in 0..360 {
                let t = j as f32 / 30.;
                let (dx, dy) = match j {
                    12..=65 => (8., 0.),
                    66..=105 => (-9., -10.),
                    106..=165 => (-14., 6.),
                    166..=220 => (24., 5.),
                    _ => (0., 0.),
                };
                let (p, yaw, spin) = m.advance(
                    1. / 30.,
                    dx,
                    dy,
                    if j == 237 {
                        1
                    } else if j == 268 {
                        2
                    } else {
                        0
                    },
                    if j == 300 { 120 } else { 0 },
                );
                dump(renderer.draw(&cats[0], &p, yaw, spin, t, 144, true, true))?;
            }
        }
        _ => {
            for c in &cats {
                for i in 0..180 {
                    let t = i as f32 / 30.;
                    let u = ((t - 0.42) / 3.45).clamp(0., 1.);
                    let yaw = TAU * (u - 0.48 * (TAU * u).sin() / TAU)
                        + 0.66 * (t * PI / 3.).sin().powi(4);
                    let mut p = pose::stand();
                    renderer.signature = 0.;
                    if (0.3..3.86).contains(&t) {
                        let stride = crate::raster::smooth(((t - 0.3).min(3.86 - t)) * 4.);
                        p = p.lerp(&pose::walk((t * 1.92).fract(), 1.), stride);
                    }
                    if (3.98..4.48).contains(&t) {
                        p = pose::paw_slap(1, (t - 3.98) * 2., vec3(0., 0., 36.));
                    }
                    if !(0.35..=4.55).contains(&t) {
                        renderer.signature = crate::raster::smooth(if t < 0.35 {
                            1. - t / 0.35
                        } else {
                            (t - 4.55) * 2.35
                        });
                        p = pose::stand()
                            .lerp(&crate::skins::signature(c.style, t), renderer.signature);
                        p.eye_open = 1. - crate::raster::smooth(1. - (t - 5.44).abs() / 0.14)
                    }
                    p.tail_side += 0.44 * (t * PI - 0.8).sin();
                    p.tail_curl_side += 0.32 * (t * PI - 1.4).sin();
                    p.head_roll += 0.045 * (t * PI).sin();
                    dump(renderer.draw(c, &p, yaw, 0., t * TAU / 5.25, 320, false, false))?;
                }
            }
        }
    }
    file.flush().map_err(|e| e.to_string())
}
