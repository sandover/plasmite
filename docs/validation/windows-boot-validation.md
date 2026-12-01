# Windows and Mac service validation

This report records installed-server checks on Windows and macOS from October 2–5, 2026. Read [serving](../record/serving.md) for installation and operation.

## Candidate and environment

The implementation commit is `68851df`, based on main `6d32e1f`; command help and operating guidance follow in `7cac029`. The configured VMware Fusion VM runs ARM64 Windows. These checks used the official x64 target under emulation, Rust 1.88.0, MSVC 14.44.35207 and clang-cl 23.1.2.

The guest received a source archive without Git metadata. Its final executable reports `1.1.0-dev+unknown`; SHA-256 identifies the tested and installed bytes: `15aba12c6a54775cca911ea4805ceaee389b396dc405106c191b97e60f28f039`.

## Native service and permissions

The selected pool path contains spaces and Unicode. Windows runs its automatic service under a pool-specific virtual account, with no stored login password. Checks covered local read/write, discovery, logs, owner CLI controls, native start/stop, crash recovery, two independent services, uninstall preservation, and refusal of foreign services and unrecognized installation files.

Effective permission checks denied BUILTIN Users, LOCAL SERVICE and the other fixture service access to the selected private state. AccessChk simulated these principals; this check did not create a separate ordinary-user login. Restricted token tests checked parent-directory pinning without administrator bypass. Saved client credentials remained owner-only. New services stayed disabled until the protected executable, setup and permissions existed.

## Updates and recovery

A build with a distinct version and executable hash replaced the candidate, then the candidate replaced it. Repeating installation without options retained settings. Moving the original launcher aside did not affect the installed copy.

A held executable refused replacement and restored the prior running service. An occupied listener rolled back the executable, setup and identity for both running and stopped services. The stopped case remained stopped for at least 15 seconds after the command ended. A held operation lock refused concurrent installation and control without changing the running service.

Holding the rollback executable forced repair to fail. Plasmite stopped and disabled the service, cleared crash recovery, and retained the named executable, setup and identity backups. Repair restored those files and the native policies; the server then accepted its saved credentials and retained pool data.

During reboot preparation, one running-service update refused file replacement with Windows error 5 and restored the exact prior running service. An explicit normal stop followed by the same installation succeeded. The check did not establish the cause of this intermittent refusal.

Explicit TLS inputs became retained private copies. Moving the original files aside left restart and repeated installation working. Invalid and mismatched inputs failed before native changes. A different valid certificate combined with an occupied listener rolled back to the prior certificate and identity. Key comparisons checked IDs, names, creation times, revocations and secret hashes; authenticated use advanced only the expected last-used timestamps.

## Boot and remote access

The first reboot reached the lock screen, but the owner entered the PIN during its network delay. That run cannot establish startup before sign-in.

The second reboot left Windows at the lock screen with no interactive user. The test kept the selected network adapter disabled for three minutes after boot. The service recorded repeated selected-address bind failures (Windows error 10049), and the Service Control Manager kept retrying automatically. The test task enabled the adapter at 20:35:36 UTC and observed its configured address at 20:35:38. The successful service process started at 20:35:39.798067 UTC.

Before opening any new owner SSH connection, the Mac verified the certificate and hostname, appended and read sequence 10 over HTTPS, and completed OAuth and a direct MCP tool call. A Fusion capture at 20:35:50 UTC showed the lock screen. The test used the private VMware network, with no Tailscale dependency.

Cleanup removed the exact temporary startup task, scoped firewall rule and test files. The adapter retained its original enabled DHCP configuration. The primary service, pools, keys, certificates, source and evidence remained intact.

## Mac reboot and persistent operation

On October 2, a live macOS trial ran the installed LaunchDaemon through `install`, `stop`, `start`, `restart`, `logs` and `uninstall` under the owning account. The server wrote its private log as that account, and uninstall removed the native job and saved setup. Grouped install and uninstall each needed one administrator approval. That trial did not reboot the Mac.

The follow-up installed a Mac launchd service for a dedicated shared-pool directory. Its startup definition enables `RunAtLoad` and `KeepAlive`. The installed executable matches the tested release build; installer fix `127668f` passed the full release gate and reached main.

The owner restarted the Mac on October 5 at 14:17:24 Pacific time and logged in normally. The Mac service returned automatically with PID 1530. VMware Fusion opened through macOS Login Items and restored the Windows VM. Windows resumed its existing session with the same running service PID 3488; this host restart checks VM recovery, while the earlier Windows reboot checks fresh guest startup. Neither server needed a manual start.

After the host reboot, Windows verified the Mac certificate and hostname, appended and read sequence 2 in the shared test pool over HTTPS, and completed OAuth and a direct MCP tool call. The Mac's saved native client connection verified Windows access, then appended and fetched sequence 13. Before the host reboot, both directions also passed HTTPS and direct MCP checks.

At the end of the check, both servers ran on the private VMware network. The Mac server shared only the dedicated test directory. The retained Windows firewall rule permitted only the Mac's VMware address to reach the selected HTTPS listener. Each machine kept its own private TLS key.

The test Mac used FileVault and the owner entered the normal login password after the restart. Fusion and the VM started after Mac login. This check establishes access after the disk unlock and login.

