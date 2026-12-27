// SPDX-License-Identifier: AGPL-3.0-only
//! Handle a rapid drag back across the preceding pointer move.
use super::{GROUND_Y, Motion, Vec2, curve, follow};

#[derive(Default)]
pub(super) struct DragTurn {
    approach: Vec2,
    anchor: Vec2,
    held: Vec2,
    speed: f32,
    age: f32,
    active: bool,
    side: f32,
    blend: f32,
    settle: f32,
    landing: Option<Landing>,
}

struct Landing {
    side: f32,
    age: f32,
    travel: f32,
    edit: bool,
    folded: bool,
}

impl Motion {
    pub(crate) fn drag_landing(&self) -> Option<(f32, f32, bool, bool)> {
        let bound = self.drag_turn.landing.as_ref()?;
        let weight = curve(0.20, 0., bound.travel) * self.settings.drag_close;
        let allowed = if bound.edit {
            self.over_text()
        } else {
            self.settings.drag
        };
        (self.settings.reposition && weight > 0. && allowed).then_some((
            bound.side * weight,
            bound.age,
            bound.edit,
            bound.folded,
        ))
    }
    pub(super) fn project_drag(&self, mut gap: Vec2) -> Vec2 {
        let turn = &self.drag_turn;
        gap.x += (36. * turn.blend.signum() - gap.x) * curve(0., 1., turn.blend.abs());
        // A turn towards the viewer should not lift the whole body a
        // second time after the protected line has already been cleared.
        gap.y *= 1. - 0.65 * turn.settle;
        gap
    }

