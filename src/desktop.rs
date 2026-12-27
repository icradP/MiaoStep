// SPDX-License-Identifier: AGPL-3.0-only
//! Shared desktop controller. All coordinates are logical points with Y down.
//! Hosts supply the pointer, display bounds and backing scale. A single
//! simulation produces a premultiplied bitmap and a pointer-relative origin.
mod actions;
pub(crate) mod options;
use crate::{
    Scene, cat,
    motion::{Form, GROUND_Y, desktop_turn},
    pose::{Vec2, vec2},
};
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Input {
    pub(crate) dt: f32,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) left: f32,
    pub(crate) top: f32,
    pub(crate) right: f32,
    pub(crate) bottom: f32,
    pub(crate) peak: f32,
    pub(crate) wheel: i32,
    pub(crate) volume: i32,
    pub(crate) skin: u32,
    pub(crate) points: f32,
    pub(crate) scale: f32,
    pub(crate) buttons: u8,
    pub(crate) role: u8,
    pub(crate) loading: u8,
    pub(crate) paint: u8,
}

#[derive(Default)]
pub struct Frame {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) pixels: u32,
    pub(crate) fps: u32,
}

impl Frame {
    pub(crate) fn interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(1. / f64::from(self.fps.max(1)))
    }
}

struct Tracking {
    speed: f32,
    gap: f32,
    fixed: Option<Vec2>,
    turn_rate: f32,
    reach: f32,
    dash_min: f32,
    dash_speed: f32,
}
impl Default for Tracking {
    fn default() -> Self {
        Self {
            speed: 1.,
            gap: 0.,
            fixed: None,
            turn_rate: 1.24,
            reach: 0.,
            dash_min: 480.,
            dash_speed: 1.,
        }
    }
}

impl Tracking {
    fn centered(&self) -> f32 {
        if self.fixed.is_some() {
            1.
        } else {
            crate::raster::smooth(self.gap / 48.)
        }
    }

    fn target(&self, trail: Vec2) -> Vec2 {
        if let Some(side) = self.fixed {
            // The picker names the cat's side of the cursor. Our stored
            // vectors point the other way, from the cat to the cursor.
            return -side * self.gap;
        }
        let projected = trail.x.hypot(trail.y / GROUND_Y).max(1.);
        trail * (self.gap + self.reach * self.centered() / projected)
    }
}

#[derive(Default)]
struct Pursuit {
    heading: Vec2,
    spacing: Vec2,
    intent: Vec2,
    facing: f32,
    destination: Option<f32>,
    rolling: bool,
    // A stationary packet between two low-rate samples isn't a new goal.
    motion_span: f32,
    input_speed: f32,
    slow_reverse: bool,
    contact_left: f32,
    catching_up: bool,
    previous: Option<Vec2>,
    behind: Vec2,
}

impl Pursuit {
    // A desktop overlay can run the whole way across the display. Unlike a
    // cursor bitmap it is not confined to a few dozen pixels around the tip.
    // Feed this travel to the gait as well, so feet keep moving after a flick.
    fn step(&mut self, point: Vec2, dt: f32, contact: bool, tracking: &Tracking) -> (Vec2, Vec2) {
        let first = self.previous.is_none();
        let raw = point - self.previous.replace(point).unwrap_or(point);
        // Average by distance, not by frames. One pixel of jitter must
        // not send the entire pet walking around a 160-point offset.
        if self.heading == Vec2::ZERO {
            self.heading = vec2(0., 1.);
        }
        self.motion_span = (self.motion_span - dt).max(0.);
        self.input_speed += (raw.length() / dt - self.input_speed) * (1. - (-24. * dt).exp());
        if raw != Vec2::ZERO {
            self.motion_span = dt * 1.75;
            let length = raw.length();
            self.intent = self.intent * (-length / 6.).exp() + raw;
            if self.intent.length() >= 2. {
                self.heading = self.intent.normalize_or_zero();
                self.intent = self.heading * self.intent.length().min(7.);
            }
        }
        self.contact_left = if contact {
            0.22
        } else {
            (self.contact_left - dt).max(0.)
        };
        let spacing = if self.contact_left > 0. {
            // A pet approaching from below looks up and raises a paw.
            // Keep enough separation to distinguish that from a floor tap.
            if self.spacing.y < -30. && tracking.reach > 0. {
                vec2(
                    self.spacing.x.clamp(-32., 32.),
                    self.spacing.y.max(-2.22 * tracking.reach),
                )
            } else {
                Vec2::ZERO
            }
        } else if self.rolling {
            self.spacing
        } else {
            tracking.target(self.heading)
        };
        // Retarget from the actual world position. A spacing change is
        // distance to travel, not a second translation after rendering.
        // There is no preceding screen position on launch or resume.
        if first {
            self.spacing = spacing;
        }
        let target = self.behind + raw + (self.spacing - spacing);
        self.spacing = spacing;
        let distance = target.length();
        self.destination = None;
        let guided = tracking.centered() > 0. && self.contact_left <= 0. && !self.rolling;
        self.catching_up = !contact && (self.catching_up || distance > tracking.dash_min);
        let boost = if self.catching_up {
            tracking.dash_speed
        } else {
            1.
        };
        let elapsed = dt;
        let dt = if contact {
            dt
        } else {
            dt * tracking.speed * boost
        };
        // Long throws get a faster opening stride, never a one-frame warp.
        // A click shortens the approach so the paw lands at the real point.
        let (speed, rate) = if contact { (4400., 35.) } else { (1550., 3.5) };
        let mut budget = (speed * dt).max(distance * (1. - (-rate * dt).exp()));
        if !contact && self.behind != Vec2::ZERO {
            // Brake on approach, without adding latency to ordinary walking.
            let approach = distance * (1. - (-17. * dt).exp());
            budget = budget.min(approach.max(136. * dt));
        }
        let mut step = if distance > budget {
            target * (budget / distance)
        } else {
            target
        };
        if guided && distance <= 0.05 && spacing.length_squared() > 1. && self.motion_span == 0. {
            // End facing the actual pointer, without waiting for the idle
            // timer or swinging a planted body around the contact point.
            self.destination = Some(spacing.x.atan2(spacing.y / GROUND_Y));
        }
        if guided && distance > 0.05 {
            let goal = target.x.atan2(target.y / GROUND_Y);
            // With an offset, changing sides can move the desired
            // landing by twice the gap. Judge the turn by actual input.
            let angle = crate::motion::wrap(goal - self.facing).abs();
            self.slow_reverse = if self.slow_reverse {
                angle > 0.12 && self.input_speed < 160.
            } else {
                raw != Vec2::ZERO
                    && angle > 1.75
                    && self.input_speed < 105.
                    && raw.length() / elapsed < 180.
            };
            let rate = if self.slow_reverse {
                crate::motion::gentle_rate(self.input_speed, tracking.turn_rate) / 12.
            } else {
                tracking.turn_rate
            };
            let turn = desktop_turn(self.facing, goal, rate, elapsed);
            self.facing += turn;
            self.destination = Some(if self.slow_reverse { self.facing } else { goal });
            let remaining = crate::motion::wrap(goal - self.facing).abs();
            // A short curved stride carries the feet around the pivot.
            // Bound the radius by the remaining distance to avoid orbiting
            // close targets. There is no timer or stop-and-turn state.
            let stride = 12. * rate * elapsed;
            let arc = (distance * 0.34).min(8.5 * tracking.speed) * stride;
            let cruise =
                dt * (360. + 0.95 * distance + 1.5 * (distance - 2. * tracking.gap).max(0.));
            let forward = step.length().min(cruise);
            if remaining > 0.001 {
                let weight = crate::raster::smooth(remaining / 0.82);
                let mut length = forward + (arc.min(forward) - forward) * weight;
                if remaining > 0.06 {
                    length = length.min(distance * stride.clamp(0.14, 0.78));
                }
                let dir = vec2(self.facing.sin(), self.facing.cos() * GROUND_Y).normalize_or_zero();
                step = dir * length;
            } else if forward < distance {
                step = target * (forward / distance);
            }
        }
        self.behind = target - step;
        if !guided || self.behind == Vec2::ZERO {
            self.slow_reverse = false;
        }
        if self.behind == Vec2::ZERO {
            self.catching_up = false;
        }
        (raw, step)
    }
}

