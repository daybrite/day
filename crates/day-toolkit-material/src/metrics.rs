// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Material 3 single-line list item. Controls share the 48 dp touch target.

use day_spec::{Font, Insets, RowMetrics, ToolkitMetrics};

pub(super) const TOUCH_TARGET_DP: i32 = 48;

pub(super) const METRICS: ToolkitMetrics = ToolkitMetrics {
    list_row: RowMetrics {
        insets: Insets::symmetric(16.0, 8.0),
        min_height: 56.0,
    },
    form: day_spec::FormMetrics {
        card_radius: 12.0,
        trailing_min_height: TOUCH_TARGET_DP as f64,
        ..ToolkitMetrics::DEFAULT.form
    },
    search_bar: day_spec::SearchBarMetrics {
        leading_size: TOUCH_TARGET_DP as f64,
        ..ToolkitMetrics::DEFAULT.search_bar
    },
    ..ToolkitMetrics::DEFAULT
};

/// A semantic [`Font`]'s role in Material's type scale (docs/text.md): the
/// size in **sp**, the role's weight, its line height in sp and its tracking in sp.
/// `None` for a font with a size of its own.
///
/// | Day | Material role | sp / line | weight |
/// |---|---|---|---|
/// | `LargeTitle` | headlineLarge | 32 / 40 | 400 |
/// | `Title` | headlineMedium | 28 / 36 | 400 |
/// | `Title2`, `Title3` | titleLarge | 22 / 28 | 400 |
/// | `Headline` | titleMedium | 16 / 24 | 500 |
/// | `Body`, `Callout` | bodyLarge | 16 / 24 | 400 |
/// | `Subheadline`, `Footnote` | bodyMedium | 14 / 20 | 400 |
/// | `Caption` | bodySmall | 12 / 16 | 400 |
/// | `Caption2` | labelSmall | 11 / 16 | 500 |
///
/// Material has eight sizes where the semantic set names eleven, so neighbors share a
/// role: the two that differ by a point on Apple's scale land on the same step here.
#[must_use]
pub fn font_role(f: Font) -> Option<(f32, day_spec::FontWeight, f32, f32)> {
    use day_spec::MaterialType as M;
    let role = match f {
        Font::LargeTitle => M::HEADLINE_LARGE,
        Font::Title => M::HEADLINE_MEDIUM,
        Font::Title2 | Font::Title3 => M::TITLE_LARGE,
        Font::Headline => M::TITLE_MEDIUM,
        Font::Body | Font::Callout => M::BODY_LARGE,
        Font::Subheadline | Font::Footnote => M::BODY_MEDIUM,
        Font::Caption => M::BODY_SMALL,
        Font::Caption2 => M::LABEL_SMALL,
        Font::System(_) | Font::Custom(..) => return None,
    };
    Some((
        role.size as f32,
        role.weight,
        role.line_height as f32,
        role.tracking as f32,
    ))
}

/// Size (in **sp**, which scales with Settings ▸ Display ▸ Font size, the Android
/// accessibility text scale) + the style's inherent weight for a logical [`Font`]:
/// Material's type scale ([`font_role`]). Public for standalone pieces
/// (docs/extending.md), which resolve the same scale.
#[must_use]
pub fn font_style(f: Font) -> (f32, day_spec::FontWeight) {
    match (font_role(f), f) {
        (Some((sp, weight, ..)), _) => (sp, weight),
        (None, Font::System(pt) | Font::Custom(_, pt)) => {
            (pt as f32, day_spec::FontWeight::Regular)
        }
        // `font_role` answers every semantic font; this arm keeps the match total.
        (None, _) => (16.0, day_spec::FontWeight::Regular),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_text_and_composed_labels_share_the_material_scale() {
        assert_eq!(
            font_style(Font::Body),
            (16.0, day_spec::FontWeight::Regular)
        );
        assert_eq!(font_role(Font::Caption).unwrap().2, 16.0);
        assert_eq!(font_role(Font::System(21.0)), None);
        assert_eq!(font_style(Font::System(21.0)).0, 21.0);
    }

    #[test]
    fn a_search_action_reserves_one_control_in_a_single_line_bar() {
        let bar = METRICS.search_bar;
        assert_eq!(bar.leading_size, f64::from(TOUCH_TARGET_DP));
        assert_eq!(bar.leading_size, METRICS.form.trailing_min_height);
        assert_eq!(
            bar.leading_size + bar.insets.top + bar.insets.bottom,
            METRICS.list_row.min_height
        );
    }
}
