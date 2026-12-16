# Plasmite

[![CI](https://github.com/sandover/plasmite/actions/workflows/ci.yml/badge.svg)](https://github.com/sandover/plasmite/actions/workflows/ci.yml)
[![Homebrew Tap](https://img.shields.io/badge/Homebrew-Tap-2EA44F?logo=homebrew&logoColor=white)](https://github.com/sandover/homebrew-tap)
[![crates.io](https://img.shields.io/crates/v/plasmite?logo=rust)](https://crates.io/crates/plasmite)
[![PyPI](https://img.shields.io/pypi/v/plasmite?logo=pypi)](https://pypi.org/project/plasmite/)
[![npm](https://img.shields.io/npm/v/plasmite?logo=npm)](https://www.npmjs.com/package/plasmite)
[![Go Reference](https://pkg.go.dev/badge/github.com/sandover/plasmite/bindings/go/v2.svg)](https://pkg.go.dev/github.com/sandover/plasmite/bindings/go/v2)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Easy interprocess communication for programs, people, and agents.**

Plasmite connects programs, agents and devices through message channels called *pools*. A pool is a ring buffer of numbered JSON messages stored in a file on disk, and any number of processes can write to it and read from it at once. Pools outlive their readers and writers, so they are an ideal medium for ephemeral participants like AI agents.

The plasmite server provides HTTPS, UDP, and MCP access. But for local message passing, you don't need the server.

**Plasmite principles**

- Programs and agents come and go, so **message channels should outlast them**.
- Machines crash, so **channels should live on disk**.
- Disks are finite, so **channels should have a bounded size**.
- Brokers bring complexity and ceremony, so **local messaging shouldn't require one**.
- People need to see what's happening, so **messages should be plain JSON**.
- Schemas are great, but **schemas should be optional**.

![Four live pools in the Plasmite browser map, with message previews](docs/images/ui/pool-map.gif)

## Coordinate a team of agents

A pool, as an ordered stream of messages, is a natural medium for AI agent coordination. It's high-performance (100k+ messages/s), low-overhead (almost no CPU to wait), inspectable by humans, and at bottom it's just an mmap'ed text file. Scripts, CI jobs and other programs can all post to the same pool, and pools are watchable from a terminal or a browser.

### Setup

To set Plasmite up for your project, tell your agent:

> Set up Plasmite for this project using https://github.com/sandover/plasmite/blob/main/docs/setup-with-an-agent.md

Or register the MCP server in your harness yourself. (`uvx` runs plasmite without an install.)

```bash
uvx plasmite pool create project
claude mcp add --scope local --transport stdio plasmite -- uvx plasmite mcp
codex mcp add plasmite -- uvx plasmite mcp
```

Restart any agent sessions that were open when you registered the server. If a client times out on its first launch, run `uvx plasmite --version` in the same environment to warm its cache, then restart the session.

### Usage

Tell your agent something like:

```markdown
Coordinate through the plasmite pool `project`. Put your role in `data.from` when posting.
Fetch recent messages before you start. When you finish a task, post a `handoff` with a one-line summary.
Between steps, check for messages tagged `instruction`.
```

Watch the action in a terminal with the installed CLI. You can also [start a reader from the package cache](docs/record/distribution.md#run-without-installing).

```console
$ plasmite follow project
12:16:02  #1  instruction  {"from":"lead","text":"Fix the login redirect. auth takes the code, tests takes the tests."}
12:31:47  #2  handoff  {"from":"auth","text":"Redirect fixed on branch fix-login"}
12:40:15  #3  handoff  {"from":"tests","text":"Login tests pass on fix-login"}
```

To watch in a browser, run `uvx plasmite serve`, open the local `/ui` address it prints, and select `project`.

[Plasmite for agents](docs/agents.md) covers handoffs, asking and waiting for an answer, and more patterns.

## Connect sensors and small devices

Devices can join pools in two ways.

### Send without Plasmite on the device

A microcontroller can send readings without Plasmite installed. It sends each reading over Wi-Fi to a machine that runs Plasmite, the pool host, which stores it in a pool. Boards on USB serial work too.

On the pool host:

```bash
pls pool create sensors
pls serve --udp=0.0.0.0:9701     # terminal 1: accept readings from your network
pls follow sensors               # terminal 2: prints a line like 12:30:55  #1  {"temp_c":21.4}
```

On the device, for example an ESP32 running MicroPython:

```python
import socket
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.sendto(b'sensors\0{"data":{"temp_c":21.4}}', ("192.168.1.20", 9701))
```

A datagram holds the pool name, a zero byte, then a JSON object whose `data` becomes the message. UDP has no authentication and can drop datagrams, so use it on a trusted network. [Send readings from a microcontroller](docs/devices.md) walks through Wi-Fi setup, Arduino code, serial links and keeping the pool host running at boot.

### Run Plasmite on the device

A Linux board can run Plasmite and keep its own pools. Readings then survive program restarts and network outages, and programs on the board share them without a network. Linux ARM64 has release archives and native Python and npm packages. Raspberry Pi hardware support and the 32-bit ARMv7 build remain in preview. [Raspberry Pi setup](docs/record/distribution.md#raspberry-pi-and-linux-armv7)

The [cookbook](docs/cookbook.md#collect-sensor-readings-over-udp) has more recipes for sensors, serial links and scripts that start at boot.

## Using pools

Each pool is a plaintext file, `~/.plasmite/pools/NAME.plasmite` by default, with size fixed at creation time. You can read it with `grep` or `jq`. Writers append under a file lock, overwriting the oldest messages when the pool is full. Readers don't mutate the pool at all. Readers get awakened by the OS, so idle readers cost almost nothing.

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
    with pool.follow(tags=["ci"]) as reader:
        pool.feed({"task": "build", "status": "done"}, tags=["ci"])
        print(reader.get().data)  # {'task': 'build', 'status': 'done'}
```

Node:

```js
import { openPool } from "plasmite";

await using pool = await openPool("jobs", { create: true });
await using reader = await pool.follow({ tags: ["ci"] });
await pool.feed({ task: "build", status: "done" }, { tags: ["ci"] });
console.log((await reader.read()).data);  // { task: 'build', status: 'done' }
```

Rust, Go and C use the same names in their own style, and Python also has an asyncio API. Binary fields arrive as native bytes in every library. [API examples](docs/api-examples.md)

To share a pool with another machine, serve it over HTTPS and give the reader a key. [Serving guide](docs/record/serving.md)

- On the server, run `pls pool create channel`, then `pls serve https://pools.example.net:9743`.
- In another server terminal, run `pls access invite laptop` and share the key privately.
- On the reader's machine, run `pls access connect https://pools.example.net:9743` and paste the key at the prompt.
- Run `pls follow https://pools.example.net:9743/channel` to wait for messages.

Commands compose with pipes. `pls follow a | pls feed b --create` forwards new messages from one pool to another, and the [cookbook](docs/cookbook.md) has recipes for replay, logs and sensors.

## Guarantees and limits

- **Order.** The pool assigns each message a sequence number. Local and HTTPS readers see messages in that order. UDP readers see datagrams in arrival order.
- **Retention gaps.** A local or HTTPS read reports when the pool overwrites unread messages. It gives the first missing sequence and where to continue. UDP can lose datagrams silently.
- **Committed writes.** A successful local or HTTPS feed returns once the message is in the pool. With `--durability flush` (`durability="flush"` in the libraries), the receipt also waits for the storage flush. A UDP send only confirms that the operating system accepted the datagram.
- **Stable for 2.x.** The file format, wire protocols and APIs follow semantic versioning, and a [written specification](spec/v2/SPEC.md) defines them. Crash and damaged-file tests cover the format on macOS, Linux and Windows. Two independent readers, written from the spec alone, read the same pools Plasmite does.

Plasmite suits recent, shared history: coordination, telemetry, logs, handoffs. Plasmite is *not* intended for:

- **Keeping everything forever:** a pool has a fixed size. Copy the messages you need to keep into a database or file.
- **Exactly-once work queues:** readers don't acknowledge or claim messages. Each reader keeps its own position.
- **Large files:** a message can hold up to 256 MiB, but big media belongs in files, with a pool message pointing to it.
- **Brokers across data centers:** Plasmite serves pools from one host. It doesn't replicate or partition them.

## Performance

Measured on an Apple M5 Pro Mac:

- **Throughput:** JSON lines piped into `pls feed` reached 915,000 messages a second, and Rust feeding in batches reached 692,000. [Throughput](docs/performance/2.0-vs-1.3.md#throughput)
- **Reading history:** Rust and C read and checked over a million small retained messages a second. [Scorecard](docs/performance/scorecard-2.0.1.md#mac)
- **Handoffs:** feeding a small message and reading it back runs at over 100,000 a second in Rust, C, Python, Go and Node. [Throughput](docs/performance/2.0-vs-1.3.md#throughput)
- **Delivery:** sixteen waiting readers each got a new message in 0.76 ms at the median, against 54 ms in 1.3. [Delivery](docs/performance/2.0-vs-1.3.md#delivery-to-a-waiting-reader)
- **Waiting:** a reader waiting on a quiet pool uses under 0.01% of one CPU core. [Waiting cost](docs/performance/2.0-vs-1.3.md#waiting-cost)

The [comparison with 1.3](docs/performance/2.0-vs-1.3.md) adds Linux, Windows, Wi-Fi and the cases that got slower.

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
