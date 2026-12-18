// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use crate::TextSource;
use crate::prelude::*;
use day_core::{BuildCx, Flex, RNode, with_tree};
use day_reactive::{AnyBinding, bind_seeded};
use day_spec::controls::disclosure::{DisclosurePatch, DisclosureProps, GROUP_KIND, KIND};
use day_spec::{Cap, Event, Support, Symbol};

/// A titled group whose body is built on expansion and disposed on collapse.
/// Keep values needed across collapses in the enclosing scope.
pub fn disclosure_group<M, P: Piece, F: Fn() -> P + 'static>(
    title: impl IntoText<M>,
    content: F,
) -> DisclosureGroup<F> {
    DisclosureGroup {
        title: title.into_text(),
        content,
        expanded: None,
        grouped: false,
    }
}

/// A titled expandable section created by [`disclosure_group`]. Closing it disposes its body.
#[must_use]
pub struct DisclosureGroup<F> {
    title: TextSource,
    content: F,
    expanded: Option<AnyBinding<bool>>,
    grouped: bool,
}

#[day_macros::builder(DisclosureGroupBuilder)]
impl<F> DisclosureGroup<F> {
    /// Present a section alongside peer disclosures. AppKit uses a leading disclosure triangle.
    pub fn grouped(mut self) -> Self {
        self.grouped = true;
        self
    }

    /// Bind the expansion state in both directions. An unbound group starts collapsed.
    pub fn expanded(mut self, value: impl Binding<bool>) -> Self {
        self.expanded = Some(AnyBinding::new(value));
        self
    }
}

impl<P: Piece, F: Fn() -> P + 'static> Piece for DisclosureGroup<F> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let expanded = self
            .expanded
            .unwrap_or_else(|| AnyBinding::new(Signal::new(false)));
        let presentation = match day_core::toolkit_key() {
            Some("gtk") => Presentation::Expander(ExpanderLayout::Gtk),
            Some("winui") => Presentation::Expander(ExpanderLayout::WinUi),
            Some("dom") => Presentation::Details,
            Some("material" | "uikit") => Presentation::Row,
            _ if day_core::capability(Cap::DisclosureGroup) == Support::Native => {
                Presentation::Header
            }
            _ => Presentation::Button,
        };
        if let Presentation::Expander(layout) = presentation {
            let group = cx.native(
                KIND,
                &DisclosureProps {
                    title: self.title.initial(),
                    expanded: expanded.get_untracked(),
                    grouped: self.grouped,
                },
                std::rc::Rc::new(layout),
                Flex::default(),
                day_core::Boundary::No,
            );
            bind_header(cx, group, self.title, expanded);
            cx.under(group, |cx| {
                when(
                    move || expanded.get(),
                    move || {
                        // A single native content host also supports layout-only and multi-piece bodies.
                        column(((self.content)().padding(layout.content_padding()),))
                            .align(HAlign::Leading)
                    },
                )
                .build(cx);
            });
            return group;
        }
        let outer = if matches!(presentation, Presentation::Details) {
            use day_core::{Axis, Boundary, CrossAlign, StackLayout};
            cx.native(
                GROUP_KIND,
                &(),
                std::rc::Rc::new(StackLayout {
                    axis: Axis::Vertical,
                    spacing: Some(0.0),
                    align: CrossAlign::Leading,
                }),
                Flex::default(),
                Boundary::No,
            )
        } else {
            column(()).align(HAlign::Leading).build(cx)
        };
        cx.under(outer, |cx| {
            let header = if matches!(presentation, Presentation::Button) {
                button(self.title)
                    .plain()
                    .icon(move || {
                        if expanded.get() {
                            Symbol::Down
                        } else {
                            Symbol::Forward
                        }
                    })
                    .action(move || expanded.write_commit(!expanded.get_untracked()))
                    .a11y(move |a| a.expanded(move || expanded.get()))
                    .build(cx)
            } else {
                native_header(
                    cx,
                    self.title,
                    expanded,
                    self.grouped,
                    matches!(presentation, Presentation::Row),
                )
            };
            with_tree(|tree| tree.set_element_target(outer, header));
            when(move || expanded.get(), self.content).build(cx);
        });
        outer
    }
}

enum Presentation {
    Expander(ExpanderLayout),
    Details,
    Row,
    Header,
    Button,
}

