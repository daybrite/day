// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

fn main() {
    if std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("apple") {
        println!("cargo:rerun-if-changed=src/thumbnail.m");
        cc::Build::new()
            .file("src/thumbnail.m")
            .flag("-fobjc-arc")
            .compile("day_thumbnail");
        for name in ["CoreGraphics", "ImageIO", "Foundation"] {
            println!("cargo:rustc-link-lib=framework={name}");
        }
    }
}
