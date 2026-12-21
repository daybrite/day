// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Synthetic fixtures for adaptive navigation, custom controls and scroll memory.
use day_mock::{MockProbe, MockToolkit};
use day_pieces::prelude::*;
use day_reactive::flush_sync;
use day_spec::{Event, NodeId, Point, WindowOptions};

fn boot(root: impl FnOnce() -> AnyPiece + 'static) -> MockProbe {
    day_core::uninstall_tree();
    let (toolkit, probe) = MockToolkit::new_with_manual_clock();
    day_core::launch_with(toolkit, WindowOptions::default(), root);
    probe
}

#[test]
fn artwork_and_native_control_have_one_hit_area_and_reactive_name() {
    let count = Signal::new(0);
    let enabled = Signal::new(true);
    let probe = boot(move || {
        column((button(move || format!("Fixture {}", count.get()))
            .content(label("Drawing").frame(92., 44.))
            .a11y(|a| a.value("Fixture value"))
            .id(day_core::id!(custom_action))
            .selected(move || count.get() > 0)
            .enabled(enabled)
            .action(move || count.update(|n| *n += 1)),))
        .any()
    });
    let button = || probe.find_by_kind("day.button")[0].1.clone();
    let b = button();
    assert_eq!(b.frame.size, day_spec::Size::new(92., 44.));
    assert_eq!(b.a11y.identifier.as_deref(), Some("custom_action"));
    assert_eq!(b.a11y.label.as_deref(), Some("Fixture 0"));
    assert_eq!(b.a11y.role, Role::Button);
    assert_eq!(b.a11y.value.as_deref(), Some("Fixture value"));
    assert_eq!(b.text, "");
    assert!(b.custom_content);
    probe.emit(NodeId(b.node), Event::Pressed);
    enabled.set(false);
    flush_sync();
    assert_eq!(button().a11y.label.as_deref(), Some("Fixture 1"));
    assert_eq!(button().a11y.selected, Some(true));
    assert!(!button().enabled);
    probe.emit(NodeId(b.node), Event::Pressed);
    assert_eq!(count.get(), 1);
}

#[test]
fn parent_bounds_size_the_banner_independently_of_crop() {
    let probe = boot(|| {
        column((image(vec![0_u8])
            .resizable()
            .fill()
            .height(180.)
            .grow(Dimension::Width)
            .padding(Insets::symmetric(16., 0.)),))
        .width(334.)
        .any()
    });
    assert_eq!(
        probe.find_by_kind("day.image")[0].1.frame.size,
        day_spec::Size::new(302., 180.)
    );
}

#[test]
fn a_preview_does_not_push_but_explicit_selection_survives_resize_and_native_back() {
    let choice = Signal::new(None::<String>);
    let wide = Signal::new(true);
    let probe = boot(move || {
        list_detail(choice, |_| label("List"), |key, _| label(key.clone()))
            .title("Fixture")
            .empty(|| label("Preview"))
            .list_width(245.)
            .split_when(move || wide.get())
            .title_mode(NavTitleMode::Large)
            .page_style(|key| {
                if key.is_some() {
                    PageStyle::new()
                        .title_mode(NavTitleMode::Inline)
                        .background(SystemColor::Background)
                } else {
                    PageStyle::new()
                }
            })
            .any()
    });
    let has = |text: &str| {
        probe
            .find_by_kind("day.label")
            .iter()
            .any(|(_, w)| w.text == text)
    };
    assert!(has("Preview") && has("List"));
    assert_eq!(choice.get(), None);
    wide.set(false);
    flush_sync();
    assert!(!has("Preview"));
    assert_eq!(probe.find_by_kind("day.nav_page").len(), 1);
    let list = || {
        probe
            .find_by_kind("day.label")
            .into_iter()
            .find(|(_, w)| w.text == "List")
            .unwrap()
            .1
            .node
    };
    let first = list();
    choice.set(Some("Second".into()));
    flush_sync();
    assert_eq!(first, list());
    assert!(has("Second"));
    let pushed = probe
        .find_by_kind("day.nav_page")
        .into_iter()
        .find(|(_, w)| w.text == "Second")
        .unwrap()
        .1;
    assert_eq!(pushed.page_style.title_mode, NavTitleMode::Inline);
    assert!(pushed.page_style.background.is_some());
    for mode in [true, false] {
        wide.set(mode);
        flush_sync();
        assert!(has("Second") && !has("Preview"));
    }
    let host = &probe.find_by_kind("day.nav")[0].1;
    assert_eq!(host.nav_title_mode, NavTitleMode::Large);
    probe.emit(
        NodeId(host.node),
        Event::NavBack {
            already_popped: true,
        },
    );
    flush_sync();
    assert_eq!(choice.get(), None);
    assert!(has("List") && !has("Second"));
}

