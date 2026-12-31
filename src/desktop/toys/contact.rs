// SPDX-License-Identifier: AGPL-3.0-only
//! A hit belongs to the painted paw and the toy it actually touches.
//! Cursor release and flight timers only identify candidate strikes.
use super::*;
use crate::{Scene, desktop::Frame, motion::Motion};

struct Tap {
    index: usize,
    mark: Vec2,
    heading: f32,
    swing: Option<u32>,
    elapsed: f32,
    spent: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Probe {
    Tap(f32),
    Toss,
    Hunt { last: bool, swept: Option<Vec2> },
    Slip,
    Lure,
}

#[derive(Clone, Copy)]
pub(super) struct Flash {
    pub index: usize,
    pub normal: Vec2,
    pub strength: f32,
}

#[derive(Default)]
pub(super) struct Contact {
    tap: Option<Tap>,
    pub probe: Option<Probe>,
    pub flash: Option<Flash>,
}

impl Contact {
    pub fn active(&self) -> bool {
        self.tap.is_some() || self.flash.is_some()
    }
    pub fn waiting_ball(&self) -> Option<usize> {
        self.tap
            .as_ref()
            .filter(|tap| !tap.spent)
            .map(|tap| tap.index)
    }
    pub fn cancel_tap(&mut self) {
        self.tap = None;
    }
    pub fn arm(&mut self, index: usize, mark: Vec2, heading: f32) {
        self.tap = Some(Tap {
            index,
            mark,
            heading,
            swing: None,
            elapsed: 0.,
            spent: false,
        });
    }
    pub fn advance(&mut self, cfg: &Settings, count: usize, dt: f32) {
        self.probe = None;
        if let Some(tap) = &mut self.tap {
            tap.elapsed += dt;
            if !cfg.actions_enabled
                || !cfg.strike_enabled
                || !cfg.follow_enabled
                || tap.index >= count
                || tap.elapsed > 1.5
            {
                self.tap = None;
            }
        }
        if let Some(flash) = &mut self.flash {
            flash.strength -= dt * 1000. / cfg.impact_ms;
            if flash.strength <= 0.
                || !cfg.impact_fx
                || !cfg.strike_enabled
                || !cfg.actions_enabled
                || flash.index >= count
            {
                self.flash = None;
            }
        }
    }
}

impl World {
    pub(in crate::desktop) fn tap_target(&mut self, motion: &Motion) -> Option<(Vec2, f32)> {
        let tap = self.contact.tap.as_mut()?;
        let Some((_, phase)) = motion.strike() else {
            if tap.swing.is_some() || (!motion.pending_strike() && tap.elapsed > 0.10) {
                self.contact.cancel_tap();
            }
            return None;
        };
        if *tap.swing.get_or_insert(motion.swing_id) != motion.swing_id {
            self.contact.cancel_tap();
            return None;
        }
        if !tap.spent && (0.24..=0.64).contains(&phase) {
            self.contact.probe = Some(Probe::Tap(tap.heading));
        }
        Some((tap.mark, self.balls.get(tap.index)?.radius))
    }

    // Convert the same toe positions used to paint the cat into logical
    // desktop coordinates. A fold, wind-up or resting partner cannot hit.
    fn touched(scene: &Scene, frame: &Frame, i: Input, toy: &Toy) -> Option<Vec2> {
        let hit = scene.render.strike?;
        if hit.reach <= 0.01 || frame.pixels == 0 {
            return None;
        }
        let origin = vec2(i.x + frame.x, i.y + frame.y);
        let units = i.points / frame.pixels as f32;
        let cat = &scene.cats[scene.index];
        let toe = 3.6 * cat.paw * cat.cursor_scale * i.points / 190.;
        let (center, r) = toy.circle();
        let delta = scene
            .render
            .forepaws
            .iter()
            .enumerate()
            .filter(|(j, _)| hit.mask & (1 << j) != 0)
            .map(|(_, &(x, y))| origin + vec2(x, y) * units - center)
            .min_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?;
        if delta.length() > r + toe {
            return None;
        }
        Some(if delta.length_squared() < 0.01 {
            vec2(0., -1.)
        } else {
            delta.normalize_or_zero()
        })
    }

