# Astra review of the implementation foundation

Astra found the chapters clear and consistent as a conceptual explanation. It identified
two gaps that could make implementations disagree: wrap placement and missing-history
behavior while the pool is empty. We resolved those gaps and three related
clarifications before treating the current contract as implementation input.

The review used `gpt-6-astra` at high reasoning effort on commit
`d6a13923b84b5180259ce3981055367b52114e84`. The reviewer read all six chapters and
relevant pinned source and fixtures without editing files or running builds. It could
inspect both Plasmite and Lite3. The review excluded power-loss prevention,
compatibility work, and new automatic repair machinery.

## Changes from the review

| Finding | Verified consequence | Change |
|---|---|---|
| P1: placement and ring-end gaps | “Short” leaves a valid large whitespace gap ambiguous; writers need a precise retirement footprint | Define fit-or-wrap placement, retire the prefix that frees the write span and skipped suffix, clear that suffix, and bound traversal |
| P1: an empty retained range with a nonzero newest counter | A follower expecting 151 with oldest=0 and newest=180 has already lost 151–180 | Error reports that range immediately and stops; Continue waits for a sequence beyond newest. An implicit new follower remains unanchored until its first observed message |
| P2: whole-file JSON after interruption | A shorter later append can leave an unpublished partial fragment outside retained history | Limit generic whole-file parsing to intact objects and whitespace; use validated controls and record addresses for retained extraction. Preserve unrelated bytes |
| Shared-handle thread coordination | One thread can release a file lock that another thread on that handle still needs | Preserve the existing local snapshot guard and writer ownership alongside cross-process locks |
| Nesting-depth root | Counting from data instead of its enclosing message body changes the accepted limit | Name the complete body as depth zero, data as depth one, and show the accepted/rejected boundary |

These changes keep the existing mechanisms and make their behavior explicit. Immediate
empty-pool gap reporting follows from the controls: the entire range is already known to
have expired, so a future message supplies no needed evidence. The strict follower stops
on a gap, matching the pinned API's existing behavior.

The depth choice also matches `MessageView::encode` in `src/view/ser.rs`: it places data
at depth one. The snapshot-guard requirement comes from `src/core/pool.rs` near
`read_lock`, which explains the shared open-file-description lock lifetime. The
placement and suffix-clearing rules match the geometric reference model; the live
implementation can use end positions and retired-record headers rather than copy the
model's full retained-list scan.

We also filled in the new-file state: empty checkpoint entries, both controls at
generation zero with a valid next-write position, and first sequence one. We made the
default follower start explicit from the pinned cursor: first observe the oldest
available message and report no history gap before that starting boundary. These are
small author clarifications alongside the review findings.

## What remains open

Astra recommends measuring checkpoint placement and spacing, Go's position-table
construction, and byte-heavy paths. Those choices remain open. The review found no
incorrect byte claim in the worked example; we independently rechecked its addresses,
58-byte and 85-byte bodies, and allocated widths.

Astra performed a focused follow-up review and confirmed closure of all five findings
and the creation/default-follow clarifications. It caught one wording error in the new
wrap example: the skipped span before the write has 3,328 bytes, but only 1,792 bytes
remain as whitespace afterward. We corrected that wording and checked both counts. Astra
found no other material regression in the revised passages.

The revisions have checks for their arithmetic and examples. They do not constitute a
running storage implementation, a new Luna evaluation, or an adoption decision. The
saved pilot remains attached to its historical description.

## Original reviewer assessment

The following assessment records the review of `d6a1392`, before our corrections. Line
references identify that source version.

> The chapters give a sound conceptual foundation, but the exact contract needs two
> small additions before implementation: explicit wrap placement and empty-range
> follower behavior. The reading order works, the ownership model stays consistent,
> and the documents distinguish historical evidence from current claims. I found
> no incorrect byte claim in the worked example.

Astra's prioritized revisions were:

1. Specify wrap placement and a trailing whitespace gap without a size qualifier
   (`technical-design.md:261,276`; geometric model `eval/index-model.py:47–54`).
2. Settle empty-range Continue/Error behavior
   (`technical-design.md:278,304`; pinned cursor `src/core/cursor.rs:129`).
3. Qualify whole-file JSON parsing after interrupted writes
   (`technical-design.md:24,282,364`).
4. Preserve shared-handle thread protection
   (`src/core/pool.rs:659`).
5. Name the depth-count root and show a boundary case
   (`technical-design.md:46`).

Astra also confirmed that the documents already explain independent snapshots, complete
acquired-body validation, stale-checkpoint checks, corruption errors, and OS flush
completion without power-loss promises.