#[derive(Default)]
struct Placement {
    offset: Vec2,
    // Available transparent margins can only shrink during one visit to
    // an edge. A disappearing Z, blinking ear or curled tail never pulls
    // the resting body back toward the wall.
    margins: Option<(Vec2, Vec2)>,
    rest: Option<(Vec2, Vec2, f32)>,
}

impl Placement {
    fn limits(input: Input, canvas: Vec2) -> (Vec2, Vec2) {
        let lo = vec2(-input.left, -input.top) - canvas;
        let hi = vec2(input.right, input.bottom) - canvas - Vec2::splat(input.points);
        (lo, hi)
    }

    fn near_edge(input: Input, canvas: Vec2) -> bool {
        let (lo, hi) = Self::limits(input, canvas);
        lo.x > 0. || lo.y > 0. || hi.x < 0. || hi.y < 0.
    }

    // Reserve a common footprint for standing, sitting, loafing and
    // sleeping before drawing. Measurements can enlarge it for custom
    // proportions or a long tail. All margins are fractions of the panel.
    fn reserve(&self) -> (Vec2, Vec2) {
        self.margins
            .unwrap_or((vec2(0.145, 0.075), vec2(0.145, 0.17)))
    }

    fn prepare(&mut self, input: Input, canvas: Vec2, still: bool) {
        let point = vec2(input.x, input.y);
        let edge = Self::near_edge(input, canvas);
        if !still || !edge {
            self.rest = None;
            if !edge {
                self.margins = None;
            }
        } else if self
            .rest
            .is_none_or(|(at, _, n)| n != input.points || (point - at).length() > 2.)
        {
            self.rest = None;
            let pos = self.predict(input, canvas);
            self.rest = Some((point, point + pos, input.points));
        }
    }
    fn predict(&self, input: Input, canvas: Vec2) -> Vec2 {
        let (mut lo, mut hi) = Self::limits(input, canvas);
        if Self::near_edge(input, canvas) {
            let (start, end) = self.reserve();
            let size = input.points;
            lo += Vec2::splat(2.) - start * size;
            hi += end * size - Vec2::splat(2.);
        }
        if let Some((_, anchor, _)) = self.rest {
            let d = anchor - vec2(input.x, input.y) - canvas;
            return canvas
                + vec2(
                    d.x.clamp(lo.x.min(hi.x), hi.x),
                    d.y.clamp(lo.y.min(hi.y), hi.y),
                );
        }
        let ease = |last: f32, low: f32, high: f32| {
            let required = 0f32.clamp(low.min(high), high);
            let decay = if required.abs() > 1. { 3. } else { 19. };
            (required + (last - required) * (-input.dt * decay).exp()).clamp(low.min(high), high)
        };
        canvas
            + vec2(
                ease(self.offset.x, lo.x, hi.x),
                ease(self.offset.y, lo.y, hi.y),
            )
    }

    fn place(&mut self, input: Input, canvas: Vec2, pixels: &[u32], n: usize) -> Vec2 {
        if Self::near_edge(input, canvas) {
            let mut min_x = n;
            let mut max_x = 0;
            let mut min_y = n;
            let mut max_y = 0;
            for (y, row) in pixels.chunks_exact(n).enumerate() {
                if let Some(x) = row.iter().position(|p| p >> 24 > 84) {
                    min_x = min_x.min(x);
                    max_x = max_x.max(row.iter().rposition(|p| p >> 24 > 84).unwrap() + 1);
                    min_y = min_y.min(y);
                    max_y = y + 1;
                }
            }
            let (start, end) = self.reserve();
            let size = n as f32;
            self.margins = Some((
                vec2(
                    start.x.min(min_x as f32 / size),
                    start.y.min(min_y as f32 / size),
                ),
                vec2(
                    end.x.min((n - max_x) as f32 / size),
                    end.y.min((n - max_y) as f32 / size),
                ),
            ));
        } else {
            self.margins = None;
        }
        let origin = self.predict(input, canvas);
        self.offset = origin - canvas;
        origin
    }
}

pub(crate) struct Pet {
    pub(crate) scene: Scene,
    pub(crate) originals: Vec<cat::Cat>,
    tracking: Tracking,
    idle_settings: (u8, f32),
    pub(crate) pixels: Vec<u32>,
    pursuit: Pursuit,
    pounce: actions::Pounce,
    upper_rest: Option<(Vec2, Vec2, f32)>,
    placement: Placement,
    fallen_at: Option<Vec2>,
    press: Option<Vec2>,
    quiet: f32,
}

