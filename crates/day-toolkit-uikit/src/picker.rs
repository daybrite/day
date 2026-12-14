// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// UIKit: UIButton+UIMenu pull-down (menu) / UISegmentedControl (segmented) /
// checkmark-row UIStackView (inline).
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::props::{PickerPatch, PickerProps, PickerStyle};

use crate::Uikit;
use block2::RcBlock;
use day_spec::{NodeId, Proposal, Size};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSString};
use objc2_ui_kit::{
    UIAction, UIButton, UIControl, UIControlEvents, UIControlState, UIImage,
    UILayoutConstraintAxis, UIMenu, UIMenuElement, UISegmentedControl, UIStackView,
    UIStackViewAlignment, UIStackViewDistribution, UIView,
};

struct TargetIvars {
    node: NodeId,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayPickerUIKitTarget"]
    #[ivars = TargetIvars]
    struct PickerTarget;

    unsafe impl NSObjectProtocol for PickerTarget {}

    impl PickerTarget {
        #[unsafe(method(fire:))]
        fn fire(&self, sender: &AnyObject) {
            // Contained (§8.5): the emit dispatches into the app's handlers.
            day_spec::ffi_guard::contain((), || {
                let idx = if let Some(s) = sender.downcast_ref::<UISegmentedControl>() {
                    s.selectedSegmentIndex()
                } else if let Some(b) = sender.downcast_ref::<UIButton>() {
                    b.tag()
                } else {
                    -1
                };
                if idx >= 0 {
                    crate::emit(self.ivars().node, Event::SelectionChanged(idx as i64));
                }
            });
        }
    }
);

impl PickerTarget {
    fn new(mtm: MainThreadMarker, node: NodeId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars { node });
        // SAFETY: `this` is a fresh DayPickerUIKitTarget with ivars set; NSObject's `init` takes no
        // arguments and returns the initialized object.
        unsafe { msg_send![super(this), init] }
    }
}

/// Per-inline-view state so `update` can move the checkmark; per-menu-view so it can retitle.
struct ViewState {
    buttons: Vec<Retained<UIButton>>, // inline rows
    menu_button: Option<Retained<UIButton>>,
    /// The menu style's actions, in option order, so `update` can move the ✓ there too. A
    /// `UIMenu`'s children are immutable, so the selection change reattaches a fresh menu built
    /// over these same actions (their handlers stay wired).
    menu_actions: Vec<Retained<UIAction>>,
    options: Vec<String>,
    separators_before: Vec<usize>,
    /// The picker's node and its live selection — what an option patch needs to rebuild the
    /// menu style's actions (each handler captures its own index, so relabeling is not an
    /// option there) and to keep the selection across the swap.
    node: NodeId,
    selected: usize,
    _target: Retained<PickerTarget>,
}

day_core::tls_group! {
    /// Per-view picker state, keyed by view ptr — swept by the backend's `release` through
    /// `day_spec::sidetable` (a plain map here leaked every released picker's retains).
    static STATE: day_spec::sidetable::SideTable<ViewState> =
        day_spec::sidetable::SideTable::new();

}

fn make_segmented(
    mtm: MainThreadMarker,
    p: &PickerProps,
    target: &PickerTarget,
) -> Retained<UIView> {
    let seg = UISegmentedControl::new(mtm);
    for (i, opt) in p.options.iter().enumerate() {
        seg.insertSegmentWithTitle_atIndex_animated(Some(&NSString::from_str(opt)), i, false);
    }
    seg.setSelectedSegmentIndex(p.selected as isize);
    // SAFETY: UIControl does not retain its target; the caller stores it in the view's `STATE`
    // entry (`_target`), swept on release. Main thread; `fire:` takes the sender.
    unsafe {
        seg.addTarget_action_forControlEvents(
            Some(target as &AnyObject),
            sel!(fire:),
            UIControlEvents::ValueChanged,
        );
    }
    Retained::from(<UISegmentedControl as AsRef<UIView>>::as_ref(&seg))
}

fn checkmark(on: bool) -> Option<Retained<UIImage>> {
    let name = if on {
        "checkmark.circle.fill"
    } else {
        "circle"
    };
    UIImage::systemImageNamed(&NSString::from_str(name))
}

