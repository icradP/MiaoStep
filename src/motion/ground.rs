// SPDX-License-Identifier: AGPL-3.0-only
//! Desk-plane contact, adapted from Mars-Sea/cat-cursor 0ab3c7d
//! (src/cat.rs and src/cat/motion.rs). Feet are stored relative to the
//! body in desk coordinates so no global screen coordinates are needed.
use super::*;
use crate::follow::Chase;
#[cfg(test)]
mod direction;
const REACH: f32 = 36.;
// An extra 18 screen pixels at the normal 152-pixel canvas size.
const LEAP: f32 = 22.5;

fn forward(yaw: f32) -> Vec2 {
    vec2(yaw.sin(), yaw.cos())
}
fn left(yaw: f32) -> Vec2 {
    vec2(yaw.cos(), -yaw.sin())
}
fn limit(v: Vec2, d: f32) -> Vec2 {
    v * (d / v.length().max(d).max(0.00001))
}
// At two pixels/second a diagonal tick may take 707 ms. Reversing
// between two pixels can almost double that interval. Extend the stroke
// only after the preceding tick has actually exhibited that cadence.
fn sparse_turn_window(grace: f32) -> f32 {
    // On a steady sparse stroke the observed interval is 0.25 + grace.
    // Cover two intervals at a fold, plus a frame of timing tolerance.
    // Fade the extra allowance out as ticks approach ordinary cadence.
    grace + 0.17 * curve(0., 0.10, grace)
}
#[derive(Copy, Clone, Default)]
struct Foot {
    at: Vec2,
    from: Vec2,
    flight: f32,
}
#[derive(Clone, Copy, Default)]
struct Contact {
    // Last visible foothold in desk space, relative to the moving torso.
    // Keep the free spring separate so a planted foot cannot wind it up.
    at: Option<Vec2>,
    shift: Vec2,
    lift: f32,
}
// A large, isolated pointer jump takes longer to catch than can be
// displayed inside one cursor bitmap. Integrate the remaining distance
// separately, keeping the visible pursuit bounded by the normal leash.
// As in cat-cursor track/follow, a new stroke gives back control at once.
#[derive(Default)]
pub(super) struct Rush {
    remaining: f32,
    speed: f32,
    elapsed: f32,
    lateral: bool,
    wall: f32,
    rim: f32,
}

impl Rush {
    pub(super) fn active(&self) -> bool {
        self.remaining > 0.
    }
    pub(super) fn aiming(&self) -> bool {
        self.lateral && self.elapsed < 0.345
    }
    pub(super) fn crossing(&self) -> f32 {
        self.wall * curve(0.82, 0.55, self.elapsed)
    }
    pub(super) fn step(&mut self, dt: f32) {
        if self.speed == 0. {
            return;
        }
        self.elapsed += dt;
        if self.elapsed >= 0.82 {
            *self = Self::default();
            return;
        }
        if self.active() {
            self.remaining -= (self.speed * dt).min(self.remaining * (1. - (-44. * dt).exp()));
            if self.remaining < 4. {
                self.remaining = 0.;
            }
        }
    }
}

// The idle destination is relative to the mouse, not the previous
// following offset. Keep the starting radius and bearing for the whole
// arc so the sit timer cannot redirect the cat halfway through a turn.
struct IdleRoute {
    angle: f32,
    arc: f32,
    radius: f32,
    target: f32,
    turn: f32,
    goal: f32,
    duration: f32,
    elapsed: f32,
    projected: bool,
    settled: bool,
}

impl IdleRoute {
    fn new(start: Vec2, yaw: f32, goal: f32, distance: f32) -> Self {
        let projected = distance > 0.;
        let initial = if projected {
            vec2(start.x, start.y * GROUND_Y)
        } else {
            start
        };
        let to = forward(goal);
        let angle = if initial.length() > 0.01 {
            initial.x.atan2(initial.y)
        } else {
            yaw
        };
        let end = if projected {
            to.x.atan2(to.y * GROUND_Y)
        } else {
            goal
        };
        let arc = wrap(end - angle);
        let radius = initial.length();
        let target = if projected {
            distance
        } else {
            radius.max(REACH)
        };
        // A distance-only edit still needs a walking approach.
        let length = (target - radius).hypot(0.5 * (target + radius) * arc);
        let duration = (length / 220.).max(arc.abs() / 6.).max(0.12);
        Self {
            angle,
            arc,
            radius,
            target,
            turn: wrap(goal - yaw).abs(),
            goal,
            duration,
            elapsed: 0.,
            projected,
            settled: false,
        }
    }

    fn advance(&mut self, dt: f32, yaw: f32) -> Vec2 {
        // A missing per-frame steering command does not mean the body
        // has reached its final bearing. Measure the remaining turn.
        let remaining = wrap(self.goal - yaw).abs();
        self.elapsed += dt;
        let t = if self.turn > 0.1 {
            (1. - remaining / self.turn).clamp(0., 1.)
        } else {
            // Only a change of distance (or an imperceptible heading
            // correction) needs a separate clock.
            curve(0., self.duration, self.elapsed)
        };
        self.settled = t >= 0.99999;
        let mut at =
            forward(self.angle + self.arc * t) * (self.radius + (self.target - self.radius) * t);
        if self.projected {
            at.y /= GROUND_Y;
        }
        at
    }
}

pub(super) struct Ground {
    pub(super) rush: Rush,
    chase: Chase,
    gap: Vec2,
    pivoted: bool,
    idle: Option<IdleRoute>,
    leap: f32,
    wall_jump: f32,
    pub(super) parallel: f32,
    pub(super) forward_stop: f32,
    approach: Vec2,
    pub(super) pounce: f32,
    pub(super) step: Vec2,
    frame_span: f32,
    pub(super) velocity: Vec2,
    feet: [Foot; 4],
    support: [Contact; 4],
    spring_paws: Option<[pose::Vec3; 4]>,
    planted: bool,
    last_pair: Option<usize>,
    pub(super) shuffle_weight: f32,
    landing_time: f32,
    pub(super) brace: f32,
    pub(super) reverse: f32,
    lateral: f32,
    retreat_age: f32,
    reverse_idle: f32,
    tick_age: f32,
    tick_delta: Vec2,
    sparse: f32,
    sweep: f32,
    trim: Vec2,
    corner: Option<Vec2>,
    guide: Option<(Vec2, Vec2)>,
    pub(super) guide_age: f32,
    pub(super) bearing: f32,
    pub(super) backing: bool,
    committed: bool,
    first_stroke: bool,
    pub(super) gaze: f32,
}
impl Default for Ground {
    fn default() -> Self {
        Self {
            chase: Chase::default(),
            gap: vec2(0., REACH),
            pivoted: false,
            idle: None,
            leap: 0.,
            rush: Rush::default(),
            wall_jump: 0.,
            parallel: 0.,
            forward_stop: 0.,
            approach: Vec2::ZERO,
            pounce: 0.,
            step: Vec2::ZERO,
            frame_span: 0.,
            velocity: Vec2::ZERO,
            feet: Default::default(),
            support: Default::default(),
            spring_paws: None,
            planted: false,
            last_pair: None,
            shuffle_weight: 0.,
            landing_time: 0.,
            brace: 0.,
            reverse: 0.,
            lateral: 0.,
            retreat_age: 0.,
            reverse_idle: 0.,
            tick_age: 1.,
            tick_delta: Vec2::ZERO,
            sparse: 0.,
            sweep: 0.,
            trim: Vec2::ZERO,
            corner: None,
            guide: None,
            guide_age: 1.,
            bearing: 0.,
            backing: false,
            committed: false,
            first_stroke: true,
            gaze: 0.,
        }
    }
}
impl Motion {
    pub fn reset_chase(&mut self) {
        self.ground.support = Default::default();
        self.clear_idle_route();
        self.ground.spring_paws = None;
        self.ground.chase = Chase::default();
        self.roll.wake_age = None;
        self.ground.leap = 0.;
        self.ground.rush = Rush::default();
        self.ground.wall_jump = 0.;
        self.ground.parallel = 0.;
        self.ground.forward_stop = 0.;
        self.ground.approach = Vec2::ZERO;
        self.ground.pounce = 0.;
        self.ground.planted = false;
        self.ground.shuffle_weight = 0.;
        self.ground.landing_time = 0.;
        self.ground.brace = 0.;
        self.ground.velocity = Vec2::ZERO;
        self.ground.reverse = 0.;
        self.ground.reverse_idle = 0.;
        self.ground.tick_age = 1.;
        self.ground.tick_delta = Vec2::ZERO;
        self.ground.sparse = 0.;
        self.ground.sweep = 0.;
        self.ground.trim = Vec2::ZERO;
        self.ground.corner = None;
        self.ground.guide = None;
        self.ground.guide_age = 1.;
        self.ground.backing = false;
        self.ground.committed = false;
    }
    #[cfg(windows)]
    pub(crate) fn rolling_from_sleep(&self) -> bool {
        self.roll.wake_age.is_some()
    }
    // Transfer the remaining follow delay into the take-off position once.
    // The airborne path then supplies the actual travel of the feet.
    pub(crate) fn take_chase_offset(&mut self) -> Vec2 {
        let offset = self.desktop_trail();
        self.ground.chase = Chase::default();
        self.ground.approach = Vec2::ZERO;
        offset
    }

    pub fn chased(&self, x: i32, y: i32) -> (i32, i32) {
        let gap = self.ground.approach * self.density;
        let (x, y) = self.ground.chase.scaled_offset(
            x - gap.x.round() as i32,
            y - gap.y.round() as i32,
            self.density,
        );
        (x, y + (self.wake_trail() * self.density).round() as i32)
    }

    pub(crate) fn desktop_trail(&self) -> Vec2 {
        self.ground.chase.logical_offset() - self.ground.approach + vec2(0., self.wake_trail())
    }

