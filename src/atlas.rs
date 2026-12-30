// SPDX-License-Identifier: AGPL-3.0-only
//! Live skin action clip sampler: samples the exact desktop input -> pose -> pixel
//! path in-memory for the unified panel's 24-action preview player.
use crate::{
    cat,
    desktop::{Input, Pet},
    pose::{Vec2, vec2},
    preview::composite,
    settings::Settings,
};
const N: usize = 288;
const DURATIONS: [f32; 24] = [
    4., 0.72, 0.44, 4., 3.2, 2.1, 3.6, 2.8, 0.42, 0.42, 0.52, 3.6, 2.6, 2.8, 1.1, 0.64, 2.2, 1.8,
    1.8, 0.64, 2.5, 1.8, 2., 1.2,
];
fn pointer(id: usize, tick: i32) -> Option<(i32, i32)> {
    let ramp = |start: i32, span: i32, pixels: f32| {
        (pixels * crate::raster::smooth((tick - start) as f32 / span as f32)).round() as i32
    };
    match id {
        8..=10 | 23 => Some((144, 212)),
        // Approach in profile so the raised haunches remain visible.
        17 => Some((112 + ramp(-49, 31, 80.), 206)),
        16 => Some((94 + ramp(25, 59, 128.), 198 + ramp(25, 59, 32.))),
        18 => Some((100 + ramp(22, 56, 118.), 234)),
        21 => Some((148 + ramp(0, 40, 133.), 190 - ramp(36, 38, 184.))),
        _ => None,
    }
}

fn wheel_sample(id: usize, tick: i32) -> i32 {
    match id {
        15 if tick == 0 => -120,
        19 if tick == 0 => 120,
        20 if (0..110).contains(&tick) && tick % 4 == 0 => {
            if tick < 45 {
                -67
            } else {
                80
            }
        }
        _ => 0,
    }
}

fn sample(
    position: &mut Vec2,
    pet: &mut Pet,
    id: usize,
    tick: i32,
    render: bool,
) -> Option<Vec<u8>> {
    let mut buttons = 0;
    let mut dx = 0.;
    let mut dy = 0.;
    let wheel = wheel_sample(id, tick);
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
        16 if (0..77).contains(&tick) => buttons = 1,
        17 if (0..78).contains(&tick) => buttons = 1,
        18 => {
            text = cursor.is_some_and(|(x, _)| x <= 194);
            buttons = u8::from((3..82).contains(&tick));
        }
        23 if (0..23).contains(&tick) && tick % 10 <= 2 => buttons = 1,
        _ => {}
    }
    if let (Some((x, y)), Some((px, py))) = (cursor, pointer(id, tick - 1)) {
        dx = (x - px) as f32;
        dy = (y - py) as f32;
    }
    *position += vec2(dx, dy);
    let (x, y) = cursor.unwrap_or((144, 144));
    // Only clip 22 has a real edge. Other clips are desktop crops.
    let border = if id == 21 { 0. } else { 1000. };
    let frame = pet.preview_input(Input {
        dt: 1. / 60.,
        x: position.x,
        y: position.y,
        left: x as f32 + border,
        top: y as f32 + border,
        right: (N as i32 - x) as f32 + border,
        bottom: (N as i32 - y) as f32 + border,
        volume: vol,
        buttons,
        wheel,
        loading: u8::from(id == 4),
        role: u8::from(text),
        points: N as f32,
        scale: 1.,
        paint: u8::from(render || cursor.is_some()),
        ..Input::default()
    });
    let offset = cursor.map_or((0, 0), |(x, y)| {
        (x + frame.x.round() as i32, y + frame.y.round() as i32)
    });
    render.then(|| show(&pet.pixels, offset, cursor, id == 18, text))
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
        17 => 49,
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
fn apply_wheel_settings(cfg: &Settings, target: &mut Settings) {
    target.scroll_turns = cfg.scroll_turns;
    target.scroll_speed = cfg.scroll_speed;
    target.scroll_tail = cfg.scroll_tail;
}

fn clip_seconds(id: usize, cfg: &Settings) -> f32 {
    if !matches!(id, 15 | 19 | 20) {
        return DURATIONS[id];
    }
    // Measure the same roll without rasterizing. Do not cut off the
    // final rotation or the return to standing on a slow multi-turn clip.
    let mut m = crate::motion::Motion::new();
    apply_wheel_settings(cfg, &mut m.settings);
    let last = if id == 20 { 108 } else { 0 };
    for tick in 0..900 {
        m.advance(1. / 60., 0., 0., 0, wheel_sample(id, tick));
        if tick >= last && !m.rolling() {
            let seconds = (tick + 1) as f32 / 60. + 0.11 / cfg.scroll_speed + 0.16;
            return seconds;
        }
    }
    DURATIONS[id]
}

