# Building Plasmite

## What gets built

- The `plasmite` crate: the Rust library, the `plasmite` and `pls` binaries, and the C library. `Cargo.toml` builds the library as an `rlib` for Rust, a shared library for the bindings and a static archive for C programs.
- The vendored yyjson parser under `vendor/yyjson/` and `c/json_view.c`, the C interface Rust uses to inspect parsed JSON.
- `c/notify_shim.c`, the macOS wake-up bridge, which uses shared-address waits only where the SDK and OS provide them.
- The web UI font, vendored Inconsolata under `ui/fonts/` and embedded in the server binary (source and checksum in `ui/fonts/README.md`).

Cargo names the shared library `libplasmite.so`, `libplasmite.dylib` or `plasmite.dll`. The bindings load the major-versioned name instead (`libplasmite.so.2`, `libplasmite.2.dylib`, `plasmite2.dll`), so `just abi` and the binding test recipes stage that name next to Cargo's output with `scripts/stage_versioned_library.sh`. [Releasing](record/releasing.md#native-library-major-version) explains the versioning.

Cargo builds three independent dependency graphs. The root crate, the native Node add-on in `bindings/node/native` and the portable reader in `bindings/node/portable-core` each have a `Cargo.lock`. Run `just audit` to check all three. When you change shared reader code, follow the [portable build instructions](../bindings/node/portable-core/README.md) to refresh the npm artifact.

## Install the CLI from source

Use a source build to try changes that have not reached a release. You need Git, the Rust toolchain pinned in `rust-toolchain.toml` and a C compiler. From a checkout, run:

```console
cargo install --path . --locked --force --bin plasmite
plasmite --version
```

This replaces a Cargo-managed Plasmite installation. If `plasmite --version` still shows an older version, an npm, Python or Homebrew install comes first on your `PATH`; put Cargo's bin directory ahead of it.

