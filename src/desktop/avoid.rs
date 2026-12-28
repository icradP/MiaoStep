// SPDX-License-Identifier: AGPL-3.0-only
//! Detect occupied UI around a stopped pointer. Native hosts return bounds
//! only. All scoring and movement use logical desktop points, positive Y down.
use super::{Input, Pet, layout::DisplayRect as Rect};
use crate::{
    pose::{Vec2, vec2},
    settings::{Settings, direction},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

// Probe after three still frames at 60 Hz, or on the first pressed frame.
// This clock is independent of the user's ordinary idle-return delay.
const STILL: f32 = 0.050;
const JITTER: f32 = 2.5;

fn footprint(foot: Vec2, size: f32) -> Rect {
    // The feet sit at (95,126) in a 190 point canvas. Include the head,
    // resting tail and the same transparent margins reserved at screen edges.
    Rect {
        left: foot.x - 0.36 * size,
        right: foot.x + 0.36 * size,
        top: foot.y - 0.59 * size,
        bottom: foot.y + 0.17 * size,
    }
}

fn area(r: Rect) -> f32 {
    (r.right - r.left).max(0.) * (r.bottom - r.top).max(0.)
}

fn overlap(a: Rect, b: Rect) -> f32 {
    area(Rect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    })
}

fn preferred(input: Input, cfg: &Settings) -> Vec2 {
    let side = direction(cfg.idle_position)
        .or_else(|| direction(cfg.follow_position))
        .unwrap_or_else(|| vec2(1., -crate::motion::GROUND_Y).normalize_or_zero());
    let gap = if cfg.idle_gap > 0. {
        cfg.idle_gap
    } else {
        (input.points * 0.19).max(cfg.follow_gap)
    };
    side * gap
}

// Return an offset from the pointer to the feet. An empty result leaves
// the normal return timer, posture and configured idle position untouched.
fn choose(input: Input, cfg: &Settings, current: Vec2, boxes: Vec<Rect>) -> Option<Vec2> {
    pick(input, preferred(input, cfg), current, boxes)
}

fn pick(input: Input, home: Vec2, current: Vec2, mut boxes: Vec<Rect>) -> Option<Vec2> {
    let n = input.points;
    let cursor = Rect {
        left: -5.,
        right: 5.,
        top: -5.,
        bottom: 5.,
    };
    if !boxes.iter().any(|&b| overlap(cursor, b) > 0.) {
        let (x, y) = match input.role {
            1 => (n.max(100.) * 0.54, 10.),
            2 => (28., 15.),
            _ => (0., 0.),
        };
        if x > 0. {
            boxes.push(Rect {
                left: -x,
                right: x,
                top: -y,
                bottom: y,
            });
        }
    }
    if boxes.is_empty() {
        return None;
    }
    let screen = Rect {
        left: -input.left,
        top: -input.top,
        right: input.right,
        bottom: input.bottom,
    };
    let cost = |at: Vec2| {
        let body = footprint(at, n);
        let clipped = (1. - overlap(body, screen) / area(body)).max(0.);
        let mut covered = 0.;
        for &b in &boxes {
            covered += overlap(body, b) / area(b).min(area(body)).max(1.);
        }
        // Never prefer a clipped pose that the host would have to push
        // back into a control. In a packed toolbar minimize covered area.
        (clipped - 0.0001).max(0.) * 500. + covered
    };
    let obstructed = |at| boxes.iter().any(|&b| overlap(footprint(at, n), b) > 0.);
    if !obstructed(home) && !obstructed(current) && !boxes.iter().any(|&b| overlap(cursor, b) > 0.)
    {
        return None;
    }
    let mut best = None;
    let mut score = f32::INFINITY;
    let mut consider = |p: Vec2| {
        let distance = (p - home).length() + (p - current).length() * 0.45;
        let value = 1000. * cost(p) + distance / n;
        if value < score {
            score = value;
            best = Some(p);
        }
    };
    if cost(home) == 0. {
        return Some(home);
    }
    // Keep a clear current stance if possible. Test near and farther
    // positions in all eight bearings before accepting partial overlap.
    if current.length() <= (1.3 * n).max(home.length()) && current.length() >= 0.18 * n {
        consider(current);
    }
    for i in 1..=8 {
        let side = direction(i).unwrap();
        for radius in [
            0.38 * n + 8.,
            0.60 * n + 12.,
            0.86 * n + 12.,
            1.12 * n + 12.,
        ] {
            consider(side * radius);
        }
    }
    best
}

