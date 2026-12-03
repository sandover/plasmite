# 2.0.1 performance follow-up

Plasmite's Rust writer now uses the existing long-string JSON encoder and checks the completed record without parsing the data first as explicit JSON input. In five alternating pairs on each host, it fed and read back 256 KiB messages faster than either release.

The candidate is the uncommitted working tree on December 3, built from `c5174733`; the evidence archive holds its patch.

| Host and comparison | Release, messages/s | Candidate, messages/s |
| --- | ---: | ---: |
| Apple M5 Pro Mac, 1.3.0 | 2,489 [2,459–2,568] | 4,142 [3,935–4,161] |
| Apple M5 Pro Mac, 2.0.1 | 2,263 [2,083–2,292] | 4,152 [3,988–4,236] |
| Debian ARM64 Fusion VM, 1.3.0 | 2,584 [2,413–2,655] | 3,254 [3,064–3,284] |
| Debian ARM64 Fusion VM, 2.0.1 | 1,951 [1,629–1,963] | 3,289 [3,264–3,308] |

Every pair checked the sequence and payload. Small and 16 KiB handoffs and replay ran in the same comparison. The candidate's 16 KiB Rust replay median on Debian was 3% below 2.0.1 with overlapping ranges.

## Workloads that still need a fix

- **Go replay.** For 256 KiB records, the candidate replayed 1,704/s on the Mac and 1,768/s in the Debian VM, against 1,859/s and 1,943/s in 1.3.0. A Mac stack sample of 4,096 checked records caught `Data()` parsing and formatting already checked JSON again before Go copies it. The formatter sorts keys and keeps the last value for duplicate keys. Restore `scorecard-2.0.1-follow-up/go-profile-mac` for the profile and command.
- **Node tags.** A prototype copied the two short tags into JavaScript when it opened a message's metadata, and kept the existing iterator behavior. In eight matched pairs against 2.0.1, the prototype replayed 209,000 two-tag messages/s against 2.0.1's 207,000 on the Mac, and 184,000 against 184,000 in the Debian VM. Matched against 1.3.0 in the Debian VM, the prototype replayed 182,000/s against 184,000/s, so the scorecard's 12% Debian slowdown from three rounds was probably noise. Two tags still cut Node's replay rate by about 40% against untagged messages. The prototype remains in the evidence archive.
- **Local log catch-up.** The unchanged read path checked 10,000 retained 16 KiB records in 0.372 s on the Mac and 0.318 s on the Debian VM, against 0.343 s and 0.297 s in 1.3.0. Earlier Debian probes found more context switches and fewer CPU milliseconds in the 2.0 reader. The [retained-read measurements](retained-reads.md#linux-cli-output) trace some of that cost to the pipe.
- **Windows waiting and single calls.** The eight-pair recheck put the single-reader tail before the writer's receipt, and only in 2.0.1 rounds that ran right after a 1.3.0 round. Rounds that followed another 2.0.1 round took 1.4–2.1 ms at p95. The cause of Node's idle CPU and the single-call slowdown remains open. [Windows recheck](scorecard-2.0.1.md#single-reader-latency-recheck)

## First npm launch

Both releases download one npm tarball with bundled platform binaries and run the package's JavaScript launcher and the selected native CLI. Neither installs runtime dependencies or has an install script. The published tarball grew from 28.9 to 52.3 MB. The 2.0.1 package carries Linux ARM64 and Windows ARM64 binaries in addition to the four platforms that shipped in 1.3.0.

The package build now removes local symbols from its macOS and native Linux copies, and signs the macOS copies again. Stripping just the macOS copies of the published 2.0.1 tarball brought it to 49.3 MB. In five alternating Mac rounds with an empty npm cache and local tarballs, 1.3.0 launched in 1.19 s [1.17–1.63], 2.0.1 in 1.67 s [1.65–1.86], and the smaller package in 1.61 s [1.59–1.66]. The local test excludes the public download. [Public package results](2.0-vs-1.3.md#public-package-startup)

Ergo task `IXY3KY` tracks the remaining cold-start gap.

## Many HTTPS readers

The physical Mac and Debian ARM64 VM each ran one matched pair per reader count and offered rate. At 20 writes/s on both hosts, 2.0.1 opened 1,024 streams and checked all 102,400 deliveries. The last reader took 39 ms at p95 on the Mac and 35 ms on Debian. At 100 offered writes/s with 1,024 streams, the tests committed 26 writes/s on the Mac and 34 on Debian. The sender and verifier shared a host and process, so the tests leave the server's own limit open. Plasmite 1.3.0 admitted 64 streams in the larger tests on both hosts.

On the Windows ARM64 VM, both releases checked every delivery to 64 readers at 20 writes/s. At 100 offered writes/s with 64 readers, 1.3.0 committed 16 writes/s and missed 25,024 of 32,000 deliveries. The 2.0.1 reader trial ran past its 45-second limit, so the run recorded no delivery counts for 2.0.1 and stopped before the larger reader counts. A focused retry at that load reproduced both outcomes. The [scorecard workload](scorecard.md#workloads) now records per-trial timeouts alongside completed rows.

## Evidence

Restore `scorecard-2.0.1-follow-up/mac` or `scorecard-2.0.1-follow-up/debian-arm64` with the [benchmark catalog](catalog.json). The archives include the checked trials, build hashes, commands and prototype patch.

The same collection holds `https-readers-debian-arm64` for the full Debian run and `https-readers-windows-arm64` for both Windows attempts.
