// SPDX-License-Identifier: AGPL-3.0-only
//! Independent blink and ear timers. Initial deadlines and blink envelope
//! follow cat-cursor's cat.rs. Settings can change during either motion.
use super::*;

pub(super) struct IdleTimer {
    pub(super) remaining: f64,
    interval: f64,
    pulse: f64,
    fraction: f64,
    seed: u32,
}

impl IdleTimer {
    fn new(first: f64, min: f64, max: f64, pulse: f64, seed: u32) -> Self {
        Self {
            remaining: first,
            interval: first,
            pulse,
            fraction: (first - min) / (max - min),
            seed,
        }
    }
    pub(super) fn eyes() -> Self {
        Self::new(2.6, 1.8, 4.5, 0.16, 0x9e37_79b9)
    }
    pub(super) fn ears() -> Self {
        Self::new(3.4, 2.5, 6., 0., 0x8c9b_af47)
    }

    pub(super) fn random(&mut self) -> f64 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f64 / 16777216.
    }

    fn advance(&mut self, dt: f32, min: f32, max: f32, pulse: f32) -> bool {
        let interval =
            |fraction: f64| f64::from(min) + (f64::from(max) - f64::from(min)) * fraction;
        let next = interval(self.fraction);
        let pulse = f64::from(pulse);
        if self.interval != next || self.pulse != pulse {
            // Rescale only the part of the cycle currently playing. A change
            // of interval must not reopen or retrigger an eye mid-blink.
            if self.pulse > 0. && self.remaining <= self.pulse {
                self.remaining *= pulse / self.pulse;
            } else {
                let span = (self.interval - self.pulse).max(0.001);
                let left = (self.remaining - self.pulse) / span;
                self.remaining = pulse + left * (next - pulse).max(0.);
            }
            self.interval = next;
            self.pulse = pulse;
        }
        self.remaining -= f64::from(dt);
        if self.remaining > 0. {
            return false;
        }
        self.fraction = self.random();
        self.interval = interval(self.fraction);
        self.remaining += self.interval;
        true
    }

    fn blink_amount(&self) -> f32 {
        if self.remaining >= self.pulse {
            return 0.;
        }
        (PI * (self.remaining / self.pulse) as f32).sin()
    }
}

impl Motion {
    // The stretch can be cut short by lying down, by sleep if lying is
    // disabled, or by another gesture. The bow underneath a crossfade is
    // frozen at the handoff so the back cannot spring up again mid-fade.
    pub(super) fn stretching(&self) -> bool {
        let cfg = &self.settings;
        cfg.stretch
            && !self.returning_to_sleep()
            && self.rest < self.tucked_after()
            && (0.0..cfg.stretch_s).contains(&(self.rest - cfg.stretch_after))
    }

    pub(super) fn bow_weight(&self) -> f32 {
        let cfg = &self.settings;
        if !cfg.stretch || self.returning_to_sleep() {
            return 0.;
        }
        let age = self.rest.min(self.tucked_after()) - cfg.stretch_after;
        envelope(age * (STRETCH_S / cfg.stretch_s), 0., 0.55, 2.1, STRETCH_S)
    }

    // Keep wake in reference animation seconds. A live speed change scales
    // only the remaining part. Do not postpone the brief nap deadline.
    pub(super) fn wake_step(&self, dt: f32) -> f32 {
        let mut duration = self.settings.wake_s;
        if self.settings.sleep {
            duration = duration.min(self.asleep_at() - 0.2);
        }
        dt * (WAKE_S / duration)
    }

    // Anticipate the pose at the end of the bow. A very short return
    // goes straight to a loaf. Do not stand up between two low poses.
    fn landing(&self, start: f32) -> f32 {
        let finish = self.rest + self.wake / self.wake_step(1.);
        curve(0., 0.55, finish - start)
    }

    fn wake_handoff(&self) -> f32 {
        let at = if self.settings.sit {
            self.sit_at().min(self.tucked_after())
        } else {
            self.tucked_after()
        };
        self.landing(at)
    }

    fn bow_remaining(&self) -> f32 {
        curve(0.11, 1.14, self.wake)
    }

