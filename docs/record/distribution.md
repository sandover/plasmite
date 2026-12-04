# Install Plasmite

This guide lists each install channel, the platforms it supports, and what each platform needs.

## Install matrix

| Channel | Install Command | Provides CLI | Provides Library | Tier | Notes |
| --- | --- | --- | --- | --- | --- |
| Homebrew (macOS and x86_64 Linux) | `brew install sandover/tap/plasmite` | Yes | Yes (system SDK) | `official` | Includes shell completions for Bash, Zsh and Fish. |
| crates.io (Rust) | `cargo install plasmite` | Yes | No | `official` | Builds from source. |
| crates.io (Rust) | `cargo add plasmite` | No | Yes (Rust crate) | `official` | |
| PyPI (Python) | `uv tool install plasmite` for the CLI | Yes | `uv add plasmite` in your project | `official` (macOS, Linux and Windows x64/ARM64) | Wheels bundle the native library and CLI. |
| npm (Node) | `npm i -g plasmite` for the CLI | Yes | `npm install plasmite` in your project | `official` (macOS, Linux and Windows x64/ARM64) | Bundles the add-on, native library and CLI. |
| Go module | `go get github.com/sandover/plasmite/bindings/go/v2@v2.0.0` | No | Yes (Go bindings) | `official` (macOS/Linux) | Needs the 2.x SDK from Homebrew or a release archive. The `api` package builds without cgo. |
| GitHub release archive (macOS Intel) | Download `plasmite_<version>_darwin_amd64.tar.gz` | Yes | Yes (SDK layout) | `official` | |
| GitHub release archive (macOS Apple silicon) | Download `plasmite_<version>_darwin_arm64.tar.gz` | Yes | Yes (SDK layout) | `official` | |
| GitHub release archive (Linux x64) | Download `plasmite_<version>_linux_amd64.tar.gz` | Yes | Yes (SDK layout) | `official` | |
| GitHub release archive (Linux ARM64) | Download `plasmite_<version>_linux_arm64.tar.gz` | Yes | Yes (SDK layout) | `official` | |
| GitHub release archive (Windows ARM64) | Download `plasmite_<version>_windows_arm64.tar.gz` | Yes | Yes (SDK layout) | `official` | |
| GitHub release archive (Linux ARMv7) | Download `plasmite_<version>_linux_armv7.tar.gz` | Yes | Yes (SDK layout) | `preview` | 32-bit hard-float systems. |
| cargo-binstall (Rust binary installer) | `cargo binstall plasmite --no-confirm` | Yes | No | `preview` (`x86_64-unknown-linux-gnu`, `x86_64-apple-darwin`, `aarch64-apple-darwin`) | Downloads the release archives. Release checks cover Linux only. |