#[test]
fn a_remounted_scroll_recovers_the_item_and_relative_offset_after_reflow() {
    let memory = ScrollState::new();
    let wide = Signal::new(false);
    let probe = boot(move || {
        switch(
            move || wide.get(),
            move |&expanded| {
                scroll(
                    column((
                        spacer().height(if expanded { 225. } else { 100. }),
                        label("Row").height(90.).wrapper_id(day_core::id!(story)),
                        spacer().height(2000.),
                    ))
                    .spacing(0.),
                )
                .scroll_state(memory)
                .grow(Dimension::Both)
            },
        )
        .grow(Dimension::Both)
        .any()
    });
    probe.advance(18);
    flush_sync();
    let view = || probe.find_by_kind("day.scroll")[0].clone();
    probe.scroll_by_user(view().0, Point::new(0., 170.));
    probe.scroll_by_user(view().0, Point::new(0., 120.));
    assert!(memory.backward() && !memory.at_start());
    wide.set(true);
    flush_sync();
    probe.advance(18);
    flush_sync();
    assert_eq!(memory.offset(), Point::new(0., 245.));
    assert_eq!(view().1.scroll_offset, memory.offset());
    assert!(
        memory.backward(),
        "restoration does not reverse the last gesture"
    );
    probe.scroll_by_user(view().0, Point::new(0., 3000.));
    assert!(memory.at_end() && !memory.backward());
}

#[test]
fn remounted_recycling_list_follows_the_key_after_prepend() {
    let memory = ScrollState::new();
    let extra = Signal::new(false);
    let probe = boot(move || {
        switch(
            move || extra.get(),
            move |&prepend| {
                list(
                    items(
                        move || (i32::from(!prepend)..200).collect::<Vec<_>>(),
                        |n| *n,
                    ),
                    |n| label(move || n.get().to_string()),
                )
                .scroll_state(memory)
                .grow(Dimension::Both)
            },
        )
        .grow(Dimension::Both)
        .any()
    });
    let host = probe.find_by_kind("day.list")[0].1.node;
    probe.emit(
        NodeId(host),
        Event::ListViewport {
            rows: 18..26,
            end_distance: Some(520.),
        },
    );
    assert_eq!(memory.first_row(), Some(18));
    let start = probe.log_len();
    extra.set(true);
    flush_sync();
    let report = |first| {
        let host = probe.find_by_kind("day.list")[0].1.node;
        probe.emit(
            NodeId(host),
            Event::ListViewport {
                rows: first..first + 8,
                end_distance: Some(520.),
            },
        );
    };
    report(0);
    assert_eq!(memory.first_row(), Some(18));
    assert!(!memory.backward() && !memory.at_start());
    probe.advance(18);
    flush_sync();
    // A host can also deliver the top rows late, after the request went out.
    report(0);
    assert!(!memory.backward() && !memory.at_start());
    report(19);
    assert_eq!(memory.first_row(), Some(19));
    assert!(!memory.backward() && !memory.at_start());
    let log = probe.log_since(start);
    assert!(
        log.iter().any(|l| l.contains("list scroll-to-row 19")),
        "{log:?}"
    );
    report(15);
    assert!(memory.backward());
    extra.set(false);
    flush_sync();
    report(0);
    assert!(memory.backward() && !memory.at_start());
    probe.advance(18);
    flush_sync();
    report(14);
    assert!(memory.backward());
    assert_eq!(memory.first_row(), Some(14));

    // A real gesture before the deferred restore wins.
    extra.set(true);
    flush_sync();
    let host = probe.find_by_kind("day.list")[0].1.node;
    let start = probe.log_len();
    probe.emit(NodeId(host), Event::ListReaderScrolled);
    report(3);
    probe.advance(18);
    flush_sync();
    assert_eq!(memory.first_row(), Some(3));
    assert!(
        !probe
            .log_since(start)
            .iter()
            .any(|s| s.contains("list scroll-to-row"))
    );
}

