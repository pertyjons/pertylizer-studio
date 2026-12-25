# ADR-0099: Structural native mixed continuation

| Field | Value |
|---|---|
| ID | ADR-0099 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-20 |
| Last reviewed | 2026-10-20 |
| Related | ADR-0085, ADR-0087, ADR-0090, ADR-0091, ADR-0092, ADR-0094 |
| Supersedes | — |
| Amends | ADR-0090's structural refusal and recovery preparation; ADR-0092's compatible-edit admission |
| Superseded by | — |

## Boundary and reason

The fixed mixed law preserves actual live authorities but cannot follow a
structural edit. The isolated native proof already matches authored voice nodes,
parameter rows and logical note targets. Reusing it in the mixed owner requires
mapping every prospective consumer, not only the renderer, and retaining cold
metadata through a lost owning return. Application identity lineage must also
prevent a deleted and recreated authored ID from inheriting the old voice.
This binds the engine and its experimental application consumer. It changes no
persisted, wire, project-save or production-facing contract and adds no unsafe code.

## Decision

The existing `prepare_continuation` entry remains fixed-only. A separate
`prepare_structural_continuation` entry tries the fixed proof and then the
structural proof. It admits changes around an unchanged authored native voice
program under the existing global migration and voice-storage proof. New or
incompatible global state starts fresh; retained compatible state follows its
authored identity. Changed voice meaning, unsupported programs and incompatible
producer geometry remain explicit reset-selecting refusals.

The actual minters, registry, generations, holds, source handles/frontiers and
future input remain owned in place. Immutable forward/inverse note and parameter
group maps authorize each prospective binding. Whole groups must preserve their
meaning and instance spans; interior rows do not gain group authority. Both
partitions and restoration groups must be bijective over the retained compiled,
live and shared-sum classes. Every prospective owner is checked before mutation.
An invalid binding refuses; numeric reindexing never supplies identity.

One continuation credit also owns pre-admitted successor control metadata.
Preparation moves that metadata into cold control and charges its capacities
under the same byte allowance. Collection/cancellation returns displaced or
unused metadata cold. After a dropped packet, quiescent recovery promotes the
already owned metadata without allocating, freeing or reconstructing authority.
InstalledUnconfirmed remains distinct from a successful whole-callback receipt.
One displaced metadata owner may remain until the next preparation releases it.

The record allowance counts declared traversed entries: proof/migration pairs,
partitions, maps, actual registry/minter/ingress extents and prospective event
lists. Both cold preparation and boundary validation enforce it before mutation.
It is not a calibrated CPU bound; binary searches and other work per entry are
not measured by the count. Byte, record, binding, storage, allocation, busy and
fault refusals do not authorize a reset that cuts sounding notes.

The application selects a typed permission. The real publisher invalidates
lineage for master-effect and return-effect additions/removals, return-bus
removal, and module replacement/removal;
those edits reset. Reordering existing master effects keeps lineage and is a
structural candidate reachable through the real application, subject to the native
proof. Without an identity source, it may
use only the existing fixed law. Matching captured, active-owner and current
authoritative lineage permits structural preparation. An already broken lineage
selects a fresh whole-owner reset; revocation during preparation refuses the
stale snapshot before publication. Unsupported plan/program or partition may
also reset, after reset-resource admission. A resource refusal keeps the old
sound and pending edit under the existing explicit retry policy.

## Scope and falsifiers

The structural proof still refuses Controller/NoteSource nodes, authored sources,
producer programs, scripts, samples, sends, latency compensation, modulation and
feedback routing and relocated global inputs into voices. This decision does
not promise their compatibility or a production profile. The existing fixed law
retains its narrower supported producer-program behavior.

Acceptance fails on numeric retagging redirecting a held/future note, a restore
reaching another instance span, partial mutation after refusal, an inherited
voice after delete/recreate or missing lineage, rebuilt authority, callback
allocation/final destruction, uncontrolled recovery, or a receipt naming audio
from another plan. Optional implementation detail does not block acceptance.

The delivery record (`pertylizer@3363410e:plans/v2/reviews/phase-9-structural-mixed-continuation.md`) owns
specific controls and verification. Engine controls compare neutral edits with
unedited references at four rates and irregular partitions, require zero foreign
and orphan counters, and exercise two-source sustain/loops, restore spans,
cancellation, record pressure and allocation-free lost-packet recovery. A numeric
retag counterfactual changes sound. Saved-project controls send actual master-chain reorder commands through
EngineHandle's control publisher, then preserve an actual held note, epoch,
recording and monitoring. Neutral chains compare throughout; a wet reorder must
change the output and match a separately prepared reordered reference after the
fixture's global-history transient. Real master additions/removals invalidate
lineage and reset, as do missing lineage and delete/recreate. Late revocation
refuses atomically.

## Consequences

The experimental mixed application can preserve compatible native performance
through admitted structural edits. Unsupported edits still reset or remain
pending; insufficient grants never silently choose a cheaper reset. Existing
recorder, observer, PCM and callback-confirmation ownership remain in force.
This is neither a total-memory/CPU qualification nor hardware timing, native
quiescence, canonical project revision or Phase 9 exit acceptance. Those gates
and their existing owners remain unchanged.
