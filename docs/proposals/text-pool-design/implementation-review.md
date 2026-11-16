# Astra review of the implementation backlog

Astra reviewed the complete 22-task backlog and its dependencies, then checked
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
