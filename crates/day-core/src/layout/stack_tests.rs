// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::tree::id_to_rnode;

fn node(id: u64) -> RNode {
    id_to_rnode(NodeId(id))
}

#[derive(Default)]
struct Probe {
    placed: Vec<Rect>,
    em: f64,
}

impl LayoutOps for Probe {
    fn grouped_row_metrics(&mut self) -> RowMetrics {
        unreachable!()
    }
    fn stack_spacing(&self) -> f64 {
        8.0
    }
    fn label_spacing(&self, child: RNode, _edge: Edges) -> Option<LabelSpacing> {
        (child == node(1) || child == node(2)).then(|| LabelSpacing::from_em(self.em, 2.0))
    }
    fn measure_child(&mut self, _: RNode, p: Proposal) -> Size {
        Size::new(10.0, p.height.unwrap_or(10.0))
    }
    fn place_child(&mut self, _: RNode, rect: Rect) {
        self.placed.push(rect);
    }
    fn flex_of(&self, child: RNode) -> Flex {
        Flex {
            is_spacer: child == node(4),
            is_group: child == node(5),
            grow_h: child == node(6),
            ..Flex::default()
        }
    }
    fn children_of(&self, _: RNode) -> Vec<RNode> {
        vec![node(1), node(2)]
    }
    fn baseline_of(&mut self, child: RNode, _: Size) -> Option<f64> {
        self.label_spacing(child, Edges::TOP).map(|_| 7.0)
    }
    fn measure_leaf(&mut self, _: Proposal) -> Size {
        unreachable!()
    }
    fn set_scroll_content(&mut self, _: Size) {
        unreachable!()
    }
    fn origin_in_window(&mut self) -> Option<Point> {
        None
    }
}

fn stack(axis: Axis, spacing: Option<f64>) -> StackLayout {
    StackLayout {
        axis,
        spacing,
        align: CrossAlign::Leading,
    }
}

#[test]
fn text_edges_follow_the_font_across_transparent_groups() {
    let mut cx = Probe {
        em: 16.0,
        ..Probe::default()
    };
    let items = [node(3), node(5), node(3)];
    let column = stack(Axis::Vertical, None);
    // Three gaps after flattening: 6 above text, 2 between labels, 10 below.
    let size = column.measure(&mut cx, &items, Proposal::UNCONSTRAINED);
    assert_eq!(size, Size::new(10.0, 58.0));
    assert_eq!(column.baseline(&mut cx, &items, size), Some(23.0));
    column.place(
        &mut cx,
        &items,
        Rect::new(0.0, 0.0, size.width, size.height),
    );
    assert_eq!(
        cx.placed.iter().map(|r| r.origin.y).collect::<Vec<_>>(),
        [0.0, 16.0, 28.0, 48.0]
    );
    cx.em = 32.0;
    assert_eq!(
        column.measure(&mut cx, &items, Proposal::UNCONSTRAINED),
        Size::new(10.0, 74.0)
    );
    assert_eq!(
        stack(Axis::Horizontal, None).measure(&mut cx, &items, Proposal::UNCONSTRAINED),
        Size::new(64.0, 10.0)
    );
}

#[test]
fn spacer_takes_one_minimum_and_shares_the_remaining_proposal() {
    let mut cx = Probe::default();
    let items = [node(3), node(4), node(6)];
    let column = stack(Axis::Vertical, None);
    assert_eq!(
        column.measure(&mut cx, &items, Proposal::UNCONSTRAINED),
        Size::new(10.0, 28.0)
    );
    column.place(&mut cx, &items, Rect::new(0.0, 0.0, 10.0, 58.0));
    assert_eq!(cx.placed[1], Rect::new(0.0, 10.0, 0.0, 28.0));
    assert_eq!(cx.placed[2], Rect::new(0.0, 38.0, 10.0, 20.0));
}

#[test]
fn explicit_gaps_include_zero_and_override_the_spacer_minimum() {
    let mut cx = Probe::default();
    let items = [node(5), node(4), node(3)];
    for (gap, height) in [(0.0, 30.0), (5.0, 45.0)] {
        let column = stack(Axis::Vertical, Some(gap));
        assert_eq!(
            column.measure(&mut cx, &items, Proposal::UNCONSTRAINED),
            Size::new(10.0, height)
        );
    }
}

#[test]
fn padding_only_masks_label_spacing_on_the_padded_edge() {
    let padding = PaddingLayout {
        insets: std::cell::Cell::new(Insets::new(5., 15., 0., 0.)),
    };
    assert!(!padding.forwards_label_spacing(Edges::TOP));
    assert!(padding.forwards_label_spacing(Edges::BOTTOM));
    padding.insets.set(Insets::new(0., 15., 4., 0.));
    assert!(padding.forwards_label_spacing(Edges::TOP));
    assert!(!padding.forwards_label_spacing(Edges::BOTTOM));
}