fn make_inline(
    mtm: MainThreadMarker,
    p: &PickerProps,
    target: &PickerTarget,
) -> (Retained<UIView>, Vec<Retained<UIButton>>) {
    let stack = UIStackView::new(mtm);
    stack.setAxis(UILayoutConstraintAxis::Vertical);
    stack.setAlignment(UIStackViewAlignment::Leading);
    stack.setDistribution(UIStackViewDistribution::EqualSpacing);
    stack.setSpacing(6.0);
    let mut buttons = Vec::new();
    for (i, opt) in p.options.iter().enumerate() {
        let btn = UIButton::buttonWithType(objc2_ui_kit::UIButtonType::System, mtm);
        btn.setTag(i as isize);
        btn.setTitle_forState(Some(&NSString::from_str(opt)), UIControlState::Normal);
        if let Some(img) = checkmark(i == p.selected) {
            btn.setImage_forState(Some(&img), UIControlState::Normal);
        }
        // SAFETY: UIControl does not retain its target; the caller stores it in the view's `STATE`
        // entry (`_target`), swept on release. Main thread; the stack retains `btn`.
        unsafe {
            btn.addTarget_action_forControlEvents(
                Some(target as &AnyObject),
                sel!(fire:),
                UIControlEvents::TouchUpInside,
            );
            stack.addArrangedSubview(<UIButton as AsRef<UIView>>::as_ref(&btn));
        }
        buttons.push(btn);
    }
    (
        Retained::from(<UIStackView as AsRef<UIView>>::as_ref(&stack)),
        buttons,
    )
}

fn make_menu(
    mtm: MainThreadMarker,
    p: &PickerProps,
    node: NodeId,
) -> (Retained<UIButton>, Vec<Retained<UIAction>>) {
    let btn = UIButton::buttonWithType(objc2_ui_kit::UIButtonType::System, mtm);
    let actions = menu_actions(mtm, &p.options, p.selected, node);
    attach_menu(mtm, &btn, &actions, &p.separators_before);
    btn.setShowsMenuAsPrimaryAction(true);
    // The system's pop-up button: the current value and the up-down chevrons that say a
    // tap offers the others. The plain configuration with the pop-up indicator is that
    // control; a bare titled button read as a link. No side insets, so the value starts and
    // the chevrons end on the edges the row gives the control.
    let config = objc2_ui_kit::UIButtonConfiguration::plainButtonConfiguration(mtm);
    if config.respondsToSelector(sel!(setIndicator:)) {
        config.setIndicator(objc2_ui_kit::UIButtonConfigurationIndicator::Popup);
    } else {
        // iOS 15 has button configurations but no pop-up indicator property.
        let chevrons = UIImage::systemImageNamed(&NSString::from_str("chevron.up.chevron.down"));
        config.setImage(chevrons.as_deref());
        config.setImagePlacement(objc2_ui_kit::NSDirectionalRectEdge::Trailing);
        config.setImagePadding(4.0);
    }
    config.setContentInsets(objc2_ui_kit::NSDirectionalEdgeInsets {
        top: 7.0,
        leading: 0.0,
        bottom: 7.0,
        trailing: 0.0,
    });
    btn.setConfiguration(Some(&config));
    let title = p.options.get(p.selected).cloned().unwrap_or_default();
    set_menu_title(&btn, &title);
    (btn, actions)
}

/// Show `title` as the pop-up button's value. The model names the selection (a pick is an
/// event the app answers), so the title is set here and never left to UIKit to change.
fn set_menu_title(btn: &UIButton, title: &str) {
    if let Some(config) = btn.configuration() {
        config.setTitle(Some(&NSString::from_str(title)));
        btn.setConfiguration(Some(&config));
    } else {
        btn.setTitle_forState(Some(&NSString::from_str(title)), UIControlState::Normal);
    }
}

