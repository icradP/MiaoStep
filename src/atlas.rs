// SPDX-License-Identifier: AGPL-3.0-only
//! Offline skin gallery: sample the very same input -> pose -> pixel path used
//! on the desktop. Durations describe the reference clips, not input delays.
use crate::{Scene, cat, preview::composite};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};
const N: usize = 288;
const CLIPS: [(usize, f32); 24] = [
    (32, 4.),
    (16, 0.72),
    (12, 0.44),
    (32, 4.),
    (32, 3.2),
    (32, 2.1),
    (32, 3.6),
    (42, 2.8),
    (16, 0.42),
    (16, 0.42),
    (20, 0.52),
    (48, 3.6),
    (40, 2.6),
    (24, 2.8),
    (28, 1.1),
    (24, 0.64),
    (32, 2.2),
    (32, 1.8),
    (32, 1.8),
    (24, 0.64),
    (48, 2.5),
    (36, 1.8),
    (32, 2.),
    (32, 1.2),
];
// Keep a single desktop placement per replay, including unsaved simulation
// ticks. The painted cursor and the motion input share the same pixel path.
#[derive(Default)]
struct Stage {
    #[cfg(windows)]
    place: crate::win::Placement,
}

fn pointer(id: usize, tick: i32) -> Option<(i32, i32)> {
    let ramp = |start: i32, span: i32, pixels: f32| {
        (pixels * crate::raster::smooth((tick - start) as f32 / span as f32)).round() as i32
    };
    match id {
        8..=10 | 17 | 23 => Some((144, 212)),
        16 => Some((94 + ramp(25, 59, 128.), 198 + ramp(25, 59, 32.))),
        18 => Some((100 + ramp(22, 56, 118.), 234)),
        21 => Some((148 + ramp(0, 40, 133.), 190 - ramp(36, 38, 184.))),
        _ => None,
    }
}

#[cfg(windows)]
fn screen() -> crate::win::Screen {
    crate::win::Screen {
        rect: windows_sys::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: N as i32,
            bottom: N as i32,
        },
        n: N,
    }
}

