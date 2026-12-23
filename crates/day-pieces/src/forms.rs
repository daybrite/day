// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Grouped, label-aligned settings UI: `form` and its `section` cards, with `labeled` rows that
//! share one aligned label column across the whole form.

use std::cell::Cell;
use std::rc::Rc;

use day_core::*;
use day_spec::props::*;
use day_spec::{Font, Rect, Size, kinds};

use crate::*;
use day_geometry::Proposal;

// ===========================================================================
// Forms (docs/forms.md): form / section / labeled, the grouped, label-aligned settings UI.
// ===========================================================================

/// Shared label-column state for one [`form`]: every [`labeled`] row inside registers its
/// label's width during measurement and lays its label out in a common, form-wide column,
/// the "aligned labels" look every settings UI converges on. The width is per-layout-pass
/// monotonic: all rows measure before any row places (the enclosing stacks measure all
/// children first), so alignment is consistent within a pass without invalidation dances.
#[derive(Clone)]
struct FormLabelColumn(Rc<Cell<f64>>);

/// A [`labeled`] row's label, offered to the control built in it on a toolkit whose fields
/// draw their own label (`Cap::FieldLabel`, docs/forms.md "Rows by platform"). A control
/// that shows the label as part of itself calls [`RowLabel::claim`], and the row then draws
/// none beside it and gives the control its whole width.
#[derive(Clone)]
pub struct RowLabel {
    text: Option<TextSource>,
    claimed: Rc<Cell<bool>>,
}

impl RowLabel {
    /// The label of the row being built, for a control that can show it as its own. `None`
    /// outside a `labeled` row, on a toolkit whose fields draw no label, and once another
    /// control of the row has taken it.
    #[must_use]
    pub fn offered() -> Option<RowLabel> {
        environment::<RowLabel>().filter(|offer| offer.text.is_some() && !offer.claimed.get())
    }

    /// Take the label: the row draws none beside the control.
    #[must_use]
    pub fn claim(self) -> TextSource {
        self.claimed.set(true);
        self.text.unwrap_or(TextSource::Static(String::new()))
    }

    /// Keep `content` from taking the row's label: a composite whose inner field is one part
    /// of several (a stepper's number between its two buttons) still wants the label beside it.
    pub fn withheld<P: Piece>(content: P) -> impl Piece {
        with_environment(
            RowLabel {
                text: None,
                claimed: Rc::new(Cell::new(false)),
            },
            move || content,
        )
    }
}

/// A settings-style form: a vertical run of [`section`]s whose [`labeled`] rows share one
/// label column across the whole form.
///
/// ```ignore
/// form((
///     section((
///         labeled(tr("volume"), slider(volume)),
///         labeled(tr("enabled"), toggle(enabled)),
///     ))
///     .title(tr("sound")),
///     section((labeled(tr("name"), text_field(name)),)),
/// ))
/// ```
pub fn form<C: PieceSeq + 'static>(sections: C) -> Form<C> {
    Form {
        sections,
        inset: false,
    }
}

/// A whole form, created by [`form`]: the shared label column wrapped around a vertical run
/// of [`section`]s.
#[must_use]
pub struct Form<C: PieceSeq> {
    sections: C,
    inset: bool,
}

impl<C: PieceSeq> Form<C> {
    /// Use the platform's page margins around this form. Use this once at
    /// the scroll-content edge, with no additional outer padding.
    pub fn inset(mut self) -> Self {
        self.inset = true;
        self
    }
}

impl<C: PieceSeq + 'static> Piece for Form<C> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        // The shared column is created here, per form, so two forms on one page align
        // independently and a form rebuilt by a `when` arm starts from a fresh column.
        let metrics = cx.metrics().form;
        let gap = metrics.section_gap;
        let form = with_environment(FormLabelColumn(Rc::new(Cell::new(0.0))), move || {
            column(self.sections).spacing(gap).align(HAlign::Leading)
        });
        if self.inset {
            form.padding(metrics.page_insets).build(cx)
        } else {
            form.build(cx)
        }
    }
}

/// One grouped form section (created by [`section`]): an optional header above a rounded card
/// whose background is the platform's theme-adaptive grouped-content material
/// (`SurfaceRole::SectionCard`: quaternary fill on AppKit, libadwaita `.card`, Qt's
/// translucent fill, secondary grouped background on iOS, Material surface-container, the
/// XAML card brush), so it follows light/dark mode with no app code.
#[must_use]
pub struct FormSection<C: PieceSeq> {
    title: Option<TextSource>,
    footer: Option<TextSource>,
    children: C,
}

/// A grouped card of form rows; `.title(…)` adds the header. Works inside a [`form`] (shared
/// label column) or standalone.
pub fn section<C: PieceSeq + 'static>(children: C) -> FormSection<C> {
    FormSection {
        title: None,
        footer: None,
        children,
    }
}

#[day_macros::builder(FormSectionBuilder)]
impl<C: PieceSeq + 'static> FormSection<C> {
    /// The section header, using the toolkit’s grouped heading style.
    pub fn title<M>(mut self, t: impl IntoText<M>) -> Self {
        self.title = Some(t.into_text());
        self
    }
    /// The section footer, shown under the card in the footnote style: the explanatory line
    /// settings screens put beneath a group of rows (iOS section footers, libadwaita's group
    /// description).
    pub fn footer<M>(mut self, t: impl IntoText<M>) -> Self {
        self.footer = Some(t.into_text());
        self
    }
}

