// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// UIKit: a `UITextField` with a pull-down button as its trailing view. iOS has no combo box
// control; the platform's idiom for "type a value or pick a suggestion" is a field whose
// chevron button opens a `UIMenu` of the suggestions (`showsMenuAsPrimaryAction`), as in
// Settings and Mail's address fields. Typing arrives per keystroke on `EditingChanged`;
// picking a suggestion writes it into the field and reports it. Programmatic `setText`
// fires no action, so a `SetText` patch needs no echo guard. The menu is a snapshot of the
// items, rebuilt by an `Items` patch; the typed text survives the swap.
//
// In a grouped section the field loses its rounded box like every other field
// (`fields_join_card`), and the chevron stays as the row's trailing accessory.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::controls::combobox::*;
use std::cell::RefCell;
use std::collections::HashMap;

use crate::Uikit;
use block2::RcBlock;
use day_spec::{NodeId, Proposal, Size};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSString};
use objc2_ui_kit::{
    UIAction, UIButton, UIButtonType, UIControlEvents, UIImage, UIImageSymbolConfiguration, UIMenu,
    UIMenuElement, UITextBorderStyle, UITextField, UITextFieldViewMode, UIView,
};

struct ComboIvars {
    node: NodeId,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayUIKitComboTarget"]
    #[ivars = ComboIvars]
    struct ComboTarget;

    unsafe impl NSObjectProtocol for ComboTarget {}

    impl ComboTarget {
        #[unsafe(method(edited:))]
        fn edited(&self, sender: &AnyObject) {
            if let Some(tf) = sender.downcast_ref::<UITextField>() {
                let s = tf.text().map_or_default(|s| s.to_string());
                crate::emit(self.ivars().node, Event::TextChanged(s));
            }
        }
    }
);

impl ComboTarget {
    fn new(mtm: MainThreadMarker, node: NodeId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ComboIvars { node });
        // SAFETY: `this` is a fresh DayUIKitComboTarget with ivars set; NSObject's `init` takes
        // no arguments and returns the initialized object.
        unsafe { msg_send![super(this), init] }
    }
}

day_core::tls_group! {
    // Keep each field's target alive for the view's lifetime (the control retains it weakly).
    static TARGETS: RefCell<HashMap<usize, Retained<ComboTarget>>> = RefCell::new(HashMap::new());
}

/// The suggestions as the pull-down's menu. Each action writes its item into `field` and
/// reports it, as typing it would have.
fn attach_menu(
    mtm: MainThreadMarker,
    btn: &UIButton,
    field: &UITextField,
    node: NodeId,
    items: &[String],
) {
    let elems: Vec<Retained<UIMenuElement>> = items
        .iter()
        .map(|item| {
            let text = item.clone();
            let weak = objc2::rc::Weak::from(field);
            let handler = RcBlock::new(move |_action: core::ptr::NonNull<UIAction>| {
                if let Some(field) = weak.load() {
                    field.setText(Some(&NSString::from_str(&text)));
                }
                crate::emit(node, Event::TextChanged(text.clone()));
            });
            // SAFETY: UIAction copies the handler block, which owns a String, a weak field
            // reference and the node id, and runs on the main thread. Main thread (`mtm`).
            let action = unsafe {
                UIAction::actionWithTitle_image_identifier_handler(
                    &NSString::from_str(item),
                    None,
                    None,
                    RcBlock::as_ptr(&handler),
                    mtm,
                )
            };
            Retained::from(<UIAction as AsRef<UIMenuElement>>::as_ref(&action))
        })
        .collect();
    let menu = UIMenu::menuWithTitle_children(
        &NSString::from_str(""),
        &NSArray::from_retained_slice(&elems),
        mtm,
    );
    btn.setMenu(Some(&menu));
    // Nothing to offer: the chevron would open an empty menu.
    btn.setEnabled(!items.is_empty());
}

