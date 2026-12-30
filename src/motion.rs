// SPDX-License-Identifier: AGPL-3.0-only
//! Pointer motion and cat behaviour. Adapted from Mars-Sea/cat-cursor at
//! 0ab3c7d (cat.rs, cat/motion.rs, cat/events.rs). Modified 2026-12-27:
//! local pose controller, raw Windows wheel coasting, edge and text reactions,
//! hold, idle variations and deterministic input replays.
mod ball;
pub(crate) use ball::Rotation;
mod drag_turn;
mod ground;
mod hold;
mod idle;
mod live;
mod push;
mod recovery;
mod shake;
mod speech;
mod target;
use crate::pose::{self, Body, Pose, Vec2, vec2, vec3};
use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
pub(crate) use target::Form;
pub(crate) const GROUND_Y: f32 = 0.3746066;
pub(crate) const GROUND_HEIGHT: f32 = 0.92718387;
const SINGLE_S: f32 = 0.42;
const DOUBLE_PAW_S: f32 = 0.52;
const CONTACT: f32 = 0.40;
const PLANTED: f32 = 0.55;
const PURR_S: f32 = 2.6;
const FALL_S: f32 = 3.6;
const WAKE_S: f32 = 2.8;
const STRETCH_S: f32 = 2.8;

#[derive(Clone, Copy, Debug, Default)]
pub struct Effects {
    pub drag: f32,
    pub loading: f32,
    pub meow: f32,
    pub happy: f32,
    pub dizzy: f32,
    pub sleep: f32,
    pub hold: f32,
    pub text: f32,
    pub impact: f32,
}

fn curve(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn envelope(t: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    curve(a, b, t) * curve(d, c, t)
}
// Use one signed, bounded arc for the projected step and the body yaw.
// At an exact half-turn either side has the same length.
pub(crate) fn desktop_turn(from: f32, to: f32, rate: f32, dt: f32) -> f32 {
    let limit = 12.0 * rate * dt;
    let error = wrap(to - from);
    error.clamp(-limit, limit)
}

pub(crate) fn gentle_rate(speed: f32, rate: f32) -> f32 {
    (2.05 + 1.85 * curve(12., 120., speed)) * rate.sqrt().clamp(0.8, 1.15)
}

pub(crate) fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}
fn follow(x: &mut f32, target: f32, rate: f32, dt: f32) {
    *x += (target - *x) * (1. - (-rate * dt).exp());
}
fn lift(p: &mut Pose, y: f32) {
    p.head.y += y;
    p.chest.y += y;
    p.pelvis.y += y;
    for foot in &mut p.paws {
        foot.y += y
    }
    p.shadow_scale *= 1. - (y * 0.015).min(0.22);
    p.shadow_alpha *= 1. - (y * 0.034).min(0.5);
}

/// Same wake sequence for the gallery and the live pointer. An isolated
/// nudge gives the cat time to stretch; a chase takes control immediately.
fn wake_bow(elapsed: f32, asleep: f32) -> Pose {
    let t = elapsed.clamp(0., WAKE_S);
    let loaf = pose::loaf(1.);
    let start = loaf.lerp(&pose::sleep(1.), asleep.clamp(0., 1.));
    let mut p = start.lerp(&loaf, curve(0.08, 0.60, t));
    p.eye_open = 1. - (1. - start.eye_open) * (1. - curve(0., 0.31, t));
    let look = envelope(t, 0.12, 0.36, 0.48, 0.74) - envelope(t, 0.55, 0.83, 0.97, 1.24);
    p.look = vec2(0.83 * look, 0.22 * look.abs());
    p.head_yaw += 0.26 * look;
    p.head_roll -= 0.12 * look;
    p.ear_splay[0] += 0.26 * envelope(t, 0.3, 0.44, 0.51, 0.75);
    p = p.lerp(&pose::stretch(), curve(0.83, 1.49, t));
    let arch = envelope(t, 0.96, 1.48, 1.73, 2.21);
    p.pelvis.y += 3.8 * arch;
    p.head_pitch += 0.15 * arch;
    p.tail_curl_up += 0.23 * arch;
    p
}

pub fn wake_pose(elapsed: f32, asleep: f32) -> Pose {
    let t = elapsed.clamp(0., WAKE_S);
    let mut p = wake_bow(t, asleep).lerp(&pose::stand(), curve(1.88, 2.65, t));
    let rise = envelope(t, 2.04, 2.47, 2.53, WAKE_S);
    p.head.y += 4.6 * rise;
    p.chest.y += 2.4 * rise;
    p.head_pitch -= 0.23 * rise;
    p
}

// Integrate the wheel outside the body's springs. A stream of detents
// extends one ongoing turn. Count full rotations independently of speed,
// then brake toward the reserved upright angle before unfolding.
#[derive(Default)]
struct Scroll {
    active: bool,
    age: f32,
    units_per_s: f32,
    last_amount: f32,
    speed: f32,
    sign: f32,
    angle: f32,
    goal: f32,
    bridge: f32,
    landing: Option<Landing>,
    tuck: f32,
    unfolding: f32,
    wake_age: Option<f32>,
}

// Blend the current angular velocity into a brief cruise and then to zero.
// Integrating the two smoothsteps keeps position and velocity continuous
// even if another detent interrupts the landing.
struct Landing {
    start: f32,
    initial: f32,
    cruise: f32,
    duration: f32,
    elapsed: f32,
}
impl Landing {
    const RAMP: f32 = 0.22;

    fn new(angle: f32, speed: f32, goal: f32, tempo: f32, pace: f32) -> Self {
        let sign = (goal - angle).signum();
        let distance = (goal - angle).abs();
        let forward = speed * sign;
        let ramp = Self::RAMP;
        let entry = 0.5 * ramp * forward;
        // Keep a gentle gesture gentle through the remaining full turns.
        // The 3 rps ceiling also bounds a single accelerated packet.
        let max_rate = ((pace * 2.35).min(3.) * TAU * tempo).max(forward);
        let shortest = distance / (entry + (1. - ramp) * max_rate);
        let coast = distance / ((1. - 0.5 * ramp) * forward.max(tempo));
        // A light detent coasts about 100 ms longer than a fast flick.
        // Keep that difference even when both hit the coast limit.
        let limit = 0.408 - 0.103 * curve(7., 11., forward / tempo);
        let duration = coast
            .clamp(0.095 / tempo, limit / tempo)
            .max(shortest)
            .max(0.245)
            .min(distance / entry.max(0.001));
        let cruise = sign * (distance / duration - entry) / (1. - ramp);
        Self {
            start: angle,
            initial: speed,
            cruise,
            duration,
            elapsed: 0.,
        }
    }

    fn advance(&mut self, dt: f32, angle: &mut f32, speed: &mut f32) -> bool {
        self.elapsed += dt;
        if self.elapsed >= self.duration {
            return true;
        }
        let t = self.elapsed / self.duration;
        let ramp = Self::RAMP;
        // A quintic ramp has zero acceleration and jerk at touchdown.
        let blend = |x: f32| {
            let u = (x / ramp).clamp(0., 1.);
            u.powi(3) * (10. + u * (6. * u - 15.))
        };
        let integral = |x: f32| {
            let u = (x / ramp).clamp(0., 1.);
            ramp * u.powi(4) * (2.5 + u * (u - 3.)) + (x - ramp).max(0.)
        };
        let out = t - (1. - ramp);
        let change = self.cruise - self.initial;
        *speed = self.initial + change * blend(t) - self.cruise * blend(out);
        *angle = self.start
            + self.duration
                * (self.initial * t + change * integral(t) - self.cruise * integral(out));
        false
    }
}

impl Scroll {
    // A notch is 120 units on both hosts. Estimate speed only on real
    // packets, not each physics substep. A sparse mouse should not slow
    // to a stop between evenly spaced notches.
    fn sample_wheel(&mut self, raw: i32) {
        let amount = (raw as f32).abs().min(1920.);
        if !self.active {
            // No previous interval yet. Preserve the familiar one-notch
            // start and allow a larger first packet to launch faster.
            self.units_per_s = self.units_per_s.max(2. * amount);
        } else {
            let gap = self.age.max(0.0001);
            let measured = (amount / gap).min(9600.);
            follow(&mut self.units_per_s, measured, 1. / 0.13, gap);
        }
        self.last_amount = amount;
    }

    fn turns_per_second(&self) -> f32 {
        // Ease down if the next packet is late. At a regular cadence the
        // upper bound never changes the estimate, even on a 240 Hz screen.
        let rate = if self.age > 0.04 {
            self.units_per_s.min(self.last_amount / self.age)
        } else {
            self.units_per_s
        };
        let notches = rate / 120.;
        let fraction = (1.45 * notches / (18. + notches)).min(1.);
        0.84 + 2.16 * fraction
    }

    // A delta is the system's (possibly accelerated) scroll distance,
    // not a count of physical notches. One gesture reserves one landing.
    // Further input drives that same spin, never a queue of animations.
    fn drive(&mut self, raw: i32, turns: u8, moving: bool) {
        self.sample_wheel(raw);
        let sign = -(raw.signum() as f32);
        if !self.active || sign != self.sign {
            // Reverse from the current angle and velocity, releasing
            // the old destination rather than playing out the old tail.
            let boundary = (sign * self.angle / TAU).ceil();
            self.goal = sign * TAU * (boundary + f32::from(turns.clamp(1, 5)));
            self.bridge = 0.;
        } else {
            // Only a real second wheel packet may bridge the pause between
            // ticks. Mouse movement alone never renews this deadline.
            // Regular detents can fall on alternating frame boundaries.
            // Allow one 30 Hz frame of jitter before braking.
            let gap = (self.age + 0.04).max(self.age * 1.20).min(0.55);
            self.bridge = if moving && self.age <= 0.32 {
                gap.max(0.30)
            } else {
                gap.max(self.bridge * 0.82)
            };
        }
        self.sign = sign;
        self.age = 0.;
        self.active = true;
        self.landing = None;
    }

    fn step(&mut self, raw: i32, dt: f32, tail: f32, tempo: f32, turns: u8, moving: bool) {
        if raw != 0 {
            self.drive(raw, turns, moving);
        }
        if !self.active {
            if self.tuck > 0. {
                self.age += dt * tempo;
                self.tuck = self.unfolding * curve(0.11, 0., self.age);
            }
            return;
        }
        self.age += dt;
        follow(&mut self.tuck, 1., 25., dt * tempo);
        let forward = self.speed * self.sign;
        let phase = self.angle * self.sign;
        let brake = 0.09 * forward.max(0.);
        // Keep the ball tucked between packets. Only a stream that is
        // actually reaching the braking point can extend to another lap.
        let driving = self.age < tail.max(self.bridge);
        if self.landing.is_none()
            && self.bridge > 0.
            && self.age < self.bridge.max(0.045)
            && self.sign * self.goal <= phase + brake
        {
            self.goal = self.sign * TAU * (((phase + brake) / TAU).floor() + 1.);
        }
        let remaining = (self.goal - self.angle) * self.sign;
        if self.landing.is_none() && ((driving && remaining > brake) || forward <= 0.) {
            let rate = self.turns_per_second();
            let target = self.sign * TAU * rate * tempo * curve(0.05, 0.50, self.tuck);
            let previous = self.speed;
            follow(&mut self.speed, target, 1. / 0.07, dt);
            // Integrate the exponential response exactly, including the
            // zero crossing during a change of direction.
            self.angle += target * dt + 0.07 * (previous - self.speed);
        } else {
            let pace = self.turns_per_second();
            let landing = self.landing.get_or_insert_with(|| {
                Landing::new(self.angle, self.speed, self.goal, tempo, pace)
            });
            if landing.advance(dt, &mut self.angle, &mut self.speed) {
                *self = Self {
                    tuck: self.tuck,
                    unfolding: self.tuck,
                    ..Self::default()
                };
            }
        }
        if self.angle.abs() > TAU * 128. && self.landing.is_none() {
            let whole = (self.angle / TAU).round() * TAU;
            self.angle -= whole;
            self.goal -= whole;
        }
    }
}
#[cfg(test)]
mod scroll_response {
    use super::{Motion, Scroll, TAU, wrap};

    #[test]
    fn wake_roll_does_not_take_over_horizontal_motion_or_contacts() {
        for (dx, dy, button, text, wheel) in [
            (250., -3., 0, false, -120),
            (3., 250., 0, false, -120),
            (3., -250., 1, false, -120),
            (3., -250., 0, true, -120),
            (3., -250., 0, false, 0),
        ] {
            let mut m = Motion::new();
            m.effects.sleep = 1.;
            m.context(text, false, 0, 0., 0.);
            m.advance(1. / 60., dx, dy, button, wheel);
            assert!(m.roll.wake_age.is_none());
        }
        let mut m = Motion::new();
        m.effects.sleep = 1.;
        m.advance(1. / 60., 3., -250., 0, -120);
        assert!(m.roll.wake_age.is_some());
        m.reset_chase();
        assert!(m.roll.wake_age.is_none());
        assert_eq!(m.chased(-900, 200), (-900, 200));
    }

    #[test]
    fn sustained_input_matches_turns_per_second_across_refresh_rates() {
        for hz in [30, 60, 120, 144, 240] {
            for (rate, expected) in [
                (240, 1.153),
                (600, 1.521),
                (1200, 1.959),
                (2400, 2.488),
                (4800, 3.),
            ] {
                let mut m = Motion::new();
                let mut start = 0.;
                for i in 0..2 * hz {
                    let ticks = (i + 1) * rate / hz - i * rate / hz;
                    m.advance(1. / hz as f32, 0., 0., 0, -ticks);
                    if i == hz - 1 {
                        start = m.roll.angle;
                    }
                }
                let turns = (m.roll.angle - start) / TAU;
                assert!((turns - expected).abs() < 0.01, "{hz} Hz, {rate}: {turns}");
            }
        }
    }

