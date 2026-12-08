// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use crate::{AppKit, DayTarget, TARGETS, ptr_of, view_of};
use day_spec::controls::disclosure::{DisclosurePatch, DisclosureProps, KIND};
use day_spec::{NodeId, Proposal, Size};
use objc2::{MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::{
    NSAccessibility, NSBezelStyle, NSButton, NSButtonType, NSClickGestureRecognizer,
    NSLayoutAttribute, NSStackView, NSTextField, NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::NSString;

fn make(backend: &mut AppKit, props: &DisclosureProps, id: NodeId) -> Retained<NSView> {
    let mtm = backend.mtm();
    let stack = NSStackView::new(mtm);
    stack.setOrientation(NSUserInterfaceLayoutOrientation::Horizontal);
    stack.setAlignment(NSLayoutAttribute::CenterY);
    stack.setSpacing(4.0);
    let target = DayTarget::new(mtm, id);
    let title = NSString::from_str(&props.title);
    // SAFETY: TARGETS retains DayTarget for the lifetime of the stack.
    let disclosure = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(""),
            Some(&*target),
            Some(sel!(action:)),
            mtm,
        )
    };
    disclosure.setButtonType(NSButtonType::PushOnPushOff);
    disclosure.setBezelStyle(if props.grouped {
        NSBezelStyle::Disclosure
    } else {
        NSBezelStyle::PushDisclosure
    });
    disclosure.setState(isize::from(props.expanded));
    disclosure.setAccessibilityLabel(Some(&title));
    disclosure.setAccessibilityExpanded(props.expanded);
    let caption = NSTextField::labelWithString(&title, mtm);
    caption.setAccessibilityElement(false);
    // SAFETY: the stack owns the button. Its public performClick: action takes a sender.
    let click = unsafe {
        NSClickGestureRecognizer::initWithTarget_action(
            NSClickGestureRecognizer::alloc(mtm),
            Some(&*disclosure),
            Some(sel!(performClick:)),
        )
    };
    caption.addGestureRecognizer(&click);
    if props.grouped {
        stack.addArrangedSubview(&disclosure);
        stack.addArrangedSubview(&caption);
    } else {
        stack.addArrangedSubview(&caption);
        stack.addArrangedSubview(&disclosure);
    }
    let view = view_of(&stack);
    TARGETS.with(|m| m.borrow_mut().insert(ptr_of(&view), target));
    view
}

fn update(_: &mut AppKit, h: &Retained<NSView>, patch: &DisclosurePatch) {
    let Some(stack) = h.downcast_ref::<NSStackView>() else {
        return;
    };
    let children = stack.arrangedSubviews();
    let first = children.objectAtIndex(0);
    let second = children.objectAtIndex(1);
    let (disclosure, caption) = if first.downcast_ref::<NSButton>().is_some() {
        (first, second)
    } else {
        (second, first)
    };
    let (Some(disclosure), Some(caption)) = (
        disclosure.downcast_ref::<NSButton>(),
        caption.downcast_ref::<NSTextField>(),
    ) else {
        return;
    };
    match patch {
        DisclosurePatch::Title(title) => {
            let title = NSString::from_str(title);
            caption.setStringValue(&title);
            disclosure.setAccessibilityLabel(Some(&title));
        }
        DisclosurePatch::Expanded(on) => {
            disclosure.setState(isize::from(*on));
            disclosure.setAccessibilityExpanded(*on);
        }
    }
}

fn measure(_: &mut AppKit, h: &Retained<NSView>, _: Proposal) -> Size {
    let size = h.fittingSize();
    Size::new(size.width.ceil(), size.height.ceil())
}

day_spec::renderer!(crate::RENDERERS, AppKit, kind: KIND, props: DisclosureProps,
    patch: DisclosurePatch, make: make, update: update, measure: measure);
