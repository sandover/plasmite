# A text-based Plasmite

Plasmite could store and send UTF-8 JSON while keeping a bounded pool, fast reads,
and familiar language interfaces. Text would let users inspect and export messages
with ordinary tools and read the format without a binary decoder. We have completed
the research and a reference-file design. We have not decided to adopt it.

Callers would still send ordinary Python, Rust, Go, C, or JavaScript values.
Readers could ask for selected fields, native values, or JSON text. Ordinary CLI
commands would keep their syntax and behavior. API changes would aim to simplify
use; Lite3-specific modes and constructors could disappear.

## How the pool would work

A pool keeps recent messages within a fixed file size. New messages eventually
replace the oldest ones. The file contains four parts:

```text
File guide → two control copies → checkpoint directory → message ring
             retained range       occasional addresses    UTF-8 JSON
             and end positions    into message history     and padding
```

The guide explains the file without source code or a website. The controls
identify retained messages and their positions. Checkpoints record every 32nd
message's address. The ring holds message records, with whitespace in unused
space.

| Reader wants to… | Reader does… |
|---|---|
| Read newest | Uses the controls' newest address |
| Continue following | Uses its saved next position |
| Find an older sequence | Reads one checkpoint, then skips at most 31 earlier headers |
| Replay a range | Finds the start once, then walks forward |

The candidate puts the directory at the front. We still need to measure it against
checkpoints among the records. The [worked example](worked-example.md) follows
one historical lookup through actual bytes.

Text still costs work: serialization, checking, field lookup, and native conversion.
Binary payloads use explicit metadata and base64. We must measure complete tasks
across tiny events, web bundles, large messages, and byte-heavy payloads.

## Decisions before implementation

**Handle corruption clearly and safely.** Check the metadata and messages an
operation uses. If required bytes fail validation, return a useful error and
preserve the file. A damaged checkpoint can fall back to verified traversal;
an unreadable pool must not trigger guesses about which messages exist.

Plasmite owns correct publication, cooperating readers and writers, and graceful
handling of damaged input. The operating system and user own protection against
power failures. This design adds no recovery journal, storage redundancy, or
power-loss guarantee. The [corruption rules](technical-design.md#handle-a-corrupted-pool)
define what callers can expect.

The remaining choices concern the work users do:

- **Navigation.** Compare front and interleaved checkpoints and spacing of 8,
  16, 32, and 64 messages.
- **Language costs.** Build and measure the required text writers and readers,
  especially exact JavaScript numbers and Go-owned views.
- **Space.** Review the proposed 16 KiB minimum, guide overhead, and base64 costs.

If we adopt the design, we will make a hard cutover. Migration, old readers, and
dual-format operation sit outside this work.

## What the evidence establishes

The reference tools checked **63,624 lookups** and **579 file facts**, including
addresses and checksums. They generate stable examples. A live implementation
must supply concurrency, corruption-handling, and platform evidence.

A fresh Luna reader answered 20/24 questions correctly, then another answered
32/32 after clearer examples. We excluded two attempts that received truncated
input. Those scores concern the saved descriptions, before this rewrite. The
[evaluation report](description-eval.md) preserves their scope and inputs.

An earlier working text prototype supplies separate timings. Its layout and
behavior differ; those timings establish no performance result for this candidate.

## Read the design

| Question | Document |
|---|---|
| How should we find messages and size the index? | [Index research](index-research.md) |
| What happens to a value, including copies and conversions? | [End-to-end behavior](end-to-end.md) |
| What do the exact bytes and publication rules mean? | [Technical design](technical-design.md) |
| How does one lookup work? | [Worked example](worked-example.md) |
| Can a reader use the description? | [Luna evaluation](description-eval.md) |

## Preserve useful current behavior

At source commit `ade14049e99fb71a7417ee42bfa940470cb18d10`, Plasmite uses file
locks, record commit markers, Fast/Flush modes, independent snapshots, and explicit
missing-history policies. Existing tests cover interrupted publication, unpublished
records, forced termination after Flush acknowledgement, flush errors, and snapshot
lifetime during overwrite. We inspected those tests; we did not rerun them.
This research found no new defect in current Plasmite. The design preserves useful
ordinary-operation behavior without adding power-loss protection.

Cooperating Plasmite processes must obey the storage rules. Generic tools can
inspect a stopped pool or coordinated copy. Anyone who edits a live pool assumes the consequences. Generic live reads carry
no consistency promise.

## Research record

All four tasks in Ergo epic **HLRGBO** have completed reports: NSOGYC covers the
index, CKDTAF covers language paths, 7DCZ3V covers the format, and 6D6C5N covers
the quiz. The work lives on `codex/text-pool-design`; main holds production code.
Completing those research tasks leaves adoption open.

Earlier evidence lives in Lite3's [task census](/Users/brandonharvey/src/lite3/docs/plasmite-task-census.md),
[usage anatomy](/Users/brandonharvey/src/lite3/docs/usage-anatomy.md),
[text-prototype report](/Users/brandonharvey/src/lite3/docs/evaluation/indexed-text-pool.md),
[field-index experiments](/Users/brandonharvey/src/lite3/docs/evaluation/index-only-groundwork.md),
and [platform goals](/Users/brandonharvey/src/lite3/docs/evaluation/plasmite-platform-direction.md).
Each report identifies its source version. Current code and specifications settle
questions about current behavior.
