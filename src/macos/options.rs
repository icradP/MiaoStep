// SPDX-License-Identifier: AGPL-3.0-only
//! Settings for the AppKit host. Always edit a copy of the original rig.
use super::{Frame, PET, Pet};
use crate::{
    cat::{Cat, Ink, Style},
    model::Renderer,
    pose, skins,
};
use std::cell::RefCell;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Behavior {
    speed: f32,
    gap: f32,
    delay: f32,
    turn: f32,
    dash_min: f32,
    dash_speed: f32,
    start: f32,
    stand: f32,
    sit_after: f32,
    stretch_after: f32,
    stretch_duration: f32,
    lie_after: f32,
    sleep_after: f32,
    sleep_blend: f32,
    nap_after: f32,
    wake_distance: f32,
    wake_duration: f32,
    shadow: f32,
    roll_speed: f32,
    home_speed: f32,
    home_wait: f32,
    stretch: u8,
    lie: u8,
    sleep: u8,
    quick_nap: u8,
    sleep_fx: u8,
    signature: u8,
    position: u8,
    shake_fall: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Details {
    head: f32,
    eyes: f32,
    ears: f32,
    torso: f32,
    height: f32,
    legs: f32,
    paws: f32,
    tail: f32,
    tail_width: f32,
    sway: f32,
    tail_sway: f32,
    fur: u32,
    eye: u32,
    blink: u8,
    ear_motion: u8,
}

impl Details {
    fn adjusted(self, base: &Cat) -> Cat {
        let mut c = base.clone();
        let head = self.head.clamp(0.82, 1.18);
        for r in &mut c.head {
            *r *= head;
        }
        let eyes = self.eyes.clamp(0.72, 1.22);
        if c.style != Style::Columbia {
            c.eyes[0] *= head;
            c.eyes[1] *= head;
        }
        c.eyes[2] *= eyes * if c.style == Style::Columbia { 1. } else { head };
        if c.style == Style::Black {
            // Keep both lids separate even near the upper size limit.
            c.eyes[0] = c.eyes[0].max(c.eyes[2] + 0.73 * head);
        }
        c.eyes[3] *= eyes * head;
        let ear = self.ears.clamp(0.7, 1.35);
        // Feather anchors already scale with the head in the hair rig.
        let ear_scale = if c.style == Style::Columbia { 1. } else { head };
        for i in 0..2 {
            c.ear[i + 3] = (base.ear[i] + (base.ear[i + 3] - base.ear[i]) * ear) * ear_scale;
            c.ear[i] *= ear_scale;
        }
        c.ear[2] *= head * ear.sqrt();
        c.ear[5] *= head;
        for r in &mut c.body {
            *r *= self.torso.clamp(0.80, 1.22);
        }
        c.height *= self.height.clamp(0.8, 1.2);
        c.leg *= self.legs.clamp(0.7, 1.35);
        c.paw *= self.paws.clamp(0.75, 1.30);
        c.tail[0] *= self.tail.clamp(0.5, 1.30);
        c.tail[1] *= self.tail_width.clamp(0.6, 1.40);
        c.tail[2] *= self.tail_width.clamp(0.6, 1.40);
        c.fur = Ink(self.fur & 0xffffff);
        c.eye = Ink(self.eye & 0xffffff);
        c
    }
}

// Clockwise from east in screen coordinates (positive Y down).
fn fixed_direction(position: u8) -> Option<pose::Vec2> {
    let (x, y) = match position {
        1 => (1., 0.),
        2 => (1., 1.),
        3 => (0., 1.),
        4 => (-1., 1.),
        5 => (-1., 0.),
        6 => (-1., -1.),
        7 => (0., -1.),
        8 => (1., -1.),
        _ => return None,
    };
    Some(pose::vec2(x, y).normalize_or_zero())
}

impl Pet {
    fn configure(&mut self, index: usize, b: Behavior, d: Details) {
        let Some(original) = self.originals.get(index) else {
            return;
        };
        self.scene.cats[index] = d.adjusted(original);
        // Select before applying the schedule so skin defaults cannot
        // overwrite the user's times on the first rendered frame.
        self.select_skin(index);
        self.tracking.speed = b.speed.clamp(0.4, 2.);
        self.tracking.gap = b.gap.clamp(0., 160.);
        self.tracking.fixed = fixed_direction(b.position);
        self.scene.motion.home_rate = b.home_speed.clamp(60., 300.).to_radians();
        let s = &mut self.scene.motion.settings;
        s.return_delay = b.home_wait.clamp(0.30, 2.);
        s.follow_ms = (b.delay.clamp(0., 140.) / self.tracking.speed)
            .round()
            .min(140.) as u32;
        s.turn_rate = b.turn.clamp(0.4, 2.);
        s.dash_min = b.dash_min.clamp(240., 1200.);
        s.dash_speed = b.dash_speed.clamp(0.75, 1.5);
        s.move_px = b.start.clamp(0., 12.);
        s.sit_move_px = b.stand.clamp(0., 25.);
        s.stretch = b.stretch != 0;
        s.lie = b.lie != 0;
        s.sleep = b.sleep != 0;
        s.quick_nap = b.quick_nap != 0;
        s.sleep_fx = b.sleep_fx != 0;
        s.signature = b.signature != 0;
        s.sit_after = b.sit_after;
        s.stretch_after = b.stretch_after;
        s.lie_after = b.lie_after;
        s.sleep_after = b.sleep_after;
        s.validate_rest_times();
        s.stretch_s = b.stretch_duration.clamp(1.4, 5.6);
        s.sleep_blend_s = b.sleep_blend.clamp(0.5, 3.);
        s.nap_after = b.nap_after.clamp(3., 20.);
        s.wake_px = b.wake_distance.clamp(1., 50.);
        s.wake_s = b.wake_duration.clamp(1.4, 5.6);
        s.shadow_strength = b.shadow.clamp(0., 1.5);
        s.scroll_speed = b.roll_speed.clamp(0.5, 2.);
        let hard_shake = b.shake_fall != 0;
        if s.hard_shake != hard_shake {
            let mut updated = s.clone();
            updated.hard_shake = hard_shake;
            self.scene.motion.apply_settings(updated);
        }
        let s = &mut self.scene.motion.settings;
        s.blink_fx = d.blink != 0;
        s.ear_fx = d.ear_motion != 0;
        s.tail_sway = d.tail_sway.clamp(0., 2.);
        s.idle_sway = d.sway.clamp(0., 2.);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_configure(skin: u32, b: Behavior, d: Details) {
    PET.with_borrow_mut(|p| p.configure(skin as usize, b, d));
}

#[unsafe(no_mangle)]
pub extern "C" fn miaostep_default_color(skin: u32, slot: u32) -> u32 {
    PET.with_borrow(|p| {
        p.originals
            .get(skin as usize)
            .map_or(0, |c| if slot == 0 { c.fur.0 } else { c.eye.0 })
    })
}

// Keep the preview independent of the pointer animation, including the
// secondary springs. Swift copies its pixels before the next preview call.
thread_local! {static PREVIEW:RefCell<Vec<u32>>=const {RefCell::new(Vec::new())};}
#[unsafe(no_mangle)]
pub extern "C" fn miaostep_preview(skin: u32, d: Details, pose_id: u32, yaw: f32) -> Frame {
    let Some(c) = PET.with_borrow(|p| p.originals.get(skin as usize).map(|c| d.adjusted(c))) else {
        return Frame::default();
    };
    let mut renderer = Renderer::new();
    let pose = match pose_id {
        1 => {
            renderer.signature = 1.;
            skins::signature(c.style, 1.)
        }
        2 => pose::stretch(),
        3 => pose::loaf(1.),
        4 => pose::sleep(1.),
        _ => {
            let mut p = pose::stand();
            // A low tail makes both ears visible from the front.
            p.tail_side = 0.4;
            p.tail_lift = -1.2;
            p.tail_curl_up = 2.8;
            p.tail_curl_side = 1.55;
            p
        }
    };
    PREVIEW.with_borrow_mut(|pixels| {
        *pixels = renderer.draw(&c, &pose, yaw, 0., 1., 256, false, false);
        Frame {
            data: pixels.as_ptr(),
            pixels: 256,
            ..Frame::default()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macos::Input;

    fn detail(c: &Cat) -> Details {
        Details {
            head: 1.,
            eyes: 1.,
            ears: 1.,
            torso: 1.,
            height: 1.,
            legs: 1.,
            paws: 1.,
            tail: 1.,
            tail_width: 1.,
            sway: 1.,
            tail_sway: 1.,
            fur: c.fur.0,
            eye: c.eye.0,
            blink: 1,
            ear_motion: 1,
        }
    }

    #[test]
    fn appearance_reset_preserves_the_original_render_and_preview_does_not_edit_the_pet() {
        let p = Pet::new();
        for (i, c) in p.originals.iter().enumerate() {
            let mut d = detail(c);
            let original = d.adjusted(c);
            let draw =
                |c: &Cat| Renderer::new().draw(c, &pose::stand(), 0., 0., 1., 224, true, false);
            assert_eq!(draw(c), draw(&original));
            d.head = 1.12;
            d.tail = 0.78;
            d.fur = 0xc3643c;
            let changed = d.adjusted(c);
            assert_ne!(draw(c), draw(&changed));
            for a in 0..=4 {
                let preview = miaostep_preview(i as u32, d, a, -1.4);
                assert_eq!(preview.pixels, 256);
                assert!(!preview.data.is_null());
            }
            PET.with_borrow(|pet| assert_eq!(pet.scene.cats[i].head, c.head));
        }
    }

    #[test]
    fn schedule_reaches_the_renderer_and_is_not_reset_by_selecting_a_skin() {
        let mut pet = Pet::new();
        let options = Behavior {
            speed: 1.4,
            gap: 48.,
            delay: 56.,
            turn: 1.,
            dash_min: 500.,
            dash_speed: 1.2,
            start: 2.,
            stand: 3.,
            sit_after: 1.4,
            stretch_after: 4.,
            stretch_duration: 1.5,
            lie_after: 5.5,
            sleep_after: 8.,
            sleep_blend: 0.8,
            nap_after: 3.,
            wake_distance: 5.,
            wake_duration: 2.8,
            shadow: 0.8,
            roll_speed: 1.,
            home_speed: 120.,
            home_wait: 0.62,
            stretch: 1,
            lie: 1,
            sleep: 1,
            quick_nap: 0,
            sleep_fx: 1,
            signature: 0,
            position: 0,
            shake_fall: 1,
        };
        let d = detail(&pet.originals[1]);
        pet.configure(1, options, d);
        let point = Input {
            skin: 1,
            dt: 1. / 60.,
            points: 224,
            scale: 1,
            x: 600.,
            y: 360.,
            ..Input::default()
        };
        for _ in 0..180 {
            pet.sample(point);
        }
        assert!(pet.scene.signature > 0.99);
        assert_eq!(pet.scene.motion.settings.follow_ms, 40);
        assert_eq!(pet.scene.motion.settings.sit_after, 1.4);
        assert_eq!(pet.tracking.gap, 48.);
        assert_eq!(pet.scene.motion.home_rate, 120_f32.to_radians());
        assert_eq!(pet.scene.motion.settings.return_delay, 0.62);
        assert!(pet.scene.motion.sleep_age() < 0.);
        for _ in 0..360 {
            pet.sample(point);
        }
        assert!(pet.scene.motion.sleep_age() > 0.9);
        assert!(pet.scene.motion.effects.sleep > 0.8);
        let mut disabled = options;
        disabled.shake_fall = 0;
        pet.configure(0, disabled, detail(&pet.originals[0]));
        assert!(!pet.scene.motion.settings.hard_shake && pet.scene.motion.settings.soft_shake);
        pet.configure(0, options, detail(&pet.originals[0]));
        assert!(pet.scene.motion.settings.hard_shake);
        assert_eq!(pet.scene.motion.settings.sit_after, 1.4);
    }
}
