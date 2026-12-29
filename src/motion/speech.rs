// SPDX-License-Identifier: AGPL-3.0-only
//! Event captions observe the finished input sample, independently of sound
//! and the volume bubble. Only a cue and its age are retained, never the text.
mod path;
use super::{Form, Motion, curve};
use crate::settings::Settings;
#[cfg(test)]
mod events;
#[cfg(test)]
mod interruptions;

#[derive(Clone, Copy)]
enum Cue {
    Click(u8),
    Combo(u8),
    Multi(u8),
    Release(u8),
    Hold(u8),
    Drag,
    Select,
    Drop,
    Selected,
    DragPause { text: bool },
    ScrollUp,
    ScrollDown,
    ScrollEnd(i32),
    Scroll(i32),
    Move,
    Walk,
    Turn,
    Brake,
    Reposition,
    Back,
    Run,
    Stop,
    Sit,
    Groom,
    Doze,
    Stretch,
    Lie,
    Sleep,
    Wake,
    Wait,
    Ready,
    Text,
    Edge,
    Link,
    Resize,
    Forbidden,
    Shake { hard: bool },
}

fn specific<'a>(value: &'a str, general: &'a str) -> &'a str {
    if value.trim().is_empty() {
        general
    } else {
        value
    }
}

impl Cue {
    fn text(self, cfg: &Settings) -> &str {
        let enabled = |source| cfg.accepts_key(source);
        let text = match self {
            Self::Click(key) if enabled(key) => specific(
                match key {
                    1 => &cfg.say_left,
                    2 => &cfg.say_right,
                    3 => &cfg.say_chord,
                    4 => &cfg.say_middle,
                    _ => "",
                },
                &cfg.say_click,
            ),
            Self::Combo(key) if enabled(key) => &cfg.say_combo,
            Self::Multi(key) if enabled(key) => &cfg.say_multi,
            Self::Release(key) if enabled(key) => &cfg.say_release,
            Self::Hold(key) if cfg.hold && enabled(key) => &cfg.say_hold,
            Self::Drag if cfg.drag => &cfg.say_drag,
            Self::Select if cfg.text => &cfg.say_select,
            Self::Drop if cfg.drag => &cfg.say_drag_end,
            Self::Selected if cfg.text => &cfg.say_select_end,
            Self::DragPause { text: true } if cfg.text => &cfg.say_select_pause,
            Self::DragPause { text: false } if cfg.drag => &cfg.say_drag_pause,
            Self::ScrollUp if cfg.scroll && cfg.scroll_up => &cfg.say_scroll_up,
            Self::ScrollDown if cfg.scroll && cfg.scroll_down => &cfg.say_scroll_down,
            Self::ScrollEnd(dir) if cfg.accepts_scroll(dir) => &cfg.say_scroll_end,
            Self::Scroll(dir) if cfg.accepts_scroll(dir) => &cfg.say_scroll,
            Self::Move if cfg.walk || cfg.run => &cfg.say_move,
            Self::Walk if cfg.walk => &cfg.say_walk,
            Self::Turn if cfg.walk || cfg.run => &cfg.say_turn,
            Self::Brake if cfg.walk || cfg.run => &cfg.say_brake,
            Self::Reposition if cfg.reposition => &cfg.say_reposition,
            Self::Back if cfg.backstep => &cfg.say_back,
            Self::Run if cfg.run => &cfg.say_run,
            Self::Stop if cfg.walk || cfg.run => &cfg.say_stop,
            Self::Sit if cfg.sit => &cfg.say_sit,
            Self::Groom if cfg.idle_fx && cfg.sit && cfg.groom => &cfg.say_groom,
            Self::Doze if cfg.idle_fx && cfg.lie && cfg.doze => &cfg.say_doze,
            Self::Stretch if cfg.stretch => &cfg.say_stretch,
            Self::Lie if cfg.lie => &cfg.say_lie,
            Self::Sleep if cfg.sleep => &cfg.say_sleep,
            Self::Wake if cfg.wake => &cfg.say_wake,
            Self::Wait if cfg.loading => &cfg.say_wait,
            Self::Ready if cfg.loading => &cfg.say_wait_end,
            Self::Text if cfg.text => &cfg.say_text,
            Self::Edge if cfg.edge => &cfg.say_edge,
            Self::Resize if cfg.resize_pose => &cfg.say_resize,
            Self::Forbidden if cfg.forbidden_pose => &cfg.say_forbidden,
            Self::Link => &cfg.say_link,
            Self::Shake { hard: true } if cfg.hard_shake => {
                specific(&cfg.say_hard_shake, &cfg.say_shake)
            }
            Self::Shake { hard: false } if cfg.soft_shake => {
                specific(&cfg.say_soft_shake, &cfg.say_shake)
            }
            _ => return "",
        };
        text.trim()
    }