    pub(super) fn sample_drag_turn(&mut self, delta: Vec2, dt: f32, wheel: i32) {
        const WINDOW: f32 = 0.12;
        let turn = &mut self.drag_turn;
        // A secondary button cannot replace a still-held primary drag.
        let fresh = self.fresh_press && (!self.dragging || self.buttons == 1);
        // Keep the press and the turn in physical pixels. Changing monitors
        // rescales the reported span, but cannot move either endpoint.
        let width = 190. * self.pixels_per_unit * self.density;
        let delta_px = delta * self.density;
        let held = if let Some(span) = self.from_press {
            let p = span * self.density;
            Vec2::new(p.x.round(), p.y.round())
        } else if fresh {
            Vec2::ZERO
        } else if self.buttons & 1 != 0 {
            turn.held + delta_px
        } else {
            turn.held
        };
        let leg = if fresh { held } else { held - turn.held };
        turn.held = held;
        // The next part of the drag can arrive in single-pixel ticks.
        // Compare net travel from the turn, not one frame's distance.
        let continued = (self.dragging || self.from_release.is_some())
            && leg != Vec2::ZERO
            && (held - turn.anchor).length() > self.settings.drag_resume_px * self.density;
        let moving_on = continued
            || (!self.dragging
                && self.clearance_left == 0.
                && self
                    .release_delta
                    .length()
                    .max(self.from_release.unwrap_or(delta).length())
                    > self.settings.release_px);
        let handoff = turn.active && continued && !fresh && !self.roll.active;
        if fresh || moving_on || self.rest > 1. {
            turn.active = false;
        }
        if fresh {
            // Split the approach from the held travel at the actual down
            // point. Never carry an approach across two presses.
            turn.age = 0.;
            turn.speed = 0.;
            turn.approach = if self.buttons == 1 {
                delta_px - held
            } else {
                Vec2::ZERO
            };
        }
        if wheel != 0 || self.roll.active {
            turn.approach = Vec2::ZERO;
            turn.active = false;
        }
        let clear = self.dragging || self.clearance_left > 0.;
        // A stroke can cross an entire input in a single pointer sample.
        // Keep momentum from the approach if the two legs almost cancel.
        // Ordinary continuous motion, including slow reversals, stays on
        // the tracking spring and consumes any remaining landing.
        if fresh || wheel != 0 || self.roll.active || self.fall > 0. || self.buttons & 6 != 0 {
            turn.landing = None;
        } else if let Some(bound) = &mut turn.landing {
            bound.age += dt;
            bound.travel += delta_px.length() / width;
            if bound.age >= 0.55 || bound.travel >= 0.20 {
                turn.landing = None;
            }
        }
        if clear
            && turn.age < WINDOW
            && leg.x.abs() > width
            && held.x.abs() > width
            && held.y.abs() < width * 0.25
            && wheel == 0
            && !self.roll.active
            && self.buttons & 6 == 0
        {
            let net = held.x + turn.approach.x;
            let folded = net.abs() < width * 0.5 && turn.approach.x.abs() > width;
            let side = if folded {
                turn.approach.x.signum()
            } else {
                net.signum()
            };
            let edit = if self.dragging {
                self.text_press
            } else {
                self.released_text
            };
            turn.landing = Some(Landing {
                age: 0.,
                travel: 0.,
                side,
                edit,
                folded,
            });
        }
        // Only a fast, uninterrupted continuation belongs to the initial
        // crossing. Lock the anchor on pause, slowdown or reversal, even
        // inside the acquisition window. Never re-arm until the next press.
        if turn.speed > 0.
            && (leg.x * turn.approach.x >= 0.
                || leg.x.abs() < dt * (turn.speed * 0.5).max(width / WINDOW)
                || leg.y.abs() >= leg.x.abs() * 0.5)
        {
            turn.age = WINDOW;
        }
        // Read the cumulative held distance once per physical sample, not
        // the length of one integration substep. A rapid crossing can span
        // multiple frames, and its net direction can change along the way.
        if clear && turn.age < WINDOW && turn.approach.x.abs() > width {
            let net = turn.approach + held;
            // Both legs must be substantial. The net movement determines
            // the flank, but only held travel can qualify as a drag.
            if held.x.abs() > width
                && held.y.abs() < held.x.abs() * 0.5
                && held.x * turn.approach.x < 0.
                && net.x.abs() > 0.5 * width
            {
                turn.anchor = held;
                turn.speed = turn.speed.max(leg.x.abs() / dt);
                turn.side = net.x.signum();
                turn.active = true;
            }
        }
        if turn.active && clear {
            // A small reversal can otherwise re-aim the shoulders along
            // the previous drag leg while the flank itself stays put.
            let net = turn.approach + turn.anchor;
            self.aim = net.x.atan2(net.y / GROUND_Y);
        }
        turn.age = (turn.age + dt).min(1.);
        let settled = if turn.active && !clear { 1. } else { 0. };
        follow(&mut turn.settle, settled, 22., dt);
        if handoff && !turn.active {
            self.resume_drag_tracking();
            self.drag_turn.blend = 0.;
        } else {
            let target = if turn.active && clear { turn.side } else { 0. };
            let step = dt / if target == 0. { 0.13 } else { 0.055 };
            turn.blend += (target - turn.blend).clamp(-step, step);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::vec2;

    #[cfg(windows)]
    #[test]
    fn a_crossing_keeps_its_physical_anchor_until_the_resume_threshold() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (src, dst) in [(96, 96), (96, 192), (120, 144), (192, 96)] {
                for limit in [0., 3.5, 12., 60.] {
                    let mut m = Motion::new();
                    m.settings.drag_resume_px = limit;
                    let k = src as f32 / 96.;
                    m.set_dpi(src);
                    m.set_scale(0.8 * k);
                    m.advance(dt, -600. * k, 170. * k, 1, 0);
                    let x = (351. * k).round();
                    m.primary_offsets(Some(vec2(x, 0.)), None);
                    m.advance(dt, x, 0., 1, 0);
                    assert!(m.drag_turn.active);
                    if src != dst {
                        m.reset_chase();
                        m.set_dpi(dst);
                        m.set_scale(0.8 * dst as f32 / 96.);
                    }
                    // Both samples still fall in the 120 ms crossing window.
                    let edge = (limit * dst as f32 / 96.).floor();
                    m.primary_offsets(Some(vec2(x + edge, 0.)), None);
                    m.advance(dt, edge, 0., 1, 0);
                    assert!(m.drag_turn.active);
                    m.primary_offsets(Some(vec2(x + edge + 1., 0.)), None);
                    m.advance(dt, 1., 0., 1, 0);
                    assert!(!m.drag_turn.active);
                    m.primary_offsets(Some(vec2(x, 0.)), None);
                    m.advance(dt, -edge - 1., 0., 1, 0);
                    assert!(!m.drag_turn.active);
                }
            }
        }
    }