impl<C: PieceSeq + 'static> Piece for FormSection<C> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let metrics = &cx.metrics().form;
        let grouped = list_rows();
        let children = self.children;
        let card = piece_fn(move |cx: &mut BuildCx| {
            let layout: Rc<dyn Layout> = if grouped {
                Rc::new(SectionRowsLayout)
            } else {
                Rc::new(SectionCardLayout)
            };
            let node = cx.native(
                kinds::CONTAINER,
                &ContainerProps {
                    corner_radius: metrics.card_radius,
                    clips: true,
                    role: Some(day_spec::SurfaceRole::SectionCard),
                    ..Default::default()
                },
                layout,
                Flex {
                    form_section: grouped,
                    grow_w: true,
                    ..Default::default()
                },
                Boundary::No,
            );
            if grouped {
                cx.under(node, |cx| {
                    with_environment(InListRows::Section, move || {
                        day_core::piece_fn(move |cx| {
                            children.build_each(cx);
                            cx.parent()
                        })
                    })
                    .build(cx);
                });
                return node;
            }
            let inner = column(children)
                .spacing(metrics.panel_gap)
                .align(HAlign::Leading)
                .padding(metrics.panel_insets);
            cx.under(node, |cx| {
                let _ = inner.build(cx);
            });
            node
        });
        let note = |t: TextSource| Label::from_source(t).font(Font::Footnote);
        // A grouped card's heading and footnote follow the content edge,
        // including under right-to-left layout. Plain panels keep flush titles.
        let note_insets = if grouped {
            let row = metrics.grouped_row.insets;
            day_spec::Insets {
                leading: row.leading,
                trailing: row.trailing,
                ..day_spec::Insets::ZERO
            }
        } else {
            day_spec::Insets::horizontal(metrics.footer_inset)
        };
        let header = |t: TextSource| {
            if !grouped {
                return note(t).any();
            }
            let title = match metrics.heading {
                day_spec::SectionHeading::Footnote => note(t),
                day_spec::SectionHeading::UppercaseFootnote => {
                    label(move || t.resolve().to_uppercase()).font(Font::Footnote)
                }
                day_spec::SectionHeading::Headline => Label::from_source(t)
                    .font(Font::Headline)
                    .weight(day_spec::FontWeight::Semibold),
            };
            title.secondary().padding(note_insets).any()
        };
        match (self.title, self.footer) {
            (None, None) => card.build(cx),
            (Some(t), None) => column((header(t), card))
                .spacing(metrics.note_gap)
                .align(HAlign::Leading)
                .build(cx),
            (None, Some(f)) => column((card, note(f).secondary().padding(note_insets)))
                .spacing(metrics.note_gap)
                .align(HAlign::Leading)
                .build(cx),
            (Some(t), Some(f)) => {
                column((header(t), card, note(f).secondary().padding(note_insets)))
                    .spacing(metrics.note_gap)
                    .align(HAlign::Leading)
                    .build(cx)
            }
        }
    }
}

/// Whether a [`section`] is a grouped list whose rows a hairline parts, the iOS settings
/// idiom: a toolkit whose rows end in their control (`Cap::FormTrailing`) and whose fields
/// draw no label of their own (`Cap::FieldLabel`, Material's, which sets no row dividers).
fn list_rows() -> bool {
    let native = |cap| day_core::capability(cap) == day_spec::Support::Native;
    native(day_spec::Cap::FormTrailing) && !native(day_spec::Cap::FieldLabel)
}

/// Marks the rows of a grouped list ([`list_rows`]): the list gives each row its height and
/// its insets, so a [`labeled`] row inside keeps to its content.
#[derive(Clone)]
pub(crate) enum InListRows {
    Section,
    List,
}

/// Transparent groups can add, reorder or remove rows after the section was built.
/// The card draws the rules at layout time so no editor has to be rebuilt.
struct SectionRowsLayout;

fn section_height(metrics: day_spec::RowMetrics, content: f64) -> f64 {
    if content <= 0. {
        return 0.;
    }
    (content + metrics.insets.top + metrics.insets.bottom).max(metrics.min_height)
}

impl day_core::Layout for SectionRowsLayout {
    fn measure(&self, cx: &mut dyn day_core::LayoutOps, children: &[RNode], p: Proposal) -> Size {
        let metrics = cx.grouped_row_metrics();
        let inset = metrics.insets;
        let inner = p
            .width
            .map(|w| (w - (inset.leading + inset.trailing)).max(0.0));
        let (mut width, mut height) = (0.0_f64, 0.0);
        let mut visible = Vec::new();
        StackLayout::flatten(cx, children, &mut visible);
        for row in visible {
            let s = cx.measure_child(row, Proposal::new(inner, None));
            width = width.max(s.width + (inset.leading + inset.trailing));
            height += section_height(CellMetrics(metrics).for_child(cx, row), s.height);
        }
        Size::new(p.width.unwrap_or(width).max(width), height)
    }
    fn place(&self, cx: &mut dyn day_core::LayoutOps, children: &[RNode], bounds: Rect) {
        let metrics = cx.grouped_row_metrics();
        let inset = metrics.insets;
        let w = bounds.size.width;
        let inner = (w - (inset.leading + inset.trailing)).max(0.0);
        let mut y = 0.0;
        let mut visible = Vec::new();
        StackLayout::flatten(cx, children, &mut visible);
        let mut rules = Vec::with_capacity(visible.len().saturating_sub(1));
        let mut previous = None;
        for row in visible {
            let s = cx.measure_child(row, Proposal::new(Some(inner), None));
            let m = CellMetrics(metrics).for_child(cx, row);
            let inset = m.insets;
            let h = section_height(m, s.height);
            if h > 0.
                && let Some(above) = previous.replace(row)
            {
                rules.push((above, y));
            }
            let cw = if cx.flex_of(row).grow_w {
                inner
            } else {
                s.width.min(inner)
            };
            cx.place_child(
                row,
                Rect::new(
                    inset.leading,
                    y + inset.top + ((h - inset.top - inset.bottom - s.height) / 2.0).max(0.0),
                    cw,
                    s.height,
                ),
            );
            y += h;
        }
        cx.set_section_separators(inset.leading, &rules);
    }
}

