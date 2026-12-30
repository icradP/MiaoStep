// SPDX-License-Identifier: AGPL-3.0-only
//! The two openings are opposite views of one articulated cat. A point
//! crossing the desk at one end breaks the surface at the other on the
//! very same simulation tick.
use super::{Input, Placement, Pursuit, layout::Layout};
use crate::{
    Scene,
    model::Renderer,
    motion::{GROUND_Y, Motion, desktop_turn, wrap},
    pose::{self, Pose, Vec2, vec2, vec3},
    raster::{mix, smooth},
};
use std::f32::consts::PI;

const TAKEOFF: f32 = 0.10;
const OPEN_EXIT: f32 = 0.165;
const LAUNCH: f32 = 0.38;
const CLOSE_ENTRY: f32 = 0.555;
const LAND: f32 = LAUNCH + 0.29;
const TOTAL: f32 = LAND + 0.175;

fn ease(a: f32, b: f32, t: f32) -> f32 {
    smooth((t - a) / (b - a))
}

fn pulse(t: f32, start: f32, peak: f32, end: f32) -> f32 {
    ease(start, peak, t) * ease(end, peak, t)
}

fn bearing(axis: Vec2) -> f32 {
    axis.x.atan2(axis.y / GROUND_Y)
}

#[derive(Clone, Copy)]
struct Gate {
    mark: Vec2,
    hot: Vec2,
    axis: Vec2,
    center: Option<Vec2>,
}

impl Gate {
    fn opening(self, exit: bool) -> Vec2 {
        let span = 1. / (self.axis.x / 43.).hypot(self.axis.y / 25.);
        self.axis * if exit { -span } else { span }
    }

    fn offset(self, exit: bool, t: f32) -> Vec2 {
        // The pivot approaches the entry from behind. In the opposite
        // view it approaches the exit from in front, still underground.
        let approach = 1. - ease(TAKEOFF, LAUNCH, t);
        let travel = ease(LAUNCH - 0.14 * (LAND - LAUNCH), LAND, t);
        self.opening(exit) * (1. - approach - travel)
    }

    fn pin(&mut self, input: Input, exit: bool, displays: &Layout, placement: &mut Placement) {
        if self.center.is_some() {
            return;
        }
        // Measure at the standing end of the arc. A changing auto size
        // may change the radius but must not drag an open rim with it.
        let cursor = vec2(input.x, input.y);
        let k = input.points / 190.;
        let rest = self.mark - cursor - self.hot * k;
        let area = displays.body(input, rest, placement);
        placement.rest = None;
        let origin = placement.predict(area, rest);
        self.center = Some(cursor + origin + (vec2(95., 126.) + self.opening(exit)) * k);
        placement.offset = Vec2::ZERO;
    }

    fn origin(self, input: Input, exit: bool, t: f32) -> Vec2 {
        let k = input.points / 190.;
        let opening = self.opening(exit);
        let foot = vec2(95., 126.);
        let center = self
            .center
            .unwrap_or(self.mark + (foot + opening - self.hot) * k);
        center - vec2(input.x, input.y) + (self.offset(exit, t) - foot - opening) * k
    }

    #[cfg(any(windows, test))]
    fn rescale(&mut self, ratio: f32) {
        self.mark *= ratio;
        if let Some(center) = &mut self.center {
            *center *= ratio;
        }
    }
}

#[derive(Default)]
struct Layer {
    light: super::light::Light,
    pos: Vec2,
    pixels: Vec<u32>,
    placement: Placement,
}

pub(super) struct Portal {
    entry: Gate,
    exit: Option<Gate>,
    elapsed: f32,
    touchdown: bool,
    other: Layer,
}

impl Portal {
    // A toy chase already owns world-space footholds and a fixed landing.
    // Share both portal surfaces, the aperture clock and the dive rig with
    // a cursor jump without injecting a synthetic cursor movement.
    pub(super) fn for_toy(from: Vec2, to: Vec2) -> Self {
        Self {
            entry: Gate {
                mark: from,
                hot: vec2(95., 126.),
                axis: (to - from).normalize_or_zero(),
                center: None,
            },
            exit: None,
            elapsed: 0.,
            touchdown: false,
            other: Layer::default(),
        }
    }

    pub(super) fn toy_step(&mut self, t: f32, to: Vec2, size: f32) -> Option<Vec2> {
        if t >= TOTAL {
            return None;
        }
        self.elapsed = t;
        if t >= OPEN_EXIT {
            self.exit = Some(Gate {
                mark: to,
                ..self.entry
            });
        }
        let active = self.exit.unwrap_or(self.entry);
        Some(active.mark + active.offset(self.exit.is_some(), t) * (size / 190.))
    }

    pub(super) fn translate_entry(&mut self, delta: Vec2) {
        self.other.pos += delta;
    }

    #[cfg(any(windows, test))]
    pub(super) fn change_pixel_scale(&mut self, ratio: f32) {
        self.entry.rescale(ratio);
        if let Some(exit) = &mut self.exit {
            exit.rescale(ratio);
        }
        self.other.placement.offset *= ratio;
    }

