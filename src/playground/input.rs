// SPDX-License-Identifier: AGPL-3.0-only
//! Route messages before handing the input sample to the shared controller.
use super::{Notice, POINT, Raw, VK_TAB, filedrop};
use crate::motion::Motion;
use std::time::{Duration, Instant};

// Keyboard actions and pointer input share the same first active frame.
// Bring an idle deadline forward without outrunning the selected frame cap.
pub(super) fn active_due(last: Instant, due: Instant, period: Duration, event: Instant) -> Instant {
    due.min((last + period).max(event))
}

#[derive(Clone, Copy, Default)]
pub(super) struct Keys {
    pub(super) edit: bool,
    pub(super) focus: bool,
    pub(super) ctrl: bool,
    pub(super) alt: bool,
    pub(super) composing: bool,
    pub(super) dragging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Native,
    Tab,
    All,
    Canvas,
}

impl Keys {
    pub(super) fn route(self, key: u16, first: bool) -> Route {
        // IMEs can own Tab while choosing a candidate. Let the native control
        // receive the whole composition, including its final key.
        if !self.focus || self.composing || self.dragging || self.alt {
            Route::Native
        } else if self.edit && key == 0x41 && self.ctrl {
            Route::All
        } else if !first || self.ctrl {
            Route::Native
        } else if key == VK_TAB {
            Route::Tab
        } else if !self.edit {
            Route::Canvas
        } else {
            Route::Native
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Transfer {
    pub(super) last: Notice,
    pub(super) feedback: filedrop::Feedback,
}

impl Transfer {
    pub(super) fn point(self, local: bool) -> Option<POINT> {
        // A mouse message after Drop has the new press position. Replacing it
        // with a previous receipt can turn a stationary EDIT click into a drag.
        self.feedback.point.filter(|_| {
            self.feedback.notice == Notice::Hover || !local && self.last != self.feedback.notice
        })
    }
    pub(super) fn sample(
        self,
        motion: &mut Motion,
        pending: &mut Raw,
        held: u8,
        text: bool,
        raw: POINT,
        d: i32,
    ) -> (u8, u8, i32, bool) {
        if self.feedback.notice == Notice::Hover {
            // Do not replay an unrelated wheel packet when OLE returns control.
            *pending = Raw::default();
            return (filedrop::drag_buttons(motion, d), 0, 0, false);
        }
        let leaving = self.last == Notice::Hover;
        let accepted = leaving && matches!(self.feedback.notice, Notice::Count(_));
        if leaving && !accepted {
            // DragLeave, Escape and failed data requests are not accepted drops.
            motion.cancel_input();
        }
        let mut sample = pending.sample_at(motion, raw, held, text);
        if accepted {
            if sample.0 & 1 != 0 {
                // The simulated button and the newly pressed local button may
                // share one frame. Preserve the real press and its text origin.
                sample.1 |= 1;
            } else if self.feedback.point.is_some() {
                // The jump from DragOver to Drop was still held travel.
                motion.primary_offsets(None, Some(crate::pose::Vec2::ZERO));
            }
        }
        sample
    }
}

// A normal button-up has already cleared the held bit. EDIT does not need
// capture for middle/right clicks, so only check a previously captured press.
pub(super) fn lost_capture(owned: u8, held: u8, capture: bool) -> bool {
    owned & held != 0 && !capture
}

#[cfg(test)]
mod tests;
