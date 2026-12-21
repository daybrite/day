// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Deliberately unusual dimensions distinguish toolkit defaults from explicit app values.
use day_mock::{MockProbe, MockToolkit};
use day_pieces::prelude::*;
use day_spec::{FormMetrics, Rect, RowMetrics, SearchBarMetrics, ToolkitMetrics, WindowOptions};

const FIXTURE: ToolkitMetrics = ToolkitMetrics {
    stack_spacing: 13.,
    content_insets: Insets::symmetric(7., 9.),
    list_row: RowMetrics {
        insets: Insets::symmetric(21., 2.),
        min_height: 58.,
    },
    form: FormMetrics {
        card_radius: 19.,
        grouped_row: RowMetrics {
            insets: Insets::symmetric(15., 3.),
            min_height: 64.,
        },
        trailing_min_height: 53.,
        section_gap: 23.,
        ..ToolkitMetrics::DEFAULT.form
    },
    stepper: day_spec::StepperMetrics {
        field_width: 83.,
        gap: 11.,
    },
    search_bar: SearchBarMetrics {
        insets: Insets::symmetric(5., 3.),
        icon_size: 18.,
        leading_size: 54.,
    },
    ..ToolkitMetrics::DEFAULT
};

fn mount(content: AnyPiece) -> MockProbe {
    day_core::uninstall_tree();
    let (mut toolkit, probe) = MockToolkit::new_with_manual_clock();
    toolkit.metrics = &FIXTURE;
    probe.set_form_trailing(true);
    day_core::launch_with(toolkit, WindowOptions::default(), move || content);
    probe
}

fn frame(id: &str) -> Rect {
    day_core::with_tree(|tree| tree.node_frame(tree.find_by_id(id).unwrap()).unwrap())
}

#[test]
fn implicit_padding_resolves_at_mount_and_explicit_values_win() {
    let block = || rectangle().frame(20., 10.);
    // Pieces can be constructed before the toolkit exists.
    let content = column((
        block().padded().wrapper_id(day_core::id!(automatic)),
        block()
            .padding(Space::L)
            .wrapper_id(day_core::id!(explicit)),
        row((block(), block()))
            .spacing(0.)
            .wrapper_id(day_core::id!(flush)),
    ))
    .any();
    mount(content);
    let first = frame("automatic");
    let second = frame("explicit");
    assert_eq!(first.size, day_spec::Size::new(34., 28.));
    assert_eq!(second.size, day_spec::Size::new(52., 42.));
    assert_eq!(second.origin.y - first.origin.y - first.size.height, 13.);
    assert_eq!(frame("flush").size.width, 40.);
}

#[test]
fn the_form_owns_grouped_rows_and_the_control_owns_standalone_rows() {
    let row = || labeled("Fixture", rectangle().frame(20., 10.));
    let probe = mount(
        column((
            row().wrapper_id(day_core::id!(standalone)),
            form((
                section((row(), row())).wrapper_id(day_core::id!(first_card)),
                section((row(),)).wrapper_id(day_core::id!(next_card)),
            )),
        ))
        .any(),
    );
    let first = frame("first_card");
    assert_eq!(frame("standalone").size.height, 53.);
    assert_eq!(first.size.height, 128.);
    assert_eq!(
        frame("next_card").origin.y - first.origin.y - first.size.height,
        23.
    );
    assert!(
        probe
            .find_by_kind(day_spec::kinds::CONTAINER)
            .iter()
            .any(|(_, widget)| widget.section_separators == [64.])
    );
}

