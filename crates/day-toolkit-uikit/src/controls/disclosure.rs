// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use crate::Uikit;
use day_spec::controls::disclosure::{DisclosurePatch, DisclosureProps, KIND};
use day_spec::{Event, NodeId, Proposal, Size};
use objc2::rc::Retained;
use objc2_core_foundation::CGSize;
use objc2_foundation::NSString;
use objc2_ui_kit::UIView;

unsafe extern "C" {
    fn day_uikit_disclosure_new(
        title: &NSString,
        expanded: bool,
        node: u64,
        pressed: extern "C" fn(u64),
    ) -> *mut UIView;
    fn day_uikit_disclosure_title(header: &UIView, title: &NSString);
    fn day_uikit_disclosure_expanded(header: &UIView, expanded: bool);
}

extern "C" fn pressed(node: u64) {
    crate::emit(NodeId(node), Event::Pressed);
}

fn make(_: &mut Uikit, props: &DisclosureProps, id: NodeId) -> Retained<UIView> {
    let title = NSString::from_str(&props.title);
    // SAFETY: the main-thread shim returns an owned UIButton and retains the title.
    unsafe {
        Retained::from_raw(day_uikit_disclosure_new(
            &title,
            props.expanded,
            id.0,
            pressed,
        ))
        .expect("UIKit disclosure header")
    }
}

fn update(_: &mut Uikit, header: &Retained<UIView>, patch: &DisclosurePatch) {
    // SAFETY: header comes from make and the shim retains the title during the call.
    unsafe {
        match patch {
            DisclosurePatch::Title(title) => {
                day_uikit_disclosure_title(header, &NSString::from_str(title));
            }
            DisclosurePatch::Expanded(expanded) => day_uikit_disclosure_expanded(header, *expanded),
        }
    }
}

fn measure(_: &mut Uikit, header: &Retained<UIView>, p: Proposal) -> Size {
    let fit = header.sizeThatFits(CGSize::new(p.width.unwrap_or(f64::MAX), f64::MAX));
    Size::new(p.width.unwrap_or(fit.width), fit.height)
}

day_spec::renderer!(crate::RENDERERS, Uikit, kind: KIND, props: DisclosureProps,
    patch: DisclosurePatch, make: make, update: update, measure: measure);
