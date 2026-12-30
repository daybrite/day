// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// UIKit: the native tier, UIRefreshControl. The piece's realized node is a passthrough host
// `UIView` subclass (DayRefreshHost): when day-core mounts the wrapped scrollable into it
// (generic `addSubview`), `didAddSubview:` sees the `UIScrollView` (a `UITableView` from `list()`
// is one) and assigns the prepared `UIRefreshControl` to its `refreshControl` property; the
// attach is fully piece-internal, no framework child hook needed. The control's `valueChanged`
// fires on a user pull and reports back through `Event::custom` (§8.2); `RefreshPatch` drives
// `beginRefreshing`/`endRefreshing` for the programmatic path.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::controls::pullrefresh::*;

use crate::Uikit;
use day_spec::NodeId;
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_ui_kit::{
    UIControlEvents, UIGestureRecognizerState, UIPanGestureRecognizer, UIRefreshControl,
    UIScrollView, UIView,
};
use std::cell::Cell;

struct HostIvars {
    control: Retained<UIRefreshControl>,
    node: NodeId,
    pending: Cell<bool>,
}

define_class!(
    #[unsafe(super(UIView))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayRefreshHost"]
    #[ivars = HostIvars]
    struct RefreshHost;

    impl RefreshHost {
        /// day-core mounts the wrapped scrollable as a direct subview; hand it the refresh control.
        #[unsafe(method(didAddSubview:))]
        fn did_add_subview(&self, subview: &UIView) {
            if let Some(sv) = subview.downcast_ref::<UIScrollView>() {
                sv.setRefreshControl(Some(&self.ivars().control));
                // SAFETY: The host owns this subview and removes its target before
                // detachment. The selector takes the scroll view's pan recognizer.
                unsafe {
                    sv.panGestureRecognizer().addTarget_action(self, sel!(refreshPan:));
                }
            }
        }

        #[unsafe(method(willRemoveSubview:))]
        fn will_remove_subview(&self, subview: &UIView) {
            if let Some(sv) = subview.downcast_ref::<UIScrollView>() {
                // SAFETY: Remove precisely the target installed by didAddSubview:.
                unsafe {
                    sv.panGestureRecognizer().removeTarget_action(Some(self), Some(sel!(refreshPan:)));
                }
                self.ivars().pending.set(false);
                sv.setRefreshControl(None);
            }
        }

        // UIKit can send valueChanged while the finger is still down. A fast
        // response can then reload the table and end refreshing mid-drag, leaving
        // the navigation search bar stranded at the old overscroll offset.
        #[unsafe(method(refreshPulled:))]
        fn refresh_pulled(&self, _sender: &UIRefreshControl) {
            let pulling = self.subviews().iter().any(|view| {
                view.downcast_ref::<UIScrollView>().is_some_and(|sv| {
                    matches!(sv.panGestureRecognizer().state(),
                        UIGestureRecognizerState::Began | UIGestureRecognizerState::Changed)
                })
            });
            self.ivars().pending.set(pulling);
            if !pulling {
                self.begin();
            }
        }

        #[unsafe(method(refreshPan:))]
        fn refresh_pan(&self, pan: &UIPanGestureRecognizer) {
            if !self.ivars().pending.get() {
                return;
            }
            match pan.state() {
                UIGestureRecognizerState::Ended => {
                    self.ivars().pending.set(false);
                    self.begin();
                }
                UIGestureRecognizerState::Cancelled | UIGestureRecognizerState::Failed => {
                    self.ivars().pending.set(false);
                    self.ivars().control.endRefreshing();
                }
                _ => {}
            }
        }
    }
);

impl RefreshHost {
    fn begin(&self) {
        crate::emit(self.ivars().node, Event::custom("pullrefresh:begin", ""));
    }
}

fn make(_backend: &mut Uikit, p: &RefreshProps, id: NodeId) -> Retained<UIView> {
    let mtm = MainThreadMarker::new().unwrap();
    let control: Retained<UIRefreshControl> =
        // SAFETY: `init` on a fresh UIRefreshControl allocation (UIControl's designated no-argument
        // initializer) returns the initialized control. Main thread (`mtm`).
        unsafe { msg_send![UIRefreshControl::alloc(mtm), init] };
    if p.refreshing {
        control.beginRefreshing();
    }
    let host = RefreshHost::alloc(mtm).set_ivars(HostIvars {
        control,
        node: id,
        pending: Cell::new(false),
    });
    // SAFETY: `host` is a fresh DayRefreshHost with ivars set; UIView's `init` takes no arguments
    // and returns the initialized view.
    let host: Retained<RefreshHost> = unsafe { msg_send![super(host), init] };
    // SAFETY: The host owns the control, which holds the target weakly.
    // refreshPulled: accepts the sending UIRefreshControl.
    unsafe {
        host.ivars().control.addTarget_action_forControlEvents(
            Some(&host),
            sel!(refreshPulled:),
            UIControlEvents::ValueChanged,
        );
    }
    Retained::into_super(host)
}

fn update(_backend: &mut Uikit, h: &Retained<UIView>, patch: &RefreshPatch) {
    let Some(host) = (**h).downcast_ref::<RefreshHost>() else {
        return;
    };
    let control = &host.ivars().control;
    let RefreshPatch::SetRefreshing(on) = patch;
    if *on {
        if !control.isRefreshing() {
            control.beginRefreshing();
        }
    } else if control.isRefreshing() {
        control.endRefreshing();
    }
}

day_spec::renderer!(crate::RENDERERS, Uikit,
    kind: KIND, props: RefreshProps, patch: RefreshPatch,
    make: make, update: update, measure: day_spec::fill_measure);
