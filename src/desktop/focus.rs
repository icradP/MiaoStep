// SPDX-License-Identifier: AGPL-3.0-only
//! A stationary, awake pet can watch one patch of change on its display.
//! The platform supplies a tiny brightness grid, never a full desktop frame.
use super::layout::DisplayRect;
use crate::pose::{Vec2, vec2};
use std::sync::atomic::{AtomicU8, Ordering};

// Only a coarse status crosses into the settings service. The sampled
// grid and desktop coordinates remain private to the animation engine.
static STATUS: AtomicU8 = AtomicU8::new(0);
pub(crate) fn status() -> &'static str {
    match STATUS.load(Ordering::Relaxed) {
        1 => "unavailable",
        2 => "starting",
        3 => "observing",
        4 => "tracking",
        _ => "idle",
    }
}

#[derive(Clone, Copy)]
pub(super) struct Aim {
    pub point: Vec2,
    pub edge: f32,
    pub active: bool,
}

impl super::Pet {
    pub(crate) fn check_screen_access(&self) -> bool {
        let cfg = &self.scene.motion.settings;
        self.parked
            && cfg.actions_enabled
            && cfg.gaze_enabled
            && cfg.screen_gaze
            && self.focus.available.is_none()
    }

    pub(super) fn parked_target(&mut self, input: super::Input, ground: Vec2, origin: Vec2) -> Aim {
        let pointer = vec2(input.x, input.y);
        let motion = &self.scene.motion;
        let cfg = &motion.settings;
        let held = self.toys.held().map(|(p, _)| p);
        let play = self.toys.action;
        let idle = self.parked
            && cfg.actions_enabled
            && cfg.gaze_enabled
            && cfg.pet_visible
            && !self.pickup.active()
            && !self.roam.active()
            && !self.handoff.active()
            && play.is_none()
            && held.is_none()
            && self
                .last_ground
                .is_some_and(|old| (ground - old).length() < 0.5)
            && motion.parked_attention() > 0.01;
        self.focus.update(
            idle && cfg.screen_gaze && motion.rest_seconds() >= 0.22,
            ground,
            pointer,
            input.points,
            cfg.focus_nearest,
            input.dt.clamp(0., 0.1),
        );
        let target = if self.pickup.active() {
            None
        } else if let Some(action) = play {
            Some(action.look)
        } else if held.is_some() {
            held
        } else if let Some(look) = self.toys.appeal_target().filter(|_| cfg.gaze_enabled) {
            Some(look)
        } else if let Some(look) = self.roam.look().filter(|_| cfg.gaze_enabled) {
            Some(look)
        } else if idle {
            let ball = self.toys.balls.iter().min_by(|a, b| {
                (a.pos - ground)
                    .length_squared()
                    .total_cmp(&(b.pos - ground).length_squared())
            });
            self.focus
                .target(cfg.screen_gaze, ball.map_or(pointer, |b| b.pos))
        } else {
            None
        };
        let p = target.unwrap_or(ground);
        let edge = self
            .displays
            .pointer(super::Input {
                x: p.x,
                y: p.y,
                top: input.top + p.y - pointer.y,
                ..input
            })
            .top;
        Aim {
            point: p - pointer - origin,
            edge,
            active: target.is_some(),
        }
    }
}

pub(crate) const WIDTH: usize = 96;
pub(crate) const HEIGHT: usize = 54;
pub(crate) const CELLS: usize = WIDTH * HEIGHT;

#[derive(Clone, Copy)]
struct Seat {
    ground: Vec2,
    pointer: Vec2,
    points: f32,
    nearest: bool,
}

#[derive(Default)]
pub(crate) struct Focus {
    seat: Option<Seat>,
    available: Option<bool>,
    display: Option<DisplayRect>,
    previous: Vec<u8>,
    previous_pointer: Option<Vec2>,
    fixation: Option<Vec2>,
    hold: f32,
    lock: f32,
}