    fn wake_trail(&self) -> f32 {
        let Some(age) = self.roll.wake_age else {
            return 0.;
        };
        // The painted cat trails by 37 px at 152 px, then rolls across
        // the marker. An early landing still has to shed the entire gap.
        let tempo = self.settings.scroll_speed;
        let mut trail = curve(0.445, 0.28, age * tempo);
        if let Some(landing) = &self.roll.landing {
            trail = trail.min(curve(
                0.,
                0.165,
                (landing.duration - landing.elapsed) * tempo,
            ));
        }
        46. * self.pixels_per_unit * trail
    }
    // Convert the true hotspot relative to the chased torso into local
    // desk coordinates. Clamp reach before adding the paw separation.
    pub(super) fn drag_target(&self) -> Vec2 {
        let (x, y) = self.chased(0, 0);
        let offset = vec2(x as f32, y as f32 / GROUND_Y) / (self.pixels_per_unit * self.density);
        let gap = self.project_drag(self.ground.gap) - offset;
        vec2(
            left(self.yaw).dot(gap).clamp(-20., 20.),
            forward(self.yaw).dot(gap).clamp(24., 44.),
        )
    }
    pub(super) fn contact_aim(&self) -> f32 {
        let g = self.ground.gap;
        g.x.atan2(g.y)
    }
    pub(super) fn resume_drag_tracking(&mut self) {
        // Hand the visible flank to the ordinary footwork spring. Dropping
        // the projection at once could shift the body a full stance width.
        self.ground.gap.x = self.project_drag(self.ground.gap).x;
    }
    pub(crate) fn desktop_hotspot(&self, n: usize) -> Vec2 {
        let gap = self.project_drag(self.ground.gap);
        let scale = n as f32 / 190.;
        vec2(95. + gap.x, 126. + gap.y * GROUND_Y) * scale
    }

    pub fn hotspot(&self, n: usize) -> (u32, u32) {
        let hot = self.desktop_hotspot(n);
        (hot.x.round() as u32, hot.y.round() as u32)
    }

    pub(super) fn clear_idle_route(&mut self) {
        self.ground.pivoted = false;
        self.ground.idle = None;
    }

    pub(crate) fn set_clear_spot(&mut self, target: Option<Vec2>) {
        if self.clear_spot != target {
            self.clear_spot = target;
            if self.ground.idle.is_some() {
                self.hold_idle_origin();
            }
        }
    }

    // Give the excess reach back to the desktop pursuit. This preserves
    // the displayed origin while a click catches up from a distant slot.
    pub(crate) fn leave_idle(&mut self) -> Vec2 {
        if self.ground.idle.is_none() && !self.ground.pivoted {
            return Vec2::ZERO;
        }
        let old = self.ground.gap;
        self.clear_idle_route();
        let next = forward(self.yaw) * REACH * (1. - self.center_weight);
        self.ground.gap = next;
        let extra = old - next;
        vec2(extra.x, extra.y * GROUND_Y) * self.pixels_per_unit
    }

    pub(super) fn hold_idle_origin(&mut self) {
        self.ground.idle = None;
        self.ground.pivoted = true;
    }

    // Start from the current ground point before stepping the bearing.
    // Large orbits share the same acceleration and braking as the body,
    // so the hind feet do not finish turning while the cat still slides.
    pub(super) fn plan_idle_return(&mut self, goal: f32) {
        self.returning_home = true;
        if self.ground.idle.is_some() {
            return;
        }
        let scale = self.pixels_per_unit;
        let offset = vec2(self.follow_offset.x, self.follow_offset.y / GROUND_Y) / scale;
        let start = self.ground.gap + offset;
        let distance = if let Some(target) = self.clear_spot {
            target.length() / scale
        } else if self.settings.idle_gap > 0. {
            self.settings.idle_gap / scale
        } else if self.follow_offset.length() > 1. {
            start.x.hypot(start.y * GROUND_Y).max(REACH)
        } else {
            0.
        };
        self.ground.idle = Some(IdleRoute::new(start, self.yaw, goal, distance));
    }

    pub(super) fn home_turn_profile(&self) -> (f32, f32) {
        let speed = self.settings.home_speed.to_radians();
        if let Some(path) = &self.ground.idle
            && !path.settled
            && path.turn > 0.1
        {
            // Short adjustments need less time to accelerate. For a wide
            // orbit bound the speed by the distance the feet have to cover.
            let ramp = (0.5 * path.turn / speed).clamp(0.08, 0.145);
            return (speed.min(path.turn / path.duration), ramp);
        }
        (speed, 0.145)
    }

    pub(super) fn idle_travelling(&self) -> bool {
        self.ground.idle.as_ref().is_some_and(|path| !path.settled)
    }

    // At 3 px/s a diagonal pixel arrives only once every 471 ms. Adapt
    // the timeout to measured sparse ticks, leaving normal stops alone.
    pub(super) fn sparse_extension(&self) -> f32 {
        let grace = self.ground.sparse;
        grace + sparse_turn_window(grace)
    }

    // A slow retreat can start just before the idle turn. Turning back
    // towards the viewer between its first two ticks would erase the
    // bearing needed to interpret the second. Keep the first upward
    // stroke across that boundary, or a clear retreat once confirmed.
    pub(super) fn pending_retreat(&self) -> bool {
        let g = &self.ground;
        if self.settings.resume_hold_s <= 0.
            || self.settings.resume_turn_px <= 0.
            || self.since_travel <= self.settings.return_delay + self.sparse_extension()
            || g.guide_age >= self.settings.return_delay.min(0.4)
        {
            return false;
        }
        g.guide.is_some_and(|(origin, chord)| {
            let rear = -origin.dot(chord);
            let length = chord.length();
            if rear <= 0.42 * length {
                return false;
            }
            let underway = origin.y < 0.
                && self
                    .resume_from_stance
                    .is_none_or(|span| (span - chord).length() > 0.001);
            // A new stroke can start during the idle turn. Bridge the
            // gaps only after more than a physical pixel of net motion.
            // Leave sideways adjustments and a turn already under way alone.
            let across = (origin.x * chord.y - origin.y * chord.x).abs();
            underway
                || (length * self.density > 1.001
                    && rear > across
                    && (self.yaw - self.aim).cos() >= 0.96)
        })
    }

    // A stop caption only waits for the next ordinary tick. The extra
    // room to reverse between pixels belongs to steering, except at the
    // very lowest rates where an individual tick can take over half a second.
    pub(super) fn caption_grace(&self) -> f32 {
        let grace = self.ground.sparse;
        grace + 0.55 * curve(0.29, 0.38, grace)
    }

    // Compare like units for a mouse stroke and the projected gait.
    // With no previous approach, let the first drag pick a direction.
    pub(super) fn backstep_speed(&self, aligned: bool) -> f32 {
        if self.ground.first_stroke && !aligned {
            85.
        } else {
            (self.settings.run_speed * self.pixels_per_unit).clamp(125., 220.)
        }
    }

