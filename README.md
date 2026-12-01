# Plasmite

[![CI](https://github.com/sandover/plasmite/actions/workflows/ci.yml/badge.svg)](https://github.com/sandover/plasmite/actions/workflows/ci.yml)
[![Homebrew Tap](https://img.shields.io/badge/Homebrew-Tap-2EA44F?logo=homebrew&logoColor=white)](https://github.com/sandover/homebrew-tap)
[![crates.io](https://img.shields.io/crates/v/plasmite?logo=rust)](https://crates.io/crates/plasmite)
[![PyPI](https://img.shields.io/pypi/v/plasmite?logo=pypi)](https://pypi.org/project/plasmite/)
[![npm](https://img.shields.io/npm/v/plasmite?logo=npm)](https://www.npmjs.com/package/plasmite)
[![Go Reference](https://pkg.go.dev/badge/github.com/sandover/plasmite/bindings/go/v2.svg)](https://pkg.go.dev/github.com/sandover/plasmite/bindings/go/v2)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Easy interprocess communication for programs, people, and agents.**

Plasmite connects programs, agents and devices through *pools*. A pool is a named ring buffer of numbered JSON messages stored in a file on disk, and any number of processes can write to it and read from it at once. Pools outlive their readers and writers, so they are an ideal message channel for AI agents. A server lets you span machines with HTTPS, UDP, or MCP access; for local IPC, no server is needed.

**Plasmite principles**

- Programs and agents come and go, so **message channels should outlast them**.
- Machines crash, so **channels should live on disk**.
- Disks are finite, so **channels should have a bounded size**.
- Brokers bring complexity and ceremony, so **local messaging shouldn't require one**.
- People need to see what's happening, so **messages should be plain JSON**.
- Schemas are great, but **schemas should be optional**.

![Four live pools in the Plasmite browser map, with message previews](docs/images/ui/pool-map.gif)

## Coordinate a team of agents

A pool, as an ordered stream of messages, is a natural medium for AI agent coordination. It's high-performance (100k+ messages/s), low-overhead (0.1% of a core to wait), inspectable by humans, and at bottom it's just an mmap'ed text file. Scripts, CI jobs and other programs can all post to the same pool, and pools are watchable from a terminal or a browser.

### Setup

To set Plasmite up for your project, tell your agent:

> Set up Plasmite for this project using https://github.com/sandover/plasmite/blob/main/docs/setup-with-an-agent.md

Or register the MCP server in your harness yourself. (`uvx` runs plasmite without an install.)

```bash
uvx plasmite pool create project
claude mcp add --transport stdio plasmite -- uvx plasmite mcp
codex mcp add plasmite -- uvx plasmite mcp
```

### Usage

Tell your agent something like:

```markdown
Coordinate through the plasmite pool `project`. Put your role in `data.from` when posting.
Fetch recent messages before you start. When you finish a task, post a `handoff` with a one-line summary.
Between steps, check for messages tagged `instruction`.
```

You can watch the action in a terminal:

```console
$ uvx plasmite follow project
12:16:02  #1  claude-code  task  {"from":"lead","text":"Fix the login redirect. auth takes the code, tests takes the tests."}
12:31:47  #2  claude-code  handoff  {"from":"auth","text":"Redirect fixed on branch fix-login"}
12:40:15  #3  claude-code  handoff  {"from":"tests","text":"Login tests pass on fix-login"}
```

[Plasmite for agents](docs/agents.md) covers handoffs, asking and waiting for an answer, and more patterns.

## Connect sensors and small devices

Devices can join pools in two ways.

### Send without Plasmite on the device

A microcontroller or sensor can send readings without Plasmite installed. Send a UDP datagram, or a frame over a USB serial line or UART, to a Plasmite host, which stores it as a message.

```bash
pls pool create sensors
pls serve --udp                                                        # terminal 1: UDP port 9701 and authenticated HTTPS port 9743
printf 'sensors\0{"data":{"temp_c":21.4}}' | nc -u -w1 127.0.0.1 9701   # terminal 2: what a device sends
pls follow sensors --since oldest                                      # prints a line like 12:30:55  #1  {"temp_c":21.4}, then waits
```

UDP has no authentication and can drop datagrams, so use it on a trusted network. Serial devices connect through `pls bridge`. The [wire protocol](spec/udp/v2/SPEC.md) specifies both formats for writing a device-side sender.

### Run Plasmite on the device

A Linux board can run Plasmite and keep its own pools. Readings then survive program restarts and network outages, and programs on the board share them without a network. Linux ARM64 has native packages. Raspberry Pi hardware support and the 32-bit ARMv7 build remain in preview. [Raspberry Pi setup](docs/record/distribution.md#raspberry-pi-and-linux-armv7)

The [cookbook](docs/cookbook.md#collect-sensor-readings-over-udp) has recipes for sensors, serial links and running a collector at boot.

## Using pools

Each pool is a plaintext file, `~/.plasmite/pools/NAME.plasmite` by default, with size fixed at creation time. Writers append under a file lock, overwriting the oldest messages when the pool is full. Readers don't mutate the pool at all. Readers get awakened by the OS, so idle readers cost almost nothing.

Messages have these fields:

- `seq` (position, counting up from 1)
- `time` (when the pool wrote the message)
- `meta` (optional text tags, plus provenance)
- `data` (JSON payload)

There are 3 basic verbs:

- `feed` adds a message and returns its sequence number and time;
- `fetch` reads what the pool already holds, then stops;
- `follow` waits for new messages, like `tail -f`.

```bash
pls pool create channel
pls follow channel                              # terminal 1: waits
pls feed channel '{"msg":"hello world"}'        # terminal 2: terminal 1 prints it
pls fetch channel --last 1                      # later: still there
```

(`pls` is short for `plasmite`.)

The APIs and the CLI all use the same verbs. Python:

```python
import plasmite

with plasmite.open("jobs", create=True) as pool:
    with pool.follow(tags=["ci"]) as live:
        pool.feed({"task": "build", "status": "done"}, tags=["ci"])
        print(next(live).data)  # {'task': 'build', 'status': 'done'}
```

Node:

```js
import { openPool } from "plasmite";

const pool = await openPool("jobs", { create: true });
const live = await pool.follow({ tags: ["ci"] });
await pool.feed({ task: "build", status: "done" }, { tags: ["ci"] });
console.log((await live.next()).value.data);  // { task: 'build', status: 'done' }
await live.return();
pool.close();
```

Rust, Go and C use the same names in their own style. Python also has an asyncio API. [Library guides](#learn-more)

The libraries expose binary fields as native bytes. In JSON, those fields use Base64 and carry a type marker in `meta.types`.

To share a pool, replace `pools.example.net` with the hostname readers will use. Use the same HTTPS address on both machines. [Serving guide](docs/record/serving.md)

- On the server, run `pls pool create channel`, then `pls serve https://pools.example.net:9743`.
- In another server terminal, run `pls access invite laptop` and share the key privately.
- On the reader's machine, run `pls access connect https://pools.example.net:9743` and paste the key at the prompt.
- Run `pls follow https://pools.example.net:9743/channel` to wait for messages.

The pool file is plain text, so you can inspect it with `grep` or `jq`. Use `pls fetch a` for the retained messages in sequence order. To forward new messages as they arrive, run `pls follow a | pls feed b --create`. To copy retained history into a fresh pool, see the [replay recipe](docs/cookbook.md#save-history-to-a-file-and-replay-it).

## Guarantees and limits

- **Order.** The pool assigns each message a sequence number. Local and HTTPS readers see messages in that order. UDP readers see datagrams in arrival order.
- **Retention gaps.** A local or HTTPS read reports when the pool overwrites unread messages. It gives the first missing sequence and where to continue. UDP can lose datagrams silently.
- **Committed writes.** A successful local or HTTPS feed returns once the message is in the pool. Choose flush durability to wait for the storage flush before the receipt. A UDP send only confirms that the operating system accepted the datagram.
- **Stable for 2.x.** The file format, wire protocols and APIs follow semantic versioning, and a [written specification](spec/v2/SPEC.md) defines them. Crash and damaged-file tests cover the format on macOS, Linux and Windows. Two independent readers, written from the spec alone, read the same pools Plasmite does.

Plasmite suits recent, shared history: coordination, telemetry, logs, handoffs. Plasmite is *not* intended for:

- **Keeping everything forever:** a pool has a fixed size. Copy the messages you need to keep into a database or file.
- **Exactly-once work queues:** readers don't acknowledge or claim messages. Each reader keeps its own position.
- **Large files:** a message can hold up to 256 MiB, but big media belongs in files, with a pool message pointing to it.
- **Brokers across data centers:** Plasmite serves pools from one host. It doesn't replicate or partition them.

## Performance

Measured on an Apple M5 Mac:

- **Reading history:** Rust and C read retained messages at over a million a second.
- **Handoffs:** feeding a small message and reading it back runs at over 100,000 a second in Rust, C, Python and Go, and about 50,000 in Node.
- **Delivery:** at 250 messages a second, a message reached a waiting reader in 0.13 ms at p95.
- **Waiting:** a reader waiting on a quiet pool uses under 0.1% of one CPU core.

The [performance reports](docs/performance/README.md) cover Linux and Windows, HTTPS, UDP and MCP.

## Install

```bash
brew install sandover/tap/plasmite     # macOS and x86_64 Linux: CLI and C SDK
uv tool install plasmite               # CLI through Python
uv add plasmite                        # Python library
npm install plasmite                   # Node library (Node.js 24 or newer)
cargo add plasmite                     # Rust library
go get github.com/sandover/plasmite/bindings/go/v2@v2.0.0   # Go: needs the matching C SDK
```

Python and Node packages bundle the CLI and native library for macOS, Linux and Windows on x64 and ARM64. GitHub release archives also provide the CLI and C SDK for macOS, Linux x64 and ARM64, and Windows ARM64. [Install matrix](docs/record/distribution.md#install-matrix)

Upgrading from 1.x? See the [2.0 upgrade guide](docs/record/upgrading-2.0.md).

## Learn more

`pls --help` lists every command, and `pls COMMAND --help` lists its options.

- [Plasmite for agents](docs/agents.md): connecting clients, handoff patterns and instructions for `AGENTS.md`.
- [Cookbook](docs/cookbook.md): recipes for CI gates, logs, sensors, replay and more.
- Libraries: [Rust](README-crate.md), [Python](bindings/python/README.md), [Node](bindings/node/README.md), [Go](bindings/go/README.md), [C](include/plasmite.h).
- [Serving guide](docs/record/serving.md): HTTPS, access keys, browsers, MCP, UDP and starting at boot.
- [CLI guide](docs/cli.md): pool references, input and output formats, exit codes.
- [Specification](spec/v2/SPEC.md) and [device wire protocol](spec/udp/v2/SPEC.md): the exact contracts.
- [Performance reports](docs/performance/README.md) and the [changelog](CHANGELOG.md).
- Contributors: see `AGENTS.md` and the [release process](docs/record/releasing.md).

Inspired by Oblong Industries' [Plasma](https://github.com/plasma-hamper/plasma).

## License

MIT. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for vendored code.
