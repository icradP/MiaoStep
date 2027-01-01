// SPDX-License-Identifier: AGPL-3.0-only
//! A private desktop simulation whose only display is the empty panel area.
//! The web view supplies local pointer samples and composites small sprites.
use super::{Cat, Settings, premul_bgra_to_straight_rgba, query_param};
use crate::desktop::{Input, Pet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub(super) struct Trial {
    pub(super) id: u64,
    pet: Pet,
    last: Option<Instant>,
    #[cfg(windows)]
    heartbeat: Option<Instant>,
}

impl Trial {
    pub(super) fn new(cat: &Cat, settings: &Settings) -> Self {
        // Only the trial follows the mouse. Keep the real pet's visibility,
        // paused state, position, and independent desktop toys untouched.
        let mut cfg = settings.clone();
        cfg.skin.clone_from(&cat.name);
        cfg.pet_visible = true;
        cfg.follow_enabled = true;
        cfg.toys_enabled = false;
        let mut pet = Pet::from_cats(vec![cat.clone()]);
        pet.scene.apply_settings(cfg);
        pet.sync_tracking();
        Self {
            id: SEQUENCE.fetch_add(1, Ordering::Relaxed),
            pet,
            last: None,
            #[cfg(windows)]
            heartbeat: None,
        }
    }

    #[cfg(windows)]
    fn hover(&mut self, inside: bool, now: Instant) {
        if inside {
            if self
                .heartbeat
                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(200))
            {
                crate::win::tray_trial(true);
                self.heartbeat = Some(now);
            }
        } else if self.heartbeat.take().is_some() {
            crate::win::tray_trial(false);
        }
    }

    pub(super) fn frame(&mut self, query: &str) -> Option<Vec<u8>> {
        if query_param(query, "id")?.parse::<u64>().ok()? != self.id {
            return None;
        }
        let number = |key| {
            query_param(query, key)?
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
        };
        let width = number("w")?.clamp(1., 16384.);
        let height = number("h")?.clamp(1., 16384.);
        let x = number("x")?.clamp(0., width);
        let y = number("y")?.clamp(0., height);
        let scale = number("scale").unwrap_or(1.).clamp(1., 2.);
        let short_edge = number("edge").unwrap_or(1080.).clamp(240., 8192.);
        let now = Instant::now();
        let elapsed = self.last.replace(now).map(|t| now.duration_since(t));
        if elapsed.is_some_and(|d| d > Duration::from_millis(250)) {
            self.pet.reset_tracking();
        }
        let dt = elapsed.map_or(1. / 60., |d| d.as_secs_f32().clamp(0.0001, 0.1));
        #[cfg(windows)]
        self.hover(query_param(query, "hover") == Some("1"), now);
        let points = self.pet.canvas_points(short_edge, dt) as f32;
        let input = Input {
            dt,
            x,
            y,
            left: x,
            top: y,
            right: width - x,
            bottom: height - y,
            scale,
            points,
            peak: number("peak").unwrap_or(0.).clamp(0., 32768.),
            wheel: number("wheel").unwrap_or(0.).clamp(-1920., 1920.) as i32,
            buttons: (number("buttons").unwrap_or(0.) as u8) & 7,
            paint: 1,
            ..Input::default()
        };
        let f = self.pet.preview_input(input);
        let n = f.pixels as usize;
        // A short JSON line describes the ordered, tightly packed RGBA
        // layers below it. Never allocate a bitmap the size of the window.
        let mut planes = Vec::with_capacity(3);
        if n > 0 {
            if let Some((entry, pixels)) = self.pet.portal_layer() {
                planes.push((x + entry.x, y + entry.y, points, n, pixels));
            }
            planes.push((x + f.x, y + f.y, points, n, self.pet.pixels.as_slice()));
            let ball = &self.pet.pointer;
            if ball.extra && ball.side > 0 {
                let size = ball.side as f32 * points / n as f32;
                planes.push((
                    x + ball.center.x - size * 0.5,
                    y + ball.center.y - size * 0.5,
                    size,
                    ball.side,
                    ball.displayed(),
                ));
            }
        }
        let layers: Vec<_> = planes
            .iter()
            .map(|&(left, top, size, res, _)| (left, top, size, res))
            .collect();
        let fps = f.fps.clamp(8, 120);
        let compact = query_param(query, "crop") == Some("1");
        let mut regions = Vec::with_capacity(planes.len());
        for &(_, _, _, res, pixels) in &planes {
            let image = pixels.get(..res.checked_mul(res)?)?;
            regions.push(if compact {
                visible_region(image, res)
            } else {
                [0, 0, res, res]
            });
        }
        // Keep the original canvas dimensions and logical origin. Only
        // the bytes crossing the WebView boundary are cropped.
        let mut bytes = if compact {
            serde_json::to_vec(&(fps, &layers, &regions)).ok()?
        } else {
            serde_json::to_vec(&(fps, &layers)).ok()?
        };
        bytes.reserve_exact(1 + regions.iter().map(|r| r[2] * r[3] * 4).sum::<usize>());
        bytes.push(b'\n');
        for ((_, _, _, res, pixels), [x, y, w, h]) in planes.into_iter().zip(regions) {
            if w == 0 || h == 0 {
                continue;
            }
            let offset = bytes.len();
            bytes.resize(offset + w * h * 4, 0);
            for (row, dst) in pixels[y * res..]
                .chunks_exact(res)
                .zip(bytes[offset..].chunks_exact_mut(w * 4))
            {
                premul_bgra_to_straight_rgba(&row[x..x + w], dst);
            }
        }
        Some(bytes)
    }
}

