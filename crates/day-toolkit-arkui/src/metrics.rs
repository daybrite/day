// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! A HarmonyOS list item: 12vp sides, 48vp tall for a single line.

use day_spec::{Font, FontSpec, Insets, RowMetrics, ToolkitMetrics};

pub(super) const METRICS: ToolkitMetrics = ToolkitMetrics {
    list_row: RowMetrics {
        insets: Insets::symmetric(12.0, 8.0),
        min_height: 48.0,
    },
    ..ToolkitMetrics::DEFAULT
};

/// Height of the composed bottom bar, in vp (HarmonyOS's tab-bar metric).
pub(super) const NAV_BAR_H: f64 = 56.0;

/// The rail's width (Medium): an icon over a short label per destination.
pub(super) const NAV_RAIL_W: f64 = 80.0;
pub(super) const NAV_RAIL_ITEM_H: f64 = 64.0;

/// The sidebar's width (Expanded): an icon beside a label per destination.
pub(super) const NAV_SIDEBAR_W: f64 = 240.0;
pub(super) const NAV_SIDEBAR_ITEM_H: f64 = 48.0;

/// Semantic [`Font`] → a vp point size (ArkUI's default length unit is vp ≈ day points).
/// Public for standalone pieces (docs/extending.md), which resolve the same scale.
#[must_use]
pub fn font_vp(f: FontSpec) -> f64 {
    match f.style {
        Font::LargeTitle => 34.0,
        Font::Title => 28.0,
        Font::Title2 => 22.0,
        Font::Title3 => 20.0,
        #[expect(
            clippy::match_same_arms,
            reason = "one row per text style, in the order of the type scale it mirrors"
        )]
        Font::Headline => 17.0,
        Font::Body => 17.0,
        Font::Callout => 16.0,
        Font::Subheadline => 15.0,
        Font::Footnote => 13.0,
        Font::Caption => 12.0,
        Font::Caption2 => 11.0,
        Font::System(pt) | Font::Custom(_, pt) => pt,
    }
}
