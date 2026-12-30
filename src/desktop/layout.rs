// SPDX-License-Identifier: AGPL-3.0-only
//! Connected display surfaces in global, Y-down desktop coordinates.
//! A display and the strip it shares with its neighbour are both valid
//! places for the pet. A bounding box of the desktop would include holes.
use super::{Input, Placement};
use crate::pose::{Vec2, vec2};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DisplayRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl DisplayRect {
    fn valid(self) -> bool {
        [self.left, self.top, self.right, self.bottom]
            .iter()
            .all(|v| v.is_finite())
            && self.left < self.right
            && self.top < self.bottom
    }
    fn covers(self, r: Self) -> bool {
        self.left <= r.left && self.right >= r.right && self.top <= r.top && self.bottom >= r.bottom
    }
    fn join(self, b: Self) -> Option<Self> {
        let x = self.left.max(b.left);
        let y = self.top.max(b.top);
        let right = self.right.min(b.right);
        let bottom = self.bottom.min(b.bottom);
        if x == right && y < bottom {
            Some(Self {
                left: self.left.min(b.left),
                top: y,
                right: self.right.max(b.right),
                bottom,
            })
        } else if y == bottom && x < right {
            Some(Self {
                left: x,
                top: self.top.min(b.top),
                right,
                bottom: self.bottom.max(b.bottom),
            })
        } else {
            None
        }
    }
    fn clearance(self, footprint: Self) -> f32 {
        (footprint.left - self.left)
            .min(self.right - footprint.right)
            .min(footprint.top - self.top)
            .min(self.bottom - footprint.bottom)
    }
    fn apply(self, input: Input) -> Input {
        Input {
            left: input.x - self.left,
            right: self.right - input.x,
            top: input.y - self.top,
            bottom: self.bottom - input.y,
            ..input
        }
    }
}

#[derive(Default)]
pub(crate) struct Layout {
    regions: Vec<DisplayRect>,
    pub(super) screens: Vec<(u32, DisplayRect)>,
    pub(super) revision: u64,
    pub(crate) native_scale: f32,
}

impl Layout {
    pub(super) fn play_areas(&self) -> &[DisplayRect] {
        &self.regions
    }

    #[cfg(test)]
    pub fn update(&mut self, screens: impl IntoIterator<Item = DisplayRect>) {
        self.update_named(screens.into_iter().map(|r| (0, r)));
    }

    pub(crate) fn update_named(&mut self, screens: impl IntoIterator<Item = (u32, DisplayRect)>) {
        let regions = &mut self.regions;
        self.revision = self.revision.wrapping_add(1);
        self.screens.clear();
        regions.clear();
        for (id, r) in screens {
            if r.valid() && !regions.contains(&r) {
                self.screens.push((id, r));
                regions.push(r);
            }
        }
        if regions.len() < 2 {
            regions.clear();
            return;
        }
        Self::join_regions(regions);
    }