// Include even the faintest shadow and one-alpha outlines. The zero-area
// result tells the view to clear a fully transparent portal layer.
fn visible_region(pixels: &[u32], n: usize) -> [usize; 4] {
    if n == 0 {
        return [0; 4];
    }
    let (mut left, mut right, mut top, mut bottom) = (n, 0, n, 0);
    for (y, row) in pixels.chunks_exact(n).enumerate() {
        if let Some(x) = row.iter().position(|p| *p >> 24 != 0) {
            left = left.min(x);
            right = right.max(1 + row.iter().rposition(|p| *p >> 24 != 0).unwrap_or(x));
            top = top.min(y);
            bottom = y + 1;
        }
    }
    if right == 0 {
        [0; 4]
    } else {
        [left, top, right - left, bottom - top]
    }
}

#[cfg(windows)]
impl Drop for Trial {
    fn drop(&mut self) {
        self.hover(false, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_bounds_keep_single_alpha_edges_and_empty_planes() {
        let mut pixels = [0; 49];
        assert_eq!(visible_region(&pixels, 7), [0; 4]);
        pixels[12] = 0x0100_0000;
        pixels[29] = 0xffff_ffff;
        assert_eq!(visible_region(&pixels, 7), [1, 1, 5, 4]);
        pixels[0] = 0x0101_0101;
        pixels[48] = 0x0100_0000;
        assert_eq!(visible_region(&pixels, 7), [0, 0, 7, 7]);
    }

    #[test]
    fn cropped_trial_reconstructs_every_rgba_byte_at_full_density() {
        let mut cfg = Settings::desktop();
        cfg.cursor = "ring".into();
        cfg.size_points = 256;
        cfg.auto_size = false;
        let mut t = Trial::new(&Cat::default(), &cfg);
        for x in [15, 180, 311, 489] {
            let q = format!("id={}&w=500&h=380&x={x}&y=160&scale=2&crop=1", t.id);
            let packet = t.frame(&q).unwrap();
            let split = packet.iter().position(|&b| b == b'\n').unwrap();
            type Packet = (u32, Vec<(f32, f32, f32, usize)>, Vec<[usize; 4]>);
            let (_, layers, regions): Packet = serde_json::from_slice(&packet[..split]).unwrap();
            assert_eq!(layers.len(), 1);
            let n = layers[0].3;
            assert_eq!(n, 512);
            let [l, top, w, h] = regions[0];
            let payload = &packet[split + 1..];
            assert_eq!(payload.len(), w * h * 4);
            assert!(payload.len() < n * n * 2);
            let mut decoded = vec![0; n * n * 4];
            for (y, row) in payload.chunks_exact(w * 4).enumerate() {
                let start = ((top + y) * n + l) * 4;
                decoded[start..start + row.len()].copy_from_slice(row);
            }
            let mut full = vec![0; n * n * 4];
            premul_bgra_to_straight_rgba(&t.pet.pixels, &mut full);
            assert!(decoded == full);
        }
    }

    #[test]
    fn private_trial_follows_with_the_desktop_hidden_and_never_spawns_its_toys() {
        let mut cfg = Settings::desktop();
        cfg.follow_enabled = false;
        cfg.pet_visible = false;
        cfg.toys_enabled = true;
        cfg.cursor = "yarn".into();
        let original = cfg.clone();
        let mut trial = Trial::new(&Cat::default(), &cfg);
        assert!(trial.frame("id=0&w=480&h=380&x=90&y=120").is_none());
        let sample = {
            let id = trial.id;
            move |x, wheel| format!("id={id}&w=520&h=380&x={x}&y=180&wheel={wheel}")
        };
        let start = trial.frame(&sample(120, 0)).unwrap();
        let split = start.iter().position(|&v| v == b'\n').unwrap();
        let (_, layers): (u32, Vec<(f32, f32, f32, usize)>) =
            serde_json::from_slice(&start[..split]).unwrap();
        assert!(!layers.is_empty());
        assert_eq!(
            start.len() - split - 1,
            layers.iter().map(|l| l.3 * l.3 * 4).sum::<usize>()
        );
        let mut end = 0.;
        for _ in 0..42 {
            trial.last = Some(Instant::now() - Duration::from_millis(16));
            let b = trial.frame(&sample(425, 0)).unwrap();
            let meta = b.split(|&v| v == b'\n').next().unwrap();
            let (_, frame): (u32, Vec<(f32, f32, f32, usize)>) =
                serde_json::from_slice(meta).unwrap();
            end = frame[0].0;
        }
        assert!(end > layers[0].0 + 180.);
        trial.frame(&sample(425, 120)).unwrap();
        assert!(trial.pet.scene.motion.rolling());
        assert!(trial.pet.toys.balls.is_empty());
        assert_eq!(cfg, original);
    }
}