    #[test]
    fn a_single_gesture_speeds_up_and_slows_down_with_the_wheel() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for tempo in [0.5, 1., 2.] {
                let mut m = Motion::new();
                m.settings.scroll_speed = tempo;
                let mut rates = [0.; 3];
                for (segment, cadence) in [4, 20, 4].into_iter().enumerate() {
                    for i in 0..2 * hz {
                        let notches = ((i + 1) * cadence / hz) - (i * cadence / hz);
                        m.advance(dt, 0., 0., 0, -120 * notches);
                        if i >= hz {
                            assert!(m.roll.active && m.roll.tuck > 0.99);
                            rates[segment] += m.roll.speed * dt / TAU;
                        }
                    }
                }
                let [slow, fast, back] = rates;
                assert!(
                    fast > 1.6 * slow && (slow - back).abs() < 0.04,
                    "{hz} {rates:?}"
                );
                assert!((fast / tempo - 2.49).abs() < 0.05);
                for _ in 0..3 * hz {
                    m.advance(dt, 0., 0., 0, 0);
                }
                assert!(!m.roll.active && m.roll.tuck == 0.);
            }
        }
    }

    #[test]
    fn sparse_notches_and_fine_deltas_agree_at_the_same_speed() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for cadence in [2, 4, 8, 12, 24] {
                let mut rates = [0.; 2];
                for (kind, unit) in [120, 1].into_iter().enumerate() {
                    let mut m = Motion::new();
                    let packets = 120 * cadence / unit;
                    for i in 0..5 * hz {
                        let count = ((i + 1) * packets / hz) - (i * packets / hz);
                        m.advance(dt, 0., 0., 0, -unit * count);
                        if i >= 3 * hz {
                            assert!(
                                m.roll.active && m.roll.landing.is_none(),
                                "{hz} Hz, {cadence} notches/s, {unit} units at {i}"
                            );
                            rates[kind] += m.roll.speed * dt / (2. * TAU);
                        }
                    }
                }
                assert!(
                    (rates[0] - rates[1]).abs() < 0.06,
                    "{hz} {cadence} {rates:?}"
                );
            }
        }
    }

    #[test]
    fn a_large_initial_packet_finishes_sooner_without_adding_turns() {
        for turns in [1, 3] {
            let durations = [12, 120, 720].map(|delta| {
                let mut m = Motion::new();
                m.settings.scroll_turns = turns;
                for tick in 0..600 {
                    m.advance(1. / 120., 0., 0., 0, if tick == 0 { delta } else { 0 });
                    if !m.roll.active {
                        assert_eq!(m.roll.angle, 0.);
                        return tick;
                    }
                    assert!((m.roll.goal.abs() / TAU - f32::from(turns)).abs() < 0.001);
                }
                panic!("wheel stopped but cat kept rolling");
            });
            assert!(
                durations[0] > durations[1] && durations[1] > durations[2],
                "{durations:?}"
            );
        }
    }

    #[test]
    fn wheel_amount_does_not_depend_on_tempo_tail_or_packet_size() {
        for fps in [30, 60, 120, 144] {
            for (tempo, tail) in [(0.5, 0.05), (1., 0.16), (2., 0.5), (2., 0.05)] {
                for count in [1, 2, 5] {
                    for (amount, packets) in [(120, 1), (1, 1), (-12, 10), (60, 2), (-240, 1)] {
                        let mut m = Motion::new();
                        m.settings.scroll_turns = count;
                        m.settings.scroll_speed = tempo;
                        m.settings.scroll_tail = tail;
                        let mut prev = 0.;
                        let mut arc = 0.;
                        for i in 0..fps * 14 {
                            let (_, _, angle) = m.advance(
                                1. / fps as f32,
                                0.,
                                0.,
                                0,
                                if i < packets { amount } else { 0 },
                            );
                            let step = wrap(angle - prev);
                            assert!(
                                step * amount.signum() as f32 <= 0.0001,
                                "reversed at {i} {step}"
                            );
                            arc += step;
                            prev = angle;
                            if !m.roll.active {
                                break;
                            }
                        }
                        let requested = -(amount.signum() as f32) * count as f32;
                        assert!(
                            !m.roll.active && (arc / TAU - requested).abs() < 0.001,
                            "{fps} Hz at {tempo}x tail {tail}, {count} turns, {amount} x {packets}: {}",
                            arc / TAU
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn new_input_keeps_the_current_roll_continuous_without_queuing_laps() {
        for fps in [30, 60, 144] {
            let mut m = Motion::new();
            let mut prev = 0.;
            let mut arc = 0.;
            let mut last_speed = 0.;
            for i in 0..fps * 4 {
                let trigger = [0, fps / 4, fps / 2].contains(&i);
                let (_, _, angle) =
                    m.advance(1. / fps as f32, 0., 0., 0, if trigger { -120 } else { 0 });
                let step = wrap(angle - prev);
                assert!(step >= -0.0001);
                arc += step;
                prev = angle;
                if i > fps / 5 && i <= fps / 2 {
                    assert!(m.roll.active && m.roll.tuck > 0.985);
                    assert!(step > 0.0001, "stall {fps} {i}");
                    if trigger {
                        assert!((m.roll.speed - last_speed).abs() < 6.);
                    }
                }
                last_speed = m.roll.speed;
                if !m.roll.active {
                    break;
                }
            }
            assert!(!m.roll.active && (arc / TAU).round() <= 2. && wrap(arc).abs() < 0.001);
        }
    }

    #[test]
    fn long_streams_stay_curled_and_land_once_even_with_a_short_tail() {
        for hz in [30, 60, 120, 144] {
            for tail in [0.05, 0.16, 0.5] {
                for amount in [1, 12, 120] {
                    let mut s = Scroll::default();
                    let dt = 1. / hz as f32;
                    let mut arc = 0.;
                    for i in 0..hz * 6 {
                        let raw = if i < hz * 4 && i % (hz / 10) == 0 {
                            -amount
                        } else {
                            0
                        };
                        let last = s.angle;
                        s.step(raw, dt, tail, 1., 1, false);
                        let delta = wrap(s.angle - last);
                        assert!(
                            delta >= -0.0001,
                            "reversed {hz} {amount} {tail} at {i}: {delta}"
                        );
                        arc += delta;
                        if i > hz / 3 && i < hz * 4 {
                            assert!(
                                s.active && s.tuck > 0.99 && delta > 0.00001,
                                "pause {hz} {amount} {tail} at {i}: {delta}"
                            );
                        }
                    }
                    assert!(!s.active && s.tuck == 0. && wrap(arc).abs() < 0.001);
                }
            }
        }
    }

    #[test]
    fn a_fast_burst_cannot_build_a_backlog_after_input_stops() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for packets in [1, 2, 5, hz / 3, hz, 5 * hz] {
                let mut scroll = Scroll::default();
                let mut arc = 0.;
                for i in 0..packets + hz {
                    let before = scroll.angle;
                    scroll.step(if i < packets { 1920 } else { 0 }, dt, 0.16, 1., 1, false);
                    arc += wrap(scroll.angle - before);
                    if i < packets {
                        assert!(scroll.active);
                    }
                }
                assert!(
                    !scroll.active && scroll.tuck == 0.,
                    "{hz} Hz {packets} packets"
                );
                assert!(wrap(arc).abs() < 0.001);
                if packets <= 5 {
                    assert!((arc.abs() - TAU).abs() < 0.001);
                }
            }
        }
    }

    #[test]
    fn reversal_crosses_zero_without_resetting_filtered_input() {
        let mut s = Scroll::default();
        let dt = 1. / 240.;
        for _ in 0..480 {
            s.step(-10, dt, 0.16, 1., 1, false);
        }
        let initial = s.speed;
        let mut crossing = None;
        for tick in 1..=120 {
            let prev = s.speed;
            s.step(10, dt, 0.16, 1., 1, false);
            assert!(s.speed <= prev + 0.001 && (s.units_per_s - 2400.).abs() < 1.);
            if prev > 0. && s.speed <= 0. {
                crossing = Some(tick as f32 * dt);
            }
        }
        // An exponential from +v to -v crosses zero at 70 ms * ln(2).
        assert!((crossing.unwrap() - 0.07 * 2f32.ln()).abs() <= dt);
        assert!((s.speed + initial).abs() < 0.05);
    }

    #[test]
    fn final_turn_brakes_before_unfolding_at_each_tempo() {
        let dt = 1. / 120.;
        for tempo in [0.5, 1., 2.] {
            for tail in [0.05, 0.16, 0.5] {
                let mut s = Scroll::default();
                for i in 0..240 {
                    let before = s.angle;
                    let speed = s.speed;
                    s.step(if i == 0 { 120 } else { 0 }, dt, tail, tempo, 1, false);
                    assert!(wrap(s.angle - before) < 0.0001);
                    assert!(s.speed.abs() <= 3.01 * TAU * tempo);
                    if !s.active {
                        assert!(speed.abs() < 1.2, "tempo={tempo} tail={tail} speed={speed}");
                        assert!(wrap(before).abs() < 0.005);
                        assert_eq!((s.angle, s.speed), (0., 0.));
                        assert!(s.tuck > 0.99);
                        break;
                    }
                }
                assert!(!s.active);
            }
        }
    }

    #[test]
    fn fresh_detent_cancels_landing_without_a_position_jump() {
        let mut s = Scroll::default();
        let dt = 1. / 120.;
        for i in 0..36 {
            s.step(if i == 0 { -120 } else { 0 }, dt, 0.16, 1., 1, false);
        }
        assert!(s.landing.is_some());
        let before = s.angle;
        let speed = s.speed;
        s.step(120, dt, 0.16, 1., 1, false);
        assert!(s.landing.is_none() && s.tuck > 0.99);
        assert!(s.speed > 0. && s.speed < speed);
        assert!((s.angle - before - speed * dt).abs() < 0.02);
        for _ in 0..120 {
            s.step(0, dt, 0.16, 1., 1, false);
        }
        assert_eq!((s.angle, s.tuck), (0., 0.));
    }
}

// Count excursions from the last extremum. Use the default direction
// threshold for spins when the soft gesture is disabled.
#[derive(Default)]
struct Strokes {
    dir: f32,
    pending: f32,
    lengths: [f32; 5],
    ages: [f32; 5],
}

impl Strokes {
    fn step(&mut self, delta: f32, dt: f32, cfg: &crate::settings::Settings) -> u8 {
        for age in &mut self.ages {
            *age += dt;
        }
        self.pending += delta;
        let threshold = if cfg.soft_shake { cfg.shake_px } else { 16. };
        if self.dir * self.pending > 0. {
            self.lengths[0] += self.pending.abs();
            self.pending = 0.;
        } else if self.pending.abs() > threshold {
            self.dir = self.pending.signum();
            self.lengths.rotate_right(1);
            self.ages.rotate_right(1);
            self.ages[0] = 0.;
            self.lengths[0] = self.pending.abs();
            self.pending = 0.;
        }
        if cfg.hard_shake
            && self.ages[3] < cfg.shake_window
            && self.lengths[..4].iter().all(|v| *v >= cfg.spin_px)
            && self.lengths[..4].iter().sum::<f32>() > cfg.spin_speed * self.ages[3].max(0.2)
        {
            2
        } else if cfg.soft_shake && self.ages[4] < cfg.shake_window && self.lengths[4] > 0. {
            1
        } else {
            0
        }
    }
}

// Record the repeat at the physical down edge. Waiting for an earlier
// swing or a distant target must not change its timing or its paw.
#[derive(Clone, Copy)]
struct Press {
    source: u8,
    repeat: bool,
}

pub struct Motion {
    pub settings: crate::settings::Settings,
    pub effects: Effects,
    pub(crate) directional_sit: bool,
    // Desktop overlays can walk to an independent point in screen space.
    pub(crate) destination: Option<f32>,
    pub(crate) at_destination: bool,
    pub(crate) wait_for_reach: bool,
    pub(crate) center_weight: f32,
    pub(crate) follow_offset: Vec2,
    returning_home: bool,
    pub(crate) desktop_overlay: bool,
    pub(crate) cursor_zoom: f32,
    pub(crate) pouncing: bool,
    recovery: recovery::Recovery,
    speech: speech::Speech,
    pointer: target::Target,
    body: Body,
    time: f32,
    breath: f32,
    rest: f32,
    parked_tempo: f32,
    since_travel: f32,
    travelled: bool,
    resume_from_stance: Option<Vec2>,
    stance_age: f32,
    drowsy: bool,
    seated_return: f32,
    active_duration: f32,
    strike_aim: Option<f32>,
    wake: f32,
    wake_sleep: f32,
    wake_delta: Vec2,
    trail: Vec2,
    rest_delta: Vec2,
    velocity: Vec2,
    lag: Vec2,
    speed: f32,
    yaw: f32,
    aim: f32,
    turn: f32,
    turn_lag: f32,
    turn_side: f32,
    side: f32,
    stride: f32,
    gallop_phase: f32,
    pixels_per_unit: f32,
    density: f32,
    walking: bool,
    walk_stop: f32,
    walk_weight: f32,
    run: f32,
    running: bool,
    run_hold: f32,
    ground: ground::Ground,
    buttons: u8,
    drag: Vec2,
    dragging: bool,
    // A drag that first crossed the threshold at button-up. Some(true)
    // means a text selection, Some(false) an ordinary drag, for this frame.
    released_drag: Option<bool>,
    clearance_left: f32,
    released_text: bool,
    drag_turn: drag_turn::DragTurn,
    release_delta: Vec2,
    // When the native queue has exact button coordinates, delimit the part
    // of this sample that happened after pressing or after releasing.
    from_press: Option<Vec2>,
    from_release: Option<Vec2>,
    press_peak: f32,
    replaced_peak: f32,
    press_time: f32,
    // Keep the physical button/drag stream intact when locomotion owns
    // the pose. A released tap can still have a windup or a queued hit.
    strike_origin: Option<Vec2>,
    moving_press: bool,
    release: f32,
    push: push::Push,
    hold: hold::Hold,
    drag_mix: f32,
    drag_rebound: f32,
    pending: VecDeque<Press>,
    pub(crate) toy_windup: bool,
    pub(crate) swing_id: u32,
    repeat_tap: bool,
    source: u8,
    fresh_press: bool,
    // True for one sample only, when an ordered input queue saw a new
    // button edge after the last wheel packet but before the same paint.
    pub(crate) press_after_wheel: bool,
    held_anchor: bool,
    hold_stretch: f32,
    tap: f32,
    paw: u8,
    text: bool,
    on_caret: bool,
    text_press: bool,
    loading: bool,
    // On the desktop the busy cursor is a head cue over the current
    // animation. Only the standalone pose preview owns the seated pose.
    thinking: bool,
    edge: Vec2,
    top_side: f32,
    pub(crate) next_rim_right: Option<bool>,
    pub(crate) rim_grasp: f32,
    voice: f32,
    loud: f32,
    volume_event: i32,
    roll: Scroll,
    ball: ball::Ball,
    strokes: [Strokes; 2],
    hand_shake: shake::Shake,
    raw_stroke: Option<Vec2>,
    purr: f32,
    fall: f32,
    spin_from: f32,
    blink: idle::IdleTimer,
    twitch: idle::IdleTimer,
    ear: [f32; 2],
}
impl Motion {
    pub fn new() -> Self {
        Self {
            settings: Default::default(),
            effects: Effects::default(),
            speech: speech::Speech::default(),
            pointer: target::Target::default(),
            body: Body::new(pose::stand()),
            time: 0.,
            breath: 0.,
            rest: 0.,
            parked_tempo: 0.,
            since_travel: 4.,
            directional_sit: false,
            destination: None,
            at_destination: false,
            wait_for_reach: false,
            center_weight: 0.,
            follow_offset: Vec2::ZERO,
            returning_home: false,
            desktop_overlay: false,
            cursor_zoom: 1.,
            pouncing: false,
            recovery: Default::default(),
            travelled: false,
            resume_from_stance: None,
            stance_age: 1.,
            drowsy: false,
            seated_return: 0.,
            active_duration: 0.,
            strike_aim: None,
            wake: 0.,
            wake_sleep: 0.,
            wake_delta: Vec2::ZERO,
            trail: Vec2::ZERO,
            rest_delta: Vec2::ZERO,
            velocity: Vec2::ZERO,
            lag: Vec2::ZERO,
            speed: 0.,
            yaw: 0.,
            aim: 0.,
            turn: 0.,
            turn_lag: 0.,
            turn_side: 0.,
            side: 1.,
            stride: 0.,
            gallop_phase: 0.,
            pixels_per_unit: 1.,
            density: 1.,
            walking: false,
            walk_stop: 0.,
            walk_weight: 0.,
            run: 0.,
            running: false,
            run_hold: 0.,
            ground: Default::default(),
            buttons: 0,
            drag: Vec2::ZERO,
            dragging: false,
            released_drag: None,
            clearance_left: 0.,
            released_text: false,
            drag_turn: Default::default(),
            release_delta: Vec2::ZERO,
            from_press: None,
            from_release: None,
            press_peak: 0.,
            replaced_peak: 0.,
            press_time: 0.,
            strike_origin: None,
            moving_press: false,
            release: 0.,
            push: Default::default(),
            hold: Default::default(),
            drag_mix: 0.,
            drag_rebound: 0.,
            pending: VecDeque::with_capacity(3),
            repeat_tap: false,
            source: 0,
            toy_windup: false,
            swing_id: 0,
            fresh_press: false,
            press_after_wheel: false,
            held_anchor: false,
            hold_stretch: 0.,
            tap: 1.,
            paw: 0,
            text: false,
            on_caret: false,
            text_press: false,
            loading: false,
            thinking: false,
            edge: Vec2::ZERO,
            top_side: -1.,
            next_rim_right: None,
            rim_grasp: 0.,
            voice: 0.,
            loud: 0.,
            volume_event: 0,
            roll: Scroll::default(),
            ball: ball::Ball::default(),
            strokes: Default::default(),
            hand_shake: Default::default(),
            raw_stroke: None,
            purr: 0.,
            fall: 0.,
            spin_from: 0.,
            blink: idle::IdleTimer::eyes(),
            twitch: idle::IdleTimer::ears(),
            ear: [0.; 2],
        }
    }

    pub(crate) fn ball_rotation(&self) -> Option<Rotation> {
        self.ball.orientation
    }

    pub(crate) fn sample_stroke(&mut self, delta: Vec2) {
        self.raw_stroke = Some(delta);
    }

    pub(crate) fn travel_velocity(&self) -> Vec2 {
        self.velocity / self.pixels_per_unit
    }

    pub(crate) fn travel_speed(&self) -> f32 {
        self.speed / self.pixels_per_unit
    }

    pub fn set_scale(&mut self, pixels_per_unit: f32) {
        self.pixels_per_unit = (pixels_per_unit / self.density).max(0.1);
    }

    #[cfg(any(windows, test))]
    pub(crate) fn change_pixel_scale(&mut self, ratio: f32) -> Vec2 {
        if let Some(point) = &mut self.strike_origin {
            *point *= ratio;
        }
        let stance = (self.desktop_hotspot(190) - vec2(95., 126.)) * self.pixels_per_unit;
        stance - self.desktop_trail()
    }

    pub fn set_dpi(&mut self, dpi: usize) {
        self.density = (dpi as f32 / 96.).max(1.);
    }

    // cat-cursor Cat::says opens the bubble independently of the mouth
    // spring, then closes it over the final 250 ms of the 1.1 s voice.
    pub(crate) fn volume_open(&self) -> f32 {
        curve(1.1, 1., self.voice) * curve(0., 0.25, self.voice)
    }

    pub fn loud(&self) -> bool {
        self.loud > 0.8
    }

    pub fn rest_seconds(&self) -> f32 {
        self.rest
    }

    #[cfg(windows)]
    pub(crate) fn waking_from_nudge(&self) -> bool {
        self.wake > 0. && self.wake_sleep > 0.1
    }

    // A short interruption of an existing nap follows a different timeline
    // from a fresh stop. All times still refer to the last physical activity.
    pub(super) fn returning_to_sleep(&self) -> bool {
        self.drowsy
            && self.settings.quick_nap
            && self.settings.sleep
            && self.settings.nap_after < self.settings.sleep_after
    }

    // At the top edge the short wake uses an earlier sit. A leap
    // interrupted while seated can bring the hindquarters back sooner.
    fn rim_lead(&self) -> f32 {
        self.seated_return * (self.settings.nap_after * 0.085).min(0.34)
    }

    pub(super) fn sit_at(&self) -> f32 {
        if self.returning_to_sleep() {
            // Only an extended pounce after the initial wake needs time
            // to bring the hindquarters back. Keep the nap deadline.
            let coast = (self.settings.nap_after / 16.).min(0.25) * self.ground.pounce;
            self.settings.sit_after.min(
                self.settings.nap_after * (0.50 - 0.15 * self.top_reach()) + coast
                    - self.rim_lead(),
            )
        } else {
            self.settings.sit_after
        }
    }

    fn lie_at(&self) -> f32 {
        if self.returning_to_sleep() {
            self.settings
                .lie_after
                .min(self.settings.nap_after * 0.725 - self.rim_lead())
        } else {
            self.settings.lie_after
        }
    }

    fn asleep_at(&self) -> f32 {
        if self.returning_to_sleep() {
            self.settings.nap_after
        } else {
            self.settings.sleep_after
        }
    }

    fn resting_on_ground(&self) -> bool {
        // In parked mode the toy/roaming gait owns steps. The cursor
        // controller must not move the supporting feet or swivel home.
        self.desktop_overlay && !self.settings.follow_enabled
            || self.settings.sit && self.rest >= self.sit_at()
            || self.rest >= self.tucked_after()
    }

    // Ignore disabled stages when scheduling the end of a seated action.
    pub(super) fn seated_until(&self) -> f32 {
        if self.settings.stretch && !self.returning_to_sleep() {
            self.settings.stretch_after
        } else {
            self.tucked_after()
        }
    }

    fn tucked_after(&self) -> f32 {
        if self.settings.lie {
            self.lie_at()
        } else if self.settings.sleep {
            self.asleep_at()
        } else {
            f32::INFINITY
        }
    }

    /// The last text/wait and monitor proximity samples persist until changed.
    /// Volume is a transient event. 1/-1 adjust level, 2 mutes, 3 unmutes.
    pub fn context(&mut self, text: bool, loading: bool, volume: i32, edge_x: f32, edge_y: f32) {
        self.pointer.form = Form::Plain;
        // Disabling text avoidance must not turn a selection into a file drag.
        self.on_caret = text;
        self.text = text && self.settings.text;
        let busy = loading && self.settings.loading;
        self.loading = busy && !self.desktop_overlay;
        self.thinking = busy && self.desktop_overlay;
        self.edge = vec2(edge_x.clamp(-1., 1.), edge_y.clamp(-1., 1.));
        // Leave space to the right of the ring by default, and mirror
        // near the right corner. A dead band avoids alternating forepaws.
        // A detour around text may have placed the whole cat to the
        // other side of the ring. Turn to face it there, without another
        // sideways relocation. Never reuse a hint after leaving this edge.
        let flank = self.next_rim_right.take();
        if self.top_reach() > 0.5
            && edge_x.abs() < 0.08
            && let Some(right) = flank
        {
            self.top_side = if right { -1. } else { 1. };
        } else if edge_x > 0.28 {
            self.top_side = 1.;
        } else if edge_x < 0.08 {
            self.top_side = -1.;
        }
        if self.settings.volume && volume != 0 && self.fall <= 0. {
            // Cat::react caps elapsed time at 0.5 s on a repeat. Keep
            // an opening bubble moving and revive a closing one in place.
            self.voice = if self.voice > 0. {
                self.voice.max(0.6)
            } else {
                1.1
            };
            self.volume_event = volume;
            self.loud = match volume {
                1 | 3 => 1.,
                2 => 0.32,
                _ => 0.62,
            };
        }
    }

    /// Keep both the animation and the overlay clear of a text selection
    /// until the button is released, even outside the original edit box.
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }
    pub(crate) fn pending_strike(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(crate) fn landing_paw(&self) -> Option<u8> {
        if self.tap < 1. || self.dragging || self.moving_press || self.roll.active || self.fall > 0.
        {
            return None;
        }
        self.pending
            .front()
            .filter(|p| self.settings.accepts_key(p.source))
            .map(|p| p.source.min(3))
    }

    // The descent supplied the whole windup. Consume exactly one physical
    // press and enter the ordinary contact/hold/release path at touchdown.
    pub(crate) fn land_press(&mut self) {
        let Some(press) = self.pending.pop_front() else {
            return;
        };
        self.source = press.source;
        self.swing_id = self.swing_id.wrapping_add(1);
        self.paw = press.source.min(3);
        self.repeat_tap = press.repeat;
        self.strike_aim = Some(self.yaw);
        self.hold_stretch = 0.;
        self.tap = CONTACT;
        self.effects.impact = if self.settings.impact_fx { 1. } else { 0. };
    }

    pub(crate) fn strike(&self) -> Option<(u8, f32)> {
        (self.tap < 1. && !self.dragging && !self.roll.active && self.fall <= 0.)
            .then_some((self.paw, self.tap))
    }

    // The two forelegs and the pelvis share a single phase. Keeping this
    // in the controller also gives the projected pads the same timing.
    pub(crate) fn press_extension(&self) -> f32 {
        if self.dragging {
            curve(0., 0.24, self.hold_stretch)
        } else {
            curve(0., 0.24, self.hold_stretch) * curve(1., PLANTED, self.tap)
        }
    }

    pub(crate) fn contact(&self) -> Option<(f32, f32)> {
        let strength = self.effects.impact;
        if !self.settings.impact_fx
            || strength <= 0.
            || self.needs_clearance()
            || self.roll.active
            || self.fall > 0.
            || self.purr > 0.
        {
            return None;
        }
        Some((strength, self.contact_aim()))
    }
    // An I-beam can appear under a stationary pointer when an application
    // acquires focus. Keep the sleeping flank and clear only the visible
    // caret until the physical press activates the full selection lane.
    pub(crate) fn resting_caret(&self) -> Option<i32> {
        (self.settings.edge
            && self.hovering_text()
            && self.effects.sleep > 0.8
            && self.edge.y < -0.23)
            .then(|| (12. * self.density).ceil() as i32)
    }
    pub fn top_reach(&self) -> f32 {
        if !self.settings.edge || self.needs_clearance() && self.resting_caret().is_none() {
            return 0.;
        }
        curve(0.012, 0.23, -self.edge.y)
    }
    // Signed seconds since the forepaw lets go. Follow the same rest
    // clock as the arm, including a shortened return to sleep.
    pub(crate) fn guide_age(&self) -> f32 {
        self.rest - self.tucked_after() + 0.30 * self.settings.edge_fold_s
    }

    pub(crate) fn sleep_age(&self) -> f32 {
        self.rest - self.asleep_at()
    }

    // A stationary pet can wake without being dragged, clicking, or
    // manufacturing a travel sample. Start a fresh rest cycle afterwards.
    pub(crate) fn wake_parked(&mut self) {
        self.wake_sleep = self.effects.sleep;
        self.wake = if self.settings.wake { WAKE_S } else { 0. };
        self.wake_delta = Vec2::ZERO;
        self.rest_delta = Vec2::ZERO;
        self.rest = 0.;
        self.drowsy = false;
        self.aim = self.yaw;
    }
    pub fn reaching_paw(&self) -> usize {
        usize::from(self.top_side > 0.)
    }
    #[cfg(windows)]
    pub(crate) fn pressed_caret(&self) -> Option<i32> {
        (self.settings.text && (self.buttons != 0 || self.tap < 1.))
            .then(|| (12. * self.density).ceil() as i32)
    }

    /// Retain clearance over the dropped item or selected text briefly,
    /// ending it on the next deliberate gesture.
    pub fn needs_clearance(&self) -> bool {
        self.caret_clearance() || self.is_dragging() || self.clearance_left > 0.
    }

    // The floating pet has a separate system pointer. An I-beam is still
    // relevant to selection thresholds and captions, but hovering or
    // tapping it must not shift the feet or interrupt an idle transition.
    pub(crate) fn caret_clearance(&self) -> bool {
        self.over_text() && (!self.desktop_overlay || self.is_dragging())
    }
    // The first custom badge can arrive on the release frame, or return
    // after a stock pointer. An I-beam hover alone must never claim it.
    #[cfg(windows)]
    pub(crate) fn reserve_drag_feedback(&self, custom: bool) -> bool {
        self.dragging || custom && self.clearance_left > 0.
    }
    pub fn over_text(&self) -> bool {
        if self.buttons & 1 != 0 || self.desktop_overlay && self.buttons != 0 {
            self.text_press && self.settings.text
        } else {
            self.text
        }
    }

    /// The native event queue saw a release and a fresh down between ticks.
    /// Let the next sample see the new edge even if the mask is unchanged.
    pub fn repress(&mut self, mask: u8) {
        self.buttons &= !(mask & 7);
    }

    /// The input stream was interrupted, so the corresponding releases
    /// may never arrive. A change of monitor alone does not interrupt it.
    pub fn cancel_input(&mut self) {
        self.pointer = Default::default();
        self.buttons = 0;
        self.fresh_press = false;
        self.press_after_wheel = false;
        self.from_press = None;
        self.from_release = None;
        self.press_peak = 0.;
        self.replaced_peak = 0.;
        self.drag = Vec2::ZERO;
        self.dragging = false;
        self.released_drag = None;
        self.text = false;
        self.on_caret = false;
        self.text_press = false;
        self.clearance_left = 0.;
        self.released_text = false;
        self.drag_turn = Default::default();
        self.push = Default::default();
        self.hold = Default::default();
        self.recovery = Default::default();
        self.pouncing = false;
        self.release_delta = Vec2::ZERO;
        self.strike_origin = None;
        self.moving_press = false;
        self.press_time = 0.;
        self.cancel_strike();
        self.effects.drag = 0.;
        self.drag_mix = 0.;
        self.drag_rebound = 0.;
        self.effects.text = 0.;
        self.roll = Scroll::default();
        self.ball = ball::Ball::default();
        self.raw_stroke = None;
        self.strokes = Default::default();
        self.hand_shake = Default::default();
        self.speech.cancel_input();
    }

    fn cancel_strike(&mut self) {
        self.pending.clear();
        self.repeat_tap = false;
        self.held_anchor = false;
        self.hold_stretch = 0.;
        self.release = 0.;
        self.tap = 1.;
        self.source = 0;
        self.paw = 0;
        self.strike_aim = None;
        self.effects.hold = 0.;
        self.effects.impact = 0.;
    }

    // The player owns the toy while it is moving. Cancel only the input
    // gesture, preserving normal gait, pursuit, braking and turn clocks.
    pub(crate) fn follow_hand(&mut self) {
        self.cancel_strike();
        self.buttons = 0;
        self.press_time = 0.;
        self.strike_origin = None;
        self.moving_press = false;
        self.drag = Vec2::ZERO;
        self.dragging = false;
        self.released_drag = None;
        self.text_press = false;
        self.drag_turn = Default::default();
        self.hold = Default::default();
        self.push = Default::default();
        self.drag_mix = 0.;
        self.drag_rebound = 0.;
        self.effects.drag = 0.;
        self.speech.interrupt_click();
    }

    pub(crate) fn rest_on_ball(&mut self, buttons: u8) {
        if !self.settings.hold || !self.settings.accepts_buttons(buttons) {
            return;
        }
        self.buttons = buttons;
        self.source = if buttons & 3 == 3 && self.settings.chord {
            3
        } else if buttons & 1 != 0 && self.settings.left_click {
            1
        } else if buttons & 2 != 0 && self.settings.right_click {
            2
        } else {
            4
        };
        self.press_time = self.settings.hold_delay;
        self.paw = 3;
        self.held_anchor = true;
        self.tap = PLANTED;
        self.hold_stretch = 0.;
        self.effects.impact = 0.;
    }

    pub(crate) fn has_primary_sample(&self) -> bool {
        self.from_press.is_some()
            || self.from_release.is_some()
            || self.press_peak > 0.
            || self.replaced_peak > 0.
    }

    pub fn primary_offsets(&mut self, press: Option<Vec2>, release: Option<Vec2>) {
        self.from_press = press.map(|v| v / self.density);
        self.from_release = release.map(|v| v / self.density);
        self.press_peak = 0.;
        self.replaced_peak = 0.;
    }

    // Keep this scalar independent of the net vector. Using the maximum
    // as a direction would turn the cat towards a point already passed.
    pub(crate) fn primary_peaks(&mut self, pixels: f32, replaced: f32) {
        self.press_peak = pixels / self.density;
        self.replaced_peak = replaced / self.density;
    }

    /// Sample in seconds, physical screen pixels, L/R/M bits, and signed
    /// Windows wheel deltas (+120 up). Substep impulses only once per sample.
    pub fn advance(
        &mut self,
        dt: f32,
        dx: f32,
        dy: f32,
        buttons: u8,
        wheel: i32,
    ) -> (Pose, f32, f32) {
        if !self.settings.actions_enabled {
            return (pose::stand(), -PI * 0.25, 0.);
        }
        let dt = dt.clamp(0.0001, 0.1);
        self.released_drag = None;
        // Input distances use the same logical pixel scale as the panel.
        // Keep the true screen coordinates untouched for hit testing. The
        // follow spring converts back only once, at final presentation.
        let (dx, dy) = (dx / self.density, dy / self.density);
        // A physical tick breaks a drag pause even if its roll is disabled.
        self.speech.wheel = wheel.signum();
        self.speech.advance_click_clock(dt);
        // Decide before substepping. A single pixel after a pause can
        // lengthen the slow-walk grace period inside the first substep.
        if !self.settings.reposition
            || buttons != 0
            || wheel != 0
            || self.roll.active
            || self.resting_on_ground()
            || self.returning_to_sleep()
            || self.loading
            || self.tap < 1.
        {
            self.resume_from_stance = None;
        } else if self.travelled
            // Combine successive tiny ticks, never two isolated adjustments
            // separated by another full rest. Respect sparse mouse cadence.
            && (self.resume_from_stance.is_none()
                || self.stance_age > (0.4 + self.sparse_extension()).max(self.settings.resume_hold_s))
            && self.ground.reverse == 0.
            && self.since_travel > self.settings.return_delay.max(0.4) + self.sparse_extension()
            && (dx != 0. || dy != 0.)
        {
            // The previous stroke has ended. Keep the fresh displacement
            // through all substeps, even across separate one-pixel packets.
            self.trail = Vec2::ZERO;
            // The first pixel can arrive halfway through repositioning,
            // before the ordinary movement threshold accepts this stroke.
            self.aim = self.yaw;
            self.resume_from_stance = Some(Vec2::ZERO);
        }
        if buttons != 0 || wheel != 0 || !self.returning_to_sleep() || self.top_reach() == 0. {
            self.seated_return = 0.;
        } else if dx.hypot(dy) > 190. * self.pixels_per_unit * 0.8 {
            self.seated_return = if self.settings.sit && self.rest < self.tucked_after() {
                self.top_reach() * curve(0., 0.55, self.rest - self.sit_at())
            } else {
                0.
            };
        }
        self.sample_leap(dx, dy);
        // On a long upward throw out of sleep, the cat rolls up from
        // behind the pointer. Measure the whole sample before substepping.
        if wheel != 0
            && self.settings.accepts_scroll(wheel)
            && !self.roll.active
            && self.effects.sleep > 0.6
            && self.buttons | buttons == 0
            && !self.caret_clearance()
            && dx.abs() < -0.35 * dy
        {
            let travel = -dy / (190. * self.pixels_per_unit);
            if travel > 0.8 {
                self.roll.wake_age = Some(0.);
                self.roll.units_per_s = 4500. * curve(0.5, 1.5, travel);
            }
        }
        let held_mask = if self.desktop_overlay { 7 } else { 1 };
        self.fresh_press = (self.buttons & held_mask) == 0 && (buttons & held_mask) != 0;
        let n = (dt * 120.).ceil() as u32;
        let step = vec2(dx, dy) / n as f32;
        // A release packet can include the final leg of a drag. Only
        // travel after the physical release can start a shake. Without an
        // exact up coordinate the first known free sample starts next tick.
        let free = self.raw_stroke.take().unwrap_or(vec2(dx, dy));
        let free_step = match self.buttons {
            0 => free / n as f32,
            1 => self.from_release.unwrap_or_default() / n as f32,
            _ => Vec2::ZERO,
        };
        for i in 0..n {
            self.step(
                dt / n as f32,
                step,
                free_step,
                free / n as f32,
                buttons & 7,
                if i == 0 { wheel } else { 0 },
            );
        }
        if let Some(age) = &mut self.roll.wake_age {
            *age += dt;
        }
        if !self.desktop_overlay {
            self.sample_drag_turn(vec2(dx, dy), dt, wheel);
        }
        self.from_press = None;
        self.from_release = None;
        self.speech.delta = vec2(dx, dy);
        let moved_in_drag = self.dragging && self.press_peak > 0.;
        self.press_peak = 0.;
        self.replaced_peak = 0.;
        self.update_speech(dt, step != Vec2::ZERO || moved_in_drag);
        self.press_after_wheel = false;
        (self.body.pose, self.yaw, self.roll.angle)
    }

    fn step(
        &mut self,
        dt: f32,
        delta: Vec2,
        free_step: Vec2,
        pointer: Vec2,
        buttons: u8,
        wheel: i32,
    ) {
        self.time = (self.time + dt) % (TAU * 100.);
        // Measured sleeping rhythm is ~0.288 Hz. Integrate phase so changing
        // pace or waking in the middle of a breath never jumps to a new pose.
        let awake_rate = TAU / self.settings.awake_breath_s;
        let sleeping_rate = TAU / self.settings.sleep_breath_s;
        self.breath = (self.breath
            + dt * (awake_rate + (sleeping_rate - awake_rate) * self.effects.sleep))
            .rem_euclid(TAU);
        self.since_travel = (self.since_travel + dt).min(4.);
        self.purr = (self.purr - dt).max(0.);
        self.fall = (self.fall - dt).max(0.);
        self.voice = (self.voice - dt).max(0.);
        self.wake = (self.wake - self.wake_step(dt)).max(0.);
        self.release = (self.release - dt * 4.9).max(0.);
        self.drag_rebound = (self.drag_rebound - dt * 3.5).max(0.);
        // Scrolling away ends text clearance even if roll animation is off.
        let roll_input = if self.settings.accepts_scroll(wheel) {
            wheel
        } else {
            0
        };
        if roll_input != 0 && !self.roll.active && self.yaw.sin().abs() > 0.18 {
            self.side = self.yaw.sin().signum();
        }
        let wake_age = self.roll.wake_age;
        let previous_angle = self.roll.angle;
        let was_rolling = self.roll.active;
        self.roll.step(
            roll_input,
            dt,
            self.settings.scroll_tail,
            self.settings.scroll_speed,
            self.settings.scroll_turns,
            self.ball.orientation.is_some() || delta != Vec2::ZERO,
        );
        // Unfold over the actual landing patch. A fresh stroke can leave
        // immediately, but a stationary return waits for all four pads.
        if self.desktop_overlay && was_rolling && !self.roll.active {
            self.hold_idle_origin();
            self.turn = 0.;
        }
        // A one-off wake interruption starts the short rest clock at
        // the throw, not at touchdown. A new stroke gets the usual delay.
        if let Some(age) = wake_age
            && !self.roll.active
            && self.returning_to_sleep()
            && self.since_travel + 0.04 >= age
        {
            self.rest = age.min(0.5);
        }
        // A reversal from rest starts at the first physical pixel. Travel
        // may qualify only on the last one of several small movements.
        let restart = self.travelled
            && self.ground.reverse == 0.
            && self.since_travel > 0.4 + self.sparse_extension()
            && !self.resting_on_ground()
            && self.buttons == 0;
        let displacement = self.rest_delta + delta;
        self.track(delta, dt, buttons);
        self.reverse(
            delta,
            buttons,
            (restart && self.since_travel == 0.).then_some(displacement),
        );
        if self.roll.active
            || self.needs_clearance()
            || self.loading
            || self.pointer.resizing()
            || self.purr > 0.
            || self.fall > 0.
            || !self.settings.dash
            || self.settings.follow_delay() == 0
        {
            self.ground.rush = ground::Rush::default();
        }
        self.actions(dt, delta, free_step, buttons, wheel);
        let stride = if self.desktop_overlay { pointer } else { delta };
        self.push.advance(
            dt,
            stride / self.pixels_per_unit,
            self.pushing() && !self.roll.active && self.fall == 0.,
            self.drag_mix,
            self.drag_rebound,
            self.recovery.gentle && self.turn.abs() > 0.30,
        );
        self.ground.rush.step(dt * self.settings.dash_speed);
        self.pointer_step(dt);
        self.recover_step(dt);
        if !self.steer_hold(dt) {
            self.steer(dt, pointer);
        }
        self.footwork(delta, dt);
        self.ball.step(
            &self.roll,
            previous_angle,
            self.yaw,
            self.ground.step,
            delta != Vec2::ZERO,
            dt,
        );
        self.idle_timers(dt);
        self.pose(dt);
    }

    fn movement_threshold(&self) -> f32 {
        if self.rest >= self.tucked_after() {
            self.settings.wake_px
        } else if self.settings.sit && self.rest >= self.sit_at() {
            self.settings.sit_move_px
        } else {
            self.settings.move_px
        }
    }

    pub(crate) fn resumes_from_idle(&self, delta: Vec2) -> bool {
        delta != Vec2::ZERO && (self.rest_delta + delta).length() > self.movement_threshold()
    }

    fn track(&mut self, delta: Vec2, dt: f32, buttons: u8) {
        // A shallow diagonal can arrive as separate X and Y pixels with
        // hundreds of milliseconds between them. During a slow stroke,
        // forget old headings by distance instead of between pixels.
        let continuing = self.since_travel < 0.4 + self.sparse_extension();
        let decay =
            if continuing && self.speed < 35. && buttons == 0 && delta.length_squared() <= 2.1 {
                delta.length() * 0.12
            } else {
                7. * dt
            };
        self.trail = self.trail * (-decay).exp() + delta;
        let len = self.trail.length();
        self.trail *= (12. / len.max(12.)).min(1.);
        // A wait pointer can be changed by an app with no user action.
        // Its temporary pose must not restart an interrupted nap.
        let activity =
            buttons != 0 || self.voice > 0. || self.roll.active || self.pointer.resizing();
        // Net displacement starts a walk even if slow, sparse mouse ticks
        // decay out of the steering filter. Opposing jitter cancels out.
        self.rest_delta += delta;
        let tucked = self.rest >= self.tucked_after();
        let threshold = self.movement_threshold();
        let excursion = self.rest_delta.length();
        // A slow hand can take a third of a second to cross one pixel.
        // Extend a walk for net progress along or across its heading.
        // An alternating pair of ticks must not keep resetting rest.
        let forward = vec2(self.aim.sin(), self.aim.cos() * GROUND_Y).normalize_or_zero();
        let along = self.rest_delta.dot(forward);
        // A slow right angle can take longer than the return delay to
        // cover the ordinary movement threshold. Recognize a short lateral
        // chord in a narrow band around perpendicular. Beyond that
        // band a rearward tick belongs to the retreat planner.
        let lateral = self.resume_from_stance.is_none()
            && !self.ground.backing
            && excursion >= 1.5
            && along > -0.18 * excursion;
        let creeping = continuing && excursion >= 0.9 && (along > 0.18 * excursion || lateral);
        let following = self.since_travel < 0.15 && len >= 1. && along > 0.;
        let keep_walking = (following || creeping) && delta.dot(self.rest_delta) > 0.;
        let mut travel = delta != Vec2::ZERO && (keep_walking || excursion > threshold);
        self.stance_age = (self.stance_age + dt).min(2.);
        if let Some(span) = &mut self.resume_from_stance {
            if delta != Vec2::ZERO {
                self.stance_age = 0.;
            }
            *span += delta;
            if span.length() > self.settings.resume_turn_px {
                // The previous substep may already have cleared rest_delta
                // while holding the old heading. Honor the completed stroke
                // now, before another return can consume its next pixel.
                // A real retreat still needs the backward planner's
                // complete distance. Use its lateral margin here too.
                if !travel
                    && span.length() > threshold
                    && delta != Vec2::ZERO
                    && span.dot(forward) > -0.28 * span.length()
                {
                    travel = true;
                    self.trail = *span;
                }
                self.resume_from_stance = None;
            }
        }
        if travel {
            self.travelled = true;
            let direction = if len < 1. {
                self.rest_delta
            } else {
                self.trail
            };
            // A tiny adjustment can wake the walk cycle without sending
            // the whole cat through a half-turn. The next tick keeps the
            // fresh trail if the user really meant to start a new stroke.
            self.aim = if self.resume_from_stance.is_some() {
                self.yaw
            } else {
                direction.x.atan2(direction.y / GROUND_Y)
            };
            self.since_travel = 0.;
            self.rest_delta = Vec2::ZERO;
        }
        let instant = if travel {
            delta * (1. / dt).min(4000. / delta.length().max(0.0001))
        } else {
            Vec2::ZERO
        };
        self.velocity = self.velocity.lerp(instant, 1. - (-27. * dt).exp());
        self.lag = self.lag.lerp(self.velocity, 1. - (-9. * dt).exp());
        // Filtering the vector before its magnitude keeps one-pixel ticks
        // from alternately starting and stopping the feet at low speed.
        follow(&mut self.speed, self.velocity.length(), 24., dt);

        if activity || self.loading || !self.settings.wake {
            self.wake = 0.;
        } else if tucked && travel {
            self.wake_sleep = self.effects.sleep;
            // Leave a nudge window above even the largest configured threshold.
            // Continued movement below is measured from this point, not from rest.
            let chase_at = (threshold + 8.).max(26.);
            self.wake = if excursion > chase_at { 0. } else { WAKE_S };
            self.wake_delta = Vec2::ZERO;
        } else if self.wake > 0. && delta != Vec2::ZERO {
            let first = self.wake_delta == Vec2::ZERO;
            self.wake_delta += delta;
            let distance = self.wake_delta.length();
            if distance > 26. || (distance > 8. && instant.length() > 260.) {
                self.wake = 0.;
            } else if first && self.wake >= WAKE_S - self.wake_step(dt) * 1.01 && distance <= 8. {
                // An initiating nudge may span several integration substeps.
                self.wake = WAKE_S;
            }
        }
        // A small wake-up nudge moves the eyes before the whole body.
        // Do not turn the curled-up cat through the direction of the nudge.
        if self.wake > 0. || (activity && !travel && (tucked || self.rest_approach() > 0.)) {
            self.aim = self.yaw;
        }
        if !self.settings.quick_nap || !self.settings.sleep {
            self.drowsy = false;
        } else if (travel || activity) && self.effects.sleep > 0.8 {
            self.drowsy = true;
            self.active_duration = 0.;
        }
        if self.drowsy {
            // A click, a jump or a single roll does not count as sustained
            // usage. A real chase or a sustained drag returns to normal rest.
            if buttons != 0 || self.since_travel < 0.14 || self.roll.active {
                self.active_duration += dt;
            } else {
                self.active_duration = (self.active_duration - dt * 1.5).max(0.);
            }
            if self.active_duration > self.settings.nap_cancel {
                self.drowsy = false;
            }
        }
        let animating = self.desktop_overlay
            && (self.tap < 1. || self.pouncing || self.purr > 0. || self.fall > 0.);
        let next_rest = if self.settings.sit {
            self.sit_at()
        } else {
            self.tucked_after()
        };
        // Columbia begins folding the front paws before the nominal
        // sit time. Hold that first visible frame until the turn and
        // the final foot transfer have both finished, including short naps.
        let onset = if self.directional_sit && self.settings.sit {
            (next_rest - crate::columbia::SIT_LEAD).max(0.)
        } else {
            next_rest
        };
        let waiting = self.settings.reposition
            && self.since_travel <= self.settings.return_delay + self.sparse_extension() + dt;
        // Draw once after a real quiet interval. Active play keeps
        // resetting the clock and must not sample once per display tick.
        let vary =
            self.desktop_overlay && !self.settings.follow_enabled && self.settings.toy_random;
        if vary && self.rest < 0.15 && self.rest + dt >= 0.15 {
            self.parked_tempo = self.twitch.random() as f32 * 2. - 1.;
        }
        let rest_step = if vary && self.rest >= 0.15 {
            dt * (1. + self.parked_tempo * self.settings.parked_idle_variation / 100.)
        } else {
            dt
        };
        let replant = self.desktop_overlay
            && self.settings.follow_enabled
            && (self.recovery.collecting()
                || self.recovery.pivoting
                || waiting
                || self.idle_travelling())
            && self.rest <= onset
            && self.rest + rest_step >= onset;
        self.rest = if travel || activity || animating {
            0.
        } else if replant {
            self.rest
        } else {
            (self.rest + rest_step).min(3600.)
        };
    }

    #[cfg(windows)]
    pub(crate) fn starts_drag(&self, text: bool, span: Vec2, peak: f32) -> bool {
        self.dragged(
            text,
            (span / self.density).length().max(peak / self.density),
        )
    }

    fn dragged(&self, text: bool, distance: f32) -> bool {
        let cfg = &self.settings;
        if text {
            cfg.text && distance > cfg.select_px
        } else {
            cfg.drag && distance > cfg.drag_px
        }
    }

    fn actions(&mut self, dt: f32, delta: Vec2, free_step: Vec2, buttons: u8, wheel: i32) {
        let down = buttons & !self.buttons;
        let nap = self.returning_to_sleep();
        let cfg = &self.settings;
        // A fast drag may have no held sample beyond the threshold. Use
        // the two exact edges, never movement that happened after release.
        let replaced = std::mem::take(&mut self.replaced_peak);
        // Native desktop input reports the span of a whole gesture. A
        // second button may join or leave it without changing its origin.
        let drag_mask = if self.desktop_overlay { 7 } else { 1 };
        let held = buttons & drag_mask != 0;
        let was_held = self.buttons & drag_mask != 0;
        let releasing = was_held && !held && self.from_release.is_some();
        let final_span = if releasing {
            self.from_press
                .map_or(0., |d| d.length().max(self.press_peak))
        } else {
            0.
        };
        if !self.dragging && self.dragged(self.text_press, final_span.max(replaced)) {
            self.released_drag = Some(self.text_press);
            self.dragging = true;
            self.effects.impact = 0.;
            // Cancel this gesture before queuing any other button that
            // went down in the same sample as the primary release.
            self.pending.clear();
            self.tap = 1.;
            self.purr = 0.;
            self.held_anchor = false;
            self.release = 0.;
        }
        self.clearance_left = (self.clearance_left - dt).max(0.);
        if self.dragging && !held {
            self.drag_rebound = if self.moving_press { 0. } else { 1. };
            self.released_text = self.text_press;
            self.clearance_left = if self.released_text {
                cfg.selection_tail
            } else {
                cfg.drag_tail
            };
            self.release_delta = Vec2::ZERO;
        }
        if self.clearance_left > 0. {
            // Substeps share the same physical mouse sample. An exact
            // release coordinate already includes all post-release motion.
            if let Some(d) = self.from_release {
                self.release_delta = d;
            } else {
                self.release_delta += delta;
            }
            let enabled = if self.released_text {
                cfg.text
            } else {
                cfg.drag
            };
            if down != 0 || wheel != 0 || !enabled || self.release_delta.length() > cfg.release_px {
                self.clearance_left = 0.;
            }
        }
        // Ignore all travel before the button went down. A fast drag can
        // already be over the threshold before the very first paint.
        if held && !was_held {
            self.text_press = self.on_caret && buttons & 1 != 0;
            self.drag = self.from_press.unwrap_or(Vec2::ZERO);
            self.dragging = false;
        } else if !held {
            self.text_press = false;
            self.dragging = false;
        } else if !self.fresh_press && (self.desktop_overlay || buttons == 1) {
            // A display handoff resets chase deltas, not the press origin.
            // Prefer its actual span, in the current monitor's logical pixels.
            self.drag = self.from_press.unwrap_or(self.drag + delta);
        }
        if held && (self.desktop_overlay || buttons == 1) {
            self.dragging |= self.dragged(self.text_press, self.drag.length().max(self.press_peak));
        }
        let scrolling = wheel != 0 && cfg.accepts_scroll(wheel);
        let mut following = None;
        if down != 0 && cfg.strike_enabled && !self.moving_press {
            // The queue stores the physical trigger, including a distinct
            // middle button. A chord upgrades the newest unplayed press,
            // never the previous click in a double-click sequence.
            let chord = down & 3 != 0 && buttons & 3 == 3 && cfg.accepts_key(3);
            let source = if chord {
                3
            } else if down & 4 != 0 && cfg.accepts_key(4) {
                4
            } else if down & 1 != 0 && cfg.accepts_key(1) {
                1
            } else if down & 2 != 0 && cfg.accepts_key(2) {
                2
            } else {
                0
            };
            if source != 0 && !self.dragging && self.fall <= 0. {
                let previous = self.buttons & 3;
                let upgrade = chord
                    && self.press_time < cfg.chord_ms as f32 / 1000.
                    && matches!(previous, 1 | 2)
                    && if previous == 1 {
                        cfg.left_click
                    } else {
                        cfg.right_click
                    };
                if scrolling && self.press_after_wheel {
                    // Keep a fresh press for landing, never an interrupted
                    // strike or a chord upgrade from before the wheel.
                    following = Some(Press {
                        source,
                        repeat: false,
                    });
                } else if upgrade && self.pending.back().is_some_and(|p| p.source == previous) {
                    *self.pending.back_mut().unwrap() = Press {
                        source: 3,
                        repeat: false,
                    };
                } else if upgrade
                    && self.pending.is_empty()
                    && self.source == previous
                    && self.tap < CONTACT
                {
                    self.source = 3;
                    self.repeat_tap = false;
                    self.paw = 3;
                } else {
                    if self.pending.len() == 3 {
                        // cat-cursor react() keeps the next two strikes
                        // in order and replaces only the most distant one.
                        self.pending.pop_back();
                    }
                    let repeat = !scrolling && self.speech.repeated(source, cfg.combo_ms / 1000.);
                    self.pending.push_back(Press { source, repeat });
                }
                // A chord replaces the previous single in the caption and
                // combo history immediately, even if its paws are queued.
                self.speech.press = source;
                self.press_time = 0.;
                self.held_anchor = false;
                self.purr = 0.;
                self.release = 0.;
            }
        }
        if buttons != 0 {
            self.press_time += dt;
        } else {
            if self.buttons != 0 && self.held_anchor && !self.roll.active {
                self.release = 1.;
            }
            self.press_time = 0.;
            self.held_anchor = false;
        }
        self.buttons = buttons;
        if self.dragging || scrolling || self.fall > 0. {
            self.pending.clear();
            self.pending.extend(following);
            self.tap = 1.;
            self.purr = 0.;
            self.held_anchor = false;
        }
        // Only the pose waits for arrival. Input, combo history, captions
        // and drag activation consume the original button timestamps.
        if down != 0
            && self.recovery.pivoting
            && !self.pending.is_empty()
            && !self.recovery.collecting()
        {
            self.recovery.start(self.body.pose, true);
        }
        if !self.ground.rush.active()
            && !self.wait_for_reach
            && self.tap >= PLANTED
            && !self.recovery.collecting()
            && !self.roll.active
            && self.roll.tuck < 0.3
            && let Some(press) = self.pending.pop_front()
        {
            self.source = press.source;
            self.swing_id = self.swing_id.wrapping_add(1);
            self.repeat_tap = press.repeat;
            self.paw = press.source.min(3);
            self.hold_stretch = 0.;
            self.strike_aim =
                (self.since_travel < 0.11 || self.ground.rush.aiming()).then_some(self.aim);
            // Lift the same paw for a fresh stroke. Clear the previous
            // contact lines before the next windup starts.
            self.tap = if self.tap < 1. && !press.repeat {
                0.1
            } else {
                0.
            };
            self.effects.impact = 0.;
            self.body.kick(|p| p.squash -= 0.25);
        }
        let bound = match self.source {
            1 => buttons & 1 != 0 && cfg.left_click,
            2 => buttons & 2 != 0 && cfg.right_click,
            3 => buttons & 3 == 3 && cfg.chord,
            4 => buttons & 4 != 0 && cfg.middle_click,
            _ => false,
        } && self.pending.is_empty();
        self.held_anchor &= bound && cfg.hold;
        if self.tap < 1. {
            let duration = if self.paw == 3 {
                DOUBLE_PAW_S
            } else {
                SINGLE_S
            };
            let old = self.tap;
            // The last stroke of a double-click is still a quick tap
            // even when there is no third press waiting behind it.
            let speed = cfg.click_speed
                * if self.repeat_tap || !self.pending.is_empty() {
                    cfg.combo_speed
                } else {
                    1.
                };
            // Substeps can otherwise start the next swing before a
            // 30 Hz display has seen the first pad make contact.
            let rate = speed / duration;
            let windup = dt.min((CONTACT - old).max(0.) / rate);
            let mut recovery = 1.25 * rate;
            if !self.pending.is_empty() {
                recovery = recovery.min((PLANTED - CONTACT) * 30.);
            }
            let mut next = old + windup * rate + (dt - windup) * recovery;
            // Keep a possible long hold above the sphere until the hand
            // commits to a push or releases into the downstroke.
            if self.toy_windup && bound && old < CONTACT {
                next = next.min(0.29);
            }
            if bound && cfg.hold && old <= PLANTED {
                next = next.min(PLANTED);
                self.held_anchor = self.press_time >= cfg.hold_delay && next >= CONTACT;
            }
            self.tap = next.min(1.);
            if cfg.impact_fx && old < CONTACT && self.tap >= CONTACT {
                self.effects.impact = 1.;
            }
        }
        // The bow starts only after contact and the user's hold delay.
        // Preserve its actual depth through the return part of the slap.
        let releasing_bow = buttons == 0 && (CONTACT..1.).contains(&self.tap);
        let starting_drag = self.dragging && self.drag_mix < 0.7;
        if self.held_anchor && self.tap < 1. && !self.dragging {
            self.hold_stretch = (self.hold_stretch + dt).min(0.24);
        } else if !cfg.hold || !(releasing_bow || starting_drag) {
            self.hold_stretch = 0.;
        }
        if buttons == 0 && !self.roll.active && self.fall == 0. && self.purr == 0. {
            let shake = if self.desktop_overlay {
                self.hand_shake.step(free_step, dt, cfg)
            } else {
                let x = self.strokes[0].step(free_step.x, dt, cfg);
                let y = self.strokes[1].step(free_step.y, dt, cfg);
                x.max(y)
            };
            if shake != 0 {
                self.spin_from = self.yaw;
                self.turn = 0.;
                self.turn_side = 0.;
                self.turn_lag = 0.;
                self.wake = 0.;
            }
            match shake {
                2 => {
                    self.fall = FALL_S;
                    self.voice = 0.;
                    self.tap = 1.;
                    self.pending.clear();
                }
                1 => self.purr = PURR_S,
                _ => {}
            }
        } else {
            self.strokes = Default::default();
            self.hand_shake = Default::default();
        }
        let over_text = self.caret_clearance();
        let pushing = self.pushing();
        let fx = &mut self.effects;
        fx.impact = if self.dragging || self.roll.active || self.fall > 0. || self.purr > 0. {
            0.
        } else {
            (fx.impact - dt * 1000. / cfg.impact_ms).max(0.)
        };
        let free = 1. - self.roll.tuck;
        follow(
            &mut fx.drag,
            if self.dragging && !self.text_press {
                free
            } else {
                0.
            },
            14.,
            dt,
        );
        // File and text gestures have independent triggers but share the
        // same reach. An I-beam hover alone never plants the forepaws.
        if buttons != 0 || self.roll.active || wheel != 0 || self.fall > 0. || self.purr > 0. {
            self.drag_rebound = 0.;
            if !self.dragging {
                self.drag_mix = 0.;
            }
        }
        follow(&mut self.drag_mix, if pushing { free } else { 0. }, 12., dt);
        follow(&mut fx.text, if over_text { free } else { 0. }, 14., dt);
        follow(
            &mut fx.hold,
            if bound && cfg.hold && !self.dragging && self.tap < 1. {
                curve(cfg.hold_delay * 0.52, cfg.hold_delay, self.press_time) * free
            } else {
                0.
            },
            18.,
            dt,
        );
        follow(
            &mut fx.loading,
            if self.thinking {
                1.
            } else if self.loading && buttons == 0 && self.tap >= 1. && self.fall == 0. {
                free
            } else {
                0.
            },
            12.,
            dt,
        );
        follow(&mut fx.meow, curve(0., 0.36, self.voice) * free, 18., dt);
        fx.happy = envelope(PURR_S - self.purr, 0., 0.2, 2.3, PURR_S);
        fx.dizzy = envelope(FALL_S - self.fall, 0.28, 0.57, 3.02, FALL_S);
        fx.sleep = if nap {
            curve(cfg.nap_after - 0.5, cfg.nap_after, self.rest)
        } else if cfg.sleep {
            curve(
                cfg.sleep_after,
                cfg.sleep_after + cfg.sleep_blend_s,
                self.rest,
            )
        } else {
            0.
        };
    }

    // Take the last steps into the resting three-quarter view *before*
    // planting the paws. Keep a clear space for the pointer during sleep.
    fn rest_approach(&self) -> f32 {
        if self.settings.reposition && self.settings.sit && !self.dragging {
            if self.returning_to_sleep() {
                let sit = self.sit_at();
                let window = (sit / 2.).min(1.);
                curve(-1.30 * window, -0.38 * window, self.rest - sit)
            } else {
                curve(-1.65, -0.42, self.rest - self.sit_at())
            }
        } else {
            0.
        }
    }

    fn holding_stance(&self) -> bool {
        !self.ground.backing
            && ((self.resume_from_stance.is_some()
                && self.stance_age < self.settings.resume_hold_s)
                || self.pending_retreat())
    }

    // Steering and the reposition caption share the same physical clock.
    // A short nudge can pause the spring after the rest timer has elapsed.
    fn returning_to_stance(&self) -> bool {
        self.settings.reposition
            && !self.ground.backing
            && !self.holding_stance()
            && self.since_travel > self.settings.return_delay + self.sparse_extension()
    }

    // Complete the forward step before turning to face the wall. Its
    // landing clock also controls the clearance around the trailing tail.
    pub(crate) fn wall_landing(&self) -> f32 {
        if !self.settings.edge
            || !self.settings.reposition
            || self.buttons != 0
            || self.tap < 1.
            || self.needs_clearance()
            || self.loading
            || self.roll.active
            || self.top_reach() > 0.
            || self.pointer.reach > 0.01
        {
            return 0.;
        }
        self.ground.forward_stop
            * curve(0.08, 0.85, self.edge.x.abs())
            * curve(0.46, 0.26, self.since_travel)
    }

    pub(crate) fn crossing(&self) -> f32 {
        if self.settings.reposition {
            self.ground.rush.crossing()
        } else {
            0.
        }
    }

    pub(crate) fn tail_wall(&self) -> f32 {
        self.edge.x * self.wall_landing()
    }

    pub(crate) fn side_run(&self) -> f32 {
        self.settings.edge_glide
            * self.ground.parallel
            * (self.wall_landing() * 1.30).min(1.)
            * curve(0., 64., self.settings.follow_delay() as f32)
            * curve(0.4, 0.95, self.edge.x.abs())
    }

    pub(crate) fn heading(&self) -> f32 {
        self.yaw
    }

    // Hand the new bearing back to the gait before the next sample.
    // The rear-foot transfer already owns deceleration and acceleration.
    pub(crate) fn step_around_heel(&mut self, yaw: f32, goal: f32) {
        self.yaw = yaw;
        self.aim = goal;
        self.turn = 0.;
        self.turn_side = 0.;
        self.ground.backing = false;
        if yaw.sin().abs() > 0.1 {
            self.side = yaw.sin().signum();
        }
    }

    pub(crate) fn pivoting_after_travel(&self) -> bool {
        (self.travelled && self.recovery.pivoting)
            || (self.settings.idle_position != 0 || self.settings.idle_gap > 0.)
                && self.idle_travelling()
    }

    // The spiral eyes fade in after the spin begins and fade out during
    // recovery. Use the whole clip, including the last step back to standing.
    pub(crate) fn fallen(&self) -> bool {
        self.fall > 0.
    }

    pub(crate) fn roll_tuck(&self) -> f32 {
        self.roll.tuck
    }

    pub(crate) fn rolling(&self) -> bool {
        self.roll.active
    }

    pub(crate) fn start_desktop(&mut self) {
        self.desktop_overlay = true;
        // A freshly opened panel has not already waited for a return.
        self.since_travel = 0.;
    }

    // Use the same bearing from the end of the last stride through the
    // seated and sleeping poses. A screen diagonal must be unprojected
    // before taking its angle on the desk.
    fn idle_heading(&self) -> f32 {
        if let Some(side) = crate::settings::direction(self.settings.idle_position) {
            return (-side.x).atan2(-side.y / GROUND_Y);
        }
        if self.settings.follow_position != 0 && self.follow_offset.length() > 0.5 {
            return self.follow_offset.x.atan2(self.follow_offset.y / GROUND_Y);
        }
        if self.directional_sit {
            let side = self.aim.sin();
            if side.abs() > 0.12 {
                return side.signum() * (1.08 * side.abs()).max(0.55);
            }
        }
        -PI * 0.25
    }

    pub(crate) fn change_idle_target(&mut self) {
        self.clear_idle_route();
        if self.rest > 0.
            && self.buttons == 0
            && self.tap >= 1.
            && self.fall <= 0.
            && !self.roll.active
            && !self.pouncing
        {
            // Get up at the current location before turning towards the new one.
            self.hold_idle_origin();
            self.aim = self.yaw;
            self.rest = 0.;
            self.since_travel = 0.;
            self.drowsy = false;
            self.recovery = recovery::Recovery::default();
        }
    }

    fn steer(&mut self, dt: f32, pointer: Vec2) {
        self.returning_home = false;
        // Integrate whole-body turns independently of the steering spring.
        // Keep the current yaw if the user interrupts a purr with a click.
        if self.wake > 0. {
            self.turn = 0.;
            self.turn_side = 0.;
            follow(&mut self.turn_lag, 0., 12., dt);
            return;
        }
        if self.fall > 0. {
            let align = wrap(FRAC_PI_2 * self.side - self.spin_from);
            self.yaw = wrap(
                self.spin_from
                    + (2. * TAU * self.side + align) * curve(0., 0.88, FALL_S - self.fall),
            );
            return;
        }
        if self.pouncing
            && let Some(heading) = self.destination
        {
            self.steer_pounce(heading, dt);
            return;
        }
        if self.desktop_overlay && self.pushing() && !self.roll.active && self.purr <= 0. {
            self.steer_grip(dt, pointer);
            return;
        }
        let seated = self.desktop_overlay
            && self.resting_on_ground()
            && self.buttons == 0
            && self.tap >= 1.
            && !self.roll.active
            && self.purr <= 0.
            && !self.loading;
        let unfolding = self.desktop_overlay
            && !self.roll.active
            && self.roll.tuck > 0.
            && self.since_travel > 0.
            && self.tap >= 1.
            && self.buttons == 0;
        if seated
            || unfolding
            || self.recovery.collecting()
            || self.drag_rebound > 0.28 && self.push.weight() > 0. && self.since_travel > 0.
        {
            self.turn = 0.;
            self.turn_side = 0.;
            follow(&mut self.turn_lag, 0., 12., dt);
            return;
        }
        if self.purr > 0. {
            self.yaw =
                wrap(self.spin_from + self.side * TAU * curve(0.35, 2.2, PURR_S - self.purr));
            return;
        }
        // Start the pivot on the very first guided stride. Keep click,
        // roll, shake and drag control in their respective state machines.
        if let Some(heading) = self.destination
            && !self.roll.active
            && self.tap >= 1.
            && (self.buttons == 0 || self.moving_press)
            && !self.loading
            && !self.pointer.resizing()
        {
            self.aim = heading;
            if self.desktop_overlay && self.at_destination {
                // The last packet may switch the target from the approach
                // heading to the pointer. Finish the braking stride first.
                if self.since_travel < 0.15 || self.recovery.busy {
                    self.turn = 0.;
                    self.turn_side = 0.;
                    follow(&mut self.turn_lag, 0., 12., dt);
                    return;
                }
                self.turn_home(heading, dt);
                return;
            }
            let step = desktop_turn(self.yaw, heading, self.settings.turn_rate, dt);
            self.yaw = wrap(self.yaw + step);
            self.turn = step / dt;
            self.turn_side = 0.;
            if heading.sin().abs() > 0.15 {
                self.side = heading.sin().signum();
            }
            follow(&mut self.turn_lag, self.turn.clamp(-9., 9.), 12., dt);
            return;
        }
        let mut goal = self.aim;
        let mut rate = 6. + curve(40., 300., self.speed) * 11.;
        if self.ground.backing && self.since_travel < 0.2 {
            goal = self.ground.bearing;
            rate = 11.;
        }
        if self.roll.wake_age.is_some() {
            goal = self.aim;
            rate = 24.;
        } else if self.roll.active {
            // Stationary wheel gestures show a three-quarter view. During
            // travel the ball controls rotation, and yaw sets the exit pose.
            if self.ball.orientation.is_some() {
                goal = if self.ball.touching_down() {
                    self.aim
                } else {
                    self.yaw
                };
                rate = 9.;
            } else {
                goal = self.side * 1.06;
                rate = 14.;
            }
        } else if self.tap < 1. {
            // A moving press must finish turning towards the target before
            // contact. A stationary press keeps the already settled view.
            goal = self.strike_aim.unwrap_or(self.yaw);
            rate = 19.;
        } else if self.holding_stance() {
            // Let a new stroke interrupt the idle turn, without ending
            // the rest clock on a tiny adjustment.
            goal = self.yaw;
        } else if self.returning_to_stance()
            || self.dragging && self.speed < 20. && !self.recovery.gentle
        {
            // Blend into the resting direction after the last stroke.
            // The rotation spring below already provides the deceleration.
            let settle = curve(
                0.,
                0.095,
                self.since_travel - self.settings.return_delay - self.sparse_extension(),
            );
            let keep_bearing = self.directional_sit && self.settings.sit && !self.dragging;
            let mut resting = self.rest_approach();
            rate = 5.5;
            if keep_bearing {
                // Retain the direction of the last stroke through rest. Relax
                // the shoulders slightly, without ever switching flanks.
                goal = self.aim - 0.475 * self.aim.sin() * settle;
            } else {
                let face = if !self.travelled {
                    0.
                } else if self.aim.sin() > 0.01 {
                    0.65
                } else {
                    -0.65
                };
                goal = self.aim + wrap(face - self.aim) * settle;
                if self.dragging {
                    goal = self.yaw;
                }
                if self.caret_clearance() && !self.dragging {
                    goal = self.side * 0.82;
                }
                let center = -std::f32::consts::FRAC_PI_4;
                let finish = if self.returning_to_sleep()
                    && !self.dragging
                    && !self.caret_clearance()
                    && self.settings.sit
                {
                    // In a brief wake the long forward landing holds its
                    // bearing, then turns in a single step before sitting.
                    // Compress the approach, keeping the nap clock intact.
                    let forward = self.ground.forward_stop;
                    goal = self.aim - 0.18 * self.aim.cos().powi(3) * settle * (1. - forward);
                    // An oblique throw has more lateral travel to brake.
                    let lateral = self.aim.sin().abs() / GROUND_Y;
                    let wait = 0.45 * curve(0., 0.5, lateral);
                    resting += forward * (curve(wait, wait + 0.4, resting) - resting);
                    rate += 3.5 * forward;
                    center + 0.17 * (self.aim - center).sin()
                } else {
                    center
                };
                goal += wrap(finish - goal) * resting;
            }
            if self.loading {
                goal = self.side * 0.33;
            }
            if self.voice > 0. {
                goal = self.side * 0.21;
            }
            if !keep_bearing
                && self.stretching()
                && !self.loading
                && self.voice <= 0.
                && self.rest_visible()
            {
                goal = if resting > 0.9 {
                    -1.08
                } else {
                    self.side * 1.08
                };
            }
        } else if goal.sin().abs() > 0.15 {
            self.side = goal.sin().signum();
        }
        if let Some((side, age, edit, folded)) = self.drag_landing()
            && (edit || folded)
        {
            let fade =
                curve(0.53, 0.28, age) * side.abs() * if edit { self.edit_proximity() } else { 1. };
            if fade > 0. {
                self.side = side.signum();
                let angle = self.side
                    * if edit {
                        0.82 + 0.68 * curve(0.49, 0.31, age)
                    } else {
                        0.36 + 0.65 * curve(0.17, 0., age)
                    };
                if folded && !self.dragging && self.settings.drag_close > 0. {
                    self.aim = angle;
                }
                goal += wrap(angle - goal) * fade;
                rate += (18. - rate) * fade;
            }
        }
        if let Some(direction) = self.pointer.heading() {
            goal += wrap(direction - goal) * self.pointer.reach;
            rate = rate.max(12.);
        }
        // Steer toward a nearby border. Presentation also keeps the
        // visible silhouette inside the actual monitor bounds.
        if self.settings.edge && self.edge.length_squared() > 0.0001 && !self.roll.active {
            let top = self.top_reach();
            let normal = self.edge.x.atan2(self.edge.y);
            // The pointer can sit above the head. Present a side view
            // and reach for the handle, rather than facing off-screen.
            let edge_yaw = normal + wrap(1.00 * self.top_side - normal) * top;
            let bias = curve(0.06, 0.93, self.edge.x.abs().max(self.edge.y.abs())).max(top);
            // When the requested heading is directly away from a border,
            // tiny lateral jitter must not keep switching the chosen arc.
            let mut arc = wrap(edge_yaw - goal);
            if arc.abs() > 2.75 {
                let current = wrap(self.yaw - goal);
                let preferred = if current.abs() > 0.26 {
                    current.signum()
                } else {
                    self.side
                };
                if arc.signum() != preferred {
                    arc += preferred * TAU;
                }
            }
            goal += arc * bias * (1. - self.wall_landing());
            rate = rate.max(10. * bias);
        }
        if self.desktop_overlay
            && !self.recovery.busy
            && self.returning_to_stance()
            && self.buttons == 0
            && self.tap >= 1.
            && !self.roll.active
            && !self.loading
            && self.voice <= 0.
            && !self.needs_clearance()
            && !self.pointer.resizing()
            && self.pointer.reach < 0.01
            && self.drag_landing().is_none()
        {
            goal = self.idle_heading();
            self.plan_idle_return(goal);
            self.turn_home(goal, dt);
            return;
        }
        if !self.roll.active {
            rate *= self.settings.turn_rate;
        }
        let mut err = wrap(goal - self.yaw);
        if self.desktop_overlay {
            self.turn_side = 0.;
            // Shed angular momentum pointing away from the new goal.
            if self.turn * err < 0. {
                self.turn = 0.;
            }
        } else if err.abs() > 2.67 && self.turn_side == 0. {
            self.turn_side = if self.yaw.sin().abs() > 0.26 {
                -self.yaw.sin().signum()
            } else {
                err.signum()
            };
        }
        if err.abs() < 1.1 {
            self.turn_side = 0.;
        }
        if self.turn_side != 0. && err.abs() > 2.15 && err.signum() != self.turn_side {
            err += self.turn_side * TAU;
        }
        let mut velocity = rate * err.clamp(-1., 1.);
        if self.recovery.gentle && !self.ground.backing {
            let limit = gentle_rate(self.travel_speed(), self.settings.turn_rate);
            velocity = velocity.clamp(-limit, limit);
            self.turn = self.turn.clamp(-limit, limit);
        }
        follow(
            &mut self.turn,
            velocity,
            if self.recovery.gentle { 20. } else { 36. },
            dt,
        );
        let change = self.turn * dt;
        if change * err >= 0. && change.abs() >= err.abs() {
            self.yaw = wrap(goal);
            self.turn = 0.;
        } else {
            self.yaw = wrap(self.yaw + change);
        }
        follow(&mut self.turn_lag, self.turn.clamp(-9., 9.), 12., dt);
    }

    // Preserve the support feet when walking gives way to a gallop. Use
    // the incoming gait's nearest phase rather than resetting at takeoff.
    fn gait(&mut self, dt: f32, p: &mut Pose) -> f32 {
        // Pick a gait from screen speed so moving vertically does not trigger
        // a gallop sooner. Only the feet need the longer desk-plane distance.
        let gait_speed = self.speed / self.pixels_per_unit;
        let walk_speed = self.settings.walk_speed;
        let run_speed = self.settings.run_speed;
        if gait_speed > walk_speed {
            self.walking = true;
        }
        if gait_speed < 0.45 * walk_speed {
            self.walk_stop += dt;
            if self.walk_stop + f32::EPSILON >= 0.05 {
                self.walking = false;
            }
        } else {
            self.walk_stop = 0.;
        }
        // A planted paw travels 24.8 units during 62% of a walk cycle.
        // Lengthen the step before capping cadence on foreshortened paths.
        let walk_hz = if self.desktop_overlay { 3.5 } else { 5.65 };
        const WALK_CYCLES_PER_UNIT: f32 = 0.62 / 24.8;
        let feet_speed = self.velocity.x.hypot(self.velocity.y / GROUND_Y) / self.pixels_per_unit;
        // Lengthen the stride before increasing the cadence. Even a
        // moderate vertical movement is long on the projected ground.
        let walk_span = if self.desktop_overlay {
            (feet_speed / 96.).clamp(1., 1.45)
        } else {
            0.56 + curve(10., 190., gait_speed) * 0.82
        }
        .max((feet_speed * WALK_CYCLES_PER_UNIT / walk_hz).min(2.2));
        let mut run_span = 0.65 + curve(145., 600., gait_speed) * 0.47;
        if self.desktop_overlay {
            // Preserve the contact distance on foreshortened runs. Use the
            // last part of the frequency range only at a full sprint.
            run_span = run_span.max((feet_speed * 0.27 / (40. * 4.3)).min(1.12));
        }
        let old = self.running;
        if self.settings.run && !self.ground.backing && gait_speed > run_speed {
            self.run_hold += dt;
            let delay = 0.07 * (1. - curve(run_speed + 5., run_speed + 105., gait_speed));
            self.running |= self.run_hold > delay;
        } else {
            self.run_hold = 0.;
            if !self.settings.run || self.ground.backing || gait_speed < run_speed * (130. / 185.) {
                self.running = false;
            }
        }
        follow(&mut self.run, if self.running { 1. } else { 0. }, 16., dt);
        let weight = if !self.settings.walk {
            self.run
        } else if self.walking {
            1.
        } else if self.desktop_overlay {
            // Below the user-selected gate only the planted-foot shuffle
            // should adjust to a nudge, not a nearly full walking cycle.
            0.
        } else {
            0.8 * curve(0.1 * walk_speed, 0.85 * walk_speed, gait_speed)
        };
        follow(&mut self.walk_weight, weight, 26., dt);
        if self.recovery.collecting() || self.recovery.pivoting {
            self.shuffle(dt, 0., p);
            self.recovery
                .pivot_feet(p, self.turn_center(), self.yaw, self.directional_sit);
            return 0.;
        }
        let moving = self.walk_weight * curve(0.165, 0.045, self.since_travel);
        let shuffle = self.shuffle_amount(moving);
        let resume = self.ground.shuffle_weight >= 0.70 && shuffle < 0.70 && moving > 0.8;
        if self.running != old || resume {
            let mut min = f32::MAX;
            for i in 0..24 {
                let phase = i as f32 / 24.;
                let candidate = if self.running {
                    pose::gallop(phase, run_span)
                } else {
                    pose::walk(phase, walk_span)
                };
                let cost = candidate
                    .paws
                    .iter()
                    .zip(self.body.pose.paws)
                    .map(|(&a, b)| {
                        let d = a - b;
                        d.z * d.z + 3. * d.y * d.y
                    })
                    .sum::<f32>();
                if cost < min {
                    if self.running {
                        self.gallop_phase = phase;
                    } else {
                        self.stride = phase;
                    }
                    min = cost;
                }
            }
        }
        if moving > 0. {
            // In pose::foot_cycle the planted foot covers twice the half
            // stride in the stance fraction of each cycle. Preserve the
            // outgoing gait's phase throughout the crossfade.
            // Spread sparse one-pixel samples over a short interval. On a
            // quick stop, cut off the remaining travel before a new stride.
            let speed = self.ground.velocity.length();
            let brake = curve(
                0.065,
                0.012,
                self.since_travel * curve(30., 120., gait_speed),
            );
            // The pointer may stop a full stride before the follower.
            // Finish that stride with the remaining ground displacement.
            let coast = curve(45., 130., gait_speed) * curve(0., 0.032, self.since_travel);
            let distance = speed * dt * brake * (1. - coast) + self.ground.step.length() * coast;
            // Reverse the gait itself during a backstep. Body travel,
            // including the last few pixels of braking, drives the feet.
            let aligned = self
                .ground
                .velocity
                .normalize_or_zero()
                .dot(vec2(self.yaw.sin(), self.yaw.cos()));
            let walk_step = (distance * WALK_CYCLES_PER_UNIT / walk_span).min(walk_hz * dt);
            let run_step = (distance * 0.27 / (40. * run_span)).min(5.2 * dt);
            self.stride = (self.stride + walk_step * aligned).rem_euclid(1.);
            self.gallop_phase = (self.gallop_phase + run_step * aligned).rem_euclid(1.);
            let walk = pose::walk(self.stride, walk_span);
            let run = pose::gallop(self.gallop_phase, run_span);
            let blend = if self.settings.walk { self.run } else { 1. };
            *p = p.lerp(&walk.lerp(&run, blend), moving);
        }
        self.shuffle(dt, shuffle, p);
        moving
    }

    fn inertia(&self, p: &mut Pose, weight: f32) {
        let (s, c) = self.yaw.sin_cos();
        let drift = (self.lag - self.velocity) * weight;
        let along = (drift.dot(vec2(s, c)) * 0.019).clamp(-5., 6.);
        let cross = (drift.dot(vec2(c, -s)) * 0.017).clamp(-4., 4.);
        let turn = (self.turn / 12.).clamp(-1., 1.) * weight;
        let trailing = self.turn_lag * weight;
        if !self.recovery.collecting() && !self.recovery.pivoting {
            p.pelvis.z += along * 0.38;
            p.pelvis.x += cross * 0.30;
        }
        p.chest.z += along * 0.74;
        p.head.z += along * 1.12;
        p.chest.x += cross * 0.55;
        p.head.x += cross;
        p.head.y -= along.abs() * 0.22;
        p.head_pitch += along * 0.017;
        p.head_roll -= cross * 0.024;
        p.head_yaw += 0.31 * turn + 0.28 * self.ground.gaze * weight;
        p.look.x += 0.78 * turn + 0.62 * self.ground.gaze * weight;
        p.chest_roll += (-cross * 0.018 + trailing * 0.055).clamp(-0.16, 0.16);
        p.tail_side += (cross * 0.046 - trailing * 0.115).clamp(-0.64, 0.64);
        p.tail_curl_side += (cross * 0.072 - trailing * 0.18).clamp(-0.82, 0.82);
        p.tail_curl_up += (along * 0.039).clamp(-0.25, 0.25);
        for ear in &mut p.ear_pitch {
            *ear += (-along).max(0.) * 0.034;
        }
        if self.recovery.collecting() || self.recovery.pivoting {
            return;
        }
        // A moderate U-turn only lifts the body around the crosswise
        // part of the arc. Allow another footfall before the turn ends.
        let alignment = (self.yaw - self.aim).cos();
        let peak = curve(0.68, 0.16, alignment.abs());
        let speed = self
            .ground
            .velocity
            .length()
            .max(self.speed / self.pixels_per_unit);
        let leap = curve(8., 15., self.turn.abs())
            * weight
            * peak.max(curve(705., 970., speed))
            * (1. - self.ground.brace);
        p.squash -= 0.054 * curve(4., 7., trailing.abs()) * (1. - leap);
        lift(p, 3.4 * leap);
    }

    // The caption and the pose share the same clock. A disabled or skipped
    // stage must not leave a delayed caption for a gesture that never ran.
    fn grooming(&self) -> Option<f32> {
        let since = self.rest - self.sit_at() - self.settings.groom_delay;
        (self.settings.idle_fx
            && self.settings.sit
            && self.settings.groom
            && (0.0..self.settings.groom_s).contains(&since)
            && self.rest < self.seated_until())
        .then_some(since)
    }

    fn dozing(&self) -> Option<f32> {
        let since = self.rest - self.lie_at() - self.settings.doze_delay;
        (self.settings.idle_fx
            && self.settings.lie
            && self.settings.doze
            && since >= 0.
            && self.effects.sleep < 1.)
            .then_some(since)
    }

    fn doze_pose(&self) -> (f32, f32) {
        let sleepy = if let Some(age) = self.dozing() {
            curve(0., self.settings.doze_s, age) * (1. - self.effects.sleep)
        } else {
            0.
        };
        let nod = (0.5 + 0.5 * (1.3 * self.time).cos()).powi(3) * sleepy;
        (sleepy, nod)
    }

    // Let gestures finish without a pointer event turning the face.
    pub(crate) fn parked_attention(&self) -> f32 {
        if self.wake > 0.
            || self.stretching()
            || self.grooming().is_some()
            || self.dozing().is_some()
            || self.effects.sleep > 0.01
            || self.settings.sleep && self.sleep_age() >= 0.
            || self.loading
            || self.fallen()
            || self.rolling()
            || self.effects.happy > 0.01
        {
            return 0.;
        }
        1. - self.effects.meow
    }

    // Dozing can overlap the sleep blend. As soon as sleep starts its
    // own preference takes precedence, even when dozing is enabled.
    pub(crate) fn ready_for_play(&self) -> bool {
        let sleeping = self.effects.sleep > 0.01 || (self.settings.sleep && self.sleep_age() >= 0.);
        let receptive = if sleeping {
            !self.settings.toy_no_wake
        } else {
            self.settings.toy_play_dozing || self.dozing().is_none()
        };
        receptive
            && self.wake <= 0.
            && !self.stretching()
            && self.grooming().is_none()
            && !self.fallen()
            && !self.rolling()
            && self.effects.happy < 0.01
    }

    pub(crate) fn attend_to_toy(&mut self, yaw: f32) {
        self.rest = 0.;
        self.drowsy = false;
        self.step_around_heel(yaw, yaw);
    }

    fn relax(&self, p: &mut Pose) {
        let r = self.rest;
        let t = self.time;
        let sway = t * 1.85;
        let idle = curve(0.65, 1.6, r) * curve(0.7, -1., r - self.tucked_after());
        // A small changing focus, not a fixed oscillation on every frame.
        let focus = (0.60 * (1.18 * t).sin() + 0.4 * (2.03 * t).sin())
            * curve(0.8, 1.85, r)
            * (1. - self.effects.sleep);
        let tail = if self.settings.idle_tail {
            idle * self.settings.tail_sway
        } else {
            0.
        };
        p.tail_side += sway.sin() * 0.21 * tail;
        p.tail_curl_side += (sway - 0.9).sin() * 0.45 * tail;
        let idle = if self.settings.idle_rock {
            idle * self.settings.idle_sway
        } else {
            0.
        };
        p.chest.x += sway.sin() * 0.75 * idle;
        p.head.x += (sway - 0.3).sin() * idle;
        p.head_roll += (2.1 * t).sin() * 0.07 * idle;
        p.head_yaw += 0.17 * focus;
        p.look.x +=
            (focus * 0.64 + self.rest_delta.x.clamp(-11., 11.) * 0.06) * (1. - self.effects.sleep);
        p.look.y -= (self.rest_delta.y * 0.045).clamp(-0.6, 0.6);
        // Lift one paw, lick and wipe the cheek twice after settling.
        let clean = if let Some(age) = self.grooming() {
            envelope(age * (1.85 / self.settings.groom_s), 0., 0.40, 1.30, 1.85)
                * curve(0., -0.35, r - self.seated_until())
        } else {
            0.
        };
        if clean > 0. {
            let wave = (r * 11.).cos() * clean;
            let sign = self.side;
            let i = usize::from(sign < 0.);
            p.paws[i] = p.paws[i].lerp(vec3(sign * 9., 32. + 4.5 * wave, 23.), clean);
            p.paw_curl[i] = 0.75 * clean;
            p.head.x += sign * 3. * clean;
            p.head.y -= 6. * clean + 1.2 * wave;
            p.head_pitch += 0.29 * clean + 0.12 * wave;
            p.head_roll += 0.14 * sign * clean;
            p.eye_happy = clean * 0.89;
        }
        let (sleepy, nod) = self.doze_pose();
        p.head_pitch += 0.16 * nod;
        p.head.y -= 2.9 * nod;
        p.eye_open *= 1. - 0.8 * nod;
        p.tail_curl_up += 0.09 * sleepy * (1.2 * t).sin();
    }

    // Once stopped beside a wall, step up alongside the mark. At the upper
    // corners the hanging forepaw is responsible for alignment instead.
    fn side_stance(&self) -> f32 {
        if !self.settings.edge
            || self.edge.x.abs() <= 0.24
            || self.needs_clearance()
            || self.buttons != 0
            || self.tap < 1.
            || self.roll.tuck > 0.
            || self.wake > 0.
            || self.loading
            || self.purr > 0.
            || self.fall > 0.
            || self.pointer.reach > 0.01
        {
            return 0.;
        }
        curve(0.24, 0.80, self.edge.x.abs())
            * (1. - self.top_reach())
            * curve(0.20, 0.55, self.rest - self.sparse_extension())
            * curve(0.45, 0., self.rest - self.tucked_after())
    }

    fn pose(&mut self, dt: f32) {
        let t = self.time;
        let r = self.rest;
        let fx = self.effects;
        let mut p = pose::stand();
        let since_sit = r - if self.settings.sit {
            self.sit_at()
        } else {
            self.tucked_after()
        };
        // A parked desktop pet always has a resting pose. Keep the real
        // rest clock for grooming, signature gestures, naps and sleep.
        if self.desktop_overlay && !self.settings.follow_enabled {
            pose::settle_at_rest(&mut p, r, self.settings.sit, self.settings.lie);
        } else if self.settings.sit && since_sit > 0. {
            p = p.lerp(&pose::sit(1.), curve(0., 0.55, since_sit));
        }
        let stretch = self.bow_weight();
        if stretch > 0. {
            p = p.lerp(&pose::stretch(), stretch);
        }
        if self.settings.lie && r >= self.lie_at() {
            p = p.lerp(&pose::loaf(1.), curve(0., 0.72, r - self.lie_at()));
        }
        if fx.sleep > 0. {
            p = p.lerp(&pose::sleep(1.), fx.sleep);
        }
        // Turn a shoulder towards the viewer and draw the head back,
        // without rotating the next walking or striking direction.
        let side = self.side_stance();
        if side > 0. {
            p.root_yaw -= self.edge.x.signum() * side * (1. - self.edge.y.max(0.)) * 0.68;
            p.head.z -= side * 10.;
            p.chest.z -= side * 3.;
            let crouch = side * self.edge.y.max(0.);
            p.head.y -= 4. * crouch;
            p.chest.y -= 3. * crouch;
            p.pelvis.y -= 3. * crouch;
        }
        let moving = self.gait(dt, &mut p);
        self.inertia(&mut p, curve(0.4, -0.3, since_sit));
        self.recovery.plant(&mut p, self.settings.stop_bounce);
        let footholds = p.paws;
        if self.settings.idle_fx {
            self.relax(&mut p);
        }
        if fx.text > 0. {
            let lean =
                fx.text * (1. - self.drag_mix) * (1. - moving * 0.72) * curve(0., -1., since_sit);
            p.head_pitch += 0.20 * lean;
            p.head_roll += 0.12 * self.side * lean;
            p.head.y -= 3. * lean;
            p.look.y -= 0.62 * lean;
            p.tail_curl_up += 0.17 * (t * 4.).sin() * lean;
        }
        if fx.loading > 0. && !self.desktop_overlay {
            let mut watch = pose::sit(1.);
            watch.head_roll += 0.17 * (2.6 * t).sin();
            watch.head_pitch -= 0.115;
            watch.look = vec2(0.64 * (4. * t).sin(), 0.45 * (4. * t).cos());
            watch.tail_curl_side += 0.31 * (3. * t).sin();
            p = p.lerp(&watch, fx.loading);
        }
        let mut haste = if moving > 0.001 {
            1.23 + 0.40 * self.run
        } else if since_sit > 0. {
            0.91
        } else {
            1.
        };
        if self.wake > 0. {
            p = self.waking_pose(p);
        }
        if self.tap < 1. {
            haste = 2.05;
            let u = self.tap;
            let target = self.paw_target();
            let mut strike = pose::paw_slap(self.paw, u, target);
            if self.paw == 3 {
                let jump = envelope(u, 0.11, 0.245, 0.275, 0.407);
                lift(&mut strike, jump * 8.4);
                for i in 0..2 {
                    // Fan out past the cheeks before planting together.
                    strike.paws[i].x += jump * if i == 0 { 21. } else { -21. };
                }
            }
            let extension = self.press_extension();
            if extension > 0. {
                pose::press_stretch(&mut strike, target, extension);
            }
            if fx.hold > 0. {
                // The pads carry the weight. Keep secondary motion in
                // the head and tail instead of lifting the supporting paw.
                let k = fx.hold;
                strike.head_roll += self.side * k * 0.035 * (3.3 * t).sin();
                strike.head.y += k * (0.45 * (3.7 * t).sin() - 1.55 * fx.text);
                strike.look.y -= 0.43 * fx.text * k;
                if self.settings.idle_tail {
                    strike.tail_side += 0.26 * (4.3 * t).sin() * k;
                    strike.tail_curl_side += 0.37 * (4.3 * t - 0.87).sin() * k;
                }
            }
            // Preserve the moving base when clicking during a chase.
            let blend = curve(0., 0.10, u) * curve(1., 0.76, u);
            let carried = curve(65., 300., self.speed) * moving;
            let original = p;
            p = p.lerp(&strike, blend * (1. - 0.58 * carried));
            for i in 0..2 {
                if self.paw & (1 << i) != 0 {
                    p.paws[i] = original.paws[i].lerp(strike.paws[i], blend);
                    p.paw_curl[i] =
                        original.paw_curl[i] + (strike.paw_curl[i] - original.paw_curl[i]) * blend;
                }
            }
        }
        if self.drag_mix > 0.001 && self.tap >= 1. {
            let target = self.drag_target();
            // A held paw is already down. Blend straight into the push
            // from the loaded shoulders, without a frame of standing.
            if self.dragging && self.hold_stretch > 0. {
                let carry = curve(0., 0.18, self.hold_stretch) * curve(0.7, 0.3, self.drag_mix);
                p = p.lerp(&self.body.pose, carry);
            }
            let strength = self.drag_mix.max(self.push.weight() * 0.88) * self.settings.drag_reach;
            self.push
                .pose(&mut p, target, strength, self.settings.stop_bounce);
        }
        if self.drag_rebound > 0. && self.tap >= 1. {
            let spring = (self.drag_rebound * PI).sin() * self.settings.drag_rebound;
            p.head.y += 3. * spring;
            p.head_pitch -= 0.12 * spring;
            for paw in &mut p.paws[..2] {
                paw.y += 5.5 * spring;
                paw.z -= 4. * spring;
            }
        }
        if self.release > 0. && self.tap >= 1. {
            let k = (PI * self.release).sin() * (1. - moving);
            p.head.y += 1.3 * k;
            p.head_pitch -= 0.06 * k;
        }
        if fx.meow > 0. {
            let k = fx.meow * self.loud;
            p.head_pitch -= 0.34 * k;
            p.head_roll += (37. * t).sin() * 0.046 * k;
            p.head.y += 5. * k;
            p.chest.y += 3. * k;
            p.eye_happy = fx.meow;
            p.head_yaw *= 1. - 0.8 * fx.meow;
        }
        if self.purr > 0. {
            let mut happy = pose::stand();
            happy.head_roll = 0.21 * (8. * t).sin();
            happy.chest.y += (32. * t).sin();
            happy.pelvis.x += 0.49 * (43. * t).sin();
            happy.tail_curl_side += (6. * t).sin() * 0.6;
            happy.eye_happy = 1.;
            for i in 0..2 {
                let k = (8. * t + PI * (i as f32)).sin().max(0.);
                happy.paws[i].y += 5.8 * k;
                happy.paw_curl[i] = 0.45 * k;
            }
            p = p.lerp(&happy, fx.happy);
            haste = 1.25;
        }
        if self.fall > 0. {
            let k = envelope(FALL_S - self.fall, 0.83, 1.20, 2.85, 3.45);
            let landed = pose::fallen_toward(self.side, |rate| t * rate);
            p = pose::stand().lerp(&landed, k);
            haste = 1.33;
        }
        let breath = if self.settings.breathing {
            self.breath.sin() * (1. + 1.28 * fx.sleep)
        } else {
            0.
        };
        p.pelvis.y += 0.22 * breath * fx.sleep;
        p.chest.y += 0.64 * breath;
        p.head.y += 0.50 * breath;
        if self.roll.tuck > 0. {
            let mut ball = pose::ball();
            ball.head_pitch = -0.18;
            ball.head_yaw = -self.side * 0.42;
            ball.head.y += 1.8;
            ball.head.z += 2.6;
            ball.eye_open = 0.87;
            ball.tail_side = -self.side * 1.45;
            for (i, foot) in ball.paws.iter_mut().enumerate() {
                foot.x *= 1.58;
                foot.z = if i < 2 { 17. } else { -11. };
                foot.y = 1.4;
            }
            p = p.lerp(&ball, self.roll.tuck);
            haste = 1.3 + 0.76 * self.roll.tuck;
        }
        let grasp = self.top_reach()
            * curve(0.24, 0.88, self.yaw.sin() * self.top_side)
            * (1. - self.roll.tuck)
            * curve(0., -self.settings.edge_fold_s, r - self.tucked_after())
            // Keep holding the handle on a deliberate slow slide. Release
            // gradually before the foreleg is needed for a running stride.
            * curve(170., 90., self.speed)
            * curve(0.6, 1., self.tap);
        self.rim_grasp = 0.;
        if grasp > 0. && self.fall <= 0. && self.wake <= 0. && self.purr <= 0. {
            self.rim_grasp = grasp;
            let front = self.reaching_paw();
            let reach = vec3(-6. * self.top_side, 30. + (t * 2.4).sin() * 0.85, 42.);
            p.paws[front] = p.paws[front].lerp(reach, grasp);
            p.paw_curl[front] += 0.42 * grasp;
            p.chest.z -= 3. * grasp;
            p.head.z -= 20. * grasp;
            p.head_yaw -= 0.19 * self.top_side * grasp;
            p.head_pitch -= 0.04 * grasp;
            p.tail_lift -= 0.30 * grasp;
            p.look.y += 0.48 * grasp;
        }
        self.stretch_at_rim(&mut p);
        self.pointer_pose(&mut p, &mut haste);
        self.face_details(&mut p);
        if self.holding_aside() {
            self.hold.feet(
                &mut p,
                self.yaw,
                self.directional_sit,
                self.cursor_zoom,
                self.turn_center(),
            );
        }
        self.integrate_body(&p, haste, dt, footholds);
    }
}

#[cfg(test)]
mod locomotion_tests {
    use super::*;

    #[test]
    fn desktop_walk_and_run_use_the_configured_speed_gates() {
        let mut m = Motion::new();
        m.start_desktop();
        m.settings.walk_speed = 80.;
        m.settings.run_speed = 300.;
        for scale in [0.8, 1., 224. / 190.] {
            m.set_scale(scale);
            for (speed, walk, run) in [
                (0., false, false),
                (65., false, false),
                (95., true, false),
                (255., true, false),
                (350., true, true),
            ] {
                m.speed = speed * scale;
                for _ in 0..30 {
                    m.gait(1. / 120., &mut pose::stand());
                }
                assert_eq!((m.walking, m.running), (walk, run));
                assert_eq!(m.walk_weight > 0.95, walk);
                assert_eq!(m.run > 0.9, run);
            }
        }
    }

    #[test]
    fn gait_thresholds_use_separate_start_and_stop_delays() {
        let mut m = Motion::new();
        let mut speed = |v: f32, ticks: usize| {
            m.speed = v;
            for _ in 0..ticks {
                m.gait(0.01, &mut pose::stand());
            }
            (m.walking, m.running)
        };
        assert_eq!(speed(20., 10), (false, false));
        assert_eq!(speed(21., 1), (true, false));
        assert_eq!(speed(10., 10), (true, false));
        assert_eq!(speed(8., 4), (true, false));
        assert_eq!(speed(8., 1), (false, false));
        assert_eq!(speed(185., 10), (true, false));
        assert_eq!(speed(186., 6), (true, false));
        assert_eq!(speed(186., 2), (true, true));
        assert_eq!(speed(131., 12), (true, true));
        assert_eq!(speed(129., 1), (true, false));
        assert_eq!(speed(290., 1), (true, true));
    }

    #[test]
    fn a_nudge_wakes_but_a_chase_takes_over() {
        let dt = 1. / 120.;
        for (rest, threshold) in [(2., 2.5), (7., 3.5), (45., 5.)] {
            let mut m = Motion::new();
            m.rest = rest;
            m.advance(dt, threshold, 0., 0, 0);
            assert!(m.rest >= rest);
            m.advance(dt, 0.5, 0., 0, 0);
            assert_eq!(m.rest, 0.);
            assert_eq!(m.wake > 0., rest == 45.);
        }
        for fast in [true, false] {
            let mut m = Motion::new();
            m.rest = 45.;
            m.advance(dt, 6., 0., 0, 0);
            m.advance(dt, 0., 0., 0, 0);
            for _ in 0..if fast { 8 } else { 26 } {
                m.advance(dt, 1., 0., 0, 0);
                assert!(m.wake > 0.);
            }
            m.advance(dt, if fast { 3. } else { 1. }, 0., 0, 0);
            assert_eq!(m.wake, 0.);
        }
    }

    #[test]
    fn wake_nudges_work_across_the_full_distance_range() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for distance in [1, 5, 25, 26, 40, 50] {
                let mut m = Motion::new();
                m.settings.wake_px = distance as f32;
                m.rest = 45.;
                for _ in 0..distance {
                    m.advance(dt, 1., 0., 0, 0);
                }
                assert!(m.rest >= 45. && m.wake == 0.);
                m.advance(dt, 1., 0., 0, 0);
                assert!(m.wake > 2.7, "{hz} Hz, wake at {distance} px");
                m.advance(dt, 35., 0., 0, 0);
                assert_eq!(m.wake, 0.);

                let mut chase = Motion::new();
                chase.settings.wake_px = distance as f32;
                chase.rest = 45.;
                chase.advance(dt, 140., 0., 0, 0);
                assert_eq!(chase.wake, 0.);
            }
        }
    }

    #[test]
    fn movement_options_apply_without_restarting() {
        let mut m = Motion::new();
        m.settings.run = false;
        m.settings.walk = false;
        m.settings.edge = false;
        m.settings.return_delay = 2.;
        m.context(false, false, 0, -1., 0.);
        for _ in 0..60 {
            m.advance(1. / 60., 6., 0., 0, 0);
        }
        assert_eq!(m.walk_weight, 0.);
        assert!(!m.running);
        for _ in 0..90 {
            m.advance(1. / 60., 0., 0., 0, 0);
        }
        assert!((m.yaw - FRAC_PI_2).abs() < 0.02);
        m.settings.return_delay = 0.1;
        for _ in 0..60 {
            m.advance(1. / 60., 0., 0., 0, 0);
        }
        assert!((m.yaw - 0.65).abs() < 0.02);
        m.settings.wake = false;
        m.rest = 45.;
        m.advance(1. / 60., 12., 0., 0, 0);
        assert_eq!(m.wake, 0.);
    }

    #[test]
    fn very_slow_continuous_motion_holds_heading_until_an_actual_stop() {
        for hz in [30, 60, 120, 144] {
            for rate in [3, 4, 5, 6, 7] {
                let dt = 1. / hz as f32;
                let mut m = Motion::new();
                for i in 1..=hz * 10 {
                    let dx = (i * rate / hz - (i - 1) * rate / hz) as f32;
                    m.advance(dt, dx, 0., 0, 0);
                    if i > 3 * hz {
                        assert!(
                            (m.yaw - FRAC_PI_2).abs() < 0.02,
                            "{hz} Hz, {rate} px/s, {i}, yaw {}",
                            m.yaw
                        );
                    }
                }
                for _ in 0..hz * 3 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                assert!((m.yaw - 0.65).abs() < 0.02);
            }
        }
    }

    #[test]
    fn one_pixel_tremor_after_walking_still_allows_the_cat_to_sit() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for rate in [3, 7, 8, 15] {
                for low in [0, -1] {
                    let mut m = Motion::new();
                    for _ in 0..2 * hz {
                        m.advance(dt, 60. * dt, 0., 0, 0);
                    }
                    let mut x = 0;
                    for i in 1..=8 * hz {
                        let next = match i * rate / hz {
                            0 => 0,
                            tick if tick % 2 == 1 => 1,
                            _ => low,
                        };
                        m.advance(dt, (next - x) as f32, 0., 0, 0);
                        x = next;
                    }
                    assert!(m.rest > 6., "{hz} Hz, {rate} ticks/s, rest {}", m.rest);
                }
            }
        }
    }

    #[test]
    fn slow_pixels_keep_walking_but_jitter_does_not_wake_a_sleeper() {
        for hz in [60, 120] {
            let mut m = Motion::new();
            let dt = 1. / hz as f32;
            let mut highest = 0f32;
            for i in 0..hz * 10 {
                let dx = if i % (hz / 15) == 0 { 1. } else { 0. };
                let (p, yaw, _) = m.advance(dt, dx, 0., 0, 0);
                if i > hz * 2 {
                    assert!(m.rest_seconds() < 0.1 && (yaw - FRAC_PI_2).abs() < 0.02);
                    highest = highest.max(p.paws[0].y);
                }
            }
            assert!(highest > 6.);
            for _ in 0..hz * 45 {
                m.advance(dt, 0., 0., 0, 0);
            }
            for i in 0..hz * 9 {
                m.advance(dt, if i % 2 == 0 { 1. } else { -1. }, 0., 0, 0);
                assert!(m.effects.sleep > 0.99 && m.rest_seconds() > 42.);
            }
        }
    }

    #[test]
    fn screen_speed_selects_the_same_gait_in_all_directions() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (dx, dy) in [(0., -1.), (0., 1.), (1., 0.), (-1., 0.), (0.6, 0.8)] {
                for scale in [0.8, 1., 1.2] {
                    let mut m = Motion::new();
                    m.set_scale(scale);
                    for (speed, gallop) in [(120., false), (230., true), (120., false)] {
                        let distance = speed * scale * dt;
                        for _ in 0..hz * 2 {
                            m.advance(dt, dx * distance, dy * distance, 0, 0);
                        }
                        assert!(m.walking);
                        assert_eq!(m.running, gallop, "{hz} Hz, {dx},{dy} at {speed}");
                        assert!((m.run - f32::from(gallop)).abs() < 0.01);
                    }
                }
            }
        }
    }

    #[test]
    fn support_paw_tracks_the_ground_in_screen_space() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (dx, dy) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
                for (scale, speed) in [(0.8, 120.), (1., 120.), (1.2, 120.), (1., 180.)] {
                    let mut m = Motion::new();
                    m.set_scale(scale);
                    let mut planted = [None; 4];
                    let mut longest = [0f32; 4];
                    for i in 0..hz * 4 {
                        let (p, _, _) = m.advance(dt, dx * speed * dt, dy * speed * dt, 0, 0);
                        for (k, foot) in p.paws.iter().enumerate() {
                            if i < hz || foot.y.abs() >= 0.35 {
                                planted[k] = None;
                                continue;
                            }
                            // Project each paw onto the direction of cursor travel.
                            let offset = if dx != 0. {
                                foot.z
                            } else {
                                GROUND_Y * foot.z - dy * 0.92718387 * foot.y
                            };
                            let cursor = speed * i as f32 * dt;
                            let pos = cursor + scale * offset;
                            let (start, anchor) = *planted[k].get_or_insert((cursor, pos));
                            longest[k] = longest[k].max(cursor - start);
                            assert!(
                                (pos - anchor).abs() < 1.5,
                                "foot {k} drift at {hz} Hz, {dx},{dy}, scale {scale}, speed {speed}"
                            );
                        }
                    }
                    assert!(
                        longest.iter().all(|&d| d >= 6.),
                        "{hz} Hz, {dx},{dy}, {longest:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn walking_running_and_settling_match_at_sixty_and_one_twenty_hz() {
        let mut normal = Motion::new();
        let mut fast = Motion::new();
        let mut prev = 0.;
        let mut shuffled = false;
        for i in 0..360 {
            let dy = match i {
                0..60 => -0.8,
                60..120 => -8.,
                120..180 => -8. * (180 - i) as f32 / 60.,
                _ => 0.,
            };
            let (p, yaw, _) = normal.advance(1. / 60., 0., dy, 0, 0);
            for _ in 0..2 {
                fast.advance(1. / 120., 0., dy / 2., 0, 0);
            }
            assert_eq!(p, fast.body.pose);
            assert_eq!(yaw, fast.yaw);
            if i == 100 {
                assert!(normal.run > 0.98);
            }
            if i >= 200 {
                assert!(wrap(yaw - prev).abs() < 0.1);
                // The stopped pointer allows low corrective steps until the
                // turn is over. Both refresh rates must choose the same feet.
                let lift = p.paws.iter().map(|foot| foot.y.abs()).fold(0., f32::max);
                assert!(lift < 2.8);
                if i >= 320 {
                    assert!(lift < 0.2);
                }
                shuffled |= lift > 0.7;
            }
            prev = yaw;
        }
        assert!(shuffled);
        assert!((normal.yaw + 0.65).abs() < 0.03 && normal.run < 0.01);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replay(m: &mut Motion, n: usize, x: f32, y: f32, buttons: u8) -> Pose {
        for _ in 0..n {
            m.advance(1. / 60., x, y, buttons, 0);
        }
        m.body.pose
    }

    #[test]
    fn contact_and_accelerated_recovery_match_controller_timing() {
        for (key, seconds) in [(1, 0.42f32), (2, 0.42), (3, 0.52), (4, 0.52)] {
            let mut m = Motion::new();
            let dt = 1. / 240.;
            let mut first_contact = 0.;
            let mut stop = 0.;
            for i in 0..160 {
                m.advance(dt, 0., 0., if i == 0 { key } else { 0 }, 0);
                if first_contact == 0. && m.effects.impact > 0. {
                    first_contact = (i + 1) as f32 * dt;
                }
                if m.tap >= 1. {
                    stop = (i + 1) as f32 * dt;
                    break;
                }
            }
            assert!((first_contact - 0.4 * seconds).abs() < dt * 1.05);
            assert!((stop - seconds * (0.4 + 0.6 / 1.25)).abs() < dt * 1.05);
        }
    }

    #[test]
    fn selecting_text_does_not_become_a_file_drag() {
        let mut m = Motion::new();
        m.context(true, false, 0, 0., 0.);
        replay(&mut m, 14, 0., 0., 1);
        m.context(false, false, 0, 0., 0.);
        replay(&mut m, 25, 2., 0., 1);
        assert!(m.over_text() && m.dragging && m.effects.drag < 0.01);
        replay(&mut m, 1, 0., 0., 0);
        assert!(!m.over_text());
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_button_queue_cannot_replay_or_turn_a_fresh_press_into_a_combo() {
        for hz in [30, 60, 120, 144] {
            let mut m = Motion::new();
            let dt = 1. / hz as f32;
            m.settings.say_click = "点".into();
            m.settings.say_combo = "连".into();
            for b in [1, 0, 1] {
                m.advance(dt, 0., 0., b, 0);
            }
            assert!(!m.pending.is_empty() && m.tap < 1.);
            m.cancel_input();
            assert!(m.pending.is_empty() && m.tap == 1. && m.speech().is_none());
            m.advance(dt, 0., 0., 1, 0);
            assert_eq!(m.speech().map(|s| s.0), Some("点"));
            for _ in 0..hz {
                m.advance(dt, 0., 0., 1, 0);
            }
            assert!(m.held_anchor);
            m.cancel_input();
            for _ in 0..hz {
                m.advance(dt, 0., 0., 0, 0);
                assert!(!m.held_anchor && m.effects.impact == 0. && m.release == 0.);
            }
        }
    }

    #[test]
    fn release_and_repress_between_frames_starts_a_second_tap() {
        for key in [1, 2, 4] {
            let mut m = Motion::new();
            replay(&mut m, 2, 0., 0., key);
            assert!(m.pending.is_empty());
            m.repress(key);
            replay(&mut m, 1, 0., 0., key);
            assert_eq!(m.pending.len(), 1);
            replay(&mut m, 60, 0., 0., 0);
            assert!(m.tap >= 1. && m.pending.is_empty());
        }
    }

    #[test]
    fn a_full_click_queue_keeps_its_first_two_strikes_and_newest_input() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for wheel in [-120, 120] {
                let mut m = Motion::new();
                m.advance(dt, 0., 0., 0, wheel);
                // Four taps 100 ms apart while a single wheel tick coasts.
                // Observe which paws actually make contact after landing.
                let mut hits = vec![];
                for frame in 0..2 * hz {
                    let key = [1, 2, 4, 1]
                        .into_iter()
                        .enumerate()
                        .find_map(|(i, key)| (frame == i * hz / 10).then_some(key))
                        .unwrap_or(0);
                    let old = m.effects.impact;
                    m.advance(dt, 0., 0., key, 0);
                    if m.effects.impact > old {
                        hits.push(m.paw);
                    }
                }
                assert_eq!(hits, [1, 2, 1], "{hz} Hz {wheel}");
            }
        }
    }

    #[test]
    fn chained_clicks_retain_three_followups_in_order_and_only_left_drags() {
        let mut m = Motion::new();
        let mut order = vec![];
        let mut previous = 0.;
        for i in 0..90 {
            let mask = match i {
                0 => 1,
                2 => 2,
                4 => 4,
                6 => 1,
                _ => 0,
            };
            replay(&mut m, 1, 0., 0., mask);
            if m.effects.impact > previous {
                order.push(m.paw);
            }
            previous = m.effects.impact;
        }
        assert_eq!(order, [1, 2, 3, 1]);
        for key in [1, 2, 4, 3] {
            let mut m = Motion::new();
            replay(&mut m, 1, 0., 0., key);
            replay(&mut m, 1, 6., 0., key);
            assert!(!m.dragging);
            replay(&mut m, 24, 2., 0., key);
            assert_eq!(m.dragging, key == 1);
            assert_eq!(m.effects.drag > 0.9, key == 1);
            replay(&mut m, 36, 0., 0., 0);
            assert!(!m.dragging && m.effects.drag < 0.01);
        }
    }

    #[test]
    fn gentle_turn_and_hard_spin_recover_in_their_own_time() {
        for hard in [false, true] {
            let mut m = Motion::new();
            // Start on a side profile to measure complete turns directly.
            m.yaw = FRAC_PI_2;
            m.spin_from = m.yaw;
            if hard {
                m.fall = FALL_S;
            } else {
                m.purr = PURR_S;
            }
            let duration = if hard { 3.6 } else { 2.6 };
            let frames = (duration * 120.) as i32;
            let mut prev = m.yaw;
            let mut spin = 0.;
            let mut tip = 0f32;
            for i in 0..frames - 1 {
                let (p, yaw, _) = m.advance(1. / 120., 0., 0., 0, 0);
                let d = wrap(yaw - prev);
                assert!((-0.00001..0.20).contains(&d));
                spin += d;
                prev = yaw;
                tip = tip.max(p.root_roll.abs());
                if i == 170 {
                    assert_eq!(m.effects.dizzy > 0.95, hard);
                    assert_eq!(m.effects.happy > 0.95, !hard);
                }
            }
            assert!((spin - if hard { 2. * TAU } else { TAU }).abs() < 0.002);
            assert_eq!(tip > 2.9, hard);
            assert!(m.purr + m.fall > 0.);
            replay(&mut m, 2, 0., 0., 0);
            assert_eq!(m.purr + m.fall, 0.);
            assert!(m.body.pose.root_roll.abs() < 0.05);
        }
    }

    #[test]
    fn wake_opens_eyes_looks_stretches_and_yields_to_a_chase() {
        assert!(wake_pose(0., 1.).eye_open < 0.01);
        assert!(wake_pose(0.4, 1.).look.x > 0.65 && wake_pose(0.90, 1.).look.x < -0.65);
        assert!(wake_pose(1.63, 1.).pelvis.y > 38.);
        assert!(wake_pose(1.63, 1.).paws[0].z > 33.);
        assert_eq!(wake_pose(2.8, 1.), pose::stand());
        for chase in [false, true] {
            let mut m = Motion::new();
            m.rest = 45.;
            m.effects.sleep = 1.;
            m.body.hold(pose::sleep(1.));
            replay(&mut m, 1, 14., 0., 0);
            assert_eq!(m.wake, WAKE_S);
            let p = replay(&mut m, 30, if chase { 7. } else { 0. }, 0., 0);
            assert!(p.eye_open > 0.85);
            if chase {
                assert!(m.wake == 0. && m.run > 0.9);
            } else {
                assert!(m.wake > 2.25 && m.wake < 2.35);
                assert!(replay(&mut m, 72, 0., 0., 0).pelvis.y > 37.);
                assert!(replay(&mut m, 74, 0., 0., 0).head.y > 50.);
                assert_eq!(m.wake, 0.);
            }
        }
    }

    #[test]
    fn one_accelerated_wheel_event_always_lands_after_one_default_turn() {
        for fps in [30, 60, 120, 144, 240] {
            let dt = 1. / fps as f32;
            for delta in [-120, 120, -720, 720, 1920, -1920, i32::MAX, i32::MIN] {
                let mut m = Motion::new();
                let mut end = 0.;
                let mut prev = 0.;
                let mut arc = 0.;
                for i in 0..4 * fps {
                    let (_, _, angle) = m.advance(dt, 0., 0., 0, if i == 0 { delta } else { 0 });
                    let step = wrap(angle - prev);
                    assert!(step * delta.signum() as f32 <= 0.0001);
                    arc += step;
                    prev = angle;
                    if !m.roll.active && m.roll.tuck == 0. {
                        end = (i + 1) as f32 * dt;
                        break;
                    }
                }
                assert!(
                    (arc / TAU + delta.signum() as f32).abs() < 0.001,
                    "{fps} Hz {delta}: {arc}"
                );
                assert!(end > 0. && end < 0.8, "{fps} {delta} {end}");
                if delta.unsigned_abs() == 120 {
                    assert!((end - 0.685).abs() < 0.015 + dt, "{fps} {end}");
                }
            }
        }
    }

    #[test]
    fn all_directions_and_noisy_reversal() {
        for (dx, dy, goal) in [
            (0., 7., 0.),
            (0., -7., PI),
            (7., 0., FRAC_PI_2),
            (-7., 0., -FRAC_PI_2),
        ] {
            let mut m = Motion::new();
            replay(&mut m, 45, dx, dy, 0);
            assert!(wrap(m.yaw - goal).abs() < 0.03);
        }
        let mut m = Motion::new();
        replay(&mut m, 45, 10., 0., 0);
        let mut travel = 0.;
        for i in 0..45 {
            let prev = m.yaw;
            m.advance(1. / 60., -10., if i % 2 == 0 { 0.4 } else { -0.4 }, 0, 0);
            travel += wrap(m.yaw - prev).abs();
        }
        assert!(travel > 3.0 && travel < 3.6);
    }

    #[test]
    fn releasing_an_idle_click_does_not_chase_old_heading() {
        let mut m = Motion::new();
        replay(&mut m, 40, 0., -8., 0);
        replay(&mut m, 110, 0., 0., 0);
        replay(&mut m, 55, 0., 0., 1);
        let start = m.yaw;
        for _ in 0..42 {
            replay(&mut m, 1, 0., 0., 0);
            assert!(wrap(m.yaw - start).abs() < 0.1);
        }
    }

    #[test]
    fn input_rate_does_not_change_destination() {
        for fps in [20, 30, 60, 120, 240] {
            let mut m = Motion::new();
            for _ in 0..fps {
                m.advance(1. / fps as f32, 240. / fps as f32, -90. / fps as f32, 0, 0);
            }
            assert!((m.yaw - PI * 0.75).abs() < 0.025);
            assert!(m.running && m.run > 0.95);
        }
    }

    #[test]
    fn resting_waking_and_dragging() {
        let mut m = Motion::new();
        assert!(replay(&mut m, 460, 0., 0., 0).head.y > 59.);
        assert!(replay(&mut m, 440, 0., 0., 0).head.y < 32.);
        assert!(replay(&mut m, 1700, 0., 0., 0).eye_open < 0.02);
        let p = replay(&mut m, 30, 18., 0., 1);
        assert!(p.head.y > 38. && p.eye_open > 0.8 && m.effects.drag > 0.9);
        assert!(m.run > 0.9 && m.tap == 1.);
    }

    #[test]
    fn click_selects_paw_and_held_contact() {
        for key in [1, 2, 4] {
            let mut m = Motion::new();
            let p = replay(&mut m, 22, 0., 0., key);
            assert_eq!(p.paws[0].z > 30., key != 2);
            assert_eq!(p.paws[1].z > 30., key != 1);
            assert!(replay(&mut m, 25, 0., 0., 0).paws[0].z < 20.);
        }
    }

    #[test]
    fn rolls_keep_the_face_visible_and_the_same_flank_on_reversal() {
        for facing in [-1., 1.] {
            let mut m = Motion::new();
            replay(&mut m, 40, facing * 4., 0., 0);
            m.context(false, false, 0, -facing, 0.);
            for i in 0..50 {
                let delta = if i % 4 != 0 {
                    0
                } else if i < 24 {
                    120
                } else {
                    -120
                };
                let (pose, yaw, _) = m.advance(1. / 60., 0., 0., 0, delta);
                if i > 15 {
                    assert!(yaw * facing > 0.9 && yaw * facing < 1.2);
                    assert!(pose.eye_open > 0.65 && pose.head_yaw * facing < -0.3);
                    assert!(pose.tail_side * facing < -1.);
                }
            }
        }
    }

    #[test]
    fn wheel_turns_finish_without_rewinding() {
        for sign in [1, -1] {
            let mut m = Motion::new();
            let mut last = 0.;
            let mut arc = 0.;
            for i in 0..60 {
                let (_, _, angle) =
                    m.advance(1. / 60., 0., 0., 0, if i == 0 { -sign * 120 } else { 0 });
                let step = wrap(angle - last) * sign as f32;
                assert!(step >= -0.001);
                arc += step;
                last = angle;
            }
            assert!((arc - TAU).abs() < 0.01 && last == 0.);
        }
    }

    #[test]
    fn shake_requires_deliberate_excursions() {
        for distance in [1., 8., 36.] {
            let mut m = Motion::new();
            for i in 0..5 {
                replay(
                    &mut m,
                    5,
                    0.,
                    if i % 2 == 0 { distance } else { -distance },
                    0,
                );
            }
            assert_eq!(m.fall > 0., distance == 36.);
            assert_eq!(m.purr > 0., distance == 8.);
            assert!(replay(&mut m, 231, 0., 0., 0).root_roll.abs() < 0.02);
        }
    }

    #[test]
    fn wheel_streams_change_speed_reverse_and_settle_only_upright() {
        for fps in [30, 60, 120, 240] {
            let mut m = Motion::new();
            let mut prev = 0.;
            let mut arc = 0.;
            let mut flips = 0;
            let mut last_sign = 1.;
            let mut low = 0.;
            for i in 0..fps * 3 {
                let raw = if i < fps * 2 && i % (fps / 15) == 0 {
                    if i < fps { -120 } else { 120 }
                } else {
                    0
                };
                let (_, _, angle) = m.advance(1. / fps as f32, 0., 0., 0, raw);
                let delta = wrap(angle - prev);
                assert!(delta.abs() * (fps as f32) < 22.5);
                if delta.abs() > 0.0001 && delta.signum() != last_sign {
                    flips += 1;
                    last_sign = delta.signum();
                }
                arc += delta;
                if i == fps {
                    low = arc;
                    assert!(low > TAU);
                }
                if i == 2 * fps {
                    assert!(arc < low - TAU);
                }
                if i > fps / 4 && i < fps * 2 {
                    assert!(m.roll.tuck > 0.98);
                }
                if i > fps * 2 && m.roll.tuck < 0.9 {
                    assert_eq!(angle, 0.);
                }
                prev = angle;
            }
            assert_eq!(flips, 1);
            assert_eq!(m.roll.angle, 0.);
            assert_eq!(m.roll.tuck, 0.);
        }
    }

    #[test]
    fn high_resolution_wheel_bursts_keep_the_cat_curled() {
        let mut m = Motion::new();
        for i in 0..120 {
            m.advance(1. / 120., 0., 0., 0, if i % 4 == 0 { 12 } else { 0 });
        }
        assert!(m.roll.angle < -TAU && m.roll.tuck > 0.99);
        replay(&mut m, 60, 0., 0., 0);
        assert_eq!(m.roll.angle, 0.);
    }

    #[test]
    fn slow_sweep_wakes_idle_and_reaches_border_headings() {
        let mut m = Motion::new();
        replay(&mut m, 900, 0., 0., 0);
        replay(&mut m, 90, 1., 0., 0);
        assert!(m.rest < 0.1 && m.yaw > 1.45);
        for (x, y, angle) in [
            // The Windows cat presents its flank at the top edge,
            // mirroring its reaching arm in the top-right corner.
            (0., -1., -1.),
            (-1., -1., -1.),
            (1., -1., 1.),
            (-1., 0., -FRAC_PI_2),
            (0., 1., 0.),
            (1., 0., FRAC_PI_2),
        ] {
            m.context(false, false, 0, x, y);
            replay(&mut m, 72, 0., 0., 0);
            assert!(wrap(m.yaw - angle).abs() < 0.01, "{} {angle}", m.yaw);
        }
    }

    #[test]
    fn two_short_presses_repeat_the_same_swing_without_starting_a_hold() {
        for key in [1, 2, 3, 4] {
            for hz in [30, 60, 120, 144] {
                for gap in [(hz / 12).max(3), hz / 6, hz / 4] {
                    let mut m = Motion::new();
                    m.start_desktop();
                    m.settings.bubble = false;
                    let mut hits = 0;
                    let mut swings = 0;
                    let mut raised = false;
                    for frame in 0..hz {
                        let down = frame < 2 || (gap..gap + 2).contains(&frame);
                        let lit = m.contact().is_some();
                        let (p, _, _) =
                            m.advance(1. / hz as f32, 0., 0., if down { key } else { 0 }, 0);
                        assert_eq!(m.press_extension(), 0.);
                        assert_eq!(m.effects.hold, 0.);
                        if let Some((mask, _)) = m.strike() {
                            assert_eq!(mask, key.min(3));
                            assert_eq!(m.source, key);
                        }
                        if !lit && m.contact().is_some() {
                            hits += 1;
                        }
                        let high = p.paws[usize::from(key == 2)].y > 18.;
                        if high && !raised {
                            swings += 1;
                        }
                        raised = high;
                    }
                    assert_eq!((hits, swings), (2, 2), "key {key} {hz} Hz gap {gap}");
                }
            }
        }
    }

    #[test]
    fn waiting_for_the_first_pat_does_not_count_toward_the_second_hold() {
        for hz in [30, 60, 120, 144] {
            for key in [1, 2, 3, 4] {
                let mut m = Motion::new();
                m.start_desktop();
                let dt = 1. / hz as f32;
                let second = hz / 6;
                let mut hits = 0;
                for frame in 0..hz {
                    let lit = m.contact().is_some();
                    let down = frame == 0 || frame >= second;
                    m.advance(dt, 0., 0., if down { key } else { 0 }, 0);
                    if !lit && m.contact().is_some() {
                        hits += 1;
                    }
                    if (frame + 1 - second) as f32 * dt + 1e-5 < m.settings.hold_delay {
                        assert_eq!(m.press_extension(), 0.);
                    }
                }
                assert!(hits == 2 && m.held_anchor && m.press_extension() > 0.99);
                replay(&mut m, 36, 0., 0., 0);
                assert!(!m.held_anchor && m.press_extension() == 0.);
            }
        }
    }

    #[test]
    fn final_repeat_uses_the_combo_speed_and_respects_the_window() {
        let latency = |window, multiplier| {
            let mut m = Motion::new();
            m.settings.combo_ms = window;
            m.settings.combo_speed = multiplier;
            m.settings.hold = false;
            m.settings.bubble = false;
            let dt = 1. / 120.;
            for frame in 0..36 {
                m.advance(dt, 0., 0., u8::from(frame == 0), 0);
            }
            for frame in 0..60 {
                m.advance(dt, 0., 0., u8::from(frame == 0), 0);
                assert_eq!(m.press_extension(), 0.);
                if m.contact().is_some() {
                    return frame;
                }
            }
            panic!("no second contact");
        };
        let fast = latency(350., 1.7);
        assert!(fast < 14);
        assert!(latency(350., 1.) > fast && latency(150., 1.7) > fast);
    }

    #[test]
    fn a_stationary_hold_bows_after_contact_and_raises_the_hips_over_planted_feet() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for mask in [1, 2, 3, 4] {
                for delay in [0.12, 0.35, 1.] {
                    let mut m = Motion::new();
                    m.start_desktop();
                    m.settings.hold_delay = delay;
                    m.settings.stretch = false;
                    let mut held = pose::stand();
                    for _ in 0..2 * hz {
                        (held, _, _) = m.advance(dt, 0., 0., mask, 0);
                        if m.press_time < delay || m.tap < 0.4 {
                            assert_eq!(m.hold_stretch, 0.);
                        }
                        if m.hold_stretch > 0.24 {
                            assert!(held.paws[2..].iter().all(|paw| paw.y.abs() < 0.02));
                        }
                    }
                    assert!(held.pelvis.y > 35. && held.pelvis.y - held.chest.y > 18.);
                    assert!(held.head.y < 35. && held.tail_curl_up > 1.2);
                    assert!(
                        held.paws[..2]
                            .iter()
                            .all(|paw| paw.z > 28. && paw.y.abs() < 0.01)
                    );
                    let mut up = held;
                    for _ in 0..hz {
                        (up, _, _) = m.advance(dt, 0., 0., 0, 0);
                    }
                    assert_eq!(m.hold_stretch, 0.);
                    assert!((up.pelvis.y - 28.).abs() < 0.6 && up.chest.y > 28.);
                }
            }
        }
    }

    #[test]
    fn disabling_hold_or_releasing_early_keeps_the_original_slap() {
        for enabled in [false, true] {
            let mut m = Motion::new();
            m.start_desktop();
            m.settings.hold = enabled;
            let mut impact = false;
            for frame in 0..90 {
                let key = u8::from(!enabled || frame < 7);
                m.advance(1. / 60., 0., 0., key, 0);
                impact |= m.contact().is_some();
                assert_eq!(m.hold_stretch, 0.);
            }
            assert!(impact && m.tap == 1.);
        }
    }

    #[test]
    fn a_long_press_transfers_directly_to_drag_and_resets_on_cancel() {
        let mut m = Motion::new();
        m.start_desktop();
        let hold = replay(&mut m, 70, 0., 0., 1);
        let first = replay(&mut m, 1, 10., 0., 1);
        assert!(m.dragging && (first.pelvis.y - hold.pelvis.y).abs() < 1.);
        assert!(first.chest.y < 19.);
        let push = replay(&mut m, 28, 1., 0., 1);
        assert!(push.pelvis.y > 35. && m.hold_stretch == 0.);
        m.cancel_input();
        replay(&mut m, 65, 0., 0., 2);
        assert!(m.press_extension() > 0.99);
        let mut cfg = m.settings.clone();
        cfg.hold = false;
        m.apply_settings(cfg);
        assert_eq!(m.hold_stretch, 0.);
        assert!(replay(&mut m, 40, 0., 0., 2).pelvis.y < 29.);
    }

    #[test]
    fn loading_volume_and_caret_selection_do_not_require_motion() {
        let mut m = Motion::new();
        m.context(false, true, 0, 0., 0.);
        let watching = replay(&mut m, 44, 0., 0., 0);
        assert!(m.effects.loading > 0.98 && watching.head.y > 59.);
        m.context(false, false, 1, 0., 0.);
        let meow = replay(&mut m, 20, 0., 0., 0);
        assert!(m.effects.meow > 0.95 && meow.eye_happy > 0.8);
        m.context(true, false, 0, 0., 0.);
        replay(&mut m, 60, 0., 0., 0);
        let planted = replay(&mut m, 60, 0., 0., 1);
        assert!(m.effects.hold > 0.98 && planted.paws[0].z > 34.);
        let mut travel = 0f32;
        for _ in 0..30 {
            let holding = replay(&mut m, 1, 0., 0., 1);
            travel = travel.max((planted.tail_side - holding.tail_side).abs());
            assert!(holding.paws[0].z > 34.);
        }
        assert!(travel > 0.1);
        // A selection can cross a region with a normal arrow. It must not
        // suddenly switch to a file drag halfway through the same button press.
        m.context(false, false, 0, 0., 0.);
        replay(&mut m, 30, 3., 0., 1);
        assert!(m.dragging && m.effects.drag < 0.01 && m.effects.text > 0.95);
        replay(&mut m, 30, 0., 0., 0);
        assert!(m.effects.hold < 0.01 && m.effects.text < 0.01);
        let drag = replay(&mut m, 33, 2., 0., 1);
        assert!(m.effects.drag > 0.97 && drag.paws[0].z.min(drag.paws[1].z) > 30.);
    }

    #[test]
    fn file_and_text_drags_reach_with_both_paws_without_stopping_the_hind_stride() {
        for hz in [60, 120, 144] {
            let dt = 1. / hz as f32;
            for text in [false, true] {
                let mut m = Motion::new();
                m.set_scale(0.9);
                m.context(text, false, 0, 0., 0.);
                for _ in 0..hz {
                    m.advance(dt, 99. * dt, 0., 0, 0);
                }
                assert_eq!(m.drag_mix, 0.);
                m.advance(dt, 0., 0., 1, 0);
                assert!(m.tap < 1. && !m.dragging);
                let mut high = 0_f32;
                let mut lo = f32::INFINITY;
                let mut hi = f32::NEG_INFINITY;
                for i in 0..hz * 2 {
                    let (p, _, _) = m.advance(dt, 99. * dt, 0., 1, 0);
                    if i < hz {
                        continue;
                    }
                    assert!(m.dragging && m.tap >= 1. && m.over_text() == text);
                    for paw in &p.paws[..2] {
                        assert!(paw.z > 34. && paw.y.abs() < 1.);
                    }
                    assert!((p.paws[0].x - p.paws[1].x - 10.).abs() < 1.);
                    for paw in &p.paws[2..] {
                        high = high.max(paw.y);
                        lo = lo.min(paw.z);
                        hi = hi.max(paw.z);
                    }
                }
                assert!(high > 5. && hi - lo > 14.);
                // Running keeps both front paws planted. Only the hind
                // legs continue to cycle, with a longer rear extension.
                let mut front = 0_f32;
                let mut rear = 0_f32;
                let mut far = 0_f32;
                for _ in 0..hz {
                    let (p, _, _) = m.advance(dt, 400. * dt, 0., 1, 0);
                    front = front.max(p.paws[0].y).max(p.paws[1].y);
                    rear = rear.max(p.paws[2].y).max(p.paws[3].y);
                    far = far.min(p.paws[2].z).min(p.paws[3].z);
                }
                assert!(front < 1. && rear > 5. && far < -28.);
            }
        }
    }

    #[test]
    fn both_drag_roles_spring_back_once_and_obey_their_own_switch() {
        for text in [false, true] {
            let mut m = Motion::new();
            m.settings.text = text;
            m.settings.drag = !text;
            m.context(text, false, 0, 0., 0.);
            replay(&mut m, 60, 1., 0., 1);
            replay(&mut m, 40, 0., 0., 1);
            assert!(m.drag_mix > 0.99);
            let mut peak = 0_f32;
            for _ in 0..18 {
                let p = replay(&mut m, 1, 0., 0., 0);
                peak = peak.max(p.paws[0].y.min(p.paws[1].y));
            }
            assert!(peak > 3. && m.drag_rebound == 0.);
            replay(&mut m, 36, 1., 0., 1);
            replay(&mut m, 3, 0., 0., 0);
            assert!(m.drag_rebound > 0.);
            replay(&mut m, 1, 0., 0., 1);
            assert_eq!(m.drag_rebound, 0.);
            replay(&mut m, 40, 1., 0., 1);
            let mut cfg = m.settings.clone();
            cfg.text = !text;
            cfg.drag = text;
            m.apply_settings(cfg);
            replay(&mut m, 20, 1., 0., 1);
            assert!(!m.dragging && m.drag_mix == 0. && m.drag_rebound == 0.);
        }
    }

    #[test]
    fn left_right_and_middle_windups_are_visible() {
        for buttons in [1, 2, 4] {
            let mut m = Motion::new();
            let mut highest = [0f32; 4];
            let mut hits = 0;
            for i in 0..42 {
                let prev = m.effects.impact;
                let pose = replay(&mut m, 1, 0., 0., if i == 0 { buttons } else { 0 });
                if m.effects.impact > prev {
                    hits += 1;
                }
                for (top, paw) in highest.iter_mut().zip(pose.paws) {
                    *top = top.max(paw.y);
                }
            }
            assert_eq!(hits, 1);
            assert_eq!(highest[0] > 30., buttons != 2);
            assert_eq!(highest[1] > 30., buttons != 1);
            assert_eq!(highest[2] > 5., buttons == 4);
        }
    }
}

