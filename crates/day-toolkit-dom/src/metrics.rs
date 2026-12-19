// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! A web list row sized for touch: 16px sides, 44px tall.

use day_spec::{Font, Insets, RowMetrics, ToolkitMetrics};

pub(super) const METRICS: ToolkitMetrics = ToolkitMetrics {
    list_row: RowMetrics {
        insets: Insets::symmetric(16.0, 10.0),
        min_height: 44.0,
    },
    ..ToolkitMetrics::DEFAULT
};

/// The grabber strip above a half sheet's content, in CSS px (`.day-cover.day-half`'s
/// `padding-top` in day.css).
pub(super) const HALF_SHEET_GRABBER: f64 = 20.0;

pub(super) fn font_rem(style: Font) -> (f64, u32) {
    match style {
        Font::LargeTitle => (2.0, 700),
        Font::Title => (1.625, 700),
        Font::Title2 => (1.25, 600),
        Font::Title3 => (1.125, 600),
        Font::Headline => (1.0, 600),
        Font::Subheadline => (0.875, 400),
        Font::Body => (1.0, 400),
        Font::Callout => (0.9375, 400),
        Font::Footnote => (0.8125, 400),
        Font::Caption => (0.75, 400),
        Font::Caption2 => (0.6875, 400),
        // An explicit point size means that many px at the default preference (matching the
        // Apple pt == logical-px convention) — expressed in rem so it still scales with the
        // browser preference, per docs/text.md's rule that custom sizes never opt out.
        Font::System(pt) | Font::Custom(_, pt) => (pt / 16.0, 400),
    }
}
