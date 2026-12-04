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

## Large text in Go

Go used to parse and format checked JSON again before giving the caller a copy. Formatting sorts object keys and keeps the last value of a duplicate key. The Go reader can now use its snapshot directly for large, flat objects when it can verify the formatter would produce the same bytes. Each call to `Data()` still gives the caller a copy to edit.

Eight alternating pairs per comparison checked the sequence, decoded payload and tags of every 256 KiB message. The Mac result against 1.3.0 landed within the observed spread. The Debian candidate median exceeded both releases.

| Host and comparison | Release, messages/s | Candidate, messages/s |
| --- | ---: | ---: |
| Apple M5 Pro Mac, 1.3.0 | 1,816 [1,576–1,902] | 1,792 [1,479–1,863] |
| Apple M5 Pro Mac, 2.0.1 | 1,707 [1,527–1,765] | 1,840 [1,653–1,947] |
| Debian ARM64 Fusion VM, 1.3.0 | 1,919 [1,852–1,944] | 1,948 [1,895–1,989] |
| Debian ARM64 Fusion VM, 2.0.1 | 1,757 [1,650–1,810] | 1,943 [1,899–2,011] |

Small and 16 KiB replay ran in the same comparisons. Their ranges overlapped against 2.0.1 on both hosts. Restore `scorecard-2.0.1-follow-up/go-profile-mac` for the stack sample of the original read path.

## Node tag replay

When consecutive messages carry the same short tags, Node now parses their tag list once. Each message keeps its own immutable view and native reference, so forwarding still uses that message's snapshot.

| Host and comparison | Release, two-tag messages/s | Candidate, two-tag messages/s |
| --- | ---: | ---: |
| Apple M5 Pro Mac, 1.3.0 | 185,468 [179,694–186,778] | 230,397 [216,395–241,627] |
| Apple M5 Pro Mac, 2.0.1 | 210,926 [194,031–215,227] | 233,390 [225,550–238,904] |
| Debian ARM64 Fusion VM, 1.3.0 | 185,480 [180,534–193,351] | 199,627 [180,315–207,558] |
| Debian ARM64 Fusion VM, 2.0.1 | 175,838 [167,362–180,652] | 202,575 [149,587–204,351] |

Eight alternating pairs per comparison verified each message. Two short tags still reduced the median replay rate by 28% on the Mac and 32% on Debian compared with untagged messages in the same 2.0.1 comparison. Untagged, one-tag and 16 KiB replay had overlapping ranges against 2.0.1 on both hosts.

### Untagged replay through the Node iterator

A profile of 400,000 checked messages spent the most time in the Node read step. On the Mac, an explicit batch of up to 64 messages raised replay from 343,000 to 447,000 messages/s in eight paired runs. An ordinary `for await` loop over an unfiltered local fetch now takes the small messages the native reader already copied ahead and returns them one at a time.

| Host and comparison | Baseline, untagged messages/s | Candidate, untagged messages/s |
| --- | ---: | ---: |
| Apple M5 Pro Mac, tag optimization alone | 319,605 [311,119–331,384] | 383,197 [326,734–394,728] |
| Apple M5 Pro Mac, 2.0.1 | 328,447 [264,402–337,721] | 380,628 [369,731–403,500] |
| Apple M5 Pro Mac, 1.3.0 | 208,230 [205,192–212,851] | 398,072 [284,284–402,207] |
| Debian ARM64 Fusion VM, tag optimization alone | 284,050 [220,900–299,602] | 338,657 [238,103–349,028] |
| Debian ARM64 Fusion VM, 2.0.1 | 287,810 [259,938–301,250] | 345,410 [285,922–357,196] |
| Debian ARM64 Fusion VM, 1.3.0 | 207,513 [202,800–217,584] | 335,232 [278,262–349,655] |

Every comparison used eight alternating pairs and checked each message. The iterator also gained 14% on the Mac and 23% on Debian for two-tag replay against the tag optimization alone. The 16 KiB replay ranges overlapped on both hosts. In five paired Mac handoff rounds, small and two-tag ranges overlapped and 16 KiB handoff got faster. Restore `scorecard-2.0.1-follow-up/node-iterator` for the comparisons, profile and source patch.

