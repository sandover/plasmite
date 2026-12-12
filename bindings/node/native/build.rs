/*
Purpose: Link the Node binding against libplasmite.
Exports: None (build script only).
Role: Resolve libplasmite search path for the N-API addon.
Invariants: Uses PLASMITE_LIB_DIR or repo-local target/ outputs.
Notes: Fails fast when libplasmite cannot be located.
Notes: Reruns when PLASMITE_LIB_DIR changes.
*/

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=PLASMITE_LIB_DIR");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        // The Windows extern blocks import directly from plasmite2.dll.
        return;
    }
    if target_os == "macos" {
        println!("cargo:rustc-link-arg=-Wl,-undefined,dynamic_lookup");
        println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path");
    } else if target_os == "linux" {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }

    let crate_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = crate_dir
        .parent()
        .and_then(|path| path.parent())
        .and_then(|path| path.parent())
        .expect("bindings/node/native should be three levels below repo root")
        .to_path_buf();

    let directory = env::var_os("PLASMITE_LIB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root.join("target").join(env::var("PROFILE").unwrap()));

    let name = if target_os == "macos" {
        "libplasmite.2.dylib"
    } else {
        "libplasmite.so.2"
    };
    let library = directory.join(name);
    assert!(
        library.is_file(),
        "build {} or set PLASMITE_LIB_DIR",
        library.display()
    );

    // Link the same versioned library the package ships beside the addon.
    println!("cargo:rerun-if-changed={}", library.display());
    println!("cargo:rustc-link-arg={}", library.display());
}