fn native_header(
    cx: &mut BuildCx,
    title: TextSource,
    expanded: AnyBinding<bool>,
    grouped: bool,
    full_width: bool,
) -> RNode {
    let initial = expanded.get_untracked();
    let node = cx.leaf(
        KIND,
        &DisclosureProps {
            title: title.initial(),
            expanded: initial,
            grouped,
        },
        Flex {
            grow_w: full_width,
            ..Flex::default()
        },
    );
    bind_header(cx, node, title, expanded);
    node
}

/// Both expanders physically host the body's single Day container. Measure the native
/// header separately so a previously arranged body never counts twice.
#[derive(Clone, Copy)]
enum ExpanderLayout {
    Gtk,
    WinUi,
}

impl ExpanderLayout {
    fn border(self) -> f64 {
        match self {
            Self::Gtk => 0.0,
            Self::WinUi => 1.0,
        }
    }

    fn content_padding(self) -> Insets {
        match self {
            Self::Gtk => Insets::ZERO,
            Self::WinUi => Insets::symmetric(12.0, 8.0),
        }
    }
}

impl day_core::Layout for ExpanderLayout {
    fn measure(
        &self,
        cx: &mut dyn day_core::LayoutOps,
        children: &[RNode],
        p: day_spec::Proposal,
    ) -> day_spec::Size {
        let border = self.border();
        let header = cx.measure_leaf(p);
        let body = children.first().map_or(day_spec::Size::ZERO, |&child| {
            cx.measure_child(
                child,
                day_spec::Proposal::new(p.width.map(|w| (w - 2.0 * border).max(0.0)), None),
            )
        });
        let panel = match self {
            Self::WinUi if body.height > 0.0 => (body.height + border).max(header.height),
            _ => body.height,
        };
        day_spec::Size::new(
            header.width.max(body.width + 2.0 * border),
            header.height + panel,
        )
    }

    fn place(&self, cx: &mut dyn day_core::LayoutOps, children: &[RNode], bounds: day_spec::Rect) {
        if let Some(&child) = children.first() {
            let width = bounds.size.width;
            let header = cx.measure_leaf(day_spec::Proposal::new(Some(width), None));
            let border = self.border();
            let rect = day_spec::Rect::new(
                border,
                header.height,
                (width - 2.0 * border).max(0.0),
                (bounds.size.height - header.height - border).max(0.0),
            );
            cx.place_child_native(child, rect);
        }
    }
}

fn bind_header(cx: &mut BuildCx, node: RNode, title: TextSource, expanded: AnyBinding<bool>) {
    let initial = expanded.get_untracked();
    let set_state = move |tree: &mut dyn day_core::TreeOps, on| {
        tree.set_a11y(
            node,
            day_spec::A11yProps {
                expanded: Some(on),
                ..Default::default()
            },
        );
    };
    with_tree(|tree| set_state(tree, initial));
    title.bind_to(node, |v| Box::new(DisclosurePatch::Title(v)), true);
    bind_seeded(
        initial,
        move || expanded.get(),
        move |v| {
            with_tree(|tree| {
                tree.patch(node, Box::new(DisclosurePatch::Expanded(*v)), false);
                set_state(tree, *v);
            });
        },
    );
    cx.on(node, move |event| {
        let current = expanded.get_untracked();
        let next = match event {
            Event::Pressed => !current,
            Event::ToggleChanged(on) => *on,
            _ => return,
        };
        if current != next {
            expanded.write_commit(next);
        }
    });
}

#[cfg(feature = "conformance")]
mod conformance {
    use super::*;
    use day_core::conformance::{Case, Drive};

    // Synthetic control titles and body text for the conformance driver.
    #[day_macros::test(day_core)]
    fn disclosure_binding_and_lifetime() -> Case {
        Case::new()
            .proves(KIND)
            .proves(GROUP_KIND)
            .proves_cap(Cap::DisclosureGroup)
            .page(|| {
                let open = Signal::new(true);
                column((
                    disclosure_group("Details", || label("Body").id(day_core::id!(details_body)))
                        .expanded(open)
                        .id(day_core::id!(details_header)),
                    button("Open")
                        .action(move || open.set(true))
                        .id(day_core::id!(open_details)),
                    label(move || open.get().to_string()).id(day_core::id!(details_state)),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_visible("details_body").await?;
                d.tap("details_header").await?;
                d.assert_text("details_state", "false").await?;
                d.assert_missing("details_body").await?;
                d.tap("open_details").await?;
                d.assert_visible("details_body").await
            })
    }
}
