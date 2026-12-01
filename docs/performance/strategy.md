# Plasmite performance strategy

Measure how much work Plasmite can sustain while readers get the right
messages on time. Each benchmark should answer a question about a user
workflow, a release, or a suspected bottleneck. Keep coverage visible so
we know which results we can reuse and where we need new evidence.

## Choose the work first

Start with small JSON events, then larger text such as prompts and diffs,
then small native byte fields, then images. Keep those as four named
fixtures. Record the actual bytes and how much of the data the reader
uses. Reading a caption, making a full native object, forwarding a
message, and exporting every image byte represent different jobs.

Compare the current plaintext build with released 1.3.0 on the same
workflow. Use the previous accepted 2.0 build to judge a patch. When a release or transport lacks an
equivalent operation or delivery guarantee, say so in the comparison.
Match durability, receipt work and reader checks explicitly.

## Cover the map by question

| Question | Exercise | Evidence and gaps |
| --- | --- | --- |
| Can one writer and one reader keep up? | Publish, follow and check, catch up, forward. Compare the command line and public APIs for Rust, C, Python, Go and Node. Time CLI startup separately from a running pipe. Include a sparse field read and full consumption where they represent real tasks. | [2.0 decision results](2.0-decision.md) cover all five local APIs on Mac and selected paths on Debian. [The live matrix](local-load.md#four-representative-live-workloads) checks all five APIs on Mac and CLI paths on Mac and both guests. |
| What happens when readers and writers share a pool? | Use independent processes. Start with one and four writers crossed with one and four readers. Hold the total offered write rate fixed for each comparison. Step the rate, then add a slow reader, tag selection and a burst near the limit. | [Paced Python trials](2.0-decision.md#python-on-debian), [older writer contention](1.0-release.md) and [remote watcher trials](watcher-capacity/README.md) give starting points. [The matched Rust sweep](local-load.md) locates the first limit for each build on Mac and Debian. |
| Can a quiet pool stay responsive beside a hot one? | Spread the same writer load across separate pools. Measure a low-rate stream and short requests on a quiet pool beside a busy pool, including during catch-up. Compare with that pool running alone. Record work and latency per pool and reader. | [Watcher capacity](watcher-capacity/README.md) covers mixed HTTPS load across ten pools. [The local neighbor workload](local-load.md#separate-the-writers-across-pools) compares a quiet pool alone and beside shared or split load. |
| What does a network hop cost? | Use loopback to isolate software cost, then repeat representative jobs on two hosts. Record client and server platforms separately. Start with the same OS on both ends and add representative mixed-OS pairs. Test established HTTPS connections and startup separately. For UDP, record accepted sends, committed writes where observable, matching deliveries, loss, duplicates and reordering. Include ordinary payloads and a separate run near the supported datagram limit. | [2.0 network results](2.0-decision.md#network-interfaces-on-mac) cover selected loopback jobs. [The earlier UDP comparison](udp-transport.md) covers a different receiver. [The Mac-to-Debian virtual link](local-load.md#four-representative-live-workloads) checks both transports with a common clock. Physical LAN work remains separate. |
| Where does the system run out of resources? | Increase open readers and pools, then separately increase active rates. Exercise idle, steady traffic, bursts, a stalled reader, reconnect, catch-up and sustained operation past ring wrap. Test warm memory, storage-backed runs and explicit flush where the workflow needs them. | [Watcher capacity](watcher-capacity/README.md) and [pool-format trials](pool-formats/README.md) cover parts of this. Track long runs, resource limits, overload recovery and durability as distinct conditions. |
| Do the results travel across platforms and runtimes? | Run a short common set on supported targets, then widen when a path changes. Compare OS effects within comparable hardware where possible. Label OS, CPU architecture, filesystem, build, runtime and execution mode. Include same-language and representative mixed-language pairs. | [Distribution](../record/distribution.md) defines support. Mac and Debian ARM64 have matched runs. [Native Windows and Linux x64 watcher checks](watcher-capacity/README.md#native-linux-and-windows-x64-checks) cover the capacity workload. Other Windows results label native ARM64 and x64 emulation separately. Physical ARM devices need direct measurements before making power or capacity claims. |

Keep writer language and reader language as separate fields. Exercise each
binding as a writer and as a reader against a fixed counterpart. Then
exercise the common same-language workflows and a few production pairs,
such as a Python worker publishing to a CLI or Node reader. Expand a pair
when it changes the encoding, boundary or scheduling path. OpenMessaging
uses named workload descriptions with separate messaging-system drivers.
Use that idea with Plasmite's existing harnesses. [OpenMessaging Benchmark](https://github.com/openmessaging/benchmark)

## Measure useful capacity

- **Live streams.** Schedule writes independently of completions. Record
  when each write was due, when it started, when it committed or returned
  a receipt, and when each expected reader finished its check. Count work
  that the generator could not start on time. A producer that waits for
  each response before scheduling its next write hides demand during stalls.
  For a real two-host run, report clock error for one-way delay or use a
  round trip on one clock and label what it measures. [wrk2 latency method](https://github.com/giltene/wrk2#user-content-a-note-about-wrk2s-latency-measurement-technique)
- **Capacity.** Plot offered rate against committed rate, verified delivery
  rate and p95/p99 latency. Report per-reader lag and time for the last
  matching reader to finish each message. The sustainable rate is the
  highest tested rate that meets the scenario's latency and delivery limits
  with no steadily growing backlog. Show what degrades beyond it and how
  quickly the system recovers. A reader overtaken by retention should report
  a gap. UDP loss belongs beside the latency numbers for packets that arrive.
  [Amazon on useful throughput under overload](https://aws.amazon.com/builders-library/using-load-shedding-to-avoid-overload/) ·
  [Aeron's message-rate and tail-latency benchmarks](https://github.com/aeron-io/benchmarks/blob/master/README.md)
- **User costs.** Report verified messages and payload bytes per second.
  Track bytes retained, history lost during a pause, catch-up time, CPU
  per unit of work, idle CPU and wakeups, and memory by process. For many
  streams, track connections, threads, and handles. Distinguish mapped pool
  pages from private memory where the OS reports them. Measure actual power
  only on hardware with a suitable measurement method.
- **Attribution.** Use the complete workflow to find a problem. Then measure
  the resource that limits it, such as a pool lock, memory copies, runtime
  pauses, socket queues, disk flushes or notification waits. Use focused
  profiles to explain the result and rerun the full workflow to verify a fix.
  [Brendan Gregg's utilization, saturation and errors method](https://www.brendangregg.com/usemethod.html)

## Spend measurement time where it matters

1. Keep a small recurring set with checked delivery, local wakeup, one
   network stream and representative bindings. Run correctness checks in
   ordinary CI. Use a stable performance host for regression decisions.
2. Run a broader release set on representative native hosts. Sweep the
   rate for the common JSON workload, then spot-check longer text and
   native bytes near the limits that matter. Exercise each supported path
   with a representative workload and record evidence gaps by target.
   Keep VM and emulation results explicitly labeled.
3. Cross factors when they can change the same bottleneck. Writer count
   and pool count change lock contention. Reader count and tag selectivity
   change wakeup and scan work. Payload size and storage format change
   copying and retention. Transport and connection reuse change network
   overhead. Screen broadly with a few levels. If a pair matters, run
   all four combinations of its two levels before attributing the effect.
   Add more levels around sharp changes. [NIST on screening and interactions](https://itl.nist.gov/div898/handbook/pri/section3/pri3345.htm)
4. For patch claims, fix fixtures and artifacts, verify the generator keeps
   up, warm both builds, and interleave repeated trials. Publish variation
   and sample counts with percentiles. Calibrate warning thresholds to
   measured noise and user impact. A correctness failure stands on its own.

## Keep one record of the evidence

Use the [existing catalog](catalog.json) and [archive workflow](README.md#reuse-a-result).
A result needs an executable workload, source revision and artifact identity,
settings, host and runtime details, and raw results. Record both the load the
driver intended and the work it verified. For a coverage summary use four
plain statuses: measured on the target, diagnostic only, missing, or unsupported.
State which artifact a result covers. Reuse a valid baseline and add only the
missing samples. Keep public documentation to representative capacity and
latency curves with links to the full report.

## First measurement

Run the one/four writer by one/four reader local sweep on small JSON with
independent processes and the same total offered write rate. Include released
1.3.0 and the current plaintext build. Find the rate where lag or delivery changes, then
repeat the revealing case with the writers split across pools and a quiet
follower beside them. This tells us whether to work on the shared pool lock,
reader wakeups, or a resource that all pools share. Use those same named jobs
for the native platform checks, then add HTTPS and UDP as separate runs with
their own delivery checks.

## Release scenarios and targets

Brandon approved the agent team, CI log catch-up, image handoff and fan-in
targets on November 28. The device hub replaces the earlier sensor hub
scenario. Compare each scenario with the same work on 1.3.0. Use the device
hub results to show where a small deployment can keep up and where it starts
to fall behind.

On December 1, 2026, Brandon said, “Performance is a guide for 2.0, not a
gate.” Record the cause of each miss. Make small, safe fixes and record
remaining misses in the release notes with their size and who they affect.
Bring Brandon a miss that someone would notice in ordinary use, or a
common path that takes more than twice as long when the fix is substantial.

| Scenario | Workload and hosts | 1.3.0 comparison | Target | If 2.0 falls short |
| --- | --- | --- | --- | --- |
| Agent team | One writer sends five 16 KiB prompts or diffs per second to sixteen readers on Mac, Debian ARM64 with and without limits, and Windows. Exercise local follow, HTTPS and MCP. | Run the same local and HTTPS follow workload. Report MCP separately where 1.3 uses different delivery semantics. | Deliver every committed message on reliable paths. Keep p99 to the last reader within 100 ms and the CPU use of sixteen quiet readers within 1% of one core. | Brandon decides whether to optimize reader coordination, document the reader limit, or revise the target. |
| Device hub | Four writers send bursts of eight 16-byte IMU readings at 400 or 1,000 samples per second per writer on Mac, Debian ARM64 with and without limits, and Windows. | Feed the same native byte fields individually through the 1.3 binary path, with the same arrival schedule and readback. | Check every committed reading. Report delivery latency, CPU use, queue rejections and any gaps readers observe. Treat the offered rates as workload examples. | If the hub struggles, show where and under what load. Use the result to fix a concrete bottleneck or document the operating limit. |
| CI log catch-up | A CLI pipe reads 10,000 retained 16 KiB JSON logs and checks the next live message on Mac, Debian ARM64 with and without limits, and Windows. Run locally and over HTTPS. | Seed the same log and check the same sequence, data and next live message in 1.3. | Drain the history within two seconds. Report CLI startup separately. | Brandon decides whether to optimize the affected read path, document its catch-up limit, or revise the target. |
| Plain feed and read loops | Run the documented Rust, C, synchronous and async Python, Node, Go and CLI loops with small JSON and 16 KiB text. Read retained history and feed then read each message. Check every message on Mac hardware and the Debian ARM64 VM. Include the native Windows ARM64 VM in the final candidate check. | Alternate optimized 2.0 and 1.3.0 builds on each host, use the same verifier for both builds, and report throughput medians and ranges. Use synchronous 1.3 Python as a reference for 2.0 asyncio, which has no 1.3 equivalent. | Use the 1.3.0 rate as a guide for each comparable loop. The December 1 Node approval covered the [single-read measurements](language-boundary-results/node-views/README.md#ready-local-reads-after-the-fix). | Record each gap by host, language, fixture and operation. Fix small, safe misses and include the remaining differences in the release notes. |
| Image handoff | Two processes send and verify images at thirty 192 KiB images per second and then at five 769 KiB images per second on Mac, Debian ARM64 with and without limits, and Windows. | Pass the same image bytes through the 1.3 binary path on the same schedule. | Deliver every committed image within 100 ms at p99. Report retention and memory. | Brandon decides whether to optimize byte conversion, document a payload limit, or revise the target. |
| Fan-in | Four writers offer 250 small JSON messages per second each to one pool, with one and four readers on Mac, Debian ARM64 with and without limits, and Windows. | Use the same four writers, rates, and reader counts in 1.3. | Deliver every committed message within 10 ms at p99 at 1,000 total writes per second. Increase the rate and report where readers fall behind. | Brandon decides whether to optimize writer contention, document a rate limit, or revise the target. |

Label Windows runs with the artifact architecture and whether the VM
emulates it. Report missed targets with the measured difference, the
affected workload and the proposed response. Use matched durability,
arrival schedules and consumer checks where the transports support them.

The device hub measures single-message writes and reads before the cutover.
After batch support lands, repeat with batched writes and reads on the final
candidate. Count readings as well as messages and report the device's time
to fill a batch separately from the hub's delivery latency.

The [live matrix](README.md#run-the-live-workload-matrix) has runnable
[fan-in](../../scripts/performance/fan-in.json),
[agent-team](../../scripts/performance/agent-team.json) and
[256 KiB image sweep](../../scripts/performance/image-handoff.json) profiles.
For the image handoff scenario, run the
[192 KiB workload](../../scripts/performance/image-handoff-small.json) and
the [769 KiB workload](../../scripts/performance/image-handoff-large.json).
The
[CI log catch-up profile](../../scripts/performance/ci-log-catch-up.json) runs in the
[retained-history harness](retained-reads.md).
The [plain-loop comparison](plain-loops.md) gives runnable commands and
results for the ordinary binding and command-line loops.
See the [coverage table](local-load.md#release-scenario-coverage) for
platform and scenario results, including the short native x64 checks.
