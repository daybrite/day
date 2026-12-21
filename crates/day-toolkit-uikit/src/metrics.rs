// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! UIKit measures real cells at layout time. These are the fallback margins and height.

use day_spec::{Insets, RowMetrics, ToolkitMetrics};

pub(super) const TOUCH_TARGET: f64 = 44.0;
pub(super) const CELL: RowMetrics = RowMetrics {
    insets: Insets::symmetric(16.0, 11.0),
    min_height: TOUCH_TARGET,
};

const CLASSIC: ToolkitMetrics = ToolkitMetrics {
    stack_spacing: 8.0,
    list_row: CELL,
    form: day_spec::FormMetrics {
        // An inset section uses the inset-grouped content margin inside
        // its card. Plain list cells still follow the actual table margins.
        grouped_row: RowMetrics {
            // A classic grouped accessory (for example a color swatch) can
            // fit inside a one-line row even if it is taller than the label.
            insets: Insets::symmetric(20., 6.),
            ..CELL
        },
        heading: day_spec::SectionHeading::UppercaseFootnote,
        page_insets: Insets::symmetric(20., 16.),
        section_gap: 34.,
        note_gap: 7.,
        symbol_indent: 44.,
        symbol_gap: 16.,

        trailing_min_height: TOUCH_TARGET,
        switch_row: day_spec::SwitchRowHeight::TouchTarget,
        ..ToolkitMetrics::DEFAULT.form
    },
    search_bar: day_spec::SearchBarMetrics {
        leading_size: TOUCH_TARGET,
        ..ToolkitMetrics::DEFAULT.search_bar
    },
    ..ToolkitMetrics::DEFAULT
};

// UIKit does not expose the corner radius of an inset-grouped section. Measured on iOS 26.
const GLASS: ToolkitMetrics = ToolkitMetrics {
    form: day_spec::FormMetrics {
        heading: day_spec::SectionHeading::Headline,
        page_insets: Insets::symmetric(16., 10.),
        section_gap: 28.,
        note_gap: 10.,
        symbol_indent: 40.,
        card_radius: 26.0,
        switch_row: day_spec::SwitchRowHeight::Native,
        ..CLASSIC.form
    },
    ..CLASSIC
};

pub(super) fn for_os(glass: bool) -> &'static ToolkitMetrics {
    if glass { &GLASS } else { &CLASSIC }
}

#[cfg(target_os = "ios")]
/// The iOS native semantic text style for a logical [`Font`] (`None` for a custom size).
/// `UIFont.preferredFont(forTextStyle:)` IS Dynamic Type — it scales with the user's chosen text
/// size in Settings ▸ Accessibility ▸ Display & Text Size ▸ Larger Text.
pub(super) fn text_style(f: day_spec::Font) -> Option<&'static objc2_ui_kit::UIFontTextStyle> {
    use day_spec::Font;
    use objc2_ui_kit::*;
    // SAFETY: unaudited Apple API; live operands on the main thread (crate note "Unsafe calls").
    unsafe {
        Some(match f {
            Font::LargeTitle => UIFontTextStyleLargeTitle,
            Font::Title => UIFontTextStyleTitle1,
            Font::Title2 => UIFontTextStyleTitle2,
            Font::Title3 => UIFontTextStyleTitle3,
            Font::Headline => UIFontTextStyleHeadline,
            Font::Subheadline => UIFontTextStyleSubheadline,
            Font::Body => UIFontTextStyleBody,
            Font::Callout => UIFontTextStyleCallout,
            Font::Footnote => UIFontTextStyleFootnote,
            Font::Caption => UIFontTextStyleCaption1,
            Font::Caption2 => UIFontTextStyleCaption2,
            Font::System(_) | Font::Custom(..) => return None,
        })
    }
}

/// Weighted semantic fonts and text scale must share UIKit's own base size
/// at the Large content category, including on future system releases.
#[cfg(target_os = "ios")]
pub(super) fn default_size(style: &objc2_ui_kit::UIFontTextStyle) -> f64 {
    use objc2_ui_kit::{UIContentSizeCategoryLarge, UIFont, UITraitCollection};
    // SAFETY: UIKit owns the static category. The collection and preferred font
    // remain live until after the point size is read on the main thread.
    unsafe {
        let large = UITraitCollection::traitCollectionWithPreferredContentSizeCategory(
            UIContentSizeCategoryLarge,
        );
        UIFont::preferredFontForTextStyle_compatibleWithTraitCollection(style, Some(&large))
            .pointSize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_generation_changes_grouped_shape_and_switch_height() {
        let classic = for_os(false);
        assert_eq!(classic.form.card_radius, 10.0);
        assert_eq!(
            classic.form.switch_row,
            day_spec::SwitchRowHeight::TouchTarget
        );
        let glass = for_os(true);
        assert_eq!(glass.form.switch_row, day_spec::SwitchRowHeight::Native);
        assert_eq!(glass.form.card_radius, 26.);
        assert_eq!(
            classic.form.heading,
            day_spec::SectionHeading::UppercaseFootnote
        );
        assert_eq!(glass.form.heading, day_spec::SectionHeading::Headline);
        assert_eq!(classic.form.symbol_indent, 44.);
        assert_eq!(glass.form.symbol_indent, 40.);
        assert_eq!(classic.list_row, glass.list_row);
        assert_eq!(
            classic.search_bar.leading_size,
            classic.form.trailing_min_height
        );
    }
}