    pub fn begin(p: &Pursuit, m: &mut Motion, input: Input, step: Vec2) -> Option<Self> {
        let lag = p.behind + step - m.desktop_trail();
        if !m.settings.portal || lag.length() < m.settings.portal_min * input.points / 190. {
            return None;
        }
        let mark = vec2(input.x, input.y) - p.spacing - p.behind - step + m.take_chase_offset();
        Some(Self {
            entry: Gate {
                mark,
                hot: m.desktop_hotspot(190),
                axis: lag.normalize_or_zero(),
                center: None,
            },
            exit: None,
            elapsed: 0.,
            touchdown: false,
            other: Layer::default(),
        })
    }

    pub fn advance(
        &mut self,
        p: &mut Pursuit,
        input: Input,
        centered: f32,
        placement: &mut Placement,
    ) -> bool {
        self.touchdown = self.elapsed < LAND && self.elapsed + input.dt >= LAND;
        self.elapsed += input.dt;
        if self.elapsed >= TOTAL {
            return false;
        }
        let target = vec2(input.x, input.y) - p.spacing;
        // Commit before the first toe crosses. Both ends retain independent
        // desktop anchors, even when the pointer reverses or switches screens.
        if self.exit.is_none() && self.elapsed >= OPEN_EXIT {
            let delta = target - self.entry.mark;
            let axis = if delta.length() > input.points * 0.25 {
                delta.normalize_or_zero()
            } else {
                self.entry.axis
            };
            let yaw = bearing(axis);
            let hot =
                vec2(95., 126.) + vec2(yaw.sin(), yaw.cos() * GROUND_Y) * (36. * (1. - centered));
            self.exit = Some(Gate {
                mark: target,
                hot,
                axis,
                center: None,
            });
            self.other.placement = std::mem::take(placement);
        }
        let active = self.exit.unwrap_or(self.entry);
        p.behind = target - active.mark;
        let yaw = bearing(active.axis);
        p.destination = Some(if self.exit.is_some() {
            yaw
        } else {
            wrap(p.facing + desktop_turn(p.facing, yaw, 1.6, input.dt))
        });
        true
    }

    pub fn origin(
        &mut self,
        input: Input,
        ground: Vec2,
        displays: &Layout,
        placement: &mut Placement,
    ) -> Vec2 {
        if let Some(exit) = &mut self.exit {
            exit.pin(input, true, displays, placement);
            self.entry
                .pin(input, false, displays, &mut self.other.placement);
        } else {
            self.entry.pin(input, false, displays, placement);
        }
        let active = self.exit.unwrap_or(self.entry);
        ground.lerp(
            active.origin(input, self.exit.is_some(), self.elapsed),
            ease(TOTAL, LAND, self.elapsed),
        )
    }

    pub fn landing(&self) -> Option<(Vec2, f32)> {
        let exit = self.exit?;
        (self.elapsed < LAND || self.touchdown).then_some((
            exit.mark,
            ((self.elapsed - LAUNCH) / (LAND - LAUNCH)).clamp(0., 1.),
        ))
    }

    pub fn layer(&self) -> Option<(Vec2, &[u32])> {
        (self.exit.is_some() && self.elapsed < CLOSE_ENTRY && !self.other.pixels.is_empty())
            .then_some((self.other.pos, &self.other.pixels))
    }

    fn aperture(&self, exit: bool) -> f32 {
        let t = self.elapsed;
        if exit {
            ease(OPEN_EXIT, 0.222, t) * ease(LAUNCH + 0.21, LAUNCH + 0.075, t)
        } else {
            ease(0., 0.105, t) * ease(CLOSE_ENTRY, 0.463, t)
        }
    }