/// The card fills the width its parent proposes (uniform card widths down a form) and hugs
/// its padded content vertically.
struct SectionCardLayout;

impl day_core::Layout for SectionCardLayout {
    fn measure(&self, cx: &mut dyn day_core::LayoutOps, children: &[RNode], p: Proposal) -> Size {
        let cs = children.first().map_or(Size::ZERO, |&c| {
            cx.measure_child(c, Proposal::new(p.width, None))
        });
        Size::new(p.width.unwrap_or(cs.width).max(cs.width), cs.height)
    }
    fn place(&self, cx: &mut dyn day_core::LayoutOps, children: &[RNode], bounds: Rect) {
        if let Some(&c) = children.first() {
            let s = cx.measure_child(c, Proposal::new(Some(bounds.size.width), None));
            cx.place_child(c, Rect::new(0.0, 0.0, bounds.size.width, s.height));
        }
    }
}

/// A leading symbol and a label or labeled control. The symbol occupies
/// the toolkit's accessory column and separators follow the content.
pub fn symbol_label(name: impl Into<day_spec::ImageName>, content: impl Piece) -> impl Piece {
    let name = name.into();
    piece_fn(move |cx| {
        let metrics = cx.metrics().form;
        let style = if list_rows() {
            Font::Title2
        } else {
            Font::Body
        };
        let glyph = image(name)
            .symbol_font(style)
            .tint(day_spec::SystemColor::Accent)
            .decorative();
        let grouped = matches!(environment::<InListRows>(), Some(InListRows::Section));
        let icon = piece_fn(move |cx| {
            let node = cx.layout_only(
                Rc::new(SymbolSlot {
                    width: (metrics.symbol_indent - metrics.symbol_gap).max(0.),
                    max_width: metrics.symbol_indent,
                    grouped,
                }),
                Flex::default(),
                Boundary::No,
            );
            cx.under(node, |cx| {
                glyph.build(cx);
            });
            node
        });
        row((icon, content.separator_anchor()))
            .spacing(metrics.symbol_gap)
            .grow(Dimension::Width)
            .build(cx)
    })
}

// An accessory is centered in the entire row. It can use the vertical
// margins beside a single line of text. Outside a section it must reserve
// its full height. A layout-only slot keeps the native image's real bounds.
struct SymbolSlot {
    width: f64,
    max_width: f64,
    grouped: bool,
}

impl day_core::Layout for SymbolSlot {
    fn measure(&self, cx: &mut dyn LayoutOps, children: &[RNode], _: Proposal) -> Size {
        let size = cx.measure_child(children[0], Proposal::UNCONSTRAINED);
        let allowance = if self.grouped {
            let inset = cx.grouped_row_metrics().insets;
            2. * inset.top.min(inset.bottom)
        } else {
            0.
        };
        Size::new(self.width, (size.height - allowance).max(0.))
    }
    fn place(&self, cx: &mut dyn LayoutOps, children: &[RNode], bounds: Rect) {
        let glyph = children[0];
        let size = cx.measure_child(glyph, Proposal::UNCONSTRAINED);
        // Wider glyphs (e.g. a palette) can extend into the adjacent gap
        // without moving the caption or losing their optical center.
        let w = size.width.min(self.max_width);
        cx.place_child(
            glyph,
            Rect::new(
                (bounds.size.width - w) * 0.5,
                (bounds.size.height - size.height) * 0.5,
                w,
                size.height,
            ),
        );
    }
}

/// A form row: `label` sits in the form-wide aligned label column (right-aligned, vertically
/// centered), `control` beside it. Outside a [`form`] the label column is just this row's own
/// label width. A control with `.grow(Dimension::Both)` stretches to the row's remaining width.
///
/// The label also names the control for assistive technology, unless the control carries an
/// `.a11y(|a| a.label(..))` of its own.
pub fn labeled<M, P: Piece>(text: impl IntoText<M>, control: P) -> Labeled<P> {
    Labeled {
        text: text.into_text(),
        control,
    }
}

/// One form row, created by [`labeled`]: a label in the form-wide column beside its control.
pub struct Labeled<P: Piece> {
    text: TextSource,
    control: P,
}