#[cfg(test)]
mod transitions {
    use super::Motion;
    use crate::pose::vec2;

    const DT: f32 = 1. / 60.;

    fn hold(m: &mut Motion, frames: usize, buttons: u8) {
        for _ in 0..frames {
            m.advance(DT, 0., 0., buttons, 0);
        }
    }

    #[test]
    fn a_queued_chord_has_its_own_caption_on_the_actual_press() {
        let mut late = 0;
        for hz in [30, 60, 120, 144] {
            for key in [1, 2] {
                for first in [1, 2, 4] {
                    let mut m = Motion::new();
                    m.settings.say_chord = "双爪".into();
                    m.settings.say_click = "单击".into();
                    m.settings.say_combo = "连击".into();
                    m.settings.say_multi = "多击".into();
                    for b in [first, 0, key, 3] {
                        m.advance(1. / hz as f32, 0., 0., b, 0);
                    }
                    late += usize::from(m.speech().map_or("", |s| s.0) != "双爪");
                }
            }
        }
        assert_eq!(late, 0);
    }

    #[test]
    fn a_single_following_a_chord_is_not_a_repeat_of_its_first_half() {
        let mut wrong = 0;
        for hz in [30, 60, 120, 144] {
            for key in [1, 2] {
                for queued in [false, true] {
                    let mut m = Motion::new();
                    m.settings.say_chord = "双爪".into();
                    m.settings.say_click = "单击".into();
                    m.settings.say_combo = "连击".into();
                    m.settings.say_multi = "多击".into();
                    if queued {
                        m.advance(1. / hz as f32, 0., 0., 4, 0);
                        m.advance(1. / hz as f32, 0., 0., 0, 0);
                    }
                    for b in [key, 3, 0, key] {
                        m.advance(1. / hz as f32, 0., 0., b, 0);
                    }
                    wrong += usize::from(m.speech().map_or("", |s| s.0) != "单击");
                }
            }
        }
        assert_eq!(wrong, 0);
    }