#[test]
fn symbol_rows_share_a_text_edge_and_move_the_rule_with_it() {
    // Synthetic artwork and text. Deliberately mix a symbol and a plain row.
    let probe = mount(
        form((section((
            each(
                items(|| vec![1_u32], |key| *key),
                |_: ItemSlot<u32, u32>| {
                    symbol_label(
                        day_spec::VectorName::from_static("fixture").symbol(),
                        label("First").id(day_core::id!(first_text)),
                    )
                },
            ),
            label("Second").id(day_core::id!(second_text)),
            label("Last"),
        )),))
        .inset()
        .any(),
    );
    let rules = probe
        .find_by_kind(day_spec::kinds::CONTAINER)
        .into_iter()
        .find_map(|(_, widget)| (widget.section_rules.len() == 2).then_some(widget.section_rules))
        .expect("two separators");
    // The first label is local to its symbol row, the second to the card.
    assert_eq!(
        rules[0].origin.x,
        FIXTURE.form.grouped_row.insets.leading + frame("first_text").origin.x
    );
    assert_eq!(rules[1].origin.x, frame("second_text").origin.x);
    assert_eq!(
        rules[0].origin.x - rules[1].origin.x,
        FIXTURE.form.symbol_indent
    );
    assert_eq!(
        rules[1].size.width - rules[0].size.width,
        FIXTURE.form.symbol_indent
    );
    let (icon, _) = probe.find_by_kind(day_spec::kinds::IMAGE).remove(0);
    assert!(probe.widget(icon).frame.size.height > 0.);
}

#[test]
fn the_search_field_stays_put_when_the_leading_action_changes() {
    let active = Signal::new(false);
    let probe = mount(
        column((search_field(Signal::new(String::new()))
            .bar(active)
            .back("Fixture", || {})
            .wrapper_id(day_core::id!(bar)),))
        .any(),
    );
    let field = || probe.find_by_kind(day_spec::kinds::TEXT_FIELD)[0].1.clone();
    let original = field();
    assert_eq!(frame("bar").size.height, 60.);
    let check_icon = || {
        let glyph = probe.find_by_kind(day_spec::kinds::IMAGE)[0].1.frame;
        let side = FIXTURE.search_bar.icon_size;
        assert_eq!(glyph.size, day_spec::Size::new(side, side));
        let middle = |r: Rect| r.origin.y + r.size.height * 0.5;
        assert_eq!(middle(glyph), middle(original.frame));
        assert_eq!(
            original.frame.origin.x - glyph.origin.x - glyph.size.width * 0.5,
            FIXTURE.search_bar.leading_size * 0.5 + FIXTURE.stack_spacing
        );
    };
    check_icon();
    for open in [true, false] {
        active.set(open);
        day_reactive::flush_sync();
        assert_eq!(field().node, original.node);
        assert_eq!(field().frame, original.frame);
        if !open {
            check_icon();
        }
    }
}

#[test]
fn a_native_list_and_a_grouped_form_can_use_different_row_sizes() {
    use day_spec::Toolkit;
    let (mut toolkit, _) = MockToolkit::new();
    toolkit.metrics = &FIXTURE;
    assert_eq!(
        toolkit.list_row_metrics(&day_mock::MockHandle(1)),
        FIXTURE.list_row
    );
    assert_eq!(toolkit.grouped_row_metrics(), FIXTURE.form.grouped_row);
}

#[test]
fn composed_stepper_uses_the_toolkit_field_width_and_gap() {
    let probe = mount(column((stepper(Signal::new(3.)).composed(),)).any());
    let field = probe.find_by_kind(day_spec::kinds::TEXT_FIELD)[0].1.frame;
    assert_eq!(field.size.width, 83.);
    let mut buttons = probe.find_by_kind(day_spec::kinds::BUTTON);
    buttons.sort_by(|a, b| a.1.frame.origin.x.total_cmp(&b.1.frame.origin.x));
    let left = buttons[0].1.frame;
    let right = buttons[1].1.frame;
    assert_eq!(field.origin.x - left.origin.x - left.size.width, 11.);
    assert_eq!(right.origin.x - field.origin.x - field.size.width, 11.);
}

