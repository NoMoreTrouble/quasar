//! Theme tokens: palette, typography, radii and spacing, as data.
//!
//! Colours serialise as `"#rrggbb"` in human-readable formats (RON, JSON) and
//! as a compact `u32` in postcard. See `docs/theming.md`.

use alloc::string::String;
use core::fmt;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::metrics::{ValidationError, limits::MAX_LABEL_LEN};

/// Current version of the theme format.
pub const THEME_VERSION: u16 = 1;

/// An opaque sRGB colour, `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(pub u32);

impl Color {
    /// Builds a colour from its components.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(((r as u32) << 16) | ((g as u32) << 8) | b as u32)
    }

    /// `(r, g, b)` components.
    pub const fn components(self) -> (u8, u8, u8) {
        (
            ((self.0 >> 16) & 0xFF) as u8,
            ((self.0 >> 8) & 0xFF) as u8,
            (self.0 & 0xFF) as u8,
        )
    }

    /// Parses `#rrggbb` (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok().map(Self)
    }

    /// WCAG 2.x relative luminance (0 = black, 1 = white).
    #[cfg(any(test, feature = "std"))]
    pub fn relative_luminance(self) -> f32 {
        fn channel(c: u8) -> f32 {
            let c = f32::from(c) / 255.0;
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        let (r, g, b) = self.components();
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    }

    /// WCAG 2.x contrast ratio between two colours (1–21).
    #[cfg(any(test, feature = "std"))]
    pub fn contrast_ratio(self, other: Color) -> f32 {
        let (a, b) = (self.relative_luminance(), other.relative_luminance());
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:06x}", self.0 & 0x00FF_FFFF)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            s.collect_str(self)
        } else {
            s.serialize_u32(self.0)
        }
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Color;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a colour as \"#rrggbb\" or 0xRRGGBB")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Color, E> {
                Color::parse(v).ok_or_else(|| E::invalid_value(de::Unexpected::Str(v), &self))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Color, E> {
                u32::try_from(v)
                    .ok()
                    .filter(|v| *v <= 0x00FF_FFFF)
                    .map(Color)
                    .ok_or_else(|| E::invalid_value(de::Unexpected::Unsigned(v), &self))
            }
        }
        if d.is_human_readable() {
            d.deserialize_str(V)
        } else {
            d.deserialize_u32(V)
        }
    }
}

/// A complete theme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    /// Format version ([`THEME_VERSION`]).
    pub version: u16,
    /// Display name.
    pub name: String,
    /// Colours.
    pub palette: Palette,
    /// Font sizes.
    pub typography: Typography,
    /// Corner radius of widget cards, dp.
    pub radius_dp: u16,
    /// Inner spacing of widget cards, dp.
    pub spacing_dp: u16,
}

/// Colour tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    /// Window background.
    pub background: Color,
    /// Widget card background.
    pub surface: Color,
    /// Card borders, gauge tracks, grid lines.
    pub border: Color,
    /// Primary text and values.
    pub text: Color,
    /// Labels and secondary text.
    pub text_muted: Color,
    /// Primary data colour (gauges, sparklines).
    pub accent: Color,
    /// Secondary data colour (e.g. transmit vs receive).
    pub accent_alt: Color,
    /// Healthy state.
    pub good: Color,
    /// Warning state.
    pub warning: Color,
    /// Critical state.
    pub critical: Color,
}

/// Font sizes: a base size and percentages for the other roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Typography {
    /// Body text size, dp.
    pub base_size_dp: u16,
    /// Widget titles, % of base.
    pub title_pct: u16,
    /// Big values (gauge centre), % of base.
    pub value_pct: u16,
    /// Small print, % of base.
    pub small_pct: u16,
}

impl Theme {
    /// Checks version and ranges.
    ///
    /// # Errors
    /// The first violated rule.
    pub fn validate(&self) -> Result<(), ValidationError> {
        use ValidationError::{LabelTooLong, OutOfRange};
        if self.version != THEME_VERSION {
            return Err(OutOfRange { field: "version" });
        }
        if self.name.len() > MAX_LABEL_LEN {
            return Err(LabelTooLong { field: "name" });
        }
        let t = self.typography;
        if !(6..=64).contains(&t.base_size_dp) {
            return Err(OutOfRange {
                field: "typography.base_size_dp",
            });
        }
        for pct in [t.title_pct, t.value_pct, t.small_pct] {
            if !(50..=500).contains(&pct) {
                return Err(OutOfRange {
                    field: "typography.pct",
                });
            }
        }
        if self.radius_dp > 64 || self.spacing_dp > 64 {
            return Err(OutOfRange {
                field: "radius/spacing",
            });
        }
        // Colours are 24-bit; reject stray high bits from hand-built values.
        let p = self.palette;
        let all = [
            p.background,
            p.surface,
            p.border,
            p.text,
            p.text_muted,
            p.accent,
            p.accent_alt,
            p.good,
            p.warning,
            p.critical,
        ];
        if all.iter().any(|c| c.0 > 0x00FF_FFFF) {
            return Err(OutOfRange { field: "palette" });
        }
        Ok(())
    }
}

