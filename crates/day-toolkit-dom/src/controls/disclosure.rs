// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use crate::{Dom, DomHandle, label_size, listen, text};
use day_spec::controls::disclosure::{DisclosurePatch, DisclosureProps, KIND};
use day_spec::{NodeId, Proposal, Size};

fn make(dom: &mut Dom, props: &DisclosureProps, _: NodeId) -> DomHandle {
    let h = dom.element("summary");
    text(h.0, &props.title);
    dom.set_attr(
        &h,
        "aria-expanded",
        if props.expanded { "true" } else { "false" },
    );
    dom.listen(&h, listen::CLICK);
    h
}

fn update(dom: &mut Dom, h: DomHandle, patch: &DisclosurePatch) {
    match patch {
        DisclosurePatch::Title(title) => text(h.0, title),
        DisclosurePatch::Expanded(on) => {
            dom.set_attr(&h, "aria-expanded", if *on { "true" } else { "false" });
        }
    }
}

fn measure(h: DomHandle, p: Proposal) -> Size {
    let title = label_size(h.0, None, p.width.unwrap_or(f64::INFINITY));
    Size::new(title.width + 20.0, title.height.max(24.0))
}

day_spec::dom_renderer!(crate::register_renderer, Dom,
    kind: KIND, props: DisclosureProps, patch: DisclosurePatch,
    make: make, update: |dom, h: &DomHandle, patch| update(dom, *h, patch),
    measure: |_, h, p| measure(*h, p));

pub(super) mod group {
    use crate::Dom;

    day_spec::dom_renderer!(crate::register_renderer, Dom,
        kind: day_spec::controls::disclosure::GROUP_KIND, props: (),
        make: |dom: &mut Dom, &(), _| dom.element("details"));
}
