// SPDX-License-Identifier: AGPL-3.0-only
//! Render real scenes and inspect private HCURSORs. This module never installs
//! a cursor, changes the pointer position or creates an on-screen window.
use super::*;

mod handoff;
mod renewal;

const DT: f32 = 1. / 60.;

fn verify_handle(cursor: HCURSOR, edge: usize, hot: (u32, u32)) {
    let mut info = ICONINFO::default();
    let mut bmp = BITMAP::default();
    // Release all private handles before making assertions, even on failure.
    let (got, destroyed, bytes, color, mask) = unsafe {
        let got = GetIconInfo(cursor, &mut info);
        let destroyed = DestroyCursor(cursor);
        let bytes = GetObjectW(
            info.hbmColor,
            size_of::<BITMAP>() as i32,
            (&raw mut bmp).cast(),
        );
        let color = DeleteObject(info.hbmColor);
        let mask = DeleteObject(info.hbmMask);
        (got, destroyed, bytes, color, mask)
    };
    assert!(got != 0 && destroyed != 0 && color != 0 && mask != 0);
    assert_eq!(bytes, size_of::<BITMAP>() as i32);
    assert_eq!(info.fIcon, 0);
    assert_eq!((info.xHotspot, info.yHotspot), hot);
    assert!(hot.0 < edge as u32 && hot.1 < edge as u32);
    assert_eq!((bmp.bmWidth, bmp.bmHeight), (edge as i32, edge as i32));
    assert_eq!(bmp.bmBitsPixel, 32);
}

struct Replay {
    scene: Scene,
    screen: Screen,
    side: usize,
    last: Option<POINT>,
    placement: Placement,
    cursors: CursorFrames,
}

struct Sample {
    bounds: RECT,
    pet: Vec<u32>,
    combined: bool,
}

impl Replay {
    fn new(cat: usize, size: usize, dpi: usize, origin: (i32, i32)) -> Self {
        let display = Display {
            monitor: null_mut(),
            expires: Instant::now(),
            interval: frame_period(60),
            dpi,
            rect: RECT {
                left: origin.0,
                top: origin.1,
                right: origin.0 + 1920,
                bottom: origin.1 + 1080,
            },
        };
        let mut scene = Scene::new();
        // Release test binaries live under target/release/deps. Explicitly
        // load the bundled skins rather than accepting the fallback cat.
        scene.cats = [
            include_str!("../../cats/01-Black.json"),
            include_str!("../../cats/02-Columbia.json"),
            include_str!("../../cats/03-Sesame.json"),
        ]
        .map(|s| crate::cat::parse(s).unwrap())
        .into();
        scene.select(cat);
        scene.motion.set_dpi(dpi);
        assert_eq!(scene.current(), cat);
        Self {
            scene,
            screen: display.screen(size),
            side: marker_side(dpi),
            last: None,
            placement: Placement::default(),
            cursors: CursorFrames::default(),
        }
    }

    fn advance(
        &mut self,
        pt: POINT,
        id: Option<u32>,
        buttons: u8,
        wheel: i32,
    ) -> (Vec<u32>, RECT, (i32, i32)) {
        let n = self.screen.n;
        let old = self.last.replace(pt).unwrap_or(pt);
        let (ex, ey) = self
            .screen
            .edges_in(pt, self.scene.motion.settings.edge_range);
        self.scene.context(
            id == Some(OCR_IBEAM),
            matches!(id, Some(OCR_WAIT | OCR_APPSTARTING)),
            0,
            ex,
            ey,
        );
        self.scene.pointer_role(id);
        let mut pet = self.scene.body_frame(
            DT,
            (pt.x - old.x) as f32,
            (pt.y - old.y) as f32,
            buttons,
            wheel,
            n,
        );
        let at = self.scene.place(
            &mut self.placement,
            &self.screen,
            &mut pet,
            Pointer {
                pt,
                role: id,
                avoid: self.scene.motion.needs_clearance(),
            },
            DT,
        );
        let body = Bounds::measure(&pet, n);
        let bounds = RECT {
            left: at.x + body.left,
            right: at.x + body.right,
            top: at.y + body.top,
            bottom: at.y + body.bottom,
        };
        let r = self.screen.rect;
        assert!(bounds.left >= r.left && bounds.right <= r.right);
        assert!(bounds.top >= r.top && bounds.bottom <= r.bottom);
        (pet, bounds, (at.x - pt.x, at.y - pt.y))
    }

    fn frame(&mut self, pt: POINT, id: u32, buttons: u8, wheel: i32) -> Sample {
        let (pet, bounds, offset) = self.advance(pt, Some(id), buttons, wheel);
        let n = self.screen.n;
        let side = self.side;
        let mark = glyph::pixels(side, id, "ring");
        let composed = composite::compose(&pet, n, offset, &mark, side);
        let half = (side / 2) as i32;
        let g = Bounds::measure(&mark, side);
        let width = bounds.right.max(pt.x + g.right - half) - bounds.left.min(pt.x + g.left - half);
        let height =
            bounds.bottom.max(pt.y + g.bottom - half) - bounds.top.min(pt.y + g.top - half);
        let span = width.max(height) as usize;
        assert_eq!(composed.is_some(), span <= 256);
        let combined = composed.is_some();
        if let Some((image, edge, hot)) = composed {
            assert_eq!(edge, span.next_multiple_of(16));
            // Reproject into screen coordinates independently of cropping.
            // Fully opaque glyph pixels must win, even over opaque cat pixels.
            let sample = |x: i32, y: i32| {
                let col = (x - pt.x + hot.0 as i32) as usize;
                let row = (y - pt.y + hot.1 as i32) as usize;
                assert!(col < edge && row < edge);
                image[row * edge + col]
            };
            for (i, &color) in mark.iter().enumerate() {
                if color >> 24 == 255 {
                    let x = pt.x + (i % side) as i32 - half;
                    let y = pt.y + (i / side) as i32 - half;
                    assert_eq!(sample(x, y), color);
                }
            }
            for (i, &color) in pet.iter().enumerate() {
                if color >> 24 == 0 {
                    continue;
                }
                let x = pt.x + offset.0 + (i % n) as i32;
                let y = pt.y + offset.1 + (i / n) as i32;
                let gx = (x - pt.x + half) as usize;
                let gy = (y - pt.y + half) as usize;
                if gx >= side || gy >= side || mark[gy * side + gx] >> 24 == 0 {
                    assert_eq!(sample(x, y), color);
                }
            }
            verify_handle(self.cursors.make(&image, edge, hot).unwrap(), edge, hot);
        } else {
            // The large-scene fallback keeps a private, centered marker.
            let hot = (half as u32, half as u32);
            verify_handle(self.cursors.make(&mark, side, hot).unwrap(), side, hot);
        }
        Sample {
            bounds,
            pet,
            combined,
        }
    }
}

