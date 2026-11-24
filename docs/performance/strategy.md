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

Use released Binary 1.3.0 for the upgrade comparison. Compare both 2.0
formats on the same task where both can do it. Use the previous accepted
2.0 build to judge a patch. When a release or transport lacks an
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
| Do the results travel across platforms and runtimes? | Run a short common set on supported targets, then widen when a path changes. Compare OS effects within comparable hardware where possible. Label OS, CPU architecture, filesystem, build, runtime and execution mode. Include same-language and representative mixed-language pairs. | [Distribution](../record/distribution.md) defines support. Mac and Debian ARM64 have matched runs. The Windows watcher evidence uses x64 emulation. Native Windows and Linux x64 need their own capacity evidence. Physical ARM devices need direct measurements before making power or capacity claims. |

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
1.3.0 and both 2.0 formats. Find the rate where lag or delivery changes, then
repeat the revealing case with the writers split across pools and a quiet
follower beside them. This tells us whether to work on the shared pool lock,
reader wakeups, or a resource that all pools share. Use those same named jobs
for the native platform checks, then add HTTPS and UDP as separate runs with
their own delivery checks.

## Proposed scenario targets

These starting targets need approval before they become release criteria.
The 1.3 upgrade comparison stays separate from each scenario's target.

| Scenario | Representative work | Proposed target |
| --- | --- | --- |
| Agent team | One writer sends five 16 KiB prompts or diffs per second to sixteen matching readers. Exercise local follow, HTTPS, and MCP with equivalent consumer work where each path supports it. | No missing committed messages on reliable paths. P99 to the last reader stays within 100 ms. On a named host, sixteen quiet readers together use at most 1% of one core. |
| Sensor hub | Four producers each send 25 small JSON readings per second to one reader on a physical Raspberry Pi, using explicit flush to the card. | No missing committed readings. P99 to the reader stays within 100 ms. Size the pool for at least 60 seconds of retained history. |
| CI log catch-up | A running CLI pipe reads 10,000 retained JSON log records carrying 16 KiB each and checks every record. | Drain the history in two seconds. Report command startup separately. |
| Image handoff | Two processes send and verify exact image bytes, first at thirty 192 KiB images per second, then at five 769 KiB images per second. | P99 stays within 100 ms with no missing committed images. Include retention and memory with throughput and latency. |
| Fan-in | Four processes each offer 250 small JSON writes per second to one pool, with one and four independent readers. Extend the rate until queues or lag grow. | At 1,000 total writes per second, deliver every committed message with local P99 within 10 ms. Report the rate where each topology starts to fall behind. |

The first [live matrix](README.md#run-the-live-workload-matrix) uses four
checked-in profiles. [Fan-in](../../scripts/performance/fan-in.json) covers
small JSON. [Agent team](../../scripts/performance/agent-team.json) covers
16 KiB text. [Small binary](../../scripts/performance/small-binary.json)
and [image handoff](../../scripts/performance/image-handoff.json) cover
256-byte and 256 KiB payloads. The [retained-history harness](retained-reads.md)
covers log catch-up. Use these profiles to measure delivery while the
targets remain proposals.