#[test]
fn composed_controls_route_accessibility_and_interaction_to_the_identified_control() {
    let header = InteractionState::new();
    let input = InteractionState::new();
    let probe = boot(move || {
        column((
            disclosure_group("Fixture", || label("Body"))
                .a11y(|a| a.label("Header fixture"))
                .interaction(header)
                .id(day_core::id!(details)),
            stepper(Signal::new(1.))
                .composed()
                .interaction(input)
                .a11y(|a| a.label("Field fixture"))
                .id(day_core::id!(quantity)),
        ))
        .any()
    });
    for (kind, id, name, state) in [
        ("day.button", "details", "Header fixture", header),
        ("day.text_field", "quantity", "Field fixture", input),
    ] {
        let control = probe
            .find_by_kind(kind)
            .into_iter()
            .find(|(_, w)| w.a11y.identifier.as_deref() == Some(id))
            .unwrap()
            .1;
        assert_eq!(control.a11y.label.as_deref(), Some(name));
        assert!(!control.custom_content);
        for pressed in [true, false] {
            probe.emit(
                NodeId(control.node),
                Event::Press {
                    pressed,
                    location: Point::ZERO,
                },
            );
            assert_eq!(state.pressed(), pressed);
            assert!(!(header.pressed() && input.pressed()));
        }
        probe.emit(NodeId(control.node), Event::FocusChanged(true));
        assert!(state.focused());
        probe.emit(NodeId(control.node), Event::FocusChanged(false));
        assert!(!state.focused());
    }
}

#[test]
fn horizontal_rtl_uses_the_views_direction_and_restores_both_ends() {
    let memory = ScrollState::new();
    let generation = Signal::new(0);
    let probe = boot(move || {
        switch(
            move || generation.get(),
            move |_| {
                scroll(spacer().width(2400.).height(44.))
                    .horizontal()
                    .scroll_state(memory)
                    .layout_direction(day_spec::LayoutDirection::Rtl)
                    .grow(Dimension::Both)
            },
        )
        .grow(Dimension::Both)
        .any()
    });
    let settle = || {
        flush_sync();
        probe.advance(18);
        flush_sync();
    };
    settle();
    let view = || probe.find_by_kind("day.scroll")[0].clone();
    let range = view().1.scroll_content.width - view().1.frame.size.width;
    assert!(range > 200.);
    assert_eq!(view().1.scroll_offset.x, range);
    assert!(memory.at_start() && !memory.at_end());
    probe.scroll_by_user(view().0, Point::new(range - 160., 0.));
    assert!(!memory.backward() && !memory.at_start());
    probe.scroll_by_user(view().0, Point::new(range - 80., 0.));
    assert!(memory.backward());
    generation.set(1);
    settle();
    assert_eq!(view().1.scroll_offset.x, range - 80.);
    assert!(memory.backward());
    probe.scroll_by_user(view().0, Point::ZERO);
    assert!(memory.at_end() && !memory.backward());
    generation.set(2);
    settle();
    assert!(memory.at_end() && !memory.at_start());
    assert_eq!(view().1.scroll_offset.x, 0.);
}

