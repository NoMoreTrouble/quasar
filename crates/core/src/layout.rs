//! Declarative dashboard layouts and the grid layout engine.
//!
//! A [`LayoutDoc`] is data, not code: users edit it as RON, it travels as
//! postcard, and the same engine ([`compute`]) turns it into pixel rectangles
//! on the desktop, on Android and on the ESP32. See `docs/layout-schema.md`.
//!
//! Engine rules (deterministic and side-effect free):
//! 1. pick the first [`LayoutVariant`] whose [`Breakpoint`] matches the
//!    viewport (aspect ratio and width in dp); if none matches, the last one;
//! 2. split the content box (viewport minus padding) into a uniform grid with
//!    gaps; cell sizes are distributed so that the grid fills the box exactly;
//! 3. each widget gets the rectangle of the cells it spans;
//! 4. a widget whose rectangle is smaller than its minimum size (in dp) is
//!    hidden ("collapse"); it keeps its slot, so the others never move;
//! 5. if padding and gaps leave a track with no pixels, every widget is hidden.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::metrics::{ValidationError, limits::MAX_LABEL_LEN};

// Short names for the built-in layouts at the bottom of this file.
use WidgetKind::{
    Clock, CpuCores, CpuGauge, CpuHistory, Disks, Gpu, HostInfo, LoadAverage, Memory,
    MemoryHistory, Network, NetworkHistory, Processes, Temperatures,
};

/// Current version of the layout format.
pub const LAYOUT_VERSION: u16 = 1;

/// Limits applied to layouts received from files or the network.
pub mod limits {
    /// Maximum variants per document.
    pub const MAX_VARIANTS: usize = 8;
    /// Maximum widgets per variant.
    pub const MAX_WIDGETS: usize = 48;
    /// Maximum grid columns or rows.
    pub const MAX_TRACKS: u8 = 24;
    /// Maximum gap/padding/minimum size, in dp.
    pub const MAX_DP: u16 = 4096;
    /// Maximum rows of a process/disk list widget.
    pub const MAX_LIST_ROWS: u8 = 32;
}

/// A complete layout: several variants for different screen shapes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutDoc {
    /// Format version ([`LAYOUT_VERSION`]).
    pub version: u16,
    /// Display name.
    pub name: String,
    /// Variants, tried in order.
    pub variants: Vec<LayoutVariant>,
}

/// One arrangement of widgets, used when its breakpoint matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutVariant {
    /// Display name (e.g. "wide", "4:3", "portrait").
    pub name: String,
    /// When this variant applies.
    pub when: Breakpoint,
    /// Grid geometry.
    pub grid: Grid,
    /// Widgets and their cells.
    pub widgets: Vec<WidgetSlot>,
}

/// Matching conditions; `None` bounds are open. Aspect ratios are
/// `width / height × 1000` (e.g. 16:9 → 1777). Omitted fields are open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Breakpoint {
    /// Inclusive lower bound of the aspect ratio ×1000.
    pub min_aspect_milli: Option<u32>,
    /// Exclusive upper bound of the aspect ratio ×1000.
    pub max_aspect_milli: Option<u32>,
    /// Inclusive lower bound of the width in dp.
    pub min_width_dp: Option<u32>,
    /// Exclusive upper bound of the width in dp.
    pub max_width_dp: Option<u32>,
}

/// Uniform grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grid {
    /// Number of columns (1..=[`limits::MAX_TRACKS`]).
    pub columns: u8,
    /// Number of rows (1..=[`limits::MAX_TRACKS`]).
    pub rows: u8,
    /// Space between cells, dp.
    pub gap_dp: u16,
    /// Space around the grid, dp.
    pub padding_dp: u16,
}

