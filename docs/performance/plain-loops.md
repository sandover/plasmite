# Plain feed and read loops

The plain-loop scenario checks the code used by the Rust, C, synchronous
Python, async Python, Node, Go and command-line guides. It uses one message
at a time and checks all of its data, its sequence and its empty tag list.
This measures the reader's normal work, including decoding when the
binding exposes a native object or its guide calls for decoding.

- **Retained read** seeds a fresh pool before timing, opens one reader and
  checks the entire retained range. For the CLI, the clock also includes
  starting the finite reader process.
- **Handoff** feeds one object and reads it back in the same loop. Most
  bindings open a reader before sending. Go 1.3 uses its README's
  `Append` and `Get` sequence. Each writer checks its receipt against the reader.
  The CLI keeps two processes open and waits for each receipt. Its clocks
  start after a warm-up message passes through both pipes.

Both shapes use objects with an ID, a status and text. The large shape
carries 16 KiB of text. The same fixture and message count apply to the two
builds in a case. Each case warms once and starts alternating the build
order in the measured rounds. The library clocks start after fixture load
and pool and reader setup, and include all per-message verification. Node
and Python handoffs also record the time inside feed and read calls. Compare
the two builds within a lane so the verifier and measuring method stay the
same.

1.3's local readers use its bounded stream or tail. 2.0 uses the ordinary
single-message iterator or next call. Async Python has no 1.3.0 equivalent.
The 1.3 sync row gives a reference for 2.0 asyncio. On December 1, 2026,
Brandon said, “i accept that node perf for now. we may come back to it
later” about the Mac and Debian single-read measurements in the Node
report. The plain-loop results below use a separate verifier and measure
the documented loop. [Node comparison](language-boundary-results/node-views/README.md#ready-local-reads-after-the-fix)

## Mac ARM64

Five alternating rounds per build on a physical Apple M5 Pro used macOS
27.2.1 and APFS. The comparison uses 1.3.0 and 2.0 product revision
`93e9eee2`. Rates give the median and the full measured range. A negative
change marks a lower 2.0 median. Async Python uses the 1.3 sync reference.

| Language | Shape | Operation | 1.3 / reference, msg/s | 2.0, msg/s | Change |
| --- | --- | --- | ---: | ---: | ---: |
| rust | Small | retained | 819,318 (782,584–845,151) | 558,269 (519,370–573,629) | -31.9% |
| rust | Small | handoff | 54,279 (53,106–57,449) | 168,675 (162,331–171,434) | +210.8% |
| rust | 16 KiB | retained | 124,635 (114,612–134,262) | 111,234 (106,224–118,214) | -10.8% |
| rust | 16 KiB | handoff | 26,423 (24,494–27,214) | 37,256 (26,454–40,028) | +41.0% |
| c | Small | retained | 740,623 (670,081–744,958) | 660,876 (593,497–676,198) | -10.8% |
| c | Small | handoff | 53,055 (51,299–55,855) | 187,421 (174,153–190,697) | +253.3% |
| c | 16 KiB | retained | 65,028 (64,886–66,983) | 136,480 (131,839–137,119) | +109.9% |
| c | 16 KiB | handoff | 18,159 (17,625–18,207) | 51,498 (49,329–51,984) | +183.6% |
| python | Small | retained | 194,275 (190,635–195,307) | 395,257 (380,257–402,482) | +103.5% |
| python | Small | handoff | 34,318 (32,659–34,799) | 128,016 (126,316–128,797) | +273.0% |
| python | 16 KiB | retained | 37,584 (35,734–39,349) | 98,488 (93,171–102,049) | +162.0% |
| python | 16 KiB | handoff | 10,410 (9,726–10,463) | 39,590 (35,324–39,975) | +280.3% |
| async-python | Small | retained | 185,391 (183,601–190,128) | 19,347 (18,928–19,820) | -89.6% |
| async-python | Small | handoff | 33,801 (33,267–34,579) | 12,454 (11,981–12,651) | -63.2% |
| async-python | 16 KiB | retained | 37,902 (37,174–38,492) | 15,860 (14,831–16,345) | -58.2% |
| async-python | 16 KiB | handoff | 10,465 (10,210–10,623) | 10,044 (10,013–10,608) | -4.0% |
| node | Small | retained | 217,263 (213,796–220,138) | 104,291 (93,023–106,451) | -52.0% |
| node | Small | handoff | 36,399 (25,199–37,938) | 36,475 (27,934–37,938) | +0.2% |
| node | 16 KiB | retained | 34,978 (32,118–38,185) | 29,535 (29,091–30,514) | -15.6% |
| node | 16 KiB | handoff | 11,459 (11,430–12,152) | 14,418 (13,582–14,624) | +25.8% |
| go | Small | retained | 385,816 (351,399–404,367) | 227,883 (216,426–230,196) | -40.9% |
| go | Small | handoff | 42,403 (40,274–43,877) | 96,105 (85,933–97,620) | +126.6% |
| go | 16 KiB | handoff | 10,237 (9,896–10,358) | 17,316 (16,907–17,433) | +69.2% |
| go | 16 KiB | retained | 35,006 (34,007–35,448) | 26,522 (24,743–26,885) | -24.2% |
| cli | Small | retained | 369,893 (356,680–380,090) | 729,589 (591,937–736,516) | +97.2% |
| cli | Small | handoff | 787 (781–792) | 384 (383–386) | -51.2% |
| cli | 16 KiB | retained | 55,633 (54,320–57,530) | 44,324 (43,714–44,516) | -20.3% |
| cli | 16 KiB | handoff | 769 (765–777) | 371 (365–380) | -51.7% |

The ordinary Node loop uses `message.data`. Both retained lanes compare the
full fixture and have their own measured gaps. Node handoff medians overlap for
small JSON and improve for the larger fixture. Its small handoff averaged
22.58 µs in feed and 4.54 µs in read on 1.3, compared with 16.30 µs and
4.59 µs on 2.0. These are medians of per-run mean call times.

The 2.0 asyncio small handoff averaged 9.28 µs in feed and 69.17 µs in
read. The sync 1.3 reference averaged 23.82 µs and 5.46 µs, respectively.
The current small async gap is concentrated in the read. The timed
CLI handoff waits for the receipt from each piped message. That isolated
write pattern encounters the collection interval described in the
[batch measurements](local-load.md#local-batches-and-piped-feeds).

Restore the checked rows, exact working copies of the harness and pinned
artifact hashes with the catalog.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops mac-arm64-93e9eee2 OUTPUT
```

## Debian ARM64 VM

Five alternating rounds used native ARM64 builds in the Debian 13 Fusion
guest with four virtual CPUs and pools on `/tmp` tmpfs. The candidate
matches the Mac product revision. Rates give the median and full measured
range.

| Language | Shape | Operation | 1.3 / reference, msg/s | 2.0, msg/s | Change |
| --- | --- | --- | ---: | ---: | ---: |
| rust | Small | retained | 1,240,252 (1,163,859–1,263,316) | 752,912 (679,780–761,241) | -39.3% |
| rust | Small | handoff | 189,859 (166,424–197,589) | 304,466 (298,256–307,832) | +60.4% |
| rust | 16 KiB | retained | 162,431 (157,003–168,442) | 139,817 (100,997–146,348) | -13.9% |
| rust | 16 KiB | handoff | 44,891 (44,232–45,827) | 44,129 (43,064–46,187) | -1.7% |
| c | Small | retained | 1,094,520 (1,053,074–1,110,660) | 839,211 (803,629–876,740) | -23.3% |
| c | Small | handoff | 139,682 (133,361–141,702) | 353,082 (341,245–356,416) | +152.8% |
| c | 16 KiB | retained | 78,501 (75,474–79,109) | 163,733 (153,779–164,165) | +108.6% |
| c | 16 KiB | handoff | 23,427 (23,219–23,774) | 61,768 (61,514–62,227) | +163.7% |
| python | Small | retained | 215,543 (207,880–220,841) | 460,977 (447,350–466,787) | +113.9% |
| python | Small | handoff | 55,234 (52,827–58,346) | 186,885 (173,252–195,443) | +238.4% |
| python | 16 KiB | retained | 42,607 (42,046–44,956) | 109,010 (102,513–111,664) | +155.8% |
| python | 16 KiB | handoff | 13,328 (12,484–13,504) | 46,746 (44,736–47,995) | +250.7% |
| async-python | Small | retained | 220,745 (212,269–226,399) | 19,848 (18,142–20,324) | -91.0% |
| async-python | Small | handoff | 57,766 (56,011–59,003) | 11,022 (10,718–11,171) | -80.9% |
| async-python | 16 KiB | retained | 44,181 (43,379–44,587) | 17,525 (17,443–17,831) | -60.3% |
| async-python | 16 KiB | handoff | 13,144 (12,051–13,764) | 9,225 (9,000–9,422) | -29.8% |
| node | Small | retained | 197,657 (165,050–213,181) | 76,889 (68,043–82,573) | -61.1% |
| node | Small | handoff | 60,678 (55,150–63,419) | 15,777 (14,427–15,985) | -74.0% |
| node | 16 KiB | retained | 40,465 (39,832–41,121) | 12,869 (11,241–13,552) | -68.2% |
| node | 16 KiB | handoff | 13,284 (11,535–13,841) | 6,673 (4,992–7,183) | -49.8% |
| go | Small | retained | 548,473 (543,946–559,611) | 276,041 (271,788–283,124) | -49.7% |
| go | Small | handoff | 92,363 (89,041–93,416) | 143,494 (137,689–145,833) | +55.4% |
| go | 16 KiB | retained | 38,141 (36,025–39,339) | 30,441 (27,717–30,515) | -20.2% |
| go | 16 KiB | handoff | 12,396 (11,155–12,712) | 19,992 (19,711–20,123) | +61.3% |
| cli | Small | retained | 614,274 (600,459–633,816) | 992,269 (967,901–1,003,836) | +61.5% |
| cli | Small | handoff | 815 (805–819) | 402 (400–404) | -50.7% |
| cli | 16 KiB | retained | 72,409 (63,215–74,605) | 48,364 (45,928–49,308) | -33.2% |
| cli | 16 KiB | handoff | 792 (790–795) | 371 (358–375) | -53.2% |

For small Node handoff, the median per-trial mean feed time rose from
11.51 to 46.62 µs. Read time rose from 4.45 to 7.22 µs. With 16 KiB text,
feed rose from 51.92 to 72.87 µs and read from 22.33 to 59.44 µs.
With the 2.0 asyncio reference comparison, the small handoff spent
10.45 µs in feed and 78.02 µs in read. The 1.3 sync loop spent
12.34 µs and 4.71 µs, respectively. These builds precede the later
direct receipt and ready-read changes.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops debian-arm64-93e9eee2 OUTPUT
```

## Windows ARM64 investigation

Five alternating rounds used native ARM64 binaries on a Windows 11 Fusion
guest and NTFS before the final candidate. The `df7feb81` run identified
the CLI receipt delay and used an earlier C verifier. The native Windows
comparison for the release is part of EWJOWM. The 1.3 Node package has no
Windows ARM64 loader.
Both releases support the Go binding on macOS and Linux. The table records
those Windows comparisons as unavailable and includes the native 2.0 Node
measurements.

| Language | Shape | Operation | 1.3 / reference, msg/s | 2.0, msg/s | Change |
| --- | --- | --- | ---: | ---: | ---: |
| rust | Small | retained | 186,974 (182,609–190,059) | 89,052 (85,559–89,436) | -52.4% |
| rust | Small | handoff | 13,147 (11,286–13,603) | 19,538 (15,684–20,311) | +48.6% |
| rust | 16 KiB | retained | 37,594 (13,600–45,677) | 33,167 (24,474–34,669) | -11.8% |
| rust | 16 KiB | handoff | 9,052 (6,591–9,274) | 10,595 (8,809–11,301) | +17.0% |
| c | Small | retained | 174,843 (163,442–182,216) | 84,004 (78,300–86,257) | -52.0% |
| c | Small | handoff | 14,884 (13,754–15,356) | 20,570 (18,733–21,563) | +38.2% |
| c | 16 KiB | retained | 29,326 (20,723–30,266) | 28,667 (25,783–33,195) | -2.2% |
| c | 16 KiB | handoff | 6,992 (6,560–7,769) | 10,741 (9,356–11,691) | +53.6% |
| python | Small | retained | 91,918 (62,704–96,747) | 71,867 (62,057–76,378) | -21.8% |
| python | Small | handoff | 10,772 (9,994–11,925) | 17,084 (15,142–19,627) | +58.6% |
| python | 16 KiB | retained | 5,115 (4,934–5,607) | 11,782 (9,642–12,894) | +130.4% |
| python | 16 KiB | handoff | 2,494 (2,448–2,760) | 4,738 (4,041–4,926) | +90.0% |
| async-python | Small | retained | 91,417 (85,661–96,436) | 11,908 (11,501–12,838) | -87.0% |
| async-python | Small | handoff | 11,287 (9,942–11,589) | 4,014 (3,668–4,627) | -64.4% |
| async-python | 16 KiB | retained | 5,122 (5,033–5,796) | 6,265 (5,885–6,721) | +22.3% |
| async-python | 16 KiB | handoff | 2,504 (2,313–3,103) | 2,775 (2,493–2,939) | +10.8% |
| node | Small | retained | Unsupported | 35,053 (34,183–36,352) | — |
| node | Small | handoff | Unsupported | 6,449 (5,520–7,734) | — |
| node | 16 KiB | retained | Unsupported | 3,524 (2,462–6,703) | — |
| node | 16 KiB | handoff | Unsupported | 2,755 (2,562–2,930) | — |
| go | Small | retained | Unsupported | Unsupported | — |
| go | Small | handoff | Unsupported | Unsupported | — |
| go | 16 KiB | retained | Unsupported | Unsupported | — |
| go | 16 KiB | handoff | Unsupported | Unsupported | — |
| cli | Small | retained | 68,282 (61,828–70,127) | 291,608 (174,977–386,467) | +327.1% |
| cli | Small | handoff | 588 (561–607) | 63 (63–63) | -89.4% |
| cli | 16 KiB | retained | 8,392 (8,171–8,623) | 14,681 (12,348–15,971) | +74.9% |
| cli | 16 KiB | handoff | 558 (553–575) | 63 (62–63) | -88.8% |

The one-message-at-a-time CLI pipe regressed by 89% for both payload sizes.
Each 300-message run took about 4.8 seconds on this 2.0 build. The 1.3 runs
took about half a second. The repeat ranges stayed separate. The CLI
retained-read lane improved for both payloads.

The Rust and C small retained readers also lost about half their median
throughput. The Python small retained decline overlaps the 1.3 trial
range. The C and Rust large retained ranges overlap as well. Async
Python's small handoff spent about 174 µs in read, compared with 13 µs
in the 1.3 sync reference. These results precede the later ready-read
change.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops windows-arm64-df7feb81 OUTPUT
```

## Reproduce

Build release binaries and shared libraries in separate source checkouts.
Stage the matching Node package and the native Python extension for 2.0
with the [binding build instructions](../building.md). Use the same Python
and Node runtimes for both builds on a host. Build the Rust, C and Go
workers on Unix with the same toolchain as the pinned release artifacts.

```sh
bash scripts/performance/build_plain_loop.sh legacy "$OLD" "$OLD_LIB" "$OLD_WORKERS"
bash scripts/performance/build_plain_loop.sh candidate "$NEW" "$NEW_LIB" "$NEW_WORKERS"

python3 -B scripts/bench_plain_loop.py \
  --legacy "$OLD_SHA" "$OLD_CLI" "$OLD_LIBRARY" "$OLD_PYTHON" "$OLD_NODE" "$OLD_WORKERS" \
  --candidate "$NEW_SHA" "$NEW_CLI" "$NEW_LIBRARY" "$NEW_PYTHON" "$NEW_NODE" "$NEW_WORKERS" \
  --host 'Operating system, architecture, hardware or VM, and filesystem' \
  --rounds 5 --output plain-loops.jsonl
```

Use `--temp-dir` to choose the measured filesystem and `--surface` to
select a binding. Use `--rounds 1 --count 4` for a functional smoke.
On Windows, compile the C worker with the native SDK's headers and import
library, and compile the Rust worker against the matching release libraries.
The archive includes each host's commands and lists any unavailable build
and binding pair.