struct PrivateCursor(HCURSOR);
impl Drop for PrivateCursor {
    fn drop(&mut self) {
        unsafe { DestroyCursor(self.0) };
    }
}
impl PrivateCursor {
    // Model application-owned OLE feedback: off-center arrow hotspot and
    // a separate copy (+) or move (arrow) badge below and to its right.
    fn drag(copy: bool) -> Self {
        let mut pixels = [0u32; 32 * 32];
        for y in 3..=16 {
            for x in 2..=2 + (y - 3) / 2 {
                pixels[y * 32 + x] = 0xff05_0505;
            }
        }
        for y in 18..=28 {
            for x in 9..=19 {
                let (u, v) = (x as i32 - 14, y as i32 - 23);
                let mark = v == 0 || if copy { u == 0 } else { u == 4 - v.abs() };
                pixels[y * 32 + x] = if mark { 0xffff_ffff } else { 0xff16_59bb };
            }
        }
        Self(Surface::new(32).unwrap().cursor(&pixels, (2, 3)).unwrap())
    }

    // Read the actual Windows bitmap copy, never the desktop or framebuffer.
    fn read(&self) -> ((u32, u32), Vec<u32>) {
        let mut icon = ICONINFO::default();
        let mut bmp = BITMAP::default();
        unsafe {
            assert_ne!(GetIconInfo(self.0, &mut icon), 0);
            let got = GetObjectW(
                icon.hbmColor,
                size_of::<BITMAP>() as i32,
                (&raw mut bmp).cast(),
            );
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = bmp.bmWidth;
            info.bmiHeader.biHeight = -bmp.bmHeight;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut pixels = vec![0; (bmp.bmWidth * bmp.bmHeight) as usize];
            let dc = CreateCompatibleDC(null_mut());
            let lines = GetDIBits(
                dc,
                icon.hbmColor,
                0,
                bmp.bmHeight as u32,
                pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            );
            DeleteDC(dc);
            DeleteObject(icon.hbmColor);
            DeleteObject(icon.hbmMask);
            assert_eq!(got, size_of::<BITMAP>() as i32);
            assert_eq!(lines, bmp.bmHeight);
            assert_eq!(icon.fIcon, 0);
            ((icon.xHotspot, icon.yHotspot), pixels)
        }
    }
}

#[derive(Default)]
struct PrivateSink(Vec<(u32, PrivateCursor)>);
impl CursorSink for PrivateSink {
    fn changed(&self) -> bool {
        !self.0.is_empty()
    }
    fn set(&mut self, frame: HCURSOR, id: u32) -> Result<(), String> {
        self.0.push((id, PrivateCursor(frame)));
        Ok(())
    }
}

#[test]
fn busy_role_dpi_and_fallback_switches_keep_the_same_phase_and_click_point() {
    let mut cursors = CursorFrames::default();
    let mut sink = PrivateSink::default();
    let start = Instant::now();
    let pet = [0xff33_2255];
    for (ms, id, side, phase, combined) in [
        (0, OCR_WAIT, 64, 0, true),
        (70, OCR_WAIT, 64, 0, true),
        (190, OCR_WAIT, 64, 6, true),
        (290, OCR_APPSTARTING, 64, 12, true),
        (390, OCR_WAIT, 32, 18, true),
        (490, OCR_APPSTARTING, 64, 24, false),
        (590, OCR_APPSTARTING, 64, 30, false),
        (690, OCR_APPSTARTING, 64, 36, true),
        (790, OCR_WAIT, 80, 42, true),
        (890, OCR_WAIT, 64, 0, true),
        (990, OCR_NORMAL, 64, 0, true),
        (1090, OCR_APPSTARTING, 64, 0, true),
    ] {
        let offset = if combined { (38, 45) } else { (500, 600) };
        let frame = || CursorImage {
            role: Some(id),
            side,
            pixels: &pet,
            n: 1,
            offset,
            mode: "ring",
        };
        let now = start + Duration::from_millis(ms);
        let before = sink.0.len();
        assert_eq!(
            cursors.present_at(&mut sink, frame(), now).unwrap(),
            combined
        );
        let (target, cursor) = &sink.0[before];
        assert_eq!(*target, id);
        let (hot, bitmap) = cursor.read();
        let marker = glyph::pixels_at(side, id, "ring", phase);
        if combined {
            let (expected, _, point) = composite::compose(&pet, 1, offset, &marker, side).unwrap();
            assert_eq!(hot, point);
            assert!(bitmap == expected);
        } else {
            let half = (side / 2) as u32;
            assert_eq!(hot, (half, half));
            assert!(bitmap == marker);
            let calls = sink.0.len();
            cursors
                .present_at(&mut sink, frame(), now + Duration::from_millis(2))
                .unwrap();
            assert_eq!(sink.0.len(), calls);
        }
        if ms == 690 {
            // A transient monitor-boundary retirement is not an idle event.
            cursors.retire(&mut sink, "ring").unwrap();
            let (target, private) = sink.0.last().unwrap();
            assert_eq!(*target, id);
            let (point, retired) = private.read();
            let half = (side / 2) as u32;
            assert_eq!(point, (half, half));
            assert!(retired == marker);
        }
    }
}

#[test]
fn late_switches_follow_the_current_cursor_or_retire_once() {
    let private = PrivateCursor::drag(true);
    let normal = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
    let text = unsafe { LoadCursorW(null_mut(), IDC_IBEAM) };
    let pt = POINT { x: -1000, y: 480 };
    let mut r = Replay::new(0, 1, 96, (-1920, 0));
    let mut sink = PrivateSink::default();
    let (pet, _, offset) = r.advance(pt, Some(OCR_NORMAL), 0, 0);
    assert!(
        r.cursors
            .present(
                &mut sink,
                CursorImage {
                    role: Some(OCR_NORMAL),
                    side: r.side,
                    pixels: &pet,
                    n: r.screen.n,
                    offset,
                    mode: "ring"
                }
            )
            .unwrap()
    );
    let mut sample = CURSORINFO {
        flags: CURSOR_SHOWING,
        hCursor: normal,
        ptScreenPos: pt,
        ..Default::default()
    };
    let latest = |s| r.screen.presentation(s, normal, Some(OCR_NORMAL));
    assert_eq!(latest(sample).unwrap().1, Some(OCR_NORMAL));
    sample.hCursor = text;
    sample.ptScreenPos.x += 16;
    let (point, id) = latest(sample).unwrap();
    assert_eq!((point.x, id), (-984, Some(OCR_IBEAM)));
    sample.hCursor = private.0;
    assert_eq!(latest(sample).unwrap().1, None);
    sample.ptScreenPos.x = 0;
    assert!(latest(sample).is_none());
    sample.ptScreenPos = pt;
    for flags in [0, CURSOR_SHOWING | CURSOR_SUPPRESSED, CURSOR_SUPPRESSED] {
        sample.flags = flags;
        assert!(latest(sample).is_none());
        r.cursors.retire(&mut sink, "ring").unwrap();
    }
    sample.flags = CURSOR_SHOWING;
    sample.hCursor = null_mut();
    assert!(latest(sample).is_none());
    assert_eq!(sink.0.len(), 2);
    assert_eq!(
        sink.0[1].1.read(),
        ((16, 16), glyph::pixels(32, OCR_NORMAL, "ring"))
    );
    assert_eq!(r.cursors.animated, None);
}