#[test]
fn native_icon_and_selection_are_patched_together_on_one_button() {
    let saved = Signal::new(false);
    let probe = boot(move || {
        button(move || {
            if saved.get() {
                "Remove fixture"
            } else {
                "Save fixture"
            }
        })
        .image(move || {
            day_spec::VectorName::from_static(if saved.get() {
                "fixture_on"
            } else {
                "fixture_off"
            })
        })
        .icon_tint(move || {
            if saved.get() {
                Color::hex(0x00ab_cdef)
            } else {
                Color::hex(0x0012_3456)
            }
        })
        .plain()
        .icon_only()
        .selected(saved)
        .action(move || saved.set(!saved.get()))
        .any()
    });
    let (h, b) = probe.find_by_kind("day.button").remove(0);
    assert!(b.checkable && !b.selected && !b.custom_content);
    probe.emit(NodeId(b.node), Event::Pressed);
    flush_sync();
    let after = probe.widget(h);
    assert!(after.selected);
    assert_eq!(after.text, "Remove fixture");
    assert_eq!(after.button_tint, Some(Color::hex(0x00ab_cdef).into()));
    assert_eq!(
        after.button_icon,
        Some(day_spec::Icon("fixture_on".to_owned()))
    );
}

#[test]
fn disabled_button_follows_image_and_selection_signals_without_replacement() {
    let image = Signal::new(day_spec::VectorName::from_static("fixture_off"));
    let selected = Signal::new(false);
    let probe = boot(move || {
        button("Fixture")
            .image(image)
            .enabled(false)
            .selected(selected)
            .any()
    });
    let (handle, before) = probe.find_by_kind("day.button").remove(0);
    assert!(before.checkable && !before.selected && !before.enabled);
    selected.set(true);
    image.set(day_spec::VectorName::from_static("fixture_on"));
    flush_sync();
    let after = probe.widget(handle);
    assert!(after.selected && !after.enabled);
    assert_eq!(
        after.button_icon,
        Some(day_spec::Icon("fixture_on".to_owned()))
    );
    selected.set(false);
    flush_sync();
    let after = probe.widget(handle);
    assert!(!after.selected && !after.enabled);
}

#[test]
fn recycled_navigation_rows_follow_keys_and_ignore_supplements() {
    let visits = Signal::new(Vec::new());
    let probe = boot(move || {
        list(
            items(|| vec![1_u32, 2], |k| *k),
            |slot: ItemSlot<u32, u32>| {
                switch(
                    move || slot.key(),
                    |id| label(id.to_string()).separator_anchor(),
                )
            },
        )
        .header(|| label("Fixture header"))
        .row_background(|slot| Color::hex(slot.key()))
        .on_navigate(move |id| visits.update(|v| v.push(id)))
        .any()
    });
    let (host, list) = probe.find_by_kind("day.list").remove(0);
    let cell = day_mock::MockHandle(9100);
    probe.list_bind(host, 1, cell);
    flush_sync();
    let initial = probe.widget(cell);
    assert!(initial.row_navigates);
    assert_eq!(initial.row_background, Some(Color::hex(1).into()));
    assert!(initial.separator_target.is_some());
    probe.list_recycle(host, cell);
    probe.list_bind(host, 2, cell);
    flush_sync();
    let rebound = probe.widget(cell);
    assert_eq!(rebound.row_background, Some(Color::hex(2).into()));
    assert!(rebound.separator_target.is_some());
    assert_ne!(rebound.separator_target, initial.separator_target);
    let id = NodeId(list.node);
    probe.emit(id, Event::ListActivated(0));
    probe.emit(id, Event::SelectionChanged(2));
    probe.emit(id, Event::ListActivated(2));
    assert_eq!(visits.get(), [2]);
}

