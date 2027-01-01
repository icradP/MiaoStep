// SPDX-License-Identifier: AGPL-3.0-only
//! Shared desktop controller. All coordinates are logical points with Y down.
//! Hosts supply the pointer, display bounds and backing scale. A single
//! simulation produces a premultiplied bitmap and a pointer-relative origin.
mod actions;
pub(crate) mod appearance;
pub(crate) mod chalk;
pub(crate) mod fence;
pub(crate) mod focus;
mod grab;
mod handoff;
mod hit;
pub(crate) mod layout;
pub(crate) mod light;
pub(crate) mod options;
mod pickup;
mod pivot;
mod portal;
mod pounce;
mod sleep;
mod toys;
use crate::{
    Scene, cat,
    motion::{Form, GROUND_Y, desktop_turn},
    pose::{Vec2, vec2},
};
pub(crate) use toys::showcase;
// 256 logical points at up to 400% display scaling.
pub(crate) const MAX_BITMAP: usize = 1024;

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
}
impl Default for Tracking {
    fn default() -> Self {
        Self {
            speed: 1.,
            gap: 0.,
            fixed: None,
            turn_rate: 1.24,
            reach: 0.,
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
    previous: Option<Vec2>,
    behind: Vec2,
    unpainted_travel: Vec2,
}

impl Pursuit {
    // A grip can reach faster than a run. Limit the final pose in world
    // space, including a heel turn that puts the tip on the other side.
    fn reach_grip(&mut self, origin: Vec2, held: Vec2, previous: Vec2, budget: f32) -> Vec2 {
        let delta = held - previous;
        if delta.length_squared() <= budget * budget {
            return held;
        }
        let reached = previous + delta.normalize_or_zero() * budget;
        // Resume a released drag from the feet's actual progress.
        self.behind += origin - reached;
        reached
    }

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
            // Rolling uses the ball's travel axis. A direction change
            // must not switch the follow side on the first upright frame.
            if self.rolling {
                self.intent = Vec2::ZERO;
            } else {
                self.intent = self.intent * (-length / 6.).exp() + raw;
                if self.intent.length() >= 2. {
                    self.heading = self.intent.normalize_or_zero();
                    self.intent = self.heading * self.intent.length().min(7.);
                }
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
        let elapsed = dt;
        // A button may change the paw's target but never the cat's
        // travel budget. A distant click must be allowed to outrun it.
        let dt = dt * tracking.speed;
        let mut budget = 1550. * dt;
        if self.behind != Vec2::ZERO {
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
        (raw, step)
    }
}

#[derive(Default)]
struct Placement {
    offset: Vec2,
    grip_margin: f32,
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
            // A planted paw needs less space than a sleeping or rolling
            // body. Give up only the margin on the pointer's side.
            if input.left < input.right {
                lo.x -= self.grip_margin * size;
            } else {
                hi.x += self.grip_margin * size;
            }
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
            // Use one response through the last pixel. Switching decay
            // rates at the seam can discharge a large offset in one tick.
            (required + (last - required) * (-input.dt * 19.).exp()).clamp(low.min(high), high)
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
    pub(crate) lighting: light::Field,
    pub(crate) pointer: crate::yarn::Pointer,
    pivot: pivot::Pivot,
    ball_approach: grab::Approach,
    following_hand: bool,
    deferred_ball_buttons: u8,
    pub(crate) toys: toys::World,
    pub(crate) chalk: chalk::Chalk,
    pub(crate) focus: focus::Focus,
    attached: bool,
    pub(crate) scene: Scene,
    pub(crate) originals: Vec<cat::Cat>,
    tracking: Tracking,
    idle_settings: (u8, f32),
    applied_skin: Option<usize>,
    animating: bool,
    canvas_size: f32,
    last_short_edge: f32,
    last_ground: Option<Vec2>,
    parked: bool,
    fence: fence::Enclosure,
    nap: sleep::Nap,
    pickup: pickup::Pickup,
    roam: toys::roam::Roam,
    routine: toys::routine::Routine,
    handoff: handoff::Handoff,
    pub(crate) silhouette: hit::Silhouette,
    parked_press: Option<u32>,
    pub(crate) pixels: Vec<u32>,
    pursuit: Pursuit,
    pounce: pounce::Pounce,
    air_pat: actions::AirPat,
    portal: Option<portal::Portal>,
    upper_rest: Option<(Vec2, Vec2, f32)>,
    placement: Placement,
    pub(crate) displays: layout::Layout,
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
        let mut pet = Self {
            lighting: Default::default(),
            pointer: Default::default(),
            pivot: Default::default(),
            ball_approach: Default::default(),
            following_hand: false,
            deferred_ball_buttons: 0,
            toys: Default::default(),
            chalk: Default::default(),
            focus: Default::default(),
            attached: false,
            originals: scene.cats.clone(),
            tracking: Tracking::default(),
            idle_settings: (0, 0.),
            applied_skin: None,
            animating: true,
            canvas_size: 0.,
            last_short_edge: 0.,
            last_ground: None,
            parked: false,
            fence: Default::default(),
            nap: Default::default(),
            pickup: Default::default(),
            roam: Default::default(),
            routine: Default::default(),
            handoff: Default::default(),
            silhouette: Default::default(),
            parked_press: None,
            scene,
            pixels: vec![],
            pursuit: Pursuit::default(),
            pounce: pounce::Pounce::default(),
            air_pat: actions::AirPat::default(),
            portal: None,
            upper_rest: None,
            placement: Placement::default(),
            displays: layout::Layout::default(),
            fallen_at: None,
            press: None,
            quiet: 0.,
        };
        let initial = pet.scene.current();
        pet.select_skin(initial);
        pet
    }

    pub(crate) fn poll_settings(&mut self) -> bool {
        if !self.scene.poll_settings() {
            return false;
        }
        self.sync_tracking();
        self.placement = Placement::default();
        self.upper_rest = None;
        self.applied_skin = Some(self.scene.current());
        self.originals.clone_from(&self.scene.cats);
        true
    }

    #[cfg(any(windows, test))]
    pub(crate) fn parked_ground(&self) -> Option<Vec2> {
        self.last_ground
            .filter(|_| !self.scene.motion.settings.follow_enabled)
    }

    // Windows re-expresses the whole desktop when changing DPI. Keep one
    // coordinate system until a grab, flight or delivery has finished so
    // changing monitors cannot release a ball or reset a planned landing.
    #[cfg(any(windows, test))]
    pub(crate) fn play_dpi(&self, previous: usize, next: usize) -> usize {
        let playing = self.toys.held().is_some()
            || self.toys.action.is_some()
            || self.fence.traveling()
            || self.roam.active()
            || self.pickup.active()
            || self.handoff.active()
            || self.parked_press.is_some();
        if previous > 0 && playing {
            previous
        } else {
            next
        }
    }

    // A new Windows DPI changes the coordinate system, even far from the
    // primary origin. Keep the rendered ground point in physical pixels.
    // macOS already uses a common logical space across all backing scales.
    #[cfg(any(windows, test))]
    pub(crate) fn change_pixel_scale(&mut self, ratio: f32) {
        self.toys.rescale(ratio);
        let p = &mut self.pursuit;
        if let Some(cursor) = &mut p.previous {
            *cursor *= ratio;
        }
        let stance = self.scene.motion.change_pixel_scale(ratio);
        p.behind += (p.behind + p.spacing + stance) * (ratio - 1.);
        p.intent *= ratio;
        for point in [&mut self.press, &mut self.fallen_at, &mut self.last_ground]
            .into_iter()
            .flatten()
        {
            *point *= ratio;
        }
        self.placement.offset *= ratio;
        self.placement.rest = None;
        self.upper_rest = None;
        self.pounce.change_pixel_scale(ratio);
        if let Some(portal) = &mut self.portal {
            portal.change_pixel_scale(ratio);
        }
    }

    // A topology change can invalidate coordinates while the native event
    // queue still owns a physical press.
    pub(crate) fn reset_tracking(&mut self) {
        self.pointer.reset();
        self.toys.reset_tracking();
        self.focus = Default::default();
        self.pivot = Default::default();
        self.pickup = Default::default();
        self.roam = Default::default();
        self.routine = Default::default();
        self.fence.cancel();
        self.chalk.steps = Default::default();
        self.handoff = Default::default();
        self.silhouette = Default::default();
        self.parked_press = None;
        self.ball_approach = Default::default();
        self.following_hand = false;
        self.deferred_ball_buttons = 0;
        self.pursuit = Pursuit::default();
        self.pounce = pounce::Pounce::default();
        self.air_pat = actions::AirPat::default();
        self.portal = None;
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
        self.scene.follow_notice = 0.;
        self.press = None;
        self.scene.motion.cancel_input();
    }

    pub(crate) fn select_skin(&mut self, index: usize) {
        let scene = &mut self.scene;
        if index >= scene.cats.len() {
            return;
        }
        if self.applied_skin != Some(index) || scene.current() != index {
            self.applied_skin = Some(index);
            self.placement = Placement::default();
            self.upper_rest = None;
            scene.select(index);
            let settings = &mut scene.motion.settings;
            if !settings.custom_rest_schedule {
                if scene.cats[scene.index].style == cat::Style::Columbia {
                    settings.sit_after = 3.2;
                    // Leave room to put both paws down even after a short wake.
                    settings.nap_after = 8.;
                } else {
                    settings.sit_after = crate::settings::Settings::default().sit_after;
                    settings.nap_after = 3.25;
                }
                settings.validate_rest_times();
            }
        }
    }

    // The global switch keeps positioning and the native cursor active.
    // Freeze the renderer clock as well as the pose (tail, hair and gaze).
    fn still_frame(&mut self, input: Input) -> Frame {
        self.select_skin(input.skin as usize);
        let point = vec2(input.x, input.y);
        let scale = input.points / 190.;
        self.tracking.reach = 36. * scale;
        self.pursuit
            .step(point, input.dt.clamp(0.0001, 0.1), false, &self.tracking);
        if input.paint == 0 {
            return Frame::default();
        }
        let n = (input.points * input.scale)
            .round()
            .clamp(16., MAX_BITMAP as f32) as usize;
        let scene = &mut self.scene;
        scene.render.shadow_amount = scene.motion.settings.shadow_strength;
        let mut still = crate::pose::stand();
        if self.parked {
            let cfg = &scene.motion.settings;
            crate::pose::settle_at_rest(&mut still, 2., cfg.sit, cfg.lie);
        }
        scene.render.draw_into(
            &mut self.pixels,
            &scene.cats[scene.index],
            &still,
            -std::f32::consts::FRAC_PI_4,
            0.,
            0.,
            n,
            true,
            false,
        );
        self.silhouette
            .update(&self.pixels, input.points, &scene.motion.settings);
        scene.render.shade(&mut self.pixels, (0, 0), |_, _| true);
        let foot = vec2(95., 126.) * scale;
        let origin = if self.attached {
            -foot + vec2(25., -10.) * scale
        } else {
            -foot - self.pursuit.spacing - self.pursuit.behind
                + vec2(25., -10.) * (scale * (1. - self.tracking.centered()))
        };
        let origin = self.pointer.resolve(
            &scene.motion.settings,
            origin,
            foot,
            -std::f32::consts::FRAC_PI_4,
            input.points,
            input.dt,
            scene.cats[scene.index].cursor_scale,
            0.,
            0.,
        );
        let surface = self.displays.body(input, origin, &self.placement);
        let at = if self.attached {
            origin
        } else {
            self.placement.place(surface, origin, &self.pixels, n)
        };
        Frame {
            x: at.x,
            y: at.y,
            pixels: n as u32,
            fps: scene.motion.settings.fps,
        }
    }

    pub(crate) fn portal_layer(&self) -> Option<(Vec2, &[u32])> {
        self.portal
            .as_ref()
            .or(self.toys.portal.as_ref())
            .or(self.fence.portal())?
            .layer()
    }

    pub(crate) fn sample(&mut self, input: Input) -> Frame {
        // The chalk owns the physical hotspot while drawing. The
        // selected yarn design and follow setting stay untouched.
        if self.chalk.active && self.scene.motion.settings.yarn() {
            let saved = std::mem::take(&mut self.scene.motion.settings.cursor);
            let frame = self.sample_input(input, true);
            self.scene.motion.settings.cursor = saved;
            frame
        } else {
            self.sample_input(input, true)
        }
    }

    /// An in-window mouse sample must never consume a game requested for
    /// the actual desktop cat, even when both share one process.
    pub(crate) fn preview_input(&mut self, input: Input) -> Frame {
        self.sample_input(input, false)
    }

    fn sample_input(&mut self, input: Input, accept_desktop_commands: bool) -> Frame {
        let input = if self.chalk.active {
            Input {
                buttons: 0,
                wheel: 0,
                peak: 0.,
                ..input
            }
        } else {
            input
        };
        let pinned = !self.scene.motion.settings.follow_enabled;
        let attached = self.scene.motion.settings.attached();
        if self.attached != attached {
            self.reset_tracking();
            self.attached = attached;
        }
        self.fence
            .sync(&self.displays, &self.scene.motion.settings, Some(input));
        let changed = self.fence.changed();
        if !self.scene.motion.settings.portal || !self.scene.motion.settings.actions_enabled {
            self.fence.cancel();
        }
        if self.parked != pinned {
            self.reset();
            self.parked = pinned;
            // Loading a saved paused profile is not a toggle. Once the
            // first frame exists, every mode change replaces the last cue.
            if self.last_ground.is_some() {
                self.scene.follow_notice = 1.;
            }
            if !pinned {
                // Resume from the visible pet, even after a long pause.
                self.pursuit.previous = self.last_ground;
            }
        } else if changed {
            // Forget a route planned against the old bounds. On a follow
            // toggle, keep the resume point established above.
            self.reset_tracking();
        }
        if input.paint != 0 {
            self.pointer.prepare(&self.scene.motion.settings, input);
        }
        // Native button edges between display ticks must not consume the
        // cue before it can be shown. Use the existing speech duration.
        if input.paint != 0 && self.scene.follow_notice > 0. {
            let dt = input.dt.clamp(0.0001, 0.1);
            self.scene.follow_notice =
                (self.scene.follow_notice - dt / self.scene.motion.settings.say_seconds).max(0.);
        }
        let pointer = vec2(input.x, input.y);
        let foot = vec2(95., 126.) * (input.points / 190.);
        if self.fence.enabled() {
            let start = self.last_ground.unwrap_or(pointer) - foot;
            self.fence.select(start, input.points);
            self.last_ground = Some(self.fence.limit(start, input.points) + foot);
        }
        // The original hit owns the drag. Crossing another sprite during
        // a press cannot transfer it between the desktop, cat and balls.
        if !pinned || input.buttons == 0 {
            self.parked_press = None;
        } else if self.parked_press.is_none() {
            self.parked_press = Some(self.parked_hit(pointer));
        }
        let on_cat = self.parked_press == Some(1);
        self.pickup_input(input, on_cat);
        self.nap_input(input, on_cat);
        self.toys
            .perceive(&self.scene, self.pickup.active() || self.fence.traveling());
        if accept_desktop_commands
            && input.paint != 0
            && let Some(request) = crate::panel::take_toy_request()
        {
            self.toys.request(request);
        }
        // A tentative pickup is not a pause. Keep the play clock and
        // current footing until a deliberate long press takes ownership.
        if input.paint != 0 {
            self.sense_activity(input.dt.clamp(0.0001, 0.1));
        }
        let was_playing = self.toys.action.is_some();
        self.toys.update_on(
            &self.scene.motion.settings,
            if self.pickup.active() || matches!(self.parked_press, Some(0 | 1)) {
                Input {
                    buttons: 0,
                    ..input
                }
            } else {
                input
            },
            self.last_ground.unwrap_or(pointer),
            self.scene.motion.heading(),
            self.displays.play_areas(),
            &mut self.fence,
            self.chalk.barrier(input, pinned),
            self.pointer.center,
        );
        let play = self.toys.action;
        if input.paint != 0 {
            self.advance_activity(input, was_playing && play.is_none());
        }
        if input.paint != 0 && self.scene.motion.settings.yarn() {
            let cfg = &self.scene.motion.settings;
            let mut obstacles = [(Vec2::ZERO, 0.); 25];
            let mut count = 0;
            if let Some(ground) = self.last_ground {
                obstacles[0] = (ground - vec2(0., input.points * 0.07), input.points * 0.115);
                count = 1;
            }
            if cfg.yarn_collision {
                for b in &self.toys.balls {
                    obstacles[count] = (b.pos, b.radius);
                    count += 1;
                }
            }
            self.pointer.contacts(
                (pointer + self.pointer.center, cfg.radius(input.points)),
                input.scale,
                self.toys
                    .balls
                    .iter()
                    .filter(|_| cfg.yarn_collision && self.toys.held().is_none())
                    .map(|b| b.circle()),
            );
            self.pointer.simulate_thread(
                &cfg.yarn_model,
                input.dt,
                pointer + self.pointer.center,
                cfg.radius(input.points).max(1.),
                0.,
                pointer - vec2(input.left, input.top),
                pointer + vec2(input.right, input.bottom),
                &obstacles[..count],
            );
        }
        let mut input = input;
        // Native mouse events can precede the first painted drag frame.
        // Let the toy classify this press before the pursuit can consume
        // its follow gap. Replay a complete between-frame tap exactly once.
        if !pinned && input.paint == 0 && self.toys.queued_ball_press() {
            self.deferred_ball_buttons |= input.buttons;
            input.buttons = 0;
            input.peak = 0.;
        } else if input.paint != 0 {
            let deferred = std::mem::take(&mut self.deferred_ball_buttons);
            if input.buttons == 0 && self.toys.waiting_for_paw() {
                input.buttons = deferred;
            }
        }
        let held = self.toys.held().filter(|_| !pinned);
        // Hand input has already moved the independent ball. While it
        // travels, give the cat the same unpressed sample as free pursuit.
        let moving = held.is_some()
            && (self.toys.hand_moving()
                || self.following_hand
                    && (self.pounce.active()
                        || self.portal.is_some()
                        || !self.scene.motion.settings.hold));
        if moving {
            if !self.following_hand {
                self.scene.motion.follow_hand();
                self.pursuit.contact_left = 0.;
                self.ball_approach.release();
                self.press = None;
            }
            input.buttons = 0;
            input.peak = 0.;
        } else if self.following_hand && held.is_some() && input.buttons != 0 {
            self.scene.motion.rest_on_ball(input.buttons);
            self.press = Some(pointer);
        }
        if moving || self.following_hand || held.is_some() && !self.toys.pending_tap() {
            self.scene.motion.primary_offsets(None, None);
            self.scene.motion.primary_peaks(0., 0.);
        }
        self.following_hand = moving;
        let held = held.filter(|_| !moving);
        self.pointer.held = held.map(|(_, r)| r);
        if let Some((target, _)) = held {
            self.pointer.center = target - pointer;
        }
        if input.paint != 0 {
            self.lighting
                .begin(&self.scene.motion.settings, accept_desktop_commands);
        }
        let mut frame = if pinned || play.is_some() {
            // Run the idle timeline at a stationary virtual cursor. Real
            // pointer travel, wheel and button history stay outside it.
            if input.paint == 0 {
                return Frame::default();
            }
            // Resolve the actual pinned canvas first. Gaze uses this
            // origin, including screen clipping, never the idle hotspot.
            let previous = self.last_ground.unwrap_or(pointer);
            if self
                .fence
                .destination()
                .is_some_and(|pt| !self.chalk.barrier(input, pinned).clear(previous, pt))
            {
                self.fence.cancel();
            }
            let crossing = self.fence.step(previous, input);
            let goal = crossing
                .or_else(|| self.pickup.ground())
                .or_else(|| play.map(|a| a.ground))
                .or_else(|| self.roam.ground())
                .or(self.last_ground)
                .unwrap_or(pointer);
            let ground = if pinned {
                self.handoff.place(
                    self.last_ground,
                    goal,
                    self.roam.active() || play.is_some() && !self.toys.settling(),
                    crossing.is_some() || self.pickup.active() || self.toys.fixed_ground(),
                    self.toys.epoch,
                    input.points,
                    input.dt,
                    self.scene.motion.settings.follow_speed,
                )
            } else {
                goal
            };
            let at = ground - pointer - foot;
            let mut stable = Placement::default();
            let room = play.map_or(Vec2::ZERO, |a| a.clearance());
            let room = if pinned {
                self.handoff.room(room)
            } else {
                room
            };
            if room != Vec2::ZERO {
                let (start, end) = stable.reserve();
                stable.margins = Some((start + room, end + vec2(room.x, 0.)));
            }
            let area = self.displays.body(input, at, &stable);
            let mut pos = stable.predict(area, at);
            if self.fence.enabled() {
                if self.pickup.active() || crossing.is_some() {
                    self.fence.select(pointer + pos, input.points);
                }
                pos = self.fence.limit(pointer + pos, input.points) - pointer;
            }
            // One last sweep after idle blending, clipping and multi-screen
            // placement. Even a committed landing cannot tunnel through ink.
            // Carry and drop are owned entirely by the user's hand.
            let mut sidestep = Vec2::ZERO;
            if pinned
                && !self.pickup.active()
                && let Some(old) = self.last_ground
            {
                let ink = self.chalk.barrier(input, true);
                let proposed = pointer + pos + foot;
                let away = ink.separate(old, input.dt);
                let goal = away.unwrap_or(proposed);
                let allowed = ink.limit(old, goal);
                if allowed != proposed {
                    let bounded = stable.predict(area, allowed - pointer - foot);
                    let candidate = self.fence.limit(pointer + bounded, input.points) + foot;
                    let safe = ink.limit(old, candidate);
                    pos = safe - pointer - foot;
                    if away.is_some() {
                        sidestep = safe - old;
                    }
                    if (safe - proposed).length() > 0.01 {
                        self.fence.cancel();
                        self.roam.blocked();
                        self.toys.chalk_stop();
                    }
                }
            }
            self.chalk.steps.update(sidestep, input.dt, input.points);
            let delta = pos + foot;
            let fixed = pointer + delta;
            // Resolve paws, gaze and contacts against the same physical
            // origin, including a clipped corner or a braking step.
            if let Some(action) = &mut self.toys.action {
                action.ground = fixed;
            }
            let gaze = self.parked_target(input, fixed, pos);
            self.scene.motion.primary_offsets(None, None);
            self.scene.motion.primary_peaks(0., 0.);
            let mut frame = self.render_sample(
                Input {
                    x: fixed.x,
                    y: fixed.y,
                    left: input.left + delta.x,
                    right: input.right - delta.x,
                    top: input.top + delta.y,
                    bottom: input.bottom - delta.y,
                    buttons: 0,
                    role: 0,
                    wheel: 0,
                    loading: 0,
                    peak: 0.,
                    ..input
                },
                Some(gaze),
            );
            frame.x = pos.x;
            frame.y = pos.y;
            if let Some(portal) = self.toys.portal.as_mut().or(self.fence.portal_mut()) {
                portal.translate_entry(delta);
            }
            if self.fence.enabled()
                && let Some((entry, _)) = self.portal_layer()
            {
                let correction =
                    self.fence.limit_entry(pointer + entry, input.points) - (pointer + entry);
                if let Some(portal) = self.toys.portal.as_mut().or(self.fence.portal_mut()) {
                    portal.translate_entry(correction);
                }
            }
            frame
        } else {
            self.render_sample(input, None)
        };
        if frame.pixels != 0 {
            self.toys
                .finish_contact(&self.scene, &frame, input, self.displays.play_areas());
            if self.toys.moving()
                || self.routine.busy()
                || self.roam.active()
                || self.fence.traveling()
                || self.handoff.active()
                || self.pickup.armed()
                || self.chalk.steps.active()
                || self.pickup.active()
                || self.scene.render.sleep_flick.is_some()
                || self.scene.render.tail.settling()
            {
                frame.fps = frame.fps.max(self.scene.motion.settings.fps.min(60));
            }
            self.last_ground = Some(pointer + vec2(frame.x, frame.y) + foot);
            if self.scene.follow_notice > 0.
                && let Some(voice) = self.scene.message()
            {
                voice.paint(&mut self.pixels, frame.pixels as usize, false);
            } else if let Some(bubble) = self.toys.bubble() {
                let message = crate::fx::Message {
                    head: self.scene.render.head_pos,
                    time: self.scene.time as f32,
                    amount: bubble,
                    text: &self.scene.motion.settings.toy_message,
                    loud: true,
                };
                let below = input.top + frame.y < 0.;
                message.paint(&mut self.pixels, frame.pixels as usize, below);
            }
            if !self.toys.balls.is_empty()
                && self.portal.is_none()
                && self.toys.portal.is_none()
                && !self.fence.traveling()
            {
                self.scene
                    .render
                    .toy_floor(&mut self.pixels, frame.pixels as usize);
            }
            // Resolve light before compositing so the same toy has identical
            // shading in its own window and where it overlaps the coat.
            let pointer_light = self.illuminate(input, &frame, accept_desktop_commands);
            // Fading cannot affect the measured silhouette or grip.
            appearance::fade(&mut self.pixels, self.scene.motion.settings.pet_opacity);
            self.toys.depth(
                &mut self.pixels,
                &mut self.silhouette.pixels,
                frame.pixels as usize,
                pointer + vec2(frame.x, frame.y) + foot,
                input.points,
                &self.scene.render,
                self.scene.motion.settings.pet_opacity,
            );
            // Keep the pointer visible even on a translucent pet.
            let cfg = &self.scene.motion.settings;
            let grasp = cfg.yarn_collision
                && self
                    .scene
                    .render
                    .strike
                    .is_some_and(|hit| hit.reach > 0.05 && hit.raised.is_none());
            self.pointer.compose(
                cfg,
                &frame,
                input,
                &mut self.pixels,
                &self.scene.render,
                grasp,
                pointer_light,
            );
        }
        frame
    }

    fn render_sample(&mut self, mut input: Input, parked_gaze: Option<focus::Aim>) -> Frame {
        let clean = |v: f32, default: f32| if v.is_finite() { v } else { default };
        input.dt = clean(input.dt, 1. / 60.);
        input.x = clean(input.x, 0.);
        input.y = clean(input.y, 0.);
        input.left = clean(input.left, 1000.).max(-1e6);
        input.top = clean(input.top, 1000.).max(-1e6);
        input.right = clean(input.right, 1000.).max(-1e6);
        input.bottom = clean(input.bottom, 1000.).max(-1e6);
        input.peak = clean(input.peak, 0.).max(0.);
        input.scale = clean(input.scale, 1.).clamp(1., 8.);
        input.points = clean(input.points, 190.).clamp(16., 512.);
        input = self.displays.pointer(input);
        let enabled = self.scene.motion.settings.actions_enabled;
        if self.animating != enabled {
            self.animating = enabled;
            self.reset();
            self.scene.render = crate::model::Renderer::new();
            self.scene.signature = 0.;
            self.scene.sleep_letters = 0.;
        }
        if !enabled {
            return self.still_frame(input);
        }
        if input.wheel != 0 && !self.scene.motion.settings.accepts_scroll(input.wheel) {
            input.wheel = 0;
        }
        if !self.scene.motion.settings.dash && self.portal.is_none() {
            self.scene.render.flight = 0.;
        }
        let point = vec2(input.x, input.y);
        let buttons = input.buttons & 7;
        let down = buttons != 0;
        let released = !down && self.press.is_some();
        if down && self.press.is_none() {
            self.press = Some(point);
        }
        // A role change can refresh a caption, but it must not interrupt
        // the animation clock or invalidate the resting ground anchor.
        let caret_changed = input.paint != 0
            && !down
            && !released
            && self.scene.motion.over_text()
                != (input.role == 1 && self.scene.motion.settings.text);
        let holding_fall = self.fallen_at.is_some() || self.scene.motion.fallen();
        let mut dt = input.dt.clamp(0.0001, 0.1);
        if self.quiet > 1.3
            && dt > 0.024
            && (buttons != 0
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
        self.select_skin(input.skin as usize);
        let density = input.scale.min(MAX_BITMAP as f32 / input.points);
        let n = (input.points * density)
            .round()
            .clamp(16., MAX_BITMAP as f32) as u32;
        let motion = &mut self.scene.motion;
        motion.set_dpi((96. * density).round() as usize);
        motion.set_scale(n as f32 / 190.);
        if input.paint != 0 || input.left + input.right > 0. {
            motion.hold_room(input.left, input.right, input.top, input.points);
        }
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
        let moving_press = motion.prioritize_travel(point, buttons, input.role == 1);
        motion.toy_windup = down && self.toys.pending_tap();
        if moving_press {
            self.pursuit.contact_left = 0.;
        }
        self.tracking.turn_rate = self.scene.motion.settings.turn_rate;
        self.tracking.reach = if self.scene.motion.pushing() {
            0.
        } else {
            36. * input.points / 190.
        };
        self.pursuit.facing = self.scene.motion.heading();
        self.pursuit.rolling = input.wheel != 0 || self.scene.motion.rolling();
        let striking = self.scene.motion.strike().is_some();
        let clicking = self.scene.motion.settings.accepts_buttons(buttons);
        let pressing = !moving_press
            && (clicking
                || self.scene.motion.is_dragging()
                || self.scene.motion.pending_strike()
                || striking);
        // Unpainted monitor events carry no screen geometry. Keep the
        // previous top-edge stance for stationary taps, including wide gaps.
        let planted = self.upper_rest.filter(|&(p, _, size)| {
            size == input.points && (p - point).length() <= 3. && self.pursuit.behind.length() < 2.
        });
        let stroke = self
            .pursuit
            .previous
            .is_some_and(|old| self.scene.motion.resumes_from_idle(point - old));
        // A stationary wheel gesture curls up at the current feet,
        // even when the idle slot is distant from the follow position.
        if !holding_fall && (pressing && planted.is_none() || stroke) {
            self.pursuit.behind += self.scene.motion.leave_idle();
        }
        // Pointer packets during a fall do not drive walking, a second
        // shake, or a pounce. Only the current destination matters on wake.
        let (raw, mut step) = if let Some(yaw) = self
            .pickup
            .yaw()
            .or_else(|| self.toys.action.map(|a| a.yaw))
            .or_else(|| self.roam.yaw())
            .or_else(|| self.fence.yaw())
        {
            // Play has its own planted ground path. Do not interpret a
            // moving ball or a portal exit as a mouse flick or a shake.
            self.pursuit = Pursuit {
                previous: Some(point),
                ..Default::default()
            };
            // Keep counting rest once a stroll has stopped, including the
            // final look around. Ending the trip must not undo a sit.
            if self.roam.paused() || self.toys.finishing() {
                self.scene.motion.step_around_heel(yaw, yaw);
            } else {
                self.scene.motion.attend_to_toy(yaw);
            }
            (Vec2::ZERO, Vec2::ZERO)
        } else if self.parked {
            // Settling and clipping are already in world space. Feeding
            // those deltas back to the gait would start another turn.
            self.pursuit.previous = Some(point);
            (Vec2::ZERO, Vec2::ZERO)
        } else if holding_fall {
            self.pursuit.destination = None;
            (Vec2::ZERO, Vec2::ZERO)
        } else if self.attached {
            // The OS moves the whole cursor. Drive the gait from deltas
            // but never queue a second, delayed trip to the same point.
            let d = point - self.pursuit.previous.replace(point).unwrap_or(point);
            self.pursuit.behind = Vec2::ZERO;
            self.pursuit.spacing = Vec2::ZERO;
            self.pursuit.destination = None;
            (d, d)
        } else {
            self.pursuit
                .step(point, dt, pressing && planted.is_none(), &self.tracking)
        };
        let scene = &mut self.scene;
        let motion = &mut scene.motion;
        let interrupted = self.attached
            || self.fence.traveling()
            || self.pickup.active()
            || self.roam.active()
            || self.toys.action.is_some()
            || self.pointer.held.is_some()
            || holding_fall
            || (moving_press && down)
            || motion.is_dragging()
            || motion.effects.dizzy > 0.
            || motion.effects.happy > 0.;
        let at_top = input.paint != 0 && input.top < input.points * 0.34;
        if interrupted || !motion.settings.portal {
            self.portal = None;
        } else if self.portal.is_none() && !self.pounce.committed() {
            self.portal = portal::Portal::begin(&self.pursuit, motion, input, step);
        }
        if let Some(portal) = &mut self.portal {
            if portal.advance(
                &mut self.pursuit,
                input,
                motion.center_weight,
                &mut self.placement,
            ) {
                step = Vec2::ZERO;
            } else {
                self.portal = None;
            }
        }
        let tunneling = self.portal.is_some();
        // A click at the end of a flick belongs to its final bound, even
        // if the physical button has already come up during the run-up.
        if tunneling
            || interrupted
            || input.wheel != 0
            || motion.rolling()
            || !motion.settings.dash
            // Keep grounded upper-edge reaches unless already airborne.
            || (striking || pressing && at_top) && !self.pounce.committed()
        {
            self.pounce = pounce::Pounce::default();
        } else {
            let units = input.points / 190.;
            step = self
                .pounce
                .advance(&mut self.pursuit, motion, raw, step, dt, units);
        }
        motion.pouncing = tunneling || self.pounce.committed();
        let landing = self
            .portal
            .as_ref()
            .and_then(portal::Portal::landing)
            .or_else(|| self.pounce.landing());
        motion.wait_for_reach = tunneling
            || landing.is_some()
            || self.pounce.active() && !self.pounce.braking()
            || (pressing
                && planted.is_none()
                && (self.pursuit.behind - motion.desktop_trail()).length() > input.points * 0.075);
        motion.destination = self.pursuit.destination;
        motion.at_destination = if motion.pouncing {
            self.pounce.braking()
        } else {
            motion.destination.is_some() && self.pursuit.motion_span == 0. && step.length() <= 0.05
        };
        // A separate idle bearing never owns a touchdown or a braking turn.
        if motion.at_destination
            && !motion.pouncing
            && (self.tracking.fixed.is_none()
                || motion.settings.idle_position != 0
                || motion.settings.idle_gap > 0.)
        {
            motion.destination = None;
            motion.at_destination = false;
        }
        motion.follow_offset = self.pursuit.spacing + self.pursuit.behind;
        motion.center_weight = if self.attached || self.pursuit.contact_left > 0. {
            0.
        } else {
            self.tracking.centered()
        };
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
        motion.sample_stroke(if motion.pouncing { Vec2::ZERO } else { raw });
        self.quiet = if holding_fall
            || raw != Vec2::ZERO
            || step != Vec2::ZERO
            || tunneling
            || self.pounce.active()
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
        let mut state = if input.paint == 0 {
            scene.simulate(dt, d.x, d.y, buttons, input.wheel)
        } else {
            scene.advance_frame(dt, d.x, d.y, buttons, input.wheel, n as usize)
        };
        if let Some(yaw) = self
            .toys
            .action
            .map(|a| a.yaw)
            .or_else(|| self.roam.yaw())
            .or_else(|| self.fence.yaw())
        {
            state.1 = yaw;
            scene.motion.step_around_heel(yaw, yaw);
        }
        // Button edges can arrive between display ticks. Evaluate the same
        // landing clock there, before returning an unpainted input sample.
        let swing = self
            .air_pat
            .advance(&mut scene.motion, landing, point, input.points);
        if input.paint == 0 {
            // Button packets may advance pursuit between visible frames.
            // Count only the net strides already taken, never raw cursor travel.
            self.pursuit.unpainted_travel += step;
            return Frame::default();
        }
        let unpainted = std::mem::take(&mut self.pursuit.unpainted_travel);
        let ball = self.pointer.held.is_some()
            || (scene.motion.settings.yarn() && scene.motion.settings.yarn_collision);
        let original_grip = scene.motion.push_grip();
        let load = scene
            .motion
            .press_extension()
            .max(original_grip.map_or(0., |(_, w)| w));
        if parked_gaze.is_some()
            || tunneling
            || self.pounce.airborne()
            || holding_fall
            || scene.motion.rolling()
        {
            self.ball_approach = Default::default();
        }
        let pending = self.toys.pending_tap() && self.pointer.held.is_some();
        let anchor = self.ball_approach.transfer(
            self.pointer
                .held
                .filter(|_| down && !self.attached && parked_gaze.is_none())
                .map(|_| point + self.pointer.center),
            self.last_ground,
            pending,
            input.points,
            dt,
        );
        let touch = self.ball_approach.advance(
            ball && parked_gaze.is_none()
                && !tunneling
                && !self.pounce.airborne()
                && !holding_fall
                && !scene.motion.rolling(),
            down,
            self.last_ground.map(|p| p - point - self.pointer.center),
            input.points,
            load,
            dt,
        );
        let grip = original_grip.map(|(reach, w)| (reach, w * touch));
        let scale = input.points / 190. * scene.cats[scene.index].cursor_scale;
        let may_turn = parked_gaze.is_none()
            && !tunneling
            && !self.pounce.active()
            && !scene.motion.rolling()
            && !scene.motion.fallen()
            && scene.motion.effects.happy == 0.
            && !holding_fall;
        let transfer = self
            .pivot
            .advance(&mut scene.motion, raw, dt, scale, may_turn);
        if let Some(step) = transfer {
            state.1 = step.yaw;
        }
        // Keep both stages of the chase in logical coordinates. Rounding
        // the pivot and the spring independently makes slow turns shiver.
        let mut hot = scene.motion.desktop_hotspot(n as usize);
        hot.y += scene.motion.pointer_lift(n as usize) as f32;
        let trail = if self.attached {
            Vec2::ZERO
        } else {
            scene.motion.desktop_trail()
        };
        let chase = trail - hot / density - self.pursuit.behind - self.pursuit.spacing;
        // The physical pointer is the origin of our desktop coordinates.
        // Include both pursuit stages, pointer form and monitor clipping.
        let fallen = scene.motion.fallen();
        let foot = vec2(95., 126.) * (input.points / 190.);
        let fixed = self
            .fallen_at
            .filter(|_| !self.attached)
            .map(|at| at - point - foot);
        // Rotate the body around the moving grip, not the cursor around
        // the body. The ground-plane projection keeps diagonals aligned.
        scene.render.drag_view = 0.;
        let origin = if let Some(portal) = &mut self.portal {
            portal.origin(input, chase, &self.displays, &mut self.placement)
        } else if let Some((reach, weight)) = grip {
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
            chase.lerp(-foot - vec2(sn, cs * pitch) * distance, weight)
        } else {
            chase
        };
        let origin = if tunneling || self.pounce.airborne() || fallen {
            origin
        } else {
            let support = load * touch;
            self.pointer.resolve(
                &scene.motion.settings,
                origin,
                foot,
                state.1,
                input.points,
                dt,
                scene.cats[scene.index].cursor_scale,
                support,
                scene.render.drag_view,
            )
        };
        let pitch = scene.render.drag_view.max(GROUND_Y);
        let origin = transfer.map_or(origin, |turn| {
            turn.place(origin, point, foot, pitch, grip.is_some())
        });
        let origin = if grip.is_some()
            && !ball
            && !self.attached
            && !tunneling
            && parked_gaze.is_none()
            && let Some(last) = self.last_ground
        {
            let budget =
                (1550. * self.tracking.speed + 5. * input.points) * dt + unpainted.length();
            self.pursuit
                .reach_grip(chase, origin, last - point - foot, budget)
        } else {
            origin
        };
        let origin = anchor.map_or(origin, |(base, gain)| {
            (base - point - foot).lerp(origin, gain)
        });
        let origin = self.ball_approach.place(
            origin,
            self.last_ground.map(|g| g - point - foot),
            input.points,
            self.tracking.speed,
            dt,
            self.attached,
        );
        if load > 0.001 && ball {
            self.ball_approach.gait(&mut state.0, touch);
        }
        // A delayed pet can still be on another display. Resolve its
        // footprint separately from cursor roles and contact effects.
        let inset = if scene.motion.holding_aside() {
            0.355 - 0.27 * scene.cats[scene.index].cursor_scale
        } else {
            0.
        };
        self.placement.grip_margin +=
            (inset - self.placement.grip_margin) * (1. - (-12. * dt).exp());
        let surface = self.displays.body(input, origin, &self.placement);
        self.placement.prepare(
            surface,
            origin,
            self.quiet > 0.25
                && !pressing
                && !fallen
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
            _ if self.attached => {
                let inset = if scene.motion.settings.yarn() {
                    scene.motion.settings.radius(input.points) + 3.
                } else {
                    2.
                };
                let lo = inset - input.points;
                vec2(origin.x.clamp(lo, -inset), origin.y.clamp(lo, -inset))
            }
            (Some(pos), _) => pos,
            (_, Some((_, pos, _))) if waiting || at_top && scene.motion.strike().is_some() => pos,
            _ => self.placement.predict(surface, origin),
        };
        // Native windows land on whole display pixels. Carry the fraction
        // into the ray origins so the cat and its contact shadow stay on
        // the continuous path, even when the window moves by one pixel.
        let screen = (point
            + if parked_gaze.is_some() {
                -foot
            } else {
                predicted
            })
            * input.scale;
        let subpixel = vec2(screen.x - screen.x.round(), screen.y - screen.y.round())
            * (density / input.scale);
        scene.render.subpixel = subpixel;
        let cursor = -predicted * density;
        let fx = scene.motion.effects;
        scene.render.strike = None;
        scene.render.paw_support = 0.;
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
        let attention = if fallen || tunneling {
            0.
        } else {
            1. - fx.sleep.max(fx.dizzy).max(fx.happy).max(scene.signature)
        };
        // A held press narrows the eyes. Looking up or being pulled
        // quickly opens them again; a free pounce keeps its hunting look.
        let focus = self.pounce.focus().map_or(Vec2::ZERO, |mark| mark - point);
        let top = (input.top + focus.y).max(0.);
        let up =
            crate::raster::smooth(1. - top / (input.points * 0.31)).max(crate::raster::smooth(
                ((foot.y + predicted.y - focus.y) * 190. / input.points - 12.) / 15.,
            ));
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
        if scene.motion.settings.gaze_enabled {
            if let Some(aim) = parked_gaze {
                let weight = if !aim.active {
                    0.
                } else if self.toys.action.is_some() || self.roam.active() {
                    1. - fx.sleep
                } else {
                    attention * scene.motion.parked_attention()
                };
                scene.render.gaze.track(
                    aim.point * density,
                    aim.edge.max(0.) * density,
                    dt,
                    weight,
                    true,
                );
            } else {
                scene.render.gaze.track(
                    cursor + (focus + self.pointer.center) * density,
                    top * density,
                    dt,
                    attention,
                    false,
                );
            }
        } else {
            scene.render.gaze = Default::default();
        }
        self.routine.animate(&mut state.0, &scene.motion.settings);
        self.toys.animate(scene, &mut state.0);
        self.roam.animate(&mut state.0);
        if self.parked && !self.pickup.active() {
            self.chalk
                .steps
                .animate(&mut state.0, scene.motion.heading());
        }
        if let Some(last) = self.last_ground {
            let ground = if parked_gaze.is_some() {
                point
            } else {
                point + predicted + foot
            };
            let delta = ground - last;
            // Ignore discontinuities when switching portal surfaces or displays.
            if !tunneling
                && self.toys.portal.is_none()
                && !self.fence.traveling()
                && delta.length() < input.points * 1.2
            {
                scene.render.tail.movement(delta, input.points);
            }
        }
        if let Some(portal) = self
            .portal
            .as_mut()
            .or(self.toys.portal.as_mut())
            .or(self.fence.portal_mut())
        {
            portal.prepare(
                scene,
                &mut state.0,
                state.2,
                input,
                &self.displays,
                &mut self.lighting,
                n as usize,
            );
        }
        // Apply the paw on top of the airborne pose, after drawing the
        // trailing half of a portal so it never receives a second impact.
        let tap = self.toys.tap_target(&scene.motion);
        // Consume the ordinary cursor pulse for the entire toy stroke,
        // even if its effect would have outlived the retracting paw.
        if tap.is_some() {
            scene.motion.effects.impact = 0.;
        }
        let target = tap.map_or(cursor, |(mark, _)| cursor + (mark - point) * density);
        let striking = self.toys.action.is_none()
            && !(ball && load > 0.001 && touch <= 0.)
            && actions::strike(
                scene,
                &mut state.0,
                state.1,
                target,
                input,
                n as usize,
                swing,
            );
        if ball
            && load > 0.001
            && let Some(hit) = scene.render.strike.as_mut()
        {
            hit.reach *= touch;
        }
        if let Some((_, r)) = tap {
            if let Some(hit) = scene.render.strike.as_mut() {
                let spread = if hit.mask == 3 { 1. } else { 0. };
                let (mid, pair) =
                    crate::yarn::pads(foot * density - target, n as f32, r * density, spread, 0.);
                hit.target = target + mid;
                hit.pad_offset = pair;
            }
        } else {
            self.pointer
                .contact(scene, &mut state.0, cursor, input, n as usize);
        }
        scene.render.gaze.pivot = transfer.map_or(0., |step| step.weight());
        if let Some(play) = self.toys.action {
            play.paint(
                &mut state.0,
                &mut scene.render,
                foot,
                density,
                &scene.cats[scene.index],
            );
        }
        if let Some(step) = transfer {
            step.pose(&mut state.0, grip.is_some());
            if grip.is_some()
                && let Some(hit) = &mut scene.render.strike
            {
                step.reach(hit);
            }
        }
        if self.parked {
            self.handoff.render(
                &mut state.0,
                &mut state.1,
                &mut scene.render,
                n as f32,
                point,
                density,
            );
        }
        self.pickup
            .draw(&mut state.0, &mut state.1, &mut scene.render);
        if fx.loading > 0.001 {
            // Apply after locomotion, IK, turning and landing. The busy
            // animation cannot move the feet or replace the body pose.
            let t = scene.time as f32;
            state.0.head_roll += 0.17 * (2.6 * t).sin() * fx.loading;
            state.0.head_pitch -= 0.115 * fx.loading;
            state.0.look += vec2(0.64 * (4. * t).sin(), 0.45 * (4. * t).cos()) * fx.loading;
        }
        scene.paint_body_into(&mut self.pixels, state, n as usize);
        // Capture the body before letters, captions, shadows and the cursor.
        self.silhouette
            .update(&self.pixels, input.points, &scene.motion.settings);
        scene.paint_overlays(
            &mut self.pixels,
            n as usize,
            tap.is_none() && self.toys.action.is_none(),
        );
        if let Some(portal) = self
            .portal
            .as_ref()
            .or(self.toys.portal.as_ref())
            .or(self.fence.portal())
        {
            portal.paint(&mut self.pixels, n as usize, &scene.render, subpixel);
        }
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
        } else if striking || waiting || self.attached {
            self.placement.offset = predicted - origin;
            predicted
        } else {
            self.placement
                .place(surface, origin, &self.pixels, n as usize)
        };
        if may_turn {
            self.pivot
                .record(point + pos + foot, &state.0, state.1, scale, pitch);
        }
        if fallen && !self.attached && self.fallen_at.is_none() {
            self.fallen_at = Some(point + pos + foot);
            self.pounce = pounce::Pounce::default();
        }
        self.upper_rest = (!fallen && at_top && pos.y + input.points * (126. - 28.) / 190. > 0.)
            .then_some((point, pos, input.points));
        let fps = if self.quiet < 1.3 || caret_changed {
            scene.motion.settings.fps
        } else if scene.render.gaze.turning_in_place()
            || (scene.cats[scene.index].style == cat::Style::Columbia
                && scene.signature > 0.001
                && (scene.seat_age < 1.36 || scene.signature < 0.999))
            || (scene.signature > 0.005 && scene.signature < 0.995)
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
    fn parked_pet_stays_visible_and_idles_while_the_pointer_and_buttons_move() {
        let mut pet = Pet::new();
        let idle = Input {
            points: 112.,
            paint: 1,
            ..at(500., 340.)
        };
        let f = pet.sample(idle);
        let pos = vec2(f.x + idle.x, f.y + idle.y);
        pet.scene.motion.settings.follow_enabled = false;
        for tick in 0..180 {
            let moved = Input {
                x: 900. + tick as f32,
                left: 900. + tick as f32,
                right: 380. - tick as f32,
                buttons: 1,
                wheel: 120,
                ..idle
            };
            let parked = pet.sample(moved);
            assert!(
                parked.pixels > 0
                    && !pet.scene.motion.rolling()
                    && pet.scene.motion.strike().is_none()
            );
            assert!((vec2(parked.x + moved.x, parked.y + moved.y) - pos).length() < 0.01);
        }
        assert!(pet.scene.motion.rest_seconds() > 2.);
        pet.scene.motion.settings.follow_enabled = true;
        for _ in 0..60 {
            pet.sample(Input {
                x: 870.,
                left: 870.,
                right: 410.,
                ..idle
            });
        }
        assert!((pet.last_ground.unwrap().x - 870.).abs() < 40.);
    }

    #[test]
    fn follow_notices_only_fire_on_real_toggles_in_either_direction() {
        for initial in [true, false] {
            let mut pet = Pet::new();
            let input = Input {
                points: 85.,
                paint: 1,
                ..at(640., 350.)
            };
            update_actions(&mut pet, |s| {
                s.follow_enabled = initial;
                s.say_seconds = 0.6;
                s.volume = false;
                s.bubble = false;
            });
            pet.sample(input);
            assert!(pet.scene.message().is_none());
            for follow in [!initial, initial] {
                update_actions(&mut pet, |s| s.follow_enabled = follow);
                // An input edge can precede the first displayed frame.
                pet.sample(Input { paint: 0, ..input });
                let mut visible = 0;
                let mut last = 1.;
                for i in 0..75 {
                    if i == 18 {
                        update_actions(&mut pet, |s| s.idle_tail = !s.idle_tail);
                    }
                    pet.sample(input);
                    assert!(pet.scene.follow_notice <= last);
                    last = pet.scene.follow_notice;
                    if let Some(message) = pet.scene.message() {
                        assert_eq!(message.text, "mewo");
                        visible += usize::from(message.amount > 0.01);
                    }
                    assert_eq!(pet.scene.motion.volume_open(), 0.);
                }
                assert!((33..=36).contains(&visible), "{visible} frames");
                assert!(pet.scene.message().is_none());
            }
        }
    }

    #[test]
    fn follow_notice_can_restart_during_a_fade_without_moving_the_pet() {
        let mut pet = Pet::new();
        let input = Input {
            points: 48.,
            paint: 1,
            ..at(2., 1.)
        };
        let f = pet.sample(input);
        pet.scene.motion.settings.follow_enabled = false;
        for _ in 0..60 {
            let paused = pet.sample(input);
            assert!((paused.x - f.x).abs() < 0.01 && (paused.y - f.y).abs() < 0.01);
        }
        assert!(pet.scene.follow_notice < 0.2 && pet.scene.follow_notice > 0.);
        pet.scene.motion.settings.follow_enabled = true;
        pet.sample(input);
        assert!(pet.scene.follow_notice > 0.95);
        pet.reset();
        pet.sample(input);
        assert!(pet.scene.message().is_none());
    }

    #[test]
    fn parked_gaze_reaches_the_real_pointer_even_outside_the_sprite() {
        for (skin, scale, points) in [(0, 1., 48.), (1, 2., 112.), (2, 1.5, 152.)] {
            let mut pet = Pet::new();
            pet.scene.motion.settings.follow_enabled = false;
            let base = Input {
                skin,
                scale,
                points,
                paint: 1,
                ..at(640., 340.)
            };
            pet.sample(base);
            let anchor = pet.last_ground.unwrap();
            for (x, y) in [(1220., 340.), (80., 340.), (640., 1.), (640., 719.)] {
                let input = Input {
                    x,
                    y,
                    left: x,
                    right: 1280. - x,
                    top: y,
                    bottom: 720. - y,
                    ..base
                };
                let mut frame = Frame::default();
                for _ in 0..30 {
                    frame = pet.sample(input);
                    assert!((pet.last_ground.unwrap() - anchor).length() < 0.001);
                }
                let gaze = &pet.scene.render.gaze;
                let (eye, shift, visible) = gaze
                    .projection
                    .into_iter()
                    .max_by(|a, b| a.2.total_cmp(&b.2))
                    .unwrap();
                let target = -vec2(frame.x, frame.y) * scale - eye;
                assert!(
                    visible > 0.1
                        && target.normalize_or_zero().dot(shift.normalize_or_zero()) > 0.91,
                    "{skin} ({x},{y}) eye {eye:?} target {target:?} shift {shift:?}"
                );
                if y == 340. {
                    assert!(
                        gaze.forward.x * (x - 640.) > 0.,
                        "{skin} {x}: {:?}",
                        gaze.forward
                    );
                } else if y == 1. {
                    assert!(gaze.forward.y > 0.18, "{skin}: {:?}", gaze.forward);
                } else {
                    assert!(gaze.forward.y < 0.04);
                }
            }
        }
    }

    #[test]
    fn parked_gaze_yields_to_idle_gestures_and_resumes_without_resetting_rest() {
        let mut pet = Pet::new();
        let cfg = &mut pet.scene.motion.settings;
        cfg.follow_enabled = false;
        cfg.custom_rest_schedule = true;
        cfg.sit_after = 1.1;
        cfg.groom_delay = 0.8;
        cfg.groom_s = 1.2;
        cfg.stretch_after = 4.;
        cfg.stretch_s = 1.6;
        cfg.lie_after = 6.5;
        cfg.doze_delay = 0.8;
        cfg.doze_s = 1.;
        cfg.sleep_after = 11.5;
        cfg.sleep_blend_s = 0.75;
        let mut observed = [false; 8];
        for i in 0..420 {
            let x = match i {
                0 => 640.,
                _ if i % 20 < 10 => 1150.,
                _ => 100.,
            };
            pet.sample(Input {
                dt: 1. / 30.,
                paint: 1,
                points: 88.,
                ..at(x, 300.)
            });
            let t = pet.scene.motion.rest_seconds();
            let gaze = &pet.scene.render.gaze;
            let magnitude = gaze
                .projection
                .iter()
                .map(|(_, d, _)| d.length())
                .fold(0f32, f32::max);
            for (stage, (time, watch)) in [
                (0.6, true),
                (1.8, true),
                (2.4, false),
                (3.7, true),
                (4.7, false),
                (7.25, true),
                (9.67, false),
                (12.90, false),
            ]
            .into_iter()
            .enumerate()
            {
                if (t - time).abs() < 0.033 {
                    observed[stage] = true;
                    if watch {
                        assert!(magnitude > 0.8, "{t} looked away");
                    } else {
                        assert!(
                            magnitude < 0.01 && !gaze.turning_in_place(),
                            "{t} tracked the cursor"
                        );
                    }
                }
            }
        }
        assert!(observed.into_iter().all(|v| v));
        assert!(pet.scene.motion.effects.sleep > 0.999);
    }

    #[test]
    fn parked_gaze_is_optional_and_uses_clipped_canvas_on_negative_displays() {
        let mut pet = Pet::new();
        pet.scene.motion.settings.follow_enabled = false;
        let input = |x, y| Input {
            x: x - 1280.,
            y: y - 720.,
            points: 112.,
            scale: 2.,
            paint: 1,
            ..at(x, y)
        };
        pet.sample(input(0., 0.));
        for _ in 0..20 {
            pet.sample(input(21., 93.));
        }
        let frame = pet.sample(input(21., 93.));
        let mouse = -vec2(frame.x, frame.y) * 2.;
        for (center, shift, visible) in pet.scene.render.gaze.projection {
            if visible > 0.25 {
                assert!(shift.dot(mouse - center) > 0.);
            }
        }
        pet.scene.motion.settings.gaze_enabled = false;
        pet.sample(input(1270., 420.));
        assert!(
            pet.scene
                .render
                .gaze
                .projection
                .iter()
                .all(|(_, shift, _)| *shift == Vec2::ZERO)
        );
        assert!(!pet.scene.render.gaze.turning_in_place());
    }

    fn update_actions(pet: &mut Pet, set: impl FnOnce(&mut crate::settings::Settings)) {
        let mut cfg = pet.scene.motion.settings.clone();
        set(&mut cfg);
        pet.scene.motion.apply_settings(cfg.validated());
        pet.sync_tracking();
    }

    #[test]
    fn global_action_switch_keeps_following_and_restores_only_enabled_actions() {
        let mut pet = Pet::new();
        let start = Input {
            paint: 1,
            points: 152.,
            ..at(390., 360.)
        };
        pet.sample(Input {
            wheel: -120,
            ..start
        });
        assert!(pet.scene.motion.rolling());
        update_actions(&mut pet, |s| {
            s.actions_enabled = false;
            s.dash = false;
            s.right_click = false;
        });
        pet.sample(start);
        let still = pet.pixels.clone();
        for i in 0..60 {
            let f = pet.sample(Input {
                buttons: 7,
                wheel: 120,
                volume: 1,
                role: 5,
                loading: 1,
                x: 500. + i as f32,
                ..start
            });
            assert_eq!(f.pixels, 152);
            assert!(pet.pixels == still);
            assert!(!pet.pounce.active() && !pet.scene.motion.rolling());
            assert!(pet.scene.motion.strike().is_none());
        }
        update_actions(&mut pet, |s| s.actions_enabled = true);
        assert!(!pet.scene.motion.settings.dash && !pet.scene.motion.settings.right_click);
        pet.sample(start);
        assert!(!pet.scene.motion.rolling() && pet.scene.motion.strike().is_none());
        pet.sample(Input {
            buttons: 1,
            ..start
        });
        assert!(pet.scene.motion.strike().is_some());
    }

    #[test]
    fn disabling_clicks_mid_hit_clears_followups_but_preserves_dragging() {
        let mut pet = Pet::new();
        let input = Input {
            paint: 1,
            points: 152.,
            ..at(640., 360.)
        };
        for key in [1, 0, 2, 0, 4, 0] {
            pet.sample(Input {
                buttons: key,
                ..input
            });
        }
        assert!(pet.scene.motion.pending_strike());
        update_actions(&mut pet, |s| s.strike_enabled = false);
        for key in [0, 1, 0, 2, 0, 3, 0, 4, 0] {
            pet.sample(Input {
                buttons: key,
                ..input
            });
            assert!(pet.scene.motion.strike().is_none() && !pet.scene.motion.pending_strike());
            assert!(pet.scene.render.strike.is_none() && pet.scene.motion.contact().is_none());
        }
        pet.sample(Input {
            buttons: 1,
            ..input
        });
        pet.sample(Input {
            x: 680.,
            buttons: 1,
            ..input
        });
        assert!(pet.scene.motion.is_dragging());
    }

    #[test]
    fn pounce_sleep_and_roll_can_be_cancelled_independently() {
        let mut pet = Pet::new();
        pet.scene.motion.settings.dash = true;
        let input = Input {
            paint: 1,
            points: 152.,
            ..at(150., 345.)
        };
        let other = Input { x: 1100., ..input };
        pet.sample(input);
        pet.sample(other);
        assert!(pet.pounce.active());
        update_actions(&mut pet, |s| s.dash = false);
        pet.sample(input);
        assert!(!pet.pounce.active() && pet.scene.render.lift == 0.);
        update_actions(&mut pet, |s| s.scroll_turns = 5);
        pet.sample(Input {
            wheel: 120,
            ..input
        });
        for _ in 0..11 {
            pet.sample(input);
        }
        assert!(pet.scene.motion.rolling());
        update_actions(&mut pet, |s| s.scroll = false);
        for _ in 0..40 {
            pet.sample(Input {
                wheel: 120,
                ..input
            });
        }
        assert!(!pet.scene.motion.rolling());
        for _ in 0..480 {
            pet.sample(Input {
                dt: 0.1,
                paint: 0,
                ..input
            });
        }
        assert!(pet.scene.motion.effects.sleep > 0.98);
        update_actions(&mut pet, |s| s.sleep = false);
        for _ in 0..40 {
            pet.sample(input);
        }
        assert_eq!(pet.scene.motion.effects.sleep, 0.);
        assert!(pet.scene.motion.settings.sit && pet.scene.motion.settings.lie);
        update_actions(&mut pet, |s| s.scroll = true);
        pet.sample(Input {
            wheel: 120,
            ..input
        });
        assert!(pet.scene.motion.rolling() && !pet.pounce.active());
    }

    #[test]
    fn text_hover_and_focus_changes_use_the_same_ground_as_an_arrow() {
        for (x, y) in [(620., 360.), (703., 2.), (2., 340.)] {
            let mut arrow = Pet::new();
            let mut caret = Pet::new();
            for tick in 0..365 {
                let input = Input {
                    paint: 1,
                    points: 152.,
                    scale: 1.,
                    buttons: match tick {
                        72..=75 => 1,
                        110..=115 => 2,
                        151..=154 => 4,
                        _ => 0,
                    },
                    wheel: if tick == 196 { -120 } else { 0 },
                    ..at(x + (32 - tick.min(32)) as f32 * 2., y)
                };
                let a = arrow.sample(input);
                let b = caret.sample(Input {
                    role: u8::from((15..280).contains(&tick) && !(91..94).contains(&tick)),
                    ..input
                });
                let d = (a.x - b.x).hypot(a.y - b.y);
                assert!(d < 0.01, "{x} {y} frame {tick} drifted {d}");
                assert_eq!(arrow.scene.motion.heading(), caret.scene.motion.heading());
                assert_eq!(arrow.scene.render.forepaws, caret.scene.render.forepaws);
            }
        }
    }

    #[test]
    fn switching_to_an_ibeam_does_not_displace_a_sleeping_pet() {
        for skin in 0..3 {
            let mut pet = Pet::new();
            let input = Input {
                skin,
                dt: 0.1,
                points: 152.,
                ..at(640., 360.)
            };
            for _ in 0..450 {
                pet.sample(input);
            }
            let first = pet.sample(Input { paint: 1, ..input });
            for tick in 0..40 {
                let f = pet.sample(Input {
                    role: u8::from(tick % 10 < 6),
                    paint: 1,
                    ..input
                });
                assert!(
                    (f.x - first.x).hypot(f.y - first.y) < 0.05,
                    "skin {skin}, frame {tick}"
                );
                if matches!(tick % 10, 0 | 6) {
                    assert_eq!(f.fps, pet.scene.motion.settings.fps);
                }
                assert!(pet.scene.motion.effects.sleep > 0.98);
            }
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

    fn selection_pet(speed: f32) -> Pet {
        let mut pet = Pet::new();
        let cfg = &mut pet.scene.motion.settings;
        cfg.cursor = "ring".into();
        cfg.cursor_mode = false;
        cfg.follow_enabled = true;
        cfg.follow_speed = speed;
        cfg.follow_gap = 0.;
        cfg.follow_ms = 42;
        cfg.text = true;
        cfg.drag = true;
        cfg.dash = false;
        cfg.portal = false;
        pet.sync_tracking();
        pet
    }

    #[test]
    fn distant_selection_cannot_teleport_the_body_to_the_grip() {
        for hz in [60, 120] {
            let mut pet = selection_pet(1.);
            let mut last = None;
            let mut max_step = 0_f32;
            for tick in 0..hz {
                let x = if tick == 0 {
                    720.
                } else {
                    1240. + (tick as f32 / hz as f32 * 500.).min(160.)
                };
                let frame = pet.sample(Input {
                    x,
                    y: 540.,
                    left: x,
                    right: 1920. - x,
                    top: 540.,
                    bottom: 540.,
                    dt: 1. / hz as f32,
                    scale: 1.,
                    points: 190.,
                    role: 1,
                    buttons: u8::from(tick > 0 && tick < hz * 3 / 4),
                    paint: 1,
                    ..Input::default()
                });
                let ground = pet.last_ground.unwrap();
                if let Some(prev) = last.replace(ground) {
                    max_step = max_step.max((ground - prev).length());
                }
                if tick == hz / 2 {
                    assert!(pet.scene.motion.is_dragging());
                    check_grip(&pet, &frame);
                }
            }
            assert!(max_step < 95., "{max_step} points in one step at {hz}Hz");
        }
    }

    #[test]
    fn distant_selection_reversal_turns_without_snapping_to_the_pointer() {
        for (hz, speed, axis) in [(60, 1., vec2(1., 0.)), (120, 0.5, vec2(-0.8, 0.6))] {
            let mut pet = selection_pet(speed);
            let dt = 1. / hz as f32;
            let mut turned = false;
            let mut last = None;
            for tick in 0..hz {
                let distance = if tick < hz / 10 {
                    0.
                } else if tick < 14 * hz / 60 {
                    1300.
                } else {
                    90.
                };
                let p = vec2(2000., 2000.) + axis * distance;
                let frame = pet.sample(Input {
                    x: p.x,
                    y: p.y,
                    left: p.x,
                    right: 4000. - p.x,
                    top: p.y,
                    bottom: 4000. - p.y,
                    dt,
                    scale: 1.,
                    points: 190.,
                    role: 1,
                    buttons: u8::from(tick > 0 && tick < hz * 3 / 4),
                    paint: 1,
                    ..Input::default()
                });
                let ground = pet.last_ground.unwrap();
                if let Some(prev) = last.replace(ground) {
                    let step = (ground - prev).length();
                    let budget = (1550. * speed + 5. * 190.) * dt;
                    assert!(
                        step <= budget + 0.01,
                        "{hz}Hz tick {tick}: {step} > {budget}"
                    );
                }
                turned |= pet.scene.render.gaze.pivot > 0.5;
                if tick == hz / 2 {
                    check_grip(&pet, &frame);
                }
            }
            assert!(turned);
        }
    }

    // A click still winding up must not pin the forepaws to the next
    // pointer position, even with unseen button edges between refreshes.
    #[test]
    fn moving_after_a_short_press_immediately_returns_the_paws_to_the_run() {
        for (hz, scale) in [(30, 1.), (60, 2.), (120, 1.5), (144, 1.)] {
            for button in [1, 2, 3, 4] {
                for held in [false, true] {
                    let mut pet = Pet::new();
                    pet.scene.motion.settings.dash = false;
                    let start = Input {
                        scale,
                        dt: 1. / hz as f32,
                        points: 152.,
                        ..at(270., 360.)
                    };
                    pet.sample(start);
                    pet.sample(Input {
                        buttons: button,
                        dt: 0.004,
                        ..start
                    });
                    if !held {
                        pet.sample(Input { dt: 0.018, ..start });
                    }
                    let mut min = f32::MAX;
                    let mut max = f32::MIN;
                    for frame in 0..hz {
                        let moving = frame < hz * 3 / 4;
                        let x = start.x + 720. * (frame + 1).min(hz * 3 / 4) as f32 / hz as f32;
                        let paint = frame == 0 || frame % (hz / 20) == 0;
                        let f = pet.sample(Input {
                            x,
                            left: x,
                            right: 1280. - x,
                            paint: u8::from(paint),
                            // Release during the run, before the long-press delay.
                            buttons: if held && frame < hz / 4 { button } else { 0 },
                            ..start
                        });
                        let m = &pet.scene.motion;
                        assert!(m.strike().is_none() && !m.pending_strike());
                        assert!(m.contact().is_none() && m.push_grip().is_none());
                        assert_eq!((m.effects.impact, m.effects.hold), (0., 0.));
                        if paint {
                            assert!(pet.scene.render.strike.is_none());
                            if moving && frame > hz / 6 {
                                assert!(m.travel_speed() > m.settings.run_speed);
                                let y = pet.scene.render.forepaws[0].1 * 190. / f.pixels as f32;
                                min = min.min(y);
                                max = max.max(y);
                            }
                        }
                    }
                    assert!(
                        max - min > 3.,
                        "forepaw stayed planted at {hz} Hz, {button} held {held}, height {min}..{max}"
                    );
                }
            }
        }
    }

    #[test]
    fn dragging_before_the_hold_delay_switches_from_running_to_a_two_paw_grip() {
        for (hz, delay, role) in [(30, 0.12, 4), (60, 0.35, 0), (120, 0.6, 2), (144, 0.35, 0)] {
            for buttons in [1, 2, 3, 4] {
                let mut pet = Pet::new();
                pet.scene.motion.settings.hold_delay = delay;
                let dt = 1. / hz as f32;
                let mut input = Input {
                    dt,
                    role,
                    points: 190.,
                    scale: 2.,
                    ..at(230., 340.)
                };
                pet.sample(input);
                input.buttons = buttons;
                pet.sample(input);
                for i in 1..=hz {
                    // Window and file drags can change pointer shape mid-gesture.
                    input.x += 600. * dt;
                    input.left = input.x;
                    input.right = 1280. - input.x;
                    if role != 0 && i > hz / 3 {
                        input.role = 1;
                    }
                    input.paint = u8::from(i == hz);
                    let frame = pet.sample(input);
                    let m = &pet.scene.motion;
                    assert!(m.contact().is_none() && m.strike().is_none() && !m.pending_strike());
                    assert!(!m.over_text());
                    let elapsed = i as f32 * dt;
                    if elapsed < delay - dt {
                        assert!(m.push_grip().is_none());
                    } else if elapsed > delay + dt {
                        assert!(m.pushing(), "{hz} Hz, button {buttons}, t={elapsed}");
                    }
                    if i == hz {
                        check_grip(&pet, &frame);
                    }
                }
                input.buttons = 0;
                input.paint = 0;
                for _ in 0..hz / 2 {
                    pet.sample(input);
                    let m = &pet.scene.motion;
                    assert!(!m.is_dragging() && m.strike().is_none() && m.contact().is_none());
                }
                assert!(pet.scene.motion.push_grip().is_none());
            }
        }
    }

    #[test]
    fn long_travel_still_respects_the_ordinary_drag_switch_and_distance() {
        for (enabled, span) in [(false, 36.), (true, 8.), (true, 36.)] {
            let mut pet = Pet::new();
            pet.scene.motion.settings.drag = enabled;
            pet.scene.motion.settings.drag_px = 16.;
            pet.sample(at(430., 350.));
            // The down edge and movement can arrive in a single native sample.
            pet.scene.motion.primary_offsets(Some(vec2(span, 0.)), None);
            for _ in 0..40 {
                pet.sample(Input {
                    buttons: 1,
                    ..at(430. + span, 350.)
                });
            }
            let m = &pet.scene.motion;
            assert_eq!(m.push_grip().is_some(), enabled && span > 16.);
            assert!(m.strike().is_none() && m.contact().is_none());
        }
    }

    #[test]
    fn a_batched_down_uses_only_travel_after_the_press_and_preserves_selection() {
        for (role, span, running) in [(0, 0., false), (0, 36., true), (1, 36., false)] {
            let mut pet = Pet::new();
            pet.sample(at(430., 350.));
            pet.scene.motion.primary_offsets(Some(vec2(span, 0.)), None);
            pet.sample(Input {
                buttons: 1,
                role,
                ..at(466., 350.)
            });
            if span == 0. {
                // Motion before the click should not swallow the click.
                assert!(pet.scene.motion.strike().is_some());
            } else {
                assert!(pet.scene.motion.is_dragging());
                assert_eq!(pet.scene.motion.push_grip().is_none(), running);
                assert_eq!(pet.scene.motion.over_text(), role == 1);
                assert!(pet.scene.motion.contact().is_none());
            }
        }
    }

    #[test]
    fn travel_aborts_queued_contacts_without_cancelling_the_next_click() {
        let mut pet = Pet::new();
        let at_rest = at(520., 360.);
        pet.sample(at_rest);
        for key in [1, 0, 1, 0] {
            pet.sample(Input {
                buttons: key,
                dt: 0.008,
                ..at_rest
            });
        }
        assert!(pet.scene.motion.pending_strike());
        pet.sample(at(521., 361.));
        assert!(pet.scene.motion.pending_strike());
        let next = at(545., 370.);
        pet.sample(next);
        assert!(pet.scene.motion.strike().is_none() && !pet.scene.motion.pending_strike());
        pet.sample(Input { buttons: 1, ..next });
        let mut hits = 0;
        for _ in 0..55 {
            let previous = pet.scene.motion.effects.impact;
            pet.sample(next);
            let m = &pet.scene.motion;
            if m.effects.impact > previous {
                assert_eq!(m.strike().unwrap().0, 1);
                hits += 1;
            }
        }
        assert_eq!(hits, 1);
    }

    #[test]
    fn an_existing_impact_ends_on_the_first_real_move() {
        let mut pet = Pet::new();
        let point = at(550., 450.);
        pet.sample(point);
        pet.sample(Input {
            buttons: 1,
            ..point
        });
        for _ in 0..24 {
            pet.sample(point);
            if pet.scene.motion.contact().is_some() {
                break;
            }
        }
        assert!(pet.scene.motion.contact().is_some());
        pet.sample(Input {
            paint: 1,
            ..at(558., 450.)
        });
        assert!(pet.scene.render.strike.is_none());
        assert_eq!(pet.scene.motion.effects.impact, 0.);
        for _ in 0..50 {
            pet.sample(at(558., 450.));
            assert!(pet.scene.motion.contact().is_none());
        }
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
            for _ in 0..hz / 2 {
                drag_frame(&mut pet, pt, 0, hz, 1, false);
            }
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
        for _ in 0..30 {
            drag_frame(&mut pet, pt, 0, 60, 1, false);
        }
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
                // Establish the long press before changing to the grip.
                ..at(
                    306. + 2. * (tick - (tick - 74_i32).clamp(0, 25)) as f32,
                    360.,
                )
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
    fn a_moving_roll_unfolds_at_touchdown_before_returning_to_the_idle_slot() {
        for (hz, speed, wait) in [
            (30, 270., 0.),
            (60, 120., 0.3),
            (120, 90., 0.46),
            (144, 60., 0.),
        ] {
            let mut pet = Pet::new();
            let cfg = &mut pet.scene.motion.settings;
            cfg.idle_position = 2;
            cfg.idle_gap = 120.;
            cfg.home_speed = speed;
            cfg.return_delay = wait;
            cfg.dash = false;
            pet.sync_tracking();
            let dt = 1. / hz as f32;
            let mut last = Vec2::ZERO;
            let mut landed = None;
            let mut distance = 0.;
            for i in -hz..5 * hz {
                let t = i as f32 * dt;
                let x = 725. + 310. * t.min(0.) + 350. * t.clamp(0., 0.35);
                let y = 410. - 180. * t.clamp(0., 0.35);
                let wheel = if i == 0 || i == hz / 5 { 120 } else { 0 };
                let air = pet.scene.motion.rolling();
                let f = pet.sample(Input {
                    wheel,
                    dt,
                    points: 152.,
                    scale: 1.,
                    paint: u8::from(t > 0.42),
                    ..at(x, y)
                });
                let p = vec2(f.x + 76., f.y + 100.8);
                if air && !pet.scene.motion.rolling() {
                    landed = Some((p, t));
                }
                if let Some((origin, time)) = landed {
                    if t - time < 0.31 {
                        assert!(
                            (p - origin).length() < 0.1,
                            "{hz} Hz moved while unfolding at {t}"
                        );
                    }
                    let step = (p - last).length();
                    assert!(step < 350. * dt, "{hz} Hz jumped {step} points at {t}");
                    distance += step;
                }
                last = p;
            }
            let goal = crate::settings::direction(2).unwrap() * 120.;
            assert!(
                landed.is_some() && (last - goal).length() < 0.1,
                "{hz} Hz {last:?}"
            );
            assert!(
                (115.0..250.).contains(&distance),
                "unexpected detour {distance}"
            );
        }
    }

    #[test]
    fn stationary_roll_keeps_the_idle_anchor_and_moving_roll_preserves_a_fixed_follow_side() {
        for (slot, side) in [(4, 0), (2, 5), (0, 1)] {
            let mut pet = Pet::new();
            let s = &mut pet.scene.motion.settings;
            s.follow_position = side;
            s.follow_gap = if side == 0 { 0. } else { 110. };
            s.idle_position = slot;
            s.idle_gap = if slot == 0 { 0. } else { 120. };
            pet.sync_tracking();
            let goal = crate::settings::direction(if slot == 0 { side } else { slot }).unwrap()
                * if slot == 0 { 110. } else { 120. };
            for i in -260..210 {
                let advance = if slot == 0 {
                    (i as f32).clamp(0., 22.)
                } else {
                    0.
                };
                let paint = i >= 0 && i % 3 == 0;
                let f = pet.sample(Input {
                    points: 152.,
                    wheel: if i == 0 { 120 } else { 0 },
                    paint: u8::from(paint),
                    ..at(580. + 5. * advance, 400. - 3. * advance)
                });
                if paint && (slot != 0 || i >= 42) {
                    let foot = vec2(f.x + 76., f.y + 100.8);
                    assert!(
                        (foot - goal).length() < 0.2,
                        "slot {slot} frame {i}: {foot:?} vs {goal:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn slow_return_is_smooth_after_native_window_pixel_rounding() {
        for scale in [1., 2.] {
            let mut pet = Pet::new();
            let mut centers = Vec::new();
            for tick in -120..250 {
                let t = tick as f32 / 120.;
                let paint = t > 0.58 && t < 1.94;
                let f = pet.sample(Input {
                    dt: 1. / 120.,
                    points: 152.,
                    scale,
                    paint: u8::from(paint),
                    ..at(800. + 310. * t.min(0.), 360.)
                });
                if !paint {
                    continue;
                }
                // Measure the visible silhouette after the host has snapped
                // the window, not just the requested floating-point origin.
                let n = f.pixels as usize;
                let (mut x, mut y, mut count) = (0usize, 0usize, 0usize);
                for (j, px) in pet.pixels.iter().enumerate() {
                    if px >> 24 > 130 {
                        x += j % n;
                        y += j / n;
                        count += 1;
                    }
                }
                assert!(count > 0);
                let window = vec2((f.x * scale).round(), (f.y * scale).round());
                centers.push((window + vec2(x as f32, y as f32) / count as f32) / scale);
            }
            assert!((centers[0] - centers[centers.len() - 1]).length() > 20.);
            let energy = centers
                .windows(3)
                .map(|p| (p[2] + p[0] - p[1] * 2.).length_squared())
                .sum::<f32>();
            let rms = (energy / (centers.len() - 2) as f32).sqrt();
            assert!(rms < 0.25, "{scale}x return jitter {rms}");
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
    fn rapid_click_reversals_respect_the_pet_speed_and_only_hit_the_final_target() {
        for hz in [30, 60, 120, 144] {
            for key in [1, 2, 4, 3] {
                let mut pet = Pet::new();
                let cfg = &mut pet.scene.motion.settings;
                cfg.follow_speed = 0.5;
                cfg.follow_ms = 120;
                cfg.dash = false;
                pet.sync_tracking();
                let click = |x, button| Input {
                    dt: 1. / hz as f32,
                    points: 152.,
                    scale: 1.5,
                    buttons: button,
                    ..at(x, 375.)
                };
                for _ in 0..3 * hz {
                    pet.sample(click(240., 0));
                }
                let mut last = 240.;
                let mut hits = 0;
                let start = hz / 4;
                let back = start + hz / 6;
                let mut farthest = 0f32;
                for i in 0..hz * 2 {
                    let x = if (start..back).contains(&i) {
                        900.
                    } else {
                        240.
                    };
                    let buttons = if [0, start, back].contains(&i) {
                        key
                    } else {
                        0
                    };
                    pet.sample(click(x, buttons));
                    let m = &pet.scene.motion;
                    let pos = x - pet.pursuit.behind.x + m.desktop_trail().x;
                    assert!(
                        (pos - last).abs() < 850. / hz as f32 + 1.,
                        "{key} @ {hz}: {last} -> {pos}"
                    );
                    last = pos;
                    if i >= start {
                        farthest = farthest.max(pos);
                        if i < back {
                            assert!(m.contact().is_none() && m.strike().is_none());
                        } else if m.contact().is_some() {
                            assert!((pos - 240.).abs() < 15., "{hz} Hz {key} tick={i} pos={pos}");
                            hits += 1;
                        }
                    }
                }
                assert!((245.0..400.).contains(&farthest) && hits > 0 && (last - 240.).abs() < 0.5);
            }
        }
    }

    #[test]
    fn pressing_does_not_bypass_the_configured_follow_delay() {
        for delay in [0, 42, 140] {
            let mut pressed = Pet::new();
            let mut free = Pet::new();
            for pet in [&mut pressed, &mut free] {
                pet.scene.motion.settings.follow_ms = delay;
                pet.scene.motion.settings.dash = false;
                pet.sample(at(180., 340.));
            }
            for tick in 0..12 {
                let target = at(1050., 340.);
                pressed.sample(Input {
                    buttons: u8::from(tick < 3),
                    ..target
                });
                free.sample(target);
                let lag = |p: &Pet| p.pursuit.behind - p.scene.motion.desktop_trail();
                assert!(
                    (lag(&pressed) - lag(&free)).length() < 0.02,
                    "{delay} ms frame {tick}"
                );
            }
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
            let (_, stride) = pursuit.step(vec2(3000., 0.), 1. / 60., true, &Tracking::default());
            assert!(stride.length() <= 1551. / 60.);
        }
        assert!(pursuit.behind.x > 2700.);
        for _ in 0..150 {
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
    fn thinking_keeps_the_regular_footpath_turns_and_click_clock() {
        for skin in 0..3 {
            let mut baseline = Pet::new();
            let mut busy = Pet::new();
            let mut step_seen = false;
            let mut turns = false;
            let mut hit = false;
            let mut roll = false;
            for t in 0..295 {
                let x = match t {
                    0..=39 => 350.,
                    40..=69 => 350. + (t - 39) as f32 * 1.4,
                    70..=119 => 392. + (t - 69) as f32 * 9.,
                    120..=174 => 842. - (t - 119) as f32 * 6.,
                    _ => 512.,
                };
                let input = Input {
                    skin,
                    points: 112.,
                    paint: 1,
                    buttons: u8::from((196..200).contains(&t)),
                    wheel: if t == 234 { 120 } else { 0 },
                    ..at(x, 375.)
                };
                baseline.sample(input);
                busy.sample(Input {
                    loading: 1,
                    ..input
                });
                let a = &baseline.scene.motion;
                let b = &busy.scene.motion;
                if t > 25 {
                    assert!(b.effects.loading > 0.9, "{t}");
                }
                assert!(
                    (busy.last_ground.unwrap() - baseline.last_ground.unwrap()).length() < 0.08,
                    "{skin} {t}"
                );
                assert!((a.heading() - b.heading()).abs() < 0.002, "{skin} {t}");
                assert!((a.travel_speed() - b.travel_speed()).abs() < 0.05);
                assert_eq!(a.strike(), b.strike());
                assert_eq!(a.rolling(), b.rolling());
                step_seen |= b.travel_speed() > 200.;
                turns |= b.heading().sin() < -0.6;
                hit |= b.contact().is_some();
                roll |= b.rolling();
            }
            assert!(step_seen && turns && hit && roll);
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