    fn dive(t: f32) -> Pose {
        let mut q = pose::stand();
        let coil = pulse(t, 0., 0.085, 0.156);
        let thrust = pulse(t, 0.093, 0.164, 0.251);
        let bow = pulse(t, 0.153, 0.251, 0.367);
        let dive = ease(0.154, 0.304, t);
        let reach = ease(0.144, 0.232, t);
        // The forequarters lead the turn. Let the hocks finish pushing
        // after the chest has risen, then flex the spine around the rim.
        q.squash = 1. - 0.14 * coil + 0.055 * thrust;
        q.root_pitch = -0.19 * thrust + 1.48 * dive;
        q.chest.y += -8. * coil + 3. * thrust - 5.5 * bow;
        q.chest.z += 3. * thrust + 1.6 * bow;
        q.pelvis.y += -5. * pulse(t, 0.032, 0.105, 0.169) + 5.5 * bow;
        q.pelvis.z += 3. * coil - 3. * thrust;
        q.chest_load = 0.24 * coil - 0.12 * thrust;
        q.head.y -= 11. * coil + 6. * bow + 10. * dive;
        q.head.z += 4. * thrust + 3. * reach - 4.2 * pulse(t, 0.165, 0.24, 0.307);
        q.head_pitch = 0.23 * coil + 0.38 * pulse(t, 0.108, 0.214, 0.316) + 0.69 * dive;
        q.ear_pitch = [0.28 * thrust - 0.48 * dive; 2];
        q.tail_lift = 0.92 - 0.72 * ease(0.05, 0.164, t) - 0.74 * pulse(t, 0.156, 0.278, 0.389);
        q.tail_curl_up = 0.9 - 0.72 * ease(0.072, 0.22, t) + 0.46 * dive;
        q.tail_curl_side = 0.3 * bow;
        for (i, k) in [1., -1.].into_iter().enumerate() {
            let wrist = t + k * 0.007;
            let tuck = pulse(wrist, 0.084, 0.145, 0.212);
            let extend = ease(0.14, 0.22, wrist);
            q.paws[i] = vec3(
                k * (10. - 4. * extend),
                15. * tuck + 16. * ease(0.216, 0.308, wrist),
                17. + 4. * tuck + (30. + 1.7 * k) * extend,
            );
            q.paw_curl[i] = 0.78 * tuck;
            let ankle = t - k * 0.012;
            let drive = ease(0.104, 0.18, ankle);
            let fold = pulse(ankle, 0.163, 0.248, 0.335);
            q.paws[i + 2] = vec3(
                k * (9. + 2. * fold),
                7. * drive + 7. * fold + k * 4. * dive,
                -17. - 18. * drive + 9. * fold - 4. * dive,
            );
            q.paw_curl[i + 2] = 0.45 * drive + 0.56 * fold;
        }
        q
    }

    fn rise(t: f32) -> Pose {
        let mut q = pose::stand();
        let u = ((t - LAUNCH) / (LAND - LAUNCH)).min(1.);
        let burst = ease(0.51, -0.22, u);
        let tuck = pulse(u, -0.34, 0.16, 0.58);
        let reach = pulse(u, 0.12, 0.64, 1.04);
        let brace = ease(0.64, 1., u) * ease(TOTAL, LAND + 0.045, t);
        let impact = pulse(t, LAND - 0.008, LAND + 0.045, TOTAL - 0.018);
        let hips = pulse(t, LAND + 0.012, LAND + 0.082, TOTAL);
        q.root_pitch = -1.02 * burst + 0.20 * reach;
        q.squash = 1. + 0.055 * burst - 0.11 * impact - 0.035 * hips;
        q.chest.y += 3. * burst - 4.5 * reach - 7. * impact;
        q.chest.z += 3. * reach + 3. * impact;
        q.chest_load = 0.31 * impact - 0.13 * hips;
        q.pelvis.y += -3. * burst + 3. * reach - 7. * hips;
        q.pelvis.z -= 3.5 * tuck;
        q.head.y -= 4. * tuck + 6. * reach + 10. * impact;
        q.head.z += 3. * reach + 4. * impact;
        q.head_pitch = 0.53 * burst + 0.18 * tuck + 0.14 * reach + 0.09 * impact;
        q.ear_pitch = [0.24 * tuck; 2];
        q.tail_lift = -0.32 * burst + 0.96 * ease(0.42, 1., u) + 0.32 * hips;
        q.tail_curl_up = 0.15 + 0.88 * ease(0.48, 1., u);
        for (i, k) in [1., -1.].into_iter().enumerate() {
            let paw = u + k * 0.026;
            let fold = pulse(paw, -0.28, 0.19, 0.56);
            let land = ease(0.70, 0.985, paw);
            let trailing = ease(0.75, 0.23, u - k * 0.044);
            q.paws[i] = vec3(
                k * (10. - 3. * reach),
                (18. * fold + 9. * reach + 8. * burst) * (1. - land),
                17. + 5. * fold + (16. + k * 1.5) * reach + 10. * brace + 13. * burst,
            );
            q.paws[i + 2] = vec3(
                9. * k,
                (9. - 2. * k) * trailing
                    + 6. * reach
                    + 5. * brace * (1. - ease(LAND, LAND + 0.06, t)),
                -17. - 15. * trailing + 5. * hips,
            );
            q.paw_curl[i] = 0.89 * fold;
            q.paw_curl[i + 2] = 0.92 * trailing;
        }
        q
    }

