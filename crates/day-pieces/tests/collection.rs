// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Recycling exercised through the actual native-scroll protocol on day-mock.
use day_core::{AnyPiece, with_tree};
use day_mock::{MockProbe, MockToolkit};
use day_pieces::prelude::*;
use day_reactive::flush_sync;
use day_spec::{Point, Size, WindowOptions};
use std::{cell::Cell, rc::Rc};
fn boot(root: impl FnOnce() -> AnyPiece + 'static) -> MockProbe {
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    day_core::launch_with(
        mock,
        WindowOptions {
            size: Size::new(400., 600.),
            ..Default::default()
        },
        root,
    );
    flush_sync();
    probe
}

#[test]
fn million_items_use_one_screen_of_views_and_no_key_snapshot() {
    let view = Signal::new(CollectionViewport::default());
    let reads = Rc::new(Cell::new(0));
    let builds = Rc::new(Cell::new(0));
    let (read, build) = (reads.clone(), builds.clone());
    let probe = boot(move || {
        let source = indexed_items(
            || 1_000_000,
            move |i| {
                read.set(read.get() + 1);
                i
            },
            |i| *i,
        );
        collection(source, move |slot| {
            build.set(build.get() + 1);
            label(move || slot.get().to_string()).id_of(move || day_core::id!(tile, slot.key()))
        })
        .layout(grid_layout().columns(Columns::fixed(4)).item_length(100.))
        .overscan(0.)
        .viewport(view)
        .any()
    });
    let scroll = probe.find_by_kind("day.scroll")[0].0;
    assert_eq!(view.get().visible, (0..24).collect::<Vec<_>>());
    let survivor = with_tree(|t| t.find_by_id("tile:4")).unwrap();
    probe.scroll_by_user(scroll, Point::new(0., 100.));
    flush_sync();
    assert_eq!(with_tree(|t| t.find_by_id("tile:4")), Some(survivor));
    probe.scroll_by_user(scroll, Point::new(0., 24_999_400.));
    flush_sync();
    assert_eq!(view.get().visible, (999_976..1_000_000).collect::<Vec<_>>());
    assert!(with_tree(|t| t.find_by_id("tile:999999")).is_some());
    assert!(with_tree(|t| t.find_by_id("tile:4")).is_none());
    assert_eq!(builds.get(), 24);
    assert!(reads.get() < 200);
}

#[test]
fn edits_and_layout_changes_keep_the_top_key_then_release_removed_cells() {
    let view = Signal::new(CollectionViewport::default());
    let data = Signal::new((0..500).collect::<Vec<i32>>());
    let cols = Signal::new(2);
    let probe = boot(move || {
        collection(items(move || data.get(), |n| *n), |slot| {
            label(move || slot.get().to_string()).id_of(move || day_core::id!(tile, slot.key()))
        })
        .layout_by(move || {
            Box::new(
                grid_layout()
                    .columns(Columns::fixed(cols.get()))
                    .item_length(100.),
            )
        })
        .viewport(view)
        .any()
    });
    probe.scroll_by_user(probe.find_by_kind("day.scroll")[0].0, Point::new(0., 1000.));
    flush_sync();
    let key = with_tree(|t| t.find_by_id("tile:20")).unwrap();
    data.update(|v| v.splice(0..0, [-4, -3, -2, -1]).for_each(drop));
    flush_sync();
    assert_eq!(view.get().visible[0], 24);
    cols.set(4);
    flush_sync();
    assert_eq!(view.get().visible[0], 24);
    assert_eq!(with_tree(|t| t.find_by_id("tile:20")), Some(key));
    data.set(Vec::new());
    flush_sync();
    assert_eq!(view.get().realized, Vec::<usize>::new());
    assert!(with_tree(|t| t.find_by_id("tile:20")).is_none());
}

#[test]
fn horizontal_scroll_transposes_placement() {
    let view = Signal::new(CollectionViewport::default());
    let probe = boot(move || {
        collection(indexed_items(|| 100, |i| i, |i| *i), |slot| {
            label(move || slot.get().to_string())
        })
        .layout(grid_layout().columns(Columns::fixed(2)).item_length(80.))
        .horizontal()
        .overscan(0.)
        .viewport(view)
        .any()
    });
    probe.scroll_by_user(probe.find_by_kind("day.scroll")[0].0, Point::new(800., 0.));
    flush_sync();
    assert_eq!(view.get().visible, (20..30).collect::<Vec<_>>());
    let f = probe.find_by_kind("day.label")[0].1.frame;
    assert_eq!(f.size, Size::new(80., 300.));
}

#[test]
fn recycled_taps_toggle_the_new_key_and_activate_after_selection() {
    use day_spec::{Event, NodeId};
    let selected = Signal::new(Vec::<usize>::new());
    let last = Signal::new(None);
    let probe = boot(move || {
        collection(indexed_items(|| 10_000, |i| i, |i| *i), |slot| {
            label(move || slot.key().to_string())
        })
        .layout(grid_layout().item_length(600.))
        .overscan(0.)
        .multi_selection(selected)
        .on_activate(move |key| last.set(Some((key, selected.get()))))
        .any()
    });
    let node = NodeId(probe.find_by_kind("day.label")[0].1.node);
    probe.emit(node, Event::Tap(Point::new(3., 3.)));
    assert_eq!(last.get(), Some((0, vec![0])));
    probe.scroll_by_user(probe.find_by_kind("day.scroll")[0].0, Point::new(0., 1200.));
    flush_sync();
    probe.emit(node, Event::Tap(Point::new(3., 3.)));
    assert_eq!(last.get(), Some((2, vec![0, 2])));
    probe.emit(node, Event::Tap(Point::new(3., 3.)));
    assert_eq!(last.get(), Some((2, vec![0])));
}

#[test]
fn a_same_length_revision_rebinds_and_uses_the_indexed_reverse_lookup() {
    let before = Signal::new(true);
    let view = Signal::new(CollectionViewport::default());
    let probe = boot(move || {
        collection(
            indexed_items(
                move || {
                    let _ = before.get();
                    1_000_000
                },
                move |i| {
                    if before.get_untracked() {
                        i
                    } else {
                        999_999 - i
                    }
                },
                |i| *i,
            ),
            |slot| label(move || slot.get().to_string()),
        )
        .layout(grid_layout().item_length(600.))
        .locate(move |key| {
            Some(if before.get_untracked() {
                *key
            } else {
                999_999 - key
            })
        })
        .viewport(view)
        .overscan(0.)
        .any()
    });
    before.set(false);
    flush_sync();
    assert_eq!(view.get().visible, vec![999_999]);
    assert_eq!(probe.find_by_kind("day.label")[0].1.text, "0");
}
