// SPDX-License-Identifier: AGPL-3.0-only
//! Live profile transitions shared by the desktop and playground.
use super::{Landing, Motion, Scroll, TAU};
use crate::{pose::Vec2, settings::Settings};

impl Settings {
    pub(super) fn accepts_key(&self, source: u8) -> bool {
        if !self.actions_enabled || !self.strike_enabled {
            return false;
        }
        match source {
            1 => self.left_click,
            2 => self.right_click,
            3 => self.chord,
            4 => self.middle_click,
            _ => false,
        }
    }

    pub(crate) fn accepts_buttons(&self, buttons: u8) -> bool {
        [1, 2, 3, 4]
            .into_iter()
            .any(|key| buttons & key == key && self.accepts_key(key))
    }

    fn accepts_drag(&self, text: bool) -> bool {
        if text { self.text } else { self.drag }
    }

    pub(crate) fn accepts_scroll(&self, direction: i32) -> bool {
        self.actions_enabled
            && self.scroll
            && match direction.signum() {
                1 => self.scroll_up,
                -1 => self.scroll_down,
                _ => self.scroll_up || self.scroll_down,
            }
    }
}

impl Scroll {
    // Turning off a gesture discards its input immediately. Preserve the
    // visible angle and velocity, then settle on the closest upright pose
    // within braking distance. An allowed wheel packet can take over again.
    fn finish_turn(&mut self, tempo: f32) {
        if !self.active || self.landing.is_some() && (self.goal - self.angle).abs() < TAU {
            return;
        }
        let predicted = self.angle + self.speed * (0.09 / tempo);
        let distance = (predicted / TAU).round() * TAU - self.angle;
        let duration = (0.12 + 0.046 * distance.abs()) / tempo;
        self.goal = self.angle + distance;
        self.landing = Some(Landing {
            start: self.angle,
            initial: self.speed,
            cruise: (distance / duration - 0.5 * Landing::RAMP * self.speed) / (1. - Landing::RAMP),
            duration,
            elapsed: 0.,
        });
    }
}

impl Motion {
    // Decide before pursuit spends a frame pulling a clicking paw to
    // the new pointer. Use the raw desktop point, not the cat's delayed
    // displacement: a click on a distant but stationary target must land.
    pub(crate) fn prioritize_travel(&mut self, point: Vec2, buttons: u8, text: bool) -> bool {
        let fresh = buttons & !self.buttons != 0;
        let first = self.buttons == 0 && buttons != 0;
        let active = self.tap < 1. || !self.pending.is_empty() || self.effects.impact > 0.;
        let selecting = self.settings.text
            && if first {
                text && buttons & 1 != 0
            } else {
                self.text_press
            };
        let long = !first && (self.press_time >= self.settings.hold_delay || self.held_anchor);
        let deliberate = buttons != 0 && (selecting || long && self.settings.drag);
        // Moving early cancels the tap. Once the same held stroke meets
        // both drag thresholds, let the existing grip ease in mid-stride.
        // A release alone must never start the grip or its rebound.
        if self.buttons == 0 || (self.dragging && deliberate) {
            self.moving_press = false;
        }
        if self.moving_press {
            return true;
        }
        let mut threshold = self.settings.move_px.max(1.);
        if buttons != 0 && self.settings.drag {
            threshold = threshold.min(self.settings.drag_px);
        }
        // On Windows both edges can arrive before the first paint. Only
        // use native offsets after the down edge, never the approach.
        let span = self
            .from_press
            .map_or(0., Vec2::length)
            .max(self.press_peak);
        let departed = self
            .strike_origin
            .is_some_and(|at| (point - at).length() > threshold)
            || self.from_release.is_some_and(|d| d.length() > threshold);
        let fast_start = first && self.settings.accepts_buttons(buttons) && span > threshold;
        let interrupt = !deliberate && (fast_start || active && (departed || span > threshold));
        if interrupt {
            self.cancel_strike();
            self.speech.interrupt_click();
            self.moving_press = fast_start || self.buttons != 0 && !fresh;
        }
        if fresh && !self.moving_press {
            self.strike_origin = Some(point);
        } else if !active || interrupt {
            self.strike_origin = None;
        }
        interrupt && (!fresh || fast_start)
    }