/// A widget placed on the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSlot {
    /// What to show.
    pub widget: WidgetKind,
    /// First column (0-based).
    pub col: u8,
    /// First row (0-based).
    pub row: u8,
    /// Columns spanned (≥ 1; default 1).
    #[serde(default = "one")]
    pub col_span: u8,
    /// Rows spanned (≥ 1; default 1).
    #[serde(default = "one")]
    pub row_span: u8,
    /// Minimum width, dp; below it the widget is hidden (default 0).
    #[serde(default)]
    pub min_width_dp: u16,
    /// Minimum height, dp; below it the widget is hidden (default 0).
    #[serde(default)]
    pub min_height_dp: u16,
}

const fn one() -> u8 {
    1
}

/// The compiled widget library. New kinds are only appended (wire format).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WidgetKind {
    /// Host name, OS and uptime.
    HostInfo,
    /// Total CPU usage as a gauge.
    CpuGauge,
    /// Per-core usage bars.
    CpuCores,
    /// CPU usage history (sparkline).
    CpuHistory,
    /// RAM and swap bars.
    Memory,
    /// RAM usage history (sparkline).
    MemoryHistory,
    /// Disk usage and throughput.
    Disks {
        /// Maximum rows shown.
        rows: u8,
    },
    /// Network throughput.
    Network,
    /// Network throughput history (sparkline).
    NetworkHistory,
    /// GPU usage and memory.
    Gpu,
    /// Temperature sensors.
    Temperatures,
    /// Top processes table.
    Processes {
        /// Maximum rows shown.
        rows: u8,
    },
    /// Load average.
    LoadAverage,
    /// Wall clock.
    Clock,
    /// Docker containers (read-only list).
    Containers {
        /// Maximum rows shown.
        rows: u8,
    },
}

impl WidgetKind {
    /// Stable numeric id used by the UI layer to pick the component.
    pub fn id(self) -> u8 {
        match self {
            Self::HostInfo => 0,
            Self::CpuGauge => 1,
            Self::CpuCores => 2,
            Self::CpuHistory => 3,
            Self::Memory => 4,
            Self::MemoryHistory => 5,
            Self::Disks { .. } => 6,
            Self::Network => 7,
            Self::NetworkHistory => 8,
            Self::Gpu => 9,
            Self::Temperatures => 10,
            Self::Processes { .. } => 11,
            Self::LoadAverage => 12,
            Self::Clock => 13,
            Self::Containers { .. } => 14,
        }
    }

    /// Row count for list widgets, 0 otherwise.
    pub fn rows(self) -> u8 {
        match self {
            Self::Disks { rows } | Self::Processes { rows } | Self::Containers { rows } => rows,
            _ => 0,
        }
    }
}

/// The screen (or window) to lay out on, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    /// Width in physical pixels.
    pub width_px: u32,
    /// Height in physical pixels.
    pub height_px: u32,
    /// Device pixels per dp ×1000 (1000 = 1.0; 2000 = `HiDPI` ×2).
    pub scale_milli: u32,
}

impl Viewport {
    /// Aspect ratio ×1000 (0 for a zero-height viewport).
    pub fn aspect_milli(&self) -> u32 {
        if self.height_px == 0 {
            return 0;
        }
        u32::try_from(u64::from(self.width_px) * 1000 / u64::from(self.height_px))
            .unwrap_or(u32::MAX)
    }

    /// Width in dp.
    pub fn width_dp(&self) -> u32 {
        self.px_to_dp(self.width_px)
    }

    fn px_to_dp(&self, px: u32) -> u32 {
        let scale = u64::from(self.scale_milli.max(1));
        u32::try_from(u64::from(px) * 1000 / scale).unwrap_or(u32::MAX)
    }

    fn dp_to_px(&self, dp: u16) -> u32 {
        u32::try_from(u64::from(dp) * u64::from(self.scale_milli.max(1)) / 1000).unwrap_or(u32::MAX)
    }
}

impl Breakpoint {
    /// Whether `vp` satisfies every bound.
    pub fn matches(&self, vp: &Viewport) -> bool {
        let aspect = vp.aspect_milli();
        let width = vp.width_dp();
        self.min_aspect_milli.is_none_or(|m| aspect >= m)
            && self.max_aspect_milli.is_none_or(|m| aspect < m)
            && self.min_width_dp.is_none_or(|m| width >= m)
            && self.max_width_dp.is_none_or(|m| width < m)
    }
}

