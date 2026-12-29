# SPEC: Host Profile and Render Limits

| Field            | Value                                  |
|------------------|----------------------------------------|
| Status           | Current                                |
| Phase            | 00A                                    |
| Created          | 2026-08-13                             |
| Last reviewed    | 2026-12-29                             |
| Based on         | ADR-0021, ADR-0001, ADR-0032, ADR-0037, ADR-0038, ADR-0043, ADR-0046, ADR-0050, ADR-0053, ADR-0054, ADR-0027, ADR-0024, ADR-0036, ADR-0104 |
| Invariant prefix | HOST                                   |
| Supersedes       | —                                      |
| Superseded by    | —                                      |

Allowed status values are defined in [README.md](README.md). Only a `Current` specification constrains implementation.

The review history, the V1 comparison and the disproved premises of earlier revisions are in
`pertylizer@3363410e:plans/v2/specs/spec-host-profile-and-render-limits.md`.

## Scope

This specification defines `HostProfile`: the one immutable preparation input that a render plan is admitted against.
It fixes:

- the field set, its split into capabilities and limits, and the type of every field;
- the default or required value of each field and its basis;
- who may set each field;
- what compilation reports, and what happens when a plan does not fit;
- which entry of the V1 resource ledger (`pertylizer@3363410e:plans/v2/inventories/resource-limits.md`) each field
  replaces.

## Non-goals

- **The render quantum.** [ADR-0001](../decisions/ADR-0001-internal-render-quantum.md) owns its semantics and
  [ADR-0037](../decisions/ADR-0037-render-quantum-value.md) its value. `Q` is only a symbol here.
- **Limit classes and configuration ownership.**
  [ADR-0021](../decisions/ADR-0021-host-profile-and-admission-policy.md) owns both. A capacity owned by a node, a
  domain or format contract, a job, application settings or a protocol is not a profile field.
- **Hardware clock calibration, latency compensation and drift.**
  [ADR-0022](../decisions/ADR-0022-hardware-time-mapping.md) owns them and is deferred.
- **Job bounds.** [ADR-0028](../decisions/ADR-0028-long-running-job-contract.md) and the
  [job contract](spec-long-running-jobs.md) own render tail, output size, pre-roll and quality presets.
- **What a tap (ADR-0027), a send (ADR-0034) or a take (ADR-0024) means.** This specification carries capacities only.
  The [Sound Core render contract](spec-sound-core-render-contract.md) owns the meaning of a channel layout.

## Terminology

*Host profile*, *resource report*, *render quantum*, *render plan*, *sample time* and *stream epoch* are defined in the
[glossary](../architecture/glossary.md).

**Host capabilities.** The part of the profile that describes the stream the renderer is prepared for: rate, largest
block and layout. A plan is prepared *against* a capability.

**Render limits.** The part that holds budgets the operator chooses. Admission *refuses on* a limit. A limit may be
raised, at a memory and CPU cost the report accounts for, and only below an engine-owned ceiling where one exists.

**Admission.** Compiling a plan against one profile, off the audio thread, and either producing a prepared plan or
refusing it with an attributable diagnostic.

**Advisory budget.** A limit that is reported and never enforced. Exceeding it gives a `CompileWarning`.

## Accepted decisions

| ADR | What it fixes here |
|-----|--------------------|
| [ADR-0021](../decisions/ADR-0021-host-profile-and-admission-policy.md) | The profile is immutable; capabilities come from the host; only profile-owned entries take part in admission; a limit never rewrites authored data; runtime dropping is reserved for live bounded queues; compilation returns a report |
| [ADR-0001](../decisions/ADR-0001-internal-render-quantum.md) | The quantum is a constant, both carries are sized `maximum_block_size + Q`, the output carry is primed with `Q` silent frames, and a late event is clamped and counted |
| [ADR-0037](../decisions/ADR-0037-render-quantum-value.md) | `Q` is 64, and no field may be sized by that number |
| [ADR-0032](../decisions/ADR-0032-sample-time-and-event-timestamps.md) | The time types, the forward event horizon for ingress provenance only, and rate, layout and capacity fixed for one stream epoch |
| [ADR-0053](../decisions/ADR-0053-simulated-ingress-provenance.md) | A deterministic simulated producer has its own provenance, which the horizon binds and no live adapter may stamp |
| [ADR-0043](../decisions/ADR-0043-event-deferral-and-late-clamp.md) | The late clamp. ADR-0046 supersedes its capacity deferral |
| [ADR-0046](../decisions/ADR-0046-destination-quantum-admission.md) | One publication arbiter, six checked producer shares, end-to-end release holds, and no event moved for capacity |
| [ADR-0054](../decisions/ADR-0054-staged-producer-capacity-calibration.md) | The event numbers are provisional until measured with real producers |
| [ADR-0047](../decisions/ADR-0047-note-identity-in-the-event-contract.md) | A live note edge names an identity from its producer's range |
| [ADR-0058](../decisions/ADR-0058-voice-allocation-and-stealing.md) | How a live note-on takes a voice, and how the old note's release is counted |
| [ADR-0050](../decisions/ADR-0050-transport-activation.md), [ADR-0051](../decisions/ADR-0051-locate-catch-up-gate-exception.md) | The single-slot activation exchange and the locate catch-up batch |
| [ADR-0038](../decisions/ADR-0038-engine-egress-queue-classification.md) | Engine egress is not a live bounded queue and has its own loss rule |
| [ADR-0027](../decisions/ADR-0027-observation-and-analyzer-ownership.md) | A subscription is host-owned, bounded and lossy, and cannot change a compilation |
| [ADR-0024](../decisions/ADR-0024-recording-take-and-commit-semantics.md) | Recording units, reservation and retained-result budgets |
| [ADR-0036](../decisions/ADR-0036-audio-device-and-input-lifecycle.md) | The [host I/O lifecycle](spec-host-io-lifecycle.md) that consumes device capabilities |

## Invariants

1. **HOST-INV-001.** A `HostProfile` is immutable for the life of one stream epoch. Changing a field requires
   re-preparation and a new `StreamEpoch`. No field is read from a global.
2. **HOST-INV-002.** Exactly one profile admits a prepared plan. The renderer reads every capacity from the prepared
   plan, never from the profile.
3. **HOST-INV-003.** On a path where a device callback drives the renderer, the three capabilities of HOST-INV-005 come
   from the queried device. A hardcoded advertised range is forbidden there. `HostCapabilities` has one constructor per
   source: `from_device`, `offline` and `harness`. Each takes all three values as arguments, sets its own
   `CapabilitySource`, and has no default. A value that was not queried is therefore visible at the call site. The tag
   does not prove that a query happened.

   No shipped path uses `from_device`. Studio renders 256-frame blocks on a worker into a ring, and the device callback
   only drains the ring. The worker's block and stereo layout are therefore declared, and only the sample rate comes
   from device negotiation. Live playback, previews, analysis and export all declare their capabilities through
   `HostCapabilities::offline` and report `CapabilitySource::Offline`. `harness` is for tests.
4. **HOST-INV-004.** The render quantum is not a profile field, is not derived from one, and is not configurable. A
   field may be defined with the symbol `Q`, never with its number.
