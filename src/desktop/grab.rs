// SPDX-License-Identifier: AGPL-3.0-only
//! Transfer from ordinary pursuit to a two-paw hold without making
//! the cursor-relative contact solution the cat's world position.
use crate::{
    pose::{self, Pose, Vec2},
    raster::smooth,
};

#[derive(Default)]
pub(super) struct Approach {
    holding: bool,
    anchor: Option<Vec2>,
    approach: f32,
    active: bool,
    settle: f32,
    contact: f32,
    stride: f32,
    walking: f32,
}

impl Approach {
    pub fn release(&mut self) {
        // Preserve only the previous stride budget until the free path
        // catches up to the last visible hold. No extended drag timer.
        self.settle = 0.;
        self.contact = 0.;
        self.holding = false;
        self.anchor = None;
    }

    // At overlap the visible feet are a better starting point than the
    // cursor hotspot. Let the first step grow from that exact position.
    pub fn transfer(
        &mut self,
        ball: Option<Vec2>,
        last: Option<Vec2>,
        waiting: bool,
        n: f32,
        dt: f32,
    ) -> Option<(Vec2, f32)> {
        let Some(ball) = ball else {
            self.anchor = None;
            self.holding = false;
            return None;
        };
        if !self.holding {
            self.holding = true;
            self.approach = 0.;
            self.contact = 0.;
            self.anchor = last.filter(|p| (*p - ball).length() < n * 0.38);
        }
        if !waiting {
            self.approach = (self.approach + dt / 0.21).min(1.);
        }
        self.anchor.map(|p| (p, smooth(self.approach)))
    }

    pub fn advance(
        &mut self,
        enabled: bool,
        down: bool,
        delta: Option<Vec2>,
        size: f32,
        load: f32,
        dt: f32,
    ) -> f32 {
        if enabled && down {
            self.active = true;
            self.settle = 0.72;
        }
        if !self.active {
            return 1.;
        }
        let near = delta.map_or(1., |d| smooth((0.72 - d.length() / size) / 0.31));
        // A long hold becomes a drag on the same planted wrists. Don't
        // restart the reach as the motion controller switches lanes.
        if delta.is_none() && load > 0.75 {
            self.contact = 1.;
        }
        let target = if down && load > 0.001 {
            near
        } else if !down {
            self.contact
        } else {
            0.
        };
        self.contact += (target - self.contact).clamp(-dt / 0.12, dt / 0.17);
        if !down || !enabled {
            self.settle = (self.settle - dt).max(0.);
        }
        smooth(self.contact) * near
    }

    pub fn place(
        &mut self,
        target: Vec2,
        last: Option<Vec2>,
        size: f32,
        speed: f32,
        dt: f32,
        attached: bool,
    ) -> Vec2 {
        if !self.active {
            return target;
        }
        let previous = last.unwrap_or(target);
        let delta = target - previous;
        let length = delta.length();
        let pace = if self.anchor.is_some() && self.approach < 1. {
            1.95
        } else {
            3.2
        };
        let limit = (size * pace + 1.9 * length).min(1550. * speed) * dt;
        let step = if attached || length <= limit {
            delta
        } else {
            delta * (limit / length)
        };
        if self.settle == 0. && (attached || length <= limit + 0.01) {
            *self = Self::default();
        }
        self.stride = (self.stride + (step.length() / size / 0.37).min(dt * 4.7)).fract();
        let move_weight = if attached {
            0.
        } else {
            smooth(step.length() / (dt * size))
        };
        self.walking += (move_weight - self.walking) * (1. - (-dt * 22.).exp());
        previous + step
    }

    pub fn gait(&self, p: &mut Pose, amount: f32) {
        if !self.active || self.walking < 0.01 {
            return;
        }
        let mut walk = pose::walk(self.stride, 1.);
        walk.eye_open = p.eye_open;
        *p = p.lerp(&walk, (1. - amount) * self.walking);
    }
}

#[cfg(test)]
mod tests {
    use crate::desktop::{Input, Pet};
    use crate::pose::vec2;

    #[test]
    fn the_first_grip_cannot_skip_the_approach_even_when_the_pointer_is_far_ahead() {
        for (toy, offset, gap) in [
            (false, 512., 0.),
            (true, 512., 0.),
            (false, 0., 205.),
            (true, 0., 205.),
        ] {
            let mut p = Pet::new();
            let cfg = &mut p.scene.motion.settings;
            cfg.cursor = if toy { "native" } else { "yarn" }.into();
            cfg.toys_enabled = toy;
            cfg.toy_count = 1;
            cfg.cursor_mode = false;
            cfg.follow_gap = gap;
            cfg.follow_speed = 0.27;
            cfg.follow_ms = 165;
            cfg.follow_position = 1;
            cfg.yarn_collision = true;
            p.sync_tracking();
            let mut planted = false;
            let mut ramp = false;
            for t in -165..205 {
                let x = if t < 0 {
                    820. - offset
                } else {
                    820. + (t as f32 - 38.).clamp(0., 47.) * 2.
                };
                let i = Input {
                    paint: 1,
                    dt: 1. / 60.,
                    points: 112.,
                    scale: 1.,
                    x,
                    y: 382.,
                    left: x,
                    right: 1920. - x,
                    top: 382.,
                    bottom: 610.,
                    buttons: u8::from((0..150).contains(&t)),
                    ..Input::default()
                };
                if t == 0 && toy {
                    p.toys.balls[0].pos = vec2(x, 382.);
                }
                let last = p.last_ground.unwrap_or_default();
                p.sample(i);
                if t >= 0 {
                    let at = p.last_ground.unwrap();
                    let distance = (at - last).length();
                    assert!(
                        distance <= 7.01,
                        "skipped stride {distance} at {t}, toy {toy}, gap {gap}"
                    );
                    let load = p.scene.render.paw_support;
                    if (at - vec2(x, 382.)).length() > 95. {
                        assert!(load < 0.1);
                    }
                    ramp |= (0.05..0.94).contains(&load);
                    planted |= t < 150 && load > 0.97;
                }
            }
            assert!(
                ramp && planted,
                "approach={ramp} planted={planted} toy={toy}"
            );
        }
    }
}
