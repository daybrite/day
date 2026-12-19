// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! A Qt item view row: compact, 8px sides and 28px tall.

use day_spec::{Font, Insets, RowMetrics, ToolkitMetrics};

pub(super) const METRICS: ToolkitMetrics = ToolkitMetrics {
    list_row: RowMetrics {
        insets: Insets::symmetric(8.0, 4.0),
        min_height: 28.0,
    },
    ..ToolkitMetrics::DEFAULT
};

/// Initial estimate for a self-sizing row, replaced once the content has been measured.
pub(super) const ROW_ESTIMATE: f64 = 44.0;

/// Point size + the style's inherent weight for a logical [`Font`] (Qt has no semantic text styles;
/// we approximate the platform typographic scale, matching Apple's text-style sizes for consistency).
/// Public for standalone pieces (docs/extending.md), which have to resolve the same scale.
#[must_use]
#[expect(
    clippy::match_same_arms,
    reason = "one row per text style, in the order of the type scale it approximates"
)]
pub fn qt_style(f: Font) -> (f64, day_spec::FontWeight) {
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