    // A brief reversal is a step back. Once committed to a turn, ignore
    // the same reversal until the new heading and the motion agree again.
    pub(super) fn reverse(&mut self, delta: Vec2, buttons: u8, from_rest: Option<Vec2>) {
        let reverse_speed = self.backstep_speed(true);
        let g = &mut self.ground;
        let elapsed = g.guide_age;
        let reverse_window = 0.56 + g.sparse * 2.4;
        // At high DPI a logical stride can span several physical ticks.
        // Once even the fold allowance has passed in physical pixels,
        // don't hold the last backstep for the full logical interval.
        // Always leave room for an ordinary sparse diagonal tick.
        if self.density > 1.
            && g.backing
            && delta == Vec2::ZERO
            && elapsed > (reverse_window / self.density).max(0.78)
        {
            g.sparse = 0.;
        }
        let grace = g.sparse;
        let previous = g.tick_delta;
        g.tick_delta += delta;
        if g.tick_delta.length() >= 0.9 {
            // At high DPI, two slow physical pixels may make one logical
            // stride longer than the sparse timeout. Use the packet interval
            // only if both ticks agree and the retreat outweighs side travel.
            let window = 0.78 + sparse_turn_window(grace);
            let mut age = g.tick_age;
            if age >= window && elapsed > 0.25 && previous.dot(delta) > 0. {
                let dir = forward(self.yaw);
                let facing = vec2(dir.x, dir.y * GROUND_Y);
                let across = delta.x * facing.y - delta.y * facing.x;
                if facing.y < 0. && -delta.dot(facing) > across.abs() {
                    age = elapsed;
                }
            }
            g.sparse = if g.tick_delta.length() <= 2.1 && age < window {
                (age - 0.25).clamp(0., 0.38).max(grace * 0.85)
            } else {
                0.
            };
            g.tick_delta = Vec2::ZERO;
            g.tick_age = 0.;
        }
        // The ordinary movement threshold can take three separate one-pixel
        // ticks to fire. Time a retreat from its last net backward tick.
        let expired = if g.backing && grace > 0.005 {
            g.reverse_idle > reverse_window
        } else if g.backing || g.committed {
            g.reverse_idle > 0.4 + g.sparse
        } else {
            self.since_travel > 0.4 + g.sparse + sparse_turn_window(g.sparse)
        };
        let disabled = !self.settings.backstep
            || self.destination.is_some()
            || self.roll.active
            || self.fall > 0.
            || self.purr > 0.
            || self.tap < 1.
            || buttons != 0 && !self.moving_press
            || self.wake > 0.;
        // A physical pixel may be less than a logical pixel at high DPI.
        // Time the chord by actual packets, independently of the gait clock.
        if delta != Vec2::ZERO {
            g.guide_age = 0.;
        }
        if elapsed > 0.4 + grace + sparse_turn_window(grace) {
            g.guide = None;
        }
        if disabled || g.first_stroke || g.committed || self.speed >= 18. {
            g.guide = None;
        } else if delta != Vec2::ZERO {
            let dir = forward(if g.backing { g.bearing } else { self.yaw });
            let facing = vec2(dir.x, dir.y * GROUND_Y).normalize_or_zero();
            let active = g.sparse < 0.005 && self.resume_from_stance.is_none();
            // A square corner can start with a single forward-axis
            // packet. Keep it until the next axis resolves the heading.
            let split = active
                && delta.dot(facing) < 0.82 * delta.length()
                && (delta.x == 0. || delta.y == 0.);
            if split
                || g.guide.is_some()
                || delta.dot(facing) < 0.18 * delta.length()
                || elapsed > 0.4
            {
                let (origin, old) = g.guide.unwrap_or((facing, Vec2::ZERO));
                let chord = old + delta;
                let length = chord.length();
                let along = chord.dot(origin);
                // Retain the entire diagonal until one projected axis
                // reaches the configured retreat distance.
                let diagonal = self.settings.reverse_px * std::f32::consts::SQRT_2;
                g.guide = (length <= diagonal && length > 0.001).then_some((origin, chord));
                if active && along > 0.82 * length {
                    g.guide = None;
                }
                // A nearly square bend can cancel a spurious rear step.
                // Require a longer chord to distinguish a diagonal from
                // genuine retreat, keeping the first twelve pixels intact.
                let square = g.backing || active;
                let margin = if active && delta.dot(facing) < 0. {
                    0.18
                } else {
                    0.10
                };
                // A split pixel can straddle the start of a retreat. By
                // the next packet the body may have settled a little.
                // Accept a square turn relative to that steadied bearing
                // only if the original chord was already nearly lateral.
                let current = chord.dot(facing);
                let transverse =
                    g.backing && along.abs() < 0.18 * length && current.abs() < 0.10 * length;
                let lateral =
                    (square && length >= 2.5 && (along.abs() < margin * length || transverse))
                        || (length >= 6. && along > -0.18 * length)
                        || (length > 12. && along > -0.42 * length);
                // Sparse alternating ticks can outlast the local footfall
                // timer. Measure the net chord in the original stance so
                // a completed slow retreat still hands off to the turn.
                let across = (chord.x * origin.y - chord.y * origin.x).abs();
                let complete = !self.desktop_overlay
                    && along < -0.42 * length
                    && across.max(-along) >= self.settings.reverse_px;
                if (lateral || complete)
                    && along < 0.65 * length
                    && current < 0.65 * length
                    && (self.resume_from_stance.is_none() || length > self.settings.resume_turn_px)
                {
                    g.guide = None;
                    g.committed = true;
                    g.corner = None;
                    g.reverse = 0.;
                    g.trim = Vec2::ZERO;
                    g.backing = false;
                    g.reverse_idle = 0.;
                    self.trail = limit(chord, 12.);
                    self.aim = chord.x.atan2(chord.y / GROUND_Y);
                    self.resume_from_stance = None;
                    self.since_travel = 0.;
                    return;
                }
            }
        }
        if disabled || expired {
            if g.backing {
                self.aim = g.bearing;
                self.trail = Vec2::ZERO;
            }
            g.reverse = 0.;
            g.trim = Vec2::ZERO;
            g.backing = false;
            g.corner = None;
            g.committed = false;
            return;
        }
        if delta == Vec2::ZERO {
            return;
        }
        // An idle sprite begins facing the viewer. There is no prior
        // direction to reverse until the first walk has aligned with it.
        if g.first_stroke {
            if !self.travelled || (self.aim - self.yaw).cos() < 0.96 {
                return;
            }
            g.first_stroke = false;
        }
        // A single-axis packet shorter than one logical tick can hide
        // the other component of an oblique retreat. Leave a little
        // margin before the turn begins, outside the idle stance.
        // A pause can start a slow return between the first tick and
        // the end of the stance hold. Use the original bearing only
        // when both the chord and the latest tick still point behind it.
        let returning_backwards = g.guide.is_some_and(|(origin, chord)| {
            -origin.dot(chord) >= 0.42 * chord.length()
                && -origin.dot(delta) >= 0.42 * delta.length()
        });
        let partial = delta.length() < 0.9
            && (g.sparse < 0.005 || returning_backwards)
            && self.resume_from_stance.is_none()
            && (g.backing
                || g.guide.is_some_and(|(origin, chord)| {
                    (chord.x == 0. || chord.y == 0.) && -origin.dot(chord) > 0.32 * chord.length()
                }));
        // The stroke can start several physical pixels before qualification.
        // Credit its distance once, after timing the actual pixel tick above.
        // Widely spaced ticks are already on the extended slow-walk clock.
        // Their first increments belong to that preceding cadence.
        let delta = from_rest
            .filter(|_| g.sparse < 0.005 && g.tick_age < 0.25)
            .unwrap_or(delta);
        // During a turn one axis can tick alone, even for a straight path.
        // A running turn hands off earlier to the landing stride. While
        // walking, wait until separate axis ticks agree with the turn.
        let aligned = if self.running || g.sparse > 0.005 {
            0.82
        } else {
            0.96
        };
        if g.committed && (self.aim - self.yaw).cos() < aligned {
            g.reverse_idle = 0.;
            return;
        }
        let heading = if g.backing { g.bearing } else { self.yaw };
        let dir = forward(heading);
        let net = delta + g.trim;
        let facing = vec2(dir.x, dir.y * GROUND_Y).normalize_or_zero();
        let reverse = -net.dot(facing);
        let threshold = if partial && (net.x == 0. || net.y == 0.) {
            0.32
        } else {
            0.42
        };
        // At a corner an isolated pixel can point backward even though
        // the combined stroke is lateral or already moving forward. Keep
        // the short chord through both halves of that apparent retreat.
        if g.committed || g.reverse > 2.5 {
            g.corner = None;
        } else if g.corner.is_some() || (reverse > 0. && reverse >= net.length() * threshold) {
            let chord = g.corner.unwrap_or_default() + delta;
            let distance = chord.length();
            g.corner = (distance < 4. && distance > 0.001).then_some(chord);
            // Keep a gap to the retreat threshold. A rounded
            // 120-degree backstep can briefly look more lateral.
            if distance >= 4. && chord.dot(facing) > -distance * 0.28 {
                self.trail = limit(chord, 12.);
                self.aim = chord.x.atan2(chord.y / GROUND_Y);
                g.reverse = 0.;
                g.trim = Vec2::ZERO;
                g.backing = false;
                g.committed = true;
                g.reverse_idle = 0.;
                return;
            }
        }
        // An oblique retreat can alternate between a full backward pixel
        // and one that barely moves rearward. Preserve its direction
        // when the combined stroke still has a clear rearward component.
        let rear = g.reverse + reverse;
        let across = net.x * facing.y - net.y * facing.x;
        let keep_retreat = g.backing
            && reverse > 0.
            && net.length() >= 2.
            && rear > 0.32 * rear.hypot(g.lateral + across);
        if !keep_retreat && (reverse <= 0. || reverse < net.length() * threshold) {
            if g.backing {
                // A one-pixel correction must not reuse the filtered rearward
                // heading. Pay it back before counting any more retreat.
                self.aim = g.bearing;
                if net.length() <= 2.5 && g.reverse + reverse > 0. {
                    if reverse < 0. {
                        self.trail = net;
                        g.reverse_idle = 0.;
                        if g.reverse > 2.5 && net.length() >= 0.9 {
                            self.since_travel = 0.;
                        }
                    }
                    g.trim = net;
                    return;
                }
                self.trail = Vec2::ZERO;
                if net.length() > 2.5 {
                    let along = -reverse / net.length();
                    self.trail = net + facing * (5. * curve(0.75, 0.96, along));
                    self.aim = self.trail.x.atan2(self.trail.y / GROUND_Y);
                }
            }
            if g.backing || reverse <= 0. {
                g.trim = Vec2::ZERO;
                // An actual stroke across the line of retreat needs time
                // to pivot before the next isolated axis tick can undo it.
                g.committed = g.backing
                    && g.reverse > 2.5
                    && net.length() > 2.5
                    && (self.aim - g.bearing).cos() < 0.82;
                g.reverse = 0.;
                g.backing = false;
            }
            return;
        }
        g.reverse_idle = 0.;
        g.trim = Vec2::ZERO;
        if g.reverse + reverse > 2.5 {
            self.since_travel = 0.;
        }
        if g.committed {
            return;
        }
        if !g.backing {
            g.bearing = self.yaw;
            g.lateral = 0.;
            // Discard old momentum from the heading filter. The actual
            // center and paws still decelerate through their own springs.
            self.trail = delta;
        }
        g.reverse += reverse;
        // A shallow diagonal can travel sideways for seconds while adding
        // very little backward distance. Count net side travel at a walking
        // pace so a quick oblique flick still uses the rearward threshold.
        g.lateral += across;
        let sidestep = g.lateral.abs().min(g.retreat_age * 12.);
        // A long, slow stroke stays a backstep. Project velocity on the
        // original axis so residual forward momentum cannot start a U-turn.
        let slow_backstep = self.desktop_overlay && -self.velocity.dot(facing) < reverse_speed;
        g.backing = slow_backstep || g.reverse.max(sidestep) < self.settings.reverse_px;
        if g.backing {
            self.aim = g.bearing;
        } else {
            g.committed = true;
            self.aim = self.trail.x.atan2(self.trail.y / GROUND_Y);
        }
    }

    // The acceleration and landing use the same clock as the dash.
    // At either end, the shadow returns to its normal contact position.
    pub(crate) fn flight(&self) -> f32 {
        let q = &self.ground.rush;
        envelope(q.elapsed, 0.025, 0.11, 0.16, 0.26)
    }

    // Crossing the top in a single bound. Reach with the leading foot,
    // gather the rear pair on descent and let the tail follow last.
    pub(super) fn stretch_at_rim(&self, p: &mut Pose) {
        let q = &self.ground.rush;
        if q.rim <= 0. || !self.settings.reposition || self.tap < 1. || self.buttons != 0 {
            return;
        }
        let gain = q.rim
            * self.settings.corner_arc
            * self.top_reach()
            * curve(0., 64., self.settings.follow_delay() as f32);
        let t = q.elapsed;
        let flick = gain * envelope(t, 0., 0.075, 0.385, 0.58);
        let spring = gain * envelope(t, 0.025, 0.105, 0.155, 0.245);
        let run = gain * envelope(t, 0.06, 0.145, 0.18, 0.255);
        let gather = gain * envelope(t, 0.18, 0.287, 0.32, 0.46);
        p.tail_lift += (0.03 + 0.17 * spring - 0.04 * gather - p.tail_lift) * flick;
        p.tail_curl_up += (-0.02 - p.tail_curl_up) * flick;
        p.tail_side *= 1. - flick;
        p.tail_curl_side *= 1. - flick;
        p.pelvis.z -= 4. * run;
        p.pelvis.y -= 2. * run;
        p.chest.z += 3. * run;
        p.head.z += 8. * spring;
        p.head.y -= 4.0 * spring;
        p.root_yaw += self.top_side * 0.02 * spring;
        for (i, paw) in p.paws.iter_mut().enumerate().skip(2) {
            paw.z -= 27. * run - 8. * gather;
            paw.y += (if i == 2 { 10. } else { 7. }) * spring + 5. * gather;
        }
        let lifted = self.reaching_paw();
        p.paws[1 - lifted].z += 9. * run;
        p.paws[1 - lifted].y += 6. * spring;
        p.paws[lifted] = p.paws[lifted].lerp(vec3(-6. * self.top_side, 27., 44.), 0.83 * spring);
    }