impl<P: Piece> Piece for Labeled<P> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let Labeled { text, control } = self;
        let a11y_text = text.clone();
        // Read the enclosing form's shared column at build time (environment is scoped).
        let col = environment::<FormLabelColumn>();
        let native = |cap| day_core::capability(cap) == day_spec::Support::Native;
        let field_label = native(day_spec::Cap::FieldLabel);
        let metrics = &cx.metrics().form;
        let group = environment::<InListRows>();
        let arrangement = if native(day_spec::Cap::FormTrailing) {
            RowArrangement::Trailing {
                stack_growing: field_label,
                // Only the enclosing grouped section applies a native row minimum.
                min_height: if matches!(group, Some(InListRows::Section)) {
                    0.0
                } else {
                    metrics.trailing_min_height
                },
            }
        } else {
            RowArrangement::Aligned
        };
        let shape = Rc::new(Cell::new(RowShape::LabelThenControl));
        let node = cx.layout_only(
            Rc::new(LabeledLayout {
                metrics,
                col,
                arrangement,
                shape: shape.clone(),
            }),
            Flex {
                grow_w: true,
                ..Default::default()
            },
            Boundary::No,
        );
        cx.under(node, |cx| {
            if field_label {
                // The control first: only once it is built is it known whether it took the
                // label as its own. The row then holds the control alone, or the control
                // followed by the label it left.
                let offer = RowLabel {
                    text: Some(text.clone()),
                    claimed: Rc::new(Cell::new(false)),
                };
                let claimed = offer.claimed.clone();
                let ctl = with_environment(offer, move || control).build(cx);
                if claimed.get() {
                    shape.set(RowShape::ControlAlone);
                } else {
                    shape.set(RowShape::ControlThenLabel);
                    let _ = Label::from_source(text).build(cx);
                }
                name_control(ctl, &a11y_text);
            } else {
                let _ = Label::from_source(text).build(cx);
                let ctl = control.build(cx);
                if group.is_some()
                    && metrics.switch_row != day_spec::SwitchRowHeight::Content
                    && matches!(arrangement, RowArrangement::Trailing { .. })
                {
                    with_tree(|tree| {
                        if tree.node_kind(tree.element_target(ctl)) == Some(kinds::TOGGLE) {
                            shape.set(RowShape::Switch);
                            tree.set_whole_row(node);
                        }
                    });
                }
                name_control(ctl, &a11y_text);
            }
        });
        node
    }
}

/// Give a [`labeled`] row's control its label's text as its accessible name, when the control
/// has none of its own. A live text follows its source, as an `.a11y` label does.
fn name_control(ctl: RNode, text: &TextSource) {
    let named = with_tree(|t| t.node_a11y(ctl)).is_some_and(|a| a.label.is_some());
    if named {
        return;
    }
    let label = |s: String| day_spec::A11yProps {
        label: Some(s),
        ..Default::default()
    };
    match text {
        TextSource::Static(s) => with_tree(|t| t.set_a11y(ctl, label(s.clone()))),
        TextSource::Dyn(read) => {
            let read = read.clone();
            let seed = day_reactive::untrack(|| read());
            with_tree(|t| t.set_a11y(ctl, label(seed.clone())));
            day_reactive::bind_seeded(
                seed,
                move || read(),
                move |s: &String| with_tree(|t| t.set_a11y(ctl, label(s.clone()))),
            );
        }
    }
}

/// How a [`labeled`] row arranges its label and control (docs/forms.md "Rows by platform").
#[derive(Clone, Copy, PartialEq)]
enum RowArrangement {
    /// The desktop form: labels right-aligned in a form-wide column, controls after it.
    Aligned,
    /// The settings list of a phone or tablet (`Cap::FormTrailing`): the label leads and a
    /// control that hugs its content ends the row. A control that stretches fills what the
    /// form-wide label column leaves, or, with `stack_growing`, goes under its label across
    /// the row, as Material sets a slider.
    Trailing {
        stack_growing: bool,
        min_height: f64,
    },
}

/// Which children a [`labeled`] row holds, in build order.
#[derive(Clone, Copy, PartialEq)]
enum RowShape {
    LabelThenControl,
    /// A trailing switch shares the row's margins with the label.
    Switch,
    /// Built control first, on a toolkit whose fields may take the label (`Cap::FieldLabel`).
    ControlThenLabel,
    /// The control took the label as its own: it is the row.
    ControlAlone,
}

struct LabeledLayout {
    metrics: &'static day_spec::FormMetrics,
    col: Option<FormLabelColumn>,
    arrangement: RowArrangement,
    shape: Rc<Cell<RowShape>>,
}

impl LabeledLayout {
    /// The row's label, when it draws one, and its control.
    fn parts(&self, children: &[RNode]) -> Option<(Option<RNode>, RNode)> {
        match self.shape.get() {
            RowShape::LabelThenControl | RowShape::Switch => {
                Some((Some(*children.first()?), *children.get(1)?))
            }
            RowShape::ControlThenLabel => Some((Some(*children.get(1)?), *children.first()?)),
            RowShape::ControlAlone => Some((None, *children.first()?)),
        }
    }

    /// The trailing arrangement of a control that hugs its content, when the row takes it:
    /// the label's size (wrapped into what the control leaves), the control's size, and the
    /// row's height. `None` for a control that stretches and for a pair too wide for one line.
    fn trailing(
        &self,
        cx: &mut dyn day_core::LayoutOps,
        lbl: RNode,
        ctl: RNode,
        width: f64,
    ) -> Option<(Size, Size, f64)> {
        let RowArrangement::Trailing { min_height, .. } = self.arrangement else {
            return None;
        };
        if cx.flex_of(ctl).grow_w {
            return None;
        }
        let cs = cx.measure_child(ctl, Proposal::new(Some(width), None));
        let room = width - cs.width - self.metrics.label_gap;
        let natural = cx.measure_child(lbl, Proposal::UNCONSTRAINED);
        // A label gives way by wrapping, down to two fifths of the row; past that the pair
        // stacks, as a long label and a wide control do in any settings list.
        if natural.width > room && room < width * 0.4 {
            return None;
        }
        let ls = if natural.width > room {
            cx.measure_child(lbl, Proposal::new(Some(room), None))
        } else {
            natural
        };
        let height = if self.shape.get() == RowShape::Switch {
            let row = cx.grouped_row_metrics();
            let floor = self.metrics.trailing_min_height;
            // A switch is an accessory. The text takes the vertical insets, and
            // the control sits centered in the space the text and minimum leave.
            match self.metrics.switch_row {
                day_spec::SwitchRowHeight::TouchTarget
                    if ls.height <= natural.height && ls.height <= floor =>
                {
                    floor.max(cs.height)
                }
                day_spec::SwitchRowHeight::Native => {
                    section_height(row, ls.height).max(floor).max(cs.height)
                }
                _ => (ls.height + row.insets.top + row.insets.bottom)
                    .max(floor)
                    .max(cs.height),
            }
        } else {
            ls.height.max(cs.height).max(min_height)
        };
        Some((ls, cs, height))
    }

