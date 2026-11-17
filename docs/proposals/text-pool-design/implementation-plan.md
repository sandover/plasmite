# Implement the text-based Plasmite design

Ergo epic **EJKH47** contains 23 tasks. The focused experiments have resolved the
performance-sensitive choices. The next task settles one current contract; later tasks
build the shared message and pool paths, port the user-facing interfaces, and finish
with cross-boundary checks, measurements, and a repository audit. Work stays on
`codex/text-pool-design`. No production implementation has started.

## Keep the cutover simple

Build one current text implementation. Spend zero effort on old pool readers, migrations,
versioned legacy symbols, compatibility aliases, protocol negotiation, or dual formats.
Keep ordinary CLI workflows and JSON/YAML presentation. Remove Lite3-specific modes.
Keep APIs familiar and simplify representation-specific requirements.

Preserve correct ordinary publication, cooperating threads/processes, stable snapshots,
and graceful corruption errors. The OS and user own protection from power failures.
Add no journal, redundant storage, extra retirement flushes, automatic repair, or
power-failure test campaign.

## Build in useful stages

The [focused experiments](preflight-results.md) select one shared validation/projection
call, result-specific construction, Go-owned acquired snapshots, and append receipts.
JavaScript captures source values once and chooses its private emission path from their
shape. The file uses 256-byte controls, a state-free 180-byte prefix, and a fixed text
wake hint. These results choose initial paths; they establish no production performance
or adoption verdict.

Then settle the current value, file, API, and wire examples. Checked text messages and
file creation can then proceed independently. Append joins them; acquisition and following
provide the working pool. The Rust API, transports, C interface, and language adapters
build on that shared behavior. Their own tests and documentation move with them.

The index comparison and file-guide evaluation use the working pool while interface work
continues. Keep one selected layout in production. The initial spacing of 32 and 16 KiB
minimum provide a concrete baseline, not a menu of permanent alternatives.

Task boundaries describe useful results. An owner can update shared call sites mechanically
when needed to compile focused checks. Leave the remaining feature behavior to its owning
task; introduce no old-format shim to preserve an obsolete interface.

## Tasks and dependencies

Ergo owns the task bodies and live state. Read a task with `ergo show ID` from this
worktree. Each dependency below names a result the task needs; independent tasks can run
in parallel.

| Task | Outcome | Needs |
|---|---|---|
| X3IMD5 | Resolve complete-path performance choices before freezing the contract | — |
| XUDZFV | Finalize the shared text contract and current conformance examples | X3IMD5 |
| QA756L | Implement checked UTF-8 messages and immutable field views | XUDZFV |
| RWNEOC | Create and open self-describing text pool files | XUDZFV |
| O64FOD | Append and retire text records under the normal writer lock | QA756L, RWNEOC |
| RNWAVF | Acquire, seek, and follow checked text messages | O64FOD |
| Q2J3OO | Move the Rust API and typed codecs onto text messages | QA756L, RNWAVF |
| 7BFBME | Replace remote message paths with one text protocol | Q2J3OO |
| PE3VMV | Carry JSON values through UDP feed and follow | Q2J3OO |
| 6QHVVU | Deliver the C interface for text messages and builders | Q2J3OO, PE3VMV |
| OTHG5F | Keep ordinary CLI workflows on the text implementation | Q2J3OO, 7BFBME, PE3VMV |
| IPGWW5 | Deliver Python values and views through the text core | 6QHVVU, 7BFBME |
| 7NYDPT | Deliver Go-owned text views and typed results | 6QHVVU, 7BFBME |
| 7CN2RR | Deliver JavaScript values and native text views | 6QHVVU, 7BFBME |
| 2ASQN2 | Deliver the same text interface in portable Node and browsers | 7CN2RR |
| GIP5XP | Move MCP, browser inspection, and service examples to the new model | OTHG5F |
| 24RCZR | Measure and select checkpoint placement and spacing | RNWAVF |
| 3KDHLO | Verify that a new pool explains itself to an independent reader | 24RCZR |
| 2KYQF4 | Remove the remaining Lite3 dependency and build current artifacts | OTHG5F, IPGWW5, 7NYDPT, 2ASQN2, GIP5XP, 3KDHLO |
| XAX7TT | Check the text contract across languages, processes, and platforms | 2KYQF4 |
| ITYAJV | Measure complete user tasks across the new language paths | 2KYQF4 |
| EAATUY | Audit every active document, comment, test, and infrastructure surface | XAX7TT, ITYAJV, 3KDHLO |
| 5QW7AH | Verify and hand off one coherent text-based implementation | EAATUY |

## Finish with current evidence and current guidance

The early research chooses paths; the final measurements judge the packaged result.
Every component task must preserve the whole-path reasoning: checked writers need no
redundant parse, result construction follows the caller's request, prepared owners
cross internal boundaries without repeated checking, and the pool lock contains no
user conversion. The append task clears only expired bytes outside the new record.
Language and transport tasks count crossings, actual copies, retained capacity, and
thread scheduling rather than assuming an abstraction boundary requires another pass.

**EAATUY** performs the requested full audit. It inspects and fixes prose, code
comments, Rust/C/Python/Go/Node API documentation and declarations, examples, diagrams,
fixtures, tests, generators, task recipes, CI, cross-compile lanes, package contents,
notices, and release infrastructure. The coverage record must explain every retained
historical surface. Cross-platform interoperability remains useful; old-version
compatibility remains out of scope.

The packaging task builds local candidate artifacts. Cross-language/platform checks and
complete-task measurements then establish what those artifacts do. The final audit
fixes remaining cross-repository contradictions; the handoff runs the required updated
gates and rechecks any affected evidence. Reuse valid focused results throughout.

The final handoff reports the candidate commit, artifacts, correctness evidence, unavailable
lanes, size/performance tradeoffs, and a readiness recommendation. It does not merge, tag,
publish, or decide adoption.

## Sources and review

The backlog follows the [overview](README.md), [message journey](end-to-end.md),
[exact contract](technical-design.md), [index research](index-research.md),
[description evaluation](description-eval.md), [optimization study](optimization.md),
the [focused decisions](preflight-results.md), and [Astra design review](astra-review.md).
The source baseline is `9459b22`. Existing language-interface work is complete; unrelated
Pi installation/support tasks remain untouched.

Astra reviewed the full draft and its source dependencies. The
[backlog review](implementation-review.md) records the accepted corrections: preserve
metadata through complete-message pipes, preserve browser payload numbers, exercise
installed portable packages, and evaluate the guide before building artifacts.
That review covered 22 tasks and 36 dependency edges. The subsequent optimization
analysis adds X3IMD5 before the contract task and strengthens 13 task bodies.
The same review record covers Astra's focused review of those additions and the
decoder-semantics and producer-choice corrections we incorporated.
The current graph has 23 tasks and 37 dependency edges.
X3IMD5 is done. XUDZFV is ready; the remaining 22 tasks cover the contract and
implementation. Ergo owns their live state. The selected paths
leave packaged measurements, real cooperating-process checks, minimum-runtime checks,
the current-guide comprehension evaluation, and the full audit in their existing tasks.
