# Does the description let another reader use the file?

**Design a source-limited, answer-key-blind Luna quiz with exact operation results.
The pilot's first complete attempt passed 20/24. After clearer geometry/counting
examples and an unambiguous answer shape, a fresh complete-input attempt passed
32/32, including eight held-out questions. Two truncated-input runs are invalid.**

This evaluates comprehension of a proposed description. It proves no runtime,
concurrency, durability or performance property. It does not adopt the format.

## Inputs and separation

Freeze the candidate description and hash it. The reader receives only that
text, quiz questions and explicit case inputs such as the file size, selected
control/checkpoint rows or exact file bytes. Do not provide source code, chat
history, AGENTS files, other reports, an answer key or hints. Each evaluated
attempt starts a fresh Luna session. Keep the key and scoring outside its input.

Use `gpt-6-luna` or record the exact available Luna identifier before a later run;
never silently substitute another model. Record effort/settings and unknown
sampling/model-build fields. The pilot used medium reasoning and service defaults;
temperature, exact served build and token cost were not exposed. It did not set
an invented temperature or claim provider-side tool isolation.

A preferred runner submits the full text directly with tools disabled. The
pilot used a fresh no-history agent with one permitted `cat` read of a detached
/private/tmp prompt for delivery, then no authorized tools. This keeps source
out of the evaluator's input but relies on instructions, not sandbox enforcement.
Require full-input delivery: both nested command and orchestration output limits
must exceed the input. If any layer truncates, stop and mark INVALID_INPUT. Do
not score a partially delivered description as a documentation failure. The
complete pilot retest requested 20,000 command output tokens and 24,000 wrapper
output tokens. Preserve the exact frozen prompts, not just paths to mutable docs.

## Question design

The initial 24 cases test derived geometry, minimum size, exact checkpoint/address
lookup, header count, wrap, UTF-8 byte length, publication bounds, control selection,
slow-reader policies, snapshot lifetime, bytes/literal strings, pointer escaping,
validation of discarded duplicates, stale hints, notification fallback, Flush
retirement ordering, header CRC normalization, unknown outcomes and newline rules.
The additional eight cases change file geometry/targets and test conflicting
controls, invalid body CRC and filter/gap ordering.

Use short exact outputs for objective results, including explicit JSON object
shapes when keys matter. Ask some explanations in a later qualitative suite,
but do not let fluent prose compensate for an incorrect address or skipped gap.
For novel operational cases, include only necessary raw facts. Do not include an
answer-bearing explanation in the question. Questions may require applying a
rule rather than merely quoting it. The description itself should teach the
rule; worked examples are legitimate documentation, not answer-key leakage.

The ready [artifact-only questions](eval/artifact-questions.json) and separate
[artifact key](eval/artifact-key.json) add nested extraction, chronology/retention,
missing controls, generic-tool limits and unknown application units. They use
only the embedded guide and explicit record inputs. That suite has not run;
the pilot tests the full technical description, not that narrower source.
Build a public-only prompt with `python3 eval/assemble-input.py artifact` from
this directory (or `retest` for the frozen full-description suite). Submit it in
a fresh Luna session with tools disabled and save the exact answer/settings.
This path requires no privileged repository knowledge in the evaluator.
Avoid testing manual CRC arithmetic over kilobytes as a proxy for comprehension;
provide checksum validity when the question concerns control selection.

## Independent ground truth

`eval/index-model.py` uses geometric overlap rather than a ring free-space
formula to determine retained records. It checks 63,624 checkpoint walks against
actual generated record locations and the 31-earlier-header bound. It verifies
geometry from 16 KiB through 2^63-1 analytically, allocating only small fixtures.
`eval/check-artifacts.py` separately locates physical JSON rows, checks 579 CRC,
address and value cases, and compares retained bounds with actual bytes. The CRC
helper has the standard 123456789=e3069283 check. These checks share a CRC routine;
their independence concerns geometry/traversal, not a second CRC implementation.
Neither is a production storage engine or a crash simulator.

`eval/make-quiz.py` derives concrete checkpoint facts from the actual fixture and
writes separate question/key files. An author reviews each key before execution.
Record key corrections separately from description corrections; never silently
change ground truth to accept an answer. Detect missing/extra ids and wrong JSON
types. Compare semantic JSON results; ordering of object keys does not matter.
A required failure is a signal to inspect the explanation, design, question or
oracle. Label the cause, revise, and use a fresh evaluator. Requesting
UNSPECIFIED is preferable to fabrication; it still reveals a design/document gap
when the operation should have been specified.

## Pilot evidence and corrections

| Attempt | Delivery | Result | Interpretation |
|---|---|---|---|
| Initial v1 | Complete, default output limit reported without truncation | 20/24 | Incorrect geometry propagated to wrap answer; off-by-one header count; Q21 answer-shape ambiguity |
| Held-out v1 | Truncated at 4,000 output tokens | Invalid (8/8 answers happened to match) | Harness defect; exclude score |
| First v2 retest | Truncated at 5,000 output tokens | Invalid (31/32 answers matched) | Harness defect; excluded. Missing header-CRC normalization text explains UNSPECIFIED |
| Complete v2 retest | Full input, explicit larger limits, fresh session | 32/32, including 8/8 held-out | Explanation readable for these cases; no broader guarantee |

The description now expands F=32768 into N=4, ring_start=10752 and R=22016.
It states that headers 128 through 150 inclusive are 23 earlier headers before
151. Q21 now requests an object with named fields; the v1 question failed to
specify that answer shape. Held-out geometry and targets differ from the worked
example. Earlier answers and keys never entered the complete retest prompt.
The evaluator sessions were separate, although the author saw all keys; a larger
future trial should assign a reviewer to preserve an untouched hold-out set.

Frozen v1/v2 descriptions and prompts, raw answer objects, input hashes, audits
and scores live in `eval/`. Agents used the instructed source limits; the pilot
has no API-level audit of every possible side channel. Do not inflate this into
an adversarial isolation claim. The same model, effort and clear input limits
should make later comparisons reviewable, not guarantee deterministic answers.

## Run and revision policy

1. Freeze description, quiz, key and source identity. Independently check exact
   byte facts; measure input length before sending.
2. Create a fresh Luna session. Supply only the frozen description and case
   inputs; ensure complete delivery or mark the attempt invalid.
3. Save raw output, settings, token/cost data if exposed, and delivery audit.
4. Score required cases. Any failure triggers diagnosis and an explicit
   document/design/question/oracle correction, not an improvised hint exchange.
5. Reevaluate in a new session, including held-out variants. Keep every earlier
   attempt. A pass permits a comprehension claim for those cases only.

Bound the initial trial to four evaluator sessions, plus transport-only audits.
If the fourth fails, preserve the remaining failure and recommend the next
specific revision; do not keep sampling until a green answer appears. A later
runner should enforce an explicit token/cost cap supported by its provider.
Adoption still requires implementation tests, platform fault injection, lifecycle
and value conformance and matched end-to-end measurements.
