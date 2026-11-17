# Astra review of the implementation backlog

Astra reviewed the earlier 22-task backlog and its dependencies, then checked
our revisions. It found no missing major consumer, no dependency cycle, and no
need to split or merge the tasks. Its follow-up confirmed closure of every
material finding. The backlog is ready for future implementation; planning has
not started that implementation or authorized adoption or publication.

The review used `gpt-6-astra` at high reasoning effort. It inspected the draft
Ergo epic **EJKH47**, the design documents, and relevant source at `9459b22`
without editing files or running builds. The first graph had 37 edges. The
revised graph has 36 after adding a prerequisite and removing two unnecessary
edges.

## Preserve values across the seams

The review found three places where existing behavior could make a superficial
port pass tests while changing a message's meaning:

| Finding | Source evidence | Backlog correction |
|---|---|---|
| Complete-message parsing and presentation currently preserve tags alone | `src/cli/feed_support.rs:25–41,61–91`; `src/interface_wire.rs:45–70`; `src/api/message.rs:811–829` | XUDZFV defines optional meta.types and application metadata in complete envelopes. Q2J3OO preserves that metadata through forwarding and retagging. OTHG5F requires native bytes to survive JSON and YAML pipe round trips |
| Browser inspection and append can round payload numbers | `scripts/ui_smoke.cjs:93–99`; `ui/common.js:13–17`; `ui/pool.html:1244–1248` | GIP5XP must preserve 9007199254740993, signed integer bounds, and negative zero through display, JSON copy, and append, and replace contradictory assertions |
| Existing portable-package smoke checks do not exchange a message | `scripts/node_remote_only_smoke.sh:54`; `scripts/node_pack_smoke.sh:96` | 2ASQN2 and 2KYQF4 require an installed tarball with native payloads absent to append and acquire selected/native results from a local current server, preserving an exact integer and bytes |

We verified those findings against the pinned source before changing the tasks.
The fixes preserve ordinary CLI syntax and presentation while carrying the new
value semantics consistently. They require no additional interface framework.

## Make the execution order match the evidence

We added **3KDHLO → 2KYQF4** so the embedded-guide evaluation finishes before
candidate artifact builds. We removed the now-transitive **24RCZR → 2KYQF4**.
Later edits to evaluated guide text or file rules invalidate affected evidence;
the owner must rerun the affected cases within the bounded allowance or report
that evidence stale.

We also removed **2ASQN2 → GIP5XP**. The repository UI uses its own scripts and
HTTP endpoints; it does not consume the Node package. Its CLI dependency already
supplies the required core and transports. Sharing a parser remains an ordinary
implementation choice, not a reason to serialize these tasks in advance.

The root Rust crate compiles ABI, API, view, MCP, and wire modules together.
Portable Node directly imports shared source, and native Node links libplasmite.
QA756L and 6QHVVU now name those dependents and require the root crate to compile
for every claimed focused result. Owners can make necessary mechanical changes
at shared call sites. Portable behavioral acceptance stays with 2ASQN2. This
keeps the task outcomes useful without inventing a temporary compatibility layer.

## Keep acceptance honest

ITYAJV now distinguishes creating a message from creating a pool. It must compare
matching inputs, requested results, checking, and ownership, and report workloads
separately rather than invent production weights.

The handoff explicitly checks actual required outcomes. Ergo treats a failed
dependency as structurally finished; a required failed, unavailable, or stale
result still means the candidate is not ready. The final audit can fix findings,
and the handoff must recheck any evidence those fixes affect.

The review confirmed that EAATUY owns both inspection and fixes across active
docs, API references, declarations, comments, tests, generators, CI, package and
release infrastructure. It also confirmed the notification task's ownership of
removing the mapped binary progress word and the target matrix's current-format
interoperability coverage.

## Follow-up verdict

After reading the revised task bodies and dependency graph, Astra reported:

> The revised backlog closes all findings from my review. I found no remaining
> material gap in these changes.

Astra also confirmed that this verdict approves the plan's readiness for
implementation work. It does not approve an implementation, adoption, merge,
or publication. The [plan](implementation-plan.md) lists the task IDs and their
dependencies; Ergo owns their current bodies and state.

## Subsequent optimization planning

The [complete-path study](optimization.md) adds an earlier research task, X3IMD5,
before the contract task and strengthens 13 task bodies. The current graph has 23
tasks and 37 edges. It brings consequential performance choices ahead of the contract
freeze and keeps final packaged-candidate measurements in their existing place.
The review and verdict above describe the earlier 22-task graph.

Astra then reviewed the optimization study, changed design chapters, current task
bodies, and source evidence. It confirmed the early research task's placement and the
uncovered-byte clearing rule. It found two material corrections, which we incorporated:

- The Node task still mandated a private JS string while preflight now chooses its
  producer algorithm. It now requires independent UTF-8 bytes through the selected path.
- Standard decoder comparisons needed explicit duplicate-winner and native-byte work.
  The study and affected tasks now require duplicate scalars and ancestor objects,
  marked bytes beside identical unmarked strings, and user decode hooks. They count
  the adapter work needed to make a standard decoder obey those rules.

We also incorporated its two task-clarity suggestions: unresolved consequential choices
keep the early task incomplete unless it explicitly selects the baseline with reasons;
the append task's original paragraph now specifies uncovered clearing directly. Astra
found no missing major whole-path opportunity. Its review supports the research and
implementation plan; it supplies no measurements for a text implementation.

Planning checks found an acyclic 23-task graph with 37 edges and only X3IMD5 initially
ready. Local links and the stated byte arithmetic check out. A scratch calculation
checked final-byte equivalence for uncovered clearing across 9,860 aligned fit/wrap
cases; it tests the interval argument, not a runtime pool implementation. Existing
Ergo log prefixes and frozen evaluation files remain unchanged. This revision changes
planning documents and backlog entries, with no runtime implementation changes.

## Focused experiments and selected paths

The [experiment report](preflight-results.md) resolves X3IMD5. Astra reviewed the
capsules, final raw results, current artifact, design changes, and revised Ergo bodies
without running more builds or experiments. We incorporated these corrections:

- The embedded guide now defines K/N from its layout fields and starts at tail when
  a checkpoint precedes oldest. It also supplies the exact record prefix. We regenerated
  the artifact and reran the independent Go checker. The provenance record preserves
  the initial files and pins the corrected guide and checker output.
- Report tables now use medians from the final saved trials. The technical contract
  distinguishes the current artifact from frozen historical quiz files.
- Wake results describe serialized broadcasts; the probe waits for all readers before
  each next publication. The 50 ms limit governs requested waits, while OS scheduling
  can extend elapsed time. Store-byte counts describe source operations; they measure
  neither executed stores nor hardware traffic.

Astra's closure check verified the guide, artifact, hashes, medians, and selected paths
across the task bodies. It found no remaining material correction and confirmed that
X3IMD5 can close. Its verdict permits XUDZFV to consolidate the contract; it supplies
no production correctness, platform, or adoption verdict. The remaining tasks still
own real cooperating-process checks, target/runtime checks, the current-guide
comprehension evaluation, and packaged performance.
