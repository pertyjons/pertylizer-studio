# ADR-0015: History representation

| Field | Value |
|---|---|
| ID | ADR-0015 |
| Status | Accepted |
| Phase | 10C |
| Created | 2026-11-05 |
| Last reviewed | 2026-11-05 |
| Related | EVD-0029, APP |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

History determines which immutable document and asset owners must survive undo, save/recovery,
compilation and runtime jobs. Retain whole-transaction undo/redo, fresh restoration revisions and
non-decreasing entity and Script-name floors. This decision selects an in-memory representation and
admission policy, not a serialized history format, product memory default, remote-author policy or
GC. No persisted or protocol contract changes.

## Options

1. Typed inverses per operation could reduce scalar-edit retention, but need
   qualified inverses for the complete creation/deletion/reference vocabulary.
2. Before/after domain fragments could retain only changed records and their
   reference closure, but need restoration rules across all roots and floors.
3. Persistent document structures could share unchanged editable substructure;
   the current model does not provide general persistent collection sharing.
4. Bounded complete-document snapshots share immutable assets and preserve the
   existing qualified restoration path, accepting duplication of unchanged
   authored records and their encoding.

Only option 4 is implemented and measured. No memory or speed superiority over unbuilt alternatives
is claimed.

## Decision

Select option 4 with the qualified retained backing admission implemented in
`9dc5cb01bfa0a8c0c25d22ad08522b245b2205a7`.

`history_units` bounds retained whole transactions. Construction reserves the
entry array once. `history_bytes` separately charges its full capacity, every
entry's affected-reference capacity, and both before/after snapshot storage
quotes. Snapshot quotes include typed backing and encoded document bytes.
Every pin independently charges its reachable owners, including shared PCM;
inline handles are also overcharged alongside the entry array. This deliberately
conservative charge grants no sharing credit and is not unique retained memory.
It does not copy immutable asset bytes. The independent still-admitted payload budget remains in force. Explicit orphan
collection can end admission only after final exclusive release; pinned objects
receive no budget credit.

`restoration_bytes` separately admits the current capture, including actual
allocation/Script-floor reconciliation. Forward edits and restorations check
it in preparation and reservation. Undo/redo retains all original history
entries. Forward edits charge the retained prefix and new entry; the redo suffix
is discarded only after successful publication. Refusal preserves canonical
content, identity floors, position and redo. The history grant is post-publication
retention, not a transient peak bound while old and new captures coexist.

Existing encoded-document, logical preparation and admitted-asset limits remain independent. An
insufficient current-capture grant may refuse a larger historical restoration. A full history still
permits undo/redo and valid branch replacement when their separate grants suffice.
Saved/recovery/external preparations and compiler/runtime/job captures retain separate host
ownership and budgets. These grants exclude allocator overhead and RSS. Snapshot quoting uses the
supported-build Arc model and its allocation witnesses.

No automatic eviction or asset collection is implied. Reclamation must preserve all
current/history/save/recovery/compiler/runtime/job asset owners and retain stable saved-state
identities before it is introduced.

## Evidence and acceptance prerequisites

The admission qualification (`pertylizer@3363410e:plans/v2/phase-10c-retained-admission.md`) retains the complete repository
gate, affected repair rechecks and independent read-only reviews. The final production read found no
blocking defect. Exact grants and one-byte-under refusals cover initial capacity, forward history,
nonempty prefix/redo branch replacement and actual undo/redo candidates. Script-name and
entity-floor refusals, reconciled Script restoration, full physical capacity, shared assets and
allocation-free publication are also tested.

The complete candidate was committed before EVD-0029's
rerun (`pertylizer@3363410e:plans/v2/evidence/phase-10c/EVD-0029-history-retention.md`). The collector verified all measured
source hashes against that unchanged revision before and after running. All 27 cases repeat three
times with identical complete observations, and both asset drop orders pass. Lifecycle net backing
returns to zero. At 2048 notes and 32 edits without PCM, added bytes per edit are 610,024 B against
an open-owner 618,728 B (98.59%, above the 80% indicator). That result characterizes the tested
full-snapshot cost, not typical workloads.

The ordered prerequisites are now:

1. Qualified admission and restoration allowance: complete.
2. Complete candidate committed at the exact revision above: complete.
3. Committed-source collection, normalized result and independent semantic read:
   complete. The focused read (`pertylizer@3363410e:plans/v2/reviews/phase-10c-storage-focused-review.txt`)
   found no blocking issue after the charge/measurement attribution repair.
4. Decision accepted and APP/current authorities reconciled. This is storage
   acceptance only, not Phase 10C exit.

## Consequences and revisit condition

Small scalar edits can retain a full typed document and its encoding. The fixed entry array is paid
at open. Restoration may retain an additional unshared current snapshot; it has a separate grant.
Shared PCM still consumes one actual payload, even though the conservative quote may charge it many
times.

That overcharge directly limits editing depth. With N retained entries whose two pins each reach the
same PCM payload of size P, the payload component alone charges 2 × N × P, although the actual
payload is shared once. For example, 32 such entries reaching an 8 MiB payload charge at least 512
MiB for that payload, before typed/encoded backing and metadata. This is arithmetic from the policy,
not an observed charge in EVD-0029. At the history tip, exhausting the grant refuses new forward
edits; it does not evict entries or promise additional editing depth merely because unique live
bytes are small. Undo/redo and branch replacement remain subject to their actual grants. EVD-0029
records actual requested backing with permissive grants and does not measure this charge or qualify
a product budget/depth. Accepting this conservative policy is a deliberate simplicity tradeoff,
supported separately by code review and admission tests.

The separate current/restoration quote also reaches visible PCM. Its grant must cover that payload
as well as typed/encoded backing, in addition to the separate still-admitted payload budget and
per-history-pin charges. All three grants can therefore charge the same physical payload; none is an
RSS or unique-byte claim.

Revisit when representative projects cannot retain useful history depth within a selected product
budget, or preparation cost becomes unacceptable. Measure fragments or persistent structures against
the same restoration and asset-owner controls before replacing the implementation.

Stopping rule: a false conclusion-affecting premise, ownership/identity hole, unsound charge or
inadequate evidence blocks acceptance. Optional implementation detail does not. Storage acceptance
does not complete other 10C obligations.
