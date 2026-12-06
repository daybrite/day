// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Generates the daybridge glue for the HarmonyOS location arm in src/ohos.rs (docs/bridge.md).
//! Runs on any host with no foreign toolchain installed.
fn main() {
    if matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("ios" | "macos")
    ) {
        println!("cargo:rerun-if-changed=src/AppleLocation.m");
        cc::Build::new()
            .file("src/AppleLocation.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("day_location_services");
        println!("cargo:rustc-link-lib=framework=Contacts");
        println!("cargo:rustc-link-lib=framework=CoreLocation");
    }
    day_build::bridge::generate().expect("day-build: bridge codegen");
}