const fn typography() -> Typography {
    Typography {
        base_size_dp: 14,
        title_pct: 85,
        value_pct: 200,
        small_pct: 80,
    }
}

/// Built-in dark theme (default).
pub fn dark() -> Theme {
    Theme {
        version: THEME_VERSION,
        name: String::from("Dark"),
        palette: Palette {
            background: Color(0x0d_1117),
            surface: Color(0x16_1b22),
            border: Color(0x30_363d),
            text: Color(0xe6_edf3),
            text_muted: Color(0x9b_a3ad),
            accent: Color(0x58_a6ff),
            accent_alt: Color(0xbc_8cff),
            good: Color(0x3f_b950),
            warning: Color(0xd2_9922),
            critical: Color(0xf8_5149),
        },
        typography: typography(),
        radius_dp: 8,
        spacing_dp: 8,
    }
}

/// Built-in light theme.
pub fn light() -> Theme {
    Theme {
        version: THEME_VERSION,
        name: String::from("Light"),
        palette: Palette {
            background: Color(0xf6_f8fa),
            surface: Color(0xff_ffff),
            border: Color(0xd0_d7de),
            text: Color(0x1f_2328),
            text_muted: Color(0x59_636e),
            accent: Color(0x09_69da),
            accent_alt: Color(0x82_50df),
            good: Color(0x1a_7f37),
            warning: Color(0x9a_6700),
            critical: Color(0xcf_222e),
        },
        typography: typography(),
        radius_dp: 8,
        spacing_dp: 8,
    }
}

/// Built-in high-contrast theme (WCAG AAA for text).
pub fn high_contrast() -> Theme {
    Theme {
        version: THEME_VERSION,
        name: String::from("High contrast"),
        palette: Palette {
            background: Color(0x00_0000),
            surface: Color(0x00_0000),
            border: Color(0xff_ffff),
            text: Color(0xff_ffff),
            text_muted: Color(0xe0_e0e0),
            accent: Color(0x00_e5ff),
            accent_alt: Color(0xff_d700),
            good: Color(0x00_ff7f),
            warning: Color(0xff_d400),
            critical: Color(0xff_8080),
        },
        typography: Typography {
            base_size_dp: 16,
            ..typography()
        },
        radius_dp: 0,
        spacing_dp: 8,
    }
}

/// All built-in themes, default first.
pub fn builtin() -> [Theme; 3] {
    [dark(), light(), high_contrast()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn color_parse_and_display() {
        assert_eq!(Color::parse("#0D1117"), Some(Color(0x0d_1117)));
        assert_eq!(Color::parse("#0d1117").unwrap().to_string(), "#0d1117");
        assert_eq!(Color::rgb(1, 2, 3), Color(0x01_0203));
        assert_eq!(Color(0x01_0203).components(), (1, 2, 3));
        for bad in ["0d1117", "#0d111", "#0d11177", "#gg0000", "", "#"] {
            assert_eq!(Color::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn color_postcard_is_compact() {
        let bytes = postcard::to_allocvec(&Color(0xff_ffff)).unwrap();
        assert!(bytes.len() <= 4);
        assert_eq!(
            postcard::from_bytes::<Color>(&bytes).unwrap(),
            Color(0xff_ffff)
        );
        // Out-of-range values are rejected.
        let bytes = postcard::to_allocvec(&0x0100_0000u32).unwrap();
        assert!(postcard::from_bytes::<Color>(&bytes).is_err());
    }

    #[test]
    fn wcag_reference_values() {
        let (black, white) = (Color(0), Color(0xff_ffff));
        assert!((black.contrast_ratio(white) - 21.0).abs() < 0.01);
        assert!((white.contrast_ratio(white) - 1.0).abs() < 0.001);
    }

    #[test]
    fn builtin_themes_are_valid() {
        for t in builtin() {
            t.validate().unwrap();
        }
    }

    /// WCAG 2.1 AA: 4.5:1 for text, 3:1 for UI components and graphics
    /// (1.4.3, 1.4.11). The high-contrast theme must reach AAA (7:1) for text.
    #[test]
    fn builtin_themes_meet_wcag() {
        for t in builtin() {
            let p = t.palette;
            let text_min = if t.name == "High contrast" { 7.0 } else { 4.5 };
            for bg in [p.background, p.surface] {
                for (role, fg, min) in [
                    ("text", p.text, text_min),
                    ("text_muted", p.text_muted, text_min),
                    ("accent", p.accent, 3.0),
                    ("accent_alt", p.accent_alt, 3.0),
                    ("good", p.good, 3.0),
                    ("warning", p.warning, 3.0),
                    ("critical", p.critical, 3.0),
                ] {
                    let ratio = fg.contrast_ratio(bg);
                    assert!(
                        ratio >= min,
                        "{}: {role} {fg} on {bg} = {ratio:.2} < {min}",
                        t.name
                    );
                }
            }
        }
    }

    #[test]
    fn validation_rejects_bad_themes() {
        let mut t = dark();
        t.typography.base_size_dp = 1;
        assert!(t.validate().is_err());
        let mut t = dark();
        t.palette.text = Color(0x0100_0000);
        assert!(t.validate().is_err());
        let mut t = dark();
        t.version = 2;
        assert!(t.validate().is_err());
    }
}
