// SPDX-License-Identifier: AGPL-3.0-only
//! The desktop marker is the point just in front of the forepaws. Commit
//! that point in screen coordinates for one jump, independent of the live
//! pointer and of the user's moving follow offset.
use super::Pursuit;
use crate::{
    Scene,
    motion::{GROUND_Y, Motion, wrap},
    pose::{self, Pose, Vec2, vec3},
    raster::smooth,
};

fn ease(t: f32, a: f32, b: f32) -> f32 {
    smooth((t - a) / (b - a))
}

fn bearing(v: Vec2) -> f32 {
    v.x.atan2(v.y / GROUND_Y)
}

#[derive(Default)]
pub(super) struct Pounce {
    phase: Phase,
    elapsed: f32,
    // Net displacement of a fast stroke, never the accumulated path length.
    stroke: Vec2,
    stroke_time: f32,
    quiet: f32,
}

#[derive(Default, Copy, Clone)]
enum Phase {
    #[default]
    Ground,
    Run,
    Load,
    Air {
        from: Vec2,
        to: Vec2,
        focus: Vec2,
        yaw: f32,
        duration: f32,
        power: f32,
    },
    Brake {
        at: Vec2,
        yaw: f32,
        duration: f32,
    },
}

impl Pounce {
    // The toy collision sweep and the displayed pose must use the same arc.
    pub(super) fn travel(t: f32) -> f32 {
        t + 0.14 * t * (1. - t)
    }

    pub(super) fn height(t: f32, power: f32) -> f32 {
        4. * t * (1. - t) * power
    }

    pub(super) const LIFT: f32 = 28.;

    // Sample the regular anticipation, flight and braking poses for a
    // committed toy jump. Both paws and ground travel use the same phase.
    pub(super) fn for_toy(
        from: Vec2,
        to: Vec2,
        time: f32,
        duration: f32,
        brake: f32,
    ) -> (Self, Vec2, bool) {
        Self::for_hunt(from, to, time, duration, brake, 0.94)
    }

    pub(super) fn for_hunt(
        from: Vec2,
        to: Vec2,
        time: f32,
        duration: f32,
        brake: f32,
        power: f32,
    ) -> (Self, Vec2, bool) {
        let yaw = bearing(to - from);
        let t = time - 0.13;
        let (phase, elapsed, at) = if t < 0. {
            (Phase::Load, time, from)
        } else if t < duration {
            let progress = t / duration;
            let at = from.lerp(to, Self::travel(progress));
            (
                Phase::Air {
                    from,
                    to,
                    focus: to,
                    yaw,
                    duration,
                    power,
                },
                t,
                at,
            )
        } else {
            (
                Phase::Brake {
                    at: to,
                    yaw,
                    duration: brake,
                },
                t - duration,
                to,
            )
        };
        (
            Self {
                phase,
                elapsed,
                ..Self::default()
            },
            at,
            t >= duration + brake,
        )
    }

    #[cfg(any(windows, test))]
    pub(super) fn change_pixel_scale(&mut self, ratio: f32) {
        match &mut self.phase {
            Phase::Air {
                from, to, focus, ..
            } => {
                *from *= ratio;
                *to *= ratio;
                *focus *= ratio;
            }
            Phase::Brake { at, .. } => *at *= ratio,
            _ => {}
        }
        self.stroke *= ratio;
    }

    pub fn active(&self) -> bool {
        !matches!(self.phase, Phase::Ground)
    }

    pub fn airborne(&self) -> bool {
        matches!(self.phase, Phase::Air { .. })
    }

    pub fn braking(&self) -> bool {
        matches!(self.phase, Phase::Brake { .. })
    }

    pub fn committed(&self) -> bool {
        self.airborne() || self.braking()
    }

    /// The first braking sample is the only touchdown edge.
    pub fn landing(&self) -> Option<(Vec2, f32)> {
        match self.phase {
            Phase::Air { to, duration, .. } => Some((to, self.elapsed / duration)),
            Phase::Brake { at, .. } if self.elapsed == 0. => Some((at, 1.)),
            _ => None,
        }
    }

    pub fn focus(&self) -> Option<Vec2> {
        match self.phase {
            Phase::Air { focus, .. } => Some(focus),
            _ => None,
        }
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.elapsed = 0.;
    }

