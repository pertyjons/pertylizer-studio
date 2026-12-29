# ADR-0034: Track, Source and Channel Ownership

| Field | Value |
|---|---|
| ID | ADR-0034 |
| Status | Accepted |
| Phase | 0B/10A |
| Created | 2026-10-21 |
| Last reviewed | 2026-12-29 |
| Related | 0B-06; ADR-0013/0014 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary and readiness

This decision binds stable musical targets and cross-phase ownership. Phase 0B needs this choice for its current contract and migration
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

Equate a track with an instrument/channel, or represent bindings explicitly. Select explicit distinct entities with a simple combined UI permitted.

## Decision

Each InstrumentInstance owns one PatchDefinition graph in the initial model;
separate instances do not implicitly share mutable patch content. Templates and
independent duplication copy/remap that owned graph. A future shared editable
patch-definition feature is not approved by 0B-06 and needs its own decision.
An InstrumentTrack binds to an InstrumentInstance; multiple event tracks may
reference the same instance. Empty/unassigned and automation-only tracks require
no dummy source. The instance feeds one ChannelStrip containing instrument-level
volume, pan, mute and effect chain. TrackPerformanceMix separately retains each
track's volume, pan and mute, applied to that track's voices before the common
instance/channel stage. TrackSendBinding preserves each track's authored sends
with typed bus targets. Track/instance automation keeps its original target kind.

V1 conversion creates one owned patch, instance and channel per instrument and
maps tracks to it, retaining both gain stages and every send binding.

Tracks of a shared instance need not have equal controls or sends:

- Every note carries the lane of its track. Each voice runs into one gate and one
  mix stage per track, and the gate of the note's own track lets it through. The
  tracks then meet in the common effects, as in V1.
- A track that shares its instance and sends has a copy of the instance trim and
  inserts, fed by its own mix. The copy feeds its sends and nothing else, so the
  direct sound does not depend on the sends. V1 let the last track's sends count
  for the whole instrument. Each copy costs the processing of the inserts once more.
- An insert that reacts to level or distorts hears one track in the copy and all
  of them in the direct sound, so the two can differ. An insert with a sidechain
  listens to the same source in both.

No positional identity or
name-based binding is allowed.

## Specification update

[spec-project-state-boundaries](../specs/spec-project-state-boundaries.md) is the normative contract. Exact implementation
schemas and consumer tests remain due at their named first consumer; no consumer
may silently invent a conflicting interpretation.

## Consequences, falsifiers and revisit

- Reordering tracks or effect nodes cannot retarget automation, sends or metadata.
- V1 owner-local module strings must map through their instrument/master/return owner.
- 10A completes field-level schema and target binding; unsupported layering/topology refuses before conversion publication.

Revisit when a new consumer cannot meet the contract without a new durable
commitment. A future persisted/wire/API break outside the recorded approvals
still requires the maintainer's explicit approval.

## Review

Fresh read-only Claude semantic/uncommitted review is required before the Phase
0B exit is accepted. Its outcome is recorded in
REV-P00B (`pertylizer@3363410e:plans/v2/reviews/phase-00b-exit-review.md`).
Stopping rule: false factual claims affecting the conclusion, contradictions,
unfillable contract holes and safety/correctness defects block acceptance.

## Conversion versus native editing-only open

Ordinary V1 conversion refuses unqualified layering before publication under
FORMAT-INV-006. A native V2 document can retain
those valid authored values in editing-only mode. A fully qualified V1 conversion
may also open editing-only when only later compilation/host admission fails.
This preserves the maintainer's strict whole-input conversion choice while
allowing repair of valid authored V2 content.