fn sample(stage: &mut Stage, m: &mut Scene, id: usize, tick: i32, render: bool) -> Option<Vec<u8>> {
    let mut buttons = 0;
    let mut dx = 0.;
    let mut dy = 0.;
    let mut wheel = 0;
    let mut vol = 0;
    let mut text = false;
    let cursor = pointer(id, tick);
    match id {
        // Approach slowly, then stop at frame one and ease back to idle.
        0 if tick < 0 => dy = 1.2,
        // At 288 px these cover one steady gait cycle per loop.
        1 => {
            dx = 0.475;
            dy = 0.259;
        }
        2 => {
            dx = 5.311;
            dy = 0.993;
        }
        7 if tick == 0 => {
            dy = 6.;
        }
        8..=10 if (0..4).contains(&tick) => buttons = 1 << (id - 8),
        11 | 12 if tick < 0 => {
            let dist = if id == 11 { 36. } else { 8. };
            dx = if ((-tick - 1) / 5) % 2 == 0 {
                dist
            } else {
                -dist
            };
        }
        14 if tick == 0 => vol = 1,
        15 if tick == 0 => wheel = -120,
        19 if tick == 0 => wheel = 120,
        16 if (0..77).contains(&tick) => buttons = 1,
        17 if tick < 78 => buttons = 1,
        18 => {
            text = cursor.is_some_and(|(x, _)| x <= 194);
            buttons = u8::from((3..82).contains(&tick));
        }
        20 if (0..110).contains(&tick) && tick % 4 == 0 => wheel = if tick < 45 { -67 } else { 80 },
        23 if (0..23).contains(&tick) && tick % 10 <= 2 => buttons = 1,
        _ => {}
    }
    if let (Some((x, y)), Some((px, py))) = (cursor, pointer(id, tick - 1)) {
        dx = (x - px) as f32;
        dy = (y - py) as f32;
    }
    // Only #22 models a screen edge. The other demos are a crop of the desktop.
    #[cfg(windows)]
    let (ex, ey) = cursor.filter(|_| id == 21).map_or((0., 0.), |(x, y)| {
        screen().edges(windows_sys::Win32::Foundation::POINT { x, y })
    });
    #[cfg(not(windows))]
    let (ex, ey) = (0., 0.);
    m.context(text, id == 4, vol, ex, ey);
    if !render && cursor.is_none() {
        m.simulate(1. / 60., dx, dy, buttons, wheel);
        return None;
    }
    #[cfg(windows)]
    let (pixels, offset) = if let Some((x, y)) = cursor {
        use windows_sys::Win32::UI::WindowsAndMessaging::{OCR_IBEAM, OCR_NORMAL};
        let role = Some(if text { OCR_IBEAM } else { OCR_NORMAL });
        m.pointer_role(role);
        let mut pixels = m.body_frame(1. / 60., dx, dy, buttons, wheel, N);
        let pos = m.place(
            &mut stage.place,
            &screen(),
            &mut pixels,
            crate::win::Pointer {
                pt: windows_sys::Win32::Foundation::POINT { x, y },
                role,
                avoid: m.motion.needs_clearance(),
            },
            1. / 60.,
        );
        (pixels, (pos.x, pos.y))
    } else {
        (m.frame(1. / 60., dx, dy, buttons, wheel, N), (0, 0))
    };
    #[cfg(not(windows))]
    let pixels = m.frame(1. / 60., dx, dy, buttons, wheel, N);
    #[cfg(not(windows))]
    let offset = cursor.map_or((0, 0), |(x, y)| (x - m.hot.0 as i32, y - m.hot.1 as i32));
    render.then(|| show(&pixels, offset, cursor, id == 18, text))
}
fn offset(id: usize) -> i32 {
    match id {
        0 => 24,
        1 | 2 => 60,
        3 => 355,
        4 => 14,
        5 => 770,
        6 | 7 => 2500,
        11 => 20,
        12 => 25,
        13 => 606,
        15 | 19 | 20 => 48,
        18 => 35,
        22 => 380,
        _ => 0,
    }
}
fn show(
    pix: &[u32],
    (left, top): (i32, i32),
    cursor: Option<(i32, i32)>,
    selection: bool,
    text: bool,
) -> Vec<u8> {
    let mut buf = vec![0u8; N * N * 3];
    for pixel in buf.as_chunks_mut::<3>().0 {
        pixel.copy_from_slice(&[242, 241, 237]);
    }
    if selection && let Some((x, y)) = cursor {
        // The pointer passes the end of the text strip with the button held.
        // The selection stays behind, while the cat gives way until release.
        for row in y - 15..=y + 15 {
            for col in 64..=194 {
                let k = (row as usize * N + col as usize) * 3;
                let color = if (100..x).contains(&col) {
                    [180, 215, 249]
                } else {
                    [255, 255, 255]
                };
                buf[k..k + 3].copy_from_slice(&color);
            }
        }
    }
    for (i, &px) in pix.iter().enumerate() {
        if px >> 24 == 0 {
            continue;
        }
        let x = i as i32 % N as i32 + left;
        let y = i as i32 / N as i32 + top;
        if x < 0 || y < 0 || x >= N as i32 || y >= N as i32 {
            continue;
        }
        let j = (x as usize + y as usize * N) * 3;
        let bg = u32::from_be_bytes([0, buf[j], buf[j + 1], buf[j + 2]]);
        buf[j..j + 3].copy_from_slice(&composite(px, bg));
    }
    #[cfg(windows)]
    if let Some((x, y)) = cursor {
        let side = 48;
        let mark = crate::win::preview_marker(side, text);
        for (i, px) in mark.into_iter().enumerate() {
            let col = x + (i % side) as i32 - side as i32 / 2;
            let row = y + (i / side) as i32 - side as i32 / 2;
            if px >> 24 == 0 || col as usize >= N || row as usize >= N {
                continue;
            }
            let k = (row as usize * N + col as usize) * 3;
            let bg = u32::from_be_bytes([0, buf[k], buf[k + 1], buf[k + 2]]);
            buf[k..k + 3].copy_from_slice(&composite(px, bg));
        }
    }
    #[cfg(not(windows))]
    if let Some((x, y)) = cursor {
        for dy in -14i32..=14 {
            for dx in -6i32..=6 {
                if (x + dx) as usize >= N || (y + dy) as usize >= N {
                    continue;
                }
                let k = ((x + dx) as usize + (y + dy) as usize * N) * 3;
                let distance = if text {
                    let stem = dx.abs().max(dy.abs() - 10);
                    let cap = (dx.abs() - 3).max((dy.abs() - 10).abs());
                    stem.min(cap) as f32 - 0.5
                } else {
                    ((dx as f32).hypot(dy as f32) - 3.6).abs() - 1.
                };
                let white = (1.5 - distance).clamp(0., 1.);
                let black = (0.5 - distance).clamp(0., 1.);
                for c in &mut buf[k..k + 3] {
                    let base = f32::from(*c);
                    *c = ((base + white * (255. - base)) * (1. - black)).round() as u8;
                }
            }
        }
    }
    buf
}
pub fn write(folder: &Path, skins: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let (cats, errors) = cat::load(skins);
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    for (k, c) in cats.into_iter().take(3).enumerate() {
        let mut frames = BufWriter::new(
            File::create(folder.join(format!("cat{k}.rgb"))).map_err(|e| e.to_string())?,
        );
        for (id, (count, seconds)) in CLIPS.into_iter().enumerate() {
            let mut stage = Stage::default();
            let mut m = Scene::new();
            m.motion.set_scale(N as f32 / 190.);
            m.motion.settings.signature = id == 22;
            m.cats = vec![c.clone()];
            if id == 15 || id == 19 || id == 20 {
                for _ in 0..20 {
                    m.simulate(1. / 60., 5., 1.3, 0, 0);
                }
            }
            for tick in -offset(id)..0 {
                sample(&mut stage, &mut m, id, tick, false);
            }
            let mut tick = 0;
            for idx in 0..count {
                let target = ((idx as f32 / count as f32) * seconds * 60.).round() as i32;
                while tick < target {
                    sample(&mut stage, &mut m, id, tick, false);
                    tick += 1;
                }
                let rgb = sample(&mut stage, &mut m, id, tick, true).unwrap();
                frames.write_all(&rgb).map_err(|e| e.to_string())?;
                tick += 1;
            }
        }
        frames.flush().map_err(|e| e.to_string())?
    }
    std::fs::write(
        folder.join("clips.json"),
        serde_json::to_vec(&CLIPS).unwrap(),
    )
    .map_err(|e| e.to_string())
}
