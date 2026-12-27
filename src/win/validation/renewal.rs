// SPDX-License-Identifier: AGPL-3.0-only
//! Capture writes to private memory only, without a desktop cursor sink.
use super::*;

fn present(
    f: &mut CursorFrames,
    out: &mut PrivateSink,
    mode: &str,
    role: Option<u32>,
    x: i32,
) -> bool {
    f.present(
        out,
        CursorImage {
            role,
            side: 32,
            pixels: &[0xffff_ffff; 16],
            n: 4,
            offset: (x, 12),
            mode,
        },
    )
    .unwrap()
}

#[test]
fn changed_scheme_reissues_a_stationary_marker_once_without_replacing_private_feedback() {
    for (mode, id) in [("dot", OCR_NORMAL), ("ring", OCR_IBEAM)] {
        let mut frames = CursorFrames::default();
        let mut sink = PrivateSink::default();
        for generation in 1..=3 {
            for _ in 0..8 {
                frames.refresh();
                assert!(!present(&mut frames, &mut sink, mode, None, 300));
            }
            assert_eq!(sink.0.len(), generation - 1);
            for _ in 0..32 {
                assert!(!present(&mut frames, &mut sink, mode, Some(id), 300));
            }
            assert_eq!(sink.0.len(), generation);
            let (role, icon) = sink.0.last().unwrap();
            assert_eq!(*role, id);
            assert_eq!(icon.read(), ((16, 16), glyph::pixels(32, id, mode)));
        }
    }
}

#[test]
fn refresh_preserves_the_old_ibeam_until_private_drag_entry_retires_it() {
    let mut frames = CursorFrames::default();
    let mut sink = PrivateSink::default();
    assert!(present(&mut frames, &mut sink, "ring", Some(OCR_IBEAM), 12));
    frames.refresh();
    assert_eq!(frames.animated, Some(OCR_IBEAM));
    for _ in 0..10 {
        assert!(!present(&mut frames, &mut sink, "ring", None, 12));
    }
    assert_eq!(sink.0.len(), 2);
    assert_eq!(
        sink.0[1].1.read(),
        ((16, 16), glyph::pixels(32, OCR_IBEAM, "ring"))
    );
    assert_eq!(frames.animated, None);
}
