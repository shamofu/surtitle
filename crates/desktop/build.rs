// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest_dir = PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"),
        );
        let packaging = manifest_dir
            .parent()
            .and_then(|crates| crates.parent())
            .expect("crates/desktop must live two levels below repository root")
            .join("packaging");
        let rc_file = packaging.join("surtitle.rc");
        for file in ["surtitle.rc", "surtitle.ico", "surtitle.manifest"] {
            println!("cargo:rerun-if-changed={}", packaging.join(file).display());
        }
        // Both surtitle.exe and the native_host example run GPUI.
        embed_resource::compile_for_everything(
            &rc_file,
            embed_resource::ParamsIncludeDirs([&packaging]),
        )
        .manifest_required()
        .expect("Failed to compile Windows icon and application manifest");

        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            // GPUI's unoptimized view construction needs more than the PE linker's
            // default 1 MiB main-thread stack. Reserve virtual space; pages are
            // committed only as used. Worker stacks keep their runtime defaults.
            println!("cargo:rustc-link-arg-bin=surtitle=/STACK:8388608");
            println!("cargo:rustc-link-arg-examples=/STACK:8388608");
        }
    }
}
