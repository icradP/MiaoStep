// SPDX-License-Identifier: AGPL-3.0-only
//! Refresh rate and native drag feedback belong to the active monitor.
//! The shared desktop controller receives the entire display layout.
use super::*;

pub(super) unsafe extern "system" fn collect(
    m: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: LPARAM,
) -> i32 {
    // EnumDisplayMonitors calls synchronously with the list owned by desktop().
    unsafe { &mut *(data as *mut Vec<HMONITOR>) }.push(m);
    1
}

impl Displays {
    pub(super) fn desktop(
        &mut self,
        monitor: HMONITOR,
        now: Instant,
    ) -> Result<(Display, bool), String> {
        // Cache the neighbors before the *first* crossing. A lazy lookup
        // only after crossing would still pin the cat at the old edge.
        let refresh = !self
            .0
            .iter()
            .any(|d| d.monitor == monitor && d.expires > now);
        if refresh {
            let mut monitors = Vec::<HMONITOR>::new();
            unsafe {
                EnumDisplayMonitors(
                    null_mut(),
                    null(),
                    Some(collect),
                    (&raw mut monitors) as LPARAM,
                );
            }
            self.0.clear();
            for m in monitors {
                // A disconnected neighbor must not disable the current display.
                let _ = self.get(m, now);
            }
        }
        let active = *self.get(monitor, now)?;
        Ok((active, refresh))
    }

    pub(super) fn sync_desktop(&self, engine: &mut crate::desktop::Pet, dpi: usize) {
        let scale = dpi as f32 / 96.;
        engine.displays.native_scale = scale;
        engine.displays.update_named(self.0.iter().map(|d| {
            (
                fence::monitor_id(d.monitor),
                crate::desktop::layout::DisplayRect {
                    left: d.rect.left as f32 / scale,
                    top: d.rect.top as f32 / scale,
                    right: d.rect.right as f32 / scale,
                    bottom: d.rect.bottom as f32 / scale,
                },
            )
        }));
    }

    // Keep native OLE badge measurements on their original DPI. These
    // bounds no longer limit the position of the animated pet.
    pub(super) fn connected(&self, active: Display, pt: POINT, points: usize) -> Screen {
        let mut screen = active.screen(points);
        for other in &self.0 {
            if other.dpi == active.dpi {
                screen.extend(other.rect, pt);
            }
        }
        screen
    }
}

impl Screen {
    #[cfg(test)]
    pub(super) fn contains(&self, pt: POINT) -> bool {
        let r = self.rect;
        pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom
    }