    #[test]
    fn chord_only_replaces_the_immediately_preceding_stroke() {
        for (roll, keys, expected) in [
            (120, &[0, 1, 3, 3, 0][..], &[3][..]),
            (0, &[1, 0, 1, 3, 0], &[1, 3]),
            (0, &[2, 0, 2, 3, 0], &[2, 3]),
            (0, &[4, 0, 1, 3, 0], &[3, 3]),
        ] {
            let mut m = Motion::new();
            let mut impacts = Vec::new();
            for i in 0..140 {
                let old = m.effects.impact;
                m.advance(
                    DT,
                    0.,
                    0.,
                    keys.get(i).copied().unwrap_or_default(),
                    if i == 0 { roll } else { 0 },
                );
                if m.effects.impact > old {
                    impacts.push(m.paw);
                }
            }
            assert_eq!(impacts, expected);
        }
    }

    #[test]
    fn disabled_or_released_buttons_do_not_claim_an_old_strike() {
        for (key, next) in [(1, 4), (2, 4), (3, 1), (3, 2), (4, 1)] {
            let mut m = Motion::new();
            m.settings.middle_click = key == 4;
            hold(&mut m, 1, key);
            if key != 3 {
                hold(&mut m, 1, 0);
            }
            if key == 4 {
                m.settings.left_click = false;
            }
            hold(&mut m, 90, next);
            assert!(!m.held_anchor && m.tap == 1. && m.effects.hold < 0.01);
        }
    }