impl Focus {
    pub(super) fn motion_point(&self) -> Option<Vec2> {
        self.fixation.filter(|_| self.available == Some(true))
    }
    pub(crate) fn report(&self) {
        let code = if self.available == Some(false) {
            1
        } else if self.seat.is_none() {
            0
        } else if self.previous.is_empty() {
            2
        } else if self.fixation.is_some() {
            4
        } else {
            3
        };
        STATUS.store(code, Ordering::Relaxed);
    }
    pub(super) fn update(
        &mut self,
        enabled: bool,
        ground: Vec2,
        pointer: Vec2,
        n: f32,
        nearest: bool,
        dt: f32,
    ) {
        if !enabled
            || self
                .seat
                .is_some_and(|s| s.nearest != nearest || (s.ground - ground).length() > 1.)
        {
            self.clear();
        }
        self.seat = enabled.then_some(Seat {
            ground,
            pointer,
            points: n,
            nearest,
        });
        self.hold = (self.hold - dt).max(0.);
        self.lock = (self.lock - dt).max(0.);
        if self.hold <= 0. {
            self.fixation = None;
        }
    }

    fn clear(&mut self) {
        self.previous = Vec::new();
        self.display = None;
        self.previous_pointer = None;
        self.fixation = None;
        self.lock = 0.;
        self.hold = 0.;
    }

    pub(crate) fn wanted(&self) -> Option<Vec2> {
        self.seat.map(|s| s.ground)
    }

    pub(crate) fn access(&mut self, available: bool) {
        self.available = Some(available);
        if !available {
            self.clear();
        }
    }

    // An authorized but quiet screen means a relaxed face. Only use the
    // fallback when screen observation is disabled or inaccessible.
    pub(super) fn target(&self, use_screen: bool, fallback: Vec2) -> Option<Vec2> {
        if use_screen && self.available == Some(true) {
            self.fixation
        } else {
            Some(fallback)
        }
    }

