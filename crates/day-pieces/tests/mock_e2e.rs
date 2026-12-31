// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! M1 acceptance (DESIGN.md §21.2): end-to-end on the mock toolkit. The op log is the
//! fine-grained-invalidation contract: "exactly one mutation op per state change" and
//! "bounded measure calls" are assertions, not aspirations.

use day_core::AnyPiece;
use day_mock::{MockHandle, MockProbe, MockToolkit};
use day_pieces::prelude::*;
use day_reactive::flush_sync;
use day_spec::{Event, NodeId, Size, WindowOptions};
use std::assert_matches;

/// Serializes boots against env mutation: `launch_with` reads process-global env
/// (`DAY_DEEPLINK`), and tests run on parallel threads.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn manual_clock_long_press_extends_the_tooltip_until_the_latest_deadline() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new_with_manual_clock();
    probe.set_touch_tooltips(true);
    day_core::launch_with(mock, WindowOptions::default(), || {
        button("Fixture").tooltip("Fixture hint").any()
    });
    // Gesture ownership is resolved on the first frame after mount.
    probe.advance(17);
    let (_, anchor) = probe.find_by_kind("day.button").pop().unwrap();
    let press = || {
        probe.emit(NodeId(anchor.node), Event::LongPress(day_spec::Point::ZERO));
        flush_sync();
    };
    let closed = || {
        probe
            .log()
            .iter()
            .filter(|s| s.starts_with("close popover "))
            .count()
    };
    press();
    assert!(probe.log().iter().any(|s| s.starts_with("popover #")));
    probe.advance(2000);
    press();
    probe.advance(2999);
    assert_eq!(closed(), 0);
    probe.advance(1);
    flush_sync();
    assert_eq!(closed(), 1);
}

#[test]
fn manual_clock_orders_competing_sleeps_and_serves_new_timers_within_the_advance() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new_with_manual_clock();
    day_core::launch_with(mock, WindowOptions::default(), || label("Fixture").any());
    let log = Signal::new(Vec::new());
    let after = |ms, tag| {
        day_core::task(async move {
            day_core::sleep(ms).await;
            log.update(|l| l.push(tag));
        })
    };
    after(100, "last");
    after(20, "first at 20");
    after(10, "aborted").abort();
    after(0, "zero");
    day_core::task(async move {
        day_core::sleep(10).await;
        log.update(|l| l.push("ten"));
        day_core::sleep(10).await;
        log.update(|l| l.push("second at 20"));
    });
    assert_eq!(log.get(), Vec::<&str>::new());
    probe.advance(0);
    assert_eq!(log.get(), ["zero"]);
    probe.advance(19);
    assert_eq!(log.get(), ["zero", "ten"]);
    probe.advance(81);
    assert_eq!(
        log.get(),
        ["zero", "ten", "first at 20", "second at 20", "last"]
    );
}

#[test]
fn popover_dismissal_belongs_to_one_opening_and_unmount_releases_it() {
    let shown = Signal::new(true);
    let open = Signal::new(false);
    let help = Signal::new("Fixture hint");
    let title = Signal::new("Fixture trigger");
    let probe = boot(move || {
        when(
            move || shown.get(),
            move || {
                button(move || title.get())
                    .tooltip(move || help.get())
                    .popover(open, || label("Fixture panel").id(id!(fixture_panel)))
            },
        )
    });
    let panel =
        || day_core::with_tree(|t| t.find_by_id("fixture_panel").and_then(|n| t.parent_of(n)));
    let (anchor, _) = probe.find_by_kind("day.button").pop().unwrap();
    let has_help = |value: &str| {
        probe
            .log()
            .contains(&format!("tooltip #{} {value:?}", anchor.0))
    };
    assert!(has_help("Fixture hint"));
    help.set("");
    flush_sync();
    assert!(has_help(""));
    let mark = probe.log_len();
    title.set("Renamed fixture");
    flush_sync();
    assert!(
        probe
            .log_since(mark)
            .contains(&format!(r#"tooltip #{} """#, anchor.0))
    );
    open.set(true);
    flush_sync();
    let first = day_core::rnode_to_id(panel().unwrap());
    probe.emit(first, Event::PopoverDismissed);
    flush_sync();
    assert!(!open.get_untracked());
    assert!(panel().is_none());
    open.set(true);
    flush_sync();
    let second = panel().unwrap();
    probe.emit(first, Event::PopoverDismissed);
    flush_sync();
    assert!(open.get_untracked());
    assert_eq!(panel(), Some(second));
    toast("Fixture status");
    toast("");
    assert_eq!(
        probe
            .log()
            .iter()
            .filter(|op| op.starts_with("toast "))
            .count(),
        1
    );
    shown.set(false);
    flush_sync();
    assert!(panel().is_none());
    assert_eq!(
        probe
            .log()
            .iter()
            .filter(|op| op.starts_with("close popover "))
            .count(),
        2
    );
}

#[test]
fn window_resize_updates_the_mounted_popover_host_only_when_its_size_changes() {
    let open = Signal::new(false);
    let probe =
        boot(move || button("Fixture").popover(open, || label("Fixture panel").frame(200., 120.)));
    open.set(true);
    flush_sync();
    let resize = |width, height| {
        day_core::with_tree(|tree| {
            tree.set_root_size(tree.root_node(), Size::new(width, height));
            tree.layout_if_needed();
        });
    };
    let mark = probe.log_len();
    resize(140., 90.);
    resize(140., 90.);
    resize(500., 400.);
    let changes: Vec<_> = probe
        .log_since(mark)
        .into_iter()
        .filter(|op| op.starts_with("resize popover "))
        .collect();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(
        changes[0].contains("width: 116.0, height: 66.0"),
        "{changes:?}"
    );
    assert!(
        changes[1].contains("width: 200.0, height: 120.0"),
        "{changes:?}"
    );
}

#[test]
fn dynamic_context_menu_survives_padding_and_uses_live_state() {
    let revision = Signal::new(0);
    let probe = boot(move || {
        label("Fixture row")
            .padding(12.)
            .frame(200., 60.)
            .context_menu(move || vec![menu_item(format!("Fixture revision {}", revision.get()))])
    });
    let (handle, _) = probe.find_by_kind("day.label").into_iter().next().unwrap();
    let provider = probe
        .state
        .borrow()
        .context_menu_providers
        .get(&handle.0)
        .cloned()
        .expect("padding/frame must attach the provider to their native descendant");
    let title = || match &provider(day_spec::Point::new(1., 1.))[0] {
        day_spec::MenuItem::Action { label, .. } => label.clone(),
        _ => panic!("expected fixture action"),
    };
    assert_eq!(title(), "Fixture revision 0");
    revision.set(1);
    assert_eq!(title(), "Fixture revision 1");
}

/// A menu button (docs/menus.md "Menu buttons") hands the toolkit a provider on its own button
/// node; the entries resolve when the menu opens, not when the button was built, and a chosen
/// item's action runs through the ordinary menu-action dispatch. The dayscript `context_menu`
/// step reaches the same menu through the button's element id, and a disabled button opens
/// nothing.
/// A provider is app code: one that removes its own button (a signal write that rebuilds the
/// tree) while still answering items must open nothing, and the released button must leave the
/// registry, so no toolkit hands a freed native handle to its menu presenter.
#[test]
fn a_menu_button_whose_provider_removes_it_opens_nothing() {
    let shown = Signal::new(true);
    let probe = boot(move || {
        column((when(
            move || shown.get(),
            move || {
                menu_button("More", move || {
                    shown.set(false);
                    vec![menu_item("Open").id(id!(open))]
                })
                .id(id!(more))
            },
        ),))
    });
    flush_sync();
    let (handle, _) = probe.find_by_kind("day.button").into_iter().next().unwrap();
    assert!(probe.state.borrow().button_menus.contains_key(&handle.0));
    assert!(probe.press_menu_button(handle.0).is_none());
    flush_sync();
    assert!(!probe.state.borrow().button_menus.contains_key(&handle.0));
    assert!(probe.find_by_kind("day.button").is_empty());
}

#[test]
fn menu_button_resolves_entries_on_open_and_runs_the_chosen_action() {
    let count = Signal::new(0i64);
    let chose = Signal::new(0i64);
    let reader = Signal::new(false);
    let open = Signal::new(true);
    let probe = boot(move || {
        menu_button("More", move || {
            let n = count.get_untracked();
            vec![
                menu_item(format!("Take {n}"))
                    .id(id!(take))
                    .action(move || chose.set(n)),
                menu_separator(),
                menu_item("Reader")
                    .id(id!(reader))
                    .checked(reader)
                    .action(move || reader.set(!reader.get())),
                sub_menu("Share", vec![menu_item("Copy Link").id(id!(copy_link))]),
            ]
        })
        .icon(day_spec::VectorName::from_static("ellipsis").symbol())
        .icon_only()
        .plain()
        .enabled(open)
        .id(id!(more))
    });
    let (handle, button) = probe.find_by_kind("day.button").into_iter().next().unwrap();
    // A press alone runs nothing: the toolkit opens the menu instead of reporting it.
    probe.emit(NodeId(button.node), Event::Pressed);
    flush_sync();
    assert_eq!(chose.get_untracked(), 0);
    let provider = probe
        .state
        .borrow()
        .button_menus
        .get(&handle.0)
        .cloned()
        .expect("the menu button registers its provider on the button's own node");

    let take = |items: &[day_spec::MenuItem]| match &items[0] {
        day_spec::MenuItem::Action { label, action, .. } => (label.clone(), *action),
        _ => panic!("expected the Take action first"),
    };
    count.set(2);
    flush_sync();
    let items = provider(day_spec::Point::ZERO);
    assert_eq!(items.len(), 4);
    assert_matches!(items[1], day_spec::MenuItem::Separator);
    assert_matches!(
        &items[2],
        day_spec::MenuItem::Action { checked: Some(false), id: Some(id), .. } if id == "reader");
    assert_matches!(&items[3], day_spec::MenuItem::Submenu { items, .. } if items.len() == 1);
    let (label, action) = take(&items);
    assert_eq!(label, "Take 2");
    day_core::dispatch_menu_action(action);
    flush_sync();
    assert_eq!(chose.get_untracked(), 2);

    // The next open sees the state the last choice left: the check mark moved.
    reader.set(true);
    let items = provider(day_spec::Point::ZERO);
    assert_matches!(
        &items[2],
        day_spec::MenuItem::Action {
            checked: Some(true),
            ..
        }
    );

    // The script route: the element id names the button, and its menu answers.
    let node = day_core::with_tree(|t| t.find_by_id("more")).expect("the id names the button");
    assert_eq!(
        day_core::with_tree(|t| t.node_kind(node)),
        Some(day_spec::kinds::BUTTON)
    );
    let menu = day_core::with_tree(|t| t.context_menu_of(node)).expect("the step finds the menu");
    count.set(5);
    assert_eq!(take(&menu(day_spec::Point::ZERO)).0, "Take 5");

    // Disabled: the native control greys out, and nothing opens.
    open.set(false);
    flush_sync();
    assert_eq!(
        provider(day_spec::Point::ZERO),
        [] as [day_spec::MenuItem; 0]
    );
    let (_, button) = probe.find_by_kind("day.button").into_iter().next().unwrap();
    assert!(!button.enabled);
}

/// Generic in its signature, erasing internally: the shape `day::launch` has, so a test can boot
/// a root of any piece type without an `.any()` at every call.
fn boot<P: Piece>(root: impl FnOnce() -> P + 'static) -> MockProbe {
    boot_with_env(None, move || root().any())
}

#[test]
fn link_targets_navigate_or_open_external_urls() {
    let section = Signal::new("welcome".to_string());
    let probe = boot(move || {
        column((
            link("Navigate", "#navigate"),
            link("Missing", "#missing"),
            link("Website", "https://daybrite.dev/#docs"),
            link("Email", "mailto:hello@example.com"),
            nav(section)
                .item("welcome", "Welcome", || label("welcome-page"))
                .item("navigate", "Navigate", || label("navigate-page")),
        ))
    });
    for title in ["Navigate", "Missing", "Website", "Email"] {
        let (_, widget) = probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text == title)
            .unwrap();
        probe.emit(
            NodeId(widget.node),
            Event::Tap(day_spec::Point::new(1.0, 1.0)),
        );
        flush_sync();
        assert_eq!(section.get_untracked(), "navigate");
    }
    assert_eq!(
        probe
            .log()
            .into_iter()
            .filter(|op| op.starts_with("open_url "))
            .collect::<Vec<_>>(),
        [
            "open_url https://daybrite.dev/#docs",
            "open_url mailto:hello@example.com"
        ]
    );
}

#[test]
fn markdown_route_links_keep_bold_and_reparse_reactive_targets() {
    let section = Signal::new("welcome".to_string());
    let text = Signal::new("Open [**Navigate**](#navigate).".to_string());
    let probe = boot(move || {
        column((
            label(text).markdown(),
            nav(section)
                .item("welcome", "Welcome", || label("welcome-page"))
                .item("navigate", "Navigate", || label("navigate-page"))
                .item("settings", "Settings", || label("settings-page")),
        ))
    });
    for (title, target, route) in [
        ("Navigate", "#navigate", "navigate"),
        ("Settings", "#settings", "settings"),
    ] {
        text.set(format!("Open [**{title}**]({target})."));
        flush_sync();
        let (_, widget) = probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text.starts_with("Open "))
            .unwrap();
        assert_eq!(widget.text, format!("Open {title}."));
        let run = widget.runs.iter().find(|r| r.link.is_some()).unwrap();
        assert_eq!(&widget.text[run.range.clone()], title);
        assert_eq!(run.font.weight, Some(day_spec::FontWeight::Bold));
        assert_eq!(run.link.as_deref(), Some(target));
        probe.emit(
            NodeId(widget.node),
            Event::LinkActivated(run.link.clone().unwrap()),
        );
        flush_sync();
        assert_eq!(section.get_untracked(), route);
        assert_eq!(current_route().as_deref(), Some(route));
    }
    assert!(!probe.log().iter().any(|op| op.starts_with("open_url ")));
}

#[test]
fn text_builder_links_use_route_paths_and_query_parameters() {
    let section = Signal::new("welcome".to_string());
    let path = Signal::new(Vec::<String>::new());
    let other_path = Signal::new(Vec::<String>::new());
    let probe = boot(move || {
        column((
            label("").runs_from(
                TextBuilder::new().link("Detail", "#drill/hello%20world?mode=edit%20item"),
            ),
            nav(section)
                .style(NavStyle::Tabs)
                .item("welcome", "Welcome", || label("welcome-page"))
                .item("other", "Other", move || {
                    nav_stack(other_path, label("other-root")).destination(|key| label(key.clone()))
                })
                .item("drill", "Drill", move || {
                    nav_stack(path, label("root")).destination(|key| label(key.clone()))
                }),
        ))
    });
    let (_, widget) = probe
        .find_by_kind("day.label")
        .into_iter()
        .find(|(_, w)| w.text == "Detail")
        .unwrap();
    probe.emit(
        NodeId(widget.node),
        Event::LinkActivated(widget.runs[0].link.clone().unwrap()),
    );
    flush_sync();
    assert_eq!(section.get_untracked(), "drill");
    assert_eq!(path.get_untracked(), ["hello world"]);
    assert!(
        other_path.get_untracked().is_empty(),
        "inactive tabs must not consume the route"
    );
    assert_eq!(route_param("mode").as_deref(), Some("edit item"));
    open_link("#");
    flush_sync();
    assert_eq!(path.get_untracked(), [] as [std::string::String; 0]);
    assert!(!probe.log().iter().any(|op| op.starts_with("open_url ")));
}

#[test]
fn markdown_on_link_overrides_routes_and_can_delegate_to_default() {
    let section = Signal::new("welcome".to_string());
    let probe = boot(move || {
        column((
            label("[Settings](#settings) and [Day](https://daybrite.dev)")
                .markdown()
                .on_link(|target| {
                    if target == "#settings" {
                        // The same override the starter uses for its desktop Settings window.
                        day_core::open_preferences();
                    } else {
                        open_link(target);
                    }
                }),
            nav(section)
                .item("welcome", "Welcome", || label("welcome-page"))
                .item("settings", "Settings", || label("settings-page")),
        ))
    });
    day_core::register_preferences(|| label("preferences"));
    let (_, widget) = probe
        .find_by_kind("day.label")
        .into_iter()
        .find(|(_, w)| w.text == "Settings and Day")
        .unwrap();
    for target in ["#settings", "https://daybrite.dev"] {
        probe.emit(NodeId(widget.node), Event::LinkActivated(target.into()));
        flush_sync();
    }
    assert_eq!(
        section.get_untracked(),
        "welcome",
        "custom handler overrides routing"
    );
    assert_eq!(probe.windows().len(), 1);
    assert!(
        probe
            .log()
            .contains(&"open_url https://daybrite.dev".to_string())
    );
}

fn boot_with_env(
    env: Option<(&str, &str)>,
    root: impl FnOnce() -> AnyPiece + 'static,
) -> MockProbe {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((k, v)) = env {
        // SAFETY: ENV_LOCK is held, and every env write in this test binary takes it; tests that
        // skip the lock only read the env through std, which locks it.
        unsafe { std::env::set_var(k, v) };
    }
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    let options = WindowOptions {
        title: "test".into(),
        size: Size::new(400.0, 600.0),
        ..Default::default()
    };
    day_core::launch_with(mock, options, root);
    if let Some((k, _)) = env {
        // SAFETY: ENV_LOCK is still held; same reasoning as the `set_var` above.
        unsafe { std::env::remove_var(k) };
    }
    probe
}

/// Boot with a named window, for the tests that assert what a window is called. The mock
/// backend is untagged (`debug_title_tag`), so the title asserts verbatim.
fn boot_titled(title: &str, root: impl FnOnce() -> AnyPiece + 'static) -> MockProbe {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    day_core::launch_with(
        mock,
        WindowOptions {
            title: title.into(),
            size: Size::new(400.0, 600.0),
            ..Default::default()
        },
        root,
    );
    probe
}

/// Boot a mock that can present split panes, in a window of `size`, so the launch size class
/// decides the presentation exactly as it does on a real toolkit (docs/size-classes.md).
fn boot_splittable(size: Size, root: impl FnOnce() -> AnyPiece + 'static) -> MockProbe {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    // Read during the build, so it has to be set before launching.
    probe.set_nav_split(true);
    let options = WindowOptions {
        title: "test".into(),
        size,
        ..Default::default()
    };
    day_core::launch_with(mock, options, root);
    probe
}

fn node_id(probe: &MockProbe, kind: &str, index: usize) -> NodeId {
    let found = probe.find_by_kind(kind);
    NodeId(found[index].1.node)
}

/// The `day.container` that directly parents every `day.label`: the piece's z-layering panel,
/// as opposed to the mock's window-root container. (`MockWidget::children` holds child handle ids.)
fn container_of_labels(probe: &MockProbe) -> day_mock::MockWidget {
    let label_handles: Vec<u64> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(h, _)| h.0)
        .collect();
    let mut found: Vec<_> = probe
        .find_by_kind("day.container")
        .into_iter()
        .filter(|(_, w)| label_handles.iter().all(|lh| w.children.contains(lh)))
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected exactly one container parenting the labels"
    );
    found.remove(0).1
}

#[test]
fn counter_updates_exactly_one_op_per_click() {
    let probe = boot(|| {
        let count = Signal::new(0);
        column((
            label(move || format!("Count: {}", count.get())),
            button("+").action(move || count.update(|c| *c += 1)),
        ))
        .spacing(8.0)
        .any()
    });
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].1.text, "Count: 0");

    let btn = node_id(&probe, "day.button", 0);
    probe.clear_log();
    probe.emit(btn, Event::Pressed);

    // The fine-grained guarantee: one native mutation for the click. "Count: 0"→"Count: 1"
    // has identical metrics, so zero frame ops.
    let muts: Vec<String> = probe
        .mutations()
        .into_iter()
        .filter(|m| !m.starts_with("a11y"))
        .collect();
    assert_eq!(
        muts.len(),
        1,
        "expected exactly one mutation, got: {muts:?}"
    );
    assert!(
        muts[0].contains("update day.label"),
        "unexpected op: {}",
        muts[0]
    );
    assert!(muts[0].contains("Count: 1"));

    // Bounded relayout: only the label's path re-measures (label + its ancestors' negotiation).
    assert!(
        probe.measure_calls() <= 6,
        "measure calls not bounded: {} ({:?})",
        probe.measure_calls(),
        probe.log()
    );
}

#[test]
fn a_labeled_row_stacks_when_its_control_cannot_fit_beside_the_label() {
    // The window is 400 wide; "aa" is 16 wide at 8pt/char, the gap 12, so 372 is left: a
    // 390-wide field does not fit and goes under the label (docs/forms.md).
    let probe = boot(|| {
        let name = Signal::new(String::new());
        column((labeled("aa", text_field(name).width(390.0)),)).any()
    });
    let labels = probe.find_by_kind("day.label");
    let fields = probe.find_by_kind("day.text_field");
    assert_eq!(labels[0].1.frame.origin, day_spec::Point::new(0.0, 0.0));
    assert_eq!(
        fields[0].1.frame.origin.x, 0.0,
        "leading-aligned under the label"
    );
    assert!(
        fields[0].1.frame.origin.y >= labels[0].1.frame.size.height,
        "the field sits below the label: {:?} vs {:?}",
        fields[0].1.frame,
        labels[0].1.frame
    );
    assert_eq!(fields[0].1.frame.size.width, 390.0);

    // With room beside the label it stays a row: same line, control after the column.
    let probe = boot(|| {
        let name = Signal::new(String::new());
        column((labeled("aa", text_field(name).width(100.0)),)).any()
    });
    let labels = probe.find_by_kind("day.label");
    let fields = probe.find_by_kind("day.text_field");
    assert_eq!(fields[0].1.frame.origin.x, 16.0 + 12.0);
    assert!(fields[0].1.frame.origin.y < labels[0].1.frame.size.height);
}

#[test]
fn a_stacked_row_leaves_the_form_label_column_to_the_rows_beside_it() {
    // A 45-char label is 360 wide at 8pt/char: in a 400 window its toggle cannot fit beside
    // it, so that row stacks. Its label never sits in the column, so the column stays "aa"
    // and the short row's value keeps its place after it, rather than being squeezed to
    // nothing by a column as wide as the window.
    let probe = boot(|| {
        let on = Signal::new(false);
        form((
            labeled("aa", label("1.0.0")),
            labeled("x".repeat(45), toggle(on)),
        ))
        .any()
    });
    let labels = probe.find_by_kind("day.label");
    let (_, value) = labels
        .iter()
        .find(|(_, w)| w.text == "1.0.0")
        .expect("value label");
    assert!(
        value.frame.size.width > 0.0,
        "the short row's value keeps a visible frame: {:?}",
        value.frame
    );
    assert_eq!(value.frame.origin.x, 16.0 + 12.0);
}

#[test]
fn a_min_width_control_overflows_a_starved_row_and_stacks() {
    // "aa" beside a 320-wide minimum in a 400 window: 372 left, so it fits and stays a row.
    let probe = boot(|| {
        let v = Signal::new(0.5f64);
        column((labeled(
            "aa",
            slider(v).min_width(320.0).grow(Dimension::Both),
        ),))
        .any()
    });
    let sliders = probe.find_by_kind("day.slider");
    assert_eq!(sliders[0].1.frame.origin, day_spec::Point::new(28.0, 0.0));
    assert_eq!(
        sliders[0].1.frame.size.width, 372.0,
        "a grow control still fills the row"
    );
    // A 380 minimum does not: the row stacks, and the slider takes the full width under it.
    let probe = boot(|| {
        let v = Signal::new(0.5f64);
        column((labeled(
            "aa",
            slider(v).min_width(380.0).grow(Dimension::Both),
        ),))
        .any()
    });
    // (The slider's frame is relative to its min-width wrapper, so the stacking shows in the
    // width it is given: the whole row, not the 372 beside the label.)
    let sliders = probe.find_by_kind("day.slider");
    assert_eq!(sliders[0].1.frame.size.width, 400.0);
}

/// The y of the label reading `text`.
fn label_y(probe: &MockProbe, text: &str) -> f64 {
    probe
        .find_by_kind("day.label")
        .into_iter()
        .find(|(_, w)| w.text == text)
        .map_or_else(|| panic!("no label {text:?}"), |(_, w)| w.frame.origin.y)
}

/// A column holding a capped scroll: the title, the scroll, and the button under it.
fn capped_column(cap: f64) -> AnyPiece {
    let lines: Vec<AnyPiece> = (0..60).map(|i| label(format!("line {i}")).any()).collect();
    column((
        label("title"),
        scroll(column(lines)).max_height(cap),
        label("done"),
    ))
    .any()
}

#[test]
fn a_max_height_scroll_yields_to_the_button_under_it() {
    // A cap taller than the 600-point window: the scroll takes what the title and the button
    // leave (600 - 16 - 16), so the button stays on screen at the bottom.
    let probe = boot(|| capped_column(1000.0));
    let scrolls = probe.find_by_kind("day.scroll");
    assert_eq!(scrolls[0].1.frame.size.height, 568.0);
    assert_eq!(label_y(&probe, "done"), 584.0);
    // A cap with room to spare: the scroll stops at it, and the column hugs its children
    // (16 + 100 + 16) instead of filling the window, so "below" sits right under it.
    let probe = boot(|| column((capped_column(100.0), label("below"))).any());
    let scrolls = probe.find_by_kind("day.scroll");
    assert_eq!(scrolls[0].1.frame.size.height, 100.0);
    assert_eq!(label_y(&probe, "done"), 116.0);
    assert_eq!(label_y(&probe, "below"), 132.0);
}

#[test]
fn layout_places_stack_children() {
    let probe = boot(|| {
        column((label("aa"), label("bbbb")))
            .spacing(10.0)
            .align(HAlign::Leading)
            .any()
    });
    let labels = probe.find_by_kind("day.label");
    // 8pt/char, 16pt line: "aa" = 16x16 at y=0; "bbbb" = 32x16 at y=26 (16 + spacing 10).
    assert_eq!(labels[0].1.frame, day_spec::Rect::new(0.0, 0.0, 16.0, 16.0));
    assert_eq!(
        labels[1].1.frame,
        day_spec::Rect::new(0.0, 26.0, 32.0, 16.0)
    );
}

#[test]
fn label_wraps_height_for_width() {
    let probe = boot(|| {
        // 30 chars * 8 = 240pt needed; window 400 - padding 2*150 = 100pt wide → 3 lines.
        column((label("abcdefghijklmnopqrstuvwxyz1234"),))
            .padding(Insets::symmetric(150.0, 0.0))
            .any()
    });
    let labels = probe.find_by_kind("day.label");
    assert_eq!(
        labels[0].1.frame.size,
        Size::new(100.0, 48.0),
        "expected 3 wrapped lines"
    );
}

#[test]
fn toggle_two_way() {
    let flag = Signal::new(false);
    let probe = boot(move || column((toggle(flag),)).any());
    let toggles = probe.find_by_kind("day.toggle");
    assert!(!toggles[0].1.flag);

    // native → signal
    probe.emit(node_id(&probe, "day.toggle", 0), Event::ToggleChanged(true));
    assert!(flag.get_untracked());

    // signal → native
    batch(|| flag.set(false));
    assert!(!probe.find_by_kind("day.toggle")[0].1.flag);
}

#[test]
fn text_field_controlled_echo_is_origin_tagged() {
    let name = Signal::new(String::new());
    let probe = boot(move || column((text_field(name).placeholder("Your name"),)).any());
    let tf = node_id(&probe, "day.text_field", 0);

    probe.clear_log();
    probe.emit(tf, Event::TextChanged("Ada".into()));
    assert_eq!(name.get_untracked(), "Ada");
    // The echo write-back must be origin-tagged so the widget's caret survives (§4.4).
    let echo: Vec<String> = probe
        .mutations()
        .into_iter()
        .filter(|m| m.contains("from_native=true"))
        .collect();
    assert_eq!(
        echo.len(),
        1,
        "expected one origin-tagged echo: {:?}",
        probe.mutations()
    );

    // Programmatic writes reach the widget.
    batch(|| name.set("Bob".into()));
    assert_eq!(probe.find_by_kind("day.text_field")[0].1.text, "Bob");
}

#[test]
fn labeled_names_its_control_unless_the_control_names_itself() {
    let name = Signal::new(String::new());
    let caption = Signal::new("Name".to_string());
    let on = Signal::new(false);
    let probe = boot(move || {
        form((section((
            labeled(move || caption.get(), text_field(name)),
            labeled("Done", toggle(on).a11y(|a| a.label("Finished"))),
        )),))
        .any()
    });
    let label_of = |kind: &str| probe.find_by_kind(kind)[0].1.a11y.label.clone();
    assert_eq!(label_of("day.text_field").as_deref(), Some("Name"));
    assert_eq!(label_of("day.toggle").as_deref(), Some("Finished"));
    batch(|| caption.set("Title".into()));
    assert_eq!(label_of("day.text_field").as_deref(), Some("Title"));
}

#[test]
fn reactive_a11y_strings_follow_their_signals() {
    let level = Signal::new(40.0f64);
    let probe = boot(move || {
        column((progress(move || level.get() / 100.0).a11y(move |a| {
            a.role(Role::Meter)
                .label("Level")
                .value(move || format!("{:.0}%", level.get()))
        }),))
        .any()
    });
    let a11y = || probe.find_by_kind("day.progress")[0].1.a11y.clone();
    assert_eq!(a11y().value.as_deref(), Some("40%"));
    assert_eq!(a11y().role, Role::Meter);

    probe.clear_log();
    batch(|| level.set(72.0));
    let w = a11y();
    // The value re-sent alone merges onto the node: the role and label stay.
    assert_eq!(w.value.as_deref(), Some("72%"));
    assert_eq!(w.label.as_deref(), Some("Level"));
    assert_eq!(w.role, Role::Meter);
    let sends = probe
        .log()
        .iter()
        .filter(|l| l.starts_with("a11y #"))
        .count();
    assert_eq!(sends, 1, "{:?}", probe.log());
}

#[test]
fn a11y_after_layout_wrappers_reaches_the_view() {
    let level = Signal::new(40.0f64);
    let probe = boot(move || {
        column((canvas(|_, _| {})
            .frame(120.0, 120.0)
            .padding(8.0)
            .a11y(move |a| {
                a.role(Role::Meter)
                    .label("Level")
                    .value(move || format!("{:.0}%", level.get()))
            })
            .id(day_core::id!(level_dial)),))
        .any()
    });
    let a11y = || probe.find_by_kind("day.canvas")[0].1.a11y.clone();
    assert_eq!(a11y().label.as_deref(), Some("Level"));
    assert_eq!(a11y().role, Role::Meter);
    assert_eq!(a11y().identifier.as_deref(), Some("level_dial"));
    batch(|| level.set(72.0));
    assert_eq!(a11y().value.as_deref(), Some("72%"));
}

#[test]
fn announce_reaches_the_toolkit_with_its_urgency() {
    let probe = boot(|| column((label("quiet"),)).any());
    announce("Saved");
    announce_urgent("Upload failed");
    assert_eq!(
        probe.state.borrow().announcements,
        vec![
            ("Saved".to_string(), false),
            ("Upload failed".to_string(), true)
        ]
    );
}

#[test]
fn plain_text_field_sends_no_input_traits() {
    let name = Signal::new(String::new());
    let probe = boot(move || column((text_field(name),)).any());
    assert!(
        !probe.log().iter().any(|l| l.contains("set_input_traits")),
        "a field that asks for nothing must not pay for the duty: {:?}",
        probe.log()
    );
    assert_eq!(probe.find_by_kind("day.text_field")[0].1.input_traits, None);
}

#[test]
fn secure_field_carries_its_traits_and_follows_a_reactive_flip() {
    let (pass, hidden) = (Signal::new(String::new()), Signal::new(true));
    let probe = boot(move || {
        column((secure_field(pass)
            .secure(hidden)
            .submit_label(SubmitLabel::Go)
            .max_length(4),))
        .any()
    });
    let traits = || {
        probe.find_by_kind("day.text_field")[0]
            .1
            .input_traits
            .clone()
            .expect("a secure field sends its traits")
    };
    assert_eq!(
        traits(),
        day_spec::InputTraits {
            secure: true,
            read_only: false,
            purpose: InputPurpose::Password,
            submit_label: SubmitLabel::Go,
            max_length: Some(4),
        }
    );

    // The show-password switch: one duty call carrying the whole set, nothing else.
    probe.clear_log();
    batch(|| hidden.set(false));
    let calls: Vec<String> = probe
        .log()
        .into_iter()
        .filter(|l| l.contains("set_input_traits"))
        .collect();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(!traits().secure);
    assert_eq!(traits().purpose, InputPurpose::Password);
}

#[test]
fn secure_flip_on_a_class_swap_toolkit_repoints_the_node() {
    let (pass, hidden) = (Signal::new("hunter2".to_string()), Signal::new(false));
    let probe =
        boot(move || column((text_field(pass).placeholder("Password").secure(hidden),)).any());
    probe.set_secure_class_swap(true);
    let (before, _) = probe.find_by_kind("day.text_field")[0];
    let tf = node_id(&probe, "day.text_field", 0);

    batch(|| hidden.set(true));
    let fields = probe.find_by_kind("day.text_field");
    assert_eq!(
        fields.len(),
        1,
        "the old widget is gone, one replacement stands"
    );
    let (after, w) = &fields[0];
    assert_ne!(*after, before, "the field was rebuilt under a new handle");
    assert_eq!(
        (w.text.as_str(), w.placeholder.as_str()),
        ("hunter2", "Password")
    );
    let state = probe.state.borrow();
    let parents: Vec<_> = state
        .widgets
        .values()
        .filter(|p| p.children.contains(&after.0))
        .collect();
    assert_eq!(parents.len(), 1, "it took the old one's place");
    assert!(!parents[0].children.contains(&before.0));
    drop(state);

    // Later writes and events reach the replacement: the node was re-pointed.
    batch(|| pass.set("correct horse".into()));
    assert_eq!(probe.widget(*after).text, "correct horse");
    probe.emit(tf, Event::TextChanged("battery".into()));
    assert_eq!(pass.get_untracked(), "battery");
}

#[test]
fn max_length_cuts_over_long_input_and_paints_the_cut_back() {
    let code = Signal::new(String::new());
    let probe = boot(move || column((text_field(code).max_length(4),)).any());
    let tf = node_id(&probe, "day.text_field", 0);

    probe.emit(tf, Event::TextChanged("12345".into()));
    assert_eq!(code.get_untracked(), "1234");
    assert_eq!(probe.find_by_kind("day.text_field")[0].1.text, "1234");

    // Typing at the limit leaves the bound value unchanged, so only the direct paint-back
    // can take the extra character out of the native field.
    probe.clear_log();
    probe.emit(tf, Event::TextChanged("1234x".into()));
    assert_eq!(code.get_untracked(), "1234");
    assert!(
        probe
            .mutations()
            .iter()
            .any(|m| m.contains("from_native=false")),
        "{:?}",
        probe.mutations()
    );

    // Characters, not bytes: four of anything fit.
    probe.emit(tf, Event::TextChanged("çé日本語".into()));
    assert_eq!(code.get_untracked(), "çé日本");
}

#[test]
fn slider_value_flows_both_ways() {
    let volume = Signal::new(40.0f64);
    let probe = boot(move || column((slider(volume).range(0.0..=100.0),)).any());
    probe.emit(node_id(&probe, "day.slider", 0), Event::ValueChanged(80.0));
    assert_eq!(volume.get_untracked(), 80.0);
    batch(|| volume.set(25.0));
    assert_eq!(probe.find_by_kind("day.slider")[0].1.value, 25.0);
}

#[test]
fn progress_tracks_signal_with_one_op_per_change() {
    let frac = Signal::new(0.25f64);
    let probe = boot(move || column((progress(move || frac.get()),)).any());

    let bars = probe.find_by_kind("day.progress");
    assert_eq!(bars.len(), 1);
    assert!(!bars[0].1.flag, "determinate bar is not indeterminate");
    assert_eq!(bars[0].1.value, 0.25);

    // One reactive write = exactly one native value patch (the fine-grained guarantee).
    probe.clear_log();
    batch(|| frac.set(0.75));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.progress")[0].1.value, 0.75);
    let value_ops: Vec<String> = probe
        .mutations()
        .into_iter()
        .filter(|m| m.starts_with("update day.progress"))
        .collect();
    assert_eq!(value_ops.len(), 1, "exactly one value patch: {value_ops:?}");
    assert!(value_ops[0].ends_with("value=Some(0.75)"));
}

#[test]
fn spinner_animation_binding_does_not_change_determinate_progress() {
    let animating = Signal::new(true);
    let probe = boot(move || column((progress(0.25).animating(animating),)).any());
    probe.clear_log();
    animating.set(false);
    flush_sync();
    assert_eq!(probe.find_by_kind("day.progress")[0].1.value, 0.25);
    assert!(
        probe
            .mutations()
            .iter()
            .all(|m| !m.starts_with("update day.progress"))
    );

    let probe = boot(move || column((spinner().animating(animating),)).any());
    probe.clear_log();
    animating.set(true);
    flush_sync();
    assert_eq!(
        probe
            .mutations()
            .iter()
            .filter(|m| m.starts_with("update day.progress"))
            .count(),
        1
    );
}

#[test]
fn progress_clamps_out_of_range_fractions() {
    let frac = Signal::new(2.0f64); // above 1.0
    let probe = boot(move || column((progress(move || frac.get()),)).any());
    assert_eq!(probe.find_by_kind("day.progress")[0].1.value, 1.0);
    batch(|| frac.set(-3.0)); // below 0.0
    flush_sync();
    assert_eq!(probe.find_by_kind("day.progress")[0].1.value, 0.0);
}

#[test]
fn spinner_is_indeterminate_and_static() {
    let probe = boot(|| column((spinner(),)).any());
    let bars = probe.find_by_kind("day.progress");
    assert_eq!(bars.len(), 1);
    assert!(bars[0].1.flag, "spinner is indeterminate");
    // An indeterminate spinner has no bound value, so no value patch is ever emitted.
    assert!(
        !probe
            .log()
            .iter()
            .any(|l| l.contains("day.progress") && l.contains("value=") && l.starts_with("update")),
        "spinner emits no value updates"
    );
}

#[test]
fn constant_progress_emits_no_updates() {
    let probe = boot(|| column((progress(0.5f64),)).any());
    assert_eq!(probe.find_by_kind("day.progress")[0].1.value, 0.5);
    // A constant fraction installs no binding: nothing to update after build.
    assert!(
        !probe
            .log()
            .iter()
            .any(|l| l.starts_with("update day.progress")),
        "constant progress never updates"
    );
}

#[test]
fn when_builds_and_disposes() {
    let show = Signal::new(false);
    let probe = boot(move || {
        column((
            label("always"),
            when(move || show.get(), || label("sometimes")),
        ))
        .any()
    });
    assert_eq!(probe.find_by_kind("day.label").len(), 1);

    batch(|| show.set(true));
    flush_sync();
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2);
    assert_eq!(labels[1].1.text, "sometimes");

    probe.clear_log();
    batch(|| show.set(false));
    assert_eq!(probe.find_by_kind("day.label").len(), 1);
    assert!(
        probe.log().iter().any(|l| l.starts_with("release")),
        "expected native release: {:?}",
        probe.log()
    );
}

/// A multi-modifier chain stays one `Decorated<Label>`: it does not nest
/// `Decorated<Decorated<…>>`, and the piece's type survives to the end. This signature is the
/// assertion; if the inherent shadows on `Decorated` were lost, it would stop compiling.
fn typed_chain() -> Decorated<day_pieces::Label> {
    label("chained")
        .padding(4.0)
        .grow(Dimension::Width)
        .id(day_core::id!(chained))
}

#[test]
fn decorated_keeps_the_piece_type_and_applies_in_call_order() {
    let seen: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (a, b) = (seen.clone(), seen.clone());
    let probe = boot(move || {
        label("x")
            .tweak(move |_| a.borrow_mut().push("first"))
            .padding(4.0)
            .tweak(move |_| b.borrow_mut().push("second"))
            .any()
    });
    // Ops run in the order they were chained, whatever they wrap.
    assert_eq!(*seen.borrow(), vec!["first", "second"]);
    assert_eq!(probe.find_by_kind("day.label").len(), 1);

    let probe = boot(|| typed_chain().any());
    assert_eq!(probe.find_by_kind("day.label")[0].1.text, "chained");
}

#[test]
fn typed_builders_reach_through_a_decoration() {
    // The old rule was "typed modifiers before generic ones, or the type is gone". Both orders
    // compile now, and mean the same thing; that this file compiles is half the assertion.
    let probe = boot(|| {
        column((
            button("early").enabled(false).padding(4.0).any(),
            button("late").padding(4.0).enabled(false).any(),
            label("l")
                .font(Font::Caption)
                .selectable()
                .padding(4.0)
                .any(),
            label("r")
                .selectable()
                .padding(4.0)
                .font(Font::Caption)
                .any(),
        ))
        .padding(2.0)
        .spacing(6.0)
        .any()
    });

    let buttons = probe.find_by_kind("day.button");
    assert_eq!(buttons.len(), 2);
    assert!(
        buttons.iter().all(|(_, w)| !w.enabled),
        "`.enabled(false)` must land on the button whichever side of `.padding` it is chained"
    );

    // `.font()` after `.padding()` compiles only because `Decorated` forwards `LabelBuilder`.
    // `.selectable()` is a Decorate op and still targets the node built so far, so both labels
    // chain it before `.padding`; annotator targeting is unchanged by any of this.
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2);
    assert!(
        labels.iter().all(|(_, w)| w.selectable),
        "a Decorate annotator still lands on the piece it was chained onto"
    );
}

#[test]
fn either_builds_the_chosen_arm_without_erasing() {
    // Both arms are different piece types, and neither is boxed: the branch is a plain `if`
    // resolved at build.
    fn pane(compact: bool) -> impl Piece {
        if compact {
            Either::Left(label("narrow"))
        } else {
            Either::Right(column((label("wide"), label("extra"))))
        }
    }

    let probe = boot(|| pane(true).any());
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].1.text, "narrow");

    let probe = boot(|| pane(false).any());
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2);
    assert_eq!(labels[0].1.text, "wide");
    assert_eq!(labels[1].1.text, "extra");
}

#[test]
fn when_otherwise_swaps_arms() {
    let ok = Signal::new(true);
    let probe = boot(move || {
        column((
            label("always"),
            when(move || ok.get(), || label("saved")).otherwise(|| label("failed")),
        ))
        .any()
    });
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2, "one arm, never both");
    assert_eq!(labels[1].1.text, "saved");

    probe.clear_log();
    batch(|| ok.set(false));
    flush_sync();
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2, "one arm, never both");
    assert_eq!(labels[1].1.text, "failed");
    assert!(
        probe.log().iter().any(|l| l.starts_with("release")),
        "the outgoing arm's native widget must be released: {:?}",
        probe.log()
    );

    // Flipping back rebuilds the then-arm: an arm is a constructor run once per activation.
    batch(|| ok.set(true));
    flush_sync();
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2, "one arm, never both");
    assert_eq!(labels[1].1.text, "saved");
}

#[test]
fn when_otherwise_disposes_the_outgoing_arm() {
    let ok = Signal::new(true);
    let text = Signal::new(String::from("first"));
    let probe = boot(move || {
        column((
            when(move || ok.get(), move || label(move || text.get())).otherwise(|| label("failed")),
        ))
        .any()
    });
    assert_eq!(probe.find_by_kind("day.label")[0].1.text, "first");

    batch(|| ok.set(false));
    flush_sync();
    probe.clear_log();
    // The then-arm's binding was created in the arm's child scope (§4.3). Once that scope is
    // disposed, writing the signal it read must not reach the toolkit at all; a surviving
    // binding would patch a released handle.
    batch(|| text.set(String::from("second")));
    flush_sync();
    assert!(
        !probe
            .log()
            .iter()
            .any(|l| l.starts_with("update day.label")),
        "disposed arm's binding still ran: {:?}",
        probe.log()
    );
}

#[test]
fn each_keyed_diff_touches_only_changes() {
    let items: Signal<Vec<(u64, String)>> = Signal::new(vec![(1, "one".into()), (2, "two".into())]);
    let probe = boot(move || {
        column((each(
            day_pieces::items(move || items.get(), |t: &(u64, String)| t.0),
            move |slot: ItemSlot<(u64, String), u64>| label(move || slot.field(|t| t.1.clone())),
        ),))
        .any()
    });
    assert_eq!(probe.find_by_kind("day.label").len(), 2);

    // Insert: exactly one new realize; survivors untouched.
    probe.clear_log();
    batch(|| items.update(|v| v.push((3, "three".into()))));
    let realizes: Vec<String> = probe
        .log()
        .into_iter()
        .filter(|l| l.starts_with("realize"))
        .collect();
    assert_eq!(
        realizes.len(),
        1,
        "one realize for the inserted row: {realizes:?}"
    );
    assert_eq!(probe.find_by_kind("day.label").len(), 3);

    // Item mutation: surviving row's slot propagates as an update, never a rebuild (§5.4).
    probe.clear_log();
    batch(|| items.update(|v| v[0].1 = "uno".into()));
    let log = probe.log();
    assert!(
        !log.iter().any(|l| l.starts_with("realize")),
        "no rebuild on value change: {log:?}"
    );
    assert!(
        log.iter().any(|l| l.contains("uno")),
        "slot write must reach the surviving row: {log:?}"
    );

    // Removal disposes exactly that row.
    probe.clear_log();
    batch(|| items.update(|v| v.retain(|t| t.0 != 2)));
    assert_eq!(probe.find_by_kind("day.label").len(), 2);
    assert!(probe.log().iter().any(|l| l.starts_with("release")));
}

#[test]
fn each_rerun_without_a_reorder_leaves_the_native_children_alone() {
    // An `each` re-runs its diff whenever its source closure's tracked reads wake it, which is
    // far more often than the order changes: a projection that reads its store coarsely re-runs
    // for every keystroke in a field that store also feeds. Re-inserting the rows on each of
    // those is churn everywhere, and on a backend whose `move_child` detaches first it also
    // drops the keyboard focus of the field being typed into (docs/focus.md).
    let bump = Signal::new(0u32);
    let items: Signal<Vec<(u64, String)>> = Signal::new(vec![
        (1, "one".into()),
        (2, "two".into()),
        (3, "three".into()),
    ]);
    let probe = boot(move || {
        column((each(
            day_pieces::items(
                move || {
                    bump.track(); // the coarse read the order does not depend on
                    items.get()
                },
                |t: &(u64, String)| t.0,
            ),
            move |slot: ItemSlot<(u64, String), u64>| label(move || slot.field(|t| t.1.clone())),
        ),))
        .any()
    });

    probe.clear_log();
    batch(|| bump.set(1));
    flush_sync();
    assert!(
        !probe.log().iter().any(|l| l.starts_with("move ")),
        "same order, so nothing to move: {:?}",
        probe.log()
    );

    // A real reorder still resyncs, and lands in the source's order.
    probe.clear_log();
    batch(|| items.update(|v| v.swap(0, 2)));
    flush_sync();
    assert!(
        probe.log().iter().any(|l| l.starts_with("move ")),
        "a changed order must resync: {:?}",
        probe.log()
    );
    let order: Vec<String> = container_of_labels(&probe)
        .children
        .iter()
        .map(|c| probe.widget(MockHandle(*c)).text)
        .collect();
    assert_eq!(order, ["three", "two", "one"]);
}

#[test]
fn spacer_takes_remaining_space() {
    let probe = boot(|| {
        // Row inside a fixed 400-wide window: label 16 + spacer + label 24 → spacer 360.
        column((row((label("aa"), spacer(), label("bbb"))).frame(400.0, 30.0),)).any()
    });
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels[0].1.frame.origin.x, 0.0);
    assert_eq!(
        labels[1].1.frame.origin.x,
        400.0 - 24.0,
        "trailing label pinned to the end"
    );
}

#[test]
fn scroll_reports_content_size() {
    let probe = boot(|| {
        scroll(column((
            label("aaaaaaaaaa"),
            label("bbbbbbbbbb"),
            label("cccccccccc"),
        )))
        .any()
    });
    let scrolls = probe.find_by_kind("day.scroll");
    assert_eq!(scrolls.len(), 1);
    let content = scrolls[0].1.scroll_content;
    assert_eq!(content.width, 400.0, "content fills the viewport width");
    assert!(
        content.height >= 600.0,
        "content at least viewport height: {content:?}"
    );
    // Scroll children live in the scroll's native coordinate space.
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels[0].1.frame.origin.y, 0.0);
}

#[test]
fn ids_land_as_a11y_identifiers() {
    let probe = boot(|| column((button("go").id(day_core::id!(go_button)),)).any());
    let buttons = probe.find_by_kind("day.button");
    assert_eq!(buttons[0].1.a11y.identifier.as_deref(), Some("go_button"));
}

// ---------------------------------------------------------------------------
// Navigation (docs/navigation.md): nav + stack
// ---------------------------------------------------------------------------

fn tabs_selector(sel: Signal<String>) -> AnyPiece {
    nav(sel)
        .style(NavStyle::Tabs)
        .item("one", "One", || label("one-content"))
        .item("two", "Two", || label("two-content"))
        .item("three", "Three", || label("three-content"))
        .id(day_core::id!(main_tabs))
        .any()
}

/// A pinned-`Tabs` nav is a nav host wearing a tab bar; there is no second host kind
/// (docs/navigation.md). Where the rows are the chrome every destination is built at mount,
/// because a tab bar needs an item per destination: `UITabBarController` and Material's
/// navigation bar both build their chrome from the full set, so an unbuilt page is a missing tab.
#[test]
fn nav_tabs_builds_every_destination_and_keeps_them() {
    let sel = Signal::new("one".to_string());
    let probe = boot(move || tabs_selector(sel));
    let hosts = probe.find_by_kind("day.nav");
    assert_eq!(hosts.len(), 1, "one host, and it is a NAV host");
    assert!(probe.find_by_kind("day.tabs").is_empty(), "no TABS kind");
    assert_eq!(
        hosts[0].1.presentation,
        Some(day_spec::props::NavPresentation::Tabs)
    );
    let built = |t: &str| {
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == t)
    };
    for t in ["one-content", "two-content", "three-content"] {
        assert!(built(t), "{t} is built up front, so its tab exists");
    }
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        4,
        "1 list + 3 tabs"
    );
    assert_eq!(day_core::current_route().as_deref(), Some("one"));
    assert_eq!(probe.find_by_kind("day.nav")[0].1.selected_page, Some(0));

    // Switching selects an existing page rather than building one: the pages are resident, so
    // the count never moves and each keeps its own state.
    batch(|| sel.set("three".into()));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav")[0].1.selected_page, Some(2));
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        4,
        "nothing rebuilt"
    );

    assert!(navigate("two"));
    flush_sync();
    assert_eq!(sel.get_untracked(), "two");
    assert_eq!(probe.find_by_kind("day.nav")[0].1.selected_page, Some(1));

    // A native tab tap. The tab bar is the row list (the same `day.menu` a sidebar draws as
    // rows), so a tap reports against it, and one handler serves every presentation.
    let rows = probe.find_by_kind("day.nav_menu");
    assert_eq!(rows.len(), 1, "one row list, presented as the tab bar");
    probe.emit(NodeId(rows[0].1.node), Event::SelectionChanged(0));
    assert_eq!(sel.get_untracked(), "one");
    assert!(!navigate("nope"));
}

fn sidebar_selector(sel: Signal<String>) -> AnyPiece {
    nav(sel)
        .style(NavStyle::Sidebar)
        .title("Home")
        .item("about", "About", || label("about-content"))
        .item("extra", "Extra", || label("extra-content"))
        .any()
}

#[test]
fn nav_sidebar_lists_items_and_navigates() {
    // Mock reports NavSplit=Unsupported → stack (mobile) presentation.
    let sel = Signal::new(String::new());
    let probe = boot(move || sidebar_selector(sel));
    assert_eq!(probe.find_by_kind("day.nav").len(), 1);
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        1,
        "root/list only"
    );
    let menus = probe.find_by_kind("day.nav_menu");
    assert_eq!(menus.len(), 1);
    assert_eq!(menus[0].1.text, "About|Extra");
    assert_eq!(day_core::current_route().as_deref(), Some(""));

    // native list tap → signal → detail shown + highlight synced
    probe.emit(NodeId(menus[0].1.node), Event::SelectionChanged(1));
    flush_sync();
    assert_eq!(sel.get_untracked(), "extra");
    assert_eq!(day_core::current_route().as_deref(), Some("extra"));
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "extra-content")
    );
    assert_eq!(probe.find_by_kind("day.nav_menu")[0].1.value, 1.0);

    // programmatic navigate resets the detail
    assert!(navigate("about"));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("about"));
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "about-content")
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .all(|(_, w)| w.text != "extra-content")
    );

    // signal → detail directly
    batch(|| sel.set("extra".into()));
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "extra-content")
    );

    // back to root
    assert!(nav_back());
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some(""));
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 1);
    assert!(!nav_back());
}

/// A wide window presents split; a narrow one stacks. The class decides, not the toolkit alone
/// (docs/size-classes.md).
#[test]
fn nav_presentation_follows_the_launch_size_class() {
    let sel = Signal::new(String::new());
    let probe = boot_splittable(Size::new(1000.0, 700.0), move || sidebar_selector(sel));
    let host = probe.find_by_kind("day.nav")[0].1.clone();
    assert!(host.flag, "expanded window → split");
    // Split never shows an empty detail: the first item is selected for us.
    assert_eq!(sel.get_untracked(), "about");
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);

    let sel2 = Signal::new(String::new());
    let probe2 = boot_splittable(Size::new(390.0, 844.0), move || sidebar_selector(sel2));
    assert!(
        !probe2.find_by_kind("day.nav")[0].1.flag,
        "compact window → stack"
    );
    assert_eq!(sel2.get_untracked(), "", "a stack opens on its list");
    assert_eq!(probe2.find_by_kind("day.nav_page").len(), 1);
}

/// The morph, and the thing that makes it worth having: crossing a breakpoint re-presents the
/// live host. The pages keep their node identities and the selection survives; a rebuild would
/// lose both, and would take every scroll offset and focused field with them.
#[test]
fn size_class_change_re_presents_without_rebuilding_pages() {
    let sel = Signal::new(String::new());
    let probe = boot_splittable(Size::new(1000.0, 700.0), move || sidebar_selector(sel));
    let host = probe.find_by_kind("day.nav")[0].0;
    batch(|| sel.set("extra".into()));
    flush_sync();
    let pages_before: Vec<u64> = probe
        .find_by_kind("day.nav_page")
        .iter()
        .map(|(_, w)| w.node)
        .collect();
    assert_eq!(pages_before.len(), 2, "sidebar + detail");
    assert!(probe.widget(host).flag, "split before");

    // Narrow the window past the 600dp breakpoint, as a backend would report it.
    day_core::set_size_class(day_spec::SizeClass::from_size(390.0, 844.0));
    flush_sync();

    assert!(!probe.widget(host).flag, "stacked after narrowing");
    let pages_after: Vec<u64> = probe
        .find_by_kind("day.nav_page")
        .iter()
        .map(|(_, w)| w.node)
        .collect();
    assert_eq!(
        pages_before, pages_after,
        "pages were re-homed, not rebuilt"
    );
    assert_eq!(
        sel.get_untracked(),
        "extra",
        "narrowing keeps the selection — the detail becomes the top of the stack"
    );
    assert_eq!(day_core::current_route().as_deref(), Some("extra"));

    // And back: widening re-presents again, still without rebuilding.
    day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 700.0));
    flush_sync();
    assert!(probe.widget(host).flag, "split again after widening");
    let pages_final: Vec<u64> = probe
        .find_by_kind("day.nav_page")
        .iter()
        .map(|(_, w)| w.node)
        .collect();
    assert_eq!(pages_before, pages_final);
    assert_eq!(sel.get_untracked(), "extra");
}

/// The one page a morph rebuilds: a page holding a `nav_stack`, which is built for the
/// presentation it meets. Beside a split it keeps its own host in the detail pane; narrowed,
/// that host would sit under the enclosing one as a second bar and back button, so the page is
/// rebuilt and the stack merges, its path (and so its pushed page) intact. Widening undoes it.
#[test]
fn a_nested_stack_follows_its_host_across_a_breakpoint() {
    let section = Signal::new(String::new());
    let path = Signal::new(Vec::<String>::new());
    let probe = boot_splittable(Size::new(1000.0, 700.0), move || {
        merge_fixture(section, path)
    });
    assert!(navigate("drill/deep"));
    flush_sync();
    let shows_deep = |probe: &MockProbe| {
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill:deep")
    };
    assert_eq!(
        probe.find_by_kind("day.nav").len(),
        2,
        "beside a split the stack has its own host"
    );
    assert!(shows_deep(&probe));

    day_core::set_size_class(day_spec::SizeClass::from_size(390.0, 844.0));
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.nav").len(),
        1,
        "narrowed, the stack merges: one host, one bar"
    );
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        3,
        "rows, destination, pushed page"
    );
    assert!(shows_deep(&probe));
    assert_eq!(day_core::current_route().as_deref(), Some("drill/deep"));

    day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 700.0));
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.nav").len(),
        2,
        "widened, the stack has its own host again"
    );
    assert!(shows_deep(&probe));
    assert_eq!(day_core::current_route().as_deref(), Some("drill/deep"));
}

/// Widening with nothing selected has to pick something: a split presentation has no way to draw
/// an empty detail pane.
#[test]
fn widening_from_an_unselected_stack_selects_the_first_item() {
    let sel = Signal::new(String::new());
    let probe = boot_splittable(Size::new(390.0, 844.0), move || sidebar_selector(sel));
    assert_eq!(sel.get_untracked(), "");
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 1);

    day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 700.0));
    flush_sync();
    assert_eq!(sel.get_untracked(), "about");
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
}

/// A forced class (dayscript's `size_class:`) holds through the window's own reports until the
/// script lets go, then the last report comes back.
#[test]
fn a_forced_size_class_outlasts_window_reports() {
    let sel = Signal::new(String::new());
    let _probe = boot_splittable(Size::new(1000.0, 700.0), move || sidebar_selector(sel));
    let compact = day_spec::SizeClass::from_size(390.0, 844.0);
    day_core::override_size_class(compact);
    flush_sync();
    assert_eq!(day_core::size_class(), Some(compact));

    // The rebuild a compact layout causes makes the backend report the window again.
    day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 700.0));
    flush_sync();
    assert_eq!(day_core::size_class(), Some(compact), "the force holds");

    day_core::restore_reported_size_class();
    flush_sync();
    assert_eq!(
        day_core::size_class(),
        Some(day_spec::SizeClass::from_size(1000.0, 700.0)),
        "back to the last report"
    );
}

/// A pinned presentation ignores the window entirely, including the breakpoint it would
/// otherwise cross.
#[test]
fn a_pinned_presentation_does_not_morph() {
    let sel = Signal::new(String::new());
    let probe = boot_splittable(Size::new(390.0, 844.0), move || {
        nav(sel)
            .presentation(day_spec::props::NavPresentation::Split)
            .item("about", "About", || label("about-content"))
            .item("extra", "Extra", || label("extra-content"))
            .any()
    });
    let host = probe.find_by_kind("day.nav")[0].0;
    assert!(
        probe.widget(host).flag,
        "pinned split despite a compact window"
    );

    day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 700.0));
    flush_sync();
    assert!(probe.widget(host).flag);
    day_core::set_size_class(day_spec::SizeClass::from_size(390.0, 844.0));
    flush_sync();
    assert!(probe.widget(host).flag, "still pinned");
}

/// Boot a mock that answers `Cap::NavDrawer` `Native`: a menu host, the shape android-material
/// gives a sidebar (docs/navigation.md "The navigation menu").
fn boot_menu_host(size: Size, root: impl FnOnce() -> AnyPiece + 'static) -> MockProbe {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    // Read during the build, so it has to be set before launching.
    probe.set_nav_drawer(true);
    let options = WindowOptions {
        title: "test".into(),
        size,
        ..Default::default()
    };
    day_core::launch_with(mock, options, root);
    probe
}

fn homed_selector(sel: Signal<String>) -> AnyPiece {
    nav(sel)
        .style(NavStyle::Sidebar)
        .title("Home")
        .home("extra")
        .item("about", "About", || label("about-content"))
        .item("extra", "Extra", || label("extra-content"))
        .any()
}

/// A menu host shows a destination at every width, so a phone-sized window opens on one too:
/// the home destination where the app named it, the first row where it did not.
#[test]
fn a_menu_host_opens_on_its_home_destination() {
    let sel = Signal::new(String::new());
    let probe = boot_menu_host(Size::new(390.0, 844.0), move || homed_selector(sel));
    let host = probe.find_by_kind("day.nav")[0].1.clone();
    assert!(host.flag, "a menu host is a split at every width");
    assert_eq!(sel.get_untracked(), "extra", "the named home destination");
    assert_eq!(day_core::current_route().as_deref(), Some("extra"));
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        2,
        "the rows and the home destination"
    );
    assert!(
        probe
            .log()
            .iter()
            .any(|line| line.contains("nav section-back=false")),
        "home is where the platform's back leaves from"
    );

    let first = Signal::new(String::new());
    boot_menu_host(Size::new(390.0, 844.0), move || sidebar_selector(first));
    assert_eq!(
        first.get_untracked(),
        "about",
        "no home named: the first row"
    );
}

/// Back at a destination's root returns to the home destination, and on the home destination
/// the back is the platform's: the toolkit is told which of the two it is on.
#[test]
fn back_on_a_menu_host_returns_home_then_leaves() {
    let sel = Signal::new(String::new());
    let probe = boot_menu_host(Size::new(390.0, 844.0), move || homed_selector(sel));
    let host = node_id(&probe, "day.nav", 0);
    let menu = node_id(&probe, "day.nav_menu", 0);

    let mark = probe.log_len();
    probe.emit(menu, Event::SelectionChanged(0));
    flush_sync();
    assert_eq!(sel.get_untracked(), "about");
    let log = probe.log_since(mark);
    assert!(
        log.iter()
            .any(|line| line.contains("nav section-back=true")),
        "away from home, a back has somewhere to go: {log:?}"
    );
    assert!(
        log.iter().any(|line| line.contains("nav row-activated")),
        "a picked row closes a menu shown over the page: {log:?}"
    );

    // The toolkit routes the back to Day, which selects home.
    let mark = probe.log_len();
    probe.emit(
        host,
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert_eq!(sel.get_untracked(), "extra");
    assert_eq!(day_core::current_route().as_deref(), Some("extra"));
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        2,
        "the rows and one destination, as before"
    );
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|line| line.contains("nav section-back=false"))
    );
    // On home there is nothing left for Day to go back to.
    assert!(!nav_back());
    assert_eq!(sel.get_untracked(), "extra");

    // The selected row, picked again, still tells the toolkit: the menu closes.
    let mark = probe.log_len();
    probe.emit(menu, Event::SelectionChanged(1));
    flush_sync();
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|line| line.contains("nav row-activated"))
    );

    // The empty route is the home destination.
    probe.emit(menu, Event::SelectionChanged(0));
    flush_sync();
    assert!(navigate(""));
    flush_sync();
    assert_eq!(sel.get_untracked(), "extra");
}

/// A `nav_stack` inside a destination merges into the menu host at every width: one app bar,
/// one native stack, and a back that unwinds the pushed page, then the destination.
#[test]
fn a_menu_host_merges_a_nested_stack_at_every_width() {
    for size in [Size::new(390.0, 844.0), Size::new(1280.0, 800.0)] {
        let section = Signal::new(String::new());
        let path = Signal::new(Vec::<String>::new());
        let probe = boot_menu_host(size, move || merge_fixture(section, path));
        assert_eq!(section.get_untracked(), "plain");

        assert!(navigate("drill/deep"));
        flush_sync();
        assert_eq!(
            probe.find_by_kind("day.nav").len(),
            1,
            "the stack merges into the menu host at {size:?}"
        );
        assert_eq!(
            probe.find_by_kind("day.nav_page").len(),
            3,
            "rows, destination, pushed page"
        );
        let host = node_id(&probe, "day.nav", 0);

        probe.emit(
            host,
            Event::NavBack {
                already_popped: true,
            },
        );
        flush_sync();
        assert_eq!(day_core::current_route().as_deref(), Some("drill"));

        probe.emit(
            host,
            Event::NavBack {
                already_popped: false,
            },
        );
        flush_sync();
        assert_eq!(
            day_core::current_route().as_deref(),
            Some("plain"),
            "back at the destination's root goes home"
        );
    }
}

fn many_destinations(sel: Signal<String>, count: usize, style: NavStyle) -> AnyPiece {
    let mut host = nav(sel).style(style).title("Home");
    for i in 0..count {
        host = host.item(format!("d{i}"), format!("D{i}"), move || {
            label(format!("content-{i}"))
        });
    }
    host.any()
}

/// A navigation bar holds five destinations. With more, a toolkit that has a menu form uses
/// it, whichever chrome style the app asked for; with five or fewer the bar stays.
#[test]
fn more_destinations_than_a_bar_holds_take_the_menu_form() {
    for style in [NavStyle::Automatic, NavStyle::Tabs] {
        let sel = Signal::new(String::new());
        let probe = boot_menu_host(Size::new(390.0, 844.0), move || {
            many_destinations(sel, 6, style)
        });
        assert_eq!(
            probe.find_by_kind("day.nav")[0].1.presentation,
            Some(day_spec::props::NavPresentation::Split),
            "{style:?}: six destinations take the menu form"
        );
        assert_eq!(
            probe.find_by_kind("day.nav_page").len(),
            2,
            "{style:?}: the rows and one destination, not six resident pages"
        );
        assert_eq!(sel.get_untracked(), "d0");

        let few = Signal::new(String::new());
        let probe = boot_menu_host(Size::new(390.0, 844.0), move || {
            many_destinations(few, 5, style)
        });
        assert_eq!(
            probe.find_by_kind("day.nav")[0].1.presentation,
            Some(day_spec::props::NavPresentation::Tabs),
            "{style:?}: five destinations fit the bar"
        );
        assert_eq!(
            probe.find_by_kind("day.nav_page").len(),
            6,
            "{style:?}: the rows and five resident pages"
        );
    }

    // A toolkit with no menu form keeps the bar it was asked for.
    let sel = Signal::new(String::new());
    let probe = boot(move || many_destinations(sel, 6, NavStyle::Tabs));
    assert_eq!(
        probe.find_by_kind("day.nav")[0].1.presentation,
        Some(day_spec::props::NavPresentation::Tabs)
    );
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 7);
}

/// A list-backed page asks the menu host to use the three-column docking threshold.
#[test]
fn a_content_list_destination_asks_the_menu_to_yield() {
    let guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_nav_drawer(true);
    let sel = Signal::new(String::new());
    day_core::launch_with(
        mock,
        WindowOptions {
            title: "test".into(),
            size: Size::new(1280.0, 800.0),
            ..Default::default()
        },
        move || content_list_selector(sel, None),
    );
    drop(guard);
    assert_eq!(sel.get_untracked(), "about");
    assert!(
        probe
            .log()
            .iter()
            .any(|line| line.contains("nav sidebar-yields=true")),
        "About carries the list"
    );
    let mark = probe.log_len();
    assert!(navigate("extra"));
    flush_sync();
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|line| line.contains("nav sidebar-yields=false")),
        "Extra is excluded from the list, so the rows dock again"
    );
}

#[test]
fn nav_sidebar_deep_link_at_startup() {
    let sel = Signal::new(String::new());
    let probe = boot_with_env(Some(("DAY_DEEPLINK", "extra")), move || {
        sidebar_selector(sel)
    });
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("extra"));
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "extra-content")
    );
}

#[test]
fn nav_title_mode_updates_root_without_replacing_pushed_pages() {
    let path = Signal::new(Vec::<String>::new());
    let mode = Signal::new(NavTitleMode::Large);
    let probe = boot(move || {
        nav_stack(path, label("root"))
            .title("Home")
            .title_mode(mode)
            .destination(|key| label(key.clone()))
            .any()
    });
    let host = || probe.find_by_kind("day.nav").pop().unwrap();
    let (id, initial) = host();
    assert_eq!(initial.nav_title_mode, NavTitleMode::Large);
    path.set(vec!["detail".to_owned()]);
    flush_sync();
    mode.set(NavTitleMode::Inline);
    flush_sync();
    let (same, current) = host();
    assert_eq!(id, same);
    assert_eq!(current.nav_title_mode, NavTitleMode::Inline);
    assert_eq!(current.nav_depth, 1);
    assert_eq!(current.text, "detail");
    assert!(nav_back());
    flush_sync();
    assert_eq!(host().1.nav_title_mode, NavTitleMode::Inline);
}

#[test]
fn nav_title_mode_sidebar_tracks_user_preference_with_search() {
    let large = Signal::new(false);
    let probe = boot(move || {
        nav(Signal::new(String::new()))
            .style(NavStyle::Sidebar)
            .title("Home")
            .title_mode(move || {
                if large.get() {
                    NavTitleMode::Large
                } else {
                    NavTitleMode::Automatic
                }
            })
            .searchable(Search::new(Signal::new(String::new())))
            .item("about", "About", || label("about"))
            .any()
    });
    let mode = || probe.find_by_kind("day.nav")[0].1.nav_title_mode;
    assert_eq!(mode(), NavTitleMode::Automatic);
    large.set(true);
    flush_sync();
    assert_eq!(mode(), NavTitleMode::Large);
    large.set(false);
    flush_sync();
    assert_eq!(mode(), NavTitleMode::Automatic);
}

fn nav_stack_root(path: Signal<Vec<String>>) -> AnyPiece {
    nav_stack(path, label("home-content"))
        .destination(|key| label(format!("detail:{key}")))
        .id(day_core::id!(nav_stack))
        .any()
}

#[test]
fn nav_stack_pushes_pops_and_reconciles_to_path() {
    let path = Signal::new(Vec::<String>::new());
    let probe = boot(move || nav_stack_root(path));
    assert_eq!(
        probe.find_by_kind("day.nav")[0].1.nav_title_mode,
        NavTitleMode::Automatic
    );
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 1, "root only");
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "home-content")
    );
    assert_eq!(day_core::current_route().as_deref(), Some(""));

    // push two levels through the path signal
    batch(|| path.set(vec!["a".into(), "b".into()]));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 3);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "detail:b")
    );
    // current_route is the full path (docs/navigation.md).
    assert_eq!(day_core::current_route().as_deref(), Some("a/b"));

    // nav_back pops one (through the string shim → path)
    assert!(nav_back());
    flush_sync();
    assert_eq!(path.get_untracked(), vec!["a".to_string()]);
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);

    // divergent path: keep common prefix (none), pop the rest, push the new suffix
    batch(|| path.set(vec!["x".into()]));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "detail:x")
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .all(|(_, w)| w.text != "detail:a")
    );
}

#[test]
fn nav_stack_updates_loaded_titles_without_rebuilding_the_page() {
    // Synthetic route metadata changes after the destination has already been pushed.
    #[derive(Clone)]
    struct Pending {
        title: Signal<String>,
    }
    impl PartialEq for Pending {
        fn eq(&self, _: &Self) -> bool {
            true
        }
    }
    impl Route for Pending {
        fn key(&self) -> String {
            "pending".into()
        }
        fn from_key(_: &str) -> Option<Self> {
            None
        }
        fn title(&self) -> String {
            self.title.get()
        }
    }
    let title = Signal::new("Loading fixture".to_owned());
    let path = Signal::new(vec![Pending { title }]);
    let builds = std::rc::Rc::new(std::cell::Cell::new(0));
    let built = builds.clone();
    let probe = boot(move || {
        nav_stack(path, label("root fixture")).destination(move |_| {
            built.set(built.get() + 1);
            label("destination fixture")
        })
    });
    flush_sync();
    title.set("Loaded fixture".into());
    flush_sync();
    assert_eq!(builds.get(), 1);
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
    assert_eq!(probe.find_by_kind("day.nav")[0].1.text, "Loaded fixture");
}

#[test]
fn nav_stack_native_back_writes_into_path() {
    let path = Signal::new(vec!["a".to_string()]);
    let probe = boot(move || nav_stack_root(path));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
    let host = node_id(&probe, "day.nav", 0);

    // iOS-style: the toolkit already popped natively.
    probe.emit(
        host,
        Event::NavBack {
            already_popped: true,
        },
    );
    flush_sync();
    assert_eq!(path.get_untracked(), Vec::<String>::new());
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 1);
}

#[test]
fn nav_data_driven_items_reconcile() {
    // A sidebar whose rows come from a signal: adding/removing rooms re-patches the menu, and
    // navigating a data-driven key shows its .destination page.
    let rooms = Signal::new(vec!["general".to_string(), "random".to_string()]);
    let current = Signal::new(Option::<String>::None);
    let rooms_r = rooms;
    let probe = boot(move || {
        nav(current)
            .style(NavStyle::Sidebar)
            .items(nav_items(
                move || rooms_r.get(),
                |r: &String| item(r.clone(), r.clone()),
            ))
            .destination(|k: &Option<String>| {
                label(format!("room:{}", k.clone().unwrap_or_default()))
            })
            .any()
    });
    let menu = probe.find_by_kind("day.nav_menu")[0].0;
    assert_eq!(probe.widget(menu).text, "general|random", "initial rows");

    // Add a room → the menu re-patches.
    batch(|| rooms.set(vec!["general".into(), "random".into(), "help".into()]));
    flush_sync();
    assert_eq!(probe.widget(menu).text, "general|random|help", "row added");

    // Navigate a data-driven key → its destination shows.
    assert!(navigate("help"));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("help"));
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "room:help"),
        "destination built for the data-driven key"
    );

    // Remove the selected room → selection resets to None (Option key), menu shrinks.
    batch(|| rooms.set(vec!["general".into(), "random".into()]));
    flush_sync();
    assert_eq!(probe.widget(menu).text, "general|random", "row removed");
    assert_eq!(
        current.get_untracked(),
        None,
        "selection reset when its item vanished"
    );
}

#[test]
fn nav_filtered_rows_keep_a_live_detail() {
    // A search-filtered sidebar (docs/navigation.md): the row set and the selection change in
    // the same batch, which used to leave the detail pane empty for good: the selection bind
    // is created before the derive effect, so it ran against the pre-filter rows, found no
    // index for the key, and gave up with nothing left to re-trigger it.
    let query = Signal::new(String::new());
    let current = Signal::new(Option::<String>::None);
    let all = ["canvas", "controls", "sensors"];
    let q = query;
    let probe = boot(move || {
        nav(current)
            .style(NavStyle::Sidebar)
            .items(nav_items(
                move || {
                    let needle = q.get();
                    all.iter()
                        .filter(|t| day_localization::matches_search_in("en", t, &needle))
                        .map(std::string::ToString::to_string)
                        .collect::<Vec<_>>()
                },
                |r: &String| item(r.clone(), r.clone()),
            ))
            .destination(|k: &Option<String>| {
                label(format!("page:{}", k.clone().unwrap_or_default()))
            })
            .any()
    });
    let menu = probe.find_by_kind("day.nav_menu")[0].0;
    assert_eq!(probe.widget(menu).text, "canvas|controls|sensors");

    let shows = |key: &str| {
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == format!("page:{key}"))
    };

    // Narrow to one row: only the word-prefix match survives.
    batch(|| query.set("s".into()));
    flush_sync();
    assert_eq!(probe.widget(menu).text, "sensors");

    // The hazard: widen the filter and select a row that reappears, in one batch. The selection
    // bind runs first, against the still-narrow row set, and finds no index for "canvas".
    batch(|| {
        query.set(String::new());
        current.set(Some("canvas".into()));
    });
    flush_sync();
    assert_eq!(probe.widget(menu).text, "canvas|controls|sensors");
    assert!(
        shows("canvas"),
        "the detail follows a selection made in the same batch as the filter that revealed it"
    );

    // A surviving key keeps its page across a re-filter.
    batch(|| query.set("can".into()));
    flush_sync();
    assert_eq!(probe.widget(menu).text, "canvas");
    assert_eq!(current.get_untracked(), Some("canvas".to_string()));
    assert!(shows("canvas"), "surviving key keeps its page");

    // Reset for the removal case below.
    batch(|| query.set(String::new()));
    flush_sync();
    batch(|| current.set(Some("sensors".into())));
    flush_sync();
    assert!(shows("sensors"));

    // Filtering the selected row away resets the selection rather than stranding the pane on a
    // row that is no longer in the list.
    batch(|| query.set("canv".into()));
    flush_sync();
    assert_eq!(probe.widget(menu).text, "canvas");
    assert_eq!(
        current.get_untracked(),
        None,
        "selection cleared when its row was filtered out"
    );
    assert!(
        !shows("sensors"),
        "the filtered-out page is gone, not left on screen"
    );
}

#[test]
fn nav_can_hide_the_selected_row_without_disposing_its_detail() {
    let rows = Signal::new(vec!["feed".to_string(), "other".to_string()]);
    let selection = Signal::new(Some("feed".to_string()));
    let keep = Signal::new(true);
    let probe = boot_content_list(
        day_spec::Support::Native,
        Size::new(1200.0, 800.0),
        move || {
            nav(selection)
                .style(NavStyle::Sidebar)
                .retain_selection_when(move |_| keep.get_untracked())
                .items(nav_items(
                    move || rows.get(),
                    |key| item(key.clone(), key.clone()),
                ))
                .content_list(ContentList::new(|| label("list")))
                .destination(|key: &Option<String>| label(format!("detail:{key:?}")))
                .any()
        },
    );
    let detail = probe
        .find_by_kind("day.label")
        .into_iter()
        .find(|(_, w)| w.text.contains("detail:Some(\"feed\")"))
        .unwrap()
        .0;
    let menu = probe.find_by_kind("day.nav_menu")[0].0;
    rows.set(vec!["other".into()]);
    flush_sync();
    assert_eq!(selection.get_untracked().as_deref(), Some("feed"));
    assert_eq!(probe.widget(menu).text, "other");
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(id, _)| *id == detail)
    );
    // Restoring the row restores its highlight without rebuilding the page.
    rows.set(vec!["feed".into(), "other".into()]);
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(id, _)| *id == detail)
    );
    // Deletion, unlike filtering, uses the default fallback.
    keep.set(false);
    rows.set(vec!["other".into()]);
    flush_sync();
    assert_eq!(selection.get_untracked().as_deref(), Some("other"));
    assert!(
        !probe
            .find_by_kind("day.label")
            .iter()
            .any(|(id, _)| *id == detail)
    );
}

/// Boot with `Cap::NavContentList` forced: the content-list pane harness
/// (docs/navigation.md). Splittable, so the launch size decides split vs stack.
fn boot_content_list(
    support: day_spec::Support,
    size: Size,
    root: impl FnOnce() -> AnyPiece + 'static,
) -> MockProbe {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_nav_split(true);
    probe.set_nav_content_list(support);
    let options = WindowOptions {
        title: "test".into(),
        size,
        ..Default::default()
    };
    day_core::launch_with(mock, options, root);
    probe
}

fn content_list_selector(sel: Signal<String>, dv: Option<Signal<bool>>) -> AnyPiece {
    let list = ContentList::new(|| label("the-list")).only_for(|k: &String| k != "extra");
    let list = match dv {
        Some(v) => list.detail_visible(v),
        None => list,
    };
    nav(sel)
        .style(NavStyle::Sidebar)
        .title("Home")
        .content_list(list)
        .item("about", "About", || label("about-content"))
        .item("extra", "Extra", || label("extra-content"))
        .any()
}

/// `Cap::NavContentList` Unsupported: the nav composes the pane into each list-backed
/// destination, beside the detail while split, and never into an excluded one.
#[test]
fn content_list_composes_where_unsupported() {
    let sel = Signal::new(String::new());
    let probe = boot_content_list(day_spec::Support::Unsupported, Size::new(1000.0, 700.0), {
        move || content_list_selector(sel, None)
    });
    // Split auto-selects the first item; the composed page carries list and detail.
    assert_eq!(sel.get_untracked(), "about");
    let texts = |probe: &MockProbe| -> Vec<String> {
        probe
            .find_by_kind("day.label")
            .iter()
            .map(|(_, w)| w.text.clone())
            .collect()
    };
    let t = texts(&probe);
    assert!(t.iter().any(|s| s == "the-list"), "list beside the detail");
    assert!(t.iter().any(|s| s == "about-content"));
    // No native pane: root + one detail page only.
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);

    // An excluded destination takes the whole pane; no list is composed in.
    assert!(navigate("extra"));
    flush_sync();
    let t = texts(&probe);
    assert!(t.iter().any(|s| s == "extra-content"));
    assert!(
        !t.iter().any(|s| s == "the-list"),
        "excluded destination composes no list"
    );
}

#[test]
fn mobile_list_gives_the_reader_space_and_keeps_selection_across_resizes() {
    let selected = Signal::new(String::new());
    let open = Signal::new(false);
    let probe = boot_menu_host(Size::new(690., 829.), move || {
        nav(selected)
            .style(NavStyle::Sidebar)
            .content_list(
                ContentList::new(|| label("articles").grow(Dimension::Both))
                    .width(400.)
                    .detail_visible(open),
            )
            .item("today", "Today", || label("reader").grow(Dimension::Both))
            .any()
    });
    let page = node_id(&probe, "day.nav_page", 1);
    let resize = |width| {
        probe.emit(page, Event::FrameChanged(Size::new(width, 829.)));
        flush_sync();
    };
    let reader_width = || {
        probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text == "reader")
            .map(|(_, w)| w.frame.size.width)
    };
    resize(690.);
    assert_eq!(reader_width(), Some(402.5));
    resize(600.);
    assert_eq!(reader_width(), Some(360.));
    resize(599.);
    assert_eq!(reader_width(), None);
    batch(|| open.set(true));
    flush_sync();
    let top = node_id(&probe, "day.nav_page", 2);
    probe.emit(top, Event::FrameChanged(Size::new(768., 829.)));
    flush_sync();
    resize(768.);
    assert_eq!(reader_width(), Some(448.));
    assert_eq!(selected.get_untracked(), "today");
    assert!(open.get_untracked());
}

#[test]
fn merged_list_dismisses_shown_sidebar_even_on_reselection() {
    let selected = Signal::new(String::new());
    let probe = boot_content_list(
        day_spec::Support::Emulated,
        Size::new(768., 1024.),
        move || content_list_selector(selected, None),
    );
    let menu = node_id(&probe, "day.nav_menu", 0);
    assert_eq!(selected.get_untracked(), "about");
    let mark = probe.log_len();
    probe.emit(menu, Event::SelectionChanged(0));
    flush_sync();
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|line| line.contains("nav row-activated"))
    );
    assert_eq!(selected.get_untracked(), "about");
}

/// A book-held foldable (a separating fold down the window) moves the composed list's split
/// onto the hinge, and the list goes back to its own width when the device lies flat.
#[test]
fn composed_content_list_splits_on_a_separating_fold() {
    let selected = Signal::new(String::new());
    let probe = boot_content_list(
        day_spec::Support::Unsupported,
        Size::new(1000.0, 700.0),
        move || {
            nav(selected)
                .style(NavStyle::Sidebar)
                .content_list(ContentList::new(|| label("list").grow(Dimension::Both)).width(320.0))
                .item("items", "Items", || label("editor").grow(Dimension::Both))
                .any()
        },
    );
    let width_of = |text: &str| {
        probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text == text)
            .map(|(_, w)| w.frame.size.width)
            .expect("label shown")
    };
    let base = NodeId(probe.find_by_kind("day.nav_page")[1].1.node);
    probe.emit(base, Event::FrameChanged(Size::new(760.0, 650.0)));
    flush_sync();
    assert_eq!(width_of("list"), 320.0);
    let pair = width_of("list") + width_of("editor");

    let fold = |posture, separating| day_spec::Fold {
        bounds: day_spec::Rect::new(600.0, 0.0, 0.0, 700.0),
        window: Size::new(1000.0, 700.0),
        vertical: true,
        posture,
        separating,
    };
    // A native layout callback during a snapshot reports the hinge while the
    // tree is already borrowed. Apply the report at the next safe point.
    day_core::with_tree(|_| {
        day_core::set_window_fold(
            day_spec::WINDOW_NODE,
            Some(fold(day_spec::FoldPosture::HalfOpened, true)),
        );
    });
    flush_sync();
    // The pair ends at the window's trailing edge, so its leading edge is 1000 - pair in.
    let list = 600.0 - (1000.0 - pair);
    assert_eq!(width_of("list"), list, "the list ends on the fold");
    assert_eq!(width_of("editor"), pair - list, "the editor starts on it");

    day_core::set_window_fold(
        day_spec::WINDOW_NODE,
        Some(fold(day_spec::FoldPosture::Flat, false)),
    );
    flush_sync();
    assert_eq!(width_of("list"), 320.0, "flat, the list keeps its width");
}

/// Where the toolkit says where the page sits, the split follows the page's real place rather
/// than assuming it runs to the window's trailing edge: here a pane beside it on the trailing
/// side leaves the page 140 points short of that edge.
#[test]
fn composed_content_list_fold_split_reads_the_page_origin() {
    let selected = Signal::new(String::new());
    let probe = boot_content_list(
        day_spec::Support::Unsupported,
        Size::new(1000.0, 700.0),
        move || {
            nav(selected)
                .style(NavStyle::Sidebar)
                .content_list(ContentList::new(|| label("list").grow(Dimension::Both)).width(320.0))
                .item("items", "Items", || label("editor").grow(Dimension::Both))
                .any()
        },
    );
    let width_of = |text: &str| {
        probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text == text)
            .map(|(_, w)| w.frame.size.width)
            .expect("label shown")
    };
    let (page, page_widget) = probe.find_by_kind("day.nav_page")[1].clone();
    // The page starts 100 points in, after the sidebar, and is 760 wide: it ends at 860.
    probe
        .state
        .borrow_mut()
        .origins
        .insert(page.0, day_spec::Point::new(100.0, 0.0));
    probe.emit(
        NodeId(page_widget.node),
        Event::FrameChanged(Size::new(760.0, 650.0)),
    );
    flush_sync();
    let pair = width_of("list") + width_of("editor");

    day_core::set_window_fold(
        day_spec::WINDOW_NODE,
        Some(day_spec::Fold {
            bounds: day_spec::Rect::new(600.0, 0.0, 0.0, 700.0),
            window: Size::new(1000.0, 700.0),
            vertical: true,
            posture: day_spec::FoldPosture::HalfOpened,
            separating: true,
        }),
    );
    flush_sync();
    assert_eq!(
        width_of("list"),
        500.0,
        "the list runs from 100 to the fold at 600"
    );
    assert_eq!(
        width_of("editor"),
        pair - 500.0,
        "the editor starts on the fold"
    );
}

/// A Fold-sized split can keep the sidebar and one more column. Measure the space in
/// that column, including while a pushed editor is the only page receiving resize events.
#[test]
fn composed_content_list_uses_the_allocated_destination_width() {
    let selected = Signal::new(String::new());
    let open = Signal::new(false);
    let probe = boot_content_list(
        day_spec::Support::Unsupported,
        Size::new(690.0, 829.0),
        move || {
            nav(selected)
                .style(NavStyle::Sidebar)
                .content_list(
                    ContentList::new(|| label("list"))
                        .width(320.0)
                        .detail_visible(open),
                )
                .item("items", "Items", || label("editor").grow(Dimension::Both))
                .any()
        },
    );
    let pages = || probe.find_by_kind("day.nav_page");
    let base = NodeId(pages()[1].1.node);
    let host = NodeId(probe.find_by_kind("day.nav")[0].1.node);
    let resize = |page, width| {
        probe.emit(page, Event::FrameChanged(Size::new(width, 650.0)));
        flush_sync();
    };
    let editor = || {
        probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text == "editor")
    };
    resize(base, 410.0);
    assert!(editor().is_none(), "the list uses the one available pane");
    batch(|| open.set(true));
    flush_sync();
    assert_eq!(pages().len(), 3, "the editor pushes over its list");
    let top = NodeId(pages()[2].1.node);
    resize(top, 410.0);
    assert_eq!(editor().unwrap().1.frame.size.width, 410.0);
    probe.emit(
        host,
        Event::NavBack {
            already_popped: true,
        },
    );
    flush_sync();
    assert!(!open.get_untracked());
    assert_eq!(selected.get_untracked(), "items");
    assert_eq!(pages().len(), 2);

    batch(|| open.set(true));
    flush_sync();
    let top = NodeId(pages()[2].1.node);
    resize(top, 520.0);
    assert_eq!(
        pages().len(),
        2,
        "the list and open editor now fit side by side"
    );
    assert!(open.get_untracked());
    resize(base, 520.0);
    assert_eq!(editor().unwrap().1.frame.size.width, 200.0);
    resize(base, 519.0);
    assert_eq!(pages().len(), 3, "narrowing keeps the open editor");
    assert!(open.get_untracked());

    // Pushed over its list, the editor leaves with the section; beside it, the pane stays
    // the app's to clear.
    batch(|| selected.set(String::new()));
    flush_sync();
    assert!(!open.get_untracked(), "the pushed editor closed");
    batch(|| selected.set("items".into()));
    flush_sync();
    let base = NodeId(pages()[1].1.node);
    resize(base, 520.0);
    batch(|| open.set(true));
    flush_sync();
    assert_eq!(pages().len(), 2, "side by side");
    batch(|| selected.set(String::new()));
    flush_sync();
    assert!(open.get_untracked(), "a pane beside its list is left alone");
}

/// Side by side (docs/navigation.md): a detail open beside its composed list is the innermost
/// layer. While it is open the host routes the native back through Day (`NavPatch::GuardTop`),
/// and a back, native or `nav_back()`, closes the detail before a second one leaves the section.
#[test]
fn composed_side_by_side_back_closes_the_detail_first() {
    let sel = Signal::new(String::new());
    let dv = Signal::new(false);
    let probe = boot_content_list(day_spec::Support::Unsupported, Size::new(1000.0, 700.0), {
        move || content_list_selector(sel, Some(dv))
    });
    let navs = probe.find_by_kind("day.nav");
    assert_eq!(
        navs[0].1.presentation,
        Some(day_spec::props::NavPresentation::Split),
    );
    let host = NodeId(navs[0].1.node);
    // A split host's `flag` records split-ness, so the arming is read from the patch log.
    let guard = |probe: &MockProbe, since: usize| -> Vec<String> {
        probe
            .log_since(since)
            .iter()
            .filter_map(|l| l.find("nav guard=").map(|at| l[at..].to_string()))
            .collect()
    };
    assert_eq!(sel.get_untracked(), "about");
    assert!(
        guard(&probe, 0).is_empty(),
        "nothing open, nothing to intercept"
    );

    let mark = probe.log_len();
    batch(|| dv.set(true));
    flush_sync();
    assert_eq!(
        guard(&probe, mark),
        ["nav guard=true"],
        "an open detail routes the native back through Day"
    );

    // The native back closes the detail and keeps the section.
    let mark = probe.log_len();
    probe.emit(
        host,
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert!(
        !dv.get_untracked(),
        "back closes the detail beside the list"
    );
    assert_eq!(sel.get_untracked(), "about", "the section survives");
    assert_eq!(
        guard(&probe, mark),
        ["nav guard=false"],
        "closed, the platform's back is its own again"
    );

    // `nav_back()` lands in the same place, and only the next one leaves the section.
    batch(|| dv.set(true));
    flush_sync();
    assert!(nav_back());
    flush_sync();
    assert!(!dv.get_untracked());
    assert_eq!(sel.get_untracked(), "about");
    assert!(nav_back());
    flush_sync();
    assert_eq!(sel.get_untracked(), "");

    // A destination that keeps the whole pane has no detail beside a list to close.
    assert!(navigate("extra"));
    let mark = probe.log_len();
    batch(|| dv.set(true));
    flush_sync();
    assert!(guard(&probe, mark).is_empty(), "no list, no interception");
}

/// The same rule over a native pane: the list is a column of its own, which no native back pops,
/// so nothing is intercepted, but `nav_back()` still closes the detail before leaving the section.
#[test]
fn native_side_by_side_nav_back_closes_the_detail_first() {
    let sel = Signal::new(String::new());
    let dv = Signal::new(false);
    let probe = boot_content_list(day_spec::Support::Native, Size::new(1000.0, 700.0), {
        move || content_list_selector(sel, Some(dv))
    });
    let mark = probe.log_len();
    batch(|| dv.set(true));
    flush_sync();
    assert!(
        !probe
            .log_since(mark)
            .iter()
            .any(|l| l.contains("nav guard=")),
        "a native pane needs no interception"
    );
    assert!(nav_back());
    flush_sync();
    assert!(!dv.get_untracked(), "nav_back closes the detail first");
    assert_eq!(sel.get_untracked(), "about");
    assert!(nav_back());
    flush_sync();
    assert_eq!(sel.get_untracked(), "");
}

/// `Cap::NavContentList` Native: the list is its own `Pane::List` page, resident from the
/// build, and per-destination visibility flows as `NavPatch::ListVisible`.
#[test]
fn content_list_native_pane_and_visibility() {
    let sel = Signal::new(String::new());
    let probe = boot_content_list(day_spec::Support::Native, Size::new(1000.0, 700.0), {
        move || content_list_selector(sel, None)
    });
    // Root + list pane + auto-selected detail.
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 3);
    let lists = probe
        .find_by_kind("day.label")
        .iter()
        .filter(|(_, w)| w.text == "the-list")
        .count();
    assert_eq!(lists, 1, "one list, in its own pane — never composed");

    // Selecting the excluded destination collapses the pane; returning restores it.
    let mark = probe.log_len();
    assert!(navigate("extra"));
    flush_sync();
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|l| l.contains("nav list visible=false")),
        "excluded destination collapses the pane"
    );
    let mark = probe.log_len();
    assert!(navigate("about"));
    flush_sync();
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|l| l.contains("nav list visible=true"))
    );
}

/// An adaptive nav that also has a content list, on a compact phone: the rows are a tab bar,
/// and the list is that tab's own screen rather than a column squeezed beside the editor.
///
/// Both halves are the regression. The scaffold pinned `NavStyle::Sidebar` to get the pane a
/// column, which cost it the tab bar on every phone; and the composed pane keyed its side-by-side
/// layout on `rows_are_chrome()`, which is true of an adaptive tab bar (the compact rung), so
/// un-pinning the style alone would have paired a 320pt list with an editor across a 400pt screen.
#[test]
fn content_list_on_a_compact_tab_bar_is_the_tab_s_own_screen() {
    let sel = Signal::new(String::new());
    let dv = Signal::new(false);
    let probe = boot_content_list(day_spec::Support::Unsupported, Size::new(400.0, 700.0), {
        move || {
            nav(sel)
                .title("Home")
                .content_list(ContentList::new(|| label("the-list")).detail_visible(dv))
                .item("about", "About", || label("about-content"))
                .item("extra", "Extra", || label("extra-content"))
                .any()
        }
    });
    let hosts = probe.find_by_kind("day.nav");
    assert_eq!(
        hosts[0].1.presentation,
        Some(day_spec::props::NavPresentation::Tabs),
        "an adaptive nav on a compact window is a tab bar, content list or not",
    );

    let texts = || -> Vec<String> {
        probe
            .find_by_kind("day.label")
            .iter()
            .map(|(_, w)| w.text.clone())
            .collect()
    };
    assert!(
        texts().iter().any(|s| s == "the-list"),
        "the tab shows its list"
    );
    assert!(
        !texts().iter().any(|s| s == "about-content"),
        "the editor must NOT sit beside the list on a phone; texts: {:?}",
        texts(),
    );

    // Opening a row replaces it, the ordinary phone flow.
    batch(|| dv.set(true));
    flush_sync();
    assert!(texts().iter().any(|s| s == "about-content"));
}

/// A backend that has a content-list pane, on a host lowered as adaptive tabs (UIKit's
/// `.tabSidebar` shape): no native pane is created, and the list is composed instead.
///
/// The pane would have nowhere to go. `.tabSidebar` builds a `UITabBarController` and never the
/// split, so a `Pane::List` page handed to it is inserted as an extra tab: the app's three
/// sections plus a stray one holding the item list.
#[test]
fn a_tabs_host_composes_its_content_list_instead_of_asking_for_a_pane() {
    let sel = Signal::new(String::new());
    let dv = Signal::new(false);
    let probe = boot_content_list(day_spec::Support::Emulated, Size::new(400.0, 700.0), {
        move || {
            nav(sel)
                .title("Home")
                .content_list(ContentList::new(|| label("the-list")).detail_visible(dv))
                .item("about", "About", || label("about-content"))
                .item("extra", "Extra", || label("extra-content"))
                .any()
        }
    });
    assert_eq!(
        probe.find_by_kind("day.nav")[0].1.presentation,
        Some(day_spec::props::NavPresentation::Tabs),
    );
    assert!(
        !probe.log().iter().any(|l| l.contains("pane=List")),
        "a tabs host must be given no content-list pane; log: {:?}",
        probe.log(),
    );
    // Composed instead, so the list is still there.
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "the-list"),
        "the list is composed into the destination",
    );
}

/// The first destination is excluded from the content list, the scaffold's shape, where
/// Welcome opens on launch and has no list.
///
/// Every other test here starts on a destination that has one, so the pane's initial state was
/// only ever exercised in the direction that happens to match its default. It defaults to shown,
/// so an app whose first page is full-width opened with three columns: the sidebar, a list
/// belonging to a section the user had not chosen, and the page squeezed into what was left.
#[test]
fn content_list_starts_collapsed_when_the_first_destination_is_excluded() {
    let sel = Signal::new(String::new());
    let probe = boot_content_list(day_spec::Support::Native, Size::new(1000.0, 700.0), {
        move || {
            nav(sel)
                .style(NavStyle::Sidebar)
                .title("Home")
                .content_list(
                    ContentList::new(|| label("the-list")).only_for(|k: &String| k != "welcome"),
                )
                .item("welcome", "Welcome", || label("welcome-content"))
                .item("browse", "Browse", || label("browse-content"))
                .any()
        }
    });
    assert_eq!(
        sel.get_untracked(),
        "welcome",
        "the split selects the first"
    );
    // Settled at realize, not by a patch afterwards. The distinction is the whole bug: a split
    // item told to collapse after it has joined the split, on a window not yet displayed, reports
    // itself collapsed and is then laid back out from its holding priorities, so the app opened
    // showing a list beside a page that does not own one.
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.contains("realize day.nav") && l.contains("list_visible=false")),
        "the host must be BUILT with the pane hidden for a full-width first destination; \
         log: {:?}",
        probe.log(),
    );

    // And it comes back for a destination that does own a list.
    let mark = probe.log_len();
    assert!(navigate("browse"));
    flush_sync();
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|l| l.contains("nav list visible=true"))
    );
}

/// `Cap::NavContentList` Emulated, stacked: the list interposes above the sidebar root
/// (`NavPatch::ListInStack`) and the detail push waits on `detail_visible`: the phone flow.
#[test]
fn content_list_emulated_gates_detail_on_visibility() {
    let sel = Signal::new(String::new());
    let dv = Signal::new(false);
    let probe = boot_content_list(day_spec::Support::Emulated, Size::new(400.0, 600.0), {
        move || content_list_selector(sel, Some(dv))
    });
    // Narrow → Stack; the content list still forces a first selection, and the list, not the
    // detail, is what shows for it.
    assert_eq!(sel.get_untracked(), "about");
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.contains("nav list in-stack=true")),
        "list interposed above the sidebar root"
    );
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        2,
        "root + list; the detail push waits on detail_visible"
    );
    assert!(
        !probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "about-content")
    );

    // Opening a row pushes the detail; closing pops back to the list.
    batch(|| dv.set(true));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 3);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "about-content")
    );
    batch(|| dv.set(false));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);

    // Native back (the swipe, the back button: `Event::NavBack` against the host) from an
    // open detail clears `detail_visible` through its owner, not the selection.
    batch(|| dv.set(true));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 3);
    let host = probe.find_by_kind("day.nav")[0].1.node;
    probe.emit(
        NodeId(host),
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert!(!dv.get_untracked(), "back from the detail closes it");
    assert_eq!(sel.get_untracked(), "about", "the selection survives");
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);

    // Native back from the list deselects and retracts it from the stack.
    probe.emit(
        NodeId(host),
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert_eq!(sel.get_untracked(), "");
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.contains("nav list in-stack=false"))
    );
}

/// Leaving the section with the detail pushed over its list closes the detail, on either
/// shape of the phone flow: a route to the root reaches the sidebar rows in one step, and any
/// write that clears the selection writes `detail_visible` `false`, so the section opens on
/// its list the next time.
fn deselect_closes_a_pushed_detail(support: day_spec::Support) {
    let sel = Signal::new(String::new());
    let dv = Signal::new(false);
    let probe = boot_content_list(support, Size::new(400.0, 600.0), {
        move || content_list_selector(sel, Some(dv))
    });
    let detail_shown = || {
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "about-content")
    };
    assert!(navigate("about"));
    flush_sync();
    batch(|| dv.set(true));
    flush_sync();
    assert!(detail_shown());

    assert!(navigate(""));
    flush_sync();
    assert_eq!(sel.get_untracked(), "", "the rows, in one step");
    assert!(!dv.get_untracked(), "the detail left with its section");
    assert!(!detail_shown());

    // The same section again: its list, with no detail pushed over it.
    batch(|| sel.set("about".into()));
    flush_sync();
    assert!(!detail_shown());

    // The selection cleared from code, with no route involved.
    batch(|| dv.set(true));
    flush_sync();
    assert!(detail_shown());
    batch(|| sel.set(String::new()));
    flush_sync();
    assert!(!dv.get_untracked());
    assert!(!detail_shown());

    // A section and its detail opened in one edit still land on the detail.
    batch(|| {
        sel.set("about".into());
        dv.set(true);
    });
    flush_sync();
    assert!(dv.get_untracked());
    assert!(detail_shown());
}

#[test]
fn content_list_deselect_closes_a_pushed_detail_where_the_list_is_interposed() {
    deselect_closes_a_pushed_detail(day_spec::Support::Emulated);
}

#[test]
fn content_list_deselect_closes_a_pushed_detail_where_the_list_is_composed() {
    deselect_closes_a_pushed_detail(day_spec::Support::Unsupported);
}

/// A compact content list's commands ride its section only: another tab showing takes them off
/// the bar, as a pushed detail does.
#[test]
fn content_list_commands_leave_with_their_section_when_compact() {
    let sel = Signal::new("items".to_string());
    let picked: Signal<Option<u64>> = Signal::new(None);
    let has_add = || {
        day_core::toolbar::toolbar_model()
            .iter()
            .any(|i| i.id == "list_add")
    };
    let _probe = boot_content_list(day_spec::Support::Emulated, Size::new(400.0, 600.0), {
        move || {
            nav(sel)
                .style(NavStyle::Tabs)
                .content_list(
                    ContentList::new(|| {
                        label("the-list").toolbar(toolbar_button(id!(list_add), "Add"))
                    })
                    .only_for(|k: &String| k == "items")
                    .detail_for(picked),
                )
                .item("items", "Items", || label("items-detail"))
                .item("settings", "Settings", || label("settings-page"))
                .any()
        }
    });
    flush_sync();
    assert!(
        has_add(),
        "the list's command is on the bar while its section shows"
    );
    batch(|| sel.set("settings".into()));
    flush_sync();
    assert!(
        !has_add(),
        "another section showing takes the list's command off the bar"
    );
    batch(|| sel.set("items".into()));
    flush_sync();
    assert!(has_add());
    batch(|| picked.set(Some(1)));
    flush_sync();
    assert!(
        !has_add(),
        "a pushed detail covers the list and its command"
    );
}

/// The same after a wide window narrows into the compact shape (an Android tablet's freeform
/// window dragged to phone width): the rebuilt list still rides only its own section.
#[test]
fn content_list_commands_leave_with_their_section_after_narrowing() {
    let sel = Signal::new("items".to_string());
    let picked: Signal<Option<u64>> = Signal::new(None);
    let has_add = || {
        day_core::toolbar::toolbar_model()
            .iter()
            .any(|i| i.id == "list_add")
    };
    let probe = boot_content_list(day_spec::Support::Unsupported, Size::new(1200.0, 800.0), {
        move || {
            nav(sel)
                .content_list(
                    ContentList::new(|| {
                        label("the-list").toolbar(toolbar_button(id!(list_add), "Add"))
                    })
                    .only_for(|k: &String| k == "items")
                    .detail_for(picked),
                )
                .item("welcome", "Welcome", || label("welcome-page"))
                .item("items", "Items", || label("items-detail"))
                .item("settings", "Settings", || label("settings-page"))
                .any()
        }
    });
    flush_sync();
    assert!(has_add(), "wide: the list's command is on the bar");
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(Size::new(390.0, 844.0)),
    );
    flush_sync();
    assert!(has_add(), "narrow: still on the bar while Items shows");
    for other in ["settings", "welcome"] {
        batch(|| sel.set(other.into()));
        flush_sync();
        assert!(
            !has_add(),
            "narrow: {other} showing takes the list's command off the bar"
        );
    }
    batch(|| sel.set("items".into()));
    flush_sync();
    assert!(has_add());
}

/// `detail_for`: the detail shows while the selection holds a value, and native back clears it.
#[test]
fn content_list_detail_for_gates_on_the_selection() {
    let sel = Signal::new(String::new());
    let picked: Signal<Option<u64>> = Signal::new(None);
    let probe = boot_content_list(day_spec::Support::Emulated, Size::new(400.0, 600.0), {
        move || {
            nav(sel)
                .style(NavStyle::Sidebar)
                .title("Home")
                .content_list(ContentList::new(|| label("the-list")).detail_for(picked))
                .item("about", "About", || label("about-content"))
                .any()
        }
    });
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        2,
        "list, no detail"
    );
    batch(|| picked.set(Some(7)));
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        3,
        "a value opens it"
    );
    let host = probe.find_by_kind("day.nav")[0].1.node;
    probe.emit(
        NodeId(host),
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert_eq!(picked.get_untracked(), None, "back clears the selection");
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
}

/// Filtering a collapsed sidebar after Back updates rows without opening a destination.
#[test]
fn content_list_filter_after_back_stays_on_sidebar() {
    let selection = Signal::new(String::new());
    let filtered = Signal::new(false);
    let detail = Signal::new(false);
    let probe = boot_content_list(
        day_spec::Support::Emulated,
        Size::new(400.0, 600.0),
        move || {
            nav(selection)
                .style(NavStyle::Sidebar)
                .content_list(ContentList::new(|| label("Fixture articles")).detail_visible(detail))
                .items(nav_items(
                    move || {
                        if filtered.get() {
                            vec!["unread"]
                        } else {
                            vec!["unread", "read"]
                        }
                    },
                    |key| item(*key, *key),
                ))
                .destination(|_: &String| label("Fixture detail"))
                .any()
        },
    );
    flush_sync();
    let host = probe.find_by_kind("day.nav")[0].1.node;
    probe.emit(
        NodeId(host),
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert_eq!(selection.get_untracked(), "");
    let mark = probe.log_len();
    filtered.set(true);
    flush_sync();
    assert_eq!(selection.get_untracked(), "", "filtering must not navigate");
    assert!(
        !probe
            .log_since(mark)
            .iter()
            .any(|l| l.contains("nav list in-stack=true"))
    );
    // A deliberate tap still opens the remaining destination.
    let menu = probe.find_by_kind("day.nav_menu")[0].1.node;
    probe.emit(NodeId(menu), Event::SelectionChanged(0));
    flush_sync();
    assert_eq!(selection.get_untracked(), "unread");
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|l| l.contains("nav list in-stack=true"))
    );
}

/// The composed gated flow in a chrome presentation (docs/navigation.md): a compact adaptive
/// nav's list-backed tab is a nested navigation host, with the list at its root and the detail
/// a push with a native back and the app's `detail_title` on its bar, not an in-place swap.
#[test]
fn composed_gated_detail_is_a_nested_stack_inside_a_tab() {
    let sel = Signal::new(String::new());
    let dv = Signal::new(false);
    let title = Signal::new("Item One".to_string());
    let title_r = title;
    let probe = boot_content_list(day_spec::Support::Unsupported, Size::new(400.0, 700.0), {
        move || {
            nav(sel)
                .title("Home")
                .content_list(
                    ContentList::new(|| label("the-list"))
                        .only_for(|k: &String| k == "about")
                        .detail_visible(dv)
                        .detail_title(move || title_r.get()),
                )
                .item("about", "About", || label("about-content"))
                .item("extra", "Extra", || label("extra-content"))
                .any()
        }
    });
    let hosts = probe.find_by_kind("day.nav");
    assert_eq!(
        hosts[0].1.presentation,
        Some(day_spec::props::NavPresentation::Tabs),
    );
    assert_eq!(hosts.len(), 2, "the list-backed tab minted its own host");
    assert_eq!(
        hosts[1].1.presentation,
        Some(day_spec::props::NavPresentation::Stack),
        "the nested host is a permanent stack",
    );
    assert_eq!(
        hosts[1].1.text, "About",
        "the nested bar wears the tab's title"
    );
    let nested = NodeId(hosts[1].1.node);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "the-list"),
        "the tab opens on its list",
    );

    // Opening a row pushes the detail, titled by the app's `detail_title`.
    let mark = probe.log_len();
    batch(|| dv.set(true));
    flush_sync();
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|l| l.contains("nav pushed title=\"Item One\"")),
        "log: {:?}",
        probe.log_since(mark),
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "about-content")
    );

    // The title is reactive: it follows the state it reads while the detail is up.
    batch(|| title.set("Item Two".into()));
    flush_sync();
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.contains("nav title=\"Item Two\""))
    );

    // A native back pops the layer and writes the signal false.
    probe.emit(
        nested,
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert!(!dv.get_untracked(), "back closes the detail");
    assert_eq!(sel.get_untracked(), "about", "the tab selection survives");
    assert!(
        !probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "about-content"),
        "the popped layer is gone",
    );

    // `nav_back()` (and a dayscript back) reaches the layer first, then falls through.
    batch(|| dv.set(true));
    flush_sync();
    assert!(nav_back());
    flush_sync();
    assert!(!dv.get_untracked());
    assert_eq!(sel.get_untracked(), "about");

    // A route to the root stops at the list: it is the root of the tab's own stack.
    batch(|| dv.set(true));
    flush_sync();
    assert!(navigate(""));
    flush_sync();
    assert!(!dv.get_untracked());
    assert_eq!(sel.get_untracked(), "about");
}

/// The same flow in a stacked presentation: the destination's page carries the list, and the
/// detail pushes onto the enclosing host, so there is one native stack and one back button,
/// unwound in layers: detail, then the section, then the sidebar rows.
#[test]
fn composed_gated_detail_merges_onto_a_stacked_host() {
    let sel = Signal::new(String::new());
    let dv = Signal::new(false);
    let probe = boot_content_list(day_spec::Support::Unsupported, Size::new(400.0, 600.0), {
        move || content_list_selector(sel, Some(dv))
    });
    assert!(navigate("about"));
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.nav").len(),
        1,
        "no second host while stacked — the flow merges",
    );
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        2,
        "sidebar root + the section page holding the list",
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "the-list")
    );
    assert!(
        !probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "about-content"),
        "the detail waits on detail_visible",
    );

    // Opening a row pushes the detail onto the same host, titled by its destination.
    let host = NodeId(probe.find_by_kind("day.nav")[0].1.node);
    let mark = probe.log_len();
    batch(|| dv.set(true));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 3);
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|l| l.contains("nav pushed title=\"About\"")),
        "log: {:?}",
        probe.log_since(mark),
    );

    // Native back unwinds one layer at a time.
    probe.emit(
        host,
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert!(
        !dv.get_untracked(),
        "back closes the detail, not the section"
    );
    assert_eq!(sel.get_untracked(), "about");
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
    probe.emit(
        host,
        Event::NavBack {
            already_popped: false,
        },
    );
    flush_sync();
    assert_eq!(
        sel.get_untracked(),
        "",
        "the next back deselects the section"
    );

    // Reopening the section with the signal still true pushes the detail during the section
    // page's build. The section must be presented before its content builds (a backend that
    // presents pages in patch order would otherwise stack them inverted), which is what
    // show()'s early Pushed patch guarantees: push(section), realize(detail), push(detail).
    batch(|| dv.set(true));
    flush_sync();
    let mark = probe.log_len();
    assert!(navigate("about"));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 3);
    let log = probe.log_since(mark);
    let first_push = log.iter().position(|l| l.contains("nav pushed"));
    let detail_realize = log.iter().rposition(|l| l.contains("realize day.nav_page"));
    assert!(
        first_push.is_some_and(|p| detail_realize.is_some_and(|r| p < r)),
        "the section page is presented before its content builds the detail; log: {log:?}",
    );
}

#[test]
fn nav_stack_on_back_guard_intercepts_and_defers() {
    use std::cell::Cell;
    use std::rc::Rc;
    // The guard consumes back-like events (nav_back / native NavBack) but never a programmatic
    // path write, and BackRequest::proceed performs the deferred pop.
    let path = Signal::new(Vec::<String>::new());
    let held: Rc<RefCell<Option<BackRequest>>> = Rc::default();
    let block = Rc::new(Cell::new(true)); // guard consumes while true
    let (held_c, block_c) = (held.clone(), block.clone());
    let probe = boot(move || {
        nav_stack(path, label("root"))
            .destination(|k: &String| label(format!("d:{k}")))
            .on_back(move |req| {
                if block_c.get() {
                    *held_c.borrow_mut() = Some(req);
                    BackResponse::Handled
                } else {
                    BackResponse::Proceed
                }
            })
            .any()
    });
    let host = probe.find_by_kind("day.nav")[0].0;

    // Push two levels (programmatic, never guarded).
    batch(|| path.set(vec!["a".into(), "b".into()]));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("a/b"));
    // GuardTop(true) armed the host (mock records it in `flag`).
    assert!(probe.widget(host).flag, "guard armed while above root");

    // A back-like event: nav_back() is guarded; the guard returns Handled, so no pop.
    assert!(nav_back());
    flush_sync();
    assert_eq!(
        day_core::current_route().as_deref(),
        Some("a/b"),
        "guarded back must not pop"
    );
    assert!(held.borrow().is_some(), "guard received the BackRequest");

    // The app proceeds the stashed request → the deferred pop lands.
    held.borrow().as_ref().unwrap().proceed();
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("a"));

    // A programmatic path write is never guarded (even while block=true).
    batch(|| path.set(vec![]));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some(""));
    assert!(!probe.widget(host).flag, "guard disarmed at root");

    // With the guard passing through, a back proceeds immediately.
    batch(|| path.set(vec!["x".into()]));
    flush_sync();
    block.set(false);
    assert!(nav_back());
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some(""));
}

#[test]
fn page_title_names_the_bar_while_the_row_keeps_its_label() {
    // `NavItem::page_title`: the row reads "About Day Showcase", the opened page's bar "About".
    // Both item shapes carry it, a static item and a data-driven block's row.
    let current = Signal::new(Option::<String>::None);
    let probe = boot(move || {
        nav(current)
            .style(NavStyle::Sidebar)
            .items(
                item(Some("about".to_string()), "About Day Showcase")
                    .page_title("About")
                    .page(|| label("about-page")),
            )
            .items(nav_items(
                || vec!["help".to_string()],
                |k: &String| item(Some(k.clone()), "Help and feedback").page_title("Help"),
            ))
            .destination(|_: &Option<String>| label("help-page"))
            .any()
    });
    let menu = probe.find_by_kind("day.nav_menu")[0].0;
    assert_eq!(
        probe.widget(menu).text,
        "About Day Showcase|Help and feedback"
    );
    let nav = probe.find_by_kind("day.nav")[0].0;

    assert!(navigate("about"));
    flush_sync();
    assert_eq!(
        probe.widget(nav).text,
        "About",
        "a static item's page title"
    );

    assert!(navigate("help"));
    flush_sync();
    assert_eq!(
        probe.widget(nav).text,
        "Help",
        "a data-driven row's page title"
    );
}

#[test]
fn shown_page_retitles_native_bar_live() {
    // A page title that reads a signal (the locale case: `tr()` reads the locale signal). The
    // shown page must re-resolve it and retitle the host via NavPatch::Title; before this,
    // every backend's native bar kept the push-time title forever.
    let section = Signal::new(String::new());
    let name = Signal::new(String::from("Inbox"));
    let title = name;
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .title("Root")
            .item("mail", move || title.get(), || label("mail-content"))
            .any()
    });

    assert!(navigate("mail"));
    flush_sync();
    let nav = probe.find_by_kind("day.nav")[0].0;
    assert_eq!(probe.widget(nav).text, "Inbox", "push-time title");

    batch(|| name.set("Inbox (3)".into()));
    flush_sync();
    assert_eq!(
        probe.widget(nav).text,
        "Inbox (3)",
        "NavPatch::Title must follow the live title source"
    );
}

#[test]
fn stack_root_retitles_native_bar_live() {
    // A stack's root title that reads a signal (the locale case) retitles the host while the
    // root shows, holds while a pushed page's own title is up, and lands again on the pop.
    // Before this, a `nav_stack` bar kept its build-time title through a language switch while
    // the rows beside it changed language.
    let path = Signal::new(Vec::<String>::new());
    let name = Signal::new(String::from("Library"));
    let probe = boot(move || {
        nav_stack(path, label("root"))
            .title(move || name.get())
            .destination(|key| label(key.clone()))
            .any()
    });
    let nav = probe.find_by_kind("day.nav")[0].0;
    assert_eq!(probe.widget(nav).text, "Library", "build-time title");

    batch(|| name.set("Bibliothèque".into()));
    flush_sync();
    assert_eq!(
        probe.widget(nav).text,
        "Bibliothèque",
        "the root title must follow its live source"
    );

    batch(|| path.set(vec!["item".into()]));
    flush_sync();
    assert_eq!(
        probe.widget(nav).text,
        "item",
        "a pushed page's bar is its own"
    );
    batch(|| name.set("Library".into()));
    flush_sync();
    assert_eq!(
        probe.widget(nav).text,
        "item",
        "a root retitle must not rename the pushed page"
    );

    batch(|| path.set(vec![]));
    flush_sync();
    assert_eq!(
        probe.widget(nav).text,
        "Library",
        "the pop must land the title the root has now"
    );
}

#[test]
fn nested_stack_in_selector_falls_through() {
    let section = Signal::new(String::new());
    let path = Signal::new(Vec::<String>::new());
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .title("Root")
            .item("plain", "Plain", || label("plain-content"))
            .item("drill", "Drill", move || {
                nav_stack(path, label("drill-root")).destination(|k| label(format!("drill:{k}")))
            })
            .any()
    });

    // Enter the drill section: the nav shows it and its inner stack registers on top.
    assert!(navigate("drill"));
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill-root")
    );
    // Full route: the nav's key; the inner stack is at its root and contributes nothing.
    assert_eq!(day_core::current_route().as_deref(), Some("drill"));

    // Push onto the inner stack via its path (app state).
    batch(|| path.set(vec!["deep".into()]));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill/deep"));
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill:deep")
    );

    // navigate a sibling section key: the stack doesn't own it, so it falls through to the
    // enclosing nav, which switches sections (disposing the stack).
    assert!(navigate("plain"));
    flush_sync();
    assert_eq!(section.get_untracked(), "plain");
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "plain-content")
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .all(|(_, w)| w.text != "drill:deep")
    );
}

/// An absolute route reaches a stack inside a destination that was already built.
///
/// The registry's order is how routing reads nesting: `navigate_absolute` anchors on the surface
/// showing the first segment and offers the rest only to surfaces registered after it. A nav
/// that built its pages before registering itself would land at the end of that registry, behind
/// the very stack it contains, and the detail segment would be offered to nobody. Where the rows
/// are chrome every destination is built at mount, so this is the ordinary case there, not a
/// corner: a phone tab bar whose list drills into an editor.
#[test]
fn absolute_route_descends_into_an_already_built_stack() {
    let section = Signal::new("drill".to_string());
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Tabs)
            .item("plain", "Plain", || label("plain-content"))
            .item("drill", "Drill", || {
                let path = Signal::new(Vec::<String>::new());
                nav_stack(path, label("drill-root")).destination(|k| label(format!("drill:{k}")))
            })
            .any()
    });
    // Built up front, because the rows are the chrome.
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill-root"),
        "the destination is already built before the route is applied"
    );

    assert!(navigate("drill/two"));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill/two"));
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill:two"),
        "the stack inside the built destination received the tail segment"
    );
}

#[test]
fn absolute_route_descends_into_lazily_mounted_stack() {
    // navigate("drill/one/two?hint=linked"): the nav anchors "drill", the stack (which
    // only mounts as the section switch takes effect) consumes "one","two" as it registers,
    // and the destination builders see the query params (docs/navigation.md).
    let section = Signal::new(String::new());
    let seen_params: Rc<RefCell<Vec<String>>> = Rc::default();
    let probe = boot({
        let seen = seen_params.clone();
        move || {
            nav(section)
                .style(NavStyle::Sidebar)
                .title("Root")
                .item("plain", "Plain", || label("plain-content"))
                .item("drill", "Drill", {
                    let seen = seen.clone();
                    move || {
                        let path = Signal::new(Vec::<String>::new());
                        let seen = seen.clone();
                        nav_stack(path, label("drill-root")).destination(move |k| {
                            seen.borrow_mut()
                                .push(format!("{k}:{}", route_param("hint").unwrap_or_default()));
                            label(format!("drill:{k}"))
                        })
                    }
                })
                .any()
        }
    });

    assert!(navigate("drill/one/two?hint=linked"));
    flush_sync();
    assert_eq!(section.get_untracked(), "drill");
    assert_eq!(day_core::current_route().as_deref(), Some("drill/one/two"));
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill:two")
    );
    // Both pushed destinations were built with the navigation's params in scope.
    assert_eq!(
        seen_params.borrow().as_slice(),
        ["one:linked".to_string(), "two:linked".to_string()]
    );

    // The full route round-trips: navigating to it again is a no-op reset to the same state.
    let route = day_core::current_route().unwrap();
    assert!(navigate(&route));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill/one/two"));

    // An absolute route to a sibling section resets the drill state entirely.
    assert!(navigate("plain"));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("plain"));
}

#[test]
fn absolute_route_replaces_remembered_path_in_newly_mounted_stack() {
    let section = Signal::new(String::new());
    let path = Signal::new(vec!["remembered".to_string()]);
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .item("plain", "Plain", || label("plain-content"))
            .item("drill", "Drill", move || {
                nav_stack(path, label("drill-root")).destination(|k| label(format!("drill:{k}")))
            })
            .any()
    });

    // A bare reopen preserves the path; an explicit destination replaces it, even
    // when the stack is rebuilt with the previous visit's signal.
    assert!(navigate("drill"));
    flush_sync();
    assert_eq!(path.get(), vec!["remembered"]);
    assert!(navigate("plain"));
    flush_sync();
    assert!(navigate("drill/other"));
    flush_sync();
    assert_eq!(path.get(), vec!["other"]);
    assert_eq!(day_core::current_route().as_deref(), Some("drill/other"));
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .all(|(_, w)| w.text != "drill:remembered")
    );
    assert!(day_core::nav_back());
    flush_sync();
    assert_eq!(path.get(), [] as [std::string::String; 0]);
}

#[test]
fn absolute_route_resets_inner_surfaces_of_the_anchor() {
    // With "drill/deep" active, navigate("drill/other") must yield exactly drill/other: the
    // previously pushed "deep" page pops (absolute path = the whole state, set-semantics).
    let section = Signal::new(String::new());
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .title("Root")
            .item("drill", "Drill", move || {
                let path = Signal::new(Vec::<String>::new());
                nav_stack(path, label("drill-root")).destination(|k| label(format!("drill:{k}")))
            })
            .any()
    });

    assert!(navigate("drill/deep"));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill/deep"));

    assert!(navigate("drill/other"));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill/other"));
    let labels = probe.find_by_kind("day.label");
    assert!(labels.iter().any(|(_, w)| w.text == "drill:other"));
    assert!(labels.iter().all(|(_, w)| w.text != "drill:deep"));
}

/// The sidebar-over-stack fixture: mock reports `NavSplit=Unsupported`, so the sidebar collapses
/// to a push stack and a stack in its detail runs the merged path (docs/navigation.md).
fn merge_fixture(section: Signal<String>, path: Signal<Vec<String>>) -> AnyPiece {
    nav(section)
        .style(NavStyle::Sidebar)
        .item("plain", "Plain", || label("plain-content"))
        .item("drill", "Drill", move || {
            nav_stack(path, label("drill-root")).destination(|k| label(format!("drill:{k}")))
        })
        .any()
}

#[test]
fn nested_stack_merges_into_one_host() {
    let section = Signal::new(String::new());
    let path = Signal::new(Vec::<String>::new());
    let probe = boot(move || merge_fixture(section, path));

    assert!(navigate("drill"));
    flush_sync();
    // One native nav host, not two, which is what the merge exists for (would be 2 before the fix).
    assert_eq!(
        probe.find_by_kind("day.nav").len(),
        1,
        "nested stack merges into the enclosing host"
    );
    // The stack's root renders inline in the detail page: root list + detail, no extra root page.
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill-root")
    );

    // A push lands as a page on that same host.
    batch(|| path.set(vec!["deep".into()]));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill/deep"));
    assert_eq!(probe.find_by_kind("day.nav").len(), 1);
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 3);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill:deep")
    );
}

#[test]
fn merged_stack_back_pops_inner_then_outer() {
    let section = Signal::new(String::new());
    let path = Signal::new(Vec::<String>::new());
    let probe = boot(move || merge_fixture(section, path));

    assert!(navigate("drill"));
    batch(|| path.set(vec!["deep".into()]));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill/deep"));
    let host = node_id(&probe, "day.nav", 0);

    // First native back on the shared host → the topmost owner is the stack page → pop the path.
    probe.emit(
        host,
        Event::NavBack {
            already_popped: true,
        },
    );
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill"));
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 2);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill-root")
    );

    // Second back → now the topmost owner is the sidebar detail → deselect to the list.
    probe.emit(
        host,
        Event::NavBack {
            already_popped: true,
        },
    );
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some(""));
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 1);
}

#[test]
fn merged_stack_cleanup_on_section_switch() {
    let section = Signal::new(String::new());
    let path = Signal::new(Vec::<String>::new());
    let probe = boot(move || merge_fixture(section, path));

    assert!(navigate("drill"));
    batch(|| path.set(vec!["deep".into()]));
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "drill:deep")
    );

    // Switch section via a sibling key: it falls through to the sidebar, which disposes the
    // detail; the merged stack's cleanup pops its pages off the shared host.
    assert!(navigate("plain"));
    flush_sync();
    assert_eq!(section.get_untracked(), "plain");
    assert_eq!(probe.find_by_kind("day.nav").len(), 1);
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        2,
        "only the root list + the new detail remain"
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .all(|(_, w)| w.text != "drill:deep" && w.text != "drill-root")
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "plain-content")
    );
}

#[test]
fn grandchild_stack_merges() {
    // A stack inside a stack's destination merges into the same enclosing host.
    let section = Signal::new(String::new());
    let outer = Signal::new(Vec::<String>::new());
    let inner = Signal::new(Vec::<String>::new());
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .item("drill", "Drill", move || {
                nav_stack(outer, label("outer-root")).destination(move |_k| {
                    nav_stack(inner, label("inner-root")).destination(|k2| label(format!("g:{k2}")))
                })
            })
            .any()
    });

    assert!(navigate("drill"));
    batch(|| outer.set(vec!["mid".into()]));
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.nav").len(),
        1,
        "the destination stack merged too"
    );
    // Drive the grandchild stack.
    batch(|| inner.set(vec!["leaf".into()]));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.nav").len(), 1, "still one host");
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "g:leaf")
    );
}

// ---------------------------------------------------------------------------
// Imperative presentation (docs/dialogs.md)
// ---------------------------------------------------------------------------

use day_spec::present::PresentResult;
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn confirm_true_when_confirm_button_chosen() {
    let out: Rc<RefCell<Option<bool>>> = Rc::default();
    let o2 = out.clone();
    let probe = boot(move || {
        let o2 = o2.clone();
        button("ask")
            .action(move || {
                let o2 = o2.clone();
                day_core::task(async move {
                    let ok = confirm("Quit?").await;
                    *o2.borrow_mut() = Some(ok);
                });
            })
            .id(day_core::id!(ask))
            .any()
    });
    let btn = node_id(&probe, "day.button", 0);
    probe.emit(btn, Event::Pressed);
    // A modal is now pending; nothing resolved yet.
    assert!(out.borrow().is_none());
    let (req, spec) = day_core::pending_presentation().expect("a modal is pending");
    assert_eq!(spec.title(), "Quit?");
    // Answer the confirm button (index 1: [cancel, confirm]).
    assert!(day_core::respond_presentation(
        req,
        PresentResult::Button(1)
    ));
    flush_sync();
    assert_eq!(*out.borrow(), Some(true));
    assert!(day_core::pending_presentation().is_none());
}

#[test]
fn confirm_false_on_dismiss() {
    let out: Rc<RefCell<Option<bool>>> = Rc::default();
    let o2 = out.clone();
    let probe = boot(move || {
        let o2 = o2.clone();
        button("ask")
            .action(move || {
                let o2 = o2.clone();
                day_core::task(async move {
                    *o2.borrow_mut() = Some(confirm("Q").await);
                });
            })
            .id(day_core::id!(ask))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    let (req, _) = day_core::pending_presentation().unwrap();
    assert!(day_core::respond_presentation(
        req,
        PresentResult::Dismissed
    ));
    flush_sync();
    assert_eq!(*out.borrow(), Some(false));
}

#[test]
fn prompt_returns_text_or_none() {
    let out: Rc<RefCell<Option<Option<String>>>> = Rc::default();
    let o2 = out.clone();
    let probe = boot(move || {
        let o2 = o2.clone();
        button("ask")
            .action(move || {
                let o2 = o2.clone();
                day_core::task(async move {
                    *o2.borrow_mut() = Some(prompt("Name").await);
                });
            })
            .id(day_core::id!(ask))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    let (req, _) = day_core::pending_presentation().unwrap();
    let _ = day_core::respond_presentation(req, PresentResult::Text("Ada".into()));
    flush_sync();
    assert_eq!(*out.borrow(), Some(Some("Ada".to_string())));
}

#[test]
fn alert_returns_typed_payload_and_sequences() {
    #[derive(PartialEq, Debug, Clone, Copy)]
    enum Choice {
        Keep,
        Delete,
    }
    let out: Rc<RefCell<Vec<String>>> = Rc::default();
    let o2 = out.clone();
    let probe = boot(move || {
        let o2 = o2.clone();
        button("go")
            .action(move || {
                let o2 = o2.clone();
                day_core::task(async move {
                    let c = Alert::new("Title")
                        .button("Keep", Choice::Keep)
                        .destructive("Delete", Choice::Delete)
                        .cancel("Cancel")
                        .present()
                        .await;
                    if c == Some(Choice::Delete) {
                        // a second awaited modal in the same flow
                        let name = prompt("Confirm name").await;
                        o2.borrow_mut().push(format!("deleted {name:?}"));
                    } else {
                        o2.borrow_mut().push(format!("chose {c:?}"));
                    }
                });
            })
            .id(day_core::id!(go))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    // First modal: [Keep(0), Delete(1), Cancel(2)]; pick Delete.
    let (req, _) = day_core::pending_presentation().unwrap();
    let _ = day_core::respond_presentation(req, PresentResult::Button(1));
    flush_sync();
    // The flow chained into a second modal (the prompt).
    let (req2, spec2) = day_core::pending_presentation().expect("prompt pending");
    assert_eq!(spec2.title(), "Confirm name");
    let _ = day_core::respond_presentation(req2, PresentResult::Text("x".into()));
    flush_sync();
    assert_eq!(out.borrow().as_slice(), ["deleted Some(\"x\")"]);
}

// ---------------------------------------------------------------------------
// Native recycling `list` (docs/list.md, §10): the mock drives a simulated viewport through
// the real day-core driver, so these assert the whole build-once/rebind-on-recycle path.
// ---------------------------------------------------------------------------

fn five_item_list() -> AnyPiece {
    let items = Signal::new(
        ["a", "b", "c", "d", "e"]
            .iter()
            .map(std::string::ToString::to_string)
            .collect::<Vec<_>>(),
    );
    list(
        day_pieces::items(move || items.get(), |s: &String| s.clone()),
        |row: ItemSlot<String, String>| label(move || row.get()),
    )
    .row_height(RowHeight::Uniform(20.0))
    .any()
}

#[test]
fn list_builds_only_visible_rows() {
    let probe = boot(five_item_list);
    let host = probe.find_by_kind("day.list")[0].0;

    // The data-source sees all five rows…
    assert_eq!(probe.list_len(host), 5);
    // …but nothing is built until the native list pulls a cell (virtualization).
    assert_eq!(probe.find_by_kind("day.label").len(), 0);

    // A viewport of two physical cells shows rows 0 and 1.
    probe.list_bind(host, 0, MockHandle(9001));
    probe.list_bind(host, 1, MockHandle(9002));

    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2, "only the visible rows are built");
    assert_eq!(labels[0].1.text, "a");
    assert_eq!(labels[1].1.text, "b");
}

#[test]
fn list_recycles_cells_with_a_slot_write_not_a_rebuild() {
    let probe = boot(five_item_list);
    let host = probe.find_by_kind("day.list")[0].0;
    let (cell_a, cell_b) = (MockHandle(9001), MockHandle(9002));

    probe.list_bind(host, 0, cell_a); // "a"
    probe.list_bind(host, 1, cell_b); // "b"
    assert_eq!(probe.find_by_kind("day.label").len(), 2);

    // Scroll: cell_a recycles to show row 2. This must rebind (slot-write), not build a new row.
    probe.list_bind(host, 2, cell_a);

    let labels = probe.find_by_kind("day.label");
    assert_eq!(
        labels.len(),
        2,
        "recycling rebinds the existing cell — no new widget"
    );
    // The recycled cell's own label (lowest handle, built first) now shows row 2's content.
    assert_eq!(labels[0].1.text, "c");
    assert_eq!(labels[1].1.text, "b");

    // Scroll further: cell_b recycles to row 3.
    probe.list_bind(host, 3, cell_b);
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2);
    assert_eq!(labels[1].1.text, "d");
}

#[test]
#[expect(
    clippy::float_cmp,
    reason = "the mock reports the exact constants the test set"
)]
fn pooled_list_cells_skip_resize_and_dirty_layout_until_rebound() {
    // Synthetic viewport history: hundreds of physical cells, only one still displayed.
    let changed = Signal::new(false);
    let probe = boot(move || {
        list(
            day_pieces::items(|| (0..256).collect::<Vec<_>>(), |i: &usize| *i),
            move |slot: ItemSlot<usize, usize>| {
                column((label(move || {
                    format!("row {} {}", slot.get(), changed.get())
                }),))
                .grow(Dimension::Both)
            },
        )
        .id(day_core::id!(viewport))
        .row_height(RowHeight::Uniform(40.))
        .grow(Dimension::Both)
    });
    let host = probe.find_by_kind("day.list")[0].0;
    for index in 0..256 {
        let cell = MockHandle(100_000 + index as u64);
        probe.list_bind(host, index, cell);
        if index != 255 {
            probe.list_recycle(host, cell);
        }
    }
    let layout_keys = || {
        day_core::with_tree(|t| {
            let list = t.find_by_id("viewport").unwrap();
            t.list_cell_keys(list)
        })
    };
    assert_eq!(
        layout_keys().len(),
        1,
        "pooled cells must leave the resize work set"
    );
    let measured = probe.measure_calls();
    changed.set(true);
    probe.emit(
        day_spec::WINDOW_NODE,
        Event::WindowResized(Size::new(600., 600.)),
    );
    flush_sync();
    assert!(
        probe.measure_calls() - measured < 10,
        "dirty pooled rows must not be measured during the resize"
    );
    let containers = probe.find_by_kind("day.container");
    assert_eq!(
        containers
            .iter()
            .filter(|(_, w)| w.frame.size.width == 600.)
            .count(),
        1,
        "only the displayed row should be placed at the new width"
    );
    probe.list_bind(host, 0, MockHandle(100_000));
    flush_sync();
    assert_eq!(layout_keys().len(), 2);
    let containers = probe.find_by_kind("day.container");
    assert_eq!(
        containers
            .iter()
            .filter(|(_, w)| w.frame.size.width == 600.)
            .count(),
        2
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "row 0 true")
    );
}

#[test]
fn list_async_content_inside_fixed_frame_is_laid_out_without_scrolling() {
    let loaded = Signal::new(false);
    let probe = boot(move || {
        list(day_pieces::items(|| vec![0], |i: &i32| *i), move |_| {
            when(
                move || loaded.get(),
                || image(day_spec::ImageSource::Named("cover".into())).fit(),
            )
            .otherwise(|| label("Loading"))
            .frame(46., 64.)
        })
        .row_height(RowHeight::Uniform(96.))
    });
    let host = probe.find_by_kind("day.list")[0].0;
    probe.list_bind(host, 0, MockHandle(9001));
    loaded.set(true);
    flush_sync();
    let images = probe.find_by_kind("day.image");
    assert_eq!(images.len(), 1);
    // Mock images have a 32-point intrinsic size. The frame may center that size,
    // but it must place it now, without another native bind/scroll callback.
    assert_eq!(images[0].1.frame.size, Size::new(32., 32.));
    loaded.set(false);
    flush_sync();
    loaded.set(true);
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.image")[0].1.frame.size,
        Size::new(32., 32.)
    );
}

#[test]
fn tree_async_content_inside_fixed_frame_is_laid_out_without_scrolling() {
    let loaded = Signal::new(false);
    let probe = boot(move || {
        tree(
            day_pieces::branches(|| vec![0], |i: &i32| *i, |_| None::<i32>),
            move |_| {
                when(
                    move || loaded.get(),
                    || image(day_spec::ImageSource::Named("cover".into())),
                )
                .otherwise(|| label("Loading"))
                .frame(46., 64.)
            },
        )
        .row_height(RowHeight::Uniform(96.))
    });
    let host = probe.find_by_kind("day.tree")[0].0;
    let token = probe.tree_children(host, None)[0];
    probe.tree_bind(host, token, MockHandle(9001));
    loaded.set(true);
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.image")[0].1.frame.size,
        Size::new(32., 32.)
    );
}

// Teardown (docs/list.md): a list going away takes its bound rows with it, because the row
// subtrees hang off the cells, outside the node tree, so nothing else would collect them. But
// the cells themselves are the native host's, only borrowed through `adopt` (§15.3): the host
// frees its pool, so day must not release them too. It did briefly, and the second delete
// corrupted the heap on the raw-pointer backends; the xaml showcase walkthrough died leaving the
// list page.
#[test]
fn list_teardown_releases_row_content_but_never_the_adopted_cells() {
    let shown = Signal::new(true);
    let probe = boot(move || when(move || shown.get(), five_item_list).any());
    let host = probe.find_by_kind("day.list")[0].0;

    let (cell_a, cell_b) = (MockHandle(9001), MockHandle(9002));
    probe.list_bind(host, 0, cell_a);
    probe.list_bind(host, 1, cell_b);
    let rows: Vec<MockHandle> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(h, _)| *h)
        .collect();
    assert_eq!(rows.len(), 2, "two cells bound");

    probe.clear_log();
    batch(|| shown.set(false));
    flush_sync();
    let log = probe.log();

    // No zombie rows: the cells' subtrees went with the list.
    assert_eq!(
        probe.find_by_kind("day.label").len(),
        0,
        "row nodes are gone: {log:?}"
    );
    for r in rows {
        assert!(
            log.contains(&format!("release #{}", r.0)),
            "row content #{} released: {log:?}",
            r.0
        );
    }
    // The cells are the host's; releasing them here would be a double free.
    for cell in [cell_a, cell_b] {
        assert!(
            !log.contains(&format!("release #{}", cell.0)),
            "adopted cell #{} must be left to the list host: {log:?}",
            cell.0
        );
    }
}

#[test]
fn list_reports_selection_by_key() {
    let picks = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let sink = picks.clone();
    let probe = boot(move || {
        let items = Signal::new(vec!["a".to_string(), "b".into(), "c".into()]);
        list(
            day_pieces::items(move || items.get(), |s: &String| s.clone()),
            |row: ItemSlot<String, String>| label(move || row.get()),
        )
        .on_select(move |k| sink.borrow_mut().push(k))
        .any()
    });
    let list_node = node_id(&probe, "day.list", 0);
    probe.emit(list_node, Event::SelectionChanged(1));
    flush_sync();
    assert_eq!(picks.borrow().as_slice(), ["b".to_string()]);
}

// ---------------------------------------------------------------------------
// Drag-to-reorder (docs/list.md): the probe drives the same sync guard → commit calls a native
// backend does, so these assert the whole path: guard verdicts, snapshot rotation before any
// rebind, the deferred app callback, and the echo skip (no redundant reload after the commit).
// ---------------------------------------------------------------------------

/// A reorderable five-row list whose app-side data lives in `order` (mirrored out for asserts)
/// and whose committed moves are recorded in `moves`.
fn reorderable_list(
    moves: std::rc::Rc<std::cell::RefCell<Vec<(usize, usize)>>>,
    order: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    guard: Option<fn(usize, usize) -> ReorderVerdict>,
) -> AnyPiece {
    let items = Signal::new(order.borrow().clone());
    let mut l = list(
        day_pieces::items(move || items.get(), |s: &String| s.clone()),
        |row: ItemSlot<String, String>| label(move || row.get()),
    )
    .row_height(RowHeight::Uniform(20.0));
    let mut reorder = Reorder::new(move |from, to| {
        moves.borrow_mut().push((from, to));
        items.update(|v| {
            let it = v.remove(from);
            v.insert(to, it);
        });
        *order.borrow_mut() = items.get_untracked();
    });
    if let Some(g) = guard {
        reorder = reorder.guard(g);
    }
    l = l.reorderable(reorder);
    l.any()
}

fn seed() -> Vec<String> {
    ["a", "b", "c", "d", "e"]
        .iter()
        .map(std::string::ToString::to_string)
        .collect()
}

fn reload_count(probe: &MockProbe) -> usize {
    probe
        .log()
        .iter()
        .filter(|l| l.contains("list reload"))
        .count()
}

#[test]
fn list_reorder_commits_rotates_and_defers_callback() {
    let moves = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let order = std::rc::Rc::new(std::cell::RefCell::new(seed()));
    let (m, o) = (moves.clone(), order.clone());
    let probe = boot(move || reorderable_list(m, o, None));
    let host = probe.find_by_kind("day.list")[0].0;
    assert_eq!(
        reload_count(&probe),
        1,
        "one reload from the initial refresh"
    );

    // No guard: every move is accepted where proposed.
    assert_eq!(probe.list_can_move(host, 0, 2), 2);

    // A native drop: commit 0 -> 2. The app callback runs (deferred), the data follows, and the
    // echo of that data change must not re-reload the already-moved native rows.
    assert!(probe.list_move(host, 0, 2));
    assert_eq!(moves.borrow().as_slice(), [(0, 2)]);
    assert_eq!(
        order.borrow().as_slice(),
        [
            "b".to_string(),
            "c".into(),
            "a".into(),
            "d".into(),
            "e".into()
        ]
    );
    assert_eq!(reload_count(&probe), 1, "the commit echo skips the reload");

    // The rotated snapshot serves any bind that arrives after the drop.
    probe.list_bind(host, 0, MockHandle(9101));
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels[0].1.text, "b");
}

#[test]
fn list_reorder_denied_by_guard_and_unsupported_without_optin() {
    let moves = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let order = std::rc::Rc::new(std::cell::RefCell::new(seed()));
    let (m, o) = (moves.clone(), order.clone());
    let probe = boot(move || reorderable_list(m, o, Some(|_, _| ReorderVerdict::Deny)));
    let host = probe.find_by_kind("day.list")[0].0;

    assert_eq!(probe.list_can_move(host, 1, 3), -1);
    assert!(!probe.list_move(host, 1, 3));
    assert!(
        moves.borrow().is_empty(),
        "a denied move never reaches the app"
    );
    assert_eq!(order.borrow().as_slice(), seed().as_slice());
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.contains("list move denied 1->3"))
    );

    // A list that never opted in has no reorder path at all.
    let probe = boot(five_item_list);
    let host = probe.find_by_kind("day.list")[0].0;
    assert_eq!(probe.list_can_move(host, 0, 1), i64::MIN);
    assert!(!probe.list_move(host, 0, 1));
}

#[test]
fn list_reorder_guard_retargets_the_drop() {
    let moves = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let order = std::rc::Rc::new(std::cell::RefCell::new(seed()));
    let (m, o) = (moves.clone(), order.clone());
    // Every drop lands at row 0, wherever it was proposed (the "pinned target" pattern).
    let probe = boot(move || reorderable_list(m, o, Some(|_, _| ReorderVerdict::Retarget(0))));
    let host = probe.find_by_kind("day.list")[0].0;

    assert_eq!(
        probe.list_can_move(host, 2, 4),
        0,
        "the guard retargets 4 -> 0"
    );
    assert!(probe.list_move(host, 2, 4));
    assert_eq!(
        moves.borrow().as_slice(),
        [(2, 0)],
        "the app sees the ACCEPTED target"
    );
    assert_eq!(
        order.borrow().as_slice(),
        [
            "c".to_string(),
            "a".into(),
            "b".into(),
            "d".into(),
            "e".into()
        ]
    );
}

#[test]
fn list_try_reorder_drives_the_scripted_path() {
    let moves = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let order = std::rc::Rc::new(std::cell::RefCell::new(seed()));
    let (m, o) = (moves.clone(), order.clone());
    let probe = boot(move || {
        reorderable_list(
            m,
            o,
            Some(|from, _| {
                if from == 0 {
                    ReorderVerdict::Deny
                } else {
                    ReorderVerdict::Allow
                }
            }),
        )
    });
    let node = day_core::id_to_rnode(node_id(&probe, "day.list", 0));

    // The dayscript path: guard consulted, committed, and (with no native animation) reloaded.
    assert_eq!(day_core::list_try_reorder(node, 1, 4), Ok(4));
    assert_eq!(moves.borrow().as_slice(), [(1, 4)]);
    assert_eq!(
        reload_count(&probe),
        2,
        "initial + the scripted reorder's reload"
    );

    // Denied and out-of-bounds report errors the runner can surface.
    assert!(day_core::list_try_reorder(node, 0, 2).is_err());
    assert!(day_core::list_try_reorder(node, 1, 99).is_err());
}

// Imperative scroll-to-end (chat "stick to bottom"): a `Trigger` drives a `ListPatch::ScrollToEnd`
// that the mock records via the list host's `flag`. (Real backends scroll the native list.)
#[test]
fn list_scroll_to_end_follows_the_trigger() {
    let items = Signal::new((0..5).map(|i| i.to_string()).collect::<Vec<_>>());
    let scroll = Trigger::new();
    let probe = boot(move || {
        list(
            day_pieces::items(move || items.get(), |s: &String| s.clone()),
            |row: ItemSlot<String, String>| label(move || row.get()),
        )
        .row_height(RowHeight::Uniform(20.0))
        .scroll_to_end(scroll)
        .any()
    });
    let host = probe.find_by_kind("day.list")[0].0;

    // Building the list must not auto-scroll (watch never fires for the initial run).
    assert!(!probe.widget(host).flag);
    assert!(
        !probe
            .mutations()
            .iter()
            .any(|m| m.contains("scroll-to-end"))
    );

    // Firing the trigger scrolls the native list to its last row.
    probe.clear_log();
    batch(|| scroll.notify());
    flush_sync();
    assert!(probe.widget(host).flag, "trigger scrolled the list to end");
    assert!(
        probe
            .mutations()
            .iter()
            .any(|m| m.contains("scroll-to-end"))
    );
}

#[test]
fn list_scroll_to_end_is_a_noop_when_empty() {
    let items: Signal<Vec<String>> = Signal::new(Vec::new());
    let scroll = Trigger::new();
    let probe = boot(move || {
        list(
            day_pieces::items(move || items.get(), |s: &String| s.clone()),
            |row: ItemSlot<String, String>| label(move || row.get()),
        )
        .scroll_to_end(scroll)
        .any()
    });
    let host = probe.find_by_kind("day.list")[0].0;
    probe.clear_log();
    batch(|| scroll.notify());
    flush_sync();
    // day-core guards the empty case: no ScrollToEnd patch ever reaches the backend.
    assert!(!probe.widget(host).flag);
    assert!(
        !probe
            .mutations()
            .iter()
            .any(|m| m.contains("scroll-to-end"))
    );
}

// ---------------------------------------------------------------------------
// Surface + grow decorators (background / corner_radius / grow*).
// ---------------------------------------------------------------------------

// The chat-bubble recipe: a padded label on a rounded colored surface. `background` and
// `corner_radius` each wrap the piece in a native container carrying the surface style.
#[test]
#[expect(
    clippy::float_cmp,
    reason = "the mock reports the exact constants the test set"
)]
fn background_and_corner_radius_form_a_rounded_surface() {
    let probe = boot(|| {
        label("Hi")
            .padding(10.0)
            .background(Color::hex(0x002F_6FDE))
            .corner_radius(12.0)
            .any()
    });
    assert_eq!(probe.find_by_kind("day.label")[0].1.text, "Hi");
    let containers = probe.find_by_kind("day.container");
    // Exactly one container carries the fill; exactly one rounds+clips.
    assert_eq!(
        containers
            .iter()
            .filter(|(_, w)| w.background == Some(Color::hex(0x002F_6FDE)))
            .count(),
        1,
        "one colored surface"
    );
    assert_eq!(
        containers
            .iter()
            .filter(|(_, w)| w.corner_radius == 12.0 && w.clips)
            .count(),
        1,
        "one rounded clip"
    );
}

// A reactive background repaints the surface (one Background patch) when its signal changes.
#[test]
fn reactive_background_patches_the_surface() {
    let color = Signal::new(Color::hex(0x0011_1111));
    let probe = boot(move || label("x").background(move || color.get()).any());
    let surface = probe
        .find_by_kind("day.container")
        .into_iter()
        .find(|(_, w)| w.background == Some(Color::hex(0x0011_1111)))
        .expect("colored surface")
        .0;

    probe.clear_log();
    batch(|| color.set(Color::hex(0x00EE_0000)));
    flush_sync();
    assert_eq!(
        probe.widget(surface).background,
        Some(Color::hex(0x00EE_0000))
    );
    assert!(
        probe.mutations().iter().any(|m| m.contains("bg=")),
        "one background patch"
    );
}

// `grow_w` makes the surface fill the offered width (a filling pane); the layout honors Flex.
#[test]
fn grow_w_fills_the_available_width() {
    let probe = boot(|| {
        row((label("a")
            .background(Color::hex(0x0022_2222))
            .grow(Dimension::Width),))
        .any()
    });
    let surface = probe
        .find_by_kind("day.container")
        .into_iter()
        .find(|(_, w)| w.background == Some(Color::hex(0x0022_2222)))
        .expect("colored surface")
        .0;
    // The 400pt-wide window: the growing surface takes the whole width, not the label's intrinsic.
    assert_eq!(probe.widget(surface).frame.size.width, 400.0);
}

// ---------------------------------------------------------------------------
// Shapes (docs/shapes.md): canvas-backed shape pieces, transforms, gestures.
// ---------------------------------------------------------------------------

#[test]
fn shape_records_fill_then_stroke() {
    let probe = boot(|| {
        circle()
            .fill(Color::hex(0x00ff_0000))
            .stroke(Color::hex(0x0000_00ff), 2.0)
            .frame(100.0, 100.0)
            .any()
    });
    let canvases = probe.find_by_kind("day.canvas");
    assert_eq!(canvases.len(), 1);
    let ops = &canvases[0].1.ops;
    // A circle inscribes its frame → an Ellipse; fill records before stroke.
    assert_matches!(ops[0], DrawOp::Fill(Shape::Ellipse(_), _), "{ops:?}");
    assert_matches!(ops[1], DrawOp::Stroke(Shape::Ellipse(_), _, _), "{ops:?}");
}

#[test]
fn a_canvas_hands_its_renderer_to_the_toolkit() {
    let probe = boot(|| {
        column((
            canvas(|_, _| {}).frame(10.0, 10.0),
            // The builder still chains after a modifier.
            canvas(|_, _| {})
                .frame(10.0, 10.0)
                .renderer(CanvasRenderer::Cpu),
        ))
        .any()
    });
    let log = probe.log().join("\n");
    assert_eq!(log.matches("renderer=Cpu").count(), 1, "{log}");
    assert_eq!(log.matches("renderer=").count(), 1, "{log}");
}

#[test]
fn shape_rotate_wraps_geometry_in_a_transform() {
    let probe = boot(|| {
        rectangle()
            .fill(Color::hex(0x0000_ff00))
            .rotation(day_spec::Angle::deg(45.0))
            .frame(80.0, 80.0)
            .any()
    });
    let ops = &probe.find_by_kind("day.canvas")[0].1.ops;
    assert_matches!(ops[0], DrawOp::Save, "{ops:?}");
    assert_matches!(ops[1], DrawOp::Concat(_), "{ops:?}");
    assert_matches!(ops[2], DrawOp::Fill(Shape::Rect(_), _), "{ops:?}");
    assert_matches!(ops[3], DrawOp::Restore, "{ops:?}");
}

#[test]
fn shape_tap_enables_gesture_and_hit_tests_the_path() {
    let taps = std::rc::Rc::new(std::cell::Cell::new(0));
    let t2 = taps.clone();
    let probe = boot(move || {
        circle()
            .fill(Color::WHITE)
            .on_tap(move || t2.set(t2.get() + 1))
            .frame(100.0, 100.0)
            .any()
    });
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.contains("enable_gesture") && l.contains("Tap")),
        "shape must enable the Tap gesture"
    );
    let node = node_id(&probe, "day.canvas", 0);
    // Center of the 100×100 frame is inside the inscribed circle → fires.
    probe.emit(node, Event::Tap(Point::new(50.0, 50.0)));
    flush_sync();
    assert_eq!(taps.get(), 1);
    // A corner is outside the circle → path-precise test rejects it.
    probe.emit(node, Event::Tap(Point::new(3.0, 3.0)));
    flush_sync();
    assert_eq!(taps.get(), 1, "corner tap must miss the circle");
}

#[test]
fn shape_fill_rebinds_reactively() {
    let on = Signal::new(false);
    let probe = boot(move || {
        circle()
            .fill(move || {
                if on.get() {
                    Color::hex(0x00ff_0000)
                } else {
                    Color::hex(0x0022_2222)
                }
            })
            .frame(60.0, 60.0)
            .any()
    });
    let node = probe.find_by_kind("day.canvas")[0].0;
    let red = |p: &MockProbe| {
        matches!(p.widget(node).ops.first(),
        Some(DrawOp::Fill(_, Paint::Solid(c))) if c.resolved().r > 0.5)
    };
    assert!(!red(&probe));
    batch(|| on.set(true));
    flush_sync();
    assert!(
        red(&probe),
        "fill color must re-record when its signal flips"
    );
}

#[test]
fn shape_fill_linear_records_gradient_paint() {
    let night = Signal::new(false);
    let probe = boot(move || {
        rectangle()
            .fill(move || {
                if night.get() {
                    LinearGradient::vertical(Color::hex(0x000e_1430), Color::hex(0x002c_3a66))
                } else {
                    LinearGradient::vertical(Color::hex(0x002e_6fb8), Color::hex(0x007f_b2e5))
                }
            })
            .frame(60.0, 60.0)
            .any()
    });
    let node = probe.find_by_kind("day.canvas")[0].0;
    let top_red = |p: &MockProbe| match p.widget(node).ops.first() {
        Some(DrawOp::Fill(_, Paint::Linear(g))) => {
            assert_eq!(g.start, UnitPoint::TOP);
            assert_eq!(g.end, UnitPoint::BOTTOM);
            assert_eq!(g.stops.len(), 2);
            g.stops[0].1.resolved().r
        }
        other => panic!("expected a gradient fill, got {other:?}"),
    };
    assert!(top_red(&probe) > 0.15, "day sky top stop");
    batch(|| night.set(true));
    flush_sync();
    assert!(
        top_red(&probe) < 0.1,
        "gradient must re-record when its signal flips"
    );

    // The packed encoding round-trips the gradient: kind 14 precedes its fill record and the
    // stops ride the texts channel.
    let ops = probe.widget(node).ops.clone();
    let (nums, texts) = day_spec::encode_ops(&ops);
    assert_eq!(nums[0], 14.0, "set-gradient record first");
    assert_eq!(nums[9], 0.0, "fill-rect record second");
    assert!(
        texts[0].split(' ').count() == 2 && texts[0].contains(','),
        "two stops on the texts channel: {:?}",
        texts[0]
    );
}

#[test]
fn focus_two_way_bool_binding() {
    let editing = Signal::new(false);
    let probe = boot(move || {
        text_field(Signal::new(String::new()))
            .focused(editing)
            .any()
    });
    let node = node_id(&probe, "day.text_field", 0);

    // Native gain writes the signal; the echo cell must swallow the resulting bind apply
    // (no `focus` duty op for a state the widget already has).
    let before = probe.log_len();
    probe.emit(node, Event::FocusChanged(true));
    flush_sync();
    assert!(editing.get_untracked(), "native gain writes the signal");
    assert!(
        !probe
            .log_since(before)
            .iter()
            .any(|l| l.starts_with("focus #")),
        "a native focus change must not re-drive the toolkit"
    );

    // A programmatic resign drives the duty.
    batch(|| editing.set(false));
    flush_sync();
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.ends_with(" false") && l.starts_with("focus #")),
        "programmatic resign drives the focus duty: {:?}",
        probe.log()
    );
}

#[test]
fn focus_group_moves_without_none_blip() {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Field {
        A,
        B,
    }
    let focus = Signal::new(None::<Field>);
    let blipped = Rc::new(std::cell::Cell::new(false));
    let b2 = blipped.clone();
    let probe = boot(move || {
        // Watch for an observable None between A and B.
        let seen_a = std::cell::Cell::new(false);
        watch(
            move || focus.get(),
            move |new, _| {
                if *new == Some(Field::A) {
                    seen_a.set(true);
                } else if new.is_none() && seen_a.get() {
                    b2.set(true);
                }
            },
        );
        column((
            text_field(Signal::new(String::new())).focused((focus, Field::A)),
            text_field(Signal::new(String::new())).focused((focus, Field::B)),
        ))
        .any()
    });
    let (a, b) = (
        node_id(&probe, "day.text_field", 0),
        node_id(&probe, "day.text_field", 1),
    );

    probe.emit(a, Event::FocusChanged(true));
    flush_sync();
    assert_eq!(focus.get_untracked(), Some(Field::A));

    // Focus moves natively: the loss for A and the gain for B arrive in the same drain; the
    // pump dispatches the gain first (docs/focus.md), so the group signal never reads None.
    day_core::enqueue_events([
        (a, Event::FocusChanged(false)),
        (b, Event::FocusChanged(true)),
    ]);
    flush_sync();
    assert_eq!(focus.get_untracked(), Some(Field::B));
    assert!(!blipped.get(), "group signal must not blip through None");

    // Losing focus to a non-Day target clears the signal.
    probe.emit(b, Event::FocusChanged(false));
    flush_sync();
    assert_eq!(focus.get_untracked(), None);
}

#[test]
fn focus_initial_some_requests_focus_on_mount() {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Field {
        Name,
    }
    let focus = Signal::new(Some(Field::Name));
    let probe = boot(move || {
        text_field(Signal::new(String::new()))
            .focused((focus, Field::Name))
            .any()
    });
    flush_sync();
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.starts_with("focus #") && l.ends_with(" true")),
        "a signal that already names the control requests focus at mount: {:?}",
        probe.log()
    );
}

#[test]
fn text_field_on_submit_fires() {
    let submitted = Signal::new(0i64);
    let probe = boot(move || {
        text_field(Signal::new(String::new()))
            .on_submit(move || submitted.update(|n| *n += 1))
            .any()
    });
    let node = node_id(&probe, "day.text_field", 0);
    probe.emit(node, Event::Submitted);
    flush_sync();
    assert_eq!(submitted.get_untracked(), 1);
}

#[test]
fn shape_fill_radial_records_gradient_paint() {
    let probe = boot(move || {
        circle()
            .fill(RadialGradient::centered(
                Color::hex(0x00ff_f2b0),
                Color::hex(0x003e_86c9),
            ))
            .frame(60.0, 60.0)
            .any()
    });
    let node = probe.find_by_kind("day.canvas")[0].0;
    let ops = probe.widget(node).ops.clone();
    match ops.first() {
        Some(DrawOp::Fill(_, Paint::Radial(g))) => {
            assert_eq!(g.center, UnitPoint::CENTER);
            assert_eq!(g.radius, 0.5);
            assert_eq!(g.stops.len(), 2);
        }
        other => panic!("expected a radial fill, got {other:?}"),
    }
    // Encoding: one kind-14 set-gradient record with the radial discriminant (slot f = 1),
    // center in a,b and radius in c, then the fill-shape record.
    let (nums, texts) = day_spec::encode_ops(&ops);
    assert_eq!(nums[0], 14.0, "set-gradient record first");
    assert_eq!(nums[6], 1.0, "radial type discriminant in slot f");
    assert_eq!((nums[1], nums[2]), (0.5, 0.5), "center unit point");
    assert_eq!(nums[3], 0.5, "unit radius");
    assert_eq!(nums[9], 3.0, "fill-ellipse record second");
    assert!(
        texts[0].split(' ').count() == 2,
        "two stops on the texts channel: {:?}",
        texts[0]
    );
}

#[test]
fn line_records_stroke_only_at_unit_points() {
    let probe = boot(|| {
        line((0.16, 0.72), (0.84, 0.72))
            .fill(Color::WHITE) // ignored: a line has no interior
            .stroke(Color::hex(0x00ff_ffff), 2.0)
            .frame(100.0, 100.0)
            .any()
    });
    let ops = &probe.find_by_kind("day.canvas")[0].1.ops;
    assert_eq!(ops.len(), 1, "stroke only, no fill: {ops:?}");
    // No stroke-half inset for open kinds: endpoints resolve exactly at the unit points.
    assert_eq!(
        ops[0],
        DrawOp::Stroke(
            Shape::Line(Point::new(16.0, 72.0), Point::new(84.0, 72.0)),
            day_spec::Paint::Solid(Color::hex(0x00ff_ffff).into()),
            day_spec::StrokeStyle::width(2.0)
        ),
        "{ops:?}"
    );
}

#[test]
fn polygon_resolves_unit_points_and_allows_overflow() {
    let probe = boot(|| {
        polygon([(0.5, 0.0), (1.0, 1.0), (0.44, 1.02), (0.0, 1.0)])
            .fill(Color::WHITE)
            .frame(50.0, 50.0)
            .any()
    });
    let ops = &probe.find_by_kind("day.canvas")[0].1.ops;
    match &ops[0] {
        DrawOp::Fill(Shape::Polygon(pts), _) => {
            assert_eq!(pts[0], Point::new(25.0, 0.0));
            // Unit points resolve unclamped, so 1.02 lands past the frame edge.
            assert_eq!(pts[2], Point::new(22.0, 51.0));
        }
        other => panic!("expected a polygon fill, got {other:?}"),
    }
}

#[test]
fn shape_at_places_fractional_subrect() {
    let probe = boot(|| {
        ellipse()
            .fill(Color::WHITE)
            .at(0.25, 0.25, 0.5, 0.5)
            .frame(100.0, 100.0)
            .any()
    });
    let ops = &probe.find_by_kind("day.canvas")[0].1.ops;
    assert_eq!(
        ops[0],
        DrawOp::Fill(
            Shape::Ellipse(Rect::new(25.0, 25.0, 50.0, 50.0)),
            Paint::Solid(Color::WHITE.into())
        ),
        "{ops:?}"
    );
}

#[test]
fn shape_group_flattens_to_one_canvas_leaf() {
    let probe = boot(|| {
        shape_group([
            rectangle().fill(Color::hex(0x0011_1111)),
            circle().fill(Color::hex(0x0022_2222)),
            line((0.0, 0.5), (1.0, 0.5)).stroke(Color::hex(0x0033_3333), 1.0),
        ])
        .frame(80.0, 80.0)
        .any()
    });
    let canvases = probe.find_by_kind("day.canvas");
    assert_eq!(canvases.len(), 1, "a group is ONE canvas leaf");
    let ops = &canvases[0].1.ops;
    // Ops record in child order.
    assert_matches!(ops[0], DrawOp::Fill(Shape::Rect(_), _), "{ops:?}");
    assert_matches!(ops[1], DrawOp::Fill(Shape::Ellipse(_), _), "{ops:?}");
    assert_matches!(ops[2], DrawOp::Stroke(Shape::Line(_, _), _, _), "{ops:?}");
}

#[test]
fn shape_group_reactive_fill_rerecords() {
    let on = Signal::new(false);
    let probe = boot(move || {
        shape_group([
            rectangle().fill(Color::hex(0x0000_0000)),
            circle().fill(move || {
                if on.get() {
                    Color::hex(0x00ff_0000)
                } else {
                    Color::hex(0x0022_2222)
                }
            }),
        ])
        .frame(60.0, 60.0)
        .any()
    });
    let node = probe.find_by_kind("day.canvas")[0].0;
    let red = |p: &MockProbe| {
        matches!(p.widget(node).ops.get(1),
        Some(DrawOp::Fill(_, Paint::Solid(c))) if c.resolved().r > 0.5)
    };
    assert!(!red(&probe));
    batch(|| on.set(true));
    flush_sync();
    assert!(
        red(&probe),
        "a child's reactive fill must re-record the group"
    );
}

#[test]
fn shape_group_fn_derives_children_from_size() {
    let probe = boot(|| {
        shape_group_fn(|size| {
            // A 10pt-wide bar expressed as a fraction of the laid-out width, only correct
            // if the closure receives the final size.
            let f = 10.0 / size.width.max(1.0);
            vec![rectangle().fill(Color::WHITE).at(0.0, 0.0, f, 1.0)]
        })
        .frame(200.0, 20.0)
        .any()
    });
    let ops = &probe.find_by_kind("day.canvas")[0].1.ops;
    match &ops[0] {
        DrawOp::Fill(Shape::Rect(r), _) => {
            assert!(
                (r.size.width - 10.0).abs() < 1e-9 && (r.size.height - 20.0).abs() < 1e-9,
                "geometry must derive from the laid-out 200×20 size, got {r:?}"
            );
        }
        other => panic!("expected a rect fill, got {other:?}"),
    }
}

#[test]
fn polygon_tap_is_path_precise() {
    let taps = std::rc::Rc::new(std::cell::Cell::new(0));
    let t2 = taps.clone();
    let probe = boot(move || {
        polygon([(0.5, 0.0), (1.0, 1.0), (0.0, 1.0)])
            .fill(Color::WHITE)
            .on_tap(move || t2.set(t2.get() + 1))
            .frame(100.0, 100.0)
            .any()
    });
    let node = node_id(&probe, "day.canvas", 0);
    // Centroid of the triangle → inside.
    probe.emit(node, Event::Tap(Point::new(50.0, 70.0)));
    flush_sync();
    assert_eq!(taps.get(), 1);
    // The top-left corner is outside the triangle.
    probe.emit(node, Event::Tap(Point::new(5.0, 5.0)));
    flush_sync();
    assert_eq!(taps.get(), 1, "corner tap must miss the triangle");
}

// ---------------------------------------------------------------------------
// File open / save (docs/files.md): the FileUrl type + the picker round-trip.
// ---------------------------------------------------------------------------

#[test]
fn file_url_local_path_and_name() {
    // A filesystem path (and file:// URL) resolves to a PathBuf; a content:// URI does not.
    let p = FileUrl::new("/tmp/notes.txt");
    assert_eq!(
        p.local_path(),
        Some(std::path::PathBuf::from("/tmp/notes.txt"))
    );
    assert_eq!(p.file_name().as_deref(), Some("notes.txt"));

    let f = FileUrl::new("file:///tmp/a/b.md");
    assert_eq!(
        f.local_path(),
        Some(std::path::PathBuf::from("/tmp/a/b.md"))
    );

    let c = FileUrl::new("content://com.android.providers/doc/42");
    assert_eq!(c.local_path(), None); // not directly readable
    assert!(c.read_to_string().is_err());
}

#[test]
fn open_file_reads_the_chosen_path() {
    // Write a real file, then drive open_file → respond with its path → the app reads it back.
    let dir = std::env::temp_dir();
    let path = dir.join(format!("day-open-test-{}.txt", std::process::id()));
    std::fs::write(&path, b"opened contents").unwrap();

    let out: Rc<RefCell<Option<String>>> = Rc::default();
    let o2 = out.clone();
    let probe = boot(move || {
        let o2 = o2.clone();
        button("open")
            .action(move || {
                let o2 = o2.clone();
                day_core::task(async move {
                    if let Some(file) = open_file().filter("Text", &["txt"]).await {
                        *o2.borrow_mut() = file.read_to_string().ok();
                    }
                });
            })
            .id(day_core::id!(open))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    let (req, spec) = day_core::pending_presentation().expect("open picker pending");
    assert_matches!(spec, day_spec::present::PresentSpec::OpenFile { .. });
    let _ = day_core::respond_presentation(
        req,
        PresentResult::Files(vec![path.to_string_lossy().into_owned()]),
    );
    flush_sync();
    assert_eq!(out.borrow().as_deref(), Some("opened contents"));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn open_files_reads_every_chosen_path() {
    // Drive open_files → respond with two paths → the app reads both back, in picker order.
    let dir = std::env::temp_dir();
    let a = dir.join(format!("day-open-many-a-{}.txt", std::process::id()));
    let b = dir.join(format!("day-open-many-b-{}.txt", std::process::id()));
    std::fs::write(&a, b"first").unwrap();
    std::fs::write(&b, b"second").unwrap();

    let out: Rc<RefCell<Vec<String>>> = Rc::default();
    let o2 = out.clone();
    let probe = boot(move || {
        let o2 = o2.clone();
        button("open")
            .action(move || {
                let o2 = o2.clone();
                day_core::task(async move {
                    let files = open_files().filter("Text", &["txt"]).await;
                    *o2.borrow_mut() = files
                        .iter()
                        .filter_map(|f| f.read_to_string().ok())
                        .collect();
                });
            })
            .id(day_core::id!(open_many))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    let (req, spec) = day_core::pending_presentation().expect("open picker pending");
    assert_matches!(
        spec,
        day_spec::present::PresentSpec::OpenFile { multiple: true, .. },
        "open_files asks for a multiple-selection picker: {spec:?}"
    );
    assert!(spec.multiple());
    let _ = day_core::respond_presentation(
        req,
        PresentResult::Files(vec![
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        ]),
    );
    flush_sync();
    assert_eq!(
        *out.borrow(),
        vec!["first".to_string(), "second".to_string()]
    );
    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&b);
}

#[test]
fn open_files_cancel_is_an_empty_list() {
    let out: Rc<RefCell<Option<usize>>> = Rc::default();
    let o2 = out.clone();
    let probe = boot(move || {
        let o2 = o2.clone();
        button("open")
            .action(move || {
                let o2 = o2.clone();
                day_core::task(async move {
                    *o2.borrow_mut() = Some(open_files().await.len());
                });
            })
            .id(day_core::id!(open_many_cancel))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    let (req, _) = day_core::pending_presentation().expect("open picker pending");
    let _ = day_core::respond_presentation(req, PresentResult::Dismissed);
    flush_sync();
    assert_eq!(
        *out.borrow(),
        Some(0),
        "a dismissed multi-pick resolves to no files"
    );
}

#[test]
fn open_folder_resolves_to_the_chosen_directory() {
    // Drive open_folder → respond with a directory → the app gets it as a local path.
    let dir = std::env::temp_dir().join(format!("day-open-folder-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let out: Rc<RefCell<Option<std::path::PathBuf>>> = Rc::default();
    let o2 = out.clone();
    let probe = boot(move || {
        let o2 = o2.clone();
        button("folder")
            .action(move || {
                let o2 = o2.clone();
                day_core::task(async move {
                    if let Some(folder) = open_folder().title("Add Folder").await {
                        *o2.borrow_mut() = folder.local_path();
                    }
                });
            })
            .id(day_core::id!(open_folder))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    let (req, spec) = day_core::pending_presentation().expect("folder picker pending");
    assert_matches!(spec, day_spec::present::PresentSpec::OpenFolder { .. });
    assert_eq!(spec.title(), "Add Folder");
    assert!(spec.filters().is_empty() && !spec.multiple());
    let _ = day_core::respond_presentation(
        req,
        PresentResult::Files(vec![dir.to_string_lossy().into_owned()]),
    );
    flush_sync();
    assert_eq!(out.borrow().as_deref(), Some(dir.as_path()));
    assert!(out.borrow().as_deref().is_some_and(std::path::Path::is_dir));
    let _ = std::fs::remove_dir(&dir);
}

// ---------------------------------------------------------------------------
// Tier A.1 composition-first primitives: zstack / overlay / modifier / ButtonBuilder / @Environment.
// ---------------------------------------------------------------------------

#[test]
fn zstack_sizes_to_union_and_centers() {
    // "aa" = 16x16, "bbbb" = 32x16 → the union is 32x16; children centered (default alignment).
    let probe = boot(|| zstack((label("aa"), label("bbbb"))).any());
    // The mock's window root is also a `day.container` (400x600); pick the z-stack's own panel.
    let stack = container_of_labels(&probe);
    assert_eq!(
        stack.frame.size,
        Size::new(32.0, 16.0),
        "z-stack sizes to the union of its children"
    );
    let labels = probe.find_by_kind("day.label");
    let aa = labels.iter().find(|(_, w)| w.text == "aa").unwrap();
    let bbbb = labels.iter().find(|(_, w)| w.text == "bbbb").unwrap();
    // Narrow child centered in the 32-wide union → x = 8; wide child fills it → x = 0.
    assert_eq!(aa.1.frame.origin.x, 8.0);
    assert_eq!(bbbb.1.frame.origin.x, 0.0);
    assert_eq!(aa.1.frame.origin.y, 0.0);
    assert_eq!(bbbb.1.frame.origin.y, 0.0);
}

#[test]
fn zstack_alignment_pins_to_corner() {
    let probe = boot(|| {
        zstack((label("aa"), label("bbbb")))
            .align(Alignment::TopTrailing)
            .any()
    });
    let labels = probe.find_by_kind("day.label");
    let aa = labels.iter().find(|(_, w)| w.text == "aa").unwrap();
    // "aa" (16 wide) pinned trailing in the 32-wide union → x = 16, top → y = 0.
    assert_eq!(aa.1.frame.origin.x, 16.0);
    assert_eq!(aa.1.frame.origin.y, 0.0);
}

#[test]
fn overlay_sizes_to_first_child() {
    // Content "aa" = 16x16; annotation "wwwwwwww" = 64x16. Sizing to the first child gives a
    // 16x16 frame (a union would be 64x16); the annotation does not grow the layout.
    let probe = boot(|| label("aa").overlay(label("wwwwwwww")).any());
    let overlay = container_of_labels(&probe);
    assert_eq!(
        overlay.frame.size,
        Size::new(16.0, 16.0),
        "overlay sizes to its content, not the annotation"
    );
    assert_eq!(
        probe.find_by_kind("day.label").len(),
        2,
        "both the content and the annotation are built"
    );
}

#[test]
fn modifier_closure_wraps_the_piece() {
    // A plain FnOnce(AnyPiece) -> AnyPiece is a Modifier (blanket impl): wrap the label in a surface.
    let probe =
        boot(|| label("m").modifier(|p: AnyPiece| p.background(Color::hex(0x0044_5566)).any()));
    assert_eq!(probe.find_by_kind("day.label")[0].1.text, "m");
    assert!(
        probe
            .find_by_kind("day.container")
            .iter()
            .any(|(_, w)| w.background == Some(Color::hex(0x0044_5566))),
        "the modifier wrapped the label in a colored surface"
    );
}

#[test]
fn a_tint_picks_a_readable_label_color() {
    use day_spec::props::ButtonStyleSpec as S;
    // The showcase palette, which is what this rule is judged on.
    assert_eq!(S::on_tint(Color::hex(0x002F_6FDE)), Color::WHITE, "sky");
    assert_eq!(S::on_tint(Color::hex(0x00C2_491D)), Color::WHITE, "rust");
    assert_eq!(S::on_tint(Color::hex(0x007C_5CD6)), Color::WHITE, "violet");
    // The one that a luminance-over-half test gets wrong: amber is 0.44, so that test calls it
    // dark and puts white on it at 2.2:1. Against black it is 9.7:1.
    assert_eq!(S::on_tint(Color::hex(0x00F0_A64C)), Color::BLACK, "amber");
    assert_eq!(S::on_tint(Color::WHITE), Color::BLACK);
    assert_eq!(S::on_tint(Color::BLACK), Color::WHITE);
    // Either choice must clear WCAG AA for large text (3:1) on every color above.
    for hex in [
        0x002F_6FDE,
        0x00C2_491D,
        0x007C_5CD6,
        0x00F0_A64C,
        0x003A_A76D,
    ] {
        let fill = Color::hex(hex);
        let lin = |c: f64| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let l = 0.2126 * lin(fill.r) + 0.7152 * lin(fill.g) + 0.0722 * lin(fill.b);
        let ratio = if S::on_tint(fill) == Color::BLACK {
            (l + 0.05) / 0.05
        } else {
            1.05 / (l + 0.05)
        };
        assert!(
            ratio >= 3.0,
            "{hex:#08x} contrast {ratio:.2}:1 is below 3:1"
        );
    }
}

/// The invariant: `button()` always realizes a native button leaf. A tint changes its color and
/// nothing else; it must never be composed into a container with a tap handler, which would
/// cost the platform's focus ring, its pressed rendering and its accessibility role.
#[test]
fn a_tinted_button_is_still_a_native_button() {
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
    let c2 = clicks.clone();
    let probe = boot(move || {
        button("Go")
            .action(move || c2.set(c2.get() + 1))
            .tint(Color::hex(0x002F_6FDE))
            .any()
    });
    let buttons = probe.find_by_kind("day.button");
    assert_eq!(buttons.len(), 1, "a native button leaf, not a composition");
    assert_eq!(buttons[0].1.text, "Go");
    // No stand-in surface: a container painted with the tint is exactly what this guarantees
    // against. (The root container the harness mounts into is expected and carries no fill.)
    assert!(
        probe
            .find_by_kind("day.container")
            .iter()
            .all(|(_, w)| w.background.is_none()),
        "no painted surface stands in for the button"
    );
    // And the label is the button's own, not a separate label piece inside a composition.
    assert!(
        probe.find_by_kind("day.label").is_empty(),
        "the title belongs to the native button"
    );
    // And it still fires as a button does.
    probe.emit(NodeId(buttons[0].1.node), Event::Pressed);
    flush_sync();
    assert_eq!(clicks.get(), 1);
}

/// A tint wins over `prominent`, and says so rather than silently dropping one of them.
#[test]
fn a_tint_overrides_prominent_and_stays_native() {
    let probe = boot(|| button("Go").prominent().tint(Color::hex(0x002F_6FDE)).any());
    assert_eq!(probe.find_by_kind("day.button").len(), 1);
}

#[test]
fn plain_decorated_button_keeps_native_activation_and_disabled_gate() {
    let enabled = Signal::new(true);
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = clicks.clone();
    let probe = boot(move || {
        button("Synthetic toolbar action")
            .icon(day_spec::VectorName::from_static("chevron_backward").symbol())
            .icon_only()
            .padding(4.0)
            .plain()
            .enabled(enabled)
            .action(move || count.set(count.get() + 1))
    });
    let buttons = probe.find_by_kind("day.button");
    day_core::with_tree(|_| assert!(day_core::has_tree()));
    assert_eq!(buttons.len(), 1);
    let node = NodeId(buttons[0].1.node);
    probe.emit(node, Event::Pressed);
    flush_sync();
    assert_eq!(clicks.get(), 1);
    enabled.set(false);
    flush_sync();
    probe.emit(node, Event::Pressed);
    flush_sync();
    assert_eq!(clicks.get(), 1);
}

#[test]
fn inspector_list_can_own_its_bounded_scroll_view() {
    let probe = boot(|| {
        inspector(Signal::new(true), label("Synthetic content"), || {
            list(items(|| (0..100).collect::<Vec<_>>(), |n| *n), |n| {
                label(move || n.get().to_string())
            })
            .row_height(RowHeight::Uniform(44.0))
            .grow(Dimension::Both)
        })
        .padding(4.0)
        .not_scrollable()
        .grow(Dimension::Both)
    });
    assert_eq!(probe.find_by_kind("day.list").len(), 1);
    assert!(
        probe.find_by_kind("day.scroll").is_empty(),
        "list must not sit in an unbounded outer scroller"
    );
}

#[test]
fn with_environment_provides_to_descendants_only() {
    #[derive(Clone)]
    struct Tint(u32);
    let probe = boot(|| {
        column((
            with_environment(Tint(7), || {
                piece_fn(|cx| {
                    let v = environment::<Tint>().map_or(0, |t| t.0);
                    label(format!("in={v}")).build(cx)
                })
            }),
            // A sibling outside the environment scope must not see the value.
            piece_fn(|cx| {
                let v = environment::<Tint>().map_or(99, |t| t.0);
                label(format!("out={v}")).build(cx)
            }),
        ))
        .any()
    });
    let texts: Vec<String> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(_, w)| w.text.clone())
        .collect();
    assert!(
        texts.contains(&"in=7".to_string()),
        "descendant reads the ambient value: {texts:?}"
    );
    assert!(
        texts.contains(&"out=99".to_string()),
        "sibling outside the scope reads None: {texts:?}"
    );
}

#[test]
fn save_file_writes_data_to_the_chosen_path() {
    // Drive save_file → respond with a destination path → the bytes land there.
    let dir = std::env::temp_dir();
    let dest = dir.join(format!("day-save-test-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&dest);

    let saved: Rc<RefCell<Option<String>>> = Rc::default();
    let s2 = saved.clone();
    let probe = boot(move || {
        let s2 = s2.clone();
        button("save")
            .action(move || {
                let s2 = s2.clone();
                day_core::task(async move {
                    let dest = save_file(b"written by day".to_vec())
                        .suggested_name("out.txt")
                        .await;
                    *s2.borrow_mut() = dest.and_then(|d| d.file_name());
                });
            })
            .id(day_core::id!(save))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    let (req, spec) = day_core::pending_presentation().expect("save picker pending");
    assert_eq!(spec.suggested_name(), "out.txt");
    assert!(
        !spec.src_path().is_empty(),
        "save spec stages a temp source file"
    );
    let _ = day_core::respond_presentation(
        req,
        PresentResult::Files(vec![dest.to_string_lossy().into_owned()]),
    );
    flush_sync();
    // The pieces layer copied the staged bytes to the chosen local destination.
    assert_eq!(std::fs::read(&dest).unwrap(), b"written by day");
    assert_eq!(
        saved.borrow().as_deref(),
        Some(dest.file_name().unwrap().to_str().unwrap())
    );
    let _ = std::fs::remove_file(&dest);
}

// ---------------------------------------------------------------------------
// Tweaks (docs/tweaks.md): the mount hook, the NativeRef lifecycle, and size invalidation.
// ---------------------------------------------------------------------------

#[test]
fn tweak_runs_once_at_mount_with_live_downcastable_handle() {
    use std::cell::Cell;
    use std::rc::Rc;
    let runs = Rc::new(Cell::new(0u32));
    let typed = Rc::new(Cell::new(false));
    let _probe = boot({
        let (runs, typed) = (runs.clone(), typed.clone());
        move || {
            label("Hello")
                .tweak(move |n| {
                    runs.set(runs.get() + 1);
                    // The native handle exists at hook time and downcasts to the compiled
                    // backend's concrete Handle type: the tweaks-door contract.
                    let ok = day_core::with_tree(|t| t.node_handle_any(n))
                        .is_some_and(|h| h.downcast::<MockHandle>().is_ok());
                    typed.set(ok);
                })
                .any()
        }
    });
    assert_eq!(runs.get(), 1, "tweak must run exactly once, at mount");
    assert!(
        typed.get(),
        "handle must be live and downcast to MockHandle"
    );
}

#[test]
fn native_ref_tracks_mount_and_clears_on_disposal() {
    let r = NativeRef::new();
    assert!(r.node().is_none(), "unmounted ref resolves to None");
    let probe = boot({
        let r = r.clone();
        move || {
            let show = Signal::new(true);
            column((
                button("toggle").action(move || show.update(|s| *s = !*s)),
                when(move || show.get(), {
                    let r = r.clone();
                    move || label("tweaked").native_ref(&r)
                }),
            ))
            .any()
        }
    });
    let first = r.node().expect("mounted ref resolves");
    let btn = node_id(&probe, "day.button", 0);
    probe.emit(btn, Event::Pressed); // when-arm disposed → scope cleanup clears the ref
    assert!(r.node().is_none(), "disposal must clear the ref");
    assert!(r.with(|_| ()).is_none());
    probe.emit(btn, Event::Pressed); // arm rebuilt → ref points at the new node
    let second = r.node().expect("re-mounted ref resolves");
    assert_ne!(first, second, "rebuild yields a fresh node");
}

#[test]
fn invalidate_size_remeasures_the_tweaked_path() {
    let r = NativeRef::new();
    let probe = boot({
        let r = r.clone();
        move || label("resize me").native_ref(&r).any()
    });
    probe.clear_log();
    assert_eq!(probe.measure_calls(), 0);
    r.with(day_core::invalidate_size).expect("live node");
    flush_sync(); // turn boundary → layout re-enters at the boundary above the dirty node
    assert!(
        probe.measure_calls() > 0,
        "invalidate_size must trigger a re-measure of the node's path"
    );
}

#[test]
fn custom_font_flows_to_the_toolkit() {
    // A bundled custom font (§18.4) reaches the toolkit as `FontSpec { style: Font::Custom }`,
    // with weight/italic riding the same spec; an unstyled label stays on Font::Body.
    let probe = boot(|| {
        column((
            label("scripted")
                .font(Font::Custom("Pacifico", 24.0))
                .italic(),
            label("plain"),
        ))
        .any()
    });
    let labels = probe.find_by_kind("day.label");
    let custom = labels[0].1.font.expect("label carries a font spec");
    assert_eq!(custom.style, Font::Custom("Pacifico", 24.0));
    assert!(custom.italic);
    assert_eq!(labels[1].1.font.map(|f| f.style), Some(Font::Body));
}

// ---------------------------------------------------------------------------
// Typed routes (docs/navigation.md): Route enums over nav/stack.
// ---------------------------------------------------------------------------

day_pieces::routes! {
    /// Top-level sections for the typed-route tests.
    enum Area { Home => "home", Drill => "drill" }
}

/// A data-carrying stack route: `Leg(n)` ↔ `"leg-n"`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Leg(u32);
impl Route for Leg {
    fn key(&self) -> String {
        format!("leg-{}", self.0)
    }
    fn from_key(key: &str) -> Option<Self> {
        key.strip_prefix("leg-")?.parse().ok().map(Leg)
    }
}

#[test]
fn typed_route_encoding_round_trips() {
    assert_eq!(Area::from_key("drill"), Some(Area::Drill));
    assert_eq!(Area::from_key("nope"), None);
    assert_eq!(Option::<Area>::from_key(""), Some(None));
    assert_eq!(Option::<Area>::from_key("home"), Some(Some(Area::Home)));
    assert_eq!(Leg(7).key(), "leg-7");
    assert_eq!(Leg::from_key("leg-7"), Some(Leg(7)));
    assert_eq!(Leg::from_key("leg-x"), None);
    // RoutePath builds the encoded wire string, params percent-escaped.
    let p = route(&Area::Drill).then(&Leg(7)).param("q", "a/b");
    assert_eq!(p.to_route(), "drill/leg-7?q=a%2Fb");
    assert_eq!(format!("{p}"), "drill/leg-7?q=a%2Fb");
}

#[test]
fn typed_routes_drive_selector_and_stack() {
    // A Signal<Option<Area>> sidebar over a Signal<Vec<Leg>> stack: the same wire-format
    // routes drive them, but the app-facing state and destinations are typed values.
    let section = Signal::new(None::<Area>);
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let probe = boot({
        let seen = seen.clone();
        move || {
            nav(section)
                .style(NavStyle::Sidebar)
                .title("Root")
                .item(Area::Home, "Home", || label("home-content"))
                .item(Area::Drill, "Drill", {
                    let seen = seen.clone();
                    move || {
                        let path = Signal::new(Vec::<Leg>::new());
                        let seen = seen.clone();
                        nav_stack(path, label("drill-root")).destination(move |leg: &Leg| {
                            seen.borrow_mut().push(format!(
                                "{}:{}",
                                leg.0,
                                route_param("hint").unwrap_or_default()
                            ));
                            label(format!("leg:{}", leg.0))
                        })
                    }
                })
                .any()
        }
    });

    // A typed absolute path descends into the lazily-mounted stack; the destination builder
    // received the parsed value (u32 payload), not a string to split.
    assert!(
        route(&Area::Drill)
            .then(&Leg(7))
            .param("hint", "x")
            .navigate()
    );
    flush_sync();
    assert_eq!(section.get_untracked(), Some(Area::Drill));
    assert_eq!(day_core::current_route().as_deref(), Some("drill/leg-7"));
    assert_eq!(seen.borrow().as_slice(), ["7:x".to_string()]);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "leg:7")
    );

    // A typed stack validates absolute segments: "drill/bogus" anchors the section but the
    // unparseable segment is refused, so the stack stays at its root.
    assert!(navigate("drill/bogus"));
    flush_sync();
    assert_eq!(day_core::current_route().as_deref(), Some("drill"));

    // Relative typed navigation and the string wire format address the same items.
    assert!(navigate_to(&Area::Home));
    flush_sync();
    assert_eq!(section.get_untracked(), Some(Area::Home));
    assert_eq!(day_core::current_route().as_deref(), Some("home"));
    assert!(navigate("drill"));
    flush_sync();
    assert_eq!(section.get_untracked(), Some(Area::Drill));
}

// ---------------------------------------------------------------------------
// Forms (docs/forms.md): form / section / labeled.
// ---------------------------------------------------------------------------

#[test]
fn form_aligns_labels_and_sections_carry_the_card_surface() {
    let on = Signal::new(true);
    let level = Signal::new(0.5f64);
    let name = Signal::new(String::new());
    let probe = boot(move || {
        form((
            section((
                labeled("Short", toggle(on).id(day_core::id!(t1))),
                labeled("A much longer label", slider(level).id(day_core::id!(s1))),
            ))
            .title("Sound"),
            section((labeled("Name", text_field(name).id(day_core::id!(f1))),)),
        ))
    });
    flush_sync();

    // Both sections realize as containers carrying the theme-adaptive card surface role.
    let cards: Vec<_> = probe
        .find_by_kind("day.container")
        .into_iter()
        .filter(|(_, w)| w.surface_role == Some(day_spec::SurfaceRole::SectionCard))
        .collect();
    assert_eq!(cards.len(), 2, "one card per section");
    assert!(cards.iter().all(|(_, w)| w.corner_radius > 0.0));

    // The label column is shared across the whole form: every label's right edge lines up,
    // and every control's left edge lines up, across sections as well as within one.
    let labels: Vec<_> = probe
        .find_by_kind("day.label")
        .into_iter()
        .filter(|(_, w)| ["Short", "A much longer label", "Name"].contains(&w.text.as_str()))
        .collect();
    assert_eq!(labels.len(), 3);
    let right_edges: Vec<i64> = labels
        .iter()
        .map(|(_, w)| (w.frame.origin.x + w.frame.size.width).round() as i64)
        .collect();
    assert!(
        right_edges.windows(2).all(|w| w[0] == w[1]),
        "label right edges align: {right_edges:?}"
    );

    let mut control_lefts = Vec::new();
    for kind in ["day.toggle", "day.slider", "day.text_field"] {
        for (_, w) in probe.find_by_kind(kind) {
            control_lefts.push(w.frame.origin.x.round() as i64);
        }
    }
    assert_eq!(control_lefts.len(), 3);
    assert!(
        control_lefts.windows(2).all(|w| w[0] == w[1]),
        "control left edges align: {control_lefts:?}"
    );
}

// ── Baseline alignment (docs/baseline.md) ──────────────────────────────────────────────────
// The mock's text sits 12pt below the top of a bare label and (box - 16)/2 + 12 below the top of
// a framed control, which is the same fact every real toolkit reports: a field insets its text.
// Centering the two boxes leaves those two text lines apart; these pin that they meet.

#[test]
fn labeled_rows_put_their_label_and_control_on_one_baseline() {
    let name = Signal::new(String::new());
    let probe = boot(move || {
        form((section((labeled(
            "Name",
            text_field(name).id(day_core::id!(f1)),
        ),)),))
    });
    flush_sync();

    let (_, lbl) = probe
        .find_by_kind("day.label")
        .into_iter()
        .find(|(_, w)| w.text == "Name")
        .expect("the label");
    let (_, field) = probe.find_by_kind("day.text_field")[0].clone();

    // Label: 16 tall, baseline 12 from its top. Field: 24 tall, baseline (24-16)/2 + 12 = 16.
    // So the label has to sit 4pt lower than the field for the text to line up.
    let label_baseline = lbl.frame.origin.y + 12.0;
    let field_baseline = field.frame.origin.y + (field.frame.size.height - 16.0) / 2.0 + 12.0;
    assert!(
        (label_baseline - field_baseline).abs() < 0.01,
        "label baseline {label_baseline} vs field baseline {field_baseline} \
         (label at y={}, field at y={})",
        lbl.frame.origin.y,
        field.frame.origin.y
    );
    assert!(
        lbl.frame.origin.y > field.frame.origin.y,
        "the shorter label drops to meet the framed field's inset text"
    );
}

#[test]
fn a_control_with_no_baseline_keeps_its_row_centered() {
    // A toggle has no text, so the mock reports no baseline for it and the row must fall back
    // to centering, the guarantee that makes baseline-by-default safe on every backend.
    let on = Signal::new(true);
    let probe = boot(move || {
        form((section((labeled(
            "Sound",
            toggle(on).id(day_core::id!(t1)),
        ),)),))
    });
    flush_sync();

    let (_, lbl) = probe
        .find_by_kind("day.label")
        .into_iter()
        .find(|(_, w)| w.text == "Sound")
        .expect("the label");
    let (_, tog) = probe.find_by_kind("day.toggle")[0].clone();
    let label_mid = lbl.frame.origin.y + lbl.frame.size.height / 2.0;
    let toggle_mid = tog.frame.origin.y + tog.frame.size.height / 2.0;
    assert!(
        (label_mid - toggle_mid).abs() < 0.01,
        "no baseline on either side ⇒ centered: label mid {label_mid}, toggle mid {toggle_mid}"
    );
}

#[test]
fn nested_rows_report_their_placed_text_baseline() {
    // Synthetic form: Android's slider is taller than its adjacent value label. The outer
    // form label must follow that label's placed baseline, including the row's alignment.
    for alignment in [
        VAlign::Top,
        VAlign::Center,
        VAlign::Bottom,
        VAlign::FirstBaseline,
    ] {
        let value = Signal::new(4.0);
        let probe = boot(move || {
            form((section((labeled(
                "Stay",
                row((slider(value).height(48.0).width(120.0), label("4 nights"))).align(alignment),
            ),)),))
        });
        flush_sync();
        let baseline = |text: &str| {
            probe
                .find_by_kind("day.label")
                .into_iter()
                .find(|(_, w)| w.text == text)
                .expect("synthetic label")
                .1
                .frame
                .origin
                .y
                + 12.0
        };
        assert!(
            (baseline("Stay") - baseline("4 nights")).abs() < 0.01,
            "nested {alignment:?} row must report the value label's actual baseline"
        );
    }
}

#[test]
fn decorated_children_keep_their_baseline() {
    // `.width(..)`, `.padding(..)` and friends wrap the piece in a layout-only node. If those
    // wrappers reported no baseline the row would silently center the very children the author
    // asked to align, and because a decorator is invisible at the call site (`.width(90)` on a
    // label still reads as "a label"), the failure looks like the feature not working.
    let name = Signal::new(String::new());
    let probe = boot(move || {
        row((
            label("Qty").width(90.0),
            text_field(name).width(70.0).id(day_core::id!(d_field)),
            label("items").padding(4.0),
        ))
        .align(VAlign::FirstBaseline)
        .any()
    });
    flush_sync();

    let by = |text: &str| {
        probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text == text)
            .map(|(_, w)| w.frame)
            .expect("label present")
    };
    let lead = by("Qty");
    let unit = by("items");
    let field = probe.find_by_kind("day.text_field")[0].1.frame;

    // All three carry the mock's 12pt ascent; the field's box adds its inset, and the
    // padded label starts 4pt into its wrapper; every one of those has to be accounted for.
    let lead_baseline = lead.origin.y + 12.0;
    let field_baseline = field.origin.y + (field.size.height - 16.0) / 2.0 + 12.0;
    let unit_baseline = unit.origin.y + 12.0;
    assert!(
        (lead_baseline - field_baseline).abs() < 0.01
            && (unit_baseline - field_baseline).abs() < 0.01,
        "decorated children share the row's baseline: lead {lead_baseline}, \
         field {field_baseline}, unit {unit_baseline}"
    );
}

#[test]
fn a_baseline_row_aligns_text_and_leaves_baseline_less_children_centered() {
    // The public opt-in: `row(..).align(VAlign::FirstBaseline)`. A label, a framed field whose
    // text is inset, and an image with no text at all.
    let name = Signal::new(String::new());
    let probe = boot(move || {
        row((
            label("Qty").id(day_core::id!(b_label)),
            text_field(name).id(day_core::id!(b_field)),
            image("icon".to_string()).id(day_core::id!(b_image)),
        ))
        .align(VAlign::FirstBaseline)
        .any()
    });
    flush_sync();

    let (_, lbl) = probe.find_by_kind("day.label")[0].clone();
    let (_, field) = probe.find_by_kind("day.text_field")[0].clone();
    let (_, img) = probe.find_by_kind("day.image")[0].clone();

    let label_baseline = lbl.frame.origin.y + 12.0;
    let field_baseline = field.frame.origin.y + (field.frame.size.height - 16.0) / 2.0 + 12.0;
    assert!(
        (label_baseline - field_baseline).abs() < 0.01,
        "row baselines meet: {label_baseline} vs {field_baseline}"
    );
    // The image reports no baseline, so it keeps the centered placement it always had.
    assert!(
        img.frame.origin.y >= 0.0 && img.frame.size.height > 0.0,
        "the baseline-less child is still placed"
    );
}

#[test]
fn scroll_target_signal_drives_offset() {
    // A 400x600 window; 40 rows of ~20+ tall labels overflow the viewport for sure.
    let jump: Signal<Option<ScrollTarget>> = Signal::new(None);
    let jump2 = jump;
    let probe = boot(move || {
        scroll(column(
            (0..100)
                .map(|i| {
                    label(format!("row {i}"))
                        .id(day_core::id!(mock_row, i))
                        .any()
                })
                .collect::<Vec<_>>(),
        ))
        .scroll_target(jump2)
        .any()
    });
    let scrolls = probe.find_by_kind("day.scroll");
    let content_h = scrolls[0].1.scroll_content.height;
    let viewport_h = scrolls[0].1.frame.size.height;
    assert!(content_h > viewport_h, "content overflows: {content_h}");

    jump.set(Some(ScrollTarget::Bottom));
    flush_sync();
    let w = &probe.find_by_kind("day.scroll")[0].1;
    assert_eq!(
        w.scroll_offset.y,
        content_h - viewport_h,
        "Bottom lands at content minus viewport"
    );
    assert_eq!(jump.get_untracked(), None, "signal resets after consuming");

    jump.set(Some(ScrollTarget::Top));
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.scroll")[0].1.scroll_offset.y,
        0.0,
        "Top returns to zero"
    );

    jump.set(Some(ScrollTarget::Offset(Point::new(0.0, 123.0))));
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.scroll")[0].1.scroll_offset.y,
        123.0,
        "Offset pins the viewport origin"
    );

    // Reveal-by-id: a row far below the fold scrolls its enclosing scroll.
    jump.set(Some(ScrollTarget::Id("mock_row:90".into())));
    flush_sync();
    let y = probe.find_by_kind("day.scroll")[0].1.scroll_offset.y;
    assert!(y > 123.0, "revealing row 90 scrolled further down: {y}");
}

#[test]
fn rtl_horizontal_scroll_mirrors_within_its_content() {
    use day_geometry::LayoutDirection;
    day_core::set_layout_direction(LayoutDirection::Rtl);
    let jump: Signal<Option<ScrollTarget>> = Signal::new(None);
    let probe = boot(move || {
        let cards: Vec<AnyPiece> = (0..8)
            .map(|_| rectangle().fill(Color::WHITE).frame(140.0, 88.0).any())
            .collect();
        scroll(row(cards).spacing(12.0))
            .horizontal()
            .scroll_target(jump)
            .any()
    });
    let strip = probe.find_by_kind("day.scroll")[0].1.clone();
    let content = strip.scroll_content.width;
    let viewport = strip.frame.size.width;
    assert_eq!(content, 8.0 * 140.0 + 7.0 * 12.0);
    assert!(
        viewport < content,
        "the strip overflows: {viewport} < {content}"
    );
    // The content is mirrored inside its own box, not around the viewport (which put the row
    // at x = 400 - 1204, out of the scroll range): the row starts at the content's origin,
    // and the first card sits at its right (leading) end.
    let row = probe.widget(day_mock::MockHandle(strip.children[0]));
    assert_eq!(row.frame, Rect::new(0.0, 0.0, content, 600.0));
    let cards = probe.find_by_kind("day.canvas");
    assert_eq!(cards.len(), 8);
    assert_eq!(
        cards[0].1.frame.origin.x,
        content - 140.0,
        "{:?}",
        cards[0].1.frame
    );
    assert_eq!(cards[7].1.frame.origin.x, 0.0, "{:?}", cards[7].1.frame);

    // It opens on that leading end, and leading and trailing follow the layout direction in
    // the same physical content space.
    assert_eq!(strip.scroll_offset.x, content - viewport);
    jump.set(Some(ScrollTarget::Trailing));
    flush_sync();
    assert_eq!(probe.find_by_kind("day.scroll")[0].1.scroll_offset.x, 0.0);
    jump.set(Some(ScrollTarget::Leading));
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.scroll")[0].1.scroll_offset.x,
        content - viewport
    );
    day_core::set_layout_direction(LayoutDirection::Ltr);
}

#[test]
fn picker_and_text_area_are_built_in() {
    // Both moved from satellite crates into core (2026-07): they realize as first-class
    // widgets on the mock backend, with probe-visible selection/text and no registry fallback.
    let choice = Signal::new(1usize);
    let draft = Signal::new(String::from("hi"));
    let choice2 = choice;
    let draft2 = draft;
    let probe = boot(move || {
        column((
            picker(choice2, [(0usize, "A"), (1, "B"), (2, "C")])
                .segmented()
                .id(day_core::id!(pk)),
            text_area(draft2)
                .placeholder("write…")
                .id(day_core::id!(ta)),
        ))
        .any()
    });

    let pk = probe.find_by_kind("day.picker");
    assert_eq!(pk.len(), 1, "picker realized as a native built-in");
    assert_eq!(pk[0].1.value, 1.0, "initial selection reached the widget");
    let ta = probe.find_by_kind("day.text_area");
    assert_eq!(ta.len(), 1, "text_area realized as a native built-in");
    assert_eq!(ta[0].1.text, "hi");

    // App → widget: writing the signals patches through to the mock widget.
    choice.set(2);
    draft.set("bye".into());
    flush_sync();
    assert_eq!(probe.find_by_kind("day.picker")[0].1.value, 2.0);
    assert_eq!(probe.find_by_kind("day.text_area")[0].1.text, "bye");

    // Widget → app: a native SelectionChanged / TextChanged flows back into the signals.
    let pk_id = node_id(&probe, "day.picker", 0);
    probe.emit(pk_id, Event::SelectionChanged(0));
    let ta_id = node_id(&probe, "day.text_area", 0);
    probe.emit(ta_id, Event::TextChanged("typed".into()));
    flush_sync();
    assert_eq!(choice.get_untracked(), 0);
    assert_eq!(draft.get_untracked(), "typed");
    let inspected = day_core::with_tree(|tree| {
        let node = tree.find_by_id("ta").unwrap();
        tree.node_probe(node).unwrap().text
    });
    assert_eq!(
        inspected, "typed",
        "native edits update the dayscript snapshot"
    );
    assert_eq!(
        probe.find_by_kind("day.text_area")[0].1.text,
        "bye",
        "native text is not written back to the widget (preserves caret/IME)"
    );
}

/// Cover (docs/cover.md): Some(route) presents + builds content, the native `FrameChanged`
/// report lays the content out at the reported size, `nav_back` dismisses, and the content is
/// disposed only after the backend reports the hide finished (`CoverHidden`).
#[test]
fn back_skips_hidden_tabs_and_dismisses_cover_before_underlying_stack() {
    let selected = Signal::new("one".to_string());
    let first = Signal::new(vec!["first-detail".to_string()]);
    let second = Signal::new(vec!["second-detail".to_string()]);
    let open = Signal::new(None::<String>);
    let inner = Signal::new(vec!["reader-detail".to_string()]);
    let _probe = boot(move || {
        zstack((
            nav(selected)
                .style(NavStyle::Tabs)
                .item("one", "One", move || nav_stack_root(first))
                .item("two", "Two", move || nav_stack_root(second)),
            cover(open, move |_: &String| nav_stack_root(inner)),
        ))
    });
    flush_sync();
    // The later-registered stack in the hidden tab must not consume Back.
    assert!(nav_back());
    flush_sync();
    assert_eq!(first.get_untracked(), [] as [std::string::String; 0]);
    assert_eq!(second.get_untracked(), vec!["second-detail"]);
    first.set(vec!["first-detail".into()]);
    open.set(Some("reader".into()));
    flush_sync();
    // A stack inside a cover still gets Back before its enclosing cover.
    assert!(nav_back());
    flush_sync();
    assert_eq!(inner.get_untracked(), [] as [std::string::String; 0]);
    assert!(open.get_untracked().is_some());
    assert_eq!(first.get_untracked(), vec!["first-detail"]);
    assert!(nav_back());
    flush_sync();
    assert!(open.get_untracked().is_none());
    assert_eq!(first.get_untracked(), vec!["first-detail"]);
    assert_eq!(second.get_untracked(), vec!["second-detail"]);
}

/// `Decorate::on_system_back` (docs/navigation.md "Handling the system Back"): a back reaches the
/// app's handler only after a presented cover closed and a pushed page popped, and passes
/// through to the default (nothing to pop) while the handler is disabled. Both rails take the
/// same order: Day's `nav_back()` and the platform's own back (`native_back`), which the mock
/// answers in Android's dispatcher order. The system back is armed exactly while the handler
/// is enabled, and released when it unmounts.
#[test]
fn system_back_handler_runs_after_covers_and_pushed_pages() {
    for native in [false, true] {
        let enabled = Signal::new(true);
        let mounted = Signal::new(true);
        let ran = Signal::new(0usize);
        let inner = Signal::new(0usize);
        let path = Signal::new(vec!["detail".to_string()]);
        let open = Signal::new(Some("sheet".to_string()));
        let probe = boot(move || {
            when(
                move || mounted.get(),
                move || {
                    zstack((
                        nav_stack_root(path),
                        cover(open, |_: &String| label("sheet")),
                        // The innermost of two handlers wins; the outer one is the fallback.
                        column((label("inner"),)).on_system_back(
                            move || enabled.get(),
                            move || inner.update(|n| *n += 1),
                        ),
                    ))
                    .on_system_back(true, move || ran.update(|n| *n += 1))
                },
            )
        });
        flush_sync();
        let cover = probe.find_by_kind("day.cover")[0].0;
        let cover_node = NodeId(probe.widget(cover).node);
        assert!(probe.system_back_armed());
        let back = || {
            let ok = if native {
                day_core::with_tree(|t| t.native_back())
            } else {
                nav_back()
            };
            flush_sync();
            ok
        };

        // 1. The cover closes first; the pushed page and the handlers are untouched.
        assert!(back());
        assert!(open.get_untracked().is_none(), "native={native}");
        assert_eq!(path.get_untracked(), vec!["detail"]);
        assert_eq!((ran.get_untracked(), inner.get_untracked()), (0, 0));
        probe.emit(cover_node, Event::CoverHidden);
        flush_sync();

        // 2. Then the pushed page pops.
        assert!(back());
        assert!(path.get_untracked().is_empty(), "native={native}");
        assert_eq!((ran.get_untracked(), inner.get_untracked()), (0, 0));

        // 3. Nothing left to pop: the innermost enabled handler takes it, every time.
        assert!(back());
        assert!(back());
        assert_eq!((ran.get_untracked(), inner.get_untracked()), (0, 2));

        // 4. The inner one disabled, the outer one takes it; the system back stays armed.
        enabled.set(false);
        flush_sync();
        assert!(probe.system_back_armed());
        assert!(back());
        assert_eq!((ran.get_untracked(), inner.get_untracked()), (1, 2));

        // 5. A new push still pops before any handler.
        path.set(vec!["again".into()]);
        flush_sync();
        assert!(back());
        assert_eq!(path.get_untracked(), [] as [std::string::String; 0]);
        assert_eq!((ran.get_untracked(), inner.get_untracked()), (1, 2));

        // 6. Unmounted, both handlers are gone: the back falls through to the default (leaving
        //    the app, which neither rail does by itself) and the system back is released.
        mounted.set(false);
        flush_sync();
        assert!(!probe.system_back_armed());
        assert!(!back());
        assert_eq!((ran.get_untracked(), inner.get_untracked()), (1, 2));

        // 7. Re-enabled while unmounted, nothing arms: a handler exists only while mounted.
        enabled.set(true);
        flush_sync();
        assert!(!probe.system_back_armed());
    }
}

/// A handler whose `enabled` turns false releases the system back at once, so Android's
/// predictive back shows its "leave the app" preview again; turning true re-arms it.
#[test]
fn system_back_arming_follows_enabled() {
    let enabled = Signal::new(false);
    let ran = Signal::new(0usize);
    let probe = boot(move || {
        label("page").on_system_back(move || enabled.get(), move || ran.update(|n| *n += 1))
    });
    flush_sync();
    assert!(!probe.system_back_armed());
    assert!(!nav_back(), "a disabled handler takes no back");
    assert!(!day_core::with_tree(|t| t.native_back()));
    enabled.set(true);
    flush_sync();
    assert!(probe.system_back_armed());
    assert!(day_core::with_tree(|t| t.native_back()));
    flush_sync();
    assert_eq!(ran.get_untracked(), 1);
    enabled.set(false);
    flush_sync();
    assert!(!probe.system_back_armed());
    assert_eq!(ran.get_untracked(), 1);
}

#[test]
fn queued_native_events_finish_the_current_handler_before_dispatch() {
    let order = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let first = order.clone();
    let second = order.clone();
    let probe = boot(move || {
        column((
            button("First fixture")
                .id(day_core::id!(first_fixture))
                .action(move || {
                    first.borrow_mut().push("start");
                    let node = day_core::with_tree(|t| t.find_by_id("second_fixture").unwrap());
                    day_core::enqueue_event(day_core::rnode_to_id(node), Event::Pressed);
                    first.borrow_mut().push("end");
                }),
            button("Second fixture")
                .id(day_core::id!(second_fixture))
                .action(move || {
                    second.borrow_mut().push("queued");
                }),
        ))
    });
    let node = day_core::with_tree(|t| t.find_by_id("first_fixture").unwrap());
    probe.emit(day_core::rnode_to_id(node), Event::Pressed);
    assert_eq!(*order.borrow(), ["start", "end", "queued"]);
}

#[test]
fn cover_removes_input_handlers_before_disposing_their_signals() {
    let open = Signal::new(None::<String>);
    let disposed = std::rc::Rc::new(std::cell::Cell::new(false));
    let observed = disposed.clone();
    let probe = boot(move || {
        let observed = observed.clone();
        cover(open, move |_: &String| {
            let observed = observed.clone();
            Scope::current().on_cleanup(move || {
                assert!(day_core::with_tree(|t| t
                    .find_by_id("closing_input")
                    .is_none()));
                observed.set(true);
            });
            text_field(Signal::new(String::new())).id(day_core::id!(closing_input))
        })
    });
    open.set(Some("fixture".into()));
    flush_sync();
    let cover = probe.find_by_kind("day.cover")[0].0;
    let id = NodeId(probe.widget(cover).node);
    open.set(None);
    flush_sync();
    assert!(
        !disposed.get(),
        "content survives the native dismissal animation"
    );
    probe.emit(id, Event::CoverHidden);
    flush_sync();
    assert!(disposed.get());
}

#[test]
fn cover_presents_lays_out_and_dismisses() {
    let probe = boot(|| {
        let open = Signal::new(None::<String>);
        zstack((
            label("home"),
            cover(open, |k: &String| label(format!("game-{k}")).any()),
        ))
        .any()
    });
    flush_sync();
    assert!(probe.find_by_kind("day.cover").len() == 1, "cover realized");

    // Present via the string-route adapter the cover registers.
    assert!(day_core::navigate("breakout"));
    flush_sync();
    assert!(
        probe
            .mutations()
            .iter()
            .any(|l| l.contains("cover present")),
        "present patch reached the backend: {:?}",
        probe.mutations()
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "game-breakout"),
        "content built under the cover"
    );
    assert_eq!(day_core::current_route().as_deref(), Some("breakout"));

    // The native surface reports its content size; the content lays out inside it.
    let cover_id = node_id(&probe, "day.cover", 0);
    probe.emit(cover_id, Event::FrameChanged(Size::new(400.0, 600.0)));
    flush_sync();
    let game = probe
        .find_by_kind("day.label")
        .into_iter()
        .find(|(_, w)| w.text == "game-breakout")
        .expect("game label");
    assert!(
        game.1.frame.size.width > 0.0,
        "content laid out after the size report (frame {:?})",
        game.1.frame
    );

    // nav_back writes None; the backend gets the dismiss patch; content survives the hide
    // transition and is disposed on the hidden report.
    assert!(day_core::nav_back());
    flush_sync();
    assert!(
        probe
            .mutations()
            .iter()
            .any(|l| l.contains("cover dismiss")),
        "dismiss patch reached the backend"
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "game-breakout"),
        "content stays mounted while the hide transition runs"
    );
    probe.emit(cover_id, Event::CoverHidden);
    flush_sync();
    assert!(
        !probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "game-breakout"),
        "content disposed after the hide finished"
    );
}

thread_local! {
    static STATUS_SETTING: std::cell::Cell<Option<Signal<bool>>> =
        const { std::cell::Cell::new(None) };
}

/// `status_bar_hidden` (docs/cover.md): the request is live only while its subtree is mounted,
/// follows a reactive source in place, and every change reaches the backend duty.
#[test]
fn status_bar_hidden_follows_mount_and_setting() {
    let probe = boot(|| {
        let open = Signal::new(None::<String>);
        let setting = Signal::new(true);
        STATUS_SETTING.with(|s| s.set(Some(setting)));
        zstack((
            label("home"),
            cover(open, move |_: &String| {
                label("reader")
                    .status_bar_hidden(move || setting.get())
                    .any()
            }),
        ))
        .any()
    });
    flush_sync();
    let setting = STATUS_SETTING
        .with(std::cell::Cell::get)
        .expect("setting published");
    let calls = |probe: &MockProbe| {
        probe
            .mutations()
            .iter()
            .filter(|l| l.starts_with("set_status_bar_hidden"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(
        !day_core::shield::status_bar_hidden(),
        "nothing mounted asks yet"
    );

    assert!(day_core::navigate("book"));
    flush_sync();
    assert!(
        day_core::shield::status_bar_hidden(),
        "the mounted reader hides the bar"
    );
    assert_eq!(
        calls(&probe).last().map(String::as_str),
        Some("set_status_bar_hidden true")
    );

    setting.set(false);
    flush_sync();
    assert!(
        !day_core::shield::status_bar_hidden(),
        "the setting turned it off in place"
    );
    assert_eq!(
        calls(&probe).last().map(String::as_str),
        Some("set_status_bar_hidden false")
    );

    setting.set(true);
    flush_sync();
    assert!(day_core::shield::status_bar_hidden());

    // Dismissed: the content unmounts after the hide transition, and the bar comes back.
    assert!(day_core::nav_back());
    flush_sync();
    let cover_id = node_id(&probe, "day.cover", 0);
    probe.emit(cover_id, Event::CoverHidden);
    flush_sync();
    assert!(
        !day_core::shield::status_bar_hidden(),
        "unmounting withdrew the request"
    );
    assert_eq!(
        calls(&probe).last().map(String::as_str),
        Some("set_status_bar_hidden false")
    );
}

// ── the superapp lifecycle: siblings must survive a cover cycle, and a second present must
//    work, including with adversarial `CoverHidden` orderings (double emit, late emit).

/// (rev, taps, open): the signals `cover_cycle_root` publishes for the test body.
type CycleSignals = (Signal<f64>, Signal<f64>, Signal<Option<String>>);

thread_local! {
    static CYCLE: std::cell::RefCell<Option<CycleSignals>> =
        const { std::cell::RefCell::new(None) };
}

fn cover_cycle_root() -> AnyPiece {
    // rev drives an `each` of "rows" (a catalog-list shape); taps counts row-button
    // presses; open drives the cover.
    let rev = Signal::new(0.0f64);
    let taps = Signal::new(0.0f64);
    let open = Signal::new(None::<String>);
    CYCLE.with(|c| *c.borrow_mut() = Some((rev, taps, open)));
    zstack((
        column((
            label(move || format!("taps {}", taps.get())),
            each(
                items(
                    move || {
                        let generation = rev.get() as i64;
                        vec![format!("row_a:{generation}"), format!("row_b:{generation}")]
                    },
                    |item: &String| item.clone(),
                ),
                move |slot| {
                    let name = slot.get();
                    button(name.clone())
                        .action(move || taps.set(taps.get_untracked() + 1.0))
                        .id(if let Some(key) = name.strip_prefix("row_a:") {
                            day_core::id!(row_a, key)
                        } else {
                            day_core::id!(row_b, name.strip_prefix("row_b:").unwrap())
                        })
                },
            ),
        ))
        .any(),
        cover(open, |k: &String| {
            // First-touch a lazily-allocated process-global signal from inside the
            // presentation scope, the day-lite regression: the global must be allocated
            // in the root scope, not inherit this cover's, or it dies on dismissal and
            // every later read panics (day-localization's locale signal was the observed case).
            let locale = day_localization::locale().get_untracked();
            label(format!("game-{k}@{locale}")).any()
        }),
    ))
    .any()
}

fn tap_count(probe: &MockProbe) -> String {
    probe
        .find_by_kind("day.label")
        .into_iter()
        .map(|(_, w)| w.text)
        .find(|t| t.starts_with("taps "))
        .unwrap_or_default()
}

fn tap_button(probe: &MockProbe, text: &str) {
    let found = probe
        .find_by_kind("day.button")
        .into_iter()
        .find(|(_, w)| w.text == text)
        .unwrap_or_else(|| panic!("button {text} not found"));
    probe.emit(NodeId(found.1.node), Event::Pressed);
    flush_sync();
}

#[test]
fn cover_cycle_keeps_siblings_alive_and_represents() {
    let probe = boot(cover_cycle_root);
    flush_sync();
    let (rev, _taps, open) = CYCLE.with(|c| *c.borrow()).expect("cycle state");

    // Rebuild the rows once before any cover (the install-confirm shape).
    rev.set(1.0);
    flush_sync();
    tap_button(&probe, "row_a:1");
    assert_eq!(tap_count(&probe), "taps 1", "pre-cover rows respond");

    // Present, size, dismiss, and finish the hide transition.
    open.set(Some("ttt".into()));
    flush_sync();
    let cover_id = node_id(&probe, "day.cover", 0);
    probe.emit(cover_id, Event::FrameChanged(Size::new(400.0, 600.0)));
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text.starts_with("game-ttt")),
        "cover content built"
    );
    open.set(None);
    flush_sync();
    probe.emit(cover_id, Event::CoverHidden);
    flush_sync();

    // 1) Siblings built before the cycle still respond.
    tap_button(&probe, "row_a:1");
    assert_eq!(
        tap_count(&probe),
        "taps 2",
        "pre-cycle sibling handler still fires after the cover cycle"
    );

    // 2) Rows rebuilt after the cycle respond.
    rev.set(2.0);
    flush_sync();
    tap_button(&probe, "row_b:2");
    assert_eq!(
        tap_count(&probe),
        "taps 3",
        "post-cycle rebuilt rows respond"
    );

    // 3) A second present builds fresh content.
    open.set(Some("todo".into()));
    flush_sync();
    probe.emit(cover_id, Event::FrameChanged(Size::new(400.0, 600.0)));
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text.starts_with("game-todo")),
        "second present builds content"
    );

    // 4) Adversarial orderings: a double `CoverHidden` after dismissal must be harmless…
    open.set(None);
    flush_sync();
    probe.emit(cover_id, Event::CoverHidden);
    probe.emit(cover_id, Event::CoverHidden);
    flush_sync();
    tap_button(&probe, "row_b:2");
    assert_eq!(
        tap_count(&probe),
        "taps 4",
        "double CoverHidden is harmless"
    );

    // …and a late `CoverHidden` from the previous dismissal, arriving after the next
    // present, must not dispose the new content.
    open.set(Some("wx".into()));
    flush_sync();
    open.set(None);
    flush_sync();
    open.set(Some("wx2".into()));
    flush_sync();
    probe.emit(cover_id, Event::CoverHidden); // belated, for the wx dismissal
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text.starts_with("game-wx2")),
        "late CoverHidden does not kill the re-presented content"
    );
}

// ── text_area attributes (editable / selectable / spell-check) + Toggle::enabled ─────────────

/// (editable, selectable, spellcheck) signals `text_area_attr_root` publishes for the test body.
type TaAttrs = (Signal<bool>, Signal<bool>, Signal<bool>);

thread_local! {
    static TA_ATTRS: std::cell::RefCell<Option<TaAttrs>> = const { std::cell::RefCell::new(None) };
}

fn text_area_attr_root() -> AnyPiece {
    let content = Signal::new("hello".to_string());
    let editable = Signal::new(true);
    let selectable = Signal::new(true);
    let spellcheck = Signal::new(true);
    TA_ATTRS.with(|c| *c.borrow_mut() = Some((editable, selectable, spellcheck)));
    text_area(content)
        .editable(editable)
        .selectable(selectable)
        .spellcheck(spellcheck)
        .id(day_core::id!(ta))
        .any()
}

fn textarea(probe: &MockProbe) -> day_mock::MockWidget {
    probe
        .find_by_kind("day.text_area")
        .into_iter()
        .next()
        .expect("a text_area")
        .1
}

#[test]
fn text_area_attributes_realize_and_patch_reactively() {
    let probe = boot(text_area_attr_root);
    flush_sync();
    // Defaults: all three attributes are on.
    let w = textarea(&probe);
    assert!(
        w.editable && w.selectable && w.spellcheck,
        "defaults all true"
    );

    let (editable, selectable, spellcheck) = TA_ATTRS.with(|c| *c.borrow()).expect("attr signals");

    // Flipping each reactive attribute patches the widget (one live update per change).
    editable.set(false);
    flush_sync();
    assert!(!textarea(&probe).editable, "editable patched off");

    selectable.set(false);
    flush_sync();
    assert!(!textarea(&probe).selectable, "selectable patched off");

    spellcheck.set(false);
    flush_sync();
    let w = textarea(&probe);
    assert!(
        !w.spellcheck && !w.editable && !w.selectable,
        "all off after toggling"
    );
}

#[test]
fn toggle_enabled_false_renders_disabled() {
    let probe = boot(|| {
        toggle(Signal::new(false))
            .enabled(false)
            .id(day_core::id!(t))
            .any()
    });
    flush_sync();
    let t = probe
        .find_by_kind("day.toggle")
        .into_iter()
        .next()
        .expect("a toggle")
        .1;
    assert!(
        !t.enabled,
        "Toggle::enabled(false) disables the native control"
    );
}

/// A toggle is a switch unless asked to draw as a check box (docs/toggle.md "Styles"), and the
/// check box reports and takes its state as the switch does.
#[test]
fn toggle_style_reaches_the_control() {
    let on = Signal::new(false);
    let probe = boot(move || {
        column((
            toggle(Signal::new(false)),
            toggle(on)
                .style(ToggleStyle::Checkbox)
                .id(day_core::id!(check)),
        ))
        .any()
    });
    flush_sync();
    let toggles = probe.find_by_kind("day.toggle");
    assert_eq!(toggles[0].1.toggle_style, ToggleStyle::Switch);
    assert_eq!(toggles[1].1.toggle_style, ToggleStyle::Checkbox);
    probe.emit(NodeId(toggles[1].1.node), Event::ToggleChanged(true));
    flush_sync();
    assert!(on.get_untracked(), "a check box writes its binding");
    on.set(false);
    flush_sync();
    assert!(!probe.widget(toggles[1].0).flag, "and follows it");
}

#[test]
fn selectable_modifier_marks_the_node_and_is_opt_in() {
    // `.selectable()` calls the backend's set_selectable exactly once, on the label's node.
    let probe = boot(|| label("copy me").selectable().id(day_core::id!(sel)).any());
    flush_sync();
    let sel_ops: Vec<String> = probe
        .log()
        .into_iter()
        .filter(|o| o.starts_with("set_selectable"))
        .collect();
    assert_eq!(sel_ops.len(), 1, "one set_selectable, got {sel_ops:?}");
    assert!(
        sel_ops[0].ends_with(" true"),
        "selectable = true: {sel_ops:?}"
    );

    // A plain label is not selectable; the modifier is strictly opt-in.
    let probe2 = boot(|| label("plain").id(day_core::id!(plain)).any());
    flush_sync();
    assert!(
        !probe2.log().iter().any(|o| o.starts_with("set_selectable")),
        "a plain label must not be selectable by default"
    );
}

// --- .restore() (docs/navigation.md) -------------------------------------------------------
// An in-memory NavStore standing in for `day::prefs::install_nav_store`, so these tests
// exercise the pieces' restore/persist wiring without touching the platform prefs facility.
// A test that doesn't call `.restore()` never consults the store, so a store left installed on a
// reused test thread can't affect another test.
#[derive(Clone, Default)]
struct MemStore(std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, String>>>);

impl day_core::NavStore for MemStore {
    fn load(&self, key: &str) -> Option<String> {
        self.0.borrow().get(key).cloned()
    }
    fn save(&self, key: &str, value: &str) {
        self.0
            .borrow_mut()
            .insert(key.to_string(), value.to_string());
    }
}

/// Install a fresh `MemStore` seeded with `pairs`, returning a handle to inspect it afterward.
fn install_store(pairs: &[(&str, &str)]) -> MemStore {
    let store = MemStore::default();
    for (k, v) in pairs {
        store
            .0
            .borrow_mut()
            .insert((*k).to_string(), (*v).to_string());
    }
    day_core::set_nav_store(std::rc::Rc::new(store.clone()));
    store
}

#[test]
fn nav_restore_reopens_last_tab_and_persists() {
    // A store already holding a last-selected tab: the nav reopens on it, and a later
    // selection is written back through the store.
    let store = install_store(&[("day.nav.tabs", "three")]);
    let sel = Signal::new("one".to_string());
    let probe = boot(move || {
        nav(sel)
            .style(NavStyle::Tabs)
            .restore("day.nav.tabs")
            .item("one", "One", || label("one-content"))
            .item("two", "Two", || label("two-content"))
            .item("three", "Three", || label("three-content"))
            .any()
    });
    flush_sync();
    assert_eq!(
        day_core::current_route().as_deref(),
        Some("three"),
        "restored"
    );
    // The row highlight and the page index are one fact in a chrome presentation: the bar
    // highlights row 2 and the host shows the page attached at 2. A restored key must not drift
    // them apart; the destinations build in row order precisely so that a suite (whose chrome
    // draws the rows and whose pages are indexed by attach order) can pair the two. Drift here
    // is a tab bar highlighting one destination while another one's page is on screen.
    assert_eq!(probe.find_by_kind("day.nav_menu")[0].1.value, 2.0);
    assert_eq!(probe.find_by_kind("day.nav")[0].1.selected_page, Some(2));

    // A later selection is persisted.
    assert!(navigate("two"));
    flush_sync();
    assert_eq!(
        store.0.borrow().get("day.nav.tabs").map(String::as_str),
        Some("two"),
        "selection persisted through the store"
    );
}

#[test]
fn nav_restore_ignores_stale_key() {
    // A saved key whose item no longer exists is ignored; the nav opens on the app default.
    install_store(&[("day.nav.tabs", "gone")]);
    let sel = Signal::new("one".to_string());
    let probe = boot(move || {
        nav(sel)
            .style(NavStyle::Tabs)
            .restore("day.nav.tabs")
            .item("one", "One", || label("one-content"))
            .item("two", "Two", || label("two-content"))
            .any()
    });
    flush_sync();
    assert_eq!(
        day_core::current_route().as_deref(),
        Some("one"),
        "app default kept"
    );
    assert_eq!(probe.find_by_kind("day.nav_menu")[0].1.value, 0.0);
}

#[test]
fn nav_stack_restore_reopens_saved_path_and_persists() {
    // A store holding a two-deep path: the stack rebuilds it at launch, and a pop is written back.
    let store = install_store(&[("day.nav.stack", "a/b")]);
    let path = Signal::new(Vec::<String>::new());
    let probe = boot(move || {
        nav_stack(path, label("home-content"))
            .destination(|key| label(format!("detail:{key}")))
            .restore("day.nav.stack")
            .any()
    });
    flush_sync();
    assert_eq!(
        day_core::current_route().as_deref(),
        Some("a/b"),
        "path restored"
    );
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 3);
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "detail:b")
    );

    // A back writes the shorter path back through the store.
    assert!(nav_back());
    flush_sync();
    assert_eq!(
        store.0.borrow().get("day.nav.stack").map(String::as_str),
        Some("a"),
        "shortened path persisted"
    );
}

#[test]
fn nav_stack_restore_round_trips_a_key_containing_a_slash() {
    // A `String` stack key that itself contains the path separator must survive persist→restore:
    // it is percent-encoded on the way out (like the rest of nav), not split into two segments.
    let store = install_store(&[]);
    let path = Signal::new(Vec::<String>::new());
    let probe = boot(move || {
        nav_stack(path, label("home"))
            .destination(|k| label(format!("d:{k}")))
            .restore("np.stack")
            .any()
    });
    flush_sync();
    // Push one key that contains '/'.
    batch(|| path.set(vec!["a/b".to_string()]));
    flush_sync();
    let saved = store.0.borrow().get("np.stack").cloned().unwrap();
    assert!(
        !saved.contains('/'),
        "the slash must be percent-encoded, got {saved:?}"
    );

    // A fresh launch restores the same single key: one pushed page, not two.
    let path2 = Signal::new(Vec::<String>::new());
    let probe2 = boot(move || {
        nav_stack(path2, label("home"))
            .destination(|k| label(format!("d:{k}")))
            .restore("np.stack")
            .any()
    });
    flush_sync();
    assert_eq!(
        path2.get_untracked(),
        vec!["a/b".to_string()],
        "one key restored"
    );
    assert_eq!(
        probe2.find_by_kind("day.nav_page").len(),
        2,
        "root + one pushed page (not split into two)"
    );
    let _ = probe;
}

#[test]
fn restore_yields_to_launch_deeplink() {
    // A launch deep link outranks restored state: the saved tab is ignored and the deep link wins.
    install_store(&[("day.nav.dl", "three")]);
    let sel = Signal::new("one".to_string());
    let probe = boot_with_env(Some(("DAY_DEEPLINK", "two")), move || {
        nav(sel)
            .style(NavStyle::Tabs)
            .restore("day.nav.dl")
            .item("one", "One", || label("one-content"))
            .item("two", "Two", || label("two-content"))
            .item("three", "Three", || label("three-content"))
            .any()
    });
    flush_sync();
    assert_eq!(
        day_core::current_route().as_deref(),
        Some("two"),
        "deep link wins"
    );
    assert_eq!(probe.find_by_kind("day.nav_menu")[0].1.value, 1.0);
}

// --- .local() and the sibling collision (docs/navigation.md) --------------------------------

#[test]
fn local_selector_stays_out_of_the_route() {
    // Two one-of-N surfaces at the same level: the second is `.local()`, so only the first
    // contributes to current_route() and `navigate` addresses the first. This is the fix for the
    // sibling collision the debug warning flags.
    let a = Signal::new("a1".to_string());
    let b = Signal::new("b1".to_string());
    let probe = boot(move || {
        column((
            nav(a)
                .style(NavStyle::Tabs)
                .item("a1", "A1", || label("a1"))
                .item("a2", "A2", || label("a2")),
            nav(b)
                .style(NavStyle::Tabs)
                .local()
                .item("b1", "B1", || label("b1"))
                .item("b2", "B2", || label("b2")),
        ))
        .any()
    });
    flush_sync();
    // Only the routed nav's key is in the route.
    assert_eq!(day_core::current_route().as_deref(), Some("a1"));
    // `navigate` addresses the routed one; the local one is untouched by it.
    assert!(navigate("a2"));
    flush_sync();
    assert_eq!(a.get_untracked(), "a2");
    assert_eq!(b.get_untracked(), "b1", "the .local() nav is not routable");
    let _ = probe;
}

#[test]
fn local_window_descendants_keep_their_native_history_out_of_app_links() {
    let primary_section = Signal::new("stack".to_string());
    let primary_path = Signal::new(vec!["first".to_string()]);
    let secondary_section = Signal::new("stack".to_string());
    let secondary_path = Signal::new(Vec::<String>::new());
    let primary = boot(move || {
        nav(primary_section)
            .style(NavStyle::Tabs)
            .item("stack", "Stack", move || {
                nav_stack(primary_path, label("primary root")).destination(|k| label(k.clone()))
            })
    });
    let second = day_core::open_window(win_options("fixture secondary", 410.0, 700.0), move || {
        nav(secondary_section)
            .local()
            .style(NavStyle::Tabs)
            .item("stack", "Stack", move || {
                nav_stack(
                    secondary_path,
                    button("Push secondary").action(move || {
                        secondary_path.update(|p| p.push("local".to_string()));
                    }),
                )
                .destination(|_| nav_link("Open app link", "stack/from-button"))
            })
    });
    flush_sync();
    let press = |text| {
        let button = primary
            .find_by_kind("day.button")
            .into_iter()
            .find(|(_, w)| w.text == text)
            .unwrap()
            .1;
        primary.emit(NodeId(button.node), Event::Pressed);
    };
    press("Push secondary");
    flush_sync();
    assert_eq!(secondary_path.get_untracked(), ["local"]);
    assert_eq!(current_route().as_deref(), Some("stack/first"));

    // An incoming app link replaces only the routed primary path, even when the
    // secondary is frontmost and can itself parse any string as a stack destination.
    second.focus();
    assert!(navigate("stack/linked"));
    flush_sync();
    assert_eq!(primary_path.get_untracked(), ["linked"]);
    assert_eq!(secondary_path.get_untracked(), ["local"]);

    press("Open app link");
    flush_sync();
    assert_eq!(primary_path.get_untracked(), ["from-button"]);
    assert_eq!(secondary_path.get_untracked(), ["local"]);

    let secondary_host = primary.find_by_kind("day.nav").last().unwrap().1.node;
    primary.emit(
        NodeId(secondary_host),
        Event::NavBack {
            already_popped: true,
        },
    );
    flush_sync();
    assert_eq!(secondary_path.get_untracked(), Vec::<String>::new());
    assert_eq!(current_route().as_deref(), Some("stack/from-button"));
    second.close();
    flush_sync();
    assert!(!second.is_open());
    assert_eq!(current_route().as_deref(), Some("stack/from-button"));
}

#[test]
fn two_routed_siblings_concatenate_into_the_route() {
    // Documents why `.local()` exists: two routed one-of-N surfaces at one level both feed
    // current_route(), so you get a concatenated `a1/b1`. (In a debug build this also emits the
    // sibling warning; behavior is unchanged either way.)
    let a = Signal::new("a1".to_string());
    let b = Signal::new("b1".to_string());
    let _probe = boot(move || {
        column((
            nav(a)
                .style(NavStyle::Tabs)
                .item("a1", "A1", || label("a1"))
                .item("a2", "A2", || label("a2")),
            nav(b)
                .style(NavStyle::Tabs)
                .item("b1", "B1", || label("b1"))
                .item("b2", "B2", || label("b2")),
        ))
        .any()
    });
    flush_sync();
    let route = day_core::current_route().unwrap_or_default();
    assert!(
        route.contains("a1") && route.contains("b1") && route.contains('/'),
        "both routed siblings concatenate, got {route:?}"
    );
}

// ---------------------------------------------------------------------------
// Secondary windows (docs/windows.md): the open/close/focus duties, the async
// (Pending) completion path, and the cover fallback tier.
// ---------------------------------------------------------------------------

fn win_options(title: &str, w: f64, h: f64) -> WindowOptions {
    WindowOptions {
        title: title.into(),
        size: Size::new(w, h),
        ..Default::default()
    }
}

#[test]
fn open_window_builds_and_lays_out_at_its_own_size() {
    let probe = boot(|| label("main").any());
    let handle = day_core::open_window(win_options("second", 300.0, 200.0), || {
        column((label("in window").id(day_core::id!(w2_label)),))
            .grow(Dimension::Both)
            .any()
    });
    flush_sync();

    assert!(handle.is_open());
    let wins = probe.windows();
    assert_eq!(wins.len(), 1);
    assert_eq!(wins[0].title, "second");
    assert_eq!(wins[0].kind, "normal");
    assert!(wins[0].open);
    assert!(
        probe.log().iter().any(|l| l.starts_with("open_window #")),
        "open_window duty not called: {:?}",
        probe.log()
    );
    // The window's content lays out at its size, not the primary's 400×600.
    assert!(
        probe
            .find_by_kind("day.container")
            .iter()
            .any(|(_, w)| w.frame.size == Size::new(300.0, 200.0)),
        "no container laid out at the window size"
    );
}

#[test]
fn cross_window_find_and_tap_by_id() {
    let clicks = day_reactive::Scope::root().enter(|| day_reactive::Signal::new(0i64));
    let probe = boot(move || label(move || format!("clicks {}", clicks.get())).any());
    day_core::open_window(win_options("second", 300.0, 200.0), move || {
        button("press")
            .action(move || clicks.set(clicks.get() + 1))
            .id(day_core::id!(w2_btn))
            .any()
    });
    flush_sync();

    // The one tree spans windows: the id resolves without any window scoping.
    assert!(day_core::with_tree(|t| t.find_by_id("w2_btn")).is_some());
    let btn = node_id(&probe, "day.button", 0);
    probe.emit(btn, Event::Pressed);
    flush_sync();
    let texts: Vec<String> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(_, w)| w.text.clone())
        .collect();
    assert!(
        texts.iter().any(|t| t == "clicks 1"),
        "primary-window label did not react to the secondary-window press: {texts:?}"
    );
}

#[test]
fn window_resize_relayouts_only_that_window() {
    let probe = boot(|| column((label("main"),)).grow(Dimension::Both).any());
    day_core::open_window(win_options("second", 300.0, 200.0), || {
        column((label("w2"),)).grow(Dimension::Both).any()
    });
    flush_sync();
    let node = probe.windows()[0].node;

    let mark = probe.log_len();
    probe.resize_window(node, Size::new(350.0, 250.0));
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.container")
            .iter()
            .any(|(_, w)| w.frame.size == Size::new(350.0, 250.0)),
        "window content did not relayout to the new size"
    );
    // The primary's content kept its 400×600 frame: no cross-window relayout ops.
    assert!(
        probe
            .find_by_kind("day.container")
            .iter()
            .any(|(_, w)| w.frame.size == Size::new(400.0, 600.0)),
        "primary content frame disturbed by a secondary resize"
    );
    let since = probe.log_since(mark);
    assert!(
        !since.iter().any(|l| l.contains("main")),
        "primary widgets were touched by a secondary-window resize: {since:?}"
    );
}

#[test]
fn programmatic_close_round_trips_and_tears_down() {
    let probe = boot(|| label("main").any());
    let closed = day_reactive::Scope::root().enter(|| day_reactive::Signal::new(false));
    let handle = day_core::open_window(win_options("second", 300.0, 200.0).key("second"), || {
        label("in window").id(day_core::id!(w2_label)).any()
    });
    handle.on_close(move || closed.set(true));
    flush_sync();
    assert!(day_core::with_tree(|t| t.find_by_id("w2_label")).is_some());

    handle.close();
    flush_sync();

    assert!(
        probe.log().iter().any(|l| l.starts_with("close_window #")),
        "close_window duty not called"
    );
    assert!(!handle.is_open());
    assert!(day_core::window_by_key("second").is_none());
    // Leak canary: the window's content is gone from the widget table and the tree.
    assert!(day_core::with_tree(|t| t.find_by_id("w2_label")).is_none());
    assert!(
        !probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "in window"),
        "window content leaked past close"
    );
    assert!(closed.get_untracked(), "on_close did not run");
    // Idempotent: a second close is a no-op.
    let mark = probe.log_len();
    handle.close();
    flush_sync();
    assert_eq!(probe.log_since(mark), Vec::<String>::new());
}

#[test]
fn native_close_tears_down_and_fires_on_close() {
    let probe = boot(|| label("main").any());
    let closed = day_reactive::Scope::root().enter(|| day_reactive::Signal::new(false));
    let handle = day_core::open_window(win_options("second", 300.0, 200.0), || {
        label("in window").id(day_core::id!(w2_label)).any()
    });
    handle.on_close(move || closed.set(true));
    flush_sync();

    // The title-bar path: the platform reports the close; day-core tears down on receipt.
    probe.close_window_natively(probe.windows()[0].node);
    flush_sync();
    assert!(!handle.is_open());
    assert!(day_core::with_tree(|t| t.find_by_id("w2_label")).is_none());
    assert!(closed.get_untracked(), "on_close did not run");
}

/// The close policy (docs/windows.md): the app's life is the life of its primary windows, and
/// a settings panel is not one of them. Closing the last primary quits even with a preferences
/// window still open, and the panel goes with it rather than stranding a windowless process.
///
/// Except on macOS, where the windowless state is the convention rather than a stranding:
/// `applicationShouldTerminateAfterLastWindowClosed` defaults to false, the menu bar stays live,
/// and a Settings window is independent of the documents; closing the last document there
/// leaves Settings open, so this asserts that it survives.
///
/// The initial window closes first here, and must be no different from any other window: it is
/// an ordinary registry record, so the app carries on while another primary is open.
#[test]
fn last_primary_close_quits_even_with_a_secondary_window_open() {
    let probe = boot(|| label("main").any());
    let initial = day_core::windows::initial_window().expect("initial window adopted at boot");
    let extra = day_core::open_window(win_options("Second", 800.0, 600.0), || {
        label("second body").any()
    });
    let prefs = day_core::open_window(
        win_options("Settings", 520.0, 640.0)
            .key("prefs")
            .kind(day_spec::WindowKind::Preferences),
        || label("prefs body").any(),
    );
    flush_sync();
    assert_eq!(
        day_core::windows::primary_window_count(),
        2,
        "the initial window counts like any other primary"
    );

    // The initial window goes first: the app must not end, because another primary is still open.
    let mark0 = probe.log_len();
    probe.close_window_natively(day_core::windows::window_node_id(&initial));
    flush_sync();
    assert!(!initial.is_open());
    assert!(
        !probe.log_since(mark0).iter().any(|l| l == "quit_app"),
        "closing the FIRST window ended the app while another primary was open"
    );
    assert_eq!(day_core::windows::primary_window_count(), 1);

    let mark = probe.log_len();
    probe.close_window_natively(day_core::windows::window_node_id(&extra));
    flush_sync();
    // …but that was the last primary, so the app ends and the settings panel closes with it,
    // everywhere the app does end. macOS keeps running, and keeps its Settings window.
    assert!(!extra.is_open());
    assert_eq!(
        prefs.is_open(),
        cfg!(target_os = "macos"),
        "a secondary window must go with the app, and must survive an app that stays up"
    );
    assert_eq!(day_core::windows::primary_window_count(), 0);
    let quit = probe.log_since(mark).iter().any(|l| l == "quit_app");
    // macOS keeps a windowless app alive (its menu bar stays live), so the policy
    // is platform-conditional and the assertion follows it.
    assert_eq!(
        quit,
        !cfg!(target_os = "macos"),
        "quit_app reached the toolkit"
    );
}

/// The other half: closing a secondary window never ends the app, however few windows remain.
#[test]
fn closing_a_secondary_window_never_quits() {
    let probe = boot(|| label("main").any());
    let prefs = day_core::open_window(
        win_options("Settings", 520.0, 640.0)
            .key("prefs")
            .kind(day_spec::WindowKind::Preferences),
        || label("prefs body").any(),
    );
    flush_sync();
    let mark = probe.log_len();
    probe.close_window_natively(day_core::windows::window_node_id(&prefs));
    flush_sync();
    assert!(!prefs.is_open());
    assert!(
        !probe.log_since(mark).iter().any(|l| l == "quit_app"),
        "closing a settings panel ended the app"
    );
}

#[test]
fn singleton_key_opens_once_and_refocuses() {
    let probe = boot(|| label("main").any());
    let first = day_core::open_window(
        win_options("Settings", 520.0, 640.0)
            .key("prefs")
            .kind(day_spec::WindowKind::Preferences),
        || label("prefs body").any(),
    );
    flush_sync();
    let mark = probe.log_len();
    let second = day_core::open_window(
        win_options("Settings", 520.0, 640.0)
            .key("prefs")
            .kind(day_spec::WindowKind::Preferences),
        || label("SHOULD NOT BUILD").any(),
    );
    flush_sync();

    assert_eq!(probe.windows().len(), 1, "singleton key opened twice");
    assert_eq!(probe.windows()[0].kind, "preferences");
    assert!(first.is_open() && second.is_open());
    assert!(
        probe
            .log_since(mark)
            .iter()
            .any(|l| l.starts_with("focus_window #")),
        "reopen did not focus the existing window"
    );
    assert!(
        !probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "SHOULD NOT BUILD"),
        "singleton reopen ran the builder"
    );
    assert!(probe.windows()[0].focused);
    assert!(day_core::focused_window().is_some());
}

#[test]
fn native_key_reopened_before_close_confirmation_builds_a_new_window() {
    // Synthetic fixture text; no shipped app UI.
    let probe = boot(|| label("fixture main").any());
    probe.set_defer_window_close(true);
    let first = day_core::open_window(win_options("fixture", 300.0, 200.0).key("fixture"), || {
        label("old content").any()
    });
    flush_sync();
    let old_node = day_core::windows::window_node_id(&first);
    first.close();
    flush_sync();
    assert!(first.is_open(), "the platform has not confirmed close yet");
    assert!(day_core::window_by_key("fixture").is_none());

    let replacement =
        day_core::open_window(win_options("fixture", 300.0, 200.0).key("fixture"), || {
            label("replacement content")
                .id(day_core::id!(replacement_label))
                .any()
        });
    let replacement_node = day_core::windows::window_node_id(&replacement);
    assert_ne!(old_node, replacement_node);
    replacement.focus();
    flush_sync();
    assert_eq!(
        day_core::windows::window_node_id(&day_core::window_by_key("fixture").unwrap()),
        replacement_node
    );
    assert!(
        probe
            .windows()
            .iter()
            .any(|w| w.node == replacement_node && w.focused)
    );

    // A late close confirmation must dispose only the old window and its content.
    probe.close_window_natively(old_node);
    flush_sync();
    assert!(!first.is_open());
    assert!(replacement.is_open());
    assert!(day_core::with_tree(|t| t.find_by_id("replacement_label")).is_some());
    assert_eq!(
        day_core::windows::window_node_id(&day_core::window_by_key("fixture").unwrap()),
        replacement_node
    );
}

#[test]
fn set_title_reaches_the_backend() {
    let probe = boot(|| label("main").any());
    let handle = day_core::open_window(win_options("before", 300.0, 200.0), || label("w2").any());
    flush_sync();
    handle.set_title("after");
    assert_eq!(probe.windows()[0].title, "after");
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.starts_with("set_window_title #") && l.contains("\"after\"")),
        "set_window_title duty not called"
    );
}

#[test]
fn preferences_fallback_adapts_to_width_without_changing_other_windows() {
    for (width, kind, sheet) in [
        (390.0, day_spec::WindowKind::Preferences, false),
        (1024.0, day_spec::WindowKind::Preferences, true),
        (1024.0, day_spec::WindowKind::Normal, false),
    ] {
        let probe = boot(|| label("fixture main"));
        probe.set_no_multi_window(true);
        day_core::set_size_class(day_spec::SizeClass::from_size(width, 900.0));
        probe.clear_log();
        let window = day_core::open_window(
            win_options("Fixture settings", 520.0, 640.0).kind(kind),
            || label("fixture modal content").grow(Dimension::Both).any(),
        );
        flush_sync();
        assert!(probe.log().iter().any(|entry| entry.contains("day.cover")
            && entry.contains(&format!("sheet={sheet} half=false"))));
        let node = NodeId(probe.find_by_kind("day.cover")[0].1.node);
        probe.emit(node, Event::FrameChanged(Size::new(width, 900.0)));
        flush_sync();
        let content = probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, widget)| widget.text == "fixture modal content")
            .unwrap()
            .1;
        assert_eq!(content.frame.size.width, if sheet { 640.0 } else { width });
        assert_eq!(content.frame.size.height, if sheet { 620.0 } else { 900.0 });
        window.close();
        probe.emit(node, Event::CoverHidden);
        flush_sync();
        assert!(!window.is_open());
    }
}

#[test]
fn fallback_presents_as_cover_and_close_dismisses() {
    let probe = boot(|| label("main").any());
    probe.set_no_multi_window(true);
    assert_eq!(
        day_core::capability(day_spec::Cap::MultiWindow),
        day_spec::Support::Unsupported
    );

    let handle = day_core::open_window(
        win_options("Settings", 520.0, 640.0)
            .key("prefs")
            .kind(day_spec::WindowKind::Preferences),
        || label("prefs body").id(day_core::id!(prefs_label)).any(),
    );
    flush_sync();

    // No native window: a cover presented in the primary instead.
    assert!(probe.windows().is_empty());
    let covers = probe.find_by_kind("day.cover");
    assert_eq!(covers.len(), 1, "no cover realized for the fallback tier");
    assert!(covers[0].1.flag, "cover not presented");
    assert!(
        probe.log().iter().any(|l| l.contains("cover present")),
        "no present patch: {:?}",
        probe.log()
    );
    // The native surface reports its size; the content lays out inside it.
    let cover_node = NodeId(covers[0].1.node);
    probe.emit(cover_node, Event::FrameChanged(Size::new(400.0, 600.0)));
    flush_sync();
    assert!(day_core::with_tree(|t| t.find_by_id("prefs_label")).is_some());
    // And laid out at the reported size; the primary root's PassThrough never descends
    // into a second child, so the fallback surface must drive its own layout entry (the
    // regression the first iOS run caught: content present but frameless).
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "prefs body" && w.frame.size.width > 0.0),
        "cover-fallback content not laid out"
    );
    // The singleton key still holds on this tier.
    assert!(day_core::window_by_key("prefs").is_some());

    handle.close();
    flush_sync();
    assert!(
        probe.log().iter().any(|l| l.ends_with("cover dismiss")),
        "close did not dismiss the cover"
    );
    // Content survives until the hide transition confirms…
    assert!(day_core::with_tree(|t| t.find_by_id("prefs_label")).is_some());
    probe.emit(cover_node, Event::CoverHidden);
    flush_sync();
    // …then everything goes.
    assert!(!handle.is_open());
    assert!(day_core::with_tree(|t| t.find_by_id("prefs_label")).is_none());
    assert!(day_core::window_by_key("prefs").is_none());
}

#[test]
fn cover_reopened_mid_dismiss_reverses_instead_of_going_blank() {
    let probe = boot(|| label("main").any());
    probe.set_no_multi_window(true);

    let open = || {
        day_core::open_window(
            win_options("Settings", 520.0, 640.0)
                .key("prefs")
                .kind(day_spec::WindowKind::Preferences),
            || label("prefs body").id(day_core::id!(prefs_label)).any(),
        )
    };
    let handle = open();
    flush_sync();
    let cover_node = NodeId(probe.find_by_kind("day.cover")[0].1.node);
    probe.emit(cover_node, Event::FrameChanged(Size::new(400.0, 600.0)));
    flush_sync();
    assert!(day_core::with_tree(|t| t.find_by_id("prefs_label")).is_some());

    // Close, then reopen before the hide transition confirms: the phone animates it, and a
    // walkthrough (or a user) reaches the Settings item again inside those milliseconds.
    handle.close();
    flush_sync();
    let reopened = open();
    flush_sync();

    // The same window, revived: no second cover, and its content is the content that was
    // already there.
    assert!(handle.is_open(), "the reopen abandoned the original window");
    assert_eq!(
        probe.find_by_kind("day.cover").len(),
        1,
        "a second cover was realized alongside the dismissing one"
    );
    assert!(
        probe
            .log()
            .iter()
            .rev()
            .take_while(|l| !l.ends_with("cover dismiss"))
            .any(|l| l.contains("cover present")),
        "the dismissal was not reversed: {:?}",
        probe.log()
    );

    // The belated confirmation of the cancelled dismissal must not dispose the live content.
    probe.emit(cover_node, Event::CoverHidden);
    flush_sync();
    assert!(reopened.is_open(), "the revived window closed anyway");
    assert!(
        day_core::with_tree(|t| t.find_by_id("prefs_label")).is_some(),
        "the belated CoverHidden tore the reopened window down"
    );

    // And it still closes like any other window afterwards.
    reopened.close();
    flush_sync();
    probe.emit(cover_node, Event::CoverHidden);
    flush_sync();
    assert!(!reopened.is_open());
    assert!(day_core::with_tree(|t| t.find_by_id("prefs_label")).is_none());
}

#[test]
fn pending_open_completes_and_builds() {
    let probe = boot(|| label("main").any());
    probe.set_pending_windows(true);
    let handle = day_core::open_window(win_options("Detail", 300.0, 200.0).key("detail"), || {
        label("detail body").id(day_core::id!(detail_label)).any()
    });
    flush_sync();

    // Parked: record exists, nothing built, no live window yet.
    assert!(handle.is_open());
    assert!(probe.windows().is_empty());
    assert!(day_core::with_tree(|t| t.find_by_id("detail_label")).is_none());

    // The native side finishes creation (the scene/activity/ability connecting).
    let node = day_core::windows::window_node_id(&handle);
    let raw = probe
        .complete_window(node, Size::new(300.0, 200.0))
        .expect("no pending open recorded");
    assert!(day_core::finish_window_open(
        node,
        raw,
        Size::new(300.0, 200.0)
    ));
    flush_sync();

    assert_eq!(probe.windows().len(), 1);
    assert!(day_core::with_tree(|t| t.find_by_id("detail_label")).is_some());
    // The parked title applied at completion.
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.starts_with("set_window_title #") && l.contains("\"Detail\"")),
        "parked title not applied at completion"
    );
}

#[test]
fn pending_close_before_completion_cancels() {
    let probe = boot(|| label("main").any());
    probe.set_pending_windows(true);
    let handle = day_core::open_window(win_options("Detail", 300.0, 200.0), || {
        label("detail body").id(day_core::id!(detail_label)).any()
    });
    flush_sync();
    handle.close();
    flush_sync();
    assert!(!handle.is_open());

    // The native side finishes anyway; completion must answer false so the backend
    // drops the window it just created.
    let node = day_core::windows::window_node_id(&handle);
    let raw = probe
        .complete_window(node, Size::new(300.0, 200.0))
        .expect("no pending open recorded");
    assert!(!day_core::finish_window_open(
        node,
        raw,
        Size::new(300.0, 200.0)
    ));
    flush_sync();
    assert!(day_core::with_tree(|t| t.find_by_id("detail_label")).is_none());
}

#[test]
fn register_preferences_injects_menu_item_and_dispatch_opens_singleton() {
    let probe = boot(|| label("main").any());
    // App menu installed before registration; the retained-model re-forward self-heals.
    app_menu(vec![sub_menu("File", vec![menu_item("Save").key("s")])]);
    day_core::register_preferences(|| label("prefs body").id(day_core::id!(prefs_label)).any());
    flush_sync();

    // The injection appended a live Preferences item to the File menu.
    let model = day_core::menu::app_menu_model();
    let found = {
        fn find_prefs(items: &[day_spec::MenuItem]) -> Option<u64> {
            items.iter().find_map(|it| match it {
                day_spec::MenuItem::Action { action, role, .. }
                    if *role == Some(day_spec::MenuRole::Preferences) =>
                {
                    Some(*action)
                }
                day_spec::MenuItem::Submenu { items, .. } => find_prefs(items),
                _ => None,
            })
        }
        find_prefs(&model)
    };
    let prefs_id = found.expect("no Preferences item injected");
    assert_ne!(prefs_id, 0, "injected item is inert");

    // Dispatching the action opens the singleton preferences window…
    day_core::dispatch_menu_action(prefs_id);
    flush_sync();
    assert_eq!(probe.windows().len(), 1);
    assert_eq!(probe.windows()[0].kind, "preferences");
    assert!(day_core::with_tree(|t| t.find_by_id("prefs_label")).is_some());
    // …and dispatching again focuses instead of duplicating.
    day_core::dispatch_menu_action(prefs_id);
    flush_sync();
    assert_eq!(probe.windows().len(), 1);
    assert!(
        probe.log().iter().any(|l| l.starts_with("focus_window #")),
        "second open did not focus"
    );
    // open_preferences() is the same path for a toolbar gear.
    assert!(day_core::open_preferences());
    assert_eq!(probe.windows().len(), 1);
}

/// Registering an About makes the role live in the stock Help menu and in an installed menu,
/// and dispatching it opens the singleton About window (docs/settings.md).
#[test]
fn register_about_wires_the_role_and_opens_singleton() {
    fn find_role(items: &[day_spec::MenuItem], role: day_spec::MenuRole) -> Option<u64> {
        items.iter().find_map(|it| match it {
            day_spec::MenuItem::Action {
                action, role: r, ..
            } if *r == Some(role) => Some(*action),
            day_spec::MenuItem::Submenu { items, .. } => find_role(items, role),
            _ => None,
        })
    }
    let probe = boot(|| label("main").any());
    app_menu(vec![sub_menu("File", vec![menu_item("Save").key("s")])]);
    day_core::register_about_window(
        day_spec::WindowOptions {
            title: "About".into(),
            ..Default::default()
        },
        || label("about body").id(day_core::id!(about_label)).any(),
    );
    day_core::register_check_for_updates(|| {});
    flush_sync();

    // The app's bar has no Help menu, so the stock one carries both commands, live.
    let bar = day_core::menu::standard_menu_bar_for(
        day_core::menu::MenuBarStyle::Gnome,
        day_core::menu::app_menu_model(),
    );
    let about_id = find_role(&bar, day_spec::MenuRole::About).expect("no About in the stock bar");
    assert_eq!(about_id, day_core::about_action_id());
    assert_ne!(about_id, 0, "About role is inert");
    let updates_id = find_role(&bar, day_spec::MenuRole::CheckForUpdates)
        .expect("no Check for Updates in the stock bar");
    assert_eq!(updates_id, day_core::check_for_updates_action_id());

    // An app-owned Help menu takes the injected items instead.
    app_menu(vec![sub_menu("Help", vec![menu_item("Guide")])]);
    flush_sync();
    let model = day_core::menu::app_menu_model();
    assert_eq!(find_role(&model, day_spec::MenuRole::About), Some(about_id));
    assert_eq!(
        find_role(&model, day_spec::MenuRole::CheckForUpdates),
        Some(updates_id)
    );

    // Dispatching opens the About window once; reopening focuses.
    day_core::dispatch_menu_action(about_id);
    flush_sync();
    assert_eq!(probe.windows().len(), 1);
    assert_eq!(probe.windows()[0].kind, "about");
    assert!(day_core::with_tree(|t| t.find_by_id("about_label")).is_some());
    day_core::dispatch_menu_action(about_id);
    flush_sync();
    assert_eq!(probe.windows().len(), 1);
    assert!(day_core::open_about());
}

/// A page change that leaves the bar looking the same installs nothing (docs/toolbars.md).
///
/// Swapping the page withdraws the old page's commands and contributes the new page's, each with
/// fresh closures. Handing each step to the toolkit rebuilt the bar twice, through a bar without
/// the page's commands, and a rebuild takes the search field's focus with it. The recompose now
/// waits for the turn to settle, and items dispatch through stable slot ids, so the settled bar
/// equals the installed one and the new page's closures are reached through the ids the toolkit
/// already holds.
#[test]
fn toolbar_page_change_with_same_commands_installs_nothing() {
    let section = Signal::new(Some("alpha".to_string()));
    let pressed = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = pressed.clone();
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .items(nav_items(
                move || vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()],
                |r: &String| item(r.clone(), r.clone()),
            ))
            .destination(move |s: &Option<String>| {
                let page = s.clone().unwrap_or_default();
                let log = log.clone();
                // gamma has one more command: a real change of shape.
                let extra = page == "gamma";
                label(page.clone()).toolbar(move || {
                    let (log, page) = (log.clone(), page.clone());
                    let mut items = vec![
                        toolbar_button(day_core::id!(share), "Share")
                            .action(move || log.borrow_mut().push(page.clone())),
                    ];
                    if extra {
                        items.push(toolbar_button(day_core::id!(more), "More"));
                    }
                    items
                })
            })
            .any()
    });
    let edits = || probe.toolbar_edits().len();
    let share = || {
        day_core::toolbar::toolbar_model()
            .into_iter()
            .find(|i| i.id == "share")
            .expect("the page's share command")
            .action
    };
    let before = edits();
    let id = share();

    batch(|| section.set(Some("beta".into())));
    flush_sync();
    assert_eq!(edits(), before, "same commands on the next page: no edit");
    assert_eq!(share(), id, "the toolkit's id for the item is stable");
    day_core::dispatch_menu_action(id);
    flush_sync();
    assert_eq!(
        *pressed.borrow(),
        vec!["beta".to_string()],
        "the id the toolkit holds reaches the new page's closure"
    );

    batch(|| section.set(Some("gamma".into())));
    flush_sync();
    assert_eq!(
        edits(),
        before + 1,
        "a real change is one edit, not one per step"
    );
    let last = probe.toolbar_edits().last().cloned().unwrap();
    assert_matches!(last.as_slice(), [day_spec::ToolbarOp::Insert { item, .. }] if item.id == "more",
        "the edit inserts the new item and touches nothing else: {last:?}");
    assert_eq!(share(), id, "the surviving item keeps its id");
    assert_eq!(
        probe.toolbar_items(),
        day_core::toolbar::toolbar_model(),
        "the backend's bar is Day's model"
    );
}

/// An edit the toolkit did not apply is not taken as delivered (docs/toolbars.md): the next
/// change brings the toolkit's bar all the way to Day's model, not just the latest step.
#[test]
fn toolbar_edit_the_toolkit_declined_is_sent_again() {
    let extra = Signal::new(false);
    let title = Signal::new("Share".to_string());
    let probe = boot(move || {
        label("main").toolbar(move || {
            let mut items = vec![toolbar_button(day_core::id!(share), title.get())];
            if extra.get() {
                items.push(toolbar_button(day_core::id!(more), "More"));
            }
            items
        })
    });
    probe.set_decline_toolbar_edits(true);
    batch(|| extra.set(true));
    flush_sync();
    assert!(
        probe.toolbar_items().iter().all(|i| i.id != "more"),
        "the declined edit did not land"
    );
    assert!(
        day_core::toolbar::toolbar_model()
            .iter()
            .any(|i| i.id == "more"),
        "Day's model still carries it, for dayscript to reach"
    );
    probe.set_decline_toolbar_edits(false);
    batch(|| title.set("Send".into()));
    flush_sync();
    assert_eq!(
        probe.toolbar_items(),
        day_core::toolbar::toolbar_model(),
        "the next edit carries what the toolkit was missing"
    );
}

/// An item whose value or words change is patched, never replaced (docs/toolbars.md).
#[test]
fn toolbar_edit_replaces_only_what_changed() {
    let title = Signal::new("Share".to_string());
    let on = Signal::new(false);
    let probe = boot(move || {
        label("main").toolbar(move || {
            vec![
                toolbar_button(day_core::id!(share), title.get()),
                toolbar_toggle(day_core::id!(grid), "Grid", on),
                toolbar_separator(day_core::id!(sep)),
                toolbar_button(day_core::id!(print), "Print"),
            ]
        })
    });
    let edits = probe.toolbar_edits().len();

    batch(|| on.set(true));
    flush_sync();
    assert_eq!(
        probe.toolbar_edits().len(),
        edits,
        "a value is a patch, not an edit"
    );
    assert!(
        probe
            .toolbar_patches()
            .contains(&day_spec::ToolbarPatch::On {
                item: "grid".into(),
                on: true
            })
    );

    // New words are a value too: patched on the live item, which keeps its widget.
    batch(|| title.set("Send".into()));
    flush_sync();
    assert_eq!(
        probe.toolbar_edits().len(),
        edits,
        "a relabel is a patch, not an edit"
    );
    assert!(
        probe
            .toolbar_patches()
            .contains(&day_spec::ToolbarPatch::Label {
                item: "share".into(),
                label: "Send".into(),
                tooltip: None,
            }),
        "{:?}",
        probe.toolbar_patches()
    );
    assert_eq!(probe.toolbar_items(), day_core::toolbar::toolbar_model());
}

/// A search asked for in the toolbar goes on the navigation surface where the bar cannot hold a
/// field (`Cap::ToolbarSearch`, docs/search.md): a phone's bar is a row of actions, and a field it
/// cannot draw would not be drawn at all.
#[test]
fn toolbar_search_falls_back_inline_where_the_bar_holds_no_field() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_no_toolbar_search(true);
    let query = Signal::new(String::new());
    let q = query;
    day_core::launch_with(mock, WindowOptions::default(), move || {
        nav(Signal::new(Option::<String>::None))
            .style(NavStyle::Sidebar)
            .searchable(Search::new(q).placement(day_spec::props::SearchPlacement::Toolbar))
            .items(nav_items(
                || vec!["alpha".to_string()],
                |r: &String| item(r.clone(), r.clone()),
            ))
            .destination(|_: &Option<String>| label("detail"))
            .any()
    });
    assert!(
        day_core::toolbar::toolbar_model()
            .iter()
            .all(|i| i.id != "day::search"),
        "no search item rides a bar that cannot draw it"
    );
    // The field is inline: its edits arrive against the host.
    let host = node_id(&probe, "day.nav", 0);
    probe.emit(host, Event::SearchChanged("al".into()));
    flush_sync();
    assert_eq!(query.get_untracked(), "al");
    // The reserved id still names the field: day-core resolves it to this host, which is how a
    // dayscript `toolbar: { item: day::search, text }` types the same query on a phone.
    let resolved = day_core::inline_search_host().expect("the inline host answers for day::search");
    assert_eq!(day_core::rnode_to_id(resolved), host);
    day_core::enqueue_event(host, Event::SearchChanged("alp".into()));
    flush_sync();
    assert_eq!(query.get_untracked(), "alp");
}

/// A toolbar search field typed into keeps what it shows in Day's model, so a re-install
/// cannot seed it with stale text.
///
/// Typing a letter that moves the nav selection swaps the page's commands, which re-installs the
/// window bar. The model used to hold only what Day last pushed, so the rebuilt field came back
/// empty while the list stayed filtered, and clearing it afterwards reported nothing new: the
/// field already held the stale seed. The model now mirrors every value the field reports.
#[test]
fn toolbar_search_text_survives_a_page_change() {
    use day_spec::ToolbarValue;
    let section = Signal::new(Some("alpha".to_string()));
    let query = Signal::new(String::new());
    let rows = ["alpha".to_string(), "beta".to_string()];
    let q_r = query;
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .searchable(Search::new(q_r).placement(day_spec::props::SearchPlacement::Toolbar))
            .items(nav_items(
                move || {
                    let q = q_r.get().to_lowercase();
                    rows.iter()
                        .filter(|r| q.is_empty() || r.contains(&q))
                        .cloned()
                        .collect::<Vec<_>>()
                },
                |r: &String| item(r.clone(), r.clone()),
            ))
            // Pages with different commands: moving between them changes the bar's shape.
            .destination(|s: &Option<String>| match s.as_deref() {
                Some("beta") => label("beta").toolbar(|| {
                    vec![
                        toolbar_button(day_core::id!(one), "One"),
                        toolbar_button(day_core::id!(two), "Two"),
                    ]
                }),
                _ => label("alpha").toolbar(|| vec![toolbar_button(day_core::id!(one), "One")]),
            })
            .any()
    });
    let search = || {
        day_core::toolbar::toolbar_model()
            .into_iter()
            .find(|i| matches!(i.kind, day_spec::ToolbarItemKind::Search { .. }))
            .expect("a toolbar search item")
    };
    let text = || match search().kind {
        day_spec::ToolbarItemKind::Search { text, .. } => text,
        _ => unreachable!(),
    };

    day_core::toolbar::dispatch_toolbar_value(search().action, &ToolbarValue::Text("b".into()));
    flush_sync();
    assert_eq!(query.get_untracked(), "b");
    assert_eq!(text(), "b", "the model mirrors what the field reported");

    // The selection follows the filter onto a page with other commands: the bar re-installs.
    let edits = probe.toolbar_edits().len();
    batch(|| section.set(Some("beta".into())));
    flush_sync();
    assert_eq!(
        probe.toolbar_edits().len(),
        edits + 1,
        "the swap is one edit, not one per withdrawn and added contribution"
    );
    let last = probe.toolbar_edits().last().cloned().unwrap();
    assert!(
        last.iter().all(|op| match op {
            day_spec::ToolbarOp::Remove { id } => id != "day::search",
            day_spec::ToolbarOp::Insert { item, .. } => item.id != "day::search",
        }),
        "the search field being typed into is never removed or re-inserted: {last:?}"
    );
    assert!(
        day_core::toolbar::toolbar_model()
            .iter()
            .any(|i| i.id == "two"),
        "the page's commands changed"
    );
    assert_eq!(
        text(),
        "b",
        "a re-install seeds the field with the text it shows"
    );

    day_core::toolbar::dispatch_toolbar_value(search().action, &ToolbarValue::Text("be".into()));
    flush_sync();
    assert_eq!(
        query.get_untracked(),
        "be",
        "the re-installed field still dispatches"
    );

    // Clearing reaches the app however the field was last seeded.
    day_core::toolbar::dispatch_toolbar_value(search().action, &ToolbarValue::Text(String::new()));
    flush_sync();
    assert_eq!(
        query.get_untracked(),
        "",
        "clearing the field clears the query"
    );
    assert_eq!(text(), "");
}

/// A `nav_stack` page's own search field (docs/search.md, "Page search"): the `day::search`
/// item on that page's chrome, there while the page shows, bound both ways to the app's query,
/// and submitted with the field's Return key.
#[test]
fn page_search_rides_its_page_and_submits() {
    use day_spec::ToolbarValue;
    let path = Signal::new(Vec::<String>::new());
    let query = Signal::new(String::new());
    let submitted = Signal::new(Vec::<String>::new());
    let _probe = boot(move || {
        nav_stack(
            path,
            label("results").searchable(
                Search::new(query)
                    .prompt("Find books")
                    .on_submit(move |text| submitted.update(|s| s.push(text.to_string()))),
            ),
        )
        .destination(|key: &String| label(key.clone()))
    });
    let search = || {
        day_core::toolbar::toolbar_model()
            .into_iter()
            .find(|i| i.id == "day::search")
    };
    let text = || match search().map(|i| i.kind) {
        Some(day_spec::ToolbarItemKind::Search { text, .. }) => text,
        _ => panic!("no search field"),
    };
    let field = search().expect("the root page shows its search field");
    assert_eq!(field.label, "Find books");

    day_core::toolbar::dispatch_toolbar_value(field.action, &ToolbarValue::Text("ali".into()));
    flush_sync();
    assert_eq!(
        query.get_untracked(),
        "ali",
        "typing writes the app's query"
    );
    assert!(
        submitted.get_untracked().is_empty(),
        "typing submits nothing"
    );
    day_core::toolbar::dispatch_toolbar_value(field.action, &ToolbarValue::Submit("ali".into()));
    flush_sync();
    assert_eq!(submitted.get_untracked(), vec!["ali".to_string()]);
    assert_eq!(text(), "ali", "a submission leaves the field as typed");

    batch(|| query.set("alice".into()));
    flush_sync();
    assert_eq!(text(), "alice", "the app's writes reach the field");

    // A page pushed above it has no search of its own, so the field leaves with its page …
    batch(|| path.set(vec!["detail".into()]));
    flush_sync();
    assert!(search().is_none(), "the pushed page shows no search field");
    // … and comes back, still holding the query, when that page shows again.
    batch(|| path.set(Vec::new()));
    flush_sync();
    assert_eq!(text(), "alice");
}

/// `Search::available`: a page that learns it can be searched after it shows (a feed that has to
/// load) offers its field then, and a field withdrawn and offered again holds its text.
#[test]
fn page_search_is_offered_when_available() {
    use day_spec::ToolbarValue;
    let path = Signal::new(Vec::<String>::new());
    let query = Signal::new(String::new());
    let can = Signal::new(false);
    let _probe = boot(move || {
        nav_stack(
            path,
            label("results").searchable(Search::new(query).available(move || can.get())),
        )
        .destination(|key: &String| label(key.clone()))
    });
    let search = || {
        day_core::toolbar::toolbar_model()
            .into_iter()
            .find(|i| i.id == "day::search")
    };
    assert!(search().is_none(), "nothing to search yet");
    batch(|| can.set(true));
    flush_sync();
    let field = search().expect("offered once the page can be searched");
    day_core::toolbar::dispatch_toolbar_value(field.action, &ToolbarValue::Text("ali".into()));
    flush_sync();
    batch(|| can.set(false));
    flush_sync();
    assert!(search().is_none(), "withdrawn");
    batch(|| can.set(true));
    flush_sync();
    match search().map(|i| i.kind) {
        Some(day_spec::ToolbarItemKind::Search { text, .. }) => assert_eq!(text, "ali"),
        other => panic!("no field: {other:?}"),
    }
}

/// A page field's prompt follows its source (a localized text after a language switch).
#[test]
fn page_search_prompt_follows_its_source() {
    let path = Signal::new(Vec::<String>::new());
    let query = Signal::new(String::new());
    let prompt = Signal::new("Search items".to_string());
    let _probe = boot(move || {
        nav_stack(
            path,
            label("results").searchable(Search::new(query).prompt(move || prompt.get())),
        )
        .destination(|key: &String| label(key.clone()))
    });
    let placeholder = || {
        day_core::toolbar::toolbar_model()
            .into_iter()
            .find_map(|i| match i.kind {
                day_spec::ToolbarItemKind::Search { placeholder, .. } => Some(placeholder),
                _ => None,
            })
    };
    assert_eq!(placeholder().as_deref(), Some("Search items"));
    batch(|| prompt.set("Rechercher des éléments".into()));
    flush_sync();
    assert_eq!(placeholder().as_deref(), Some("Rechercher des éléments"));
}

/// A badge or a title changing on rows that are otherwise the same says which rows moved, so a
/// backend updates them in place instead of rebuilding its bar; a new row set says nothing.
#[test]
fn nav_row_value_changes_name_the_rows() {
    let sel = Signal::new("inbox".to_string());
    let unread = Signal::new(3);
    let extra = Signal::new(false);
    let probe = boot(move || {
        nav(sel)
            .items((
                item("inbox", "Inbox")
                    .badge(move || match unread.get() {
                        0 => String::new(),
                        n => n.to_string(),
                    })
                    .page(|| label("inbox-page")),
                item("sent", "Sent").page(|| label("sent-page")),
            ))
            .items(nav_items(
                move || {
                    extra
                        .get()
                        .then(|| "drafts".to_string())
                        .into_iter()
                        .collect::<Vec<_>>()
                },
                |k: &String| item(k.clone(), k.clone()).page(|| label("drafts-page")),
            ))
            .any()
    });
    let menu = || {
        probe
            .log()
            .into_iter()
            .rfind(|l| l.contains("menu items="))
            .unwrap_or_default()
    };
    batch(|| unread.set(4));
    flush_sync();
    assert!(menu().contains("rows_changed=Some([0])"), "{}", menu());
    assert!(menu().contains("Some(\"4\")"), "{}", menu());
    batch(|| unread.set(0));
    flush_sync();
    assert!(menu().contains("rows_changed=Some([0])"), "{}", menu());
    assert!(
        menu().contains("badges=[None, None]"),
        "an empty badge is none: {}",
        menu()
    );
    batch(|| extra.set(true));
    flush_sync();
    assert!(
        menu().contains("rows_changed=None"),
        "a new row set rebuilds: {}",
        menu()
    );
}

/// A fixed toolbar's localized label and tooltip follow their source (a language change) while
/// the button keeps its action.
#[test]
fn fixed_toolbar_labels_follow_their_source() {
    let word = Signal::new("New Item".to_string());
    let pressed = Signal::new(0);
    let _probe = boot(move || {
        label("page").toolbar(
            toolbar_button(id!(tb_add), move || word.get())
                .tooltip(move || word.get())
                .action(move || pressed.update(|n| *n += 1)),
        )
    });
    let item = || {
        day_core::toolbar::toolbar_model()
            .into_iter()
            .find(|i| i.id == "tb_add")
            .expect("the button")
    };
    assert_eq!(item().label, "New Item");
    batch(|| word.set("Nouvel élément".into()));
    flush_sync();
    assert_eq!(item().label, "Nouvel élément");
    assert_eq!(item().tooltip.as_deref(), Some("Nouvel élément"));
    day_core::dispatch_menu_action(item().action);
    flush_sync();
    assert_eq!(
        pressed.get_untracked(),
        1,
        "the relabeled button still runs its action"
    );
}

/// An inline surface field submits through `Event::SearchSubmitted`, as the toolbar one does
/// through `ToolbarValue::Submit`.
#[test]
fn inline_search_submits() {
    let section = Signal::new(Option::<String>::None);
    let query = Signal::new(String::new());
    let submitted = Signal::new(String::new());
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .searchable(
                Search::new(query)
                    .placement(day_spec::props::SearchPlacement::Inline)
                    .on_submit(move |t| submitted.set(t.to_string())),
            )
            .items(nav_items(
                || vec!["alpha".to_string()],
                |r: &String| item(r.clone(), r.clone()),
            ))
            .destination(|_: &Option<String>| label("detail"))
            .any()
    });
    let host = node_id(&probe, "day.nav", 0);
    probe.emit(host, Event::SearchChanged("al".into()));
    probe.emit(host, Event::SearchSubmitted("al".into()));
    flush_sync();
    assert_eq!(query.get_untracked(), "al");
    assert_eq!(submitted.get_untracked(), "al");
}

/// `.searchable()` is declared on the surface, and the query stays an app-owned signal
/// (docs/search.md). That is what will let the field move between the toolbar and the navigation
/// list without the state moving with it, so the binding has to run in both directions against
/// the signal, never against the widget.
#[test]
fn searchable_binds_the_query_both_ways() {
    let section = Signal::new(Option::<String>::None);
    let query = Signal::new(String::new());
    let scope = Signal::new(0usize);
    let rows = ["alpha".to_string(), "beta".to_string()];
    let q_r = query;
    let probe = boot(move || {
        nav(section)
            .style(NavStyle::Sidebar)
            .searchable(
                Search::new(q_r)
                    .prompt("Find")
                    .scopes(scope, vec!["All", "Recent"]),
            )
            .items(nav_items(
                move || {
                    // A tracked read: the row set narrows as the query changes, which is why
                    // search is bound to the surface the rows come from.
                    let q = q_r.get().to_lowercase();
                    rows.iter()
                        .filter(|r| q.is_empty() || r.starts_with(&q))
                        .cloned()
                        .collect::<Vec<_>>()
                },
                |r: &String| item(r.clone(), r.clone()),
            ))
            .destination(|_: &Option<String>| label("detail"))
            .any()
    });
    let menu = probe.find_by_kind("day.nav_menu")[0].0;
    let host = node_id(&probe, "day.nav", 0);
    assert_eq!(probe.widget(menu).text, "alpha|beta", "unfiltered to start");

    // Backend → app: the user typing writes the app's signal, and the rows re-derive from it.
    probe.emit(host, Event::SearchChanged("be".into()));
    flush_sync();
    assert_eq!(query.get_untracked(), "be", "typing wrote the app signal");
    assert_eq!(
        probe.widget(menu).text,
        "beta",
        "rows narrowed to the query"
    );

    // App → backend: the app clearing its signal restores the rows. The field follows through
    // a targeted patch rather than a rebuild, so this direction must work without touching it.
    batch(|| query.set(String::new()));
    flush_sync();
    assert_eq!(
        probe.widget(menu).text,
        "alpha|beta",
        "cleared restores rows"
    );

    // Scopes are one-of-N over an app signal, same discipline as the query.
    probe.emit(host, Event::SearchScopeChanged(1));
    flush_sync();
    assert_eq!(
        scope.get_untracked(),
        1,
        "scope choice wrote the app signal"
    );
}

/// A `.deletable()` list over `seed()`, recording each committed delete and mirroring the
/// removal into the backing signal the way an app's `on_delete` would.
fn deletable_list(
    deletes: std::rc::Rc<std::cell::RefCell<Vec<usize>>>,
    order: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    guard: Option<fn(usize) -> bool>,
) -> AnyPiece {
    let items = Signal::new(seed());
    let mut l = list(
        day_pieces::items(move || items.get(), |s: &String| s.clone()),
        |row: ItemSlot<String, String>| label(move || row.get()),
    )
    .row_height(RowHeight::Uniform(20.0));
    let mut delete = Delete::new(move |index| {
        deletes.borrow_mut().push(index);
        items.update(|v| {
            v.remove(index);
        });
        *order.borrow_mut() = items.get_untracked();
    });
    if let Some(g) = guard {
        delete = delete.guard(g);
    }
    l = l.deletable(delete);
    l.any()
}

#[test]
fn list_delete_commits_shortens_and_defers_callback() {
    let deletes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let order = std::rc::Rc::new(std::cell::RefCell::new(seed()));
    let (d, o) = (deletes.clone(), order.clone());
    let probe = boot(move || deletable_list(d, o, None));
    let host = probe.find_by_kind("day.list")[0].0;

    // No guard: every row is offered.
    assert_eq!(probe.list_can_delete(host, 1), Some(true));

    assert!(probe.list_delete(host, 1));
    // The snapshot is already shorter when the commit returns; that is the commit's contract, so
    // a backend animating the removal reads the new length while the animation runs.
    assert_eq!(probe.list_len(host), 4);
    // The app's callback rides the event queue (never the swipe callback itself); the probe
    // pumps it, exactly as the reorder commit above does.
    assert_eq!(deletes.borrow().as_slice(), [1]);
    assert_eq!(
        order.borrow().as_slice(),
        ["a".to_string(), "c".into(), "d".into(), "e".into()]
    );
}

#[test]
fn list_delete_refused_by_guard_and_unsupported_without_optin() {
    let deletes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let order = std::rc::Rc::new(std::cell::RefCell::new(seed()));
    let (d, o) = (deletes.clone(), order.clone());
    // The pinned-first-row pattern the Showcase demonstrates.
    let probe = boot(move || deletable_list(d, o, Some(|i: usize| i != 0)));
    let host = probe.find_by_kind("day.list")[0].0;

    // The guard answers before the affordance is offered, so row 0 shows no action at all.
    assert_eq!(probe.list_can_delete(host, 0), Some(false));
    assert!(!probe.list_delete(host, 0));
    assert!(deletes.borrow().is_empty());
    assert_eq!(probe.list_len(host), 5, "a refused delete changes nothing");

    // A list that never opted in has no delete path at all; a backend must not offer the gesture.
    let probe2 = boot(|| {
        let items = Signal::new(seed());
        list(
            day_pieces::items(move || items.get(), |s: &String| s.clone()),
            |row: ItemSlot<String, String>| label(move || row.get()),
        )
        .row_height(RowHeight::Uniform(20.0))
        .any()
    });
    let host2 = probe2.find_by_kind("day.list")[0].0;
    assert_eq!(probe2.list_can_delete(host2, 0), None);
    assert!(!probe2.list_delete(host2, 0));
}

// ---------------------------------------------------------------------------
// List swipe actions (docs/list.md): the offer → commit calls behind
// Cap::ListSwipeActions. The probe plays the native gesture's part: pull the
// offer as the row starts to slide, press a button by index.
// ---------------------------------------------------------------------------

use day_spec::SwipeEdge;

/// Five rows and a per-row read flag: the trailing offer flips its label off the row's
/// current state (the Mail triage idiom, which is why the offer is pulled at gesture time),
/// the leading offer stars. Handlers record what ran.
fn swipe_list(
    read: Signal<Vec<bool>>,
    hits: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
) -> AnyPiece {
    let items = Signal::new(seed());
    let star_hits = hits.clone();
    list(
        day_pieces::items(move || items.get(), |s: &String| s.clone()),
        |row: ItemSlot<String, String>| label(move || row.get()),
    )
    .row_height(RowHeight::Uniform(20.0))
    .swipe_trailing(move |i| {
        let was_read = read.get_untracked()[i];
        let hits = hits.clone();
        vec![
            swipe_action(if was_read {
                "Mark as Unread"
            } else {
                "Mark as Read"
            })
            .symbol(day_spec::VectorName::from_static("circle").symbol())
            .tint(day_spec::Color::rgb(0.0, 0.0, 1.0))
            .action(move || {
                hits.borrow_mut().push(format!("read:{i}"));
                read.update(|v| v[i] = !v[i]);
            }),
        ]
    })
    .swipe_leading(move |i| {
        let hits = star_hits.clone();
        vec![
            swipe_action("Star")
                .destructive()
                .action(move || hits.borrow_mut().push(format!("star:{i}"))),
        ]
    })
    .any()
}

#[test]
fn list_swipe_offer_is_pulled_live_and_activation_defers_the_handler() {
    let read = Signal::new(vec![false; 5]);
    let hits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let h = hits.clone();
    let probe = boot(move || swipe_list(read, h));
    let host = probe.find_by_kind("day.list")[0].0;

    // The trailing offer speaks the row's current state, styling included.
    let offer = probe
        .list_swipe_actions(host, 1, SwipeEdge::Trailing)
        .expect("swipe seam installed");
    assert_eq!(offer.len(), 1);
    assert_eq!(offer[0].label, "Mark as Read");
    assert!(!offer[0].destructive);
    assert_eq!(
        offer[0].tint,
        Some(day_spec::Color::rgb(0.0, 0.0, 1.0).into())
    );
    assert_eq!(
        offer[0].symbol,
        Some(day_spec::VectorName::from_static("circle").symbol())
    );

    // Activation commits through the probe's swipe call; the handler rides the event queue
    // (never the native gesture callback itself). The probe pumps it, as the delete commit does.
    assert!(probe.list_swipe(host, 1, SwipeEdge::Trailing, 0));
    assert_eq!(hits.borrow().as_slice(), ["read:1"]);

    // The state flipped, so the next pull offers the opposite label, which is why the offer
    // is resolved at gesture time.
    let offer = probe
        .list_swipe_actions(host, 1, SwipeEdge::Trailing)
        .expect("swipe seam installed");
    assert_eq!(offer[0].label, "Mark as Unread");

    // The edges are distinct offers with distinct handlers.
    let offer = probe
        .list_swipe_actions(host, 3, SwipeEdge::Leading)
        .expect("swipe seam installed");
    assert_eq!(offer[0].label, "Star");
    assert!(offer[0].destructive);
    assert!(probe.list_swipe(host, 3, SwipeEdge::Leading, 0));
    assert_eq!(hits.borrow().as_slice(), ["read:1", "star:3"]);
}

#[test]
fn list_swipe_unsupported_without_optin_and_bounded_by_the_offer() {
    // A list that never opted in has no swipe path at all; a backend must not offer the gesture.
    let probe = boot(|| {
        let items = Signal::new(seed());
        list(
            day_pieces::items(move || items.get(), |s: &String| s.clone()),
            |row: ItemSlot<String, String>| label(move || row.get()),
        )
        .row_height(RowHeight::Uniform(20.0))
        .any()
    });
    let host = probe.find_by_kind("day.list")[0].0;
    assert_eq!(probe.list_swipe_actions(host, 0, SwipeEdge::Trailing), None);
    assert!(!probe.list_swipe(host, 0, SwipeEdge::Trailing, 0));

    // Opted into one edge only: the other edge answers an empty offer (no affordance),
    // and an action index past the offer refuses rather than guessing.
    let read = Signal::new(vec![false; 5]);
    let hits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let h = hits.clone();
    let probe2 = boot(move || {
        let items = Signal::new(seed());
        list(
            day_pieces::items(move || items.get(), |s: &String| s.clone()),
            |row: ItemSlot<String, String>| label(move || row.get()),
        )
        .row_height(RowHeight::Uniform(20.0))
        .swipe_trailing(move |i| {
            let hits = h.clone();
            let _ = read.get_untracked();
            vec![swipe_action("Flag").action(move || hits.borrow_mut().push(format!("flag:{i}")))]
        })
        .any()
    });
    let host2 = probe2.find_by_kind("day.list")[0].0;
    assert_eq!(
        probe2
            .list_swipe_actions(host2, 0, SwipeEdge::Leading)
            .as_deref(),
        Some(&[][..])
    );
    assert!(!probe2.list_swipe(host2, 0, SwipeEdge::Trailing, 1));
    assert!(hits.borrow().is_empty());
}

#[test]
fn list_try_swipe_drives_the_scripted_path() {
    let read = Signal::new(vec![false; 5]);
    let hits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let h = hits.clone();
    let probe = boot(move || swipe_list(read, h));
    let node = day_core::id_to_rnode(node_id(&probe, "day.list", 0));

    // The dayscript path answers the activated label, so a step can pin which button it
    // pressed, since the offer is state-dependent.
    assert_eq!(
        day_core::list_try_swipe(node, 2, SwipeEdge::Trailing, 0, None),
        Ok("Mark as Read".to_string())
    );
    assert_eq!(hits.borrow().as_slice(), ["read:2"]);
    assert_eq!(
        day_core::list_try_swipe(node, 2, SwipeEdge::Trailing, 0, None),
        Ok("Mark as Unread".to_string())
    );

    // Two presses toggled the row back to unread, so the live offer is "Mark as Read" again.
    // A pinned label that does not match it refuses the press: nothing runs, nothing flips
    // (the re-runnability contract: a stale pin must not corrupt state).
    assert!(
        day_core::list_try_swipe(node, 2, SwipeEdge::Trailing, 0, Some("Mark as Unread")).is_err()
    );
    assert_eq!(
        hits.borrow().as_slice(),
        ["read:2", "read:2"],
        "refused press ran nothing"
    );
    // ...and a matching pin presses.
    assert_eq!(
        day_core::list_try_swipe(node, 2, SwipeEdge::Trailing, 0, Some("Mark as Read")),
        Ok("Mark as Read".to_string())
    );
    assert_eq!(hits.borrow().as_slice(), ["read:2", "read:2", "read:2"]);

    // Out-of-offer and out-of-bounds report errors the runner can surface.
    assert!(day_core::list_try_swipe(node, 2, SwipeEdge::Trailing, 1, None).is_err());
    assert!(day_core::list_try_swipe(node, 99, SwipeEdge::Trailing, 0, None).is_err());
}

/// Crossing presentations must leave the content-list pane matching the selected destination.
/// Entering a chrome presentation (a rail, a tab bar) builds every destination, and one the
/// pane does not belong to collapses it on the way past, so the last word has to be the
/// selected destination's.
///
/// This pins the invariant, not the AppKit bug that prompted it: that one needs the selected
/// destination to be resident when the rebuild replays, which this harness does not reproduce
/// (verified live instead: the split item stayed collapsed after a rail crossing until
/// `show` settled visibility before its resident early-return).
#[test]
fn content_list_survives_a_presentation_round_trip() {
    let sel = Signal::new("about".to_string());
    let probe = boot_content_list(day_spec::Support::Native, Size::new(1000.0, 700.0), {
        move || {
            // `Automatic`, not `Sidebar`: only the styles that resolve to chrome build every
            // destination, and that build is what strands the pane.
            nav(sel)
                .style(NavStyle::Automatic)
                .title("Home")
                .content_list(
                    ContentList::new(|| label("the-list")).only_for(|k: &String| k != "extra"),
                )
                .item("about", "About", || label("about-content"))
                .item("extra", "Extra", || label("extra-content"))
                .any()
        }
    });
    assert_eq!(presentation_of(&probe), Some(NP::Split), "starts split");

    // Crossed twice. The first crossing builds every destination, so on the second the selected
    // one is already resident, the path that used to skip the pane's visibility entirely and leave
    // whatever the last-built destination said standing.
    let mut mark = probe.log_len();
    for _ in 0..2 {
        mark = probe.log_len();
        day_core::set_size_class(day_spec::SizeClass::from_size(700.0, 800.0));
        flush_sync();
        day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 800.0));
        flush_sync();
    }

    let last = probe
        .log_since(mark)
        .iter()
        .rev()
        .find_map(|l| l.strip_prefix("nav list visible=").map(|v| v == "true"));
    assert_ne!(
        last,
        Some(false),
        "widening left the pane collapsed — the selected destination never got to answer"
    );
}

// ---------------------------------------------------------------------------
// Adaptive navigation: NavStyle::Automatic (docs/navigation.md,
// docs/size-classes.md). One host, four presentations, chosen by the window.
// ---------------------------------------------------------------------------

use day_spec::props::NavPresentation as NP;

/// Three sections under whatever style the caller pins, or none, to exercise the default.
fn adaptive_selector(sel: Signal<String>, style: Option<NavStyle>) -> AnyPiece {
    let s = nav(sel)
        .title("Home")
        .item("one", "One", || label("one-content"))
        .item("two", "Two", || label("two-content"))
        .item("three", "Three", || label("three-content"));
    // `.style()` before `.id()`: the id decorator wraps the piece, and the style belongs to the
    // nav itself.
    match style {
        Some(st) => s.style(st).id(day_core::id!(nav)).any(),
        None => s.id(day_core::id!(nav)).any(),
    }
}

fn presentation_of(probe: &MockProbe) -> Option<NP> {
    probe.find_by_kind("day.nav")[0].1.presentation
}

/// The bare `nav(x)`, with no `.style()`, is adaptive. On the mock's default phone-shaped
/// window that means a tab bar, where the old `Sidebar` default gave a list you press back
/// out of.
#[test]
fn automatic_is_the_default_style() {
    let sel = Signal::new("one".to_string());
    let probe = boot(move || adaptive_selector(sel, None));
    assert_eq!(presentation_of(&probe), Some(NP::Tabs));
    assert!(probe.find_by_kind("day.nav")[0].1.nav_adaptive);
    assert_eq!(
        sel.get_untracked(),
        "one",
        "a tab bar always has a selection"
    );
}

/// The adaptive ladder, walked one breakpoint at a time on a live host.
#[test]
fn automatic_walks_tabs_rail_split_by_width() {
    let sel = Signal::new("one".to_string());
    // Launch expanded, so the first frame is the split end of the ladder.
    let probe = boot_splittable(Size::new(1000.0, 700.0), move || {
        adaptive_selector(sel, Some(NavStyle::Automatic))
    });
    assert_eq!(presentation_of(&probe), Some(NP::Split), "840dp+ splits");

    for (w, want, why) in [
        (700.0, NP::Rail, "600-839dp is the rail"),
        (390.0, NP::Tabs, "under 600dp is a tab bar"),
        (900.0, NP::Split, "and back up again"),
        (1400.0, NP::Split, "Large still splits"),
        (1800.0, NP::Split, "ExtraLarge still splits"),
    ] {
        day_core::set_size_class(day_spec::SizeClass::from_size(w, 800.0));
        flush_sync();
        assert_eq!(presentation_of(&probe), Some(want), "{w}dp: {why}");
    }
}

/// `Automatic` never resolves to `Stack` where the toolkit can draw a bar. That is the whole
/// difference from `Sidebar`, which collapses to a list the user presses back out of.
#[test]
fn automatic_never_stacks_when_tabs_are_available() {
    let sel = Signal::new("one".to_string());
    let probe = boot_splittable(Size::new(390.0, 844.0), move || {
        adaptive_selector(sel, Some(NavStyle::Automatic))
    });
    assert_eq!(presentation_of(&probe), Some(NP::Tabs));
    assert_ne!(presentation_of(&probe), Some(NP::Stack));
}

/// A toolkit that cannot draw a tab bar gets the sidebar resolver, the behavior every backend
/// had before adaptive navigation existed. Degrading to the old shape rather than to a hole is
/// what lets this land one backend at a time.
#[test]
fn automatic_degrades_to_the_sidebar_resolver_without_nav_tabs() {
    let sel = Signal::new(String::new());
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_nav_split(true);
    probe.set_no_nav_tabs(true);
    day_core::launch_with(
        mock,
        WindowOptions {
            title: "test".into(),
            size: Size::new(390.0, 844.0),
            ..Default::default()
        },
        move || adaptive_selector(sel, Some(NavStyle::Automatic)),
    );
    assert_eq!(
        presentation_of(&probe),
        Some(NP::Stack),
        "no tab bar, narrow window: the pre-adaptive answer"
    );
    day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 700.0));
    flush_sync();
    assert_eq!(presentation_of(&probe), Some(NP::Split));
}

/// The assertion that matters for a morph: the presentation changed and the state survived.
/// A check of the presentation alone passes while silently dropping the selected section, so
/// both halves are here.
#[test]
fn morphing_out_of_tabs_keeps_the_visible_page_and_drops_the_rest() {
    let sel = Signal::new("one".to_string());
    let probe = boot_splittable(Size::new(390.0, 844.0), move || {
        adaptive_selector(sel, Some(NavStyle::Automatic))
    });
    assert_eq!(presentation_of(&probe), Some(NP::Tabs));

    // Visit all three, so all three are resident.
    for k in ["two", "three"] {
        batch(|| sel.set(k.into()));
        flush_sync();
    }
    let visible = probe
        .find_by_kind("day.label")
        .iter()
        .find(|(_, w)| w.text == "three-content")
        .map(|(_, w)| w.node)
        .expect("the shown page exists");
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        4,
        "1 list + 3 resident tabs"
    );

    // Widen past the split breakpoint.
    day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 700.0));
    flush_sync();

    assert_eq!(presentation_of(&probe), Some(NP::Split));
    assert_eq!(sel.get_untracked(), "three", "the selection survived");
    assert_eq!(day_core::current_route().as_deref(), Some("three"));
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        2,
        "a split draws one detail: the invisible pages went away"
    );
    // The one page the user was looking at was not rebuilt: same node, still there.
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.node == visible && w.text == "three-content"),
        "the visible page survived the morph without being rebuilt"
    );
}

/// Narrowing back into a tab bar completes the row set, and reuses the page already on screen
/// rather than rebuilding what the user is looking at.
#[test]
fn morphing_into_tabs_completes_the_rows_and_reuses_the_shown_page() {
    let sel = Signal::new("two".to_string());
    let probe = boot_splittable(Size::new(1000.0, 700.0), move || {
        adaptive_selector(sel, Some(NavStyle::Automatic))
    });
    assert_eq!(presentation_of(&probe), Some(NP::Split));
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        2,
        "a split draws one detail"
    );
    let shown = probe
        .find_by_kind("day.label")
        .iter()
        .find(|(_, w)| w.text == "two-content")
        .map(|(_, w)| w.node)
        .expect("detail built");

    day_core::set_size_class(day_spec::SizeClass::from_size(390.0, 844.0));
    flush_sync();

    assert_eq!(presentation_of(&probe), Some(NP::Tabs));
    assert_eq!(sel.get_untracked(), "two");
    assert_eq!(
        probe.find_by_kind("day.nav_page").len(),
        4,
        "1 list + a page per destination, so every tab has an item"
    );
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.node == shown),
        "the page the user was looking at was reused, not rebuilt"
    );
}

/// A pinned presentation still wins over the window, and a pin the toolkit cannot draw falls
/// back rather than being taken literally (docs/size-classes.md: a pin is a preference).
#[test]
fn a_pinned_presentation_outranks_the_window_and_falls_back_when_undrawable() {
    let sel = Signal::new("one".to_string());
    let probe = boot_splittable(Size::new(390.0, 844.0), move || {
        nav(sel)
            .presentation(NP::Split)
            .item("one", "One", || label("one-content"))
            .item("two", "Two", || label("two-content"))
            .any()
    });
    assert_eq!(
        presentation_of(&probe),
        Some(NP::Split),
        "pinned split on a compact window"
    );
    day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 700.0));
    flush_sync();
    assert_eq!(presentation_of(&probe), Some(NP::Split), "and it stays put");

    // A pinned tab bar on a toolkit with none falls back to what it can draw.
    let sel2 = Signal::new("one".to_string());
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe2) = MockToolkit::new();
    probe2.set_nav_split(true);
    probe2.set_no_nav_tabs(true);
    day_core::launch_with(
        mock,
        WindowOptions {
            title: "test".into(),
            size: Size::new(1000.0, 700.0),
            ..Default::default()
        },
        move || {
            nav(sel2)
                .presentation(NP::Tabs)
                .item("one", "One", || label("one-content"))
                .any()
        },
    );
    assert_eq!(presentation_of(&probe2), Some(NP::Split));
}

/// A desktop toolkit draws a pinned tab bar but never grows one (docs/navigation.md).
///
/// The two capabilities are separate: `Cap::NavTabs` is "can this toolkit draw a tab bar",
/// which every desktop can and must, because an app is free to pin `NavStyle::Tabs`.
/// `Cap::NavTabsAdaptive` is "should a narrow window become one", which no desktop should; a
/// narrow Mail.app hides its sidebar and pushes rather than sprouting a bottom bar.
#[test]
fn a_desktop_idiom_collapses_to_a_stack_instead_of_growing_a_tab_bar() {
    let sel = Signal::new(String::new());
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_nav_split(true);
    probe.set_desktop_idiom(true);
    day_core::launch_with(
        mock,
        WindowOptions {
            title: "test".into(),
            size: Size::new(1000.0, 700.0),
            ..Default::default()
        },
        move || adaptive_selector(sel, Some(NavStyle::Automatic)),
    );
    assert_eq!(presentation_of(&probe), Some(NP::Split), "wide: a sidebar");

    // The rail rung is not gated by the idiom: a narrow sidebar is an ordinary desktop shape,
    // and on Windows it is what NavigationView does at this width on its own.
    day_core::set_size_class(day_spec::SizeClass::from_size(700.0, 800.0));
    flush_sync();
    assert_eq!(
        presentation_of(&probe),
        Some(NP::Rail),
        "medium: still a rail"
    );

    // The bottom rung is where the platforms part company.
    day_core::set_size_class(day_spec::SizeClass::from_size(390.0, 844.0));
    flush_sync();
    assert_eq!(
        presentation_of(&probe),
        Some(NP::Stack),
        "compact on a desktop: collapse, exactly as NavStyle::Sidebar always has"
    );
    assert_ne!(presentation_of(&probe), Some(NP::Tabs));
}

/// The same window sizes on a toolkit whose users do expect a tab bar. Pairing the two tests
/// shows one resolver and one set of breakpoints, with only the compact rung differing.
#[test]
fn a_mobile_idiom_grows_a_tab_bar_at_the_same_breakpoint() {
    let sel = Signal::new(String::new());
    let probe = boot_splittable(Size::new(390.0, 844.0), move || {
        adaptive_selector(sel, Some(NavStyle::Automatic))
    });
    assert_eq!(presentation_of(&probe), Some(NP::Tabs));
    day_core::set_size_class(day_spec::SizeClass::from_size(700.0, 800.0));
    flush_sync();
    assert_eq!(
        presentation_of(&probe),
        Some(NP::Rail),
        "the middle rung agrees"
    );
}

/// A desktop still renders a tab bar when the app pins one, which is the whole reason the two
/// capabilities are separate rather than one flag.
#[test]
fn a_pinned_tab_bar_still_draws_on_a_desktop_idiom() {
    let sel = Signal::new("one".to_string());
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_nav_split(true);
    probe.set_desktop_idiom(true);
    day_core::launch_with(
        mock,
        WindowOptions {
            title: "test".into(),
            size: Size::new(1000.0, 700.0),
            ..Default::default()
        },
        move || adaptive_selector(sel, Some(NavStyle::Tabs)),
    );
    assert_eq!(presentation_of(&probe), Some(NP::Tabs), "pinned wins");
    assert!(!probe.find_by_kind("day.nav")[0].1.nav_adaptive);
}

/// Switching sections repeatedly must keep working. A split host tears the old detail down and
/// builds the new one on every change, so any bookkeeping that leaks by one per switch shows up
/// only after several, which is exactly the shape of bug a two-switch test misses.
#[test]
fn switching_sections_repeatedly_keeps_switching() {
    let sel = Signal::new("one".to_string());
    let probe = boot_splittable(Size::new(1000.0, 700.0), move || {
        adaptive_selector(sel, Some(NavStyle::Automatic))
    });
    assert_eq!(presentation_of(&probe), Some(NP::Split));
    let shown = |p: &MockProbe| {
        p.find_by_kind("day.label")
            .iter()
            .filter(|(_, w)| w.text.ends_with("-content"))
            .map(|(_, w)| w.text.clone())
            .collect::<Vec<_>>()
    };
    for i in 0..8 {
        let want = if i % 2 == 0 { "two" } else { "one" };
        batch(|| sel.set(want.into()));
        flush_sync();
        assert_eq!(
            shown(&probe),
            vec![format!("{want}-content")],
            "switch #{i}: exactly the selected section's page is built"
        );
        assert_eq!(
            day_core::current_route().as_deref(),
            Some(want),
            "switch #{i}"
        );
    }
}

/// A preferences window sizes itself to its rows, not to the number the caller guessed
/// (docs/windows.md). The caller's `size` stays the width and becomes the height ceiling.
#[test]
fn a_preferences_window_fits_its_content() {
    let probe = boot(|| {
        day_core::register_preferences(|| {
            column((
                label("Appearance").height(30.0),
                label("Language").height(30.0),
            ))
            .spacing(10.0)
            .padding(20.0)
            .any()
        });
        label("main").any()
    });
    assert!(
        day_core::open_preferences(),
        "a preferences piece is registered"
    );
    flush_sync();

    let w = probe
        .windows()
        .into_iter()
        .find(|w| w.kind == "preferences")
        .expect("the preferences window opened");
    let fitted = w
        .fit_size
        .expect("it was fitted rather than left at the ceiling");
    // 30 + 10 + 30 rows, 20 padding top and bottom.
    assert_eq!(fitted.height, 110.0, "sized to the rows");
    assert!(
        fitted.height < 640.0,
        "and well under the 640 ceiling register_preferences declares"
    );
    assert_eq!(fitted.width, 520.0, "the width is still the caller's");
}

// ---------------------------------------------------------------------------
// Tree (docs/tree.md): the probe drives the token-addressed calls a native tree backend does:
// hierarchy queries, bind/rebind recycling, the guard → commit move path, expansion and
// selection surviving a reload, and reveal.
// ---------------------------------------------------------------------------

/// The fixture: A(branch){ A1, A2(branch){ A2a }, A3 }, B, as flat items with parent keys.
#[derive(Clone, PartialEq)]
struct TEntry {
    id: &'static str,
    parent: Option<&'static str>,
}

fn tree_seed() -> Vec<TEntry> {
    [
        ("A", None),
        ("A1", Some("A")),
        ("A2", Some("A")),
        ("A2a", Some("A2")),
        ("A3", Some("A")),
        ("B", None),
    ]
    .iter()
    .map(|(id, parent)| TEntry {
        id,
        parent: *parent,
    })
    .collect()
}

/// A movable tree over `entries`, branches = ids without a digit ("A", "A2" hold children;
/// "B" is a childless branch: the expandable rule, not child count). Committed moves land in
/// `moves` and are applied to the data, so the shape refreshes exactly as an app would.
type MoveLog = std::rc::Rc<std::cell::RefCell<Vec<(String, Option<String>, Option<usize>)>>>;
fn movable_tree(
    entries: Signal<Vec<TEntry>>,
    moves: MoveLog,
    sel: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    expanded: Signal<std::collections::HashSet<String>>,
    reveal: Signal<Option<String>>,
) -> AnyPiece {
    tree(
        day_pieces::branches(
            move || entries.get(),
            |e: &TEntry| e.id.to_string(),
            |e: &TEntry| e.parent.map(std::string::ToString::to_string),
        ),
        |row: ItemSlot<TEntry, String>| label(move || row.field(|e| e.id.to_string())),
    )
    .row_height(RowHeight::Uniform(20.0))
    .expanded(expanded)
    .expandable(|k| {
        !k.chars()
            .any(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            || k == "A2"
    })
    .movable(
        Move::new(move |k: String, parent: Option<String>, index| {
            moves.borrow_mut().push((k.clone(), parent.clone(), index));
            entries.update(|v| {
                let pos = v.iter().position(|e| e.id == k).unwrap();
                let mut it = v.remove(pos);
                it.parent = parent
                    .as_deref()
                    .map(|p| v.iter().find(|e| e.id == p).unwrap().id);
                // Test simplification: the moved item re-appends in flat order; an indexed
                // drop's order is not exercised through the data here (order within a parent
                // is item order).
                v.push(it);
            });
        })
        .guard(|_k, parent, _i| {
            // The app's rule for the tests: nothing may move under "A2".
            if parent.is_some_and(|p| p == "A2") {
                MoveVerdict::Deny
            } else {
                MoveVerdict::Allow
            }
        }),
    )
    .on_selection(move |keys| *sel.borrow_mut() = keys)
    .type_ahead(std::clone::Clone::clone)
    .reveal(reveal)
    .any()
}

struct TreeRig {
    probe: MockProbe,
    host: MockHandle,
    entries: Signal<Vec<TEntry>>,
    moves: MoveLog,
    sel: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    expanded: Signal<std::collections::HashSet<String>>,
    reveal: Signal<Option<String>>,
}

fn boot_tree(open: &[&str]) -> TreeRig {
    let entries = Signal::new(tree_seed());
    let moves: MoveLog = Rc::default();
    let sel = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let expanded = Signal::new(
        open.iter()
            .map(std::string::ToString::to_string)
            .collect::<std::collections::HashSet<String>>(),
    );
    let reveal = Signal::new(None);
    let (m, s2, e2, r2) = (moves.clone(), sel.clone(), expanded, reveal);
    let probe = boot(move || movable_tree(entries, m, s2, e2, r2));
    let host = probe.find_by_kind("day.tree")[0].0;
    TreeRig {
        probe,
        host,
        entries,
        moves,
        sel,
        expanded,
        reveal,
    }
}

fn tok(_rig: &TreeRig, id: &str) -> u64 {
    // The same token derivation the connection uses: hash of the String key.
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.to_string().hash(&mut h);
    h.finish()
}

#[test]
fn tree_answers_hierarchy_queries_from_the_seam() {
    let rig = boot_tree(&[]);
    let roots = rig.probe.tree_children(rig.host, None);
    assert_eq!(roots, vec![tok(&rig, "A"), tok(&rig, "B")]);
    let a_kids = rig.probe.tree_children(rig.host, Some(tok(&rig, "A")));
    assert_eq!(
        a_kids,
        vec![tok(&rig, "A1"), tok(&rig, "A2"), tok(&rig, "A3")]
    );
    // Expandability is the app's branch rule, not child count: "B" is a childless branch,
    // "A1" a leaf.
    assert!(rig.probe.tree_expandable(rig.host, tok(&rig, "B")));
    assert!(!rig.probe.tree_expandable(rig.host, tok(&rig, "A1")));
    // Type-ahead text comes from the piece's closure.
    assert_eq!(rig.probe.tree_type_text(rig.host, tok(&rig, "A2a")), "A2a");
}

#[test]
fn tree_builds_only_bound_rows_and_recycles_by_slot_write() {
    let rig = boot_tree(&[]);
    assert_eq!(rig.probe.find_by_kind("day.label").len(), 0);

    let (cell_a, cell_b) = (MockHandle(9301), MockHandle(9302));
    rig.probe.tree_bind(rig.host, tok(&rig, "A"), cell_a);
    rig.probe.tree_bind(rig.host, tok(&rig, "B"), cell_b);
    let labels = rig.probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2, "only the bound rows are built");
    assert_eq!(labels[0].1.text, "A");
    assert_eq!(labels[1].1.text, "B");

    // "Scroll": cell_a recycles to show A2a: a rebind, not a rebuild.
    rig.probe.tree_bind(rig.host, tok(&rig, "A2a"), cell_a);
    let labels = rig.probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 2, "recycling rebinds the existing cell");
    assert_eq!(labels[0].1.text, "A2a");
}

#[test]
fn tree_teardown_releases_row_content_but_never_the_adopted_cells() {
    let shown = Signal::new(true);
    let entries = Signal::new(tree_seed());
    let probe = boot(move || {
        when(
            move || shown.get(),
            move || {
                tree(
                    day_pieces::branches(
                        move || entries.get(),
                        |e: &TEntry| e.id.to_string(),
                        |e: &TEntry| e.parent.map(std::string::ToString::to_string),
                    ),
                    |row: ItemSlot<TEntry, String>| label(move || row.field(|e| e.id.to_string())),
                )
            },
        )
        .any()
    });
    let host = probe.find_by_kind("day.tree")[0].0;
    let (cell_a, cell_b) = (MockHandle(9311), MockHandle(9312));
    let roots = probe.tree_children(host, None);
    probe.tree_bind(host, roots[0], cell_a);
    probe.tree_bind(host, roots[1], cell_b);
    let rows: Vec<MockHandle> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(h, _)| *h)
        .collect();
    assert_eq!(rows.len(), 2);

    probe.clear_log();
    batch(|| shown.set(false));
    flush_sync();
    let log = probe.log();
    assert_eq!(
        probe.find_by_kind("day.label").len(),
        0,
        "rows went with the tree: {log:?}"
    );
    for r in rows {
        assert!(
            log.contains(&format!("release #{}", r.0)),
            "row content released: {log:?}"
        );
    }
    for cell in [cell_a, cell_b] {
        assert!(
            !log.contains(&format!("release #{}", cell.0)),
            "adopted cell #{} must be left to the tree host: {log:?}",
            cell.0
        );
    }
}

#[test]
fn tree_reports_selection_by_key_and_syncs_expansion() {
    let rig = boot_tree(&["A"]);
    // The initial prime disclosed "A".
    assert!(
        rig.probe.log().contains(&format!(
            "update day.tree #{} tree expand {} true",
            rig.host.0,
            tok(&rig, "A")
        )),
        "initial expansion applied: {:?}",
        rig.probe.log()
    );

    // Native selection → app keys.
    let node = node_id(&rig.probe, "day.tree", 0);
    rig.probe.emit(
        node,
        Event::TreeSelection(vec![tok(&rig, "A2"), tok(&rig, "B")]),
    );
    flush_sync();
    assert_eq!(rig.sel.borrow().as_slice(), ["A2".to_string(), "B".into()]);

    // Native disclosure → the app's expansion signal.
    rig.probe.emit(
        node,
        Event::TreeExpanded {
            token: tok(&rig, "A2"),
            expanded: true,
        },
    );
    flush_sync();
    assert!(rig.expanded.get_untracked().contains("A2"));

    // App writes → native patches (collapse "A").
    rig.probe.clear_log();
    batch(|| {
        rig.expanded.update(|s| {
            s.remove("A");
        });
    });
    flush_sync();
    assert!(
        rig.probe.log().contains(&format!(
            "update day.tree #{} tree expand {} false",
            rig.host.0,
            tok(&rig, "A")
        )),
        "signal collapse reached the native host: {:?}",
        rig.probe.log()
    );
}

#[test]
fn tree_move_guards_structurally_and_by_app_rule_then_commits() {
    let rig = boot_tree(&["A", "A2"]);
    let (a, a2, a2a, a1, b) = (
        tok(&rig, "A"),
        tok(&rig, "A2"),
        tok(&rig, "A2a"),
        tok(&rig, "A1"),
        tok(&rig, "B"),
    );

    // Structural refusals: into itself, into its descendant, into a leaf.
    assert_eq!(
        rig.probe.tree_can_move(rig.host, a, Some(a), None),
        Some(MoveVerdict::Deny)
    );
    assert_eq!(
        rig.probe.tree_can_move(rig.host, a, Some(a2a), None),
        Some(MoveVerdict::Deny),
        "a row cannot move into its own subtree"
    );
    assert_eq!(
        rig.probe.tree_can_move(rig.host, b, Some(a1), None),
        Some(MoveVerdict::Deny),
        "a leaf takes no children"
    );
    // The app guard: nothing under "A2".
    assert_eq!(
        rig.probe.tree_can_move(rig.host, b, Some(a2), None),
        Some(MoveVerdict::Deny)
    );
    // Allowed: A2a out to the root.
    assert_eq!(
        rig.probe.tree_can_move(rig.host, a2a, None, None),
        Some(MoveVerdict::Allow)
    );

    // Commit it: the app callback arrives through the event queue (a fresh batch, never
    // inside the native drop callstack), and by the flush the data write reshaped the tree.
    assert!(rig.probe.tree_move(rig.host, a2a, None, None));
    flush_sync();
    assert_eq!(
        rig.moves.borrow().as_slice(),
        [("A2a".to_string(), None, None)]
    );
    // …and the app's data write reshaped the tree: A2a is a root now.
    let roots = rig.probe.tree_children(rig.host, None);
    assert_eq!(roots, vec![a, b, a2a]);
    assert_eq!(
        rig.probe.tree_children(rig.host, Some(a2)),
        Vec::<u64>::new()
    );

    // Expansion survived the reload by token: "A" was re-disclosed after the data change.
    assert!(
        rig.probe
            .log()
            .iter()
            .filter(|l| **l == format!("update day.tree #{} tree expand {} true", rig.host.0, a))
            .count()
            >= 2,
        "expansion re-applied after reload: {:?}",
        rig.probe.log()
    );

    // A denied commit is a no-op.
    assert!(!rig.probe.tree_move(rig.host, b, Some(a2), None));
    flush_sync();
    assert_eq!(rig.moves.borrow().len(), 1);
}

#[test]
fn tree_reveal_expands_ancestors_then_scrolls() {
    let rig = boot_tree(&[]);
    rig.probe.clear_log();
    batch(|| rig.reveal.set(Some("A2a".to_string())));
    flush_sync();
    let log = rig.probe.log();
    let (a, a2, a2a) = (tok(&rig, "A"), tok(&rig, "A2"), tok(&rig, "A2a"));
    let pos = |needle: String| log.iter().position(|l| **l == needle);
    let ea = pos(format!(
        "update day.tree #{} tree expand {} true",
        rig.host.0, a
    ));
    let ea2 = pos(format!(
        "update day.tree #{} tree expand {} true",
        rig.host.0, a2
    ));
    let rv = pos(format!(
        "update day.tree #{} tree reveal {}",
        rig.host.0, a2a
    ));
    assert!(
        ea.is_some() && ea2.is_some() && rv.is_some(),
        "reveal path complete: {log:?}"
    );
    assert!(
        ea < ea2 && ea2 < rv,
        "outermost ancestor first, scroll last: {log:?}"
    );
    // The app's expansion signal saw the change too.
    assert!(rig.expanded.get_untracked().contains("A"));
    assert!(rig.expanded.get_untracked().contains("A2"));
}

#[test]
fn tree_data_edits_reload_and_flattener_walks_expanded_rows() {
    let rig = boot_tree(&["A"]);
    let reloads = |p: &MockProbe| p.log().iter().filter(|l| l.contains("tree reload")).count();
    let before = reloads(&rig.probe);

    // An added node under A: one reload, expansion intact.
    batch(|| {
        rig.entries.update(|v| {
            v.push(TEntry {
                id: "A4",
                parent: Some("A"),
            });
        });
    });
    flush_sync();
    assert_eq!(
        reloads(&rig.probe),
        before + 1,
        "one reload per data change"
    );
    assert_eq!(
        rig.probe
            .tree_children(rig.host, Some(tok(&rig, "A")))
            .len(),
        4
    );
    let _ = rig.sel;
}

// ---------------------------------------------------------------------------
// Ambient state (docs/state.md): per-window `scoped`, app-wide `app`, and the
// focused-window resolution an app-wide menu bar commands through.
// ---------------------------------------------------------------------------

/// A window's state, in the shape the scaffold uses: a `Copy` struct of handles.
#[derive(Clone, Copy)]
struct Scene {
    label: Signal<String>,
}

impl Ambient for Scene {
    fn create() -> Self {
        Scene {
            label: Signal::new(String::from("fresh")),
        }
    }
}

/// One shell, used for both windows: the `register_new_window` shape. Nothing about it names
/// a window, which is what lets `scoped` give whichever window builds it a `Scene` of its own.
fn scene_shell() -> AnyPiece {
    Scene::scoped(|scene| {
        // Resolved through the environment rather than the value `scoped` handed us, so this
        // asserts the lookup lands on this window's instance, and at build time, which is
        // where `ambient()` is defined to work.
        let looked_up = Scene::ambient();
        column((
            label(move || scene.label.read()),
            label(move || looked_up.label.read()),
        ))
        .any()
    })
    .any()
}

#[test]
fn scoped_ambient_gives_each_window_its_own_state() {
    let probe = boot(scene_shell);
    day_core::open_window(win_options("second", 300.0, 200.0), scene_shell);
    flush_sync();

    // Four labels: two per window, all still on the value `create()` made.
    let texts = |p: &MockProbe| -> Vec<String> {
        p.find_by_kind("day.label")
            .iter()
            .map(|(_, w)| w.text.clone())
            .collect()
    };
    assert_eq!(texts(&probe), ["fresh", "fresh", "fresh", "fresh"]);

    // Writing the second window's scene must not move the first window's labels.
    probe.emit(probe.windows()[0].node, Event::WindowFocused(true));
    flush_sync();
    let second = day_core::focused_scope().expect("a focused window");
    let scene = second
        .use_context::<Scene>()
        .expect("window 2 provides a Scene");
    scene.label.set(String::from("two"));
    flush_sync();
    assert_eq!(
        texts(&probe),
        ["fresh", "fresh", "two", "two"],
        "the two windows share one Scene"
    );
}

#[test]
fn ambient_resolves_inside_a_nav_destination() {
    // The case the scaffold depends on: `.destination(…)` and `item(…).page(page)` take bare
    // `fn() -> impl Piece`, so those page functions can only reach window state through
    // `ambient()`. That works only if the nav builds its destinations inside the providing
    // scope, so assert it rather than assume it.
    day_pieces::routes! { enum Sec { One => "one", Two => "two" } }
    fn page() -> AnyPiece {
        label(move || Scene::ambient().label.read())
            .id(day_core::id!(dest))
            .any()
    }
    let probe = boot(|| {
        Scene::scoped(|_scene| {
            let sec = Signal::new(Sec::One);
            nav(sec)
                // Both shapes the scaffold uses: a static item with its own builder, and the
                // `.items(…)` + `.destination(…)` fallback the settings row goes through.
                .item(Sec::One, "One", page)
                .items(nav_items(
                    move || vec![Sec::Two],
                    |s: &Sec| day_pieces::item(*s, "Two"),
                ))
                .destination(|_: &Sec| page())
                .any()
        })
        .any()
    });
    flush_sync();
    let texts: Vec<String> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(_, w)| w.text.clone())
        .collect();
    assert!(
        texts.iter().any(|t| t == "fresh"),
        "a nav destination could not see the ambient Scene: {texts:?}"
    );
}

#[test]
fn ambient_survives_a_when_remount_and_a_late_each_row() {
    // `when` and `each` mount their subtrees from a reaction, and a reaction re-runs with no
    // scope of its own. A child scope taken there lands under the root scope rather than under
    // the piece, which puts the new arm/row outside the subtree an ancestor provided into, so
    // the very same code that worked on the first build panics on the second.
    let show = Signal::new(false);
    let rows: Signal<Vec<(u64, &'static str)>> = Signal::new(vec![(1, "a")]);
    let probe = boot(move || {
        Scene::scoped(move |_scene| {
            column((
                when(
                    move || show.get(),
                    || label(move || Scene::ambient().label.read()).id(day_core::id!(arm)),
                ),
                each(
                    day_pieces::items(move || rows.get(), |t: &(u64, &str)| t.0),
                    |slot: ItemSlot<(u64, &'static str), u64>| {
                        let scene = Scene::ambient();
                        label(move || format!("{} {}", slot.field(|t| t.1), scene.label.read()))
                    },
                ),
            ))
            .any()
        })
        .any()
    });
    flush_sync();

    // A `when` arm mounted long after the build.
    batch(|| show.set(true));
    flush_sync();
    let texts = |p: &MockProbe| -> Vec<String> {
        p.find_by_kind("day.label")
            .iter()
            .map(|(_, w)| w.text.clone())
            .collect()
    };
    assert!(
        texts(&probe).iter().any(|t| t == "fresh"),
        "a re-mounted `when` arm lost the ambient Scene: {:?}",
        texts(&probe)
    );

    // An `each` row inserted long after the build.
    batch(|| rows.update(|v| v.push((2, "b"))));
    flush_sync();
    assert!(
        texts(&probe).iter().any(|t| t == "b fresh"),
        "a late `each` row lost the ambient Scene: {:?}",
        texts(&probe)
    );
}

#[test]
fn app_ambient_is_one_instance_everywhere() {
    #[derive(Clone, Copy)]
    struct Prefs {
        n: Signal<i64>,
    }
    impl Ambient for Prefs {
        fn create() -> Self {
            Prefs { n: Signal::new(0) }
        }
    }
    let probe = boot(|| label(move || Prefs::app().n.read().to_string()).any());
    flush_sync();
    // Asked for again from outside any window (a menu action's position), and it is the same
    // instance, so the write lands on the label the first call created.
    Prefs::app().n.set(7);
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "7"),
        "Prefs::app() handed out a second instance"
    );
}

#[test]
fn a_freshly_opened_window_is_the_focused_one() {
    // No `Event::WindowFocused` anywhere in this test. A toolkit makes a window key while
    // creating it, before day-core has a handler installed to hear about it, so a registry
    // that only learns focus from events never marks a just-opened window as key, and
    // File ▸ New Window followed straight away by a menu command sends it to the wrong window.
    let probe = boot(scene_shell);
    day_core::open_window(win_options("second", 300.0, 200.0), scene_shell);
    flush_sync();

    Scene::focused()
        .expect("a focused scene")
        .label
        .set("new".into());
    flush_sync();
    let texts: Vec<String> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(_, w)| w.text.clone())
        .collect();
    assert_eq!(
        texts,
        ["fresh", "fresh", "new", "new"],
        "the command went to the primary instead of the window that just opened"
    );
}

#[test]
fn duplicate_form_ids_resolve_in_the_focused_window_or_cover() {
    // Synthetic forms model Settings mounted in a sidebar as well as its own window.
    for cover in [false, true] {
        let primary = Signal::new(String::new());
        let secondary = Signal::new(String::new());
        let saved = Signal::new(String::new());
        let form = move |value: Signal<String>| {
            column((
                text_field(value).id(day_core::id!(fixture_field)),
                button("Fixture Save")
                    .action(move || saved.set(value.get_untracked()))
                    .id(day_core::id!(fixture_save)),
                list(items(|| vec![0usize], |i: &usize| *i), move |_| {
                    button("Fixture row action")
                        .action(move || saved.set(format!("row: {}", value.get_untracked())))
                        .id(day_core::id!(fixture_row_action))
                })
                .row_height(RowHeight::Uniform(40.0)),
            ))
        };
        let probe = boot(move || {
            column((
                form(primary),
                label("Fixture primary only").id(day_core::id!(fixture_primary)),
            ))
        });
        probe.set_no_multi_window(cover);
        let window = day_core::open_window(
            win_options("Fixture Settings", 400.0, 300.0)
                .key("fixture-settings")
                .kind(day_spec::WindowKind::Preferences),
            move || form(secondary),
        );
        flush_sync();
        for (index, (host, _)) in probe.find_by_kind("day.list").iter().enumerate() {
            probe.list_bind(*host, 0, MockHandle(90_000 + index as u64));
        }
        let find = |id| day_core::with_tree(|t| t.find_by_id(id)).unwrap();
        let type_and_save = |text: &str| {
            day_core::synthesize_text(find("fixture_field"), text.to_string());
            day_core::enqueue_event(day_core::rnode_to_id(find("fixture_save")), Event::Pressed);
            flush_sync();
        };
        type_and_save("secondary fixture");
        assert_eq!(secondary.get_untracked(), "secondary fixture");
        assert_eq!(saved.get_untracked(), "secondary fixture");
        assert_eq!(primary.get_untracked(), "");
        day_core::enqueue_event(
            day_core::rnode_to_id(find("fixture_row_action")),
            Event::Pressed,
        );
        assert_eq!(saved.get_untracked(), "row: secondary fixture");
        // Unique ids elsewhere remain reachable.
        let _ = find("fixture_primary");

        if cover {
            // A dismissing cover is still in the tree until CoverHidden arrives.
            window.close();
        } else {
            probe.emit(
                day_core::windows::window_node_id(&window),
                Event::WindowFocused(false),
            );
        }
        type_and_save("primary fixture");
        assert_eq!(primary.get_untracked(), "primary fixture");
        assert_eq!(saved.get_untracked(), "primary fixture");
        assert_eq!(secondary.get_untracked(), "secondary fixture");
        day_core::enqueue_event(
            day_core::rnode_to_id(find("fixture_row_action")),
            Event::Pressed,
        );
        assert_eq!(saved.get_untracked(), "row: primary fixture");
    }
}

#[test]
fn closing_native_settings_restores_document_state_before_confirmation() {
    let probe = boot(scene_shell);
    let primary_scope = day_core::focused_scope().unwrap();
    probe.set_defer_window_close(true);
    let settings = day_core::open_window(
        win_options("Settings", 300.0, 200.0).kind(day_spec::WindowKind::Preferences),
        || label("settings without a Scene").any(),
    );
    let node = day_core::windows::window_node_id(&settings);
    let closed = Rc::new(std::cell::Cell::new(false));
    settings.on_close({
        let closed = closed.clone();
        move || closed.set(true)
    });
    flush_sync();
    assert!(Scene::focused().is_none());

    settings.close();
    flush_sync();
    assert!(
        settings.is_open(),
        "retain content until native confirmation"
    );
    assert!(!closed.get(), "on_close must wait for native confirmation");
    assert!(day_core::focused_scope() == Some(primary_scope));
    assert!(day_core::focused_window().is_none());
    Scene::focused()
        .expect("document state must be available during the dismissal animation")
        .label
        .set("after settings".into());
    flush_sync();
    assert_eq!(
        probe
            .find_by_kind("day.label")
            .iter()
            .filter(|(_, w)| w.text == "after settings")
            .count(),
        2,
    );
    // A late focus notification must not reactivate a dismissing window.
    probe.emit(node, Event::WindowFocused(true));
    assert!(day_core::focused_scope() == Some(primary_scope));
    let mark = probe.log_len();
    settings.close();
    assert_eq!(probe.log_since(mark), Vec::<String>::new());

    probe.close_window_natively(node);
    flush_sync();
    assert!(!settings.is_open());
    assert!(closed.get());
    assert!(day_core::focused_scope() == Some(primary_scope));
}

#[test]
fn focused_ambient_follows_the_key_window_and_falls_back_to_the_primary() {
    let probe = boot(scene_shell);
    day_core::open_window(win_options("second", 300.0, 200.0), scene_shell);
    flush_sync();
    let second_node = probe.windows()[0].node;

    // The secondary reports focus, so an app-wide command resolves to its scene.
    probe.emit(second_node, Event::WindowFocused(true));
    flush_sync();
    Scene::focused()
        .expect("a focused scene")
        .label
        .set("hit".into());
    flush_sync();
    let texts: Vec<String> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(_, w)| w.text.clone())
        .collect();
    assert_eq!(texts, ["fresh", "fresh", "hit", "hit"]);

    // It resigns; nothing else claims focus. That is the primary being key (on AppKit the
    // primary never emits WindowFocused at all), so the command falls back to the primary.
    probe.emit(second_node, Event::WindowFocused(false));
    flush_sync();
    Scene::focused()
        .expect("a focused scene")
        .label
        .set("main".into());
    flush_sync();
    let texts: Vec<String> = probe
        .find_by_kind("day.label")
        .iter()
        .map(|(_, w)| w.text.clone())
        .collect();
    assert_eq!(texts, ["main", "main", "hit", "hit"]);
}

// ---------------------------------------------------------------------------
// Window identity (docs/windows.md): a New Window describes itself like the app,
// and `window_title` names a window after what it shows.
// ---------------------------------------------------------------------------

#[test]
fn a_new_window_inherits_the_app_title() {
    // An untitled window is absent from the macOS Window menu, shows a blank tab, and reaches
    // the iPad app switcher and the Android recents card with no label, so File ▸ New Window
    // opening one is not a cosmetic problem. It describes itself like the app that opened it.
    let probe = boot_titled("Day Rise", || label("main").any());
    day_core::register_new_window(|| label("second").any());
    let handle = day_core::open_new_window().expect("a builder is registered");
    flush_sync();

    assert!(handle.is_open());
    assert_eq!(probe.windows().len(), 1);
    assert_eq!(probe.windows()[0].title, "Day Rise");
}

#[test]
fn window_title_names_the_window_it_is_built_into() {
    let primary_name = Signal::global(String::from("primary"));
    let second_name = Signal::global(String::from("second"));
    let probe = boot_titled("App", move || {
        day_core::window_title(move || primary_name.read());
        label("main").any()
    });
    day_core::open_window(win_options("placeholder", 300.0, 200.0), move || {
        day_core::window_title(move || second_name.read());
        label("in window").any()
    });
    flush_sync();
    assert_eq!(probe.windows()[0].title, "second");

    // Reactive, and window-scoped: writing one window's title source leaves the other alone.
    // (The primary's title is the toolkit's window, not a `probe.windows()` entry; what
    // matters here is that the secondary did not follow it.)
    second_name.set(String::from("Item 6"));
    flush_sync();
    assert_eq!(probe.windows()[0].title, "Item 6");

    probe.clear_log();
    primary_name.set(String::from("Welcome"));
    flush_sync();
    assert_eq!(
        probe.windows()[0].title,
        "Item 6",
        "the primary's title binding retitled the secondary window"
    );
    // The primary is an ordinary window and must be retitlable too. `probe.windows()` lists only
    // the secondaries, so the duty log is where that shows, and a backend that searches only its
    // secondary list drops this silently, which is what day-toolkit-appkit did.
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.starts_with("set_window_title") && l.contains("Welcome")),
        "the primary window was never asked to retitle: {:?}",
        probe.log()
    );
}

// ---------------------------------------------------------------------------------------------
// Resizable windows (docs/size-classes.md). Every mobile platform now resizes app windows freely,
// so the geometry a window reports is live data rather than a launch constant, and the two
// things that can go wrong with it are invisible to a screenshot: a window reading another
// window's size, and a re-present that rebuilds pages instead of re-homing them.
// ---------------------------------------------------------------------------------------------

/// A nav whose presentation is left automatic, so it follows whatever class its window is in.
fn adaptive_shell() -> AnyPiece {
    nav(Signal::new("one".to_string()))
        .item("one", "One", || label("one-content"))
        .item("two", "Two", || label("two-content"))
        .any()
}

#[test]
fn two_windows_hold_two_size_classes_at_once() {
    // The whole reason the signal is keyed by window root. One process can show a narrow window
    // beside a wide one (Stage Manager, iPad split view, Android split-screen, two desktop
    // windows), and a single global would lay the second one out for the first one's size.
    let probe = boot(adaptive_shell);
    day_core::open_window(
        win_options("second", 1200.0, 800.0).key("second"),
        adaptive_shell,
    );
    flush_sync();
    let secondary = day_core::windows::window_root_by_key("second").expect("the second window");

    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(Size::new(390.0, 844.0)),
    );
    probe.resize_window(probe.windows()[0].node, Size::new(1200.0, 800.0));
    flush_sync();

    assert_eq!(
        day_core::size_class().map(|c| c.width),
        Some(day_spec::WidthClass::Compact),
        "the primary took the second window's class"
    );
    assert_eq!(
        day_core::window_size_class(secondary).map(|c| c.width),
        Some(day_spec::WidthClass::Large),
        "the second window took the primary's class"
    );
}

#[test]
fn resizing_one_window_leaves_the_others_class_alone() {
    // What `DayHolderView` got wrong on ios-uikit: it reported every scene's geometry against the
    // primary window's node and re-framed the primary's root view, so dragging a secondary
    // window's edge re-bucketed the wrong window. Both windows still look plausible afterwards,
    // which is why this is a test rather than a screenshot.
    let probe = boot(adaptive_shell);
    day_core::open_window(
        win_options("second", 1200.0, 800.0).key("second"),
        adaptive_shell,
    );
    flush_sync();
    let secondary = day_core::windows::window_root_by_key("second").expect("the second window");
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(Size::new(390.0, 844.0)),
    );
    flush_sync();
    let before = day_core::size_class();

    probe.resize_window(probe.windows()[0].node, Size::new(700.0, 900.0));
    flush_sync();

    assert_eq!(
        day_core::size_class(),
        before,
        "resizing the second window changed the first window's class"
    );
    assert_eq!(
        day_core::window_size_class(secondary).map(|c| c.width),
        Some(day_spec::WidthClass::Medium),
        "the resized window never reported its own new class"
    );
}

#[test]
fn the_soft_keyboard_does_not_change_the_size_class() {
    // A landscape tablet (1365×706) raising its keyboard: ArkUI, Android and UIKit shrink the
    // root to what the keyboard leaves (339 tall), and bucketing that made the tablet a
    // landscape phone. Net Skip then swapped to its phone toolbar while the user typed, which
    // rebuilt the address field, which dropped the keyboard, which swapped back (Net Skip run
    // 42882241938, harmony-arkui tablet).
    let probe = boot(adaptive_shell);
    let tablet = Size::new(1365.0, 706.0);
    let typing = Size::new(1365.0, 339.0);
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(tablet),
    );
    flush_sync();
    let at_rest = day_core::size_class();
    assert_eq!(
        at_rest.map(|c| c.height),
        Some(day_spec::HeightClass::Medium)
    );

    // From inside a tree call, as UIKit delivers it: resigning a field posts the keyboard
    // notification synchronously while Day holds the tree, and a note that borrowed the tree
    // again panicked there and lost the resize report after it (day run 42913522360).
    day_core::with_tree(|_| {
        day_core::note_keyboard_overlap(
            day_spec::WINDOW_NODE,
            typing,
            tablet.height - typing.height,
        );
    });
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(typing),
    );
    flush_sync();
    assert_eq!(
        day_core::size_class(),
        at_rest,
        "the keyboard's shrink re-bucketed the window"
    );

    // The keyboard goes away; a later resize to the same short size for any other reason (a
    // split-screen drag) buckets as reported.
    day_core::note_keyboard_overlap(day_spec::WINDOW_NODE, tablet, 0.0);
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(tablet),
    );
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(typing),
    );
    flush_sync();
    assert_eq!(
        day_core::size_class().map(|c| c.height),
        Some(day_spec::HeightClass::Compact),
        "a short window stopped being compact once the keyboard was noted and gone"
    );

    // A secondary window's note applies to that window alone.
    day_core::open_window(
        win_options("second", 1365.0, 706.0).key("second"),
        adaptive_shell,
    );
    flush_sync();
    let secondary = day_core::windows::window_root_by_key("second").expect("the second window");
    let node = probe.windows()[0].node;
    day_core::note_keyboard_overlap(node, typing, tablet.height - typing.height);
    probe.resize_window(node, typing);
    flush_sync();
    assert_eq!(
        day_core::window_size_class(secondary).map(|c| c.height),
        Some(day_spec::HeightClass::Medium),
        "the second window's keyboard shrink re-bucketed it"
    );
}

#[test]
fn a_resize_within_one_class_notifies_nothing() {
    // Dragging a window edge in Android desktop windowing delivers a resize per frame. Only a
    // bucket change may notify, or every frame of that drag would re-present the navigation.
    let probe = boot(adaptive_shell);
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(Size::new(700.0, 900.0)),
    );
    flush_sync();
    let runs = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let seen = runs.clone();
    day_reactive::Scope::root().enter(|| {
        day_reactive::Effect::new(move || {
            let _ = day_core::size_class();
            seen.set(seen.get() + 1);
        });
    });
    flush_sync();
    let baseline = runs.get();

    for w in [710.0, 750.0, 800.0, 839.0] {
        probe.emit(
            day_spec::WINDOW_NODE,
            day_spec::Event::WindowResized(Size::new(w, 900.0)),
        );
    }
    flush_sync();
    assert_eq!(
        runs.get(),
        baseline,
        "a resize inside one bucket woke a reader of the class"
    );

    // …and crossing 840 does.
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(Size::new(900.0, 900.0)),
    );
    flush_sync();
    assert!(
        runs.get() > baseline,
        "crossing the 840 breakpoint did not notify"
    );
}

#[test]
fn a_window_that_crosses_a_breakpoint_re_presents_without_rebuilding() {
    // The promise re-presenting exists for: the host changes shape, the pages do not. A rebuild
    // would drop every scroll offset, text selection and focused field, and would pass a
    // screenshot check while doing it, which is why the walkthroughs assert surviving state too.
    let builds = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let counted = builds.clone();
    let probe = boot(move || {
        let counted2 = counted.clone();
        nav(Signal::new("one".to_string()))
            .item("one", "One", move || {
                counted.set(counted.get() + 1);
                label("one-content")
            })
            .item("two", "Two", move || {
                counted2.set(counted2.get() + 1);
                label("two-content")
            })
            .any()
    });
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(Size::new(1200.0, 800.0)),
    );
    flush_sync();
    let after_wide = builds.get();
    assert!(after_wide > 0, "no page was ever built");

    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(Size::new(390.0, 844.0)),
    );
    flush_sync();
    probe.emit(
        day_spec::WINDOW_NODE,
        day_spec::Event::WindowResized(Size::new(1200.0, 800.0)),
    );
    flush_sync();
    assert_eq!(
        builds.get(),
        after_wide,
        "crossing the breakpoint rebuilt the page instead of re-homing it"
    );
}

#[test]
fn menu_id_and_checked_survive_lowering_and_a_reactive_reinstall() {
    fn view_items() -> Vec<(Option<String>, Option<bool>)> {
        fn walk(items: &[day_spec::MenuItem], out: &mut Vec<(Option<String>, Option<bool>)>) {
            for it in items {
                match it {
                    day_spec::MenuItem::Action { id, checked, .. } => {
                        out.push((id.clone(), *checked));
                    }
                    day_spec::MenuItem::Submenu { items, .. } => walk(items, out),
                    day_spec::MenuItem::Separator => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&day_core::menu::app_menu_model(), &mut out);
        out
    }
    let probe = boot(|| label("main").any());
    let grid = Signal::new(true);
    // The state the mark shows is read here, so `app_menu` re-lowers on every change
    // (docs/menus.md), the whole reason a backend never flips a check itself.
    app_menu(move || {
        vec![sub_menu(
            "View",
            vec![
                menu_item("Grid")
                    .id(day_core::id!(view_grid))
                    .checked(grid.get()),
                menu_item("Ruler")
                    .id(day_core::id!(view_ruler))
                    .checked(false),
                menu_item("Zoom In").id(day_core::id!(view_zoom)),
            ],
        )]
    });
    flush_sync();

    assert_eq!(
        view_items(),
        vec![
            (Some("view_grid".into()), Some(true)),
            (Some("view_ruler".into()), Some(false)),
            // An item that never called `.checked` stays a plain command and reserves no mark.
            (Some("view_zoom".into()), None),
        ]
    );

    // The mark follows the signal, and the ids do not move with it, which is why they exist:
    // a label carrying a tick would be a different string on either side of this.
    grid.set(false);
    flush_sync();
    assert_eq!(
        view_items(),
        vec![
            (Some("view_grid".into()), Some(false)),
            (Some("view_ruler".into()), Some(false)),
            (Some("view_zoom".into()), None),
        ]
    );
    drop(probe);
}

#[test]
fn measure_text_asks_the_toolkit_once_per_distinct_string() {
    let probe = boot(|| label("main").any());
    day_core::clear_text_metrics_cache();
    let before = probe.log().len();
    let count = |p: &MockProbe| {
        p.log()[before..]
            .iter()
            .filter(|l| l.starts_with("measure_text"))
            .count()
    };

    let font = day_spec::CanvasFont::default();
    // The shape a chart's axis has: the same handful of labels, every frame.
    for _frame in 0..20 {
        for label in ["0", "50", "100", "150"] {
            let _ = day_core::measure_text(label, 12.0, &font);
        }
    }
    assert_eq!(
        count(&probe),
        4,
        "80 measurements of 4 distinct strings must cross into the toolkit 4 times"
    );
    let s = day_core::text_metrics_cache_stats();
    assert_eq!((s.hits, s.misses, s.entries), (76, 4, 4));

    // Every part of the key is part of the identity: a different size, weight, slant or family
    // is a different measurement, and none of them may answer for another.
    let _ = day_core::measure_text("0", 13.0, &font);
    let _ = day_core::measure_text(
        "0",
        12.0,
        &day_spec::CanvasFont {
            weight: Some(day_spec::FontWeight::Bold),
            ..Default::default()
        },
    );
    let _ = day_core::measure_text(
        "0",
        12.0,
        &day_spec::CanvasFont {
            italic: true,
            ..Default::default()
        },
    );
    let _ = day_core::measure_text(
        "0",
        12.0,
        &day_spec::CanvasFont {
            family: Some("Day Sans".into()),
            ..Default::default()
        },
    );
    assert_eq!(count(&probe), 8, "each key component must miss on its own");

    // A cached measurement is the toolkit's own answer, not a re-derivation.
    let m = day_core::measure_text("100", 12.0, &font);
    assert_eq!(m, day_spec::TextMetrics::approximate("100", 12.0));

    // Clearing drops the entries and measures afresh; the counters keep running.
    day_core::clear_text_metrics_cache();
    assert_eq!(day_core::text_metrics_cache_stats().entries, 0);
    let _ = day_core::measure_text("0", 12.0, &font);
    assert_eq!(count(&probe), 9);
    drop(probe);
}

#[test]
fn the_metrics_cache_holds_two_generations_and_stops_growing() {
    let probe = boot(|| label("main").any());
    day_core::clear_text_metrics_cache();
    let font = day_spec::CanvasFont::default();
    // Far past one generation: the cap is per generation and two are live, so the ceiling is
    // twice it; a text tool measuring a new string every keystroke must not grow without end.
    for i in 0..5_000 {
        let _ = day_core::measure_text(&format!("s{i}"), 12.0, &font);
    }
    let s = day_core::text_metrics_cache_stats();
    assert!(s.entries <= 1024, "held {} entries", s.entries);
    assert_eq!(s.hits, 0, "5000 distinct strings share no measurement");
    drop(probe);
}

#[test]
fn a_second_font_holds_its_own_entries_beside_the_first() {
    let probe = boot(|| label("main").any());
    day_core::clear_text_metrics_cache();
    let a = day_spec::CanvasFont::default();
    let b = day_spec::CanvasFont {
        family: Some("Day Serif".into()),
        ..Default::default()
    };
    // The Canvas page's shape: four specimens, then the same four in another family.
    for f in [&a, &b] {
        for _ in 0..2 {
            for t in ["specimen", "Bold", "Italic", "Bold Italic"] {
                let _ = day_core::measure_text(t, 20.0, f);
            }
        }
    }
    let s = day_core::text_metrics_cache_stats();
    assert_eq!((s.hits, s.misses, s.entries), (8, 8, 8));
    drop(probe);
}

#[test]
fn a_stamp_encodes_as_one_prefix_its_points_and_one_template() {
    use day_spec::OpCode::*;
    use day_spec::{Color, DrawOp, Paint, Point, Rect, Shape, Stamp};
    // Seven points: two full coordinate records and a third carrying three, padded.
    let at: Vec<Point> = (0..7)
        .map(|i| Point::new(f64::from(i), f64::from(i) * 2.0))
        .collect();
    let ops = vec![DrawOp::Stamp(Box::new(Stamp {
        shape: Shape::Ellipse(Rect::new(-3.0, -3.0, 6.0, 6.0)),
        at: at.clone(),
        paint: Paint::Solid(Color::BLACK.into()),
        stroke: None,
    }))];
    let (nums, texts) = day_spec::encode_ops(&ops);
    assert!(texts.is_empty(), "an ellipse template carries no payload");
    let codes: Vec<day_spec::OpCode> = nums
        .chunks(9)
        .map(|r| day_spec::OpCode::from_wire(r[0]).expect("known code"))
        .collect();
    assert_eq!(
        codes,
        vec![Stamp, StampPoints, StampPoints, FillEllipse],
        "prefix, ceil(7/4) = 2 coordinate records, then the template"
    );
    // The header's count is what a decoder trims the padding by.
    assert_eq!(nums[1], 7.0);
    // Coordinates fill each record edge to edge, the last one padded with zeros.
    let read: Vec<Point> = nums[9..9 + 18]
        .chunks(9)
        .flat_map(|r| (0..4).map(move |i| Point::new(r[1 + i * 2], r[2 + i * 2])))
        .take(7)
        .collect();
    assert_eq!(read, at);
    // The second record holds points 4..6 and one padded pair in its last two slots.
    assert_eq!(&nums[25..27], &[0.0, 0.0], "tail is padded");

    // One op, whatever the count: this is what the variant exists for.
    let big = vec![DrawOp::Stamp(Box::new(Stamp {
        shape: Shape::Rect(Rect::new(-1.0, -1.0, 2.0, 2.0)),
        at: (0..50_000).map(|i| Point::new(f64::from(i), 0.0)).collect(),
        paint: Paint::Solid(Color::BLACK.into()),
        stroke: None,
    }))];
    assert_eq!(big.len(), 1);
    // …and the wire is a quarter of what fifty thousand individual records would be.
    let (wire, _) = day_spec::encode_ops(&big);
    assert!(wire.len() < 50_000 * 9 / 3, "{} wire numbers", wire.len());
}

#[test]
fn list_activation_is_independent_and_uses_current_rows() {
    let selections = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let activations = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let selected = selections.clone();
    let activated = activations.clone();
    let source = std::rc::Rc::new(std::cell::Cell::new(None));
    let source_out = source.clone();
    let probe = boot(move || {
        let rows = Signal::new(vec!["a".to_owned(), "b".to_owned()]);
        source_out.set(Some(rows));
        list(
            items(move || rows.get(), |s: &String| s.clone()),
            |row: ItemSlot<String, String>| label(move || row.get()),
        )
        .on_select(move |key| selected.borrow_mut().push(key))
        .id(day_core::id!(activatable_list))
        .on_activate(move |key| activated.borrow_mut().push(key))
    });
    let node = node_id(&probe, "day.list", 0);
    probe.emit(node, Event::SelectionChanged(1));
    flush_sync();
    assert_eq!(&*selections.borrow(), &["b"]);
    assert!(activations.borrow().is_empty());
    source.get().unwrap().set(vec!["b".into(), "a".into()]);
    flush_sync();
    probe.emit(node, Event::ListActivated(1));
    probe.emit(node, Event::ListActivated(99));
    probe.emit(node, Event::ListActivated(1));
    flush_sync();
    assert_eq!(&*activations.borrow(), &["a", "a"]);
    assert_eq!(&*selections.borrow(), &["b"]);
}

#[test]
fn button_icons_seed_content_and_update_without_replacing_the_control() {
    let state = std::rc::Rc::new(std::cell::Cell::new(None));
    let saved = state.clone();
    let probe = boot(move || {
        let playing = day_reactive::Signal::new(false);
        saved.set(Some(playing));
        row((
            button(move || if playing.get() { "Pause" } else { "Play" })
                .padding(4.0)
                .icon(move || {
                    if playing.get() {
                        day_spec::VectorName::from_static("pause_fill").symbol()
                    } else {
                        day_spec::VectorName::from_static("play_fill").symbol()
                    }
                })
                .icon_only()
                .action(move || playing.set(!playing.get())),
            button(move || if playing.get() { "Playing" } else { "Stopped" }),
            button("Artwork")
                .padding(4.0)
                .image(day_spec::ImageName::from_static("cover")),
        ))
    });
    let buttons = probe.find_by_kind("day.button");
    assert_eq!(buttons.len(), 3);
    let player = buttons.iter().find(|(_, w)| w.text == "Play").unwrap();
    assert!(
        !probe
            .log()
            .iter()
            .any(|l| !l.starts_with("realize ") && (l.contains("content=") || l.contains("title="))),
        "realization must not be followed by a redundant content/title patch: {:?}", probe.log()
    );
    probe.clear_log();
    probe.emit(NodeId(player.1.node), Event::Pressed);
    flush_sync();
    assert!(state.get().unwrap().get());
    let log = probe.log();
    assert_eq!(log.iter().filter(|l| l.contains("content=")).count(), 1);
    assert_eq!(
        log.iter().filter(|l| l.contains("title=")).count(),
        1,
        "plain buttons keep using ButtonPatch::Title"
    );
    assert!(
        log.iter()
            .any(|l| l.contains("pause_fill") && l.contains("icon_only: true"))
    );
    assert!(
        probe
            .find_by_kind("day.button")
            .iter()
            .any(|(_, w)| w.node == player.1.node && w.text == "Pause")
    );
    assert!(
        !log.iter()
            .any(|l| l.starts_with("realize ") || l.starts_with("release "))
    );
}

/// A PNG signature with nothing behind it: the mock reads the magic numbers, not the pixels,
/// so this is a decodable image as far as any assertion here is concerned (docs/images.md).
fn png_bytes() -> std::sync::Arc<Vec<u8>> {
    std::sync::Arc::new(vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13,
    ])
}

#[test]
fn decoding_bytes_answers_with_what_the_image_is_and_releases_on_drop() {
    let out = std::rc::Rc::new(std::cell::RefCell::new(None));
    let sink = out.clone();
    let probe = boot(move || {
        let sink = sink.clone();
        button("load")
            .action(move || {
                let sink = sink.clone();
                day_core::task(async move {
                    *sink.borrow_mut() = Some(day_core::decode_image(png_bytes()).await);
                });
            })
            .id(day_core::id!(load))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();

    let decoded = out.borrow_mut().take().expect("the decode answered");
    let bitmap = decoded.expect("PNG bytes decode");
    let info = bitmap.info();
    assert_eq!(info.format, Some(day_spec::ImageFormat::Png));
    assert_eq!(
        info.pixels,
        Size::new(day_mock::MOCK_IMAGE_W, day_mock::MOCK_IMAGE_H)
    );
    assert_eq!(info.scale, 1.0, "decoded bytes carry no density");
    // The toolkit knows it by the id day-core minted, and answers about it synchronously.
    assert_eq!(
        day_core::with_tree(|t| t.image_info(bitmap.id())),
        Some(info)
    );

    // Dropping the last handle releases it in the toolkit, which is what the handle is for.
    probe.clear_log();
    let id = bitmap.id();
    drop(bitmap);
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l == &format!("release_image #{}", id.0)),
        "{:?}",
        probe.log()
    );
    assert_eq!(day_core::with_tree(|t| t.image_info(id)), None);
}

/// The last handle can die inside the tree's borrow (a removed node's handler may own it),
/// and the release must wait for the borrow to end rather than panic on a re-borrow.
#[test]
fn a_bitmap_dropped_inside_the_tree_borrow_releases_once_the_borrow_ends() {
    let out = std::rc::Rc::new(std::cell::RefCell::new(None));
    let sink = out.clone();
    let probe = boot(move || {
        let sink = sink.clone();
        button("load")
            .action(move || {
                let sink = sink.clone();
                day_core::task(async move {
                    *sink.borrow_mut() = Some(day_core::decode_image(png_bytes()).await);
                });
            })
            .id(day_core::id!(load))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();
    let bitmap = out.borrow_mut().take().expect("answered").expect("decodes");
    let id = bitmap.id();
    probe.clear_log();
    // Held while the tree is borrowed: this used to panic on the re-borrow.
    day_core::with_tree(|_| drop(bitmap));
    // The drop queued the release, and the pump `with_tree` runs on its way out drained it.
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l == &format!("release_image #{}", id.0)),
        "{:?}",
        probe.log()
    );
    assert_eq!(day_core::with_tree(|t| t.image_info(id)), None);
}

/// An encode keeps its source alive: asking for an export and then dropping the handle is fine,
/// because the future holds a clone until it has answered.
#[test]
fn an_encode_outlives_the_handle_it_was_asked_of() {
    let out = std::rc::Rc::new(std::cell::RefCell::new(None));
    let sink = out.clone();
    let probe = boot(move || {
        let sink = sink.clone();
        button("go")
            .action(move || {
                let sink = sink.clone();
                day_core::task(async move {
                    let bitmap = day_core::decode_image(png_bytes()).await.expect("decodes");
                    let export = bitmap.encode(day_spec::EncodeSpec::default());
                    drop(bitmap);
                    *sink.borrow_mut() = Some(export.await);
                });
            })
            .id(day_core::id!(go))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();
    let bytes = out
        .borrow_mut()
        .take()
        .expect("answered")
        .expect("the encode still had its source");
    assert_eq!(
        day_spec::ImageFormat::sniff(&bytes),
        Some(day_spec::ImageFormat::Png)
    );
}

/// A canvas draws a decoded image by its handle, never by its bytes.
///
/// This is the whole reason `DrawOp::Image` carries a `BitmapId`: a canvas re-records on every
/// tracked read, so a buffer in the op would hand the backend a megabyte to compare, and
/// re-decode, on every frame. The app decodes once and draws a number.
#[test]
fn a_canvas_draws_a_decoded_image_by_its_handle() {
    let probe = boot(|| {
        let img: Signal<Option<day_core::Bitmap>> = Signal::new(None);
        column((
            button("load")
                .action(move || {
                    day_core::task(async move {
                        if let Ok(bitmap) = day_core::decode_image(png_bytes()).await {
                            img.set(Some(bitmap));
                        }
                    });
                })
                .id(day_core::id!(load)),
            canvas(move |d, size| {
                if let Some(bitmap) = img.get() {
                    d.image(&bitmap, day_spec::Rect::from_size(size));
                }
            })
            .frame(120.0, 90.0),
        ))
        .any()
    });

    // Nothing to draw before the decode answers: the canvas records no image rather than a
    // placeholder for one.
    assert!(
        probe.find_by_kind("day.canvas")[0].1.ops.is_empty(),
        "{:?}",
        probe.find_by_kind("day.canvas")[0].1.ops
    );

    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();

    let ops = probe.find_by_kind("day.canvas")[0].1.ops.clone();
    match ops.first() {
        Some(day_spec::DrawOp::Image {
            image,
            rect,
            opacity,
            source,
        }) => {
            // The id is the one the toolkit minted for these bytes, and the rect is the
            // canvas's size the draw closure was handed.
            assert_eq!(
                day_core::with_tree(|t| t.image_info(*image)).map(|i| i.pixels),
                Some(Size::new(day_mock::MOCK_IMAGE_W, day_mock::MOCK_IMAGE_H))
            );
            assert_eq!(rect.size, Size::new(120.0, 90.0));
            assert_eq!(*opacity, 1.0);
            // `image` is the whole-bitmap form: no region.
            assert_eq!(*source, None);
        }
        other => panic!("expected an image op, got {other:?}"),
    }
}

/// A canvas draws one region of a decoded image: the sprite-sheet form, where the op carries the
/// cell in the bitmap's own pixels and the toolkit scales that cell into the rect.
#[test]
fn a_canvas_draws_one_region_of_a_decoded_image() {
    let probe = boot(|| {
        let img: Signal<Option<day_core::Bitmap>> = Signal::new(None);
        column((
            button("load")
                .action(move || {
                    day_core::task(async move {
                        if let Ok(bitmap) = day_core::decode_image(png_bytes()).await {
                            img.set(Some(bitmap));
                        }
                    });
                })
                .id(day_core::id!(load)),
            canvas(move |d, _size| {
                if let Some(bitmap) = img.get() {
                    let cell = day_spec::Rect::new(1.0, 2.0, 2.0, 1.0);
                    d.image_region(&bitmap, cell, day_spec::Rect::new(10.0, 20.0, 40.0, 20.0));
                    d.image_region_with_opacity(
                        &bitmap,
                        cell,
                        day_spec::Rect::new(50.0, 20.0, 40.0, 20.0),
                        0.25,
                    );
                }
            })
            .frame(120.0, 90.0),
        ))
        .any()
    });

    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();

    let ops = probe.find_by_kind("day.canvas")[0].1.ops.clone();
    let id = match ops.first() {
        Some(day_spec::DrawOp::Image { image, .. }) => *image,
        other => panic!("expected an image op, got {other:?}"),
    };
    let cell = day_spec::Rect::new(1.0, 2.0, 2.0, 1.0);
    assert_eq!(
        ops,
        vec![
            day_spec::DrawOp::Image {
                image: id,
                rect: day_spec::Rect::new(10.0, 20.0, 40.0, 20.0),
                opacity: 1.0,
                source: Some(cell),
            },
            day_spec::DrawOp::Image {
                image: id,
                rect: day_spec::Rect::new(50.0, 20.0, 40.0, 20.0),
                opacity: 0.25,
                source: Some(cell),
            },
        ]
    );
    // The region is in pixels of THIS bitmap; the mock decode is a fixed-size image, and the
    // cell sits inside it, so the shared clamp keeps it whole. A cell past the edge keeps only
    // the part inside, landing where the mapping puts it, and one wholly outside draws nothing.
    let px = Size::new(day_mock::MOCK_IMAGE_W, day_mock::MOCK_IMAGE_H);
    let dest = day_spec::Rect::new(10.0, 20.0, 40.0, 20.0);
    assert_eq!(
        day_spec::clamp_image_source(cell, dest, px),
        Some((cell, dest))
    );
    assert_eq!(
        day_spec::clamp_image_source(day_spec::Rect::new(px.width - 1.0, 0.0, 4.0, 1.0), dest, px),
        Some((
            day_spec::Rect::new(px.width - 1.0, 0.0, 1.0, 1.0),
            day_spec::Rect::new(10.0, 20.0, 10.0, 20.0)
        ))
    );
    assert_eq!(
        day_spec::clamp_image_source(day_spec::Rect::new(px.width, 0.0, 4.0, 1.0), dest, px),
        None
    );
}

#[test]
fn undecodable_bytes_answer_decode_rather_than_a_handle_to_nothing() {
    let out = std::rc::Rc::new(std::cell::RefCell::new(None));
    let sink = out.clone();
    let probe = boot(move || {
        let sink = sink.clone();
        button("load")
            .action(move || {
                let sink = sink.clone();
                day_core::task(async move {
                    let bytes = std::sync::Arc::new(b"not an image".to_vec());
                    *sink.borrow_mut() = Some(day_core::decode_image(bytes).await);
                });
            })
            .id(day_core::id!(load))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();
    assert_eq!(
        out.borrow_mut().take().expect("answered").err(),
        Some(day_spec::ImageError::Decode)
    );
}

#[test]
fn encoding_honors_the_format_list_and_refuses_the_rest() {
    let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = out.clone();
    let probe = boot(move || {
        let sink = sink.clone();
        button("go")
            .action(move || {
                let sink = sink.clone();
                day_core::task(async move {
                    let bitmap = day_core::decode_image(png_bytes()).await.expect("decode");
                    let jpeg = bitmap
                        .encode(day_spec::EncodeSpec {
                            format: day_spec::ImageFormat::Jpeg,
                            quality: Some(0.8),
                            ..Default::default()
                        })
                        .await;
                    let webp = bitmap
                        .encode(day_spec::EncodeSpec {
                            format: day_spec::ImageFormat::Webp,
                            ..Default::default()
                        })
                        .await;
                    sink.borrow_mut().push(jpeg);
                    sink.borrow_mut().push(webp);
                });
            })
            .id(day_core::id!(go))
            .any()
    });
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();

    let answers = out.borrow();
    assert_eq!(answers.len(), 2, "both encodes answered");
    let jpeg = answers[0].as_ref().expect("JPEG is in the format list");
    assert_eq!(
        day_spec::ImageFormat::sniff(jpeg),
        Some(day_spec::ImageFormat::Jpeg),
        "what came back round-trips through the sniffer"
    );
    assert_eq!(
        answers[1].as_ref().err(),
        Some(&day_spec::ImageError::Encode),
        "a format outside `encode_formats` is refused, not substituted"
    );
    assert!(day_core::image_encode_formats().contains(&day_spec::ImageFormat::Png));
}

/// The swatch the export tests record: two ops, so a recording is easy to assert on.
fn export_swatch(d: &mut Draw, size: Size) {
    d.fill(
        day_spec::Shape::Rect(day_spec::Rect::new(0.0, 0.0, size.width, size.height)),
        day_spec::Color::rgb(1.0, 0.0, 0.0),
    );
    d.fill(
        day_spec::Shape::Ellipse(day_spec::Rect::new(10.0, 10.0, 20.0, 20.0)),
        day_spec::Color::rgb(1.0, 1.0, 1.0),
    );
}

#[test]
fn a_recorded_drawing_holds_what_a_canvas_would_replay() {
    let size = Size::new(120.0, 80.0);
    let drawing = Drawing::record(size, export_swatch);
    let mut d = Draw::new();
    export_swatch(&mut d, size);
    assert_eq!(drawing.ops(), d.ops());
    assert_eq!(drawing.size(), size);

    // Recording is untracked: a signal read inside it subscribes nothing, so recording from a
    // binding cannot make that binding follow the drawing's data.
    let _probe = boot(|| label("idle").any());
    let reads = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = reads.clone();
    let data = Signal::new(1.0);
    day_reactive::Effect::new(move || {
        count.set(count.get() + 1);
        let _ = Drawing::record(size, |d, s| {
            if data.get() > 0.0 {
                export_swatch(d, s);
            }
        });
    });
    let before = reads.get();
    data.set(2.0);
    flush_sync();
    assert_eq!(reads.get(), before, "the recording subscribed to `data`");
}

#[test]
fn rendering_a_drawing_answers_a_bitmap_at_the_export_scale() {
    let out = std::rc::Rc::new(std::cell::RefCell::new(None));
    let sink = out.clone();
    let probe = boot(move || {
        let sink = sink.clone();
        button("export")
            .action(move || {
                let sink = sink.clone();
                day_core::task(async move {
                    let drawing = Drawing::record(Size::new(120.5, 80.0), export_swatch);
                    *sink.borrow_mut() = Some(drawing.to_bitmap(2.0).await);
                });
            })
            .id(day_core::id!(export))
            .any()
    });
    assert!(canvas_exports().bitmap);
    assert!(canvas_exports().png());
    assert!(
        !canvas_exports().pdf,
        "the mock has no PDF writer, like ArkUI and the web"
    );
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();

    let bitmap = out
        .borrow_mut()
        .take()
        .expect("the render answered")
        .expect("the mock renders bitmaps");
    let info = bitmap.info();
    // 120.5 points at 2× rounds the partial pixel up.
    assert_eq!(info.pixels, Size::new(241.0, 160.0));
    assert_eq!(info.scale, 2.0);
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.starts_with(&format!("render_bitmap #{} 2 ops", bitmap.id().0))),
        "{:?}",
        probe.log()
    );
    // A rendered bitmap is a Bitmap like any decode: the toolkit knows it, and the last handle
    // releases it.
    let id = bitmap.id();
    assert_eq!(day_core::with_tree(|t| t.image_info(id)), Some(info));
    drop(bitmap);
    assert_eq!(day_core::with_tree(|t| t.image_info(id)), None);
}

#[test]
fn export_refuses_bad_sizes_and_missing_writers_before_the_toolkit_runs() {
    let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = out.clone();
    let probe = boot(move || {
        let sink = sink.clone();
        button("export")
            .action(move || {
                let sink = sink.clone();
                day_core::task(async move {
                    let empty = Drawing::record(Size::new(0.0, 10.0), export_swatch);
                    let huge = Drawing::record(Size::new(9_000.0, 9_000.0), export_swatch);
                    let fine = Drawing::record(Size::new(10.0, 10.0), export_swatch);
                    let png = fine.to_png(1.0).await;
                    let answers = vec![
                        empty.to_bitmap(1.0).await.err(),
                        huge.to_bitmap(1.0).await.err(),
                        fine.to_pdf().await.err(),
                        PdfDocument::new().render().await.err(),
                        png.err(),
                    ];
                    *sink.borrow_mut() = answers;
                });
            })
            .id(day_core::id!(export))
            .any()
    });
    probe.clear_log();
    probe.emit(node_id(&probe, "day.button", 0), Event::Pressed);
    flush_sync();
    let answers = out.borrow();
    assert_eq!(
        *answers,
        vec![
            Some(ExportError::Invalid),
            Some(ExportError::TooLarge {
                width: 9_000,
                height: 9_000
            }),
            Some(ExportError::Unsupported),
            Some(ExportError::Unsupported),
            None,
        ]
    );
    // Only the one valid bitmap reached the toolkit.
    let renders = probe
        .log()
        .iter()
        .filter(|l| l.starts_with("render_bitmap"))
        .count();
    assert_eq!(renders, 1, "{:?}", probe.log());
}

#[test]
fn an_image_piece_carries_bytes_and_swaps_them_without_realizing_again() {
    let state = std::rc::Rc::new(std::cell::Cell::new(None));
    let out = state.clone();
    let probe = boot(move || {
        let source = Signal::new(day_spec::ImageSource::Named("logo".to_string()));
        out.set(Some(source));
        image(source).id(day_core::id!(shot)).any()
    });
    let images = probe.find_by_kind("day.image");
    assert_eq!(images.len(), 1);
    let node = images[0].1.node;
    assert_eq!(
        images[0].1.text, "logo",
        "a name reaches the backend as a name"
    );

    probe.clear_log();
    let bytes = png_bytes();
    let len = bytes.len();
    state
        .get()
        .unwrap()
        .set(day_spec::ImageSource::Bytes(bytes));
    flush_sync();

    assert!(
        probe
            .find_by_kind("day.image")
            .iter()
            .any(|(_, w)| w.node == node && w.text == format!("bytes:{len}")),
        "the same view now draws the bytes: {:?}",
        probe.log()
    );
    assert!(
        !probe
            .log()
            .iter()
            .any(|l| l.starts_with("realize ") || l.starts_with("release ")),
        "swapping the source patches in place rather than rebuilding: {:?}",
        probe.log()
    );
}

#[test]
fn reusable_command_shares_state_and_guards_every_dispatch_path() {
    fn menu_action() -> day_spec::MenuItem {
        let day_spec::MenuItem::Submenu { items, .. } = day_core::menu::app_menu_model().remove(0)
        else {
            panic!()
        };
        items.into_iter().next().unwrap()
    }
    let enabled = Signal::new(true);
    let on = Signal::new(false);
    let title = Signal::new("Enable grid".to_string());
    let calls = Signal::new(0usize);
    let command = Command::new(day_core::id!(grid), title, move || {
        calls.update(|n| *n += 1);
        on.update(|v| *v = !*v);
    })
    .enabled(enabled)
    .checked(on)
    .icon(day_spec::VectorName::from_static("star").symbol())
    .shortcut(Shortcut::primary("g"));
    let menu = command.clone();
    let bar = command.clone();
    let button = command.clone();
    let probe = boot(move || {
        app_menu(move || vec![sub_menu("View", vec![menu.menu_item()])]);
        column((
            button.button(),
            button.button().id(day_core::id!(grid_second)),
        ))
        .toolbar(move || vec![bar.toolbar_item().id(day_core::id!(grid_toolbar))])
    });
    let day_spec::MenuItem::Action {
        action,
        checked,
        shortcut,
        ..
    } = menu_action()
    else {
        panic!()
    };
    assert_eq!(checked, Some(false));
    assert_eq!(shortcut, Some(Shortcut::primary("g")));
    day_core::dispatch_menu_action(action);
    flush_sync();
    assert!(on.get());
    assert_eq!(calls.get(), 1);
    let bar = day_core::toolbar::toolbar_model()
        .into_iter()
        .find(|i| i.id == "grid_toolbar")
        .unwrap();
    assert_eq!(bar.kind, day_spec::ToolbarItemKind::Toggle { on: true });
    day_core::toolbar::dispatch_toolbar_value(bar.action, &ToolbarValue::On(false));
    flush_sync();
    assert!(!on.get());
    let bar = day_core::toolbar::toolbar_model()
        .into_iter()
        .find(|i| i.id == "grid_toolbar")
        .unwrap();
    day_core::toolbar::dispatch_toolbar_value(bar.action, &ToolbarValue::On(false));
    flush_sync();
    assert_eq!(
        calls.get(),
        2,
        "setting the existing check must not toggle it again"
    );
    let widget = probe.find_by_kind("day.button")[0].1.clone();
    probe.emit(NodeId(widget.node), Event::Pressed);
    flush_sync();
    assert_eq!(calls.get(), 3);

    title.set("Disable grid".into());
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.button")
            .iter()
            .all(|(_, w)| w.text == "Disable grid")
    );
    assert_matches!(menu_action(), day_spec::MenuItem::Action { label, checked: Some(true), .. } if label == "Disable grid");
    assert_eq!(
        day_core::toolbar::toolbar_model()
            .iter()
            .find(|i| i.id == "grid_toolbar")
            .unwrap()
            .label,
        "Disable grid"
    );

    let day_spec::MenuItem::Action { action, .. } = menu_action() else {
        panic!()
    };
    let bar = day_core::toolbar::toolbar_model()
        .into_iter()
        .find(|i| i.id == "grid_toolbar")
        .unwrap();
    // Defer presentation updates: every adapter must guard the still-enabled UI snapshot.
    day_reactive::batch(|| {
        enabled.set(false);
        assert!(!command.invoke());
        day_core::dispatch_menu_action(action);
        day_core::toolbar::dispatch_toolbar_value(bar.action, &ToolbarValue::On(false));
        probe.emit(NodeId(widget.node), Event::Pressed);
    });
    flush_sync();
    assert_eq!(calls.get(), 3);
    let bar = day_core::toolbar::toolbar_model()
        .into_iter()
        .find(|i| i.id == "grid_toolbar")
        .unwrap();
    assert!(!bar.enabled);
    assert_eq!(bar.kind, day_spec::ToolbarItemKind::Toggle { on: true });
}

#[test]
fn reusable_command_does_not_outlive_its_owner_or_cross_window_state() {
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let owner = Scope::child();
    let first = owner.enter(|| {
        let count = Signal::new(0);
        let calls = calls.clone();
        Command::new(day_core::id!(increment), "Increment", move || {
            count.update(|n| *n += 1);
            calls.set(count.get());
        })
        .enabled(move || count.get() < 2)
    });
    let other_count = Signal::new(0);
    let second = Command::new(day_core::id!(increment), "Increment", move || {
        other_count.update(|n| *n += 1);
    });
    let clone = first.clone();
    assert!(first.invoke());
    assert!(clone.invoke());
    assert!(!first.invoke());
    assert_eq!(other_count.get(), 0);
    assert!(second.invoke());
    assert_eq!(other_count.get(), 1);
    owner.dispose();
    assert!(!clone.invoke()); // must not read the disposed captured signal
    assert!(!clone.is_enabled());
    assert_eq!(calls.get(), 2);
}

#[test]
fn reusable_command_definition_captures_owner_only_when_built() {
    let calls = Signal::new(0);
    let id = day_core::id!(deferred_command, String::from("owned"));
    let defining_scope = Scope::child();
    // A boxed handler is deliberately not Clone. Cloning the handle must share it.
    let action: Box<dyn Fn()> = Box::new(move || calls.update(|n| *n += 1));
    // The command is built in the scope that owns it; the defining scope's disposal is
    // irrelevant to a value that was never created inside it.
    defining_scope.dispose();

    let owner = Scope::child();
    let command: Command =
        owner.enter(|| Command::new(id.clone(), "Increment", action).checked(true));
    drop(id); // `new` owns the id, independently of the caller’s cloned typed value
    assert_eq!(command.id(), "deferred_command:owned");
    let clone = command.clone();
    assert!(command.invoke());
    assert!(clone.invoke());
    assert_eq!(calls.get(), 2);

    owner.dispose();
    assert!(!clone.invoke());
    assert!(!clone.is_enabled());
    assert_eq!(clone.label(), "");
    assert_eq!(clone.is_checked(), Some(false));
    assert_eq!(calls.get(), 2);
}

#[test]
fn reusable_command_checked_toolbar_restores_rejected_native_toggle() {
    let command = Command::new(day_core::id!(fixed), "Fixed", || {}).checked(false);
    let _probe = boot(move || label("main").toolbar(move || vec![command.toolbar_item()]));
    let item = day_core::toolbar::toolbar_model()
        .into_iter()
        .find(|i| i.id == "fixed")
        .unwrap();
    day_core::toolbar::dispatch_toolbar_value(item.action, &ToolbarValue::On(true));
    flush_sync();
    assert_eq!(
        day_core::toolbar::toolbar_model()
            .iter()
            .find(|i| i.id == "fixed")
            .unwrap()
            .kind,
        day_spec::ToolbarItemKind::Toggle { on: false }
    );
}

/// `routes!` takes a display title per variant (what a `nav_stack` shows in the bar), and a
/// variant without one shows its key.
#[test]
fn routes_macro_titles_default_to_the_key() {
    day_pieces::routes! {
        enum Demo { Basics => "basics" ("Basic grids"), Stress => "stress" }
    }
    use day_pieces::Route;
    assert_eq!(Demo::Basics.key(), "basics");
    assert_eq!(Demo::Basics.title(), "Basic grids");
    assert_eq!(Demo::Stress.title(), "stress");
    assert_eq!(Demo::from_key("basics"), Some(Demo::Basics));
}

#[test]
fn single_line_labels_stay_one_line_when_text_changes() {
    let text = Signal::new("A long publication title repeated several times".to_owned());
    let probe = boot(move || {
        column((
            label(move || text.get())
                .padding(2.)
                .single_line()
                .width(90.)
                .id(day_core::id!(one_line)),
            label("A long publication title repeated several times").width(90.),
        ))
    });
    let labels = probe.find_by_kind("day.label");
    assert!(!labels[0].1.flag);
    assert!(labels[1].1.flag);
    assert!(labels[0].1.frame.size.height < labels[1].1.frame.size.height);
    text.set("An even longer title that changes when this list cell is recycled".into());
    flush_sync();
    let labels = probe.find_by_kind("day.label");
    assert!(!labels[0].1.flag);
    assert!(labels[0].1.frame.size.height <= day_mock::MOCK_LINE_H);
}

#[test]
fn list_selection_applies_on_mount_and_remount() {
    let visible = Signal::new(true);
    let selection = Signal::new(vec![1usize]);
    let probe = boot(move || {
        when(
            move || visible.get(),
            move || {
                list(
                    items(
                        || vec!["first".to_string(), "second".to_string()],
                        |s: &String| s.clone(),
                    ),
                    |slot: ItemSlot<String, String>| label(move || slot.get()),
                )
                .selected_rows(move || selection.get())
            },
        )
    });
    let selected_patches = || {
        probe
            .log()
            .iter()
            .filter(|line| line.contains("list selected [1]"))
            .count()
    };
    assert_eq!(
        selected_patches(),
        1,
        "an existing model selection must reach the first native table"
    );
    visible.set(false);
    flush_sync();
    visible.set(true);
    flush_sync();
    assert_eq!(
        selected_patches(),
        2,
        "a remounted table must restore the same selection"
    );
    selection.set(vec![]);
    flush_sync();
    assert!(
        probe
            .log()
            .iter()
            .any(|line| line.contains("list selected []"))
    );
}

#[test]
fn list_editing_mode_patches_on_change_only() {
    let editing = Signal::new(true);
    let probe = boot(move || {
        list(
            items(|| vec!["first".to_string()], |s: &String| s.clone()),
            |slot: ItemSlot<String, String>| label(move || slot.get()),
        )
        .editing(move || editing.get())
    });
    let patches = |on: bool| {
        probe
            .log()
            .iter()
            .filter(|line| line.contains(&format!("list editing {on}")))
            .count()
    };
    // The initial state rides the props; only a change becomes a patch.
    assert_eq!(patches(true), 0);
    editing.set(false);
    flush_sync();
    assert_eq!(patches(false), 1);
    editing.set(true);
    flush_sync();
    assert_eq!(patches(true), 1);
}

#[test]
fn automatic_list_rows_report_a_changed_height() {
    let tall = Signal::new(false);
    let probe = boot(move || {
        let rows = move |slot: ItemSlot<String, String>| {
            column((
                label(move || slot.get()),
                when(move || tall.get(), || label("More")),
            ))
        };
        column((
            list(
                items(|| vec!["first".to_string()], |s: &String| s.clone()),
                rows,
            )
            .row_height(RowHeight::Automatic)
            .id(day_core::id!(automatic))
            .height(100.0),
            list(
                items(|| vec!["second".to_string()], |s: &String| s.clone()),
                rows,
            )
            .row_height(RowHeight::Uniform(40.0))
            .id(day_core::id!(uniform))
            .height(100.0),
        ))
    });
    let resized = || {
        probe
            .log()
            .iter()
            .filter(|line| line.contains("list row-size-invalidated"))
            .count()
    };
    let lists = probe.find_by_kind("day.list");
    for (i, (host, _)) in lists.iter().enumerate() {
        probe.list_bind(*host, 0, MockHandle(100_000 + i as u64));
    }
    flush_sync();
    // The first layout rides the bind: the host reads `cell_height` itself.
    assert_eq!(resized(), 0);
    tall.set(true);
    flush_sync();
    // Only the self-sizing row grew; the uniform one keeps its declared height.
    assert_eq!(resized(), 1);
    tall.set(false);
    flush_sync();
    assert_eq!(resized(), 2);
}

#[test]
fn nav_icon_progress_updates_without_rebuilding_rows_and_remaps_after_filtering() {
    let current = Signal::new(Option::<String>::None);
    let rows = Signal::new(vec!["a".to_string(), "b".to_string()]);
    let active = Signal::new(vec![(Some("b".to_string()), None)]);
    let probe = boot(move || {
        nav(current)
            .style(NavStyle::Sidebar)
            .icon_progress(move || active.get())
            .items(nav_items(
                move || rows.get(),
                |name: &String| item(name.clone(), name.clone()),
            ))
            .destination(|_: &Option<String>| label("Fixture page"))
    });
    let menu = probe.find_by_kind("day.nav_menu")[0].0;
    assert!(
        probe
            .log()
            .iter()
            .any(|op| op.contains("icon_progress=[(1, None)]"))
    );
    probe.clear_log();
    active.set(vec![(Some("b".into()), Some(0.5))]);
    flush_sync();
    let log = probe.log();
    assert!(
        log.iter()
            .any(|op| op.contains("icon_progress=[(1, Some(0.5))]"))
    );
    assert!(
        !log.iter()
            .any(|op| op.contains("menu items=") || op.starts_with("create "))
    );
    assert_eq!(probe.widget(menu).text, "a|b");
    probe.clear_log();
    // A label/icon/count update can recreate native rows without moving the active
    // key. Progress must be reapplied even though its indices and fractions match.
    rows.set(vec!["renamed-a".into(), "b".into()]);
    flush_sync();
    assert!(
        probe
            .log()
            .iter()
            .any(|op| op.contains("icon_progress=[(1, Some(0.5))]"))
    );
    probe.clear_log();
    rows.set(vec!["b".into()]);
    flush_sync();
    assert!(
        probe
            .log()
            .iter()
            .any(|op| op.contains("icon_progress=[(0, Some(0.5))]"))
    );
    probe.clear_log();
    active.set(vec![]);
    flush_sync();
    assert!(probe.log().iter().any(|op| op.contains("icon_progress=[]")));
    assert!(!probe.log().iter().any(|op| op.contains("menu items=")));
}

#[test]
fn nav_badge_spinner_updates_without_rebuilding_rows_and_remaps_after_filtering() {
    let current = Signal::new(Option::<String>::None);
    let rows = Signal::new(vec!["a".to_string(), "b".to_string()]);
    let active = Signal::new(vec![Some("b".to_string())]);
    let probe = boot(move || {
        nav(current)
            .style(NavStyle::Sidebar)
            .badge_spinner(move || active.get())
            .items(nav_items(
                move || rows.get(),
                |name: &String| item(name.clone(), name.clone()).badge("7"),
            ))
            .destination(|_: &Option<String>| label("Fixture page"))
    });
    let menu = probe.find_by_kind("day.nav_menu")[0].0;
    let sent = |probe: &MockProbe, rows: &str| {
        probe
            .log()
            .iter()
            .any(|op| op.contains(&format!("badge_spinner={rows}")))
    };
    assert!(sent(&probe, "[1]"));
    probe.clear_log();
    // A second key starts: one patch, the rows stay as they are.
    active.set(vec![Some("b".into()), Some("a".into())]);
    flush_sync();
    assert!(sent(&probe, "[0, 1]"));
    assert!(
        !probe
            .log()
            .iter()
            .any(|op| op.contains("menu items=") || op.starts_with("create "))
    );
    assert_eq!(probe.widget(menu).text, "a|b");
    probe.clear_log();
    // Filtering moves the active key to another index, after the row patch.
    active.set(vec![Some("b".into())]);
    rows.set(vec!["b".into()]);
    flush_sync();
    assert!(sent(&probe, "[0]"));
    probe.clear_log();
    // A key with no row is dropped, and an empty set takes every spinner away.
    active.set(vec![Some("gone".into())]);
    flush_sync();
    assert!(sent(&probe, "[]"));
    assert!(!probe.log().iter().any(|op| op.contains("menu items=")));
}

#[test]
fn nav_row_activation_reports_the_rows_key_and_leaves_selection_to_the_click() {
    let current = Signal::new(Option::<String>::None);
    let rows = Signal::new(vec!["a".to_string(), "b".to_string()]);
    let activated = Signal::new(Vec::<Option<String>>::new());
    let probe = boot(move || {
        nav(current)
            .style(NavStyle::Sidebar)
            .on_activate(move |key: &Option<String>| {
                activated.update(|seen| seen.push(key.clone()));
            })
            .items(nav_items(
                move || rows.get(),
                |name: &String| item(name.clone(), name.clone()),
            ))
            .destination(|_: &Option<String>| label("Fixture page"))
    });
    let menu = NodeId(probe.find_by_kind("day.nav_menu")[0].1.node);
    probe.emit(menu, Event::ListActivated(1));
    flush_sync();
    assert_eq!(activated.get_untracked(), [Some("b".to_string())]);
    // Activation alone does not select: the toolkit's first click does that.
    assert_eq!(current.get_untracked(), None);
    // The index follows the rows as they are now, and one past the end is ignored.
    rows.set(vec!["b".into()]);
    flush_sync();
    probe.emit(menu, Event::ListActivated(0));
    probe.emit(menu, Event::ListActivated(1));
    flush_sync();
    assert_eq!(
        activated.get_untracked(),
        [Some("b".to_string()), Some("b".to_string())]
    );
}

#[test]
fn list_viewport_reports_update_the_bound_signal() {
    let visible = Signal::new(0..0);
    let probe = boot(move || {
        list(items(|| vec![1, 2, 3], |n| *n), |slot| {
            label(move || slot.get().to_string())
        })
        .visible_rows(visible)
    });
    let (host, _) = probe.find_by_kind("day.list").into_iter().next().unwrap();
    // A host that reports only its first visible row: the range holds that row.
    probe.list_first_visible(host, 2);
    day_core::pump_events();
    assert_eq!(visible.get_untracked(), 2..3);
    probe.list_first_visible(host, 2);
    day_core::pump_events();
    assert_eq!(visible.get_untracked(), 2..3);
}

#[test]
fn nav_sidebar_reorder_keeps_fixed_sections_and_selected_route() {
    let selected = Signal::new(Some("feed:b".to_string()));
    let feeds = Signal::new(vec![
        "feed:a".to_string(),
        "feed:b".to_string(),
        "feed:c".to_string(),
    ]);
    let activity = Signal::new(Vec::<(Option<String>, Option<f64>)>::new());
    let probe = boot(move || {
        nav(selected)
            .icon_progress(move || activity.get())
            .style(NavStyle::Sidebar)
            .section(
                "Fixture smart feeds",
                item("today".to_string(), "Fixture today").page(|| label("Fixture today page")),
            )
            .section(
                "Fixture feeds",
                nav_items(move || feeds.get(), |key| item(key.clone(), key.clone())),
            )
            .destination(|_| label("Fixture feed page"))
            .item("settings".to_string(), "Fixture settings", || {
                label("Fixture settings page")
            })
            .reorder_items(
                |key: &Option<String>| key.as_deref().is_some_and(|k| k.starts_with("feed:")),
                move |from, to| {
                    feeds.update(|rows| {
                        let from = rows.iter().position(|k| Some(k) == from.as_ref()).unwrap();
                        let to = rows.iter().position(|k| Some(k) == to.as_ref()).unwrap();
                        let moved = rows.remove(from);
                        rows.insert(to, moved);
                    });
                },
            )
    });
    let host = probe.find_by_kind("day.list")[0].0;
    // The row's own gesture may consume a native tap before the list cell can
    // select it (Android). It must select a different destination too.
    probe.list_bind(host, 1, MockHandle(9301));
    probe.list_bind(host, 4, MockHandle(9302));
    let row = day_core::with_tree(|tree| tree.find_by_id("sidebar:item%3Atoday").unwrap());
    probe.emit(
        day_core::rnode_to_id(row),
        Event::Tap(day_spec::Point::new(20.0, 18.0)),
    );
    flush_sync();
    assert_eq!(selected.get_untracked().as_deref(), Some("today"));
    let row = day_core::with_tree(|tree| tree.find_by_id("sidebar:item%3Afeed%3Ab").unwrap());
    probe.emit(
        day_core::rnode_to_id(row),
        Event::Tap(day_spec::Point::new(20.0, 18.0)),
    );
    flush_sync();
    assert_eq!(selected.get_untracked().as_deref(), Some("feed:b"));
    let before = reload_count(&probe);
    activity.set(vec![(Some("feed:b".into()), Some(0.5))]);
    flush_sync();
    assert_eq!(
        reload_count(&probe),
        before,
        "progress repaints without a list reload"
    );
    assert_eq!(probe.list_can_move(host, 3, 5), 5);
    assert_eq!(
        probe.list_can_move(host, 3, 1),
        -1,
        "smart feeds stay pinned"
    );
    assert_eq!(probe.list_can_move(host, 3, 2), -1, "headers stay pinned");
    assert_eq!(probe.list_can_move(host, 3, 6), -1, "settings stays pinned");
    assert!(probe.list_move(host, 3, 5));
    assert_eq!(feeds.get_untracked(), ["feed:b", "feed:c", "feed:a"]);
    assert_eq!(selected.get_untracked().as_deref(), Some("feed:b"));
    assert_eq!(probe.list_can_move(host, 5, 3), 3);
    assert!(probe.list_move(host, 5, 3));
    assert_eq!(feeds.get_untracked(), ["feed:a", "feed:b", "feed:c"]);
    assert_eq!(selected.get_untracked().as_deref(), Some("feed:b"));
}

#[test]
fn nav_reorder_unsupported_preserves_navigation_menu() {
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_no_nav_reorder(true);
    let selected = Signal::new(Some("first".to_string()));
    day_core::launch_with(mock, WindowOptions::default(), move || {
        nav(selected)
            .style(NavStyle::Sidebar)
            .item("first".to_string(), "Fixture first", || label("First page"))
            .item("second".to_string(), "Fixture second", || {
                label("Second page")
            })
            .reorder_items(|_| true, |_, _| panic!("Navigation cannot be reordered"))
            .any()
    });
    assert_eq!(probe.find_by_kind("day.nav_menu").len(), 1);
    assert!(probe.find_by_kind("day.list").is_empty());
}

#[test]
fn native_nav_reorder_keeps_the_sidebar_and_moves_by_its_event() {
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_native_nav_reorder(true);
    let selected = Signal::new(Some("feed:b".to_string()));
    let feeds = Signal::new(vec![
        "feed:a".to_string(),
        "feed:b".to_string(),
        "feed:c".to_string(),
    ]);
    day_core::launch_with(mock, WindowOptions::default(), move || {
        nav(selected)
            .style(NavStyle::Sidebar)
            .item("today".to_string(), "Fixture today", || label("Today page"))
            .section(
                "Fixture feeds",
                nav_items(move || feeds.get(), |key| item(key.clone(), key.clone())),
            )
            .destination(|_| label("Fixture feed page"))
            .reorder_items(
                |key: &Option<String>| key.as_deref().is_some_and(|k| k.starts_with("feed:")),
                move |from, to| {
                    feeds.update(|rows| {
                        let from = rows.iter().position(|k| Some(k) == from.as_ref()).unwrap();
                        let to = rows.iter().position(|k| Some(k) == to.as_ref()).unwrap();
                        let moved = rows.remove(from);
                        rows.insert(to, moved);
                    });
                },
            )
            .any()
    });
    // The sidebar stays the toolkit's own, with the feed rows marked movable.
    let menus = probe.find_by_kind("day.nav_menu");
    assert_eq!(menus.len(), 1);
    assert!(probe.find_by_kind("day.list").is_empty());
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.contains("movable=[false, true, true, true]")),
        "{:?}",
        probe.log()
    );
    assert!(
        !probe.log().iter().any(|l| l.contains("regroup")),
        "reorder_items alone never regroups"
    );
    // The toolkit's drop: item 1 (feed:a) takes item 3's place (feed:c).
    let node = node_id(&probe, "day.nav_menu", 0);
    probe.emit(node, Event::ListReorder { from: 1, to: 3 });
    flush_sync();
    assert_eq!(feeds.get_untracked(), ["feed:b", "feed:c", "feed:a"]);
    assert_eq!(selected.get_untracked().as_deref(), Some("feed:b"));
    // A fixed row never moves, whatever a toolkit reports.
    probe.emit(node, Event::ListReorder { from: 0, to: 2 });
    flush_sync();
    assert_eq!(feeds.get_untracked(), ["feed:b", "feed:c", "feed:a"]);
    // dayscript's `reorder` reaches it under the stand-in list's name and rows, the section
    // header counted: 0 today, 1 [Fixture feeds], 2 feed:b, 3 feed:c, 4 feed:a.
    let menu = day_core::with_tree(|t| t.find_by_id("nav_reorder_list")).expect("addressable");
    assert_eq!(day_core::list_try_reorder(menu, 4, 2), Ok(2));
    flush_sync();
    assert_eq!(feeds.get_untracked(), ["feed:a", "feed:b", "feed:c"]);
    assert!(
        day_core::list_try_reorder(menu, 2, 0).is_err(),
        "today stays first"
    );
    assert!(
        day_core::list_try_reorder(menu, 2, 1).is_err(),
        "the header stays put"
    );
}

/// One feed of the regroup fixtures: its key and the collection it sits in.
type FixtureFeed = (&'static str, &'static str);

/// What a regroup fixture saw: every reported drop, in order.
type Drops = std::rc::Rc<std::cell::RefCell<Vec<NavDrop<Option<String>>>>>;

/// Day-News's sidebar shape: `today` above the first header, one `nav_items` block opening a
/// section per collection (`section_id` on each run's first row), and a fixed `Smart` section.
/// A drop moves the feed into the reported collection, before the reported row or at the
/// collection's end, so the next step sees the rows the app would show.
fn regroup_nav(
    selected: Signal<Option<String>>,
    feeds: Signal<Vec<FixtureFeed>>,
    drag: fn(&Option<String>) -> NavDrag,
    drops: Drops,
) -> AnyPiece {
    nav(selected)
        .style(NavStyle::Sidebar)
        .item("today".to_string(), "Fixture today", || label("Today page"))
        .items(nav_items(
            move || {
                let rows = feeds.get();
                (0..rows.len())
                    .map(|i| (rows[i], i == 0 || rows[i - 1].1 != rows[i].1))
                    .collect::<Vec<_>>()
            },
            |((key, collection), first): &(FixtureFeed, bool)| {
                let row = item(key.to_string(), key.to_string());
                if *first {
                    row.section_id(format!("collection:{collection}"), collection.to_string())
                } else {
                    row
                }
            },
        ))
        .section_id(
            "smart",
            "Fixture smart",
            item("starred".to_string(), "Fixture starred").page(|| label("Starred page")),
        )
        .destination(|_| label("Fixture feed page"))
        .regroup_items(drag, move |drop: NavDrop<Option<String>>| {
            drops.borrow_mut().push(drop.clone());
            feeds.update(|rows| {
                let at = |rows: &Vec<FixtureFeed>, key: &Option<String>| {
                    rows.iter().position(|(k, _)| key.as_deref() == Some(*k))
                };
                let Some(from) = at(rows, &drop.moved) else {
                    return;
                };
                let (key, _) = rows.remove(from);
                let collection = match drop.section.as_deref() {
                    Some("collection:news") => "news",
                    Some("collection:tech") => "tech",
                    other => panic!("no such collection: {other:?}"),
                };
                let to = match &drop.before {
                    Some(before) => at(rows, before).unwrap(),
                    None => rows
                        .iter()
                        .rposition(|(_, c)| *c == collection)
                        .map_or(rows.len(), |i| i + 1),
                };
                rows.insert(to, (key, collection));
            });
        })
        .any()
}

#[expect(
    clippy::ref_option,
    reason = "`regroup_items` hands its callback the dragged key as `&Option<String>`"
)]
fn feed_drag_sorted(key: &Option<String>) -> NavDrag {
    if key.as_deref().is_some_and(|k| k.starts_with("feed:")) {
        NavDrag::Regroup
    } else {
        NavDrag::Fixed
    }
}

#[expect(
    clippy::ref_option,
    reason = "`regroup_items` hands its callback the dragged key as `&Option<String>`"
)]
fn feed_drag_free(key: &Option<String>) -> NavDrag {
    if key.as_deref().is_some_and(|k| k.starts_with("feed:")) {
        NavDrag::Reorder
    } else {
        NavDrag::Fixed
    }
}

fn regroup_feeds() -> Vec<FixtureFeed> {
    vec![
        ("feed:a", "news"),
        ("feed:b", "news"),
        ("feed:e", "news"),
        ("feed:c", "tech"),
        ("feed:d", "tech"),
    ]
}

fn fixture_drop(moved: &str, section: &str, before: Option<&str>) -> NavDrop<Option<String>> {
    NavDrop {
        moved: Some(moved.to_string()),
        section: Some(section.to_string()),
        before: before.map(|b| Some(b.to_string())),
    }
}

#[test]
fn nav_regroup_moves_rows_between_sections_on_the_stand_in_list() {
    let selected = Signal::new(Some("feed:b".to_string()));
    let feeds = Signal::new(regroup_feeds());
    let drops: Drops = Rc::default();
    let seen = drops.clone();
    let probe = boot(move || regroup_nav(selected, feeds, feed_drag_sorted, seen));
    let host = probe.find_by_kind("day.list")[0].0;
    let list = day_core::with_tree(|t| t.find_by_id("nav_reorder_list")).expect("addressable");
    // 0 today, 1 [news], 2 a, 3 b, 4 e, 5 [tech], 6 c, 7 d, 8 [smart], 9 starred.
    // The stand-in list's own guard offers the same drops a script makes.
    assert_eq!(probe.list_can_move(host, 2, 5), 5, "into tech");
    assert_eq!(probe.list_can_move(host, 2, 3), -1, "news keeps its order");
    // Down onto a header: that section's first row.
    assert_eq!(day_core::list_try_reorder(list, 2, 5), Ok(5));
    flush_sync();
    assert_eq!(
        drops.borrow().last(),
        Some(&fixture_drop("feed:a", "collection:tech", Some("feed:c")))
    );
    // 0 today, 1 [news], 2 b, 3 e, 4 [tech], 5 a, 6 c, 7 d, 8 [smart], 9 starred.
    // Into the middle of a section: b now sits between a and c.
    assert_eq!(day_core::list_try_reorder(list, 2, 5), Ok(5));
    flush_sync();
    assert_eq!(
        drops.borrow().last(),
        Some(&fixture_drop("feed:b", "collection:tech", Some("feed:c")))
    );
    // 0 today, 1 [news], 2 e, 3 [tech], 4 a, 5 b, 6 c, 7 d, 8 [smart], 9 starred.
    // Up onto a header: the end of the section above it.
    assert_eq!(day_core::list_try_reorder(list, 7, 3), Ok(3));
    flush_sync();
    assert_eq!(
        drops.borrow().last(),
        Some(&fixture_drop("feed:d", "collection:news", None))
    );
    assert_eq!(
        feeds.get_untracked(),
        [
            ("feed:e", "news"),
            ("feed:d", "news"),
            ("feed:a", "tech"),
            ("feed:b", "tech"),
            ("feed:c", "tech"),
        ]
    );
    assert_eq!(drops.borrow().len(), 3);
    assert_eq!(selected.get_untracked().as_deref(), Some("feed:b"));
}

#[test]
fn nav_regroup_denies_sorted_moves_fixed_sections_and_fixed_rows() {
    let selected = Signal::new(Some("feed:b".to_string()));
    let feeds = Signal::new(regroup_feeds());
    let drops: Drops = Rc::default();
    let seen = drops.clone();
    boot(move || regroup_nav(selected, feeds, feed_drag_sorted, seen));
    let list = day_core::with_tree(|t| t.find_by_id("nav_reorder_list")).expect("addressable");
    // 0 today, 1 [news], 2 a, 3 b, 4 e, 5 [tech], 6 c, 7 d, 8 [smart], 9 starred.
    for (from, to, why) in [
        (2, 3, "a sorted row stays out of its own section's order"),
        (2, 2, "nor is it dropped back in place"),
        (2, 8, "the smart section holds a fixed row"),
        (2, 9, "nor between its rows"),
        (2, 0, "the rows above the first header hold a fixed row"),
        (0, 3, "a fixed row never drags"),
        (1, 3, "a header never drags"),
        (2, 10, "out of range"),
    ] {
        assert!(day_core::list_try_reorder(list, from, to).is_err(), "{why}");
        flush_sync();
    }
    assert!(drops.borrow().is_empty());
    assert_eq!(feeds.get_untracked(), regroup_feeds());
}

#[test]
fn nav_regroup_reorder_rows_move_within_their_section() {
    let selected = Signal::new(Some("feed:b".to_string()));
    let feeds = Signal::new(regroup_feeds());
    let drops: Drops = Rc::default();
    let seen = drops.clone();
    boot(move || regroup_nav(selected, feeds, feed_drag_free, seen));
    let list = day_core::with_tree(|t| t.find_by_id("nav_reorder_list")).expect("addressable");
    // 0 today, 1 [news], 2 a, 3 b, 4 e, 5 [tech], 6 c, 7 d, 8 [smart], 9 starred.
    assert_eq!(day_core::list_try_reorder(list, 2, 3), Ok(3));
    flush_sync();
    assert_eq!(
        drops.borrow().as_slice(),
        [fixture_drop("feed:a", "collection:news", Some("feed:e"))]
    );
    // Dropped back where it started: allowed, and nothing to report.
    assert_eq!(day_core::list_try_reorder(list, 2, 2), Ok(2));
    flush_sync();
    assert_eq!(drops.borrow().len(), 1);
    assert_eq!(
        feeds.get_untracked()[..3],
        [("feed:b", "news"), ("feed:a", "news"), ("feed:e", "news")]
    );
}

#[test]
fn nav_regroup_items_overrides_an_earlier_reorder_items() {
    let selected = Signal::new(Some("feed:b".to_string()));
    let drops: Drops = Rc::default();
    let seen = drops.clone();
    boot(move || {
        nav(selected)
            .style(NavStyle::Sidebar)
            .section_id(
                "collection:news",
                "News",
                item("feed:a".to_string(), "a").page(|| label("a")),
            )
            .section_id(
                "collection:tech",
                "Tech",
                item("feed:b".to_string(), "b").page(|| label("b")),
            )
            .reorder_items(|_| true, |_, _| panic!("regroup_items came later"))
            .regroup_items(feed_drag_sorted, move |drop| seen.borrow_mut().push(drop))
    });
    let list = day_core::with_tree(|t| t.find_by_id("nav_reorder_list")).expect("addressable");
    // 0 [news], 1 a, 2 [tech], 3 b: down onto tech's header is tech's first row.
    assert_eq!(day_core::list_try_reorder(list, 1, 2), Ok(2));
    flush_sync();
    assert_eq!(
        drops.borrow().as_slice(),
        [fixture_drop("feed:a", "collection:tech", Some("feed:b"))]
    );
    // Nothing above the first header: no section to drop into there.
    assert!(day_core::list_try_reorder(list, 3, 0).is_err());
}

#[test]
fn native_nav_regroup_marks_sorted_rows_and_moves_by_its_event() {
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.set_native_nav_reorder(true);
    let selected = Signal::new(Some("feed:b".to_string()));
    let feeds = Signal::new(regroup_feeds());
    let drops: Drops = Rc::default();
    let seen = drops.clone();
    day_core::launch_with(mock, WindowOptions::default(), move || {
        regroup_nav(selected, feeds, feed_drag_sorted, seen)
    });
    assert!(probe.find_by_kind("day.list").is_empty());
    assert!(
        probe.log().iter().any(|l| l.contains(
            "movable=[false, true, true, true, true, true, false] regroup \
             sorted=[false, true, true, true, true, true, false]"
        )),
        "{:?}",
        probe.log()
    );
    // Items: 0 today, 1 a, 2 b, 3 e, 4 c, 5 d, 6 starred; sections open at 1, 4 and 6.
    let node = node_id(&probe, "day.nav_menu", 0);
    probe.emit(
        node,
        Event::NavRegroup {
            from: 1,
            section: 4,
            before: Some(5),
        },
    );
    flush_sync();
    assert_eq!(
        drops.borrow().as_slice(),
        [fixture_drop("feed:a", "collection:tech", Some("feed:d"))]
    );
    // Items: 0 today, 1 b, 2 e, 3 c, 4 a, 5 d, 6 starred. Whatever a toolkit reports, the
    // nav holds it to the rules.
    for (from, section, before) in [
        (1, 6, None),    // the smart section holds a fixed row
        (1, 2, None),    // no section starts at e
        (1, 1, Some(2)), // b keeps news's sorted order
        (0, 3, None),    // today never drags
        (1, 3, Some(1)), // `before` is never the moved row
        (1, 3, Some(6)), // nor a row of another section
    ] {
        probe.emit(
            node,
            Event::NavRegroup {
                from,
                section,
                before,
            },
        );
        flush_sync();
    }
    assert_eq!(drops.borrow().len(), 1);
    // dayscript's `reorder` reaches it under the stand-in list's name and rows:
    // 0 today, 1 [news], 2 b, 3 e, 4 [tech], 5 c, 6 a, 7 d, 8 [smart], 9 starred.
    let menu = day_core::with_tree(|t| t.find_by_id("nav_reorder_list")).expect("addressable");
    assert_eq!(day_core::list_try_reorder(menu, 3, 4), Ok(4));
    flush_sync();
    assert_eq!(
        drops.borrow().last(),
        Some(&fixture_drop("feed:e", "collection:tech", Some("feed:c")))
    );
    // 0 today, 1 [news], 2 b, 3 [tech], 4 e, 5 c, 6 a, 7 d, 8 [smart], 9 starred.
    assert!(day_core::list_try_reorder(menu, 4, 5).is_err(), "sorted");
    assert!(
        day_core::list_try_reorder(menu, 4, 8).is_err(),
        "fixed section"
    );
    assert_eq!(drops.borrow().len(), 2);
    assert_eq!(
        feeds.get_untracked(),
        [
            ("feed:b", "news"),
            ("feed:e", "tech"),
            ("feed:c", "tech"),
            ("feed:a", "tech"),
            ("feed:d", "tech"),
        ]
    );
}

// ---------------------------------------------------------------------------
// Window properties (docs/windows.md "Window properties") and the Dock menu (docs/menus.md)
// ---------------------------------------------------------------------------

#[test]
fn window_state_signal_round_trips_through_the_platform() {
    let probe = boot(|| label("main").any());
    let handle = day_core::open_window(win_options("second", 300.0, 200.0), || label("two").any());
    flush_sync();
    let state = handle.state();
    assert_eq!(state.get(), day_spec::WindowState::Normal);

    // An app write is a request: it reaches the toolkit once, and the platform's report settles
    // the signal on the same value without a second request going back out.
    handle.set_state(day_spec::WindowState::Fullscreen);
    flush_sync();
    flush_sync();
    let changes = probe.window_changes();
    assert_eq!(
        changes
            .iter()
            .filter(|(_, c)| matches!(c, day_spec::WindowChange::State(_)))
            .count(),
        1,
        "one request, no echo: {changes:?}"
    );
    assert_eq!(state.get(), day_spec::WindowState::Fullscreen);

    // What the user does on the platform side lands in the signal and is not sent back.
    let node = probe.windows()[0].node;
    probe.emit(
        node,
        Event::WindowStateChanged(day_spec::WindowState::Minimized),
    );
    flush_sync();
    flush_sync();
    assert_eq!(state.get(), day_spec::WindowState::Minimized);
    assert_eq!(
        probe.window_changes().len(),
        changes.len(),
        "a platform report must not become a request"
    );
}

#[test]
fn a_declined_state_request_reads_back_what_the_window_kept() {
    let probe = boot(|| label("main").any());
    let window = day_core::initial_window().expect("the primary is registered");
    let state = window.state();
    probe.set_decline_window_states(true);
    window.set_state(day_spec::WindowState::Fullscreen);
    flush_sync();
    // The request went out to the primary's container...
    assert_matches!(
        probe.window_changes().last(),
        Some((
            _,
            day_spec::WindowChange::State(day_spec::WindowState::Fullscreen)
        ))
    );
    // ...and the platform reporting the state it kept puts the signal back.
    probe.emit(
        day_spec::WINDOW_NODE,
        Event::WindowStateChanged(day_spec::WindowState::Normal),
    );
    flush_sync();
    flush_sync();
    assert_eq!(state.get(), day_spec::WindowState::Normal);
}

#[test]
fn content_protection_reaches_the_window_that_asked() {
    let probe = boot(|| label("main").any());
    let handle =
        day_core::open_window(win_options("vault", 300.0, 200.0), || label("secret").any());
    flush_sync();
    handle.set_content_protected(true);
    let host = probe.windows()[0].handle;
    assert_eq!(
        probe.window_changes().last(),
        Some(&(host, day_spec::WindowChange::ContentProtected(true)))
    );
}

#[test]
fn current_window_is_the_window_being_built() {
    let _probe = boot(|| label("main").any());
    let seen: Rc<RefCell<Option<day_core::WindowHandle>>> = Rc::default();
    let s = seen.clone();
    let handle = day_core::open_window(win_options("second", 300.0, 200.0), move || {
        *s.borrow_mut() = day_core::current_window();
        label("two").any()
    });
    flush_sync();
    let inner = seen
        .borrow()
        .clone()
        .expect("current_window inside a build");
    assert_eq!(
        day_core::windows::window_node_id(&inner),
        day_core::windows::window_node_id(&handle)
    );
}

#[test]
fn a_tab_group_opens_windows_through_its_own_builder() {
    let probe = boot(|| label("main").any());
    day_core::register_new_window_for("document", || label("doc").any());
    let handle = day_core::open_new_window_for_group("document").expect("a group builder");
    flush_sync();
    assert!(handle.is_open());
    let opened = probe.windows();
    assert_eq!(
        opened.last().map(|w| w.tabbing.clone()),
        Some(day_spec::WindowTabbing::Group("document".into()))
    );
    // A group nobody registered falls back to the app's New Window builder: none here.
    assert!(day_core::open_new_window_for_group("other").is_none());
}

#[test]
fn dock_menu_installs_and_dispatches() {
    let probe = boot(|| label("main").any());
    let hits = Rc::new(std::cell::Cell::new(0));
    let h = hits.clone();
    dock_menu(vec![
        menu_item("New Note").action(move || h.set(h.get() + 1)),
        menu_separator(),
        menu_item("Resume Timer").action(|| {}),
    ]);
    assert_eq!(probe.dock_menu(), ["New Note", "—", "Resume Timer"]);
    let model = probe
        .log()
        .iter()
        .any(|l| l.starts_with("set_dock_menu [3 items]"));
    assert!(model, "{:?}", probe.log());
    // Replacing the menu keeps working dispatch for the new closures.
    let h2 = hits.clone();
    dock_menu(vec![
        menu_item("Only").action(move || h2.set(h2.get() + 10)),
    ]);
    assert_eq!(probe.dock_menu(), ["Only"]);
}

#[test]
fn window_drag_region_marks_the_native_view() {
    let probe = boot(|| {
        row((label("Title").id(day_core::id!(title_text)), spacer()))
            .window_drag_region()
            .id(day_core::id!(title_bar))
            .any()
    });
    flush_sync();
    // The row is the region; the label inside it is not.
    let rows = probe.find_by_kind("day.container");
    assert!(
        rows.iter().any(|(h, _)| probe.is_drag_region(h.0)),
        "{:?}",
        probe.log()
    );
    let labels = probe.find_by_kind("day.label");
    assert!(labels.iter().all(|(h, _)| !probe.is_drag_region(h.0)));
}

#[test]
fn status_item_lowers_rebuilds_and_dispatches() {
    let probe = boot(|| label("main").any());
    let paused = Signal::new(false);
    let clicks = Rc::new(std::cell::Cell::new(0));
    let c = clicks.clone();
    let item = status_item("sync", move || {
        let c = c.clone();
        StatusItem::new()
            .title(if paused.get() { "Paused" } else { "Syncing" })
            .tooltip("Sync")
            .menu(vec![menu_item("Pause").action(move || paused.set(true))])
            .on_activate(move || c.set(c.get() + 1))
    });
    flush_sync();
    let items = probe.status_items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Syncing");
    // The click runs the activate closure through the ordinary menu-action door.
    day_core::dispatch_menu_action(items[0].activate);
    assert_eq!(clicks.get(), 1);
    // A menu choice that writes a signal the builder reads rebuilds the item in place.
    let day_spec::MenuItem::Action { action, .. } = &items[0].menu[0] else {
        panic!("a menu action");
    };
    day_core::dispatch_menu_action(*action);
    flush_sync();
    let items = probe.status_items();
    assert_eq!(items.len(), 1, "same id, same item");
    assert_eq!(items[0].title, "Paused");
    item.remove();
    assert_eq!(probe.status_items(), [] as [day_spec::StatusItemSpec; 0]);
}

#[test]
fn status_menu_tracking_preserves_selection_and_reclaims_superseded_handlers() {
    fn action(spec: &day_spec::StatusItemSpec) -> u64 {
        let day_spec::MenuItem::Submenu { items, .. } = &spec.menu[0] else {
            panic!()
        };
        let day_spec::MenuItem::Action { action, .. } = items[0] else {
            panic!()
        };
        action
    }
    // Synthetic repository/run labels: simulate polling while a nested menu is open.
    let probe = boot(|| label("fixture host").any());
    let generation = Signal::new(0);
    let selected = Rc::new(std::cell::Cell::new(usize::MAX));
    let lifetimes = Rc::new(std::cell::RefCell::new(Vec::new()));
    let captured = (selected.clone(), lifetimes.clone());
    let item = status_item("fixture-tracking", move || {
        let run = generation.get();
        let lifetime = Rc::new(());
        captured.1.borrow_mut().push(Rc::downgrade(&lifetime));
        let selected = captured.0.clone();
        StatusItem::new().title(run.to_string()).menu(vec![sub_menu(
            "fixture/repository",
            vec![menu_item(format!("fixture run {run}")).action(move || {
                let _ = &lifetime; // keep it alive for as long as the action is
                selected.set(run);
            })],
        )])
    });
    flush_sync();
    let original = probe.status_items().remove(0);
    let token = day_core::status::begin_menu_tracking(&original.id);
    for run in 1..=3 {
        generation.set(run);
        flush_sync();
        assert_eq!(
            probe.status_items()[0],
            original,
            "open menu must stay still"
        );
    }
    assert!(lifetimes.borrow()[0].upgrade().is_some());
    assert!(lifetimes.borrow()[1].upgrade().is_none());
    assert!(lifetimes.borrow()[2].upgrade().is_none());
    // AppKit's close notification comes before selection. The backend defers end_tracking
    // until after dispatch, so this action still names exactly the run the user saw.
    day_core::dispatch_menu_action(action(&original));
    assert_eq!(selected.get(), 0);
    day_core::status::end_menu_tracking(&original.id, token);
    let latest = probe.status_items().remove(0);
    assert_eq!(latest.title, "3");
    assert!(lifetimes.borrow()[0].upgrade().is_none());
    day_core::dispatch_menu_action(action(&latest));
    assert_eq!(selected.get(), 3);
    item.remove();
    assert!(
        lifetimes
            .borrow()
            .iter()
            .all(|weak| weak.upgrade().is_none())
    );
}

#[test]
fn status_menu_delayed_close_cannot_end_a_new_tracking_session() {
    let probe = boot(|| label("fixture host").any());
    let title = Signal::new("initial");
    let item = status_item("fixture-reopen", move || {
        StatusItem::new().title(title.get())
    });
    flush_sync();
    let first = day_core::status::begin_menu_tracking("fixture-reopen");
    title.set("updated");
    flush_sync();
    let second = day_core::status::begin_menu_tracking("fixture-reopen");
    day_core::status::end_menu_tracking("fixture-reopen", first);
    assert_eq!(probe.status_items()[0].title, "initial");
    day_core::status::end_menu_tracking("fixture-reopen", second);
    assert_eq!(probe.status_items()[0].title, "updated");
    let removed = day_core::status::begin_menu_tracking("fixture-reopen");
    title.set("discarded");
    flush_sync();
    item.remove();
    let replacement = status_item("fixture-reopen", || StatusItem::new().title("replacement"));
    flush_sync();
    day_core::status::end_menu_tracking("fixture-reopen", removed);
    assert_eq!(probe.status_items()[0].title, "replacement");
    replacement.remove();
}

#[test]
fn status_raster_updates_preserve_fallback_and_outlive_the_source_buffer() {
    let probe = boot(|| label("fixture host").any());
    let pixels = Signal::new([255u8, 0, 0, 255].repeat(120 * 36));
    let item = status_item("fixture-grid", move || {
        StatusItem::new()
            .icon(day_spec::VectorName::from_static("arrow_clockwise").symbol())
            .raster(day_spec::StatusImage::rgba(120, 36, 2.0, pixels.get()).unwrap())
            .tooltip("fixture grid")
    });
    flush_sync();
    let before = probe.status_items().remove(0);
    assert_eq!(
        before.raster.as_ref().unwrap().size(),
        Size::new(60.0, 18.0)
    );
    assert!(
        before.icon.is_some(),
        "other backends retain the fallback glyph"
    );
    assert!(!before.template, "runtime pixels keep their colors");
    pixels.set([0u8, 255, 0, 255].repeat(120 * 36));
    flush_sync();
    let after = probe.status_items().remove(0);
    assert_eq!(&after.raster.unwrap().pixels()[..4], &[0, 255, 0, 255]);
    assert_eq!(&before.raster.unwrap().pixels()[..4], &[255, 0, 0, 255]);
    item.remove();
    assert_eq!(probe.status_items(), [] as [day_spec::StatusItemSpec; 0]);
}

#[test]
fn a_status_item_keeps_the_app_running_after_its_last_window() {
    let probe = boot(|| label("main").any());
    let item = status_item("tray", || StatusItem::new().title("T"));
    flush_sync();
    assert!(probe.keep_running(), "{:?}", probe.log());
    // Removing the last item hands the decision back to the platform's rule.
    item.remove();
    assert!(!probe.keep_running());
    // `Always` keeps the process up with nothing shown at all.
    day_core::set_keep_running(day_core::KeepRunning::Always);
    assert!(probe.keep_running());
}

#[test]
fn window_drag_region_on_a_wrapper_reaches_the_view_it_wraps() {
    let probe = boot(|| {
        row((label("Title"), spacer()))
            .padding(8.0)
            .window_drag_region()
            .any()
    });
    flush_sync();
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l.starts_with("set_drag_region #")),
        "{:?}",
        probe.log()
    );
}

#[test]
fn window_property_setters_reach_the_toolkit() {
    let probe = boot(|| label("main").any());
    let w = day_core::initial_window().expect("primary");
    w.set_frame(
        Some(day_spec::Point::new(40.0, 60.0)),
        Some(Size::new(500.0, 400.0)),
    );
    w.set_limits(Some(Size::new(300.0, 200.0)), None);
    w.set_level(day_spec::WindowLevel::Floating);
    w.set_visible(false);
    w.request_attention(day_spec::Attention::Critical);
    let changes: Vec<_> = probe.window_changes().into_iter().map(|(_, c)| c).collect();
    assert!(changes.contains(&day_spec::WindowChange::Level(
        day_spec::WindowLevel::Floating
    )));
    assert!(changes.contains(&day_spec::WindowChange::Visible(false)));
    assert_eq!(
        w.frame(),
        Some(day_spec::Rect::new(40.0, 60.0, 500.0, 400.0)),
        "the frame reads back through the toolkit"
    );
    assert_eq!(day_core::monitors()[0].name, "Mock Display");
}

#[test]
fn run_time_launcher_shortcuts_reach_the_toolkit_and_the_dock_menu() {
    let probe = boot(|| label("main").any());
    day_core::set_launcher_shortcuts(vec![day_spec::LauncherShortcut {
        route: "notes/42".into(),
        label: "Resume Groceries".into(),
    }]);
    assert!(
        probe
            .log()
            .iter()
            .any(|l| l == "set_launcher_shortcuts [1 items]"),
        "{:?}",
        probe.log()
    );
    assert_eq!(probe.dock_menu(), ["Resume Groceries"]);
}

#[test]
fn sidebar_sections_keep_identity_selection_and_absent_collapse_state() {
    // Synthetic repository fixtures; titles deliberately change independently of IDs.
    use std::collections::HashSet;
    let selected = Signal::new("repo:b".to_string());
    let rows = Signal::new(vec!["repo:a".to_string(), "repo:b".to_string()]);
    let title = Signal::new("Fixture owner".to_string());
    let closed = Signal::new(HashSet::from(["absent-owner".to_string()]));
    let changes = Signal::new(Vec::<(String, bool)>::new());
    let probe = boot(move || {
        nav(selected)
            .style(NavStyle::Sidebar)
            .sections(
                Sections::collapsible(closed)
                    .on_change(move |id, open| changes.update(|v| v.push((id, open)))),
            )
            .items(nav_items(
                move || rows.get().into_iter().enumerate().collect::<Vec<_>>(),
                move |(i, key)| {
                    let row = item(key.clone(), key.clone());
                    if *i == 0 {
                        row.section_id("owner", title.get())
                    } else {
                        row
                    }
                },
            ))
            .destination(|_| label("Fixture selected repository"))
    });
    let host = probe.find_by_kind("day.tree")[0].0;
    let node = node_id(&probe, "day.tree", 0);
    let source = probe.state.borrow().tree_sources[&host.0].clone();
    let header = probe.tree_children(host, None)[0];
    assert!((source.section_header)(header));
    probe.emit(node, Event::TreeSelection(vec![header]));
    flush_sync();
    assert_eq!(
        selected.get_untracked(),
        "repo:b",
        "headings are not destinations"
    );
    probe.emit(
        node,
        Event::TreeExpanded {
            token: header,
            expanded: false,
        },
    );
    flush_sync();
    assert_eq!(selected.get_untracked(), "repo:b");
    assert_eq!(
        closed.get_untracked(),
        HashSet::from(["owner".to_string(), "absent-owner".to_string()])
    );
    assert_eq!(changes.get_untracked(), [("owner".to_string(), false)]);
    rows.set(vec!["repo:b".to_string()]);
    title.set("Renamed fixture owner".into());
    flush_sync();
    assert_eq!(
        probe.tree_children(host, None),
        [header],
        "first-child and title changes preserve identity"
    );
    assert!(!(source.expanded)(header));
    rows.set(Vec::new());
    flush_sync();
    assert!(closed.get_untracked().contains("owner"));
    rows.set(vec!["repo:b".to_string()]);
    flush_sync();
    assert_eq!(probe.tree_children(host, None), [header]);
    assert!(!(source.expanded)(header));
    closed.update(|s| {
        s.remove("owner");
    });
    flush_sync();
    assert!((source.expanded)(header));
    assert_eq!(
        changes.get_untracked().len(),
        1,
        "programmatic restore has no callback echo"
    );
}

#[test]
fn tree_native_header_height_survives_rebinding() {
    // Synthetic header: AppKit source-list groups are shorter than ordinary rows.
    let title = Signal::new("Fixture header".to_owned());
    let probe = boot(move || {
        tree(
            day_pieces::branches(|| vec![0], |i: &i32| *i, |_| None::<i32>),
            move |_| {
                row((label(move || title.get()).height(12.0),))
                    .align(VAlign::Center)
                    .grow(Dimension::Both)
            },
        )
        .row_height(RowHeight::Uniform(48.0))
    });
    let host = probe.find_by_kind("day.tree")[0].0;
    let token = probe.tree_children(host, None)[0];
    let cell = MockHandle(9001);
    probe.tree_bind(host, token, cell);
    let source = probe.state.borrow().tree_sources[&host.0].clone();
    (source.layout_cell_size)(cell.0 as day_spec::RawHandle, Size::new(200.0, 20.0));
    let frame = probe.find_by_kind("day.label")[0].1.frame;
    assert!(
        frame.origin.y >= 0.0 && frame.origin.y + frame.size.height <= 20.0,
        "{frame:?}"
    );
    title.set("Renamed fixture header".into());
    flush_sync();
    probe.tree_bind(host, token, cell);
    let rebound = probe.find_by_kind("day.label")[0].1.frame;
    assert_eq!(rebound.origin.y, frame.origin.y);
    assert_eq!(rebound.size.height, frame.size.height);
}

#[test]
fn sidebar_sections_restore_and_persist_stable_ids_without_echo() {
    // Synthetic persistence includes Unicode and separator characters in the stable ID.
    let saved = "9:owner:日6:absent";
    let store = install_store(&[("fixture.sections", saved)]);
    let changes = Signal::new(0);
    let build = move || {
        nav(Signal::new("repo".to_owned()))
            .style(NavStyle::Sidebar)
            .sections(
                Sections::restored("fixture.sections")
                    .on_change(move |_, _| changes.update(|n| *n += 1)),
            )
            .section_id(
                "owner:日",
                "Fixture owner",
                item("repo", "Fixture repository").page(|| label("Fixture detail")),
            )
    };
    let probe = boot(build);
    let host = probe.find_by_kind("day.tree")[0].0;
    let source = probe.state.borrow().tree_sources[&host.0].clone();
    let header = probe.tree_children(host, None)[0];
    assert!(!(source.expanded)(header));
    assert_eq!(changes.get_untracked(), 0);
    probe.emit(
        node_id(&probe, "day.tree", 0),
        Event::TreeExpanded {
            token: header,
            expanded: true,
        },
    );
    flush_sync();
    assert_eq!(store.0.borrow()["fixture.sections"], "6:absent");
    assert_eq!(changes.get_untracked(), 1);
    let probe = boot(build);
    let host = probe.find_by_kind("day.tree")[0].0;
    let source = probe.state.borrow().tree_sources[&host.0].clone();
    assert!((source.expanded)(probe.tree_children(host, None)[0]));
    assert_eq!(
        changes.get_untracked(),
        1,
        "relaunch must not echo an expansion event"
    );
}

#[test]
fn composed_sidebar_header_click_restores_the_leaf_highlight() {
    let mounted = Signal::new(false);
    let selected = Signal::new("repo".to_owned());
    let probe = boot(move || {
        when(
            move || mounted.get(),
            move || {
                nav(selected)
                    .style(NavStyle::Sidebar)
                    .sections(Sections::collapsible(Signal::new(
                        std::collections::HashSet::new(),
                    )))
                    .section_id(
                        "owner",
                        "Fixture owner",
                        item("repo", "Fixture repo").page(|| label("Fixture detail")),
                    )
            },
        )
    });
    probe.state.borrow_mut().emulated_trees = true;
    mounted.set(true);
    flush_sync();
    let node = node_id(&probe, "day.list", 0);
    probe.clear_log();
    probe.emit(node, Event::SelectionChanged(0));
    flush_sync();
    assert_eq!(selected.get_untracked(), "repo");
    assert!(
        probe
            .log()
            .iter()
            .any(|line| line.contains("list selected [1]")),
        "{:?}",
        probe.log()
    );
}

#[test]
fn sidebar_destination_centers_in_native_cell_height() {
    // Synthetic sidebar fixtures exercise the actual destination builder, not a stand-in row.
    let probe = boot(|| {
        nav(Signal::new("repo".to_owned()))
            .style(NavStyle::Sidebar)
            .sections(Sections::collapsible(Signal::new(
                std::collections::HashSet::new(),
            )))
            .section_id(
                "owner",
                "Fixture owner",
                item("repo", "Fixture repository").page(|| label("Fixture detail")),
            )
    });
    let host = probe.find_by_kind("day.tree")[0].0;
    let header = probe.tree_children(host, None)[0];
    let token = probe.tree_children(host, Some(header))[0];
    let cell = MockHandle(9001);
    let source = probe.state.borrow().tree_sources[&host.0].clone();
    probe.tree_bind(host, token, cell);
    for height in [32.0, 44.0] {
        (source.layout_cell_size)(cell.0 as day_spec::RawHandle, Size::new(240.0, height));
        // A native reload/rebind must preserve the alignment too.
        probe.tree_bind(host, token, cell);
        let frame = probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, widget)| widget.text == "Fixture repository")
            .unwrap()
            .1
            .frame;
        assert!(
            (frame.origin.y + frame.size.height / 2.0 - height / 2.0).abs() < 0.01,
            "destination label is not centered in {height}-point native row: {frame:?}"
        );
    }
}

#[test]
fn document_tabs_preserve_resident_identity_and_dispose_only_closed_pages() {
    use std::{cell::RefCell, rc::Rc};
    let tabs = TabSet::<String>::new();
    tabs.open("first".into(), true);
    let built = Rc::new(RefCell::new(Vec::new()));
    let disposed = Rc::new(RefCell::new(Vec::new()));
    let (builds, closes) = (built.clone(), disposed.clone());
    let probe = boot(move || {
        document_tabs(
            tabs,
            "Fixture new tab",
            "Fixture close tab",
            Clone::clone,
            move |key| {
                builds.borrow_mut().push(key.clone());
                let (key, closes) = (key.clone(), closes.clone());
                let title = format!("Fixture page {key}");
                Scope::current().on_cleanup(move || closes.borrow_mut().push(key.clone()));
                label(title)
            },
        )
    });
    let first = probe
        .find_by_kind("day.label")
        .into_iter()
        .find(|(_, w)| w.text == "Fixture page first")
        .unwrap()
        .0;
    tabs.open("second".into(), false);
    flush_sync();
    assert_eq!(tabs.selected().as_deref(), Some("first"));
    assert_eq!(&*built.borrow(), &["first", "second"]);
    tabs.move_to(&"first".into(), 1);
    flush_sync();
    tabs.select(&"second".into());
    flush_sync();
    tabs.select(&"first".into());
    flush_sync();
    assert!(
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(h, _)| *h == first)
    );
    assert!(disposed.borrow().is_empty());
    assert_eq!(built.borrow().len(), 2);
    tabs.close(&"second".into());
    flush_sync();
    assert_eq!(&*disposed.borrow(), &["second"]);
    assert_eq!(tabs.selected().as_deref(), Some("first"));
    tabs.close(&"first".into());
    flush_sync();
    assert_eq!(&*disposed.borrow(), &["second", "first"]);
}

#[test]
fn document_tabs_switch_windows_without_rebuilding_or_disposing_content() {
    use std::{cell::Cell, rc::Rc};
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.state.borrow_mut().native_window_tabs = true;
    let tabs = TabSet::<String>::new();
    tabs.open("fixture-one".into(), true);
    tabs.open("fixture-two".into(), false);
    let native = Signal::new(false);
    let builds = Rc::new(Cell::new(0));
    let disposals = Rc::new(Cell::new(0));
    let (built, disposed) = (builds.clone(), disposals.clone());
    day_core::launch_with(mock, WindowOptions::default(), move || {
        document_tabs(
            tabs,
            "Fixture new",
            "Fixture close",
            Clone::clone,
            move |key| {
                built.set(built.get() + 1);
                let disposed = disposed.clone();
                Scope::current().on_cleanup(move || disposed.set(disposed.get() + 1));
                text_field(Signal::new(key.clone()))
                    .id(day_core::id!(fixture_document, key.clone()))
                    .toolbar(toolbar_button(
                        day_core::id!(fixture_command, key),
                        key.clone(),
                    ))
            },
        )
        .native(move || native.get())
        .any()
    });
    let before = day_core::with_tree(|t| t.find_by_id("fixture_document:fixture-one")).unwrap();
    for _ in 0..3 {
        native.set(true);
        flush_sync();
        assert_eq!(probe.windows().iter().filter(|w| w.open).count(), 2);
        assert_eq!(
            day_core::with_tree(|t| t.find_by_id("fixture_document:fixture-one")),
            Some(before)
        );
        assert_eq!(builds.get(), 2);
        assert_eq!(disposals.get(), 0);
        assert_eq!(
            day_core::toolbar::toolbar_model()
                .iter()
                .filter(|item| item.id.starts_with("fixture_command:"))
                .count(),
            2
        );
        // A native tab click updates selection without sending focus back to the toolkit.
        let focus_count = probe
            .log()
            .iter()
            .filter(|line| line.starts_with("focus_window #"))
            .count();
        let second = probe
            .windows()
            .into_iter()
            .find(|w| w.open && w.title == "fixture-two")
            .unwrap();
        probe.emit(second.node, Event::WindowFocused(true));
        flush_sync();
        assert_eq!(tabs.selected().as_deref(), Some("fixture-two"));
        assert_eq!(
            probe
                .log()
                .iter()
                .filter(|line| line.starts_with("focus_window #"))
                .count(),
            focus_count
        );
        native.set(false);
        flush_sync();
        assert_eq!(
            day_core::with_tree(|t| t.find_by_id("fixture_document:fixture-one")),
            Some(before)
        );
        assert_eq!(probe.windows().iter().filter(|w| w.open).count(), 0);
        assert_eq!(
            day_core::toolbar::toolbar_model()
                .iter()
                .filter(|item| item.id.starts_with("fixture_command:"))
                .count(),
            1
        );
        assert_eq!(builds.get(), 2);
        assert_eq!(disposals.get(), 0);
    }
    native.set(true);
    flush_sync();
    tabs.close(&"fixture-one".into());
    flush_sync();
    assert_eq!(disposals.get(), 1);
    assert_eq!(probe.windows().iter().filter(|w| w.open).count(), 1);
    assert_eq!(tabs.selected().as_deref(), Some("fixture-two"));
    native.set(false);
    flush_sync();
    tabs.close(&"fixture-two".into());
    flush_sync();
    assert_eq!(disposals.get(), 2);
}

#[test]
fn document_tabs_observe_native_order_on_focus_and_close_without_frames() {
    use std::{cell::Cell, rc::Rc};
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.state.borrow_mut().native_window_tabs = true;
    let tabs = TabSet::<String>::new();
    for key in ["fixture-a", "fixture-b", "fixture-c", "fixture-d"] {
        tabs.open(key.into(), false);
    }
    let native = Signal::new(false);
    let builds = Rc::new(Cell::new(0));
    let disposals = Rc::new(Cell::new(0));
    let (built, disposed) = (builds.clone(), disposals.clone());
    let requests = Rc::new(Cell::new(0));
    let requested = requests.clone();
    day_core::launch_with(mock, WindowOptions::default(), move || {
        document_tabs(
            tabs,
            "Fixture new",
            "Fixture close",
            Clone::clone,
            move |key| {
                built.set(built.get() + 1);
                let disposed = disposed.clone();
                Scope::current().on_cleanup(move || disposed.set(disposed.get() + 1));
                label(key.clone()).id(day_core::id!(fixture_document, key))
            },
        )
        .native(move || native.get())
        .on_close(move |_| requested.set(requested.get() + 1))
        .any()
    });
    let frames = Rc::new(Cell::new(0));
    let frame_count = frames.clone();
    day_core::frame::install_frame_requester(move |_, _| {
        frame_count.set(frame_count.get() + 1);
        Box::new(|| {})
    });
    let original = day_core::with_tree(|t| t.find_by_id("fixture_document:fixture-a")).unwrap();
    native.set(true);
    flush_sync();
    let windows = probe.windows();
    let id = |key| windows.iter().find(|w| w.title == key).unwrap().node;
    let (a, b, c, d) = (
        id("fixture-a"),
        id("fixture-b"),
        id("fixture-c"),
        id("fixture-d"),
    );
    // Simulate native reorder plus detachment into a second group. Inter-group positions
    // stay fixed, and each group's order is merged into just its occupied positions.
    probe.state.borrow_mut().window_tab_groups = vec![vec![c, a], vec![d, b]];
    let grouped = probe
        .log()
        .iter()
        .filter(|s| s.starts_with("group_windows"))
        .count();
    probe.emit(c, Event::WindowFocused(true));
    flush_sync();
    assert_eq!(
        tabs.keys(),
        ["fixture-c", "fixture-d", "fixture-a", "fixture-b"]
    );
    assert_eq!(tabs.selected().as_deref(), Some("fixture-c"));
    assert_eq!(
        probe
            .log()
            .iter()
            .filter(|s| s.starts_with("group_windows"))
            .count(),
        grouped
    );
    assert_eq!(
        day_core::with_tree(|t| t.find_by_id("fixture_document:fixture-a")),
        Some(original)
    );
    assert_eq!(builds.get(), 4);
    assert_eq!(disposals.get(), 0);
    assert_eq!(frames.get(), 0, "idle tab windows must not request frames");

    // A close request observes a reorder even without a focus event, but leaves removal
    // to the app. This callback vetoes the close by keeping its key.
    probe.state.borrow_mut().window_tab_groups = vec![vec![a, c], vec![d, b]];
    assert!(!day_core::windows::native_close_requested(c));
    flush_sync();
    assert_eq!(requests.get(), 1);
    assert_eq!(
        tabs.keys(),
        ["fixture-a", "fixture-d", "fixture-c", "fixture-b"]
    );
    assert!(tabs.contains(&"fixture-c".into()));
    assert_eq!(disposals.get(), 0);
    tabs.close(&"fixture-c".into());
    flush_sync();
    assert_eq!(disposals.get(), 1);
    assert_eq!(probe.windows().iter().filter(|w| w.open).count(), 3);
    assert_eq!(frames.get(), 0);
    native.set(false);
    flush_sync();
}

#[test]
fn sidebar_artwork_keeps_color_when_discovered_and_cells_are_recycled() {
    // Synthetic resource names and downloaded paths; the mock does not read image files.
    let icon = Signal::new("fixture-glyph".to_owned());
    let probe = boot(move || {
        nav(Signal::new("fixture".to_owned()))
            .style(NavStyle::Sidebar)
            .sections(Sections::collapsible(Signal::new(
                std::collections::HashSet::new(),
            )))
            .section(
                "Fixture feeds",
                nav_items(
                    move || vec![icon.get()],
                    |name| {
                        item("fixture".to_owned(), "Fixture feed")
                            .icon(name.clone())
                            .badge_icon(name.clone())
                    },
                ),
            )
            .destination(|_| label("Fixture detail"))
    });
    let host = probe.find_by_kind("day.tree")[0].0;
    let header = probe.tree_children(host, None)[0];
    let token = probe.tree_children(host, Some(header))[0];
    let cell = MockHandle(9001);
    probe.tree_bind(host, token, cell);
    let assert_mode = |name: &str, template: bool| {
        let images = probe.find_by_kind("day.image");
        assert_eq!(images.len(), 2, "leading and trailing icons");
        for (_, image) in images {
            assert_eq!(image.text, name);
            assert_eq!(image.flag, template, "{name}");
        }
    };
    assert_mode("fixture-glyph", true);
    for name in [
        "/tmp/fixture-artwork.png",
        "/tmp/fixture-new-artwork.png",
        "fixture-glyph",
    ] {
        icon.set(name.to_owned());
        flush_sync();
        probe.tree_bind(host, token, cell);
        flush_sync();
        assert_mode(name, !std::path::Path::new(name).is_absolute());
    }
}

/// A tap a dayscript step addresses by id reaches that element's own `.on_tap`, and only it:
/// the shape of a launcher grid, where each tile is a decorated column whose `.background`
/// (a native container) sits between the column, which `.id` names, and the handler. A button
/// inside a tappable card takes its own tap, and the card's handler stays out of it.
#[test]
fn scripted_tap_by_id_reaches_only_that_elements_handler() {
    let opened = Signal::new(None::<usize>);
    let (card_taps, button_taps) = (Signal::new(0), Signal::new(0));
    let probe = boot(move || {
        let tile = move |i: usize| {
            column((label(format!("Tile {i}")), label("caption")))
                .spacing(10.0)
                .min_width(120.0)
                .padding(12.0)
                .background(Color::WHITE)
                .corner_radius(20.0)
                .on_tap(move || opened.set(Some(i)))
                .a11y(move |a| a.label(format!("Tile {i}")))
                .id(day_core::id!(tile, i))
                .grow(Dimension::Width)
        };
        column((
            row((tile(0), tile(1), tile(2)))
                .spacing(16.0)
                .fit(RowFit::WrapColumns { run_spacing: 16.0 }),
            column((button("Inner")
                .action(move || button_taps.set(button_taps.get_untracked() + 1))
                .id(day_core::id!(inner_button)),))
            .padding(12.0)
            .background(Color::WHITE)
            .on_tap(move || card_taps.set(card_taps.get_untracked() + 1))
            .id(day_core::id!(card)),
        ))
    });
    let tap = |id: &str| {
        let node = day_core::with_tree(|t| t.find_by_id(id)).expect("the element carries its id");
        day_core::enqueue_event(day_core::rnode_to_id(node), Event::Pressed);
        day_core::enqueue_event(
            day_core::rnode_to_id(node),
            Event::Tap(Point::new(10.0, 10.0)),
        );
        flush_sync();
    };
    for i in [0usize, 2, 1] {
        tap(&format!("tile:{i}"));
        assert_eq!(opened.get(), Some(i), "a tap on tile {i}");
    }
    tap("inner_button");
    assert_eq!((button_taps.get(), card_taps.get()), (1, 0));
    tap("card");
    assert_eq!((button_taps.get(), card_taps.get()), (1, 1));
    drop(probe);
}

#[test]
fn focused_ambient_reacts_when_switching_between_unchanged_windows() {
    let probe = boot(scene_shell);
    let primary = Scene::focused().unwrap();
    primary.label.set("fixture primary".into());
    let observed = Signal::new(String::new());
    day_reactive::bind(
        || Scene::focused().map_or_default(|scene| scene.label.get()),
        move |text| observed.set(text.clone()),
    );
    let second = day_core::open_window(win_options("fixture second", 300.0, 200.0), scene_shell);
    flush_sync();
    assert_eq!(observed.get(), "fresh");
    let node = probe.windows()[0].node;
    probe.emit(node, Event::WindowFocused(false));
    flush_sync();
    assert_eq!(observed.get(), "fixture primary");
    // Explicit activation must update commands even when the OS sends no focus event.
    second.focus();
    flush_sync();
    assert_eq!(observed.get(), "fresh");
}

#[test]
fn dedicated_document_host_stays_hidden_after_last_close_and_reopens() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    day_core::uninstall_tree();
    let (mock, probe) = MockToolkit::new();
    probe.state.borrow_mut().native_window_tabs = true;
    let tabs = TabSet::<String>::new();
    let native = Signal::new(false);
    day_core::launch_with(mock, WindowOptions::default(), move || {
        document_tabs(tabs, "Fixture new", "Fixture close", Clone::clone, |key| {
            label(key.clone())
        })
        .native(move || native.get())
        .hide_when_empty(true)
        .any()
    });
    let last_visibility = || {
        probe
            .window_changes()
            .into_iter()
            .rev()
            .find_map(|(_, change)| {
                if let day_spec::WindowChange::Visible(value) = change {
                    Some(value)
                } else {
                    None
                }
            })
    };
    for mode in [false, true, false] {
        native.set(mode);
        flush_sync();
        assert_eq!(last_visibility(), Some(false));
        tabs.open("fixture document".into(), true);
        flush_sync();
        assert_eq!(last_visibility(), Some(!mode));
        tabs.close(&"fixture document".into());
        flush_sync();
        assert_eq!(last_visibility(), Some(false));
        assert_eq!(
            probe.windows().iter().filter(|window| window.open).count(),
            0
        );
    }
}

// ---------------------------------------------------------------------------
// Sections (docs/list.md "Sections"): the host sees display rows with headers among them; the
// app sees items. These drive the host side of the seam and assert both sides of the mapping.
// ---------------------------------------------------------------------------

/// `(section, title)` rows sorted by section: a1 a2 | b1 | c1 c2.
fn sectioned_rows() -> Vec<(char, String)> {
    ["a1", "a2", "b1", "c1", "c2"]
        .iter()
        .map(|t| (t.chars().next().unwrap(), t.to_string()))
        .collect()
}

#[test]
fn sectioned_list_inserts_header_rows_and_maps_selection_to_items() {
    let picks = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let sink = picks.clone();
    let visible = Signal::new(0..0);
    let probe = boot(move || {
        let rows = Signal::new(sectioned_rows());
        list(
            day_pieces::items(move || rows.get(), |r: &(char, String)| r.1.clone()),
            |slot: ItemSlot<(char, String), String>| label(move || slot.field(|r| r.1.clone())),
        )
        .sections(
            move |i| rows.with(|r| r[i].0),
            |slot: ItemSlot<(char, String), String>| {
                label(move || format!("Section {}", slot.field(|r| r.0)))
            },
        )
        .on_select(move |k| sink.borrow_mut().push(k))
        .visible_rows(visible)
        .any()
    });
    let host = probe.find_by_kind("day.list")[0].0;
    let node = node_id(&probe, "day.list", 0);

    // Five items in three sections: eight display rows, headers at 0, 3 and 5.
    assert_eq!(probe.list_len(host), 8);
    let headers: Vec<bool> = {
        let is_header = probe.state.borrow().list_sources[&host.0]
            .is_header
            .clone()
            .expect("a sectioned source flags its headers");
        (0..8).map(|i| is_header(i)).collect()
    };
    assert_eq!(
        headers,
        [true, false, false, true, false, true, false, false]
    );

    // A header binds its own piece, from its section's first item.
    probe.list_bind(host, 0, MockHandle(9001));
    probe.list_bind(host, 1, MockHandle(9002));
    let texts: Vec<String> = probe
        .find_by_kind("day.label")
        .into_iter()
        .map(|(_, w)| w.text)
        .collect();
    assert_eq!(texts, ["Section a", "a1"]);

    // The host recycles the header's cell for an item and the item's for a header: each
    // cell is rebuilt as the other kind, never rebound into the wrong piece.
    probe.list_bind(host, 4, MockHandle(9001));
    probe.list_bind(host, 5, MockHandle(9002));
    let mut texts: Vec<String> = probe
        .find_by_kind("day.label")
        .into_iter()
        .map(|(_, w)| w.text)
        .collect();
    texts.sort();
    assert_eq!(texts, ["Section c", "b1"]);

    // Display row 4 is item 2 (b1); a header selects nothing.
    probe.emit(node, Event::SelectionChanged(4));
    probe.emit(node, Event::SelectionChanged(3));
    flush_sync();
    assert_eq!(picks.borrow().as_slice(), ["b1".to_string()]);

    // The first visible display row reports as an item; a header stands for its first item.
    probe.list_first_visible(host, 5);
    day_core::pump_events();
    assert_eq!(visible.get_untracked().start, 3);
    probe.list_first_visible(host, 7);
    day_core::pump_events();
    assert_eq!(visible.get_untracked().start, 4);
    // A full report spans display rows 2..=6 (a2, header, b1, header, c1): items 1 to 3.
    probe.list_viewport(
        host,
        day_spec::ListViewport {
            first: 2,
            last: 6,
            end_distance: 20.0,
        },
    );
    day_core::pump_events();
    assert_eq!(visible.get_untracked(), 1..4);
}

#[test]
fn sectioned_list_maps_programmatic_selection_and_offers_no_header_swipe() {
    let probe = boot(move || {
        let rows = Signal::new(sectioned_rows());
        list(
            day_pieces::items(move || rows.get(), |r: &(char, String)| r.1.clone()),
            |slot: ItemSlot<(char, String), String>| label(move || slot.field(|r| r.1.clone())),
        )
        .sections(
            move |i| rows.with(|r| r[i].0),
            |slot: ItemSlot<(char, String), String>| label(move || slot.field(|r| r.0.to_string())),
        )
        .selected_rows(|| vec![3])
        .swipe_trailing(|i| vec![swipe_action(format!("Row {i}"))])
        .reorderable(Reorder::new(|_, _| {}))
        .any()
    });
    day_core::pump_events();
    flush_sync();
    let host = probe.find_by_kind("day.list")[0].0;
    // Item 3 (c1) is display row 6.
    assert!(
        probe.log().iter().any(|l| l.ends_with("list selected [6]")),
        "{:?}",
        probe.log()
    );
    // Swipe offers name items; a header offers nothing.
    let offer = probe
        .list_swipe_actions(host, 6, SwipeEdge::Trailing)
        .unwrap();
    assert_eq!(offer[0].label, "Row 3");
    assert_eq!(
        probe
            .list_swipe_actions(host, 5, SwipeEdge::Trailing)
            .unwrap(),
        [] as [day_spec::ListSwipeAction; 0]
    );
    // Native drag reorder works within a section: a header never lifts.
    assert_eq!(probe.list_can_move(host, 5, 6), -1);
    assert_eq!(probe.list_can_move(host, 6, 7), 7);
}

#[test]
fn sectioned_list_reorders_within_a_section_and_keeps_its_headers() {
    let rows = Signal::new(sectioned_rows());
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(usize, usize)>::new()));
    let seen = asked.clone();
    let probe = boot(move || {
        list(
            day_pieces::items(move || rows.get(), |r: &(char, String)| r.1.clone()),
            |slot: ItemSlot<(char, String), String>| label(move || slot.field(|r| r.1.clone())),
        )
        .sections(
            move |i| rows.with(|r| r[i].0),
            |slot: ItemSlot<(char, String), String>| label(move || slot.field(|r| r.0.to_string())),
        )
        .reorderable(
            Reorder::new(move |from, to| {
                rows.update(|r| {
                    let row = r.remove(from);
                    r.insert(to, row);
                });
            })
            .guard(move |from, to| {
                seen.borrow_mut().push((from, to));
                ReorderVerdict::Allow
            }),
        )
        .any()
    });
    let host = probe.find_by_kind("day.list")[0].0;
    let token_at = probe.state.borrow().list_sources[&host.0].token_at.clone();
    // Display rows: 0 [a] 1 a1 2 a2 3 [b] 4 b1 5 [c] 6 c1 7 c2.
    assert_eq!(probe.list_can_move(host, 0, 2), -1, "a header never lifts");
    assert_eq!(probe.list_can_move(host, 1, 2), 2);
    // Past the end of its section, a row lands at that end; the guard sees item indices.
    assert_eq!(probe.list_can_move(host, 1, 6), 2);
    assert_eq!(probe.list_can_move(host, 6, 0), 6);
    assert_eq!(
        probe.list_can_move(host, 4, 7),
        4,
        "a one-row section has nowhere to go"
    );
    assert_eq!(asked.borrow().as_slice(), [(0, 1), (0, 1), (3, 3), (2, 2)]);

    // Moving a section's first row keeps the section's header identity.
    let header = token_at(5);
    assert!(probe.list_move(host, 6, 7));
    day_core::pump_events();
    flush_sync();
    assert_eq!(
        rows.get_untracked()
            .iter()
            .map(|r| r.1.as_str())
            .collect::<Vec<_>>(),
        ["a1", "a2", "b1", "c2", "c1"]
    );
    assert_eq!(probe.list_len(host), 8);
    assert_eq!(token_at(5), header);
}

#[test]
fn sectioned_list_regroups_when_a_row_changes_section() {
    let rows = Signal::new(sectioned_rows());
    let probe = boot(move || {
        list(
            day_pieces::items(move || rows.get(), |r: &(char, String)| r.1.clone()),
            |slot: ItemSlot<(char, String), String>| label(move || slot.field(|r| r.1.clone())),
        )
        .sections(
            move |i| rows.with(|r| r[i].0),
            |slot: ItemSlot<(char, String), String>| label(move || slot.field(|r| r.0.to_string())),
        )
        .any()
    });
    let host = probe.find_by_kind("day.list")[0].0;
    assert_eq!(probe.list_len(host), 8);
    // b1 joins section a: same tokens, one section fewer.
    rows.update(|r| r[2].0 = 'a');
    flush_sync();
    assert_eq!(probe.list_len(host), 7);
}

#[test]
fn pinned_header_copy_never_answers_an_id_lookup() {
    let probe = boot(move || {
        let rows = Signal::new(sectioned_rows());
        list(
            day_pieces::items(move || rows.get(), |r: &(char, String)| r.1.clone()),
            |slot: ItemSlot<(char, String), String>| label(move || slot.field(|r| r.1.clone())),
        )
        .sections(
            move |i| rows.with(|r| r[i].0),
            |slot: ItemSlot<(char, String), String>| {
                label(move || slot.field(|r| r.0.to_string())).id(day_core::id!(section_header))
            },
        )
        .any()
    });
    let host = probe.find_by_kind("day.list")[0].0;
    let lookup = || day_core::with_tree(|t| t.find_by_id("section_header"));
    // The pinned copy alone: built and shown, but it answers no lookup.
    probe.list_bind_pinned(host, 0, MockHandle(9100));
    assert_eq!(probe.find_by_kind("day.label").len(), 1);
    assert_eq!(lookup(), None);
    // The real header row answers it, and keeps answering as the pin rebinds.
    probe.list_bind(host, 0, MockHandle(9101));
    let real = lookup().expect("the header row answers its id");
    probe.list_bind_pinned(host, 3, MockHandle(9100));
    assert_eq!(lookup(), Some(real));
    let texts: Vec<String> = probe
        .find_by_kind("day.label")
        .into_iter()
        .map(|(_, w)| w.text)
        .collect();
    assert!(texts.contains(&"b".to_string()), "{texts:?}");
}

/// A reactive cursor is app code, so it is read outside the tree borrow: a closure that reaches
/// the tree (here through `size_class`, as a composed split's axis closure did) must not panic
/// with "`RefCell` already borrowed" when its subtree mounts after the window's first build.
#[test]
fn reactive_cursor_may_read_the_tree() {
    let shown = Signal::new(false);
    let probe = boot(move || {
        when(
            move || shown.get(),
            || {
                label("Pane").cursor(|| {
                    let _ = day_core::size_class();
                    day_spec::Cursor::Pointer
                })
            },
        )
    });
    shown.set(true);
    flush_sync();
    let labels = probe.find_by_kind("day.label");
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].1.cursor, Some(day_spec::Cursor::Pointer));
}

// Alignment fixtures use synthetic text and the mock toolkit's 8×16 label metrics.
#[test]
fn aligned_places_intrinsic_content_at_each_anchor_without_native_wrappers() {
    use day_spec::Rect;
    let native_containers = boot(|| label("xx")).find_by_kind("day.container").len();
    for (alignment, x, y) in [
        (Alignment::TopLeading, 0., 0.),
        (Alignment::Top, 192., 0.),
        (Alignment::TopTrailing, 384., 0.),
        (Alignment::Leading, 0., 292.),
        (Alignment::Center, 192., 292.),
        (Alignment::Trailing, 384., 292.),
        (Alignment::BottomLeading, 0., 584.),
        (Alignment::Bottom, 192., 584.),
        (Alignment::BottomTrailing, 384., 584.),
    ] {
        let probe = boot(move || label("xx").aligned(alignment).grow(Dimension::Both));
        let labels = probe.find_by_kind("day.label");
        assert_eq!(
            labels[0].1.frame,
            Rect::new(x, y, 16., 16.),
            "{alignment:?}"
        );
        assert_eq!(probe.find_by_kind("day.container").len(), native_containers);
    }
}

#[test]
fn aligned_respects_modifier_order_and_expansion_dimensions() {
    for (dimension, width, height) in [
        (Dimension::Width, 400., 16.),
        (Dimension::Height, 16., 600.),
        (Dimension::Both, 400., 600.),
    ] {
        // The row's leading/top placement lets the growing wrapper request each dimension.
        let probe = boot(move || {
            row((label("xx").aligned(Alignment::Center).grow(dimension),)).align(VAlign::Top)
        });
        let frame = probe.find_by_kind("day.label")[0].1.frame;
        assert_eq!(frame.size, Size::new(16., 16.));
        assert_eq!(frame.origin.x, (width - 16.) / 2.);
        assert_eq!(frame.origin.y, (height - 16.) / 2.);
    }
    let probe = boot(|| label("xx").grow(Dimension::Both).aligned(Alignment::Center));
    assert_eq!(
        probe.find_by_kind("day.label")[0].1.frame.size,
        Size::new(400., 600.)
    );
}

#[test]
fn aligned_leading_tracks_rtl_without_double_mirroring() {
    use day_geometry::LayoutDirection;
    for (direction, x) in [(LayoutDirection::Ltr, 0.), (LayoutDirection::Rtl, 384.)] {
        day_core::set_layout_direction(direction);
        let probe = boot(|| {
            label("xx")
                .aligned(Alignment::Leading)
                .grow(Dimension::Both)
        });
        assert_eq!(probe.find_by_kind("day.label")[0].1.frame.origin.x, x);
    }
    day_core::set_layout_direction(LayoutDirection::Ltr);
}

#[test]
fn aligned_forwards_offset_baseline_through_sizing_wrappers() {
    for mode in 0..3 {
        let probe = boot(move || {
            let aligned = label("aligned").aligned(Alignment::Bottom);
            let sized = match mode {
                0 => aligned.height(60.).any(),
                1 => aligned.grow(Dimension::Height).any(),
                _ => aligned.aspect_ratio(2.).any(),
            };
            row((label("plain"), sized)).align(VAlign::FirstBaseline)
        });
        let labels = probe.find_by_kind("day.label");
        assert_eq!(
            labels[0].1.frame.origin.y, labels[1].1.frame.origin.y,
            "mode {mode}"
        );
        assert_eq!(labels[1].1.frame.size.height, 16.);
    }
}

#[test]
fn aligned_preserves_overflow_and_unbounded_scroll_content() {
    let probe = boot(|| {
        label("x")
            .width(500.)
            .aligned(Alignment::Trailing)
            .grow(Dimension::Both)
    });
    let frame = probe.find_by_kind("day.label")[0].1.frame;
    assert_eq!(frame.origin.x, 0.);
    assert_eq!(frame.size.width, 500.);
    let probe = boot(|| {
        scroll(column((label("xx")
            .aligned(Alignment::Center)
            .grow(Dimension::Both),)))
    });
    let frame = probe.find_by_kind("day.label")[0].1.frame;
    // Scroll placement grants at least the viewport height, even after unbounded measurement.
    assert_eq!(frame.origin.y, 292.);
    assert_eq!(
        probe.find_by_kind("day.scroll")[0].1.scroll_content.height,
        600.
    );
}

#[test]
fn aligned_repositions_after_reactive_text_changes() {
    let text = Signal::new("xx".to_string());
    let probe = boot(move || {
        label(text)
            .aligned(Alignment::Center)
            .grow(Dimension::Width)
    });
    let label = probe.find_by_kind("day.label")[0].0;
    assert_eq!(probe.widget(label).frame.origin.x, 192.);
    text.set("xxxx".to_string());
    flush_sync();
    let frame = probe.widget(label).frame;
    assert_eq!(frame.origin.x, 184.);
    assert_eq!(frame.size.width, 32.);
}

#[test]
fn reactive_frame_reflows_siblings_without_rebuilding_controls() {
    let width = Signal::new(80.0);
    let height = Signal::new(30.0);
    let text = Signal::new(String::from("fixture"));
    let builds = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = builds.clone();
    let probe = boot(move || {
        counted.set(counted.get() + 1);
        column((
            row((
                text_field(text).frame(width, move || height.get()),
                label("sibling"),
            ))
            .spacing(0.0)
            .align(VAlign::Top),
            label("below"),
        ))
        .spacing(0.0)
        .align(HAlign::Leading)
    });
    let field = probe.find_by_kind("day.text_field")[0].0;
    probe.clear_log();
    day_reactive::batch(|| {
        width.set(120.0);
        height.set(60.0);
    });
    flush_sync();
    let fields = probe.find_by_kind("day.text_field");
    assert_eq!(fields[0].0, field);
    assert_eq!(fields[0].1.frame.size, Size::new(120.0, 60.0));
    let labels = probe.find_by_kind("day.label");
    assert_eq!(
        labels
            .iter()
            .find(|(_, w)| w.text == "sibling")
            .unwrap()
            .1
            .frame
            .origin
            .x,
        120.0
    );
    assert_eq!(
        labels
            .iter()
            .find(|(_, w)| w.text == "below")
            .unwrap()
            .1
            .frame
            .origin
            .y,
        60.0
    );
    assert_eq!(builds.get(), 1);
    assert_eq!(text.get(), "fixture");
    assert!(
        !probe
            .mutations()
            .iter()
            .any(|m| m.starts_with("create ") || m.starts_with("release "))
    );
    width.set(f64::NAN);
    height.set(-1.0);
    flush_sync();
    assert_eq!(
        probe.find_by_kind("day.text_field")[0].1.frame.size,
        Size::ZERO
    );
}

#[test]
fn reactive_size_bindings_dispose_with_their_subtree() {
    let shown = Signal::new(true);
    let width = Signal::new(40.0);
    let probe = boot(move || {
        when(
            move || shown.get(),
            move || label("fixture").width(width).height(30.0),
        )
    });
    shown.set(false);
    flush_sync();
    probe.clear_log();
    width.set(120.0);
    flush_sync();
    assert!(probe.find_by_kind("day.label").is_empty());
    assert_eq!(probe.mutations(), [] as [std::string::String; 0]);
}

#[test]
fn minimum_height_expands_for_content_and_preserves_alignment_baselines() {
    let probe = boot(|| {
        column((
            label("short").min_height(44.0),
            label("tall").height(80.0).min_height(44.0),
            label("center").aligned(Alignment::Center).min_height(44.0),
        ))
        .spacing(0.0)
        .align(HAlign::Leading)
    });
    let labels = probe.find_by_kind("day.label");
    let frame = |text: &str| labels.iter().find(|(_, w)| w.text == text).unwrap().1.frame;
    assert_eq!(frame("short").size.height, 44.0);
    assert_eq!(frame("tall").size.height, 80.0);
    assert_eq!(frame("center").size.height, 16.0);
    assert_eq!(frame("center").origin.y, 124.0 + 14.0);
}

#[test]
fn system_palette_updates_without_a_dark_mode_change_and_survives_remount() {
    for seed in [0x0011_6633, 0x0088_3311] {
        day_core::uninstall_tree();
        let (mock, probe) = MockToolkit::new();
        let mut palette = SystemColor::ALL.map(|role| role.fallback(false));
        palette[SystemColor::Accent as usize] = Color::hex(seed);
        probe.state.borrow_mut().system_colors = Some(palette);
        day_core::launch_with(mock, WindowOptions::default(), || {
            label("fixture")
                .background(|| day_core::resolve(SystemColor::Accent))
                .any()
        });
        assert_eq!(day_core::resolve(SystemColor::Accent), Color::hex(seed));
        palette[SystemColor::Accent as usize] = Color::hex(0x0033_6699);
        probe.state.borrow_mut().system_colors = Some(palette);
        day_core::note_appearance_changed();
        flush_sync();
        assert_eq!(
            day_core::resolve(SystemColor::Accent),
            Color::hex(0x0033_6699)
        );
        assert!(
            probe
                .state
                .borrow()
                .widgets
                .values()
                .any(|w| w.background == Some(Color::hex(0x0033_6699)))
        );
    }
}

// ---------------------------------------------------------------------------
// Inks, reactive surfaces and frame-relative corners (docs/color.md, docs/surfaces.md)
// ---------------------------------------------------------------------------

const RED: Color = Color::rgb(1.0, 0.0, 0.0);
const BLUE: Color = Color::rgb(0.0, 0.0, 1.0);
const PAIR: Ink = Ink::adaptive(RED, BLUE);

/// The container a surface modifier realized: the one with a fill, a radius or a border.
fn surface_of(probe: &MockProbe) -> (MockHandle, day_mock::MockWidget) {
    probe
        .find_by_kind(day_spec::kinds::CONTAINER)
        .into_iter()
        .find(|(_, w)| w.fill.is_some() || w.corner_radius > 0.0 || w.border.is_some())
        .expect("a surface container")
}

#[test]
fn an_ink_reaches_the_toolkit_unresolved_and_follows_the_appearance() {
    let probe = boot(|| label("inked").background(PAIR));
    let (h, w) = surface_of(&probe);
    assert_eq!(
        w.fill,
        Some(Paint::Solid(PAIR)),
        "the toolkit gets the pair, not a color"
    );
    day_core::set_appearance(Some(false));
    flush_sync();
    assert_eq!(probe.widget(h).background, Some(RED));
    let patches = probe.state.borrow().log.len();
    day_core::set_appearance(Some(true));
    flush_sync();
    assert_eq!(probe.widget(h).background, Some(BLUE));
    // Nothing was patched: the switch is the toolkit's to follow.
    assert!(
        probe.state.borrow().log[patches..]
            .iter()
            .all(|l| !l.contains("bg=")),
        "{:?}",
        &probe.state.borrow().log[patches..]
    );
    day_core::set_appearance(None);
}

#[test]
fn a_canvas_records_the_ink_of_the_current_appearance() {
    let probe = boot(|| {
        canvas(|d, size| d.fill(Shape::Rect(Rect::from_size(size)), PAIR)).frame(40.0, 40.0)
    });
    day_core::set_appearance(Some(false));
    flush_sync();
    let (h, _) = probe.find_by_kind("day.canvas")[0];
    let first = |p: &MockProbe| match p.widget(h).ops.first() {
        Some(DrawOp::Fill(_, Paint::Solid(ink))) => *ink,
        other => panic!("expected a solid fill, got {other:?}"),
    };
    assert_eq!(
        first(&probe),
        Ink::Fixed(RED),
        "resolved before it reaches the toolkit"
    );
    day_core::set_appearance(Some(true));
    flush_sync();
    assert_eq!(
        first(&probe),
        Ink::Fixed(BLUE),
        "re-recorded for the new appearance"
    );
    day_core::set_appearance(None);
}

#[test]
fn reactive_radius_border_and_shadow_patch_the_surface_in_place() {
    let on = Signal::new(false);
    let probe = boot(move || {
        label("x")
            .corner_radius(move || if on.get() { 9.0 } else { 4.0 })
            .border(
                SystemColor::Separator,
                move || if on.get() { 2.0 } else { 0.0 },
            )
    });
    let radius = |p: &MockProbe| {
        p.find_by_kind(day_spec::kinds::CONTAINER)
            .into_iter()
            .map(|(_, w)| w.corner_radius)
            .fold(0.0, f64::max)
    };
    let border = |p: &MockProbe| {
        p.find_by_kind(day_spec::kinds::CONTAINER)
            .into_iter()
            .find_map(|(_, w)| w.border)
    };
    let handles = probe.find_by_kind(day_spec::kinds::CONTAINER).len();
    assert_eq!(radius(&probe), 4.0);
    assert!(border(&probe).is_none(), "a zero-width border is no border");
    on.set(true);
    flush_sync();
    assert_eq!(radius(&probe), 9.0);
    assert_eq!(
        border(&probe),
        Some(Border::new(SystemColor::Separator, 2.0)),
        "the role travels unresolved"
    );
    assert_eq!(
        probe.find_by_kind(day_spec::kinds::CONTAINER).len(),
        handles,
        "patched, not rebuilt"
    );
}

#[test]
fn a_capsule_radius_follows_the_frame() {
    let width = Signal::new(100.0);
    let probe = boot(move || {
        label("pill")
            .frame(width, 30.0)
            .corner_radius(Corner::CAPSULE)
    });
    flush_sync();
    assert_eq!(surface_of(&probe).1.corner_radius, 15.0);
    let probe2 = boot(move || {
        label("short")
            .frame(100.0, 12.0)
            .corner_radius(Corner::Fraction(0.5))
    });
    flush_sync();
    assert_eq!(surface_of(&probe2).1.corner_radius, 3.0);
}

#[test]
fn a_capsule_is_round_in_the_layout_that_first_sizes_it() {
    // No event is pumped: the radius goes with the first frame, in the same layout pass, so
    // nothing ever shows the surface square.
    let probe = boot(move || {
        label("pill")
            .frame(120.0, 40.0)
            .corner_radius(Corner::CAPSULE)
    });
    assert_eq!(surface_of(&probe).1.corner_radius, 20.0);
}

#[test]
fn reactive_padding_relays_out_in_place() {
    let inset = Signal::new(4.0);
    let probe = boot(move || label("padded").padding(move || Insets::all(inset.get())));
    let x = |p: &MockProbe| {
        p.find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text == "padded")
            .map(|(_, w)| w.frame.origin.x)
    };
    flush_sync();
    assert_eq!(x(&probe), Some(4.0));
    inset.set(20.0);
    flush_sync();
    assert_eq!(x(&probe), Some(20.0));
}

#[test]
fn inks_blend_per_appearance_and_land_exactly() {
    use day_core::tween::Lerp;
    let from = Ink::adaptive(Color::WHITE, Color::BLACK);
    let to = Ink::Fixed(RED);
    assert_eq!(from.lerp(&to, 0.0), from);
    assert_eq!(
        to.lerp(&from, 1.0),
        from,
        "the end is the ink itself, role and all"
    );
    let Ink::Adaptive { light, dark } = from.lerp(&to, 0.5) else {
        panic!("a pair stays a pair mid-flight")
    };
    assert!(
        light.r > 0.9 && light.g < 0.9,
        "white toward red: {light:?}"
    );
    assert!(dark.r > 0.1 && dark.g < 0.1, "black toward red: {dark:?}");
    let role = Ink::system(SystemColor::Text).lerp(&to, 1.0);
    assert_eq!(role, to);
}

#[test]
fn a_bool_cover_opens_and_closes_from_its_signal() {
    let open = Signal::new(false);
    let probe = boot(move || column((label("page"), cover(open, |_| label("editor")).sheet())));
    let shown = |p: &MockProbe| {
        p.find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == "editor")
    };
    assert!(!shown(&probe));
    open.set(true);
    flush_sync();
    assert!(shown(&probe));
    open.set(false);
    flush_sync();
    // Content stays until the backend reports the cover hidden; the cover itself is dismissed.
    let cover = probe.find_by_kind(day_spec::kinds::COVER);
    assert!(cover.iter().all(|(_, w)| !w.flag), "dismissed");
}

/// Fixture photos opt into top-edge drawing while ordinary pages and a merged root
/// retain their own presentation. A pop/re-push must re-evaluate the new page's key.
#[test]
fn stack_immersive_is_per_page_and_survives_path_replacement() {
    let path = Signal::new(Vec::<String>::new());
    let probe = boot(move || {
        nav_stack(path, label("Fixture home"))
            .title("Fixture home")
            .immersive(|key| key.is_none_or(|k| k == "photo"))
            .destination(|key| label(key.clone()))
    });
    let page_created = |title: &str, immersive: bool| {
        probe.log().iter().any(|line| {
            line.contains("day.nav_page")
                && line.contains(&format!("title={title:?}"))
                && line.contains(&format!("immersive={immersive}"))
        })
    };
    assert!(page_created("Fixture home", true), "{:?}", probe.log());
    path.set(vec!["photo".into(), "settings".into()]);
    flush_sync();
    assert!(page_created("photo", true));
    assert!(page_created("settings", false));
    assert!(nav_back());
    flush_sync();
    assert_eq!(path.get_untracked(), vec!["photo"]);
    probe.clear_log();
    path.set(vec!["settings".into()]);
    flush_sync();
    assert!(page_created("settings", false));
}

/// Synthetic sheet content exercises the binding and shield, without a platform gesture.
#[test]
fn composed_sheet_outside_tap_respects_opt_in_and_dismissal_shield() {
    for enabled in [false, true] {
        let open = Signal::new(false);
        let protected = Signal::new(false);
        let probe = boot(move || {
            let sheet = cover(open, move |_| {
                when(
                    move || protected.get(),
                    || label("Fixture shield").interactive_dismiss_disabled(),
                )
            })
            .sheet();
            if enabled {
                sheet.dismiss_on_outside_tap()
            } else {
                sheet
            }
        });
        day_core::set_size_class(day_spec::SizeClass::from_size(1000.0, 800.0));
        open.set(true);
        flush_sync();
        let scrim = probe
            .find_by_kind(day_spec::kinds::CONTAINER)
            .into_iter()
            .find(|(_, w)| w.surface_role == Some(day_spec::SurfaceRole::Scrim))
            .expect("a wide sheet has a scrim")
            .1
            .node;
        let tap = || {
            probe.emit(NodeId(scrim), Event::Tap(day_spec::Point::ZERO));
            flush_sync();
        };
        protected.set(true);
        flush_sync();
        tap();
        assert!(
            open.get_untracked(),
            "shielded outside tap keeps sheet open"
        );
        protected.set(false);
        flush_sync();
        tap();
        assert_eq!(
            open.get_untracked(),
            !enabled,
            "outside dismissal is opt-in"
        );
    }
}