    /// Whether a control that stretches goes under its label whatever the width.
    fn stacks_growing(&self, cx: &mut dyn day_core::LayoutOps, ctl: RNode) -> bool {
        matches!(
            self.arrangement,
            RowArrangement::Trailing {
                stack_growing: true,
                ..
            }
        ) && cx.flex_of(ctl).grow_w
    }
}

impl LabeledLayout {
    /// The label column width in effect: register this row's label width, read back the max.
    /// Only a row that sits beside its label calls this: a stacked row's label is above its
    /// control, not in the column, and registering it would widen the column for every other
    /// row (a long label on a phone would push their controls off the row).
    fn column_width(&self, label_w: f64) -> f64 {
        match &self.col {
            Some(c) => {
                if label_w > c.0.get() {
                    c.0.set(label_w);
                }
                c.0.get()
            }
            None => label_w,
        }
    }
}

impl LabeledLayout {
    /// How far to push each of the two children down so their text sits on one line
    /// (docs/baseline.md), plus the height the row needs to hold them once pushed.
    ///
    /// `None` when either side has no baseline to offer: a toolkit that does not report them,
    /// or a control with no text at all (a toggle, a slider, an image). The row then keeps the
    /// centering it has always done, which is what makes this safe to have on by default.
    fn baseline_shift(
        cx: &mut dyn day_core::LayoutOps,
        lbl: RNode,
        ls: Size,
        ctl: RNode,
        cs: Size,
    ) -> Option<(f64, f64, f64)> {
        let lb = cx.baseline_of(lbl, ls)?;
        let cb = cx.baseline_of(ctl, cs)?;
        let deepest = lb.max(cb);
        // Descent below the shared line decides the rest of the height.
        let height = deepest + (ls.height - lb).max(cs.height - cb);
        Some((deepest - lb, deepest - cb, height))
    }
}

impl LabeledLayout {
    /// Whether the control has to go under the label: offered the width left beside this
    /// row's own label, it still measures wider (a two-button stepper in a 280 dp inspector;
    /// a fixed-width field). A narrow pane then reads as the settings idiom (label above,
    /// control full-width) instead of clipping the control at the pane's edge.
    ///
    /// The row's label, not the form-wide column: the column grows as the form's rows are
    /// measured, so a decision taken against it would flip between measure and place and
    /// the rows would overlap. A `.grow(Dimension::Both)` control measures to what it is offered, so it
    /// stacks only when its content cannot fit that width.
    fn stacks(
        &self,
        cx: &mut dyn day_core::LayoutOps,
        ctl: RNode,
        label_w: f64,
        width: f64,
    ) -> bool {
        let avail = (width - label_w - self.metrics.label_gap).max(0.0);
        let measured = cx
            .measure_child(ctl, Proposal::new(Some(avail), None))
            .width;
        measured > avail + 0.5
    }
}

impl day_core::Layout for LabeledLayout {
    fn measure(&self, cx: &mut dyn day_core::LayoutOps, children: &[RNode], p: Proposal) -> Size {
        let Some((lbl, ctl)) = self.parts(children) else {
            return Size::ZERO;
        };
        let Some(lbl) = lbl else {
            // The control carries the label: it is the row.
            let cs = cx.measure_child(ctl, Proposal::new(p.width, None));
            return Size::new(p.width.unwrap_or(cs.width).max(cs.width), cs.height);
        };
        if let Some(w) = p.width
            && let Some((_, _, height)) = self.trailing(cx, lbl, ctl, w)
        {
            return Size::new(w, height);
        }
        let ls = cx.measure_child(lbl, Proposal::UNCONSTRAINED);
        if let Some(w) = p.width
            && (self.stacks_growing(cx, ctl) || self.stacks(cx, ctl, ls.width, w))
        {
            let cs = cx.measure_child(ctl, Proposal::new(Some(w), None));
            return Size::new(w, ls.height + self.metrics.stacked_gap + cs.height);
        }
        let colw = self.column_width(ls.width);
        let avail = p
            .width
            .map(|w| (w - colw - self.metrics.label_gap).max(0.0));
        let cs = cx.measure_child(ctl, Proposal::new(avail, None));
        let natural = colw + self.metrics.label_gap + cs.width;
        // The row spans the proposed width (labels align form-wide; controls may stretch), and
        // hugs its content vertically: the taller child, or, once the two are sitting on one
        // baseline, whatever the shifted pair needs.
        let boxes = ls.height.max(cs.height);
        let height = match Self::baseline_shift(cx, lbl, ls, ctl, cs) {
            Some((_, _, h)) => h.max(boxes),
            None => boxes,
        };
        Size::new(p.width.unwrap_or(natural).max(natural), height)
    }