    pub(crate) fn sample(&mut self, display: DisplayRect, grid: &[u8]) {
        let Some(seat) = self.seat else {
            return;
        };
        if grid.len() != CELLS
            || display.left >= display.right
            || display.top >= display.bottom
            || !(display.left..=display.right).contains(&seat.ground.x)
            || !(display.top..=display.bottom).contains(&seat.ground.y)
        {
            return;
        }
        self.available = Some(true);
        if self.display != Some(display) {
            self.clear();
            self.display = Some(display);
            self.previous.extend_from_slice(grid);
            self.previous_pointer = Some(seat.pointer);
            return;
        }
        let origin = vec2(display.left, display.top);
        let cell = vec2(
            (display.right - display.left) / WIDTH as f32,
            (display.bottom - display.top) / HEIGHT as f32,
        );
        let position = |i: usize| {
            origin
                + vec2(
                    cell.x * ((i % WIDTH) as f32 + 0.5),
                    cell.y * ((i / WIDTH) as f32 + 0.5),
                )
        };
        let old = self
            .previous_pointer
            .replace(seat.pointer)
            .unwrap_or(seat.pointer);
        let mut changed = [false; CELLS];
        for (i, (&a, &b)) in grid.iter().zip(&self.previous).enumerate() {
            if a.abs_diff(b) < 9 {
                continue;
            }
            let p = position(i);
            // Ignore cursor trails, hover feedback and our own idle breathing.
            let radius = cell.x.max(cell.y).max(16.) * 1.75;
            changed[i] = (p - seat.pointer).length() > radius
                && (p - old).length() > radius
                && (p - seat.ground + vec2(0., seat.points * 0.16)).length() > seat.points * 0.40;
        }
        // Flood fill separates distant regions so two windows never pull
        // the gaze towards an empty point halfway between them.
        let mut stack = Vec::new();
        let mut best = None;
        let mut score = 0.;
        for first in 0..CELLS {
            if !changed[first] {
                continue;
            }
            changed[first] = false;
            stack.push(first);
            let mut sum = Vec2::ZERO;
            let mut area = 0;
            let mut entering = 0_u32;
            let mut leaving = 0_u32;
            let mut energy = 0_u32;
            while let Some(i) = stack.pop() {
                sum += position(i);
                area += 1;
                let x = i % WIDTH;
                let y = i / WIDTH;
                energy += u32::from(grid[i].abs_diff(self.previous[i]));
                for row in y.saturating_sub(1)..=(y + 1).min(HEIGHT - 1) {
                    for col in x.saturating_sub(1)..=(x + 1).min(WIDTH - 1) {
                        let j = row * WIDTH + col;
                        // When an object moves there are two changed
                        // patches. Prefer the one gaining visible detail.
                        entering += u32::from(grid[i].abs_diff(grid[j]));
                        leaving += u32::from(self.previous[i].abs_diff(self.previous[j]));
                        if std::mem::take(&mut changed[j]) {
                            stack.push(j);
                        }
                    }
                }
            }
            if area < 2 || area < 4 && energy < 60 {
                continue;
            }
            let center = sum / area as f32;
            // A small hover highlight can straddle the cursor exclusion
            // circle, leaving just the corners of a button in the grid.
            if area < 12
                && (center - seat.pointer)
                    .length()
                    .min((center - old).length())
                    < cell.length().max(16.) * 2.25
            {
                continue;
            }
            let distance = (center - seat.ground).length();
            let mut value = if seat.nearest {
                1. / distance.max(cell.length())
            } else {
                area as f32
            };
            if leaving > entering * 2 + 48 {
                value *= 0.16;
            }
            let same = self
                .fixation
                .is_some_and(|p| (p - center).length() < cell.length() * 8.);
            if same {
                value *= 1.32;
            }
            if value > score {
                score = value;
                best = Some((center, same));
            }
        }
        self.previous.copy_from_slice(grid);
        if let Some((point, same)) = best {
            if !same && self.lock > 0. {
                return;
            }
            if !same {
                self.lock = 0.28;
            }
            self.fixation = Some(match self.fixation {
                Some(p) if same => p.lerp(point, 0.82),
                _ => point,
            });
            self.hold = 1.25;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Input, Pet};

    const DISPLAY: DisplayRect = DisplayRect {
        left: -960.,
        top: -200.,
        right: 0.,
        bottom: 340.,
    };
    fn paint(grid: &mut [u8], x: usize, y: usize, size: usize) {
        for row in y..y + size {
            for i in x..x + size {
                grid[row * WIDTH + i] ^= 255;
            }
        }
    }

    #[test]
    fn largest_or_nearest_selects_one_region_on_the_cats_screen() {
        for near in [false, true] {
            let mut f = Focus::default();
            let mut grid = [0; CELLS];
            let cat = vec2(-480., 170.);
            let pointer = vec2(-850., -100.);
            f.update(true, cat, pointer, 100., near, 0.1);
            f.sample(DISPLAY, &grid);
            paint(&mut grid, 8, 7, 6);
            paint(&mut grid, 47, 35, 4);
            paint(&mut grid, 20, 42, 1);
            f.sample(DISPLAY, &grid);
            assert_eq!(f.fixation, None, "hover, self or isolated noise");
            paint(&mut grid, 80, 8, 8);
            paint(&mut grid, 34, 34, 4);
            f.sample(DISPLAY, &grid);
            let target = if near {
                vec2(-600., 160.)
            } else {
                vec2(-120., -80.)
            };
            assert_eq!(f.fixation, Some(target));
            paint(&mut grid, 1, 41, 10);
            f.sample(DISPLAY, &grid);
            assert_eq!(f.fixation, Some(target), "lock prevents flicker");
            for _ in 0..14 {
                f.update(true, cat, pointer, 100., near, 0.1);
            }
            assert_eq!(f.target(true, pointer), None);
            f.access(false);
            assert_eq!(f.target(true, pointer), Some(pointer));
            assert!(f.previous.is_empty());
            f.update(false, cat, pointer, 100., near, 0.1);
            f.sample(DISPLAY, &grid);
            assert!(f.previous.is_empty() && f.wanted().is_none());
        }
    }

    fn input(x: f32, y: f32) -> Input {
        Input {
            dt: 1. / 30.,
            x,
            y,
            left: x,
            top: y,
            right: 960. - x,
            bottom: 540. - y,
            points: 120.,
            scale: 1.,
            paint: 1,
            ..Input::default()
        }
    }

    #[test]
    fn moving_detail_wins_over_its_old_background_and_subtle_changes_register() {
        let mut f = Focus::default();
        let mut grid = [110; CELLS];
        let cat = vec2(-480., 170.);
        let mouse = vec2(-920., 220.);
        f.update(true, cat, mouse, 100., false, 0.1);
        f.sample(DISPLAY, &grid);
        for row in 8..12 {
            grid[WIDTH * row + 18..WIDTH * row + 22].fill(122);
        }
        f.sample(DISPLAY, &grid);
        assert_eq!(f.fixation, Some(vec2(-760., -100.)));
        for _ in 0..4 {
            f.update(true, cat, mouse, 100., false, 0.1);
        }
        for row in 8..12 {
            grid[WIDTH * row + 18..WIDTH * row + 22].fill(110);
            grid[WIDTH * row + 64..WIDTH * row + 68].fill(122);
        }
        f.sample(DISPLAY, &grid);
        assert_eq!(f.fixation, Some(vec2(-300., -100.)));
    }

    #[test]
    fn the_standing_and_seated_pet_watch_without_moving_the_body() {
        let mut p = Pet::new();
        let s = &mut p.scene.motion.settings;
        s.follow_enabled = false;
        // Losing screen access during the initial glance must also cancel
        // the planned approach, even with the strongest screen preference.
        s.roam_enabled = true;
        s.roam_interest = 3;
        s.custom_rest_schedule = true;
        s.sit_after = 1.;
        s.groom = false;
        // The final sample targets the middle of a one-second stretch.
        s.parked_idle_variation = 0.;
        s.stretch_after = 6.;
        s.stretch_s = 1.;
        s.lie_after = 8.;
        let screen = DisplayRect {
            left: 0.,
            top: 0.,
            right: 960.,
            bottom: 540.,
        };
        let mut grid = [0; CELLS];
        for t in 0..65 {
            p.sample(input(480., 300.));
            if t < 5 {
                assert!(p.focus.wanted().is_none());
            } else if t > 10 {
                assert!(
                    p.focus.wanted().is_some(),
                    "lost the stationary view at {t}"
                );
            }
        }
        let ground = p.last_ground.unwrap();
        assert_eq!(p.focus.wanted(), Some(ground));
        p.focus.sample(screen, &grid);
        paint(&mut grid, 80, 15, 6);
        p.focus.sample(screen, &grid);
        for t in 0..24 {
            p.sample(Input {
                buttons: u8::from(t % 3 == 0),
                ..input(60., 260.)
            });
            assert!((p.last_ground.unwrap() - ground).length() < 0.01);
        }
        assert!(p.scene.render.gaze.forward.x > 0.3);
        p.focus.access(false);
        for _ in 0..22 {
            p.sample(input(60., 260.));
            assert!(!p.roam.active());
        }
        assert!(p.scene.render.gaze.forward.x < -0.3);
        p.scene.motion.settings.screen_gaze = false;
        p.sample(input(60., 260.));
        assert!(p.focus.wanted().is_none());
        p.scene.motion.settings.screen_gaze = true;
        for _ in 0..83 {
            p.sample(input(800., 340.));
        }
        assert!(
            p.focus.wanted().is_none(),
            "rest={} attention={}",
            p.scene.motion.rest_seconds(),
            p.scene.motion.parked_attention()
        );
    }

    #[test]
    fn a_held_toy_owns_the_gaze_even_with_an_active_screen_target() {
        let mut p = Pet::new();
        let s = &mut p.scene.motion.settings;
        s.follow_enabled = false;
        s.custom_rest_schedule = true;
        s.sit_after = 1.;
        s.groom = false;
        s.toys_enabled = true;
        s.toy_count = 1;
        s.toy_autoplay = false;
        s.toy_tease = false;
        p.sync_tracking();
        for _ in 0..55 {
            p.sample(input(480., 300.));
        }
        p.toys.balls[0].pos = vec2(150., 320.);
        for _ in 0..15 {
            p.sample(input(850., 320.));
        }
        assert!(
            p.scene.render.gaze.forward.x < -0.3,
            "idle fallback prefers ball"
        );
        p.focus.access(true);
        p.focus.fixation = Some(vec2(850., 200.));
        p.focus.hold = 1.25;
        for _ in 0..16 {
            p.sample(input(150., 320.));
        }
        assert!(p.scene.render.gaze.forward.x > 0.3);
        for _ in 0..16 {
            p.sample(Input {
                buttons: 1,
                ..input(150., 320.)
            });
        }
        assert!(p.toys.held().is_some() && p.focus.wanted().is_none());
        assert!(p.scene.render.gaze.forward.x < -0.3);
    }
}
