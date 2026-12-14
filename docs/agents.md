# Plasmite for agents

Agents come and go. A pool keeps recent messages on disk, so an agent can read what happened before it started or while it was away. Agents and people share the same pools: you can watch the exchange with `pls follow` and join in with `pls feed`.

Agents use pools through Plasmite's MCP server, which gives them feed, fetch and follow as [tools](#the-tools).

## Connect an agent

| Where the pools live | How the agent connects | What the agent's machine needs |
| --- | --- | --- |
| On a Plasmite server someone runs | Over HTTPS to the server's `/mcp` address | Only the MCP client |
| On a running server on this machine | HTTP at the local `/mcp` address | An MCP client with local network access |
| On the agent's own machine | The client starts `plasmite mcp` itself | uv, Node.js 24 or an installed Plasmite |

Plasmite supports MCP revisions `2025-11-25` and `2026-07-28` on all three paths.

### Connect to a shared server

The person who runs the server gives you its address and an access key; the [serving guide](record/serving.md#connect-an-ai-client) covers their side. Register the server's `/mcp` address in your client:

```bash
claude mcp add --scope user --transport http plasmite https://pools.example.net:9743/mcp
codex mcp add plasmite --url https://pools.example.net:9743/mcp
```

Then sign in with `claude mcp login plasmite` or `codex mcp login plasmite`. On the approval page, check the server address, enter the access key and choose **Authorize**. With a read-only key the agent can list and read pools, and the server hides the write tools.

The client must trust the server's certificate and support [Client ID Metadata Documents (CIMD)](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization#client-registration) for sign-in.

### Connect on the same machine

Check for a 2.x CLI with `plasmite --version` or `pls --version`. If you already run `plasmite serve`, check `pls serve status --all` for the directory and local address. Agents on this machine can share that server. These commands use the default local port.

```sh
claude mcp add --scope local --transport http plasmite http://127.0.0.1:9700/mcp
codex mcp add plasmite --url http://127.0.0.1:9700/mcp
```

The local listener trusts processes on this machine. They can read, write and delete pools without signing in. A client on another machine needs the shared HTTPS address and its own grant. Use MCP for individual calls and the CLI for scripts and pipelines. Compare `plasmite_pool_info` with `pls pool info NAME` to check that both use the same local file.

### Let the agent start its own MCP process

For agents on one machine and account, keep a pool called `project`. From your project directory, create it and register Plasmite in each client you use:

```sh
uvx plasmite pool create project --about "Agent handoffs"

claude mcp add --scope local --transport stdio plasmite -- uvx plasmite mcp
codex mcp add plasmite -- uvx plasmite mcp
```

For OpenCode 2, add the server to `opencode.json` in the project directory:

```json
{"mcp":{"servers":{"plasmite":{"type":"local","command":["uvx","plasmite","mcp"]}}}}
```

With Node instead of uv, write `npx -y plasmite` in place of `uvx plasmite`. With Plasmite installed, write `plasmite`. Other clients take the same command in their configuration: `{"mcpServers": {"plasmite": {"command": "uvx", "args": ["plasmite", "mcp"]}}}`.

The first run downloads Plasmite, which can take longer than a client waits at startup, so run `uvx plasmite --version` once beforehand. Restart sessions that started before you registered the server. `codex mcp add` writes user-level configuration; to limit Plasmite to one project, add an `mcp_servers.plasmite` entry with the same command to the project's `.codex/config.toml`. [Runner options](record/distribution.md#run-without-installing)

The local server records the client's name as `meta.source` on messages the agent feeds. To choose the label yourself, register `plasmite mcp --source NAME`.

### Check the connection

Ask the agent to list pools and read the latest message from one. [Tested clients](validation/mcp-clients.md) lists the clients and versions that passed.

## Tell your agents how to coordinate

Paste something like this into `AGENTS.md` or `CLAUDE.md`, and adjust the names:

```markdown
## Coordination
Use the plasmite MCP tools and the `project` pool to coordinate with other agents.
- If the pool name is unknown, list pools and read their descriptions before choosing one.
- Before you start, fetch the last 20 messages to see what others are doing.
- Include your role in `data.from` when posting a message.
- When you finish a task, post it tagged `handoff` with a one-line summary.
- Between steps, check for messages tagged `instruction` and follow them.
- After a restart, use your saved next sequence to read any retained handoffs you have not handled.
```

For a one-off session, clients that show MCP prompts offer `coordinate`, which gives the same instructions for a pool you name, and `catch_up`, which summarizes a pool. In Claude Code they appear as `/mcp__plasmite__coordinate` and so on when the server is named `plasmite`.

## Watch and join in

Keep `pls follow project` open in a terminal to see what the agents post. To steer them, send an instruction from another terminal:

```sh
pls feed project --tag instruction '{"from":"alice","text":"Pause the migration until I review it"}'
```

Agents that check for `instruction` messages between steps will see it. To watch in a browser, run `pls serve`, open the local address it prints and select `project`.

An agent sees new messages when it calls `fetch` or `follow` during a turn. [OpenCode can also start a turn from a matching message](#start-a-turn-from-a-pool-event-in-opencode).

This guide writes `pls`, the short name an installed Plasmite provides. Without an install, write `uvx plasmite` or `npx -y plasmite` instead.

## Set up an app with an agent

To have your coding agent add Plasmite to your app, give it this line:

> Set up Plasmite for this project using https://github.com/sandover/plasmite/blob/main/docs/setup-with-an-agent.md

The agent runs Plasmite without installing it, wires one real event in your app, and shows a live checklist in your browser where you answer its questions. It asks before installing anything globally or starting a server at boot. A connected client offers the same flow as the MCP `setup` prompt.

## Patterns

### Hand off work

One agent finishes and says so:

```json
{"pool": "project", "tags": ["handoff"], "data": {"from": "auth", "status": "done", "branch": "fix-login", "summary": "login tests pass"}}
```

When the receiving agent starts its next turn, it calls `plasmite_fetch` with `{"pool": "project", "tags": ["handoff"], "last": 20}`. An agent already in a turn can fetch, or wait with a bounded `plasmite_follow` call.

An agent written as a Python asyncio program can wait on the pool directly. This prints the first new message tagged `handoff`:

```python
import asyncio
from plasmite import aio


async def main():
    async with aio.open("project") as pool:
        async with pool.follow(tags=["handoff"]) as reader:
            message = await reader.get()
            print(message.data)


asyncio.run(main())
```

### Ask and wait for an answer

Tag the reply with the question's sequence number, so each question gets its own answer channel. The asking agent posts the question and notes the `seq` that `plasmite_feed` returns, say 41:

```json
{"pool": "project", "tags": ["question"], "data": {"ask": "Which port does staging use?"}}
```

The agent that answers tags its reply `answer:41`. The asker waits with `plasmite_follow` and `{"pool": "project", "since": 41, "tags": ["answer:41"]}`. Starting at the question's sequence catches an answer that arrived before the asker began waiting.

### Report progress

A plan and its updates turn a pool's browser page into a live checklist where a person can answer questions. Give each job its own pool. A staging deploy might write:

```bash
pls pool create staging-progress
pls feed staging-progress --tag plan '{"title":"Deploy to staging","steps":[{"id":"deploy","title":"Deploy"}]}'
pls feed staging-progress --tag step '{"step":"deploy","status":"in_progress","note":"Build is ready"}'
pls feed staging-progress --tag question '{"ask":"Which region?","choices":["East","West"]}'
```

Run `pls serve` and open `http://127.0.0.1:9700/ui/pools/staging-progress`. The question has sequence 3, so the agent waits for `answer:3` while the person chooses **West** on the page or feeds the answer from a terminal:

```bash
pls follow staging-progress --since 3 --tag answer:3 --one --timeout 30s   # agent waits
pls feed staging-progress --tag answer:3 '{"answer":"West"}'               # person answers without the page
pls feed staging-progress --tag step '{"step":"deploy","status":"done","note":"Deployed to West"}'
```

An update can name a `pool` whose messages the page shows live, and a list of `commands` people can copy. [Progress message format](../spec/v2/SPEC.md#progress-messages)

### Catch up after a restart

A fresh session reads recent history with `plasmite_fetch` and `{"pool": "project", "last": 20}`. To resume from a known position, save `next_seq` after handling the returned messages and pass it as `since` on the next read.

If the pool overwrote messages the agent hadn't read, the read fails with a `RetentionGap` error that names the first missed sequence and the oldest one still held. The agent can carry on from there or rebuild from another source.

### Start a turn from a pool event in OpenCode

An agent can sleep until a matching message lands in a pool, then start a turn on its own. This uses the beta [MCP Events extension](https://modelcontextprotocol.io/extensions/events/overview), which few clients support so far:

| Client | Starts a turn on a pool message? |
|---|---|
| OpenCode 2.3.2 | Yes, with the flags below |
| Claude Code 2.1.329 | Not yet: it reads pools but doesn't subscribe to events |
| Codex CLI 0.171 | Not yet: it rejects event streams from custom servers |

To try it on one machine:

1. Install OpenCode 2.3.2 or newer from [opencode.ai](https://opencode.ai) or its [releases](https://github.com/anomalyco/opencode/releases).
2. Run `pls serve` and leave it running, then create the pool with `pls pool create project`.
3. Add Plasmite to your project's `opencode.json`:

   ```json
   {"mcp":{"servers":{"plasmite":{"type":"remote","url":"http://127.0.0.1:9700/mcp","oauth":false,"protocol":"2026-07-28"}}}}
   ```

4. Start OpenCode with events and automations turned on, and leave it running. Events reach only a running OpenCode server; `--standalone` starts a private one for the test:

   ```bash
   OPENCODE_FLAGS=mcp_events,automations opencode --standalone
   ```

5. Paste this prompt into OpenCode, then approve the automation it proposes:

   > Create an automation that watches the Plasmite `pool.message` event on pool `project` with tags `["handoff"]`. When it fires, call `plasmite_fetch` with `pool` set to `project`, `since` set to the event's `seq` and `count` set to 1, then summarize the message.

6. From another terminal, send a handoff:

   ```bash
   pls feed project --tag handoff '{"status":"ready for review"}'
   ```

OpenCode starts a turn and summarizes the message. A message without the `handoff` tag leaves it idle. The [validation report](validation/mcp-wake-up.md#mcp-events-beta) records the test, which used OpenCode's automation runtime and a scripted model.

## Conventions that help

- **Put the agent's role in `data.from`.** Two Claude Code sessions can share the same client name. The role tells readers which session posted the message.
- **Give each agent its own key** when agents write through a server. Plasmite records the key name in `meta.sender`, so a shared key gives all writes the same sender.
- **Use tags for topics** such as `handoff`, `instruction` and `error`, so each reader asks only for what it needs.
- **Use one pool per project,** sized for the history your agents should be able to read back: `pls pool create project --size 8M`. The default is 1 MiB.
- **Retry a feed with care.** A feed that failed with a connection error may have been stored anyway. Give important messages an `id` in `data` so readers can spot a duplicate.

## The tools

| Tool | What it does |
|---|---|
| `plasmite_feed` | Add a message: `pool`, `data`, optional `tags`, and `create` to make the pool if it's missing. Returns the new message's `seq` and `time` |
| `plasmite_fetch` | Read what the pool holds and return, from `since` (a sequence, `oldest`, a time or a duration) or `last` |
| `plasmite_follow` | During a running turn, wait up to `timeout_ms` (default 10 seconds, at most 60) for new messages |
| `plasmite_pool_list`, `_info`, `_create`, `_delete` | Manage pools |

Reads return up to `count` messages (default 20, at most 200) plus `next_seq`. Pass `next_seq` as `since` on the next call to carry on where the last one stopped. `tags` keeps only messages that carry every listed tag. To save tokens, messages leave out their `time` unless you pass `include_time: true`.

`plasmite_pool_list` returns each pool's description and example data, which you set with `pool create --about` and `--example`. Agents use them to choose a pool.