    pub(super) fn waking_pose(&self, mut rest: Pose) -> Pose {
        let elapsed = WAKE_S - self.wake;
        let k = self.wake_handoff();
        let upright = rest.lerp(
            &wake_pose(elapsed, self.wake_sleep),
            curve(0., 0.24, self.wake),
        );
        if k == 0. {
            return upright;
        }
        if self.settings.lie {
            // The underlying rest pose continues its own descent. This
            // lead-in disappears once the loaf is fully in place.
            let lead = self.landing(self.lie_at()) * (1. - self.effects.sleep);
            rest = rest.lerp(&pose::loaf(1.), lead);
        }
        let bow = wake_bow(elapsed, self.wake_sleep);
        upright.lerp(&rest.lerp(&bow, self.bow_remaining()), k)
    }

    pub(crate) fn rest_visible(&self) -> bool {
        if self.wake <= 0. {
            return true;
        }
        let k = self.wake_handoff();
        let weight = (1. - k) * curve(0., 0.24, self.wake) + k * self.bow_remaining();
        weight < 0.5
    }

    // Called by both Windows surfaces after the initial full-rate window.
    // Look ahead by one possible slow frame to catch the start of a gesture.
    pub(crate) fn rest_fps(&self) -> u32 {
        let cfg = &self.settings;
        let due = |start: f32, span: f32| (-0.05..span + 0.12).contains(&(self.rest - start));
        let settled = self.effects.sleep >= 0.999 && !self.loading;
        let approach = self.rest_approach();
        let changing = self.recovery.collecting()
            || self.recovery.pivoting
            || self.idle_travelling()
            || self.roll.active
            || self.wake > 0.
            || self.fall > 0.
            || self.purr > 0.
            || self.loading
            || self.effects.loading > 0.01
            || self.speech().is_some()
            || self.turn.abs() > 0.08
            || self.top_reach() > 0.01
                && self.guide_age() >= -cfg.edge_fold_s * 0.7 - 0.05
                && self.guide_age() < cfg.edge_swing_s
            || (approach > 0. && approach < 1.)
            || self.desktop_overlay && !cfg.follow_enabled && self.rest < 1.1
            || cfg.sit && due(self.sit_at(), 0.55)
            || cfg.lie && due(self.lie_at(), 0.72)
            || cfg.sleep
                && (if self.returning_to_sleep() {
                    due(self.asleep_at() - 0.5, 0.5)
                } else {
                    due(self.asleep_at(), cfg.sleep_blend_s)
                })
            || cfg.stretch
                && !self.returning_to_sleep()
                && self.rest < self.tucked_after()
                && due(cfg.stretch_after, cfg.stretch_s)
            || self.grooming().is_some()
            || (!settled && cfg.blink_fx && self.blink.remaining <= f64::from(cfg.blink_s + 0.05))
            || (cfg.ear_fx
                && (self.twitch.remaining <= 0.10 || self.ear.iter().any(|x| *x > 0.032)));
        if changing {
            cfg.transition_fps
        } else if settled {
            cfg.sleep_fps
        } else {
            cfg.idle_fps
        }
    }

    pub(super) fn idle_timers(&mut self, dt: f32) {
        let cfg = &self.settings;
        self.blink
            .advance(dt, cfg.blink_min_s, cfg.blink_max_s, cfg.blink_s);
        if self.twitch.advance(dt, cfg.ear_min_s, cfg.ear_max_s, 0.) {
            let i = usize::from(self.twitch.random() >= 0.5);
            self.ear[i] = 0.50;
            if self.effects.sleep > 0.6 {
                self.ear[1 - i] = 0.34;
            }
        }
        for x in &mut self.ear {
            *x *= (-6. * dt).exp();
        }
    }