    pub(super) fn join_regions(regions: &mut Vec<DisplayRect>) {
        // Also join contiguous strips across three or more displays. The
        // candidate edges all come from the original layout.
        let mut i = 0;
        while i < regions.len() {
            for j in 0..i {
                if let Some(joined) = regions[i].join(regions[j])
                    && !regions.iter().any(|r| r.covers(joined))
                {
                    regions.push(joined);
                }
            }
            i += 1;
        }
        // Discard internal edges of a smaller monitor wholly contained
        // in a joined strip. A tie there would recreate a false wall.
        let mut i = 0;
        while i < regions.len() {
            let a = regions[i];
            if regions.iter().any(|&r| r != a && r.covers(a)) {
                regions.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    pub(super) fn pointer(&self, input: Input) -> Input {
        if self.regions.is_empty() {
            return input;
        }
        let pos = DisplayRect {
            left: input.x,
            top: input.y,
            right: input.x,
            bottom: input.y,
        };
        // For a point, each of the four rays can continue to a different
        // outer edge. This union is never used for the body footprint.
        let mut bounds = pos;
        for &r in &self.regions {
            if r.covers(pos) {
                bounds.left = bounds.left.min(r.left);
                bounds.right = bounds.right.max(r.right);
                bounds.top = bounds.top.min(r.top);
                bounds.bottom = bounds.bottom.max(r.bottom);
            }
        }
        if bounds == pos {
            input
        } else {
            bounds.apply(input)
        }
    }

    pub(super) fn body(&self, input: Input, origin: Vec2, placement: &Placement) -> Input {
        if self.regions.is_empty() {
            return input;
        }
        let size = input.points;
        let (start, end) = placement.reserve();
        let pos = vec2(input.x, input.y) + origin;
        let lo = pos + start * size - Vec2::splat(2.);
        let hi = pos + Vec2::splat(size + 2.) - end * size;
        let body = DisplayRect {
            left: lo.x,
            top: lo.y,
            right: hi.x,
            bottom: hi.y,
        };
        let mut best = None;
        let mut room = f32::NEG_INFINITY;
        for &r in &self.regions {
            if r.right - r.left < hi.x - lo.x || r.bottom - r.top < hi.y - lo.y {
                continue;
            }
            let slack = r.clearance(body);
            if slack > room {
                room = slack;
                best = Some(r);
            }
        }
        let Some(mut area) = best else {
            return input;
        };
        if room < 0. {
            // Two equally good sides of an inside corner can require
            // perpendicular corrections. Meet at their intersection
            // instead of snapping from one side to the other.
            let best = area;
            let depth = -room;
            for &r in &self.regions {
                let overlap_x = best.right.min(r.right) - best.left.max(r.left);
                let overlap_y = best.bottom.min(r.bottom) - best.top.max(r.top);
                if overlap_x < hi.x - lo.x || overlap_y < hi.y - lo.y {
                    continue;
                }
                let extra = 2. * depth + r.clearance(body);
                if extra <= 0. {
                    continue;
                }
                if best.left <= lo.x && hi.x <= best.right && r.top <= lo.y && hi.y <= r.bottom {
                    if r.left > lo.x {
                        area.left = area.left.max(lo.x + extra);
                    }
                    if r.right < hi.x {
                        area.right = area.right.min(hi.x - extra);
                    }
                }
                if best.top <= lo.y && hi.y <= best.bottom && r.left <= lo.x && hi.x <= r.right {
                    if r.top > lo.y {
                        area.top = area.top.max(lo.y + extra);
                    }
                    if r.bottom < hi.y {
                        area.bottom = area.bottom.min(hi.y - extra);
                    }
                }
            }
        }
        area.apply(input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Pet;

    fn rect(left: f32, top: f32, right: f32, bottom: f32) -> DisplayRect {
        DisplayRect {
            left,
            top,
            right,
            bottom,
        }
    }
    fn screen_point(x: f32, y: f32, scale: f32) -> Input {
        Input {
            x,
            y,
            dt: 1. / 60.,
            points: 152.,
            scale,
            paint: 1,
            left: 4000.,
            right: 4000.,
            top: 4000.,
            bottom: 4000.,
            ..Input::default()
        }
    }

    // AppKit points after converting to Y-down coordinates. The lower
    // display is Retina and the common edge is only 1180 points wide.
    fn stacked() -> [DisplayRect; 2] {
        [rect(0., -1080., 1920., 0.), rect(382., 0., 1562., 820.)]
    }

    #[test]
    fn a_delayed_crossing_matches_open_desktop_in_both_directions() {
        let screens = stacked();
        for (dy, delay, slot) in [
            (6., 42, 0),
            (-6., 42, 0),
            (24., 140, 0),
            (-24., 140, 0),
            (7., 42, 7),
            (-7., 42, 3),
        ] {
            let mut pet = Pet::new();
            let mut open = Pet::new();
            pet.displays.update(screens);
            for p in [&mut pet, &mut open] {
                let s = &mut p.scene.motion.settings;
                s.follow_ms = delay;
                s.follow_position = slot;
                if slot != 0 {
                    s.follow_gap = 140.;
                }
                p.sync_tracking();
            }
            for i in -90..78 {
                let y = (i as f32 * dy).clamp(-390., 390.);
                let idx = usize::from(y >= 0.);
                let mut input = screen_point(950., y, 1. + idx as f32);
                input.paint = u8::from(i >= -6 && (i < 32 || i % 6 == 0));
                let f = pet.sample(screens[idx].apply(input));
                let reference = open.sample(input);
                assert_eq!(f.pixels, reference.pixels);
                assert!(
                    (f.x - reference.x).hypot(f.y - reference.y) < 0.01,
                    "dy={dy} slot={slot} y={y} expected ({},{}), got ({},{})",
                    reference.x,
                    reference.y,
                    f.x,
                    f.y
                );
                assert!(pet.placement.offset.length() < 0.01);
            }
        }
    }

    #[test]
    fn corners_remain_visible_without_changing_sides_in_one_frame() {
        let screens = stacked();
        for (x, sign) in [(384., 1.), (1561., 1.), (384., -1.), (1561., -1.)] {
            let mut pet = Pet::new();
            pet.displays.update(screens);
            let mut last = None::<Vec2>;
            for i in -75..76 {
                let y = i as f32 * 3. * sign;
                let idx = usize::from(y >= 0.);
                let input = screens[idx].apply(screen_point(x, y, 1. + idx as f32));
                let frame = pet.sample(input);
                let root = vec2(x + frame.x, y + frame.y);
                if let Some(old) = last {
                    assert!(
                        (root - old).length() < 8.,
                        "corner jump {x} {y}: {old:?} -> {root:?}"
                    );
                }
                last = Some(root);
                let n = frame.pixels as usize;
                for (j, px) in pet.pixels.iter().enumerate() {
                    if px >> 24 <= 96 {
                        continue;
                    }
                    let p = root + vec2((j % n) as f32, (j / n) as f32) / input.scale;
                    assert!(
                        screens.iter().any(|s| s.left <= p.x
                            && p.x < s.right
                            && s.top <= p.y
                            && p.y < s.bottom),
                        "lost visible pixel {p:?} at {x} {y}"
                    );
                }
            }
        }
    }

    #[test]
    fn drag_and_committed_jumps_cross_the_same_seam_as_the_pointer() {
        let screens = stacked();
        for jumping in [false, true] {
            let mut pet = Pet::new();
            let mut reference = Pet::new();
            pet.scene.motion.settings.dash = jumping;
            reference.scene.motion.settings.dash = jumping;
            pet.displays.update(screens);
            let mut crossed = false;
            let mut seen = false;
            for i in -120..125 {
                let y = if jumping {
                    if i < 0 { -500. } else { 150. }
                } else {
                    (i as f32 * 4.).clamp(-120., 240.)
                };
                let active = usize::from(y >= 0.);
                let mut input = screen_point(860., y, 1. + active as f32);
                input.buttons = u8::from(!jumping && i < 90);
                input.paint = u8::from(i >= -20);
                let f = pet.sample(screens[active].apply(input));
                let normal = reference.sample(input);
                if input.paint == 0 {
                    continue;
                }
                assert!((f.x - normal.x).hypot(f.y - normal.y) < 0.01, "frame {i}");
                assert_eq!(pet.scene.render.lift, reference.scene.render.lift);
                if jumping {
                    seen |= pet.pounce.airborne();
                    crossed |= pet.pounce.airborne() && y + f.y < 0. && y + f.y + input.points > 0.;
                } else if input.buttons != 0 {
                    let [a, b] = pet.scene.render.forepaws;
                    let grip = vec2(f.x, f.y) + vec2(a.0 + b.0, a.1 + b.1) / (2. * input.scale);
                    assert!(grip.length() < 0.1);
                    seen |= pet.scene.motion.is_dragging();
                    crossed |= y >= 0. && f.y + y < 0.;
                }
            }
            assert!(crossed && seen, "jumping={jumping}");
        }
    }
    #[test]
    fn neighbours_must_touch_and_cover_the_whole_crossing_strip() {
        let mut layout = Layout::default();
        let main = rect(0., 0., 1920., 1080.);
        let left = rect(-1440., -180., 0., 900.);
        let further = rect(-2540., 200., -1440., 1000.);
        layout.update([further, main, left]);
        let joined = layout.pointer(screen_point(-1., 530., 1.));
        assert_eq!((joined.left, joined.right), (2539., 1921.));
        let outside = layout.pointer(screen_point(1., 980., 1.));
        assert_eq!(outside.left, 1.);
        layout.update([main, rect(-1440., -180., -1., 900.)]);
        assert_eq!(layout.pointer(screen_point(1., 530., 1.)).left, 1.);
        layout.update([main]);
        assert!(layout.regions.is_empty());
    }

    #[test]
    fn windows_dpi_handoff_does_not_invent_motion_at_a_remote_origin() {
        for (start, end) in [(1., 2.), (2., 1.), (1.25, 1.5)] {
            for x in [-2880., 3840.] {
                let mut pet = Pet::new();
                pet.scene.motion.settings.portal = true;
                let mut before = Vec2::ZERO;
                for i in -40..0 {
                    let pt = vec2(x + i as f32 * 5., 1600.);
                    let f = pet.sample(screen_point(pt.x / start, pt.y / start, start));
                    before = pt + (vec2(f.x, f.y) + vec2(76., 100.8)) * start;
                }
                pet.change_pixel_scale(start / end);
                let f = pet.sample(screen_point(x / end, 1600. / end, end));
                let after = vec2(x, 1600.) + (vec2(f.x, f.y) + vec2(76., 100.8)) * end;
                assert!(
                    (after - before).length() < 16.,
                    "{start} -> {end} {before:?} {after:?}"
                );
                assert!(!pet.pounce.active() && pet.portal.is_none());
            }
        }
    }
}
