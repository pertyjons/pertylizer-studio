# ADR-0017: Canonical Embedded Assets

| Field | Value |
|---|---|
| ID | ADR-0017 |
| Status | Accepted |
| Phase | 0B/10D |
| Created | 2026-10-21 |
| Last reviewed | 2026-10-21 |
| Related | 0B-03/13; ADR-0026 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary and readiness

This decision binds asset identity, source custody and deterministic recovery. Phase 0B needs this choice for its current contract and migration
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

Depend on external host paths, embed regenerable caches, or embed canonical source assets. Select canonical source assets; caches are never the only source.

## Decision

Content-address exact canonical bytes using SHA-256. Canonical PCM uses the explicitly specified finite float32 little-endian format with rate/channels/frame count in its header; optional opaque source bytes are separately typed assets. Embed all referenced assets and reject missing/corrupt content. Preserve authored descriptions and source provenance as inert metadata; never interpret provenance as a permission or automatic file lookup. Save/history/recovery retain immutable assets until all owning snapshots/jobs/history have released them.

## Specification update

[spec-project-format-envelope](../specs/spec-project-format-envelope.md) is the normative contract. Exact implementation
schemas and consumer tests remain due at their named first consumer; no consumer
may silently invent a conflicting interpretation.

## Consequences, falsifiers and revisit

- Changing byte interpretation without changing canonical bytes or encoding is forbidden.
- Equal digests with unequal bytes refuse; source metadata cannot become executable/host access.
- 10D verifies PCM bits, metadata, digest/length/header validation, limits and asset closure. 10C/10D own retention and GC implementation before use.

Revisit when a new consumer cannot meet the contract without a new durable
commitment. A future persisted/wire/API break outside the recorded approvals
still requires the maintainer's explicit approval.

## Review

Fresh read-only Claude semantic/uncommitted review is required before the Phase
0B exit is accepted. Its outcome is recorded in
REV-P00B (`pertylizer@3363410e:plans/v2/reviews/phase-00b-exit-review.md`).
Stopping rule: false factual claims affecting the conclusion, contradictions,
unfillable contract holes and safety/correctness defects block acceptance.
