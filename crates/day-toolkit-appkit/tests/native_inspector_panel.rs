// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_os = "macos"))]
fn main() {}

/// An inspector panel that lays out its own content starts below the window's title bar and
/// ends at the window's foot, on either edge, when it is first shown after its host was
/// framed. A trailing panel that scrolls keeps the pane's full height, up under the bar.
#[cfg(target_os = "macos")]
fn main() {
    use day_spec::props::{InspectorPaneProps, InspectorPatch, InspectorProps, PaneEdge};
    use day_spec::{
        NodeId, Platform, Rect, Toolkit, WindowKind, WindowOpenReply, WindowOptions, kinds,
    };
    use day_toolkit_appkit::{AppKit, Handle};
    use std::cell::RefCell;

    /// One window with an inspector whose panel was hidden when the host was framed.
    struct Fixture {
        name: &'static str,
        host: Handle,
        content: Handle,
        panel: Handle,
        /// The panel is one scroll view, so a trailing one runs up under the title bar.
        under_bar: bool,
    }

    thread_local! {
        static RUNNING: RefCell<Option<(AppKit, Vec<Fixture>)>> = const { RefCell::new(None) };
    }

    /// How far the window's chrome reaches down over its content view.
    fn chrome(host: &Handle) -> f64 {
        let window = host.window().expect("the host is in a window");
        (host.frame().size.height - window.contentLayoutRect().size.height).max(0.0)
    }

    /// A pane's top and bottom edges, in points below the window's chrome.
    fn edges(pane: &Handle, host: &Handle) -> (f64, f64) {
        let rect = pane.convertRect_toView(pane.bounds(), Some(host));
        (rect.origin.y, rect.origin.y + rect.size.height)
    }

    fn check(fixture: &Fixture) {
        let inset = chrome(&fixture.host);
        assert!(inset > 0.0, "{}: the window has chrome", fixture.name);
        let (content_top, content_bottom) = edges(&fixture.content, &fixture.host);
        let (top, bottom) = edges(&fixture.panel, &fixture.host);
        assert!(
            content_top.abs() < 0.5,
            "{}: the content starts below the title bar, at {content_top}",
            fixture.name
        );
        let expected = if fixture.under_bar { -inset } else { 0.0 };
        assert!(
            (top - expected).abs() < 0.5,
            "{}: the panel starts at {top}, expected {expected}",
            fixture.name
        );
        assert!(
            (bottom - content_bottom).abs() < 0.5 && bottom > top + 100.0,
            "{}: the panel ends at {bottom}, the content at {content_bottom}",
            fixture.name
        );
    }

    std::thread::spawn(|| {
        // Foundation may scan a large cached Cargo deps directory during native startup.
        std::thread::sleep(std::time::Duration::from_secs(60));
        eprintln!("native inspector panel timed out");
        std::process::exit(2);
    });
    AppKit::new().run(
        WindowOptions {
            title: "Fixture hidden owner".into(),
            start_hidden: true,
            ..Default::default()
        },
        Box::new(|mut toolkit, _, _| {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let cases = [
                    ("trailing, own layout", PaneEdge::Trailing, false),
                    ("leading, own layout", PaneEdge::Leading, false),
                    ("trailing, scrolling", PaneEdge::Trailing, true),
                ];
                let mut fixtures = Vec::new();
                for (index, (name, edge, panel_scrolls)) in cases.into_iter().enumerate() {
                    let base = 100 * (index as u64 + 1);
                    let options = WindowOptions {
                        title: format!("Fixture inspector {index}"),
                        start_hidden: true,
                        ..Default::default()
                    };
                    let WindowOpenReply::Open(host) =
                        toolkit.open_window(NodeId(base), &options, WindowKind::Normal)
                    else {
                        panic!("AppKit must open a native window");
                    };
                    let inspector = toolkit.realize(
                        kinds::INSPECTOR,
                        &InspectorProps {
                            visible: false,
                            width: 260.0,
                            edge,
                            panel_scrolls,
                        },
                        NodeId(base + 1),
                    );
                    let content = toolkit.realize(
                        kinds::INSPECTOR_PANE,
                        &InspectorPaneProps { panel: false },
                        NodeId(base + 2),
                    );
                    let panel = toolkit.realize(
                        kinds::INSPECTOR_PANE,
                        &InspectorPaneProps { panel: true },
                        NodeId(base + 3),
                    );
                    toolkit.insert(&host, &inspector, 0);
                    toolkit.insert(&inspector, &content, 0);
                    toolkit.insert(&inspector, &panel, 1);
                    let frame = host.frame().size;
                    let client = Rect::new(0.0, 0.0, frame.width, frame.height - chrome(&host));
                    toolkit.set_frame(&inspector, client, None);
                    // The panel is shown after the host has its frame.
                    toolkit.update(
                        &inspector,
                        kinds::INSPECTOR,
                        &InspectorPatch::Visible(true),
                        None,
                    );
                    fixtures.push(Fixture {
                        name,
                        host,
                        content,
                        panel,
                        under_bar: edge == PaneEdge::Trailing && panel_scrolls,
                    });
                }
                RUNNING.with(|r| *r.borrow_mut() = Some((toolkit, fixtures)));
            }));
            if result.is_err() {
                std::process::exit(1);
            }
            // After the turn on which the toolkit places a panel it has just shown.
            AppKit::post(Box::new(|| {
                AppKit::post(Box::new(|| {
                    let result = std::panic::catch_unwind(|| {
                        RUNNING.with(|r| {
                            let mut running = r.borrow_mut();
                            let (toolkit, fixtures) = running.as_mut().unwrap();
                            for fixture in fixtures.iter() {
                                fixture.host.layoutSubtreeIfNeeded();
                                check(fixture);
                            }
                            for fixture in fixtures.iter() {
                                toolkit.close_window(&fixture.host);
                            }
                        });
                    });
                    if result.is_ok() {
                        println!("native inspector panels start and end where their content does");
                    }
                    std::process::exit(i32::from(result.is_err()));
                }));
            }));
        }),
    );
}