/// A computed rectangle, in physical pixels relative to the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

impl Rect {
    /// Whether the two rectangles share any area.
    pub fn intersects(&self, o: &Rect) -> bool {
        let (ax, ay, bx, by) = (
            u64::from(self.x),
            u64::from(self.y),
            u64::from(o.x),
            u64::from(o.y),
        );
        ax < bx + u64::from(o.width)
            && bx < ax + u64::from(self.width)
            && ay < by + u64::from(o.height)
            && by < ay + u64::from(self.height)
    }

    /// Right edge (exclusive), saturating.
    pub fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    /// Bottom edge (exclusive), saturating.
    pub fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }
}

/// Result for one widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// The widget.
    pub widget: WidgetKind,
    /// Its rectangle.
    pub rect: Rect,
    /// `false` if collapsed for lack of space.
    pub visible: bool,
}

/// Result of a layout pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutResult {
    /// Index of the chosen variant.
    pub variant: usize,
    /// One entry per widget of the chosen variant, in order.
    pub placements: Vec<Placement>,
}

/// Splits `total` pixels into `n` tracks separated by `gap`, distributing the
/// remainder one pixel at a time from the start so the tracks fill `total`
/// exactly. Returns `(start, size)` for each track.
fn tracks(total: u32, n: u8, gap: u32) -> Vec<(u32, u32)> {
    let n32 = u32::from(n.max(1));
    let gaps = gap.saturating_mul(n32 - 1);
    let usable = total.saturating_sub(gaps);
    let base = usable / n32;
    let extra = usable % n32;
    let mut out = Vec::with_capacity(usize::from(n));
    let mut pos = 0u32;
    for i in 0..n32 {
        let size = base + u32::from(i < extra);
        out.push((pos, size));
        pos = pos.saturating_add(size).saturating_add(gap);
    }
    out
}

/// Lays out `doc` on `vp`. Call [`LayoutDoc::validate`] first for untrusted
/// documents; on an invalid document the result is still memory-safe and
/// bounded, but widgets outside the grid are reported as hidden.
pub fn compute(doc: &LayoutDoc, vp: &Viewport) -> LayoutResult {
    let Some(last) = doc.variants.len().checked_sub(1) else {
        return LayoutResult {
            variant: 0,
            placements: Vec::new(),
        };
    };
    let index = doc
        .variants
        .iter()
        .position(|v| v.when.matches(vp))
        .unwrap_or(last);
    let Some(variant) = doc.variants.get(index) else {
        return LayoutResult {
            variant: 0,
            placements: Vec::new(),
        };
    };

    let g = variant.grid;
    let pad = vp.dp_to_px(g.padding_dp);
    let gap = vp.dp_to_px(g.gap_dp);
    let inner_w = vp.width_px.saturating_sub(pad.saturating_mul(2));
    let inner_h = vp.height_px.saturating_sub(pad.saturating_mul(2));
    let cols = tracks(inner_w, g.columns, gap);
    let rows = tracks(inner_h, g.rows, gap);
    let has_room = cols.iter().chain(rows.iter()).all(|&(_, size)| size > 0);

    let placements = variant
        .widgets
        .iter()
        .map(|w| {
            let span = |t: &[(u32, u32)], start: u8, len: u8| -> Option<(u32, u32)> {
                let first = t.get(usize::from(start))?;
                let end = usize::from(start).checked_add(usize::from(len.max(1)))? - 1;
                let last = t.get(end)?;
                Some((
                    first.0,
                    last.0.saturating_add(last.1).saturating_sub(first.0),
                ))
            };
            match (
                span(&cols, w.col, w.col_span),
                span(&rows, w.row, w.row_span),
            ) {
                (Some((x, width)), Some((y, height))) => {
                    let rect = Rect {
                        x: pad.saturating_add(x),
                        y: pad.saturating_add(y),
                        width,
                        height,
                    };
                    // A grid with an empty track has no room at all (padding and
                    // gaps exceed the viewport): everything collapses.
                    let visible = has_room
                        && rect.right() <= vp.width_px
                        && rect.bottom() <= vp.height_px
                        && width >= vp.dp_to_px(w.min_width_dp)
                        && height >= vp.dp_to_px(w.min_height_dp);
                    Placement {
                        widget: w.widget,
                        rect,
                        visible,
                    }
                }
                _ => Placement {
                    widget: w.widget,
                    rect: Rect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    },
                    visible: false,
                },
            }
        })
        .collect();
    LayoutResult {
        variant: index,
        placements,
    }
}