    // Inspect a single displacement from rest before integration divides it
    // into substeps. A continuous sweep keeps the usual tracking distance.
    pub(super) fn sample_leap(&mut self, dx: f32, dy: f32) {
        self.ground.frame_span = 0.;
        let width = 190. * self.pixels_per_unit;
        // Bound the visible trail on the first frame of a warp onto a
        // side wall. A sweep in progress keeps its ordinary spring.
        self.ground.wall_jump = if self.settings.edge
            && self.since_travel > 0.18
            && self.tap >= 1.
            && self.buttons == 0
            && !self.caret_clearance()
        {
            curve(1., 2., dx.abs() / width) * curve(0.3, 0.9, self.edge.x * dx.signum())
        } else {
            0.
        };
        let distance = dx.hypot(dy) / self.pixels_per_unit;
        if distance > 3.5 {
            self.ground.rush = if !self.desktop_overlay
                && self.settings.dash
                && distance > self.settings.dash_min
                && self.settings.follow_delay() > 0
                && self.since_travel > 0.18
                && self.speed < 120.
                && self.tap >= 1.
                && self.buttons == 0
                && !self.loading
                && !self.roll.active
                && !self.needs_clearance()
                && !self.pointer.resizing()
                && !self.ground.rush.active()
            {
                let slope = dy.abs() / dx.abs().max(1.);
                Rush {
                    remaining: distance - REACH,
                    // On the recorded horizontal throws contact is about
                    // 0.42 s after the jump, including the paw windup.
                    speed: distance * 4.5,
                    elapsed: 0.,
                    lateral: slope < 0.35,
                    rim: self.ground.wall_jump
                        * self.top_reach()
                        * curve(0.30, 0.1, slope)
                        * curve(1., 2.4, dx.abs() / (width * self.settings.corner_min)),
                    wall: if self.settings.reposition {
                        self.ground.wall_jump
                            * curve(0.45, 0.1, slope)
                            * curve(-0.32, -0.08, self.edge.y)
                    } else {
                        0.
                    },
                }
            } else {
                Rush::default()
            };
        }
        // Keep the landing direction of a long forward throw until the
        // next stroke. A continuous sweep has no such pause at the end.
        if (dx != 0. || dy != 0.)
            && (self.since_travel < 0.18
                || (self.rest_delta + vec2(dx, dy)).length() > self.settings.move_px)
        {
            self.ground.parallel = if dy > width {
                curve(0.38, 0.06, dx.abs() / dy)
            } else {
                0.
            };
            self.ground.forward_stop = if dy > width
                && self.since_travel > 0.18
                && self.buttons == 0
                && !self.caret_clearance()
            {
                curve(1., 2., dy / width) * curve(1., 0.5, dx.abs() / dy)
            } else {
                0.
            };
        }
        if !self.desktop_overlay
            && dx.abs() > 0.8 * width
            && self.since_travel > 0.18
            && self.tap >= 1.
            && self.buttons == 0
            && self.settings.strike_enabled
            && self.settings.dash
            && (self.settings.left_click || self.settings.right_click || self.settings.middle_click)
            && self.wake == 0.
            && self.effects.sleep < 0.1
            && !self.caret_clearance()
            && (!self.settings.edge || self.edge.y > -0.1)
        {
            let lateral = curve(0.35, 0.12, (dy / dx).abs());
            self.ground.leap = dx.signum() * LEAP * lateral * curve(0.8, 1.1, dx.abs() / width);
        } else if dx.abs() + dy.abs() > 2.5 || (self.tap >= 1. && (dx != 0. || dy != 0.)) {
            self.ground.leap = 0.;
        }
    }

    pub(super) fn footwork(&mut self, delta: Vec2, dt: f32) {
        // Wheel packets change the spin, not the pointer spring. Tightening
        // the chase on each tick made a constant-speed stroke surge whenever
        // the next tick arrived outside the button-contact window.
        let pushing = self.pushing();
        let pressing = (self.buttons != 0 && !self.moving_press) || self.caret_clearance();
        let contact = pressing || self.roll.active;
        // A brief interruption takes place next to the original resting
        // point, so avoid the extra step away used by a full stop.
        let returning = self.returning_to_sleep();
        let reach = if returning {
            REACH
        } else {
            REACH + 5.8 * self.rest_approach() + self.hold.clearance(self.cursor_zoom)
        };
        let side = self.side_stance();
        let planted = self.resting_on_ground();
        let g = &mut self.ground;
        g.reverse_idle = (g.reverse_idle + dt).min(2.);
        g.retreat_age = if g.backing { g.retreat_age + dt } else { 0. };
        g.tick_age = (g.tick_age + dt).min(2.);
        g.guide_age = (g.guide_age + dt).min(2.);
        let strike = self.tap < 1.;
        if !returning
            || pushing
            || self.roll.active
            || self.held_anchor
            || (self.fresh_press && self.since_travel >= 0.11)
        {
            g.forward_stop = 0.;
        }
        // Preserve the length of the pounce after leap itself has eased
        // away. A new stroke, sustained hold or drag cancels the recovery.
        if returning
            && self.settings.reposition
            && self.fresh_press
            && strike
            && self.strike_aim.is_some()
        {
            g.pounce = (g.leap.abs() / LEAP).min(1.);
        } else if !returning
            || !self.settings.reposition
            || self.since_travel == 0.
            || pushing
            || self.roll.active
            || self.fresh_press
            || self.held_anchor
        {
            g.pounce = 0.;
        }
        let coast = g.rush.lateral && g.rush.elapsed < 0.32;
        if (!coast
            && ((!strike && self.since_travel >= 0.11) || (strike && self.strike_aim.is_none())))
            || pushing
            || self.roll.active
            || self.purr > 0.
            || self.fall > 0.
        {
            g.leap = 0.;
        }
        // A delayed press can arrive a few frames after the warp. Reserve
        // some of the initial travel for the paw instead of paying for both
        // a full cursor-length lag and the reach of the stroke.
        let delay = self.settings.follow_delay();
        let mut reserve = g.leap.abs() / LEAP;
        if !strike {
            reserve *= curve(0., 64., delay as f32) * curve(140., 64., delay as f32);
        }
        let scale = self.pixels_per_unit;
        // A single long, downward wake first lands roughly 30 logical
        // pixels behind the mark. Reserve that part of the stride rather
        // than displaying the full chase leash and racing back from it.
        let old_approach = g.approach;
        let launch = self.since_travel == 0. && delta.y > 0.;
        let weight = if (launch || old_approach.y > 0.)
            && self.settings.reposition
            && !strike
            && !contact
            && !self.loading
        {
            g.forward_stop * curve(0., 64., delay as f32)
        } else {
            0.
        };
        let wall = if strike || contact { 0. } else { g.wall_jump };
        let span = (190. - 140. * reserve)
            .min(190. - 174. * weight)
            .min(190. - (140. + 40. * weight) * wall)
            * scale;
        let slope = if launch {
            (delta.x / delta.y).clamp(-0.6, 0.6) * (1. - self.edge.x.abs())
        } else if old_approach.y > 0. {
            old_approach.x / old_approach.y
        } else {
            0.
        };
        // The last step runs longer alongside a wall than on a diagonal.
        let extension = if self.settings.edge && self.settings.cursor == "ring" {
            self.settings.edge_glide * g.parallel * curve(0.4, 0.95, self.edge.x.abs())
        } else {
            0.
        };
        let trail = scale * 38. * weight * curve(0.36, 0.25, self.since_travel - 0.115 * extension);
        g.approach = vec2(slope * trail, trail);
        g.chase.delay(if self.pouncing { 0 } else { delay });
        // The first throw already has a bounded lag in chased(). Keep
        // subsequent pointer movements on the usual following spring.
        let input = if self.roll.wake_age == Some(0.) {
            Vec2::ZERO
        } else {
            delta
        };
        // Feed changes through the existing spring. A new stroke or contact
        // can consume the rest of the stride without teleporting the paws.
        let sampled = g.chase.displacement(
            input + (old_approach - g.approach),
            span.round() as usize,
            dt,
            // The cursor bitmap has a short leash. The desktop pet can
            // trail the real click by the full configured response time.
            pressing && (!self.desktop_overlay || pushing),
        );
        let travel = vec2(sampled.x, sampled.y / GROUND_Y) / scale;
        let front = forward(self.yaw);
        let frozen =
            self.wake > 0. || self.fall > 0. || self.purr > 0. || self.roll.active || planted;
        let stay = frozen && !strike && !pushing;
        let old = g.gap;
        // Rotate the actual pointer-to-body vector in the desk plane.
        // The torso and all four feet orbit the same stationary mouse.
        if (strike || pressing) && self.clear_spot.is_none()
            || self.since_travel == 0.
            || pushing
            || self.roll.active && !self.desktop_overlay
            || self.fall > 0.
            || self.loading
            || self.purr > 0.
        {
            g.pivoted = false;
            g.idle = None;
        }
        let offset = vec2(self.follow_offset.x, self.follow_offset.y / GROUND_Y) / scale;
        if let Some(route) = &mut g.idle {
            if route.settled || stay || !self.returning_home {
                g.gap = old + travel;
            } else {
                g.gap = route.advance(dt, self.yaw) - offset;
            }
        } else if self.recovery.pivoting
            && !contact
            && !stay
            && (!self.at_destination || self.pouncing)
        {
            let (sin, cos) = self.recovery.yaw_step.sin_cos();
            let v = old + travel;
            g.gap = vec2(cos * v.x + sin * v.y, cos * v.y - sin * v.x);
            g.pivoted = true;
        } else if g.pivoted && !stay && !self.at_destination {
            g.gap = old + travel;
        } else if stay {
            // Reorienting in a stretch, spin or roll should not orbit a
            // pinned nose. Small hand tremors move only the marker.
            g.gap = if self.roll.wake_age.is_some() {
                vec2(0., -REACH)
            } else if self.roll.active {
                // Move the ball behind its direction of travel. At a corner
                // spend only part of this step on changing the offset, so
                // the rotation and the visible displacement stay in sync.
                let target = travel.normalize_or_zero() * REACH * (1. - self.center_weight);
                let turn = (target - old) * (1. - (-20. * dt).exp());
                old + limit(turn, travel.length() * 0.66)
            } else if self.fall > 0. || self.purr > 0. {
                old
            } else {
                limit(old + travel, REACH + 30.)
            };
        } else {
            let mut desired = if strike {
                self.strike_aim.map(forward).unwrap_or(front)
            } else {
                front
            } * reach;
            // Keep the mark beside the planted forepaws, including the
            // two lower corners where a forward step would hit the edge.
            if side > 0. {
                desired = desired.lerp(vec2(0.45 * REACH * self.edge.x.signum(), 0.), side);
            }
            // A long horizontal pounce plants the hindquarters behind the
            // paw until impact. Take up the gap through the same spring
            // on recovery, even when the user keeps the button down.
            if strike && self.strike_aim.is_some() && g.leap != 0. {
                // An already queued press finishes the same stride. Do
                // not begin a second pounce when the paw finally moves.
                let phase = if g.rush.lateral {
                    g.rush.elapsed * 2.45
                } else {
                    self.tap.max(self.press_time / SINGLE_S)
                };
                desired.x += g.leap * curve(0.95, 0.68, phase);
            }
            // When walking to an offset, the destination includes the
            // normal paw reach. Rotating must not move the body around it.
            if !strike && !contact && !pushing {
                desired *= 1. - self.center_weight;
            }
            let residual = desired - old;
            let rate = if strike {
                44.
            } else if pushing {
                23.
            } else {
                14.
            };
            let max = if strike {
                850.
            } else if self.since_travel > self.settings.return_delay + g.sparse {
                190.
            } else {
                150. + 95. * curve(90., 430., self.speed)
            };
            let mut shift = limit(residual * (1. - (-rate * dt).exp()), max * dt);
            if strike && self.fresh_press && self.strike_aim.is_some() {
                // Spend part of the actual input displacement on aligning
                // the supporting feet. At rest, keep the usual spring.
                let available = 0.8 * travel.dot(residual.normalize_or_zero());
                if available > shift.length() {
                    shift = limit(residual, available);
                }
            }
            // Avoid pushing the body backwards during a reversal. With
            // sparse one-pixel ticks, let the turn finish between samples
            // instead of blocking and releasing on each tick.
            let progress = shift.dot(travel.normalize_or_zero());
            let permitted = travel.length() * 0.92;
            if progress > permitted && self.since_travel < 0.07 && travel.length() > 0.001 {
                shift -= travel.normalize_or_zero()
                    * (progress - permitted)
                    * curve(240., 65., self.speed)
                    * curve(15., 45., self.speed);
            }
            if reserve > 0. && (!strike || self.fresh_press) {
                let sign = g.leap.signum();
                let lag = -sign * g.chase.offset(0, 0).0 as f32 / scale;
                let target = sign * (REACH + g.leap.abs() - lag.max(0.)).max(0.);
                let budget = travel.x.abs().max(shift.x.abs());
                shift.x += reserve * ((target - old.x).clamp(-budget, budget) - shift.x);
            }
            g.gap = old + shift;
            // Keep a sleeping animal stationary through ±1 px input jitter.
            if self.since_travel > 0.20
                && !contact
                && !strike
                && !pushing
                && self.turn.abs() < 0.15
                && residual.length() < 9.
                && self.rest_delta.length_squared() > 0.
            {
                g.gap = old + travel;
            }
        }
        g.step = travel + old - g.gap;
        g.frame_span += g.step.length();
        g.velocity = g
            .velocity
            .lerp(limit(g.step / dt, 4500.), 1. - (-28. * dt).exp());
        let local = left(self.yaw).dot(g.gap);
        let gaze = (local / REACH).clamp(-0.75, 0.75);
        follow(&mut g.gaze, gaze, 19., dt);
        follow(&mut g.sweep, self.turn, 3.5, dt);
    }

