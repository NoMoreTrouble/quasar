//! Property and parametric tests for the layout engine.
//!
//! For any valid layout and any viewport from 1×1 to 8K at scales 0.5–4×,
//! visible widgets stay inside the viewport, never overlap, are non-empty,
//! and the result is deterministic.
use proptest::prelude::*;
use quasar_core::layout::{
    Breakpoint, Grid, LAYOUT_VERSION, LayoutDoc, LayoutVariant, Viewport, WidgetKind, WidgetSlot,
    compute, default_layout,
};

fn assert_sane(doc: &LayoutDoc, vp: &Viewport) -> Result<(), TestCaseError> {
    let r = compute(doc, vp);
    let visible: Vec<_> = r.placements.iter().filter(|p| p.visible).collect();
    for p in &visible {
        prop_assert!(p.rect.width > 0 && p.rect.height > 0);
        prop_assert!(p.rect.right() <= vp.width_px, "{:?} outside {:?}", p, vp);
        prop_assert!(p.rect.bottom() <= vp.height_px, "{:?} outside {:?}", p, vp);
    }
    for (i, a) in visible.iter().enumerate() {
        for b in visible.iter().skip(i + 1) {
            prop_assert!(!a.rect.intersects(&b.rect), "{:?} overlaps {:?}", a, b);
        }
    }
    prop_assert_eq!(compute(doc, vp), r);
    Ok(())
}

fn viewport() -> impl Strategy<Value = Viewport> {
    (1u32..=7680, 1u32..=4320, 500u32..=4000).prop_map(|(w, h, s)| Viewport {
        width_px: w,
        height_px: h,
        scale_milli: s,
    })
}

/// A valid variant: each row is filled left to right with widgets of random
/// column span (row span 1), so slots never overlap by construction.
fn variant() -> impl Strategy<Value = LayoutVariant> {
    (
        1u8..=12,
        1u8..=8,
        0u16..=32,
        0u16..=32,
        proptest::collection::vec((1u8..=12, 0u16..=400, 0u16..=300), 96),
    )
        .prop_map(|(columns, rows, gap_dp, padding_dp, spans)| {
            let mut widgets = Vec::new();
            let mut spans = spans.into_iter().cycle();
            'rows: for row in 0..rows {
                let mut col = 0;
                while col < columns {
                    if widgets.len() == 48 {
                        break 'rows;
                    }
                    let (s, mw, mh) = spans.next().unwrap_or((1, 0, 0));
                    let span = s.min(columns - col);
                    widgets.push(WidgetSlot {
                        widget: WidgetKind::CpuGauge,
                        col,
                        row,
                        col_span: span,
                        row_span: 1,
                        min_width_dp: mw,
                        min_height_dp: mh,
                    });
                    col += span;
                }
            }
            LayoutVariant {
                name: "random".into(),
                when: Breakpoint::default(),
                grid: Grid {
                    columns,
                    rows,
                    gap_dp,
                    padding_dp,
                },
                widgets,
            }
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn default_layout_is_sane_everywhere(vp in viewport()) {
        assert_sane(&default_layout(), &vp)?;
    }

    #[test]
    fn random_valid_layouts_are_sane(v in variant(), vp in viewport()) {
        let doc = LayoutDoc { version: LAYOUT_VERSION, name: "p".into(), variants: vec![v] };
        prop_assert!(doc.validate().is_ok());
        assert_sane(&doc, &vp)?;
    }
}

/// Parametric sweep over common resolutions and scale factors.
#[test]
fn resolution_sweep() {
    let doc = default_layout();
    let widths = [
        320, 480, 640, 800, 1024, 1280, 1366, 1600, 1920, 2560, 3440, 3840,
    ];
    let ratios = [
        (4, 3),
        (3, 2),
        (16, 10),
        (16, 9),
        (21, 9),
        (32, 9),
        (9, 16),
        (1, 1),
    ];
    for w in widths {
        for (rw, rh) in ratios {
            for scale in [1000, 1250, 1500, 2000] {
                let vp = Viewport {
                    width_px: w,
                    height_px: w * rh / rw,
                    scale_milli: scale,
                };
                assert_sane(&doc, &vp).unwrap();
                // At least the host info and one CPU widget are always shown.
                let r = compute(&doc, &vp);
                assert!(
                    r.placements.iter().filter(|p| p.visible).count() >= 2,
                    "too few widgets at {vp:?}"
                );
            }
        }
    }
}