impl LayoutDoc {
    /// Checks version, limits, spans and overlaps.
    ///
    /// # Errors
    /// The first violated rule.
    pub fn validate(&self) -> Result<(), ValidationError> {
        use ValidationError::{LabelTooLong, OutOfRange, TooMany};
        if self.version != LAYOUT_VERSION {
            return Err(OutOfRange { field: "version" });
        }
        if self.name.len() > MAX_LABEL_LEN {
            return Err(LabelTooLong { field: "name" });
        }
        if self.variants.is_empty() {
            return Err(OutOfRange { field: "variants" });
        }
        if self.variants.len() > limits::MAX_VARIANTS {
            return Err(TooMany {
                field: "variants",
                len: self.variants.len(),
                max: limits::MAX_VARIANTS,
            });
        }
        self.variants.iter().try_for_each(LayoutVariant::validate)
    }
}

impl LayoutVariant {
    fn validate(&self) -> Result<(), ValidationError> {
        use ValidationError::{LabelTooLong, OutOfRange, TooMany};
        if self.name.len() > MAX_LABEL_LEN {
            return Err(LabelTooLong {
                field: "variant.name",
            });
        }
        let g = self.grid;
        if !(1..=limits::MAX_TRACKS).contains(&g.columns)
            || !(1..=limits::MAX_TRACKS).contains(&g.rows)
        {
            return Err(OutOfRange { field: "grid" });
        }
        if g.gap_dp > limits::MAX_DP || g.padding_dp > limits::MAX_DP {
            return Err(OutOfRange { field: "grid.gap" });
        }
        if self.widgets.len() > limits::MAX_WIDGETS {
            return Err(TooMany {
                field: "widgets",
                len: self.widgets.len(),
                max: limits::MAX_WIDGETS,
            });
        }
        for w in &self.widgets {
            let fits = |start: u8, span: u8, n: u8| {
                span >= 1 && u16::from(start) + u16::from(span) <= u16::from(n)
            };
            if !fits(w.col, w.col_span, g.columns) || !fits(w.row, w.row_span, g.rows) {
                return Err(OutOfRange {
                    field: "widget.span",
                });
            }
            if w.min_width_dp > limits::MAX_DP || w.min_height_dp > limits::MAX_DP {
                return Err(OutOfRange {
                    field: "widget.min_size",
                });
            }
            if w.widget.rows() > limits::MAX_LIST_ROWS {
                return Err(OutOfRange {
                    field: "widget.rows",
                });
            }
        }
        // No two widgets may share a cell.
        for (i, a) in self.widgets.iter().enumerate() {
            for b in self.widgets.iter().skip(i + 1) {
                let end = |start: u8, span: u8| u16::from(start) + u16::from(span);
                let overlap = u16::from(a.col) < end(b.col, b.col_span)
                    && u16::from(b.col) < end(a.col, a.col_span)
                    && u16::from(a.row) < end(b.row, b.row_span)
                    && u16::from(b.row) < end(a.row, a.row_span);
                if overlap {
                    return Err(OutOfRange {
                        field: "widget.overlap",
                    });
                }
            }
        }
        Ok(())
    }
}