#[test]
fn active_role_is_published_before_cleaning_up_the_previous_cursor() {
    let mut r = Replay::new(0, 1, 96, (0, 0));
    let mut sink = PrivateSink::default();
    for (index, id) in [OCR_NORMAL, OCR_IBEAM, OCR_HAND, OCR_NORMAL, OCR_IBEAM]
        .into_iter()
        .enumerate()
    {
        let (pet, _, mut offset) = r.advance(POINT { x: 800, y: 490 }, Some(id), 0, 0);
        let fits = index != 3;
        if !fits {
            offset.0 = 10000;
        }
        let before = sink.0.len();
        let previous = r.cursors.animated;
        let native = r
            .cursors
            .present(
                &mut sink,
                CursorImage {
                    role: Some(id),
                    side: r.side,
                    pixels: &pet,
                    n: r.screen.n,
                    offset,
                    mode: "ring",
                },
            )
            .unwrap();
        assert_eq!(native, fits);
        assert_eq!(r.cursors.animated, fits.then_some(id));
        assert_eq!(sink.0[before].0, id);
        if let Some(old) = previous {
            let (retired, marker) = &sink.0[before + 1];
            assert_eq!(*retired, old);
            assert_eq!(marker.read(), ((16, 16), glyph::pixels(32, old, "ring")));
        }
    }
}

#[test]
fn badge_bounds_handle_mono_hotspots_and_clear_after_release() {
    let mut place = Placement::default();
    let private = PrivateCursor::drag(true);
    let mask = [0u8; 32 * 4];
    let mono = PrivateCursor(unsafe {
        CreateCursor(
            null_mut(),
            21,
            7,
            32,
            32,
            mask.as_ptr().cast(),
            mask.as_ptr().cast(),
        )
    });
    assert!(!mono.0.is_null());
    place.drag_feedback(true, Some(private.0));
    assert_eq!(
        place.badge.space,
        badge::Insets {
            left: 0,
            top: 0,
            right: 18,
            bottom: 26
        }
    );
    place.drag_feedback(true, Some(mono.0));
    let widest = badge::Insets {
        left: 21,
        top: 7,
        right: 18,
        bottom: 26,
    };
    assert_eq!(place.badge.space, widest);
    place.drag_feedback(true, None);
    assert_eq!(place.badge.space, widest);
    place.drag_feedback(false, None);
    assert_eq!(place.badge.space, badge::Insets::default());
    place.drag_feedback(true, Some(mono.0));
    assert_eq!(
        place.badge.space,
        badge::Insets {
            left: 21,
            top: 7,
            right: 11,
            bottom: 25
        }
    );
    place.ole_preview(true, 288);
    assert!(place.badge.space.right >= 57 && place.badge.space.bottom >= 89);
    place.ole_preview(false, 288);
    assert_eq!(place.badge.space, badge::Insets::default());
}

#[test]
fn private_ole_drag_badges_survive_text_transitions_and_release() {
    let copy = PrivateCursor::drag(true);
    let moving = PrivateCursor::drag(false);
    let original = [copy.read(), moving.read()];
    assert_ne!(original[0], original[1]);
    for (hot, bitmap) in &original {
        assert_eq!(*hot, (2, 3));
        assert_eq!(bitmap[23 * 32 + 14], 0xffff_ffff);
    }

    // Simulate the roles a browser reports at a text field boundary. No
    // DoDragDrop, injected input, window, file, or system cursor installation.
    for (first, y) in [(OCR_NORMAL, 12), (OCR_IBEAM, 520)] {
        let mut run = Replay::new(0, 1, 96, (-1920, 0));
        let mut sink = PrivateSink::default();
        let mut pt = POINT { x: -1140, y };
        for tick in 0..8 {
            pt.x += 14;
            let id = match tick {
                0 => Some(first),
                1 | 5 => role(copy.0),
                2 | 6 => role(moving.0),
                3 | 4 => Some(OCR_IBEAM),
                _ => Some(OCR_NORMAL),
            };
            assert_eq!(id.is_none(), matches!(tick, 1 | 2 | 5 | 6));
            let held = u8::from(tick < 7);
            let (pet, bounds, offset) = run.advance(pt, id, held, 0);
            assert_eq!(run.scene.motion.is_dragging(), (1..7).contains(&tick));
            assert_eq!(
                run.scene.motion.over_text(),
                first == OCR_IBEAM && held != 0
            );
            let before = sink.0.len();
            let previous = run.cursors.animated;
            let native = run
                .cursors
                .present(
                    &mut sink,
                    CursorImage {
                        role: id,
                        side: run.side,
                        pixels: &pet,
                        n: run.screen.n,
                        offset,
                        mode: "ring",
                    },
                )
                .unwrap();
            assert_eq!(native, id.is_some());
            assert_eq!(run.cursors.animated, id);
            if let Some(id) = id {
                let (target, cursor) = sink.0.last().unwrap();
                assert_eq!(*target, id);
                assert!(cursor.read().1.len() > 32 * 32);
            } else {
                // On entry only the previously animated stock role may
                // receive a static marker. Switching badges writes nothing.
                assert_eq!(sink.0.len() - before, usize::from(previous.is_some()));
                if let Some(old) = previous {
                    let (target, cursor) = sink.0.last().unwrap();
                    assert_eq!(*target, old);
                    assert_eq!(cursor.read(), ((16, 16), glyph::pixels(32, old, "ring")));
                }
                // Badge rectangle relative to its actual hotspot [7,18) × [15,26).
                assert!(
                    bounds.bottom <= pt.y + 15
                        || bounds.top >= pt.y + 26
                        || bounds.right <= pt.x + 7
                        || bounds.left >= pt.x + 18
                );
            }
        }
    }
    assert_eq!([copy.read(), moving.read()], original);
}