/// A menu picker in a grouped section shows its value as Settings does, in the secondary
/// label color with the chevrons beside it; standing alone it keeps the tint. Returns
/// whether `view` was a menu picker.
pub(crate) fn join_card(view: &UIView) -> bool {
    STATE
        .with(|t| {
            t.with(std::ptr::from_ref::<UIView>(view) as usize, |st| {
                let Some(btn) = &st.menu_button else {
                    return false;
                };
                if let Some(config) = btn.configuration() {
                    config.setBaseForegroundColor(Some(
                        &objc2_ui_kit::UIColor::secondaryLabelColor(),
                    ));
                    btn.setConfiguration(Some(&config));
                }
                true
            })
        })
        .unwrap_or(false)
}

/// One `UIAction` per option, the `i`-th marked when it is the selection. Each handler
/// captures its index, so a changed option LIST needs fresh actions rather than new titles.
fn menu_actions(
    mtm: MainThreadMarker,
    options: &[String],
    selected: usize,
    node: NodeId,
) -> Vec<Retained<UIAction>> {
    let mut actions: Vec<Retained<UIAction>> = Vec::new();
    for (i, opt) in options.iter().enumerate() {
        let handler = RcBlock::new(move |_action: core::ptr::NonNull<UIAction>| {
            crate::emit(node, Event::SelectionChanged(i as i64));
        });
        // SAFETY: UIAction copies the handler block, which owns only `node` and `i` (both Copy) and
        // runs on the main thread. Main thread (`mtm`).
        let action = unsafe {
            UIAction::actionWithTitle_image_identifier_handler(
                &NSString::from_str(opt),
                None,
                None,
                RcBlock::as_ptr(&handler),
                mtm,
            )
        };
        if i == selected {
            action.setState(objc2_ui_kit::UIMenuElementState::On);
        }
        actions.push(action);
    }
    actions
}

/// (Re)attach a `UIMenu` built over `actions` — creation and every selection change go through
/// here, because an attached menu is a snapshot: editing an action's state alone leaves an
/// already-materialized menu showing the old ✓.
fn attach_menu(
    mtm: MainThreadMarker,
    btn: &UIButton,
    actions: &[Retained<UIAction>],
    separators: &[usize],
) {
    let elems: Vec<Retained<UIMenuElement>> = actions
        .iter()
        .map(|a| Retained::from(<UIAction as AsRef<UIMenuElement>>::as_ref(a)))
        .collect();
    let mut boundaries: Vec<_> = separators
        .iter()
        .copied()
        .filter(|i| *i > 0 && *i < elems.len())
        .collect();
    boundaries.sort_unstable();
    boundaries.dedup();
    let groups = if boundaries.is_empty() {
        elems
    } else {
        boundaries.push(elems.len());
        let mut start = 0;
        boundaries
            .into_iter()
            .map(|end| {
                let children = NSArray::from_retained_slice(&elems[start..end]);
                start = end;
                let group = UIMenu::menuWithTitle_image_identifier_options_children(
                    &NSString::from_str(""),
                    None,
                    None,
                    objc2_ui_kit::UIMenuOptions::DisplayInline,
                    &children,
                    mtm,
                );
                Retained::from(<UIMenu as AsRef<UIMenuElement>>::as_ref(&group))
            })
            .collect()
    };
    let arr = NSArray::from_retained_slice(&groups);
    let menu = UIMenu::menuWithTitle_children(&NSString::from_str(""), &arr, mtm);
    btn.setMenu(Some(&menu));
}