/// Shorthand used by the built-in layouts.
const fn slot(widget: WidgetKind, col: u8, row: u8, col_span: u8, row_span: u8) -> WidgetSlot {
    WidgetSlot {
        widget,
        col,
        row,
        col_span,
        row_span,
        min_width_dp: 0,
        min_height_dp: 0,
    }
}

const fn sized(mut s: WidgetSlot, min_width_dp: u16, min_height_dp: u16) -> WidgetSlot {
    s.min_width_dp = min_width_dp;
    s.min_height_dp = min_height_dp;
    s
}

/// The built-in "overview" layout: variants for ultra-wide (≥ 21:9 class),
/// wide (16:9, 16:10), squarish (4:3, 3:2, 5:4) and portrait screens, plus a
/// compact variant for small panels (< 600 dp wide, e.g. the ESP32 480×320).
pub fn default_layout() -> LayoutDoc {
    LayoutDoc {
        version: LAYOUT_VERSION,
        name: String::from("Overview"),
        variants: alloc::vec![
            variant_compact(),
            variant_ultrawide(),
            variant_wide(),
            variant_squarish(),
            variant_portrait(),
        ],
    }
}

fn variant_compact() -> LayoutVariant {
    LayoutVariant {
        name: String::from("compact"),
        when: Breakpoint {
            min_aspect_milli: Some(1000),
            max_width_dp: Some(600),
            ..Breakpoint::default()
        },
        grid: Grid {
            columns: 3,
            rows: 3,
            gap_dp: 4,
            padding_dp: 4,
        },
        widgets: alloc::vec![
            slot(HostInfo, 0, 0, 2, 1),
            slot(Clock, 2, 0, 1, 1),
            slot(CpuGauge, 0, 1, 1, 2),
            slot(Memory, 1, 1, 2, 1),
            slot(Network, 1, 2, 1, 1),
            slot(Temperatures, 2, 2, 1, 1),
        ],
    }
}

fn variant_ultrawide() -> LayoutVariant {
    LayoutVariant {
        name: String::from("ultrawide"),
        when: Breakpoint {
            min_aspect_milli: Some(2200),
            ..Breakpoint::default()
        },
        grid: Grid {
            columns: 8,
            rows: 4,
            gap_dp: 8,
            padding_dp: 8,
        },
        widgets: alloc::vec![
            slot(HostInfo, 0, 0, 2, 1),
            slot(CpuGauge, 0, 1, 1, 2),
            slot(LoadAverage, 1, 1, 1, 1),
            slot(Clock, 1, 2, 1, 1),
            slot(Memory, 0, 3, 2, 1),
            slot(CpuCores, 2, 0, 2, 2),
            slot(CpuHistory, 2, 2, 2, 1),
            slot(MemoryHistory, 2, 3, 2, 1),
            slot(Processes { rows: 12 }, 4, 0, 2, 4),
            slot(Disks { rows: 4 }, 6, 0, 2, 1),
            slot(Network, 6, 1, 1, 1),
            slot(Gpu, 7, 1, 1, 1),
            slot(NetworkHistory, 6, 2, 2, 1),
            slot(Temperatures, 6, 3, 2, 1),
        ],
    }
}

fn variant_wide() -> LayoutVariant {
    LayoutVariant {
        name: String::from("wide"),
        when: Breakpoint {
            min_aspect_milli: Some(1500),
            ..Breakpoint::default()
        },
        grid: Grid {
            columns: 6,
            rows: 4,
            gap_dp: 8,
            padding_dp: 8,
        },
        widgets: alloc::vec![
            slot(HostInfo, 0, 0, 2, 1),
            slot(CpuGauge, 0, 1, 1, 1),
            slot(LoadAverage, 1, 1, 1, 1),
            slot(Memory, 0, 2, 2, 1),
            slot(Gpu, 0, 3, 1, 1),
            slot(Clock, 1, 3, 1, 1),
            sized(slot(CpuCores, 2, 0, 2, 2), 160, 80),
            slot(CpuHistory, 2, 2, 2, 1),
            slot(NetworkHistory, 2, 3, 2, 1),
            sized(slot(Processes { rows: 10 }, 4, 0, 2, 2), 200, 120),
            slot(Disks { rows: 3 }, 4, 2, 2, 1),
            slot(Network, 4, 3, 1, 1),
            slot(Temperatures, 5, 3, 1, 1),
        ],
    }
}

