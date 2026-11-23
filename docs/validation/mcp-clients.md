# MCP client connections

November 2026 · Plasmite `2.0.0-dev` on macOS. These checks show that two agent hosts connect with their default protocol settings. They don't cover other hosts, other platforms or later client versions.

## What passed

- **Claude Code 2.1.323** listed pools and read the latest message from a named pool over stdio and over HTTPS.
- **Codex CLI 0.171.0-alpha.13** did the same over stdio and over HTTPS. A separate run also signed in and read with only the `/mcp` URL configured.

Both hosts used their default MCP protocol settings. For HTTPS, the server used a disposable test certificate authority and access key, and a script submitted the browser approval form.

## Setup through cached package runners

On macOS ARM64, the development wheel and npm archive both served the setup
page from a fresh runner cache. A scripted MCP client opened the `setup`
prompt and posted the plan. The browser's answer endpoint wrote an answer
that both the CLI and MCP read back by its question tag. The MCP client
marked the step done, and the CLI read that update from the same pool.

The check uses disposable caches and a loopback server. It runs the same
exercise against published packages in the release delivery workflow.
Complete agent-led setup on clean Claude Code and Codex accounts still
needs a separate run.

## Repeat the check

Follow the [agent setup guide](../agents.md#connect-an-agent), then ask the agent to list pools and read the latest message from a pool you can name. `just mcp-smoke` checks the protocol itself against the pinned Python SDK for both MCP revisions; see [testing](../record/testing.md).
