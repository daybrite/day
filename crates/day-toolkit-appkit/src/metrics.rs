// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! A macOS table row: the dense rows of a Finder or Mail list, 28pt for an icon and a line of body text.

use day_spec::{Font, Insets, RowMetrics, ToolkitMetrics};

pub(super) const METRICS: ToolkitMetrics = ToolkitMetrics {
    stack_spacing: 8.0,
    list_row: RowMetrics {
        insets: Insets::symmetric(8.0, 4.0),
        min_height: 28.0,
    },
    ..ToolkitMetrics::DEFAULT
};

/// The macOS native semantic text style for a logical [`Font`] (`None` for a custom size).
/// `NSFont.preferredFont(forTextStyle:)` gives the OS's own typography, tracking the system settings.
pub(super) fn text_style(f: Font) -> Option<&'static objc2_app_kit::NSFontTextStyle> {
    use objc2_app_kit::*;
    // SAFETY: unaudited Apple API; live operands on the main thread (crate note "Unsafe calls").
    unsafe {
        Some(match f {
            Font::LargeTitle => NSFontTextStyleLargeTitle,
            Font::Title => NSFontTextStyleTitle1,
            Font::Title2 => NSFontTextStyleTitle2,
            Font::Title3 => NSFontTextStyleTitle3,
            Font::Headline => NSFontTextStyleHeadline,
            Font::Subheadline => NSFontTextStyleSubheadline,
            Font::Body => NSFontTextStyleBody,
            Font::Callout => NSFontTextStyleCallout,
            Font::Footnote => NSFontTextStyleFootnote,
            Font::Caption => NSFontTextStyleCaption1,
            Font::Caption2 => NSFontTextStyleCaption2,
            Font::System(_) | Font::Custom(..) => return None,
        })
    }
}

// Whole points on a 1x display keep subsequent rows on pixel boundaries.
pub(super) fn label_spacing(points: f64, leading: f64) -> day_spec::LabelSpacing {
    let spacing = day_spec::LabelSpacing::from_em(points, leading);
    day_spec::LabelSpacing {
        above: spacing.above.round(),
        below: spacing.below.round(),
        after_text: spacing.after_text.round(),
    }
}

/// Initial estimate for a self-sizing row, replaced once the content has been measured.
pub(super) const ROW_ESTIMATE: f64 = 44.0;

/// Height of the stack-nav back header while a pushed page is showing.
pub(super) const NAV_HEADER_H: f64 = 34.0;

/// A tabs host's `NSTabView` margins inside its pane: the sides and the foot, and the top —
/// deeper, since the tabs themselves stand about a segment's height above the bezel.
pub(super) const NAV_TABVIEW_INSET: f64 = 12.0;

pub(super) const NAV_TABVIEW_INSET_TOP: f64 = 8.0;

/// The corner radius of the tint painted behind a tinted button's bezel: the rounded push
/// bezel's own, so the fill reads as the bezel rather than as a box around it.
pub(super) const TINT_CORNER_RADIUS: f64 = 6.0;