#[test]
fn cards_and_grouped_sections_receive_the_same_toolkit_shape() {
    let block = || rectangle().frame(20., 10.);
    let probe = mount(
        column((
            block().card().wrapper_id(day_core::id!(inset_card)),
            block().card_flush().wrapper_id(day_core::id!(flush_card)),
            section((block(),)),
        ))
        .any(),
    );
    assert_eq!(frame("inset_card").size, day_spec::Size::new(34., 28.));
    assert_eq!(frame("flush_card").size, day_spec::Size::new(20., 10.));
    let cards = probe
        .find_by_kind(day_spec::kinds::CONTAINER)
        .into_iter()
        .filter(|(_, w)| (w.corner_radius - FIXTURE.form.card_radius).abs() < f64::EPSILON)
        .count();
    assert_eq!(cards, 3);
}

#[test]
fn reports_inside_a_native_callback_reflow_without_remounting_or_resizing() {
    use day_spec::{Fold, FoldPosture, Size, SizeClass};
    let compact = SizeClass::from_size(390., 844.);
    let wide = SizeClass::from_size(1200., 900.);
    let content = rectangle()
        .width(move || {
            if day_core::size_class() == Some(compact) {
                40.
            } else {
                80.
            }
        })
        .height(|| 20. * day_core::text_scale())
        .padding(day_core::safe_area)
        .padding(|| if day_core::fold().is_some() { 3. } else { 0. })
        .wrapper_id(day_core::id!(adaptive));
    let probe = mount(column((content,)).any());
    day_core::set_size_class(wide);
    day_core::set_safe_area(Insets::ZERO);
    day_reactive::flush_sync();
    let node = day_core::with_tree(|tree| tree.find_by_id("adaptive").unwrap());
    let original = frame("adaptive");
    assert_eq!(original.size, Size::new(80., 20.));

    let fold = Fold {
        bounds: Rect::new(195., 0., 0., 844.),
        window: Size::new(390., 844.),
        vertical: true,
        posture: FoldPosture::HalfOpened,
        separating: true,
    };
    day_core::with_tree(|tree| {
        day_core::set_size_class(compact);
        day_core::set_safe_area(Insets::symmetric(5., 8.));
        day_core::set_window_fold(day_spec::WINDOW_NODE, Some(fold));
        probe.set_text_scale(1.5);
        day_core::note_text_size_changed();
        assert_eq!(tree.node_frame(node), Some(original));
    });
    day_reactive::flush_sync();
    assert_eq!(frame("adaptive").size, Size::new(56., 52.));

    day_core::with_tree(|tree| {
        let root = tree.root_node();
        day_core::set_window_size_class(root, wide);
        day_core::set_window_safe_area(root, Insets::ZERO);
        day_core::set_window_fold(day_core::rnode_to_id(root), None);
        probe.set_text_scale(1.);
        day_core::note_text_size_changed();
    });
    day_reactive::flush_sync();
    assert_eq!(frame("adaptive"), original);
    assert_eq!(
        day_core::with_tree(|tree| tree.find_by_id("adaptive")),
        Some(node)
    );
}

#[test]
fn a_switch_shares_the_row_height_but_a_standalone_control_keeps_its_minimum() {
    const SWITCHES: ToolkitMetrics = ToolkitMetrics {
        form: FormMetrics {
            switch_row: day_spec::SwitchRowHeight::TouchTarget,
            ..FIXTURE.form
        },
        ..FIXTURE
    };
    day_core::uninstall_tree();
    let (mut toolkit, probe) = MockToolkit::new_with_manual_clock();
    toolkit.metrics = &SWITCHES;
    probe.set_form_trailing(true);
    day_core::launch_with(toolkit, WindowOptions::default(), || {
        let state = Signal::new(false);
        column((
            labeled("Switch", toggle(state)).wrapper_id(day_core::id!(standalone_switch)),
            form((section((
                labeled("Setting", toggle(state)),
                labeled("Other", rectangle().frame(20., 10.)),
            ))
            .wrapper_id(day_core::id!(settings)),)),
        ))
        .any()
    });
    assert_eq!(frame("standalone_switch").size.height, 53.);
    assert_eq!(frame("settings").size.height, 53. + 64.);
    assert!(
        probe
            .find_by_kind(day_spec::kinds::CONTAINER)
            .iter()
            .any(|(_, widget)| widget.section_separators == [53.])
    );
}
