// SPDX-License-Identifier: AGPL-3.0-only
//! Each monitor owns one local rectangle. Join covered strips before
//! computing where the whole sprite fits. A desktop bounding box includes
//! holes on offset displays and cannot serve as a walkable surface.
use super::{
    Input,
    layout::{DisplayRect, Layout},
    portal::Portal,
};
use crate::{
    motion::{GROUND_Y, wrap},
    pose::{Vec2, vec2},
    settings::Settings,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Fence {
    #[serde(default)]
    pub id: u32,
    // Native [left,top,width,height], relative to the virtual desktop
    // for screen, and to the monitor's own top left for area.
    pub screen: [f32; 4],
    pub area: [f32; 4],
}

impl Fence {
    pub(crate) fn valid(&self) -> bool {
        let [_, _, w, h] = self.screen;
        let [x, y, rw, rh] = self.area;
        self.screen
            .iter()
            .chain(&self.area)
            .all(|v| v.is_finite() && v.abs() <= 1_000_000.)
            && rw >= 96.
            && rh >= 96.
            && x >= 0.
            && y >= 0.
            && x + rw <= w
            && y + rh <= h
    }

    fn project(self, r: DisplayRect) -> DisplayRect {
        let [_, _, w, h] = self.screen;
        let [x, y, width, height] = self.area;
        // Use the actual monitor edge for shared boundaries at fractional DPI.
        let axis = |v: f32, length: f32, span: f32, lo: f32, hi: f32| {
            let map = |value: f32| {
                if value == span {
                    hi
                } else {
                    lo + ((hi - lo) as f64 * value as f64 / span as f64) as f32
                }
            };
            // After a large resolution reduction the renderer still needs
            // its minimum 16-point canvas plus the normal edge margin.
            let min = 20_f32.min(hi - lo);
            let start = map(v).min(hi - min);
            (start, map(v + length).max(start + min).min(hi))
        };
        let (left, right) = axis(x, width, w, r.left, r.right);
        let (top, bottom) = axis(y, height, h, r.top, r.bottom);
        DisplayRect {
            left,
            top,
            right,
            bottom,
        }
    }
}

impl DisplayRect {
    fn fits(self, n: f32) -> bool {
        self.right - self.left >= n && self.bottom - self.top >= n
    }
    fn contains_point(self, p: Vec2) -> bool {
        self.left <= p.x && p.x <= self.right && self.top <= p.y && p.y <= self.bottom
    }
    fn overlaps(self, b: Self, n: f32) -> bool {
        self.right.min(b.right) - self.left.max(b.left) >= n
            && self.bottom.min(b.bottom) - self.top.max(b.top) >= n
    }
    fn limit(self, origin: Vec2, n: f32) -> Vec2 {
        let axis = |v: f32, a: f32, b: f32| {
            if b - a < n {
                (a + b - n) * 0.5
            } else {
                v.clamp(a, b - n)
            }
        };
        vec2(
            axis(origin.x, self.left, self.right),
            axis(origin.y, self.top, self.bottom),
        )
    }
}

struct Crossing {
    portal: Portal,
    destination: Vec2,
    time: f32,
    heading: f32,
    bearing: f32,
}

#[derive(Default)]
pub(super) struct Enclosure {
    saved: Vec<Fence>,
    revision: u64,
    all: Vec<DisplayRect>,
    active: Vec<DisplayRect>,
    size: f32,
    cap: Option<f32>,
    changed: bool,
    crossing: Option<Crossing>,
}

impl Enclosure {
    pub fn sync(&mut self, layout: &Layout, s: &Settings, fallback: Option<Input>) {
        let saved = if s.fence_enabled && !s.follow_enabled {
            s.activity_fence.as_slice()
        } else {
            &[]
        };
        if self.saved == saved && (saved.is_empty() || layout.revision == self.revision) {
            return;
        }
        if !saved.is_empty() && layout.screens.is_empty() && fallback.is_none() {
            return;
        }
        self.revision = layout.revision;
        self.saved.clear();
        self.saved.extend_from_slice(saved);
        let scale = layout.native_scale.max(1.);
        let mut next = Vec::new();
        for &(key, r) in &layout.screens {
            let selected = saved.iter().find(|a| key != 0 && a.id == key).or_else(|| {
                saved.iter().find(|a| {
                    (key == 0 || a.id == 0)
                        && (r.left * scale - a.screen[0]).abs() < 0.5
                        && (r.top * scale - a.screen[1]).abs() < 0.5
                })
            });
            if let Some(area) = selected.filter(|a| a.valid()) {
                next.push(area.project(r));
            }
        }
        // If all selected screens are unplugged, temporarily project the
        // first range on the main screen. Never move an unplugged range
        // over another selection or write the fallback back to settings.
        if next.is_empty()
            && let Some(saved) = saved.iter().find(|a| a.valid())
        {
            let screen = layout.screens.first().map(|s| s.1).or_else(|| {
                fallback.map(|i| DisplayRect {
                    left: i.x - i.left,
                    top: i.y - i.top,
                    right: i.x + i.right,
                    bottom: i.y + i.bottom,
                })
            });
            if let Some(r) = screen {
                next.push(saved.project(r));
            }
        }
        // Size against the actual selections, never a narrow seam created
        // by joining them. Recompute only on layout or settings changes.
        self.cap = next
            .iter()
            .map(|r| {
                ((r.right - r.left).min(r.bottom - r.top) - 4.)
                    .floor()
                    .max(16.)
            })
            .reduce(f32::min);
        Layout::join_regions(&mut next);
        if self.all != next {
            self.all = next;
            self.active.clear();
            self.crossing = None;
            self.changed = true;
        }
    }
    pub fn changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    pub fn canvas(&self, desired: f32) -> f32 {
        desired.min(self.cap.unwrap_or(desired))
    }
    pub fn areas(&self) -> &[DisplayRect] {
        &self.active
    }
    pub fn enabled(&self) -> bool {
        !self.all.is_empty()
    }
    pub fn has_other(&self) -> bool {
        self.all
            .iter()
            .any(|r| r.fits(self.size) && !self.active.contains(r))
    }
    pub fn remote(&self, p: Vec2) -> bool {
        self.all
            .iter()
            .any(|r| r.fits(self.size) && r.contains_point(p))
            && !self.active.iter().any(|r| r.contains_point(p))
    }
    pub fn elsewhere(&self, draw: f32) -> Option<Vec2> {
        let candidates = || {
            self.all
                .iter()
                .filter(|r| r.fits(self.size) && !self.active.contains(r))
        };
        let index = (draw * candidates().count() as f32) as usize;
        candidates()
            .nth(index)
            .map(|r| vec2((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5))
    }

    // Only a pickup or an actual portal exit can select a disconnected
    // component. Ordinary steps, leaps and observation stay on this one.
    pub fn select(&mut self, origin: Vec2, n: f32) {
        if self.all.is_empty() {
            return;
        }
        if self.size == n && self.active.iter().any(|r| r.limit(origin, n) == origin) {
            return;
        }
        let cost = |r: &DisplayRect| (r.limit(origin, n) - origin).length_squared();
        let seed = self
            .all
            .iter()
            .filter(|r| r.fits(n))
            .min_by(|a, b| cost(a).total_cmp(&cost(b)))
            .unwrap_or(&self.all[0]);
        if self.size == n && self.active.contains(seed) {
            return;
        }
        self.size = n;
        self.active.clear();
        self.active.push(*seed);
        let mut i = 0;
        while i < self.active.len() {
            for &other in &self.all {
                if self.active[i].overlaps(other, n) && !self.active.contains(&other) {
                    self.active.push(other);
                }
            }
            i += 1;
        }
    }
    pub fn limit(&self, p: Vec2, n: f32) -> Vec2 {
        Self::closest(&self.active, p, n)
    }
    pub fn limit_entry(&self, p: Vec2, n: f32) -> Vec2 {
        Self::closest(&self.all, p, n)
    }
    fn closest(areas: &[DisplayRect], p: Vec2, n: f32) -> Vec2 {
        areas
            .iter()
            .filter(|r| r.fits(n))
            .map(|r| r.limit(p, n))
            .min_by(|a, b| {
                (*a - p)
                    .length_squared()
                    .total_cmp(&(*b - p).length_squared())
            })
            .unwrap_or(p)
    }

    pub fn start(&mut self, from: Vec2, mark: Vec2, yaw: f32) {
        if self.crossing.is_some() || !self.remote(mark) {
            return;
        }
        let foot = vec2(95., 126.) * (self.size / 190.);
        let Some(region) = self
            .all
            .iter()
            .find(|r| r.fits(self.size) && r.contains_point(mark))
        else {
            return;
        };
        let offset = (from - mark).normalize_or_zero() * self.size * 0.62;
        let destination = region.limit(mark + offset - foot, self.size) + foot;
        let delta = destination - from;
        let bearing = delta.x.atan2(delta.y / GROUND_Y);
        self.crossing = Some(Crossing {
            portal: Portal::for_toy(from, destination),
            destination,
            time: -0.10,
            heading: yaw,
            bearing,
        });
    }
    pub fn destination(&self) -> Option<Vec2> {
        self.crossing.as_ref().map(|c| c.destination)
    }

    pub fn traveling(&self) -> bool {
        self.crossing.is_some()
    }
    pub fn yaw(&self) -> Option<f32> {
        self.crossing.as_ref().map(|c| c.heading)
    }
    pub fn portal(&self) -> Option<&Portal> {
        self.crossing
            .as_ref()
            .filter(|c| c.time >= 0.)
            .map(|c| &c.portal)
    }
    pub fn portal_mut(&mut self) -> Option<&mut Portal> {
        self.crossing
            .as_mut()
            .filter(|c| c.time >= 0.)
            .map(|c| &mut c.portal)
    }
    pub fn cancel(&mut self) {
        self.crossing = None;
    }
    pub fn step(&mut self, from: Vec2, i: Input) -> Option<Vec2> {
        let c = self.crossing.as_mut()?;
        let dt = i.dt.clamp(0.0001, 0.1);
        let turn = wrap(c.bearing - c.heading);
        c.heading = wrap(c.heading + turn.clamp(-5. * dt, 5. * dt));
        if turn.abs() > 0.15 {
            return Some(from);
        }
        c.time += dt;
        if c.time < 0. {
            return Some(from);
        }
        if let Some(ground) = c.portal.toy_step(c.time, c.destination, i.points) {
            return Some(ground);
        }
        let to = c.destination;
        self.crossing = None;
        Some(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Pet;

    const MONITOR: DisplayRect = DisplayRect {
        left: 0.,
        top: 0.,
        right: 1200.,
        bottom: 800.,
    };

    fn configured() -> Settings {
        Settings {
            follow_enabled: false,
            fence_enabled: true,
            activity_fence: vec![Fence {
                id: 0,
                screen: [0., 0., 1200., 800.],
                area: [140., 200., 460., 350.],
            }],
            ..Settings::desktop()
        }
    }

    #[test]
    fn fence_is_opt_in_and_invalid_geometry_cannot_trap_a_cat() {
        let mut s = configured();
        let roundtrip: Settings =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(roundtrip.validated().activity_fence, s.activity_fence);
        for area in [
            [0., 0., 0., 100.],
            [19., -2., 100., 100.],
            [1180., 20., 120., 120.],
            [f32::NAN, 0., 100., 100.],
        ] {
            s.activity_fence[0].area = area;
            let safe = s.clone().validated();
            assert!(!safe.fence_enabled && safe.activity_fence.is_empty());
        }
        assert!(!Settings::desktop().fence_enabled);
    }

    #[test]
    fn fence_matches_one_native_screen_before_merging_and_survives_unplugging() {
        let mut screens = Layout::default();
        let west = DisplayRect {
            left: -1200.,
            right: 0.,
            ..MONITOR
        };
        screens.update([MONITOR, west]);
        screens.native_scale = 1.5;
        let mut s = configured();
        s.activity_fence = vec![Fence {
            id: 0,
            screen: [-1800., 0., 1800., 1200.],
            area: [150., 180., 900., 450.],
        }];
        let first = |l: &Layout, c: &Settings| {
            let mut f = Enclosure::default();
            f.sync(l, c, None);
            f.all.first().copied()
        };
        let zone = DisplayRect {
            left: -1100.,
            top: 120.,
            right: -500.,
            bottom: 420.,
        };
        assert_eq!(first(&screens, &s), Some(zone));
        screens.update([MONITOR]);
        assert_eq!(
            first(&screens, &s),
            Some(DisplayRect {
                left: 100.,
                right: 700.,
                ..zone
            })
        );
        screens.update([west, MONITOR]);
        assert_eq!(first(&screens, &s), Some(zone));
        s.follow_enabled = true;
        assert!(first(&screens, &s).is_none());
    }

    #[test]
    fn joined_strips_allow_a_step_across_but_never_into_a_missing_corner() {
        let mut layout = Layout::default();
        let right = DisplayRect {
            left: 1200.,
            top: 300.,
            right: 2400.,
            bottom: 1100.,
        };
        layout.update_named([(1, MONITOR), (2, right)]);
        let mut cfg = configured();
        cfg.activity_fence = vec![
            Fence {
                id: 1,
                screen: [0., 0., 1200., 800.],
                area: [600., 50., 600., 700.],
            },
            Fence {
                id: 2,
                screen: [1200., 300., 1200., 800.],
                area: [0., 0., 400., 700.],
            },
        ];
        let mut f = Enclosure::default();
        f.sync(&layout, &cfg, None);
        f.select(vec2(660., 270.), 112.);
        assert!(!f.has_other());
        for x in 900..1420 {
            let p = vec2(x as f32, 465.);
            assert_eq!(f.limit(p, 112.), p);
        }
        let gap = vec2(1210., 140.);
        assert_ne!(f.limit(gap, 112.), gap);
        cfg.activity_fence[0].area[3] = 300.;
        f.sync(&layout, &cfg, None);
        f.select(vec2(855., 170.), 112.);
        assert!(f.has_other());
        assert!(f.limit(vec2(1370., 510.), 112.).x <= 1088.);
        f.select(vec2(1370., 510.), 112.);
        assert!(f.limit(vec2(855., 170.), 112.).x >= 1200.);
        layout.update_named([(2, MONITOR)]);
        f.sync(&layout, &cfg, None);
        f.select(vec2(150., 200.), 112.);
        assert_eq!(
            f.areas(),
            &[DisplayRect {
                left: 0.,
                top: 0.,
                right: 400.,
                bottom: 700.
            }]
        );
    }

    #[test]
    fn a_remote_point_of_interest_only_connects_through_an_enabled_portal() {
        for portal in [false, true] {
            let mut pet = Pet::new();
            pet.displays.update_named([
                (1, MONITOR),
                (
                    2,
                    DisplayRect {
                        left: 1200.,
                        right: 2400.,
                        ..MONITOR
                    },
                ),
            ]);
            let mut cfg = Settings {
                portal,
                roam_enabled: true,
                roam_interest: 2,
                roam_interval: 1.,
                sleep: false,
                idle_fx: false,
                toys_enabled: false,
                ..configured()
            };
            cfg.activity_fence[0].id = 1;
            cfg.activity_fence.push(Fence {
                id: 2,
                screen: [1200., 0., 1200., 800.],
                area: [400., 120., 420., 500.],
            });
            pet.scene.motion.settings = cfg;
            pet.sync_tracking();
            let i = Input {
                paint: 1,
                dt: 1. / 60.,
                points: 100.,
                scale: 1.,
                x: 300.,
                y: 410.,
                left: 300.,
                right: 900.,
                top: 410.,
                bottom: 390.,
                ..Default::default()
            };
            pet.sample(i);
            let mut through = false;
            for _ in 0..215 {
                let f = pet.sample(Input {
                    x: 1850.,
                    left: 650.,
                    right: 550.,
                    ..i
                });
                let x = f.x + 1850.;
                assert!(
                    (139.99..=500.01).contains(&x) || (1599.99..=1920.01).contains(&x),
                    "{x}"
                );
                if let Some((entry, _)) = pet.portal_layer() {
                    assert!((139.99..=500.01).contains(&(1850. + entry.x)));
                    assert!(x >= 1599.);
                    through = true;
                }
                if !pet.fence.traveling() && through {
                    break;
                }
            }
            assert_eq!(through, portal);
            assert_eq!(pet.last_ground.unwrap().x > 1500., portal);
        }
    }

    #[test]
    fn a_narrow_fence_fits_even_a_large_skin_without_overwriting_its_size() {
        let mut pet = Pet::new();
        pet.displays.update([MONITOR]);
        let mut s = configured();
        s.activity_fence[0].area = [0., 0., 96., 120.];
        s.choose_size(224);
        pet.scene.motion.settings = s;
        assert_eq!(pet.canvas_points(800., 0.04), 92);
        pet.scene.motion.settings.fence_enabled = false;
        assert_eq!(pet.canvas_points(800., 0.04), 224);
    }

    #[test]
    fn roam_stays_inside_and_resume_walks_from_the_visible_position() {
        let mut pet = Pet::new();
        pet.displays.update([MONITOR]);
        pet.scene.motion.settings = Settings {
            roam_enabled: true,
            roam_interval: 1.,
            roam_interest: 1,
            idle_fx: false,
            sleep: false,
            toys_enabled: false,
            follow_speed: 0.6,
            ..configured()
        };
        pet.sync_tracking();
        let i = Input {
            paint: 1,
            dt: 1. / 30.,
            points: 98.,
            scale: 1.,
            x: 1120.,
            y: 760.,
            left: 1120.,
            right: 80.,
            top: 760.,
            bottom: 40.,
            ..Default::default()
        };
        let mut moved = false;
        for _ in 0..270 {
            let f = pet.sample(i);
            let origin = vec2(i.x + f.x, i.y + f.y);
            assert!(
                f.pixels > 0
                    && origin.x >= 139.99
                    && origin.y >= 199.99
                    && origin.x + i.points <= 600.01
                    && origin.y + i.points <= 550.01,
                "{origin:?}"
            );
            moved |= pet.roam.active();
        }
        assert!(moved);
        let before = pet.last_ground.unwrap();
        pet.scene.motion.settings.follow_enabled = true;
        pet.sample(i);
        assert!((pet.last_ground.unwrap() - before).length() < i.points);
        for _ in 0..90 {
            pet.sample(i);
        }
        assert!(pet.last_ground.unwrap().x > 900.);
        pet.scene.motion.settings.follow_enabled = false;
        pet.sample(i);
        assert!(pet.last_ground.unwrap().x < 600.);
    }
}