    // A flick can span a single OS event or many refreshes. Count sparse
    // event gaps, but never let an old, slow approach pay for a fast nudge.
    fn stroke(&mut self, raw: Vec2, dt: f32, threshold: f32) -> f32 {
        if raw == Vec2::ZERO {
            if self.quiet > 0.08 {
                self.stroke = Vec2::ZERO;
                self.stroke_time = 0.;
            }
            return 0.;
        }
        if raw.dot(self.stroke) < 0. {
            self.stroke = Vec2::ZERO;
            self.stroke_time = 0.;
        }
        let span = if self.stroke_time == 0. {
            dt
        } else {
            dt + self.quiet
        };
        self.stroke += raw;
        self.stroke_time += span;
        let travel = self.stroke.length();
        if travel < threshold * self.stroke_time {
            // Allow for integer rounding at the threshold, but require
            // the measured average to qualify before reserving a stride.
            if travel + 2. < threshold * self.stroke_time {
                self.stroke = Vec2::ZERO;
                self.stroke_time = 0.;
            }
            return 0.;
        }
        travel
    }

    /// Pursuit already sampled this event and proposed a ground step.
    /// Reconcile its remaining distance with the actual trajectory so
    /// there is never a second chase to play back after landing.
    pub fn advance(
        &mut self,
        pursuit: &mut Pursuit,
        motion: &mut Motion,
        raw: Vec2,
        step: Vec2,
        dt: f32,
        unit: f32,
    ) -> Vec2 {
        let cfg = &motion.settings;
        let point = pursuit.previous.unwrap();
        let target = point - pursuit.spacing;
        let remaining = pursuit.behind + step;
        let start = target - remaining;
        let distance = remaining.length();
        let goal = bearing(remaining);
        let still = raw == Vec2::ZERO;
        let stride = cfg.dash_stride * unit;
        let min_jump = 42. * unit;
        self.elapsed += dt;
        if still {
            self.quiet += dt;
        }
        let mut proposed = step;
        if matches!(self.phase, Phase::Ground) {
            let travel = self.stroke(raw, dt, cfg.dash_trigger * unit);
            let threshold = cfg.dash_min * unit;
            // A fast, sustained sweep can be slower than the cat's top
            // speed. Leave room for the final bound as it nears the gate.
            if travel >= threshold * 0.45 && distance < stride && step.dot(raw) > 0. {
                proposed *= (0.55 * raw.length() / step.length()).min(1.);
            }
            if travel >= threshold {
                self.enter(Phase::Run);
                self.stroke = Vec2::ZERO;
                self.stroke_time = 0.;
            }
        }
        if !still {
            self.quiet = 0.;
        }
        let mut actual = proposed;
        let mut origin = start;
        match self.phase {
            Phase::Ground => {}
            Phase::Run | Phase::Load => {
                let error = wrap(goal - motion.heading()).abs();
                let settled = self.quiet >= 0.04;
                if distance < min_jump && settled {
                    self.enter(Phase::Ground);
                } else {
                    if distance > 0.5 {
                        pursuit.destination = Some(goal);
                    }
                    // Keep running on a moving target. As it stops, plant
                    // the hind paws and shorten the last ground step.
                    let ready = settled && distance <= stride * 1.18 && error < 0.18;
                    if matches!(self.phase, Phase::Run) {
                        if ready && self.elapsed >= 0.075 {
                            self.enter(Phase::Load);
                        } else if distance < stride * 1.15 {
                            let budget = (distance - stride * 0.70)
                                .max(0.)
                                .max((distance - min_jump).max(0.) * dt * 2.4)
                                .max(raw.length() * 0.65);
                            actual *= (budget / step.length().max(0.001)).min(1.);
                        }
                    }
                    if matches!(self.phase, Phase::Load) {
                        if !ready {
                            self.enter(Phase::Run);
                        } else if self.elapsed < 0.085 {
                            actual = remaining * (dt * 1.6);
                        } else {
                            let tempo = cfg.dash_speed;
                            let from = start + motion.take_chase_offset();
                            let span = (target - from).length() / unit;
                            let duration = ((0.145 + span / 2050.) / tempo).clamp(0.15, 0.65);
                            let yaw = bearing(target - from);
                            self.enter(Phase::Air {
                                from,
                                to: target,
                                focus: point,
                                yaw,
                                duration,
                                power: 0.68 + 0.32 * ease(span, 45., 310.),
                            });
                            // Spend this frame on push-off. Reporting a zero
                            // step here lets the paw gap pull the body back.
                            self.elapsed = dt;
                            origin = from;
                        }
                    }
                }
            }
            Phase::Air { .. } => {}
            Phase::Brake { at, yaw, duration } => {
                let offset = target - at;
                let again = offset.length() >= min_jump;
                let turn = again && self.elapsed > duration * 0.36;
                let heading = if turn { bearing(offset) } else { yaw };
                let aligned = wrap(heading - motion.heading()).abs() < 0.05;
                if self.elapsed >= duration && (!again || aligned || self.elapsed > duration + 0.65)
                {
                    if !again {
                        self.enter(Phase::Ground);
                        return step;
                    }
                    // A short second bound needs no extra run-up. A distant
                    // new point gets the same closing stride as the first.
                    self.enter(
                        if offset.length() <= stride * 1.18 && aligned && self.quiet >= 0.04 {
                            Phase::Load
                        } else {
                            Phase::Run
                        },
                    );
                }
                pursuit.destination = Some(heading);
                pursuit.behind = offset;
                return at - start;
            }
        }
        if let Phase::Air {
            from,
            to,
            yaw,
            duration,
            ..
        } = self.phase
        {
            let t = (self.elapsed / duration).min(1.);
            // Horizontal momentum carries the whole stride. Only the
            // last part slows as the forepaws reach the ground.
            let at = from.lerp(to, t + 0.14 * t * (1. - t));
            pursuit.destination = Some(yaw);
            pursuit.behind = target - at;
            if t >= 1. {
                self.enter(Phase::Brake {
                    at: to,
                    yaw,
                    duration: motion.settings.dash_brake,
                });
            }
            return at - origin;
        }
        pursuit.behind = remaining - actual;
        actual
    }