/// New option labels, in place — the selected index survives where it still exists.
///
/// Segmented relabels its segments and adds or drops the tail; the inline rows relabel (each
/// carries its index as its tag, so its wiring survives) and hide past the new end; the menu
/// style rebuilds its actions, whose handlers capture the index.
fn set_options(h: &Retained<UIView>, opts: &[String]) {
    let mtm = crate::mtm();
    if let Some(seg) = (**h).downcast_ref::<UISegmentedControl>() {
        let keep = seg.selectedSegmentIndex().max(0) as usize;
        for (i, o) in opts.iter().enumerate() {
            if i < seg.numberOfSegments() {
                seg.setTitle_forSegmentAtIndex(Some(&NSString::from_str(o)), i);
            } else {
                seg.insertSegmentWithTitle_atIndex_animated(Some(&NSString::from_str(o)), i, false);
            }
        }
        while seg.numberOfSegments() > opts.len() {
            seg.removeSegmentAtIndex_animated(seg.numberOfSegments() - 1, false);
        }
        if !opts.is_empty() {
            seg.setSelectedSegmentIndex(keep.min(opts.len() - 1) as isize);
        }
        return;
    }
    STATE.with(|t| {
        t.with(std::ptr::from_ref::<UIView>(h.as_ref()) as usize, |st| {
            st.options = opts.to_vec();
            st.selected = st.selected.min(opts.len().saturating_sub(1));
            if let Some(btn) = &st.menu_button {
                st.menu_actions = menu_actions(mtm, opts, st.selected, st.node);
                attach_menu(mtm, btn, &st.menu_actions, &st.separators_before);
                let title = opts.get(st.selected).cloned().unwrap_or_default();
                set_menu_title(btn, &title);
            }
            for (i, b) in st.buttons.iter().enumerate() {
                match opts.get(i) {
                    Some(o) => {
                        b.setTitle_forState(Some(&NSString::from_str(o)), UIControlState::Normal);
                        b.setHidden(false);
                    }
                    // Rows past the new end hide rather than unwire: the stack owns them, and
                    // a re-grown list needs their target/action back.
                    None => b.setHidden(true),
                }
            }
        })
    });
}

fn make(_backend: &mut Uikit, p: &PickerProps, id: NodeId) -> Retained<UIView> {
    let mtm = crate::mtm();
    let target = PickerTarget::new(mtm, id);
    let (view, buttons, menu_button) = match p.style {
        PickerStyle::Segmented => (make_segmented(mtm, p, &target), vec![], None),
        PickerStyle::Inline => {
            let (v, b) = make_inline(mtm, p, &target);
            (v, b, None)
        }
        PickerStyle::Menu => {
            let (btn, actions) = make_menu(mtm, p, id);
            let v = Retained::from(<UIButton as AsRef<UIView>>::as_ref(&btn));
            (v, vec![], Some((btn, actions)))
        }
    };
    let (menu_button, menu_actions) = match menu_button {
        Some((b, a)) => (Some(b), a),
        None => (None, Vec::new()),
    };
    STATE.with(|t| {
        t.insert(
            std::ptr::from_ref::<UIView>(view.as_ref()) as usize,
            ViewState {
                buttons,
                menu_button,
                menu_actions,
                options: p.options.clone(),
                separators_before: p.separators_before.clone(),
                node: id,
                selected: p.selected,
                _target: target,
            },
        )
    });
    if !p.enabled {
        set_enabled(&view, false);
    }
    view
}

/// Enable or disable the picker: the segmented control and the menu button are one `UIControl`
/// each; the inline style disables every row button, since the stack itself takes no input.
fn set_enabled(h: &Retained<UIView>, on: bool) {
    if let Some(c) = (**h).downcast_ref::<UIControl>() {
        c.setEnabled(on);
        return;
    }
    STATE.with(|t| {
        t.with(std::ptr::from_ref::<UIView>(h.as_ref()) as usize, |st| {
            for b in &st.buttons {
                b.setEnabled(on);
            }
        })
    });
}

/// The displayed selection and enabled state of a picker, for `read_native`; `None` when `h`
/// is not a picker. The text is the selected option's title as shown (`None` with nothing
/// selected); an inline picker reads enabled only when all its rows agree.
pub(crate) fn read_native(h: &UIView) -> Option<(Option<String>, Option<bool>)> {
    let key = std::ptr::from_ref::<UIView>(h) as usize;
    if let Some(seg) = h.downcast_ref::<UISegmentedControl>() {
        if !STATE.with(|t| t.contains(key)) {
            return None;
        }
        let i = seg.selectedSegmentIndex();
        let text = (i >= 0 && (i as usize) < seg.numberOfSegments())
            .then(|| seg.titleForSegmentAtIndex(i as usize))
            .flatten()
            .map(|s| s.to_string());
        return Some((text, Some(seg.isEnabled())));
    }
    STATE.with(|t| {
        t.with(key, |st| {
            if let Some(btn) = &st.menu_button {
                let text = btn
                    .configuration()
                    .and_then(|c| c.title())
                    .or_else(|| btn.currentTitle())
                    .map(|s| s.to_string());
                return (text, Some(btn.isEnabled()));
            }
            let text = st
                .buttons
                .get(st.selected)
                .filter(|b| !b.isHidden())
                .and_then(|b| b.currentTitle())
                .map(|s| s.to_string());
            let shown: Vec<_> = st.buttons.iter().filter(|b| !b.isHidden()).collect();
            let enabled = shown.first().and_then(|first| {
                let on = first.isEnabled();
                shown.iter().all(|b| b.isEnabled() == on).then_some(on)
            });
            (text, enabled)
        })
    })
}

