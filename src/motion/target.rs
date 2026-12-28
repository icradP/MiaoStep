// SPDX-License-Identifier: AGPL-3.0-only
//! Cursor-dependent posing. Keep desktop handles out of animation state so
//! recorded input and the local playground can drive exactly the same rig.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Form {
    #[default]
    Plain,
    Link,
    Forbidden,
    Move,
    Horizontal,
    Vertical,
    DownRight,
    DownLeft,
}
#[derive(Default)]
pub(super) struct Target {
    pub(super) form: Form,
    // A horizontal bar can be reached from either side. Retain the last
    // shoulder as the pointer moves across a chain of window boundaries.
    flank: f32,
    pub(super) reach: f32,
    caution: f32,
    lift: f32,
    lift_lead: f32,
    // Elapsed time since leaving a raised role. Disarm once lowering
    // starts so a live setting change cannot pause the return mid-flight.
    return_age: Option<f32>,
}
impl Target {
    pub(super) fn resizing(&self) -> bool {
        matches!(
            self.form,
            Form::Horizontal | Form::Vertical | Form::Move | Form::DownRight | Form::DownLeft
        )
    }
    pub(super) fn heading(&self) -> Option<f32> {
        if self.reach < 0.001 {
            return None;
        }
        Some(match self.form {
            Form::Vertical => 0.,
            Form::Horizontal => self.flank * 1.29,
            Form::DownRight => 0.69,
            Form::DownLeft => -0.69,
            Form::Move => self.flank * 0.81,
            _ => return None,
        })
    }
}
impl Motion {
    pub(crate) fn pointer_form(&mut self, form: Form) {
        let enabled = match form {
            Form::Forbidden => self.settings.forbidden_pose,
            Form::Plain | Form::Link => true,
            _ => self.settings.resize_pose,
        };
        self.pointer.form = if enabled { form } else { Form::Plain };
    }
    pub(crate) fn hovering_text(&self) -> bool {
        self.caret_clearance() && self.buttons == 0 && !self.dragging && self.clearance_left == 0.
    }
    // A selection continues to own the gesture after leaving the edit.
    // Only an ordinary drag should follow an ordinary ring at close range.
    pub(crate) fn drag_at_ring(&self) -> bool {
        (self.dragging && !self.text_press) || (self.clearance_left > 0. && !self.released_text)
    }
    pub(crate) fn primary_down(&self) -> bool {
        self.buttons & 1 != 0
    }
    pub(crate) fn edit_proximity(&self) -> f32 {
        // While spanning several text rows leave room for the selected line.
        // The down point is fixed, so changing direction can't toggle the mode.
        if self.dragging || self.clearance_left > 0. {
            curve(11., 4., self.drag.y.abs())
        } else {
            1. - self.effects.sleep
        }
    }
    pub(crate) fn mark_inset(&self, beam: bool) -> (i32, i32) {
        let (half, top) = if beam { (5., 10.) } else { (4., 4.) };
        (
            (half * self.density).ceil() as i32,
            (top * self.density).ceil() as i32,
        )
    }
    pub(crate) fn pointer_lift(&self, n: usize) -> i32 {
        (self.pointer.lift * n as f32 / 152.).round() as i32
    }
    pub(super) fn pointer_step(&mut self, dt: f32) {
        let free = !self.needs_clearance()
            && self.buttons == 0
            && self.tap >= 1.
            && self.purr == 0.
            && self.fall == 0.
            && !self.roll.active
            && self.wake == 0.
            && !self.loading
            && self.voice == 0.;
        let available = if free {
            curve(280., 50., self.speed) * (1. - self.top_reach())
        } else {
            0.
        };
        let hovering = self.hovering_text();
        let curled = self.effects.sleep > 0.8
            && self.since_travel > 0.2
            && (free || hovering)
            && self.top_reach() == 0.;
        let p = &mut self.pointer;
        if p.reach < 0.02 || p.flank == 0. {
            p.flank = if self.yaw.sin() > 0.1 { 1. } else { -1. };
        }
        match p.form {
            Form::DownRight => p.flank = 1.,
            Form::DownLeft => p.flank = -1.,
            _ => {}
        }
        let weight = if p.resizing() { available } else { 0. };
        let rate = if free { 21. } else { 42. };
        follow(&mut p.reach, weight, rate, dt);
        let caution = if p.form == Form::Forbidden {
            available
        } else {
            0.
        };
        follow(&mut p.caution, caution, rate, dt);
        // Clearance is measured in the original mid-size logical canvas.
        // CSS changes alone must never shake a sleeping cat awake.
        let lift: f32 = if hovering {
            10.
        } else if free {
            match p.form {
                Form::Forbidden => 9.5,
                Form::Link if self.clear_spot.is_none() => 5.7,
                Form::Move => 8.,
                Form::Horizontal => 1.5,
                Form::Vertical => 7.,
                Form::DownRight | Form::DownLeft => 6.5,
                _ => 0.,
            }
        } else {
            0.
        };
        if curled && !p.resizing() {
            // A compact pet or a capped render canvas does not shrink
            // the system glyph. Reserve the full cap and its pale rim
            // under a low chin, even at a non-default display density.
            let clearance = if hovering { 12. } else { lift };
            let lift = lift.max(clearance * (152. / 190.) / self.pixels_per_unit);
            // A stationary app can change the role repeatedly. Hold the
            // current height briefly on a return to the plain pointer.
            // Never carry that hold into a real press, drag, or wake.
            let elapsed = if lift > 0. {
                p.return_age = Some(0.);
                dt
            } else if let Some(age) = p.return_age {
                // Count time already spent waiting even when the user
                // changes the delay. Apply any remainder of this step.
                let delay = self.settings.sleep_return_s;
                p.return_age = (age + dt < delay).then_some(age + dt);
                p.lift_lead = p.lift;
                dt - (delay - age).clamp(0., dt)
            } else {
                dt
            };
            // Exact critically damped response. The sleeping body eases
            // into a lift instead of jumping most of the way in 50 ms.
            let step = elapsed * if lift > p.lift { 16. } else { 20. };
            let decay = (-step).exp();
            p.lift = lift + (p.lift - lift + (p.lift_lead - lift) * step) * decay;
            p.lift_lead = lift + (p.lift_lead - lift) * decay;
        } else {
            let rate = if lift > p.lift { 16. } else { 10. };
            follow(&mut p.lift, lift, rate, dt);
            p.lift_lead = p.lift;
            p.return_age = None;
        }
    }
    pub(super) fn pointer_pose(&self, p: &mut Pose, haste: &mut f32) {
        let target = &self.pointer;
        // The upper cap of an I-beam gives the resting forepaw a perch.
        // Let the reach grow back out of a two-paw selection and retire it
        // before grooming, walking, or rolling takes over.
        let perch = self.effects.text
            * (1. - self.drag_mix)
            * curve(85., 20., self.speed)
            * curve(0.6, 1., self.tap)
            * curve(0., -0.36, self.rest - self.sit_at())
            * (1. - self.effects.sleep);
        if perch > 0.001 && self.hovering_text() && !self.roll.active {
            let i = usize::from(self.yaw.sin() > 0.);
            let paw = vec3(if i == 0 { 2. } else { -2. }, 12., 36.);
            p.paws[i] = p.paws[i].lerp(paw, perch);
            p.chest.y -= 1.5 * perch;
        }
        if target.reach > 0.001 {
            let mut brace = pose::stretch();
            brace.eye_happy = 0.;
            brace.eye_open = p.eye_open.max(0.76);
            brace.head_pitch = 0.28;
            brace.head.z = 25.;
            brace.head.y = 31. + 0.45 * self.breath.sin();
            brace.chest.y = 15.5;
            brace.look.y = -0.72;
            brace.tail_lift = 1.27;
            brace.tail_curl_up = 0.41;
            brace.tail_side = 0.16 * (self.time * 2.8).sin();
            for (i, paw) in brace.paws.iter_mut().take(2).enumerate() {
                paw.x = if i == 0 { 6. } else { -6. };
                paw.z = 36.;
            }
            // Keep the toes separated, including while crossing between diagonals.
            *p = p.lerp(&brace, target.reach);
            *haste = haste.max(1.35);
        }
        let k = target.caution * (1. - self.effects.sleep);
        if k > 0.001 {
            p.head.y -= 3.2 * k;
            p.head.z -= 4. * k;
            p.head_pitch += 0.22 * k;
            p.eye_open *= 1. - 0.53 * k;
            p.look.y -= 0.66 * k;
            p.ear_splay[0] += 0.28 * k;
            p.ear_splay[1] += 0.28 * k;
            for paw in &mut p.paws[..2] {
                paw.z -= 3.5 * k;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resting_hover(delay: f32) -> Motion {
        let mut m = Motion::new();
        m.set_scale(152. / 190.);
        m.settings.sleep_return_s = delay;
        m.rest = 45.;
        for _ in 0..10 {
            m.advance(0.1, 0., 0., 0, 0);
        }
        m.context(true, false, 0, 0., 0.);
        m.advance(0.1, 0., 0., 0, 0);
        m
    }

    #[test]
    fn return_delay_only_applies_after_leaving_a_stationary_hover() {
        let default = Motion::new().settings.sleep_return_s;
        assert_eq!(default, 0.12);
        let raised = resting_hover(default).pointer.lift;
        assert!(raised > 0.);
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for centiseconds in 0..=50 {
                let delay = centiseconds as f32 / 100.;
                let mut m = resting_hover(delay);
                assert_eq!(m.pointer.lift, raised);
                m.context(false, false, 0, 0., 0.);
                for frame in 1..=hz {
                    m.advance(dt, 0., 0., 0, 0);
                    let t = (frame as f32 * dt - delay).max(0.) * 20.;
                    let expected = raised * (1. + t) * (-t).exp();
                    assert!((m.pointer.lift - expected).abs() < 0.001);
                }
            }
        }
    }

    #[test]
    fn hot_changes_reuse_elapsed_delay_and_do_not_freeze_a_return() {
        let mut m = resting_hover(0.5);
        m.context(false, false, 0, 0., 0.);
        let raised = m.pointer.lift;
        m.advance(0.1, 0., 0., 0, 0);
        m.settings.sleep_return_s = 0.12;
        m.advance(0.04, 0., 0., 0, 0);
        let falling = m.pointer.lift;
        assert!((falling - raised * 1.4 * (-0.4_f32).exp()).abs() < 0.001);
        m.settings.sleep_return_s = 0.5;
        m.advance(0.02, 0., 0., 0, 0);
        assert!(m.pointer.lift < falling);

        // Another hover arms a fresh hold. Zero cancels it immediately.
        m.pointer_form(Form::Forbidden);
        m.advance(0.1, 0., 0., 0, 0);
        m.pointer_form(Form::Plain);
        let raised = m.pointer.lift;
        m.advance(0.1, 0., 0., 0, 0);
        assert_eq!(m.pointer.lift, raised);
        m.settings.sleep_return_s = 0.;
        m.advance(0.01, 0., 0., 0, 0);
        assert!(m.pointer.lift < raised && m.pointer.return_age.is_none());
    }

    #[test]
    fn wake_roll_and_top_edge_cancel_even_the_longest_return_delay() {
        for (dx, wheel, edge) in [(24., 0, 0.), (0., 120, 0.), (0., 0, -1.)] {
            let mut m = resting_hover(0.5);
            m.context(false, false, 0, 0., 0.);
            m.advance(0.1, 0., 0., 0, 0);
            assert!(m.pointer.return_age.is_some());
            m.context(false, false, 0, 0., edge);
            m.advance(1. / 60., dx, 0., 0, wheel);
            assert_eq!(m.pointer.return_age, None);
        }
    }

    #[test]
    fn stationary_role_recovery_never_delays_real_text_input() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            for (text, form) in [
                (true, Form::Plain),
                (false, Form::Forbidden),
                (false, Form::Link),
            ] {
                let mut m = Motion::new();
                m.set_scale(152. / 190.);
                m.rest = 45.;
                let advance = |m: &mut Motion, frames| {
                    for _ in 0..frames {
                        m.advance(dt, 0., 0., 0, 0);
                    }
                };
                advance(&mut m, hz);
                let yaw = m.yaw;
                m.context(text, false, 0, 0., 0.);
                m.pointer_form(form);
                advance(&mut m, hz / 10);
                let halfway = m.pointer.lift;
                advance(&mut m, hz);
                let raised = m.pointer.lift;
                assert!((0.4..0.6).contains(&(halfway / raised)));
                assert!((m.yaw - yaw).abs() < 0.02 && m.effects.sleep > 0.99);
                m.context(false, false, 0, 0., 0.);
                advance(&mut m, hz / 10);
                assert!((m.pointer.lift - raised).abs() < 0.01);
                advance(&mut m, hz / 2);
                assert_eq!(m.pointer_lift(152), 0);

                m.context(true, false, 0, 0., 0.);
                advance(&mut m, hz / 2);
                assert_eq!(m.pointer.return_age, Some(0.));
                m.advance(dt, 0., 0., 1, 0);
                assert_eq!(m.pointer.return_age, None);
                m.context(false, false, 0, 0., 0.);
                m.advance(dt, 18., 0., 1, 0);
                assert!(m.is_dragging() && m.over_text() && m.needs_clearance());
            }
        }
    }