    pub(super) fn air_pose(t: f32, height: f32, plant: f32) -> Pose {
        Self::jump_pose(ease(t, 0.18, 0.), t, height, 0., plant)
    }

    fn jump_pose(load: f32, t: f32, height: f32, landing: f32, plant: f32) -> Pose {
        let pitch = height * (1. - 2. * t);
        let land = ease(landing, 0., 0.27) * ease(landing, 0.91, 0.27);
        let extend = ease(t, 0., 0.30) * ease(t, 1., 0.66);
        let reach = ease(t, 0., 0.26) * ease(t, 1., 0.82);
        let trail = ease(t, 0., 0.23) * ease(t, 1., 0.59);
        let gather = ease(t, 0.64, 1.) * ease(landing, 0.46, 0.);
        let mut q = pose::stand();
        q.squash = 1. - 0.13 * load - 0.12 * land - 0.035 * height;
        q.chest.y -= 8. * load + 10. * land + 2. * height - 5. * pitch;
        q.pelvis.y -= 6. * load + 5. * land - 3. * gather;
        q.chest.z += 4.5 * reach + 3. * land;
        q.pelvis.z -= 4. * trail - 5. * land;
        q.head.y -= 11. * load + 12. * land + 8.5 * height - 6. * pitch;
        q.head.z += 7. * reach + 5. * land;
        q.head_pitch = 0.17 * (2. * t - 1.) * height + 0.08 * land;
        q.ear_pitch = [0.38 * height; 2];
        q.tail_lift = 0.42 - 0.54 * height - 0.90 * pitch + 0.86 * land;
        q.tail_curl_up = 0.55 - 1.02 * height;
        // Aim the tips at the committed marker before transferring the
        // load. Compensate for the renderer stretching a compressed torso.
        let plant = plant * q.squash.sqrt();
        let contact = ease(t, 0.78, 1.) * ease(landing, 0.68, 0.21);
        for (i, k) in [1., -1.].into_iter().enumerate() {
            q.paws[i] = vec3(
                k * (10. - 3. * reach),
                (13.7 + k * 2.2 + 5. * pitch) * extend,
                17. + (25. + k * 2.) * reach + 7. * gather + 5. * land,
            );
            q.paws[i].z += (plant - q.paws[i].z) * contact;
            q.paws[i + 2] = vec3(
                k * 9.,
                (11. - k * 2. - 6. * pitch) * trail + 7. * gather,
                -16. - (27. + 2. * k) * trail + 6. * land + 5. * load,
            );
            q.paw_curl[i] = (0.12 - pitch * 0.3) * extend;
            q.paw_curl[i + 2] = 1.37 * trail + 0.4 * gather;
        }
        q
    }

