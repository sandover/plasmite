# Distribution

This document says what each install channel provides, which platforms each supports, and how the SDK archive is laid out.

`release/targets.json` owns the native target identifiers and tiers for the channels in the release matrix. `scripts/validate_distribution_targets.sh` checks the official target list, GitHub SDK archive tiers and cargo-binstall preview list against the manifest.

## Support tiers

A platform and channel combination is `official` when all of these hold:

- Users have a documented install command or artifact, with explicit prerequisites. Native binary channels need no source build; Rust and Go channels use their standard source toolchains.
- Automated smoke checks in CI or the release workflows exercise the install path.
- The install matrix below marks it `official`.

A combination is `preview` when its artifacts and install metadata exist and at least one release-time smoke check covers it, but coverage of its full target matrix is incomplete. Promotion to `official` needs a change to `release/targets.json` and this document, plus delivery evidence; publishing a preview artifact does not promote it.

## Platforms

Official platforms:
- macOS: `aarch64-apple-darwin`, `x86_64-apple-darwin`
- Linux: `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`
- Windows: `x86_64-pc-windows-msvc` via npm and PyPI, and `aarch64-pc-windows-msvc` via the SDK archive, npm and PyPI

Not currently targeted:
- Linux distro packages (`apt`, `yum`, `pacman` and so on), musl and Alpine, and ARMv6.

**Linux x64 and ARM64.** Native Ubuntu 22.04 runners build both release SDKs, npm native assets and Python wheels against glibc 2.35. Native installs need glibc 2.35 or newer, as on Ubuntu 22.04 and Debian 12. The wheel checks verify their `manylinux_2_35_x86_64` or `manylinux_2_35_aarch64` platform tag and bundled binaries. Check your system with `getconf GNU_LIBC_VERSION`.

**macOS.** Native artifacts target macOS 10.12 on Intel and macOS 11 on Apple Silicon. Python wheel tags state the architecture and minimum OS of the extension, bundled CLI and library; a single-architecture build does not claim `universal2`. These are compiler deployment targets: release smoke tests run only on the CI hosts, not on every older macOS release.