Automated checks cover every `official` install path on the platforms it lists. `preview` builds ship with less test coverage. [Support tiers](releasing.md#support-tiers)

The npm package needs Node.js 24 or newer, and the Python package needs Python 3.10 or newer. Go needs Go 1.24 or newer, and its local and UDP packages also need cgo, a C compiler and pkg-config. Rust source installs need the toolchain and C compiler in the [build guide](../building.md#install-the-cli-from-source).

To keep messages from a 1.x pool, follow the [2.0 upgrade guide](upgrading-2.0.md).

## Platforms

Official platforms:
- macOS: `aarch64-apple-darwin`, `x86_64-apple-darwin`
- Linux: `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`
- Windows: `x86_64-pc-windows-msvc` via npm and PyPI, and `aarch64-pc-windows-msvc` via the SDK archive, npm and PyPI

Not currently targeted:
- Linux distro packages (`apt`, `yum`, `pacman` and so on), musl and Alpine, and ARMv6.

**Linux** needs glibc 2.35 or newer, as on Ubuntu 22.04 and Debian 12. Check with `getconf GNU_LIBC_VERSION`.

**macOS** needs macOS 10.12 or newer on Intel and macOS 11 or newer on Apple silicon. Releases are tested on recent macOS versions only.

**Windows ARM64** needs ARM64 Node.js 24 or newer for the npm package and ARM64 Python 3.11 or newer for the wheel. An x64 interpreter on an ARM64 machine runs the x64 binaries under emulation.

**Linux ARMv7 (preview)** needs a 32-bit hard-float system with Armv7-A, VFPv3-D16 and Thumb-2, and glibc 2.35 or newer. A pool file there can hold at most 2,147,483,647 bytes (2 GiB minus one byte), and a smaller pool can still fail to map when memory is short. Release checks run this build under emulation, not on ARMv7 hardware. [ARMv7 emulation checks](../validation/debian-vm-validation.md#plaintext-pools-under-armv7-emulation)

## Run without installing

On macOS, Linux or Windows on x64 or ARM64, a package runner downloads Plasmite into its cache and runs it:

```bash
uvx plasmite mcp
npx -y plasmite mcp
```

The first run downloads the package. If an MCP client times out waiting for startup, run the runner's `--version` command once beforehand. If a cache or global install runs an older version, use `uvx plasmite@latest` or `npx -y plasmite@latest`.

On Windows, use `uvx plasmite serve` for a foreground server you stop with Ctrl+C. If you only have Node, find the cached package with `npx.cmd` and launch Plasmite directly from PowerShell. `npx.cmd` exits before the server starts, so Ctrl+C reaches Plasmite without the batch-job prompt.

```powershell
$shim = npx.cmd -y --package plasmite -- where.exe plasmite.cmd | Select-Object -First 1
$launcher = Join-Path (Split-Path -Parent $shim) '..\plasmite\bin\plasmite.js'
node $launcher serve
```

With an npm project install, run `node node_modules/plasmite/bin/plasmite.js serve`. Use either Node command for `follow` and `duplex` as well.

On macOS and Linux, use the native executable for interactive `follow` and `duplex`. If you use uv and want to run from the cache, locate the executable first so `uvx` exits before you start the reader.

```bash
plasmite_bin="$(uvx --from plasmite python -c 'from importlib.metadata import distribution; print(distribution("plasmite").locate_file("plasmite/_native/plasmite"))')" &&
  "$plasmite_bin" follow events
```

For a supervisor that signals one PID on macOS or Linux, use the native executable for its shutdown status. npm may report the signal status of its shell. For boot-time operation, use [`serve install`](serving.md#start-a-server-at-boot).

Without uv or npm, download your platform's archive and `sha256sums.txt` from the [GitHub release](https://github.com/sandover/plasmite/releases), check the checksum, extract the archive, and run `bin/plasmite`. The [Linux ARM](#install-the-linux-arm-sdk) and [Windows ARM64](#install-the-windows-arm64-sdk) sections show the commands. Windows x64 has no archive, so use a package runner there.

## Pool directory

All platforms default to `~/.plasmite/pools`. To follow your platform's convention instead, pass one of these paths with `--dir`.

| Platform | Directory |
| --- | --- |
| Linux | `${XDG_DATA_HOME:-$HOME/.local/share}/plasmite/pools` |
| macOS | `$HOME/Library/Application Support/Plasmite/pools` |
| Windows PowerShell | `$env:LOCALAPPDATA\Plasmite\pools` |

## Native library versions

Install bindings and the native library from the same major version. The library's file name carries the major version (`libplasmite.so.2` on Linux, `libplasmite.2.dylib` on macOS, `plasmite2.dll` on Windows), so 1.x and 2.x libraries can sit side by side. Python, Go and the Node add-on refuse a library from another major version.

## Language notes

**Node.** Over HTTPS, `openPool` works without the native add-on, through a WebAssembly core bundled in the npm package. Local pools and UDP need the add-on. The WebAssembly core runs in Node, not in browsers.

**Python.** CPython 3.10 and newer read message fields through a native extension. PyPy and free-threaded CPython use the same API with slower field access. On a platform without a compatible wheel, the source package needs a C compiler and a separate SDK. [Build Python wheels from source](../../bindings/python/README.md#building-from-source)

## Raspberry Pi and Linux ARMv7

Raspberry Pi hardware support remains in preview. On 64-bit Raspberry Pi OS, use the Linux ARM64 archive or a package runner with a native ARM64 runtime. On a Pi 2 or another 32-bit ARMv7 hard-float system, try the ARMv7 preview archive. Check the OS bitness with `getconf LONG_BIT`. [Hardware validation scope](../validation/README.md)

### Install the Linux ARM SDK

This script picks the archive for a Linux ARM system, checks its SHA-256, and extracts it.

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

Add `$sdk_dir/bin` to `PATH` in your shell's startup file for later sessions. To link C programs, see [SDK layout](#sdk-layout). To share pools from the board, follow the [serving guide](serving.md#share-your-first-pool).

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

Add `$sdk\bin` to `PATH` to run `plasmite` or `pls` from any directory. C programs include `include\plasmite.h` and link `lib\plasmite2.lib` from an ARM64 Visual Studio developer shell. Put `lib\plasmite2.dll` beside the program, or add the SDK's `lib` directory to `PATH`, when you run it.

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

To compile a C program on macOS or Linux, set `PKG_CONFIG_PATH` to the SDK's `lib/pkgconfig` and use `pkg-config --cflags --libs plasmite`. On macOS, the archive's linker flags record the SDK's library directory in your executable. Relink if you move the SDK. On Linux, add the SDK's `lib` directory to `LD_LIBRARY_PATH` when you run the program. To link statically, pass the path to `libplasmite.a` and add the system libraries from `pkg-config --static --libs plasmite`.
