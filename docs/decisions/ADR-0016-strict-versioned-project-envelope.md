# ADR-0016: Strict Versioned Project Envelope

| Field | Value |
|---|---|
| ID | ADR-0016 |
| Status | Accepted |
| Phase | 0B/10D |
| Created | 2026-10-21 |
| Last reviewed | 2026-10-21 |
| Related | 0B-03; ADR-0017 |
| Supersedes | — |
| Superseded by | — |
| Current behaviour | See `FORMAT-INV-002` in the [format specification](../specs/spec-project-format-envelope.md): version 3 with a required `publication` field; no decision record |

## Durable boundary and readiness

This decision binds the new native persistence boundary and explicit V1 conversion. Phase 0B needs this choice for its current contract and migration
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

Keep JSON and bundle native writers, or use one strictly versioned ZIP package. Select one ZIP package for every project, including projects without samples.

## Decision

Use format pertylizer-project, integer version 2, and strict closed root fields format/version/document/assets. All native project archive entries use DEFLATE. Reject old/unknown versions, unknown/missing/duplicate fields and malformed values. Keep V1 decoding/conversion separate and preserve its input. Conversion succeeds only for the whole supported input; named unsupported-content refusals cannot become partial successful imports. V2 replaces V1 JSON/bundle writing at cutover.

## Specification update

[spec-project-format-envelope](../specs/spec-project-format-envelope.md) is the normative contract. Exact implementation
schemas and consumer tests remain due at their named first consumer; no consumer
may silently invent a conflicting interpretation.

## Consequences, falsifiers and revisit

- Wrong-version, duplicate/unknown/missing/null fields or corrupt assets must refuse before publication.
- Atomic open preserves the previous project on failure; an explicit salvage flow is separate.
- 10D supplies actual codec, canonical schema and round-trip/rejection tests before enabling the writer/reader.

Revisit when a new consumer cannot meet the contract without a new durable
commitment. A future persisted/wire/API break outside the recorded approvals
still requires the maintainer's explicit approval.

## Review

Fresh read-only Claude semantic/uncommitted review is required before the Phase
0B exit is accepted. Its outcome is recorded in
REV-P00B (`pertylizer@3363410e:plans/v2/reviews/phase-00b-exit-review.md`).
Stopping rule: false factual claims affecting the conclusion, contradictions,
unfillable contract holes and safety/correctness defects block acceptance.
