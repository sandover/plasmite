# Debian service and connection-failure checks

The November 16, 2026 checks passed for source revision `69cafd7` in an ARM64 Debian 13.7 VMware Fusion guest. A synthetic collector and Plasmite's native server service started after reboot, before a new SSH or desktop login. The Mac used its saved access key to read both fresh and retained data.

Use the [cookbook](../cookbook.md#run-a-collector-at-boot) for operating guidance. The [readings and failure observations](debian-vm-validation/) retain the raw results and a runnable [collector example](debian-vm-validation/collector.py). Full machine logs and setup scripts stay outside Git.

## Plasmite 2.0 packages on Debian ARM64

On November 23, 2026, the original Debian 13.8 Fusion entry booted from
the recovered disk. It kept its virtual network identity and worked with
the existing SSH helper after a clean shutdown and a fresh boot.

Source revision `bc3d78acda2462ce440a1dbc9231c225236d4663` passed the
plaintext migration, retained read, and history-to-live checks. We built
a Linux ARM64 Python wheel and a native npm package in guest scratch space.
On CPython 3.11 the installed wheel loaded its native extension and preserved
binary data in a live handoff. On Node 24.22.2 the npm package loaded its
native add-on and restarted the bundled server. Both `uvx` and `npx` ran the
bundled CLI from empty caches and repeated the checks from their caches.
The Node 24 binding suite passed 144 tests with one skip after a test fix
that waits for a scheduled write to finish before opening the next reader.

This test used glibc 2.41. The package candidate workflow on Ubuntu 22.04
still needs to establish the glibc 2.35 compatibility claim.

The 2.0 draft candidate at `4f977fc6` also passed the hosted Linux ARM64
package workflow. Its Ubuntu 22.04 ARM64 runner used the matching SDK,
built and checked the Python wheel and Node package, and saved both
candidate artifacts. [Hosted package check](https://github.com/sandover/plasmite/actions/runs/46539186215/job/142276601655)

## Plaintext pools under ARMv7 emulation

On November 30, 2026, Rust 1.99.1 built source `58eed596` for native
ARM64 and emulated ARMv7 in the Debian 13 ARM64 Fusion guest. QEMU user
mode ran the ARMv7 executable with the Debian armhf C library.

- The [ARM compatibility script](../../scripts/arm_pool_compatibility.sh)
  passed in both directions. Each reader checked the retained records in a
  wrapped pool created by the other build. Both builds appended after the
  handoff and read the new record.
- The ARMv7 build rejected creation and opening at 2,147,483,648 bytes.
  Creation left no file. Both errors named the 2,147,483,647-byte mapping
  limit.
- An idle ARMv7 follower woke when three independent ARMv7 writers began
  feeding. A fetch returned all 300 distinct readings in sequence.

The first core run passed 78 tests and could not launch the ARMv7 subprocesses.
A repeat at `ad017ef` registered QEMU in a disposable Linux user and mount
namespace and passed 85 tests, including all eight subprocess cases. The
directory-permission test needs an ordinary user and passed in the first
run. The two runs cover the complete core suite in this environment.

Source `9c4c8d7`, after Lite3 removal, passed 220 native ARM64 library
tests and both serial bridge tests. The serial fixture delivered the 1 kHz
stream, skipped corrupt and oversized frames, and sent only new commands
back to the device. The ARM compatibility script also passed again in
both directions with the 64-byte record alignment. It confirmed the
32-bit mapping limit. The QEMU process ran with a 25% CPU quota and a
512 MiB memory limit in the Debian guest.

The constrained ARMv7 build also held 2,048 pending TLS handshakes and
closed the 2,049th connection before its handshake. With a separate
server process limited to 97 descriptors, it held 48 and closed the
49th. In both cases a verified HTTPS request succeeded after a slot
freed. On native ARM64 and emulated ARMv7, the host accepted a
255-byte filename including `.plasmite` and returned its file error
at 256 bytes. Separate 31-descriptor processes reached the host's open
file ceiling and opened another pool after releasing one handle.

## Plaintext recovery on Debian ARM64

On November 30, source revision `ad017ef` passed the recovery checks in the
same guest with a native ARM64 build. The process recovery script killed 24
writers while other writers ran and compared retained records with their
receipts after each reopen. The persisted-sector script assembled 16 images
each for `fast` and `flush`. The CLI and the standalone extractor each
reported 14 damaged images in both groups.

The LazyFS test created two 1 MiB pools in the backing directory. It flushed
a seed record to each, then wrote a second record through the mounted
filesystem using `fast` in one pool and `flush` in the other. A fetch through
the mount saw both records in both pools. After LazyFS confirmed it had
cleared its cache, a fetch from copies of the backing files found only the
seed in the `fast` pool and both records in the `flush` pool. LazyFS aborted
during teardown after the checks passed and the filesystem was unmounted.
These checks exercise dropped and mixed persisted writes. See the [format
specification](../../spec/plaintext/v1/SPEC.md#recover-without-reusing-sequence-numbers)
for the pool's durability contract.

## Build and environment

- Source archive: `git archive 69cafd7`; no Git metadata in the guest checkout.
- Guest: aarch64, Debian 13.7, kernel `6.12.115+deb13.1-arm64`, glibc 2.41, four virtual CPUs and 8 GiB of memory.
- Compiler: Rust 1.99.1; `CARGO_BUILD_JOBS=3 cargo build --release --locked --bin plasmite`.
- Guest executable: `1.3.0-dev+unknown`, SHA-256 `a5a0c12f593721534402b655a2fc042379d8ca8bfb956da068b47356e683d2dc`.
- Both services ran as `brandon`, with private disposable pool/access state. Administrator authentication happened in an interactive terminal.

The exercise used a source build at `69cafd7` and rebooted the guest with Fusion's soft reset. A published ARM archive, an older glibc baseline, physical sensors, Raspberry Pi hardware, Wi-Fi hardware and power-loss recovery need their own checks.

## Startup, crash and reboot

The ordinary `serve install` command registered the server with systemd. A separate collector unit used `Restart=on-failure`, `RestartSec=1`, `User=brandon` and `UMask=0077`. Its Python program sent one identifiable reading every quarter second through a persistent `feed --durability flush` child and checked each receipt. Samples carried a boot ID, a collector-run ID and a sample counter.

1. The collector produced matching receipts and the Mac read its stored data through authenticated HTTPS.
2. Killing the collector with SIGKILL caused systemd to restart it. The process and run ID changed, and the restart count increased.
3. After a soft reboot, the Mac read a sample with a new boot ID before the test opened any SSH connection. The guest still showed its desktop login screen. Both units started about 3.36 seconds after boot.
4. The same saved client connection worked. Fetching acknowledged sequence 1020 returned the exact pre-reboot message.

The boot ID changed from `7c2006e7-19ac-432a-a8f2-f74356aca369` to `5528158e-4a32-4620-ae0c-7c834d81cced`. A normal reboot and a killed collector exercise different failure cases; neither establishes power-loss durability.

## Connection and output failures

A Mac-local relay forwarded encrypted TCP bytes to the guest's HTTPS listener. The client kept certificate-name and public-key checks enabled. The relay discarded the next response after a successful warmup write, while the test inspected the pool independently.

| Check | Observed result |
| --- | --- |
| Connection refused before sending | `feed` exited 8; the reading never appeared. |
| Connection lost after storage, before receipt | The reading appeared once; `feed` exited 8 with `kind: Io` and no receipt for it. |
| `--retry 3` during that I/O failure | No automatic replay; one stored copy before manual action. |
| Later queued input | The next reading never appeared. |
| Input backpressure | The pipe accepted 65,536 bytes, then reported that it could accept no more while the request waited. |
| Upstream after `feed` exited | The next write raised a broken-pipe error. |
| Manual resend of the uncertain reading | Two stored copies with distinct destination sequences. |
| Stdout failed after a local append | `/dev/full` caused exit 8. The first reading remained stored; the second never appeared. |

The stdout error explained that completed appends remain stored. The network errors used the generic hint about checking the path, filesystem and disk space. `src/api/remote.rs::request_result` creates the transport I/O error, and `src/cli/support.rs::add_io_hint` supplies that generic hint. A network-specific explanation would improve clarity. This exercise records that finding and keeps the existing retry and delivery behavior.

## Measurement time and bounded history

A reading carried an application measurement time 60 seconds in the past. The destination retained that value and assigned its own append time, about 60.002 seconds later. Applications choose their measurement fields; the pool supplies the destination sequence and time.

A separate 64 KiB pool accepted 1,000 readings whose payload included a 256-byte string. It retained sequences 927–1000: 74 consecutive records with matching values. Its header and inline index consumed 8 KiB, leaving a 57,344-byte ring. At four readings per second, 74 readings would cover about 18.5 seconds. The test wrote a burst; it measured retained count, not 18.5 seconds of elapsed collection. Message size and configuration affect the estimate.

## Recorded guidance and cleanup

Brandon authorized the VM checks and closure of applicable tickets. The resulting guidance uses ordinary systemd services, identifiable samples, destination reads, application measurement timestamps and measured retention. Connection failures end `feed`; callers inspect application IDs before retrying an uncertain write. The guidance adds no delivery queue, automatic I/O replay or duplicate removal.

The checks support consultation tickets `7KCG37`, `2WHZE2`, `KFVC5R`, `CKFILU`, `BGJFNZ`, `JS272O` and `Q63O3Y`. Physical Pi installation and sharing checks remain separate. `VIKZVO` still concerns the chosen Pi/OS installation experience; its earlier statement that ARM64 falls outside the target set is obsolete.

The cleanup removed both temporary startup jobs, the disposable guest checkout and state, and the Mac test credentials. The previous guest checkout remained clean at its original revision. The test left Debian running.
