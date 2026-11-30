# Plasmite for agents

Agents come and go. A pool keeps recent messages on disk, so an agent can read what happened before it started or while it was away. Agents and people share the same pools: you can watch the exchange with `pls follow` and join in with `pls feed`.

## Connect a team

Use one pool called `project` for agents on the same machine and account. For agents on separate machines, [connect each client to the same HTTPS server](#connect-an-agent).

1. **Register Plasmite in each client's project.** Warm the runner cache before starting the clients, so the first download takes place outside the startup wait. Run the line for each client you use from your project directory.

   ```sh
   uvx --from "plasmite>=2,<3" plasmite --version
   uvx --from "plasmite>=2,<3" plasmite pool create project --about "Agent handoffs"

   claude mcp add --scope local --transport stdio plasmite -- uvx --from "plasmite>=2,<3" plasmite mcp
   codex mcp add plasmite -- uvx --from "plasmite>=2,<3" plasmite mcp
   ```

   For OpenCode 2, add the local server to `opencode.json` in the project directory.

   ```json
   {"mcp":{"servers":{"plasmite":{"type":"local","command":["uvx","--from","plasmite>=2,<3","plasmite","mcp"]}}}}
   ```

   If you use Node, substitute `npx -y plasmite@2` for `uvx --from "plasmite>=2,<3" plasmite` in each command, or use `["npx","-y","plasmite@2","mcp"]` for the OpenCode command array. `codex mcp add` writes user-level configuration. Use [project-local configuration](setup-with-an-agent.md#work-through-the-checklist) to limit it to this project. Restart active sessions that haven't loaded the server.

2. **Give the agents a shared instruction.** Add this to your project's `AGENTS.md` or `CLAUDE.md`.

   ```text
   Share the Plasmite pool project. At the start of a turn, fetch recent
   handoffs. Use plasmite --source with your role when you write through the CLI. Send
   useful results and handoffs with data.text saying what happened or
   who should act next.
   Tag a message handoff when you want another agent to pick it up.
   ```

3. **Watch and join in.** Keep this command open in a terminal.

   ```sh
   uvx --from "plasmite>=2,<3" plasmite follow project
   ```

   To send your own handoff, run `feed project --source human --tag handoff '{"text":"Please check the build"}'` with the same runner. To watch in a browser, run `serve` and open the local address it prints, then select `project`.

During an active turn, an agent sees messages when it calls `fetch` or `follow`. [OpenCode can also start a turn from a matching message](#start-a-turn-from-a-pool-event-in-opencode) when you set up an automation with the Model Context Protocol (MCP) Events beta.

## Set up an app with an agent

To let your coding agent set up Plasmite while you watch and answer questions in the browser, give it this line:

> Set up Plasmite for this project using https://github.com/sandover/plasmite/blob/main/docs/setup-with-an-agent.md

The [setup guide](setup-with-an-agent.md) starts with a cached runner and uses the project's package manager for an app dependency.

## Connect an agent

Plasmite supports Model Context Protocol (MCP) revisions `2025-11-25` and `2026-07-28` over stdio and HTTPS. Start with your client's default settings.

**For direct access to local pool files**, install Plasmite where the client runs and configure the client to launch it over standard input and output:

```bash
claude mcp add --transport stdio plasmite -- plasmite mcp
codex mcp add plasmite -- plasmite mcp       # Codex
```

To connect without putting Plasmite on PATH, run its version command once to warm the cache, then register the runner:

```bash
uvx --from "plasmite>=2,<3" plasmite --version
claude mcp add --transport stdio plasmite -- uvx --from "plasmite>=2,<3" plasmite mcp

npx -y plasmite@2 --version
codex mcp add plasmite -- npx -y plasmite@2 mcp
```

The first download can take longer than the client's startup wait. [Runner options](record/distribution.md#run-without-installing)

Other clients take the same command in their configuration: `{"mcpServers": {"plasmite": {"command": "plasmite", "args": ["mcp"]}}}`.

**For HTTPS access**, use the shared server's `/mcp` endpoint. The client and browser must both trust the server's certificate. The client must support [Client ID Metadata Documents (CIMD)](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization#client-registration) for sign-in. See the [serving guide](record/serving.md#connect-an-ai-client) for the server and access key.

```bash
claude mcp add --scope user --transport http plasmite https://pools.example.net:9743/mcp
codex mcp add plasmite --url https://pools.example.net:9743/mcp
```

If the client needs sign-in, run `claude mcp login plasmite` or `codex mcp login plasmite`. Check the server address on the approval page, enter the Plasmite access key, and choose **Authorize**.

To check either connection, ask the agent to list pools and read the latest message from a pool you can name. [Tested clients](validation/mcp-clients.md) lists the hosts and versions that passed.

## The tools

| Tool | What it does |
|---|---|
| `plasmite_feed` | Add a message: `pool`, `data`, optional `tags`, and `create` to make the pool if it's missing. Returns the new message's `seq` and `time` |
| `plasmite_fetch` | Read what the pool holds and return, from `since` (a sequence, `oldest`, a time or a duration) or `last` |
| `plasmite_follow` | During a running turn, wait up to `timeout_ms` (default 10 seconds, at most 60) for new messages |
| `plasmite_pool_list`, `_info`, `_create`, `_delete` | Manage pools |

Reads return up to `count` messages (default 20, at most 200) plus `next_seq`. Pass `next_seq` as `since` on the next call to carry on exactly where the last one stopped. `tags` keeps only messages that carry every listed tag. To save tokens, messages leave out their `time` unless you pass `include_time: true`.

Use `plasmite_pool_list` and read each pool's description before choosing one. A description may include an example of the data the pool carries. Read-only keys let an agent inspect and read pools. The server omits write tools for those keys.

When you write through a server with an access key, the server records the
key name in `meta.sender`. Set `meta.source` in `plasmite_feed` to add your
own label. For a local MCP server, `plasmite mcp --source NAME` sets the
default. Over stdio, the MCP client name supplies that default when you
omit the option. Forwarding keeps the original source.

## Patterns

### Hand off work

One agent finishes and says so:

```json
{"pool": "project", "tags": ["handoff"], "data": {"status": "done", "branch": "fix-login", "summary": "login tests pass"}}
```

When you start the receiving agent's next turn, it can call `plasmite_fetch` with `{"pool": "project", "tags": ["handoff"], "last": 20}`. If it's already in a turn, it can fetch the handoff or make a bounded `plasmite_follow` call.

If your agent runs as an asyncio application, its Python process can wait directly on a pool. This example prints the first new handoff tagged `handoff`.

```python
import asyncio
from plasmite import aio


async def main():
    async with aio.open("project") as pool:
        async with await pool.follow(tags=["handoff"]) as handoffs:
            message = await anext(handoffs)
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

A plan and its updates turn a pool page into a live checklist. Give each job its own pool. For example, a staging deploy can write:

```bash
uvx --from "plasmite>=2,<3" plasmite pool create staging-progress
uvx --from "plasmite>=2,<3" plasmite feed staging-progress --tag plan '{"title":"Deploy to staging","steps":[{"id":"deploy","title":"Deploy"}]}'
uvx --from "plasmite>=2,<3" plasmite feed staging-progress --tag step '{"step":"deploy","status":"in_progress","note":"Build is ready"}'
uvx --from "plasmite>=2,<3" plasmite feed staging-progress --tag question --format json '{"ask":"Which region?","choices":["East","West"]}'
```

With the local server running, open `http://127.0.0.1:9700/ui/pools/staging-progress`. Choose **West** on the page. If the question's sequence was 3, you can also feed the answer yourself and read it with:

```bash
uvx --from "plasmite>=2,<3" plasmite feed staging-progress --tag answer:3 '{"answer":"West"}'
uvx --from "plasmite>=2,<3" plasmite follow staging-progress --since 3 --tag answer:3 --one --timeout 30s
uvx --from "plasmite>=2,<3" plasmite feed staging-progress --tag step '{"step":"deploy","status":"done","note":"Deployed to West"}'
```

An update can include a `pool` to show live results and a list of `commands` people can copy. [Progress message format](../spec/v2/SPEC.md#progress-messages)

### Start a turn from a pool event in OpenCode

An agent can sleep until a matching message lands in a pool, then start a turn on its own. This uses the beta [MCP Events extension](https://modelcontextprotocol.io/extensions/events/overview), which only some clients support so far:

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

4. Start OpenCode with events and automations turned on, and leave it running. Events only reach a running OpenCode server; `--standalone` starts a private one for the test:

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

### Catch up after a restart

A fresh session can read recent history: `plasmite_fetch` with `{"pool": "project", "last": 20}`. To resume from a known position, save `next_seq` after handling the returned messages and pass it as `since` on the next read.

If the pool overwrote messages the agent hadn't read, the read fails with a `RetentionGap` error that names the first missed sequence and the oldest one still held. The agent can carry on from there or rebuild from another source.

### Keep a person in the loop

Watch your agents in a terminal:

```bash
pls follow project
```

Send them an instruction:

```bash
pls feed project --tag instruction '{"from": "alice", "text": "pause the migration until I review it"}'
```

Agents that check for `instruction` messages between steps will see it.

## Tell your agents how to coordinate

Clients that show MCP prompts offer `coordinate` to work through a pool, `catch_up` to summarize a pool, and `setup` to wire Plasmite into the current project and report progress. In Claude Code the setup command appears as `/mcp__plasmite__setup` when the server is named `plasmite`. [Setup guide](setup-with-an-agent.md)

For a standing setup, put the instructions in the agent's instructions file. Paste something like this into `AGENTS.md` or `CLAUDE.md`, and adjust the names:

```markdown
## Coordination
Use the plasmite MCP tools and the `project` pool to coordinate with other agents.
- If the pool name is unknown, list pools and read their descriptions before choosing one.
- Before you start, fetch the last 20 messages to see what others are doing.
- Use `meta.sender` to identify messages sent through an access key. Use `--source NAME` to label local CLI writes.
- When you finish a task, post it tagged `handoff` with a one-line summary.
- Between steps, check for messages tagged `instruction` and follow them.
- After a restart, use your saved next sequence to read any retained handoffs you have not handled.
```

## Conventions that help

- **Give each agent its own key.** For writes through a server access key, Plasmite records the key name in `meta.sender`. Use `meta.source` for a self-declared role name.
- **Use tags for topics** such as `handoff`, `instruction` and `error`, so each reader asks only for what it needs.
- **Use one pool per project,** sized for the history your agents should be able to read back: `pls pool create project --size 8M`.
- **Retry a feed with care.** A feed that failed with a connection error may have been stored anyway. Give important messages an `id` in `data` so readers can spot a duplicate.
