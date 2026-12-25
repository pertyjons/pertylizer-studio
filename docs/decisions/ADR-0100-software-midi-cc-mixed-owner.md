# ADR-0100: Software MIDI CC in the mixed owner

| Field | Value |
|---|---|
| ID | ADR-0100 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-21 |
| Last reviewed | 2026-10-21 |
| Related | ADR-0054, ADR-0075, ADR-0081, ADR-0094, ADR-0099 |
| Amends | ADR-0081's absence of a live parameter writer, only for the bounded software MIDI CC lane |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

The application source, bounded bridge and audio owner must agree on controller
packet custody, protected release space, current-plan binding and reset seeding.
That is a real-time ownership boundary between components. It is ready now:
Phase 9's saved Mod Grid MIDI CC source needs its actual mixed application
consumer, and treating it as ordinary note capture or an unowned parameter
write would leave that consumer unsafe. The experimental Rust API alone is not
the reason for this decision.

## Decision boundary

A saved global Mod Grid MIDI CC source reads one MIDI controller/channel cell,
or its omni cell. Lowering interns each cell as one global native controller
source and applies V1's target scale. Its reserved protocol address is not a
project entity or collection position. Invalid saved controller/channel fields
refuse rather than silently clamp to another cell.

Software input retains V1's per-channel and last-on-any-channel state, initially
zero, at data-byte / 127. CC1 is also its own MIDI CC cell; this decision does
not wire the separate instrument Mod Matrix ModWheel macro. A hardware MIDI
adapter, clock mapping and physical latency are not accepted here.

## Decision

- Use an explicit parameter request beside normalized note input. The host owns
  its source packet/frontier; staging, coalescing, command/result service,
  refusal and teardown must settle its custody explicitly.
- A continuous controller may use ordinary stage/command space and its charged
  controller credits. It cannot consume places protected for a key-up, pedal
  lift or host Panic, or recording finalization. Every admitted configuration
  must either forward a controller or explicitly split/refuse it; an impossible
  credit reservation cannot leave it waiting forever ahead of a key-up.
- Coalescing is latest-value control, with an explicit superseded packet result.
  It must preserve ordering for overlapping channel/omni writes and never apply
  a replacement before that input's nominal stamp. A bounded burst must remain
  bounded without silently discarding an accepted final value.
  Retained cells and reset seeds must follow the same declared equal-stamp
  source order as rendering, including input from both source lanes.
- Resolve a command's typed cell keys against the plan in force on audio. Sort,
  validate and retain the immutable route table cold; callback service performs
  bounded lookup and writes at most the channel and omni cells, without heap
  allocation/free, locks, panic, I/O or logging.
- Seed every fresh owner cold from retained input state before its first render.
  Compatible migration of controller cells is not admitted: current proofs
  refuse Controller nodes and continuation checks both old/prospective tables.
  Edits of a controller plan use the explicit whole-owner reset. Staged input
  during a sealed reset must reach the eventual owner; a refused reset keeps
  the old sound, values and truthful rendered-plan metadata.
- The parameter lane does not become a raw note take. Existing note/sustain/bend
  capture and its persisted meaning remain intact. Refusal is surfaced; retained
  input is not mislabelled as callback-confirmed application or a recorded event.
  Pre-consumption refusal is explicitly unstamped; computing a nominal time
  does not itself admit a packet or give that refused intent a merge rank.

## Evidence and falsifiers

The delivery record (`pertylizer@3363410e:plans/v2/reviews/phase-9-mod-grid-midi-cc.md`) tracks the actual
application/engine controls, independent findings and completed integrated
verification. Implementation uses source routing (`pertylizer@3363410e:crates/pertylizer/src/lowering/midi_cc.rs`),
[bridge custody](../../crates/engine/src/stream/mixed/transfer/bridge.rs)
and [controller service](../../crates/engine/src/stream/mixed/controller.rs).
The delivery record distinguishes the failing pre-repair bridge/application
controls, ordinary cross-source repair and pre-consumption refusal repair.
The latter passed a fresh focused Codex reread of its frozen source. All 27 final integrated commands now pass without warnings; the initial
passing baseline checks did not establish correctness.

Acceptance fails on wrong cell/channel/scale, extra or missing raw note input,
incorrect shared-omni ordering, early controller application, unsettled packets,
protected release displacement, permanent wait in an admitted configuration,
stale plan slots/seeds after reset, a refused edit changing sound/metadata, or
callback heap/lock activity. Optional implementation detail does not block.

## Consequences and risks

- V1 reads modulation per host block; V2 reads these changes at quantum
  boundaries. Lowering retains its unrepresented timing diagnostic; this is not
  sample-level V1 parity.
- Controller-plan edits explicitly reset rather than inheriting held voices or
  unproved controller storage. Refusal preserves the existing owner.
- Compiler sound costs do not model bridge/controller service. Combined resource
  assessment keeps SourceTransfer unmodelled; this selects no production costs,
  capacities, endurance, identity widths or physical timing. Retained CC input
  state belongs to the assessment's excluded SwitchInfrastructure owner; it is
  not silently counted inside compiler sound memory.
- Revisit before hardware routing, controller-cell continuation, other controller
  source classes or recording parameter automation. Each needs its own actual
  consumer and ownership/fidelity controls.

## Specification update

The coherent software controller contract belongs in the host lifecycle and
project-lowering specifications. The recording contract must distinguish this
parameter lane from raw normalized note capture. ADR-0081 retains its original
body with a forward link naming this expansion.

## Review

Fresh independent Claude semantic review found no GUI defect and requested
documentation repairs. Its focused reread confirmed the refusal/ordering
comments and scope clarifications; the two remaining status corrections
received the explicitly permitted author self-audit. Claude-authored runtime
received separate fresh Codex reviews and focused repair rereads. The GUI dependency-boundary repair received its own focused Claude read
without actionable defects. Final integrated verification passes all 27
commands, and the final independent semantic read confirmed acceptance of this
software delivery. No final Phase 9 acceptance or
production enablement is inferred.
