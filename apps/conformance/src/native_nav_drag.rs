// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Opt-in fixtures for the native sidebar drag drivers (`tests/ios-nav-drag` and
//! `apps/conformance/scripts/android-nav-drag.py`). Only a driver sends touch input: the rows
//! move when the toolkit's own sidebar reports the drop, never through a scripted reorder.

use day::prelude::*;

/// One feed's row. Beta and Gamma carry a menu and the others do not, so a driver can drag
/// each kind and tell that a long press still opens a row's menu.
fn feed(key: &str, marked: Signal<u32>) -> NavItem<String> {
    let row = item(key.to_string(), key.to_string());
    if matches!(key, "Beta" | "Gamma") {
        row.context_menu(vec![
            menu_item("Mark Read").action(move || marked.update(|n| *n += 1)),
        ])
    } else {
        row
    }
}

/// The first row, which stays put. Its title counts the menu commands chosen.
fn today(marked: Signal<u32>) -> impl NavContent<String> {
    nav_items(
        move || vec![marked.get()],
        |marked: &u32| {
            item("today".to_string(), format!("Today {marked}")).page(|| label("Page today"))
        },
    )
}

/// The last row, fixed in a section of its own.
fn starred() -> NavItem<String> {
    item("starred".to_string(), "Starred").page(|| label("Page starred"))
}

/// A sidebar with a fixed row, four feeds that drag among themselves, and a fixed row in a
/// section of its own (`DAY_NATIVE_NAV_DRAG_TEST=1`).
pub fn page() -> impl Piece {
    let feeds = Signal::new(
        ["Alpha", "Beta", "Gamma", "Delta"]
            .map(String::from)
            .to_vec(),
    );
    let marked = Signal::new(0u32);
    // Nothing is selected, so a phone opens on the sidebar and not on a page pushed over it.
    nav(Signal::new(String::new()))
        .style(NavStyle::Sidebar)
        .items(today(marked))
        .section(
            "Feeds",
            nav_items(move || feeds.get(), move |key: &String| feed(key, marked)),
        )
        .section("Kept", starred())
        .destination(|key: &String| label(format!("Page {key}")))
        .reorder_items(
            |key: &String| !matches!(key.as_str(), "today" | "starred"),
            move |moved, target| {
                feeds.update(|rows| {
                    let from = rows.iter().position(|key| *key == moved);
                    let to = rows.iter().position(|key| *key == target);
                    if let (Some(from), Some(to)) = (from, to) {
                        let row = rows.remove(from);
                        rows.insert(to, row);
                    }
                });
            },
        )
}

/// The same feeds in two sections that rows drag between (`DAY_NATIVE_NAV_DRAG_TEST=regroup`).
pub fn regroup_page() -> impl Piece {
    // Each feed with the id of the section it is in, in the sidebar's order.
    let feeds = Signal::new(
        [
            ("Alpha", "inbox"),
            ("Beta", "inbox"),
            ("Gamma", "later"),
            ("Delta", "later"),
        ]
        .map(|(key, section)| (key.to_string(), section))
        .to_vec(),
    );
    let marked = Signal::new(0u32);
    let rows_of = move |section: &'static str| {
        nav_items(
            move || {
                feeds.with(|rows| {
                    rows.iter()
                        .filter(|(_, held)| *held == section)
                        .map(|(key, _)| key.clone())
                        .collect::<Vec<_>>()
                })
            },
            move |key: &String| feed(key, marked),
        )
    };
    nav(Signal::new(String::new()))
        .style(NavStyle::Sidebar)
        .items(today(marked))
        .section_id("inbox", "Inbox", rows_of("inbox"))
        .section_id("later", "Later", rows_of("later"))
        .section("Kept", starred())
        .destination(|key: &String| label(format!("Page {key}")))
        .regroup_items(
            |key: &String| match key.as_str() {
                "today" | "starred" => NavDrag::Fixed,
                _ => NavDrag::Reorder,
            },
            move |drop: NavDrop<String>| {
                let section = match drop.section.as_deref() {
                    Some("inbox") => "inbox",
                    Some("later") => "later",
                    _ => return,
                };
                feeds.update(|rows| {
                    rows.retain(|(key, _)| *key != drop.moved);
                    // Before the row named, or after the section's last row.
                    let at = drop
                        .before
                        .as_ref()
                        .and_then(|before| rows.iter().position(|(key, _)| key == before))
                        .or_else(|| {
                            rows.iter()
                                .rposition(|(_, held)| *held == section)
                                .map(|last| last + 1)
                        })
                        .unwrap_or(rows.len());
                    rows.insert(at, (drop.moved.clone(), section));
                });
            },
        )
}
