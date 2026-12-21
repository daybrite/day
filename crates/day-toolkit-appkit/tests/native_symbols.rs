// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_os = "macos"))]
fn main() {}

/// Give a real system symbol and a deliberately missing one the same synthetic
/// wide SVG fallback. Its size identifies which artwork AppKit actually loaded.
#[cfg(target_os = "macos")]
fn main() {
    use day_spec::{Icon, VectorName};
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSSize;

    let mtm = MainThreadMarker::new().expect("native test runs on main thread");
    let dir = std::env::temp_dir().join(format!("day-symbol-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: this standalone test sets its own staging root before AppKit starts.
    unsafe { std::env::set_var("DAY_VECTOR_SVG_ROOT", &dir) };
    let _app = NSApplication::sharedApplication(mtm);
    let fallback = NSSize::new(73.0, 11.0);
    let load = |name: &str| {
        day_toolkit_appkit::toolbar_image(&Icon(name.to_owned()), "Fixture", mtm)
            .expect("missing toolbar glyph")
    };
    for (stem, available) in [("person_crop_circle", true), ("day_missing_fixture", false)] {
        std::fs::write(
            dir.join(format!("{stem}.svg")),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="73" height="11"><rect width="73" height="11"/></svg>"#,
        )
        .unwrap();
        let vector = VectorName::from_static(stem);
        assert_eq!(load(vector.as_str()).size(), fallback);
        let preferred = load(vector.symbol().as_str());
        assert_eq!(preferred.size() != fallback, available, "{stem}");
        assert!(preferred.isTemplate());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