An initial Windows native client connection through SSH reached the Mac but failed to save its credential: Windows encryption returned access denied (error 5). A later direct Windows encryption/decryption check through SSH passed. Repeating the native connection also saved the credential and appended/fetched sequence 3 through the saved connection. The same check in the signed-in Windows desktop session saved the credential and appended/fetched sequence 4. Both reported accepted credentials and a reachable server. The earlier failure was transient; these checks did not establish its cause. No product or Windows security-policy change preceded the successful repeats.

## Review and gates

Sol-high reviewed correctness, service ownership, permissions, rollback and simplicity. The implementation addressed the material findings. The Mac full `just release-gate` passed, including formatting, Clippy, `just check`, ABI and package checks. Final Windows all-target release Clippy, service binary tests, private permission tests and the release build passed.

These results do not establish native Windows ARM64 artifact support, older Windows compatibility, Tailscale unattended routing, physical Linux/Pi boot, or macOS startup before disk unlock. The report excludes credentials and private TLS keys. Abrupt installer or host termination during an update can leave retained backups and a disabled service for administrator repair.

## November 30, 2026. ARM64 service installation

Source `372cad2c` passed the service-registry filter test and the
parent-access test under native Rust 1.99.1 for `aarch64-pc-windows-msvc`.
The registry test confirms that installation ignores an unrelated saved
server without connecting to it. The parent-access test checks that a
restricted service token can pin the parent directory without write access.
The tests ran over SSH while the console session stayed active.

Windows 11 ARM64 in VMware Fusion reproduced an install stall from an
elevated SSH session. The foreground registry contained 92 entries.
The installer now checks only entries for the selected pool before
contacting a server. Windows then reached registration but stalled
while applying permissions to parent directories. The installer now
uses a directory-only permissions write for those grants and revocations.
[Microsoft documentation](https://learn.microsoft.com/en-us/windows/win32/api/securitybaseapi/nf-securitybaseapi-setfilesecurityw)

The final ARM64 binary installed and started an automatic service on
loopback, returned a healthy response and produced service logs. Uninstall
removed the registration and preserved the seeded pool record. The test
also checked the permissions on an unrelated sibling and the inheritance
setting on each parent directory. Both checks passed with the original
foreground registry in place.

The binary used Rust 1.99.1 and Windows SDK 10.0.26100.0. Its SHA-256 is
`69995ba2db09aa93b2ce9f1a74f57f763281e7e3647d405363d27d4209d76c53`.
The first check used elevated SSH. On December 1 the same native binary
passed the lifecycle again from the signed-in Windows desktop in an
administrator PowerShell process. Install took 1.17 seconds. The automatic
service returned a healthy response and produced five log lines. Uninstall
removed its registration and preserved the original pool record. Existing
services, sibling permissions and ancestor inheritance stayed unchanged.

## November 30, 2026. ARM64 plaintext recovery

A native Windows ARM64 debug build of `372cad2c` passed 24 forced writer
terminations and matched retained records to receipts after each reopen.
The persisted-sector fixture covered both `fast` and `flush`. For each mode,
the CLI and independent extractor each reported damage in 14 of 16
snapshots. The fixtures ran over SSH while the console stayed active.

After Lite3 removal, native ARM64 source `9c4c8d7` passed both fixtures
again. The process fixture matched its receipts after 24 writer
terminations. For each durability mode, the CLI and extractor each
reported damage in 14 of 16 persisted snapshots. The same build passed
the service-registry test, two service unit tests and six private-state
tests. The native executable's SHA-256 was
`593e45936bb0dc0bd2d397318b6805ca0b4e96ca8b924e82e7c6236dbd9b6de3`.
After restoring the truncated-pool assertion and limiting the Unix lock
error test to Unix, all 51 native Windows ARM64 core tests passed.

## November 30, 2026. Native Windows ARM64 package checks

The Windows 11 ARM64 Fusion guest built the CLI, C SDK and Node add-on
from `ff6d74bd`. The native CLI and SDK passed the C ABI probe and a
packaged HTTPS start and restart. The installed npm package passed
feed and fetch through its native add-on. With the 2.0 receipt check
from `dc97370`, the bundled CLI passed cold and cached `npx` launches,
feed, follow, fetch, server and MCP checks under ARM64 Node 24.18.0.

The same guest built the Python wheel from the source distribution with
native MSVC and ARM64 CPython 3.13.17. Windows verified the Python
Software Foundation signature. The installed wheel used its native
extension, DLL and CLI. Feed receipts matched fetch and follow, and
cold and cached `uvx` runs passed serving and MCP checks. [Official CPython package](https://www.nuget.org/packages/pythonarm64/3.13.17)

| Artifact | SHA-256 |
| --- | --- |
| Staged ARM64 SDK | `d4f6a0951cb1f78fcd3863bb9c3b25350e384baaca0ec120ecd02e95732abbd2` |
| ARM64 npm archive | `1598165dd60073ffa27debc7cfbb387feb6ede39b5e4793ea85cf9456cdbd66d` |
| `plasmite-2.0.0-cp311-abi3-win_arm64.whl` | `b96a534cde7c1c0189c4521f10d44048c5925b44300c27b60bc153c4652806c6` |

The native Windows ARM64 runner also passed the Rust, Python, and Node
checks for pull request merge revision `cfd56b1f`, built from draft
head `55158db1`. It staged the CLI, C SDK, npm archive, and both
Python wheels. All five downloaded files matched the build's SHA-256
list. The PE headers of the standalone CLI and the executables, DLLs
and extensions inside the archives matched ARM64. [Hosted Windows ARM64 package job](https://github.com/sandover/plasmite/actions/runs/46550347816/job/142311894830)
