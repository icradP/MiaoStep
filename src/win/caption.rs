// SPDX-License-Identifier: AGPL-3.0-only
//! Fit speech independently from the cat. Only transparent margins can
//! move when a long caption needs more room on one side of the hotspot.
use super::{Bounds, POINT, Screen, composite};
use crate::fx::Message;

#[derive(Default)]
pub(super) struct Layer {
    ink: Vec<u32>,
    wrapped: String,
    below: bool,
    right: Option<bool>,
    #[cfg(test)]
    pub(super) visible: Option<Bounds>,
}

// Position a bubble inside the monitor, and also inside one cursor-sized
// crop together with the pet. All coordinates here are relative to the pet
// image, so negative values are valid even on the primary monitor.
fn fit(desired: i32, size: i32, n: i32, view: (i32, i32), body: (i32, i32)) -> (i32, i32) {
    let min = view.0.clamp(body.1 - n, body.0 + n - size);
    let max = (view.1 - size).min(body.0 + n - size);
    let start = desired.clamp(min, max.max(min));
    let crop = 0.clamp((start + size).max(body.1) - n, start.min(body.0));
    (start, crop)
}

impl Layer {
    pub(super) fn finish(&mut self) {
        self.wrapped.clear();
    }

    pub(super) fn continues(&self, text: &str) -> bool {
        !self.wrapped.is_empty() && text.chars().eq(self.wrapped.chars().filter(|&c| c != '\n'))
    }

    pub(super) fn place(
        &mut self,
        screen: &Screen,
        at: POINT,
        body: Bounds,
        pet: &mut [u32],
        voice: Message<'_>,
        protected: Option<Bounds>,
    ) -> POINT {
        let n = screen.n;
        #[cfg(test)]
        {
            self.visible = None;
        }
        // Keep drag captions legible using the regular font size. Wrapping
        // throughout the gesture avoids a one-frame reflow near the rim.
        let count = voice.text.chars().count();
        let voice = if protected.is_some() && count >= 6 {
            self.wrapped.clear();
            for (i, c) in voice.text.chars().enumerate() {
                if i == count.div_ceil(2) {
                    self.wrapped.push('\n');
                }
                self.wrapped.push(c);
            }
            Message {
                text: &self.wrapped,
                ..voice
            }
        } else {
            self.wrapped.clear();
            voice
        };
        let edge = n as i32;
        let r = screen.rect;
        let protected = protected.map(|area| Bounds {
            left: area.left - at.x,
            right: area.right - at.x,
            top: area.top - at.y,
            bottom: area.bottom - at.y,
        });
        let pad = (edge / 60).clamp(1, 6);
        self.ink.resize(n * n, 0);
        self.ink.fill(0);
        voice.paint(&mut self.ink, n, false);
        if !self.ink.iter().any(|v| v >> 24 != 0) {
            return at;
        }
        let mut b = Bounds::measure(&self.ink, n);
        // Keep the tail on the same side while a moving ear or bobbing
        // caption brushes the top. Leave the caret/drag lane unobstructed.
        let margin = if self.below { edge / 14 } else { 0 };
        // Hair, a raised paw or the curled tail can extend above the skull.
        // Keep even the tail dots outside the silhouette when space allows.
        let top = b.top.min(body.top - (b.bottom - b.top) - pad);
        self.below =
            protected.is_some_and(|a| body.top >= a.bottom) || at.y + top < r.top + pad + margin;
        if self.below {
            self.ink.fill(0);
            voice.paint(&mut self.ink, n, true);
            b = Bounds::measure(&self.ink, n);
        }
        let width = b.right - b.left;
        let height = b.bottom - b.top;
        let fit_x = |x| {
            fit(
                x,
                width,
                edge,
                (r.left - at.x + pad, r.right - at.x - pad),
                (body.left, body.right),
            )
        };
        let fit_y = |y| {
            fit(
                y,
                height,
                edge,
                (r.top - at.y + pad, r.bottom - at.y - pad),
                (body.top, body.bottom),
            )
        };
        let (mut x, mut cx) = fit_x(b.left);
        let top = if self.below { body.bottom + pad } else { top };
        let (mut y, mut cy) = fit_y(top);
        if let Some(a) = protected
            && x < a.right
            && x + width > a.left
            && y < a.bottom
            && y + height > a.top
        {
            // Keep the dots pointing towards the cat. While skirting an
            // icon, slide the label to the same side as the paws. With a
            // very wide label the remaining space can instead be vertical.
            let prefer_right = if body.right <= a.left {
                Some(false)
            } else if body.left >= a.right {
                Some(true)
            } else {
                self.right
            };
            let side = [a.left - width, a.right]
                .into_iter()
                .filter(|&s| fit_x(s).0 == s)
                .min_by_key(|&s| {
                    (
                        prefer_right.is_some_and(|r| r != (s == a.right)),
                        (s - x).abs(),
                    )
                });
            let away = if self.below { a.bottom } else { a.top - height };
            let vertical = fit_y(away);
            if let Some(s) = side
                && (prefer_right.is_some() || vertical.0 != away)
            {
                (x, cx) = fit_x(s);
                self.right = Some(s == a.right);
            } else if vertical.0 == away {
                (y, cy) = vertical;
                self.right = None;
            } else {
                // The constrained cursor square cannot hold both without
                // covering the protected area. The pointer takes priority.
                return at;
            }
        } else {
            self.right = None;
        }
        if cx != 0 || cy != 0 {
            // Source includes only transparent pixels between scanlines.
            // The crop contains the complete silhouette, so this contiguous
            // memmove cannot wrap a visible pixel onto a neighboring row.
            let first = body.top * edge + body.left;
            let end = (body.bottom - 1) * edge + body.right;
            let shift = cy * edge + cx;
            let start = (first - shift) as usize;
            pet.copy_within(first as usize..end as usize, start);
            pet[..start].fill(0);
            pet[(end - shift) as usize..].fill(0);
        }
        for row in 0..height {
            let src = ((b.top + row) * edge + b.left) as usize;
            let dst = ((y - cy + row) * edge + x - cx) as usize;
            let pixels = &mut pet[dst..dst + width as usize];
            for (to, from) in pixels.iter_mut().zip(&self.ink[src..src + width as usize]) {
                *to = composite::over(*from, *to);
            }
        }
        #[cfg(test)]
        {
            self.visible = Some(Bounds {
                left: at.x + x,
                top: at.y + y,
                right: at.x + x + width,
                bottom: at.y + y + height,
            });
        }
        POINT {
            x: at.x + cx,
            y: at.y + cy,
        }
    }
}
