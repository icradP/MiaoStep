// SPDX-License-Identifier: AGPL-3.0-only
//! Capture writes to private memory only, without a desktop cursor sink.
use super::*;

#[test]
fn changed_scheme_reissues_a_stationary_marker_once_without_replacing_private_feedback() {
    for (mode, id, count) in [("dot", OCR_NORMAL, 1), ("ring", OCR_IBEAM, 3)] {
        let mut frames = CursorFrames::default();
        let mut sink = PrivateSink::default();
        for generation in 1..=3 {
            for _ in 0..8 {
                frames.refresh();
                frames
                    .present_at(&mut sink, None, 32, mode, Instant::now())
                    .unwrap();
            }
            assert_eq!(sink.0.len(), (generation - 1) * count);
            for _ in 0..32 {
                frames
                    .present_at(&mut sink, Some(id), 32, mode, Instant::now())
                    .unwrap();
            }
            assert_eq!(sink.0.len(), generation * count);
            let (_, icon) = sink.0[(generation - 1) * count..]
                .iter()
                .find(|(role, _)| *role == id)
                .unwrap();
            assert_eq!(icon.read(), ((16, 16), glyph::pixels(32, id, mode)));
        }
    }
}

#[test]
fn native_mode_never_installs_a_marker_and_dpi_changes_refresh_each_role() {
    let mut frames = CursorFrames::default();
    let mut sink = PrivateSink::default();
    for id in ROLES {
        frames
            .present_at(&mut sink, Some(id), 32, "native", Instant::now())
            .unwrap();
    }
    assert!(sink.0.is_empty());
    for side in [32, 64, 32] {
        let before = sink.0.len();
        for id in [OCR_IBEAM, OCR_NORMAL, OCR_HAND] {
            frames
                .present_at(&mut sink, Some(id), side, "ring", Instant::now())
                .unwrap();
            let (_, cursor) = sink.0[before..]
                .iter()
                .find(|(role, _)| *role == id)
                .unwrap();
            let half = (side / 2) as u32;
            assert_eq!(
                cursor.read(),
                ((half, half), glyph::pixels(side, id, "ring"))
            );
        }
        assert_eq!(sink.0.len(), before + 3);
    }
}
