# Distribution

This document says what each install channel provides, which platforms each supports, and how the SDK archive is laid out.

`release/targets.json` owns the native target identifiers and tiers for the channels in the release matrix. `scripts/validate_distribution_targets.sh` checks the official target list and the cargo-binstall preview list against the manifest.

## Support tiers

A platform and channel combination is `official` when all of these hold:

- Users have a documented install command or artifact, with explicit prerequisites. Native binary channels need no source build; Rust and Go channels use their standard source toolchains.
- Automated smoke checks in CI or the release workflows exercise the install path.
- The install matrix below marks it `official`.

A combination is `preview` when its artifacts and install metadata exist and at least one release-time smoke check covers it, but coverage of its full target matrix is incomplete. Promotion to `official` needs a change to `release/targets.json` and this document, plus delivery evidence; publishing a preview artifact does not promote it.

## Platforms

Official platforms:
- macOS: `aarch64-apple-darwin`, `x86_64-apple-darwin`
- Linux: `x86_64-unknown-linux-gnu`
- Windows: `x86_64-pc-windows-msvc` via npm and PyPI release artifacts

Not currently targeted:
- Linux distro packages (`apt`, `yum`, `pacman` and so on), musl and Alpine, and ARMv6.

**Linux x86_64.** Ubuntu 22.04 runners build the release SDK, npm native assets and Python wheels against glibc 2.35. Native installs need glibc 2.35 or newer, as on Ubuntu 22.04 and Debian 12. The wheel smoke checks the `manylinux_2_35_x86_64` platform tag and bundled binaries. Check your system with `getconf GNU_LIBC_VERSION`.

**macOS.** Native artifacts target macOS 10.12 on Intel and macOS 11 on Apple Silicon. Python wheel tags state the architecture and minimum OS of the extension, bundled CLI and library; a single-architecture build does not claim `universal2`. These are compiler deployment targets: release smoke tests run only on the CI hosts, not on every older macOS release.

**Linux ARM preview.** The GitHub release includes SDK archives for two more targets:

- Linux ARM64: `aarch64-unknown-linux-gnu` (`linux_arm64`), ARMv8-A, built natively on Ubuntu 22.04 for ARM64.
- Linux ARMv7, 32-bit hard-float: `armv7-unknown-linux-gnueabihf` (`linux_armv7`), cross-built with GCC's `arm-linux-gnueabihf` compiler against an Ubuntu 22.04 sysroot. It requires Armv7-A with VFPv3-D16 and Thumb-2 (`-march=armv7-a -mfpu=vfpv3-d16 -mfloat-abi=hard`); NEON is optional.