    fn extend(&mut self, next: RECT, pt: POINT) {
        // Join only the strip covered by BOTH displays along the seam.
        // A virtual-desktop bounding box would include the holes in an L.
        let strip = |a: RECT, b: RECT, x: i32, y: i32| {
            let distance = if a.left == b.right {
                x - a.left
            } else if a.right == b.left {
                a.right - 1 - x
            } else {
                return None;
            };
            let top = a.top.max(b.top);
            let bottom = a.bottom.min(b.bottom);
            if bottom - top < self.n as i32 + 16
                || (a.top != b.top && y - top < distance)
                || (a.bottom != b.bottom && bottom - 1 - y < distance)
            {
                return None;
            }
            Some(RECT {
                left: a.left.min(b.left),
                right: a.right.max(b.right),
                top,
                bottom,
            })
        };
        let transpose = |r: RECT| RECT {
            left: r.top,
            top: r.left,
            right: r.bottom,
            bottom: r.right,
        };
        if let Some(rect) = strip(self.rect, next, pt.x, pt.y)
            .or_else(|| strip(transpose(self.rect), transpose(next), pt.y, pt.x).map(transpose))
        {
            self.rect = rect;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(left: i32, top: i32, dpi: usize) -> Display {
        Display {
            monitor: null_mut(),
            expires: Instant::now(),
            rect: RECT {
                left,
                top,
                right: left + 1920,
                bottom: top + 1080,
            },
            dpi,
            interval: frame_period(60),
        }
    }

    fn sample(place: &mut Placement, screen: &Screen, pt: POINT, text: bool, hz: i32) -> POINT {
        place.protect(pt);
        let at = place.at(
            screen,
            pt,
            (76, 100),
            Bounds {
                left: 20,
                right: 130,
                top: 25,
                bottom: 123,
            },
            text,
            1. / hz as f32,
        );
        let r = screen.rect;
        assert!(at.x + 20 >= r.left + 4 && at.x + 130 <= r.right - 4);
        assert!(at.y + 25 >= r.top + 4 && at.y + 123 <= r.bottom - 4);
        if text {
            assert!(
                at.y + 25 >= pt.y + 36
                    || at.y + 123 <= pt.y - 18
                    || at.x + 20 >= pt.x + 18
                    || at.x + 130 <= pt.x - 18
            );
        }
        at
    }

    #[test]
    fn each_monitor_scales_the_logical_canvas_only_once() {
        for dpi in [96, 120, 144, 192, 288, 384] {
            let mut monitor = display(0, 0, dpi);
            monitor.rect.bottom = 1080 * dpi as i32 / 96;
            monitor.rect.right = 1920 * dpi as i32 / 96;
            assert_eq!(monitor.short_edge(), 1080.);
            assert_eq!(monitor.screen(256).n, 256 * dpi / 96);
            assert_eq!(monitor.screen(48).n, 48 * dpi / 96);
        }
    }

    #[test]
    fn upward_selection_keeps_a_continuous_detour_when_the_top_leg_is_clipped() {
        let screen = display(0, 0, 96).screen(152);
        for hz in [30, 60, 120, 144] {
            for speed in [1, 2, 4, 8] {
                let mut place = Placement::default();
                let mut last = None::<POINT>;
                for y in (0..=189).rev().step_by(speed) {
                    let pt = POINT { x: 525, y };
                    let at = sample(&mut place, &screen, pt, true, hz);
                    if let Some(old) = last {
                        let step = ((at.x - old.x) as f32).hypot((at.y - old.y) as f32);
                        assert!(
                            step <= 1700. / hz as f32 + speed as f32,
                            "{hz} Hz speed {speed}, y={y}, step={step}"
                        );
                    }
                    last = Some(at);
                }
            }
        }
    }

    #[test]
    fn touching_monitors_share_the_seam_but_keep_outer_edges() {
        let main = display(0, 0, 96);
        for horizontal in [true, false] {
            let other = if horizontal {
                display(-1920, 0, 96)
            } else {
                display(0, -1080, 96)
            };
            let screens = Displays(vec![main, other]);
            for text in [false, true] {
                let mut place = Placement::default();
                let mut previous = None::<(POINT, POINT)>;
                for p in [-2, -1, 0, 1, 0, -1] {
                    let pt = if horizontal {
                        POINT { x: p, y: 600 }
                    } else {
                        POINT { x: 600, y: p }
                    };
                    let active = if p < 0 { other } else { main };
                    let screen = screens.connected(active, pt, 152);
                    assert_eq!(screen.edges(pt), (0., 0.));
                    let at = sample(&mut place, &screen, pt, text, 60);
                    if let Some((old_pt, old_at)) = previous {
                        assert!(screen.contains(old_pt));
                        assert_eq!(
                            (at.x - old_at.x, at.y - old_at.y),
                            (pt.x - old_pt.x, pt.y - old_pt.y)
                        );
                    }
                    previous = Some((pt, at));
                }
                let pt = POINT {
                    x: other.rect.left,
                    y: other.rect.top,
                };
                let screen = screens.connected(other, pt, 152);
                assert_eq!(screen.edges(pt), (-1., -1.));
                sample(&mut place, &screen, pt, text, 60);
            }
        }
    }

    #[test]
    fn partially_aligned_screens_never_admit_a_gap_or_a_different_dpi() {
        let main = display(0, 0, 96);
        let left = display(-1920, 300, 96);
        let screens = Displays(vec![main, left]);
        let pt = POINT { x: 0, y: 560 };
        let shared = screens.connected(main, pt, 152);
        assert!(shared.contains(POINT { x: -1, y: 560 }));
        assert_eq!((shared.rect.top, shared.rect.bottom), (300, 1080));
        let hole = POINT { x: 0, y: 200 };
        assert_eq!(screens.connected(main, hole, 152).rect.left, 0);
        for neighbor in [display(-1921, 0, 96), display(-1920, 0, 144)] {
            let monitors = Displays(vec![main, neighbor]);
            assert_eq!(monitors.connected(main, pt, 152).rect.left, 0);
        }
    }
}