    pub fn apply(&self, scene: &mut Scene, p: &mut Pose) {
        // The same clock moves the desktop marker and these joints. The
        // forepaws arrive first, then the rear paws tuck in under the hips.
        let (load, t, power, landing, blend) = match self.phase {
            Phase::Ground | Phase::Run => return,
            Phase::Load => {
                let t = ease(self.elapsed, 0., 0.085);
                (t, 0., 0., 0., t)
            }
            Phase::Air {
                duration, power, ..
            } => {
                let t = self.elapsed / duration;
                (ease(t, 0.18, 0.), t, power, 0., 1.)
            }
            Phase::Brake { duration, .. } => {
                let t = (self.elapsed / duration).min(1.);
                (0., 1., 0., t, ease(t, 0.90, 0.26))
            }
        };
        let height = Self::height(t, power);
        let pad = 3.6 * scene.cats[scene.index].paw;
        let plant = (scene.motion.paw_target().z - pad).clamp(23., 42.);
        let mut q = Self::jump_pose(load, t, height, landing, plant);
        let extend = ease(t, 0., 0.30) * ease(t, 1., 0.66);
        q.head_yaw = -0.30 * scene.motion.heading().sin() * extend;
        q.tail_side = 0.24 * p.tail_side;
        q.eye_open = p.eye_open;
        *p = p.lerp(&q, blend);
        if self.braking() {
            // Let the eyes and chin find the new point before the hind
            // feet have finished their crossing steps.
            let v = scene.motion.follow_offset;
            if v.length() > 1. {
                let error = wrap(bearing(v) - scene.motion.heading());
                p.head_yaw += error.clamp(-0.62, 0.62) * ease(landing, 0., 0.38);
            }
        }
        scene.render.lift = height * Self::LIFT;
        scene.render.flight = height;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        desktop::{Input, Pet},
        pose::vec2,
    };

    fn input(v: Vec2, hz: i32) -> Input {
        Input {
            dt: 1. / hz as f32,
            x: v.x,
            y: v.y,
            points: 190.,
            scale: 1.,
            left: v.x,
            top: v.y,
            right: 1920. - v.x,
            bottom: 1080. - v.y,
            ..Input::default()
        }
    }

    fn marker(pet: &Pet) -> Vec2 {
        let p = &pet.pursuit;
        p.previous.unwrap() - p.spacing - p.behind
    }

    fn jumping_pet() -> Pet {
        let mut pet = Pet::new();
        pet.scene.motion.settings.dash = true;
        pet
    }