#[test]
fn docked_query_survives_focus_changes_and_submits_once() {
    let active = Signal::new(false);
    let query = Signal::new(String::new());
    let submitted = Signal::new(Vec::new());
    let probe = boot(move || {
        search_field(query)
            .placeholder("Fixture")
            .bar(active)
            .back("Cancel fixture", move || active.set(false))
            .trailing(label("Fixture badge"))
            .on_submit(move |text| submitted.update(|v| v.push(text.to_owned())))
            .any()
    });
    let field = || probe.find_by_kind(day_spec::kinds::TEXT_FIELD)[0].1.clone();
    let original = field();
    active.set(true);
    flush_sync();
    let id = NodeId(original.node);
    probe.emit(id, Event::TextChanged("draft".into()));
    probe.emit(id, Event::Submitted);
    flush_sync();
    assert_eq!(submitted.get(), ["draft"]);
    query.set("external".into());
    flush_sync();
    assert_eq!(field().text, "external");
    let back = probe.find_by_kind("day.button")[0].1.clone();
    probe.emit(NodeId(back.node), Event::Pressed);
    flush_sync();
    assert_eq!(field().node, original.node);
    assert!(!active.get());
    assert_eq!(query.get(), "external");
}

#[test]
fn optional_field_decoration_keeps_the_editor_and_last_border_choice() {
    let probe = boot(|| {
        text_field(Signal::new(String::new()))
            .plain()
            .outlined()
            .leading_icon(day_spec::VectorName::from_static("magnifyingglass").symbol())
            .trailing_icon(day_spec::VectorName::from_static("envelope").symbol())
            .any()
    });
    let field = &probe.find_by_kind(day_spec::kinds::TEXT_FIELD)[0].1;
    assert!(field.field_outlined && !field.field_plain);
    assert_eq!(
        field.field_icons,
        (
            Some(
                day_spec::VectorName::from_static("magnifyingglass")
                    .symbol()
                    .into()
            ),
            Some(
                day_spec::VectorName::from_static("envelope")
                    .symbol()
                    .into()
            )
        )
    );
}

#[test]
fn grouped_form_reflows_keyed_rows_without_replacing_the_editor() {
    day_core::uninstall_tree();
    let (toolkit, probe) = MockToolkit::new_with_manual_clock();
    probe.set_form_trailing(true);
    let keys = Signal::new(vec![1_u32, 2]);
    day_core::launch_with(toolkit, WindowOptions::default(), move || {
        let people = each(
            items(move || keys.get(), |key| *key),
            |slot: ItemSlot<u32, u32>| label(move || format!("Fixture {}", slot.get())),
        );
        form((section((people, text_field(Signal::new(String::new())))),)).any()
    });
    let editor = || probe.find_by_kind(day_spec::kinds::TEXT_FIELD)[0].1.clone();
    let rules = || {
        probe
            .find_by_kind(day_spec::kinds::CONTAINER)
            .into_iter()
            .flat_map(|(_, w)| w.section_separators)
            .collect::<Vec<_>>()
    };
    let first = editor();
    let frames = || {
        let mut rows = probe
            .find_by_kind("day.label")
            .into_iter()
            .map(|(_, w)| w.frame)
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| a.origin.y.total_cmp(&b.origin.y));
        rows
    };
    let rows = frames();
    assert_eq!(rules(), [44., 88.]);
    assert_eq!(rows.len(), 2);
    assert!(rows[1].origin.y >= rows[0].origin.y + rows[0].size.height);
    assert!(rows[1].size.height > 0.);
    keys.set(vec![1, 2, 3]);
    flush_sync();
    assert_eq!(frames().len(), 3);
    assert_eq!(rules(), [44., 88., 132.]);
    keys.set(vec![3, 1]);
    flush_sync();
    assert_eq!(rules(), [44., 88.]);
    assert_eq!(editor().frame, first.frame);
    keys.set(vec![3, 1, 2]);
    flush_sync();
    assert_eq!(editor().node, first.node);
    assert!(editor().frame.origin.y > first.frame.origin.y);
    keys.set(vec![]);
    flush_sync();
    assert_eq!(frames().len(), 0);
    assert_eq!(rules().len(), 0);
    assert!(editor().frame.origin.y < first.frame.origin.y);
    assert_eq!(editor().node, first.node);
}