Both need glibc 2.35 or newer. Each archive holds the CLI, server and C SDK, so you can run Plasmite without Rust. The Linux ARM64 runner also builds npm and PyPI candidates, using the `manylinux_2_35_aarch64` wheel tag. CI keeps them under `candidate-packages-linux-arm64` with the source commit and checksums. Public npm and PyPI install commands apply to Linux ARM64 after the packages pass native verification and Plasmite promotes those channels. Release CI smoke-tests each packaged archive, runs the core and server test suites on each target, and hands a pool between 64-bit and ARMv7 CLIs; ARMv7 runs under QEMU. No check on physical Raspberry Pi hardware has passed yet, so both targets stay in preview. The [first ARM SDK CI run](https://github.com/sandover/plasmite/actions/runs/36803923793) records the original checks.

On ARMv7 a pool file can be at most 2,147,483,647 bytes (2 GiB minus one byte). Plasmite refuses to create or map a larger pool. A smaller pool can still fail to map when memory is short.

**Windows ARM64 candidates.** The `windows-11-arm` lane attempts a native
build of the CLI, C SDK, `win_arm64` wheels and npm package with
`win32-arm64` assets. On success it saves them as
`candidate-packages-windows-arm64` with a checksum list and the source
commit in `ci-build.json`. The lane checks the binaries' machine type,
links a C program, and tests the bundled CLI and bindings through the
Python and Node package runners. Public promotion requires a successful
native CI run and Windows VM checks, including the service smoke.

The public x64 packages run on Windows ARM64 through emulation with
x64 Python or Node. Use ARM64 Node 24 and ARM64 CPython 3.11 or newer
for the native candidates. [GitHub ARM64 runner software](https://github.com/actions/runner-images/blob/main/images/windows/Windows11-VS2026-Arm64-Readme.md)

### Check Windows ARM64 packages locally

Use a fresh checkout and a native Windows ARM64 developer shell with
the [ARM64 build tools](../building.md#windows-builds), ARM64 Python
and Node, Git Bash, `uv` and `jq`.

```bash
bash scripts/stage_windows_arm64_packages.sh
```

The script builds packages and tests them in temporary directories. It
writes successful candidates to `dist/windows-arm64-packages/` for local
testing. The package runners check feeding, following with `--one`,
serving over loopback and MCP over stdio. The installed Windows service
has a separate [smoke test](testing.md#windows).

## Install matrix

| Channel | Install Command | Provides CLI | Provides Library | Tier | Notes |
| --- | --- | --- | --- | --- | --- |
| Homebrew (macOS and x86_64 Linux) | `brew install sandover/tap/plasmite` | Yes | Yes (system SDK) | `official` | Installs the CLI, SDK and shell completions for Bash, Zsh and Fish. |
| crates.io (Rust) | `cargo install plasmite` | Yes | No | `official` | Builds from source into Cargo's bin directory. |
| crates.io (Rust) | `cargo add plasmite` | No | Yes (Rust crate) | `official` | Standard Rust dependency. |
| PyPI (Python) | `uv tool install plasmite` for the CLI | Yes | `uv add plasmite` in your project | `official` (macOS x64/arm64; Linux/Windows x64) | Wheels bundle the native library and CLI. |
| npm (Node) | `npm i -g plasmite` for the CLI | Yes | `npm install plasmite` in your project | `official` (macOS x64/arm64; Linux/Windows x64) | Bundles the add-on, native library and CLI. |
| Go module | `go get github.com/sandover/plasmite/bindings/go/v2@v2.0.0` | No | Yes (Go bindings) | `official` (macOS/Linux) | Install the 2.x SDK through Homebrew or an SDK archive for cgo. Import pure contracts from `github.com/sandover/plasmite/bindings/go/v2/api` to build without cgo. |
| GitHub release archive | Download from releases | Yes | Yes (SDK layout) | `official` (macOS, Linux x86_64) | Contains `bin/`, `lib/`, `include/` and `lib/pkgconfig/`. |
| GitHub release archive (Linux ARM64) | Download `plasmite_<version>_linux_arm64.tar.gz` | Yes | Yes (SDK layout) | `preview` | See the ARM preview above. |
| GitHub release archive (Linux ARMv7) | Download `plasmite_<version>_linux_armv7.tar.gz` | Yes | Yes (SDK layout) | `preview` | See the ARM preview above. |
| Windows ARM64 CI candidate | GitHub Actions artifact `candidate-packages-windows-arm64` | Yes | Yes (C, Python, Node) | Candidate | Windows ARM64, Node 24 and CPython 3.11 or newer. |
| cargo-binstall (Rust binary installer) | `cargo binstall plasmite --no-confirm` | Yes | No | `preview` (`x86_64-unknown-linux-gnu`, `x86_64-apple-darwin`, `aarch64-apple-darwin`) | Maps to the GitHub release archives through `package.metadata.binstall`; the release-publish smoke gate is currently Linux-only. |

The npm package needs Node.js 24 or newer. This gives Plasmite a baseline with built-in JavaScript resource management such as `await using`. The Python package needs Python 3.10 or newer. Go code needs Go 1.24 or newer, and Go's local and UDP packages also need cgo, a C compiler and pkg-config. Rust source installs need the toolchain and C compiler in the [build guide](../building.md#install-the-cli-from-source).

Read the [2.0 upgrade guide](upgrading-2.0.md) before replacing a 1.x installation.

## Pool directory

All platforms default to `~/.plasmite/pools`. To follow local data-directory
conventions, pass `--dir` with any of these paths when you run the CLI.

| Platform | Directory |
| --- | --- |
| Linux | `${XDG_DATA_HOME:-$HOME/.local/share}/plasmite/pools` |
| macOS | `$HOME/Library/Application Support/Plasmite/pools` |
| Windows PowerShell | `$env:LOCALAPPDATA\Plasmite\pools` |

## Run without installing

On macOS or on x64 Linux or Windows, use one of the package runners to run the
bundled CLI from a cache:

```bash
uvx --from "plasmite>=2,<3" plasmite --version
npx -y plasmite@2 --version
```

The version range keeps the command on the 2.x API. Replace `--version` with
any CLI command, including `serve` or `mcp`. Run the version command once
before connecting an MCP client so the first download does not count against
the client's startup wait. To run a known build, replace the range with
`plasmite==2.0.0` for uv or `plasmite@2.0.0` for npm.

With neither runner, download the archive for your platform and
`sha256sums.txt` from the same [GitHub release](https://github.com/sandover/plasmite/releases).
Verify the archive against the published SHA-256, extract it into a directory
such as `~/.cache/plasmite/2.0.0` or your OS's equivalent cache directory, and
run `bin/plasmite` by its absolute path. On a platform with a wheel or npm
package and no SDK archive, use one of the package runners. The
[ARM archive instructions](#linux-arm-sdk-preview-install) show the checksum
check for Linux ARM.

When an app needs a binding, add the 2.x dependency to the project through
its package manager. [Agent setup guide](../setup-with-an-agent.md)

## Native library versions

Install bindings and the native library from the same major version. The library's file name carries the major version, so a 1.x and a 2.x library can sit side by side: `libplasmite.so.2` on Linux, `libplasmite.2.dylib` on macOS and `plasmite2.dll` on Windows. Python, Go and the Node add-on check that the loaded library reports major version 2 and refuse anything else. The npm package places the library beside the add-on.

## Language notes

**Node.** `openPool` supports HTTPS without the native add-on: the npm package includes a checked WebAssembly core for encoding and validating messages. Local pools and UDP still need the add-on. The WebAssembly backend supports the Node entry point, not browsers, and compiles its module on first use.

**Python.** Message views use a native CPython extension over the C ABI. Releases ship `cp311-abi3` wheels for CPython 3.11 and newer, `cp310-cp310` wheels for CPython 3.10 (whose buffer protocol needs a separate build), and platform-specific `py3-none` fallback wheels. PyPy and free-threaded CPython use the same view API through ctypes, with extra copies and slower field access; free-threaded Python skips the extension so the GIL stays disabled. The release wheel smoke builds all three variants from the source archive, checks their native contents and tags, and installs and exercises each one. The [Python binding guide](../../bindings/python/README.md#building-from-source) explains how the package finds its library and builds wheels.

On a platform without a compatible wheel, Python's source package needs a C compiler and a separate system SDK. Put the SDK’s `bin` directory on `PATH` for the CLI. For Python, build a wheel that bundles the SDK or install the native library where the operating system can find it.

## Linux ARM SDK preview install

Raspberry Pi 4 and 5 can use the ARM64 archive on 64-bit Raspberry Pi OS Bookworm. Pi 3 and Zero 2 W need the 64-bit image for that archive. Run `getconf LONG_BIT` to check the installed OS. Once Linux ARM64 packages ship, the same OS can use `uvx --from "plasmite>=2,<3" plasmite --version` or `npx -y plasmite@2 --version`. For a 32-bit OS, confirm that the CPU and OS meet the ARMv7 hard-float requirements above. The intended 32-bit system is a Raspberry Pi 2 running 32-bit Raspberry Pi OS Lite. Find the archive and `sha256sums.txt` on the [release page](https://github.com/sandover/plasmite/releases).

This script downloads the right archive, stops if the download or checksum fails, and extracts it:

```bash
set -euo pipefail
case "$(getconf LONG_BIT)" in
  32) platform=linux_armv7 ;;
  64) platform=linux_arm64 ;;
  *) echo "unsupported userland width" >&2; exit 1 ;;
esac
getconf GNU_LIBC_VERSION # Requires glibc 2.35 or newer.
version=2.0.0
archive="plasmite_${version}_${platform}.tar.gz"
release_url="https://github.com/sandover/plasmite/releases/download/v${version}"
mkdir -p "$HOME/arm-sdk-${version}"
cd "$HOME/arm-sdk-${version}"
curl -fL "$release_url/$archive" -o "$archive"
curl -fL "$release_url/sha256sums.txt" -o sha256sums.txt
awk -v archive="$archive" '$2 == "./" archive || $2 == archive { print; found = 1 } END { if (!found) exit 1 }' sha256sums.txt |
  sha256sum --check -
sdk_dir="$HOME/.local/share/plasmite/${version}"
mkdir -p "$sdk_dir"
tar -xzf "$archive" -C "$sdk_dir"
export PATH="$sdk_dir/bin:$PATH"
plasmite --version
```

The archive extracts `bin/`, `include/` and `lib/` into `sdk_dir`. Add the `bin` path to your shell's startup file for later sessions. For C programs, set `PKG_CONFIG_PATH="$sdk_dir/lib/pkgconfig"` and use `pkg-config --cflags --libs plasmite`; to run a dynamically linked program, also add `$sdk_dir/lib` to `LD_LIBRARY_PATH`. For an unbundled Python source install, put the versioned library on the operating system’s library search path. The [Python binding guide](../../bindings/python/README.md#building-from-source) shows how to build a wheel that bundles the SDK.

Run a foreground server as the account that owns the pool directory; installed servers on Linux use that account too. Follow the [serving guide](serving.md#share-your-first-pool) to set up and run a server.

## cargo-binstall promotion criteria

cargo-binstall stays in preview until all of these hold:

- Release automation smoke-tests every intended official target triple, not only Linux, and fails closed.
- Post-release delivery checks cover the same targets.
- This document and the [release policy](releasing.md) record the new tier.

## SDK layout

GitHub release archives define the SDK layout:

```text
bin/
  plasmite
  pls
include/
  plasmite.h
lib/
  libplasmite.so.2 or libplasmite.2.dylib
  libplasmite.a
  pkgconfig/
    plasmite.pc
LICENSE
THIRD_PARTY_NOTICES.md
```

### pkg-config contract

The `plasmite.pc` file must:

- Be named `plasmite` (not `libplasmite`).
- Provide `Cflags: -I...` for `include/plasmite.h`.
- Link the shared library for the current major version: `-L... -l:libplasmite.so.2` on Linux or `-L... -lplasmite.2` on macOS.
- On Linux, provide `Libs.private: -lpthread -ldl -lm` for consumers of `libplasmite.a`.

To link the static library, pass the path to `libplasmite.a` explicitly and include the system libraries for your platform. `pkg-config --static --libs plasmite` adds the private dependencies to the same shared-library link line.