    /// The row's own baseline is the line its label and control were put on, so a `labeled`
    /// nested inside another baseline-aligned row joins that line too (docs/baseline.md).
    fn baseline(
        &self,
        cx: &mut dyn day_core::LayoutOps,
        children: &[RNode],
        size: Size,
    ) -> Option<f64> {
        let (lbl, ctl) = self.parts(children)?;
        let Some(lbl) = lbl else {
            let cs = cx.measure_child(ctl, Proposal::new(Some(size.width), None));
            return cx.baseline_of(ctl, cs);
        };
        if let Some((ls, _, height)) = self.trailing(cx, lbl, ctl, size.width) {
            // Centered in the row, so the label's line moves down by half the slack.
            let lb = cx.baseline_of(lbl, ls)?;
            return Some(((height - ls.height) / 2.0).max(0.0) + lb);
        }
        let ls = cx.measure_child(lbl, Proposal::UNCONSTRAINED);
        if self.stacks_growing(cx, ctl) || self.stacks(cx, ctl, ls.width, size.width) {
            // Stacked: the label's own line is the row's.
            return cx.baseline_of(lbl, ls);
        }
        let colw = self.column_width(ls.width);
        let avail = (size.width - colw - self.metrics.label_gap).max(0.0);
        let cs = cx.measure_child(ctl, Proposal::new(Some(avail), None));
        let lb = cx.baseline_of(lbl, ls)?;
        let (shift, _, _) = Self::baseline_shift(cx, lbl, ls, ctl, cs)?;
        Some(shift + lb)
    }
    fn place(&self, cx: &mut dyn day_core::LayoutOps, children: &[RNode], bounds: Rect) {
        let Some((lbl, ctl)) = self.parts(children) else {
            return;
        };
        let Some(lbl) = lbl else {
            let w = bounds.size.width;
            let cs = cx.measure_child(ctl, Proposal::new(Some(w), None));
            let cw = if cx.flex_of(ctl).grow_w {
                w
            } else {
                cs.width.min(w)
            };
            cx.place_child(ctl, Rect::new(0.0, 0.0, cw, cs.height));
            return;
        };
        if let Some((ls, cs, _)) = self.trailing(cx, lbl, ctl, bounds.size.width) {
            // The label leads and the control ends the row, each centered in its height.
            let (w, h) = (bounds.size.width, bounds.size.height);
            let center = |inner: f64| ((h - inner) / 2.0).max(0.0);
            cx.place_child(lbl, Rect::new(0.0, center(ls.height), ls.width, ls.height));
            cx.place_child(
                ctl,
                Rect::new(
                    (w - cs.width).max(0.0),
                    center(cs.height),
                    cs.width,
                    cs.height,
                ),
            );
            return;
        }
        let ls = cx.measure_child(lbl, Proposal::UNCONSTRAINED);
        if self.stacks_growing(cx, ctl) || self.stacks(cx, ctl, ls.width, bounds.size.width) {
            // Label at the leading edge, control under it across the whole row (a hugging
            // control keeps its own width; a `.grow(Dimension::Both)` one takes the row).
            let w = bounds.size.width;
            let cs = cx.measure_child(ctl, Proposal::new(Some(w), None));
            cx.place_child(lbl, Rect::new(0.0, 0.0, ls.width.min(w), ls.height));
            let cw = if cx.flex_of(ctl).grow_w {
                w
            } else {
                cs.width.min(w)
            };
            cx.place_child(
                ctl,
                Rect::new(0.0, ls.height + self.metrics.stacked_gap, cw, cs.height),
            );
            return;
        }
        let colw = self.column_width(ls.width);
        let avail = (bounds.size.width - colw - self.metrics.label_gap).max(0.0);
        let cs = cx.measure_child(ctl, Proposal::new(Some(avail), None));
        let h = bounds.size.height;
        // Baseline first, centering as the fallback (docs/baseline.md): a label beside a
        // bordered field or a stepper has its text a few points off from the field's, because
        // the two put their text at different heights inside boxes of different heights.
        // Centering the boxes preserves that offset; this removes it.
        let (lbl_y, ctl_y) = match Self::baseline_shift(cx, lbl, ls, ctl, cs) {
            Some((dl, dc, used)) => {
                // Center the aligned pair in whatever height the row was actually given, so a
                // row stretched by a taller sibling keeps its text group centered rather than
                // pinned to the top.
                let slack = ((h - used) / 2.0).max(0.0);
                (slack + dl, slack + dc)
            }
            None => (
                ((h - ls.height) / 2.0).max(0.0),
                ((h - cs.height) / 2.0).max(0.0),
            ),
        };
        // A desktop form ends its labels on the column's edge; a settings list starts them
        // at the row's.
        let lbl_x = match self.arrangement {
            RowArrangement::Aligned => (colw - ls.width).max(0.0),
            RowArrangement::Trailing { .. } => 0.0,
        };
        cx.place_child(lbl, Rect::new(lbl_x, lbl_y, ls.width, ls.height));
        // `.grow(Dimension::Both)` controls fill the remaining width (text fields, sliders); others hug.
        let cw = if cx.flex_of(ctl).grow_w {
            avail
        } else {
            cs.width.min(avail)
        };
        cx.place_child(
            ctl,
            Rect::new(colw + self.metrics.label_gap, ctl_y, cw, cs.height),
        );
    }
}

