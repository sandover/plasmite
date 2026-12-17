This repository adds Plasmite-specific guidance to the shared global policy in `~/.config/AGENTS.md`.

## What we're building

Plasmite is easy interprocess communication for programs, people and agents: named, bounded pools of JSON messages on disk, with the same three verbs (`feed`, `fetch`, `follow`) in the CLI and every language. [docs/record/vision.md](docs/record/vision.md) holds the scope and principles. When choices pull in different directions, favor:

- **Approachable and transparent.** A person should understand a pool with `grep`, `jq` and `pls follow`, and a newcomer should grasp the model in a minute.
- **Simple over easy,** in Rich Hickey's sense: few concepts that don't braid together. Add an abstraction or option only when it pays for its complexity now.
- **Fast enough, measured.** Performance claims rest on measurements of the named scenarios in [docs/performance/strategy.md](docs/performance/strategy.md), not on intuition or a single microbenchmark.
- **Built to last.** File formats, wire formats, public names and error kinds become permanent at release. Change them deliberately, with Brandon's approval, before release rather than after.
- **A good citizen everywhere.** macOS, Linux (including ARM) and Windows behave alike and follow each platform's conventions.

## Hazards

- **The repository is public.** Commits, docs and the Ergo backlog are published when pushed. Keep secrets, private correspondence and personal details about users out of them; describe a user's workload, not their life.
- **Pushed files are forever.** Every clone carries every file ever pushed. Keep archives, raw sample dumps, recordings and build output out of the repository. Raw benchmark evidence belongs in the evidence store, with its checksum in the catalog ([benchmarking guide](docs/performance/benchmarking.md)). A file that trips the size check in `just check` is almost always in the wrong place.
- **Claims without evidence.** A speedup or a "works on X" needs a reproducible check that records the build, host and settings, and says what it ran on: a VM or emulator is not the hardware it imitates.
- **Other people's work.** Several agents may work in this checkout. Commit only your own change, keep unrelated edits, never discard uncommitted work, and keep release evidence and active Ergo state when cleaning up.
- **Hidden configuration.** Environment variables are for secrets. Settings come from explicit options or defaults Plasmite can derive, and test hooks stay out of release builds, so a stray variable can't change how an installed server behaves.
- **Silent scope growth.** Speculative robustness, extra configuration and new layers cost every future reader. Before adding them, explain the concrete failure they prevent and how likely it is.

## Working practices

- **Keep main green.** `just check` covers formatting, Clippy with warnings denied, the tests and the repository checks; run it before pushing, and run `just release-gate` before merging release work. Justify any new `#[allow(clippy::…)]` in the commit body.
- **Reuse before you measure.** Search the benchmark catalog first. When you do measure, compare builds in matched, alternating rounds on the same host, check every delivered message, and report the spread as well as the median.
- **Clean up after yourself.** Put scratch output in `.scratch/` or `tmp/` and remove it once it has served its purpose. `just check` trims `target/` when it grows past 5 GiB.
- **One coherent change per commit,** with a message that says what changed and why.
- **Python tooling uses `uv`,** never `pip`.

## Ergo tasks

Write tasks for someone who hasn't read the planning discussion: the goal, why it matters, and how to tell it's done. Replace shorthand from the conversation before saving. Separate what Brandon decided from what the writer suggests, and label suggested numbers and approaches as starting points.

When you carry out a task, treat Brandon's decisions and the done criteria as binding. Treat approaches, examples, file names and numbers that a task offers as suggestions: if something else serves the stated goal better, do that and say why. If a decision itself looks wrong once you have evidence, bring the evidence to Brandon instead of working around it.

## Where to look

Start with the [docs index](docs/README.md) for user guides, development
workflows and platform checks. Use the [architecture](docs/record/architecture.md)
for design decisions and the [specifications](spec/README.md) for exact behavior.

For performance claims, [look for a matching run](docs/performance/benchmarking.md#reuse-a-result)
before measuring. Keep the claim with the evidence and runnable benchmark.
For releases, follow the [release process](docs/record/releasing.md).

When adding, moving or retiring a document, update the relevant index. Tell
readers when to open it. Leave superseded plans and investigations in Git history.