5. **HOST-INV-005.** The profile carries exactly the fields in [*The field set*](#the-field-set).

   The capabilities are a closed set of three: `sample_rate`, `maximum_block_size` and `channel_layout`. The fourth
   member of `HostCapabilities`, `source`, records which constructor was used. HOST-INV-003 admits it.

   A `RenderLimits` field is admitted on the first of these grounds that applies:

   1. a ledger entry owned by `HostProfile`;
   2. an accepted ADR that creates it: ADR-0032 for `forward_event_horizon`, ADR-0046 for the six event shares and
      `release_hold_capacity`, ADR-0024 for the eight additional recording fields, and ADR-0026 for the four
      sampler-selection fields;
   3. this closed list: `max_active_voices`, `max_scheduled_events_in_flight`, `max_mix_channels`, `max_buses`,
      `max_concurrent_retiring_voices`, `predicted_quantum_cost_ratio`, `max_held_notes`, `max_events_per_quantum` and
      `performance_ingress_capacity`.

   Adding a capability or a field to the list is a change to this specification. A capacity with another owner may not
   enter on any ground.
6. **HOST-INV-006.** Compilation returns a `ResourceReport` that gives, for every field, the requested amount, the
   available amount and the dominant contributor. The report exists whether admission succeeded or failed.

   `IrObject::Plan` is the contributor only when no single object dominates. The row for `max_sends_per_channel` names
   a send node of the channel or bus with the most sends.

   Warning storage can fail. If it cannot be reserved or its bound is exceeded, the warnings are marked incomplete and
   no plan is admitted. An error found before that keeps its priority. This storage failure is not enforcement of an
   advisory budget.
7. **HOST-INV-007.** A plan that exceeds a render limit is refused with a `CompileError` that names the field, both
   amounts and the responsible object. Admission never truncates, clamps or drops to make a plan fit.

   This binds the limits a plan can exceed. The report has **62** fields, and **38** of them are admission-checked. The
   other **24** are:

   - the three capabilities, which a plan is prepared against;
   - `accepted_sample_rates`, because no plan carries a rate. HOST-INV-016 refuses the profile instead;
   - three sizing fields that no plan can exceed: `retirement_crossfade`, `telemetry_ring_frames`, which sizes the lossy
     observation rings, and `analyzer_fft_size`;
   - five capacities a plan does not request: `forward_event_horizon`, the three queue depths and
     `max_concurrent_retiring_voices`;
   - `predicted_quantum_cost_ratio`, which only warns;
   - `max_events_per_quantum`, which cannot be exceeded without exceeding a share first;
   - the live and release shares, which are enforced at publication;
   - the eight additional recording fields, which capture preparation checks. Without them their rows report
     `NotConfigured`.

   Script program counts come from the compiled program, so a caller cannot understate them.

   A job asks for a rate before a profile exists. A native job therefore checks the requested rate against
   `SampleRateRange::engine_supported()` first, and refuses with an error that names the rate and the range. This is
   the job-admission error that `LIMIT-0004` requires. The profile's own check is a separate floor below it.
8. **HOST-INV-008.** A node declares its intrinsic capacity. The report includes it and it contributes to admission. It
   is not a profile field, and no operator setting may raise it.
9. **HOST-INV-009.** Within live input, dropping at runtime is permitted only for a queue marked *Live bounded queue*
   in the [renderer-ingress source-store registry](#renderer-ingress-source-store-registry). Each registered queue
   counts its drops, and the count reaches the structured diagnostics report.

   A live note-on needs a queue slot, a release hold and an identity from its producer's range, all at once. If one is
   missing, the note-on is dropped before acceptance, and the count names the missing resource. A plan that allows
   voice stealing takes a voice under ADR-0058 before it counts a missing hold or identity. No other shortage of live
   input may be treated as a drop.

   These outcomes are counted separately and are not drops:

   - an **orphan** release, expression or bend: its identity is free, superseded or retired, so it is refused. A bend or expression that arrives after its
     note was stolen is counted here;
   - a release that arrives after its note was stolen, and an update that was waiting when the note was stolen;
   - a stamp earlier than the last accepted one, which is refused;
   - a stamp beyond the forward horizon, which is refused.

   A release whose note-on was refused has no identity. The ingress API requires one, so such a release cannot be
   offered. The live owner keeps a tombstone for the refused key and retires it at key-up without an event and without
   a count. ADR-0047 also asks for a counted never-minted cause. That counter is not built, and whether to build it or
   to amend ADR-0047 is an [open decision](#unresolved-questions).

   Engine egress is licensed by ADR-0038, not by this invariant. A full session or transport store takes
   HOST-INV-021's refusal, eviction is HOST-INV-019's, a session limit is HOST-INV-020's, and an overrun of a sealed
   batch or the internal arena takes HOST-INV-021's terminal fault.
10. **HOST-INV-010.** A `HostProfile` is never persisted in a project document, patch or bundle. A project rendered on
    one profile must load on another.
11. **HOST-INV-011.** A budget whose meaning is a duration is evaluated in seconds at the prepared rate, not in frames.
    `forward_event_horizon` defaults to a second at the prepared rate, and the cost ratio compares times.

    `retirement_crossfade` and `telemetry_ring_frames` are flat frame counts. They bound no plan, so this rule does not
    reach them. `max_events_per_quantum` counts events and is not rescaled with the rate. The same music may therefore
    request more events per quantum at a lower rate and be refused.
12. **HOST-INV-012.** Both carries hold `maximum_block_size + Q` frames and are allocated at preparation.
    `maximum_block_size` has no lower bound in terms of `Q`: a host with a smaller block, and any callback of `N < Q`
    frames, is supported.
13. **HOST-INV-013.** `forward_event_horizon >= maximum_block_size + Q`. The horizon binds only events whose provenance
    is `Hardware`, `Arrival` or `Simulated`. It never measures compiled events, and there is no backward horizon.

    It is evaluated once, when an event is admitted into the bounded ingress store, against the timestamp as stamped.
    An accepted event is not checked again, even if it is late when it is published. The renderer does not evaluate the
    horizon, so a caller-assembled span meets only the renderer's span check.

    Provenance says how the timestamp was made. An adapter without a measured timestamp stamps `Arrival`, and the
    renderer counts those events. Studio's preview keys and live parameter changes are `Arrival`. `Simulated` means
    exact by construction. It is for deterministic fixtures, moves no arrival counter, and no live adapter may stamp
    it.
14. **HOST-INV-014.** Memory budgets are checked against the compiler's aggregate over prepared nodes, not against
    process memory.
15. **HOST-INV-015.** An advisory budget never refuses a plan. It gives a `CompileWarning` with the predicted and
    permitted values. A failure of the warning storage is HOST-INV-006's refusal.
16. **HOST-INV-016.** A profile whose fields are mutually inconsistent fails at construction and names the fields that
    disagree. There is no partially valid profile and no clamping constructor. `sample_rate` must lie inside
    `accepted_sample_rates`, whose endpoints are inclusive.
17. **HOST-INV-017.** A relation between capacities is declared once, in the profile's constructor.
    `script_host_slots_per_voice >= mod_matrix_slots_per_voice` is such a relation, and the two stay separate fields.
18. **HOST-INV-018.** Every field that carries a quantity has a domain newtype with a private field and a fallible
    constructor. Fields with different units do not share a type. `channel_layout` and `source` carry a kind and are
    closed enums.
19. **HOST-INV-019.** A field marked *lossy* bounds retention or presentation data and evicts by design. Its owner
    exposes the evicted count or an equivalent sign that the view is incomplete. A lossy field may never bound project
    data, topology, render input, automation, routing, sample mapping or polyphony.
20. **HOST-INV-020.** Recording configuration and storage are validated and reserved before arm. No arm succeeds without
    storage and result entitlement.

    A field marked *session limit* bounds an activity while it runs. Reaching it stops the activity with a counted
    diagnostic and keeps everything already produced. The [recording contract](spec-recording-takes-and-commit.md)
    owns finalization, sealing, quality retention and reclamation. [*Recording*](#recording) states which recorder
    these fields bound.
21. **HOST-INV-021. Destination admission makes renderer capacity a construction invariant.** An on-time event renders
    at its envelope `time`. A late event is clamped to the first boundary not yet rendered. Capacity never changes
    either position. The renderer does not defer, trim, drop or reorder an event to make a quantum fit.

    **Six disjoint shares.** Every renderer event is charged once, to compiled timeline and automation, authored
    runtime expansion, live ingress, session and transport, renderer-internal production, or guaranteed release. Shares
    are fixed for the epoch, and no source borrows another's unused capacity. A disabled producer leaves its share
    unused. A share sum below `max_events_per_quantum` leaves slack that nobody may use.

    **Profile construction** uses checked arithmetic and requires:

    - every share and `release_hold_capacity` to be positive;
    - the share sum to be at most `max_events_per_quantum`;
    - the live share to cover `performance_ingress_capacity`;
    - `release_event_share >= release_hold_capacity`;
    - `max_scheduled_events_in_flight >= compiled_event_share * max_quanta_per_callback`, where
      `max_quanta_per_callback = ceil(maximum_block_size / Q)`;
    - the note-identity index space to be at least `max_held_notes`; and
    - `max_events_per_quantum * max_quanta_per_callback`, the extent of the arbiter's sealed-batch store, to be
      representable as an `EventCount`.

    **Ingress preparation** separately requires:

    - `performance_ingress_capacity` to cover the producer's hold entitlement;
    - `release_event_share` to cover `performance_ingress_capacity`, because all queued releases can fall in one
      quantum; and
    - when the plan allows stealing, `release_event_share` to cover `performance_ingress_capacity` plus the producer's
      identity range, because a steal can defer one more release per index.

    When the release share is too small, `HostProfile::with_stealing_release_headroom` raises the release share and `max_events_per_quantum` by the
    shortfall and `release_hold_capacity` to at least the voice range, and then validates the profile again.

    **Plan admission** refuses unless:

    - the compiled events in every half-open window of `Q` frames, over all anchor phases, fit the compiled share;
    - the aggregate authored destination envelope fits the authored share;
    - the authored events retained for the future fit the part of `max_scheduled_events_in_flight` above the compiled
      floor. A sparse compiled plan does not lend out its floor;
    - the declared per-quantum maxima of all internal producers fit the internal share;
    - the largest session snapshot, including the catch-up batch of HOST-INV-022, fits the session share; and
    - the disjoint hold entitlements sum to at most `release_hold_capacity`.

    `release_hold_capacity` is an `EventCount` and does not convert to or from `HeldNoteCount`.

    **One publication arbiter owns external input.** Just before a render call it snapshots eligible queue entries,
    fills preallocated batches for the quanta the call can render, and seals them. Entries that arrive during the call
    wait for the next one. Internal producers write to a separate preallocated arena inside the internal share, and
    each record takes effect in the quantum that generates it. A batch whose meaning is indivisible commits whole or
    not at all.

    **Loops and tempo maps are admitted off the audio thread.** A loop is checked over its periodic extension, with
    enough repetitions to cover one `Q`-frame window, also when the loop is shorter than `Q`. A refusal names the
    interval, phase and counts and leaves the transport state unchanged. Ordinary activation refuses loops under
    ADR-0055. The exclusive loop owner of ADR-0065 also admits the repeated session work and the initial suffix
    junction. A new tempo map is admitted with its plan, and a failure leaves the old pair active. A new sample rate
    requires a new profile and epoch.

    **Authored runtime expansion is admitted by declared maxima.** Each source declares finite maxima for events per
    quantum, retained future events and outstanding releases, over all legal placements, branches, loop states and
    phases. The compiler sums them over every source that can be active at once, unless it proves two states mutually
    exclusive. Expansion runs once into preallocated scratch and publishes the actual batch. An overflow after
    admission is a producer defect, and expansion is never trimmed.

    **Live input may lose only a new event at its bounded boundary**, under HOST-INV-009. An accepted entry waits only
    for its destination, never for capacity.

    **Holds.** A live note-on always takes a hold. Another non-compiled note-on may omit it only when its release is
    already in the same indivisible batch. A release names an identity and redeems that identity's hold into the
    release share. Panic and sustain lift are charged to the live share, a transport stop to the session share, and an
    authored mass release to the authored share. Each is one bounded event that redeems all affected holds. Compiled
    releases use their plan entitlement and take no hold.

    **Session commands are not dropped.** A new non-critical command that does not fit is refused at its caller
    boundary before it gets a timestamp. Emergency commands have reserved storage. An accepted snapshot is published
    whole.

    Stale-epoch and foreign-plan events are filtered and counted before any share is charged.

    **An overrun after admission is a terminal stream fault.** This covers a share, the scheduled store, an external
    batch and the internal arena, even when unused slack keeps the total below the cap. The renderer silences the
    complete current callback and every later one in the epoch, invalidates both carries, publishes `needs_reprepare`,
    allocates nothing, renders no further quantum and counts the cause.

    A caller that hands the renderer an event span directly, without the arbiter, gets a `RenderError` instead. It is
    returned before state or output is changed, when one quantum of the span exceeds the cap. The check is active in
    release builds.

    Every arbiter reports its highest occupancy per share and its highest external total. For the ordinary owners the
    external total is the complete total, because they refuse a plan with internal producers. The mixed owner also
    reports the combined total.
22. **HOST-INV-022. The activation exchange is a non-dropping store, and the catch-up batch bounds it.** A stream moves
    to a new mapping through one activation, built off the audio thread and exchanged through a fixed single slot. An
    offer to an occupied slot is refused at the caller boundary, and the refusal says whether the slot holds a pending
    candidate or a retired value that has not been collected. The slot is not live input and has no row in the ingress
    registry.

    Adoption moves every replaced piece back into the slot: anchor, schedule and catch-up batch. Nothing is
    freed on the audio thread. An activation carries no tempo map.

    The catch-up batch has one row for every prepared target that admits writes. The row carries the last value before
    the new position, or the prepared value if there is none. The batch size is therefore the same at every position,
    and admission compares that number plus one boundary release with the session share. A plan that does not fit is
    refused at admission, not at a seek.

    A `(node, control)` gate held open by a note of the replaced producer gets `ZERO` instead of its last value, under
    ADR-0051. This changes a value, never the number of rows. A gate reached by two producers is forbidden by
    `SOUND-INV-018`.
23. **HOST-INV-023. A subscription is the host's, bounded, lossy, and invisible to the plan.** It names a tap that the
    compiled plan already holds. It owns its ring, generation, decimation and lifetime. Admission can refuse a
    subscription. It cannot fail or change a compilation, a plan, a project digest or an audio sample. A slow reader
    loses the oldest frames and is told how many, and it never blocks rendering. No buffer, subscriber list, meter peak
    or connection state is ever a persisted field.

    `observe::ObservationSubscriptions` is the store for one thread. The renderer borrows it for a call and copies each
    rendered quantum into the rings after the schedule walk. A tap of another plan, an unknown index and a second
    subscriber on one tap are refused by name.

    `observe::TelemetryTransport` carries frames from the audio thread to one consumer thread. The consumer can
    subscribe, unsubscribe and change decimation (`Raw`, `Stride` or `PeakMagnitude`) while audio renders. The audio
    thread neither allocates nor blocks. A plan change is handed over at the exact quantum, so frames of two plans are
    never mixed. Arrangement meters
    read `ObservationSubscriptions` directly instead. There is no versioned telemetry facade.

    A store refuses preparation when its identity space is exhausted. Under
    [ADR-0084](../decisions/ADR-0084-observation-tap-handoff.md) a handoff is prepared off-thread and checked before it
    changes anything. It counts unread old frames as dropped, labels later reads with their plan and generation, and
    ends the handle of a removed tap for good. An observation failure cannot refuse a sound edit.

## Types and ownership

`HostProfile` has two halves. They differ in who may set the value.

```rust,ignore
pub struct HostProfile {
    capabilities: HostCapabilities,
    limits: RenderLimits,
}

pub struct HostCapabilities {
    sample_rate: SampleRate,
    maximum_block_size: FrameCount,
    channel_layout: ChannelLayout,
    source: CapabilitySource, // Device, Offline or Harness
}

pub struct RenderLimits {
    stream: StreamLimits,
    graph: GraphLimits,
    voices: VoiceLimits,
    events: EventLimits,
    observation: ObservationLimits,
    mixing: MixingLimits,
    memory: MemoryLimits,
    script: ScriptLimits,
    recording: RecordingLimits,
    cost: CostBudget,
    sampler_selection: Option<SelectionLimits>,
}
```

| Newtype | Unit |
|---------|------|
| `SampleRate`, `SampleRateRange` | Hz. The range has inclusive endpoints and a maximum of at most `DeviceSampleRate::MAX_SUPPORTED` |
| `FrameCount` | Frames |
| `QuantumCount` | Quanta, a derived extent |
| `NodeCount`, `EdgeCount`, `FanOut` | Nodes, edges, and edges per port in the authored graph |
| `VoiceCount` | Voices |
| `HeldNoteCount` | Held notes. A held note is an obligation and a voice is a resource, so the two do not convert |
| `MixChannelCount`, `BusCount`, `SendCount` | Mix channels, buses and sends. A mix-channel count is not a channel layout |
| `EventCount` | Events per quantum, tick or queue |
| `TapCount` | Observation taps |
| `SlotCount`, `InstructionCount` | Script and modulation slots, instructions per program |
| `PreparedBytes` | Bytes. The field says of what |
| `SamplerZoneCount`, `SamplerSelectionWork` | Zones, and steps to build a zone selector |
| `TrackedInputNoteCount`, `CaptureSourceCount`, `CapturePassCount`, `CaptureResultCount`, `ProjectionTickCount` | Recording quantities. They are counts, not identities |
| `CostRatio` | Predicted time of a quantum divided by its real-time budget |

`SampleRate` has a private field and a fallible constructor that rejects a non-finite or non-positive rate.

The application builds the profile off the audio thread and passes it to the compiler. The compiler produces a prepared
plan and a report. Nothing else keeps a reference to the profile.

## The field set

Each default has a **basis**: *declared or queried* for a capability, *derived* by a stated rule, *carried over* from
V1, or *chosen*. No default is a measured capacity. *Replaces* names the V1 ledger entry. `LIMIT-0013` and `LIMIT-0076`
have no successor field.

### Capabilities

| Field | Type | Value | Replaces |
|-------|------|-------|----------|
| `sample_rate` | `SampleRate` | The rate of the device or job | — |
| `maximum_block_size` | `FrameCount` | The renderer's largest call. No compiled-in ceiling or floor | `LIMIT-0001`, `LIMIT-0057` |
| `channel_layout` | `ChannelLayout` | `Mono` or `Stereo`, given by the caller | `LIMIT-0059` |
| `source` | `CapabilitySource` | Set by the constructor | — |

A large block costs prepared memory, which the memory budget answers. A callback larger than the prepared maximum is a
terminal stream fault.

### Stream

| Field | Type | Default | Basis | Replaces |
|-------|------|---------|-------|----------|
| `accepted_sample_rates` | `SampleRateRange` | 8 000 to 192 000 Hz | Maximum derived from `DeviceSampleRate::MAX_SUPPORTED`. Minimum chosen | `LIMIT-0004` |

An operator may change the range, but not above the engine ceiling, because look-ahead and scratch buffers are sized
from that ceiling.

### Graph

| Field | Type | Default | Basis | Replaces |
|-------|------|---------|-------|----------|
| `max_nodes` | `NodeCount` | 16 384 | Chosen | `LIMIT-0060` |
| `max_edges` | `EdgeCount` | 65 536 | Derived: `4 x max_nodes` | `LIMIT-0060` |
| `max_fan_out_per_port` | `FanOut` | 64 | Chosen | `LIMIT-0060` |
| `max_mod_graph_nodes` | `NodeCount` | 32 | Carried over. No shipped producer declares it | `LIMIT-0025` |
| `max_note_graph_nodes` | `NodeCount` | 32 | Carried over. No shipped producer declares it | `LIMIT-0026`, `LIMIT-0067` |

`max_nodes` and `max_edges` count the graph in the compiler IR. A voice-scope node counts once, whatever its polyphony.
Modulation edges count as edges. The voice instances are bounded by the memory budgets and priced by the cost ratio.

The last two fields are checked against `PlanDeclarations`, and project lowering never sets those declarations. The two
limits therefore refuse nothing in a real project. Note racks are bounded by the render jobs instead, at 4 096 nodes and
8 192 edges.

### Voices

| Field | Type | Default | Basis | Replaces |
|-------|------|---------|-------|----------|
| `voices_per_instrument` range | `VoiceCount` pair | 1 to 128 | Carried over. A refusal, not a clamp | `LIMIT-0056` |
| `max_active_voices` | `VoiceCount` | 512 | Chosen | — |
| `max_held_notes` | `HeldNoteCount` | 512 | Chosen. Equal to `max_active_voices` by coincidence only | `LIMIT-0031` |
| `retirement_crossfade` | `FrameCount` | 128 | Carried over. Reported only, no consumer | `LIMIT-0030` |
| `max_concurrent_retiring_voices` | `VoiceCount` | `max_active_voices` | Derived so that it cannot bind. Reported only, no consumer | — |

A voice count is not a CPU budget. The same voices cost more than four times as much per second at 192 kHz as at
44.1 kHz, and the [cost ratio](#cost) is what shows that.

More notes can be held than sounded, for example under a sustain pedal, so `max_held_notes` covers the whole plan and
is not the voice ceiling of one instrument. A plan can bind on held notes, compiled events or release holds, and the
report says which.

A reset fades for `Q` frames under ADR-0009 and does not read `retirement_crossfade`. A future consumer of either
retirement field must define its behaviour first.

### Events

| Field | Type | Default | Basis | Replaces |
|-------|------|---------|-------|----------|
| `max_events_per_quantum` | `EventCount` | 360, provisional | The sum of the six shares | `LIMIT-0075` |
| `compiled_event_share` | `EventCount` | 96, provisional | ADR-0046 | — |
| `authored_runtime_event_share` | `EventCount` | 48, provisional | ADR-0046 | — |
| `live_event_share` | `EventCount` | 32, provisional | ADR-0046 | — |
| `session_event_share` | `EventCount` | 128, provisional | ADR-0046. Twice the measured high water of 64 (`pertylizer@3363410e:plans/v2/evidence/phase-08/EVD-0021-session-share-catch-up.md`) | — |
| `internal_event_share` | `EventCount` | 16, provisional | ADR-0046 | — |
| `release_event_share` | `EventCount` | 40, provisional | ADR-0046 | — |
| `release_hold_capacity` | `EventCount` | 40, provisional | ADR-0046. Not a share and not part of the sum | — |
| `max_note_expansion_per_tick` | `EventCount` | 128 | Carried over. No shipped producer declares it | `LIMIT-0043` |
| `max_scheduled_events_in_flight` | `EventCount` | `compiled_event_share * max_quanta_per_callback + 4 096` | Derived floor plus chosen headroom | — |
| `forward_event_horizon` | `FrameCount` | `max(one second, maximum_block_size + Q)` | Chosen, with a derived floor | — |
| `performance_ingress_capacity` | `EventCount` | 32, provisional | Chosen. The one live ingress store | — |
| `command_queue_capacity` | `EventCount` | 16 384 | Carried over. Reported only, no consumer | `LIMIT-0012` |
| `event_egress_capacity` | `EventCount` | 256 | Carried over. Reported only, no consumer | `LIMIT-0014` |

No command queue and no engine-to-GUI event ring exists. The two last fields size nothing, and neither carries a
licence to drop. A queue that starts to use one of them must first be classified: live input needs a row in the
registry below, and egress must meet ADR-0038. Custodial results may not share the egress capacity.

The preparation of event scratch allocates one quantum more than `max_quanta_per_callback`. The slack is charged to
`buffer_scratch_bytes`. The sealed-batch store uses the exact extent.

#### Staged producer calibration

The event numbers are provisional under ADR-0054. The relations and refusals above hold whatever the numbers are. A
number that merely fits is not qualified by that.

- The first real producer of the authored-runtime and of the internal class must be measured, and its bound reselected
  or explicitly kept, before a downstream consumer enables it.
- ADR-0054 requires all six shares, the release holds, the total event capacity and every live ingress depth to be
  measured together and reselected before a production live adapter is enabled.
- That measurement declares its profile and workload first, runs the real producers at the same time, and records their
  occupancy in the same quantum. It covers the reuse rate of the busiest note index, a reset with two rendered owners,
  refusal one past each bound, and recovery from overload. A reader who did not make it reviews the conclusions.
- A new live ingress store needs a ground under HOST-INV-005, a registry row and a defined overload rule before it may
  run.
- A missing measurement is not zero, and a synthetic charge is not evidence of a real producer.

Studio's previews and loop recording already use live ingress from the computer keyboard with these provisional
numbers. No selection has been made. Whether that counts as a production live adapter is an
[open decision](#unresolved-questions). A key that does not fit is refused and reported, and it does not damage a take.

#### Non-dropping authored source registry

These stores grant no licence to drop.

| Store | Checked relation | Overload |
|---|---|---|
| Note YAMS finite source | `SOUND-INV-030` and ADR-0060. For N raw inputs, N fits the identity range and the hold entitlement, and 2N fits the authored destination and future envelopes. At most 32 tempo segments | The whole source is refused before playback. A runtime violation ends the stream |
| Mixed parameter program | ADR-0093. Distinct targets, plus entries times `ceil(Q / period)`, fit the authored share. No future events and no holds. Only global `Trim` targets after the voices | The plan is refused before playback. An over-emit ends the epoch |

The initial burst of a parameter program uses the same path and envelope as its periodic entries. Its tables are
charged to `prepared_immutable_bytes`. Only the mixed owner runs parameter programs, and project lowering declares none.

#### Mixed internal arena

| Store | Checked relation | Overload |
|---|---|---|
| Periodic global Delay clears | ADR-0093. The sum of `ceil(Q / period)` over the emitters fits the internal share. One quantum only. Records and extra controls are charged to scratch | The first record above the bound ends the epoch with a silent callback |

A clear zeroes both complete Delay lines, after the external controls at the same offset. The compiler warns with
`InternalClearCostUnqualified` and the largest number of sample writes per quantum, because the cost ratio leaves these
writes out. Only the mixed owner runs clears.

#### Renderer-ingress source-store registry

This table is HOST-INV-009's complete licence to drop live input. A live ingress store that is not listed here may not
drop. Session and transport stores do not belong here.

| Store | Capacity | Classification |
|---|---|---|
| Performance-event ingress queue for note, parameter, controller, expression, bend and panic input | `performance_ingress_capacity` | **Live bounded queue** |

One capacity covers everything the store holds: the ring, the expressions and bends delayed behind a stolen note, two
entries for each deferred start, and one entry for each outstanding release hold. A note-on needs an entry and a hold.
An expression, bend, controller or parameter needs one entry. A release uses the entry its hold reserved, so queue
pressure cannot drop it. Expressions are not coalesced, and they stay ahead of a release at the same position.

### Observation

| Field | Type | Default | Basis | Replaces |
|-------|------|---------|-------|----------|
| `max_observation_taps` | `TapCount` | 128 | Carried over. An excess is a compile error | `LIMIT-0020`, `LIMIT-0062` |
| `telemetry_ring_frames` | `FrameCount` | 4 096 | Carried over. Lossy under HOST-INV-019 | `LIMIT-0021` |
| `analyzer_fft_size` | `FrameCount` | 2 048 | Carried over. Reported only, no consumer | `LIMIT-0022` |

Studio's Analyze view shows a gap and the number of lost frames.

### Mixing

| Field | Type | Default | Basis | Replaces |
|-------|------|---------|-------|----------|
| `max_mix_channels` | `MixChannelCount` | 256 | Chosen. Counts the plan's `Channel` nodes (`SOUND-INV-031`) | — |
| `max_buses` | `BusCount` | 64 | Chosen. Counts the plan's bus strips (`SOUND-INV-034`) | — |
| `max_sends_per_channel` | `SendCount` | 16 | Carried over. Counts the send nodes of one channel or bus, before and after the fader together | `LIMIT-0024` |

Every channel and return strip declares a stereo meter tap (`SOUND-INV-037`). A plan can therefore fit
`max_mix_channels` and still be refused by `max_observation_taps`. The report names the limit that bound it.

### Memory

| Field | Type | Default | Basis | Replaces |
|-------|------|---------|-------|----------|
| `prepared_immutable_bytes` | `PreparedBytes` | 64 MiB | Chosen | `LIMIT-0073`, in aggregate |
| `mutable_state_bytes` | `PreparedBytes` | 32 MiB | Chosen. Grows with polyphony | `LIMIT-0073`, in aggregate |
| `buffer_scratch_bytes` | `PreparedBytes` | 16 MiB | Chosen | `LIMIT-0002`, `LIMIT-0003` |

Parameter slots and control slots have no count of their own. They are charged here and through `max_nodes`. A delay
line (`SOUND-INV-033`) is charged to `mutable_state_bytes`, with the same figure the renderer allocates by.

### Optional sampler selection preparation

[ADR-0026](../decisions/ADR-0026-minimum-sample-map-and-zone-model.md#phase-10a-explicit-firstmatch-integration-amendment)
creates this group. It is off by default, and `HostProfile::with_sampler_selection` sets all four limits. They bound
preparation, not CPU time, and are checked before lowering.

| Field | Type | Checked amount |
|-------|------|----------------|
| `sampler_selection_zones` | `SamplerZoneCount` | Zones, summed over the selected sampler nodes |
| `sampler_selection_work` | `SamplerSelectionWork` | Steps to build the selectors, summed |
| `sampler_selection_prepared_bytes` | `PreparedBytes` | Retained map layouts, summed, with zones and headers |
| `sampler_selection_scratch_bytes` | `PreparedBytes` | The largest scratch that one selector build needs |

The map layouts also count towards `prepared_immutable_bytes`, and both bounds must fit. PCM counts once, through the
sample table. An amount that cannot be represented is refused.

### Scripts

| Field | Type | Default | Replaces |
|-------|------|---------|----------|
| `max_instructions_per_program` | `InstructionCount` | 256 | `LIMIT-0032` |
| `max_sources_per_program` | `SlotCount` | 32 | `LIMIT-0033` |
| `max_state_slots_per_program` | `SlotCount` | 16 | `LIMIT-0034` |
| `max_locals_per_program` | `SlotCount` | 16 | `LIMIT-0035` |
| `max_eval_stack_depth` | `SlotCount` | 64 | `LIMIT-0036` |
| `max_arrays_per_program`, `max_array_elements` | `SlotCount` | 16 and 256 | `LIMIT-0039` |
| `max_emits_per_program` | `SlotCount` | 4 | `LIMIT-0042` |
| `mod_matrix_slots_per_voice` | `SlotCount` | 16 | `LIMIT-0023` |
| `script_host_slots_per_voice` | `SlotCount` | 16 | `LIMIT-0041` |

All defaults are carried over from V1. A modulation edge into a voice-scope parameter takes one matrix slot
(`SOUND-INV-027`), and an installed voice-scope script takes one host slot.

The report also gives `script_instructions_per_quantum`: instructions times evaluations times admitted instances. No
limit refuses on it. A separate warning, `AudioScriptWork`, compares the weighted work of one program with
`max_instructions_per_program`. The [render contract](spec-sound-core-render-contract.md) defines that warning.

### Recording

[ADR-0024](../decisions/ADR-0024-recording-take-and-commit-semantics.md) fixes the units, and the
[recording contract](spec-recording-takes-and-commit.md) fixes custody and finalization. These fields bound the engine's
capture stores in `perty_engine::recording`.

| Field | Type | Default | Meaning at the limit |
|---|---|---|---|
| `max_held_notes_per_take` (`H`) | `HeldNoteCount` | 32, provisional | Stop before onset `H + 1` and use the finalization reserve. Session limit |
| `max_recorded_events_per_take` (`E`) | `EventCount` | 4 096, provisional | Each onset, release, sustain or expression record costs one. Stop before `E + 1`. Session limit |
| `max_tracked_input_notes` | `TrackedInputNoteCount` | Required, positive | All held keys, captured or not. At least `H`. Overflow invalidates pairing until reset. Session limit |
| `max_capture_sources` | `CaptureSourceCount` | Required, positive | Refuse more sources at arm |
| `max_capture_passes` (`P`) | `CapturePassCount` | Required, positive | Empty passes count. Seal before `P + 1`. Session limit |
| `max_pending_capture_results` | `CaptureResultCount` | Required, positive | Active and sealed results. Refuse when full. A commit alone does not free one |
| `max_capture_bytes` | `PreparedBytes` | Required, positive | All capture storage. Refuse the arm, or stop at the last item that is fully retained |
| `max_audio_capture_frames` | `FrameCount` | Required, positive | Frames per audio segment. Seal before the first excess frame. Session limit |
| `max_projection_ticks` | `ProjectionTickCount` | Required, positive | Table entries per interval. Refuse before allocation |
| `capture_lateness_allowance` | `FrameCount` | Required, zero allowed | The source watermark of `TAKE-INV-001` |

The first two replace `LIMIT-0051`. The other eight form the optional `CaptureLimits`. A profile for rendering omits
them, and capture preparation then refuses with `MissingConfiguration`. Construction checks that the values are positive
and that the tracker covers `H`. Storage preparation checks that the layout is representable and within the byte budget
before it allocates.

**Studio's recorder does not read these fields.** `LoopRecordConfig` in `crates/render` takes its bounds from the project
crate's `RecordingLimits`, a different type with the same name. Studio allows 2 048 projected notes and 32 passes per
take. There is no separate limit on held keys. A note-on reserves room for its release, and the take stops when it is
full. The engine capture stores have no shipped caller. Which of the two should own the limits of a shipped take is an
[open decision](#unresolved-questions).

### Cost

| Field | Type | Default | Basis |
|-------|------|---------|-------|
| `predicted_quantum_cost_ratio` | `CostRatio` | 0.15, advisory | Derived from the worst-to-median block spread of 6.8 in `pertylizer@3363410e:plans/v2/evidence/phase-00a/EVD-0003-cpu-memory-timing-baseline.md`: `0.15 x 6.8` is about 1 |

- It never refuses (HOST-INV-015).
- It is a ratio of times. The budget is `Q / sample_rate` seconds, so the same plan has a quarter of the budget at
  192 kHz that it has at 48 kHz.
- For a graph with audio nodes, the prediction sums a cost per node at 48 kHz. It scales the sum by instances,
  oversampling and rate, and adds modulation edges and script instructions. The weights are constants in the compiler
  and have no evidence record in this repository.
- For a plan with declarations only, the prediction uses the per-voice slope of the same evidence record.
- No figure was measured with a host, a device or a deadline.

### Profiles Studio constructs

The tables above give the engine defaults. The native render jobs start from them and change these values. All of the
values are provisional. They are built behaviour, not a selection under ADR-0054, and whether to accept them is an
[open decision](#unresolved-questions).

| Value | Preview: audition and pattern loop | Arrangement: playback, inspection, analysis and WAV export |
|---|---|---|
| `maximum_block_size` | 256 | 256 |
| `channel_layout` | `Stereo` | `Stereo` |
| `source` | `CapabilitySource::Offline` | `CapabilitySource::Offline` |
| `session_event_share` | 128, the default | 1 024 |
| `max_events_per_quantum` | 360, plus the release headroom | 1 256 |
| `release_event_share`, `release_hold_capacity` | Raised by `with_stealing_release_headroom` to fit the instrument's voices | 40, the defaults |
| `max_observation_taps` | 128, the default | 2 048 |
| `buffer_scratch_bytes` | 16 MiB, the default | 64 MiB |
| `sampler_selection_zones` | 256 | 256 |
| `sampler_selection_work` | 100 000 000 | 100 000 000 |
| `sampler_selection_prepared_bytes` | 16 MiB | 16 MiB |
| `sampler_selection_scratch_bytes` | 128 MiB | 128 MiB |

The arrangement values exist because a complete song has more prepared targets and meter taps than one instrument. The
scratch budget is larger because the event scratch grows with `max_events_per_quantum`.

## Lifecycle and timing

1. **Construction**, off the audio thread. The caller supplies the capabilities and the limits. Every field and relation
   is validated.
2. **Admission**, off the audio thread, once per prepared plan. The compiler returns a report and either a plan or a
   `CompileError`.
3. **Preparation**, off the audio thread. The carries, buffers and node state are allocated and a `StreamEpoch` is
   issued. Rate, layout and capacity are fixed for its life.
4. **Execution**, on the audio thread. The renderer reads no profile field, allocates nothing and takes no lock.
5. **Retirement.** A reset has one active renderer and one secondary slot for a pending, fading or retired one. The fade
   lasts `Q` frames. The complete old owner is returned and reclaimed off the audio thread. The
   [host I/O lifecycle](spec-host-io-lifecycle.md) gives the rules of each owner.
6. **Re-preparation**, after any profile change or terminal fault. A new epoch invalidates every timestamp of the old
   one.

## Failure and diagnostics

| Situation | Result | Visible in |
|-----------|--------|------------|
| A field is outside its own range, or two fields are inconsistent | Profile construction fails and names the fields | Caller error |
| A job asks for a rate outside the engine's range | The job is refused before a profile exists, with the rate and the range | Job error |
| A plan exceeds an admission-checked limit | `CompileError` with field, both amounts and responsible object | Report and error |
| A plan exceeds a node's intrinsic capacity | `CompileError` that names the node. No profile setting raises it | Report and error |
| The predicted cost exceeds the advisory budget | `CompileWarning`, and compilation continues | Report |
| Warning storage cannot be reserved or is exceeded | The warnings are marked incomplete. The first error is kept, otherwise the plan is refused | Report and error |
| The live queue is full, or a note-on finds no hold or identity | Dropped before acceptance and counted by missing resource | Diagnostics report |
| A release, expression or bend names no live note | Refused and counted as an orphan | Diagnostics report |
| A note is stolen while an update waits, or its release arrives later | No effect on the new note, counted under its own name | Diagnostics report |
| A key is released whose note-on was refused | The live owner retires its tombstone. No event and no count | Nowhere |
| An ingress stamp is earlier than the last accepted one, or beyond the horizon | Refused and counted, each under its own name | Diagnostics report |
| A session or transport command does not fit its store | Refused before it gets a timestamp. State is unchanged and no drop is counted | Caller result |
| An activation is offered to an occupied slot | Refused, with the reason | Caller result and diagnostics report |
| A caller-supplied span exceeds the event cap in one quantum | `RenderError` before state or output changes | Caller result |
| A producer exceeds its share, a sealed batch, the scheduled store or the internal arena | HOST-INV-021's terminal fault | Diagnostics report |
| A lossy ring is full | The oldest data is evicted and counted | The reader |
| A capture configuration or reservation cannot be admitted | Refused before arm. No other data changes | Capture result |
| A session limit is reached | The activity stops, and everything already produced is kept | Capture result |
| A callback exceeds `maximum_block_size` | Terminal fault: silence, invalid carries and `needs_reprepare` | Diagnostics report |

Sizing fields have no failure row because no plan can exceed them.

## Real-time and resource constraints

- The profile is read only off the audio thread.
- Everything the audio thread needs is allocated at preparation: the carries, sealed batches, event scratch, recording
  buffers and node state.
- The render loop never consults a limit to decide whether to allocate.
- Publication allocates nothing and reads only declared capacities.

## Finite identity endurance controls

Process-local identities never wrap and are never reissued. An exhausted issuer refuses for good.

| Identity | Issued values |
|---|---|
| Observation store, note table, publication arbiter, ingress store, mixed transfer | `u64`, 1 to MAX - 1 |
| Stream epoch | `u32`, 0 to MAX - 1 |
| Plan and connection generation | `u64`, 1 to MAX |
| Observation handoff generation | `u64`, 0 to MAX |
| Note index and generation | `u16` index and `u32` generation, 0 to MAX. An index whose generations run out is retired |

Each exhaustion has its own error. Arbiter exhaustion is `ProfileError::ArbiterIdentitySpaceExhausted`.
`PlanIdentityExhausted` keeps the report, and the last admitted plan stays usable. A candidate that is refused or
cancelled may have used up identities.

With the mixed feature, a control reuses one live index for 65 540 note cycles under four callback partitions and
expects equal audio, equal counts and no allocation. It is a software control. It is not production endurance evidence
and selects no capacity.

## Conformance tests

A gap means that no test covers that part of the rule.

| Invariant | Tests and gaps |
|-----------|----------------|
| HOST-INV-001, HOST-INV-002 | `a_prepared_plan_renders_after_its_profile_is_dropped` |
| HOST-INV-003 | `the_report_says_whether_the_capabilities_were_queried_or_declared` (declared only). Gap: no test checks the source that `offline` or `from_device` reports |
| HOST-INV-004 | `no_profile_field_carries_a_quantum`, and a compile-time assertion that `QUANTUM_FRAMES` fits `QuantumOffset`. Whether a default was reasoned from the number is a review check |
| HOST-INV-005 | `every_field_is_admitted_by_exactly_one_rule` |
| HOST-INV-006 | `each_refusal_names_its_field_both_amounts_and_the_responsible_object`, `a_memory_refusal_names_the_node_rather_than_the_plan`, `zero_overflow_and_explicit_marker_never_allocate_or_admit_incomplete_findings`, `late_capacity_failure_vetoes_success_but_preserves_an_established_error_and_cold_drops` |
| HOST-INV-007 | `every_limit_a_plan_can_exceed_has_a_refusal_case` requires the cases to equal the 38 checked fields |
| HOST-INV-008 | Gap: no test raises every profile field against a node's own bound |
| HOST-INV-009 | `a_note_on_that_cannot_take_all_three_resources_is_dropped_with_the_resource_named`, `the_live_boundary_s_drops_reach_the_structured_report_with_the_cause_kept`, `an_orphan_release_reaches_the_structured_report_and_not_the_drop_count`, `a_live_producer_declaring_no_stealing_still_drops_the_note_on_by_name`, `late_live_input_keeps_actual_time_and_refused_on_tombstones_do_not_release_another_note`. Gap: ADR-0047's never-minted counter |
| HOST-INV-010 | `engine_depends_only_on_core_script_and_thiserror` keeps serialization out of the profile's crate. Gap: no test loads one project under two profiles |
| HOST-INV-011 | `the_cost_model_reproduces_the_two_figures_the_evidence_states`, `the_default_horizon_clears_its_floor_at_every_admissible_block_size`. Gap: no fixture admits one plan at two rates |
| HOST-INV-012 | `varying_caller_block_sizes_produce_the_same_audio`, `a_maximum_block_below_one_quantum_is_admitted_and_renders_the_same_audio`, `a_block_size_below_one_quantum_is_admitted` |
| HOST-INV-013 | `the_horizon_pair_a_simulated_stamp_beyond_it_is_refused_and_one_inside_admitted`, `the_renderer_no_longer_evaluates_the_forward_horizon`, `an_arrival_stamped_event_is_counted_as_such`, `a_simulated_stamp_inside_the_horizon_is_admitted_and_moves_no_arrival_counter` |
| HOST-INV-014 | `an_admitted_sum_fits_a_budget_equal_to_its_own_prepared_bytes`, `the_scratch_budget_counts_what_preparation_actually_allocates` |
| HOST-INV-015 | `the_advisory_cost_budget_warns_and_never_refuses`, `no_advisory_field_can_produce_a_compile_error` |
| HOST-INV-016 | `a_horizon_below_the_block_plus_quantum_floor_fails_naming_both_fields`, `a_rate_outside_the_accepted_range_fails_construction_naming_both_fields`, `a_rate_above_the_accepted_range_also_fails`, `both_endpoints_of_the_accepted_range_are_admissible` |
| HOST-INV-017 | `script_host_slots_below_mod_matrix_slots_fail_naming_both`, `raising_the_host_slots_alone_is_accepted` |
| HOST-INV-018 | `every_counted_quantity_refuses_a_zero_capacity`, `a_cost_ratio_refuses_nan_from_both_constructors`. The `compile_fail` examples of `HeldNoteCount` refuse a conversion to `VoiceCount`. Gap: nothing enumerates the fields by quantity and kind |
| HOST-INV-019 | `a_saturated_reader_loses_the_oldest_frames_and_is_told_how_many`, `slow_consumer_counts_evicted_oldest_frames_and_retains_newest` |
| HOST-INV-020 | `all_configuration_is_required_and_every_positive_field_rejects_zero`, `aggregate_byte_limit_accounts_for_every_result_before_allocating`, `exhausted_ordinary_storage_preserves_data_and_all_finalization_reserves`, `stalled_notifications_and_result_readers_do_not_release_entitlement`. For Studio's recorder: `pattern_loop_live_recording_audible_tail_and_reserved_release_capacity` |
| HOST-INV-021, construction and ingress | `every_share_refuses_zero_under_its_own_name`, `the_share_sum_may_equal_the_cap_but_not_exceed_it`, `the_live_share_must_cover_the_whole_ingress_queue_not_a_typical_occupancy`, `the_scheduled_window_must_cover_the_compiled_floor_exactly_at_the_boundary`, `an_index_space_below_max_held_notes_is_refused_at_construction`, `no_stealing_ingress_refuses_a_release_share_below_its_queue_depth`, `stealing_ingress_reserves_release_share_for_deferred_indices` |
| HOST-INV-021, plan admission | `an_over_full_window_is_found_wherever_it_sits`, `two_authored_sources_that_each_fit_are_refused_together`, `authored_retained_future_is_admitted_above_the_compiled_floor`, `a_loop_wrap_puts_the_tail_and_the_head_in_one_window`, `a_loop_shorter_than_a_quantum_is_not_a_special_hole`. Gap: no named test replaces a tempo map and keeps the old pair on failure |
| HOST-INV-021, runtime | `a_share_overrun_is_a_fault_even_while_the_quantum_total_has_room`, `a_renderer_internal_emission_may_not_enter_the_external_batch`, `actual_internal_cap_plus_one_ends_the_epoch_and_silences_the_entire_callback`, `actual_authored_cap_plus_one_silences_the_entire_callback`, `a_quantum_over_its_event_capacity_is_rejected_before_anything_is_mutated`, `both_high_water_marks_survive_a_quieter_pass`, `ordinary_owner_refuses_real_programs_instead_of_silently_omitting_them` |
| HOST-INV-022 | `an_offer_is_refused_while_a_retired_activation_is_uncollected`, `the_retired_schedule_comes_back_rather_than_being_dropped`, `the_boundary_mass_release_is_charged_to_the_session_share`, `a_seek_restores_controller_and_automation_as_separate_layers`, `a_crossing_notes_gate_is_cut_whether_or_not_automation_touched_it`. `every_limit_a_plan_can_exceed_has_a_refusal_case` covers a batch above the session share |
| HOST-INV-023 | `a_subscription_is_admitted_against_the_plans_taps_and_refused_by_name`, `observation_changes_no_sample_with_no_reader_one_reader_or_a_saturated_one`, `telemetry_is_bit_invariant_and_allocation_free_on_audio_thread`, `concurrent_live_subscribe_unsubscribe_and_reads_never_tear_or_leak`, `reordered_taps_keep_the_handle_and_never_mix_old_and_new_plan_frames`, `exhausted_store_ids_refuse_permanently_without_reissuing_a_foreign_handle_owner` |

Identity exhaustion is covered by `issue_arbiter_id_is_unique_under_concurrent_last_ids_and_refuses_permanently`,
`issue_table_id_is_unique_under_concurrent_last_ids_and_refuses_permanently`,
`ingress_store_issuer_is_unique_under_concurrent_last_ids_and_refuses_permanently`,
`concurrent_plan_issuers_never_alias_at_the_ceiling`, `generation_exhaustion_never_wraps_or_reuses` and
`repeated_live_identity_and_credit_reuse_recovers_from_overload_with_partition_invariant_audio`.

## Unresolved questions

| Question | Owner |
|----------|-------|
| Whether to build ADR-0047's never-minted counter or to amend ADR-0047 | ADR-0047 |
| Whether the values in [*Profiles Studio constructs*](#profiles-studio-constructs) are accepted, and on what evidence | ADR-0054 |
| Whether live keys in previews and loop recording needed the reselection that ADR-0054 requires before a production live adapter | ADR-0054 |
| Whether the engine profile or the project's recording limits bound a shipped take | ADR-0024 |
| Whether to remove the fields without a consumer, or to let lowering declare the graph and expansion sizes | ADR-0021 |
| Which stage-count limit a note rack should have, now that the 32-node limit does not reach it | ADR-0021 |
| Values for the eight required recording fields, and the lateness allowance of a physical source | ADR-0024, ADR-0022 |
| A threshold for the script-work aggregate | A measured cost per instruction |
| Whether a reset should fade for `Q` frames or for a constant time. `Q` frames last about 1.45 ms at 44.1 kHz and 0.33 ms at 192 kHz | ADR-0009 |
| How `Hardware` and `Arrival` order at one sample, and whether the horizon suits a measured clock | ADR-0022, ADR-0023 |
| Whether `max_mix_channels` and `max_observation_taps` should be coupled | ADR-0027 |
| Where a profile is stored and who may edit it | ADR-0013, ADR-0029 |
| Layouts wider than stereo | ADR-0041 |

## Software mixed capture and monitor supplement

The mixed owner in `crates/engine` is compiled only with the `mixed-transfer-rehearsal` feature. No default build enables
it. The engine sets no recording, monitor or PCM grant of its own. The caller supplies the capture limits and the byte
budgets, and preparation checks the requested layouts against them before it publishes an owner. The producer shares and
render limits above still apply.

ADR-0094 and ADR-0096 describe numeric grants of an application that is not in this repository. Those numbers bind
nothing here. They are in `pertylizer@3363410e:plans/v2/specs/spec-host-profile-and-render-limits.md`.
