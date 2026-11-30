//! Purpose: Compile vendored Lite3 C sources plus the local shim for Rust FFI.
//! Role: Cargo build-script; configures `cc` inputs/includes and rebuild triggers.
//! Invariants: `cargo:rerun-if-changed` covers the C sources used by Plasmite.
//! Invariants: Produces a `lite3` object library linked into the Rust crate.
//! Invariants: Builds the pinned Lite3 snapshot in C11 mode.
//! Invariants: Source builds identify their Git revision and local changes.
use std::env;
use std::path::PathBuf;
mod build_version;

fn main() {
    let target = env::var("TARGET").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    println!("cargo:rerun-if-changed=build_version.rs");
    let identity = build_version::build_identity(&manifest_dir, &version);
    println!("cargo:rustc-env=PLASMITE_BUILD_VERSION={identity}");
    let lite3_dir = manifest_dir.join("vendor").join("lite3");
    let include_dir = lite3_dir.join("include");
    let lib_dir = lite3_dir.join("lib");
    println!("cargo:rerun-if-changed=c/lite3_shim.c");
    println!("cargo:rerun-if-changed=c/lite3_builder.c");
    println!("cargo:rerun-if-changed=c/json_view.c");
    println!("cargo:rerun-if-changed=c/json_view.h");
    println!("cargo:rerun-if-changed=c/lite3_shim.h");
    println!("cargo:rerun-if-changed=vendor/lite3/include/lite3.h");
    println!("cargo:rerun-if-changed=vendor/lite3/include/lite3_context_api.h");
    println!("cargo:rerun-if-changed=vendor/lite3/src/lite3.c");
    println!("cargo:rerun-if-changed=vendor/lite3/src/json_dec.c");
    println!("cargo:rerun-if-changed=vendor/lite3/src/json_enc.c");
    println!("cargo:rerun-if-changed=vendor/lite3/src/ctx_api.c");
    println!("cargo:rerun-if-changed=vendor/lite3/src/debug.c");
    println!("cargo:rerun-if-changed=vendor/lite3/lib/yyjson/yyjson.c");
    println!("cargo:rerun-if-changed=vendor/lite3/lib/nibble_base64/base64.c");

    if target.contains("apple-darwin") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libplasmite.2.dylib");
    } else if !target.contains("windows-msvc") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libplasmite.so.2");
    }

    if target.contains("apple-darwin") {
        println!("cargo:rerun-if-changed=c/notify_shim.c");
        // cc otherwise uses the SDK's minimum, which can compile away the
        // availability checks even while Rust targets an older macOS host.
        let deployment = env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| {
            if target.starts_with("aarch64") {
                "11.0".into()
            } else {
                "10.12".into()
            }
        });
        cc::Build::new()
            .file(manifest_dir.join("c").join("notify_shim.c"))
            .flag(format!("-mmacosx-version-min={deployment}"))
            .flag_if_supported("-std=gnu11")
            .compile("plasmite_notify");
    }

    let mut build = cc::Build::new();
    build
        .include(&include_dir)
        .include(&lib_dir)
        .file(lite3_dir.join("src").join("lite3.c"))
        .file(lite3_dir.join("src").join("json_dec.c"))
        .file(lite3_dir.join("src").join("json_enc.c"))
        .file(lite3_dir.join("src").join("ctx_api.c"))
        .file(lite3_dir.join("src").join("debug.c"))
        .file(lite3_dir.join("lib").join("yyjson").join("yyjson.c"))
        .file(lite3_dir.join("lib").join("nibble_base64").join("base64.c"))
        .file(manifest_dir.join("c").join("lite3_shim.c"))
        .file(manifest_dir.join("c").join("json_view.c"))
        .file(manifest_dir.join("c").join("lite3_builder.c"));

    configure_lite3_compiler(&mut build, &target);
    build.compile("lite3");
}

fn configure_lite3_compiler(build: &mut cc::Build, target: &str) {
    if target.contains("windows-msvc") {
        if !has_user_cc_override(target) {
            build.compiler("clang-cl");
        }
    } else {
        build.flag_if_supported("-std=gnu11");
    }
}

fn has_user_cc_override(target: &str) -> bool {
    let target_cc = format!("CC_{target}");
    let target_cc_underscored = format!("CC_{}", target.replace('-', "_"));
    env::var_os("CC").is_some()
        || env::var_os(target_cc).is_some()
        || env::var_os(target_cc_underscored).is_some()
}
