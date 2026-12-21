// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Toolkit defaults for layout shared between the engine, composed pieces and native controls.
//! Values are in logical units. The profile applies to a mount. A label's current font, the
//! margins of a particular table and other live measurements stay on [`crate::Toolkit`].

use crate::{Insets, RowMetrics};

/// The layout choices a toolkit makes before measuring any particular view.
/// Start with [`Self::DEFAULT`] and override only the roles that differ on the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolkitMetrics {
    /// Gap between ordinary stack children and minimum length of a flexible spacer.
    pub stack_spacing: f64,
    /// The implicit inset of a piece using `.padded()`.
    pub content_insets: Insets,
    /// Row geometry before the native list supplies any view-specific adjustments.
    pub list_row: RowMetrics,
    /// Section cards and label/control pairs.
    pub form: FormMetrics,
    /// Search field with leading and trailing controls.
    pub search_bar: SearchBarMetrics,
    /// Geometry of the composed numeric stepper.
    pub stepper: StepperMetrics,
    /// Native expanders that host their own body.
    pub expander: ExpanderMetrics,
}

/// Height of a labeled switch in a list or grouped section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchRowHeight {
    /// The enclosing row supplies its usual vertical padding around both views.
    #[default]
    Content,
    /// A single line and its switch share the minimum touch height.
    TouchTarget,
    /// Use the native one-line content height, including its text margins.
    Native,
}

/// Typography of a grouped section's title. Footers keep the footnote style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionHeading {
    Footnote,
    UppercaseFootnote,
    Headline,
}

/// Geometry shared by the form, its sections and standalone labeled rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FormMetrics {
    /// Title treatment for grouped cards.
    pub heading: SectionHeading,
    /// Page margins of an inset form, independent of row padding.
    pub page_insets: Insets,
    /// Minimum space for a leading symbol, including the gap to the text.
    pub symbol_indent: f64,
    /// Minimum gap between a leading symbol and its text.
    pub symbol_gap: f64,
    /// Vertical gap between sections.
    pub section_gap: f64,
    /// Radius of a rounded section surface.
    pub card_radius: f64,
    /// Insets inside a panel without grouped rows.
    pub panel_insets: Insets,
    /// Vertical gap between controls inside a panel.
    pub panel_gap: f64,
    /// Distance from a heading or footer to the card.
    pub note_gap: f64,
    /// Horizontal inset of a panel's footer. The panel title stays flush.
    pub footer_inset: f64,
    /// Default grouped row, including the side margins used by headings and footers.
    pub grouped_row: RowMetrics,
    /// Minimum standalone height of a trailing control row.
    pub trailing_min_height: f64,
    /// Whether a labeled switch occupies the row or sits inside its padding.
    pub switch_row: SwitchRowHeight,
    /// Horizontal separation of a label and its control.
    pub label_gap: f64,
    /// Vertical separation when the control wraps below its label.
    pub stacked_gap: f64,
}

/// Geometry of a composed search bar. A slot reserves room for the back button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchBarMetrics {
    /// Space around the bar's contents.
    pub insets: Insets,
    /// Side of the square containing the magnifying glass.
    pub icon_size: f64,
    /// Side of the square reserved for the leading action, including the glyph.
    pub leading_size: f64,
}

/// Geometry used when a numeric stepper is assembled from buttons and a field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepperMetrics {
    /// Preferred width of the number field.
    pub field_width: f64,
    /// Distance between neighboring controls.
    pub gap: f64,
}

/// Space reserved by a native expander around its expanded body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExpanderMetrics {
    /// Thickness of the surrounding frame.
    pub border: f64,
    /// Padding inside the frame.
    pub insets: Insets,
    /// Keep an expanded body at least as tall as the native header.
    pub match_header_height: bool,
}

impl ToolkitMetrics {
    /// Portable defaults. An unstyled list places its content edge to edge.
    pub const DEFAULT: Self = Self {
        stack_spacing: 0.0,
        content_insets: Insets::all(16.0),
        list_row: RowMetrics {
            insets: Insets::ZERO,
            min_height: 0.0,
        },
        form: FormMetrics {
            heading: SectionHeading::Footnote,
            page_insets: Insets::all(16.0),
            symbol_indent: 32.0,
            symbol_gap: 8.0,
            section_gap: 16.0,
            card_radius: 10.0,
            panel_insets: Insets::all(14.0),
            panel_gap: 10.0,
            note_gap: 6.0,
            footer_inset: 12.0,
            grouped_row: RowMetrics {
                insets: Insets::symmetric(16.0, 6.0),
                min_height: 44.0,
            },
            trailing_min_height: 44.0,
            switch_row: SwitchRowHeight::Content,
            label_gap: 12.0,
            stacked_gap: 6.0,
        },
        search_bar: SearchBarMetrics {
            insets: Insets::symmetric(12.0, 4.0),
            icon_size: 24.0,
            leading_size: 40.0,
        },
        stepper: StepperMetrics {
            field_width: 56.0,
            gap: 4.0,
        },
        expander: ExpanderMetrics {
            border: 0.0,
            insets: Insets::ZERO,
            match_header_height: false,
        },
    };
}

impl Default for ToolkitMetrics {
    fn default() -> Self {
        Self::DEFAULT
    }
}