    pub(super) fn turn_center(&self) -> Vec2 {
        let f = forward(self.yaw);
        let l = left(self.yaw);
        let v = if self.ground.idle.is_some() {
            let offset =
                vec2(self.follow_offset.x, self.follow_offset.y / GROUND_Y) / self.pixels_per_unit;
            limit((self.ground.gap + offset) / self.cursor_zoom, 50.)
        } else {
            self.ground.gap / self.cursor_zoom
        };
        vec2(v.dot(l), v.dot(f))
    }

    pub(crate) fn paw_target(&self) -> pose::Vec3 {
        let gap = self.ground.gap;
        vec3(gap.dot(left(self.yaw)), 0., gap.dot(forward(self.yaw)))
    }

    pub(super) fn shuffle_amount(&self, moving: f32) -> f32 {
        let planted = self.resting_on_ground();
        let quiet = self.tap >= 1.
            && self.roll.tuck < 0.05
            && self.purr == 0.
            && self.fall == 0.
            && self.wake == 0.
            && !self.dragging
            && !self.loading
            && !planted;
        if !self.settings.walk || !quiet || self.recovery.collecting() {
            return 0.;
        }
        if self.recovery.gentle {
            return 1.;
        }
        let g = &self.ground;
        let pivot = curve(0.35, 3.8, self.turn.abs()) * curve(330., 125., self.speed);
        // A quick diagonal reversal can stay lateral after the turn ends.
        // Give the supporting pair full contact until the path straightens.
        let side =
            curve(12., 60., g.velocity.dot(left(self.yaw)).abs()) * curve(340., 235., self.speed);
        // On a slow arc lateral speed alone misses the rotation of the paws.
        let arc = curve(0.13, 0.26, g.sweep.abs()) * curve(40., 24., self.speed);
        let back = if g.backing || g.committed {
            curve(0., 6., g.reverse)
        } else {
            0.
        };
        // At walking speed take over the last foothold while the chase
        // catches up. A gallop still needs its full braking stride.
        let brake = curve(0.035, 0.085, self.since_travel)
            * curve(18., 42., self.speed)
            * curve(145., 90., self.speed);
        (1. - moving)
            .max(pivot)
            .max(side)
            .max(back)
            .max(brake)
            .max(arc)
    }

    pub(super) fn shuffle(&mut self, dt: f32, weight: f32, p: &mut Pose) {
        // Fade a full gallop into paired steps over 48 ms. A one-tick
        // reversal must not pull an extended leg to a new pose in one frame.
        let weight = weight.min(self.ground.shuffle_weight + dt * (65. - self.run * 44.));
        self.set_footholds(dt, weight, p);
        let g = &mut self.ground;
        // In a delayed reversal the torso slows down while the pointer
        // is already racing the other way. Let the supporting pair carry
        // the body through the pivot. Keep horizontal leg travel intact.
        g.brace = if g.committed && self.run > 0.65 {
            curve(0.35, 0.95, g.shuffle_weight)
                * curve(1500., 550., g.step.length() / dt)
                * curve(500., 840., self.speed / self.pixels_per_unit)
        } else {
            0.
        };
        if !self.recovery.collecting() && !self.recovery.pivoting {
            self.extend_gallop(dt, p);
        }
    }