// --- Typed builders, forwarded through `Decorated` (docs/api-style.md) ---

// ---------------------------------------------------------------------------
// Conformance cases (docs/testing.md)
// ---------------------------------------------------------------------------

/// The form pieces' `#[day::test]` cases, next to their constructors.
#[cfg(feature = "conformance")]
pub(crate) mod conformance {
    use day_core::conformance::{Case, Drive, Fail, FrameExpect, TestResult};
    use day_reactive::Signal;
    use day_spec::{Insets, kinds};

    use crate::*;

    /// A form's rows hold their controls, and a control in a form works as anywhere else.
    #[day_macros::test(day_core)]
    fn form_sections() -> Case {
        let name = Signal::new(String::new());
        let on = Signal::new(false);
        Case::new()
            .proves_modifier("grow")
            .page(move || {
                form((
                    section((labeled("Name", text_field(name).id(day_core::id!(name))),))
                        .title("Profile"),
                    section((labeled("Updates", toggle(on).id(day_core::id!(updates))),))
                        .title("Mail"),
                ))
                .id(day_core::id!(form))
            })
            .shot("default")
            .drive(|d: Drive| async move {
                d.input("name", "Ada").await?;
                d.assert_text("name", "Ada").await?;
                d.toggle("updates", true).await?;
                d.assert_on("updates", true).await
            })
    }

    /// Every row's control starts at the same x: the form shares one label column.
    #[day_macros::test(day_core)]
    fn labeled_aligns_controls() -> Case {
        let (a, b) = (Signal::new(String::new()), Signal::new(String::new()));
        Case::new()
            .page(move || {
                form((section((
                    labeled("Name", text_field(a).id(day_core::id!(short))),
                    labeled("A much longer label", text_field(b).id(day_core::id!(long))),
                )),))
            })
            .drive(|d: Drive| async move {
                d.assert_frame(
                    "short",
                    FrameExpect {
                        x: Some(0.0),
                        relative_to: Some("long".into()),
                        ..Default::default()
                    },
                )
                .await
            })
    }

    /// Compare native widgets, not just the layout's intended boxes. Native theme margins
    /// can move a control after Day has centered it (ArkUI switches used to do this).
    /// Both children have the same Day parent; native frames share window coordinates.
    fn control_alignment(row_id: &str, control_id: &str) -> TestResult {
        day_core::try_with_tree(|t| {
            let row = t.find_by_id(row_id).ok_or_else(|| Fail(format!("no row {row_id}")))?;
            let label = t.first_child(row).ok_or_else(|| Fail(format!("no label in {row_id}")))?;
            let control = t.find_by_id(control_id).ok_or_else(|| Fail(format!("no control {control_id}")))?;
            let frames = |node| -> Result<_, Fail> {
                let day = t.node_frame(node).ok_or_else(|| Fail("no Day frame".into()))?;
                let native = t.read_native(node).and_then(|n| n.frame)
                    .ok_or_else(|| Fail(format!("{row_id}: native frame unavailable")))?;
                Ok((day, native))
            };
            let (ld, ln) = frames(label)?;
            let (cd, cn) = frames(control)?;
            for (source, l, c) in [("Day", ld, cd), ("native", ln, cn)] {
                let delta = c.origin.y + c.size.height / 2.0 - l.origin.y - l.size.height / 2.0;
                if l.size.height <= 0.0 || c.size.height <= 0.0 || delta.abs() > 1.5 {
                    return Err(Fail(format!("{row_id}: {source} control/label centers differ by {delta:.2}; label {l:?}, control {c:?}")));
                }
            }
            // A common window offset is harmless, an extra control-only margin is not.
            let dx = (cn.origin.x - ln.origin.x) - (cd.origin.x - ld.origin.x);
            if dx.abs() > 1.5 {
                return Err(Fail(format!("{row_id}: native control/label spacing shifted by {dx:.2}")));
            }
            Ok(())
        }).unwrap_or_else(|| Err(Fail("the tree is busy".into())))
    }

    async fn controls_align(d: &Drive, pairs: &[(&str, &str)]) -> TestResult {
        // Give native layout a turn after realization or a value change. Retry geometry,
        // rather than depending on one fixed sleep on a loaded emulator.
        for attempt in 0..100 {
            let result = pairs
                .iter()
                .try_for_each(|(row, control)| control_alignment(row, control));
            if result.is_ok() || attempt == 99 {
                return result;
            }
            d.pause(0.02).await?;
        }
        unreachable!()
    }

    #[day_macros::test(day_core)]
    fn labeled_nontext_controls_center() -> Case {
        let a = Signal::new(false);
        let b = Signal::new(true);
        let value = Signal::new(0.5);
        Case::new()
            .proves(kinds::TOGGLE)
            .proves(kinds::SLIDER)
            .proves_duty("set_frame")
            .page(move || {
                column((
                    // The Tree page's two labeled switches, outside a form.
                    row((
                        labeled("Multi", toggle(a).id(day_core::id!(pair_a)))
                            .id(day_core::id!(pair_a_row)),
                        labeled("Lock", toggle(b).id(day_core::id!(pair_b)))
                            .id(day_core::id!(pair_b_row)),
                    ))
                    .spacing(16.0)
                    .fit(RowFit::Wrap { run_spacing: 8.0 }),
                    form((section((
                        labeled("Updates", toggle(a).id(day_core::id!(form_toggle)))
                            .id(day_core::id!(form_toggle_row)),
                        labeled("Level", slider(value).id(day_core::id!(form_slider)))
                            .id(day_core::id!(form_slider_row)),
                    )),)),
                ))
                .spacing(12.0)
                .width(300.0)
            })
            .drive(|d: Drive| async move {
                let pairs = [
                    ("pair_a_row", "pair_a"),
                    ("pair_b_row", "pair_b"),
                    ("form_toggle_row", "form_toggle"),
                    ("form_slider_row", "form_slider"),
                ];
                controls_align(&d, &pairs).await?;
                d.shot("centered-controls").await?;
                d.toggle("pair_a", true).await?;
                d.toggle("pair_b", false).await?;
                d.wait_idle().await?;
                controls_align(&d, &pairs).await
            })
    }

