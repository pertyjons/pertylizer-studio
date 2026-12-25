# ADR-0018: Editor Metadata Persistence

| Field | Value |
|---|---|
| ID | ADR-0018 |
| Status | Accepted |
| Phase | 0B/10A |
| Created | 2026-10-21 |
| Last reviewed | 2026-10-21 |
| Related | 0B-05/19; ADR-0013 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary and readiness

This decision binds persisted editor intent across GUI, headless and remote saves. Phase 0B needs this choice for its current contract and migration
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

Persist every view cache, keep all layout user-local, or retain only deliberate project organization. Select the last.

## Decision

Retain module positions, groups, membership, exposed ports, collapsed intent, analyzer configuration and focused instrument in EditorMetadata with validated references and explicit order. Exclude dialogs, hover, temporary drag state and render caches. Omit V1 canvas_size, reporting that disposition; the source audit finds a saved minimum-size hint with no Scene-rendering reader. Explicitly authored viewport intent remains distinct from this derived extent. Persisted editor edits participate in dirty/history rules.

## Specification update

[spec-project-state-boundaries](../specs/spec-project-state-boundaries.md) is the normative contract. Exact implementation
schemas and consumer tests remain due at their named first consumer; no consumer
may silently invent a conflicting interpretation.

## Consequences, falsifiers and revisit

- Reorder/copy must preserve or deliberately remap all editor references.
- STATE-0032 is Removed; 10A must not silently reinterpret a size hint as camera intent.
- 11 verifies GUI and headless saves of one revision preserve identical editor content.

Revisit when a new consumer cannot meet the contract without a new durable
commitment. A future persisted/wire/API break outside the recorded approvals
still requires the maintainer's explicit approval.

## Review

Fresh read-only Claude semantic/uncommitted review is required before the Phase
0B exit is accepted. Its outcome is recorded in
REV-P00B (`pertylizer@3363410e:plans/v2/reviews/phase-00b-exit-review.md`).
Stopping rule: false factual claims affecting the conclusion, contradictions,
unfillable contract holes and safety/correctness defects block acceptance.