**Linux ARMv7 preview.** The GitHub release includes a 32-bit hard-float SDK for `armv7-unknown-linux-gnueabihf`. It includes the CLI, server and C SDK. Use a system with glibc 2.35 or newer and Armv7-A, VFPv3-D16 and Thumb-2. NEON is optional. The build uses `-march=armv7-a -mfpu=vfpv3-d16 -mfloat-abi=hard` and an Ubuntu 22.04 sysroot. Release checks exercise the archive under QEMU and exchange a pool between the ARM64 and ARMv7 CLIs. [Plaintext pools under ARMv7 emulation](../validation/debian-vm-validation.md#plaintext-pools-under-armv7-emulation)

On ARMv7 a pool file can be at most 2,147,483,647 bytes (2 GiB minus one byte). Plasmite refuses to create or map a larger pool. A smaller pool can still fail to map when memory is short.

**Windows ARM64.** The native SDK archive includes the CLI, header, DLL and MSVC import library. Use ARM64 Node.js 24 or newer with the npm package and ARM64 Python 3.11 or newer with the PyPI wheel. Both packages select binaries for their interpreter's architecture. An x64 interpreter on an ARM64 machine uses x64 binaries through emulation. Release builds check the native binaries' machine type, link a C program and exercise package runners. [Native Windows ARM64 package checks](../validation/windows-boot-validation.md#november-30-2026-native-windows-arm64-package-checks)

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
| PyPI (Python) | `uv tool install plasmite` for the CLI | Yes | `uv add plasmite` in your project | `official` (macOS, Linux and Windows x64/ARM64) | Wheels bundle the native library and CLI. Use ARM64 Python 3.11 or newer on Windows ARM64. |
| npm (Node) | `npm i -g plasmite` for the CLI | Yes | `npm install plasmite` in your project | `official` (macOS, Linux and Windows x64/ARM64) | Bundles the add-on, native library and CLI. |
| Go module | `go get github.com/sandover/plasmite/bindings/go/v2@v2.0.0` | No | Yes (Go bindings) | `official` (macOS/Linux) | Install the 2.x SDK through Homebrew or an SDK archive for cgo. Import pure contracts from `github.com/sandover/plasmite/bindings/go/v2/api` to build without cgo. |
| GitHub release archive (macOS Intel) | Download `plasmite_<version>_darwin_amd64.tar.gz` | Yes | Yes (SDK layout) | `official` | CLI and C SDK. |
| GitHub release archive (macOS Apple silicon) | Download `plasmite_<version>_darwin_arm64.tar.gz` | Yes | Yes (SDK layout) | `official` | CLI and C SDK. |
| GitHub release archive (Linux x64) | Download `plasmite_<version>_linux_amd64.tar.gz` | Yes | Yes (SDK layout) | `official` | Requires glibc 2.35 or newer. |
| GitHub release archive (Linux ARM64) | Download `plasmite_<version>_linux_arm64.tar.gz` | Yes | Yes (SDK layout) | `official` | Requires glibc 2.35 or newer. |
| GitHub release archive (Windows ARM64) | Download `plasmite_<version>_windows_arm64.tar.gz` | Yes | Yes (SDK layout) | `official` | Includes the DLL and MSVC import library. |
| GitHub release archive (Linux ARMv7) | Download `plasmite_<version>_linux_armv7.tar.gz` | Yes | Yes (SDK layout) | `preview` | For 32-bit ARMv7 hard-float systems. |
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

On macOS, Linux or Windows on x64 or ARM64, use a package runner to run the bundled CLI from a cache:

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
run `bin/plasmite` or `bin/plasmite.exe` by its absolute path. Use a package runner on Windows x64. See the [Linux ARM](#install-the-linux-arm-sdk) and [Windows ARM64](#install-the-windows-arm64-sdk) archive instructions for checksum commands.

When an app needs a binding, add the 2.x dependency to the project through
its package manager. [Agent setup guide](../setup-with-an-agent.md)

## Native library versions

Install bindings and the native library from the same major version. The library's file name carries the major version, so a 1.x and a 2.x library can sit side by side: `libplasmite.so.2` on Linux, `libplasmite.2.dylib` on macOS and `plasmite2.dll` on Windows. Python, Go and the Node add-on check that the loaded library reports major version 2 and refuse anything else. The npm package places the library beside the add-on.

## Language notes

**Node.** `openPool` supports HTTPS without the native add-on: the npm package includes a checked WebAssembly core for encoding and validating messages. Local pools and UDP still need the add-on. The WebAssembly backend supports the Node entry point, not browsers, and compiles its module on first use.

**Python.** Message views use a native CPython extension over the C ABI. Releases ship `cp311-abi3` wheels for CPython 3.11 and newer, `cp310-cp310` wheels for CPython 3.10 on platforms other than Windows ARM64, and platform-specific `py3-none` fallback wheels. PyPy and free-threaded CPython use the same view API through ctypes, with extra copies and slower field access. Free-threaded Python skips the extension so the GIL stays disabled. The release wheel checks build each platform's variants from the source archive, check their native contents and tags, and install and exercise every wheel. [Build Python wheels from source](../../bindings/python/README.md#building-from-source)

On a platform without a compatible wheel, Python's source package needs a C compiler and a separate system SDK. Put the SDK’s `bin` directory on `PATH` for the CLI. For Python, build a wheel that bundles the SDK or install the native library where the operating system can find it.

## Raspberry Pi and Linux ARMv7

Raspberry Pi hardware support remains in preview. On 64-bit Raspberry Pi OS Bookworm, try the Linux ARM64 SDK or the package runners above with a native ARM64 runtime. On a Pi 2 or another board with an ARMv7 hard-float system, try the 32-bit ARMv7 preview archive. Check the OS bitness with `getconf LONG_BIT`. [Hardware validation scope](../validation/README.md)

### Install the Linux ARM SDK

This script selects the archive for a Linux ARM system, checks its SHA-256, and extracts it.

```bash
set -euo pipefail
case "$(uname -m):$(getconf LONG_BIT)" in
  aarch64:64) platform=linux_arm64 ;;
  armv7l:32|armv8l:32|aarch64:32) platform=linux_armv7 ;;
  *) echo "This recipe needs Linux ARM64 or 32-bit ARMv7." >&2; exit 1 ;;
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

## Install the Windows ARM64 SDK

In PowerShell on Windows ARM64, download the archive and checksum list from the same release.

```powershell
$version = "2.0.0"
$archive = "plasmite_${version}_windows_arm64.tar.gz"
$releaseUrl = "https://github.com/sandover/plasmite/releases/download/v$version"
Invoke-WebRequest "$releaseUrl/$archive" -OutFile $archive -UseBasicParsing -ErrorAction Stop
Invoke-WebRequest "$releaseUrl/sha256sums.txt" -OutFile sha256sums.txt -UseBasicParsing -ErrorAction Stop
$expected = foreach ($line in Get-Content sha256sums.txt) {
    $hash, $name = $line -split "\s+", 2
    if ($name -in @($archive, "./$archive")) { $hash }
}
if (!$expected -or (Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash -ne $expected) {
    throw "The release checksum did not match $archive."
}
$sdk = Join-Path $env:LOCALAPPDATA "Plasmite\sdk\$version"
New-Item -ItemType Directory -Force -Path $sdk -ErrorAction Stop | Out-Null
tar.exe -xzf $archive -C $sdk
if ($LASTEXITCODE -ne 0) { throw "Could not extract $archive." }
& "$sdk\bin\plasmite.exe" --version
```

Add `$sdk\bin` to `PATH` to run `plasmite` or `pls` from any directory. C programs include `include\plasmite.h` and link `lib\plasmite2.lib` from an ARM64 Visual Studio developer shell. Put `lib\plasmite2.dll` beside the program or add the SDK's `lib` directory to `PATH` when you run it.

## cargo-binstall promotion criteria

cargo-binstall stays in preview until all of these hold:

- Release automation smoke-tests every intended official target triple, not only Linux, and fails closed.
- Post-release delivery checks cover the same targets.
- This document and the [release policy](releasing.md) record the new tier.

## SDK layout

GitHub release archives for macOS and Linux contain:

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

The Windows ARM64 archive contains:

```text
bin/
  plasmite.exe
  pls.exe
include/
  plasmite.h
lib/
  plasmite2.dll
  plasmite2.lib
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
