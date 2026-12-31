// SPDX-License-Identifier: AGPL-3.0-only
//! The play surface is the union of display rectangles and their shared
//! strips. A single bounding box would also admit the holes in an L.
use super::*;
use std::collections::VecDeque;

#[derive(Clone, Copy)]
pub(super) struct Board<'a> {
    pub(super) min: Vec2,
    pub(super) max: Vec2,
    areas: &'a [DisplayRect],
    fenced: bool,
    pub(super) ink: crate::desktop::chalk::Barrier<'a>,
}

impl<'a> Board<'a> {
    pub(super) fn rect(min: Vec2, max: Vec2) -> Self {
        Self {
            min,
            max,
            areas: &[],
            fenced: false,
            ink: Default::default(),
        }
    }

    pub(super) fn from(i: Input) -> Self {
        Self::rect(
            vec2(i.x - i.left, i.y - i.top),
            vec2(i.x + i.right, i.y + i.bottom),
        )
    }
    pub(super) fn activity(self, areas: &'a [DisplayRect]) -> Self {
        if areas.is_empty() {
            return self;
        }
        Self {
            fenced: true,
            ink: self.ink,
            areas: if areas.len() > 1 { areas } else { &[] },
            ..Self::bounds(areas[0])
        }
    }

    fn bounds(r: DisplayRect) -> Self {
        Self::rect(vec2(r.left, r.top), vec2(r.right, r.bottom))
    }
    pub(super) fn desktop(i: Input, areas: &'a [DisplayRect]) -> Self {
        match areas {
            [] => Self::from(i),
            [r] => Self::bounds(*r),
            _ => Self {
                areas,
                ..Self::bounds(areas[0])
            },
        }
    }

    // Choose a fully covered rectangle for local curves, yarn and racks.
    // The middle of a seam belongs to the shared strip, not either edge.
    pub(super) fn local(self, p: Vec2) -> Self {
        let room = |r: &DisplayRect| {
            (p.x - r.left)
                .min(r.right - p.x)
                .min(p.y - r.top)
                .min(r.bottom - p.y)
        };
        self.areas
            .iter()
            .max_by(|a, b| room(a).total_cmp(&room(b)))
            .map_or(self, |r| Self {
                fenced: self.fenced,
                ink: self.ink,
                ..Self::bounds(*r)
            })
    }

    pub(super) fn inside(self, p: Vec2) -> bool {
        let a = self.local(p);
        p.x >= a.min.x && p.x <= a.max.x && p.y >= a.min.y && p.y <= a.max.y
    }

    fn inset(self, lo: Vec2, hi: Vec2) -> Self {
        let a = self.min + lo;
        let b = self.max - hi;
        // Asymmetric head/foot padding can put the safe interval entirely
        // below the geometric centre in a small enclosure.
        let center = (a + b) * 0.5;
        Self::rect(
            vec2(a.x.min(center.x), a.y.min(center.y)),
            vec2(b.x.max(center.x), b.y.max(center.y)),
        )
    }

    fn clamp(self, p: Vec2) -> Vec2 {
        vec2(
            p.x.clamp(self.min.x, self.max.x),
            p.y.clamp(self.min.y, self.max.y),
        )
    }

    fn fit(self, p: Vec2, lo: Vec2, hi: Vec2) -> Vec2 {
        if self.areas.is_empty() {
            return self.inset(lo, hi).clamp(p);
        }
        let mut nearest = p;
        let mut best = f32::INFINITY;
        for r in self.areas {
            let q = Self::bounds(*r).inset(lo, hi).clamp(p);
            let d = (q - p).length_squared();
            if d == 0. {
                return p;
            }
            if d < best {
                best = d;
                nearest = q;
            }
        }
        nearest
    }

    fn pads(self, n: f32) -> (Vec2, Vec2) {
        if self.fenced {
            let foot = vec2(95., 126.) * (n / 190.);
            return (foot, Vec2::splat(n) - foot);
        }
        let x = n * 0.36 + 2.;
        (vec2(x, n * 0.59 + 2.), vec2(x, n * 0.17 + 2.))
    }