    // Solve one pose before splitting it. The second camera looks through
    // the opposite side of the plane, a half-turn around the local X axis.
    fn pose(&self, p: &mut Pose, zoom: f32, tuck: f32) -> (f32, f32) {
        let t = self.elapsed;
        let crossing = ease(0.286, 0.424, t);
        let mut rise = Self::rise(t);
        rise.root_pitch += PI;
        let mut q = Self::dive(t).lerp(&rise, crossing);
        if self.exit.is_some() {
            q.root_pitch -= PI;
        }
        q.eye_open = 1.
            - 0.54 * pulse(t, 0.192, 0.258, 0.373)
            - 0.48 * pulse(t, LAND, LAND + 0.04, TOTAL - 0.02);
        q.tail_side += p.tail_side * 0.20;
        let blend = ease(0., TAKEOFF, t) * ease(TOTAL, LAND + 0.065, t);
        // The live pose already includes the wheel-driven fold. Blend
        // out the extended limbs while keeping the same trajectory and
        // a continuous pitch across the change of camera.
        *p = p.lerp(&q, blend * (1. - tuck));
        if self.exit.is_some() {
            p.root_pitch -= PI * tuck * ease(0.438, 0.238, t);
        }
        let u = ((t - TAKEOFF) / 0.18).max(0.);
        let v = ((t - LAUNCH) / (LAND - LAUNCH)).min(1.);
        let down = 64. * u * (1. - u);
        let up = 112. * v * (1. - v);
        let pivot = crate::model::floor_pivot(p, zoom);
        let exit = (-2. * pivot - down) * (1. - crossing) + up * crossing;
        (-2. * pivot - exit, exit)
    }

    pub fn prepare(
        &mut self,
        scene: &mut Scene,
        p: &mut Pose,
        spin: f32,
        input: Input,
        displays: &Layout,
        lighting: &mut super::light::Field,
        n: usize,
    ) {
        let t = self.elapsed;
        let tuck = scene.motion.roll_tuck();
        let (entry_height, exit_height) = self.pose(p, scene.cats[scene.index].cursor_scale, tuck);
        let render = &mut scene.render;
        let passage = self
            .exit
            .filter(|_| t < 0.63)
            .map(|_| crate::model::Passage {
                pitch: p.root_pitch,
                lift: entry_height.max(exit_height),
                thread: ease(0.297, 0.38, t) * (1. - tuck),
                ground_contact: 1. - ease(OPEN_EXIT, 0.215, t) * ease(0.63, 0.52, t),
                release: ((t - 0.415) / 0.215).clamp(0., 1.),
            });
        let shadow = render.shadow_amount;
        let subpixel = render.subpixel;
        // Render the trailing half first. The tail spring and gaze consume
        // one input sample per tick, regardless of the number of views.
        if self.exit.is_some() && t < CLOSE_ENTRY {
            let origin = self.entry.origin(input, false, t);
            let area = displays.body(input, origin, &self.other.placement);
            let pos = self.other.placement.predict(area, origin);
            self.other.placement.offset = pos - origin;
            self.other.pos = pos;
            let screen = (vec2(input.x, input.y) + pos) * input.scale;
            let fraction = vec2(screen.x - screen.x.round(), screen.y - screen.y.round());
            let mut first = *p;
            first.root_pitch += PI;
            let tail = render.tail.clone();
            let ball = render.ball;
            render.ball = ball.map(|q| q.opposite_view(bearing(self.entry.axis)));
            let gaze = std::mem::take(&mut render.gaze);
            render.subpixel = fraction;
            render.lift = entry_height;
            render.passage = passage;
            render.shadow_amount = shadow * ease(0.23, TAKEOFF, t);
            render.flight = (entry_height / 28.).clamp(0., 1.);
            render.draw_into(
                &mut self.other.pixels,
                &scene.cats[scene.index],
                &first,
                bearing(self.entry.axis),
                spin,
                scene.time as f32,
                n,
                true,
                false,
            );
            render.shade(&mut self.other.pixels, (0, 0), |_, _| true);
            render.tail = tail;
            render.ball = ball;
            render.gaze = gaze;
            let center = self.entry.opening(false) - self.entry.offset(false, t);
            let amount = self.aperture(false);
            Self::clip(
                &mut self.other.pixels,
                n,
                render,
                fraction,
                center,
                amount,
                ease(0.18, 0.218, t),
            );
            // The exit will overwrite the depth buffer. Light the entry
            // while its own inverted pose and camera are still available.
            let at = vec2(input.x, input.y) + pos + render.floor_anchor() * input.points;
            let goal = lighting.at(&scene.motion.settings, at, input.points * 0.56);
            self.other.light = self.other.light.ease(goal, input.dt);
            render.project_light(&mut self.other.pixels, n, self.other.light);
            super::appearance::fade(&mut self.other.pixels, scene.motion.settings.pet_opacity);
        }
        render.subpixel = subpixel;
        render.passage = passage;
        if self.exit.is_some() {
            render.lift = exit_height;
            render.shadow_amount = shadow * ease(LAUNCH + 0.095, LAND, t);
        } else {
            render.lift = entry_height;
            render.shadow_amount = shadow * ease(0.23, TAKEOFF, t);
        }
        render.flight = (render.lift / 28.).clamp(0., 1.);
    }

    pub fn paint(&self, pixels: &mut [u32], n: usize, render: &Renderer, subpixel: Vec2) {
        let exit = self.exit.is_some();
        let gate = self.exit.unwrap_or(self.entry);
        let center = gate.opening(exit) - gate.offset(exit, self.elapsed);
        let clip = if exit {
            ease(LAUNCH + 0.15, LAUNCH + 0.12, self.elapsed)
        } else {
            0.
        };
        Self::clip(
            pixels,
            n,
            render,
            subpixel,
            center,
            self.aperture(exit),
            clip,
        );
    }

