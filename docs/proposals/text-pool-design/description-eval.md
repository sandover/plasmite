# Can a reader use the format from its description?

The pilot found that clearer examples helped a fresh Luna reader apply the file
rules. The first complete attempt answered 20 of 24 questions correctly. After
revisions, another fresh reader answered all 32 correctly, including eight
additional cases. Two attempts received truncated input; we excluded them.

These results concern the saved descriptions in `eval/`. The current documents
now follow the clarified scope: correct ordinary operation and graceful handling
of corrupted files. The saved descriptions include earlier power-loss reasoning
that no longer governs the design. We have not quizzed a reader on this revision.
The pilot measures comprehension of its saved cases; implementation, corruption
handling, and performance need their own tests.

## What the pilot found

| Attempt | Input delivery | Result | What we learned |
|---|---|---|---|
| Initial v1 | Complete; the default output limit reported no truncation | 20/24 | Geometry errors affected wrap; the reader miscounted skipped headers; one question left the answer shape ambiguous |
| Additional v1 cases | The 4,000-token output limit truncated input | Invalid; exclude the eight matching answers | The delivery method needed a larger budget |
| First v2 retest | The 5,000-token output limit truncated input | Invalid; exclude the 31 matching answers | The omitted checksum-normalization rule made one answer unavailable |
| Complete v2 retest | Complete input, explicit larger limits, fresh session | 32/32, including all eight additional cases | The revised description supported these operations |

The revised description works through a 32 KiB file: N=4 checkpoint entries,
ring_start=10,752, and R=22,016. It explains that target 151 requires skipping
headers 128 through 150 inclusive, or 23 earlier headers. The revised Q21 asks
for an object with named fields; the first version failed to specify that shape.

The additional cases use different geometry and targets from the worked example.
Earlier answers and keys never entered the successful retest prompt. The author
had seen all keys, so these cases do not constitute an untouched test set. A
larger trial should assign another reviewer to preserve one.

## Give the reader only the description and cases

Freeze a description and record its hash. Start a fresh session for every attempt.
Supply only that description, the questions, and necessary case facts such as
file size, selected control rows, or exact bytes. Keep source code, chat history,
other reports, answer keys, and hints out of the input.

Use `gpt-6-luna`, or record the available Luna identifier before a later run.
Record reasoning effort, settings, and fields the provider does not expose. The
pilot used medium reasoning and service defaults. It exposed no temperature,
exact served build, or token cost.

Prefer direct delivery with tools disabled. The pilot instead permitted one read
of a detached prompt file in `/private/tmp`, followed by no further authorized
tool use. Fresh sessions received no history. Instructions restricted access;
the runner did not enforce provider-level tool isolation or audit every possible
side channel.

Check input delivery before scoring. Both the command and its enclosing tool
response need enough room for the whole prompt. Any truncation makes the attempt
`INVALID_INPUT`; it supplies no evidence of a documentation failure. The complete
retest requested 20,000 command-output tokens and 24,000 enclosing-response tokens.
Keep the exact prompts so later readers can see what the model received.

## Ask questions that require using the rules

The first 24 cases cover:

- Geometry, minimum size, checkpoint slots, addresses, header counts, and wrap.
- UTF-8 byte lengths, line endings, checksums, control selection, and publication.
- Missing history, snapshot lifetime, duplicate keys, byte markers, and pointer
  escaping.
- Stale checkpoints, notification fallback, retirement order, and unknown outcomes.

The eight additional cases vary geometry and targets and test conflicting
controls, a bad body checksum, and missing-history checks before filtering.

Ask for short exact outputs. Specify object keys and JSON types when they matter.
Provide the raw facts needed to apply the rule without explaining the answer in
the question. Worked examples in the description help teach the rule. Avoid
manual checksum arithmetic over kilobytes when the question concerns control
selection; state which checksums validate.

Explanations can form a later qualitative suite. A fluent explanation cannot
compensate for a wrong address or a skipped missing-history error.

## Check the answer key against actual bytes

`eval/index-model.py` uses geometric overlap to determine retained records rather
than sharing the writer's free-space formula. It checked 63,624 walks against
actual generated positions and the 31-earlier-header limit. It also checked
geometry through `2^63-1` analytically while allocating only small files.

`eval/check-artifacts.py` separately walks physical JSON rows and checks 579
address, checksum, and value facts. Both tools share a checksum helper with the
standard `123456789` → `e3069283` check. Their separate reasoning concerns geometry
and traversal; they do not provide two independent checksum implementations.
Neither tool implements live storage or simulates crashes.

`eval/make-quiz.py` derives concrete facts from a generated file and writes
questions and keys separately. A human author reviews the key. Record a key
correction separately from a description correction; preserve the earlier result.

The scorer checks required IDs, missing or extra answers, JSON values, and exact
JSON types, including boolean versus integer. It ignores object-key order and
only the explicitly allowed audit field. When a required answer fails, inspect
the description, design, question, and key. Name the cause before revising.
`UNSPECIFIED` is better than a fabricated answer, but can still expose a missing
rule that the operation requires.

## Keep each revision reproducible

1. Freeze the description, questions, key, and source identity. Check byte facts
   and input length before delivery.
2. Start a fresh Luna session and deliver the frozen inputs completely. Mark
   incomplete delivery invalid.
3. Save the raw answer, model settings, delivery audit, and any exposed usage or
   cost data.
4. Score the required cases. Diagnose each failure and record the correction.
5. Retest with a fresh reader and additional cases. Preserve earlier attempts.

The pilot allowed four evaluator sessions plus delivery audits and stopped after
the fourth complete pass. A later runner should enforce a provider-supported
usage or cost cap. If the final allowed attempt fails, preserve the failure and
recommend a specific revision instead of sampling until one passes.

The `eval/` directory keeps frozen v1/v2 descriptions, prompts, questions, keys,
raw answers, hashes, audits, and scores. `eval/evidence.json` records the research
snapshot at commit `5e0b73a`; its document hashes refer to that snapshot. The
rewrite preserves those historical inputs and results. Later runs should freeze
a new description and use new filenames. Replace questions that assume extra
retirement flushes or power-loss guarantees with corruption cases: an invalid
control, a bad checkpoint with a valid fallback, a damaged message, an impossible
length, and a clear error that leaves the file unchanged.

To assemble the saved full-description retest input from this directory, run:

```sh
python3 eval/assemble-input.py retest
```

The script supplies the saved v2 description and questions, never the key.
Submit that prompt to a fresh session; save the new answer and settings separately.
Repeated runs can differ even with the same model identifier and effort.

## Test the guide inside the file separately

The ready [artifact-only questions](eval/artifact-questions.json) use only the
[embedded guide](eval/artifact-guide.txt) and explicit record facts. They cover
nested extraction, retained chronological order, missing controls, generic-tool
limits, and unknown application units. The [key](eval/artifact-key.json) stays
separate. We have not run this suite.

Build its input with:

```sh
python3 eval/assemble-input.py artifact
```

A future attempt should use the same fresh-session, complete-input, and scoring
rules. This narrower suite asks whether the artifact explains itself. The full
technical-description pilot answers a different question.

Adoption also requires malformed-file tests, concurrency and lifetime checks, and
matched complete-task measurements. The [overview](README.md) lists those open
choices.