    pub(super) fn stance(self, p: Vec2, n: f32) -> Vec2 {
        let (lo, hi) = self.pads(n);
        self.fit(p, lo, hi)
    }

    pub(super) fn limit(self, p: Vec2, margin: f32) -> Vec2 {
        self.fit(p, Vec2::splat(margin), Vec2::splat(margin))
    }

    pub(super) fn with_ink(mut self, ink: crate::desktop::chalk::Barrier<'a>) -> Self {
        self.ink = ink;
        self
    }

    pub(super) fn scoop(
        self,
        ground: Vec2,
        ball: Vec2,
        r: f32,
        points: f32,
    ) -> Option<(Vec2, Vec2)> {
        let fits = |p: Vec2| (self.stance(p, points) - p).length_squared() < 0.01;
        self.ink.scoop(ground, floor(ball, r), r, points, |p, d| {
            fits(p)
                && fits(p + d)
                && (self.limit(ball + d, r + 2.) - (ball + d)).length_squared() < 0.01
        })
    }

    // Judge the real toy, not the lead point used to intercept a rolling
    // one. A failed direct path alone is not evidence that it is stranded.
    pub(super) fn reachable(self, ground: Vec2, b: &Toy, n: f32) -> bool {
        if !self.inside(b.pos) {
            return false;
        }
        let target = floor(b.pos, b.radius);
        if self.ink.clear(ground, target) || self.scoop(ground, b.pos, b.radius, n).is_some() {
            return true;
        }
        let goal = self.stance(target, n);
        self.ink.clear(goal, target) && self.route(ground, goal, n).is_some()
    }

    pub(super) fn route(self, from: Vec2, to: Vec2, n: f32) -> Option<Vec2> {
        let (lo, hi) = self.pads(n);
        let goal = self.waypoint(from, to, lo, hi);
        self.ink.waypoint(from, goal, |p| {
            (self.stance(p, n) - p).length_squared() < 0.01
        })
    }

    pub(super) fn push(self, from: Vec2, to: Vec2, r: f32) -> Vec2 {
        let pad = Vec2::splat(r + 2.);
        self.waypoint(from, to, pad, pad)
    }

