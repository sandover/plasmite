# Set up Plasmite for this project

If someone gives you this guide, set up Plasmite in their project and let them
watch and answer questions from a browser. Work in the project's checkout. Keep
using the message conventions in [Report progress](agents.md#report-progress).

## Run Plasmite and open the progress page

Tell the person in chat that you are preparing the runner. Choose one way to
run Plasmite 2 and use it for every command below. The examples use
`<plasmite>` as a placeholder for the complete runner command.

1. Use `uvx --from "plasmite>=2,<3" plasmite` if the machine has uv and a
   compatible wheel.
2. Use `npx -y plasmite@2` if the machine has Node.js 24 or newer and the
   matching native package.
3. Otherwise, use the absolute path to `bin/plasmite` in a release SDK
   extracted into the person's cache directory. Verify the archive checksum
   before extracting it. [Runner and archive instructions](record/distribution.md#run-without-installing)

Run `<plasmite> --version` first to populate the runner's cache. Confirm the
version is 2.x. If that major version is unavailable for this machine, explain
the matching package or SDK you need in chat and stop. Leave the person's PATH
and global installs alone.

Check whether the existing server at `http://127.0.0.1:9700/ui` serves the same
pool directory your runner uses. Reuse it if it does. Otherwise run
`<plasmite> serve --remote-bind 127.0.0.1:0` in a supervised background
terminal for this session.
Use the local address printed by that command. If another program owns the
default port, choose an unused loopback port with
`<plasmite> serve --bind 127.0.0.1:<port> --remote-bind 127.0.0.1:0`. Keep the terminal and its stop
command available to the person.

Create a dedicated progress pool:

```sh
<plasmite> pool create onboarding --about "Progress and questions for Plasmite setup"
<plasmite> feed onboarding --tag plan '{"title":"Your agent is setting up Plasmite","steps":[{"id":"run","title":"Run Plasmite"},{"id":"choose","title":"Choose where messages fit"},{"id":"connect","title":"Connect the coding agent"},{"id":"wire","title":"Wire the app"},{"id":"verify","title":"Watch the app send a message"},{"id":"finish","title":"Review and choose what to keep"}]}'
<plasmite> feed onboarding --tag step '{"step":"run","status":"done","note":"Plasmite runs from a cache and the local server is ready."}'
```

If `onboarding` already holds a setup run, add a short project or session
suffix and use that name in every command and in the page address. Open the
page in the person's browser after writing the plan and first update. For
`onboarding` on the default port, the address is
`http://127.0.0.1:9700/ui/pools/onboarding`. Use `open` on macOS, `xdg-open`
on Linux, or `Start-Process` in PowerShell. Print the address if you cannot
open the browser.

If you arrived through the MCP `setup` prompt, your connection already works.
Keep its pool directory aligned with the local browser server, report using
`plasmite_feed`, and mark `run` and `connect` skipped. Use the same runner for
any CLI step. If MCP connects to another machine, verify that the browser
server and MCP see the same pools before you post progress.

## Work through the checklist

Post a `step` update tagged `step` when you start or finish each item. Give
the person one sentence about what is happening. Leave the useful result
pool or commands on subsequent updates for the same step so they remain
visible. Use `failed` with the error and what the person can try. Once it
works again, post the new status.

**Choose where messages fit.** Read the project and find one real operation
that produces a useful event. Match the project's language and package
manager. Ask the person when choosing the behavior or editing a shared
configuration needs their decision. While the step is in progress, send a
question and save the sequence its feed returns:

```sh
<plasmite> feed onboarding --tag question --format json '{"ask":"Which event should this app send first?","choices":["Build finished","Deploy finished"]}'
<plasmite> follow onboarding --since <seq> --tag 'answer:<seq>' --one --timeout 60s --format json
```

Replace both `<seq>` placeholders with the question's sequence. Starting at
the question also finds an answer that arrives before you open the reader.
An empty result means this wait ended without an answer. You can wait again
or ask in chat. If the person answers in chat, feed `{"answer":"…"}` with the
same answer tag and use that answer. On the MCP route, call `plasmite_follow`
with the question's sequence as `since`, the answer tag, `count: 1`, and a
bounded `timeout_ms`. Continue with the returned `next_seq` if needed.

**Connect the coding agent.** Check its existing MCP configuration. Add
Plasmite through that same runner. For example, the uv route uses
`claude mcp add --scope local --transport stdio plasmite -- uvx --from "plasmite>=2,<3" plasmite mcp`.
For a Codex project that uses a project-local configuration, add an
`mcp_servers.plasmite` entry to the project's `.codex/config.toml` with
`command = "uvx"` and `args = ["--from", "plasmite>=2,<3", "plasmite", "mcp"]`.
When the client offers only user-level configuration, ask before changing
it. Use the equivalent command and arguments for the selected runner. Tell
the person whether the client needs a restart. Keep reporting through the
CLI while this setup turn runs.

**Wire the app.** Use the project's dependency manager, for example
`uv add "plasmite>=2,<3"`, `npm i plasmite@2`, `cargo add plasmite@2` or the
[Go module with its matching SDK](record/distribution.md#install-matrix).
For a shell project, call the same runner. Create the app's pool with
`<plasmite> pool create <app-pool> --about <what the pool carries>` and update
the identified code path to publish an event.

**Watch the app send a message.** Before you run the app's path, write a
`verify` update with `status: "in_progress"` and `pool: "<app-pool>"`.
The checklist will show new messages from that pool. Run the app's real
path once and use `<plasmite> fetch <app-pool> --last 1` from a separate
process to check the message. Ask the person, “Do you see your app's
message on this page?” A “no” means the step failed. Check the pool
directory, the app's result, and the browser's connection before retrying.

**Review and choose what to keep.** In the final step, report the files you
changed, the pool paths from `pool info`, how to stop the temporary server,
and how to remove the pools with `pool delete`. List commands such as
`<plasmite> follow <app-pool>` and `<plasmite> fetch <app-pool> --last 5` in
the update's `commands` array, with the full runner filled in. Leave the
setup page open for the person.

Offer the person two independent choices. Ask whether they want a global
install so `pls` works anywhere, and ask whether they want a service that
starts at boot. Install globally or set up a service only after a yes to
that choice. Use the [installation](record/distribution.md) and
[service](record/serving.md) guides for the options they accept. Post the
final status once the choices are settled.