    fn rest(self) -> bool {
        matches!(
            self,
            Self::Sit | Self::Stretch | Self::Lie | Self::Groom | Self::Doze | Self::Sleep
        )
    }

    fn movement(self) -> bool {
        matches!(
            self,
            Self::Back
                | Self::Run
                | Self::Stop
                | Self::Walk
                | Self::Move
                | Self::Brake
                | Self::Turn
                | Self::Reposition
        )
    }
}

#[derive(Default)]
struct State {
    pressed: u8,
    walk: bool,
    stretch: bool,
    lie: bool,
    text: bool,
    edge: bool,
    resize: bool,
    link: bool,
    forbidden: bool,
    hold: bool,
    drag: bool,
    selection: bool,
    scroll: bool,
    back: bool,
    run: bool,
    sit: bool,
    groom: bool,
    doze: bool,
    sleep: bool,
    wake: bool,
    wait: bool,
    shake: bool,
}

#[derive(Default)]
pub(super) struct Speech {
    // Set only when actions() accepts a genuinely new stroke. In particular,
    // extending a single press to a two-paw chord is not a double-click.
    pub(super) press: u8,
    pub(super) wheel: i32,
    direction: i32,
    wheel_idle: f32,
    // None after the one pause edge, rearmed only by further input.
    drag_idle: Option<f32>,
    pub(super) delta: crate::pose::Vec2,
    fast_tail: f32,
    reposition: bool,
    path: path::Path,
    turn_age: f32,
    previous_key: u8,
    gap: f32,
    count: u8,
    pending_run: bool,
    stop_after: Option<f32>,
    state: State,
    current: Option<Cue>,
    age: f32,
}

impl Speech {
    pub(super) fn cancel_input(&mut self) {
        // Focus loss clears queued input and visible bubbles. It does not
        // reset the cat's rest clock or start a second nap, nudge or shake.
        let old = &self.state;
        *self = Self {
            state: State {
                sit: old.sit,
                stretch: old.stretch,
                lie: old.lie,
                groom: old.groom,
                doze: old.doze,
                sleep: old.sleep,
                wake: old.wake,
                shake: old.shake,
                ..Default::default()
            },
            ..Default::default()
        };
    }

    pub(super) fn apply_settings(&mut self, cfg: &Settings, cancel_drag: bool) {
        // Switching an earlier stage on underneath a later pose does not
        // replay stages the animal has already passed.
        self.state.sit |= self.state.stretch || self.state.lie || self.state.sleep;
        self.state.lie |= self.state.sleep;
        if cancel_drag || !cfg.accepts_key(self.state.pressed) {
            self.state.pressed = 0;
            self.state.hold = false;
        }
        if cancel_drag {
            // Settings changes are neither drops nor button releases.
            self.state.drag = false;
            self.drag_idle = None;
        }
        if !cfg.accepts_key(self.previous_key) {
            self.previous_key = 0;
            self.count = 0;
        }
        if !cfg.accepts_scroll(self.direction) {
            self.direction = 0;
            self.wheel_idle = 0.;
            // The current turn can still be coasting to an upright pose.
            // Keep its rising edge consumed until the next wheel packet.
        }
        if self.current.is_some_and(|c| c.text(cfg).is_empty()) {
            self.current = None;
        }
    }

    pub(super) fn interrupt_click(&mut self) {
        self.previous_key = 0;
        self.state.pressed = 0;
        if matches!(
            self.current,
            Some(Cue::Click(_) | Cue::Combo(_) | Cue::Multi(_) | Cue::Hold(_) | Cue::Release(_))
        ) {
            self.current = None;
        }
    }

    pub(super) fn advance_click_clock(&mut self, dt: f32) {
        self.gap = (self.gap + dt).min(1.);
    }

    pub(super) fn repeated(&self, key: u8, interval: f32) -> bool {
        self.previous_key == key && self.gap <= interval + 1e-6
    }

    fn click(&mut self, interval: f32) -> Option<Cue> {
        let key = std::mem::take(&mut self.press);
        if key == 0 {
            return None;
        }
        let combo = self.repeated(key, interval);
        self.previous_key = key;
        self.gap = 0.;
        self.count = if combo {
            self.count.max(1).saturating_add(1)
        } else {
            1
        };
        match self.count {
            1 => Some(Cue::Click(key)),
            2 => Some(Cue::Combo(key)),
            3.. => Some(Cue::Multi(key)),
            _ => None,
        }
    }
}

impl Motion {
    pub(crate) fn volume_caption(&self) -> &str {
        let cfg = &self.settings;
        specific(
            match self.volume_event {
                1 => &cfg.say_volume_up,
                -1 => &cfg.say_volume_down,
                2 => &cfg.say_mute,
                3 => &cfg.say_unmute,
                _ => "",
            },
            &cfg.bubble_text,
        )
    }
    pub fn speech(&self) -> Option<(&str, f32)> {
        let cue = self.speech.current?;
        let text = cue.text(&self.settings);
        let t = self.speech.age / self.settings.say_seconds;
        // Same normalized envelope as the reference's caption layers.
        let opacity = curve(0., 0.1, t) * curve(1., 0.8, t);
        (!text.is_empty() && opacity > 0.).then_some((text, opacity))
    }