    // Walk through overlapping safe rectangles. Recompute only the next
    // corner so a moving target or a new layout can change the route.
    fn waypoint(self, from: Vec2, to: Vec2, lo: Vec2, hi: Vec2) -> Vec2 {
        if self.areas.is_empty() {
            return to;
        }
        let start = self.fit(from, lo, hi);
        let goal = self.fit(to, lo, hi);
        let safe = |i: usize| Self::bounds(self.areas[i]).inset(lo, hi);
        let contains = |a: Self, p: Vec2| (a.clamp(p) - p).length_squared() < 0.25;
        if self.areas.iter().enumerate().any(|(i, _)| {
            let a = safe(i);
            contains(a, start) && contains(a, goal)
        }) {
            return to;
        }

        let mut queue = VecDeque::new();
        let mut seen = vec![false; self.areas.len()];
        for (i, visited) in seen.iter_mut().enumerate() {
            if contains(safe(i), start) {
                *visited = true;
                queue.push_back((i, None));
            }
        }
        while let Some((i, first)) = queue.pop_front() {
            let a = safe(i);
            if contains(a, goal) {
                return first.unwrap_or(to);
            }
            for (j, visited) in seen.iter_mut().enumerate() {
                if *visited {
                    continue;
                }
                let b = safe(j);
                let min = vec2(a.min.x.max(b.min.x), a.min.y.max(b.min.y));
                let max = vec2(a.max.x.min(b.max.x), a.max.y.min(b.max.y));
                if min.x > max.x || min.y > max.y {
                    continue;
                }
                let gate = Self::rect(min, max);
                // Intersect the centre line with the gate where possible,
                // avoiding a dogleg on a straight, unobstructed crossing.
                let delta = goal - start;
                let mid = (min + max) * 0.5;
                let t = ((mid - start).dot(delta) / delta.length_squared().max(1.)).clamp(0., 1.);
                let via = gate.clamp(start + delta * t);
                *visited = true;
                queue.push_back((j, first.or(Some(via))));
            }
        }
        // A display can be disconnected, or share only one pixel.
        // Never place the sprite in the gap between those surfaces.
        self.local(start).inset(lo, hi).clamp(goal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Pet;

    const SIDE: [DisplayRect; 2] = [
        DisplayRect {
            left: -820.,
            top: 0.,
            right: 0.,
            bottom: 640.,
        },
        DisplayRect {
            left: 0.,
            top: 290.,
            right: 920.,
            bottom: 920.,
        },
    ];
    const STACK: [DisplayRect; 2] = [
        DisplayRect {
            left: -510.,
            top: -690.,
            right: 530.,
            bottom: 0.,
        },
        DisplayRect {
            left: -300.,
            top: 0.,
            right: 800.,
            bottom: 700.,
        },
    ];
    fn frame(screens: &[DisplayRect], p: Vec2, down: bool) -> Input {
        let s = screens
            .iter()
            .find(|s| p.x >= s.left && p.x < s.right && p.y >= s.top && p.y < s.bottom)
            .unwrap();
        Input {
            x: p.x,
            y: p.y,
            left: p.x - s.left,
            top: p.y - s.top,
            right: s.right - p.x,
            bottom: s.bottom - p.y,
            points: 112.,
            scale: 1.,
            paint: 1,
            dt: 1. / 60.,
            buttons: u8::from(down),
            ..Default::default()
        }
    }
    fn setup(screens: &[DisplayRect], cat: Vec2, ball: Vec2, follow: bool) -> Pet {
        let mut pet = Pet::new();
        let s = &mut pet.scene.motion.settings;
        s.follow_enabled = follow;
        s.toys_enabled = true;
        s.toy_count = 1;
        s.toy_tease = false;
        s.toy_autoplay = false;
        s.toy_random = false;
        s.toy_fetch = true;
        s.toy_interest = 100.;
        s.toy_delivery = 100.;
        s.toy_watch_s = 0.18;
        s.dash = false;
        s.portal = false;
        s.run = true;
        pet.displays.update(screens.iter().copied());
        pet.sync_tracking();
        pet.sample(frame(screens, cat, false));
        pet.toys.balls[0].pos = ball;
        pet
    }

    #[test]
    fn dragging_over_a_monitor_seam_keeps_the_grip_and_releasing_leaves_the_toy_there() {
        for follow in [false, true] {
            for (screens, start, end) in [
                (SIDE, vec2(-450., 455.), vec2(398., 455.)),
                (STACK, vec2(159., 360.), vec2(159., -465.)),
            ] {
                let mut pet = setup(&screens, start - vec2(170., 12.), start, follow);
                let offset = vec2(3., 2.);
                for tick in 0..115 {
                    let ball = start.lerp(end, (tick as f32 / 100.).min(1.));
                    let mut input = frame(&screens, ball + offset, true);
                    if tick >= 55 {
                        input.scale = 2.;
                    }
                    pet.sample(input);
                    assert_eq!(pet.play_dpi(96, 192), 96);
                    let held = pet.toys.held().expect("lost grip at seam").0;
                    assert!((held - ball).length() < 0.05, "{tick}: {held:?} {ball:?}");
                }
                pet.sample(frame(&screens, end + offset, false));
                assert!(pet.toys.held().is_none() && !pet.toys.fetching);
                assert!((pet.toys.balls[0].pos - end).length() < 0.05);
                assert_eq!(pet.play_dpi(96, 192), 192);
            }
        }
    }

    #[test]
    fn repeated_crossings_keep_the_other_toy_at_its_world_position() {
        let start = vec2(-428., 468.);
        let other = vec2(608., 520.);
        let mut p = setup(&SIDE, vec2(-648., 328.), start, false);
        p.scene.motion.settings.toy_count = 2;
        p.sample(frame(&SIDE, start, false));
        p.toys.balls[1].pos = other;
        for tick in 0..401 {
            let cursor = vec2(
                start.x + 860. * (1. - (tick as f32 * 0.0628).cos()) * 0.5,
                468.,
            );
            let mut i = frame(&SIDE, cursor, true);
            i.scale = if cursor.x > 0. { 1.5 } else { 1. };
            p.sample(i);
            assert_eq!(p.play_dpi(144, 96), 144);
            assert!((p.toys.held().unwrap().0 - cursor).length() < 0.01);
            assert_eq!(p.toys.balls[1].pos, other);
        }
        p.sample(frame(&SIDE, start, false));
        p.scene.motion.settings.toy_fetch = false;
        p.displays.update([SIDE[0]]);
        p.sample(frame(&SIDE, start, false));
        assert_eq!(p.toys.balls.len(), 2);
        assert!(p.toys.balls[1].pos.x < 0.);
        assert!((p.toys.balls[1].pos.y - other.y).abs() < 0.01);
    }

    #[test]
    fn a_throw_rolls_across_the_seam_and_is_retrieved_on_both_axes() {
        for (screens, start, dir) in [
            (SIDE, vec2(-196., 457.), vec2(1., 0.)),
            (STACK, vec2(68., -196.), vec2(0., 1.)),
        ] {
            let mut pet = setup(&screens, start - dir * 190., start, false);
            for tick in 0..11 {
                pet.sample(frame(&screens, start + dir * (tick as f32 * 12.), true));
            }
            let hand = start + dir * 120.;
            let mut carried = false;
            let mut reached = false;
            for tick in 0..1000 {
                let prev = pet.last_ground.unwrap();
                pet.sample(frame(&screens, hand, false));
                let ground = pet.last_ground.unwrap();
                assert!((ground - prev).length() < 8., "{tick}: {ground:?}");
                assert_eq!(pet.toys.balls.len(), 1);
                reached |= ground.dot(dir) > 45.;
                carried |= pet.toys.phase == Phase::Carry && pet.toys.balls[0].pos.dot(dir) > 40.;
                if pet.toys.phase == Phase::Offer {
                    break;
                }
            }
            assert!(reached && carried);
            assert_eq!(pet.toys.phase, Phase::Offer);
            assert!((hand - pet.toys.balls[0].pos).length() < 40.);
        }
    }

    #[test]
    fn a_real_outer_edge_bounces_but_an_offset_join_is_open() {
        for (y, passed) in [(100., false), (297., false), (410., true)] {
            let mut p = setup(&SIDE, vec2(-500., 250.), vec2(-51., y), false);
            p.toys.balls[0].velocity = vec2(850., 0.);
            for _ in 0..15 {
                p.sample(frame(&SIDE, vec2(-500., 250.), false));
            }
            let b = &p.toys.balls[0];
            assert_eq!(b.pos.x > 0., passed, "{y}: {:?}", b.pos);
            assert_eq!(b.velocity.x > 0., passed);
        }
    }

    #[test]
    fn a_delivery_rounds_the_inside_corner_without_putting_anyone_in_a_gap() {
        let hand = vec2(-360., 119.);
        let mut pet = setup(&SIDE, hand, vec2(425., 390.), false);
        pet.scene.motion.settings.toy_autoplay = true;
        pet.toys.age = 80.;
        let mut on_right = false;
        for tick in 0..1500 {
            let previous = pet.last_ground.unwrap();
            let ball = pet.toys.balls[0].pos;
            pet.sample(frame(&SIDE, hand, false));
            let next = pet.toys.balls[0].pos;
            let cat = pet.last_ground.unwrap();
            let board = Board::desktop(frame(&SIDE, hand, false), pet.displays.play_areas());
            assert!(board.inside(cat) && board.inside(next));
            assert!(
                (previous - cat).length() < 8. && (ball - next).length() < 8.,
                "jump at {tick} {cat:?} {next:?}"
            );
            on_right |= cat.x > 250.;
            if pet.toys.phase == Phase::Offer {
                break;
            }
        }
        assert!(on_right);
        assert_eq!(
            pet.toys.phase,
            Phase::Offer,
            "{:?} {:?}",
            pet.last_ground,
            pet.toys.balls[0].pos
        );
        assert!((hand - pet.toys.balls[0].pos).length() < 40.);
    }
}
