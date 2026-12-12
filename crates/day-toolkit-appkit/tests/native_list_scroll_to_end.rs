// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    native::run();
}

/// `scroll_to_end` on a real AppKit list whose rows size themselves (docs/list.md "Row
/// heights"). The rows in view at the top are short, so the table estimates every row it has
/// not bound as short; the rows near the end are tall. The scroll binds them, their heights
/// push the end further down, and the list must follow it there: its footer ends at the
/// viewport's end, after the first scroll and again after more rows arrive.
#[cfg(target_os = "macos")]
mod native {
    use day_pieces::prelude::*;
    use day_spec::{Size, WindowOptions};
    use day_toolkit_appkit::AppKit;
    use objc2::{MainThreadMarker, Message, rc::Retained};
    use objc2_app_kit::{NSApplication, NSTableView, NSView};

    /// Rows from this one on carry three more lines.
    const TALL_FROM: u64 = 20;

    fn find_table(view: &NSView) -> Option<Retained<NSTableView>> {
        if let Some(table) = view.downcast_ref::<NSTableView>() {
            return Some(table.retain());
        }
        view.subviews().iter().find_map(|v| find_table(&v))
    }

    fn table() -> Retained<NSTableView> {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        find_table(&app.windows().objectAtIndex(0).contentView().unwrap()).unwrap()
    }

    fn check(ok: bool, what: &str) {
        if !ok {
            eprintln!("native list scroll to end: FAILED {what}");
            std::process::exit(1);
        }
        println!("native list scroll to end: {what}");
    }

    /// How far the end of the table's last row (the footer) is below the viewport's end.
    fn distance(table: &NSTableView) -> f64 {
        let rows = table.numberOfRows();
        let end = table.rectOfRow(rows - 1);
        let visible = table.visibleRect();
        end.origin.y + end.size.height - (visible.origin.y + visible.size.height)
    }

    /// Ask for the end, give the rows time to settle, and check the footer ends in view.
    async fn scroll_to_end(end: Trigger, rows: usize, what: &str) {
        end.notify();
        day_core::sleep(1500).await;
        let table = table();
        let away = distance(&table);
        check(
            table.numberOfRows() == rows as isize + 1 && away.abs() < 1.,
            &format!(
                "{what}: the footer ends at the viewport's end ({away:.0} pt away, {} rows)",
                table.numberOfRows()
            ),
        );
    }

    pub fn run() {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(30));
            eprintln!("native list scroll to end: timed out");
            std::process::exit(2);
        });
        day_core::launch_with(
            AppKit::new(),
            WindowOptions {
                title: "Fixture scroll to end".into(),
                size: Size::new(400., 400.),
                ..Default::default()
            },
            || {
                let rows = Signal::new((0..300u64).collect::<Vec<_>>());
                let end = Trigger::new();
                day_core::task(async move {
                    day_core::sleep(400).await;
                    scroll_to_end(end, 300, "after a scroll to the end").await;
                    // A hundred more rows, all tall: the end moves again.
                    rows.update(|v| v.extend(300..400));
                    day_core::sleep(300).await;
                    scroll_to_end(end, 400, "after more rows and another scroll").await;
                    std::process::exit(0);
                });
                list(items(move || rows.get(), |r: &u64| *r), move |slot| {
                    let n = move || slot.get();
                    column((
                        label(move || format!("Row {}", n())),
                        when(
                            move || n() >= TALL_FROM,
                            || {
                                column((
                                    label("Second line"),
                                    label("Third line"),
                                    label("Fourth line"),
                                ))
                            },
                        ),
                    ))
                    .align(HAlign::Leading)
                    .padding(8.)
                    .grow(Dimension::Width)
                })
                .row_height(RowHeight::Automatic)
                .scroll_to_end(end)
                .footer(|| label("Footer").padding(8.))
                .grow(Dimension::Both)
                .any()
            },
        );
    }
}