    // A contact constraint belongs after the springs: the spring is still
    // moving on the first frame after an abrupt stop. Feed the next spring
    // step its uncorrected pose, and the gait matcher the displayed pose.
    pub(super) fn integrate_body(
        &mut self,
        p: &Pose,
        haste: f32,
        dt: f32,
        footholds: [pose::Vec3; 4],
    ) {
        let free = self.settings.walk
            && !self.resting_on_ground()
            && !self.loading
            && self.roll.tuck < 0.05
            && self.wake == 0.
            && self.purr == 0.
            && self.fall == 0.
            && !self.dragging
            && !self.recovery.collecting()
            && self.tap >= 1.;
        let held = self.holding_aside()
            || self.dragging && self.push.braced() && self.tap >= 1. && self.settings.drag_reach > 0.;
        let g = &mut self.ground;
        if let Some(spring) = g.spring_paws.take() {
            self.body.pose.paws = spring;
        }
        let previous = self.body.pose.paws;
        self.body.toward(p, haste, dt);
        let landing =
            self.recovery.collecting() && self.drag_rebound == 0. && self.drag_mix < 0.001;
        if landing || held || self.recovery.pivoting {
            // The recovery starts at the displayed, already corrected
            // paw positions. Do not add a leftover walking offset twice.
            g.support = Default::default();
            g.landing_time = 0.;
            // A grip only plants the rear pair here. Keep edge reaches
            // and other independent paw gestures on their own springs.
            self.body.plant(
                p,
                std::array::from_fn(|i| {
                    if held {
                        i >= 2
                    } else {
                        p.paws[i] == footholds[i]
                    }
                }),
            );
            return;
        }
        // The shuffle planner has already eased the swing. Do not apply
        // this extra pull to paws that a click or another pose has taken.
        if g.shuffle_weight > 0. {
            let contact = g.shuffle_weight * (1. - (-88. * dt).exp());
            for (i, paw) in self.body.pose.paws.iter_mut().enumerate() {
                if p.paws[i] == footholds[i] {
                    *paw = paw.lerp(footholds[i], contact);
                    if g.committed && self.run > 0.65 && g.brace > 0. {
                        // The gallop target can sweep from one end of the
                        // stride to the other in one update. Limit the extra
                        // pull while bracing and keep the spring continuous.
                        let span = 1120. * dt;
                        paw.z = paw.z.clamp(previous[i].z - span, previous[i].z + span);
                    }
                }
            }
        }
        let l = left(self.yaw);
        let f = forward(self.yaw);
        // A fast launch or pivot can leave all feet above the desk.
        // Blend into a landing stride as the body straightens out.
        let launching = self.running && self.run < 0.97 && g.step.length() > 1050. * dt;
        g.landing_time = if (g.committed || launching) && self.run > 0.65 {
            0.24
        } else {
            (g.landing_time - dt).max(0.)
        };
        let straight = self.running && !g.committed && self.since_travel <= dt;
        let landing = curve(0., 0.07, g.landing_time)
            * curve(900., 1450., g.step.length() / dt)
            * curve(0.85, 0.98, g.step.normalize_or_zero().dot(f))
            * if launching {
                curve(0.35, 0.85, self.run)
            } else {
                curve(0.72, 0.97, self.run)
            }
            * curve(0.045, 0., self.since_travel);
        g.spring_paws = Some(self.body.pose.paws);
        for (i, paw) in self.body.pose.paws.iter_mut().enumerate() {
            let c = &mut g.support[i];
            let raw = vec2(paw.x, paw.z);
            let side = if i % 2 == 0 { 1. } else { -1. };
            let z = if i < 2 { 17. } else { -17. };
            let x = raw.x * side;
            // The first paw of each rotary pair rolls back under the
            // body. The trailing paw lands slightly ahead of the joint.
            // Avoid prolonging a loaded contact into the next swing.
            let trailing = matches!(i, 0 | 3);
            let closing = paw.y <= previous[i].y;
            if landing > 0.
                && free
                && p.paws[i] == footholds[i]
                && (trailing || c.at.is_none() || closing)
            {
                let reach = raw.y - z;
                let arc = if trailing {
                    (reach - 4.5).powi(2) / 52.
                } else {
                    // A very fast pass may carry the body beyond the pad
                    // between samples. Ease the load off an existing contact.
                    let load = if c.at.is_none() {
                        1.
                    } else {
                        curve(4200., 2600., g.step.length() / dt)
                    };
                    let roll = ((reach + 3.).powi(2) / 50.).min(paw.y);
                    paw.y + load * (roll - paw.y)
                };
                let weight = curve(2.5, 1., paw.y) * curve(17., 9., reach.abs());
                paw.y += landing * weight * (arc - paw.y).clamp(-2., 1.);
            }
            // The first running stride still contains a short walking swing.
            // Keep a toe beyond its roll arc clear until it can bear weight.
            // Include the shift retained from the preceding stance.
            if straight && launching && self.run > 0.65 && free && p.paws[i] == footholds[i] {
                let reach = raw.y + c.shift.y - z;
                let roll = if trailing {
                    (reach - 4.5).powi(2) / 52.
                } else {
                    (reach + 3.).powi(2) / 50.
                };
                let weight =
                    curve(0.97, 0.65, self.run) * curve(1050., 1780., g.step.length() / dt);
                // A coarse input sample may cover most of the 44.8-unit
                // stride. Avoid masking a touchdown between visible frames.
                let factor = curve(44.8, 22.4, g.frame_span - g.step.length());
                paw.y += factor * weight * (roll.min(1.) - paw.y).max(0.);
            }
            let low = free && paw.y <= 0.52 && p.paws[i] == footholds[i];
            // At a sprint there may be less than one frame of support.
            // Remember that position even then, so braking can use it.
            let reachable =
                g.step.length() < (1050. + curve(0., 0.03, self.since_travel) * 900.) * dt;
            // Only the unused part of the paw travel budget can help a pad
            // hold its position as the short walking swing becomes a gallop.
            let allowance = |last: Vec2| {
                let swing = raw + c.shift - vec2(last.dot(l), last.dot(f));
                (1120. * dt - swing.length()).max(0.)
            };
            // Test the last *visible* support once, before any hidden
            // substeps. Beyond the sprint correction range, a residual
            // faster than the full 865-unit/s stance sweep cannot be held.
            let overrun = |residual: f32| {
                straight
                    && g.frame_span <= g.step.length()
                    && (residual > 24. || (g.step.length() > 1780. * dt && residual > 865. * dt))
            };
            if low
                && reachable
                && c.lift == 0.
                && let Some(last) = c.at
            {
                // Subtract real torso travel (including the chase spring
                // and changing gap), then undo this frame's rotation.
                let at = last - g.step;
                let expected = vec2(at.dot(l), at.dot(f));
                c.shift = limit(expected - raw, 28.);
                // Release an extended leg on a low arc before the feet
                // cross. At rest, finish a large residual with a small step.
                let strain = expected.x * side;
                if !(3.0..=19.).contains(&strain)
                    || (expected.y - z).abs() > 23.
                    || c.shift.length() > 24.
                    || (self.since_travel > 0.32
                        && g.velocity.length() < 3.
                        && c.shift.length() > 4.)
                {
                    c.lift = 0.001;
                }
            } else if free
                && p.paws[i] == footholds[i]
                && !reachable
                && c.lift == 0.
                && self.since_travel <= dt
                && let Some(last) = c.at
                && {
                    let residual = (l * (paw.x + c.shift.x) + f * (paw.z + c.shift.y) + g.step
                        - last)
                        .length();
                    (self.run < 0.65 && residual > 300. * dt) || (!low && overrun(residual))
                }
            {
                // A pad that starts to rise can come back down within one
                // displayed frame. Complete the normal release arc from the
                // last loaded position instead of planting again mid-stride.
                if !low {
                    let at = last - g.step;
                    let error = vec2(at.dot(l), at.dot(f)) - raw - c.shift;
                    c.shift +=
                        limit(error, allowance(last)) * curve(1780., 1350., g.step.length() / dt);
                }
                c.lift = 0.001;
            } else if low
                && c.lift == 0.
                && (g.landing_time > 0. || straight)
                && self.run > 0.65
                && let Some(last) = c.at
            {
                // At sprint speed the stride already cancels most of the
                // ground travel. Absorb only the residual slip that a loaded
                // paw can cover before it releases, without stretching the leg.
                let at = last - g.step;
                let error = vec2(at.dot(l), at.dot(f)) - raw - c.shift;
                let load = curve(1780., 1350., g.step.length() / dt);
                let mut correction =
                    limit(error, 300. * dt) * curve(12., 4., error.length()) * load;
                if straight && launching {
                    let hold = limit(error, allowance(last))
                        * curve(24., 12., error.length())
                        * curve(23., 12., (at.dot(f) - z).abs());
                    if hold.length_squared() > correction.length_squared() {
                        correction = hold;
                    }
                }
                c.shift += correction;
                if overrun((error - correction).length())
                    || (straight && (c.shift.length() > 24. || (raw.y + c.shift.y - z).abs() > 23.))
                {
                    c.lift = 0.001;
                }
            } else {
                let rate = if self.tap < 1. { 86. } else { 22. };
                c.shift *= (-dt * rate).exp();
                if c.shift.length_squared() < 0.000001 {
                    c.shift = Vec2::ZERO;
                }
            }
            if !free {
                c.lift = 0.;
            }
            if c.lift > 0. {
                c.lift = (c.lift + dt / 0.084).min(1.);
                let height = 2.2 + 2.4 * curve(0.20, 0.08, self.since_travel);
                paw.y = paw.y.max((PI * c.lift).sin() * height);
                if c.lift >= 1. {
                    c.lift = 0.;
                }
            }
            // Respect the joint limits without clamping a scripted pose.
            c.shift.x = ((x + c.shift.x * side).clamp(2.5_f32.min(x), 20_f32.max(x)) - x) * side;
            c.shift.y =
                (raw.y + c.shift.y).clamp((z - 27_f32).min(raw.y), (z + 27_f32).max(raw.y)) - raw.y;
            paw.x += c.shift.x;
            paw.z += c.shift.y;
            c.at = if low && c.lift == 0. {
                Some(l * paw.x + f * paw.z)
            } else {
                None
            };
        }
    }

    // The longest gallop covers 44.8 units during 27% of a cycle.
    // At 5.2 Hz it can support roughly 865 units/s. Beyond that speed
    // leave the ground earlier instead of spinning the legs faster.
    fn extend_gallop(&self, dt: f32, p: &mut Pose) {
        // On a reversal the filtered velocity briefly crosses zero even
        // while the body is still travelling at full speed.
        let speed = self
            .ground
            .velocity
            .length()
            .max(self.ground.step.length() / dt)
            .max(self.speed / self.pixels_per_unit * curve(0.1, 0.035, self.since_travel));
        let amount = curve(865., 1480., speed) * curve(0.35, 0.85, self.run);
        let suspension = amount * (1. - self.ground.brace);
        if amount <= 0.
            || !self.settings.run
            || self.tap < 1.
            || self.dragging
            || self.roll.active
            || self.wake > 0.
            || self.purr > 0.
            || self.fall > 0.
            || self.loading
            || self.needs_clearance()
            || self.resting_on_ground()
        {
            return;
        }
        let phase = self.gallop_phase;
        let direction = self.ground.step.normalize_or_zero();
        let alignment = direction
            .dot(forward(self.yaw))
            .min(direction.dot(forward(self.aim)));
        let coast = curve(0., 0.033, self.since_travel).max(curve(0.94, 0.40, alignment));
        let air = (TAU * (phase - 0.17)).sin().powi(2);
        let rise = suspension * (4. * air + coast * 3.);
        p.head.y += 0.65 * rise;
        p.chest.y += rise;
        p.pelvis.y += rise;
        p.shadow_alpha *= 1. - 0.032 * rise;
        p.shadow_scale *= 1. - 0.018 * rise;
        // Use the same paw order and touchdown phases as pose::gallop.
        // Allow at least 23 ms for the foot spring to settle into stance.
        let contact = (22.4 * 5.2 / speed).max(0.032);
        let stance = contact.max(0.0595);
        for (i, offset) in [0.51, 0.43, 0., 0.07].into_iter().enumerate() {
            let delta = (phase - offset - 0.135 + 0.5).rem_euclid(1.) - 0.5;
            let distance = delta.abs();
            let arc = curve(stance, stance + 0.09, distance);
            let z = if i < 2 { 17. } else { -17. };
            let extension = -22.4 * (FRAC_PI_2 * (delta / contact).clamp(-1., 1.)).sin();
            let paw = &mut p.paws[i];
            paw.z += amount * curve(0.24, 0.14, distance) * (z + extension - paw.z);
            paw.y += suspension * (4.5 * arc + 3. * coast);
        }
    }

