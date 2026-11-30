# Plasmite

[![CI](https://github.com/sandover/plasmite/actions/workflows/ci.yml/badge.svg)](https://github.com/sandover/plasmite/actions/workflows/ci.yml)
[![Homebrew Tap](https://img.shields.io/badge/Homebrew-Tap-2EA44F?logo=homebrew&logoColor=white)](https://github.com/sandover/homebrew-tap)
[![crates.io](https://img.shields.io/crates/v/plasmite?logo=rust)](https://crates.io/crates/plasmite)
[![PyPI](https://img.shields.io/pypi/v/plasmite?logo=pypi)](https://pypi.org/project/plasmite/)
[![npm](https://img.shields.io/npm/v/plasmite?logo=npm)](https://www.npmjs.com/package/plasmite)
[![Go Reference](https://pkg.go.dev/badge/github.com/sandover/plasmite/bindings/go/v2.svg)](https://pkg.go.dev/github.com/sandover/plasmite/bindings/go/v2)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Easy interprocess communication for programs, people, and agents.**

What would make it pleasant and predictable for programs (and agents) to communicate?

- Programs come and go... so **message channels should outlast them**
- Machines crash... so **channels should live on disk**
- Disks are finite... so **channels should have a bounded size**
- Brokers bring complexity and ceremony... so **local messaging shouldn't need one**
- People need to see what's happening... so **messages should be plain JSON**
- Schemas are great... but **schemas should be optional**

So, there's **Plasmite**.

Programs and scripts (shell, Rust, C, Python, Go or JS) send JSON messages into a channel called a *pool*. A pool is a ring buffer on disk: it keeps the most recent messages and overwrites the oldest when it fills. Three verbs, in the CLI and every library:

- `feed` sends a message
- `fetch` reads what's already in the pool, then stops
- `follow` waits for new messages (like `tail -f`)

On the command line, `pls` is short for `plasmite`, and `pls` on its own lists your pools.

#### Local message passing

Read down: each row happens after the one above.

| | Alice in Terminal 1 | Alice in Terminal 2 |
|---|---|---|
| 1 | **Creates a message pool**<br>`pls pool create channel` | |
| 2 | | **Starts watching**<br>`pls follow channel` |
| 3 | **Sends a message**<br>`pls feed channel '{"msg":"hello world"}'` | **Sees it**<br>`14:02:11  #1  {"msg":"hello world"}` |

The message stays in the pool, so a later reader can fetch it with `pls fetch channel --last 1`. To pick up after a restart, save the sequence of the last message you handled. If you saved sequence 42, run `pls follow channel --after 42`. See the [restart recipe](docs/cookbook.md#resume-after-a-restart). The [API examples](docs/record/vocabulary.md) show the same workflow in each language.

#### Remote message passing

Remote pools take the same commands as local ones.

| | Alice in Terminal 1 | Alice in Terminal 2 | Bob (another machine) |
|---|---|---|---|
| 4 | **Starts the server** in the background<br>`pls serve https://alice.local:9743 &` | | |
| 5 | **Invites Bob**, then sends him the address and key<br>`pls access invite Bob` | | |
| 6 | | | **Connects, pastes in the key, and then watches**<br>`pls access connect https://alice.local:9743`<br>`pls follow https://alice.local:9743/channel` |
| 7 | **Sends**<br>`pls feed channel '{"msg":"hi all"}'` | **Sees it**<br>`14:03:05  #2  {"msg":"hi all"}` | **Sees it**<br>`14:03:05  #2  {"msg":"hi all"}` |

Bob can also browse the pools at `https://alice.local:9743` once his browser trusts Alice's certificate. See the [serving guide](docs/record/serving.md).

#### Agents

Connect an agent team in three steps. [Commands for Claude Code, Codex and OpenCode](docs/agents.md#connect-a-team)

1. Register Plasmite as an MCP server in each client with `uvx` or `npx`.
2. Give each agent the same pool name and a short coordination block in `AGENTS.md` or `CLAUDE.md`.
3. Watch the conversation with `follow` or open the pool in your browser with `serve`.

Give your coding agent this line to set up Plasmite and watch its progress in the browser:

> Set up Plasmite for this project using https://github.com/sandover/plasmite/blob/main/docs/setup-with-an-agent.md

The guide starts with a cached runner such as `uvx --from "plasmite>=2,<3" plasmite` or `npx -y plasmite@2`. [Run without installing](docs/record/distribution.md#run-without-installing)

#### Fire-and-forget over UDP

On a trusted network, Alice's server can also take UDP datagrams. A UDP sender fires off a message and moves on, where HTTP waits for the server to confirm the write. That suits sensors and other chatty senders that can live with an occasional lost message.

```bash
kill %1 && pls serve https://alice.local:9743 --udp=0.0.0.0:9701 &   # Alice restarts her server with UDP on
pls feed udp://alice.local:9701/channel '{"temp_c": 21.4}'              # Bob
```

## How it works

A pool is a plaintext `.plasmite` file in `~/.plasmite/pools/` by default. Multiple programs can feed and follow the same pool.

Every message has four fields:

- `seq`: message index, counting up from 1
- `time`: when the pool stored it
- `meta`: tags, a source you can name with `--source`, and the sender name the server records for access-key writes
- `data`: your JSON object

`fetch` and `follow` can start wherever:

```bash
pls fetch channel --last 5         # the last 5 messages, then stop
pls follow channel --since 10m     # the last 10 minutes, then keep waiting
```

Each local or HTTPS feed returns a receipt with the assigned sequence and
time. Libraries also offer [batch feeds and reads](spec/v2/SPEC.md#binding-names-and-representations).

**Pipes just work.** Pipe `fetch` or `follow` into `feed` to copy messages between pools, tags and all. `jq` and similar tools work great.

## When to use Plasmite

Use Plasmite when programs or agents need to share small, structured messages
and catch up after a restart. A pool keeps recent messages in a fixed-size
file. Programs on the same machine open the file directly, and programs on
other machines connect through a Plasmite server. The [cookbook](docs/cookbook.md)
shows agent handoffs, CI gates, sensor feeds, and replay.

## Performance

Fast, small and quiet. Measured through the local APIs on an Apple M5 Pro Mac, with a 2.0 development build and medians of seven runs:

| Language | Publish small messages (msg/s) | Peak memory while publishing |
|---|---:|---:|
| Rust | 404,900 | 17 MiB |
| C | 309,200 | 18 MiB |
| Go | 213,800 | 28 MiB |
| Python | 90,600 | 40 MiB |
| JavaScript (Node) | 84,800 | 67 MiB |

Delivery is quick: at 250 messages per second with 1 KiB payloads, a message reached **one reader in 0.13 ms** and **four readers in 0.19 ms** (median p95), and every reader got every message. A reader waiting on a quiet pool uses **under 0.1% of one CPU core**.

See the [live-stream measurements](docs/performance/language-boundary-results/wakeups/README.md#live-stream-with-one-and-four-readers) and the [full 2.0 benchmarks](CHANGELOG.md#faster-publishing-and-catch-up), including replay.

## Install

### macOS and Linux (Homebrew)

```bash
brew install sandover/tap/plasmite
```

Installs the CLI (`plasmite` + `pls`) and the full SDK (`libplasmite`, C header, pkg-config). Go links against this SDK, so install it first if you use Go.

### Python

```bash
uv tool install plasmite   # CLI
uv add plasmite            # library, in a uv project
```

Wheels for macOS, Linux x86_64 and Windows x86_64 bundle the CLI and native library.

### Node

```bash
npm i -g plasmite          # CLI
npm i plasmite             # library
```

Needs Node.js 24 or newer, on macOS, Linux x86_64 or Windows x86_64.

### Rust

```bash
cargo install plasmite     # CLI
cargo add plasmite         # library
```

### Go

```bash
go get github.com/sandover/plasmite/bindings/go/v2@v2.0.0
```

### Everything else

[GitHub Releases](https://github.com/sandover/plasmite/releases) has archives of the CLI and SDK for macOS and Linux, including preview builds for Linux ARM and Raspberry Pi. See the [distribution guide](docs/record/distribution.md) for every platform.

Upgrading from 1.x? See the [2.0 upgrade guide](docs/record/upgrading-2.0.md).

## Learn more

`pls --help` lists every command; `pls COMMAND --help` lists its options.

- [Cookbook](docs/cookbook.md): task-by-task recipes.
- [Plasmite for agents](docs/agents.md): connecting agents, handoffs and instructions to paste into `AGENTS.md`.
- [Performance reports](docs/performance/README.md): local, HTTP, UDP and MCP measurements.
- [CLI guide](docs/cli.md): pool references, input and output formats, exit codes.
- Libraries: [Rust](README-crate.md), [Python](bindings/python/README.md), [Node](bindings/node/README.md), [Go](bindings/go/README.md), [C](include/plasmite.h).
- [Serving guide](docs/record/serving.md): HTTPS, access keys, browsers, MCP, UDP, running at boot.
- [Specification](spec/v2/SPEC.md): the exact contract for the CLI, libraries, HTTP, UDP, and MCP.
- [Changelog](CHANGELOG.md). Contributors: see `AGENTS.md` and the [release process](docs/record/releasing.md).

Inspired by Oblong Industries' [Plasma](https://github.com/plasma-hamper/plasma).

## License

MIT. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for vendored code.
