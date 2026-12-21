// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Synthetic text fixture shared by the conformance suite and scripts/layout.
//! The native references use the same strings, styles and wrapping width.

use day::prelude::*;
use day::{Case, Drive};

fn specimen(scale: Signal<f64>) -> impl Piece {
    let (body, caption) = if cfg!(target_os = "android") {
        (
            TextPreset::material(MaterialType::BODY_LARGE, None),
            TextPreset::material(MaterialType::BODY_SMALL, None),
        )
    } else {
        (TextPreset::new(Font::Body), TextPreset::new(Font::Caption))
    };
    column((
        label("Ag").preset(&body).id(day::id!(metric_first)),
        label("Ag").preset(&body).id(day::id!(metric_second)),
        // These wrappers change the paint or width, leaving the text edges intact.
        label("Ag")
            .preset(&body)
            .background(SystemColor::Surface)
            .padding(Insets::symmetric(4.0, 0.0))
            .width(120.0)
            .wrapper_id(day::id!(metric_decorated)),
        row((
            label("Ag")
                .preset(&body)
                .font_scale(scale)
                .id(day::id!(metric_lead)),
            label("Ag").preset(&caption).id(day::id!(metric_caption)),
        ))
        .align(VAlign::FirstBaseline),
        label("Open the next message in the inbox")
            .preset(&body)
            .id(day::id!(metric_wrap))
            .width(216.0),
        label("Ag")
            .preset(&body)
            .id(day::id!(metric_span))
            .grow(Dimension::Width),
        label("Ag")
            .preset(&body)
            .max_text_scale(1.0)
            .id(day::id!(metric_capped)),
    ))
    .align(HAlign::Leading)
}

// Distances are in logical units relative to siblings, independent of the window origin.
fn metrics() -> Option<[f64; 8]> {
    day_core::try_with_tree(|tree| {
        let frame = |id| tree.node_frame(tree.find_by_id(id)?);
        let first = frame("metric_first")?;
        let second = frame("metric_second")?;
        let lead = frame("metric_lead")?;
        let caption = frame("metric_caption")?;
        Some([
            first.size.height,
            second.origin.y - first.origin.y - first.size.height,
            lead.size.height,
            caption.origin.y - lead.origin.y,
            frame("metric_wrap")?.size.height,
            frame("metric_span")?.size.width,
            frame("metric_decorated")?.origin.y - second.origin.y - second.size.height,
            frame("metric_capped")?.size.height,
        ])
    })?
}

#[day::test]
fn layout_metrics_round_trip() -> Case {
    let scale = Signal::new(1.0);
    Case::new()
        .page(move || specimen(scale))
        .drive(move |d: Drive| async move {
            d.wait_idle().await?;
            let original = metrics();
            d.check(
                original.is_some_and(|m| m[0] > 0.0 && m[1] >= -0.5 && m[4] >= m[0] && m[5] > 0.0),
                "body labels have positive height and do not overlap",
            )?;
            d.check(
                original.is_some_and(|m| (m[6] - m[1]).abs() <= 0.5),
                "the decorated label keeps the bare label's vertical spacing",
            )?;
            scale.set(1.5);
            d.wait_idle().await?;
            d.assert_visible("metric_caption").await?;
            d.check(
                metrics().zip(original).is_some_and(|(large, normal)| {
                    large[2] > normal[2] && large[0] == normal[0] && large[1] == normal[1]
                }),
                "only the scaled lead grows",
            )?;
            scale.set(1.0);
            d.wait_idle().await?;
            d.check_eq(metrics(), original)?;
            day_core::note_text_size_changed();
            d.wait_idle().await?;
            d.check_eq(metrics(), original)
        })
}

#[cfg(any(target_os = "ios", target_os = "android", target_os = "macos"))]
pub fn record() -> impl Piece {
    // These fixtures use synthetic labels. Keep the measured text column's proposal
    // independent of the system symbol and the switch section.
    #[cfg(target_os = "ios")]
    fn reading() -> Option<[f64; 10]> {
        let m = metrics()?;
        day_core::try_with_tree(|tree| {
            let height = |id| Some(tree.node_frame(tree.find_by_id(id)?)?.size.height);
            Some([
                m[0],
                m[1],
                m[2],
                m[3],
                m[4],
                m[5],
                m[6],
                m[7],
                height("metric_symbol")?,
                height("metric_switch")?,
            ])
        })?
    }
    #[cfg(not(target_os = "ios"))]
    let reading = metrics;

    let task = day::task(async move {
        // A running simulator can deliver several layout passes per settings change.
        // Publish each distinct result atomically so the driver can wait for it to settle.
        let dir = day::app_temp_dir();
        let mut last = None;
        loop {
            day::sleep(200).await;
            if let Some(values) = reading()
                && last != Some(values)
            {
                let path = dir.join("day-layout.tmp");
                std::fs::write(&path, format!("{values:?}")).expect("write metrics");
                std::fs::rename(path, dir.join("day-layout.json")).expect("publish metrics");
                last = Some(values);
            }
        }
    });
    Scope::current().on_cleanup(move || task.abort());
    let text = specimen(Signal::new(1.0));
    #[cfg(target_os = "ios")]
    let text = text.overlay(column((
        image(crate::res::vectors::star_fill.symbol())
            .symbol_font(Font::Body)
            .id(day::id!(metric_symbol)),
        section((labeled("Ag", toggle(Signal::new(false))),)).wrapper_id(day::id!(metric_switch)),
    )));
    text
}