struct Job {
    id: u64,
    input: Input,
    home: Vec2,
    current: Vec2,
}

// The worker is shared by hover and press. One pending job at most, with
// cancellation between hit tests in case a provider or application stalls.
pub(crate) struct Scan<'a> {
    job: &'a Job,
    latest: &'a AtomicU64,
    boxes: Vec<Rect>,
}

impl Scan<'_> {
    pub(crate) fn sample(&mut self, mut hit: impl FnMut(Vec2, f32) -> Option<Rect>) {
        let input = self.job.input;
        let point = vec2(input.x, input.y);
        let n = input.points;
        let start = Instant::now();
        let mut probe = |offset: Vec2, boxes: &mut Vec<Rect>| -> bool {
            if self.latest.load(Ordering::Relaxed) != self.job.id
                || start.elapsed() > Duration::from_millis(150)
            {
                return false;
            }
            if offset.x < -input.left
                || offset.x >= input.right
                || offset.y < -input.top
                || offset.y >= input.bottom
            {
                return true;
            }
            if boxes.iter().any(|r| {
                r.left + 3. <= offset.x
                    && offset.x <= r.right - 3.
                    && r.top + 3. <= offset.y
                    && offset.y <= r.bottom - 3.
            }) {
                return true;
            }
            if let Some(b) = hit(point + offset, input.scale) {
                if ![b.left, b.right, b.top, b.bottom]
                    .iter()
                    .all(|x| x.is_finite())
                    || area(b) < 1.
                {
                    return true;
                }
                let mut rect = Rect {
                    left: b.left - point.x - 3.,
                    right: b.right - point.x + 3.,
                    top: b.top - point.y - 3.,
                    bottom: b.bottom - point.y + 3.,
                };
                // A full-size editor often exposes just one text area.
                // Protect the active line instead of treating the entire
                // desktop as one button with no possible escape.
                if rect.bottom - rect.top > n.max(100.) * 1.6 && rect.right - rect.left > n {
                    if offset.y.abs() > 10. {
                        return true;
                    }
                    rect.top = -13.;
                    rect.bottom = 13.;
                }
                if !boxes.contains(&rect) {
                    boxes.push(rect);
                }
            }
            true
        };
        let center = vec2(0., -0.21 * n);
        if !probe(Vec2::ZERO, &mut self.boxes) || !probe(self.job.home + center, &mut self.boxes) {
            return;
        }
        // Include adjacent text lines and the likely seat below the tip,
        // even for large skins where a single text row is much narrower.
        for radius in [(0.21 * n).min(15.), 0.37 * n, 0.63 * n, 0.93 * n] {
            for i in 1..=8 {
                let offset = direction(i).unwrap() * radius;
                if !probe(offset, &mut self.boxes) {
                    return;
                }
            }
        }
        // Narrow labels may fall between two radial samples. Verify the
        // center and quadrants of the chosen body, then try one alternative
        // if this uncovers another control. The same time limit applies.
        for _ in 0..2 {
            let Some(foot) = pick(input, self.job.home, self.job.current, self.boxes.clone())
            else {
                break;
            };
            let count = self.boxes.len();
            for (x, y) in [
                (0., 0.),
                (-0.23, -0.22),
                (0.23, -0.22),
                (-0.23, 0.22),
                (0.23, 0.22),
            ] {
                if !probe(foot + center + vec2(x, y) * n, &mut self.boxes) {
                    return;
                }
            }
            if count == self.boxes.len() {
                break;
            }
        }
    }
}