fn update(_backend: &mut Uikit, h: &Retained<UIView>, patch: &PickerPatch) {
    let i = match patch {
        PickerPatch::Selected(i) => *i,
        PickerPatch::Options(opts) => return set_options(h, opts),
        PickerPatch::Enabled(on) => return set_enabled(h, *on),
    };
    if let Some(seg) = (**h).downcast_ref::<UISegmentedControl>() {
        if seg.selectedSegmentIndex() != i as isize {
            seg.setSelectedSegmentIndex(i as isize);
        }
        return;
    }
    STATE.with(|t| {
        t.with(std::ptr::from_ref::<UIView>(h.as_ref()) as usize, |st| {
            st.selected = i;
            if let Some(btn) = &st.menu_button {
                let title = st.options.get(i).cloned().unwrap_or_default();
                set_menu_title(btn, &title);
                // Move the ✓ with the selection — without this the menu kept showing the
                // build-time mark no matter what was picked since.
                for (j, a) in st.menu_actions.iter().enumerate() {
                    a.setState(if j == i {
                        objc2_ui_kit::UIMenuElementState::On
                    } else {
                        objc2_ui_kit::UIMenuElementState::Off
                    });
                }
                if !st.menu_actions.is_empty() {
                    attach_menu(crate::mtm(), btn, &st.menu_actions, &st.separators_before);
                }
            }
            for (j, b) in st.buttons.iter().enumerate() {
                if let Some(img) = checkmark(j == i) {
                    b.setImage_forState(Some(&img), UIControlState::Normal);
                }
            }
        })
    });
}

fn measure(_backend: &mut Uikit, h: &Retained<UIView>, _p: Proposal) -> Size {
    // A vertical UIStackView is autolayout-driven — `sizeThatFits` under-reports it (rows
    // collapse); ask the constraint solver for the compressed fitting size instead.
    let s = if (**h).downcast_ref::<UIStackView>().is_some() {
        h.systemLayoutSizeFittingSize(CGSize::new(0.0, 0.0))
    } else {
        h.sizeThatFits(CGSize::new(1.0e6, 1.0e6))
    };
    Size::new(s.width.ceil().max(60.0), s.height.ceil().max(28.0))
}

// Built-in dispatch adapters: the backend's realize/update matches call these (the downcasts
// the satellite-era `renderer!` macro used to generate).
pub(crate) fn realize_any(
    b: &mut crate::Uikit,
    props: &dyn std::any::Any,
    id: day_spec::NodeId,
) -> crate::Handle {
    // Mismatched props degrade to the placeholder rather than panicking in a native
    // up-call (§8.5); `props_of` reports once per kind.
    let Some(p) = day_spec::props_of::<PickerProps>(day_spec::kinds::PICKER, "uikit", props) else {
        return crate::placeholder_view(day_spec::kinds::PICKER);
    };
    make(b, p, id)
}

pub(crate) fn update_any(b: &mut crate::Uikit, h: &crate::Handle, patch: &dyn std::any::Any) {
    if let Some(p) = patch.downcast_ref::<PickerPatch>() {
        update(b, h, p);
    }
}

pub(crate) fn measure_any(
    b: &mut crate::Uikit,
    h: &crate::Handle,
    p: day_spec::Proposal,
) -> day_spec::Size {
    measure(b, h, p)
}
