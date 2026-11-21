# Plasmite with a text pool

Plasmite lets one program send structured data to another through a named pool. A pool
keeps recent messages so readers can arrive at different times and read at their own
pace. This proposal uses JSON text for the messages Plasmite stores and sends.

The goal is a simple, fast way to move values between Python, Rust, Go, C, and
JavaScript, with a file people can inspect using ordinary tools. We are still evaluating
the design. The documents explain the selected candidate behavior, the
[focused measurements](preflight-results.md) that shaped it, and the implementation
evidence we still need.

## Start with one message

A sensor program produces a reading:

```javascript
const event = {sensor: "kitchen", reading: 21.5};
```

The program gives that value to Plasmite. Plasmite turns it into JSON text and adds it
to a pool. A dashboard reads the new message and displays the reading. A recorder can
read the same message independently.

```text
Sensor program → named pool → dashboard
                            → recorder
```

Each message receives an increasing sequence number and a timestamp. Readers use the
sequence to follow new messages or request an older one. Reading a message leaves it
available to other readers.

A pool has a fixed size. When it fills, new messages replace the oldest ones. A reader
that falls behind must either continue from the oldest available message or receive an
error naming the missing range. The reader chooses that behavior.

## Let each language ask for the result it needs

Producers can supply ordinary language values or explicitly supply JSON source. Readers
have three useful choices:

| Reader needs | Plasmite provides |
|---|---|
| Work with an ordinary object, map, or struct | Native values |
| Read a few fields | A view that finds and decodes those fields |
| Forward, save, or parse the JSON itself | Checked JSON text or bytes |

Plasmite first gives the reader a **snapshot**, a private copy of a message that stays
usable when the pool reuses its space. A **view** reads fields from that snapshot
without building every native container. Taking the snapshot still copies and checks the
complete message. Native conversion and JSON parsing also cost work; the design counts
those costs when comparing complete user tasks.

For binary payloads, Plasmite stores base64 text and explicit type metadata. Readers can
ask for native bytes. Ordinary strings keep their string meaning.

## Make the file useful outside Plasmite

The pool file carries a guide explaining its encoding, fields, and layout. Messages use
UTF-8 JSON, and addresses count bytes. A programmer can inspect a stopped file, export
messages, or write a reader without a binary decoder or a working website.

The file also contains a directory of message addresses. A reader that wants the newest
message uses its saved address directly. A reader following new messages keeps its next
position. The directory helps readers jump into older history: the candidate stores an
address every 32 messages, so a valid historical lookup skips at most 31 earlier record
headers.

Field lookup serves a separate purpose. A view can keep positions within its private
JSON snapshot to find nested values. The pool directory locates messages; the view's
positions locate fields inside one message.

## Keep the responsibility clear

Plasmite must publish complete messages to cooperating readers, keep acquired snapshots
stable, and handle damaged input gracefully. When required bytes fail validation, it
must report a clear error and preserve the file. Existing valid metadata can sometimes
provide a safe fallback. A file-aware reader can follow retained-record addresses even
when unrelated unpublished bytes contain a partial JSON fragment; a generic whole-file
parser can stop at that fragment.

The operating system and user own protection against power failures. This design adds no
journal or storage redundancy for that purpose. Ordinary file flushing remains an
explicit operation whose result comes from the OS.

Ordinary CLI workflows should keep their syntax and behavior. API changes should mainly
simplify use. We can remove Lite3-specific modes and constructors. If we adopt the
design, we will make a hard cutover without migration or dual-format operation.

## Read the design in this order

Each chapter builds on the concepts in the preceding chapters:

1. [Follow a message from JavaScript to Go](end-to-end.md). Learn where text,
   copies, checks, and native values enter the journey.
2. [Read the experiment decisions](preflight-results.md). See the selected language
   paths, results, layout, and wakeups. The [optimization study](optimization.md) gives
   the reasoning that led to those comparisons.
3. [Find messages efficiently](index-research.md). Learn why most reads need no
   directory lookup and how to size the directory for historical reads.
4. [Walk through an actual file](worked-example.md). Find one message using the
   proposed byte layout.
5. [Read the exact contract](technical-design.md). Implement the common value,
   file, publication, and corruption rules.
6. [Understand the evidence](description-eval.md). See what the description quiz
   and file checks establish, and how to repeat them.

## What remains to establish

The [storage-boundary trial](storage-boundary-trial.md) measures actual pool operations on current 2.0 with text message bodies and the existing ring. It records the API direction and the work needed to avoid converting each read to Lite3.

The focused experiments select checked capture and emission in JS, shared coarse
validation/selection for native bindings, result-specific construction, small append
receipts, 256-byte controls, a 180-byte state-free prefix, and a text wake hint. The
exact contract and worked example now use those choices.

The implementation must establish three further results:

- **A working pool and current guide.** Implement publication, following, corruption
  handling, and the selected byte layout. Evaluate the resulting artifact independently.
- **Packaged language paths.** Measure complete producer–consumer jobs in every binding,
  including pure-Go and Wasm paths that the new timing capsules do not measure.
- **Space and workload range.** Keep front checkpoints every 32 messages and the 16 KiB
  minimum as the selected baseline. The integrated index task can justify a revision.
  Include tiny events, web bundles, large/byte-heavy messages, creation, and cold pages.

Reference tools checked 63,624 historical lookups and 579 file facts. A Luna quiz
reached 32/32 after revisions to an earlier description. Those checks establish specific
properties of saved examples and explanations. They supply no timing or
runtime-correctness result for this candidate.

## Source and work record

The work lives on `codex/text-pool-design`. Main holds the production implementation.
Ergo epic HLRGBO and its four completed research tasks record the index research,
message paths, format, and quiz. Adoption remains open.

The research inspected Plasmite at commit `ade14049e99fb71a7417ee42bfa940470cb18d10`.
Its existing locks, commit markers, snapshots, and missing-history behavior inform this
design. The research found no new defect in current Plasmite. Earlier Lite3 reports
supply the [task census](/Users/brandonharvey/src/lite3/docs/plasmite-task-census.md),
[usage anatomy](/Users/brandonharvey/src/lite3/docs/usage-anatomy.md), [text-prototype
measurements](/Users/brandonharvey/src/lite3/docs/evaluation/indexed-text-pool.md),
[field-position
experiments](/Users/brandonharvey/src/lite3/docs/evaluation/index-only-groundwork.md),
and [platform
goals](/Users/brandonharvey/src/lite3/docs/evaluation/plasmite-platform-direction.md).
Those reports identify the source versions they studied. The [Astra
review](astra-review.md) records the independent assessment of the rewritten chapters
and the corrections we made before implementation.

The [implementation backlog](implementation-plan.md) turns the reviewed design into
Ergo tasks, including the full documentation, API, test, and infrastructure audit.
