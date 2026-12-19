// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! A WinUI `ListViewItem`: 12px horizontal padding and a 40px minimum height.

use day_spec::{Font, Insets, RowMetrics, ToolkitMetrics};
use std::os::raw::c_int;

pub(super) const METRICS: ToolkitMetrics = ToolkitMetrics {
    list_row: RowMetrics {
        insets: Insets::symmetric(12.0, 0.0),
        min_height: 40.0,
    },
    expander: day_spec::ExpanderMetrics {
        border: 1.0,
        match_header_height: true,
        insets: Insets::symmetric(12.0, 8.0),
    },
    ..ToolkitMetrics::DEFAULT
};

/// Fixed height (pt) of the `NavigationView` `PaneHeader` that hosts day's sidebar header piece
/// (logo + app title) — a bare Canvas has no desired size, so the slot needs an explicit one.
pub(super) const NAV_PANE_HEADER_H: c_int = 60;

/// Day font intents → (XAML `FontSize` in DIPs, bold).
/// Point size + the style's inherent weight for a logical [`Font`]. XAML's `TextBlock.FontSize`
/// auto-scales with the OS text-scale-factor (Settings ▸ Accessibility ▸ Text size), so these sizes
/// honor accessibility.
///
/// The sizes are the Windows 11 (Fluent) type ramp WinUI's own text styles use, so a Day label
/// sits beside the controls' text as a native one would: Caption 12, Body 14 (the controls'
/// `ControlContentThemeFontSize`), `BodyStrong` 14 semibold, `BodyLarge` 18, Subtitle 20 semibold,
/// Title 28 semibold. Fluent has nothing below 12 px; Caption2 alone goes to 11, as the
/// smallest Windows UI text (the taskbar clock's) does.
pub(super) fn xaml_style(f: Font) -> (f64, day_spec::FontWeight) {
    use day_spec::FontWeight::{Regular, Semibold};
    match f {
        Font::LargeTitle => (28.0, Semibold), // TitleTextBlockStyle
        Font::Title => (20.0, Semibold),      // SubtitleTextBlockStyle
        Font::Title2 => (18.0, Regular),      // BodyLargeTextBlockStyle
        Font::Title3 => (16.0, Semibold),
        Font::Headline => (14.0, Semibold), // BodyStrongTextBlockStyle
        Font::Subheadline | Font::Footnote | Font::Caption => (12.0, Regular), // CaptionTextBlockStyle
        Font::Body => (14.0, Regular),                                         // BodyTextBlockStyle
        Font::Callout => (13.0, Regular),
        Font::Caption2 => (11.0, Regular),
        Font::System(pt) | Font::Custom(_, pt) => (pt, Regular),
    }
}