    pub(super) fn update_speech(&mut self, dt: f32, moved: bool) {
        let grace = self.caption_grace();
        let returning = self.returning_to_stance();
        let border = self.edge.x.abs().max(self.edge.y.abs());
        let rest_visible = self.rest_visible();
        let pressed = if self.buttons == 0 {
            0
        } else if self.speech.press != 0 {
            self.speech.press
        } else if self.source == 3 && self.buttons & 3 == 3 {
            3
        } else if self.buttons & self.speech.state.pressed != 0 {
            // A chord belongs to both of its buttons until the last lifts.
            self.speech.state.pressed
        } else {
            // An unrelated, disabled button cannot extend this gesture.
            0
        };
        let now = State {
            pressed,
            walk: self.walking && !self.running && !self.ground.backing && self.settings.walk,
            stretch: rest_visible && self.stretching(),
            lie: rest_visible && self.settings.lie && self.rest >= self.lie_at(),
            // Observe the actual I-beam, including while held. Releasing
            // a selection or finishing its clearance timer is not re-entry.
            text: self.text,
            // Hysteresis avoids a flood of captions while tracing a boundary.
            edge: self.settings.edge && border > if self.speech.state.edge { 0.025 } else { 0.10 },
            resize: self.pointer.resizing(),
            forbidden: self.pointer.form == Form::Forbidden,
            link: self.pointer.form == Form::Link,
            // Time the physical press independently of the paw animation.
            // Changing strike speed or the hold micro-motion must not
            // change the event's threshold or revive an interrupted press.
            // A chord can still be in its recovery animation after one
            // button came up. It no longer qualifies as a held chord.
            hold: self.press_time + 1e-5 >= self.settings.long_press
                && pressed != 0
                && self.buttons & pressed == pressed
                && !self.dragging
                && self.fall == 0.
                // A new press during wheel coasting waits for landing.
                // A subsequent wheel tick cancels it and clears the queue.
                && (self.tap < 1. || self.pending.back().is_some_and(|p| p.source == pressed)),
            drag: self.dragging,
            selection: self.text_press,
            scroll: self.roll.active,
            // Handling a reversal starts on the first physical tick, but a
            // one-pixel correction is not a second backward step.
            back: self.ground.backing
                && self.ground.reverse > self.settings.move_px.min(0.5 * self.settings.reverse_px),
            run: self.running,
            sit: rest_visible && self.settings.sit && self.rest >= self.sit_at(),
            groom: self.grooming().is_some(),
            doze: self.dozing().is_some() && self.effects.sleep < 0.5,
            sleep: self.effects.sleep > 0.5,
            wake: self.wake > 0.,
            wait: self.loading || self.thinking,
            shake: self.purr > 0. || self.fall > 0.,
        };
        let s = &mut self.speech;
        let raw_wheel = std::mem::take(&mut s.wheel);
        let wheel = if self.settings.accepts_scroll(raw_wheel) {
            raw_wheel
        } else {
            0
        };
        // A wheel edge breaks the previous sequence at its actual place
        // in the batch. A later click starts the next sequence immediately.
        if wheel != 0 && self.press_after_wheel {
            s.previous_key = 0;
        }
        let click = s.click(self.settings.combo_ms / 1000.);
        let old = &s.state;
        let changed = wheel != 0 && wheel != s.direction;
        s.wheel_idle = (s.wheel_idle + dt).min(1.);
        // ScrollEnd measures silence since the last wheel packet, independently
        // of the landing animation. Zero explicitly links it to inertia.
        let stop = if self.settings.scroll_stop_s == 0. {
            self.settings.scroll_tail
        } else {
            self.settings.scroll_stop_s
        };
        let ended =
            (wheel == 0 && s.direction != 0 && s.wheel_idle + 1e-5 >= stop).then_some(s.direction);
        if wheel != 0 {
            s.direction = wheel;
            s.wheel_idle = 0.;
        } else if ended.is_some() {
            s.direction = 0;
        }
        let busy = self.buttons != 0
            || self.tap < 1.
            || now.drag
            || self.released_drag.is_some()
            || now.scroll
            || now.wait
            || now.shake
            || now.wake
            || self.voice > 0.;
        // Consume a stop even when a higher priority gesture wins that frame.
        // Releasing a selection must never replay the stop of the drag.
        let stopped = s.stop_after.is_some_and(|t| self.since_travel >= t);
        // Start and stop must use the same gate. In run-only mode a slow
        // sample otherwise restarts the movement caption every single tick.
        let fresh =
            moved && self.since_travel < dt && !busy && (self.settings.walk || now.run || now.back);
        let start = fresh && s.stop_after.is_none();
        let brake = stopped && s.fast_tail > 0.;
        s.fast_tail = (s.fast_tail - dt).max(0.);
        s.turn_age = (s.turn_age + dt).min(1.);
        // The ground plane foreshortens Y for rendering. Classify the
        // physical gesture in screen space regardless of the cat's yaw.
        let fast = s
            .path
            .fast(s.delta, dt, self.density, self.settings.brake_speed);
        let crossed = !self.settings.say_turn.is_empty()
            && !now.back
            && moved
            && (fresh || s.stop_after.is_some())
            && s.path.turns(s.delta, self.settings.sharp_turn_deg);
        let turn =
            !busy && !stopped && s.turn_age + 1e-6 >= self.settings.sharp_turn_gap && crossed;
        if turn {
            s.turn_age = 0.;
        }
        if busy || stopped {
            s.path.reset();
            s.fast_tail = 0.;
        }
        if fresh && fast {
            s.fast_tail = self.settings.stop_delay + 0.06;
        }
        // Arm on travel. A user can set the return delay below the stop
        // delay, or leave stop unlabeled. Neither changes the actual turn.
        if busy || !self.settings.reposition {
            s.reposition = false;
        } else if fresh {
            s.reposition = true;
        }
        let settle = s.reposition && returning && !fresh;
        if settle {
            s.reposition = false;
        }
        if !now.run || self.since_travel > 0.10 || self.settings.say_run.is_empty() {
            s.pending_run = false;
        } else if !old.run && self.settings.run {
            // A click can be recovering during the first running steps.
            // Wait until the paw has lifted and fresh motion confirms
            // the gait. Never emit a late run for a stationary release.
            s.pending_run = true;
        }
        if busy || stopped {
            s.stop_after = None;
        } else if fresh {
            // Match the last footfall or, for sparse one-pixel input, wait
            // out the controller's longer continuation window.
            // If a full stop could fit between the two pixels that
            // qualify the next heading, keep the sparse-input clock.
            let dense = self.speed * self.settings.stop_delay > self.settings.move_px + 1.
                || s.delta.length() > self.settings.move_px;
            s.stop_after = Some(if self.walking && dense || now.run || s.fast_tail > 0. {
                self.settings.stop_delay
            } else {
                self.settings.stop_delay.max(0.4 + grace)
            });
        }
        // Simultaneous edges compete only when they have visible captions.
        // For example, an unlabeled click must not swallow a new wait cursor.
        // Keep actual gesture activity independent of captions: a selection
        // still suppresses footfall events when its own text is empty.
        // Up + down may be delivered in a single frame. The selection
        // belonged to the old press, even if the new press is over a file.
        let new_primary = self.fresh_press && self.buttons == 1;
        // If the second gesture is already dragging, its caption describes
        // the live pointer. Never label it with the previous press's role.
        let drag = (now.drag && (!old.drag || new_primary))
            .then_some(now.selection)
            .or(self.released_drag);
        let dropped = self
            .released_drag
            .filter(|_| !now.drag || !new_primary)
            .or((old.drag && !now.drag).then_some(old.selection));
        let release = old.pressed != 0 && now.pressed == 0 && dropped.is_none();
        // A pause keeps the original selection/drag and its clearance alive.
        // Ordinary stop, long press and button-up have separate meanings.
        let still = now.drag
            && old.drag
            && self.buttons == 1
            && !self.fresh_press
            && !moved
            && raw_wheel == 0
            && !now.scroll;
        if !still {
            s.drag_idle = Some(0.);
        }
        let pause = still
            && s.drag_idle.as_mut().is_some_and(|t| {
                *t += dt;
                *t + 1e-5 >= self.settings.drag_pause_s
            });
        if pause {
            s.drag_idle = None;
        }
        // A direct leap or a press interrupts sleep without playing the
        // gentle wake stretch. Prefer its own caption when one is set.
        let woke = now.wake && !old.wake
            || old.sleep
                && !now.sleep
                && (moved && self.since_travel < dt || now.pressed != 0 || wheel != 0);
        let upgrade =
            now.pressed == 3 && matches!(old.pressed, 1 | 2) && !self.settings.say_chord.is_empty();
        // As in cat-cursor's play_tricks, loading masks idle actions even
        // during its blend-out. Consume their edges without moving deadlines.
        let hidden = |c: Cue| {
            c.rest()
                && (self.effects.loading > 0.05
                    || !rest_visible
                    || (matches!(c, Cue::Sit | Cue::Groom)
                        && (now.lie || now.stretch || now.sleep))
                    || (matches!(c, Cue::Lie | Cue::Doze) && now.sleep))
        };
        let cue = [
            (now.shake && !old.shake).then_some(Cue::Shake {
                hard: self.fall > 0.,
            }),
            (changed && wheel > 0).then_some(Cue::ScrollUp),
            (changed && wheel < 0).then_some(Cue::ScrollDown),
            (changed || wheel == 0 && now.scroll && !old.scroll)
                .then_some(Cue::Scroll(s.direction)),
            dropped.map(|text| if text { Cue::Selected } else { Cue::Drop }),
            drag.map(|text| if text { Cue::Select } else { Cue::Drag }),
            pause.then_some(Cue::DragPause {
                text: self.text_press,
            }),
            (now.hold && !old.hold).then_some(Cue::Hold(now.pressed)),
            upgrade.then_some(Cue::Click(3)),
            click,
            release.then_some(Cue::Release(old.pressed)),
            ended.map(Cue::ScrollEnd),
            (now.wait && !old.wait).then_some(Cue::Wait),
            (!now.wait && old.wait).then_some(Cue::Ready),
            woke.then_some(Cue::Wake),
            (now.sleep && !old.sleep).then_some(Cue::Sleep),
            (now.lie && !old.lie).then_some(Cue::Lie),
            (now.stretch && !old.stretch).then_some(Cue::Stretch),
            (now.sit && !old.sit).then_some(Cue::Sit),
            (!busy && now.groom && !old.groom).then_some(Cue::Groom),
            (!busy && now.doze && !old.doze).then_some(Cue::Doze),
            (!busy && now.text && !old.text).then_some(Cue::Text),
            (!busy && now.link && !old.link).then_some(Cue::Link),
            (!busy && now.resize && !old.resize).then_some(Cue::Resize),
            (!busy && now.forbidden && !old.forbidden).then_some(Cue::Forbidden),
            (!busy && now.edge && !old.edge).then_some(Cue::Edge),
            turn.then_some(Cue::Turn),
            (!busy && now.back && !old.back).then_some(Cue::Back),
            (!busy && s.pending_run && moved).then_some(Cue::Run),
            start.then_some(Cue::Move),
            (fresh && now.walk && !old.walk).then_some(Cue::Walk),
            (!busy && brake).then_some(Cue::Brake),
            (!busy && stopped).then_some(Cue::Stop),
            settle.then_some(Cue::Reposition),
        ]
        .into_iter()
        .flatten()
        .find(|&c| !hidden(c) && !c.text(&self.settings).is_empty());
        // As in cat-cursor gesture_edges, time fresh clicks from the
        // physical presses. Coasting and an inactive hold setting must
        // not cut short a sequence that began after the last wheel input.
        if now.hold && self.settings.hold
            || now.drag
            || self.released_drag.is_some()
            || wheel != 0 && !self.press_after_wheel
            || now.shake
        {
            s.previous_key = 0;
        }
        if s.current.is_some_and(hidden)
            || busy && s.current.is_some_and(Cue::movement)
            || matches!(s.current, Some(Cue::Stop | Cue::Brake | Cue::Reposition) if fresh)
            || matches!(s.current, Some(Cue::Back) if !now.back || stopped)
            || matches!(s.current, Some(Cue::Move | Cue::Walk | Cue::Run | Cue::Turn) if stopped || now.back)
            // The opposite busy edge can be intentionally unlabelled.
            // Retire the old status before considering fresh movement.
            || matches!(s.current, Some(Cue::Wait) if !now.wait)
            || matches!(s.current, Some(Cue::Ready) if now.wait)
            // A pointer hint belongs to its current region, not the
            // lifetime of the old label. Let the new role or movement in.
            || matches!(s.current, Some(Cue::Text) if !now.text)
            || matches!(s.current, Some(Cue::Link) if !now.link)
            || matches!(s.current, Some(Cue::Resize) if !now.resize)
            || matches!(s.current, Some(Cue::Forbidden) if !now.forbidden)
            || matches!(s.current, Some(Cue::Edge) if !now.edge)
            // The press origin, not the cursor underneath the drag,
            // determines when a selection gives way to a file drag.
            || matches!(s.current, Some(Cue::Select) if now.drag && !now.selection)
            || matches!(s.current, Some(Cue::Drag) if now.drag && now.selection)
            || matches!(s.current, Some(Cue::Drop | Cue::Selected) if now.drag)
            // A restart or reversal ends the previous state even if the
            // user left the new direction's caption empty.
            || matches!(s.current, Some(Cue::ScrollEnd(_)) if wheel != 0)
            || matches!(s.current, Some(Cue::ScrollUp) if wheel < 0)
            || matches!(s.current, Some(Cue::ScrollDown) if wheel > 0)
            || matches!(s.current, Some(Cue::Release(_)) if now.pressed != 0 || now.drag)
            || matches!(s.current, Some(Cue::Hold(_)) if now.drag || self.released_drag.is_some() || wheel != 0)
            || matches!(s.current, Some(Cue::DragPause { .. }) if !still)
            || matches!(s.current,Some(Cue::Sleep) if !now.sleep)
            || matches!(s.current,Some(Cue::Sit) if !now.sit || now.stretch || now.lie || now.sleep)
            || matches!(s.current,Some(Cue::Groom) if !now.groom || busy)
            || matches!(s.current,Some(Cue::Doze) if !now.doze || busy)
            || matches!(s.current,Some(Cue::Stretch) if !now.stretch)
            || matches!(s.current,Some(Cue::Lie) if !now.lie || now.sleep)
        {
            s.current = None;
        }
        s.state = now;
        if s.age >= self.settings.say_seconds
            || s.current.is_some_and(|c| c.text(&self.settings).is_empty())
        {
            s.current = None;
        }
        if let Some(c) = cue
            && (!c.movement() || s.current.is_none_or(Cue::movement))
        {
            if matches!(c, Cue::Run) {
                s.pending_run = false;
            }
            let continuing = matches!(c, Cue::Multi(_) | Cue::Combo(_) | Cue::Click(_))
                && s.current
                    .is_some_and(|prev| prev.text(&self.settings) == c.text(&self.settings));
            s.current = Some(c);
            s.age = if continuing {
                s.age.min(self.settings.say_seconds * 0.5)
            } else {
                0.
            };
        }
        if s.current.is_some() {
            s.age += dt;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1. / 120.;

    fn ticks(m: &mut Motion, count: usize, dx: f32, buttons: u8) {
        for _ in 0..count {
            m.advance(DT, dx, 0., buttons, 0);
        }
    }

    fn label(m: &Motion) -> Option<&str> {
        m.speech().map(|(text, _)| text)
    }

    #[test]
    fn labels_borrow_the_profile_and_do_not_drive_the_pose_or_volume_effect() {
        let mut m = Motion::new();
        let mut plain = Motion::new();
        m.settings.bubble = false;
        m.settings.say_click = "点一下".into();
        m.settings.say_seconds = 1.;
        for frame in 1..=135 {
            let buttons = u8::from(frame < 4);
            let input = |cat: &mut Motion| cat.advance(DT, 0., 0., buttons, 0);
            assert_eq!(input(&mut m), input(&mut plain));
            assert_eq!(m.rest_seconds(), plain.rest_seconds());
            assert_eq!(m.effects.meow, 0.);
            assert_eq!(plain.speech(), None);
            if frame == 6 || frame == 108 {
                let (text, opacity) = m.speech().unwrap();
                assert_eq!(text.as_ptr(), m.settings.say_click.as_ptr());
                assert!((opacity - 0.5).abs() < 0.001, "{frame} {opacity}");
            } else if frame == 32 {
                assert_eq!(m.speech(), Some(("点一下", 1.)));
            } else if frame > 120 {
                assert_eq!(m.speech(), None);
            }
        }
    }

    #[test]
    fn a_combo_starts_once_and_a_chord_upgrade_does_not_count_as_a_combo() {
        for hz in [30, 60, 120, 144] {
            let mut m = Motion::new();
            m.settings.say_click = "一次".into();
            m.settings.say_combo = "连击".into();
            m.settings.say_stop = "停步".into();
            let dt = 1. / hz as f32;
            for i in 0..hz {
                let press = matches!(i, 0) || i == hz / 5 || i == 2 * hz / 5;
                m.advance(dt, 0., 0., u8::from(press), 0);
                if i < hz / 5 {
                    assert_eq!(label(&m), Some("一次"));
                } else {
                    assert_eq!(label(&m), Some("连击"));
                }
            }
            assert!((m.speech.age - 0.8).abs() < 2. * dt);
            m.advance(dt, 0., 0., 1, 0);
            m.advance(dt, 0., 0., 3, 0);
            assert_eq!(label(&m), Some("一次"));
        }
    }

    #[test]
    fn hold_drag_and_selection_supersede_click_and_survive_release() {
        for text in [false, true] {
            let mut m = Motion::new();
            m.settings.say_click = "点".into();
            m.settings.say_hold = "按住".into();
            m.settings.say_drag = "拖动".into();
            m.settings.say_select = "划词".into();
            m.settings.say_run = "跑".into();
            m.settings.say_stop = "停步".into();
            m.context(text, false, 0, 0., 0.);
            ticks(&mut m, 61, 0., 1);
            assert_eq!(label(&m), Some("按住"));
            ticks(&mut m, 32, 4., 1);
            m.context(false, false, 0, 0., 0.);
            ticks(&mut m, 40, 0., 0);
            assert_eq!(label(&m), Some(if text { "划词" } else { "拖动" }));
            ticks(&mut m, 100, 0., 0);
            assert_eq!(label(&m), None);
        }
    }

    #[test]
    fn an_empty_click_label_does_not_lose_the_only_wait_transition() {
        for hz in [30, 60, 120, 144] {
            for (click, expected) in [("", "等"), ("　 ", "等"), ("点", "点")] {
                let mut m = Motion::new();
                m.settings.say_click = click.into();
                m.settings.say_wait = "等".into();
                m.context(false, true, 0, 0., 0.);
                for frame in 0..2 * hz {
                    m.advance(1. / hz as f32, 0., 0., u8::from(frame == 0), 0);
                    if frame < hz {
                        assert_eq!(label(&m), Some(expected), "{hz} Hz at {frame}");
                    } else if frame > hz * 3 / 2 {
                        assert_eq!(label(&m), None);
                    }
                }
                assert!(m.effects.loading > 0.95);
            }
        }
    }

    #[test]
    fn every_subset_of_the_fourteen_captions_preserves_visible_priority() {
        // Deliberately combine edges directly at the scheduler boundary.
        // Some pairs cannot physically occur in a single input packet.
        for mask in 0..1 << 14 {
            let mut m = Motion::new();
            let cfg = &mut m.settings;
            let mut enabled = String::new();
            for (bit, (field, ch)) in [
                (&mut cfg.say_click, '点'),
                (&mut cfg.say_combo, '连'),
                (&mut cfg.say_hold, '按'),
                (&mut cfg.say_drag, '拖'),
                (&mut cfg.say_select, '选'),
                (&mut cfg.say_scroll, '滚'),
                (&mut cfg.say_shake, '摇'),
                (&mut cfg.say_back, '退'),
                (&mut cfg.say_run, '跑'),
                (&mut cfg.say_stop, '停'),
                (&mut cfg.say_sit, '坐'),
                (&mut cfg.say_sleep, '睡'),
                (&mut cfg.say_wake, '醒'),
                (&mut cfg.say_wait, '等'),
            ]
            .into_iter()
            .enumerate()
            {
                if mask & (1 << bit) != 0 {
                    field.push(ch);
                    enabled.push(ch);
                } else if bit % 2 == 0 {
                    field.push('　');
                }
            }
            let check = |m: &mut Motion, order: &str| {
                m.update_speech(DT, true);
                let expected = order.chars().find(|&ch| enabled.contains(ch));
                let actual = label(m).and_then(|s| s.chars().next());
                assert_eq!(actual, expected, "filled={enabled}, priority={order}");
                m.speech = Speech::default();
            };
            m.rest = m.settings.sleep_after + 1.;
            m.effects.sleep = 1.;
            m.wake = 1.;
            m.loading = true;
            m.source = 1;
            m.held_anchor = true;
            m.roll.active = true;
            m.purr = 1.;
            m.dragging = true;
            m.speech.press = 1;
            // During the wake bow the earlier resting layers are
            // invisible, even if no caption for waking is configured.
            check(&mut m, "摇滚拖点等醒");
            m.text_press = true;
            m.speech.press = 1;
            m.speech.previous_key = 1;
            check(&mut m, "摇滚选连等醒");
            m.purr = 0.;
            m.roll.active = false;
            m.dragging = false;
            m.released_drag = Some(true);
            check(&mut m, "选等醒");
            m.released_drag = Some(false);
            check(&mut m, "拖等醒");
            m.released_drag = None;
            m.loading = false;
            m.held_anchor = false;
            m.wake = 0.;
            m.ground.backing = true;
            m.ground.reverse = 4.;
            m.running = true;
            m.since_travel = 0.;
            m.speech.stop_after = Some(0.);
            // At full sleep, an empty sleep cue cannot fall back to
            // sitting. Check the same priority edges with sit visible.
            check(&mut m, "睡退跑停");
            m.rest = m.sit_at() + 0.25;
            m.effects.sleep = 0.;
            m.speech.stop_after = Some(0.);
            check(&mut m, "坐退跑停");
        }
    }

    #[test]
    fn waiting_and_scrolling_expire_even_during_continuous_input() {
        let mut m = Motion::new();
        m.settings.say_seconds = 0.4;
        m.settings.say_wait = "等".into();
        m.settings.say_scroll = "滚".into();
        m.context(false, true, 0, 0., 0.);
        ticks(&mut m, 3, 0., 0);
        assert_eq!(label(&m), Some("等"));
        ticks(&mut m, 60, 0., 0);
        assert_eq!(label(&m), None);
        m.context(false, false, 0, 0., 0.);
        for i in 0..100 {
            let wheel = if i % 6 == 0 { 120 } else { 0 };
            m.advance(DT, 0., 0., 0, wheel);
            if i == 0 {
                assert_eq!(label(&m), Some("滚"));
            }
            if i > 50 {
                assert_eq!(label(&m), None);
            }
        }
    }

    #[test]
    fn releasing_a_long_drag_without_more_motion_does_not_say_stop() {
        for text in [false, true] {
            let mut m = Motion::new();
            m.settings.say_drag = "拖".into();
            m.settings.say_select = "选".into();
            m.settings.say_stop = "停".into();
            m.settings.say_seconds = 0.4;
            m.context(text, false, 0, 0., 0.);
            ticks(&mut m, 1, 0., 1);
            ticks(&mut m, 160, 3., 1);
            for _ in 0..96 {
                ticks(&mut m, 1, 0., 0);
                assert_eq!(label(&m), None);
            }
        }
    }

    #[test]
    fn slow_pixels_only_say_stop_when_the_sweep_really_ends() {
        for hz in [30, 60, 120, 144] {
            let mut m = Motion::new();
            m.settings.say_stop = "停".into();
            let dt = 1. / hz as f32;
            for i in 1..=hz * 4 {
                let dx = i * 3 / hz - (i - 1) * 3 / hz;
                m.advance(dt, dx as f32, 0., 0, 0);
                assert_eq!(label(&m), None);
            }
            for _ in 0..hz / 2 {
                m.advance(dt, 0., 0., 0, 0);
            }
            assert_eq!(label(&m), Some("停"));
        }
    }

    #[test]
    fn running_backing_and_stopping_follow_the_motion_state() {
        let mut m = Motion::new();
        m.settings.say_run = "跑".into();
        m.settings.say_back = "退".into();
        m.settings.say_stop = "停".into();
        ticks(&mut m, 18, 0., 0);
        assert_eq!(label(&m), None);
        ticks(&mut m, 80, 3., 0);
        assert_eq!(label(&m), Some("跑"));
        ticks(&mut m, 8, -1., 0);
        assert_eq!(label(&m), Some("退"));
        ticks(&mut m, 25, 0., 0);
        assert_eq!(label(&m), Some("停"));
        ticks(&mut m, 200, 0., 0);
        assert_eq!(label(&m), None);
    }

    #[test]
    fn sitting_sleeping_waking_and_returning_to_a_nap_have_distinct_edges() {
        let mut m = Motion::new();
        m.settings.say_sit = "坐".into();
        m.settings.say_sleep = "睡".into();
        m.settings.say_wake = "醒".into();
        m.rest = m.settings.sit_after - 0.05;
        ticks(&mut m, 20, 0., 0);
        assert_eq!(label(&m), Some("坐"));
        m.rest = m.settings.sleep_after;
        ticks(&mut m, 120, 0., 0);
        assert_eq!(label(&m), Some("睡"));
        ticks(&mut m, 180, 0., 0);
        ticks(&mut m, 1, 1., 0);
        assert_eq!(label(&m), None);
        ticks(&mut m, 1, 5., 0);
        assert_eq!(label(&m), Some("醒"));
        assert!(m.returning_to_sleep());
        let nap = (m.settings.nap_after / DT).round() as usize;
        ticks(&mut m, nap, 0., 0);
        assert_eq!(label(&m), Some("睡"));
    }

    #[test]
    fn shakes_win_over_locomotion_and_obey_the_individual_switches() {
        for (step, hard) in [(8., false), (36., true)] {
            let mut m = Motion::new();
            m.settings.say_run = "跑".into();
            m.settings.say_shake = "摇".into();
            for leg in 0..5 {
                ticks(&mut m, 5, if leg % 2 == 0 { step } else { -step }, 0);
            }
            assert_eq!(label(&m), Some("摇"));
            m.settings.hard_shake = !hard;
            m.settings.soft_shake = hard;
            assert_eq!(label(&m), None);
        }
    }

    #[test]
    fn a_run_started_while_a_paw_is_down_can_speak_on_the_next_free_step() {
        for hz in [30, 60, 120, 144] {
            for click in ["", "拍爪"] {
                let mut m = Motion::new();
                m.settings.say_click = click.into();
                m.settings.say_run = "追上了".into();
                let dt = 1. / hz as f32;
                m.advance(dt, 0., 0., 1, 0);
                let mut frames = 0;
                for _ in 0..hz * 4 {
                    m.advance(dt, 360. * dt, 0., 0, 0);
                    frames += i32::from(label(&m) == Some("追上了"));
                }
                assert!(
                    (frames as f32 / hz as f32 - 1.2).abs() < 0.06,
                    "{hz} {frames}"
                );
                assert_eq!(label(&m), None);
            }
        }
    }
    #[test]
    fn disabled_gestures_and_empty_labels_stay_silent() {
        let mut m = Motion::new();
        m.settings.say_click = "点".into();
        m.settings.say_hold = "按".into();
        m.settings.say_drag = "拖".into();
        m.settings.say_select = "选".into();
        m.settings.say_wait = "等".into();
        m.settings.say_scroll = "滚".into();
        m.settings.say_run = "跑".into();
        m.settings.left_click = false;
        m.settings.hold = false;
        m.settings.drag = false;
        m.settings.text = false;
        m.settings.loading = false;
        m.settings.scroll = false;
        m.settings.run = false;
        m.context(true, true, 0, 0., 0.);
        ticks(&mut m, 65, 3., 1);
        m.advance(DT, 0., 0., 0, -120);
        assert_eq!(label(&m), None);
        m.settings.say_click = "  ".into();
        ticks(&mut m, 2, 0., 2);
        assert_eq!(label(&m), None);
    }
}
