// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! A GNOME list row: 12px sides, as Adwaita pads its rich lists, and 44px tall.

use day_spec::{Font, Insets, RowMetrics, ToolkitMetrics};

pub(super) const METRICS: ToolkitMetrics = ToolkitMetrics {
    list_row: RowMetrics {
        insets: Insets::symmetric(12.0, 8.0),
        min_height: 44.0,
    },
    ..ToolkitMetrics::DEFAULT
};

/// Display size of a sidebar or toolbar template glyph.
pub(super) const ICON_PX: i32 = 20;

/// The height libadwaita's header bar takes when it cannot be measured yet.
pub(super) const HEADER_BAR_FALLBACK_H: f64 = 47.0;

/// The narrowest an inspector panel can be dragged.
pub(super) const INSPECTOR_MIN_W: f64 = 160.0;

/// The width libadwaita gives an `AdwPreferencesDialog` (its `content-width` default).
pub(super) const ADW_PREFERENCES_WIDTH: f64 = 640.0;

/// The `gtk-xft-dpi` a desktop sets at its default text size: GDK's macOS backend reports 72
/// (one point is one pixel there); X11 and Wayland desktops start at 96 and grow it with the
/// text-scaling factor.
pub(super) const DEFAULT_FONT_DPI: f64 = if cfg!(target_os = "macos") {
    72.0
} else {
    96.0
};

/// The sidebar's opening width; the divider moves it between `NAV_SIDEBAR_MIN_W` and
/// `NAV_SIDEBAR_MAX_W`.
pub(super) const NAV_SIDEBAR_W: f64 = day_spec::NAV_SIDEBAR_WIDTH;

/// The room a collapsed sidebar waits for before coming back, past its own width: a resize
/// that stops exactly at the threshold flips neither way, and one that crosses it does not
/// oscillate.
pub(super) const NAV_REVEAL_SLACK: i32 = 24;

/// Point size + the style's inherent weight for a logical [`Font`]. Public for standalone pieces
/// (docs/extending.md), which have to resolve the same scale their labels do. GTK has no semantic text styles,
/// so we approximate the platform typographic scale (matching the Apple text-style sizes for cross-
/// platform consistency). Pango point sizes are rendered through the Xft DPI, which GNOME's
/// text-scaling-factor (Settings ▸ Accessibility ▸ Large Text) feeds — so these scale for accessibility.
#[must_use]
#[expect(
    clippy::match_same_arms,
    reason = "one row per text style, in the order of the type scale it approximates"
)]
pub fn gtk_style(f: Font) -> (f64, day_spec::FontWeight) {
    use day_spec::FontWeight::{Regular, Semibold};
    match f {
        Font::LargeTitle => (26.0, Regular),
        Font::Title => (22.0, Regular),
        Font::Title2 => (17.0, Regular),
        Font::Title3 => (15.0, Regular),
        Font::Headline => (13.0, Semibold),
        Font::Subheadline => (11.0, Regular),
        Font::Body => (13.0, Regular),
        Font::Callout => (12.0, Regular),
        Font::Footnote => (10.0, Regular),
        Font::Caption => (10.0, Regular),
        Font::Caption2 => (10.0, Regular),
        Font::System(pt) | Font::Custom(_, pt) => (pt, Regular),
    }
}
