# Core V2 Durable Decisions

This directory contains rationale for durable architecture and product choices.
The compact status index and next identifier are in [`INDEX.md`](INDEX.md).
The decision threshold and review rule are in
`../PROCESS.md` (`pertylizer@3363410e:plans/v2/PROCESS.md#durable-decision-or-evidence`).

Create an ADR only when a choice crosses a persisted, protocol, public,
real-time/ownership, cross-phase, migration, delivered-behavior, or explicit
product boundary. Internal experimental implementation choices normally belong
in code, tests, or the [active plan](../../plans/studio/NEXT.md). This repository
keeps no separate evidence records. Put a measurement that supports a choice in the
active plan, or in the ADR when the choice needs one. The `EVD` records that the ADRs
cite are in `pertylizer@3363410e:plans/v2/evidence/`.

## Lifecycle

1. `Proposed`: factual premises and the choice are open to one independent
   semantic review.
2. `Accepted`: the durable rationale is historical; update the current
   specification that implementation follows.
3. `Deferred`: name the evidence point or gate and the owner.
4. `Superseded`: retain the old record and accept a successor, but present the
   resulting rule coherently in the current specification.

Accepted ADR reasoning is not rewritten to mirror later status. Factual typos,
links, and metadata may be repaired without changing the decision. A semantic
change uses a successor.

Avoid clause-level supersession as the implementation interface. Historical
records may describe which clauses changed, but implementers read one current
specification rather than merging ADR fragments.

## Review

The author states the decision boundary, evidence, falsifier where applicable,
consequences, and unresolved risk. One reader who did not author the material
reviews it against the [stopping rule](../workflow/review.md#review-and-design-protocol). Semantic repairs receive a
focused reread; editorial changes do not start another pass.
