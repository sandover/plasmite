//! Compile the vendored JSON parser and the macOS wake-up bridge.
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
    let yyjson = manifest_dir.join("vendor/yyjson");
    println!("cargo:rerun-if-changed=c/json_view.c");
    println!("cargo:rerun-if-changed=c/json_view.h");
    println!("cargo:rerun-if-changed=vendor/yyjson/yyjson.c");
    println!("cargo:rerun-if-changed=vendor/yyjson/yyjson.h");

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
        .include(&yyjson)
        .file(yyjson.join("yyjson.c"))
        .file(manifest_dir.join("c/json_view.c"));

    configure_c_compiler(&mut build, &target);
    build.compile("plasmite_json");
}

fn configure_c_compiler(build: &mut cc::Build, target: &str) {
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