#[test]
fn equivalent_mouse_paths_have_matching_trigger_distances_on_scaled_displays() {
    use crate::{motion::Motion, pose::vec2};
    let dt = 1. / 120.;
    for dpi in [96, 120, 144, 168, 192] {
        let k = dpi as f32 / 96.;
        let mut m = Motion::new();
        m.set_dpi(dpi);
        m.set_scale(0.8 * k);
        let mut base = Motion::new();
        base.set_scale(0.8);
        for (count, dx, dy) in [
            (90, 2., 0.),
            (8, -2., 0.),
            (9, -2., 0.),
            (45, 0., 2.),
            (90, 0., 0.),
        ] {
            for _ in 0..count {
                let (_, yaw, _) = m.advance(dt, dx * k, dy * k, 0, 0);
                let (_, reference, _) = base.advance(dt, dx, dy, 0, 0);
                assert!((yaw - reference).abs() < 0.001);
                let (a, b) = m.chased(-300, 141);
                let (x, y) = base.chased(0, 0);
                assert!(((a + 300) as f32 / k - x as f32).abs() <= 1.);
                assert!(((b - 141) as f32 / k - y as f32).abs() <= 1.);
            }
        }
        for (text, limit) in [(true, 3.5), (false, 6.)] {
            m.context(text, false, 0, 0., 0.);
            m.primary_offsets(Some(vec2(limit * k, 0.)), None);
            m.advance(dt, 197. * k, 0., 1, 0);
            assert!(!m.is_dragging());
            m.primary_offsets(Some(vec2((limit + 1.) * k, 0.)), None);
            m.advance(dt, k, 0., 1, 0);
            assert!(m.is_dragging());
            m.advance(dt, 0., 0., 0, 0);
        }
        m.context(false, false, 0, 0., 0.);
        for _ in 0..5400 {
            m.advance(dt, 0., 0., 0, 0);
        }
        m.advance(dt, 5. * k, 0., 0, 0);
        assert!(m.rest_seconds() > 40.);
        m.advance(dt, k, 0., 0, 0);
        assert!(m.rest_seconds() < 1.);
    }
}