    // Do not cancel the entire input stream. The actual held mask, initial
    // text role and unrelated gesture progress must survive a profile edit.
    pub(crate) fn apply_settings(&mut self, cfg: Settings) {
        if self.settings.actions_enabled != cfg.actions_enabled {
            let desktop = self.desktop_overlay;
            *self = Motion::new();
            self.settings = cfg;
            if desktop {
                self.start_desktop();
            }
            return;
        }
        if !cfg.dash {
            self.ground.rush = Default::default();
        }
        if !cfg.dash && !cfg.portal {
            self.pouncing = false;
        }
        if !cfg.sleep {
            self.drowsy = false;
            self.effects.sleep = 0.;
        }
        if !cfg.loading {
            self.loading = false;
            self.thinking = false;
            self.effects.loading = 0.;
        }
        if !cfg.wake {
            self.wake = 0.;
        }
        let cancel_drag = self.dragging && !cfg.accepts_drag(self.text_press);
        if cancel_drag || (!self.dragging && !cfg.accepts_drag(self.released_text)) {
            self.drag_mix = 0.;
            self.drag_rebound = 0.;
            self.push = Default::default();
        }
        if cancel_drag {
            self.dragging = false;
            self.released_drag = None;
            self.drag_turn = Default::default();
            self.effects.drag = 0.;
        }
        self.text = self.on_caret && cfg.text;
        if !cfg.text {
            self.effects.text = 0.;
        }
        if !cfg.accepts_drag(self.released_text) {
            self.clearance_left = 0.;
        }
        self.pending.retain(|press| cfg.accepts_key(press.source));
        if self.source != 0 && !cfg.accepts_key(self.source) {
            self.tap = 1.;
            self.source = 0;
            self.repeat_tap = false;
            self.paw = 0;
            self.strike_aim = None;
            self.effects.impact = 0.;
        }
        if !cfg.hold || self.source == 0 {
            self.held_anchor = false;
            self.hold_stretch = 0.;
            self.effects.hold = 0.;
            self.release = 0.;
        }
        if !cfg.impact_fx {
            self.effects.impact = 0.;
        }
        // The forward spin convention is opposite to Windows wheel signs.
        if self.roll.active && !cfg.accepts_scroll(-(self.roll.sign as i32)) {
            self.roll.finish_turn(cfg.scroll_speed);
        }
        if !cfg.volume {
            self.voice = 0.;
            self.volume_event = 0;
            self.effects.meow = 0.;
        }
        if !cfg.soft_shake {
            self.purr = 0.;
            self.effects.happy = 0.;
        }
        if !cfg.hard_shake {
            self.fall = 0.;
            self.effects.dizzy = 0.;
        }
        if cfg.soft_shake != self.settings.soft_shake || cfg.hard_shake != self.settings.hard_shake
        {
            self.strokes = Default::default();
            self.hand_shake = Default::default();
        }
        self.speech.apply_settings(&cfg, cancel_drag);
        self.settings = cfg;
    }
}

#[cfg(test)]
mod tests {
    use crate::Scene;

    const DT: f32 = 1. / 120.;

    fn start() -> Scene {
        let mut scene = Scene::new();
        scene.motion.settings.skin = scene.cats[scene.current()].name.clone();
        scene
    }

    fn apply(scene: &mut Scene, change: impl FnOnce(&mut crate::settings::Settings)) {
        let mut cfg = scene.motion.settings.clone();
        change(&mut cfg);
        scene.apply_settings(cfg.validated());
    }