    pub(super) fn face_details(&self, p: &mut Pose) {
        // The resize brace opens the resting eyes. Blinking belongs on top
        // of that pose, while a sleeping or waking animal keeps its own lids.
        if self.settings.blink_fx {
            let blink = self.blink.blink_amount() * curve(0.9, 0., self.wake);
            p.eye_open = (p.eye_open * (1. - blink)).max(p.eye_open.min(0.06));
        }
        if self.settings.ear_fx {
            for (i, amount) in self.ear.iter().enumerate() {
                let sleep = self.effects.sleep;
                // The second ear trails the first by about 55 ms. A
                // gentle spring back keeps the sleeping head still.
                let peak = self.ear[0].max(self.ear[1]);
                let flick = if sleep > 0. && peak > 0.035 && *amount > 0. {
                    let age = -(peak * 2.).ln() / 6.0 - if *amount < peak { 0.055 } else { 0. };
                    let pulse = envelope(age, 0., 0.047, 0.070, 0.167)
                        - 0.32 * envelope(age, 0.145, 0.202, 0.220, 0.307);
                    pulse * sleep * (*amount / peak)
                } else {
                    0.
                };
                let twitch = amount * (1. - sleep);
                p.ear_pitch[i] += 0.55 * twitch + 0.175 * flick;
                p.ear_splay[i] += 0.30 * twitch + 0.145 * flick;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resize_can_hold_both_paws_without_holding_the_eyes_open() {
        for hz in [30, 60, 120, 144] {
            for form in [
                Form::Vertical,
                Form::Horizontal,
                Form::DownLeft,
                Form::DownRight,
                Form::Move,
            ] {
                let dt = 1. / hz as f32;
                let mut m = Motion::new();
                m.pointer_form(form);
                let mut min = 1_f32;
                let mut frames = 0;
                for tick in 0..3 * hz {
                    let (p, _, _) = m.advance(dt, 0., 0., 0, 0);
                    if tick < 2 * hz {
                        continue;
                    }
                    assert!(m.pointer.reach > 0.98);
                    if p.eye_open < 0.55 {
                        frames += 1;
                    }
                    min = min.min(p.eye_open);
                }
                assert!(
                    min < 0.2 && (0.055..=0.15).contains(&(frames as f32 * dt)),
                    "{form:?} {hz} Hz {min} {frames}"
                );
                assert!(m.body.pose.eye_open > 0.95);
            }
        }
    }

    #[test]
    fn live_interval_edits_preserve_the_active_blink_and_do_not_reset_the_other_clock() {
        let dt = 1. / 120.;
        let mut a = Motion::new();
        let mut b = Motion::new();
        for _ in 0..302 {
            a.advance(dt, 0., 0., 0, 0);
            b.advance(dt, 0., 0., 0, 0);
        }
        assert!(a.blink.blink_amount() > 0.99);
        let mut cfg = a.settings.clone();
        cfg.blink_min_s = 0.5;
        cfg.blink_max_s = 0.5;
        cfg.blink_s = 0.32;
        a.apply_settings(cfg);
        a.advance(dt, 0., 0., 0, 0);
        b.advance(dt, 0., 0., 0, 0);
        assert!(a.blink.blink_amount() > 0.98);
        let mut times = Vec::new();
        for i in 1..=2400 {
            let left = a.blink.remaining;
            a.advance(dt, 0., 0., 0, 0);
            b.advance(dt, 0., 0., 0, 0);
            assert_eq!(a.ear, b.ear);
            if a.blink.remaining > left {
                times.push(i);
            }
        }
        assert_eq!(times.len(), 40);
        assert!(times.windows(2).all(|v| v[1] - v[0] == 60));
    }

    #[test]
    fn both_ears_flick_gently_without_waking_the_sleeping_pose() {
        let mut m = Motion::new();
        m.effects.sleep = 1.;
        m.twitch.remaining = 0.001;
        let mut peaks = [0f32; 2];
        for i in 0..72 {
            m.idle_timers(1. / 120.);
            let mut p = pose::sleep(1.);
            m.face_details(&mut p);
            assert_eq!(p.eye_open, 0.);
            for (j, splay) in p.ear_splay.into_iter().enumerate() {
                peaks[j] = peaks[j].max(splay.abs());
                if i > 54 {
                    assert!(splay.abs() < 0.001);
                }
            }
        }
        assert!(peaks.into_iter().all(|x| (0.08..0.18).contains(&x)));
    }

    #[test]
    fn changing_the_ear_range_preserves_blink_timing_and_waking_breath_phase() {
        let mut a = Motion::new();
        let mut b = Motion::new();
        let dt = 1. / 60.;
        let mut phase = 0.;
        let mut flicks = 0;
        for i in 0..720 {
            if i % 180 == 0 {
                let mut cfg = a.settings.clone();
                cfg.awake_breath_s = if i % 360 == 0 { 1.5 } else { 8. };
                cfg.ear_min_s = 1.;
                cfg.ear_max_s = 1.;
                a.apply_settings(cfg);
            }
            let left = a.twitch.remaining;
            a.advance(dt, 0., 0., 0, 0);
            b.advance(dt, 0., 0., 0, 0);
            assert_eq!(a.blink.remaining, b.blink.remaining);
            phase = (phase + dt * TAU / a.settings.awake_breath_s).rem_euclid(TAU);
            assert!(wrap(a.breath - phase).abs() < 0.0004);
            flicks += usize::from(a.twitch.remaining > left);
        }
        assert_eq!(flicks, 12);
    }

    #[test]
    fn adjusting_the_tail_does_not_scale_the_head_or_cancel_grooming() {
        let mut m = Motion::new();
        m.rest = 3.;
        m.time = 1.;
        let pose = |m: &Motion| {
            let mut p = pose::stand();
            m.relax(&mut p);
            p
        };
        let p = pose(&m);
        m.settings.tail_sway = 0.;
        let no_tail = pose(&m);
        assert_eq!(no_tail.head, p.head);
        assert_eq!(no_tail.tail_side, pose::stand().tail_side);
        assert_ne!(p.tail_side, no_tail.tail_side);
        m.settings.idle_sway = 0.;
        assert_eq!(pose(&m).chest.x, pose::stand().chest.x);
        m.rest = m.sit_at() + m.settings.groom_delay + 0.7;
        assert!(pose(&m).eye_happy > 0.7);
    }

    #[test]
    fn old_profiles_receive_idle_defaults_and_reversed_ranges_stay_valid() {
        use crate::settings::Settings;
        let old: Settings = serde_json::from_str(r#"{"blink_fx":false,"ear_fx":true}"#).unwrap();
        assert_eq!(
            (old.blink_min_s, old.blink_max_s, old.blink_s),
            (1.8, 4.5, 0.16)
        );
        assert_eq!((old.ear_min_s, old.ear_max_s), (2.5, 6.));
        let cfg = Settings {
            blink_min_s: 50.,
            blink_max_s: 1.,
            blink_s: 1.,
            ear_min_s: 5.,
            ear_max_s: 2.,
            idle_sway: 3.,
            tail_sway: -2.,
            awake_breath_s: 0.,
            ..old
        }
        .validated();
        assert_eq!(
            (cfg.blink_min_s, cfg.blink_max_s, cfg.blink_s),
            (30., 30., 0.32)
        );
        assert_eq!((cfg.ear_min_s, cfg.ear_max_s), (5., 5.));
        assert_eq!(
            (cfg.idle_sway, cfg.tail_sway, cfg.awake_breath_s),
            (2., 0., 1.5)
        );
        assert!(!cfg.blink_fx && cfg.ear_fx);
    }
    #[test]
    fn brief_wake_blends_into_the_next_visible_pose_and_skips_hidden_words() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for nap in [3., 4., 7.] {
                let mut m = Motion::new();
                m.settings.nap_after = nap;
                m.settings.say_wake = "awake".into();
                m.settings.say_sit = "sit".into();
                m.settings.say_lie = "loaf".into();
                m.settings.say_sleep = "sleep".into();
                m.rest = 45.;
                for _ in 0..hz {
                    m.advance(dt, 0., 0., 0, 0);
                }
                m.advance(dt, 6., 0., 0, 0);
                assert_eq!(m.speech().unwrap().0, "awake");
                let mut peak = 0_f32;
                let mut last = m.body.pose.head.y;
                let mut first_sit = None;
                for tick in 1..=(hz as f32 * nap) as u32 + 2 {
                    let (p, _, _) = m.advance(dt, 0., 0., 0, 0);
                    if (2.0..3.0).contains(&m.rest) {
                        peak = peak.max((p.head.y - last).abs() / dt);
                    }
                    last = p.head.y;
                    let label = m.speech().map_or("", |v| v.0);
                    if label == "sit" {
                        assert!(m.rest_visible() && m.rest < m.lie_at());
                        first_sit.get_or_insert(m.rest);
                    }
                    if tick as f32 * dt > nap + 0.005 {
                        assert_eq!(label, "sleep");
                    }
                }
                if nap == 3. {
                    assert!(first_sit.is_none());
                    assert!(peak < 95., "{hz} Hz {peak}");
                } else if nap == 4. {
                    assert!((2.15..2.24).contains(&first_sit.unwrap()));
                    assert!(peak < 65., "{hz} Hz {peak}");
                } else {
                    assert!((3.49..3.55).contains(&first_sit.unwrap()));
                }
                assert!(m.effects.sleep > 0.99);
            }
        }
    }

    #[test]
    fn a_short_schedule_hands_off_the_bow_and_its_caption_together() {
        for hz in [30, 60, 120, 144] {
            for lie in [true, false] {
                let dt = 1. / hz as f32;
                let mut m = Motion::new();
                let cfg = &mut m.settings;
                cfg.sit_after = 1.;
                cfg.stretch_after = 2.5;
                cfg.lie = lie;
                cfg.lie_after = 3.;
                cfg.sleep_after = 4.;
                cfg.say_stretch = "bow".into();
                cfg.say_seconds = 3.;
                let cutoff = m.tucked_after();
                let mut shown = false;
                for _ in 0..hz * 6 {
                    m.advance(dt, 0., 0., 0, 0);
                    if m.speech().is_some() {
                        assert!(m.stretching() && m.rest < cutoff);
                        shown = true;
                    }
                    if m.rest > cutoff + 0.6 {
                        assert!((m.yaw + PI / 4.).abs() < 0.04, "{} {}", m.rest, m.yaw);
                    }
                }
                assert!(shown);
                let mut cfg = m.settings.clone();
                cfg.stretch_s = 5.6;
                m.apply_settings(cfg);
                m.advance(dt, 0., 0., 0, 0);
                assert!(m.speech().is_none() && !m.stretching());
            }
        }
    }

    #[test]
    fn live_wake_speed_changes_preserve_pose_progress_and_yield_to_a_chase() {
        for hz in [30, 60, 120, 144] {
            for seconds in [1.4, 2.8, 5.6] {
                let dt = 1. / hz as f32;
                let mut m = Motion::new();
                m.settings.quick_nap = false;
                m.rest = 45.;
                m.advance(dt, 0., 0., 0, 0);
                m.advance(dt, 6., 0., 0, 0);
                for _ in 0..hz / 2 {
                    m.advance(dt, 0., 0., 0, 0);
                }
                let left = m.wake;
                let mut cfg = m.settings.clone();
                cfg.wake_s = seconds;
                m.apply_settings(cfg);
                assert_eq!(left, m.wake);
                m.advance(dt, 0., 0., 0, 0);
                assert!((m.wake - (left - dt * WAKE_S / seconds)).abs() < 0.00001);
                m.advance(dt, 60., 0., 0, 0);
                assert!(m.wake == 0.);
            }
        }
    }

    #[test]
    fn independent_rest_durations_use_the_same_deadlines_as_their_captions() {
        let mut m = Motion::new();
        for (groom, bow, deep, fade) in [
            (0.8, 1.4, 1., 0.5),
            (1.85, 2.8, 7., 1.2),
            (4., 5.6, 20., 3.),
        ] {
            let cfg = &mut m.settings;
            cfg.stretch_after = 14.;
            cfg.lie_after = 20.;
            cfg.sleep_after = 55.;
            cfg.groom_s = groom;
            cfg.stretch_s = bow;
            cfg.doze_s = deep;
            cfg.sleep_blend_s = fade;
            cfg.say_groom = "wash".into();
            cfg.say_stretch = "bow".into();
            cfg.say_seconds = 3.;
            for (start, duration, caption) in [
                (m.settings.sit_after + m.settings.groom_delay, groom, "wash"),
                (14., bow, "bow"),
            ] {
                m.rest = start + 0.05;
                m.advance(0.01, 0., 0., 0, 0);
                assert_eq!(m.speech().unwrap().0, caption);
                m.rest = start + duration;
                m.advance(0.01, 0., 0., 0, 0);
                assert!(m.speech().is_none());
            }
            m.rest = m.lie_at() + m.settings.doze_delay + deep * 0.5;
            m.time = 0.;
            m.effects.sleep = 0.;
            let mut p = pose::stand();
            let before = p.eye_open;
            m.relax(&mut p);
            assert!((p.eye_open - before * 0.6).abs() < 1e-5);
            m.rest = m.settings.sleep_after + fade * 0.5 - 0.01;
            m.advance(0.01, 0., 0., 0, 0);
            assert!((m.effects.sleep - 0.5).abs() < 0.001);
        }
    }

    #[test]
    fn legacy_profiles_and_off_grid_cadences_are_normalized() {
        use crate::settings::Settings;
        let cfg: Settings = serde_json::from_str(r#"{"fps":75}"#).unwrap();
        assert_eq!(
            (cfg.transition_fps, cfg.idle_fps, cfg.sleep_fps),
            (60, 30, 21)
        );
        let params:Settings=serde_json::from_str(r#"{"transition_fps":200,"idle_fps":59.5,"sleep_fps":-1,"wake_s":0,"stretch_s":7,"sleep_blend_s":0,"groom_s":10,"doze_s":0}"#).unwrap();
        let p = params.validated();
        assert_eq!((p.transition_fps, p.idle_fps, p.sleep_fps), (144, 60, 12));
        assert_eq!(
            (p.wake_s, p.stretch_s, p.sleep_blend_s, p.groom_s, p.doze_s),
            (1.4, 5.6, 0.5, 4., 1.)
        );
    }

    #[test]
    #[cfg(windows)]
    fn the_slow_timer_never_cuts_a_rest_transition_in_half() {
        use std::time::Duration;
        for hz in [30, 60, 75, 120, 144] {
            let mut scene = crate::Scene::new();
            let active = Duration::from_secs_f64(1. / hz as f64);
            let mut quiet = Duration::ZERO;
            let mut animated = 0;
            let mut still = 0;
            let mut asleep = Duration::ZERO;
            let mut flicks = 0;
            while quiet < Duration::from_secs(47) {
                let period = scene.frame_interval(active, quiet);
                assert!(period >= active);
                let at = quiet.as_secs_f32();
                let fps = (1. / period.as_secs_f64()).round() as u32;
                if quiet <= Duration::from_secs(3) {
                    assert_eq!(fps, hz);
                }
                if (4.5..5.5).contains(&at)
                    || (6.0..6.55).contains(&at)
                    || (8.2..9.9).contains(&at)
                    || (10.1..12.9).contains(&at)
                    || (13.0..13.7).contains(&at)
                    || (40.0..41.2).contains(&at)
                {
                    assert_eq!(fps, hz.min(60), "{hz} Hz {at}");
                    animated += 1;
                } else if at >= 42. {
                    // A sleeping cat still animates its ears. Check the
                    // short high-rate window separately from quiet sleep.
                    let flick = scene.motion.twitch.remaining <= 0.10
                        || scene.motion.ear.iter().any(|&angle| angle > 0.032);
                    assert_eq!(fps, if flick { hz.min(60) } else { 21 });
                    flicks += u32::from(flick);
                    asleep += period;
                } else if (19.0..39.0).contains(&at) && fps == 30 {
                    still += 1;
                }
                scene.simulate(period.as_secs_f32(), 0., 0., 0, 0);
                quiet += period;
            }
            // The six transition windows above total 7.95 seconds.
            let expected = (7.95 * hz.min(60) as f32).round() as i32;
            assert!(
                (animated - expected).abs() <= 6
                    && still > 200
                    && flicks > 0
                    && (4.94..=5.06).contains(&asleep.as_secs_f64()),
                "{hz} Hz {animated} {still} {asleep:?} {flicks}"
            );
            assert_eq!(scene.frame_interval(active, Duration::ZERO), active);
            scene.motion.settings.sleep_fps = 144;
            assert_eq!(scene.frame_interval(active, quiet), active);
        }
    }
}