## Log catch-up and Windows single calls

### Where the CLI spends its log catch-up time

The 2.0.1 read path checked 10,000 retained 16 KiB records in 0.372 s on the Mac and 0.318 s in the Debian VM. Plasmite 1.3.0 took 0.343 s and 0.297 s in those trials. Earlier Debian probes found that the 2.0 reader used less CPU and switched turns with the receiver more often. In a Mac stack sample of 32,000 checked records, 2.0.1 spent more samples writing to the verifier's pipe and 1.3.0 spent more samples parsing and encoding JSON. The first experiments with smaller batches and a single write per record both left the Mac gap within 10–12%. Restore `scorecard-2.0.1-follow-up/mac-log-profile` for the stack samples and prototype patches. [Debian pipe measurements](retained-reads.md#linux-cli-output)

In eight more alternating Mac pairs, a finite read that sent 10,000 records through a pipe to the JSON verifier took 335 ms [329–341] on 1.3.0 and 364 ms [344–368] on 2.0.1. The same read into a file took 292 ms [287–329] in 1.3.0 and 102 ms [99–113] in 2.0.1. The verifier checked every record in both tests. For the file test, it checked after the clock stopped. The faster file output and the pipe stack samples put the remaining gap in the interaction with a concurrent reader. Restore `scorecard-2.0.1-follow-up/mac-log-output-sinks` for the paired trials.

In a second pipe comparison, the receiver either checked each record as it arrived or copied the bytes to memory for later checking. The tests used both released CLI builds and verified all 10,000 records in every round. Values are elapsed milliseconds in eight alternating pairs.

| Mac finite read | 1.3.0 | 2.0.1 |
| --- | ---: | ---: |
| Check records as they arrive | 343 [338–361] | 378 [375–381] |
| Copy from pipe, then check after timing | 285 [280–288] | 97 [96–102] |

While checking each record as it arrived, the receiver used 335 ms of CPU with 1.3.0 and 367 ms with 2.0.1. The CLI gave up its turn about 8,700 times in 1.3.0 and 17,100 times in 2.0.1. When a separate writer replayed the bytes that each release had already produced, both releases' outputs took comparable time to check. Five fixed write sizes from 4 to 64 KiB also failed to improve on writing one saved record at a time.

The next probe used the standing `follow` commands. Requesting 64 KiB at a time cut the verifier's read calls from about 21,000 to 2,600 with 2.0.1 on both hosts. This probe counted each read, so compare the elapsed times within the probe. Each row used eight alternating pairs.

| Host and receiver read size | 1.3.0, ms | 2.0.1, ms |
| --- | ---: | ---: |
| Mac, default 8 KiB | 399 [388–407] | 411 [393–454] |
| Mac, 64 KiB | 353 [343–364] | 353 [346–371] |
| Debian ARM64 VM, default 8 KiB | 312 [301–318] | 321 [307–324] |
| Debian ARM64 VM, 64 KiB | 282 [268–315] | 287 [277–304] |

The size of the receiver's reads changes the relative performance. The default receiver still shows a gap. In a separate Debian test with no pipe, Rust replay of 16 KiB text fell from 157,794 [156,037–161,670] to 146,244 [144,065–148,116] messages/s over eight alternating pairs. Small-message replay ranges overlapped. Restore `scorecard-2.0.1-follow-up/mac-pipe-diagnostics` or `scorecard-2.0.1-follow-up/debian-pipe-and-rust-replay` for the scripts and samples.

In five paired Rust profiles, 1.3.0 returned owned JSON in 6.0 µs per record at the median. Plasmite 2.0.1 returned a checked view in 5.9 µs and took another 0.62 µs to copy the data out for the caller's owned JSON value. This accounts for most of the separate Rust replay gap. Restore `scorecard-2.0.1-follow-up/call-stage-rechecks` for the Rust profile.