    #[test]
    fn timings_for_chords_queued_clicks_and_selection_are_independent() {
        for (ms, first) in [(0, 1), (80, 3)] {
            let mut m = Motion::new();
            m.settings.chord_ms = ms;
            m.advance(0.04, 0., 0., 1, 0);
            m.advance(0.01, 0., 0., 3, 0);
            assert_eq!(m.paw, first);
        }
        let queued = |multiplier| {
            let mut m = Motion::new();
            m.settings.combo_speed = multiplier;
            for buttons in [1, 0, 1, 0, 0] {
                m.advance(0.015, 0., 0., buttons, 0);
            }
            m.tap
        };
        assert!(queued(2.5) > queued(1.));
        for tail in [0., 1.] {
            let mut m = Motion::new();
            m.settings.selection_tail = tail;
            m.context(true, false, 0, 0., 0.);
            m.advance(DT, 0., 0., 1, 0);
            m.advance(DT, 10., 0., 1, 0);
            m.context(false, false, 0, 0., 0.);
            m.advance(DT, 0., 0., 0, 0);
            assert_eq!(m.needs_clearance(), tail > 0.);
            for _ in 0..7 {
                m.advance(0.1, 0., 0., 0, 0);
            }
            assert_eq!(m.needs_clearance(), tail > 0.);
        }
    }

