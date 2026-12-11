// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// UIKit: the value in a label beside a `UIStepper`. The platform's stepper shows no value of
// its own (it is the two-segment minus | plus control), so the number stands in a label at
// its leading side, as it does in a Settings row. Holding a segment repeats and speeds up,
// which is how a wide range is crossed here; an app that wants a typed number uses
// `number_field` or the composed idiom. A programmatic `setValue:` sends no action, so the
// patch path needs no echo guard.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::controls::stepper::*;

use crate::Uikit;
use day_spec::{NodeId, Proposal, Size};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_ui_kit::{
    NSTextAlignment, UIColor, UIContentSizeCategoryAdjusting, UIControlEvents, UIFont,
    UIFontTextStyleBody, UILabel, UIStepper, UIView,
};

/// The gap between the value and the stepper, in points.
const GAP: f64 = 12.0;

struct StepperIvars {
    node: NodeId,
    decimals: u32,
    /// The width the value's label keeps: the widest the value can get, so the stepper stays
    /// put while the number changes.
    value_width: f64,
    label: Retained<UILabel>,
    stepper: Retained<UIStepper>,
}

define_class!(
    #[unsafe(super(UIView))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayStepperView"]
    #[ivars = StepperIvars]
    struct DayStepperView;

    impl DayStepperView {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            // SAFETY: UIView implements `layoutSubviews` (no arguments, void); this is its
            // override.
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            self.lay_out();
        }

        #[unsafe(method(stepped:))]
        fn stepped(&self, _sender: &AnyObject) {
            // Contained (§8.5): the emit dispatches into the app's handlers.
            day_spec::ffi_guard::contain((), || {
                let v = self.ivars().stepper.value();
                self.show(v);
                crate::emit(self.ivars().node, Event::custom(VALUE_TAG, v.to_string()));
            });
        }
    }
);

impl DayStepperView {
    fn new(mtm: MainThreadMarker, p: &StepperProps, node: NodeId) -> Retained<Self> {
        let stepper = UIStepper::new(mtm);
        stepper.setMinimumValue(p.min);
        stepper.setMaximumValue(p.max);
        stepper.setStepValue(p.step);
        stepper.setWraps(false);
        stepper.setAutorepeat(true);
        stepper.setValue(p.value);
        let label = UILabel::new(mtm);
        // SAFETY: unaudited Apple API; live operands on the main thread (crate note "Unsafe calls").
        unsafe {
            label.setFont(Some(&UIFont::preferredFontForTextStyle(
                UIFontTextStyleBody,
            )));
            label.setTextColor(Some(&UIColor::labelColor()));
        }
        label.setAdjustsFontForContentSizeCategory(true);
        label.setTextAlignment(NSTextAlignment::Right);
        // The widest the number gets is at one end of its range.
        let mut value_width: f64 = 0.0;
        for end in [p.min, p.max, p.value] {
            label.setText(Some(&NSString::from_str(&fmt_value(end, p.decimals))));
            value_width = value_width.max(label.sizeThatFits(CGSize::new(1.0e6, 1.0e6)).width);
        }
        label.setText(Some(&NSString::from_str(&fmt_value(p.value, p.decimals))));
        let this = Self::alloc(mtm).set_ivars(StepperIvars {
            node,
            decimals: p.decimals,
            value_width: value_width.ceil(),
            label: label.clone(),
            stepper: stepper.clone(),
        });
        // SAFETY: UIView's `init` on a fresh DayStepperView allocation with its ivars set.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        // SAFETY: UIControl does not retain its target; the stepper is a subview and an ivar of
        // `this`, so `this` outlives its actions. `stepped:` takes the sender. Main thread.
        unsafe {
            stepper.addTarget_action_forControlEvents(
                Some(&this as &DayStepperView as &AnyObject),
                sel!(stepped:),
                UIControlEvents::ValueChanged,
            );
        }
        this.addSubview(&label);
        this.addSubview(&stepper);
        this
    }

    fn show(&self, v: f64) {
        let iv = self.ivars();
        iv.label
            .setText(Some(&NSString::from_str(&fmt_value(v, iv.decimals))));
    }

    /// The stepper at its own size on the trailing side, the value filling what is left of it,
    /// both centered. Mirrored in a right-to-left layout, as the system mirrors a row.
    fn lay_out(&self) {
        let iv = self.ivars();
        let size = self.bounds().size;
        let s = iv.stepper.sizeThatFits(CGSize::new(1.0e6, 1.0e6));
        let value_w = (size.width - s.width - GAP).max(0.0);
        let rtl = self.effectiveUserInterfaceLayoutDirection()
            == objc2_ui_kit::UIUserInterfaceLayoutDirection::RightToLeft;
        let (value_x, stepper_x) = if rtl {
            (s.width + GAP, 0.0)
        } else {
            (0.0, value_w + GAP)
        };
        iv.label.setFrame(CGRect::new(
            CGPoint::new(value_x, 0.0),
            CGSize::new(value_w, size.height),
        ));
        iv.stepper.setFrame(CGRect::new(
            CGPoint::new(stepper_x, ((size.height - s.height) / 2.0).max(0.0)),
            s,
        ));
    }
}

fn make(_backend: &mut Uikit, p: &StepperProps, id: NodeId) -> Retained<UIView> {
    let composite = DayStepperView::new(crate::mtm(), p, id);
    Retained::into_super(composite)
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "`day_spec::renderer!` fixes the signature: the patch arrives by reference"
)]
fn update(_backend: &mut Uikit, h: &Retained<UIView>, patch: &StepperPatch) {
    let StepperPatch::SetValue(v) = patch;
    let Some(composite) = (**h).downcast_ref::<DayStepperView>() else {
        return;
    };
    composite.ivars().stepper.setValue(*v);
    composite.show(*v);
}

/// Natural size: the value at its widest, the gap, and the stepper at the size UIKit gives it.
fn measure(_backend: &mut Uikit, h: &Retained<UIView>, _p: Proposal) -> Size {
    let Some(composite) = (**h).downcast_ref::<DayStepperView>() else {
        return Size::new(140.0, 32.0);
    };
    let iv = composite.ivars();
    let s = iv.stepper.sizeThatFits(CGSize::new(1.0e6, 1.0e6));
    Size::new(
        (iv.value_width + GAP + s.width).ceil(),
        s.height.ceil().max(32.0),
    )
}

day_spec::renderer!(crate::RENDERERS, Uikit,
    kind: KIND, props: StepperProps, patch: StepperPatch,
    make: make, update: update, measure: measure);
