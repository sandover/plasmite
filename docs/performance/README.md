# Plasmite performance

- [Read the 2.0.1 release scorecard](scorecard-2.0.1.md) for measured results on the Mac, Debian and Windows.
- [Compare 2.0.1 with 1.3.0](2.0-vs-1.3.md) to see what got faster, where it got slower and what the tests cover.
- [Run the release scorecard](scorecard.md) to compare two builds on the same host.
- [Read the benchmark rules and restore samples](benchmarking.md) using the [evidence catalog](catalog.json).

## 2.0.1 results

| Workload | Checked result |
| --- | --- |
| Pipe JSON into a pool | One CLI producer and reader sustained 915,000 messages per second on the Apple M5 Pro Mac, up from 65,000. [Throughput](2.0-vs-1.3.md#throughput) |
| Deliver to a team | Sixteen local readers received each message in 0.76 ms at the median on the Mac and 3.0 ms in the Windows ARM64 VM, down from 54 ms and 44 ms. [Delivery](2.0-vs-1.3.md#delivery-to-a-waiting-reader) |
| Catch up on logs | The Debian ARM64 VM with Plasmite capped at a quarter of one CPU checked 10,000 retained 16 KiB records over HTTPS in 1.89 s, down from 9.01 s. [Capped Debian results](2.0-vs-1.3.md#on-a-small-slow-machine) |
| Serve many live readers | In one matched round per host at 20 writes/s, 2.0.1 delivered all 100 writes to 1,024 HTTPS readers on the Mac and Debian ARM64 VM. The 1.3.0 servers admitted 64 streams. [Many HTTPS readers](scorecard-2.0.1-follow-up.md#many-https-readers) |

[Investigations](benchmarking.md#focused-measurements)