    #[test]
    fn a_resize_reaches_out_of_sleep_but_does_not_override_a_selection_or_roll() {
        for hz in [30, 60, 120, 144] {
            let mut m = Motion::new();
            let dt = 1. / hz as f32;
            m.rest = 50.;
            m.advance(dt, 0., 0., 0, 0);
            assert!(m.effects.sleep > 0.99);
            m.pointer_form(Form::DownLeft);
            for _ in 0..hz {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert!(m.effects.sleep < 0.01 && m.pointer.reach > 0.99 && m.yaw < -0.55);
            assert!(m.body.pose.paws[..2].iter().all(|v| v.z > 32.));
            m.context(true, false, 0, 0., 0.);
            m.advance(dt, 0., 0., 1, 0);
            m.context(false, false, 0, 0., 0.);
            m.pointer_form(Form::Move);
            for _ in 0..hz / 3 {
                m.advance(dt, 2., 0., 1, 0);
            }
            assert!(m.is_dragging() && m.over_text() && m.pointer.reach < 0.01);
            m.advance(dt, 0., 0., 0, 0);
            for _ in 0..hz {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert!(m.pointer.reach > 0.99);
            m.advance(dt, 0., 0., 0, -120);
            for _ in 0..hz / 4 {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert!(m.pointer.reach < 0.01 && m.roll.active);
            m.cancel_input();
            assert_eq!(m.pointer_lift(152), 0);
        }
    }

    #[test]
    fn disable_each_reaction_without_affecting_the_other_one() {
        for forbidden_pose in [false, true] {
            for resize_pose in [false, true] {
                let mut m = Motion::new();
                m.settings.forbidden_pose = forbidden_pose;
                m.settings.resize_pose = resize_pose;
                m.pointer_form(Form::Forbidden);
                for _ in 0..60 {
                    m.advance(1. / 60., 0., 0., 0, 0);
                }
                assert_eq!(m.pointer.caution > 0.99, forbidden_pose);
                m.pointer_form(Form::Vertical);
                for _ in 0..60 {
                    m.advance(1. / 60., 0., 0., 0, 0);
                }
                assert_eq!(m.pointer.reach > 0.99, resize_pose);
                assert!(m.pointer.caution < 0.01);
            }
        }
    }
    #[test]
    fn busy_pointer_pauses_sleep_letters_and_resumes_the_old_nap() {
        let mut s = crate::Scene::new();
        s.motion.rest = 48.;
        for _ in 0..60 {
            s.simulate(1. / 60., 0., 0., 0, 0);
        }
        assert!(s.sleep_letters > 0.99);
        s.context(false, true, 0, 0., 0.);
        for _ in 0..150 {
            s.simulate(1. / 60., 0., 0., 0, 0);
        }
        assert!(s.sleep_letters < 0.01 && s.motion.body.pose.head.y > 56.);
        s.context(false, false, 0, 0., 0.);
        for _ in 0..60 {
            s.simulate(1. / 60., 0., 0., 0, 0);
        }
        assert!(s.sleep_letters > 0.99 && s.motion.body.pose.eye_open < 0.1);
        s.context(false, true, 0, 0., 0.);
        s.simulate(1. / 60., 0., 0., 1, 0);
        s.context(false, false, 0, 0., 0.);
        for _ in 0..60 {
            s.simulate(1. / 60., 0., 0., 0, 0);
        }
        assert!(s.sleep_letters < 0.01);
    }
}