    fn clip(
        pixels: &mut [u32],
        n: usize,
        render: &Renderer,
        subpixel: Vec2,
        opening: Vec2,
        amount: f32,
        submerged: f32,
    ) {
        if amount < 0.001 {
            if submerged > 0.99 {
                pixels.fill(0);
            }
            return;
        }
        let scale = n as f32 / 190.;
        let center = (vec2(95., 126.) + opening) * scale + subpixel;
        let radius = 31.5 * scale * amount.sqrt();
        for (j, row) in pixels.chunks_exact_mut(n).enumerate() {
            let y = (j as f32 + 0.5 - center.y) / GROUND_Y;
            for (i, cat) in row.iter_mut().enumerate() {
                let x = i as f32 + 0.5 - center.x;
                let d2 = x * x + y * y;
                if d2 > radius * radius * 1.45 && (*cat == 0 || submerged == 0.) {
                    continue;
                }
                let d = d2.sqrt();
                // A softly bevelled near lip and the recessed back wall
                // give the opening depth without a vertical doorway.
                let aa = (d / (x * x + (y / GROUND_Y).powi(2)).sqrt().max(0.01)).max(GROUND_Y);
                let coverage = ((radius - d) * aa + 0.5).clamp(0., 1.);
                let rim = (((radius + 2.0 * scale) * 1.015 - d) * aa + 0.5).clamp(0., 1.);
                let opacity = rim * ease(0., 0.15, amount);
                let mut ink = 0;
                if opacity > 0. {
                    let r = d / radius;
                    let inset = (x * x + (y - 0.28 * radius).powi(2)).sqrt() / radius;
                    let wall = mix(0x080813, 0x433c63, ease(0.56, 1.34, inset));
                    let shine = (0.5 + 0.5 * (y / radius)).clamp(0., 1.);
                    let ring = mix(0x655987, 0xb6acdc, shine);
                    let gloss = ease(0.82, 0.97, r) * ease(1.09, 1., r);
                    ink = mix(mix(wall, ring, gloss), 0xf6f1e6, ease(1., 1.08, r));
                }
                let mut visible = 1.;
                let mut shade = 1.;
                if *cat != 0 && submerged > 0. {
                    let height = render.floor_height(i, j, n);
                    let above = ease(-0.55, 0.55, height * scale);
                    visible -= submerged * (1. - above);
                    shade -= submerged * coverage * 0.34 * ease(8., 0., height);
                }
                let back = opacity * (1. - visible * (*cat >> 24) as f32 / 255.);
                let channel = |s: u32| {
                    let alpha = if s == 24 { visible } else { visible * shade };
                    let value = ((*cat >> s) & 255) as f32 * alpha
                        + (((ink | 0xff000000) >> s) & 255) as f32 * back;
                    ((value + 0.5) as u32).min(255) << s
                };
                *cat = channel(24) | channel(16) | channel(8) | channel(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Pet;
    use std::f32::consts::FRAC_PI_4;

    fn pet() -> Pet {
        let mut pet = Pet::new();
        let s = &mut pet.scene.motion.settings;
        s.follow_speed = 0.5;
        s.follow_ms = 140;
        s.portal = true;
        s.dash = false;
        s.dash_min = 1200.;
        s.dash_trigger = 8000.;
        pet.sync_tracking();
        pet
    }

    fn at(p: Vec2) -> Input {
        Input {
            dt: 1. / 60.,
            x: p.x,
            y: p.y,
            left: p.x,
            top: p.y,
            right: 3000. - p.x,
            bottom: 2600. - p.y,
            points: 152.,
            scale: 1.,
            paint: 1,
            ..Input::default()
        }
    }

    #[test]
    fn wheel_before_transit_or_any_time_through_the_exit_keeps_the_same_portal() {
        let start = vec2(450., 620.);
        let end = vec2(1550., 620.);
        for onset in [-3, 0, 7, 14, 20, 27, 31, 36, 42, 49] {
            let mut pet = pet();
            let mut rolled = false;
            let mut at_exit = false;
            let mut joined = false;
            for tick in -5..110 {
                let point = if tick < 0 { start } else { end };
                let turn = tick == onset || tick == onset + 5;
                let f = pet.sample(Input {
                    wheel: if turn { -120 } else { 0 },
                    ..at(point)
                });
                if (0..50).contains(&tick) {
                    let gate = pet.portal.as_ref().expect("wheel cancelled portal");
                    assert!((gate.entry.mark - start).length() < 1.);
                    if let Some(exit) = gate.exit {
                        assert!((exit.mark - end).length() < 1.);
                        at_exit |= pet.scene.motion.rolling();
                    }
                    let main = pet.pixels.iter().any(|c| *c >> 24 > 96);
                    let trail = pet
                        .portal_layer()
                        .is_some_and(|(_, pixels)| pixels.iter().any(|c| *c >> 24 > 96));
                    assert!(main || trail, "missing both ends at {tick}");
                    joined |= main && trail;
                }
                if tick == onset.max(0) {
                    rolled = pet.scene.motion.rolling();
                }
                if tick > 52 {
                    assert!(pet.portal_layer().is_none());
                }
                assert!(f.x.is_finite() && f.y.is_finite());
            }
            assert!(rolled && joined && at_exit, "input at {onset}");
            assert!(pet.portal.is_none() && !pet.scene.motion.rolling());
        }
    }

    #[test]
    fn disabled_rolling_does_not_change_a_portal_and_disabled_portal_does_not_cancel_a_roll() {
        let mut a = pet();
        let mut b = pet();
        a.scene.motion.settings.scroll = false;
        b.scene.motion.settings.portal = false;
        for cat in [&mut a, &mut b] {
            cat.sample(at(vec2(335., 420.)));
            cat.sample(Input {
                wheel: 120,
                ..at(vec2(1400., 420.))
            });
        }
        assert!(a.portal.is_some() && !a.scene.motion.rolling());
        assert!(b.portal.is_none() && b.scene.motion.rolling());
    }

    #[test]
    fn every_bearing_dives_and_emerges_before_the_landing_click() {
        let a = vec2(1340., 1260.);
        for n in 0..9 {
            let mut pet = pet();
            let angle = if n == 8 { 0.31 } else { n as f32 * FRAC_PI_4 };
            let dir = vec2(angle.cos(), angle.sin());
            let b = a + dir * 750.;
            pet.sample(at(a));
            let (mut jump, mut concurrent, mut peak, mut hit) = (false, false, false, false);
            let mut last_hole = None;
            let mut landing = 0.;
            for i in 0..110 {
                let f = pet.sample(Input {
                    buttons: u8::from(i < 3),
                    ..at(b)
                });
                if let Some(portal) = &pet.portal {
                    assert!(portal.entry.axis.dot(dir) > 0.9999);
                    assert!(!pet.pounce.active());
                    if portal.elapsed < LAND {
                        assert!(pet.scene.motion.strike().is_none());
                        assert!(pet.scene.motion.contact().is_none());
                    } else if portal.touchdown {
                        assert!(peak && pet.scene.motion.contact().is_some());
                        assert!(!pet.scene.motion.pending_strike());
                        hit = true;
                    }
                    let lift = pet.scene.render.lift;
                    let exit = portal.exit.is_some();
                    let active = portal.exit.unwrap_or(portal.entry);
                    if exit {
                        assert!(jump && active.axis.dot(dir) > 0.9999);
                        peak |= lift > 25.;
                        if portal.elapsed > LAND {
                            landing = lift;
                        }
                    } else {
                        jump |= lift > 12.;
                    }
                    let visible = |pixels: &[u32]| pixels.iter().any(|p| *p >> 24 > 90);
                    let front = visible(&pet.pixels);
                    let back = pet
                        .portal_layer()
                        .is_some_and(|(_, pixels)| visible(pixels));
                    assert!(front || back, "vanished at {i} in direction {n}");
                    concurrent |= front && back;
                    if portal.aperture(exit) > 0.1 {
                        let center = b
                            + vec2(f.x, f.y)
                            + (vec2(95., 126.) + active.opening(exit)
                                - active.offset(exit, portal.elapsed))
                                * 0.8;
                        if let Some((side, at)) = last_hole
                            && side == exit
                        {
                            assert!((center - at).length() < 0.01, "sliding rim {n} frame {i}");
                        }
                        last_hole = Some((exit, center));
                    }
                } else {
                    assert!(pet.scene.motion.contact().is_none());
                }
            }
            assert!(concurrent && hit && landing == 0. && pet.portal.is_none());
        }
    }

    #[test]
    fn ambient_light_reaches_both_portal_layers_without_affecting_transit() {
        let mut base = pet();
        let mut lit = pet();
        lit.scene.motion.settings.ambient_enabled = true;
        lit.scene.motion.settings.ambient_auto = false;
        let a = at(vec2(460., 510.));
        let b = at(vec2(1300., 510.));
        base.sample(a);
        lit.sample(a);
        for _ in 0..14 {
            base.sample(b);
            lit.sample(b);
        }
        let (p, back) = base.portal_layer().unwrap();
        let (q, colored) = lit.portal_layer().unwrap();
        assert_eq!(p, q);
        for (original, tinted) in [
            (base.pixels.as_slice(), lit.pixels.as_slice()),
            (back, colored),
        ] {
            assert!(original != tinted);
            assert!(original.iter().zip(tinted).all(|(a, b)| a >> 24 == b >> 24));
        }
    }

    #[test]
    fn entry_and_exit_show_real_body_pixels_on_the_same_frame() {
        let mut cat = pet();
        cat.scene.motion.settings.bubble = false;
        let a = at(vec2(460., 510.));
        let b = at(vec2(1300., 510.));
        cat.sample(a);
        for _ in 0..14 {
            cat.sample(b);
        }
        let portal = cat.portal.as_ref().unwrap();
        let exit = portal.exit.unwrap();
        let (_, rear) = cat.portal_layer().unwrap();
        // Compare against the bare rims so a delay masked by two empty
        // openings, or a whole second cat, cannot pass this check.
        let body = |gate: Gate, out: bool, pixels: &[u32]| {
            let n = b.points as usize;
            let mut empty = vec![0; n * n];
            let at = gate.origin(b, out, portal.elapsed);
            let fraction = vec2(at.x - at.x.round(), at.y - at.y.round());
            Portal::clip(
                &mut empty,
                n,
                &cat.scene.render,
                fraction,
                gate.opening(out) - gate.offset(out, portal.elapsed),
                portal.aperture(out),
                0.,
            );
            pixels
                .iter()
                .zip(&empty)
                .filter(|(a, b)| **a != **b && **a >> 24 > 160 && (**a & 0xffffff) < 0x252535)
                .count()
        };
        let paw = body(exit, true, &cat.pixels);
        let torso = body(portal.entry, false, rear);
        assert!(paw > 6 && torso > paw * 4, "paw {paw}, torso {torso}");
        for _ in 0..5 {
            cat.sample(b);
        }
        let (_, rear) = cat.portal_layer().unwrap();
        assert!(cat.pixels.iter().filter(|p| **p >> 24 > 160).count() > 900);
        assert!(rear.iter().filter(|p| **p >> 24 > 160).count() > 900);
    }

    #[test]
    fn one_plane_splits_the_paws_head_and_hips_in_order_without_a_hidden_beat() {
        // A half turn about the local X axis takes every surface point
        // through the same floor. Check the articulation at varying cadences.
        for zoom in [0.75, 0.85, 1.] {
            for hz in [30, 60, 120, 144] {
                let mut cat = pet();
                let a = at(vec2(550., 640.));
                cat.sample(a);
                let mut stamps = [None; 3];
                let mut previous = f32::NEG_INFINITY;
                for tick in 0..hz / 2 {
                    cat.sample(Input {
                        dt: 1. / hz as f32,
                        paint: 0,
                        ..at(vec2(1550., 640.))
                    });
                    let portal = cat.portal.as_ref().unwrap();
                    if portal.exit.is_none() {
                        continue;
                    }
                    let mut q = pose::stand();
                    let (below, above) = portal.pose(&mut q, zoom, 0.);
                    let pivot = crate::model::floor_pivot(&q, zoom);
                    if portal.elapsed > 0.207 {
                        assert!(above > previous, "stalled at tick {tick}");
                        previous = above;
                    }
                    for (i, joint) in [q.paws[0], q.head, q.pelvis].into_iter().enumerate() {
                        let height = |pitch: f32| {
                            pivot + pitch.cos() * (joint.y * q.squash - 22.)
                                - pitch.sin() * joint.z / q.squash.sqrt()
                        };
                        let front = above + height(q.root_pitch);
                        let back = below + height(q.root_pitch + PI);
                        assert!((front + back).abs() < 0.001);
                        if front > 0. && stamps[i].is_none() {
                            stamps[i] = Some(tick);
                        }
                    }
                }
                let [paw, head, hip] = stamps.map(Option::unwrap);
                assert!(paw < head && head < hip, "{hz} Hz: {stamps:?}");
            }
        }
    }

    #[test]
    fn both_openings_stay_at_their_own_screen_points_during_a_resize_and_reversal() {
        use crate::desktop::layout::DisplayRect;
        let mut cat = pet();
        cat.displays.update([
            DisplayRect {
                left: -1920.,
                top: 0.,
                right: 0.,
                bottom: 1080.,
            },
            DisplayRect {
                left: 0.,
                top: 0.,
                right: 1180.,
                bottom: 820.,
            },
        ]);
        let start = vec2(-440., 500.);
        let end = vec2(650., 350.);
        cat.sample(Input {
            points: 112.,
            ..at(start)
        });
        let mut anchors = [None, None];
        let mut pairs = 0;
        for tick in 0..54 {
            let pt = if tick < 15 { end } else { vec2(-310., 620.) };
            let points = cat.canvas_points(if tick < 15 { 820. } else { 1080. }, 1. / 60.) as f32;
            let frame = cat.sample(Input {
                points,
                scale: if tick < 15 { 2. } else { 1. },
                ..at(pt)
            });
            let Some(portal) = &cat.portal else { continue };
            let Some((back, trail)) = cat.portal_layer() else {
                continue;
            };
            assert_eq!(trail.len(), cat.pixels.len());
            let exit = portal.exit.unwrap();
            assert!((exit.mark - end).length() < 0.001);
            let front = vec2(frame.x, frame.y);
            for (idx, gate, pos) in [(0, portal.entry, back), (1, exit, front)] {
                let center = pt
                    + pos
                    + (vec2(95., 126.) + gate.opening(idx == 1)
                        - gate.offset(idx == 1, portal.elapsed))
                        * (points / 190.);
                let anchor = *anchors[idx].get_or_insert(center);
                assert!(
                    (anchor - center).length() < 0.01,
                    "{idx}, {tick}: {anchor:?} -> {center:?}"
                );
                assert_eq!(center.x > 0., idx == 1);
            }
            pairs += 1;
        }
        assert!(pairs > 15);
    }

    #[test]
    fn both_views_follow_opacity_and_disappear_together_on_interrupt() {
        for points in [48., 85., 112., 256.] {
            let mut cat = pet();
            let input = Input {
                points,
                ..at(vec2(340., 480.))
            };
            cat.sample(input);
            let b = Input {
                x: 2100.,
                left: 2100.,
                right: 900.,
                ..input
            };
            for _ in 0..16 {
                cat.sample(b);
            }
            let visible = |p: &[u32]| p.iter().any(|c| *c >> 24 > 90);
            assert!(visible(&cat.pixels) && visible(cat.portal_layer().unwrap().1));
            cat.scene.motion.settings.pet_opacity = 0;
            cat.sample(b);
            assert!(
                cat.pixels
                    .iter()
                    .chain(cat.portal_layer().unwrap().1)
                    .all(|p| *p == 0)
            );
            cat.scene.motion.settings.pet_opacity = 100;
            cat.scene.motion.settings.portal = false;
            cat.sample(b);
            assert!(cat.portal_layer().is_none() && visible(&cat.pixels));
        }
    }

    #[test]
    fn only_the_portal_switch_and_actual_lag_control_catch_up() {
        for speed in [0.4, 1., 2.] {
            for delay in [0, 140] {
                for dash in [true, false] {
                    for (enabled, distance, expected) in [
                        (true, 700., true),
                        (true, 605., false),
                        (false, 900., false),
                    ] {
                        let mut pet = pet();
                        let cfg = &mut pet.scene.motion.settings;
                        cfg.follow_speed = speed;
                        cfg.follow_ms = delay;
                        cfg.dash = dash;
                        cfg.portal = enabled;
                        pet.sync_tracking();
                        pet.sample(at(vec2(310., 320.)));
                        pet.sample(at(vec2(310. + distance, 320.)));
                        assert_eq!(pet.portal.is_some(), expected, "{speed} {delay} {dash}");
                    }
                }
            }
        }
    }

    #[test]
    fn gradual_lag_can_trigger_but_distance_already_run_does_not_count() {
        for (speed, expected) in [(0.4, true), (2., false)] {
            let mut pet = pet();
            pet.scene.motion.settings.follow_speed = speed;
            pet.sync_tracking();
            let mut started = false;
            for tick in 0..80 {
                // Each move is far shorter and slower than a pounce trigger.
                let point = vec2(250. + 22. * tick as f32, 480.);
                pet.sample(Input {
                    paint: 0,
                    ..at(point)
                });
                started |= pet.portal.is_some();
            }
            assert_eq!(started, expected);
        }
    }

    #[test]
    fn a_reversal_before_the_crossing_uses_the_latest_exit() {
        let mut pet = pet();
        let a = vec2(420., 750.);
        pet.sample(at(a));
        let mut saw_exit = false;
        for tick in 0..90 {
            let p = if tick < 7 { vec2(1360., 750.) } else { a };
            let f = pet.sample(Input {
                buttons: u8::from(tick == 0 || tick == 7),
                ..at(p)
            });
            if let Some(transit) = &pet.portal {
                saw_exit |= transit.exit.is_some();
                assert!((transit.exit.unwrap_or(transit.entry).mark - a).length() < 1.);
            }
            assert!((p + vec2(f.x + 76., f.y + 100.8) - a).length() < 85.);
        }
        assert!(saw_exit && pet.portal.is_none());
    }

    #[test]
    fn ground_openings_and_jump_stay_inside_the_display_near_corners() {
        for (skin, b) in [
            (0, vec2(0., 0.)),
            (1, vec2(1919., 0.)),
            (2, vec2(0., 1079.)),
            (0, vec2(1919., 1079.)),
        ] {
            let mut pet = pet();
            let mut opened = false;
            for tick in -2..88 {
                let pt = if tick < 0 { vec2(960., 540.) } else { b };
                let f = pet.sample(Input {
                    skin,
                    right: 1920. - pt.x,
                    bottom: 1080. - pt.y,
                    ..at(pt)
                });
                opened |= pet.portal.is_some();
                let n = f.pixels as usize;
                let top_left = pt + vec2(f.x, f.y);
                for (j, c) in pet.pixels.iter().enumerate() {
                    if c >> 24 > 96 {
                        let pixel = top_left + vec2((j % n) as f32, (j / n) as f32);
                        assert!(
                            (0.0..1920.0).contains(&pixel.x) && (0.0..1080.0).contains(&pixel.y),
                            "{skin} {tick} {pixel:?}"
                        );
                    }
                }
            }
            assert!(opened && pet.portal.is_none());
        }
    }
}