    #[test]
    fn rapid_pointer_travel_launches_one_pounce_and_lands() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut pet = jumping_pet();
            // Test the distance detector in isolation, including input
            // that would otherwise deliberately trigger a shake reaction.
            pet.scene.motion.settings.hard_shake = false;
            pet.scene.motion.settings.soft_shake = false;
            let mut point = vec2(500., 420.);
            pet.sample(input(point, hz));
            for dir in [-1., 1.].into_iter().cycle().take(hz as usize) {
                point.x += dir * 75.;
                pet.sample(input(point, hz));
                assert!(!pet.pounce.active());
            }
            for _ in 0..hz {
                point.x += 750. * dt;
                pet.sample(input(point, hz));
                assert!(!pet.pounce.active());
            }
            for _ in 0..hz / 10 {
                point += vec2(-5500. * dt, 2700. * dt);
                pet.sample(input(point, hz));
            }
            assert!(pet.pounce.active(), "did not arm at {hz} Hz");
            let mut peak = 0f32;
            let mut count = 0;
            for _ in 0..hz * 2 {
                let air = pet.pounce.airborne();
                pet.sample(input(point, hz));
                if !air && pet.pounce.airborne() {
                    count += 1;
                }
                let mut p = pose::stand();
                pet.scene.render.lift = 0.;
                pet.pounce.apply(&mut pet.scene, &mut p);
                if pet.scene.render.lift > peak {
                    peak = pet.scene.render.lift;
                    if peak > 18. {
                        assert!(p.paws[0].z > 35. && p.paws[2].z < -40.);
                    }
                }
            }
            assert_eq!(count, 1);
            assert!(peak >= 18. && pet.scene.render.lift == 0.);
            assert!(!pet.pounce.active());
        }
    }

    #[test]
    fn long_run_locks_the_airborne_path_then_brakes_turns_and_bounds_again() {
        for hz in [30, 60, 120, 144] {
            for gap in [0., 90.] {
                let mut pet = jumping_pet();
                pet.tracking.gap = gap;
                pet.tracking.fixed = (gap > 0.).then_some(vec2(-1., 0.));
                let start = vec2(300., 525.);
                let first = vec2(1320., 525.);
                let next = vec2(1090., 443.);
                let offset = vec2(gap, 0.);
                let mut point = first;
                pet.sample(input(start, hz));
                let mut jumps = 0;
                let mut lands = 0;
                let mut run = 0.;
                let mut braking = 0.;
                let mut turned = 0.;
                let mut last_yaw = 0.;
                let mut from = Vec2::ZERO;
                let mut to = Vec2::ZERO;
                let mut last_t = 0.;
                for tick in 0..hz * 3 {
                    let air = pet.pounce.airborne();
                    if jumps == 1 && air {
                        point = if last_t < 0.33 {
                            vec2(1550., 780.)
                        } else {
                            next
                        };
                    }
                    pet.sample(input(point, hz));
                    let pos = marker(&pet);
                    let yaw = pet.scene.motion.heading();
                    if pet.pounce.airborne() {
                        if !air {
                            jumps += 1;
                            assert!(jumps <= 2);
                            if jumps == 1 {
                                assert!(run > 500., "{hz} Hz: ran only {run}");
                            } else {
                                assert!(braking > 0.17 && turned > 1.4, "{braking} s {turned} rad");
                            }
                            from = pos;
                            to = if jumps == 1 {
                                first - offset
                            } else {
                                next - offset
                            };
                            last_t = 0.;
                            assert!((to - from).length() > 70.);
                        }
                        let v = to - from;
                        let t = (pos - from).dot(v) / v.length_squared();
                        assert!(t >= last_t - 0.001 && t <= 1.001, "t={t} at {tick}");
                        assert!((pos - from.lerp(to, t)).length() < 0.002);
                        assert!(
                            wrap(bearing(v) - yaw).abs() < 0.003,
                            "yaw changed at {tick}"
                        );
                        assert_eq!(pet.scene.motion.chased(0, 0), (0, 0));
                        last_t = t;
                    } else if air {
                        lands += 1;
                        assert!(pet.pounce.braking() && (pos - to).length() < 0.002);
                        assert!(wrap(yaw - last_yaw).abs() < 0.001);
                    } else if jumps == 0 {
                        run = pos.x - start.x + gap;
                    } else if lands == 1 && pet.pounce.braking() {
                        braking += 1. / hz as f32;
                        assert!((pos - to).length() < 0.002);
                        let step = wrap(yaw - last_yaw);
                        assert!(step.abs() <= 10. / hz as f32);
                        turned += step.abs();
                    }
                    last_yaw = yaw;
                }
                assert_eq!((jumps, lands), (2, 2), "{hz} Hz gap {gap}");
                assert!((marker(&pet) - next + offset).length() < 0.01);
            }
        }
    }

    #[test]
    fn moving_the_pointer_in_flight_does_not_move_the_painted_landing() {
        for skin in 0..3 {
            for (delay, scale) in [(0, 1.), (42, 2.), (140, 1.5)] {
                let mut reference = jumping_pet();
                let mut moved = jumping_pet();
                let start = vec2(225., 465.);
                let target = vec2(1165., 465.);
                let other = vec2(760., 296.);
                let sample = |point, paint| Input {
                    skin,
                    scale,
                    paint,
                    points: 152.,
                    ..input(point, 60)
                };
                for pet in [&mut reference, &mut moved] {
                    pet.scene.motion.settings.follow_ms = delay;
                    pet.sample(sample(start, 0));
                }
                let mut checked = false;
                let mut last = start.x;
                for _ in 0..100 {
                    let air = reference.pounce.airborne();
                    let paint = u8::from(air || matches!(reference.pounce.phase, Phase::Load));
                    let point = if air { other } else { target };
                    let a = reference.sample(sample(target, paint));
                    let b = moved.sample(sample(point, paint));
                    if paint == 0 {
                        continue;
                    }
                    let foot = target + vec2(a.x, a.y);
                    let actual = point + vec2(b.x, b.y);
                    assert!(
                        (actual - foot).length() < 0.01,
                        "{skin} {delay}: {actual:?} vs {foot:?}"
                    );
                    assert!(
                        foot.x >= last - 0.51,
                        "backward lurch {skin} {delay}: {last} -> {}",
                        foot.x
                    );
                    last = foot.x;
                    if reference.pounce.braking() {
                        let [l, r] = moved.scene.render.forepaws;
                        let pad = actual + vec2(l.0 + r.0, l.1 + r.1) / (2. * scale);
                        assert!(
                            (pad.x - target.x).abs() < 4.5 && (pad.y - target.y).abs() < 9.,
                            "miss {skin} {delay} {scale} {pad:?} {target:?}"
                        );
                        checked = true;
                        break;
                    }
                }
                assert!(checked);
            }
        }
    }

    #[test]
    fn flight_speed_stride_and_braking_are_independent() {
        let replay = |length, speed, pause| {
            let mut pet = jumping_pet();
            let cfg = &mut pet.scene.motion.settings;
            cfg.dash_stride = length;
            cfg.dash_speed = speed;
            cfg.dash_brake = pause;
            let a = vec2(140., 500.);
            let b = vec2(1360., 500.);
            pet.sample(input(a, 120));
            let mut span = 0.;
            let mut duration = 0.;
            let mut brake = 0.;
            for _ in 0..300 {
                pet.sample(input(b, 120));
                if let Phase::Air {
                    from,
                    to,
                    duration: time,
                    ..
                } = pet.pounce.phase
                {
                    span = (to - from).length();
                    duration = time;
                }
                if pet.pounce.braking() {
                    brake += 1. / 120.;
                }
            }
            (span, duration, brake)
        };
        let (long, slow, brief) = replay(430., 0.8, 0.15);
        let (same, fast, held) = replay(430., 1.35, 0.36);
        let (short, _, _) = replay(190., 0.8, 0.15);
        assert!(long > short + 150. && (same - long).abs() < 1.);
        assert!(
            slow > fast * 1.5
                && (brief - 0.15_f32).abs() < 0.011
                && (held - 0.36_f32).abs() < 0.011
        );
    }

    #[test]
    fn fast_sweep_requires_both_gates_and_disabled_pounce_runs_to_the_end() {
        for hz in [30, 60, 120, 144] {
            for (enabled, speed, min, trigger, jump) in [
                (true, 1450., 480., 1200., true),
                (true, 1450., 480., 1900., false),
                (true, 1450., 1100., 1200., false),
                (true, 590., 480., 500., true),
                (false, 5400., 480., 1200., false),
            ] {
                let mut pet = Pet::new();
                let cfg = &mut pet.scene.motion.settings;
                cfg.dash = enabled;
                cfg.dash_min = min;
                cfg.dash_trigger = trigger;
                let mut saw_jump = false;
                let mut saw_run = false;
                for tick in 0..hz * 4 {
                    let x = 200. + (tick as f32 * speed / hz as f32).min(940.);
                    pet.sample(input(vec2(x, 500.), hz));
                    saw_run |= !pet.pounce.committed() && pet.scene.motion.travel_speed() > 300.;
                    saw_jump |= pet.pounce.airborne();
                }
                assert!(saw_run);
                assert_eq!(saw_jump, jump, "{enabled} {speed} {min} {trigger} @ {hz}");
                assert!((marker(&pet).x - 1140.).abs() < 0.01);
            }
        }
    }
}