    #[test]
    fn disabled_selection_does_not_start_a_file_drag() {
        let mut scene = start();
        apply(&mut scene, |s| {
            s.text = false;
            s.say_drag = "拖动".into();
            s.say_drag_end = "拖完".into();
            s.say_select = "划词".into();
        });
        let m = &mut scene.motion;
        m.context(true, false, 0, 0., 0.);
        m.advance(DT, 0., 0., 1, 0);
        m.context(false, false, 0, 0., 0.);
        m.advance(DT, 35., 0., 1, 0);
        assert!(!m.needs_clearance() && m.speech().is_none());
        m.advance(DT, 0., 0., 0, 0);
        assert!(m.speech().is_none());
        // A fresh press outside the edit control still starts a file drag.
        m.advance(DT, 0., 0., 1, 0);
        m.advance(DT, 35., 0., 1, 0);
        assert!(m.is_dragging() && m.speech().unwrap().0 == "拖动");
    }

    #[test]
    fn switching_off_an_active_drag_does_not_fabricate_a_release() {
        for text in [false, true] {
            for hz in [30, 60, 120, 144] {
                let dt = 1. / hz as f32;
                let mut scene = start();
                apply(&mut scene, |s| {
                    s.say_drag = "拖".into();
                    s.say_select = "选".into();
                    s.say_drag_end = "放".into();
                    s.say_select_end = "好".into();
                    s.say_release = "松".into();
                });
                scene.context(text, false, 0, 0., 0.);
                scene.motion.advance(dt, 0., 0., 1, 0);
                scene.context(false, false, 0, 0., 0.);
                scene.motion.advance(dt, 30., 0., 1, 0);
                assert!(scene.motion.is_dragging());
                apply(&mut scene, |s| {
                    if text { s.text = false } else { s.drag = false }
                });
                let m = &mut scene.motion;
                for held in [1, 1, 0, 0] {
                    m.advance(dt, 3., 0., held, 0);
                    assert!(!m.needs_clearance() && m.speech().is_none());
                }
            }
        }
    }

    #[test]
    fn disabling_a_spin_lands_without_a_jump_or_an_extra_caption() {
        for fps in [30, 60, 120, 144] {
            let dt = 1. / fps as f32;
            for tempo in [0.5, 1., 2.] {
                for sign in [-1, 1] {
                    let mut scene = start();
                    apply(&mut scene, |s| {
                        s.scroll_speed = tempo;
                        s.say_scroll = "滚".into();
                        s.say_scroll_end = "停".into();
                    });
                    for _ in 0..fps {
                        let (_, _, a) = scene.motion.advance(dt, 0., 0., 0, sign * 120);
                        if super::super::wrap(a).abs() > 1.6 {
                            break;
                        }
                    }
                    let mut angle = scene.motion.roll.angle;
                    assert!(super::super::wrap(angle).abs() > 1.6);
                    apply(&mut scene, |s| s.scroll = false);
                    assert_eq!(scene.motion.roll.angle, angle);
                    for tick in 0..fps * 2 {
                        if tick == 2 {
                            apply(&mut scene, |s| s.scroll = true);
                        }
                        let (_, _, next) = scene.motion.advance(dt, 0., 0., 0, 0);
                        assert!(super::super::wrap(next - angle).abs() < dt * tempo * 22.);
                        assert!(scene.motion.speech().is_none());
                        angle = next;
                    }
                    assert!(!scene.motion.roll.active);
                    assert_eq!((angle, scene.motion.roll.tuck), (0., 0.));
                }
            }
        }
    }

    #[test]
    fn disabling_a_wheel_direction_prevents_a_late_stop_and_keeps_the_opposite_direction() {
        for up in [false, true] {
            let mut scene = start();
            apply(&mut scene, |s| {
                s.say_scroll_end = "停滚".into();
                s.say_scroll = "滚".into();
                s.scroll_stop_s = 0.6;
            });
            let delta = if up { 120 } else { -120 };
            scene.motion.advance(DT, 0., 0., 0, delta);
            assert_eq!(scene.motion.speech().unwrap().0, "滚");
            apply(&mut scene, |s| {
                if up {
                    s.scroll_up = false
                } else {
                    s.scroll_down = false
                }
            });
            let mut stale = 0;
            for _ in 0..120 {
                scene.motion.advance(DT, 0., 0., 0, 0);
                stale += usize::from(scene.motion.speech().is_some());
            }
            assert_eq!(stale, 0);
            scene.motion.advance(DT, 0., 0., 0, -delta);
            assert_eq!(scene.motion.speech().unwrap().0, "滚");
            for _ in 0..80 {
                scene.motion.advance(DT, 0., 0., 0, 0);
            }
            assert_eq!(scene.motion.speech().unwrap().0, "停滚");
        }
    }