/// The trailing pull-down: the system chevron at the field's text size, in the tint.
fn pull_down(mtm: MainThreadMarker) -> Retained<UIButton> {
    let btn = UIButton::buttonWithType(UIButtonType::System, mtm);
    let symbol = UIImage::systemImageNamed(&NSString::from_str("chevron.down")).map(|img| {
        let config = UIImageSymbolConfiguration::configurationWithScale(
            objc2_ui_kit::UIImageSymbolScale::Small,
        );
        img.imageByApplyingSymbolConfiguration(&config)
            .unwrap_or(img)
    });
    let config = objc2_ui_kit::UIButtonConfiguration::plainButtonConfiguration(mtm);
    config.setImage(symbol.as_deref());
    config.setContentInsets(objc2_ui_kit::NSDirectionalEdgeInsets {
        top: 0.0,
        leading: 8.0,
        bottom: 0.0,
        trailing: 4.0,
    });
    btn.setConfiguration(Some(&config));
    btn.setShowsMenuAsPrimaryAction(true);
    btn
}

fn make(_backend: &mut Uikit, p: &ComboProps, id: NodeId) -> Retained<UIView> {
    let mtm = crate::mtm();
    let field = UITextField::new(mtm);
    field.setBorderStyle(UITextBorderStyle::RoundedRect);
    if !p.placeholder.is_empty() {
        field.setPlaceholder(Some(&NSString::from_str(&p.placeholder)));
    }
    if !p.text.is_empty() {
        field.setText(Some(&NSString::from_str(&p.text)));
    }
    let btn = pull_down(mtm);
    attach_menu(mtm, &btn, &field, id, &p.items);
    field.setRightView(Some(<UIButton as AsRef<UIView>>::as_ref(&btn)));
    field.setRightViewMode(UITextFieldViewMode::Always);
    let target = ComboTarget::new(mtm, id);
    // SAFETY: UIControl does not retain its target; `TARGETS` holds `target` until `release`
    // drops it with the field. Main thread (`mtm`); `edited:` takes the sender.
    unsafe {
        field.addTarget_action_forControlEvents(
            Some(&target),
            sel!(edited:),
            UIControlEvents::EditingChanged,
        );
    }
    let view: Retained<UIView> = Retained::from(<UITextField as AsRef<UIView>>::as_ref(&field));
    TARGETS.with(|m| {
        m.borrow_mut()
            .insert(std::ptr::from_ref::<UIView>(view.as_ref()) as usize, target)
    });
    view
}

fn update(_backend: &mut Uikit, h: &Retained<UIView>, patch: &ComboPatch) {
    let Some(field) = (**h).downcast_ref::<UITextField>() else {
        return;
    };
    match patch {
        ComboPatch::Items(items) => {
            let Some(btn) = field
                .rightView()
                .and_then(|v| v.downcast::<UIButton>().ok())
            else {
                return;
            };
            let node = TARGETS.with(|m| {
                m.borrow()
                    .get(&(std::ptr::from_ref::<UIView>(h.as_ref()) as usize))
                    .map(|t| t.ivars().node)
            });
            if let Some(node) = node {
                attach_menu(crate::mtm(), &btn, field, node, items);
            }
        }
        ComboPatch::SetText(t) => {
            if field.text().map_or_default(|s| s.to_string()) != *t {
                field.setText(Some(&NSString::from_str(t)));
            }
        }
    }
}

fn measure(_backend: &mut Uikit, h: &Retained<UIView>, p: Proposal) -> Size {
    // Grow to the proposed width (a text entry fills its row); natural single-line height.
    let fit = h.sizeThatFits(CGSize::new(1.0e6, 1.0e6));
    let w = p.width.unwrap_or(fit.width).max(120.0);
    Size::new(w, fit.height.ceil().max(34.0))
}

/// Drop the retained target when the view goes away.
///
/// Without this the map grows by one entry per realized combo box, and its key is the view's
/// address, which the allocator reuses: a later view landing on a freed address would inherit
/// the dead node's target and misroute its events.
fn release(_backend: &mut Uikit, h: &Retained<UIView>) {
    TARGETS.with(|m| {
        m.borrow_mut()
            .remove(&(std::ptr::from_ref::<UIView>(h.as_ref()) as usize));
    });
}

day_spec::renderer!(crate::RENDERERS, Uikit,
    kind: KIND, props: ComboProps, patch: ComboPatch,
    make: make, update: update, measure: measure, release: release);
