// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
//! Native GTK list selection, model changes and scrolling.
use day_spec::{
    Event, ListScroll, ListSource, NodeId, RowAlign, Toolkit, kinds,
    props::{ListPatch, ListProps, RowHeight},
};
use day_toolkit_gtk::Gtk;
use gtk4::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn drain() {
    let context = gtk4::glib::MainContext::default();
    while context.pending() {
        context.iteration(false);
    }
}
fn main() {
    gtk4::init().expect("native selection test needs a display");
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut toolkit = Gtk::new();
    toolkit.set_event_sink(Box::new({
        let events = events.clone();
        move |_, event| {
            if let Event::SelectionChanged(row) = event {
                events.borrow_mut().push(row);
            }
        }
    }));
    let host = toolkit.realize(
        kinds::LIST,
        &ListProps {
            selectable: true,
            ..Default::default()
        },
        NodeId(41),
    );
    // Shown, so GtkListView binds rows.
    let window = gtk4::Window::new();
    window.set_default_size(320, 480);
    window.set_child(Some(&host));
    window.present();
    let list = host
        .downcast_ref::<gtk4::ScrolledWindow>()
        .unwrap()
        .child()
        .unwrap()
        .downcast::<gtk4::ListView>()
        .unwrap();
    let selection = list
        .model()
        .unwrap()
        .downcast::<gtk4::SingleSelection>()
        .unwrap();
    let count = Rc::new(Cell::new(5));
    // Every bind, as (row, physical cell).
    let binds = Rc::new(RefCell::new(Vec::<(usize, usize)>::new()));
    toolkit.update(&host, kinds::LIST, &ListPatch::Selected(vec![3]), None);
    let source = ListSource {
        first_visible: None,
        viewport: None,
        reader_scroll: None,
        is_supplement: None,
        is_static_row: None,
        is_header: None,
        len: Rc::new({
            let count = count.clone();
            move || count.get()
        }),
        token_at: Rc::new(|row| row as u64),
        bind_row: Rc::new({
            let binds = binds.clone();
            move |row, cell| binds.borrow_mut().push((row, cell as usize))
        }),
        bind_pinned: Rc::new(|_, _| {}),
        recycle: Rc::new(|_| {}),
        release: Rc::new(|_| {}),
        layout_cell: Rc::new(|_, _| {}),
        cell_height: Rc::new(|_| 0.0),
        reorder: None,
        delete: None,
        swipe: None,
    };
    toolkit.attach_list(&host, source.clone());
    drain();
    assert_eq!(
        selection.selected(),
        3,
        "selection before source attachment survives the first reload"
    );
    assert!(
        events.borrow().is_empty(),
        "programmatic sync does not echo"
    );
    toolkit.update(&host, kinds::LIST, &ListPatch::Selected(vec![1]), None);
    drain();
    assert!(selection.is_selected(1));
    assert!(!selection.is_selected(3));
    let cells = |binds: &[(usize, usize)]| {
        let mut cells = binds.to_vec();
        cells.sort_unstable();
        cells
    };
    let before = cells(&binds.borrow());
    assert_eq!(before.len(), 5, "the first fill binds every row once");
    binds.borrow_mut().clear();
    toolkit.update(&host, kinds::LIST, &ListPatch::Reload, None);
    drain();
    // A same-size reload re-binds the cells it has; new cells would leave the old rows
    // (and their running effects) behind in day-core.
    assert_eq!(
        cells(&binds.borrow()),
        before,
        "a same-size reload re-binds each row in its own cell"
    );
    assert_eq!(selection.selected(), 1, "reload preserves native selection");
    assert!(events.borrow().is_empty());
    selection.set_selected(4);
    assert_eq!(
        &*events.borrow(),
        &[4],
        "user selection reports exactly once"
    );
    events.borrow_mut().clear();
    toolkit.update(&host, kinds::LIST, &ListPatch::Reload, None);
    drain();
    assert_eq!(
        selection.selected(),
        4,
        "user selection also survives reload"
    );
    assert!(events.borrow().is_empty());
    count.set(2);
    toolkit.update(&host, kinds::LIST, &ListPatch::Reload, None);
    drain();
    assert_eq!(selection.selected(), gtk4::INVALID_LIST_POSITION);
    toolkit.update(&host, kinds::LIST, &ListPatch::Selected(vec![0]), None);
    toolkit.update(&host, kinds::LIST, &ListPatch::Selected(vec![]), None);
    drain();
    assert_eq!(
        selection.selected(),
        gtk4::INVALID_LIST_POSITION,
        "empty sync clears native selection"
    );
    assert!(events.borrow().is_empty());
    // The last request wins even when reload and multiple patches share one idle turn.
    count.set(5);
    toolkit.update(&host, kinds::LIST, &ListPatch::Reload, None);
    toolkit.update(&host, kinds::LIST, &ListPatch::Selected(vec![1]), None);
    toolkit.update(&host, kinds::LIST, &ListPatch::Selected(vec![4]), None);
    drain();
    assert_eq!(selection.selected(), 4);
    assert!(
        events.borrow().is_empty(),
        "batched selection sync never echoes"
    );
    selection.set_selected(2);
    assert_eq!(&*events.borrow(), &[2]);
    events.borrow_mut().clear();
    toolkit.update(&host, kinds::LIST, &ListPatch::Selected(vec![]), None);
    drain();
    assert_eq!(selection.selected(), gtk4::INVALID_LIST_POSITION);
    assert!(
        events.borrow().is_empty(),
        "clearing a user selection never echoes"
    );
    window.set_child(None::<&gtk4::Widget>);
    window.destroy();
    toolkit.release(host);

    count.set(4);
    scroll_to_last_row(&mut toolkit, source);
    println!("native list selection, reload, echo suppression and scrolling passed");
}

// Four 32-unit rows in a 120-unit viewport reproduce a GtkListView anchor
// that can repeatedly land at 7 when asked for 8 on Apple silicon.
fn scroll_to_last_row(toolkit: &mut Gtk, mut source: ListSource) {
    let host = toolkit.realize(
        kinds::LIST,
        &ListProps {
            row_height: RowHeight::Uniform(32.0),
            ..Default::default()
        },
        NodeId(42),
    );
    let window = gtk4::Window::new();
    window.set_decorated(false);
    window.set_default_size(320, 120);
    window.set_child(Some(&host));
    source.cell_height = Rc::new(|_| 32.0);
    toolkit.attach_list(&host, source);
    window.present();
    let adj = host
        .downcast_ref::<gtk4::ScrolledWindow>()
        .unwrap()
        .vadjustment();
    let wait = |ready: &mut dyn FnMut() -> bool| {
        let clock = std::time::Instant::now();
        while !ready() {
            assert!(
                clock.elapsed().as_secs() < 3,
                "list still moving at {} of {} minus {}",
                adj.value(),
                adj.upper(),
                adj.page_size()
            );
            drain();
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    };
    wait(&mut || adj.page_size() > 0.0 && adj.upper() > adj.page_size());
    for (row, animated) in [(3, false), (0, false), (3, true)] {
        assert!(toolkit.list_scroll(
            &host,
            ListScroll {
                row: Some(row),
                align: RowAlign::Nearest,
                animated,
            }
        ));
        wait(&mut || toolkit.ui_idle());
        let target = if row == 0 {
            0.0
        } else {
            adj.upper() - adj.page_size()
        };
        assert!(
            (adj.value() - target).abs() < 0.5,
            "row {row}, animated {animated}, expected {target}, got {}",
            adj.value()
        );
    }
    window.set_child(None::<&gtk4::Widget>);
    window.destroy();
    toolkit.release(host);
}
