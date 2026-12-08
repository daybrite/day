// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use crate::{AHandle, DayBridge, Material, java, jni::objects::JString};
use day_spec::{
    NodeId,
    controls::disclosure::{DisclosurePatch, DisclosureProps, KIND},
};

fn make(_: &mut Material, props: &DisclosureProps, id: NodeId) -> AHandle {
    crate::realize(KIND, |env| {
        let title = JString::from_str(env, &props.title)?;
        DayBridge::makeDisclosure(env, id.0 as i64, &title, props.expanded)
    })
}

fn update(_: &mut Material, h: &AHandle, patch: &DisclosurePatch) {
    java(|env| match patch {
        DisclosurePatch::Title(title) => {
            let title = JString::from_str(env, title)?;
            DayBridge::setDisclosureTitle(env, h.0.as_obj(), &title)
        }
        DisclosurePatch::Expanded(on) => DayBridge::setDisclosureExpanded(env, h.0.as_obj(), *on),
    });
}

day_spec::renderer!(crate::RENDERERS, Material, kind: KIND, props: DisclosureProps,
    patch: DisclosurePatch, make: make, update: update);
