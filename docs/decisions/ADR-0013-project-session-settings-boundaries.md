# ADR-0013: Project, Session and Settings Boundaries

| Field | Value |
|---|---|
| ID | ADR-0013 |
| Status | Accepted |
| Phase | 0B/10A |
| Created | 2026-10-21 |
| Last reviewed | 2026-10-21 |
| Related | 0B-01/05/13/19; ADR-0018 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary and readiness

This decision binds persisted state ownership and all frontend/save consumers. Phase 0B needs this choice for its current contract and migration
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

Keep engine/GUI save overlays, or make one canonical authored document. The latter removes source-dependent saving.

## Decision

Project Core owns authored content and EditorMetadata; Application Core is the sole mutation/history authority. Runtime session, user preferences, host/service policy, jobs and telemetry remain separate. Retain the already approved focused instrument and transport loop in the document; keyboard octave is a user preference and solo is session-only. Authored glide/portamento is musical content. Report V1 field dispositions during conversion. A project never grants host access.

## Specification update

[spec-project-state-boundaries](../specs/spec-project-state-boundaries.md) is the normative contract. Exact implementation
schemas and consumer tests remain due at their named first consumer; no consumer
may silently invent a conflicting interpretation.

## Consequences, falsifiers and revisit

- A headless save requiring GUI data falsifies canonical ownership.
- Observation changing authored content or a restored held note/device connection falsifies the state boundary.
- 10A supplies complete typed schema/coverage; 10C implements save/history/recovery; 10D verifies conversion reports.

Revisit when a new consumer cannot meet the contract without a new durable
commitment. A future persisted/wire/API break outside the recorded approvals
still requires the maintainer's explicit approval.

## Review

Fresh read-only Claude semantic/uncommitted review is required before the Phase
0B exit is accepted. Its outcome is recorded in
REV-P00B (`pertylizer@3363410e:plans/v2/reviews/phase-00b-exit-review.md`).
Stopping rule: false factual claims affecting the conclusion, contradictions,
unfillable contract holes and safety/correctness defects block acceptance.