The ARM64 checksum change lets the processor overlap work on three pieces of the record and then combine their checksums. It produces the same checksum as the original code. Eight alternating pairs per comparison checked every 16 KiB message through the ordinary Rust reader. Small-message replay ranges overlapped against 2.0.1 on both hosts.

| Host and comparison | Release, messages/s | Candidate, messages/s |
| --- | ---: | ---: |
| Apple M5 Pro Mac, 1.3.0 | 128,327 [109,905–131,225] | 141,164 [99,177–144,640] |
| Apple M5 Pro Mac, 2.0.1 | 129,363 [105,869–132,678] | 137,385 [134,403–144,286] |
| Debian ARM64 Fusion VM, 1.3.0 | 149,848 [143,479–157,910] | 156,184 [148,176–162,277] |
| Debian ARM64 Fusion VM, 2.0.1 | 142,289 [115,189–144,913] | 156,696 [139,331–161,683] |

The same checksum change brought Debian's checked pipe median to 301 ms [290–332] against 305 ms [277–329] in 1.3.0. On the Mac it took 354 ms [344–406] against 341 ms [330–365]. A Mac prototype that sent the payload and its line break in one system call took 356 ms [352–365] against 341 ms [337–348]. A second prototype that sent two records at a time took 351 ms [346–373] against 340 ms [329–360]. Both output changes left the Mac median 3–4% above 1.3.0. Restore `scorecard-2.0.1-follow-up/arm-checksums-and-pipe-writes` for the matched trials and source.

