# Candidate text-based Plasmite design

Research and specify a possible hard cutover to text-based Plasmite. Brandon has
not selected this design for implementation. This workstream owns research,
reasoning, documentation and evaluation design. It creates no production backend.

## Working boundary

- Spend zero effort on backward compatibility, existing-pool migration, old
  readers/writers, transitional APIs or dual-format operation. Historical
  specifications describe the current baseline; they do not constrain the new API.
- Use `codex/text-pool-design` in this isolated Plasmite worktree. Keep the main
  checkout usable. Record source identities for comparisons and commit design
  results on this branch. Do not merge or adopt the format automatically.
- Preserve the ordinary CLI unchanged and keep API changes small and mainly
  simplifying. Brandon permits removing `lite3`/`lite3-raw` input/output modes if this design
  proceeds. Preserve ordinary CLI workflows; do not retain binary conversion
  support as a compatibility project. This UX goal adds no compatibility or migration work.
- Treat append and consumption at the newest end as the usual case. Readers
  follow forward from a saved position; occasional historical lookups should be
  fast. No measured traffic percentages follow from these requirements.
- Support pool sizes across the practical range of supported operating systems
  and address widths. Derive and document a minimum size and meaningful upper
  limits; do not add arbitrary size caps. Keep complete web JSON bundles, tiny
  events and byte payloads in the workload set.
- Choose the index layout through research. The research recommends a front ring of 32-message checkpoints for the
  candidate specification, with newest/follow paths bypassing it. That is a
  research recommendation, not an adopted production layout or measured optimum.
- Preserve useful current guarantees for cooperating Plasmite readers/writers:
  publication of complete records, independent stable snapshots, bounded
  retention, defined slow-reader behavior and explicit durability semantics.
  A hard cutover permits different mechanisms and cleaner APIs.
- External tools that modify a live pool do so outside the supported contract.
  Do not design atomic live `jq` inspection or protection from arbitrary editor
  writes. Keep ordinary Plasmite concurrency correct.
- Treat self-description as a property of the file itself. Describe encoding,
  field meanings, navigation, publication and interpretation without requiring
  Plasmite source or a live website. Keep append-time work small.

## Ergo work register

Epic **HLRGBO** owns this proposed-design workstream:

| Task | Work | Prerequisites |
|---|---|---|
| NSOGYC | Research index layout, placement and sizing | None |
| CKDTAF | Define language-by-operation behavior and hot paths without implementation | None |
| 7DCZ3V | Specify the self-describing UTF-8 file and platform contract | NSOGYC, CKDTAF |
| 6D6C5N | Design the blind Luna comprehension evaluation | 7DCZ3V |

Use `ergo show HLRGBO` in this worktree for the complete task descriptions. All four research/design tasks have reports. The Luna pilot and geometry/fixture
checks ran; no production format has been chosen or implemented.

## Deliverables

| Work | Markdown output |
|---|---|
| Index placement and sizing research | `index-research.md` |
| Top-down behavior and computation/copy ownership across languages | `end-to-end.md` |
| Candidate self-describing UTF-8 format and platform contract | `technical-design.md` |
| Blind Luna comprehension evaluation design | `description-eval.md`, quiz inputs and a separate answer key |

Read the completed [index research](index-research.md), [end-to-end design](end-to-end.md),
[candidate contract](technical-design.md) and [Luna eval design/results](description-eval.md).
The contract remains a proposal. Its retirement/Flush ordering, adapter work,
minimum-size overhead and target-host performance need adoption review. The
illustrative control slots share a 16 KiB page on this host; independent writeback
and power-loss behavior remain unresolved until placement and flush tests. Two
CRC copies alone do not establish that guarantee.

The [worked byte example](worked-example.md) explains a direct lookup.
The [16 KiB reference artifact](eval/pool-16384.jsonl) and larger `eval/pool-*.jsonl`
files are generated stable examples, not outputs of a production writer. They
carry an embedded guide. Models checked 63,624 seeks and 579 artifact facts.
The complete revised-description Luna retest matched 32/32 answers; two truncated
runs are invalid and retained as harness failures.

The self-description draws on [NRRD](https://teem.sourceforge.net/nrrd/format.html),
[FITS headers](https://fits.gsfc.nasa.gov/users_guide/users_guide/node20.html),
[Data Package descriptors](https://datapackage.org/standard/data-package/),
[APE](https://justine.lol/ape.html) and [redbean](https://redbean.dev/2.2.html).
The artifact carries instructions and field meanings; no executable/polyglot
container machinery belongs in this proposal.

## Evidence to use

The independent evaluation lives in `/Users/brandonharvey/src/lite3`:

- `docs/plasmite-task-census.md` and `docs/usage-anatomy.md` define application
  task families. Refresh the source census against current bindings; it is not
  production traffic telemetry.
- `docs/evaluation/indexed-text-pool.md` and `benchmarks/text-pool/` contain the
  runnable indexed text prototype and its explicit feature gaps.
- `docs/evaluation/index-only-groundwork.md` separates message addressing from
  field navigation and records five-language and native-byte experiments.
- `docs/evaluation/plasmite-platform-direction.md` explains the product goal:
  callers supply native values under documented JSON semantics, with bytes as
  an explicit extension. They need not possess JSON text before calling.

Within this checkout, use the current `spec/`, `docs/record/architecture.md`,
`docs/performance/language-interfaces.md`, binding reports, cookbook, code and
tests. Older proposals and measurements describe their pinned sources; check
current code before labeling a behavior current.

## Current robustness baseline

At source commit `ade14049e99fb71a7417ee42bfa940470cb18d10`, the storage writer
uses exclusive locking, writes record contents and a commit marker before
publishing the header, and offers Fast and Flush durability. Acquired messages
own stable snapshots. Tails offer continue/error policies when old messages
have expired; an error identifies missing history.

Current tests cover interrupted publication phases, refusal to expose an
unpublished record, a Flush acknowledgement followed by forced process
termination, flush failure reporting, and stable snapshots during independent
writer overwrite. Source/test inspection establishes these existing mechanisms;
this planning turn did not rerun them or certify all power-loss conditions.

The text prototype's dirty-file refusal is weaker than a complete implementation
of that baseline. Prior warnings described prototype work still required; they
did not identify a defect in current Plasmite.

## Review boundary

The completed tasks should supply a clear design and a body of evidence for a
human go/no-go decision. A passing documentation quiz demonstrates that a reader
can understand the file; it does not establish concurrency correctness, crash
safety or performance. No compatibility work belongs in that decision packet. Current implementation
and release remain on main; all changes here concern the proposed design.