    #[test]
    fn a_disabled_wheel_direction_still_releases_the_drag_lane() {
        let mut stale = 0;
        for hz in [30, 60, 120, 144] {
            for text in [false, true] {
                for on_release in [false, true] {
                    for delta in [-120, -15, 15, 120] {
                        let dt = 1. / hz as f32;
                        let mut m = Motion::new();
                        m.settings.scroll_up = delta < 0;
                        m.settings.scroll_down = delta > 0;
                        m.settings.say_scroll = "滚".into();
                        m.context(text, false, 0, 0., 0.);
                        m.advance(dt, 0., 0., 1, 0);
                        m.advance(dt, 30., 0., 1, 0);
                        assert!(m.is_dragging());
                        m.context(false, false, 0, 0., 0.);
                        if !on_release {
                            m.advance(dt, 0., 0., 0, 0);
                            assert!(m.needs_clearance());
                        }
                        m.advance(dt, 0., 0., 0, delta);
                        stale += usize::from(m.needs_clearance());
                        assert!(!m.roll.active && m.speech().is_none());
                        m.advance(dt, 0., 0., 1, delta);
                        assert!(!m.roll.active && m.tap < 1.);
                    }
                }
            }
        }
        assert_eq!(stale, 0);
    }
    #[test]
    fn disabled_roll_still_cancels_selection_clearance_without_cancelling_clicks() {
        for wheel_on_release in [false, true] {
            let mut m = Motion::new();
            m.settings.scroll = false;
            m.settings.selection_tail = 2.;
            m.context(true, false, 0, 0., 0.);
            m.advance(DT, 0., 0., 1, 0);
            m.advance(DT, 10., 0., 1, 0);
            assert!(m.is_dragging());
            m.context(false, false, 0, 0., 0.);
            m.advance(DT, 0., 0., 0, if wheel_on_release { 120 } else { 0 });
            if !wheel_on_release {
                assert!(m.needs_clearance());
                m.advance(DT, 0., 0., 0, -15);
            }
            assert!(!m.needs_clearance() && !m.roll.active);
            m.advance(DT, 0., 0., 1, 120);
            assert!(m.tap < 1. && !m.roll.active);
        }
    }