On Windows, see [Windows builds](#windows-builds).

## JSON parser vendoring

Plasmite builds yyjson from the files in this repository. `vendor/yyjson.sha256` pins the source, header and license. See the [vendor notes](../vendor/README.md) for their provenance. Cargo and Rustup can still need network access to fetch uncached crates and toolchains.

`build.rs` uses `cc` to compile `vendor/yyjson/yyjson.c` and `c/json_view.c` into the `plasmite_json` static archive. On macOS it also compiles `c/notify_shim.c` into `libplasmite_notify.a`.

The macOS bridge weak-links the shared-address wait calls and uses them only on macOS 14.4 or later; an SDK without the header compiles a stub. Its deployment target follows `MACOSX_DEPLOYMENT_TARGET`, defaulting to macOS 10.12 on Intel and 11.0 on Apple Silicon, so the availability checks hold even when the SDK targets a newer OS. Older systems fall back to semaphores and polling with the same file format.

Verify the parser snapshot offline with `just verify-yyjson`. [Testing](record/testing.md#bindings-and-the-c-abi) covers the sanitizer run.

## Build profiles and disk use

Development and test builds keep line-table debug information for Plasmite and drop it for dependencies, which preserves useful backtraces without paying to build and link dependency debug data. For full variable inspection, set `CARGO_PROFILE_DEV_DEBUG=2` or `CARGO_PROFILE_TEST_DEBUG=2` for that session.

Cargo can leave old build files in `target/` when you change dependencies, flags or toolchains. `just check` runs `cargo clean` when `target/` passes 5 GiB. Below that limit, Cargo can reuse the files that still match the next build or check.

[Testing](record/testing.md) says which checks to run before you push, merge and release.

## Local developer server

`just serve-dev` builds the CLI, seeds a demo pool under `/tmp/plasmite-dev/pools` and starts the browser interface at `http://127.0.0.1:9009/ui`. Its HTTPS listener takes an ephemeral loopback port so it never collides with another server. Use `just serve-status` and `just serve-log` to inspect it and `just serve-stop` to stop it. These recipes stop only the process they started, after checking its executable, pool directory and listener arguments; a stale PID that now names another process causes a refusal.

To exercise HTTPS access, find the dev server's HTTPS address with `./target/debug/plasmite serve status`, then create a key. Replace `HTTPS_PORT` with the port from the status output.

```bash
./target/debug/plasmite --dir /tmp/plasmite-dev/pools access invite laptop
# On the client, paste the key at the hidden prompt:
./target/debug/plasmite access connect https://127.0.0.1:HTTPS_PORT
```

`access invite` prints the key; keep it private.

For a server that lasts only as long as one command, use `just serve-with '<command>'`. Both recipes use the fixed port 9009, report a startup failure if another process holds it, and wait up to ten seconds for the server's ready file before running anything. An early exit or timeout prints the server log and cleans up.

To review command help, human output, JSON output, finite history and recovery errors in one pass, run:

```bash
cargo build --bin plasmite
bash scripts/cli_ux_tour.sh
```

The tour logs to `tmp/cli-ux-tour.log` and removes its temporary pool and access directories when it finishes. Its `serve status` step reads the current user's server registry.

## Python tooling

Use `uv` for every Python environment and package operation (`uv venv`, `uv pip`, `uv tool`, `uv run`). Keep bare `pip` commands out of docs and runbooks.

## SDK archives

To link a C program against `include/plasmite.h`, build a release-style SDK archive from source:

```bash
just sdk-from-source                       # on Linux x86_64
just sdk-from-source aarch64-apple-darwin  # on Apple Silicon
```

This builds `plasmite`, `pls` and the shared and static libraries, creates `dist/plasmite_<version>_<platform>.tar.gz` in the [SDK layout](record/distribution.md#sdk-layout), and checks the extracted archive. The smoke check runs the target binaries, so use a host that can run them. To use the shared library through pkg-config, replace `VERSION` with the package version and use the archive suffix for your target.

```bash
mkdir -p /path/to/sdk
tar -xzf dist/plasmite_VERSION_linux_amd64.tar.gz -C /path/to/sdk
export PKG_CONFIG_PATH=/path/to/sdk/lib/pkgconfig
pkg-config --cflags --libs plasmite
```

`scripts/build_release_artifacts.sh <target-triple> [--static]` builds the native artifacts once per target. The release workflow packages the SDK, Python wheels and Node native assets from that output for the channels each target supports. [Releasing](record/releasing.md) covers publication. [Distribution](record/distribution.md) lists the channels and what each platform needs.

To check a Linux x86_64 wheel against the glibc 2.35 baseline, build the SDK on that baseline and run:

```bash
bash scripts/python_wheel_smoke.sh --sdk-dir /path/to/sdk \
  --manylinux-platform manylinux_2_35_x86_64
```

The check uses `auditwheel` and rejects a newer glibc dependency instead of only renaming the wheel. Omit both options to check wheels against the local release build.

### pkg-config file

The `plasmite.pc` file in an SDK archive must:

- Be named `plasmite` (not `libplasmite`).
- Provide `Cflags: -I...` for `include/plasmite.h`.
- Link the shared library for the current major version: `-L... -l:libplasmite.so.2` on Linux or `-L... -lplasmite.2` on macOS.
- On Linux, provide `Libs.private: -lpthread -ldl -lm` for consumers of `libplasmite.a`.

## Release targets

Edit [release/targets.json](../release/targets.json) to change the targets, runners, or artifacts that the release workflows build. The [install matrix](record/distribution.md#install-matrix) states each channel's tier, and [Releasing](record/releasing.md#support-tiers) defines the tiers. Run `just check-release-targets` after a change to check the manifest, the install matrix, and the workflow scripts that use it.

How the release builds meet each platform baseline:

- **Linux x64 and ARM64.** Native Ubuntu 22.04 runners build the SDKs, npm native assets and Python wheels against glibc 2.35. The wheel checks verify the `manylinux_2_35_x86_64` or `manylinux_2_35_aarch64` tag and the bundled binaries.
- **macOS.** Native artifacts use deployment targets of macOS 10.12 on Intel and macOS 11 on Apple silicon. Wheel tags state the architecture and minimum OS of the extension, CLI and library; a single-architecture build does not claim `universal2`. Release smoke tests run only on the CI hosts' macOS versions.
- **Linux ARMv7 preview.** The build uses `-march=armv7-a -mfpu=vfpv3-d16 -mfloat-abi=hard` and an Ubuntu 22.04 sysroot. Release checks run the archive under QEMU and exchange a pool between the ARM64 and ARMv7 CLIs.
- **Windows ARM64.** Release builds check the native binaries' machine type, link a C program and exercise the npm and Python package runners.
- **Python wheels.** Releases ship `cp311-abi3` wheels with the native extension for CPython 3.11 and newer, `cp310-cp310` wheels for CPython 3.10 except on Windows ARM64, and platform-specific `py3-none` fallback wheels for PyPy and free-threaded CPython. The wheel checks build each variant from the source archive, check its contents and tags, and install and exercise every wheel.

## Windows builds

Build in a Visual Studio developer terminal with the Windows SDK, the C++ linker and `clang-cl` on `PATH`. For an x64 build, use the x64 developer terminal and Rust target.

For a native Windows ARM64 build, install the ARM64 MSVC component and Windows SDK. In a Developer Command Prompt, run these commands with the path to your Build Tools installation.

```cmd
call "C:\path\to\BuildTools\Common7\Tools\VsDevCmd.bat" -arch=arm64 -host_arch=arm64
set CC_aarch64_pc_windows_msvc=clang-cl
cargo build --locked --target aarch64-pc-windows-msvc
```

Keep server state and saved connections on a filesystem that enforces Windows access control lists, such as NTFS. [Testing](record/testing.md#windows) lists the Windows-only test commands.

If the build cannot find `clang-cl`, add the Visual Studio LLVM tools to `PATH` in the developer terminal. Use `just verify-yyjson` to check the parser files if compilation reports a problem in the vendored source.

### Check Windows ARM64 packages locally

In a fresh checkout and a native Windows ARM64 developer shell with the [ARM64 build tools](#windows-builds), ARM64 Python and Node, Git Bash, `uv` and `jq`, run:

```bash
bash scripts/stage_windows_arm64_packages.sh
```

The script builds the packages, tests them in temporary directories, and writes passing candidates to `dist/windows-arm64-packages/`. The package runners check feeding, following with `--one`, serving over loopback and MCP over stdio. The installed Windows service has a separate [smoke test](record/testing.md#windows).

## Portable Node view backend

The Node package's HTTP client includes a checked WebAssembly (Wasm) core built from the shared Rust and C reader and input builder, so remote-only users need no native add-on or compiler. Maintainers build it with the pinned Rust toolchain and WASI SDK 34; see the [portable core build instructions](../bindings/node/portable-core/README.md). `npm run check:portable` verifies the artifact, its import-free interface and the shared-source manifest without building native code.