    #[test]
    fn disabled_clicks_cannot_play_pending_contacts_or_resume_old_streaks() {
        for key in [1, 2, 3, 4] {
            let mut scene = start();
            apply(&mut scene, |s| {
                s.say_click = "点".into();
                s.say_combo = "双".into();
                s.say_multi = "多".into();
            });
            for b in [key, 0, key, 0] {
                scene.motion.advance(DT, 0., 0., b, 0);
            }
            let toggle = |s: &mut crate::settings::Settings, on: bool| match key {
                1 => s.left_click = on,
                2 => s.right_click = on,
                3 => s.chord = on,
                _ => s.middle_click = on,
            };
            apply(&mut scene, |s| toggle(s, false));
            let mut impacts = 0;
            for _ in 0..24 {
                scene.motion.advance(DT, 0., 0., 0, 0);
                impacts += usize::from(scene.motion.contact().is_some());
            }
            assert_eq!(impacts, 0);
            apply(&mut scene, |s| toggle(s, true));
            scene.motion.advance(DT, 0., 0., key, 0);
            assert_eq!(scene.motion.speech().unwrap().0, "点");
        }
    }

    #[test]
    fn disabling_volume_clears_the_current_meow_even_if_reenabled_immediately() {
        let mut scene = start();
        scene.context(false, false, 1, 0., 0.);
        for _ in 0..15 {
            scene.motion.advance(DT, 0., 0., 0, 0);
        }
        assert!(scene.message().is_some());
        apply(&mut scene, |s| s.volume = false);
        scene.motion.advance(DT, 0., 0., 0, 0);
        apply(&mut scene, |s| s.volume = true);
        assert!(scene.message().is_none());
    }

    #[test]
    fn unrelated_profile_changes_leave_a_selection_and_its_caption_intact() {
        let mut scene = start();
        apply(&mut scene, |s| s.say_select = "划".into());
        scene.context(true, false, 0, 0., 0.);
        scene.motion.advance(DT, 0., 0., 1, 0);
        scene.motion.advance(DT, 20., 0., 1, 0);
        apply(&mut scene, |s| {
            s.fps = 75;
            s.drag = false;
            s.say_select = "划词".into()
        });
        scene.motion.advance(DT, 0., 0., 1, 0);
        assert!(scene.motion.over_text() && scene.motion.is_dragging());
        assert_eq!(scene.motion.speech().unwrap().0, "划词");
    }

    #[test]
    fn run_only_mode_does_not_restart_a_move_caption_on_every_slow_tick() {
        let mut scene = start();
        apply(&mut scene, |s| {
            s.walk = false;
            s.run_speed = 600.;
            s.say_move = "起步".into();
            s.say_run = "快跑".into();
        });
        let m = &mut scene.motion;
        let mut slow = 0;
        for _ in 0..180 {
            m.advance(DT, 1., 0., 0, 0);
            slow += usize::from(m.speech().is_some());
        }
        assert_eq!(slow, 0);
        for _ in 0..60 {
            m.advance(DT, 9., 0., 0, 0);
        }
        assert_eq!(m.speech().unwrap().0, "快跑");
    }

    #[test]
    fn re_enabling_paw_lines_cannot_replay_a_disabled_impact() {
        let mut scene = start();
        apply(&mut scene, |s| s.impact_fx = false);
        for i in 0..22 {
            scene.motion.advance(DT, 0., 0., u8::from(i == 0), 0);
        }
        apply(&mut scene, |s| s.impact_fx = true);
        assert!(scene.motion.contact().is_none());
        for _ in 0..50 {
            scene.motion.advance(DT, 0., 0., 0, 0);
        }
        for i in 0..22 {
            scene.motion.advance(DT, 0., 0., u8::from(i == 0), 0);
        }
        assert!(scene.motion.contact().is_some());
    }
}
