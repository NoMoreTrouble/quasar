//! Fuzz the layout path a remote layout goes through: decode (postcard),
//! validate, then lay out on several viewports. Nothing may panic, and a
//! validated layout must produce in-bounds, non-overlapping placements.
#![no_main]

use libfuzzer_sys::fuzz_target;
use quasar_core::layout::{LayoutDoc, Viewport, compute};

fuzz_target!(|data: &[u8]| {
    let Ok(doc) = postcard::from_bytes::<LayoutDoc>(data) else {
        return;
    };
    let valid = doc.validate().is_ok();
    for (w, h, s) in [(480, 320, 1000), (1920, 1080, 1500), (1, 1, 1000), (7680, 4320, 4000)] {
        let vp = Viewport { width_px: w, height_px: h, scale_milli: s };
        let r = compute(&doc, &vp);
        if valid {
            let vis: Vec<_> = r.placements.iter().filter(|p| p.visible).collect();
            for (i, a) in vis.iter().enumerate() {
                assert!(a.rect.right() <= w && a.rect.bottom() <= h);
                for b in vis.iter().skip(i + 1) {
                    assert!(!a.rect.intersects(&b.rect));
                }
            }
        }
    }
});