fn variant_squarish() -> LayoutVariant {
    LayoutVariant {
        name: String::from("4:3"),
        when: Breakpoint {
            min_aspect_milli: Some(1000),
            ..Breakpoint::default()
        },
        grid: Grid {
            columns: 4,
            rows: 4,
            gap_dp: 8,
            padding_dp: 8,
        },
        widgets: alloc::vec![
            slot(HostInfo, 0, 0, 2, 1),
            slot(Clock, 2, 0, 1, 1),
            slot(LoadAverage, 3, 0, 1, 1),
            slot(CpuGauge, 0, 1, 1, 1),
            slot(Memory, 1, 1, 1, 1),
            sized(slot(CpuCores, 2, 1, 2, 1), 160, 60),
            slot(CpuHistory, 0, 2, 2, 1),
            sized(slot(Processes { rows: 8 }, 2, 2, 2, 2), 200, 100),
            slot(Network, 0, 3, 1, 1),
            slot(Temperatures, 1, 3, 1, 1),
        ],
    }
}

fn variant_portrait() -> LayoutVariant {
    LayoutVariant {
        name: String::from("portrait"),
        when: Breakpoint::default(),
        grid: Grid {
            columns: 2,
            rows: 6,
            gap_dp: 8,
            padding_dp: 8,
        },
        widgets: alloc::vec![
            slot(HostInfo, 0, 0, 2, 1),
            slot(CpuGauge, 0, 1, 1, 1),
            slot(Memory, 1, 1, 1, 1),
            slot(CpuHistory, 0, 2, 2, 1),
            slot(Network, 0, 3, 1, 1),
            slot(Temperatures, 1, 3, 1, 1),
            sized(slot(Processes { rows: 6 }, 0, 4, 2, 2), 160, 100),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn vp(w: u32, h: u32) -> Viewport {
        Viewport {
            width_px: w,
            height_px: h,
            scale_milli: 1000,
        }
    }

    /// Display profiles from the BRIEF and the common aspect ratios.
    const PROFILES: &[(u32, u32)] = &[
        (320, 240),
        (480, 320),
        (800, 480),
        (1024, 600),
        (1280, 720),
        (1280, 800),
        (1024, 768),
        (1600, 1200),
        (1920, 1080),
        (1920, 1200),
        (2560, 1080),
        (3440, 1440),
        (3840, 2160),
        (720, 1280),
        (1080, 1920),
    ];

    #[test]
    fn default_layout_is_valid() {
        default_layout().validate().unwrap();
    }

    #[test]
    fn variant_selection_per_profile() {
        let doc = default_layout();
        let name = |w, h| {
            let r = compute(&doc, &vp(w, h));
            doc.variants[r.variant].name.clone()
        };
        assert_eq!(name(480, 320), "compact");
        assert_eq!(name(320, 240), "compact");
        assert_eq!(name(1920, 1080), "wide");
        assert_eq!(name(1280, 800), "wide");
        assert_eq!(name(1024, 768), "4:3");
        assert_eq!(name(3440, 1440), "ultrawide");
        assert_eq!(name(2560, 1080), "ultrawide");
        assert_eq!(name(1080, 1920), "portrait");
        // HiDPI: 960×640 px at 2× is 480 dp wide → compact.
        let hidpi = Viewport {
            width_px: 960,
            height_px: 640,
            scale_milli: 2000,
        };
        assert_eq!(doc.variants[compute(&doc, &hidpi).variant].name, "compact");
    }

    fn assert_sane(doc: &LayoutDoc, v: &Viewport) {
        let r = compute(doc, v);
        let visible: Vec<_> = r.placements.iter().filter(|p| p.visible).collect();
        for p in &visible {
            assert!(p.rect.right() <= v.width_px, "{p:?} in {v:?}");
            assert!(p.rect.bottom() <= v.height_px, "{p:?} in {v:?}");
            assert!(p.rect.width > 0 && p.rect.height > 0);
        }
        for (i, a) in visible.iter().enumerate() {
            for b in visible.iter().skip(i + 1) {
                assert!(!a.rect.intersects(&b.rect), "{a:?} overlaps {b:?} in {v:?}");
            }
        }
        assert_eq!(compute(doc, v), r, "layout must be deterministic");
    }

    #[test]
    fn profiles_are_sane() {
        let doc = default_layout();
        for &(w, h) in PROFILES {
            assert_sane(&doc, &vp(w, h));
        }
    }

    #[test]
    fn grid_fills_the_content_box_exactly() {
        // 6 columns, 8 dp padding, 8 dp gap on 1920 px: last column ends at 1912.
        let doc = default_layout();
        let r = compute(&doc, &vp(1920, 1080));
        let right = r.placements.iter().map(|p| p.rect.right()).max().unwrap();
        assert_eq!(right, 1920 - 8);
    }

    #[test]
    fn small_widgets_collapse() {
        let doc = default_layout();
        // "wide" variant on a tiny 16:9 window: processes need 200×120 dp.
        let r = compute(&doc, &vp(600, 338));
        assert_eq!(doc.variants[r.variant].name, "wide");
        let procs = r
            .placements
            .iter()
            .find(|p| matches!(p.widget, WidgetKind::Processes { .. }))
            .unwrap();
        assert!(!procs.visible);
        // …and comes back on a large screen.
        let r = compute(&doc, &vp(1920, 1080));
        assert!(
            r.placements
                .iter()
                .find(|p| matches!(p.widget, WidgetKind::Processes { .. }))
                .unwrap()
                .visible
        );
    }

    #[test]
    fn degenerate_viewports_do_not_panic() {
        let doc = default_layout();
        for v in [vp(0, 0), vp(1, 1), vp(0, 1000), vp(u32::MAX, u32::MAX)] {
            let _ = compute(&doc, &v);
        }
        let empty = LayoutDoc {
            version: LAYOUT_VERSION,
            name: String::new(),
            variants: vec![],
        };
        assert_eq!(compute(&empty, &vp(100, 100)).placements, vec![]);
    }

    #[test]
    fn validation_rejects_bad_documents() {
        let base = default_layout();

        let mut d = base.clone();
        d.version = 99;
        assert!(d.validate().is_err());

        let mut d = base.clone();
        d.variants[0].widgets[0].col = 10; // outside the 3-column grid
        assert_eq!(
            d.validate(),
            Err(ValidationError::OutOfRange {
                field: "widget.span"
            })
        );

        let mut d = base.clone();
        d.variants[0].widgets[1] = d.variants[0].widgets[0]; // same cells
        assert_eq!(
            d.validate(),
            Err(ValidationError::OutOfRange {
                field: "widget.overlap"
            })
        );

        let mut d = base.clone();
        d.variants[0].grid.columns = 0;
        assert!(d.validate().is_err());

        let mut d = base.clone();
        d.variants[0].widgets[0].col_span = 0;
        assert!(d.validate().is_err());

        let mut d = base.clone();
        d.variants = vec![d.variants[0].clone(); limits::MAX_VARIANTS + 1];
        assert!(matches!(d.validate(), Err(ValidationError::TooMany { .. })));

        let mut d = base;
        d.variants[0].widgets[0].widget = WidgetKind::Processes { rows: 200 };
        assert!(d.validate().is_err());
    }

    #[test]
    fn tracks_distribute_remainder() {
        assert_eq!(tracks(10, 3, 0), vec![(0, 4), (4, 3), (7, 3)]);
        assert_eq!(tracks(10, 3, 2), vec![(0, 2), (4, 2), (8, 2)]);
        assert_eq!(tracks(3, 4, 1), vec![(0, 0), (1, 0), (2, 0), (3, 0)]);
    }
}