    pub(in crate::desktop) fn finish_contact(
        &mut self,
        scene: &Scene,
        frame: &Frame,
        i: Input,
        areas: &[DisplayRect],
    ) {
        let cfg = &scene.motion.settings;
        if let Some(probe) = self.contact.probe.take() {
            let index = match probe {
                Probe::Tap(_) => self
                    .contact
                    .tap
                    .as_ref()
                    .map_or(self.which, |tap| tap.index),
                _ => self.which,
            };
            if let Some(ball) = self.balls.get(index) {
                let normal = match probe {
                    // Screen overlap from above is not contact. For a pass
                    // over the ball only the 3D sweep can trigger a hit.
                    Probe::Hunt { swept, .. } if self.solo.impact == Landing::Overrun => swept,
                    Probe::Hunt { swept, .. } => {
                        swept.or_else(|| Self::touched(scene, frame, i, ball))
                    }
                    Probe::Lure if self.grab.is_none() => None,
                    _ => Self::touched(scene, frame, i, ball),
                };
                if let Some(normal) = normal {
                    let impulse = match probe {
                        Probe::Tap(yaw) => {
                            if let Some(tap) = &mut self.contact.tap {
                                tap.spent = true;
                            }
                            let angle = (yaw.cos() * GROUND_Y).atan2(yaw.sin())
                                + (2. * self.next() - 1.) * std::f32::consts::FRAC_PI_6;
                            self.protected = Some((index, 0.42));
                            Some(vec2(angle.cos(), angle.sin()) * 420.)
                        }
                        Probe::Toss => {
                            self.balls[index].flight_left = FLIGHT_TIME;
                            Some(self.solo.bat(self.dir, i.points, cfg) * 0.68)
                        }
                        Probe::Hunt { last, .. } => {
                            self.solo.landed = true;
                            self.release_point = ball.pos;
                            self.solo.escaped = match self.solo.impact {
                                Landing::Hug => {
                                    !self.rig.aligned(
                                        self.solo.landing,
                                        ball.pos,
                                        ball.radius,
                                        i.points,
                                    ) || ball.lift > ball.radius * 0.25
                                }
                                Landing::Pin => (ball.pos - self.solo.mark).length() > ball.radius,
                                Landing::Deflect | Landing::Overrun => true,
                            };
                            Some(if self.solo.escaped {
                                self.balls[index].flight_left = FLIGHT_TIME;
                                self.solo.miss_velocity(self.yaw, i.points, cfg)
                            } else {
                                self.balls[index].flight_left = 0.;
                                self.balls[index].lift = 0.;
                                if last {
                                    // Contact on the final sample must enter the
                                    // hold on this frame, even at a low refresh rate.
                                    self.behavior.flight = None;
                                    self.enter(Phase::Catch);
                                }
                                Vec2::ZERO
                            })
                        }
                        Probe::Slip => {
                            self.solo.power = self.next();
                            self.solo.deflection = self.next();
                            self.balls[index].flight_left = FLIGHT_TIME;
                            Some(self.solo.miss_velocity(self.yaw, i.points, cfg))
                        }
                        Probe::Lure => {
                            // The player keeps ownership of a hand-held ball.
                            self.lure.caught = true;
                            None
                        }
                    };
                    if cfg.impact_fx && cfg.strike_enabled {
                        self.contact.flash = Some(Flash {
                            index,
                            normal,
                            strength: 1.,
                        });
                    }
                    if let Some(v) = impulse {
                        let b = &mut self.balls[index];
                        b.velocity = v;
                        if v != Vec2::ZERO {
                            // Show separation on this very frame. Leave
                            // normal drag and the next step to simulation.
                            let old = b.pos;
                            let instant = i.dt.clamp(0., 0.1).min(b.radius * 0.22 / v.length());
                            b.step(instant, Board::desktop(i, areas), 0.);
                            b.art.roll(b.pos - old, b.radius);
                            b.art.raster_on_floor(
                                &b.model,
                                b.radius * i.scale,
                                Some(cfg.shadow_strength),
                            );
                        }
                    }
                } else if matches!(probe, Probe::Hunt { last: true, .. }) {
                    // A toy which left the fixed landing spot was never hit.
                    self.solo.landed = true;
                    self.solo.escaped = true;
                    self.release_point = self.solo.mark;
                }
            }
        }
        if let Some(flash) = self.contact.flash
            && let Some(b) = self.balls.get_mut(flash.index)
        {
            b.art
                .hit_flash(b.radius * i.scale, flash.normal, flash.strength);
        }
    }
}