fn clip_info(id: usize, cfg: &Settings) -> (usize, f32) {
    let seconds = clip_seconds(id, cfg);
    ((seconds * 60.).round() as usize, seconds)
}

pub fn clips_info(cfg: &Settings) -> [(usize, f32); 24] {
    std::array::from_fn(|id| clip_info(id, cfg))
}

// Keep the live simulation, not hundreds of RGBA frames. Seeking forward
// advances the same 60 Hz inputs without rasterizing intervening poses.
pub struct ClipPlayer {
    id: usize,
    position: Vec2,
    pet: Pet,
    next: usize,
    count: usize,
}

impl ClipPlayer {
    pub fn new(c: &cat::Cat, id: usize, cfg: &Settings) -> Self {
        let (count, _) = clip_info(id, cfg);
        let mut position = Vec2::ZERO;
        let mut pet = Pet::from_cats(vec![c.clone()]);
        pet.scene.motion.settings.ambient_enabled = cfg.ambient_enabled;
        pet.scene.motion.settings.ambient_auto = cfg.ambient_auto;
        pet.scene.motion.settings.ambient_color = cfg.ambient_color;
        pet.scene.motion.settings.ambient_strength = cfg.ambient_strength;
        pet.scene.motion.settings.signature = id == 22;
        if id == 17 {
            pet.scene.motion.settings.hold_delay = cfg.hold_delay;
        }
        if matches!(id, 15 | 19 | 20) {
            apply_wheel_settings(cfg, &mut pet.scene.motion.settings);
            for _ in 0..20 {
                position += vec2(5., 1.3);
                pet.preview_input(Input {
                    x: position.x,
                    y: position.y,
                    dt: 1. / 60.,
                    points: N as f32,
                    scale: 1.,
                    ..Input::default()
                });
            }
        }
        for tick in -offset(id)..0 {
            sample(&mut position, &mut pet, id, tick, false);
        }
        Self {
            id,
            position,
            pet,
            next: 0,
            count,
        }
    }

    pub fn needs_rewind(&self, frame: usize) -> bool {
        frame.min(self.count - 1) < self.next
    }

    pub fn frame(&mut self, frame: usize) -> Vec<u8> {
        let target = frame.min(self.count - 1);
        while self.next < target {
            sample(
                &mut self.position,
                &mut self.pet,
                self.id,
                self.next as i32,
                false,
            );
            self.next += 1;
        }
        let rgb = sample(
            &mut self.position,
            &mut self.pet,
            self.id,
            target as i32,
            true,
        )
        .unwrap();
        self.next = target + 1;
        let mut rgba = Vec::with_capacity(N * N * 4);
        for px in rgb.as_chunks::<3>().0 {
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        rgba
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_run_at_the_motion_clock_and_support_seeking() {
        let cfg = Settings::desktop();
        for (frames, seconds) in clips_info(&cfg) {
            assert_eq!(frames, (seconds * 60.).round() as usize);
        }
        let cat = cat::Cat::default();
        let mut player = ClipPlayer::new(&cat, 1, &cfg);
        let first = player.frame(0);
        assert!(!player.needs_rewind(1));
        let later = player.frame(12);
        assert_ne!(first, later);
        assert!(player.needs_rewind(4));
        assert_eq!(later.len(), N * N * 4);
        assert_eq!(first, ClipPlayer::new(&cat, 1, &cfg).frame(0));
    }

    #[test]
    fn multi_turn_gallery_waits_for_upright_landing() {
        let mut cfg = Settings::desktop();
        let initial = clips_info(&cfg);
        cfg.scroll_turns = 4;
        cfg.scroll_speed = 0.5;
        let longer = clips_info(&cfg);
        for id in [15, 19, 20] {
            assert!(longer[id].1 > initial[id].1);
            let mut pet = Pet::from_cats(vec![cat::Cat::default()]);
            apply_wheel_settings(&cfg, &mut pet.scene.motion.settings);
            let mut pos = Vec2::ZERO;
            let (n, time) = longer[id];
            let end = ((n - 1) as f32 / n as f32 * time * 60.).round() as i32;
            for t in 0..=end {
                sample(&mut pos, &mut pet, id, t, false);
            }
            assert!(!pet.scene.motion.rolling());
        }
        assert_eq!(initial[9], longer[9]);
    }
}