    #[test]
    fn selection_releases_input_immediately_and_leaves_the_line_clear() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (dx, button, wheel) in [(0., 0, 0), (14., 0, 0), (0., 1, 0), (0., 0, 120)] {
                let mut m = Motion::new();
                m.context(true, false, 0, 0., 0.);
                m.advance(dt, 0., 0., 1, 0);
                m.advance(dt, 26., 0., 1, 0);
                m.context(false, false, 0, 0., 0.);
                m.advance(dt, 0., 0., 0, 0);
                assert!(!m.over_text() && !m.is_dragging());
                for _ in 0..hz / 8 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                assert!(m.needs_clearance());
                m.advance(dt, dx, 0., button, wheel);
                assert_eq!(m.needs_clearance(), dx == 0. && button == 0 && wheel == 0);
                for _ in 0..hz {
                    m.advance(dt, 0., 0., 0, 0);
                }
                assert!(!m.needs_clearance());
            }
        }
    }

    #[test]
    fn approach_rest_view_before_planting_and_hold_it_through_sleep() {
        for hz in [30, 60, 144] {
            let mut m = Motion::new();
            m.set_scale(0.8);
            let dt = 1. / hz as f32;
            for _ in 0..7 * hz {
                m.advance(dt, 0., 0., 0, 0);
            }
            let hot = m.hotspot(152);
            assert!(
                hot.0.abs_diff(52) <= 1 && hot.1.abs_diff(110) <= 1,
                "{hot:?}"
            );
            for _ in 0..38 * hz {
                m.advance(dt, 0., 0., 0, 0);
                assert_eq!(m.hotspot(152), hot);
            }
            assert!(m.effects.sleep > 0.9);
            assert!((m.yaw + std::f32::consts::FRAC_PI_4).abs() < 0.01);
            m.advance(dt, 0., 0., 1, 0);
            assert!((m.aim - m.yaw).abs() < 0.01);
        }
    }

    #[test]
    fn a_pounce_during_a_short_wake_delays_sitting_but_not_sleep() {
        for hz in [30, 60, 120, 144] {
            let mut m = Motion::new();
            m.settings.dash = true;
            m.set_scale(0.8);
            let dt = 1. / hz as f32;
            m.rest = 45.;
            m.advance(dt, 0., 0., 0, 0);
            m.advance(dt, 239., -29., 1, 0);
            assert_eq!(m.sit_at(), 2.);
            for _ in 0..hz * 2 {
                m.advance(dt, 0., 0., 0, 0);
            }
            m.advance(dt, -356., 0., 1, 0);
            m.advance(dt, 0., 0., 1, 0);
            m.advance(dt, 0., 0., 0, 0);
            assert!((m.sit_at() - 2.25).abs() < 0.001);
            for _ in 0..hz * 4 {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert!(m.effects.sleep > 0.99);
            m.advance(dt, 239., -29., 1, 0);
            assert_eq!(m.sit_at(), 2.);
        }
    }

    #[test]
    fn a_forward_throw_during_a_brief_wake_holds_then_steps_aside() {
        // 034912040, frames 888 and 2528. The first body passes the
        // marker by 1.2 s. The more oblique landing still faces forward.
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (dx, dy) in [(69., 616.), (186., 522.)] {
                let mut m = Motion::new();
                m.set_scale(0.8);
                m.rest = 45.;
                m.advance(dt, 0., 0., 0, 0);
                m.advance(dt, dx, dy, 0, 0);
                let press = hz / 30;
                let mut previous = m.hotspot(152).0;
                for tick in 1..=hz * 4 + press + 2 {
                    let jitter = if hz >= 120 {
                        f32::from(tick == hz / 2) - f32::from(tick == hz / 2 + 1)
                    } else {
                        0.
                    };
                    m.advance(dt, jitter, 0., u8::from(tick == press), 0);
                    let x = m.hotspot(152).0;
                    if tick == hz * 9 / 10 {
                        assert!((m.yaw - m.aim).abs() < 0.03);
                    }
                    if tick == hz * 6 / 5 {
                        assert!(if dx < 100. { x < 73 } else { x > 76 }, "{hz}, {dx}, {x}");
                    }
                    if tick >= hz && tick <= hz * 2 {
                        assert!(x <= previous && previous - x <= (110. * dt).ceil() as u32);
                    }
                    if tick == hz * 17 / 10 {
                        assert!((57..=60).contains(&x));
                    }
                    previous = x;
                }
                assert!(m.effects.sleep > 0.99);
            }
        }
    }

    #[test]
    fn fresh_stop_and_interrupted_sleep_have_different_schedules() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for delay in [None, Some(4.), Some(7.5)] {
                let mut m = Motion::new();
                m.settings.quick_nap = delay.is_some();
                m.settings.nap_after = delay.unwrap_or(4.);
                for _ in 0..hz * 5 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                assert!(!m.returning_to_sleep() && m.effects.sleep == 0.);
                for _ in 0..hz * 40 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                assert!(m.effects.sleep > 0.99);
                m.advance(dt, 239., -29., 1, 0);
                for step in 1..=hz * 8 {
                    m.advance(dt, 0., 0., 0, 0);
                    let time = step as f32 * dt;
                    if time < m.settings.nap_after - 0.55 || delay.is_none() {
                        assert!(m.effects.sleep == 0.);
                    }
                    if time > m.settings.nap_after + 0.05 && delay.is_some() {
                        assert!(m.effects.sleep > 0.99);
                    }
                    if step == hz * 2 && delay == Some(4.) {
                        assert!(m.yaw < -0.45 && m.hotspot(152).0 < 63);
                    }
                }
                for _ in 0..hz * 2 {
                    m.advance(dt, dt * 250., 0., 0, 0);
                }
                for _ in 0..hz * 5 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                assert!(!m.returning_to_sleep() && m.effects.sleep == 0.);
            }
        }
    }

    #[test]
    fn moving_press_turns_toward_the_target_but_stationary_click_does_not() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut m = Motion::new();
            for _ in 0..hz * 2 {
                m.advance(dt, 0., 105. * dt, 0, 0);
            }
            for _ in 0..hz * 2 {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert!((m.yaw + 0.65).abs() < 0.02);
            let before = m.yaw;
            m.advance(dt, 0., 0., 1, 0);
            for _ in 0..hz / 2 {
                m.advance(dt, 0., 0., 0, 0);
                assert!((m.yaw - before).abs() < 0.02);
            }
            m.advance(dt, 197., 0., 1, 0);
            for _ in 0..hz / 5 {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert!(m.yaw > 1.3 && m.hotspot(152).0 > 90, "yaw {}", m.yaw);
        }
    }

    #[test]
    fn waking_in_place_waits_for_a_chase_before_steering() {
        for hz in [30, 60, 120, 144] {
            let mut m = Motion::new();
            let dt = 1. / hz as f32;
            for _ in 0..hz {
                m.advance(dt, 180. * dt, 0., 0, 0);
            }
            for _ in 0..hz * 45 {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert!(m.effects.sleep > 0.9);
            let before = m.yaw;
            m.advance(dt, -6., 0., 0, 0);
            for _ in 0..hz {
                m.advance(dt, 0., 0., 0, 0);
                assert!(m.wake > 0. && (before - m.yaw).abs() < 0.001);
            }
            for _ in 0..hz {
                m.advance(dt, -300. * dt, 0., 0, 0);
            }
            assert!(m.wake == 0. && m.yaw < -1.4);
        }
    }

    #[test]
    fn movement_before_a_press_never_counts_as_drag_distance() {
        for hz in [30, 60, 120, 144] {
            for text in [false, true] {
                let mut m = Motion::new();
                let dt = 1. / hz as f32;
                m.context(text, false, 0, 0., 0.);
                m.advance(dt, 150., -90., 1, 0);
                assert!(!m.is_dragging());
                m.advance(dt, 1., 0., 1, 0);
                assert!(!m.is_dragging());
                m.advance(dt, 8., 0., 1, 0);
                assert!(m.is_dragging());
                m.repress(1);
                m.advance(dt, -120., 70., 1, 0);
                assert!(!m.is_dragging());
            }
        }
    }

    #[test]
    fn consecutive_button_down_frames_make_one_double_paw_impact() {
        for hz in [30, 60, 120, 144] {
            for first in [1, 2] {
                let mut m = Motion::new();
                let mut impacts = vec![];
                for i in 0..hz {
                    let buttons = match i {
                        0 => first,
                        1..=3 => 3,
                        _ => 0,
                    };
                    let previous = m.effects.impact;
                    m.advance(1. / hz as f32, 0., 0., buttons, 0);
                    if m.effects.impact > previous {
                        impacts.push(m.paw);
                    }
                }
                assert_eq!(impacts, [3], "{hz} Hz, first button {first}");
                assert!(m.pending.is_empty() && m.tap == 1.);
            }
        }
    }

    #[test]
    fn extra_buttons_cannot_turn_a_text_selection_into_a_file_drag() {
        for extra in [2, 4] {
            let mut m = Motion::new();
            m.context(true, false, 0, 0., 0.);
            hold(&mut m, 2, 1);
            m.context(false, false, 0, 0., 0.);
            m.advance(DT, 12., 0., 1, 0);
            for mask in [1 | extra, 1, 1] {
                for _ in 0..10 {
                    m.advance(DT, 3., 0., mask, 0);
                    assert!(m.over_text() && m.is_dragging());
                    assert_eq!(m.effects.drag, 0.);
                    assert_eq!(m.effects.impact, 0.);
                }
            }
            hold(&mut m, 1, 0);
            assert!(!m.over_text() && !m.is_dragging());
            hold(&mut m, 1, 1);
            m.advance(DT, 12., 0., 1, 0);
            assert!(m.is_dragging() && m.effects.drag > 0.);
        }
    }

    #[test]
    fn drag_release_only_counts_free_motion_toward_a_shake() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (distance, legs) in [(40., 4), (110., 3)] {
                for free in [0., distance] {
                    let mut m = Motion::new();
                    m.advance(dt, 0., 0., 1, 0);
                    for sign in [1., -1., 1., -1., 1.] {
                        m.advance(dt, distance * sign, 0., 1, 0);
                    }
                    assert!(m.is_dragging() && m.fall == 0. && m.purr == 0.);
                    // Same held leg, with or without one full free leg.
                    m.from_press = Some(vec2(2. * distance, 0.));
                    m.from_release = Some(vec2(free, 0.));
                    m.advance(dt, distance + free, 0., 0, 0);
                    for i in 0..legs {
                        let dx = if i % 2 == 0 { -distance } else { distance };
                        m.advance(dt, dx, 0., 0, 0);
                    }
                    assert_eq!(m.purr > 0., free > 0. && legs == 4);
                    assert_eq!(m.fall > 0., free > 0. && legs == 3);
                }
            }
        }
    }

    #[test]
    fn drag_detected_on_release_cannot_reveal_a_stale_impact() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for text in [false, true] {
                let mut m = Motion::new();
                m.context(text, false, 0, 0., 0.);
                for _ in 0..(0.18 / dt).ceil() as usize {
                    m.advance(dt, 0., 0., 1, 0);
                }
                assert!(m.effects.impact > 0.);
                m.context(false, false, 0, 0., 0.);
                m.from_press = Some(vec2(32., 0.));
                m.from_release = Some(vec2(14., 0.));
                m.advance(dt, 46., 0., 0, 0);
                assert_eq!(m.released_drag, Some(text));
                assert!(!m.needs_clearance() && m.contact().is_none());
                assert!(m.pending.is_empty() && m.tap == 1.);
            }
        }
    }

    #[test]
    fn wheel_interrupts_without_replaying_a_drag_or_held_click() {
        for drag in [true, false] {
            let mut m = Motion::new();
            hold(&mut m, 1, 1);
            if drag {
                m.advance(DT, 20., 0., 1, 0);
            }
            hold(&mut m, 35, 1);
            assert_eq!(m.is_dragging(), drag);
            assert_eq!(m.held_anchor, !drag);
            m.advance(DT, 0., 0., 1, -120);
            assert!(m.roll.active && !m.held_anchor && m.pending.is_empty());
            hold(&mut m, 10, 1);
            assert!(m.roll.tuck > 0.95 && m.effects.drag < 0.25);
            for _ in 0..60 {
                m.advance(DT, 0., 0., 0, 0);
                assert_eq!(m.effects.impact, 0.);
                assert!(!m.is_dragging() && !m.held_anchor);
            }
            assert!(!m.roll.active && m.roll.tuck == 0.);
            assert!(m.effects.drag < 0.01 && m.effects.hold < 0.01);
            hold(&mut m, 40, 1);
            assert!(m.held_anchor && m.effects.hold > 0.98);
        }
    }

    #[test]
    fn disabled_clicks_and_wheels_leave_no_pending_contact() {
        let mut m = Motion::new();
        m.settings.left_click = false;
        m.settings.right_click = false;
        m.settings.middle_click = false;
        m.settings.chord = false;
        m.settings.scroll = false;
        for buttons in [1, 2, 3, 4] {
            for frame in 0..48 {
                let wheel = if frame % 2 == 0 { 120 } else { -120 };
                let (_, _, angle) = m.advance(DT, 0., 0., buttons, wheel);
                assert_eq!(angle, 0.);
                assert!(!m.roll.active && m.roll.tuck == 0.);
                assert!(m.pending.is_empty() && m.tap == 1.);
                assert_eq!((m.effects.impact, m.effects.hold), (0., 0.));
            }
            hold(&mut m, 1, 0);
        }
        m.settings.left_click = true;
        hold(&mut m, 12, 1);
        assert!(m.effects.impact > 0.);
        m.settings.scroll = true;
        m.advance(DT, 0., 0., 0, 120);
        assert!(m.roll.active);
    }

    #[test]
    fn disabling_rest_keeps_the_standing_pose_through_all_idle_deadlines() {
        let mut m = Motion::new();
        m.settings.sit = false;
        m.settings.stretch = false;
        m.settings.lie = false;
        m.settings.sleep = false;
        for _ in 0..45 * 60 {
            let (p, _, _) = m.advance(DT, 0., 0., 0, 0);
            assert!((p.head.y - 53.).abs() < 2.);
            assert_eq!(m.effects.sleep, 0.);
        }
        m.advance(DT, 6., 0., 0, 0);
        assert_eq!(m.wake, 0.);
    }

    #[test]
    fn disabled_soft_shake_cannot_raise_the_spin_threshold() {
        let mut m = Motion::new();
        m.settings.soft_shake = false;
        m.settings.shake_px = 60.;
        m.settings.hard_shake = true;
        m.settings.spin_px = 25.;
        m.settings.spin_speed = 400.;
        m.settings = m.settings.validated();
        for dx in [30., -30., 30., -30.] {
            m.advance(DT, dx, 0., 0, 0);
        }
        assert!(m.fall > 0. && m.purr == 0.);
    }

    #[test]
    fn disabled_walk_and_rest_stages_leave_running_and_sleep_independent() {
        let mut m = Motion::new();
        m.settings.walk = false;
        m.settings.walk_speed = 100.;
        m.settings.run = true;
        m.settings.run_speed = 60.;
        m.settings.sit = false;
        m.settings.stretch = false;
        m.settings.lie = false;
        m.settings.sleep = true;
        m.settings.sleep_after = 4.;
        m.settings = m.settings.validated();
        for _ in 0..60 {
            m.advance(DT, 75. * DT, 0., 0, 0);
        }
        assert!(m.running && m.run > 0.95);
        hold(&mut m, 3 * 60, 0);
        assert_eq!(m.effects.sleep, 0.);
        hold(&mut m, 3 * 60, 0);
        assert!(m.effects.sleep > 0.99);
        m.advance(DT, 6., 0., 0, 0);
        assert!(m.wake > 0.);
    }

    #[test]
    fn shake_controls_gate_both_gestures() {
        for (step, hard) in [(8., false), (36., true)] {
            for enabled in [false, true] {
                let mut m = Motion::new();
                m.settings.soft_shake = enabled;
                m.settings.hard_shake = enabled;
                for leg in 0..5 {
                    let dx = if leg % 2 == 0 { step } else { -step };
                    for _ in 0..5 {
                        m.advance(DT, dx, 0., 0, 0);
                    }
                }
                assert_eq!(m.fall > 0., enabled && hard);
                assert_eq!(m.purr > 0., enabled && !hard);
            }
        }
    }

    #[test]
    fn custom_drag_selection_and_hold_thresholds_apply_on_the_next_press() {
        let mut m = Motion::new();
        m.settings.hold_delay = 0.8;
        hold(&mut m, 25, 1);
        assert!(!m.held_anchor && m.effects.hold < 0.01);
        hold(&mut m, 30, 1);
        assert!(m.held_anchor && m.effects.hold > 0.95);
        hold(&mut m, 30, 0);
        m.settings.drag_px = 17.;
        m.settings.select_px = 8.;
        for (text, threshold) in [(false, 17.), (true, 8.)] {
            m.context(text, false, 0, 0., 0.);
            hold(&mut m, 1, 1);
            m.advance(DT, threshold, 0., 1, 0);
            assert!(!m.is_dragging());
            m.advance(DT, 1., 0., 1, 0);
            assert!(m.is_dragging());
            hold(&mut m, 1, 0);
        }
    }

    #[test]
    fn seated_actions_wait_for_the_next_enabled_rest_stage() {
        let mut scene = crate::Scene::new();
        scene.cats[0].style = crate::cat::Style::Sesame;
        scene.motion.settings.signature = true;
        scene.motion.settings.stretch = false;
        scene.motion.settings.stretch_after = 6.5;
        for _ in 0..7 * 60 + 30 {
            scene.simulate(DT, 0., 0., 0, 0);
        }
        assert!(scene.signature > 0.99);
        let m = &mut scene.motion;
        m.rest = 9.;
        let mut groom = crate::pose::stand();
        m.relax(&mut groom);
        assert!(groom.eye_happy > 0.8);

        m.settings.lie_after = 8.;
        let mut loaf = crate::pose::stand();
        m.relax(&mut loaf);
        assert_eq!(loaf.eye_happy, 0.);
        m.settings.lie = false;
        assert_eq!(m.seated_until(), m.settings.sleep_after);
        m.settings.sleep = false;
        assert!(m.seated_until().is_infinite());
        m.settings.stretch = true;
        assert_eq!(m.seated_until(), 6.5);
    }

    #[test]
    fn one_pixel_in_sleep_does_not_restart_the_signature_pose() {
        let mut scene = crate::Scene::new();
        scene.cats[0].style = crate::cat::Style::Sesame;
        scene.motion.settings.signature = true;
        scene.motion.settings.wake_px = 12.;
        let mut peak = 0f32;
        for _ in 0..45 * 60 {
            scene.simulate(DT, 0., 0., 0, 0);
            peak = peak.max(scene.signature);
        }
        assert!(peak > 0.95 && scene.motion.effects.sleep > 0.99);
        scene.simulate(DT, 1., 0., 0, 0);
        for _ in 0..9 * 60 {
            let (p, _, _) = scene.simulate(DT, 0., 0., 0, 0);
            assert!(scene.signature < 0.01 && scene.motion.effects.sleep > 0.99);
            assert!(p.head.y < 22. && p.eye_open < 0.02);
        }
        scene.simulate(DT, 11., 0., 0, 0);
        assert_eq!(scene.motion.wake, 0.);
        scene.simulate(DT, 1., 0., 0, 0);
        assert!(scene.motion.wake > 0. && scene.motion.effects.sleep == 0.);
    }
}
