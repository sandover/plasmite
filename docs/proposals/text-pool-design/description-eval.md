# Check whether another programmer can use the description

A file that explains itself should let a programmer find and interpret messages without
reading Plasmite's source. The description quiz tests that claim: give a fresh reader
the written rules and concrete file facts, then ask it to perform specific operations.

The pilot used a Luna model as that reader. It tests whether the explanation supports
the chosen cases. Runtime correctness and speed need implementation tests and
measurements of their own.

## Begin with an operation a reader needs

For example, a reader knows the file retains sequences 108–180 and wants message 151.
The quiz can ask which checkpoint to use and how many earlier headers to skip. The
expected result comes from the file and the stated navigation rules.

A quiz that asks for exact addresses, ranges, or values exposes mistakes that a fluent
explanation can hide. Specify the answer shape and JSON types. When a question concerns
control selection, provide checksum validity instead of asking for manual arithmetic
over kilobytes of bytes.

Separate three inputs to the evaluation process:

| Material | Who receives it? | Purpose |
|---|---|---|
| Frozen description and necessary file facts | Reader | Explain the format and supply the case |
| Questions | Reader | Name the operations and required answer shape |
| Answer key | Scorer only | Establish correct results independently |

Keep source code, chat history, prior answers, and hints outside the reader's input.
Start a fresh session for every attempt. A missing rule should produce `UNSPECIFIED`
rather than an invented answer; it can still identify a documentation gap that needs
correction.

## Establish answers from the bytes

The reference geometry model uses overlap between records to determine retention, then
checks lookup results against actual generated positions. It checked 63,624 walks,
including varied lengths and wrap. It calculates geometry through `2^63-1` without
allocating huge files.

A second tool walks physical JSON rows and checks 579 address, checksum, and value
facts. Both tools share a CRC helper with the standard `123456789` → `e3069283` check.
Their separate reasoning concerns geometry and traversal, not independent checksum
implementations. Neither tool operates a live pool or simulates crashes.

`eval/make-quiz.py` derives facts from a generated file and writes questions and keys
separately. A human reviews the key. When an answer fails, inspect the explanation,
design, question, and key before choosing a correction. Preserve key corrections
separately from document corrections.

The scorer checks IDs, missing or extra answers, values, and exact JSON types, including
boolean versus integer. It ignores object-key order and only the explicitly permitted
audit field. Preserve raw answers even when the runner cannot score them.

## What happened in the pilot

The initial description needed clearer geometry and counting examples. A fresh reader
answered 20 of 24 questions correctly. Its geometry error also affected a wrap answer;
it miscounted earlier headers; one question left the response shape ambiguous.

The author expanded the 32 KiB calculation to N=4, ring_start=10,752, and R=22,016, and
explained that headers 128–150 are 23 earlier headers before target 151. The author also
changed Q21 to request an object with named fields.

Two subsequent attempts received incomplete descriptions because the tool output limits
truncated their inputs. Those attempts supply no valid comprehension score, even though
many answers happened to match. A final fresh session received the whole revised
description and answered all 32 cases correctly.

| Attempt | Delivery | Result |
|---|---|---|
| Initial v1 | Complete; default output limit reported no truncation | 20/24 |
| Additional v1 cases | Truncated at 4,000 output tokens | Invalid; exclude the eight matching answers |
| First v2 retest | Truncated at 5,000 output tokens | Invalid; exclude the 31 matching answers |
| Complete v2 retest | Complete input with larger explicit limits | 32/32, including eight additional cases |

The first 24 cases cover geometry, size, navigation, wrap, byte lengths, controls,
publication, missing history, snapshots, duplicates, byte markers, pointer escaping,
stale hints, notification fallback, checksums, unknown outcomes, and line endings. Eight
additional cases vary targets and geometry and test conflicting controls, a bad body
checksum, and missing-history checks before filtering.

The reader received no earlier answers or keys. The author had seen all keys, so the
additional cases do not constitute an untouched test set. A larger trial should let
another reviewer preserve one.

## Keep the scores attached to the description they tested

The successful attempt used `eval/description-v2.md`. The current documents follow a
revised writing structure and the clarified scope: ordinary correctness and graceful
handling of corruption. Some saved questions concern extra retirement flushes and
power-loss reasoning that no longer govern the design.

We have not run the quiz on the current rewrite. A new evaluation must freeze the new
description and replace superseded cases. Include a large wrap gap, missing history
while the pool is empty, the named depth boundary, and an unpublished fragment outside
retained history. Corruption cases should include a bad control, a checkpoint with a
valid traversal fallback, a damaged message, an impossible length, and an error that
leaves the source unchanged.

Frozen descriptions, prompts, questions, keys, answers, audits, and scores remain in
`eval/`. `eval/evidence.json` identifies the research snapshot at commit `5e0b73a`; its
document hashes refer to that snapshot. Later runs should use new filenames so
historical evidence stays reproducible.

## Run a bounded, reproducible evaluation

1. Freeze the description, questions, key, and source identity. Review byte facts
   and calculate the input length.
2. Start a fresh Luna session with only the description and case inputs. Prefer
   direct delivery with tools disabled. Check that the whole input arrives.
3. Save the exact prompt, raw answer, model identifier, reasoning effort, settings,
   delivery audit, and any exposed usage or cost data.
4. Score the required cases. Diagnose failures and record the document, design,
   question, or key correction.
5. Retest with a fresh reader and additional cases. Preserve earlier attempts and
   stop at the agreed session or usage limit.

Any input truncation makes the run `INVALID_INPUT`. Check the command output and its
enclosing tool response; both need enough room. The complete pilot retest requested
20,000 command-output tokens and 24,000 enclosing-response tokens.

The pilot used `gpt-6-luna`, medium reasoning, and service defaults. It exposed no
temperature, exact served build, or token cost. It permitted one read of a detached
prompt file in `/private/tmp`, then no further authorized tool use. Instructions
restricted the reader's sources; the provider did not enforce tool isolation or audit
every possible side channel.

The trial allowed four evaluator sessions plus delivery audits and stopped after the
fourth complete pass. A later runner should enforce a provider-supported usage or cost
cap. If the final attempt fails, keep that result and recommend the next revision
instead of sampling until one passes.

To assemble the historical full-description retest from this directory, run:

```sh
python3 eval/assemble-input.py retest
```

The script uses saved v2 input and questions, never the key. It does not evaluate the
current design. Repeated runs can differ even with the same model and effort.

## Test the guide inside the file

The full-description quiz gives the reader a complete technical document. A narrower
test asks whether the file's own embedded guide is enough.

The ready [artifact-only questions](eval/artifact-questions.json) use the [embedded
guide](eval/artifact-guide.txt) plus explicit record facts. They cover nested
extraction, retained chronological order, missing controls, generic-tool limits, and
unknown application units. The [answer key](eval/artifact-key.json) stays separate. We
have not run this suite.

To assemble the saved artifact-only input, run:

```sh
python3 eval/assemble-input.py artifact
```

Apply the same fresh-session, complete-input, and scoring rules. Before a current design
evaluation, review this historical guide and its cases for superseded assumptions too.

A passing quiz supports a comprehension claim for its cases. Adoption also needs
malformed-file tests, concurrent readers and writers, lifetime and value checks, and
matched end-to-end measurements across supported languages and platforms.