    #[day_macros::test(day_core)]
    fn row_nontext_controls_center() -> Case {
        let on = Signal::new(true);
        let value = Signal::new(0.5);
        Case::new()
            .proves(kinds::TOGGLE)
            .proves(kinds::SLIDER)
            .proves_duty("set_frame")
            .page(move || {
                column((
                    row((label("Switch"), toggle(on).id(day_core::id!(row_toggle))))
                        .spacing(12.0)
                        .id(day_core::id!(toggle_row)),
                    row((label("Level"), slider(value).id(day_core::id!(row_slider))))
                        .spacing(12.0)
                        .id(day_core::id!(slider_row)),
                ))
                .spacing(16.0)
                .padding(Insets::all(18.0))
            })
            .drive(|d: Drive| async move {
                let pairs = [("toggle_row", "row_toggle"), ("slider_row", "row_slider")];
                controls_align(&d, &pairs).await?;
                d.toggle("row_toggle", false).await?;
                d.wait_idle().await?;
                controls_align(&d, &pairs).await
            })
    }

    /// Narrow inspector rows must wrap whole label/control pairs, and action bars must
    /// keep their last button on screen rather than silently clipping it at the right edge.
    #[day_macros::test(day_core)]
    fn wrapped_controls_stay_inside_row() -> Case {
        let on = Signal::new(false);
        Case::new()
            .proves(kinds::CONTAINER)
            .proves(kinds::TOGGLE)
            .proves(kinds::BUTTON)
            .proves_duty("set_frame")
            .page(move || {
                column((
                    row((
                        labeled("Pause delivery", toggle(on).id(day_core::id!(pause)))
                            .id(day_core::id!(pause_row)),
                        labeled("Go offline", toggle(on).id(day_core::id!(offline)))
                            .id(day_core::id!(offline_row)),
                    ))
                    .spacing(16.0)
                    .fit(RowFit::Wrap { run_spacing: 8.0 })
                    .id(day_core::id!(wrapped_pairs))
                    .width(220.0),
                    row((
                        button("Add task").id(day_core::id!(add)),
                        button("Delete selected").id(day_core::id!(delete)),
                        button("Undo").id(day_core::id!(undo)),
                        button("Redo").id(day_core::id!(redo)),
                    ))
                    .spacing(8.0)
                    .fit(RowFit::Wrap { run_spacing: 8.0 })
                    .id(day_core::id!(wrapped_actions))
                    .width(220.0),
                ))
                .spacing(20.0)
            })
            .drive(|d: Drive| async move {
                // A native control may draw a little past the box Day places it by. From iOS 26
                // a UISwitch's frame is 63 pt wide and its alignment rectangle 61 pt, and the
                // switch sits at the row's trailing edge by that rectangle (DESIGN.md §8.1),
                // so its frame ends 2 pt past the row. A clipped control misses by far more.
                const SLACK: f64 = 2.5;
                controls_align(&d, &[("pause_row", "pause"), ("offline_row", "offline")]).await?;
                d.shot("wrapped-controls").await?;
                day_core::with_tree(|t| {
                    let frame = |id| {
                        t.find_by_id(id)
                            .and_then(|n| t.read_native(n))
                            .and_then(|s| s.frame)
                            .ok_or_else(|| Fail(format!("{id}: native frame unavailable")))
                    };
                    for (parent, children) in [
                        ("wrapped_pairs", &["pause", "offline"][..]),
                        ("wrapped_actions", &["add", "delete", "undo", "redo"][..]),
                    ] {
                        let bounds = frame(parent)?;
                        for &id in children {
                            let f = frame(id)?;
                            d.check(
                                f.origin.x >= bounds.origin.x - SLACK
                                    && f.origin.y >= bounds.origin.y - SLACK
                                    && f.origin.x + f.size.width
                                        <= bounds.origin.x + bounds.size.width + SLACK
                                    && f.origin.y + f.size.height
                                        <= bounds.origin.y + bounds.size.height + SLACK,
                                &format!("{id} {f:?} extends outside {parent} {bounds:?}"),
                            )?;
                        }
                        let first = frame(children[0])?;
                        let last = frame(children[children.len() - 1])?;
                        d.check(
                            last.origin.y >= first.origin.y + first.size.height,
                            &format!("{parent}: controls did not wrap onto another line"),
                        )?;
                    }
                    Ok(())
                })
            })
    }
}

#[cfg(test)]
mod grouped_tests {
    #[test]
    fn grouped_rows_collapse_or_grow_around_their_content() {
        let metrics = day_spec::RowMetrics {
            insets: day_spec::Insets::new(5., 16., 7., 16.),
            min_height: 48.,
        };
        assert_eq!(super::section_height(metrics, 0.), 0.);
        assert_eq!(super::section_height(metrics, 15.), 48.);
        assert_eq!(super::section_height(metrics, 80.), 92.);
    }
}
