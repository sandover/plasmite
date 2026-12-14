# Set up Plasmite for this project

If someone gives you this guide, set up Plasmite in their project while they watch your progress and answer your questions on a browser page. Work in the project's checkout. The page reads the [progress message format](../spec/v2/SPEC.md#progress-messages): `plan`, `step`, `question` and `answer:<seq>` messages.

## Run Plasmite and open the progress page

Check for an installed CLI first. Run `plasmite --version` or `pls --version`. If either reports 2.x, use that command throughout. The examples call it `<plasmite>`. Run `<plasmite> --help` for command examples.

If neither command gives you 2.x, try these runners in order.

1. `uvx plasmite` if the machine has uv and a compatible wheel.
2. `npx -y plasmite` if the machine has Node.js 24 or newer and the matching native package.
3. Otherwise, the absolute path to `bin/plasmite` or `bin/plasmite.exe` in a release SDK extracted where the distribution guide puts it. Verify the archive checksum before you extract it. [Runner and archive instructions](record/distribution.md#run-without-installing)

Check each runner with `<plasmite> --version` and confirm it prints 2.x. If it prints an older version from a cache or a global install, use `uvx plasmite@latest` or `npx -y plasmite@latest` and check again. If Plasmite 2 isn't available for this machine, tell the person in chat which package or SDK they need, and stop. Leave the person's PATH and global installs alone.

Use MCP for individual calls and the CLI for scripts, pipelines and continuous monitoring. The CLI defaults to local pools even when MCP connects to another machine. For remote work, check `<plasmite> access status https://pools.example.net:9743` with the server's actual address. If the CLI has access, use a full pool URL such as `https://pools.example.net:9743/events` and respect the permissions of the MCP connection. Otherwise stay on MCP for that server.

Use the same local pool directory for the server, the app, the runner and local MCP. If your sandbox cannot write to the default pool directory, choose a writable project directory such as `.plasmite/pools` and pass its absolute path with `--dir` on every command. Give the app that path too.

Run `<plasmite> serve status --all`. If a running server lists your chosen directory, append `/ui` to its local URL and open that page. Leave that server running when you finish.

Otherwise, start `<plasmite> serve --bind 127.0.0.1:0 --remote-bind 127.0.0.1:0` in a supervised background terminal for this session. Port 0 lets the OS choose free ports, so a server already on the default port keeps running. The server prints a local address ending in `/ui`. Keep the terminal and its stop command available to the person. If a sandbox blocks the server discovery entry under `~/.plasmite/servers`, ask the person to run the same server command in their terminal and share its local address. Keep the page setup pending until the server starts. On Windows with an npm runner, locate the cached launcher first and start the server with Node so the person can stop it with Ctrl+C. [Foreground and supervisor instructions](record/distribution.md#run-without-installing)

Create a progress pool, then write the plan and the first update:

```sh
<plasmite> pool create onboarding --about "Progress and questions for Plasmite setup"
<plasmite> feed onboarding --tag plan '{"title":"Your agent is setting up Plasmite","steps":[{"id":"run","title":"Run Plasmite"},{"id":"choose","title":"Choose where messages fit"},{"id":"connect","title":"Connect the coding agent"},{"id":"wire","title":"Wire the app"},{"id":"verify","title":"Watch the app send a message"},{"id":"finish","title":"Review and choose what to keep"}]}'
<plasmite> feed onboarding --tag step '{"step":"run","status":"done","note":"Plasmite can reach the local server."}'
```

If `onboarding` already holds a setup run, add a short project or session suffix and use that name everywhere, including the page address. Append `/pools/onboarding` to the printed `/ui` address and open the page with `open` on macOS, `xdg-open` on Linux or `Start-Process` in PowerShell. If you can't open a browser, print the address.

If you arrived through the MCP `setup` prompt, your connection already works: mark `connect` skipped and leave the registration in place. Use `plasmite_feed` and `plasmite_follow` for progress and answers only if the MCP server writes to the same pool the browser shows. To check, compare the path from `plasmite_pool_info` with the path from `<plasmite> pool info`. Otherwise use the runner throughout.

## Work through the checklist

Post a `step` message when you start and when you finish each item, and give the person one sentence in chat about what you're doing. Each update replaces the step's previous one on the page, so repeat a step's `pool` or `commands` on its later updates. If a step fails, post `failed` with the error and what the person can try, then post the new status once it works.

**Choose where messages fit.** Read the project and find one real operation that produces a useful event. Match the project's language and package manager. Ask the person when the choice of behavior, or an edit to shared configuration, needs their decision. Post the question and save the `seq` the feed prints:

```sh
<plasmite> feed onboarding --tag question --format json '{"ask":"Which event should this app send first?","choices":["Build finished","Deploy finished"]}'
<plasmite> follow onboarding --since <seq> --tag 'answer:<seq>' --one --timeout 60s --format json
```

Replace both `<seq>` placeholders with the question's sequence. Starting at the question catches an answer that arrived before you started waiting. Empty output means the wait timed out: wait again or ask in chat. If the person answers in chat, feed `{"answer":"…"}` with the same answer tag so the page closes the question. On the MCP route, call `plasmite_follow` with the question's sequence as `since`, tags `["answer:<seq>"]`, `count: 1` and a bounded `timeout_ms`, and continue from the returned `next_seq` if you need to wait again.

**Connect the coding agent.** Check the client's MCP configuration. Keep a working connection. If the name `plasmite` already points elsewhere, choose a distinct name.

- For a persistent local server, append `/mcp` to the local URL from `serve status`. For example, run `claude mcp add --scope local --transport http plasmite http://127.0.0.1:9700/mcp` or set `url = "http://127.0.0.1:9700/mcp"` under `[mcp_servers.plasmite]` in the project's `.codex/config.toml`. Any process on that machine can read, write and delete pools through this listener without a key.
- Without a persistent server, have the client launch `<plasmite> mcp` over stdio. For example, run `claude mcp add --scope local --transport stdio plasmite -- plasmite mcp`. For Codex, use `command = "plasmite"` and `args = ["mcp"]` in that section. Substitute your runner and put any `--dir` and absolute path before `mcp`. A temporary server's port expires when setup ends.

If the sandbox blocks writes to the project config, give the person the project-local command or snippet and leave the step pending. Ask before you change a client's user-level configuration. Codex loads project configuration in a trusted project when a new session starts. Keep reporting through the runner while you wire the app. Once the connection loads, fetch a message from the same pool through MCP before marking the step done.

**Wire the app.** Add Plasmite with the project's dependency manager, for example `uv add plasmite`, `npm install plasmite`, `cargo add plasmite` or the [Go module with its matching SDK](record/distribution.md#install-matrix). A shell project calls the runner. Create the app's pool with `<plasmite> pool create <app-pool> --about "<what the pool carries>"` and change the chosen code path to feed an event.

**Watch the app send a message.** Post a `verify` update with `"status":"in_progress"` and `"pool":"<app-pool>"`, so the page shows that pool's new messages live. Run the app's real path once, then check the message with `<plasmite> fetch <app-pool> --last 1` from a separate process. Ask the person, "Do you see your app's message on this page?" A "no" fails the step: check the pool directory, the app's result and the browser's connection before you retry.

**Review and choose what to keep.** In the `finish` update, report the files you changed, the pool paths from `pool info`, how to stop any temporary server you started and how to remove the pools with `pool delete`. Put commands such as `<plasmite> follow <app-pool>` and `<plasmite> fetch <app-pool> --last 5` in the update's `commands` array, with the runner written out in full. Leave the page open.

Ask about any missing pieces separately. Do they want a global install so `pls` works anywhere? Do they want a server that starts at boot? Act only on a yes, using the [installation](record/distribution.md) and [serving](record/serving.md#start-a-server-at-boot) guides. Post the final status once both are settled.
