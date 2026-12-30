# ADR-0019: Coherent authored project history

| Field | Value |
|---|---|
| ID | ADR-0019 |
| Status | Accepted |
| Phase | 10C |
| Created | 2026-11-05 |
| Last reviewed | 2026-12-30 |
| Related | APP, ADR-0015 |
| Supersedes | — |
| Superseded by | — |

## Decision boundary

Choose how ordinary externally authored canonical mutations enter undo history. The master plan
prefers one coherent project history and requires the policy to be defined; the 10C work plan
requires settlement before remote authorship is exposed. This internal Application policy introduces
no wire field, native format, shipping dependency or authorization change. Product MCP/CLI migration
remains 10E; no existing V1 tool behavior is silently changed by accepting the policy.

## Alternatives and falsifier

Separate local/remote undo stacks make interleaved dependent edits ambiguous. Selective undo needs a
separately qualified dependency/rebase model. Excluding remote changes would require explicit
pre-execution non-undoable consent and would make ordinary remote edits behave differently from the
same local edit. None of that additional behavior is needed for the canonical transaction model.

The falsifier is an interleaved external transaction that becomes invisible to history, is skipped
by ordinary undo, splits a compound unit, receives a fresh entity identity on restoration or changes
the original commit's recorded origin.

## Decision

Use one ordered project history for all ordinary canonical transactions within an
ApplicationCore-owned lifetime. Its exclusive DocumentRevisionOwner has no mutable accessor;
privileged standalone revision/copy/import planners outside that lifetime do not acquire authority
over the live Application. Import into an open document is an ordinary transaction once admitted as
an Application operation. Local and externally authored requests carry an explicit typed origin at
the trusted Application boundary. Origin records attribution only; it grants no permission. The host
derives the origin from its caller context; a future remote transport must not treat caller-asserted
origin as authentication.

Origin is fixed at canonical operation admission (prepare, begin_gesture, prepare_history or refusal
preparation) and travels inside the opaque preparation with its OperationId. Reservation/publication
and Foreign return accept no new origin and cannot reclassify it. Recording replay returns the
original stored result/origin. For delayed work, the host captures the request's origin when it
accepts the work and carries it unchanged into later canonical admission; a worker, join or retry
context never substitutes its own origin.

A published Complete forward edit contributes one retained before/after transaction, including when
the edit is compound or comes from a finished gesture. A successful nonempty undo/redo moves the applied position
without appending any transaction, even when its result is Complete. Refused, stale, dropped and
no-op work of either origin creates none. A gesture's origin is fixed at begin and cannot be
reclassified by later draft updates. Ordinary undo/redo follows the same applied-prefix order across
both origins; there is no author filter or second stack. Undo/redo receipts carry the origin bound
at their own admission, while retained original commit records preserve the original committing
origin.

Every ordinary canonical operation within the Application-owned lifetime is undoable by this
vocabulary. Origin cannot opt it out. Non-undoable lifecycle operations remain separately declared
before execution; explicit history/asset reclamation changes metadata, not a persisted canonical
document, and is not an ordinary canonical edit. This decision grants no external access to
reclamation controls. Exposing or authorizing those non-undoable metadata requests belongs to the
10E host and must surface their explicit effects.

## Consequences and required qualification

A user's undo may undo an externally authored transaction. An external commit after local undo
replaces the redo suffix, and an external commit makes a local in-progress gesture stale, under the
same rules as any other commit. Frontends can show a transaction's origin, and adapters must surface
refusals/stale state rather than silently refreshing or replaying edits. This choice does not
provide selective-author undo, collaboration merging, principal identity, protocol retries or a
durable audit log. Those require their own contracts before being introduced.

Before exposing origin semantics, qualify local/external interleaving, compound and gesture origin,
stale/foreign/refused work, original-origin preservation on undo/redo and the ordinary runtime
publication path. Current callers using an ApplicationCore-owned lifetime already share one history;
adding explicit attribution must preserve that fact. Native serialization remains unchanged. No
supported frontend contract is claimed migrated until its own consumer gate passes.

## Acceptance

Independent semantic review passes after the Complete-forward-edit and immutable
admission-origin clarifications. The initial read (`pertylizer@3363410e:plans/v2/reviews/phase-10c-origin-policy-initial-review.txt`),
focused read (`pertylizer@3363410e:plans/v2/reviews/phase-10c-origin-policy-focused-review.txt`) and
final read (`pertylizer@3363410e:plans/v2/reviews/phase-10c-origin-policy-final-review.txt`) retain the
findings and repairs; the final read found no blocking defect. Its remaining
non-blocking empty-undo wording received author self-audit. Readers were fresh
Claude Code sessions restricted to Read/Grep/Glob, with MCP/slash commands off
and no delegation. The fast documentation gate is retained in the delivery
quality record (`pertylizer@3363410e:plans/v2/reviews/phase-10c-asset-quality-results.json`).

The policy is accepted. Origin implementation, consumer conformance and phase
exit remain separate 10C obligations. No product migration or native/wire change
is accepted by this record.

Stopping rule: an invisible mutation, ambiguous undo ordering, authorization
bypass or unfillable contract hole blocks acceptance. Optional implementation
detail does not.

## Amendment, 2026-12-30

Edits no longer carry an origin. No frontend showed it, and the only host that made external
edits is removed. The rule of one shared history stands: every edit, local or external, is one
unit in the same undo sequence. The gesture drafts and the rollback to a capture that this
record names are removed too, because no frontend used them.