On macOS, the writer now asks the operating system to wake it when more of the pipe has drained before writing another large JSON record. This cuts repeated wakeups while the receiver reads smaller pieces. If stdout goes to a file or terminal, or the wait expires, the writer uses the ordinary write path. [Apple's pipe implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/sys_pipe.c#L1434)

| Mac, eight alternating pairs | Release, ms | Candidate, ms |
| --- | ---: | ---: |
| 16 KiB catch-up vs. 1.3.0 | 338 [333–350] | 343 [337–354] |
| 16 KiB catch-up vs. 2.0.1 | 367 [355–388] | 351 [348–383] |
| 256-byte catch-up vs. 1.3.0 | 32.3 [31.2–33.6] | 23.1 [22.4–24.3] |
| 256-byte catch-up vs. 2.0.1 | 23.4 [22.9–24.4] | 24.0 [22.9–25.3] |

The initial Mac comparison against 1.3.0 ran the same pipe change with the checksum change alone. It took 340 ms [336–357] against 345 ms [336–352]. The final build's times overlapped against 1.3.0 again. Every round verified 10,000 retained records and the next live record. The ranges for first-record and live-delivery times overlapped against 2.0.1. A regression test checked that a large lookback exits when the receiver closes its end of the pipe.

The combined Debian build took 311 ms [294–337] for checked CLI catch-up against 300 ms [288–337] in 1.3.0. The earlier checksum-only comparison put the candidate 4 ms ahead, with overlapping ranges in both runs. In the comparison with 2.0.1 the final build and release both took 310 ms at the median. One 2.0.1 trial took 21.7 s to check the next live record after catch-up. The candidate's next-record times in the same comparison ranged from 0.32 to 0.36 ms.

To check whether a later change caused the gap, the same two Debian builds ran directly against each other for twelve alternating rounds. The final build took 307 ms [294–325] and the checksum-only build took 315 ms [293–343]. Sixteen rounds that rotated both builds alongside both releases gave the same ordering. The ranges overlap. The final build took a median 4% longer than 1.3.0 in matched rounds for 16 KiB catch-up, and saved about a quarter of the time for 256-byte catch-up. Every round checked 10,000 retained records and one live delivery. Restore `scorecard-2.0.1-follow-up/debian-build-comparison` for the two comparisons and the final build inputs.

| Debian, sixteen rotated rounds | 1.3.0, ms | 2.0.1, ms | Checksum only, ms | Final build, ms |
| --- | ---: | ---: | ---: | ---: |
| 16 KiB catch-up | 297 [281–327] | 311 [286–341] | 314 [292–338] | 312 [292–334] |
| 256-byte catch-up | 22.0 [21.6–22.6] | 16.6 [16.1–18.4] | 16.7 [16.2–17.7] | 16.5 [16.1–17.7] |

The combined Debian build read and checked 161,353 16 KiB records/s [136,556–165,890] in Rust against 155,373/s [151,015–162,241] in 1.3.0. It reached 154,124/s [122,776–160,013] against 137,783/s [117,433–141,858] in 2.0.1. The small-message ranges overlapped, and 256 KiB replay improved against both releases. Each comparison used eight alternating pairs.

On Debian, separate trials capped each group of writes at 64 KiB, raised the pipe capacity from 64 KiB to 256 KiB or 1 MiB, and copied each group into one contiguous write. The smaller groups changed the combined build's median from 324 to 322 ms. The larger pipe and contiguous writes took 3% longer in their paired comparisons with the combined build. Those experiments left the small-read catch-up gap to 1.3.0 open.

In eight alternating pairs, a Debian receiver that copied the bytes from the pipe and checked afterward took 82 ms [81–89] with the candidate against 259 ms [251–312] with 1.3.0. When it checked each record during the transfer, the times were 313 ms [297–367] and 292 ms [280–304]. The verifying process used a median 308 ms of CPU with the candidate and 290 ms with 1.3.0. The writer paused about 10,800 times versus 4,900. When a separate program replayed each build's saved output through the same pipe, the times overlapped. These comparisons isolate the remaining gap to the interaction with the concurrent receiver. Restore `scorecard-2.0.1-follow-up/final-debian-log-catch-up` for the checked trials and scripts.

A second Debian run used the live `follow` command with two receivers. Each receiver checked 10,000 retained records and then checked one newly delivered record. Python took 310 ms [305–334] for catch-up with the candidate against 302 ms [287–319] with 1.3.0. The candidate also took longer with `jq` in all eight pairs, at 702 ms [690–767] against 656 ms [653–666]. Both receivers saw faster delivery of the next live record with the candidate. The catch-up gap extends to a second receiver. The tests identify when it occurs and leave open whether a change to the Linux writer can close it. Restore `scorecard-2.0.1-follow-up/debian-follow-receivers` for the samples and the two receivers' code.

CPU placement reversed the result on the Debian VM. With Plasmite and `jq` on the same virtual CPU, the candidate took 678 ms [675–690] against 840 ms [837–849] in 1.3.0. With the two programs on separate virtual CPUs, the candidate took 696 ms [691–759] against 659 ms [651–680]. The two trials used the same binaries and checked the same workload. Each placement used eight alternating pairs. The slowdown appeared when the programs could run in parallel in this VM. The trial does not show which handoff costs time or whether Debian on physical hardware behaves the same way. Restore `scorecard-2.0.1-follow-up/debian-follow-cpu-placement` for the samples and script.

A finite read on the Debian VM timed every call the CLI made to write to the pipe. A Python receiver checked the records as they arrived or after it read them all. Each row used eight alternating pairs. Time inside writes includes both work and waiting.

| Receiver | 1.3.0 elapsed, ms | Candidate elapsed, ms | 1.3.0 inside writes, ms | Candidate inside writes, ms |
| --- | ---: | ---: | ---: | ---: |
| Check on the same virtual CPU | 520 [500–530] | 363 [350–391] | 305 [286–317] | 302 [289–329] |
| Check on a separate virtual CPU | 306 [293–322] | 323 [306–346] | 86 [80–106] | 260 [243–279] |
| Read on a separate virtual CPU, then check | 255 [253–279] | 81 [80–83] | 35 [34–45] | 21 [20–22] |

The candidate made about 3,300 writes against 10,000 in 1.3.0. When the checker ran on a separate virtual CPU, the candidate used 97 ms of CPU against 243 ms in 1.3.0 and yielded about 11,200 times against 5,400. The newer producer spends less time preparing output and reaches the pipe sooner. Linux lets a reader wake a writer as soon as the reader frees space in a full pipe. The trial shows where the newer writer spends its time and leaves open whether a different way of handing off data can improve the result. Restore `scorecard-2.0.1-follow-up/debian-pipe-write-timing` for the samples and timers. [Linux 6.12 pipe source](https://github.com/torvalds/linux/blob/v6.12/fs/pipe.c#L515)

A pacing trial added 10, 30 or 60 µs of processor work before each candidate batch, with the writer and verifier on separate virtual CPUs. At 60 µs, the writer yielded about 2,200 times against 11,200 without the added work. Catch-up still took 309 ms [294–330] against 311 ms [294–332] with the unmodified candidate and 287 ms [274–307] with 1.3.0. All three delays had elapsed ranges overlapping the unmodified candidate. When the receiver read everything before checking, the 30 µs delay raised the candidate from 83 ms [81–93] to 181 ms [180–207]. Each condition ran eight times. Giving the writer fewer turns in the pipe by slowing it down costs throughput and leaves the checked catch-up gap open. Restore `scorecard-2.0.1-follow-up/debian-pipe-cadence` for the timings and probe.

During another eight pairs on separate virtual CPUs, the Python receiver spent a median 16 ms more CPU time reading the candidate's output from the pipe before parsing it. The difference ranged from 3 to 21 ms across the pairs. Reading included text decoding and splitting lines. Parsing the JSON and checking the records took about the same time for both builds. When the receiver read those same bytes from saved files, the paired difference in read CPU time fell to 0.6 ms [−9 to 16]. Restore `scorecard-2.0.1-follow-up/debian-pipe-receiver-steps` for the profiles and reproduction script.

### One-at-a-time Windows calls

The Windows ARM64 VM profile attributed 177 ms of 217 ms to the synchronous reader's native call over 14,000 small messages. The Python reader now tries the existing ready-read path before it waits. It uses this shortcut for an unfiltered local read with no explicit timeout or cancellation event. If it finds no record ready, it uses the normal read. The test suite checked the sequence across a large record that needs the normal path.

| Eight alternating pairs | Release, checked reads/s | Candidate, checked reads/s |
| --- | ---: | ---: |
| 1.3.0 synchronous | 88,933 [81,278–93,068] | 123,813 [115,062–125,508] |
| 2.0.1 synchronous | 83,765 [81,249–85,053] | 122,526 [118,674–129,592] |

The asynchronous reader already tries the ready-read path. In its profile, the native call took 152 ms of about 199 ms. The Python wrapper and event-loop wakeups accounted for about 27 ms. The C extension now keeps Python's interpreter lock during the short attempt to read a ready message. The attempt tries the pool lock and checks a bounded amount of data. The blocking read still releases the interpreter lock while it waits.

| Eight alternating pairs | Release, checked reads/s | Candidate, checked reads/s |
| --- | ---: | ---: |
| 1.3.0 synchronous vs. candidate asynchronous | 86,441 [76,342–88,172] | 85,087 [75,563–86,865] |
| 2.0.1 asynchronous | 78,089 [76,300–79,868] | 85,409 [81,619–87,401] |

On the Mac, the same C change raised asynchronous reads from 224,232 to 450,534/s in eight pairs and the synchronous ranges overlapped. These read rates time the receive step of a checked handoff. All 15 Windows view-stream tests passed, as did the Mac suite with the rebuilt extension. Restore `scorecard-2.0.1-follow-up/call-stage-rechecks` for the matched comparisons.

In 80 sampled Rust appends, the check that the pool path still points to the opened file took a median of 18.5 µs. Taking the lock took 5.4 µs, publishing the message and releasing the lock took 4.7 µs, and waking readers took 2.7 µs. Opening the path for file attributes only reduced the check to about 17 µs, with checked handoff rates in the same range as 2.0.1. Restore `scorecard-2.0.1-follow-up/windows-single-calls` for those profiles and the first Python trials.

Windows now saves the opened file's identity on NTFS, where it stays stable until the file is deleted. Each append still opens the pool path and looks up the file it points to. On other file systems Plasmite looks up both identities at append time. [Microsoft file identity documentation](https://learn.microsoft.com/windows/win32/api/fileapi/ns-fileapi-by_handle_file_information)

The exact NTFS change passed the replacement test in the Windows ARM64 VM. In 12 rounds, the test timed 10,000 individual writes and then checked them all. Six rounds took the standing bulk test's single-write row, which times a reader checking the messages concurrently. Each bulk round checked all 100,000 messages.

| Windows ARM64 VM, messages/s | 1.3.0 | 2.0.1 | Candidate |
| --- | ---: | ---: | ---: |
| Individual Rust writes, check after timing | 16,460 [15,080–17,008] | 25,969 [23,579–27,967] | 29,427 [26,401–31,499] |
| Individual Rust writes with a concurrent reader | 15,458 [15,244–15,576] | 13,697 [13,375–13,873] | 14,721 [14,643–14,811] |

The change improved both tests against 2.0.1. The candidate exceeded 1.3.0 when timing only the writes and still ran about 5% slower with a concurrent reader. Restore `scorecard-2.0.1-follow-up/call-stage-rechecks` for the source patch, timing and replacement test.

On Windows versions that support it, Plasmite now asks for the file's identity and current read permissions by path. The two lookups took 8.3 µs [6.9–10.4] in nine alternating comparisons. Opening a new handle and checking its identity took 17.0 µs [15.1–19.1]. Plasmite opens the path as before when the lookups cannot confirm that it names the opened file and permits reads. [Microsoft path lookup documentation](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-getfileinformationbyname)

| Final Windows ARM64 VM comparison, messages/s | 1.3.0 | 2.0.1 | Candidate |
| --- | ---: | ---: | ---: |
| Individual Rust writes, check after timing | 16,608 [15,402–16,961] | 27,002 [25,869–27,363] | 41,419 [40,282–42,077] |
| Individual Rust writes with a concurrent reader | 14,880 [12,987–15,038] | 13,411 [11,133–13,642] | 17,147 [16,897–17,217] |

Twelve rounds checked each isolated write after timing. Six rounds checked each write with a concurrent reader. The final build passed 235 Windows library tests, including checks for a replaced pool and for revoking then restoring read permission on an already-open temporary file. Restore `scorecard-2.0.1-follow-up/final-pipe-and-windows-path` for the Windows and macOS comparisons and checks.

## Waiting on the Windows ARM64 VM

The [first latency recheck](scorecard-2.0.1.md#single-reader-latency-recheck) put the extra time before the writer's receipt. The slow rounds followed a 1.3.0 run. In a later probe, one of three immediate runs after 1.3.0 took 23.9 ms at p95. Three runs after a seven-second pause took 1.81–2.24 ms. The probe found no surviving benchmark process between runs.

A second probe isolated the preceding pool. The 2.0.1 p95 reached 24.0 ms after one 64 MiB 1.3.0 round and 22.1 ms after another that kept its pool file. It stayed below 2.4 ms after both 1 MiB 1.3.0 trials and after two trials that only created and removed a 64 MiB legacy pool. The large-pool carryover also failed to recur in the second pass. The trace leaves the underlying Windows activity unidentified.

The standing single-reader scenario now uses a 1 MiB pool, which holds all 50 timed messages. Eight alternating pairs in the VM checked every delivery. The 2.0.1 p95 ranged from 1.02 to 2.03 ms, with a 1.81 ms median. The 1.3.0 p95 ranged from 46.7 to 49.8 ms, with a 48.0 ms median.

With 16 local readers and the old pool size, 2.0.1 rounds returned 25.5 ms at p95 after 1.3.0 and 6.0 ms after another 2.0.1 round. The team scenarios now use 1 MiB pools as well. Across four alternating pairs at that size, 2.0.1 took 6.7 ms [5.9–8.4] at p95 locally and 22.6 ms [20.0–25.0] over HTTPS. The 1.3.0 medians were 50.9 ms and 60.7 ms. At either pool size, all 16 readers checked all 50 writes in every round.

For Node's idle cost, four processes opened a reader and issued a read, while four opened a reader and waited for input before issuing a read. Both groups used a median of 31.25 ms of CPU in 45.4 seconds, about 0.069% of one core. All eight processes eventually checked a real message. Windows measured CPU in 15.625 ms steps. The probe found no extra idle CPU from the pending read at that resolution.

The ordinary ten-second scorecard windows counted 0.31% of one core for one Node reader at the median and 0.22% each for sixteen. One reader's 0.31% represents the same two CPU ticks as 0.069% over 45.4 seconds. The probes used different worker setups, so this agreement in CPU time does not establish a steady per-reader rate. The CLI and Python reruns counted zero CPU in most observation windows. Restore `scorecard-2.0.1-follow-up/windows-waiting` for the samples and scripts.

## First npm launch

Both releases download one npm tarball with bundled platform binaries and run the package's JavaScript launcher and the selected native CLI. Neither installs runtime dependencies or has an install script. The published tarball grew from 28.9 to 52.3 MB. The 2.0.1 package carries Linux ARM64 and Windows ARM64 binaries in addition to the four platforms that shipped in 1.3.0.

The package build now removes local symbols from its macOS and native Linux copies, and signs the macOS copies again. Stripping just the macOS copies of the published 2.0.1 tarball brought it to 49.3 MB. In five alternating Mac rounds with an empty npm cache and local tarballs, 1.3.0 launched in 1.19 s [1.17–1.63], 2.0.1 in 1.67 s [1.65–1.86], and the smaller package in 1.61 s [1.59–1.66]. The local test excludes the public download. [Public package results](2.0-vs-1.3.md#public-package-startup)

## Many HTTPS readers

The physical Mac and Debian ARM64 VM each ran one matched pair per reader count and offered rate. At 20 writes/s on both hosts, 2.0.1 opened 1,024 streams and checked all 102,400 deliveries. The last reader took 39 ms at p95 on the Mac and 35 ms on Debian. At 100 offered writes/s with 1,024 streams, the tests committed 26 writes/s on the Mac and 34 on Debian. The sender and verifier shared a host and process, so the tests leave the server's own limit open. Plasmite 1.3.0 admitted 64 streams in the larger tests on both hosts.

On the Windows ARM64 VM, the first trials that used `localhost` struggled at 100 offered writes/s with 64 readers. Plasmite 1.3.0 committed 16 writes/s and missed 25,024 of 32,000 deliveries. Plasmite 2.0.1 exceeded the 45-second trial limit. In a later run using IPv4 loopback directly, both releases sustained about 100 writes/s and checked all 32,000 deliveries. Time to the last reader was 60 ms at p95 for 1.3.0 and 20 ms for 2.0.1. One pair under each setup leaves the cause of the earlier result open.

At 20 offered writes/s, 2.0.1 opened 1,024 Windows streams and checked every delivery. It committed 8.8 writes/s, with 266 ms at p95 to the last reader. The 1.3.0 server admitted 64 streams. At 100 offered writes/s, 2.0.1 sustained 33 writes/s with 256 readers and exceeded the trial limit with 1,024 readers. The [scorecard workload](scorecard.md#workloads) uses IPv4 loopback and records trial timeouts alongside completed rows.

## Evidence

Restore `scorecard-2.0.1-follow-up/mac` or `scorecard-2.0.1-follow-up/debian-arm64` with the [benchmark catalog](catalog.json). The archives include the checked trials, build hashes, commands and prototype patch.

Restore `scorecard-2.0.1-follow-up/replay-mac` and `scorecard-2.0.1-follow-up/replay-debian-arm64` for the newer Go and Node replay comparisons and their source.

The same collection holds `https-readers-debian-arm64` for the full Debian run, `https-readers-windows-arm64` for the first Windows attempts and `https-readers-windows-ipv4` for the full Windows retry.

The follow-up code passed `just release-gate` in an isolated copy on the M5 Pro Mac, including the language bindings and the three Python wheel variants. Restore `scorecard-2.0.1-follow-up/macos-release-gate` for the tested source hashes and run log.

The same follow-up code passed `just check` in an isolated copy on the Debian 13 ARM64 VM, including the benchmark harness and plaintext reader tests. Restore `scorecard-2.0.1-follow-up/debian-core-check` for the tested source hashes and run log.