struct Worker {
    latest: Arc<AtomicU64>,
    tx: mpsc::SyncSender<Job>,
    rx: mpsc::Receiver<(u64, Vec<Rect>)>,
}

impl Worker {
    fn new(scan: fn(&mut Scan<'_>)) -> Option<Self> {
        let latest = Arc::new(AtomicU64::new(0));
        let active = Arc::clone(&latest);
        let (tx, jobs) = mpsc::sync_channel::<Job>(1);
        let (answers, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("miaostep-ui".into())
            .spawn(move || {
                while let Ok(job) = jobs.recv() {
                    if active.load(Ordering::Relaxed) != job.id {
                        continue;
                    }
                    let mut query = Scan {
                        job: &job,
                        latest: &active,
                        boxes: vec![],
                    };
                    scan(&mut query);
                    if answers.send((job.id, query.boxes)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { latest, tx, rx })
    }
}

#[derive(Default)]
pub(super) struct Avoidance {
    worker: Option<Worker>,
    anchor: Option<Vec2>,
    still: f32,
    id: u64,
    requested: bool,
    down: bool,
    press_pending: bool,
    role: u8,
    goal: Option<Vec2>,
}

impl Avoidance {
    pub(super) fn reset(&mut self) {
        if self.anchor.is_none() {
            return;
        }
        self.anchor = None;
        self.still = 0.;
        self.goal = None;
        self.press_pending = false;
        self.requested = false;
        self.id = self.id.wrapping_add(1);
        if let Some(worker) = &self.worker {
            worker.latest.store(self.id, Ordering::Relaxed);
        }
    }

    pub(super) fn update(&mut self, input: Input, cfg: &Settings, current: Vec2) -> Option<Vec2> {
        let p = vec2(input.x, input.y);
        let down = input.buttons != 0;
        let fresh = down && !self.down;
        self.down = down;
        if self.anchor.is_none_or(|a| {
            if self.goal.is_some() {
                (a - p).length() > JITTER
            } else {
                a != p
            }
        }) {
            self.reset();
            self.anchor = Some(p);
        } else {
            self.still += input.dt;
        }
        if self.goal.is_none() && (fresh || (input.paint != 0 && input.role != self.role)) {
            self.requested = false;
        }
        self.role = input.role;
        // A button edge may arrive before the first frame with screen
        // bounds. Only that edge bypasses the wait, not every drag packet.
        self.press_pending |= fresh;
        if input.paint == 0 || (!self.press_pending && !self.requested && self.still < STILL) {
            return self.goal;
        }
        self.press_pending = false;
        if self.goal.is_none()
            && self.worker.is_some()
            && self.still > 0.18
            && matches!(input.role, 1 | 2)
        {
            // Some providers can stall on a busy window. Don't leave a
            // known I-beam or link covered while waiting for a reply.
            self.goal = choose(input, cfg, current, vec![]);
        }
        if !self.requested {
            let job = Job {
                id: self.id,
                input,
                home: preferred(input, cfg),
                current,
            };
            if let Some(w) = &self.worker {
                match w.tx.try_send(job) {
                    Ok(()) => self.requested = true,
                    Err(mpsc::TrySendError::Full(_)) => return self.goal,
                    Err(mpsc::TrySendError::Disconnected(_)) => self.worker = None,
                }
            }
            if self.worker.is_none() {
                self.requested = true;
                self.goal = choose(input, cfg, current, vec![]);
            }
        }
        if let Some(w) = &self.worker {
            while let Ok((id, rects)) = w.rx.try_recv() {
                if id == self.id && self.goal.is_none() {
                    self.goal = choose(input, cfg, current, rects);
                }
            }
        }
        self.goal
    }
}

impl Pet {
    pub(super) fn reset_avoidance(&mut self) {
        if let Some(detector) = &mut self.avoidance {
            detector.reset();
            self.scene.motion.set_clear_spot(None);
        }
    }

    // Only native desktop hosts should inspect other applications. Offline
    // rendering, replays and settings previews always use supplied input.
    pub(crate) fn observe_controls(&mut self, scan: fn(&mut Scan<'_>)) {
        self.avoidance = Some(Avoidance {
            worker: Worker::new(scan),
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Input {
        Input {
            dt: 1. / 60.,
            x: -650.,
            y: -450.,
            left: 630.,
            top: 350.,
            right: 650.,
            bottom: 450.,
            points: 112.,
            scale: 2.,
            paint: 1,
            ..Input::default()
        }
    }

    fn button() -> Rect {
        Rect {
            left: -36.,
            right: 36.,
            top: -15.,
            bottom: 15.,
        }
    }

    #[test]
    fn a_nearby_button_and_text_leave_room_for_the_entire_body() {
        let mut cfg = Settings::desktop();
        cfg.idle_position = 1;
        cfg.idle_gap = 85.;
        let i = sample();
        let text = Rect {
            left: 48.,
            right: 204.,
            top: -78.,
            bottom: 0.,
        };
        let controls = vec![button(), text];
        let goal = choose(i, &cfg, Vec2::ZERO, controls.clone()).unwrap();
        for rect in controls {
            assert_eq!(overlap(footprint(goal, i.points), rect), 0.);
        }
        assert_ne!(goal, preferred(i, &cfg));
        assert_eq!(
            choose(i, &cfg, Vec2::ZERO, vec![button()]),
            Some(vec2(85., 0.))
        );
        assert_eq!(choose(i, &cfg, Vec2::ZERO, vec![]), None);
        assert_eq!(
            choose(
                i,
                &cfg,
                Vec2::ZERO,
                vec![Rect {
                    left: 201.,
                    right: 225.,
                    top: 26.,
                    bottom: 54.
                }]
            ),
            None
        );
    }

    #[test]
    fn candidate_recheck_catches_a_small_button_between_radial_samples() {
        let input = sample();
        let home = vec2(85., 0.);
        let job = Job {
            id: 1,
            input,
            home,
            current: Vec2::ZERO,
        };
        let latest = AtomicU64::new(1);
        let mut scan = Scan {
            job: &job,
            latest: &latest,
            boxes: vec![],
        };
        let small = Rect {
            left: 105.,
            right: 116.,
            top: -53.,
            bottom: -43.,
        };
        scan.sample(|p, _| {
            let p = p - vec2(input.x, input.y);
            [button(), small]
                .into_iter()
                .find(|r| p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom)
                .map(|r| Rect {
                    left: r.left + input.x,
                    right: r.right + input.x,
                    top: r.top + input.y,
                    bottom: r.bottom + input.y,
                })
        });
        assert_eq!(scan.boxes.len(), 2);
        let target = pick(input, home, Vec2::ZERO, scan.boxes).unwrap();
        assert_ne!(target, home);
        assert_eq!(overlap(footprint(target, input.points), small), 0.);
    }

    #[test]
    fn scanning_uses_desktop_coordinates_and_discards_stale_queries() {
        let i = sample();
        let job = Job {
            id: 2,
            input: i,
            home: vec2(70., 0.),
            current: Vec2::ZERO,
        };
        let latest = AtomicU64::new(2);
        let mut scan = Scan {
            job: &job,
            latest: &latest,
            boxes: vec![],
        };
        let mut queries = 0;
        scan.sample(|p, scale| {
            queries += 1;
            assert_eq!(scale, 2.);
            if queries == 1 {
                assert_eq!(p, vec2(i.x, i.y));
                return None;
            }
            latest.store(3, Ordering::Relaxed);
            Some(Rect {
                left: i.x + 35.,
                right: i.x + 89.,
                top: i.y - 38.,
                bottom: i.y + 12.,
            })
        });
        assert_eq!(queries, 2);
        assert_eq!(
            scan.boxes,
            vec![Rect {
                left: 32.,
                right: 92.,
                top: -41.,
                bottom: 15.
            }]
        );
    }

    #[test]
    fn fallback_slots_stay_on_screen_at_all_four_corners() {
        for x in [2., 1278.] {
            for y in [2., 798.] {
                for role in [1, 2] {
                    let i = Input {
                        left: x,
                        top: y,
                        right: 1280. - x,
                        bottom: 800. - y,
                        role,
                        ..sample()
                    };
                    let at = choose(i, &Settings::desktop(), Vec2::ZERO, vec![]).unwrap();
                    let body = footprint(at, i.points);
                    assert!(
                        body.left >= -i.left
                            && body.right <= i.right
                            && body.top >= -i.top
                            && body.bottom <= i.bottom,
                        "{body:?} {x},{y}"
                    );
                    assert_eq!(overlap(body, button()), 0.);
                }
            }
        }
    }

    fn live() -> Pet {
        let mut p = Pet::new();
        p.avoidance = Some(Avoidance::default());
        p.scene.motion.settings.return_delay = 3.;
        p.scene.motion.settings.home_speed = 240.;
        p
    }

    #[test]
    fn stop_and_press_share_a_stable_goal_and_do_not_overwrite_the_idle_slot() {
        for role in [1, 2] {
            let mut pet = live();
            let i = Input { role, ..sample() };
            pet.sample(i);
            for _ in 0..4 {
                pet.sample(i);
            }
            let target = pet.scene.motion.clear_spot.unwrap();
            for t in 0..124 {
                let f = pet.sample(i);
                if t == 120 {
                    let foot = vec2(f.x, f.y) + vec2(95., 126.) * (i.points / 190.);
                    assert!(
                        (foot - target).length() < 0.5,
                        "{role}: {foot:?} -> {target:?}"
                    );
                }
            }
            let before = pet.last_ground.unwrap();
            let mut struck = false;
            for tick in 0..100 {
                pet.sample(Input {
                    buttons: u8::from(tick < 70),
                    role: if tick % 2 == 0 { 0 } else { role },
                    ..i
                });
                assert_eq!(pet.scene.motion.clear_spot, Some(target));
                assert!(
                    (pet.last_ground.unwrap() - before).length() < 0.2,
                    "{role} {tick} {:?} {before:?}",
                    pet.last_ground
                );
                struck |= pet.scene.render.strike.is_some();
            }
            assert!(struck);
            let cfg = &pet.scene.motion.settings;
            assert_eq!(
                (cfg.idle_position, cfg.idle_gap, cfg.return_delay),
                (0, 0., 3.)
            );
            pet.sample(Input {
                x: i.x + 22.,
                role: 0,
                ..i
            });
            assert!(pet.scene.motion.clear_spot.is_none());
        }
    }

    #[test]
    fn down_edge_checks_immediately_but_scroll_drag_pause_and_disabled_mode_win() {
        let mut pet = live();
        let i = Input {
            role: 2,
            buttons: 1,
            ..sample()
        };
        pet.sample(i);
        assert!(pet.scene.motion.clear_spot.is_some());
        for _ in 0..30 {
            pet.sample(i);
        }
        for step in 1..40 {
            pet.sample(Input {
                x: i.x + step as f32 * 4.,
                ..i
            });
            assert!(pet.scene.motion.clear_spot.is_none());
        }
        assert!(pet.scene.motion.push_grip().is_some());
        pet.sample(Input {
            wheel: 120,
            buttons: 0,
            ..i
        });
        assert!(pet.scene.motion.clear_spot.is_none());

        for disabled in 0..3 {
            let mut p = live();
            match disabled {
                0 => p.scene.motion.settings.avoid_controls = false,
                1 => p.scene.motion.settings.follow_enabled = false,
                _ => p.scene.motion.settings.actions_enabled = false,
            }
            for _ in 0..12 {
                p.sample(i);
            }
            assert!(p.scene.motion.clear_spot.is_none());
        }
    }

    #[test]
    fn landed_pixels_clear_the_button_on_all_skins_and_keep_the_saved_distance() {
        for skin in 0..3 {
            for size in [64., 112., 190., 256.] {
                let mut p = live();
                let i = Input {
                    role: 2,
                    skin,
                    points: size,
                    scale: 1.,
                    paint: 0,
                    ..sample()
                };
                for _ in 0..185 {
                    p.sample(i);
                }
                let mut spent = 0;
                for tick in 0..198 {
                    let paint = u8::from(tick < 8 || tick % 10 == 0 || tick > 190);
                    let f = p.sample(Input { paint, ..i });
                    if tick < 170 || paint == 0 {
                        continue;
                    }
                    for (index, pixel) in p.pixels.iter().enumerate() {
                        let n = f.pixels as usize;
                        let x = f.x + (index % n) as f32;
                        let y = f.y + (index / n) as f32;
                        if pixel >> 24 > 120 && x.abs() < 28. && y.abs() < 15. {
                            spent += 1;
                        }
                    }
                }
                assert_eq!(
                    spent, 0,
                    "skin {skin} size {size} at {:?}",
                    p.scene.motion.clear_spot
                );
            }
        }
    }

    #[test]
    fn a_clear_saved_slot_survives_tapping_and_resume_has_no_teleport() {
        let mut pet = live();
        let cfg = &mut pet.scene.motion.settings;
        cfg.idle_position = 1;
        cfg.idle_gap = 120.;
        pet.sync_tracking();
        let i = Input {
            role: 2,
            ..sample()
        };
        for t in 0..190 {
            pet.sample(Input {
                paint: u8::from(t < 10 || t > 180),
                ..i
            });
        }
        let start = pet.last_ground.unwrap();
        assert!((start.x - i.x - 120.).abs() < 0.5, "{start:?}");
        for t in 0..60 {
            pet.sample(Input {
                buttons: u8::from(t < 5),
                ..i
            });
            assert!(
                (pet.last_ground.unwrap() - start).length() < 0.5,
                "{t} {:?}",
                pet.last_ground
            );
        }
        pet.sample(Input {
            x: i.x + 15.,
            role: 0,
            ..i
        });
        assert!(pet.scene.motion.clear_spot.is_none());
        assert!(
            (pet.last_ground.unwrap() - start).length() < 32.,
            "{start:?} to {:?}",
            pet.last_ground
        );
    }

    #[test]
    fn a_real_stop_scans_before_normal_return_and_motion_alone_does_not_scan() {
        let mut pet = live();
        let i = Input {
            role: 1,
            ..sample()
        };
        for frame in 0..60 {
            pet.sample(Input {
                x: i.x - 240. + 4. * frame as f32,
                ..i
            });
            assert!(pet.scene.motion.clear_spot.is_none());
        }
        let mut start = None;
        for tick in 0..150 {
            pet.sample(i);
            if tick == 5 {
                assert!(pet.scene.motion.clear_spot.is_some());
            }
            if pet.scene.motion.pivoting_after_travel() {
                start.get_or_insert(tick);
            }
        }
        assert!(start.is_some_and(|tick| tick < 27), "began at {start:?}");
        let foot = pet.last_ground.unwrap() - vec2(i.x, i.y);
        let goal = pet.scene.motion.clear_spot.unwrap();
        assert!((foot - goal).length() < 1., "{foot:?} {goal:?}");
    }

    #[test]
    fn plain_arrow_uses_real_controls_and_late_results_do_not_follow_a_new_pointer() {
        let mut pet = live();
        pet.observe_controls(|query| {
            query.sample(|p, _| {
                (p.x < -620. && p.x > -680. && (p.y + 450.).abs() < 14.).then_some(Rect {
                    left: -680.,
                    right: -620.,
                    top: -464.,
                    bottom: -436.,
                })
            });
        });
        let i = sample();
        let start = Instant::now();
        while pet.scene.motion.clear_spot.is_none() && start.elapsed() < Duration::from_secs(2) {
            pet.sample(i);
        }
        let v = pet.scene.motion.clear_spot.unwrap();
        assert_eq!(overlap(footprint(v, i.points), button()), 0.);
        pet.sample(Input { x: -230., ..i });
        for _ in 0..20 {
            pet.sample(Input { x: -230., ..i });
        }
        assert!(pet.scene.motion.clear_spot.is_none());
    }
}