    #[test]
    fn a_small_reversal_or_a_live_change_does_not_turn_a_stationary_drag() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut m = Motion::new();
            m.set_scale(0.8);
            m.advance(dt, -600., 170., 1, 0);
            m.advance(dt, 350., 0., 1, 0);
            for dx in [-1., 1.] {
                m.advance(dt, dx, 0., 1, 0);
            }
            for _ in 0..hz / 2 {
                m.advance(dt, 0., 0., 1, 0);
            }
            assert!(m.yaw < -0.15 && m.hotspot(152).0 < 52);
            m.advance(dt, 3., 0., 1, 0);
            let mut cfg = m.settings.clone();
            cfg.drag_resume_px = 0.;
            m.apply_settings(cfg.clone());
            for mask in [1, 3, 1, 5, 1] {
                m.advance(dt, 0., 0., mask, 0);
                assert!(m.drag_turn.active);
            }
            m.advance(dt, -1., 0., 1, 0);
            assert!(!m.drag_turn.active);
            cfg.drag = false;
            m.apply_settings(cfg);
            assert!(!m.is_dragging() && m.drag_turn.blend == 0.);
        }
    }

    #[test]
    fn resuming_a_crossing_drag_releases_the_old_flank_before_button_up() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (side, text) in [(1., false), (-1., true)] {
                for speed in [180, 500, 900, 1500] {
                    let mut m = Motion::new();
                    m.set_scale(0.8);
                    m.context(text, false, 0, 0., 0.);
                    m.from_press = Some(Vec2::ZERO);
                    m.advance(dt, -600. * side, 170., 1, 0);
                    m.context(false, false, 0, 0., 0.);
                    let start = 350. * side;
                    m.from_press = Some(vec2(start, 0.));
                    m.advance(dt, start, 0., 1, 0);
                    // Tremor below the travel threshold must retain the turn.
                    for _ in 0..hz / 8 {
                        for dx in [2., -2.] {
                            m.advance(dt, dx, 0., 1, 0);
                        }
                    }
                    let mut x = m.hotspot(152).0;
                    assert!((x as f32 - 76.) * side < -25.);
                    for mask in [3, 1, 5, 1] {
                        m.advance(dt, 0., 0., mask, 0);
                        assert_eq!(m.hotspot(152).0, x);
                    }
                    for i in 1..=hz {
                        let dx = i * speed / hz - (i - 1) * speed / hz;
                        m.advance(dt, dx as f32 * side, 0., 1, 0);
                        assert!(m.is_dragging() && m.over_text() == text);
                        let next = m.hotspot(152).0;
                        assert!(x.abs_diff(next) <= (200. * dt).ceil() as u32 + 1);
                        x = next;
                    }
                    assert!(
                        (x as f32 - 76.) * side > 25.,
                        "{hz} Hz, {speed}, {side}, {x}"
                    );
                    assert!(m.yaw.sin() * side > 0.95);
                    for _ in 0..hz {
                        m.advance(dt, 0., 0., 0, 0);
                        let next = m.hotspot(152).0;
                        assert!(x.abs_diff(next) <= 2);
                        x = next;
                    }
                }
            }
        }
    }
}
