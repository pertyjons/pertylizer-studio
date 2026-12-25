# ADR-0035: Atomic Application Operations

| Field | Value |
|---|---|
| ID | ADR-0035 |
| Status | Accepted |
| Phase | 0B/10B |
| Created | 2026-10-21 |
| Last reviewed | 2026-10-21 |
| Related | 0B-04/13/21/22/23/24 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary and readiness

This decision binds canonical transaction publication, concurrency and truthful results. Phase 0B needs this choice for its current contract and migration
inventory, before any canonical implementation starts. The maintainer's answers
are recorded in the decision inbox (`pertylizer@3363410e:plans/v2/phase-00b-decisions.md`). Acceptance here
records that approved direction and its coherent contract; it does not claim
V2 implementation or authorize unrelated existing-contract breaks.

## Evidence

The source audit (`pertylizer@3363410e:plans/v2/reviews/phase-00b-source-audit.md`),
state ledger (`pertylizer@3363410e:plans/v2/inventories/state-ownership.md`),
identity ledger (`pertylizer@3363410e:plans/v2/inventories/identities.md`) and
capability ledger (`pertylizer@3363410e:plans/v2/inventories/capabilities.md`) bound the V1 facts. They are
source/fixture evidence, not executed V2 migration or hardware qualification.

## Options

Best-effort engine sends with reconstruction rollback, or staged canonical mutations. Select atomic canonical mutations; explicit bulk coordination has separate item results.

## Decision

Serialize canonical commits through Application Core with instance-qualified expected revision checks. Stage content, assets, allocation and history together. Failure publishes nothing; stale requests return the actual current revision. Complete/Partial/None describe committed effects independently of diagnostics. Atomic operations never return Partial. Separate runtime activation from document commitment and retain the last valid running plan on compilation failure. Save/history/recovery pin immutable revisions. Referenced deletion refuses unless an explicit typed dependency-handling operation validates the complete resulting document. This includes non-owning editor references: focus, group membership and exposed ports are cleared/updated only by the declared atomic dependency-handling operation, with history effects, never by a silent exception in ordinary deletion.

## Specification update

[spec-application-operations](../specs/spec-application-operations.md) is the normative contract. Exact implementation
schemas and consumer tests remain due at their named first consumer; no consumer
may silently invent a conflicting interpretation.

## Consequences, falsifiers and revisit

- Invalid final compound items, allocation failure or a stale precondition leave content/history/IDs unchanged.
- An older save cannot mark newer edits clean; Export Copy never rebinds the active path.
- 10B supplies concrete operation payloads/validators; 10C chooses history storage. No idempotent retry promise exists without a bounded retention contract.

Revisit when a new consumer cannot meet the contract without a new durable
commitment. A future persisted/wire/API break outside the recorded approvals
still requires the maintainer's explicit approval.

## Review

Fresh read-only Claude semantic/uncommitted review is required before the Phase
0B exit is accepted. Its outcome is recorded in
REV-P00B (`pertylizer@3363410e:plans/v2/reviews/phase-00b-exit-review.md`).
Stopping rule: false factual claims affecting the conclusion, contradictions,
unfillable contract holes and safety/correctness defects block acceptance.

## Coupled opening policy — maintainer-approved 2026-10-21

The maintainer explicitly approved opening structurally/domain-valid authored
content for editing when its compilation or runtime admission fails. Ordinary
open still rejects malformed/unknown data, missing/corrupt assets and invalid
references before replacing the current project. A compile/resource failure is
an editing-only successful open with explicit diagnostics and playback disabled,
not a partial or failed content load. Save remains available for valid authored
content with a compile error. Existing-document edits that fail compilation may
keep that same document instance's last valid plan; a new document may never
inherit the previous document instance's audible plan. Before publishing the
new instance, end/retire the old runtime owner through the existing host protocol;
when compilation/admission has failed, publish a silent editing-only session. Pending compilation remains a separate pending activation observation with no old-project audio. A failed runtime
transition leaves the old authored document published and reports any host
interruption explicitly. No callback/resource ownership promise is weakened.

Open preparation mints/reserves the new instance, stages all fallible resources
and result/history ownership, and reserves the serialized expected old instance/
revision before ending audio. A stale request or preparation failure does not
retire the old runtime. After successful retirement, publication is a prepared
no-fail state swap; any later notification failure reports the actual committed
effect rather than pretending the old document survived. Failed host transition
still preserves old authored content and reports the interrupted runtime.