#[test]
fn top_edge_reach_is_mirrored_and_stays_clear_of_the_mark() {
    for cat in 0..3 {
        for dpi in [96, 192] {
            for (xi, y) in [(3, 3), (360, 5), (1916, 3), (170, 26), (170, 51), (170, 80)] {
                let mut run = Replay::new(cat, 1, dpi, (-1920, 0));
                let n = run.screen.n;
                let scale = dpi as i32 / 96;
                let pt = POINT {
                    x: -1920 + xi,
                    y: y * scale,
                };
                let (ex, ey) = run.screen.edges(pt);
                run.scene.context(false, false, 0, ex, ey);
                run.scene.motion.set_scale(n as f32 / 190.);
                for _ in 0..56 {
                    run.scene.simulate(DT, 0., 0., 0, 0);
                }
                let (pixels, _, offset) = run.advance(pt, Some(OCR_NORMAL), 0, 0);
                let paw = run.scene.render.forepaws[run.scene.motion.reaching_paw()];
                let active = run.scene.motion.top_reach();
                assert_eq!(active > 0.01, y <= 51);
                let mut total = (0i64, 0i64, 0i64);
                for (j, &v) in pixels.iter().enumerate() {
                    let x = (j % n) as i32 + offset.0;
                    let y = (j / n) as i32 + offset.1;
                    let [a, r, g, b] = v.to_be_bytes();
                    assert!(a >= r.max(g).max(b));
                    if a > 160 && r < 160 && x.abs() > 9 * scale {
                        total.0 += i64::from(x);
                        total.1 += i64::from(y);
                        total.2 += i64::from(scale);
                    }
                }
                let x = total.0 as f32 / total.2 as f32;
                let cy = total.1 as f32 / total.2 as f32;
                if active > 0.9 {
                    let inward = if xi > 960 { -1. } else { 1. };
                    assert!(x * inward > 21. && x * inward < 50.);
                    let grip_y = (paw.1 + offset.1 as f32) / scale as f32;
                    assert!(grip_y > 7. && grip_y < 66.);
                    if y <= 5 {
                        assert!((25.0..46.0).contains(&cy));
                    }
                    if y <= 26 {
                        // The click point itself must remain clear, and a
                        // thin dark stroke must run down from the ring.
                        let at = |x: i32, y: i32| {
                            pixels[(y - offset.1) as usize * n + (x - offset.0) as usize]
                        };
                        assert_eq!(at(0, 0) >> 24, 0);
                        for y in 7 * scale..14 * scale {
                            assert!((-7 * scale..=7 * scale).any(|x| {
                                let c = at(x, y);
                                c >> 24 > 180 && (c & 255) < 155
                            }));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn top_guide_respects_role_text_drag_and_both_switches() {
    let mut run = Replay::new(0, 1, 96, (0, 0));
    let pt = POINT { x: 408, y: 4 };
    let (ex, ey) = run.screen.edges(pt);
    run.scene.context(false, false, 0, ex, ey);
    let n = run.screen.n;
    for _ in 0..60 {
        run.scene.simulate(DT, 0., 0., 0, 0);
    }
    let bare = run.scene.frame(DT, 0., 0., 0, 0, n);
    let with_mark = |scene: &mut Scene, role, avoid| {
        let mut pet = bare.clone();
        scene.place(
            &mut Placement::default(),
            &run.screen,
            &mut pet,
            Pointer { pt, role, avoid },
            DT,
        );
        pet
    };
    assert_ne!(bare, with_mark(&mut run.scene, Some(OCR_NORMAL), false));
    assert_eq!(bare, with_mark(&mut run.scene, Some(OCR_NORMAL), true));
    for role in [
        None,
        Some(OCR_IBEAM),
        Some(OCR_WAIT),
        Some(OCR_NO),
        Some(OCR_SIZEALL),
    ] {
        assert_eq!(bare, with_mark(&mut run.scene, role, false));
    }
    run.scene.motion.settings.edge_line = false;
    assert_eq!(bare, with_mark(&mut run.scene, Some(OCR_NORMAL), false));
    run.scene.motion.settings.edge_line = true;
    run.scene.motion.settings.edge = false;
    assert_eq!(bare, with_mark(&mut run.scene, Some(OCR_NORMAL), false));
}

#[test]
fn all_twelve_roles_and_three_skins_keep_their_hotspots_at_monitor_corners() {
    assert_eq!(
        ROLES
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        12
    );
    for (cat, origin) in [(0, (0, 0)), (1, (-1920, -1080)), (2, (-1920, 0))] {
        for (i, id) in ROLES.into_iter().enumerate() {
            for corner in 0..4 {
                let mut run = Replay::new(cat, (i + cat + corner) % 3, 96, origin);
                let r = run.screen.rect;
                let pt = POINT {
                    x: if corner & 1 == 0 { r.left } else { r.right - 1 },
                    y: if corner & 2 == 0 { r.top } else { r.bottom - 1 },
                };
                assert!(run.frame(pt, id, 0, 0).combined);
            }
        }
    }
}

#[test]
fn selection_crosses_the_ibeam_boundary_and_clears_on_release() {
    for y in [-1076, -540] {
        let mut run = Replay::new(1, 1, 144, (-1920, -1080));
        let mut pt = POINT { x: -950, y };
        run.frame(pt, OCR_IBEAM, 1, 0);
        for i in 0..24 {
            pt.x += 6;
            let sample = run.frame(pt, if i < 5 { OCR_IBEAM } else { OCR_NORMAL }, 1, 0);
            assert!(run.scene.motion.over_text() && run.scene.motion.is_dragging());
            assert!(sample.combined);
            let r = sample.bounds;
            assert!(r.bottom <= pt.y - 12 || r.top >= pt.y + 12);
        }
        run.frame(pt, OCR_NORMAL, 0, 0);
        assert!(!run.scene.motion.over_text() && !run.scene.motion.is_dragging());
    }
}

#[test]
fn fast_file_drag_and_edit_selection_keep_real_hotspot_clear_during_detour() {
    for first in [OCR_NORMAL, OCR_IBEAM] {
        let mut run = Replay::new(0, 1, 96, (-1920, 0));
        run.scene.motion.settings.follow_ms = 140;
        let mut pt = POINT { x: -1200, y: 13 };
        run.frame(pt, first, 1, 0);
        for tick in 0..76 {
            pt.x += 9;
            pt.y = match tick {
                0..=6 => 13,
                7..=32 => 410,
                33..=50 => 1030,
                51..=56 => 20,
                _ => 330,
            };
            let r = run.frame(pt, OCR_SIZEALL, 1, 0).bounds;
            assert!(run.scene.motion.is_dragging());
            assert_eq!(run.scene.motion.over_text(), first == OCR_IBEAM);
            assert!(
                r.bottom <= pt.y - 18
                    || r.top >= pt.y + 36
                    || r.right <= pt.x - 18
                    || r.left >= pt.x + 18,
                "frame {tick}"
            );
        }
        run.frame(pt, OCR_NORMAL, 0, 0);
        assert!(!run.scene.motion.is_dragging());
    }
}

#[test]
fn upward_edge_drag_with_a_live_silhouette_does_not_switch_sides_in_one_frame() {
    for (cat, dpi, role) in [
        (0, 96, OCR_IBEAM),
        (1, 144, OCR_NORMAL),
        (2, 192, OCR_IBEAM),
    ] {
        let mut run = Replay::new(cat, 1, dpi, (-1920, 0));
        let k = dpi as f32 / 96.;
        let n = run.screen.n;
        let mut previous = None::<(i32, i32)>;
        let mut worst = 0_f32;
        for i in 0..140 {
            let y = (232. - (i as f32 * 2.).min(230.)) * k;
            let pt = POINT {
                x: -1250,
                y: y as i32,
            };
            let (_, b, origin) = run.advance(pt, Some(role), 1, 0);
            if i > 8 {
                let gap = (n as f32 * 0.12).round() as i32;
                assert!(run.scene.motion.is_dragging());
                assert!(
                    b.bottom <= pt.y - gap
                        || b.top >= pt.y + gap * 2
                        || b.right <= pt.x - gap
                        || b.left >= pt.x + gap
                );
            }
            let center = (pt.x + origin.0, pt.y + origin.1);
            if let Some(old) = previous {
                let step = ((center.0 - old.0) as f32).hypot((center.1 - old.1) as f32) / k;
                worst = worst.max(step);
            }
            previous = Some(center);
        }
        assert!(worst < 36., "skin {cat}, DPI {dpi}, jumped {worst}");
    }
}

#[test]
fn upward_wake_and_wheel_rolls_from_below_the_pointer() {
    let mut run = Replay::new(0, 1, 96, (0, 0));
    run.scene.motion.set_scale(0.8);
    for _ in 0..2700 {
        run.scene.simulate(DT, 0., 0., 0, 0);
    }
    run.frame(POINT { x: 697, y: 680 }, OCR_NORMAL, 0, 0);
    let pt = POINT { x: 700, y: 430 };
    let n = run.screen.n;
    let mut centers = Vec::new();
    for tick in 0..75 {
        let wheel = if tick == 0 { -120 } else { 0 };
        let (pet, _, offset) = run.advance(pt, Some(OCR_NORMAL), 0, wheel);
        let mut sum = (0, 0);
        let mut count = 0;
        for (i, &px) in pet.iter().enumerate() {
            let x = (i % n) as i32 + offset.0;
            let y = (i / n) as i32 + offset.1;
            if px >> 24 > 200 && (px >> 16) & 255 < 160 && x * x + y * y > 28 {
                sum.0 += x;
                sum.1 += y;
                count += 1;
            }
        }
        assert!(count > 0);
        centers.push((sum.0 as f32 / count as f32, sum.1 as f32 / count as f32));
    }
    // Windows capture at 96 DPI. Elapsed frames at 60 Hz, then dark
    // body centroid in pixels relative to the ring. Exclude the marker.
    for (frame, tx, ty) in [
        (3, -3., 33.),
        (6, -1., 32.),
        (12, 3., 30.),
        (18, 3., 29.),
        (21, 2., 12.),
        (24, 1., -3.),
        (27, 0., -8.),
        (33, 0., -15.),
        (39, -1., -21.),
        (54, 0., -21.),
        (75, 10., -19.),
    ] {
        let (x, y) = centers[frame - 1];
        assert!(
            (x - tx).abs() < 7. && (y - ty).abs() < 8.,
            "frame {frame}: ({x}, {y})"
        );
    }
    assert!(centers.windows(2).all(|w| (w[1].1 - w[0].1).abs() < 10.));
}

#[test]
fn opposite_wheel_inputs_render_distinct_rolls_at_a_fixed_hotspot() {
    let mut up = Replay::new(2, 0, 192, (0, -1080));
    let mut down = Replay::new(2, 0, 192, (0, -1080));
    let pt = POINT { x: 760, y: -510 };
    let mut different = 0;
    for tick in 0..44 {
        let wheel = if tick == 0 { 120 } else { 0 };
        let a = up.frame(pt, OCR_NORMAL, 0, wheel);
        let b = down.frame(pt, OCR_NORMAL, 0, -wheel);
        assert!(a.combined && b.combined);
        different += usize::from(a.pet != b.pet);
    }
    assert!(different > 12);
}

#[test]
fn quick_selection_from_sleep_relaxes_after_crossing_the_field_boundary() {
    let mut run = Replay::new(0, 1, 96, (0, 0));
    run.scene.motion.set_scale(0.8);
    for _ in 0..2700 {
        run.scene.simulate(DT, 0., 0., 0, 0);
    }
    let begin = POINT { x: 600, y: 740 };
    let end = POINT { x: 1212, y: 728 };
    run.frame(POINT { x: 966, y: 454 }, OCR_NORMAL, 0, 0);
    run.frame(begin, OCR_IBEAM, 1, 0);
    run.frame(begin, OCR_IBEAM, 1, 0);
    let mut centers = vec![];
    let n = run.screen.n;
    for tick in 0..48 {
        let dragging = tick < 4;
        let s = run.frame(
            end,
            if dragging { OCR_IBEAM } else { OCR_NORMAL },
            u8::from(dragging),
            0,
        );
        let bounds = Bounds::measure(&s.pet, n);
        let mut count = 0;
        let mut sum = 0;
        for (i, &px) in s.pet.iter().enumerate() {
            if px >> 24 > 200 && (px >> 16) & 255 < 160 {
                let y = (i / n) as i32 + s.bounds.top - bounds.top - end.y;
                sum += y;
                count += 1;
            }
        }
        centers.push(sum as f32 / count as f32);
        if dragging {
            assert!(s.bounds.bottom <= end.y - 18);
        }
    }
    // Offset from the pointer on the Windows reference, relative to the
    // 612 px movement. The role changed back to a ring about 70 ms in.
    for (tick, reference_y) in [
        (5, -52.8),
        (12, -56.7),
        (16, -59.7),
        (19, -39.9),
        (24, -28.2),
        (36, -33.4),
        (45, -32.7),
    ] {
        assert!(
            (centers[tick] - reference_y).abs() < 8.,
            "tick {tick}: {}",
            centers[tick]
        );
    }
    assert!(centers.windows(2).all(|p| (p[0] - p[1]).abs() < 7.));
}

#[test]
fn an_interrupted_nap_keeps_the_approach_side_and_recovers_after_a_pounce() {
    // Recorded up/down/right/left clicks in 032852680, on the same
    // unobstructed ring. The third and fourth jumps are already awake.
    let mut run = Replay::new(0, 1, 96, (0, 0));
    let mut pt = POINT { x: 820, y: 560 };
    run.scene.motion.set_scale(0.8);
    for _ in 0..2700 {
        run.scene.simulate(DT, 0., 0., 0, 0);
    }
    run.advance(pt, Some(OCR_NORMAL), 0, 0);
    let n = run.screen.n;
    for (dx, dy, ticks, expected) in [
        (0, -107, 182, [23.5, 22.1, 21.6, 21.4]),
        (0, 134, 160, [16.8, 16.6, 16.4, 16.3]),
        (197, 0, 160, [-13.9, -3.6, 14.6, 15.3]),
        (-356, 0, 252, [21.1, 22.1, 21.3, 21.2]),
    ] {
        pt.x += dx;
        pt.y += dy;
        for k in 0..ticks {
            if k % 6 != 0 {
                run.scene.simulate(DT, 0., 0., 0, 0);
                continue;
            }
            let (pet, _, off) = run.advance(pt, Some(OCR_NORMAL), u8::from(k == 0), 0);
            let Some(j) = [96, 108, 132, 144].iter().position(|&t| t == k) else {
                continue;
            };
            let mut sum = 0;
            let mut count = 0;
            for (i, &pixel) in pet.iter().enumerate() {
                let x = off.0 + (i % n) as i32;
                let y = off.1 + (i / n) as i32;
                if pixel >> 24 > 200 && (pixel >> 16) & 255 < 160 && x * x + y * y > 49 {
                    sum += x;
                    count += 1;
                }
            }
            let center = sum as f32 / count as f32;
            let tolerance = if k < 132 { 6. } else { 2.5 };
            assert!(
                (center - expected[j]).abs() < tolerance,
                "{dx},{dy} at {k}: {center}"
            );
        }
    }
    assert!(run.scene.motion.effects.sleep > 0.99);
}

#[test]
fn interrupted_nap_returns_to_the_measured_side_without_an_instant_flip() {
    let mut run = Replay::new(0, 1, 96, (0, 0));
    let mut pt = POINT { x: 670, y: 540 };
    run.scene.motion.set_scale(0.8);
    for _ in 0..2700 {
        run.scene.simulate(DT, 0., 0., 0, 0);
    }
    run.frame(pt, OCR_NORMAL, 0, 0);
    // Relative input from the Windows white-area trial. Compare body mass
    // rather than the tail tip, hat or individual eye and whisker pixels.
    pt.x += 239;
    pt.y -= 29;
    let n = run.screen.n;
    let mut centers = Vec::new();
    for t in 0..=258 {
        let s = run.frame(pt, OCR_NORMAL, u8::from(t == 0), 0);
        let b = Bounds::measure(&s.pet, n);
        let mut count = 0;
        let mut total = (0, 0);
        for (i, &px) in s.pet.iter().enumerate() {
            let x = (i % n) as i32 + s.bounds.left - b.left - pt.x;
            let y = (i / n) as i32 + s.bounds.top - b.top - pt.y;
            if px >> 24 > 200 && (px >> 16) & 255 < 160 && x * x + y * y > 49 {
                total.0 += x;
                total.1 += y;
                count += 1;
            }
        }
        assert!(count > 0);
        centers.push((total.0 as f32 / count as f32, total.1 as f32 / count as f32));
    }
    // A first-frame leap through the pointer or a stale reverse turn is
    // visible even when the final frame ends on the correct side.
    assert!(
        centers[..54]
            .iter()
            .all(|&(x, _)| (-65.0..-8.0).contains(&x))
    );
    assert!(
        centers
            .windows(2)
            .all(|pair| (pair[0].0 - pair[1].0).abs() < 28.)
    );
    // Reference offsets in px at 96 DPI, from an interrupted nap and the
    // calibrated ordinary ring. Different skins have different silhouettes.
    for (tick, tx, ty) in [
        (30, -24.1, -24.7),
        (54, -24.9, -25.4),
        (90, -5.2, -34.1),
        (141, 16., -31.4),
        (240, 14.7, -17.7),
    ] {
        let (x, y) = centers[tick];
        assert!(
            (x - tx).abs() < 6. && (y - ty).abs() < 7.,
            "frame {tick}: ({x}, {y})"
        );
    }
}

#[test]
fn horizontal_jump_clicks_hold_the_measured_distance_then_recover() {
    // Two direct presses and one with a 33 ms delay. Replay away from the
    // edge here so monitor clipping cannot masquerade as a planted stance.
    for (dx, delay, windup, contact, settled) in [
        (197, 0, 47.2, 42.2, 24.7),
        (-356, 0, 44., 41.4, 23.3),
        (-713, 2, 44., 41.4, 23.7),
    ] {
        let mut run = Replay::new(0, 1, 96, (0, 0));
        let mut pt = POINT { x: 960, y: 540 };
        let n = run.screen.n;
        for _ in 0..60 {
            run.scene.simulate(DT, 0., 0., 0, 0);
        }
        run.advance(pt, Some(OCR_NORMAL), 0, 0);
        pt.x += dx;
        let mut centers = [0.; 45];
        for (i, center) in centers.iter_mut().enumerate() {
            let (pet, _, (ox, oy)) = run.advance(pt, Some(OCR_NORMAL), u8::from(i == delay), 0);
            let mut count = 0;
            let mut total = 0;
            for (k, &px) in pet.iter().enumerate() {
                let x = (k % n) as i32 + ox;
                let y = (k / n) as i32 + oy;
                if px >> 24 > 200 && (px >> 16) & 255 < 160 && x * x + y * y > 49 {
                    total += x;
                    count += 1;
                }
            }
            assert!(count > 0);
            *center = -dx.signum() as f32 * total as f32 / count as f32;
        }
        let mean = |a: usize, b: usize| centers[a..b].iter().sum::<f32>() / (b - a) as f32;
        for (actual, target) in [
            (mean(5, 9), windup),
            (mean(12, 16), contact),
            (mean(36, 45), settled),
        ] {
            assert!((actual - target).abs() < 5.5, "{dx}: {actual} vs {target}");
        }
        assert!(centers.iter().all(|x| (14.0..58.0).contains(x)));
        assert!(centers.windows(2).all(|p| (p[0] - p[1]).abs() < 9.));
    }
}

#[test]
fn high_dpi_pointer_jump_uses_a_centered_marker_until_the_cat_catches_up() {
    let mut run = Replay::new(0, 2, 192, (-1920, 0));
    run.scene.motion.settings.follow_ms = 140;
    assert_eq!(run.screen.n, 320);
    let mut pt = POINT { x: -1700, y: 500 };
    assert!(run.frame(pt, OCR_NORMAL, 0, 0).combined);
    pt.x = -300;
    assert!(!run.frame(pt, OCR_NORMAL, 0, 0).combined);
    for _ in 0..24 {
        run.frame(pt, OCR_NORMAL, 0, 0);
    }
    assert!(run.frame(pt, OCR_NORMAL, 0, 0).combined);
}

#[test]
fn stationary_shape_switches_reach_toward_the_resize_axis_and_respect_a_nap() {
    let mut run = Replay::new(0, 1, 96, (0, 0));
    let pt = POINT { x: 720, y: 540 };
    let n = run.screen.n;
    run.scene.motion.set_scale(0.8);
    for _ in 0..2700 {
        run.scene.simulate(DT, 0., 0., 0, 0);
    }
    run.frame(pt, OCR_NORMAL, 0, 0);
    run.frame(pt, OCR_NORMAL, 1, 0);
    for _ in 0..333 {
        run.scene.simulate(DT, 0., 0., 0, 0);
    }
    let mut previous: Option<(f32, f32)> = None;
    let mut worst = 0f32;
    let mut results = Vec::new();
    // Approximate body centers, in logical pixels relative to the click
    // point, after the system cursor changed with no physical movement.
    for (id, x, y) in [
        (OCR_NORMAL, 16., -18.),
        (OCR_IBEAM, 16., -28.),
        (OCR_NORMAL, 16., -18.),
        (OCR_NO, 16., -27.),
        (OCR_NORMAL, 16., -18.),
        (OCR_SIZENS, 0., -38.),
        (OCR_SIZENESW, 16., -33.),
        (OCR_SIZEWE, 23., -22.),
        (OCR_SIZENWSE, -16., -33.),
        (OCR_SIZEALL, -16., -34.),
    ] {
        let mut current = (0., 0.);
        for _ in 0..53 {
            let (pet, _, (dx, dy)) = run.advance(pt, Some(id), 0, 0);
            let mut count = 0;
            let mut sum = (0, 0);
            for (i, &v) in pet.iter().enumerate() {
                let sx = (i % n) as i32 + dx;
                let sy = (i / n) as i32 + dy;
                if v >> 24 > 200 && (v >> 16) & 255 < 160 && sx * sx + sy * sy > 36 {
                    count += 1;
                    sum.0 += sx;
                    sum.1 += sy;
                }
            }
            assert!(count > 0);
            current = (sum.0 as f32 / count as f32, sum.1 as f32 / count as f32);
            if let Some(last) = previous {
                worst = worst.max((current.0 - last.0).hypot(current.1 - last.1));
            }
            previous = Some(current);
        }
        assert_eq!(
            run.scene.motion.effects.sleep > 0.95,
            matches!(id, OCR_NORMAL | OCR_NO | OCR_IBEAM)
        );
        results.push((id, current, x, y));
    }
    for (id, cx, x, y) in results {
        assert!(
            (cx.0 - x).abs() < 7. && (cx.1 - y).abs() < 7.,
            "{id} {cx:?} expected {x},{y}"
        );
    }
    assert!(worst < 7., "{worst}");
}

#[test]
fn entering_a_text_field_and_sliding_up_to_the_border_keeps_the_same_approach() {
    for (cat, dpi) in [(0, 96), (1, 144), (2, 192)] {
        let mut run = Replay::new(cat, 1, dpi, (0, 0));
        let unit = dpi as f32 / 96.;
        let mut worst = 0f32;
        let mut last = None::<(i32, i32)>;
        for i in 0..168 {
            let y = (290. - 2. * (i as f32 - 10.).clamp(0., 144.)) * unit;
            let pt = POINT {
                x: 900,
                y: y as i32,
            };
            let id = if i < 3 { OCR_NORMAL } else { OCR_IBEAM };
            let (_, _, offset) = run.advance(pt, Some(id), 0, 0);
            let now = (pt.x + offset.0, pt.y + offset.1);
            if let Some(prev) = last {
                let step = ((now.0 - prev.0) as f32).hypot((now.1 - prev.1) as f32) / unit;
                worst = worst.max(step);
            }
            last = Some(now);
        }
        assert!(worst < 35., "{cat} at {dpi} DPI jumped {worst} px");
    }
}

// Exercise the currently installed Windows OLE cursors without installing a
// system cursor, starting a drag loop or loading code from a third party.
// Resource numbers vary across Windows releases, so the synthetic cursor
// tests above also cover machines with monochrome-only or absent resources.
fn ole_feedback(side: i32) -> Vec<PrivateCursor> {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    };
    let mut cursors = Vec::new();
    unsafe {
        let lib = LoadLibraryExW(
            w!("ole32.dll"),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32
                | LOAD_LIBRARY_AS_DATAFILE
                | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        );
        if lib.is_null() {
            return cursors;
        }
        for id in [2usize, 3, 4] {
            let h = LoadImageW(lib, id as _, IMAGE_CURSOR, side, side, 0);
            if h.is_null() {
                continue;
            }
            let cursor = PrivateCursor(h);
            let mut info = ICONINFO::default();
            if GetIconInfo(h, &mut info) != 0 {
                if !info.hbmMask.is_null() {
                    DeleteObject(info.hbmMask);
                }
                if !info.hbmColor.is_null() {
                    DeleteObject(info.hbmColor);
                    cursors.push(cursor);
                }
            }
        }
        FreeLibrary(lib);
    }
    cursors
}

#[test]
fn installed_ole_feedback_keeps_visible_drag_badges_clear() {
    verify_feedback("");
}

#[test]
fn installed_ole_feedback_and_long_caption_stay_clear_during_a_detour() {
    verify_feedback("文件我先给你让开");
}

fn verify_feedback(caption: &str) {
    let mut frames = 0;
    let mut visible = 0;
    let mut expected = 0;
    let mut collisions = 0;
    let mut overlaps = 0;
    let mut worst = 0;
    for (dpi, cat) in [(96, 0), (144, 1), (192, 2), (240, 0), (288, 1)] {
        let side = 32 * dpi / 96;
        let cursors = ole_feedback(side as i32);
        for (j, ico) in cursors.iter().enumerate() {
            let ((hx, hy), bitmap) = ico.read();
            assert_eq!(bitmap.len(), side * side);
            let b = Bounds::measure(&bitmap, side);
            assert!(role(ico.0).is_none());
            let area = (
                b.left - hx as i32,
                b.top - hy as i32,
                b.right - hx as i32,
                b.bottom - hy as i32,
            );
            // Smallest pet has the least padding, including on a monitor
            // whose DPI exceeds the cat renderer's resolution cap.
            let mut r = Replay::new(cat, 0, dpi, (-1920, 0));
            r.scene.motion.settings.say_drag = caption.into();
            let mut pt = POINT { x: -1260, y: 520 };
            r.frame(pt, OCR_NORMAL, 1, 0);
            let start = collisions;
            for i in 0..55 {
                pt.x += if i == 0 { 48 } else { 0 };
                pt.y = (370 - 10 * i).max(3);
                r.placement.drag_feedback(true, Some(ico.0));
                let (pet, rect, off) = r.advance(pt, None, 1, 0);
                assert!(r.scene.motion.is_dragging());
                if r.scene.message().is_some_and(|m| m.amount > 0.05) {
                    expected += 1;
                    if let Some(b) = r.placement.caption.visible {
                        let lane = r.placement.protected_lane(pt, r.screen.n);
                        assert!(
                            b.left >= lane.right
                                || b.right <= lane.left
                                || b.top >= lane.bottom
                                || b.bottom <= lane.top
                        );
                        visible += 1;
                    } else {
                        println!("no fit {dpi} kind {j} tick {i}");
                    }
                }
                let clear = rect.right <= pt.x + area.0
                    || rect.left >= pt.x + area.2
                    || rect.bottom <= pt.y + area.1
                    || rect.top >= pt.y + area.3;
                let mut hit = 0;
                if !clear {
                    overlaps += 1;
                    for (k, v) in bitmap.iter().enumerate() {
                        let x = ((k % side) as i32 - hx as i32 - off.0) as usize;
                        let y = ((k / side) as i32 - hy as i32 - off.1) as usize;
                        if x < r.screen.n
                            && y < r.screen.n
                            && v >> 24 > 0
                            && pet[y * r.screen.n + x] >> 24 > 0
                        {
                            hit += 1;
                        }
                    }
                }
                worst = worst.max(hit);
                if hit > 0 {
                    collisions += 1;
                }
                frames += 1;
            }
            println!("{dpi} dpi {j} {area:?} collisions {}", collisions - start);
            assert_eq!(ico.read(), ((hx, hy), bitmap));
        }
    }
    println!(
        "OLE {frames} frames, {overlaps} intersecting bounds, {collisions} frames with actual collisions, worst {worst}"
    );
    assert_eq!(collisions, 0);
    println!("OLE captions visible {visible}/{expected}");
    if !caption.is_empty() {
        assert!(expected > 700);
        assert_eq!(visible, expected);
    }
    // A label can be beside the icon while the cat is above it. The
    // compound bounds then cross, but the actual pixels must never touch.
    if caption.is_empty() {
        assert_eq!(overlaps, 0);
    }
}
mod captions;
mod drag;
mod idle;

// Exercise all skins through the same composition and private HCURSOR
// creation as the desktop. Exclude pointer installation, message delivery,
// display sync and the window manager. Timings are diagnostic only.
#[test]
fn time_private_cursor_updates() {
    for dpi in [96, 192] {
        for skin in 0..3 {
            let mut r = Replay::new(skin, 1, dpi, (0, 0));
            let mut sink = PrivateSink::default();
            let k = dpi as i32 / 96;
            let mut elapsed = Vec::with_capacity(120);
            let mut count = 0;
            let mut combined = 0;
            let start = Instant::now();
            for i in 0..132 {
                let (x, y, id, down, wheel) = match i {
                    0..=35 => (2 * i, 0, OCR_NORMAL, 0, 0),
                    36..=59 => (72 + (i - 36) * 7, i - 36, OCR_NORMAL, u8::from(i == 51), 0),
                    60..=77 => (240 - (i - 60) * 8, 24, OCR_NORMAL, 0, 0),
                    78..=93 => (96, 24, OCR_NORMAL, 0, if i % 4 == 2 { -120 } else { 0 }),
                    94..=119 => (
                        96 + (i - 94) * 3,
                        24,
                        OCR_IBEAM,
                        u8::from((96..117).contains(&i)),
                        0,
                    ),
                    _ => (174, 24, OCR_WAIT, 0, 0),
                };
                let pt = POINT {
                    x: 700 + k * x,
                    y: 540 + k * y,
                };
                let tick = Instant::now();
                let (pet, _, offset) = r.advance(pt, Some(id), down, wheel);
                let painted = r
                    .cursors
                    .present_at(
                        &mut sink,
                        CursorImage {
                            role: Some(id),
                            side: r.side,
                            pixels: &pet,
                            n: r.screen.n,
                            offset,
                            mode: "ring",
                        },
                        start + Duration::from_secs_f64(f64::from(i) / 60.),
                    )
                    .unwrap();
                let span = tick.elapsed();
                if i >= 12 {
                    elapsed.push(span.as_secs_f64() * 1000.);
                }
                for (role, cursor) in sink.0.drain(..) {
                    assert!(!cursor.0.is_null());
                    if role == id {
                        count += 1;
                    }
                }
                combined += usize::from(painted);
            }
            assert!(
                combined >= 120 && count >= combined,
                "skin {skin}, {dpi} DPI: {combined}/{count}"
            );
            elapsed.sort_unstable_by(f64::total_cmp);
            println!(
                "private frames: skin {skin}, {dpi} DPI, count {combined}, ms p50 {:.3} p95 {:.3} max {:.3}",
                elapsed[60], elapsed[113], elapsed[119]
            );
        }
    }
}