    /// Swing two diagonal pairs in alternation. An airborne paw heads for
    /// a predicted foothold. A planted paw retains its ground coordinate.
    fn set_footholds(&mut self, dt: f32, weight: f32, p: &mut Pose) {
        let g = &mut self.ground;
        if weight < 0.05 {
            g.planted = false;
            g.shuffle_weight = 0.;
            return;
        }
        let f = forward(self.yaw);
        let l = left(self.yaw);
        let ideal = pose::stand().paws.map(|foot| f * foot.z + l * foot.x);
        g.shuffle_weight = weight;
        if !g.planted {
            g.last_pair = None;
            let old = self.yaw - self.turn * dt;
            g.feet = self.body.pose.paws.map(|paw| Foot {
                at: forward(old) * paw.z + left(old) * paw.x,
                ..Default::default()
            });
            g.planted = true;
        }
        let mut airborne = false;
        let underway = self.turn.abs() > 0.35 || g.velocity.length() > 4.;
        // The outside paw travels farther than the center during a turn.
        // Lead the next transfer before it reaches the leg's limit.
        let speed = g.velocity.length().max(g.step.length() / dt) + self.turn.abs() * 18.;
        let period = if self.recovery.gentle {
            (22. / speed.max(1.)).clamp(0.19, 0.274)
        } else if underway {
            (13. / speed).clamp(0.046, 0.106)
        } else {
            0.128
        };
        for (i, foot) in g.feet.iter_mut().enumerate() {
            foot.at -= g.step;
            if foot.flight > 0. {
                foot.from -= g.step;
                foot.flight += dt / period;
                // Aim just past touchdown so the body can pass over the
                // supporting foot. Recalculate in flight during a sharp turn.
                let v = g.velocity + vec2(ideal[i].y, -ideal[i].x) * self.turn;
                let ahead = (1.42 - foot.flight.min(1.)) * period;
                let to = ideal[i] + limit(v * ahead, 20.);
                if foot.flight >= 1. {
                    foot.flight = 0.;
                    foot.at = to;
                } else {
                    foot.at = foot.from.lerp(to, curve(0., 1., foot.flight));
                    airborne = true;
                }
            }
        }
        if !airborne {
            // Start the whole diagonal on one clock. If partners take off
            // separately they can keep each other airborne through an
            // entire U-turn, leaving the opposite pair stuck on the floor.
            let need = [0, 1, 2, 3].map(|i| (ideal[i] - g.feet[i].at).length());
            let reach = [need[0].max(need[3]), need[1].max(need[2])];
            let threshold = if underway {
                6.5 - 3. * curve(60., 200., speed)
            } else {
                2.4
            };
            let pair = match g.last_pair {
                Some(k) if reach[1 - k] >= threshold => 1 - k,
                _ => usize::from(reach[1] > reach[0]),
            };
            if reach[pair] >= threshold {
                g.last_pair = Some(pair);
                for i in [pair, 3 - pair] {
                    let foot = &mut g.feet[i];
                    foot.flight = 0.001;
                    foot.from = foot.at;
                }
            }
        }
        let stepping = self.recovery.gentle && !g.backing;
        let height = if stepping {
            7.4
        } else if self.since_travel > 0.20 {
            2.3
        } else {
            5.6
        };
        let targets = std::array::from_fn::<_, 4, _>(|i| {
            let foot = g.feet[i];
            let at = ideal[i] + limit(foot.at - ideal[i], 15.);
            let lift = height * (PI * foot.flight).sin();
            let cross = if stepping {
                self.turn.signum() * lift * if i < 2 { 0.68 } else { -0.54 }
            } else {
                0.
            };
            vec3(at.dot(l) + cross, lift, at.dot(f))
        });
        // Between a shuffle and a regular stride, keep the closest low
        // foot as support. Reposition the remaining paws on a small arc.
        let support = |i: usize| {
            let d = targets[i] - p.paws[i];
            p.paws[i].y + d.y * weight + 0.06 * d.x.hypot(d.z)
        };
        let pivot = (0..4)
            .min_by(|&a, &b| support(a).total_cmp(&support(b)))
            .unwrap();
        for (i, next) in targets.into_iter().enumerate() {
            let travel = p.paws[i] - next;
            let reach = travel.x.hypot(travel.z);
            let replant = curve(1.8, 9., reach) * 4. * weight * (1. - weight);
            p.paws[i] = p.paws[i].lerp(next, weight);
            let release = if i == pivot {
                curve(4., 9., reach) * curve(50., 90., self.speed)
            } else {
                1.
            };
            p.paws[i].y += replant * 4.5 * release;
            p.paw_curl[i] += (0.08 * next.y - p.paw_curl[i]) * weight;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprint_contacts_survive_a_stop_or_reversal_at_different_delays() {
        for speed in [1500, 2400, 3600] {
            let [braking, ..] = support_drift(speed, 0);
            assert!(braking < 6., "{speed} px/s, braking drift {braking}");
        }
        for hz in [60, 120, 144] {
            for delay in [0, 32, 64, 140] {
                for speed in [1500, 2400, 3600] {
                    for reverse in [false, true] {
                        check_sprint(hz, delay, speed, reverse);
                    }
                }
            }
        }
    }

    fn check_sprint(hz: i32, delay: u32, speed: i32, reverse: bool) {
        let dt = 1. / hz as f32;
        let mut m = Motion::new();
        m.set_scale(0.8);
        m.settings.follow_ms = delay;
        let mut x = 0;
        let mut anchors = [None::<Vec2>; 4];
        let mut contacts = 0;
        let mut landed = false;
        let mut worst = 0.0_f32;
        let stop = if reverse { hz / 3 } else { 0 };
        for tick in 1..=4 * hz {
            let distance = tick * speed / hz - (tick - 1) * speed / hz;
            let t = tick - 3 * hz;
            let dx = if t <= 0 {
                distance
            } else if t <= stop {
                -distance
            } else {
                0
            };
            x += dx;
            let (pose, yaw, _) = m.advance(dt, dx as f32, 0., 0, 0);
            let grounded = pose.paws.iter().any(|v| v.y.abs() < 0.35);
            if t <= 0 {
                contacts += i32::from(t > -hz && grounded);
                continue;
            }
            if t > stop && t - stop <= hz / 5 {
                landed |= grounded;
            }
            // Use the displayed follower position, including integer
            // rounding, so this works even with multiple substeps.
            let (cx, cy) = m.chased(x, 0);
            for (anchor, paw) in anchors.iter_mut().zip(pose.paws) {
                if paw.y.abs() >= 0.35 {
                    *anchor = None;
                    continue;
                }
                let v = forward(yaw) * paw.z + left(yaw) * paw.x - m.ground.gap;
                let pos = vec2(cx as f32, cy as f32)
                    + 0.8 * vec2(v.x, v.y * GROUND_Y - paw.y * 0.92718387);
                let slip = (*anchor.get_or_insert(pos) - pos).length();
                worst = worst.max(slip);
            }
        }
        assert!(
            contacts >= 4 && landed && worst < if reverse { 12. } else { 6. },
            "{hz} Hz, {delay} ms, {speed} px/s, reverse={reverse}, {contacts} contacts, landed={landed}, drift={worst}"
        );
    }

    // Measure the final sprung paws in screen pixels, not the planner's
    // ideal footholds. At 120 Hz one advance is one ground integration.
    fn support_drift(before: i32, after: i32) -> [f32; 3] {
        const HZ: i32 = 120;
        const DT: f32 = 1. / HZ as f32;
        const SCALE: f32 = 0.8;
        let mut m = Motion::new();
        m.set_scale(SCALE);
        for i in 1..=3 * HZ {
            let dx = i * before / HZ - (i - 1) * before / HZ;
            m.advance(DT, dx as f32, 0., 0, 0);
        }
        let mut center = Vec2::ZERO;
        let mut anchors = [None::<Vec2>; 4];
        let mut worst = [0.0_f32; 3];
        for i in 1..=6 * HZ {
            let x = i * after / HZ;
            let dx = x - (i - 1) * after / HZ;
            let (pose, yaw, _) = m.advance(DT, dx as f32, 0., 0, 0);
            center += m.ground.step;
            // Isolate the retreat, turn and resumed walk, or the brake,
            // corrective steps and eventual move into the sitting pose.
            let stage = if after < 0 {
                usize::from(x <= -18) + usize::from(i >= 18 * HZ / -after + HZ)
            } else if after == 0 {
                usize::from(i >= HZ / 4) + usize::from(i >= 7 * HZ / 4)
            } else {
                0
            };
            for (anchor, paw) in anchors.iter_mut().zip(pose.paws) {
                if paw.y.abs() >= 0.35 {
                    *anchor = None;
                    continue;
                }
                let p = center + forward(yaw) * paw.z + left(yaw) * paw.x;
                let screen = vec2(p.x, p.y * GROUND_Y - paw.y * 0.92718387) * SCALE;
                let slip = screen - *anchor.get_or_insert(screen);
                worst[stage] = worst[stage].max(slip.length());
            }
        }
        worst
    }

    #[test]
    fn support_follows_sparse_pixels_and_changes_pairs_during_a_u_turn() {
        for speed in [3, 6, 15, 30, 60] {
            let [steady, ..] = support_drift(speed, speed);
            assert!(steady < 2., "{speed} px/s, steady drift {steady}");
        }
        for speed in [6, 15, 48, 120] {
            let drift @ [retreat, turn, resumed] = support_drift(60, -speed);
            assert!(
                retreat < 2.5 && turn < 6.5 && resumed < 4.5,
                "-{speed} px/s, drift {drift:?}"
            );
        }
    }

    #[test]
    fn hard_stop_finishes_the_last_stride_before_corrective_steps() {
        for speed in [60, 240, 720] {
            let drift @ [braking, settling, sitting] = support_drift(speed, 0);
            assert!(
                braking < 4.5 && settling < 5. && sitting < 1.,
                "{speed} px/s, drift {drift:?}"
            );
        }
    }

    fn moving_right(hz: usize) -> Motion {
        let mut m = Motion::new();
        let dt = 1. / hz as f32;
        for _ in 0..hz * 2 {
            m.advance(dt, 60. * dt, 0., 0, 0);
        }
        assert!((m.yaw - FRAC_PI_2).abs() < 0.01);
        m
    }

    #[test]
    fn a_rush_uses_the_jump_clock_for_a_queued_strike() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for dpi in [96, 144, 192] {
                let k = dpi as f32 / 96.;
                for side in [-1., 1.] {
                    for rate in [0.75, 1., 1.5] {
                        let mut m = Motion::new();
                        m.settings.dash = true;
                        m.set_dpi(dpi);
                        m.set_scale(0.8 * k);
                        m.settings.dash_speed = rate;
                        let mut hits = vec![];
                        let delay = hz / 30;
                        for frame in 0..hz {
                            let old = m.effects.impact;
                            m.advance(
                                dt,
                                if frame == 0 { side * 713. * k } else { 0. },
                                0.,
                                u8::from(frame == delay),
                                0,
                            );
                            if frame == delay {
                                assert!(m.ground.rush.active() && m.tap >= 1.);
                                assert_eq!(m.pending.front().map(|press| press.source), Some(1));
                            }
                            if m.effects.impact > old {
                                hits.push((frame + 1) as f32 * dt);
                            }
                        }
                        assert_eq!(hits.len(), 1);
                        let predicted = 0.168 + 0.262 / rate;
                        assert!(
                            (hits[0] - predicted).abs() < dt + 0.026,
                            "{hz} Hz, speed {rate}, {hits:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_rush_yields_to_continuous_input_and_keeps_drag_and_text_immediate() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for mode in 0..8 {
                let mut m = Motion::new();
                m.settings.dash = true;
                m.set_scale(0.8);
                match mode {
                    0 => m.settings.dash = false,
                    1 => m.settings.dash_min = 1100.,
                    2 => m.settings.follow_ms = 0,
                    3 => m.context(true, false, 0, 0., 0.),
                    4 => {
                        m.advance(dt, 8., 0., 0, 0);
                    }
                    _ => {}
                }
                m.advance(dt, 700., 0., 1, 0);
                if mode < 5 {
                    assert!(!m.ground.rush.active() && m.tap < 1., "mode {mode}");
                    continue;
                }
                assert!(m.ground.rush.active());
                match mode {
                    5 => {
                        m.advance(dt, 25., 0., 1, 0);
                        assert!(m.is_dragging());
                        assert!(m.pending.is_empty());
                    }
                    6 => {
                        m.advance(dt, 0., 0., 0, 120);
                        assert!(m.roll.active && m.pending.is_empty());
                    }
                    _ => {
                        let mut cfg = m.settings.clone();
                        cfg.dash = false;
                        m.apply_settings(cfg);
                        m.advance(dt, 0., 0., 0, 0);
                        assert!(m.tap < 1. && m.pending.is_empty());
                    }
                }
                assert!(!m.ground.rush.active());
            }
        }
    }

    #[test]
    fn a_late_press_takes_up_the_jump_without_overshoot_or_a_second_reach() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for dx in [-713., 197.] {
                let mut m = Motion::new();
                m.settings.dash = true;
                m.set_scale(0.8);
                let delay = hz / 30;
                let mut previous = None::<f32>;
                for i in 0..hz {
                    m.advance(
                        dt,
                        if i == 0 { dx } else { 0. },
                        0.,
                        u8::from(i >= delay),
                        0,
                    );
                    let gap = (m.ground.gap.x * 0.8 - m.chased(0, 0).0 as f32) * dx.signum();
                    assert!((27.5..51.).contains(&gap), "{hz} Hz: {i} {gap}");
                    if i < hz / 4 {
                        assert!(gap > 42.);
                    }
                    if let Some(last) = previous {
                        assert!((last - gap).abs() < 320. * dt + 1.);
                    }
                    if i > hz / 2 {
                        assert!((gap - REACH * 0.8).abs() < 0.5);
                    }
                    previous = Some(gap);
                }
                assert!(m.held_anchor);
            }
        }
    }

    #[test]
    fn interrupted_forward_landings_do_not_resume_a_delayed_step() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for action in 0..7 {
                let mut m = Motion::new();
                m.set_scale(0.8);
                m.rest = 45.;
                m.advance(dt, 0., 0., 0, 0);
                if action == 5 {
                    m.settings.follow_ms = 0;
                }
                if action == 6 {
                    m.settings.reposition = false;
                }
                m.advance(dt, -186., 522., 0, 0);
                if action >= 5 {
                    assert_eq!(m.ground.approach, Vec2::ZERO);
                    continue;
                }
                for _ in 1..hz / 6 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                let (x, y) = m.chased(0, 0);
                assert!(
                    (8..=14).contains(&x) && (-35..=-27).contains(&y),
                    "{hz}: {x}, {y}"
                );
                match action {
                    0 => {
                        m.advance(dt, -8., 1., 0, 0);
                    }
                    1 => {
                        m.advance(dt, 0., 0., 1, 0);
                    }
                    2 => {
                        m.advance(dt, 0., 0., 0, 120);
                    }
                    3 => {
                        m.context(true, false, 0, 0., 0.);
                        m.advance(dt, 0., 0., 0, 0);
                    }
                    _ => m.reset_chase(),
                }
                m.context(false, false, 0, 0., 0.);
                for _ in 0..hz / 3 {
                    assert_eq!(m.ground.approach, Vec2::ZERO);
                    m.advance(dt, 0., 0., 0, 0);
                }
            }
        }
    }

    #[test]
    fn wake_vertical_moves_and_continuous_travel_do_not_reserve_a_jump() {
        let mut m = Motion::new();
        m.settings.dash = true;
        let dt = 1. / 120.;
        for _ in 0..120 {
            m.advance(dt, 1., 0., 0, 0);
        }
        m.advance(dt, 197., 0., 1, 0);
        assert_eq!(m.ground.leap, 0.);
        for _ in 0..120 {
            m.advance(dt, 0., 0., 0, 0);
        }
        m.advance(dt, 0., 356., 1, 0);
        assert_eq!(m.ground.leap, 0.);
        for _ in 0..120 * 45 {
            m.advance(dt, 0., 0., 0, 0);
        }
        assert!(m.effects.sleep > 0.99);
        m.advance(dt, 239., -29., 1, 0);
        assert_eq!(m.ground.leap, 0.);
    }

    #[test]
    fn reverse_starts_with_a_backward_footfall_then_commits_to_one_arc() {
        for hz in [30, 60, 120, 144, 240] {
            let mut m = moving_right(hz);
            let dt = 1. / hz as f32;
            let start = m.yaw;
            let mut travel = 0.;
            let mut planted = 0;
            let mut negative_stride = 0.;
            let mut distance = 0.;
            let mut previous = m.ground.gap;
            for i in 0..hz * 3 {
                let yaw = m.yaw;
                let stride = m.stride;
                let dx = -48. * dt;
                let (pose, _, _) = m.advance(dt, dx, 0., 0, 0);
                distance -= dx;
                travel += wrap(m.yaw - yaw).abs();
                // A turn cannot fling the cat across the marker.
                assert!((m.ground.gap - previous).length() < 250. * dt + 0.01);
                previous = m.ground.gap;
                if distance < 17.95 {
                    assert!(m.ground.backing);
                    assert!(wrap(m.yaw - start).abs() < 0.04);
                    if i > hz / 8 {
                        let change = (m.stride - stride + 0.5).rem_euclid(1.) - 0.5;
                        negative_stride += change;
                        if pose.paws.iter().any(|v| v.y > 1.) {
                            planted += 1;
                        }
                    }
                }
            }
            assert!(
                planted > 0 && negative_stride < -0.12,
                "{hz}: {planted} steps, change {negative_stride}"
            );
            assert!((travel - PI).abs() < 0.08 && (m.yaw + FRAC_PI_2).abs() < 0.01);
            assert!(m.ground.velocity.x < -45.);
        }
    }

    #[test]
    fn short_retreat_then_stopping_cannot_replay_the_reversal() {
        for hz in [30, 60, 120, 144] {
            let mut m = moving_right(hz);
            for _ in 0..hz / 4 {
                m.advance(1. / hz as f32, -56. / hz as f32, 0., 0, 0);
            }
            for _ in 0..hz * 3 {
                let (p, yaw, _) = m.advance(1. / hz as f32, 0., 0., 0, 0);
                assert!(yaw > 0.60 && yaw < 1.60, "{hz}: yaw={yaw}");
                assert!(p.paws.iter().all(|f| f.length() < 45.));
            }
            assert!((m.yaw - 0.65).abs() < 0.015);
        }
    }

    #[test]
    fn a_pixel_of_correction_after_retreat_does_not_replay_the_old_heading() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for trim in [vec2(1., 0.), vec2(0., 1.), vec2(0., -1.)] {
                let mut m = moving_right(hz);
                for i in 1..=hz / 4 {
                    let pixels = i * 56 / hz - (i - 1) * 56 / hz;
                    m.advance(dt, -(pixels as f32), 0., 0, 0);
                }
                assert!(m.ground.backing);
                m.advance(dt, trim.x, trim.y, 0, 0);
                assert!((m.aim - FRAC_PI_2).abs() < 0.01);
                for _ in 0..hz * 3 {
                    let prev = m.yaw;
                    m.advance(dt, 0., 0., 0, 0);
                    assert!(m.yaw >= 0.64 && m.yaw <= prev + 0.001);
                }
                assert!(!m.ground.backing && (m.yaw - 0.65).abs() < 0.01);
            }
        }
    }

    #[test]
    fn sparse_reverse_pixels_turn_once_at_the_threshold_and_then_settle() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for rate in [6, 7] {
                let mut m = moving_right(hz);
                let mut arc = 0.;
                for i in 1..=hz * 8 {
                    let distance = i * rate / hz;
                    let pixels = distance - (i - 1) * rate / hz;
                    let prev = m.yaw;
                    m.advance(dt, -(pixels as f32), 0., 0, 0);
                    arc += wrap(m.yaw - prev).abs();
                    if (3..18).contains(&distance) {
                        assert!(m.ground.backing && (m.yaw - FRAC_PI_2).abs() < 0.015);
                    }
                    if distance == 18 {
                        assert!(m.ground.committed && m.aim < -1.5, "{hz} Hz, {rate} px/s");
                    }
                }
                assert!((arc - PI).abs() < 0.04 && (m.yaw + FRAC_PI_2).abs() < 0.01);
                for _ in 0..hz * 3 {
                    let prev = m.yaw;
                    m.advance(dt, 0., 0., 0, 0);
                    assert!(m.yaw <= -0.64 && m.yaw >= prev - 0.001);
                }
                assert!((m.yaw + 0.65).abs() < 0.01);
                assert!(m.ground.feet.iter().all(|foot| foot.flight == 0.));
            }
        }
    }

    #[test]
    fn tiny_corrections_neither_add_retreat_distance_nor_erase_it() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut m = moving_right(hz);
            for _ in 0..17 {
                m.advance(dt, -1., 0., 0, 0);
                m.advance(dt, 1., 0., 0, 0);
                m.advance(dt, -1., 0., 0, 0);
                assert!(m.ground.backing && (m.yaw - FRAC_PI_2).abs() < 0.015);
            }
            m.advance(dt, -1., 0., 0, 0);
            assert!(m.ground.committed && m.aim < -1.5);
        }
    }

    #[test]
    fn a_settling_turn_lifts_steps_but_keeps_the_other_pair_on_the_ground() {
        let mut m = moving_right(120);
        let mut count = 0;
        for i in 0..360 {
            let prev = m.ground.feet;
            let (p, _, _) = m.advance(1. / 120., 0., 0., 0, 0);
            if i > 64 && i < 250 {
                let lift = m.ground.feet.iter().filter(|foot| foot.flight > 0.).count();
                if lift > 0 {
                    count += 1;
                }
                assert!(lift <= 2);
                for (a, b) in prev.iter().zip(m.ground.feet) {
                    if a.flight == 0. && b.flight == 0. {
                        assert!((a.at - b.at - m.ground.step).length() < 0.0001);
                    }
                }
            }
            if i > 310 {
                assert!(p.paws.iter().all(|v| v.y.abs() < 0.1));
            }
        }
        assert!(count > 8);
    }

    #[test]
    fn retreat_and_reposition_settings_are_independent() {
        let mut m = moving_right(120);
        m.settings.reverse_px = 35.;
        for _ in 0..60 {
            m.advance(1. / 120., -0.5, 0., 0, 0);
        }
        assert!(m.ground.backing);
        m.settings.backstep = false;
        for _ in 0..160 {
            m.advance(1. / 120., -0.5, 0., 0, 0);
        }
        assert!(!m.ground.backing && m.yaw < -1.5);
        m.settings.reposition = false;
        for _ in 0..270 {
            m.advance(1. / 120., 0., 0., 0, 0);
        }
        assert!(m.yaw < -1.5 && m.ground.gap.x < -35.);
    }

    #[test]
    fn mouse_jitter_does_not_drag_a_sleeping_body_or_pop_the_letters() {
        for hz in [30, 60, 120] {
            let mut m = Motion::new();
            m.rest = 45.;
            let mut x = 0;
            for i in 0..hz * 4 {
                let dx = if (i / (hz / 5)) % 2 == 0 {
                    1 - x
                } else {
                    -1 - x
                };
                x += dx;
                m.advance(1. / hz as f32, dx as f32, 0., 0, 0);
                let (cx, cy) = m.chased(x, 0);
                let (hx, hy) = m.hotspot(190);
                assert!((cx - hx as i32 + 95).abs() <= 1 && (cy - hy as i32 + 139).abs() <= 1);
                assert!(m.rest > 40. && m.wake == 0. && m.effects.sleep > 0.99);
            }
        }
    }
}