impl Pet {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::from_cats(cat::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("cats")).0)
    }

    pub(crate) fn from_cats(cats: Vec<cat::Cat>) -> Self {
        let mut scene = Scene::with_cats(cats);
        scene.select_configured();
        Self::from_scene(scene)
    }

    pub(crate) fn from_scene(mut scene: Scene) -> Self {
        scene.motion.start_desktop();
        let skin = scene.motion.settings.skin.clone();
        scene.motion.settings = crate::settings::Settings {
            skin,
            ..crate::settings::Settings::desktop()
        };
        Self {
            originals: scene.cats.clone(),
            tracking: Tracking::default(),
            idle_settings: (0, 0.),
            scene,
            pixels: vec![],
            pursuit: Pursuit::default(),
            pounce: actions::Pounce::default(),
            upper_rest: None,
            placement: Placement::default(),
            fallen_at: None,
            press: None,
            quiet: 0.,
        }
    }

    pub(crate) fn poll_settings(&mut self) -> bool {
        if !self.scene.poll_settings() {
            return false;
        }
        self.sync_tracking();
        self.placement = Placement::default();
        self.upper_rest = None;
        self.originals.clone_from(&self.scene.cats);
        true
    }

    // A monitor switch invalidates the coordinate history, but the native
    // event queue may still own a physical press.
    pub(crate) fn reset_tracking(&mut self) {
        self.pursuit = Pursuit::default();
        self.pounce = actions::Pounce::default();
        self.upper_rest = None;
        self.placement = Placement::default();
        self.fallen_at = None;
        self.scene.motion.reset_chase();
        self.scene.render.tail = Default::default();
        self.scene.render.flow = Default::default();
        self.scene.render.gaze = Default::default();
        self.quiet = 0.;
    }

    pub(crate) fn reset(&mut self) {
        self.reset_tracking();
        self.press = None;
        self.scene.motion.cancel_input();
    }

    fn select_skin(&mut self, index: usize) {
        let scene = &mut self.scene;
        if scene.current() != index {
            self.placement = Placement::default();
            self.upper_rest = None;
            scene.select(index);
            let settings = &mut scene.motion.settings;
            if scene.cats[scene.index].style == cat::Style::Columbia {
                settings.sit_after = 3.2;
                // Leave room to put both paws down even after a short wake.
                settings.nap_after = 8.;
            } else {
                settings.sit_after = crate::settings::Settings::default().sit_after;
                settings.nap_after = 3.25;
            }
        }
    }

    pub(crate) fn sample(&mut self, mut input: Input) -> Frame {
        let point = vec2(input.x, input.y);
        let buttons = input.buttons & 7;
        let down = buttons != 0;
        let released = !down && self.press.is_some();
        if down && self.press.is_none() {
            self.press = Some(point);
        }
        let holding_fall = self.fallen_at.is_some() || self.scene.motion.fallen();
        // Focus can change the I-beam without a mouse packet. Start the
        // clearance transition at normal cadence even after a long rest.
        let caret_changed = input.paint != 0
            && !down
            && !released
            && self.scene.motion.over_text()
                != (input.role == 1 && self.scene.motion.settings.text);
        let mut dt = input.dt.clamp(0.0001, 0.1);
        if self.quiet > 1.3
            && dt > 0.024
            && (buttons != 0
                || caret_changed
                || input.wheel != 0
                || input.volume != 0
                || self.pursuit.previous != Some(point))
        {
            // A slower idle refresh must not turn 80 ms of stillness into
            // a head start on the first running, pressing or rolling frame.
            self.scene.simulate(dt - 1. / 60., 0., 0., 0, 0);
            dt = 1. / 60.;
        }
        input.dt = dt;
        input.scale = input.scale.clamp(1., 8.);
        input.points = input.points.clamp(1., 512. / input.scale);
        self.select_skin(input.skin as usize);
        self.tracking.turn_rate = self.scene.motion.settings.turn_rate;
        self.tracking.reach = if self.scene.motion.is_dragging() {
            0.
        } else {
            36. * input.points / 190.
        };
        self.pursuit.facing = self.scene.motion.heading();
        self.pursuit.rolling = input.wheel != 0 || self.scene.motion.rolling();
        self.tracking.dash_min = self.scene.motion.settings.dash_min * input.points / 190.;
        self.tracking.dash_speed = self.scene.motion.settings.dash_speed;
        let striking = self.scene.motion.strike().is_some();
        let pressing = buttons != 0 || released || self.scene.motion.pending_strike() || striking;
        // Unpainted monitor events carry no screen geometry. Keep the
        // previous top-edge stance for stationary taps, including wide gaps.
        let planted = self.upper_rest.filter(|&(p, _, size)| {
            size == input.points && (p - point).length() <= 3. && self.pursuit.behind.length() < 2.
        });
        let stroke = self
            .pursuit
            .previous
            .is_some_and(|old| self.scene.motion.resumes_from_idle(point - old));
        if !holding_fall && (pressing && planted.is_none() || stroke || input.wheel != 0) {
            self.pursuit.behind += self.scene.motion.leave_idle();
        }
        // Pointer packets during a fall do not drive walking, a second
        // shake, or a pounce. Only the current destination matters on wake.
        let (raw, step) = if holding_fall {
            self.pursuit.destination = None;
            (Vec2::ZERO, Vec2::ZERO)
        } else {
            self.pursuit
                .step(point, dt, pressing && planted.is_none(), &self.tracking)
        };
        let density = input.scale;
        let n = (input.points * density).round() as u32;
        let scene = &mut self.scene;
        let motion = &mut scene.motion;
        // Queue only the visible paw animation on a click across displays.
        // Physical input and drag thresholds continue at the original time.
        motion.wait_for_reach =
            pressing && planted.is_none() && self.pursuit.behind.length() > input.points * 0.62;
        let interrupted = holding_fall
            || input.wheel != 0
            || motion.rolling()
            || motion.is_dragging()
            || !motion.settings.dash
            || motion.effects.dizzy > 0.
            || motion.effects.happy > 0.
            || input.loading != 0;
        // A fast move followed by an edge press can arrive in the same frame.
        let at_top = input.paint != 0 && input.top < input.points * 0.34;
        let rim_pat = pressing && at_top;
        self.pounce
            .advance(raw, dt, &self.tracking, interrupted || rim_pat, pressing);
        motion.pouncing = self.pounce.active() && !pressing;
        motion.destination = self.pursuit.destination;
        motion.at_destination =
            motion.destination.is_some() && self.pursuit.motion_span == 0. && step.length() <= 0.05;
        // A fixed following side remains the idle anchor unless the user
        // explicitly chose a separate destination for stationary animation.
        if motion.at_destination
            && (self.tracking.fixed.is_none()
                || motion.settings.idle_position != 0
                || motion.settings.idle_gap > 0.)
        {
            motion.destination = None;
            motion.at_destination = false;
        }
        motion.follow_offset = self.pursuit.spacing + self.pursuit.behind;
        motion.center_weight = if self.pursuit.contact_left > 0. {
            0.
        } else {
            self.tracking.centered()
        };
        motion.set_dpi((96. * density).round() as usize);
        motion.set_scale(n as f32 / 190.);
        // Use precise queued button edges when available. Otherwise
        // infer the gesture origin from the first observed down sample.
        if !motion.has_primary_sample() {
            motion.primary_offsets(
                self.press.map(|p| (point - p) * density),
                released.then_some(Vec2::ZERO),
            );
            motion.primary_peaks(input.peak * density, 0.);
        }
        if released {
            self.press = None;
        }
        motion.context(input.role == 1, input.loading != 0, input.volume, 0., 0.);
        motion.pointer_form(match input.role {
            2 => Form::Link,
            3 => Form::Forbidden,
            4 => Form::Move,
            5 => Form::Horizontal,
            6 => Form::Vertical,
            7 => Form::DownRight,
            8 => Form::DownLeft,
            _ => Form::Plain,
        });
        // Do not measure a shake on the delayed trajectory.
        motion.sample_stroke(raw);
        self.quiet = if holding_fall
            || caret_changed
            || raw != Vec2::ZERO
            || step != Vec2::ZERO
            || buttons != 0
            || released
            || input.volume != 0
            || input.wheel != 0
        {
            0.
        } else {
            self.quiet + dt
        };
        let d = step * density;
        if input.paint == 0 {
            scene.simulate(dt, d.x, d.y, buttons, input.wheel);
            return Frame::default();
        }
        let mut state = scene.advance_frame(dt, d.x, d.y, buttons, input.wheel, n as usize);
        let grip = scene.motion.push_grip();
        let (cx, cy) = scene.motion.chased(0, 0);
        // A distant idle target can put the real pointer outside the bitmap.
        let hot = scene.motion.desktop_hotspot(n as usize);
        let origin = vec2(
            cx as f32 - hot.x,
            cy as f32 - hot.y - scene.motion.pointer_lift(n as usize) as f32,
        ) / density
            - self.pursuit.behind
            - self.pursuit.spacing;
        // The physical pointer is the origin of our desktop coordinates.
        // Include both pursuit stages, I-beam clearance and monitor clipping.
        let fallen = scene.motion.fallen();
        let foot = vec2(95., 126.) * (input.points / 190.);
        let fixed = self.fallen_at.map(|at| at - point - foot);
        // Rotate the body around the moving grip, not the cursor around
        // the body. The ground-plane projection keeps diagonals aligned.
        scene.render.drag_view = 0.;
        let origin = if let Some((reach, weight)) = grip {
            let (sn, cs) = state.1.sin_cos();
            let direction = vec2(sn, cs * GROUND_Y);
            // Show more of the back feet when the cat is facing away.
            // Re-project the heading through the same camera as the grip.
            let away = (-direction.normalize_or_zero().y).max(0.);
            let pitch = GROUND_Y + (0.10 + 0.47 * away) * weight;
            scene.render.drag_view = pitch;
            state.1 = direction.x.atan2(direction.y / pitch);
            let (sn, cs) = state.1.sin_cos();
            let up = away * weight;
            state.0.head.z -= 9. * up;
            state.0.head_pitch -= 0.18 * weight;
            state.0.tail_lift += 0.41 * up;
            state.0.tail_side += 0.63 * up;
            state.0.tail_curl_side += 0.87 * up;
            let distance =
                (reach + 21. * up) * scene.cats[scene.index].cursor_scale * input.points / 190.;
            origin.lerp(-foot - vec2(sn, cs * pitch) * distance, weight)
        } else {
            origin
        };
        self.placement.prepare(
            input,
            origin,
            self.quiet > 0.25
                && !pressing
                && !fallen
                // A temporary text pose must not become the anchor for
                // the next pivot when the pointer returns to an arrow.
                && !scene.motion.over_text()
                && !scene.motion.rolling()
                && !scene.motion.is_dragging(),
        );
        // A reserved edge position normally pins the window. During a
        // pivot retain the clearance offset instead, so the front pads
        // stay planted wherever the monitor leaves room for the haunches.
        if scene.motion.pivoting_after_travel() && self.placement.rest.is_some() {
            self.placement.rest =
                Some((point, point + origin + self.placement.offset, input.points));
        }
        let waiting = at_top && planted.is_some() && scene.motion.pending_strike();
        let predicted = match (fixed, planted) {
            (Some(pos), _) => pos,
            (_, Some((_, pos, _))) if waiting || at_top && scene.motion.strike().is_some() => pos,
            _ => self.placement.predict(input, origin),
        };
        let cursor = -predicted * density;
        let fx = scene.motion.effects;
        scene.render.strike = None;
        scene.render.lift = 0.;
        if !fallen
            && grip.is_none()
            && !holding_fall
            && fx.dizzy == 0.
            && fx.happy == 0.
            && !scene.motion.rolling()
            && !scene.motion.is_dragging()
        {
            self.pounce.apply(scene, &mut state.0);
        }
        let striking = actions::strike(scene, &mut state.0, state.1, cursor, input, n as usize);
        let attention = if fallen {
            0.
        } else {
            1. - fx.sleep.max(fx.dizzy).max(fx.happy).max(scene.signature)
        };
        // A held press narrows the eyes. Looking up or being pulled
        // quickly opens them again; a free pounce keeps its hunting look.
        let up = crate::raster::smooth(1. - input.top / (input.points * 0.31)).max(
            crate::raster::smooth(((foot.y + predicted.y) * 190. / input.points - 12.) / 15.),
        );
        let fast = crate::raster::smooth((scene.motion.travel_speed() - 130.) / 365.);
        let hold = fx.hold.max(scene.motion.drag_focus());
        let open_for_drag = if grip.is_some() { fast } else { 0. };
        let flight = if grip.is_none() {
            crate::raster::smooth(scene.render.flight / 0.72)
        } else {
            0.
        };
        let target = hold.max(flight) * attention;
        let lid_limit = 1. - up.max(open_for_drag);
        scene.render.squint = if scene.motion.rolling() || fallen {
            0.
        } else {
            target.max(scene.render.squint - dt * 8.).min(lid_limit)
        };
        scene
            .render
            .gaze
            .track(cursor, input.top * density, dt, attention);
        self.pixels = scene.paint_frame(state, n as usize);
        // Re-clamping the panel around an outstretched paw would move
        // the target away from it. Keep the pre-strike body margins.
        let pos = if let Some(pos) = fixed {
            if !fallen {
                // The host locates the panel relative to the live cursor.
                // Rebase the pursuit from the *visible* ground position so
                // its next ordinary stride starts without a snap or a replay.
                self.pursuit.behind += origin - pos;
                self.pursuit.previous = Some(point);
                self.pursuit.intent = Vec2::ZERO;
                self.pursuit.contact_left = 0.;
                self.placement = Placement::default();
                self.fallen_at = None;
            }
            pos
        } else if striking || waiting {
            self.placement.offset = predicted - origin;
            predicted
        } else {
            self.placement
                .place(input, origin, &self.pixels, n as usize)
        };
        if fallen && self.fallen_at.is_none() {
            self.fallen_at = Some(point + pos + foot);
            self.pounce = actions::Pounce::default();
        }
        self.upper_rest = (!fallen && at_top && pos.y + input.points * (126. - 28.) / 190. > 0.)
            .then_some((point, pos, input.points));
        let fps = if self.quiet < 1.3 {
            scene.motion.settings.fps
        } else if scene.cats[scene.index].style == cat::Style::Columbia
            && scene.signature > 0.001
            && (scene.seat_age < 1.36 || scene.signature < 0.999)
        {
            scene.motion.settings.transition_fps
        } else {
            scene.motion.rest_fps()
        };
        Frame {
            pixels: n,
            x: pos.x,
            y: pos.y,
            fps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Input {
        Input {
            x,
            y,
            left: x,
            top: y,
            right: 1280. - x,
            bottom: 720. - y,
            dt: 1. / 60.,
            points: 224.,
            scale: 1.,
            ..Input::default()
        }
    }

    #[test]
    fn a_resting_panel_is_fixed_through_sit_loaf_sleep_and_the_sleep_letters() {
        for (skin, x, y) in [(0, 640., 1.), (1, 1279., 719.), (2, 1., 360.), (0, 0., 0.)] {
            let mut pet = Pet::new();
            let input = Input {
                skin,
                points: 152.,
                dt: 0.1,
                paint: 1,
                ..at(x, y)
            };
            pet.sample(input);
            let mut anchor = None;
            let mut slept = false;
            for i in 1..510 {
                // Fill the gaps as unpainted packets, then sample at a
                // higher cadence through multiple full letter cycles.
                let paint = u8::from(i < 12 || i % 7 == 0 || i >= 410);
                let f = pet.sample(Input { paint, ..input });
                if i < 8 || paint == 0 {
                    continue;
                }
                let pos = vec2(f.x, f.y);
                let first = *anchor.get_or_insert(pos);
                assert!(
                    (pos - first).length() < 0.1,
                    "edge drift: {skin} {i} {pos:?} vs {first:?}"
                );
                slept |= pet.scene.motion.effects.sleep > 0.98;
            }
            assert!(slept);
        }
    }

    fn drag_frame(
        pet: &mut Pet,
        point: Vec2,
        skin: u32,
        hz: usize,
        buttons: u8,
        paint: bool,
    ) -> Frame {
        pet.sample(Input {
            x: point.x,
            y: point.y,
            left: point.x,
            top: point.y,
            right: 8000. - point.x,
            bottom: 8000. - point.y,
            skin,
            points: 190.,
            scale: if skin == 1 { 2. } else { 1. },
            dt: 1. / hz as f32,
            buttons,
            paint: u8::from(paint),
            ..Input::default()
        })
    }

    fn check_grip(pet: &Pet, f: &Frame) {
        let [(a, b), (c, d)] = pet.scene.render.forepaws;
        let scale = f.pixels as f32 / 190.;
        let gap = vec2(f.x, f.y) + vec2(a + c, b + d) / (2. * scale);
        let width = (a - c).hypot(b - d) / scale;
        assert!(
            gap.length() < 0.05 && (4.0..11.0).contains(&width),
            "grip {gap:?} width {width}"
        );
        assert_eq!(pet.scene.render.lift, 0.);
    }

    #[test]
    fn every_drag_heading_keeps_both_paws_at_the_pointer_at_walk_and_run_speed() {
        for (skin, hz) in [(0, 60), (1, 30), (2, 120)] {
            for i in 0..8 {
                let mut pet = Pet::new();
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let dir = vec2(a.cos(), a.sin());
                let mut point = vec2(4000., 4000.);
                for _ in 0..hz / 2 {
                    drag_frame(&mut pet, point, skin, hz, 1, false);
                }
                let mut distance = 0.;
                for v in [108., 1170.] {
                    for tick in 0..hz {
                        point += dir * (v / hz as f32);
                        let paint = tick + 3 >= hz;
                        let f = drag_frame(&mut pet, point, skin, hz, 1, paint);
                        if paint {
                            check_grip(&pet, &f);
                            let offset = -vec2(f.x + 95., f.y + 126.);
                            assert!(
                                offset.normalize_or_zero().dot(dir) > 0.995,
                                "heading {i} {v}: {offset:?}"
                            );
                            if v < 200. {
                                distance = offset.length();
                            } else {
                                assert!(offset.length() > distance + 3.5);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stopping_a_drag_settles_the_window_once_and_keeps_the_grip() {
        for hz in [30, 60, 144] {
            let mut pet = Pet::new();
            let mut pt = vec2(2100., 3000.);
            drag_frame(&mut pet, pt, 0, hz, 1, true);
            for _ in 0..hz {
                pt.x += 950. / hz as f32;
                drag_frame(&mut pet, pt, 0, hz, 1, false);
            }
            let mut last = f32::MAX;
            for i in 0..hz {
                let f = drag_frame(&mut pet, pt, 0, hz, 1, true);
                check_grip(&pet, &f);
                let distance = -(f.x + 95.);
                let time = i as f32 / hz as f32;
                // A single approach to rest, with the step back made
                // by the rear feet instead of a moving window.
                assert!(distance <= last + 0.1);
                if time > 0.15 {
                    assert!((distance - last).abs() < 0.1);
                }
                last = distance;
            }
            for _ in 0..hz / 2 {
                drag_frame(&mut pet, pt, 0, hz, 0, true);
            }
            assert!(pet.scene.motion.push_grip().is_none() && pet.scene.render.strike.is_none());
        }
    }

    #[test]
    fn all_buttons_and_mixed_chords_track_the_same_eight_way_drag() {
        for first in [1u8, 2, 3, 4] {
            let mut pet = Pet::new();
            let mut p = vec2(2500., 2600.);
            for _ in 0..32 {
                drag_frame(&mut pet, p, 0, 60, first, true);
            }
            assert!(pet.scene.render.squint > 0.8);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let d = vec2(a.cos(), a.sin());
                for i in 0..35 {
                    p += d * 13.;
                    let f = drag_frame(&mut pet, p, 0, 60, first, i >= 30);
                    if i >= 30 {
                        assert!(pet.scene.motion.is_dragging(), "{first} {k}");
                        assert!(
                            pet.scene.render.squint < 0.04,
                            "{first} {k} {}",
                            pet.scene.render.squint
                        );
                        check_grip(&pet, &f);
                        let dir = -vec2(f.x + 95., f.y + 126.).normalize_or_zero();
                        assert!(dir.dot(d) > 0.994, "{first} {k} {dir:?}");
                    }
                }
            }
            if first != 4 {
                for next in [3, 2, 3, 1] {
                    p.x += 7.;
                    let f = drag_frame(&mut pet, p, 0, 60, next, true);
                    check_grip(&pet, &f);
                    assert!(pet.scene.motion.is_dragging());
                    assert!(pet.scene.motion.contact().is_none());
                }
            }
            for _ in 0..25 {
                drag_frame(&mut pet, p, 0, 60, 0, true);
            }
            assert!(!pet.scene.motion.is_dragging() && pet.scene.motion.push_grip().is_none());
        }
    }

    #[test]
    fn high_stare_is_open_even_during_a_long_press() {
        for skin in 0..3 {
            for (y, open) in [(1., true), (20., true), (415., false)] {
                let mut pet = Pet::new();
                let idle = Input {
                    skin,
                    points: 152.,
                    paint: 1,
                    ..at(600., y)
                };
                for i in 0..67 {
                    pet.sample(Input {
                        buttons: u8::from(i > 25),
                        ..idle
                    });
                }
                assert!(pet.scene.motion.effects.hold > 0.97);
                if open {
                    assert!(pet.scene.render.squint < 0.04, "{skin} {y}");
                } else {
                    assert!(pet.scene.render.squint > 0.92);
                }
            }
        }
    }

    #[test]
    fn drag_circles_and_reversals_keep_the_grip_until_release() {
        let mut pet = Pet::new();
        let mut pt = vec2(3000., 3000.);
        drag_frame(&mut pet, pt, 0, 60, 1, true);
        for i in 0..225 {
            let angle = if i < 170 {
                i as f32 * 0.041
            } else {
                std::f32::consts::PI
            };
            pt += vec2(angle.cos(), angle.sin()) * 10.;
            let f = drag_frame(&mut pet, pt, 0, 60, 1, true);
            if i > 8 {
                check_grip(&pet, &f);
            }
        }
        assert!(pet.scene.motion.heading().sin() < -0.99);
    }

    #[test]
    fn a_fallen_pet_stays_on_the_desktop_then_chases_only_the_last_pointer() {
        for (skin, hz) in [(0, 60), (1, 30), (2, 120)] {
            let mut pet = Pet::new();
            let sample = |x, y| Input {
                skin,
                points: 152.,
                dt: 1. / hz as f32,
                paint: 1,
                ..at(x, y)
            };
            let mut last = Vec2::ZERO;
            pet.sample(sample(410., 340.));
            let frames = (hz as f32 * 0.075).round() as i32;
            for i in 0..frames * 6 {
                let progress = (i % frames + 1) as f32 / frames as f32;
                let x = 410.
                    + 180.
                        * if i / frames % 2 == 0 {
                            progress
                        } else {
                            1. - progress
                        };
                let f = pet.sample(sample(x, 340.));
                last = vec2(x + f.x, 340. + f.y);
                if pet.scene.motion.fallen() {
                    break;
                }
            }
            assert!(pet.scene.motion.fallen());
            let mut ticks = 0;
            while pet.scene.motion.fallen() {
                let (x, y) = if ticks < hz * 2 {
                    if ticks % 2 == 0 {
                        (0., 1.)
                    } else {
                        (1279., 719.)
                    }
                } else {
                    (1120., 435.)
                };
                let f = pet.sample(sample(x, y));
                let pos = vec2(x + f.x, y + f.y);
                assert!(
                    (pos - last).length() < 0.01,
                    "drift at {ticks}: {last:?} -> {pos:?}"
                );
                assert_eq!(pet.scene.render.lift, 0.);
                ticks += 1;
                assert!(ticks < hz * 5);
            }
            assert!(ticks > hz * 3);
            assert!(pet.fallen_at.is_none());
            for _ in 0..hz * 2 {
                let f = pet.sample(sample(1120., 435.));
                let pos = vec2(1120. + f.x, 435. + f.y);
                assert!(
                    (pos - last).length() < 3600. / hz as f32,
                    "snap: {last:?} -> {pos:?}"
                );
                assert_eq!(pet.scene.render.lift, 0.);
                assert!(!pet.scene.motion.fallen());
                last = pos;
            }
            assert!(pet.pursuit.behind.length() < 0.05);
            assert!((last + vec2(76., 100.) - vec2(1120., 435.)).length() < 48.);
        }
    }

    #[test]
    fn tracking_speed_gap_and_click_contact_are_independent() {
        for hz in [30, 60, 120] {
            let dt = 1. / hz as f32;
            let mut advances = Vec::new();
            for speed in [0.5, 1., 2.] {
                let mut p = Pursuit::default();
                let tuning = Tracking {
                    speed,
                    gap: 70.,
                    ..Tracking::default()
                };
                p.step(Vec2::ZERO, dt, false, &tuning);
                let end = vec2(750., 0.);
                let (_, advance) = p.step(end, dt, false, &tuning);
                advances.push(advance.x);
                for _ in 0..2 * hz {
                    p.step(end, dt, false, &tuning);
                }
                assert!(p.behind.length() < 0.01);
                assert!((p.spacing - vec2(70., 0.)).length() < 0.02);
                p.step(end, dt, true, &tuning);
                for _ in 0..hz / 7 {
                    p.step(end, dt, false, &tuning);
                }
                assert!(p.spacing.length() < 0.02);
                for _ in 0..hz * 2 {
                    p.step(end, dt, false, &tuning);
                }
                assert!((p.spacing.x - 70.).abs() < 0.02);
            }
            assert!(advances[0] < advances[1] && advances[1] < advances[2]);
        }
    }

    #[test]
    fn waypoint_switch_walks_the_short_arc_and_accounts_for_every_point() {
        use std::f32::consts::{FRAC_PI_2, PI};
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for sign in [-1., 1.] {
                let mut p = Pursuit::default();
                let mouse = vec2(500., 400.);
                let mut tracking = Tracking {
                    gap: 160.,
                    fixed: Some(vec2(-1., 0.)),
                    ..Tracking::default()
                };
                p.step(mouse, dt, false, &tracking);
                p.facing = sign * (PI - 0.09);
                tracking.fixed = Some(vec2(1., 0.));
                let mut position = mouse - p.spacing - p.behind;
                let mut total = 0.;
                let mut arrived = false;
                for _ in 0..hz * 2 {
                    let before = p.facing;
                    let (_, step) = p.step(mouse, dt, false, &tracking);
                    let next = mouse - p.spacing - p.behind;
                    assert!((next - position - step).length() < 0.0015);
                    position = next;
                    let turn = p.facing - before;
                    assert!(turn.abs() <= 12. * tracking.turn_rate * dt + 1e-5);
                    if !arrived {
                        total += turn.abs();
                        assert!(step.length() > 0., "stalled at {position:?}");
                        assert!(step.length() < 720. * dt, "jump: {step:?}");
                        let nose =
                            vec2(p.facing.sin(), p.facing.cos() * GROUND_Y).normalize_or_zero();
                        assert!(nose.dot(step.normalize_or_zero()) > 0.96 || step.length() < 0.1);
                    }
                    if p.behind == Vec2::ZERO {
                        arrived = true;
                        break;
                    }
                }
                assert!(arrived && (position - mouse - vec2(160., 0.)).length() < 0.01);
                assert!(total < FRAC_PI_2 + 0.35, "detour: {total}");
            }
        }
    }

    #[test]
    fn reversing_a_wide_offset_uses_pointer_pace_instead_of_the_gap_jump() {
        let dt = 1. / 60.;
        let tracking = Tracking {
            gap: 110.,
            ..Tracking::default()
        };
        let mut p = Pursuit::default();
        let mut mouse = vec2(610., 410.);
        p.facing = std::f32::consts::FRAC_PI_2;
        p.heading = vec2(1., 0.);
        p.step(mouse, dt, false, &tracking);
        let mut count = 0;
        for i in 0..180 {
            if i % 2 == 0 {
                mouse.x -= 1.;
            }
            let old = p.facing;
            p.step(mouse, dt, false, &tracking);
            if p.slow_reverse {
                count += 1;
                assert!((old - p.facing).abs() < 4. * dt);
            }
        }
        assert!(
            count > 45 && p.behind.length() < 2.,
            "frames {count}, lag {:?}",
            p.behind
        );
    }

    #[test]
    fn fractional_backing_scales_preserve_trajectory_and_grip() {
        let mut base = Pet::new();
        let mut scaled = [Pet::new(), Pet::new(), Pet::new()];
        for tick in 0..165 {
            let input = Input {
                dt: 1. / 60.,
                points: 152.,
                scale: 1.,
                buttons: u8::from((74..143).contains(&tick)),
                paint: u8::from(tick % 5 == 0),
                ..at(306. + 2. * tick as f32, 360.)
            };
            let reference = base.sample(input);
            for (pet, scale) in scaled.iter_mut().zip([1.25, 1.5, 2.]) {
                let frame = pet.sample(Input { scale, ..input });
                let delta =
                    crate::motion::wrap(pet.scene.motion.heading() - base.scene.motion.heading());
                assert!(delta.abs() < 0.0005, "{scale} {tick}: {delta}");
                if input.paint == 0 {
                    continue;
                }
                assert_eq!(frame.pixels, (152. * scale) as u32);
                assert_eq!(pet.pixels.len(), (frame.pixels as usize).pow(2));
                assert_eq!(frame.fps, reference.fps);
                assert!(
                    (frame.x - reference.x).hypot(frame.y - reference.y) < 2.5,
                    "{tick} {scale} {:?} {:?}",
                    (reference.x, reference.y),
                    (frame.x, frame.y)
                );
                if (124..143).contains(&tick) {
                    let [a, b] = pet.scene.render.forepaws;
                    let error = vec2(frame.x, frame.y) + vec2(a.0 + b.0, a.1 + b.1) / (2. * scale);
                    assert!(error.length() < 0.1, "grip error {error:?}");
                }
            }
        }
    }

    #[test]
    fn a_new_stroke_immediately_interrupts_a_mouse_pivot() {
        let mut pet = Pet::new();
        let mut tick = |x, y| {
            pet.sample(Input {
                paint: 0,
                ..at(x, y)
            });
            pet.scene.motion.pivoting_after_travel()
        };
        for i in 0..60 {
            tick(400. + 3. * i as f32, 400.);
        }
        assert!((0..60).any(|_| tick(577., 400.)));
        assert!(!tick(588., 398.));
    }

    #[test]
    fn near_half_turns_choose_the_shorter_side_across_the_angle_seam() {
        use std::f32::consts::PI;
        for sign in [-1., 1.] {
            let from = sign * (PI - 0.05);
            let to = -sign * (PI - 0.06);
            let step = desktop_turn(from, to, 1., 1. / 60.);
            assert!((step - sign * 0.11).abs() < 1e-5);
            let step = desktop_turn(0., sign * (PI - 0.002), 1., 1. / 120.);
            assert!((step - sign * 0.1).abs() < 1e-5);
        }
    }

    #[test]
    fn the_cat_orbits_the_mouse_before_sitting_and_the_seat_never_spins() {
        for (skin, hz, dx, dy) in [(0, 60, 120., 0.), (1, 30, 0., -180.), (2, 120, 120., 0.)] {
            let mut pet = Pet::new();
            pet.select_skin(skin);
            let cfg = &mut pet.scene.motion.settings;
            cfg.sit_after = 1.;
            cfg.return_delay = 0.46;
            cfg.turn_rate = 1.71;
            let dt = 1. / hz as f32;
            let mut anchor = None;
            let mut seated = None;
            let mut turning = 0;
            for i in 0..hz * 5 {
                let t = i.min(hz) as f32 * dt;
                let previous = pet.scene.motion.heading();
                let f = pet.sample(Input {
                    dt,
                    skin: skin as u32,
                    points: 152.,
                    scale: 2.,
                    paint: u8::from(i >= hz),
                    ..at(620. + dx * t, 405. + dy * t)
                });
                if i < hz {
                    continue;
                }
                let yaw = pet.scene.motion.heading();
                let delta = crate::motion::wrap(yaw - previous).abs();
                if pet.scene.signature > 0.001 || pet.scene.motion.rest_seconds() > 1.001 {
                    let locked = *seated.get_or_insert(yaw);
                    assert!(
                        crate::motion::wrap(yaw - locked).abs() < 0.0001 && delta < 0.0001,
                        "skin {skin}, frame {i}: rotating in a seated pose"
                    );
                } else if i > hz + hz * 2 / 5 && delta > 0.00001 {
                    // Unproject the ground origin into the mouse's plane.
                    let at = vec2(f.x + 76., (f.y + 100.8) / GROUND_Y);
                    let radius = *anchor.get_or_insert(at.length());
                    assert!(
                        radius > 22. && (at.length() - radius).abs() < 1.6,
                        "skin {skin}, frame {i}: {radius:?} to {at:?}"
                    );
                    assert!(
                        delta <= pet.scene.motion.settings.home_speed.to_radians() * dt + 0.0001
                    );
                    turning += 1;
                }
            }
            assert!(
                turning >= hz && seated.is_some(),
                "skin {skin}: {turning}, {seated:?}"
            );
        }
    }

    fn idle_sample(pet: &mut Pet, x: f32, y: f32, skin: usize, paint: bool) -> Vec2 {
        let f = pet.sample(Input {
            points: 152.,
            scale: 1.5,
            skin: skin as u32,
            paint: u8::from(paint),
            ..at(x, y)
        });
        vec2(f.x + 76., f.y + 100.8)
    }

    #[test]
    fn even_the_first_idle_waits_for_the_target_before_sitting() {
        let mut pet = Pet::new();
        pet.scene.motion.settings.sit_after = 1.;
        pet.scene.motion.settings.return_delay = 2.;
        for _ in 0..105 {
            idle_sample(&mut pet, 640., 360., 0, false);
        }
        assert!(pet.scene.motion.heading().abs() < 0.01);
        assert!(pet.scene.motion.rest_seconds() < 1.);
        for _ in 0..160 {
            idle_sample(&mut pet, 640., 360., 0, false);
        }
        let pos = idle_sample(&mut pet, 640., 360., 0, true);
        assert!(pos.x > 15. && pos.y < 0.);
        assert!(pet.scene.motion.rest_seconds() > 1.);
    }

    #[test]
    fn one_idle_bearing_from_the_first_return_through_sleep() {
        for skin in 0..3 {
            let mut pet = Pet::new();
            pet.select_skin(skin);
            pet.scene.motion.settings.sit_after = 6.;
            for i in 0..60 {
                idle_sample(&mut pet, 420. + i as f32 * 3., 350., skin, false);
            }
            let mut anchor = None;
            for i in 0..2700 {
                let draw = i % 30 == 0 && i >= 180;
                let foot = idle_sample(&mut pet, 597., 350., skin, draw);
                if draw {
                    let yaw = pet.scene.motion.heading();
                    let first = *anchor.get_or_insert((foot, yaw));
                    assert!(
                        first.1.abs() > 0.45,
                        "unexpected front stop: {skin} {first:?}"
                    );
                    assert!(
                        (foot - first.0).length() < 1. && (yaw - first.1).abs() < 0.001,
                        "{skin} {i} {first:?} vs {foot:?} {yaw}"
                    );
                }
            }
            assert!(pet.scene.motion.effects.sleep > 0.98);
        }
    }

    #[test]
    fn idle_slots_are_screen_relative_and_independent_of_follow_spacing() {
        for i in 1..=8 {
            for gap in [0., 80.] {
                let mut pet = Pet::new();
                let skin = i as usize % 3;
                pet.select_skin(skin);
                let cfg = &mut pet.scene.motion.settings;
                cfg.sit_after = 1.;
                cfg.follow_gap = gap;
                cfg.follow_position = if gap == 0. { 0 } else { 5 };
                cfg.idle_position = i;
                cfg.idle_gap = if i % 2 == 0 { 120. } else { 95. };
                let target = crate::settings::direction(i).unwrap() * cfg.idle_gap;
                pet.sync_tracking();
                for k in 0..90 {
                    idle_sample(&mut pet, 412. + k as f32 * 2., 340., skin, false);
                }
                let mut last = None;
                for k in 0..300 {
                    let pos = idle_sample(&mut pet, 590., 340., skin, k >= 220);
                    if k >= 220 {
                        assert!(
                            (pos - target).length() < 1.,
                            "idle {i} follow {gap} at frame {k}: {pos:?} vs {target:?}"
                        );
                        if let Some(at) = last {
                            assert!((pos - at).length() < 0.1);
                        }
                        last = Some(pos);
                    }
                }
                assert!(pet.scene.motion.rest_seconds() > 1.);
            }
        }
    }

    #[test]
    fn a_live_idle_edit_moves_a_seated_cat_and_can_be_interrupted() {
        let mut pet = Pet::new();
        pet.scene.motion.settings.sit_after = 1.;
        for _ in 0..230 {
            idle_sample(&mut pet, 640., 360., 0, false);
        }
        assert!(pet.scene.motion.rest_seconds() > 1.);
        pet.scene.motion.settings.idle_position = 1;
        pet.scene.motion.settings.idle_gap = 120.;
        pet.sync_tracking();
        for _ in 0..210 {
            idle_sample(&mut pet, 640., 360., 0, false);
        }
        let pos = idle_sample(&mut pet, 640., 360., 0, true);
        assert!((pos - vec2(120., 0.)).length() < 1., "{pos:?}");
        pet.scene.motion.settings.idle_position = 5;
        pet.sync_tracking();
        for _ in 0..55 {
            idle_sample(&mut pet, 640., 360., 0, false);
        }
        assert!(pet.scene.motion.pivoting_after_travel() || pet.scene.motion.rest_seconds() < 1.);
        for i in 0..35 {
            idle_sample(&mut pet, 640. + i as f32 * 3., 360., 0, false);
        }
        assert!(pet.scene.motion.rest_seconds() < 0.06);
    }

    #[test]
    fn a_distant_idle_slot_releases_for_a_click_then_reacquires_the_same_slot() {
        for slot in 1..=8 {
            let mut pet = Pet::new();
            let cfg = &mut pet.scene.motion.settings;
            cfg.idle_position = slot;
            cfg.idle_gap = 160.;
            cfg.sit_after = 1.;
            pet.sync_tracking();
            let target = crate::settings::direction(slot).unwrap() * 160.;
            for _ in 0..240 {
                idle_sample(&mut pet, 640., 360., 0, false);
            }
            let pos = idle_sample(&mut pet, 640., 360., 0, true);
            assert!((pos - target).length() < 1., "{slot} {pos:?}");
            let mut hit = false;
            for frame in 0..50 {
                let f = pet.sample(Input {
                    buttons: u8::from(frame < 3),
                    paint: 1,
                    points: 152.,
                    scale: 2.,
                    ..at(640., 360.)
                });
                if pet.scene.motion.contact().is_some() {
                    let (x, y) = pet.scene.render.forepaws[0];
                    let miss = vec2(f.x + x / 2., f.y + y / 2.).length();
                    assert!(miss < 3., "slot {slot} at {frame} missed by {miss}");
                    hit = true;
                }
            }
            assert!(hit, "slot {slot} missed tap");
            for _ in 0..210 {
                idle_sample(&mut pet, 640., 360., 0, false);
            }
            let after = idle_sample(&mut pet, 640., 360., 0, true);
            assert!((after - target).length() < 1., "after {slot} {after:?}");
        }
    }

    #[test]
    fn fixed_ground_position_is_independent_of_approach_and_pixel_density() {
        for scale in [1, 2] {
            let mut p = Pet::new();
            let side = vec2(-1., 1.).normalize_or_zero();
            p.tracking.gap = 125.;
            p.tracking.fixed = Some(side);
            for direction in [-1., 1.] {
                let mut frame = Frame::default();
                for i in 0..180 {
                    frame = p.sample(Input {
                        scale: scale as f32,
                        paint: u8::from(i == 179),
                        ..at(640. + direction * (i.min(60) as f32) * 2., 335.)
                    });
                }
                let anchor = vec2(frame.x, frame.y) + vec2(95., 126.) * (224. / 190.);
                assert!((anchor - side * 125.).length() < 1.5, "landing {anchor:?}");
                let facing = p.scene.motion.heading();
                let toward = vec2(facing.sin(), facing.cos() * GROUND_Y).normalize_or_zero();
                assert!(toward.dot(-side) > 0.99);
            }
        }
    }

    #[test]
    fn reversal_never_translates_the_body_outside_the_footwork_budget() {
        let mut p = Pet::new();
        p.tracking.gap = 140.;
        let mut prev = Vec2::ZERO;
        for i in 0..146 {
            let x = if i <= 60 {
                280. + i as f32 * 6.
            } else {
                640. - (i - 60) as f32 * 5.
            };
            let frame = p.sample(Input {
                scale: 2.,
                points: 190.,
                paint: u8::from(i >= 56),
                ..at(x, 400.)
            });
            let center = vec2(x + frame.x, 400. + frame.y);
            if i >= 60 {
                assert!(
                    (center - prev).length() < 15.,
                    "slide at {i}: {center:?} {prev:?}"
                );
                assert!(p.scene.motion.travel_speed() > 25., "stalled on frame {i}");
            }
            prev = center;
        }
    }

    #[test]
    fn menu_options_survive_pause_and_skin_changes() {
        let point = Input {
            skin: 1,
            ..at(625., 330.)
        };
        let mut p = Pet::new();
        p.set_options(false, false, false);
        p.reset();
        for _ in 0..340 {
            p.sample(point);
        }
        {
            let settings = &p.scene.motion.settings;
            assert!(!settings.scroll && !settings.sit && !settings.volume);
            assert_eq!(p.scene.signature, 0.);
        }
        p.set_options(true, true, true);
        for _ in 0..30 {
            p.sample(point);
        }
        {
            let settings = &p.scene.motion.settings;
            assert!(settings.scroll && settings.sit && settings.volume);
            assert!(p.scene.signature > 0.99);
        }
    }

    #[test]
    fn columbia_sits_again_after_a_nudge_without_affecting_other_skins() {
        let mut pet = Pet::new();
        let skin = pet
            .scene
            .cats
            .iter()
            .position(|c| c.style == cat::Style::Columbia)
            .unwrap() as u32;
        let point = Input {
            skin,
            ..at(180., 210.)
        };
        for _ in 0..(60 * 43) {
            pet.sample(point);
        }
        assert!(pet.scene.motion.effects.sleep > 0.99);
        let wake = Input { x: 192., ..point };
        for _ in 0..(60 * 5) {
            pet.sample(wake);
        }
        assert!(pet.scene.signature > 0.99 && pet.scene.seat_age > 1.3);
        pet.sample(at(192., 210.));
        assert_eq!(pet.scene.signature, 0.);
        assert_eq!(pet.scene.motion.settings.nap_after, 3.25);
        assert_eq!(pet.scene.motion.settings.sit_after, 6.);
    }

    #[test]
    fn a_flick_runs_to_the_pointer_without_snapping_or_overshooting() {
        for hz in [30, 60, 120, 144] {
            let mut pursuit = Pursuit::default();
            let dt = 1. / hz as f32;
            pursuit.step(Vec2::ZERO, dt, false, &Tracking::default());
            let mut moved = 0.;
            for i in 1..=hz {
                let (_, d) = pursuit.step(vec2(410., 0.), dt, false, &Tracking::default());
                assert!(d.x >= 0. && d.x <= dt * 1551.);
                moved += d.x;
                if i == hz / 5 {
                    assert!((290.0..=315.0).contains(&moved), "hz={hz} {moved}");
                }
                if i >= hz / 2 {
                    assert!(pursuit.behind.length() < 0.5);
                }
            }
            assert!((moved - 410.).abs() < 0.01);
        }
    }

    #[test]
    fn idle_throttling_and_large_monitor_jumps_do_not_skip_the_first_stride() {
        let mut pet = Pet::new();
        for _ in 0..30 {
            pet.sample(Input {
                dt: 1. / 12.,
                ..at(120., 180.)
            });
        }
        pet.sample(Input {
            dt: 1. / 12.,
            ..at(530., 180.)
        });
        assert!(pet.pursuit.behind.x > 380.);
        let mut pursuit = Pursuit::default();
        pursuit.step(Vec2::ZERO, 1. / 60., false, &Tracking::default());
        let (_, first) = pursuit.step(vec2(3000., 0.), 1. / 60., false, &Tracking::default());
        assert!(first.x > 0. && first.x < 200.);
        for _ in 0..10 {
            pursuit.step(vec2(3000., 0.), 1. / 60., true, &Tracking::default());
        }
        assert!(pursuit.behind.length() < 1.);
    }

    #[test]
    fn follow_curve_matches_the_measured_rightward_throw() {
        for scale in [1, 2] {
            let mut pet = Pet::new();
            for i in 0..106 {
                pet.sample(Input {
                    scale: scale as f32,
                    ..at(600. - 3. * i.min(60) as f32, 365.)
                });
            }
            // Approximate dark silhouette centroid at 100, 200, 300 and
            // 400 ms. Browser samples are one video frame apart.
            for i in 1..=24 {
                let paint = u8::from(i % 6 == 0);
                let f = pet.sample(Input {
                    scale: scale as f32,
                    paint,
                    ..at(830., 365.)
                });
                if paint != 0 {
                    let mut sum = 0.;
                    let mut count = 0;
                    for (j, p) in pet.pixels.iter().enumerate() {
                        if p >> 24 > 180 && (p >> 16) & 255 < 90 {
                            sum += (j % f.pixels as usize) as f32 / scale as f32;
                            count += 1;
                        }
                    }
                    let lag = -(f.x + sum / count as f32);
                    let target = [286., 168., 69., 43.][i / 6 - 1];
                    assert!((lag - target).abs() < 29., "frame {i} scale {scale}: {lag}");
                }
            }
        }
    }

    #[test]
    fn all_four_edges_keep_the_same_heading_as_open_desktop() {
        for (origin, dir) in [
            (vec2(220., 0.), vec2(4., 0.)),
            (vec2(1020., 719.), vec2(-4., 0.)),
            (vec2(0., 640.), vec2(0., -3.)),
            (vec2(1279., 80.), vec2(0., 3.)),
        ] {
            let mut pet = Pet::new();
            let mut inside = Pet::new();
            for i in 0..150 {
                let here = origin + dir * i as f32;
                let center = vec2(640., 360.) + dir * (i as f32 - 75.);
                let paint = u8::from(i % 11 == 0);
                let f = pet.sample(Input {
                    paint,
                    ..at(here.x, here.y)
                });
                inside.sample(at(center.x, center.y));
                if paint != 0 {
                    let n = f.pixels as usize;
                    for (j, p) in pet.pixels.iter().enumerate() {
                        if p >> 24 > 84 {
                            let x = here.x + f.x + (j % n) as f32;
                            let y = here.y + f.y + (j / n) as f32;
                            assert!((0.0..1280.).contains(&x) && (0.0..720.).contains(&y));
                        }
                    }
                }
            }
            let (_, angle, _) = pet.scene.simulate(1. / 60., dir.x, dir.y, 0, 0);
            let (_, plain, _) = inside.scene.simulate(1. / 60., dir.x, dir.y, 0, 0);
            let target = dir.normalize_or_zero();
            assert!(
                (angle - plain).abs() < 0.005 && vec2(angle.sin(), angle.cos()).dot(target) > 0.99,
                "{angle} {plain}"
            );
        }
    }

    #[test]
    fn visible_iris_aims_at_the_actual_pointer_including_edge_clamping() {
        for skin in 0..3 {
            for (scale, points) in [(1, 152), (2, 224)] {
                for y in [1., 360., 719.] {
                    for dir in [-1., 1.] {
                        let mut pet = Pet::new();
                        let mut frame = Frame::default();
                        for tick in 0..52 {
                            let p = at(640. + tick as f32 * dir * 2.5, y);
                            // Negative display origin, with the same physical margins.
                            frame = pet.sample(Input {
                                x: p.x - 1280.,
                                y: p.y - 720.,
                                skin,
                                scale: scale as f32,
                                points: points as f32,
                                paint: u8::from(tick >= 32),
                                ..p
                            });
                        }
                        let cursor = -vec2(frame.x, frame.y) * scale as f32;
                        let gaze = &pet.scene.render.gaze;
                        let (eye, shift, visible) = gaze
                            .projection
                            .into_iter()
                            .max_by(|a, b| a.2.total_cmp(&b.2))
                            .unwrap();
                        let expected = (cursor - eye).normalize_or_zero();
                        let agreement = expected.dot(shift.normalize_or_zero());
                        assert!(
                            visible > 0.1 && agreement > 0.91,
                            "skin={skin}, scale={scale}, y={y}, dir={dir}, expected={expected:?}, shift={shift:?}, agreement={agreement}"
                        );
                        if y < 3. {
                            assert!(
                                shift.y < 0. && gaze.forward.y > 0.22,
                                "{skin} {:?}",
                                gaze.forward
                            );
                        } else {
                            assert!(
                                shift.y > 0. && gaze.forward.y < 0.04,
                                "{skin} {:?}",
                                gaze.forward
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn corner_fixation_uses_the_clamped_head_not_the_walking_direction() {
        for (x, y) in [(0., 0.), (1279., 0.), (0., 719.), (1279., 719.)] {
            let mut pet = Pet::new();
            for tick in 0..32 {
                let frame = pet.sample(Input {
                    skin: 1,
                    paint: 1,
                    ..at(x, y)
                });
                if tick < 18 {
                    continue;
                }
                let point = -vec2(frame.x, frame.y);
                for (center, offset, visibility) in pet.scene.render.gaze.projection {
                    if visibility > 0.35 {
                        assert!(
                            offset.dot(point - center) > 0.,
                            "corner {x} {y}: {offset:?}"
                        );
                    }
                }
            }
            let nose = pet.scene.render.gaze.forward;
            assert_eq!(nose.x > 0., x > 640.);
            assert_eq!(nose.y > 0., y == 0.);
        }
    }

    #[test]
    fn quick_reversal_looks_at_the_new_point_before_the_body_arrives() {
        for skin in 0..3 {
            let mut pet = Pet::new();
            for tick in 0..36 {
                pet.sample(Input {
                    skin,
                    paint: 1,
                    ..at(250. + tick as f32 * 3., 350.)
                });
            }
            for x in [900., 80., 860.] {
                let mut f = Frame::default();
                for _ in 0..2 {
                    f = pet.sample(Input {
                        skin,
                        paint: 1,
                        ..at(x, 350.)
                    });
                }
                assert!(pet.pursuit.behind.length() > 140.);
                let (eye, shift, _) = pet
                    .scene
                    .render
                    .gaze
                    .projection
                    .into_iter()
                    .max_by(|a, b| a.2.total_cmp(&b.2))
                    .unwrap();
                let mouse = -vec2(f.x, f.y);
                assert!(
                    (mouse - eye)
                        .normalize_or_zero()
                        .dot(shift.normalize_or_zero())
                        > 0.9,
                    "skin={skin}, eye={eye:?} mouse={mouse:?} shift={shift:?}"
                );
            }
        }
    }

    #[test]
    fn upper_edge_gaze_releases_and_does_not_affect_the_closed_eye_sit() {
        let mut pet = Pet::new();
        for tick in 0..84 {
            let y = if tick < 30 { 1. } else { 719. };
            pet.sample(Input {
                skin: 1,
                paint: 1,
                ..at(600., y)
            });
            if tick == 29 {
                assert!(pet.scene.render.gaze.forward.y > 0.3);
            }
        }
        assert!(pet.scene.render.gaze.forward.y <= 0.01);
        for i in 0..330 {
            pet.sample(Input {
                skin: 1,
                paint: u8::from(i >= 320),
                ..at(600., 719.)
            });
        }
        assert!(pet.scene.signature > 0.999);
        for (_, shift, _) in pet.scene.render.gaze.projection {
            assert!(shift.length() < 0.002);
        }
    }

    #[test]
    fn a_complete_click_between_refreshes_still_hits_and_a_reversed_drag_does_not() {
        for mask in [1, 2, 3, 4] {
            for peak in [0., 32.] {
                let mut pet = Pet::new();
                let point = at(380., 280.);
                pet.sample(point);
                pet.sample(Input {
                    buttons: mask,
                    dt: 0.003,
                    ..point
                });
                pet.sample(Input {
                    peak,
                    dt: 0.004,
                    ..point
                });
                let drag = peak > 0.;
                assert_eq!(pet.scene.motion.needs_clearance(), drag);
                let mut hit = false;
                for _ in 0..24 {
                    pet.sample(point);
                    hit |= pet.scene.motion.contact().is_some();
                }
                assert_ne!(hit, drag);
            }
        }
    }

    #[test]
    fn volume_loading_text_and_cancel_reach_the_live_engine() {
        let mut pet = Pet::new();
        let input = at(-150., 300.);
        pet.sample(Input { volume: 1, ..input });
        assert!(pet.scene.motion.volume_open() > 0.);
        for _ in 0..90 {
            pet.sample(Input {
                loading: 1,
                ..input
            });
        }
        assert!(pet.scene.motion.effects.loading > 0.9);
        pet.sample(Input {
            role: 1,
            buttons: 1,
            ..input
        });
        pet.sample(Input {
            role: 1,
            buttons: 1,
            x: -120.,
            ..input
        });
        assert!(pet.scene.motion.over_text() && pet.scene.motion.is_dragging());
        pet.reset();
        assert!(!pet.scene.motion.is_dragging() && !pet.scene.motion.over_text());
        assert!(pet.pursuit.previous.is_none());
    }
}
