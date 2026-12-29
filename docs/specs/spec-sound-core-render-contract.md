# SPEC: Sound Core Render Contract

| Field | Value |
|---|---|
| Status | Current |
| Phase | 1–10B |
| Created | 2026-08-19 |
| Last reviewed | 2026-12-29 |
| Based on | ADR-0001, ADR-0004, ADR-0005, ADR-0006, ADR-0007, ADR-0021, ADR-0023, ADR-0025, ADR-0026, ADR-0027, ADR-0032, ADR-0037, ADR-0040, ADR-0041, ADR-0042, ADR-0043, ADR-0046, ADR-0047, ADR-0048, ADR-0049, ADR-0050, ADR-0051, ADR-0055, ADR-0059, ADR-0065, ADR-0080, ADR-0081, ADR-0083, ADR-0104, ADR-0105, ADR-0106, ADR-0107 |
| Invariant prefix | `SOUND` |
| Supersedes | — |
| Superseded by | — |

Allowed status values are defined in [README.md](README.md). Only a `Current`
specification constrains implementation.

## Scope

This is the current contract of the Sound Core renderer, compiler, plan, runtime
state and arena in `perty-engine`.

## Non-goals

Project lowering belongs to `perty-render` and has no specification of its own.
Device I/O, host lifecycle and plan replacement on a live host belong to
[spec-host-io-lifecycle.md](spec-host-io-lifecycle.md).

Sample-rate conversion outside the instrument voice-sum exit and layouts beyond mono and stereo are out of scope.

## Terminology

The [shared glossary](../architecture/glossary.md) defines *render plan*, *render quantum*,
*host profile*, *sample time*, and *stream epoch*. Here, `Q` is the current
render quantum in frames and the *arena* is the renderer-owned preallocated
storage assigned to compiled signal lifetimes.

## Accepted decisions

| ADR | Current rule represented here |
|---|---|
| [ADR-0001](../decisions/ADR-0001-internal-render-quantum.md) | Host blocks are rendered through fixed internal quanta and carry semantics |
| [ADR-0004](../decisions/ADR-0004-native-node-representation.md) | Admission prepares a node dispatch entry; the hot loop is independent of the catalog |
| [ADR-0005](../decisions/ADR-0005-buffer-liveness-strategy.md) | Conservative deterministic liveness reuse with declared safe in-place processing, over physical regions per ADR-0041 |
| [ADR-0006](../decisions/ADR-0006-parameter-ramp-representation.md) | A parameter slot's runtime value is a linear segment between two resolved values; a retarget starts from the current value; a sample-positioned control is never smoothed |
| [ADR-0007](../decisions/ADR-0007-parameter-modulation-laws.md) | A declaration names one modulation law from a closed set and the parameter slot composes the layers in one order; a kernel reads a resolved value and composes nothing |
| [ADR-0021](../decisions/ADR-0021-host-profile-and-admission-policy.md) | Resource limits are preparation inputs and excess plans are refused before render |
| [ADR-0025](../decisions/ADR-0025-tuning-representation-and-ownership.md) | A note carries a key and a velocity; a prepared tuning turns the key into a frequency |
| [ADR-0026](../decisions/ADR-0026-minimum-sample-map-and-zone-model.md) | A sample zone selects by key and velocity and carries root, fine tuning, region, loop, gain and a prepared sample held once per plan; a sampler can start on a declared trigger destination |
| [ADR-0027](../decisions/ADR-0027-observation-and-analyzer-ownership.md) | An observation tap is a compiler artifact a node kind declares, present in the plan whether or not it is read, and passive toward every downstream signal |
| [ADR-0032](../decisions/ADR-0032-sample-time-and-event-timestamps.md) | Engine time, plan position, epoch, and quantum-local offsets remain distinct |
| [ADR-0037](../decisions/ADR-0037-render-quantum-value.md) | `Q` is 64 frames, and ADR-0037 fixes it finally rather than provisionally |
| [ADR-0040](../decisions/ADR-0040-v2-owns-its-dsp.md) | The engine owns the DSP it renders, and no kernel carries a two-engine policy |
| [ADR-0041](../decisions/ADR-0041-interleaved-internal-channel-layout.md) | At base rate one signal is one interleaved arena region of `Q` frames of `c` channels, at a recorded offset and length |
| [ADR-0042](../decisions/ADR-0042-envelope-segment-shape.md), [ADR-0105](../decisions/ADR-0105-envelope-curves-and-time-scale.md) | An envelope segment has an exact frame count and an authored curve; a time scale multiplies the durations |
| [ADR-0080](../decisions/ADR-0080-explicit-terminal-mono-fold.md) | Explicit terminal half-sum with wider intermediates; direct narrowing edges still refuse |
| [ADR-0043](../decisions/ADR-0043-event-deferral-and-late-clamp.md) | A late event is clamped forward without rewriting its stamp; its sample and control effects follow the clamped render position |
| [ADR-0046](../decisions/ADR-0046-destination-quantum-admission.md) | Capacity is admitted before rendering; the renderer never moves an event to make a quantum fit |
| [ADR-0047](../decisions/ADR-0047-note-identity-in-the-event-contract.md) | A note-on names an occurrence as well as its node; a release names the occurrence alone |
| [ADR-0048](../decisions/ADR-0048-note-obligations-across-plan-replacement.md) | Compatible plans retain actual table authority; reset retires the scoped old owner; rebuilding with outstanding obligations stays refused |
| [ADR-0049](../decisions/ADR-0049-tempo-ramp-law.md) | A tempo ramp interpolates the beat's length, not the tempo number, so the conversion stays inside the four operations |
| [ADR-0050](../decisions/ADR-0050-transport-activation.md) | A rendering stream moves to a new mapping through one activation value adopted whole at a quantum boundary |
| [ADR-0051](../decisions/ADR-0051-locate-catch-up-gate-exception.md) | A gate held by an open note is restored as `ZERO`, and a crossing release keeps its gate-down |
| [ADR-0055](../decisions/ADR-0055-refuse-unimplemented-loop-playback.md) | A loop-bearing activation is refused at the runtime offer until sample-exact wrapping exists; the interval cannot become active-but-unenforced state |
| [ADR-0059](../decisions/ADR-0059-velocity-composition.md), [ADR-0107](../decisions/ADR-0107-instrument-velocity-filter.md) | Velocity scales the envelope, the voice output and the multimode filter cutoff, each with its own sensitivity |
| [ADR-0104](../decisions/ADR-0104-v2-catalogue-and-crate-independence.md) | The engine depends on no V1 crate |
| [ADR-0106](../decisions/ADR-0106-instrument-oversampling.md) | Instrument voice-sum exit, qualified conversion filters and composed latency |

## Invariants

1. **SOUND-INV-001 — Preparation before rendering.** Graph validation,
   scheduling, node admission, resource accounting, buffer assignment, and
   prepared data construction happen off the render path.
2. **SOUND-INV-002 — Bounded hot path.** Rendering allocates no heap memory,
   acquires no blocking lock, performs no I/O or logging, and makes no graph,
   name, or topology decision.
3. **SOUND-INV-003 — Immutable plan.** A compiled plan is immutable during
   rendering. Each renderer instance owns separate mutable node and stream
   state.
   [ADR-0083](../decisions/ADR-0083-native-compiled-voice-continuation.md) permits
   a checked immutable-plan binding exchange at a quantum boundary while retaining
   actual state for its exact native layout/program case. It mutates neither plan.
4. **SOUND-INV-004 — Host-profile admission.** A plan exceeding its
   `HostProfile` or `RenderLimits` is refused before rendering with an
   attributable resource report. Rendering never truncates the admitted plan to
   fit.
5. **SOUND-INV-005 — Quantum execution.** Caller blocks up to the admitted
   maximum are split into consecutive internal quanta of the current `Q`; carry
   behavior preserves output across arbitrary caller block partitioning.
6. **SOUND-INV-006 — Typed event time.** An event crossing into the renderer
   retains its `StreamEpoch` and absolute `SampleTime`. Its quantum index and
   quantum-local offset are derived only after epoch validation, and they are
   derived from the event's **render position** rather than from its stamp;
   neither is stored in the event envelope. The two coincide unless
   SOUND-INV-016's late clamp moved the event. When an event takes effect is
   decided by what it moves rather than by which payload carried it, per
   SOUND-INV-016.
7. **SOUND-INV-007 — Graph validation.** Compilation refuses unknown nodes or
   ports, wrong directions/domains, illegal fan-in, cycles without an explicit
   feedback boundary (`SOUND-INV-036`), missing required
   output structure, and any channel-layout mismatch no permitted conversion
   resolves, with path-local structured diagnostics. Layout refusal happens
   before admission reports resources, so the renderer never receives a plan
   with an unresolved layout. Fan-in is illegal on every port but one that
   declares it (`SOUND-INV-031`), whose cables the compiler sums.
8. **SOUND-INV-008 — Deterministic lowering.** Stable semantic identities lower
   to compact runtime slots and a deterministic schedule independent of source
   declaration order.
9. **SOUND-INV-009 — Channel storage.** A signal occupies one arena region of
   `c * F * Q` samples (F is 1 at base rate or the instrument oversampling factor), frame-major:
   sample `(f, ch)` is at `f * c + ch`. A region
   is an offset and a length the plan records, not an index times the quantum,
   and a mono signal is `F * Q` contiguous samples. A kernel is told its channel
   count and must be correct for every count its own ports admit. Channel
   layout is a property of a port and its edge and fixes the region's width; a
   layout the build cannot render is not constructible. A layout is an **ordered**
   sequence of channels — channel 0 of a stereo signal is the left channel — and
   no conversion, copy, or boundary operation may permute it silently. This phase
   admits `Mono` and `Stereo` and refuses every other layout rather than
   inventing one. Which layout a port carries is its kind's own declaration, and
   `every_kernel_admits_exactly_one_channel_on_every_port` pins it for the built-in kinds.
   Three kinds can mix layouts: `StereoToMono` reads Stereo and writes Mono
   (`SOUND-INV-038`), `VoiceOutput` takes stereo audio beside mono control inlets, and a
   script declares its own ports, which can put a stereo output beside mono inputs.
10. **SOUND-INV-010 — Safe reuse.** Two overlapping live values never share
    storage: their physical sample ranges do not intersect at all, partial
    overlap included. Liveness is per signal rather than per channel, and an
    observation tap is a reader that extends the range it observes. Assignment
    is a pure function of the compiled plan: chains are requested in one total
    order — ascending schedule index of the operation that writes each chain's
    first value — and served first fit by ascending offset from a free list of
    physical regions that coalesces on release, splitting any hole larger than
    the request and appending a region exactly its own length at the arena's
    **exclusive-end** extent when nothing fits. In-place processing occurs only
    where the node declares it safe, no later read needs the input, and the two
    layouts are identical. The strategy is verified by two checks, neither
    optional: a structural check that no two overlapping live ranges were given
    intersecting ranges, over every compiled plan in the suite, and a behavioral
    check that compiling with reuse disabled renders bit-identical audio. That
    disabled mode exists for the check alone and no host profile reaches it.
11. **SOUND-INV-011 — Explicit silence.** An unpatched input reads defined
    silence rather than data left by a previous arena tenant.
12. **SOUND-INV-012 — Closed render entry.** Admission resolves the node's
    prepared data, mutable state shape, ports, controls, kernel entry, and
    in-place eligibility. Adding a node does not add renderer control flow.
13. **SOUND-INV-013 — The engine owns its rendered DSP.** Every
    kernel reachable from the render loop lives in this crate, and no kernel takes
    a parameter that selects between two engines' laws. Under
    [ADR-0104](../decisions/ADR-0104-v2-catalogue-and-crate-independence.md) no V1
    crate may be a dependency. This workspace contains none, and `crate_boundary`
    pins the exact normal dependencies: `perty-core` reaches only `thiserror`;
    `perty-script` adds `perty-core` and `libm`; `perty-engine` depends on
    `perty-core`, `perty-script` and `thiserror`. Each node kind justifies itself
    by executable checks of its own rather than by likeness to V1.
14. **SOUND-INV-014 — Explicit conversion.** The only implicit conversion this
    phase inserts is mono to stereo, duplicating each sample into both channels
    of one wider region. A direct stereo-to-mono edge is a compile error naming
    the edge, both endpoints and both layouts; no down-mix is summed by default.
    An explicit `StereoToMono` node follows `SOUND-INV-038` and is never inserted
    by edge validation.
    Every conversion is a scheduled operation with an identity, visible in the
    schedule, in the plan's buffer count, in the arena extent the resource
    report states as scratch bytes, and in diagnostics. An output whose layout
    matches the stream is one contiguous copy; where it does not, the resolving
    conversion is an ordinary scheduled operation. A **declared** wider input —
    a mixer stage's (`SOUND-INV-031`, `SOUND-INV-032`) — receives the same
    scheduled widening on the validator's record of the edge, so a kernel never
    reads a region narrower than its port. The widening is
    scheduled per voice instance where the stage is in the voice scope. The
    voice sum's seed copies a source already in the output's layout **verbatim**
    and widens only a mono one, decided from the lengths the arena bound.
    External boundaries convert at the edge and never reinterpret
    an arena region.
15. **SOUND-INV-015 — Channel coverage.** A node kind may not be added without
    tests at every channel count its own ports admit. A kernel whose ports admit
    only one channel is tested at one, with a test asserting that its port table
    admits only one, so the exemption is checked rather than assumed.
16. **SOUND-INV-016 — Sample-positioned effects.** ADR-0001 splits when an event
    takes effect, and the split is a property of the **effect**: a note-on,
    note-off, gate or retrigger occurs at the sample its **render position**
    names, while a control-rate response begins at the first quantum boundary at
    or after that position, under clause 13's causality rule. An event's render
    position is its declared sample unless
    [ADR-0043](../decisions/ADR-0043-event-deferral-and-late-clamp.md)'s preserving
    late clamp moved it to the first not-yet-rendered boundary; ADR-0046 removes
    capacity as a second reason to move an event.
    **This is stated over the render position rather than over the declared sample**
    because the clamp alone separates the two: a late event does not take effect at
    its declared sample, and an invariant written over the declared sample is false
    for it.
    The envelope's `time` is never rewritten, so the declared sample remains
    readable and the displacement remains the difference between the two.
    A node kind declares which of the two each of
    its controls is, admission compiles that declaration into the control's target,
    and the renderer reads it there. A caller therefore cannot obtain the other
    timing by choosing another payload: addressing a gate as a parameter and playing
    its node as a note reach one control under one law, and the two render
    bit-identically. A note **on** names a **node**, not one of its controls — which
    control being played moves belongs to the node kind, and a node that declares
    none cannot be addressed by a note at all. A release names no node: SOUND-INV-017
    gives it an occurrence instead. The schedule is still walked exactly
    once per quantum, so this is neither a second control evaluation (clause 4) nor
    the event-boundary quantum split clause 15 reserves for a later phase: the edges
    due in a quantum are resolved before it renders and handed to the node that owns
    them.
17. **SOUND-INV-017 — Note identity.** A note **on** names an **occurrence** as well
    as the node it plays; a release and a per-note expression event name the
    occurrence **alone**. The occurrence is the sole authority for which note an event
    resolves to.
    [ADR-0047](../decisions/ADR-0047-note-identity-in-the-event-contract.md) supplies
    it. A note-on carries both: the compiled node, which is *what is played*, and an
    identity minted from the producer's disjoint range, which is *which occurrence*.
    A release and a per-note expression event carry the identity **alone**.

    **The node address is absent from a release rather than carried and required to
    agree**, and that is a design choice with a reason. Carrying both admits an event
    whose identity names one occurrence while its node names another, and no reading
    of that event is safe: honouring the node releases the wrong note, and honouring
    the identity silently redefines what the node field means. Removing the field
    removes the case instead of adjudicating it. SOUND-INV-016's rule that a note
    event names a node rather than one of its controls is preserved where it does
    work — the on edge, where the node is what is played.

    **An identity that names no live note is an orphan.** Three cases reach that: a
    **free** index, a **superseded** generation at a live index, and an index that has
    been **retired** under the rule below. Such an event is refused and counted, never
    resolved to another note. One orphan is expected rather than a defect: the release of
    a note a steal ended (ADR-0058, SOUND-INV-025), which preparation drops before it can
    reach the loop and counts under its own name, `released_after_steal`. That is what makes
    [ADR-0046](../decisions/ADR-0046-destination-quantum-admission.md) clause 3's
    promise executable — "a later edge for it is an orphan and is counted rather than
    allowed to release another note" — which the `{ node, edge }` vocabulary before
    this record could not express at all.

    **A generation value is never reused.** The counter at an index is monotone and is
    never wound back, so no stale identity can match the generation live at its index,
    whatever retained it and for however long. When an index exhausts its generation
    space that index is **retired** — withdrawn from its producer's range and never
    minted again — rather than restarted. **Each retirement is counted**, and when a
    producer's remaining range falls below its admitted simultaneous demand that is a
    **named exhaustion condition**, reported rather than absorbed: it is not a producer
    defect, since the producer declared correctly and did not over-emit, so attributing
    it as one would be false. Recovery is building a new table, which restores the full
    index space.

    No finite identity is unconditionally alias-free, and this specification does not
    claim otherwise. What the rules above buy is the direction of failure: a width
    chosen too small costs a reported exhaustion and never a wrongly released note.

    **The index space is at least `max_held_notes`**, which the host-profile
    specification states as a construction relation.

    An identity is valid only for the identity table that minted it, is never
    persisted and never crosses a wire contract. Neither the plan identity nor the
    stream epoch scopes it alone: a re-admission changes the plan without changing the
    epoch, and a re-preparation changes the epoch without changing the plan. **The
    table's own identity is issued strictly increasing and refuses permanently on
    exhaustion**; a saturating issuer would reissue after its ceiling and make two
    tables indistinguishable, which is the one thing this scoping exists to prevent.

    An identity from any other table is **rejected and counted**, never resolved.
    ADR-0032 clause 20's epoch rejection stays a **separate and earlier** filter: an
    event from a dead stream is discarded before its identity is examined at all, so
    the two counters answer different questions and neither substitutes for the other.

    A rebuild while an obligation from the outgoing table is outstanding is **refused**.
    Rejecting the eventual release would contradict ADR-0046 clause 3's guarantee that
    an accepted obligation is never refused later, and stranding it would leave a note
    nothing can release. Compatible continuation retains the actual table and its
    minters. Live/mixed reset explicitly releases outgoing obligations under their
    original table before successful collection. Stopped isolated readmission
    returns the whole old owner and retires its compiled notes with its own
    minter and registry. Running isolated reset terminally fences that owner
    at the fade end before the same joint cold retirement. No external release
    entitlement survives either isolated owner. None of these operations is
    an in-place rebuild.
    The implemented native/structural mixed boundary is
    [ADR-0099](../decisions/ADR-0099-structural-mixed-continuation.md); a foreign
    table never gains authority merely because the plan changed.

    **A transport activation advances the allocator's generations earlier than an
    applied mass release does, and that is an amendment rather than an exception.**
    [ADR-0050](../decisions/ADR-0050-transport-activation.md) clause 5 makes it: for a
    schedule replaced at an activation boundary, the index generations move at stamping
    or at candidate build, and the authoritative table takes them when the retired value
    is collected — none of which is "at application". What is preserved is what the mass
    release is *for*: a release arriving after one resolves as an **orphan**, which the
    live-note registry delivers because it is cleared at the boundary. The protection
    against a stale identity matching a newly started note is this invariant's own
    never-reused generation, not the timing of any one release. The window in which the
    allocator lags is unobserved only while the control is the sole minter, which is
    ADR-0050 clause 8's second obligation.

    **Pitch, velocity and bend belong to SOUND-INV-021.** ADR-0047 adds identity
    and decides none of them.

18. **SOUND-INV-018 — Transport activation.** Moving a rendering stream to a new
    plan mapping through an ordinary seek happens through
    **one activation value**, built off the audio thread and adopted whole.
    The exclusive compiled-loop owner uses the consumer-specific
    [sample-exact boundary](#exclusive-compiled-loops) under ADR-0065.
    [ADR-0050](../decisions/ADR-0050-transport-activation.md) supplies it.

    **The effective point is a quantum boundary.** An activation names a requested
    engine time `T`; it takes effect at the first quantum boundary at or after
    `max(T, clock)`, and the new mapping governs the half-open engine-time interval
    from there. `T` is immutable, exactly as SOUND-INV-016 keeps an event's stamp
    immutable, and an activation whose `T` precedes the clock **at the offer** is
    **late**: it activates at the clock and is counted, so the delay is reportable.
    The offer is the moment the question is asked, because it is the moment the rule
    is about — the candidate was finished after the time it named had passed. Asked
    at adoption the answer is worthless: the clock stands on the boundary by then, so
    every request that does not fall on one would answer yes. A late activation is
    **not** the same as one displaced beyond its own snapped boundary, and neither
    implies the other: a request one frame past a boundary offered against a clock
    already at the next one is late and displaced by nothing.

    The **loop interval** in the candidate request is admitted when the candidate is built, on
    two counts that answer to two records. ADR-0046 clause 4 checks the periodic
    extension of `[start, end)` against the compiled share. `SOUND-INV-017`'s producer
    range is checked over the same pass: the notes it holds open at one instant may not
    exceed what the compiled note producer is admitted for. The subject of both is the
    pass a **wrap** replays — anchored at the loop's start, beginning with nothing
    sounding because the boundary mass release ends the previous pass, and counting a
    crossing release as the bare gate-down it is rather than as a note contract it ends.
    Neither bound implies the other.

    Ordinary activation-based loop playback **fails closed** under ADR-0055. The interval can pass
    these off-thread checks, but offering its activation returns
    `LoopPlaybackUnsupported` with the interval named, increments the refused-
    activation counter and changes neither active schedule nor loop state. The
    separate exclusive owner enables loop playback under ADR-0065; this guard
    remains required on ordinary schedulers and compiled sessions.

    **The adopted anchor is `(effective, requested position)`.** The engine-time half
    is snapped; the plan-position half is not, because moving it would seek somewhere
    other than where the caller asked. A candidate is stamped against `T`, so when the
    effective point differs from `T` every placed event is displaced by the same
    `effective - T`, and the stream carries that as **one offset applied at
    publication** rather than as a rewrite of the stamped list — the shift is uniform,
    so no per-event pass runs on the audio thread. This is a placement rather than a
    clamp: an event's engine time is a function of its plan position and the anchor,
    and the anchor moved.

    The effective point is a function of `T`, `Q` and the clock alone, so it does
    not depend on how the host partitions its callbacks. Where the boundary falls
    strictly inside the quanta a host block would render, the stream renders that
    block as two renderer calls and adopts between them, which SOUND-INV-005's
    carry behaviour already makes free.

    **Ordinary activation is not sample-exact seek.** Placement error is up to `Q - 1`
    frames, 1.33 ms at 48 kHz; what a listener hears is that plus the stream's
    existing `Q`-frame output latency, so an on-time request can be heard as much as
    `Q + (Q - 1)` = 127 frames late, about 2.65 ms at 48 kHz. Only the first `Q - 1`
    of those is new. Sample-exact looping belongs to the exclusive owner below.

    **A repeating wrap keeps its ideal phase.** ADR-0065 supplies this mechanism
    only to the exclusive owner. Ordinary activation keeps ADR-0055's guard.

    What quantum granularity buys beyond implementability is admission. Shares are
    charged per destination quantum, so a boundary-aligned activation puts the old
    stream's last events and the new stream's first events in **different quanta**;
    the junction is admissible under the two admissions the streams already passed
    and needs no third rule. A sample-exact activation would need a junction check
    in the shape of ADR-0046 clause 4's periodic loop extension.

    **Neither carry is touched.** The output carry holds audio for engine samples
    strictly before the clock, and the effective point is at or after the clock, so
    that audio was rendered under the mapping in force when it was rendered. That
    holds because adoption happens **between** renderer calls: a call spanning several
    quanta accumulates them in the carry before copying out, so an adoption inside one
    would leave the carry holding audio from both sides of the boundary.

    Between calls the live carry never exceeds `Q` frames — a call renders the fewest
    quanta that cover its request, so the remainder is under one quantum, and the
    stream starts with exactly `Q`. The `maximum_block_size + Q` the buffer is sized
    to is the peak reached **inside** a call, which is another way of seeing why
    adoption belongs between them. Discarding it would therefore deliver a gap of up
    to `Q` frames for no correctness gain. A listener therefore observes an activation `Q` frames
    after its effective engine time, which is the stream's declared added latency
    and nothing more. An operation that must silence already-rendered audio is a
    **fault** under ADR-0021, not an activation.

    **One value carries the whole adoptable state set**: the anchor, the placed and
    stamped compiled schedule with its cursor,
    and the locate catch-up batch. No runtime half owns a tempo map: positions are
    placed when a stream is admitted, so a tempo edit arrives as a newly placed
    schedule. ADR-0050 clause 3 puts the map in this set when a consumer replaces one
    during playback, and none does. A candidate may also carry a requested loop
    interval, but ADR-0055 refuses it before adoption and active loop state is absent
    from both ordinary transport halves. The stream's arbiter is neither carried
    nor swapped — ADR-0046 clause 2 admits exactly one per stream, so an adopted
    schedule inherits the latched identity of the schedule it replaces. The identity
    table is not swapped either: both schedules mint from the one table, which is
    what makes an occurrence resolvable across an activation.

    **Failure leaves the stream exactly as it was, and refusal happens at the offer
    rather than at adoption.** Most checks run while the candidate is built: admission
    of the stream and of the loop, placement against the new anchor, and stamping.
    **Offering** the candidate can refuse for exactly eight further reasons: a schedule
    paired with another stream's renderer, a schedule paired with a renderer of another
    identity table, a stream that has already faulted, a stale epoch, a candidate stamped
    against another identity table, unsupported loop playback, an occupied exchange slot,
    and a superseded sequence. Each leaves the state in force. **Six of the eight
    increment the refusal counter; the two pairing refusals do not**, and they are checked
    first: the counters belong to the stream that was offered to, and that renderer is not
    this schedule's half.
    The occupied slot is backpressure and not a fault, and it is occupied in two
    distinguishable ways: by a candidate not yet adopted, or by a retired value not yet
    collected. A diagnostic reports which. After a
    terminal fault no later call advances toward a boundary, so a candidate accepted
    then would never be adopted, never be collected, and never be withdrawable.

    **A candidate is stamped against a copy of the minter.** Stamping is not reversible
    by releasing what it minted — a note-on paired inside the list already advanced its
    index's generation and may have retired it — so the control takes a working copy
    for the build and, before stamping, releases the outgoing schedule's outstanding
    occurrences into it — a schedule records that set, the note-ons its own list never
    paired, when it is stamped. The candidate is therefore minted against the table as it
    will be **after** the activation.

    Withdrawal, including of a candidate returned refused at the offer, drops the copy:
    nothing is consumed, neither an index nor a generation. The copy is promoted when
    the **retired value is collected**, not when the offer is accepted — an accepted
    offer makes adoption infallible *if reached*, and the renderer can end the epoch
    first, in which case no later call advances toward the boundary and the activation
    never happens. A faulted epoch needs no reclamation: re-preparation issues new
    tables. **No candidate built while an activation is outstanding can be adopted**,
    which removes the window between acceptance and collection. *Outstanding* means
    accepted at the offer and not yet collected: the freshness rule below deliberately
    allows two candidates to be **built** against one in-force sequence and refuses the
    loser, and it is acceptance rather than building that closes the door. The control
    does not forbid the build, because it cannot see an acceptance — ADR-0050 clause 6's
    amendment replaces the prohibition with what a candidate *is*: the control issues
    what a candidate supersedes from the sequence it last promoted, so one built in that
    window carries a superseded value necessarily and the offer refuses it.

    The set the copy releases is what the outgoing schedule still **reserves in the
    allocator**, and that is not the set the boundary ends. They overlap without
    containing each other: a note-on paired later in the outgoing list is sounding at
    the boundary but freed its index at stamping, while an unpaired note-on beyond the
    boundary is reserved but never sounded. Each half deals with its own set. The two
    schedules also never compete for a producer's range, which a reclaim performed only
    at retirement could not deliver: a producer whose declared polyphony the outgoing
    schedule already uses would otherwise be unable to build any replacement.

    **Adoption itself is an infallible move.** Nothing between an accepted offer and
    the boundary can invalidate it, and the swap has no branch that can fail. A
    refusal discovered at the boundary would have to roll back a partly applied state
    set or fault the stream, and the atomic set exists to avoid the first while the
    second would turn a caller mistake into a terminal fault. A violation detected
    after adoption is ADR-0046 clause 7's terminal response rather than a rollback.
    Adoption **exchanges** rather than replaces: **every** piece the activation
    replaces — anchor, schedule and catch-up batch — moves into the
    return slot the off-thread half collects, so nothing is dropped on the audio
    thread. Naming a subset would be worse than naming none, because the omitted
    pieces are the ones that own allocations.

    **A note sounding at the effective point that a replaced producer started is
    ended there**, as ADR-0046 clause 6's bounded mass-release operation: one
    operation scoped to those producers, charged to the session share, never expanded
    into one event per voice. A **compiled** producer has no hold to redeem — clause 6
    gives its releases a plan entitlement instead — so ending a compiled note frees an
    identity and nothing else, and that is the whole of what this rule covers. What the
    operation must do when its scope reaches a non-compiled producer is named below as
    unsupported rather than described loosely. The scope is the retired schedule's producers and not
    everything: a seek moves plan time, it does not lift a performer's finger.

    **The operation has two halves and only one is on the audio thread.** There,
    adoption clears the retired producers' entries from the live-note registry and
    lowers the gates they name; the registry needs that scoped release and the producer
    ranges it names. Scoping the clear to a producer range is safe, and the reason has
    to be stated exactly because a plausible version of it is false: it is **not** that
    an occurrence enters the registry when its event is applied — the renderer admits
    occurrences during resolution, before the call's first quantum renders. It is that
    the candidate's events reach no render call until after adoption, so at adoption
    the registry can hold none of them whatever the order inside a call.

    The allocator half is the copy above, and it ran earlier. That is an **amendment**
    to SOUND-INV-017's mass-release rule and is recorded there: the generations move at
    stamping or at build rather than at application. What the rule is *for* is
    preserved — a later release for one of those notes resolves as an orphan, delivered
    by the registry being cleared at the boundary — and what keeps a stale identity from
    matching a note the incoming schedule started is the never-reused generation.

    [ADR-0081](../decisions/ADR-0081-combined-host-software-boundary.md) accepts a
    separate law for its bound default-off combined host: both range minters stay
    authoritative on audio; compiled candidates carry pairing tokens, not copied
    generations; compiled restoration/reseeding touches only compiled-owned rows;
    and shared playable instances are refused. Compiled transport preserves live
    holds and expression. A whole-owner reset ends old live occurrences before
    retiring their owner; explicit running mode also stops compiled custody at
    B + Q. Source key-ups remain reset tombstones rather
    than resolving through the successor's table. No in-place table rebuild,
    general shared-gate aggregation or production live adapter is admitted.

    **The copy/promotion rule covers compiled note producers.** Outside ADR-0081's
    bound software owner, three obligations remain open in ADR-0050 clause 8 as raised
    by ADR-0051: a non-compiled producer's release holds have no redemption
    authority at the boundary, so replacing such a producer's schedule is unsupported
    until holds exist; while an activation is outstanding the control must be the
    **only** minter, since a second producer minting into the authoritative table
    would be erased by promotion; and **one scalar gate reached by two producers has
    no ownership law** — a compiled note and a surviving live note can address the
    same `(node, control)`, so ending the compiled one writes `ZERO` to the gate they
    share and cuts the live note with it. The scope predicate alone does not close
    that third one, because a gate carries neither producer attribution nor depth, and
    neither does excluding an out-of-scope contract from the substitution: every
    prepared target still receives a catch-up row, so a gate a live producer holds
    would be moved by the row itself. Before multiple producers may emit onto one
    gate, target sharing across release scopes must be refused at admission, or a
    voice's gate made producer-exclusive, or a depth-and-ownership aggregation law
    designed — and with it what the catch-up row does for a gate the activation does
    not own. All three hold today because **no stream that can activate has a live
    ingress store**: building an activation is refused once a stream has adopted one,
    and store adoption is refused while an activation candidate is outstanding.
    Those two checks cover both orderings. A plan may declare a non-compiled producer
    that mints and emits, so the compiled producer is not the only possible minter and
    the check is needed. The check is on the adopted **store**: a count
    of open live notes returns to zero while both edges are still queued and neither
    has rendered, so it cannot see a note that is about to sound.

    Neither half is *replaced*: both keep the identity they were opened with, so an
    occurrence stays resolvable across an activation and the registry identity the
    renderer's foreign filter compares against does not move under it.

    **A suffix omits a release whose note-on lies before its anchor.** Seek between a
    compiled note's edges and the suffix holds a release with nothing to pair it with,
    which stamping refuses — so without this rule the commonest seek could not produce
    a schedule at all. The omission is correct rather than lenient: the boundary mass
    release ended that note and the new stream never started it. It happens where the
    suffix is built, off the audio thread, and is **counted**, so it is a named
    transformation rather than a renderer-side drop SOUND-INV-016 forbids. Note
    chasing — restarting such a note at the destination — is a different product
    choice and is not made here. The audible consequence is stated rather than hidden:
    a note sustaining across a loop wrap or a seek is cut, and not resumed.

    **What is omitted is the note contract, not the gate write.** The suffix lowers the
    release's physical gate and trigger targets at the release's own position, carrying no
    note identity, so the authored gate timeline survives the locate.
    [ADR-0051](../decisions/ADR-0051-locate-catch-up-gate-exception.md) clause 5 owns
    this. Without it a gate raised by automation at or after the destination has
    nothing left in the stream that can lower it, and the seek leaves a note sounding
    that playing through would have ended. A target with one instance and no voice group
    receives a bare `SetParameter` of `ZERO`. A voice group receives one scoped gate write
    for each contiguous span of voice rows that no later note holds, so the row of a later
    note is not cut. One release can therefore become several writes: the expanded suffix
    is admitted again against the compiled share, and the build is refused with
    `CrossingGateShare` when it does not fit. A note slot whose gate has no
    prepared parameter row is refused when the activation is built, rather than
    silently losing its gate-down.

    **The pattern loop chases notes.** `PatternLoopPlayback` in `perty-render` uses live
    input and not this activation. While it plays, a note that spans the position starts
    again there after a seek, and after an edit that replaces the loop. A note that does not
    fit in the event limits of that frame is skipped and reported. An arrangement seek leaves
    such a note silent until its next onset.

    **Freshness is a sequence, not a value comparison.** The off-thread half issues a
    strictly increasing activation sequence; a candidate names the sequence it
    supersedes and is adopted only when that equals the sequence in force. An anchor
    value cannot serve: a schedule re-placed under another tempo after the current
    tick leaves the anchor bit-identical while every future position moves. The
    candidate also carries the stream epoch and one from another epoch is refused as
    stale, exactly as an event is under SOUND-INV-006.

    The value in force starts at the sequence the stream was opened with and changes
    at **adoption alone**, never at issue. So an abandoned candidate consumes no
    sequence — the identities it reserved are the paragraph above's — and cannot wedge
    the stream, and two candidates built against one in-force value
    are ordered rather than raced: the first adopted moves the value and the other is
    refused. Because building is off-thread work of unbounded duration, a candidate
    can be finished after its requested time has passed; it then activates at the
    clock and the late counter is what makes that attributable.

    **An activation that relocates carries a catch-up batch, and it covers every
    addressable parameter rather than only the automated ones.** For a parameter with a value
    established before the new plan position the batch carries the last such value;
    for one with none it carries the value that parameter was **prepared** with.
    The second half is not a detail: a control value lives in node state across an
    activation, so seeking back to before a parameter's first automation point would
    otherwise leave the value that automation set. Covering every parameter also makes the
    batch's size exactly the plan's addressable-parameter count, which is the quantity
    admission checks. A voice group is one address, and the renderer writes its value to
    every row. The batch is built with the rest of the candidate, charged to the
    session share, and publishes completely.

    **A physical `(node, control)` gate held open by an in-scope note contract
    immediately before the destination carries `ZERO`**, whatever the last write
    before that position was. Note edges write the history like any other write, so
    a note-off before the destination lowers the gate there; this rule decides the
    remaining case, where the contract is still open.
    [ADR-0051](../decisions/ADR-0051-locate-catch-up-gate-exception.md) owns it. The
    reason is that a gate is **edge-triggered** — the kernel treats a re-asserted
    level as no edge — so automation raising a gate a note already holds is inert
    while playing through, and restoring that value after the boundary mass release
    lowered the gate is a **rising edge** that restarts an envelope no note contract
    stands behind. That is the note chasing this invariant's release rule declines.

    **The predicate is the destination-open contract and not the mass release's
    scope**, which are different sets: a forward seek can land inside a note the
    retired stream never sounded, and that gate must still be low. **In scope** means
    the replaced producer's, as the release scope is, so a seek does not lift a
    performer's finger. The substitution aggregates by **physical target**, because
    two prepared parameter slots aliasing one gate would otherwise disagree and
    whichever published last would win. Open-contract depth is tracked separately
    from the gate history, which reproduces the renderer: every resolving note-off
    writes `ZERO` even where another occurrence on that slot is still open. The rule
    decides a row's **value** and never whether the row exists, so the batch's size
    is still that count. Without it an admitted suffix is not a
    correct seek: a suffix refuses every position before its anchor, so nothing in
    the new stream carries the automation value that was in force when the user
    seeked past it. **The catch-up applies before the new stream's events at the same
    sample**, which is what a catch-up is rather than a general same-sample policy:
    the batch is the state already in force at the destination and the stream is what
    happens from there, so the other order would let a stale restoration overwrite the
    new timeline's first event.

    **The retired schedule's unpublished events are not dropped events.** A seek or a
    wrap ends the timeline they belong to, so SOUND-INV-016's prohibition on silently
    discarding an event does not reach them and no counter records them.

    **The stream has two owners.** The off-thread half owns the
    current anchor, admitted streams, identity **minter** and the
    building of candidates; the audio-thread half owns the clock, the carries, node
    state, the **live-note registry** and adoption. That split is what lets a
    candidate be built while the stream renders, without a lock the real-time rules
    forbid. SOUND-INV-030 adds an exclusive authored owner that takes both fresh
    halves onto one render thread and exposes no concurrent control or activation.
    [ADR-0072](../decisions/ADR-0072-finite-live-audition-and-count-in.md) adds the
    simulated audition owner: one immutable plan, one live producer of at
    most eight voices, no stealing and no activation. Only bounded live offers and
    identity operations run on that callback; preparation still runs off-thread.

    Its sealed `ReleaseGroup` carries distinct owned identities. One source
    operation spends Session for Stop or Live for panic/sustain lift. Gate and
    trigger fanout is charged in scratch admission before publication. All members
    are validated before any mutation. The exclusive owner redeems N release holds
    and frees minter entries at offer time; the renderer's separate registry applies
    the event in sample order. This exception permits subsequent identity reuse in
    that order, and grants no hold redemption across activation.
    [ADR-0073](../decisions/ADR-0073-continuous-simulated-live-input.md) makes its
    observation cells reusable, adds channel bend and a separate parameter lane.
    Pending traces reconcile after settled input or joined recovery before sealing.
    [ADR-0009](../decisions/ADR-0009-plan-swap-crossfade-and-latency.md) adds a
    separate two-owner simulation: fresh epoch, copied physical-key tombstones and
    controllers, a Q-frame fade and rendered old-note release before retirement.
    It transfers no minter identity and adds no output carry.
    [ADR-0074](../decisions/ADR-0074-concurrent-live-host-and-duplex-capture.md)
    adds a bounded concurrent host mailbox. Unstaged observations move into fresh
    owner cells; completed old-epoch outcomes remain until raw reconciliation.
    Stop prevents subsequent installation, and candidate refusal preserves playback.
    Compatible DSP state migration remains outside this consumer.
19. **SOUND-INV-019 — Tempo conversion law.** The tempo map converts a musical
    position into a `PlanPosition` and never into an engine time. Its law uses only
    the four IEEE-754 arithmetic operations, comparison, and rounding, per
    SOUND-INV-006's timing model and the record it rests on, and it rounds to a
    frame exactly once, half away from zero, over the sum of the stored segment
    prefix and the offset inside the segment.

    **A step segment lasts its length in beats times `60 / bpm`.** A **ramp**
    segment interpolates the **period** — seconds per beat — linearly between its
    declared endpoints: with `p0 = 60 / b0`, `p1 = 60 / b1`, `B` the segment's
    length in beats and `beta` the beats elapsed from its start,
    `seconds(beta) = beta * 60 / b0 + (p1 - p0) * beta * beta / (2 * B)`. The
    linear term is the step law's own value, shared rather than recomputed, which is
    what makes the equal-endpoint case below exact. A segment's total duration is
    therefore `B * (p0 + p1) / 2`, but the map stores the next segment's prefix by
    evaluating the same expression at the segment's end rather than that one, so a
    boundary cannot disagree with a query inside the segment. A tick at or past a
    ramp's end belongs to the next segment, so `beta` never exceeds `B`.

    A ramp declares its destination as the **next** change's tempo and reaches it
    exactly there; a ramp with no following change is a step at `b0`. A ramp whose
    two endpoints are equal is bit-identical to that step, and the law has **no
    near-flat branch** — the quadratic term vanishes continuously rather than
    cancelling, which is the property that removes the special case rather than
    hiding it.

    **The rounded conversion is non-decreasing over the domain music reaches, and
    that is a checked property rather than a guarantee.** The step law is
    non-decreasing by composition: every operation in it is monotone in its argument,
    so rounding can merge two ticks onto one frame but never reverse them. The
    accepted ramp evaluation subtracts a positive quadratic from a positive linear
    term whenever the tempo rises, and inherits that subtraction; adjacent ticks can
    therefore convert to decreasing positions once the position's own rounding exceeds
    the per-tick increment. **No threshold is stated**: three were, and each was
    refuted by a better search than the one that produced it. What is stable is that
    both a position decades of audio out **and** a tempo ratio in the thousands are
    needed. A form that is monotone by composition exists and is rejected on
    measurement, not overlooked; the decision record carries that trade. The property
    checked is a sampled one — adjacent ticks in windows of steep ramps — and a
    consumer needing a guarantee must obtain a tighter position bound rather than
    assume one.

    The tempo **reported** inside a ramp is `60 / p(beta)`, with `p(beta)` formed as
    the weighted combination `p0 * (1 - beta / B) + p1 * (beta / B)` and then clamped
    to the interval `[min(p0, p1), max(p0, p1)]` its endpoints define — where the
    convex combination mathematically lies, and where rounding alone can take it out
    of. Its reciprocal can still pass a declared tempo by one rounding step, so it is
    clamped to the interval of the two declared tempi as well. What is
    linear is the beat's length, not the tempo number, so a display drawing a ramp as
    a straight line between two BPM values draws something the engine does not play.

    A tempo whose **period** is not finite — below `60 / f64::MAX` — is refused where
    every tempo is validated, alongside the non-finite and non-positive values. Its
    period would otherwise reach a position and a reported tempo without passing
    through that validation.

20. **SOUND-INV-020 — Same-sample application order.** Two events carrying the
    same render position apply in the publication pass's **declared drain order**,
    and the unit of order is the producer rather than the capacity class an event
    is charged to. The pass drains session and transport, then compiled, then
    authored runtime in plan declaration order, then live ingress in queue order;
    each producer is drained in one contiguous block and in its own emission
    order; where one position holds several producers they are ordered by plan
    declaration order; and a renderer-internal emission applies after every
    external event at that position, because the rendering of that quantum is what
    produced it.

    **A live parameter write is charged to the session share but has its own position.**
    The compiled session drains its parameter lane after the compiled timeline, so a
    performer's value beats automation at the same sample, as
    [ADR-0023](../decisions/ADR-0023-same-sample-event-ordering.md) requires. That session
    has no live ingress. The live-only host has no compiled timeline and drains the lane
    before its live ingress. The two cannot meet on one target there: the lane refuses
    every sample-positioned control, every note gate, every note magnitude and every
    note-context parameter when it is prepared, and those are the only controls the host's
    ingress writes.

    **Every other session and transport kind has a position**,
    assigned by the producer that can emit it rather than chosen per kind:
    transport stop, count-in, metronome, preview and recording state are session
    and transport state and take the session block, beside the boundary release
    and the locate catch-up; panic and sustain lift are charged to the live share
    (ADR-0046 clause 6) and take the live block, ordered against other live edges
    by that store's queue. Play, seek, loop wrap and offline range start are
    **activations** rather than events — ADR-0050 clause 1 adopts one between two
    renderer sub-calls, so the old stream's events and the new stream's are never
    presented together — and what they contribute at a tie is the boundary release
    and the catch-up, which take the session block like any other session event.
    A position is not an event kind and does not say what each of these does.

    **Ordering by producer rather than by class is what keeps a producer's own
    sequence intact.** ADR-0046 clause 1 partitions capacity, not causality: a live
    note-on spends the live share while the release that discharges it redeems a
    hold into the guaranteed-release share, so any order derived from the class
    applies that release before its own note-on wherever the two share a render
    position. Draining the producer's queue once carries both edges in the order
    they were offered.

    The render position is the one ADR-0043's preserving late clamp produced, so a
    late event is ordered where it plays rather than where it was stamped. The
    locate catch-up preceding the new stream's events at one sample
    (`SOUND-INV-018`) is an instance of this rule rather than an exception to it.

    **No type refuses a drain written in the wrong order**, and the guarantee is
    correspondingly a tested one: the relative order of two producers, and the
    contiguity of one producer's block, need separate fixtures, because one event
    per producer cannot distinguish `A1, A2, B1` from `A1, B1, A2`. A producer for
    which no case exists is not covered by either.

21. **SOUND-INV-021 — The note payload's magnitudes.** A note **on** carries, beside the
    occurrence SOUND-INV-017 gives it and the node SOUND-INV-016 gives it, exactly two
    magnitudes: a **key identity** and a **velocity**. A release carries neither. Since
    ADR-0026 a kind may also declare a **trigger** destination, which carries no magnitude
    of its own: the expansion writes the note's on edge to it with the note-on and its off
    edge with the release, so a kind that must start and stop on a note without being its
    address, such as `Sampler`, receives both edges through the binding below.
    [ADR-0025](../decisions/ADR-0025-tuning-representation-and-ownership.md) selects the shape.

    Under [ADR-0107](../decisions/ADR-0107-instrument-velocity-filter.md), a native instrument's multimode
    filters receive each voice's own note velocity at onset. Before the final cutoff limits, scale the
    resolved cutoff by 2^(−4 × instrument sensitivity × (1 − velocity)). A voice reset restores unity.

    **The key identity is a keyboard position in `0..=127`, validated rather than clamped.**
    The key entering a plan is built through a fallible constructor, and a value above 127
    is refused rather than replaced.

    **The key is not a frequency, and no node converts one to the other.** The renderer resolves
    a key through a **prepared tuning**: immutable, derived off the audio thread from the
    authored tuning in `perty_project::tuning`, and **referenced** by each pitch-producing node
    rather than copied into it. One prepared value exists per distinct tuning; every node of one
    execution scope references the same one, so a scope cannot resolve two keys two ways. The
    table's bytes are charged once to the plan's immutable prepared total and the reference is
    charged per node, so the resource report distinguishes a second scale from a second node.
    Derivation is deterministic and carries a digest, so two preparations of one definition are
    the same table and the report can say so.

    **A note's magnitudes reach nodes by execution scope, and that is the binding.** A note
    plays one node — `SOUND-INV-016` is unchanged — but its key and velocity must reach nodes
    that are not the one played: in the smallest real voice the gate is an envelope's and the
    pitch is an oscillator's. Admission resolves this from **declarations rather than from the
    caller**: it collects, from every node kind within the played node's execution scope, the
    controls that kind declares as a pitch or velocity destination, and the note's address
    becomes that set together with the played node's gate. A producer names a node, never a
    destination, so nothing here reverses `SOUND-INV-016`'s ownership.

    **The binding reaches the played node's island, and a plan is refused when one island
    holds two playable nodes.** An island is the nodes of one execution scope
    connected to one another by the plan's cables and modulation edges; an edge whose ends are
    in two scopes joins nothing, so a global modulator read by two voices leaves them two
    islands. Two voice chains in one scope that share no cable are two islands, and a note
    for one moves nothing of the other's. The refusal is stated over **every** scope's
    islands: the binding merges within an island, so two playable
    nodes cabled together would each move the other's velocity, and where the island has an
    oscillator they would contend for one pitch. The ambiguous plan is refused rather than
    resolved by declaration order. The two per-island report figures — the widest note
    expansion and the tuning references — are computed over the same islands, in one pass.

    **A scope with a pitch destination states its own tuning, and one with none is refused.**
    No default is substituted at admission: choosing a scale is the authored model's decision,
    and a key with nothing to resolve against has no frequency. That is what
    makes "one prepared value per distinct tuning" a property of the plan rather than of a
    fallback — a plan states a tuning per scope, and admission deduplicates by comparing the
    prepared tables, so two scopes naming one scale share one. The comparison is over the
    tables and not over their digests: a digest is a 64-bit hash, and two scales colliding on
    one would make the second scope resolve every key through the first.

    `ScopeTuning` also carries an optional pitch glide duration (default
    `Seconds::ZERO`, set via `GraphIrBuilder::tuning_with_glide`). The pitched voice
    generators apply a per-sample one-pole glide in log2 frequency (`PreparedPitchGlide` /
    `PitchGlideState`): each frame multiplies the remaining distance by `exp(-1 / (tau * fs))`,
    prepared off-thread, and settles on the exact target at `|remaining_log2| < 1e-11`. An
    oscillator kind with its own `glide_time` uses it when it is positive and otherwise
    inherits `ScopeTuning::glide`; the other pitched kinds inherit `ScopeTuning::glide`. The
    elementary `Saw` and `Sine` kinds do not glide. The first positive pitch after construction,
    `ControlIndex::RESET`, or a non-positive (`<= 0 Hz`) pitch snaps immediately; later
    positive pitch changes on the same voice glide on every frame, also while
    idle, so the result does not depend on the host partition (`SOUND-INV-005`). A zero
    glide takes a bit-identical snap path.

    **A prepared tuning is total over the key range**, so a node always has an answer and the
    audio thread never meets a key it cannot resolve. Totality is **structural**: the prepared
    table has an entry for every key in `0..=127`.

    Preparation additionally refuses any entry that is not a **usable** frequency — non-finite,
    zero or negative — because those reach a phase accumulator and are unrecoverable there.
    What preparation **cannot** establish is that every entry was *authored*. An authored
    definition may map only some keys, and completing it belongs to
    `perty_project::tuning`.

    **The velocity is one validated normalized magnitude on the on edge.** A value outside
    its domain is refused. Every consumer reads this one magnitude, and the composition clause
    below states how each scales it.

    **A plan that gives velocity no destination is refused.** The played node's scope must
    declare at least one velocity destination that can scale the rendered amplitude. Admission
    checks the declaration, not the sound: an envelope with `velocity_sensitivity` zero is
    admitted, and then two velocities render the same amplitude.

    **Both are magnitudes beside the gate, so a note-on resolves to more than one control
    write.** That is a change to the relation SOUND-INV-016 states over one control, and it is
    the whole of it: the node kind still declares which controls a note moves and at what rate,
    so timing still belongs to the destination and a caller still cannot obtain another timing
    by choosing another payload. What changes is cardinality. Admission must charge for the
    expansion — `DueEvent`'s resolved targets and the timed-control scratch relation are both
    sized on it — and a plan whose worst-case quantum exceeds its profile is refused as any
    other over-budget plan is.

    **The magnitudes take effect before the gate they arrive with.** A note's key and velocity
    describe the note the gate starts, so a gate raised at the same sample must see them
    already applied. Two edges at one sample resolve under SOUND-INV-020's declared order like
    any others; what this fixes is that the magnitudes of one note-on are not reordered against
    that note-on's own gate.

    **A per-note bend is a continuous offset in cents applied after resolution**, carried by an
    event addressing the occurrence per ADR-0047 clause 9. It is not a scale step: the tuning
    owns which frequency a key is, and a bend owns how far the note has moved from it. **It is
    the occurrence's own layer of its pitch destinations**: a `Cents` — finite, within ten
    octaves — reaches every pitch destination of the note's scope on the occurrence's instance
    rows as SOUND-INV-023's modulation under the semitone law, kept apart from the modulators'
    sum so that a modulator in force on the destination stays in force across a note-on while
    a new occurrence on the voice starts with its own layer at the law's identity. It is
    sample-positioned, as the pitch destination it moves is. On the compiled path a bend
    addresses the newest open note of its key on its node, as a release does, and preparation
    resolves it to the occurrence — displacing it with a note that took a voice, dropping and
    counting one for a note a steal ended, refusing one for no open note by name; a bend of a
    note the anchor's boundary release ended is omitted and counted by an activation. At the
    live boundary a bend names the occurrence the note-on returned, waits with a start a steal
    deferred, and is refused and counted as an orphan expression where the occurrence is not
    the producer's live note. A bend reaching the loop for an identity naming no live note is
    an orphan under SOUND-INV-017.

    `Cents` is the quantity, `CompiledPayload::Bend`
    and `EventPayload::Bend` the events, `SlotState::express` the layer, `ModulationLaw::combine`
    the composition of the two layers, and `offer_bend` the live boundary.

    **The trigger destination and the off edge (ADR-0026 clause 5).** A release, which
    carries no magnitude, still expands: it writes the off edge to every trigger destination
    of the released note's scope, at the release's own render position and on the note's own
    voice instance, resolved once with the release's target rather than read from the
    registry in the passes. A trigger's on edge is written by the note-on with the
    magnitudes; an activation's boundary release lowers a crossing note's trigger
    destinations beside its gate, and the catch-up restores no trigger, because an edge is
    not a value a seek can land inside. A note whose key or velocity selects no zone of a
    sampler it reaches is written no on edge there and is counted in the report as
    `notes_outside_zone`. The release's writes are within the note's own width — the gate
    and the magnitudes — so the timed-control scratch needs no further charge; the
    adoption's gate-downs are sized and charged at a note's width per identity for the
    same reason.

    **Envelope segments keep an exact frame count and may be curved.** Under
    [ADR-0042](../decisions/ADR-0042-envelope-segment-shape.md) and
    [ADR-0105](../decisions/ADR-0105-envelope-curves-and-time-scale.md), each attack, decay and
    release segment has a curve `c` in `[-1, 1]`. Its progress `t` becomes `t^(1 + 4c)` for
    `c > 0` and `1 − (1 − t)^(1 + 4|c|)` for `c < 0`; `c = 0` takes the linear path with
    unchanged bits. A curve changes neither the frame count nor the endpoints, and a running
    segment keeps the curve latched at its start. A gate edge during a segment starts from the
    curved level. The envelope time scale is positive and multiplies the three durations.
    Preparation refuses a scaled duration that no frame counter holds.

    **Velocity composition: amplitude has two velocity destinations, each with its own
    sensitivity.**
    [ADR-0059](../decisions/ADR-0059-velocity-composition.md) decides it. The one payload
    velocity `v` reaches every velocity destination in the note's scope, as the binding above
    already says; what each destination *does* with it is that kind's declared law. For
    amplitude there are two:

    - The **envelope** scales the level it emits by `1 − s × (1 − v)`, where `s` is its own
      authored `velocity_sensitivity`, a quantum-rate control the kernel reads per frame
      beside the velocity it holds. At `s = 1` the scale is `v`; at `s = 0` the velocity is
      ignored.
    - A **velocity scaler** is a voice-scope kind, audio in and audio out, in place, that
      scales its input by `(1 − s) + s × v` from its own velocity destination and its authored
      `sensitivity`. At `s = 1` the scale is `v`; at `s = 0` it is unity. Lowering places one
      between a voice's terminating node and the output, carrying the instrument's
      `velocity_amp_sensitivity`.

    A plan authored with both renders a note at the **product** of the two factors, so with
    both sensitivities at one the level is `v²`. A plan authored without a scaler has the
    envelope's factor alone. Each factor is computed by its own
    kernel from its own sensitivity and nowhere else; the product is what the signal path
    produces by passing through both. Neither sensitivity is a per-note magnitude: both are
    authored bases in the IR, and modulation may move them.

    The instrument's `velocity_filter_sensitivity` is carried to each multimode filter under
    the cutoff law above and never scales amplitude. A kind that shapes its own sound from
    velocity, such as a sampler, declares its own destination.

22. **SOUND-INV-022 — An observation tap is a declared, passive compiler artifact.**
    [ADR-0027](../decisions/ADR-0027-observation-and-analyzer-ownership.md) decides ownership
    and this states what the compiler and renderer must do. A tap names a stable signal point
    with a declared data type, rate and resource cost, and a node kind's declaration is its
    only source: a tap not declared there does not exist, and nothing may subscribe to a node's
    internals. **A declared tap exists in the compiled plan whether or not any subscriber
    exists**, so a headless compilation and one with every observation enabled produce the
    same plan and the same semantic digest; what a subscriber's absence may omit is the
    consumer-side capture and analysis, which the host owns under `HOST-INV-023`, never the
    tap or the node's downstream signal. A tap is passive: it changes no audio sample. The
    taps a plan declares are admitted at compilation against `max_observation_taps`, as
    `LIMIT-0020` already states, independently of subscribers. Analysis that would cost
    real-time budget — FFT, feature extraction, history — is not a tap; it exists only as an
    authored node that declares a bounded cost and passes every node's real-time gate.

    Four declarations carry a tap, each one `TapSpec` on its audio output: `Monitor`,
    `StereoMonitor`, `Channel` and `VoiceOutput`. The compiled plan's tap table is
    derived from its nodes' declarations, addressed stably by node and port, admitted at
    compilation against `max_observation_taps` by the same count, and present whether or not
    anything subscribes. A tapped region is live to the end of the quantum. The
    subscription over the tap is `HOST-INV-023`'s.

    Lowering puts a monitor behind every output of the Mod Grids that run in the plan. If the plan is then refused, it
    is lowered once more without any of them, so that observation never refuses a project.
    The outcome depends on the project and the host, never on a subscriber.

23. **SOUND-INV-023 — One modulation law per parameter, composed in the slot.**
    [ADR-0007](../decisions/ADR-0007-parameter-modulation-laws.md) decides the set and this
    states what implementation must do. A declaration names exactly one law for each
    addressable parameter, from the closed set the record lists with its arithmetic —
    normalized, bipolar, semitone, decibel and physical additive; multiplicative gain;
    thresholded boolean where explicitly supported; not-modulatable. The parameter slot
    composes the layers in this order — the stored base; an automation override
    that replaces the base; a controller layer that replaces likewise where declared; the
    modulation sum, each modulator `amount × source` in the law's units; the law's
    arithmetic; the type's clamp; then `SOUND-INV-024`'s segment — and a replacement layer
    replaces the base only, never the modulation. Modulation depth is stated by the edge in
    the law's units, never scaled inside a target. A write from any layer but the base to a
    not-modulatable parameter is refused at admission. `SOUND-INV-018`'s catch-up restores
    the last pre-destination `SetParameter` of every prepared target, and that value is an
    **override-layer** write: the slot takes it as its override and re-derives modulation
    from the modulators, never from the flattened value. **A kernel reads one resolved value and
    composes nothing**: `SOUND-INV-013`'s prohibition on a law-selecting kernel parameter
    extends to the law itself, and two native kinds cannot compose one law differently
    because neither composes.

    The layers are composed in `render::slot`, and the catalog presents the law
    beside the unit. The modulation sum's producer is `SOUND-INV-027`'s pre-pass.
    No declared parameter is not-modulatable; the compiler builds its refusal
    by giving it no slot, but no declaration exercises that branch.

    **Controller and per-note sources.** A controller source's `value`
    declares the replacement layer explicitly, in discovery and the compiled target.
    `ControllerKind` identifies mod wheel, channel aftertouch, bipolar pitch bend, or a typed
    MIDI CC number in `0..=127`. The first, second and fourth have the normalized-additive
    law and domain `[0, 1]`; pitch bend has the bipolar-additive law and domain `[-1, 1]`.
    All start at zero. `resolve_controller` resolves only such a declaration to a sealed
    `ControllerSlot`; a `ControllerChange` validates its optional value against that source.
    `Some` masks the stored base and automation override; `None` reveals the latest override,
    or the base if none exists. Modulation stays in force. The source emits the slot's one
    resolved value as control-domain output, and an edge supplies its depth in the destination
    law's units. No controller routing or MIDI adapter is inferred from the source's name.

    `NoteSource` declares velocity, note number (`key / 127`), polyphonic
    pressure and release velocity. Each is voice-scoped, normalized, initially zero and
    quantum-rate; a source outside voice scope is refused by name. These source destinations
    are distinct from the sample-positioned pitch, velocity and trigger destinations of
    `SOUND-INV-021`. A note-on initializes its own source rows, resetting pressure and release
    velocity to zero. `NoteExpression` updates pressure or release velocity by occurrence
    identity; a release-velocity update precedes its off edge at the same position. An off
    edge ends the occurrence and leaves its last source values held until reuse. Both source
    initialization and expression updates take effect at the first quantum boundary at or
    after their render position: a mid-quantum reuse can therefore retain the preceding
    source value until that boundary. Gate, pitch, trigger and per-note bend keep their
    existing sample-positioned timing. The compiler binds the source destinations once;
    runtime indexes only the addressed occurrence's rows. A taken or foreign occurrence
    cannot update its successor. Compiled expression updates pair newest-first by played
    node and key, are displaced with a stolen note's start, and are counted when that note
    was already taken. The live queue applies that same fixed displacement throughout the
    note, including after its start has been published, so prefetching cannot change timing.
    It refuses expressions once the note's off edge has been offered, even while the
    displaced release still waits. It retains every accepted source update, including
    multiple updates of one delayed note; its capacity relation is in `HOST-INV-021`.

    Activation ends note-source state. For a controller source it restores both the last
    override and the last optional controller value, never a flattened result, in one sealed
    `ControllerRestore` event. During arrangement playback, a live value that the caller has
    set replaces the catch-up value of its parameter, on a seek and on a loop wrap. Catch-up therefore still costs one event per addressable
    parameter; clearing a controller after a seek reveals the pre-seek automation value.
    New source parameters use `Smoothing::None`; no amplitude smoothing policy changes.

    **Filter and envelope controls are quantum-rate parameters.** The low-pass
    filter's corner (hertz, the semitone law) and quality (its own unit, the physical-additive
    law), and the envelope's attack, decay and release (seconds, the physical-additive law)
    and sustain (the normalized law) have slots, so a lane, a modulation
    edge or a caller's write reaches each through the one pipeline. A kernel reads the
    resolved value per frame and composes nothing: the filter re-derives its coefficients
    where the corner or quality moves, by the arithmetic preparation admits the authored
    pair with, and **holds** the coefficients in force where the pair has no usable filter —
    a corner not above zero or at or above Nyquist, a quality not above zero, or
    coefficients preparation would refuse; the envelope converts a duration to frames where
    its segment starts, by preparation's rounding, saturating a duration no counter holds,
    and the slot holds a duration at or above zero. An unmodulated plan therefore reads the
    prepared coefficients throughout and converts each authored duration to exactly the frames
    preparation counted.

    **Automation lanes write the override layer, and several lanes may write one target.**
    `perty-render` lowers project, track and clip lanes to `SetParameter` events. Each write
    replaces the override in force. At one sample on one target exactly one write remains, from
    the lane that comes last in expansion order: project lanes, then tracks, then placements,
    each in document order. Studio names the other lane. ADR-0012 is still Proposed, so this
    describes the built behaviour, and whether an overlapping ramp may interrupt another lane
    is an open decision.

24. **SOUND-INV-024 — A parameter ramp is a linear segment in the slot.**
    [ADR-0006](../decisions/ADR-0006-parameter-ramp-representation.md) decides the shape and
    this states what implementation must do. A slot's runtime value is its current value, its
    target and the frames remaining. **The slot advances before the kernel reads**: on frame
    `k` of a segment of `N` frames the kernel reads `current + (target − current) × (k + 1) /
    N`, so the segment's last frame reads exactly the target and every later frame holds it; a
    segment with no frames remaining is a step read on its first frame. Its endpoints are
    `SOUND-INV-023`'s resolved values, and the segment composes nothing. A new write retargets
    from the **current** value — never from the previous target — over the duration the
    declaration's smoothing policy states for that parameter, and that policy is `None` for a
    gate and for every `ControlRate::Sample` destination, whose timing `SOUND-INV-016` owns.
    The representation is one whether automation, modulation or a caller retargeted it. A
    kernel reads one value per sample and never advances a segment; advancing is the slot's,
    in the loop, so the purity scan sees it once. **An activation never ramps**: ordinary
    `SOUND-INV-018` activation catch-up seeds the slot with current equal to target and no
    frames remaining, so the first frame the new mapping governs reads the restored value in
    force, as that invariant requires.

    The segment lives in `render::slot` beside the layers. It is advanced once per quantum
    into a per-slot control buffer, and a kernel reads its quantum-rate control from that
    buffer per frame. A row that a modulation lands on advances in the pre-pass instead
    (SOUND-INV-027). `VOICE_AMPLIFIER_LEVEL` declares `Smoothing::Quantum`, a segment of 64
    frames. Every other declared policy is `Smoothing::None`.

25. **SOUND-INV-025 — A voice scope is one prepared shape and `N` instances of state.** The
    compiler instantiates the plan's voice scope once per **identity index** of the producers
    that play it — the sum of their `simultaneous_notes`, and one where no producer is
    declared — so every index SOUND-INV-017 can mint names a voice instance and a note-on that
    finds no free index is refused and counted there unless its policy steals, as stated
    below. **Prepared data is shared and cloned for no instance**: every instance of a
    voice-scope node is a scheduled step over the **one** prepared record, with its own node
    state, its own row of every writable control and its own output buffer. A node outside the
    scope is scheduled once. **Routing is by the identity index**: a note's gate and
    magnitudes land on the row of the instance its identity names, and on the one row of a
    control whose node has one instance — an instrument-scope envelope played beside a
    voice-scope one shares its row across the notes. **A parameter write addresses the
    control, not an instance**: a `SetParameter` — a caller's, an automation lane's, a
    catch-up's — fans out over the control's rows, so opening a voice-scope gate by parameter
    opens every instance and a plan's addressable-parameter count is unchanged by `N`. **The
    voice sum is inserted work**: wherever a voice-scope output feeds a node outside the
    scope, and only there, the compiler copies instance 0's buffer into a sum region and
    accumulates each later instance into it in instance order, and the consumer reads the sum;
    a consumer inside the scope reads the same instance's buffer. **The output is scheduled
    once and is never a voice-scope node**: an `Output` declared in the voice scope is refused
    at validation, because lowered there it would read one instance and drop the rest without
    a word. **A release names the newest open note on its node with its key**:
    `CompiledPayload::NoteOff` carries the key so that two notes overlapping on one node
    resolve their releases to the notes that opened them; preparation pairs a release with the
    most recent unreleased note-on of that key on that node, and every walk that decides which
    side of a boundary a release's note-on lies on — an activation's history against its
    suffix, a loop's outside against its inside — keeps its depths by node **and key** under
    the same rule. **The report charges what preparation holds**: node state, parameter slots,
    ramp buffers, taps and the timed-control scratch scale with `N` — the scratch on the wider
    of a note-on's expansion and a write fanned out over the rows of the widest
    `ControlRate::Sample` group, which is `N` where the voice scope declares such a control
    and one where it does not — the arena's preflight bound counts every instance's region,
    and the prepared row does not; `max_active_voices` is admitted against the **derived**
    `N`, and a plan with no voice scope requests none. A tap row names its own instance's
    step. A plan with one identity index and no stealing has one instance and no voice sum.

    **Instrument-local physical expansion for grouped plans.** When a validated plan declares
    `voice_groups` and `voice_group_grants`, each
    `ExecutionScope::InstrumentVoice(instrument)` is instantiated **once per admitted identity
    index granted to that instrument** (and once when a declared group carries zero grants),
    rather than once per global identity index across all instruments. The global logical
    identity pool `0..identity_indices()` remains partitioned by `GroupPolicy` and maps in
    `O(1)` (`voice_identity_map`) from each global logical identity index to `(group,
    local_instance)`. Every per-instance resource — scheduled node steps, voice-sum steps,
    parameter rows, ramp buffers, observation taps, delayed modulation captures, timed-control
    scratch, arena regions, and `ResourceReport` figures — charges and allocates each
    instrument's own admitted instance count (`O(Σ V_i)`), while `max_active_voices` continues
    to admit against the total logical identity pool `Σ V_i` and `voices_per_instrument`
    admits each group's declared maximum. A `SetParameter` fans out over its control's `V_i`
    rows; note gates, magnitudes, bends, releases, steal fades, and steal resets map each
    global logical identity to its owning group's local instance and ignore foreign
    identities; deterministic per-instance seeding (noise and script voices) and pre-pass
    reset/assignment marks continue to key on each physical instance's mapped global logical
    identity while script parameter-layer reads index the local instance offset. Ungrouped
    plans (empty `voice_groups` / `voice_group_grants`) compile to the dense global-identity
    schedule. *Falsifier:* any grouped plan whose ungranted instrument voices produce silent
    zero renders bit-identical PCM under instrument-local expansion and dense global
    expansion, while doubling identical instruments scales voice-scoped scheduled steps
    linearly (`~2×`) rather than quadratically (`~4×`).

    **A full producer steals under its declared policy, or refuses**
    ([ADR-0058](../decisions/ADR-0058-voice-allocation-and-stealing.md)). A `StealingPolicy`
    is `None`, the default and the refusal above; `Oldest`; or `SameNote`. In an ungrouped
    plan the policy is the one in `PlanDeclarations`, consulted **only** when every admitted
    index of the producer is held. In a grouped plan each voice-group grant carries its own
    policy, consulted only when every index of that grant is held, and the plan-level policy's
    fade must equal the longest grant fade. A free index is taken as SOUND-INV-017 states, and
    a releasing voice's index is free. Under
    `Oldest` the note whose note-on is earliest is taken; under `SameNote` the newest held note
    on the same node and key is retriggered at the new note's position with no fade and no reset —
    its gate falls and rises before one frame is written, so the envelope re-attacks from the
    level it stood at and no release is rendered — and failing one, the oldest is taken; under
    `Oldest` a taken note that shares the key still fades. **The taken voice
    fades, is reset, and the new note starts when the fade completes**: every voice-sum step of
    the taken instance scales its contribution by a linear ramp from one to zero over the
    declared `fade` frames from the new note's render position, then holds silence; at that
    position plus `fade` exactly, every step of the instance — each voice-scope node's and each
    sum's — is restored to its prepared state, and the new note's gate and magnitudes land as
    SOUND-INV-021 orders them. A stealing plan sums even a single voice, so the fade has a
    step. Two control indices are **reserved to the render loop** for this, a reset and a
    fade-out, which no declaration may use. **The taken note is ended** as an `EndedNote` is —
    its index freed, its generation advanced — and its own later release names a superseded
    generation: preparation drops that release as a named transformation and counts it as
    `released_after_steal`, apart from the orphan count that reports a producer defect. **A
    note that takes a voice by fade-then-start keeps its authored length**: its release is
    displaced by the same `fade` as its start, so a note shorter than the fade is not released
    before it begins. On the compiled path a release names a key, not an occurrence, so where
    the taking note shares the taken note's key — `SameNote`'s retrigger — the taken note's
    later release pairs with the newest open note of that key, the taking one, under this
    invariant's pairing rule; the taking note's own release is then the one dropped. **The
    choice is made off the audio thread**, by the one pairing authority every walk holds —
    stamping's two passes, an activation's history and suffix, a loop's repeating pass — and
    the loop receives the fade, the reset and the delayed note-on as timed events, so its work
    is the expansion it already does plus one multiply per frame on the fading instance. **The
    expansion is charged**: a reset's controls against the timed-control scratch beside a
    note-on's expansion and a write's fan-out, and the fade's and the new note's positions
    against the compiled share at preparation, which refuses a schedule whose steals overrun it.

    **The live boundary steals the same way, and the renderer sees one shape.** A live note-on
    that finds every admitted index held takes a voice under the same policy at the offer, off
    the audio thread: the minter carries each live index's node, key and mint order and names
    the victim. If releasing that victim would retire its index at the generation ceiling, the
    offer drops the new note with an identity-shortage count before changing the victim, its
    release hold or its pending state. The victim's own release remains deliverable and
    performs the retirement. The queue drains head-first and requires non-decreasing stamps,
    so the start `fade` frames on cannot be queued ahead of offers that follow: the fade is
    queued at the offer and the start waits outside the queue, one slot per identity index,
    until the drain's window reaches it, when it is published as the same reset and note-on
    the compiled path stamps; a release offered while the start is pending waits with it,
    displaced by the same `fade`. The taken note's own later release is counted at the
    boundary as `released_after_steal`, never queued and never an orphan. **A committed voice
    is not taken**, on either path: a voice whose deferred start has not yet happened, or
    whose displaced release is still to land, is ineligible, and a note-on that finds every
    voice so committed is an over-emission — refused at preparation on the compiled path,
    dropped with the identity named at the boundary — never a second note folded onto one
    instance. **Per-note expression follows the occurrence**: a bend is the occurrence's own
    layer on its instance's pitch rows, a new occurrence starts with that layer at identity
    whether it took the voice or found it free, a released note keeps its bend through its
    tail, and expression addressed to a note a steal ended is dropped and counted with that
    note's release. A note that took a voice keeps its index in the minter until its displaced
    release lands, not until its release is placed, so nothing mints onto a voice whose
    deferred start is still to come. At the boundary a taken voice becomes takeable once the
    drain has published its start, one drain after the fade; the compiled path knows the same
    fact from the list. **A hold goes with the voice**: where every hold is outstanding when
    the note-on arrives — a producer declares no more holds than notes, so a full producer
    holds every reservation — the taken note's hold passes to the note that takes it, because
    the release it reserved room for will not be queued; where a hold is free the new note
    takes its own and the taken note's is discharged when its release arrives. What waits
    outside the queue is charged against the queue's room as the entries it will publish.

26. **SOUND-INV-026 — A sampler plays one zone of a prepared map, and the sample is held
    once.** [ADR-0026](../decisions/ADR-0026-minimum-sample-map-and-zone-model.md) decides
    the model and this states what implementation must do.

    **A `SampleZone` is the unit of mapping and a `SampleMap` an ordered list of zones.** A
    zone carries a key range and a velocity range, both inclusive; a root key; a fine tuning
    in cents; a playback region of a start and an exclusive end inside its sample; an
    optional loop inside that region; a gain; and the sample it plays, by reference into the
    plan's table. Every field is a validated type: an empty region, a loop outside its region
    and an inverted range are refused where they are built, and a region past its sample or
    a reference the plan does not hold is refused at IR construction, where the table is.

    **Two selection policies.** `Singleton` maps play one zone: a map of two or more zones is
    refused at admission as `MapBeyondOneZone`, never played from its first. `FirstMatch`
    maps play the first zone, in list order, that holds the note's key and velocity. This
    needs explicit host opt-in and a playable allocator-backed voice island. Native lowering
    uses `FirstMatch` for every sampler. A note that no zone holds plays nothing on the
    sampler and is counted, not refused. A FirstMatch miss and a compiled-only transport cut
    stop the old player; live rows retain their context. NoteContext trigger rows accept
    scalar zero only.

    **Refusals.** A sample recorded at a rate other than the stream's is refused as
    `SampleRateMismatch`, never played at the stream's rate. `Loop` over a zone declaring no
    loop is refused as `LoopWithoutRegion`, never played as `Sustain`.

    **Loop advance.** A forward loop performs at most one span subtraction, then, if still at
    or beyond the exclusive end, one floating-point remainder of distance from loop
    start plus loop start. If this addition rounds to the end, it becomes loop start
    (ADR-0026 clause 7). PingPong plays a forward intro, then reflects between the first and
    last included loop frames. Each endpoint is visited once per traversal, and a one-frame
    loop holds its sole frame. In this direction OneShot and Sustain use the forward crop.

    **A prepared sample is immutable PCM with its shape and digest, held once per plan.**
    Interleaved `f32` frames, one or two channels, a frame count, the source rate and an
    FNV-1a digest, prepared off the audio thread where an empty buffer, a ragged frame
    count and a non-finite value are refused. The plan's table holds one entry per
    **distinct** sample **a sampler node reaches** through its map, compared by the frames
    rather than by digest — a sample the IR holds and no sampler plays is neither prepared
    into the plan nor charged, which is the same set — and a `SampleSlot`
    references it as a `TuningSlot` references a tuning; the frames sit behind an `Arc`, so
    `N` voice instances and a cloned plan share one allocation. The report charges each
    distinct entry once to `prepared_immutable_bytes` and one slot per sampler node, over the
    same set admission binds, and the charge is exact because the preflight may refuse on
    that row. The persisted asset behind a prepared sample belongs to the project model.

    **The ordinary sampler is a voice-scope source that starts on a trigger and is never a
    note's address.** It declares three sample-positioned destinations — trigger, pitch and
    velocity — and no `note_control`, so a scope holding a sampler and an envelope still holds
    one playable node under `SOUND-INV-021`; a note naming the sampler itself resolves to no
    note slot. Its level and its velocity sensitivity are authored quantum-rate controls read
    per frame. One player state per voice instance — a position, an effective pitch, a derived
    rate, a velocity, a phase, a fade count and the trigger's held state — is sized at
    preparation. An on edge restarts position and fade while preserving effective pitch; RESET
    also clears pitch/rate. The current zone derives rate from the retained effective pitch,
    never from the previous zone's rounded rate. Nothing is allocated on a note, and the
    kernel is in the real-time region the purity scan covers.

    **Direct note address.** `IrNodeKind::NoteSampler` shares the ordinary
    sampler's controls, preparation and kernel, but its own trigger is its
    `note_control`. It is the sole playable node in its connected voice island;
    two playable nodes still refuse. The address receives its context-qualified
    trigger magnitude exactly once, without a second scalar gate. A selection
    miss resets the player and cannot be restarted by scalar gate delivery.
    Counting and writing use that same route on release and compiled transport
    cuts, including ordinary singleton sampler companions in that island; live
    rows retain their own context.

    **The rate law goes through the tuning.** With pitch tracking `Follow` the rate is the
    frequency the scope's prepared tuning resolves for the note's key, over the frequency the
    same tuning resolves for the zone's root, times `2^(fine_cents / 1200)`: the pitch
    destination carries the first, admission writes the second into the prepared record where
    the scope is known, and the kernel divides two numbers and converts no key. With `Fixed`
    tracking the rate is the fine-tune factor alone. The node's own fine tune is added to the
    zone's.

    **Playback.** Two-tap linear interpolation with the second tap wrapped into the loop's
    start at the loop's end and clamped at the region's end; a stereo sample summed to mono as
    `(left + right) × 0.5` on the first output after each channel's read, with the left and
    right reads on two further mono outputs; the zone's gain and the level per frame; the
    velocity under `(1 − s) + s × v` with the sampler's own sensitivity (ADR-0059's rule); a
    start offset seeking to `start + (end − start) × offset` when the offset is above the
    `0.001` threshold. `OneShot` plays the region out and ignores the off edge; `Sustain`
    plays once and fades linearly over 512 frames from the off edge, times the oversampling
    factor; `Loop` repeats the loop while the read continues, the fade included. A reset
    (ADR-0058) silences the sampler; a slot the plan does not resolve renders silence.

    **Loop crossfade.** A forward or reverse loop may carry a crossfade of `X` frames, at most
    half its length `L`; a longer one is refused as `CrossfadeTooLong`. Over the last `X`
    frames of the traversal the read is blended with the read `L − X` frames away, with a
    raised-cosine weight, and the loop then continues from there, so its period is `L − X`.
    In a crossfaded loop the second tap stops at the loop's last frame instead of wrapping.
    Lowering refuses a crossfade on a PingPong `Loop`. No decision record covers this
    behaviour, which replaces ADR-0026's statement that the player never reads the
    crossfade; confirming it is an open decision.

    **Direction and crop bounds.** Reverse starts at the last crop frame below or at the
    offset threshold; above it both directions use the same normalized crop position.
    Direction negates the signed effective rate; zero rate holds position. No read may leave
    the half-open crop. An initial out-of-crop position ends finite playback, or normalizes
    into the half-open loop before reading. Reverse lower crossings wrap by distance from loop
    start modulo the full span, with a rounded exclusive end becoming loop start. Forward
    upper crossings retain the bounded law above. An initial in-crop head or tail is read
    before advancing, including holding it at zero rate. Direction changes cannot silently
    carry old player state across plans. [ADR-0026's
    amendment](../decisions/ADR-0026-minimum-sample-map-and-zone-model.md#phase-10b-direct-note-sampler-and-reverse-playback-amendment)
    states the bounds and acceptance falsifiers.

27. **SOUND-INV-027 — A modulation edge feeds a parameter's modulation layer from a
    control-domain output, composed ahead of the quantum's positioned writes.**
    [ADR-0007](../decisions/ADR-0007-parameter-modulation-laws.md) decides the law the sum
    composes under and this states what implementation must do. The edge produces
    `SOUND-INV-023`'s modulation layer.

    **The edge.** A plan states a modulation as a source node and output port, a target node
    and parameter, and a depth in the target law's units, so a depth cannot be read in a unit
    it was not stated in. Validation refuses, each by name: a source port the node does not
    declare as an output; a source port that does not carry a control signal; a
    current-quantum source whose kind or upstream cable dependency needs an audio input or a
    sample-positioned control, since it cannot run ahead of the quantum's positioned writes; a
    parameter the target does not declare; a target whose law admits no write but the base; a
    depth in a unit other than the law's; a source in a scope inside its target's, since an
    outer value broadcasts inward and an inner value reaches outward only through a reduction,
    and none exists; a voice-scope source that a cable also carries outside its scope, since
    the sum that reader needs would sit in the pre-pass beyond a steal's fade; and a cycle
    through modulation edges, which the schedule honours as dependencies exactly as it honours
    cables. A modulation edge counts toward `max_edges` and toward its port's fan-out, and
    each edge into a voice-scope parameter is admitted as one Mod Matrix slot per voice
    against the profile's `mod_matrix_slots_per_voice`, which moves that row into the refusal
    set.

    **The pre-pass.** Each quantum, after the boundary's quantum-rate writes are applied and
    before its sample-positioned writes are placed, the renderer runs the plan's leading
    operations: the modulation sources' steps in dependency order, and one composition step
    per edge and target row. A composition reads the source's **first frame** of the quantum,
    gathers `depth × value` into the row under its law — a sum under the additive laws, a
    product from the identity under the multiplicative one — and on the row's last edge
    composes the gathered sum as the modulation layer; a sum equal to the one in force
    retargets nothing, so a constant modulator under a smoothing policy completes its segment.
    A row a modulation lands on advances its segment then, once, rather than ahead of the
    pre-pass. A quantum-rate target reads the result per frame from its buffer as before. A
    sample-positioned target receives its composed value as one control at the quantum's first
    frame, ahead of the quantum's own writes, so a positioned write later in the quantum
    composes with the same sum and lands after it; the timed-control scratch is charged one
    control per such row per quantum. A source in the voice scope is one instance per voice
    and each instance's rows read their own; a source outside the scope is read by every
    instance. A steal's reset (ADR-0058 clause 4) reaches a source's instance in the pre-pass
    at the frame the steal names, so the taken voice's modulator restarts with its voice. A
    voice LFO lowered with `restart_on_assignment` also starts its authored cycle on the
    sample that starts an occurrence on its voice index. An instrument-scoped LFO opting in
    requires its declared voice group. This includes the first assignment, released-index
    reuse and a deferred start after a steal fade. Other sounding voice indices keep their
    phases. Under `SameNote`, a same-key retrigger starts a new occurrence. Native lowering
    maps `lfo.retrigger` onto both `restart_on_assignment` and the external `retrigger` gate
    input (`PortId(0)`), and supports direct LFO cables (`retrigger`, `rate_cv` on
    `PortId(1)`, and `out` on `PortId(0)`). A global Mod Grid LFO has no voice assignment and
    keeps its clock, also through an edit during arrangement playback (ADR-0111).

    **Source timing, parameter sources and secondary envelopes.** A modulation edge carries
    `IrModulationSource`: either `Signal { node, port, timing }`
    (`ModulationTiming::CurrentQuantum` for 0Q pre-pass sources, or
    `ModulationTiming::PreviousQuantum` for 1Q = 64-frame delayed sources evaluated in the
    main walk and captured via `PlanOp::CaptureModulation` at frame 63, zeroed per voice on
    `EventPayload::Reset`), or `Parameter { node, parameter, read }` reading
    `ParameterRead::{Base, Automated, PreviousResolved}` from the source parameter's layer
    state (allowing self-modulation without cycles). `IrNodeKind::AuxEnvelope` provides
    secondary voice envelopes driven by `NoteMagnitude::Trigger` and `Velocity` without adding
    a second `NoteTarget`; when a native voice patch contains multiple active envelopes, the
    lowest-`NodeId` active `Envelope` wired to an active `Amplifier.cv` input becomes the
    primary voice-lifetime `Envelope` (falling back to the lowest-`NodeId` active `Envelope`
    if none drives `Amplifier.cv`), and all remaining active envelopes lower as `AuxEnvelope`.
    `IrNodeKind::MonoSum` and `IrNodeKind::ControlSum` provide stateless mono audio and
    control fan-in summing (`FanIn::Summed`) in any scope. `VoiceAmplifier` exposes
    `VOICE_AMPLIFIER_PAN` (`BipolarAdditive`) and `Oscillator` exposes `OSCILLATOR_LEVEL`
    (`ParameterUnit::LinearGain`, `PhysicalLinearAdditive`).

    **The LFO.** A control-domain output (`out`) plus optional
    control-domain inputs (`retrigger` on `PortId(0)`, rising-edge reset when
    `retrigger_enabled` is true, and `rate_cv` on `PortId(1)`, scaling rate by
    `2^(clamp(cv, -1, 1) * 2)` with a bit-identical fast path when unpatched); a rate in hertz
    under the semitone law (zero holds stationary at `phase_offset`) and a depth under the
    normalized law, both quantum-rate controls, so an LFO is itself a target; sine,
    triangle, sawtooth and square shapes, bipolar or folded to `[0, 1]`, from an authored
    phase offset applied where the shape is read so that a reset restarts the authored cycle.
    `SampleAndHold` and `SmoothRandom` (C1 cosine interpolation
    between per-cycle targets in both forward and reverse phase motion) are enabled when an
    explicit `seed: Some(LfoSeed)` is supplied in the IR (derived from stable node identity
    via `LfoSeed::from_identity` in native lowering, decorrelated per voice instance in
    `initialize_noise_instance`, and restored on `ControlIndex::RESET`); omitting `seed`
    still fails closed at validation with `SeedlessRandomWaveform` and renders
    silence in the kernel. Optional `tempo_sync: Option<LfoTempoSync>` (`Bpm` +
    `BeatDivision`) derives `(tempo / 60) / division` Hz (refusing unrepresentable sync
    rates at preparation via `PreparationFault::LfoSyncRateUnrepresentable`): when
    `restart_on_assignment` is `false`, deterministic shapes lock phase strictly to the
    active `QuantumTimeline` while playing and advance smoothly on transition to held, while
    random shapes remain history-based per ADR-0008 clause 4 (seeks/loops draw fresh values
    on cycle-floor changes and held-to-playing resume re-anchors `last_sync_cycle`); when
    `restart_on_assignment` is `true`, voice assignment restarts from `phase = 0` at the
    synced rate.

    A Control script may be a source; its transitive control-signal dependencies run in the
    same pre-pass. There is no reduction for an inner-to-outer edge, which is refused by name.

28. **SOUND-INV-028 — A prepared YAMS Control node evaluates once per quantum through the
    ordinary graph schedule.** The language is compiled off-thread. The immutable interface
    carries stable local parameter IDs, explicit source bindings, source diagnostics, a state
    layout and measured bytecode resource counts. The renderer receives bytecode and numeric
    bindings only. It resolves no source name and writes no stored parameter.

    Experimental `ScriptIdentity` retains removed local names and assigns a new
    checked ID to a new spelling on successful staged compilation. Canonical
    Script compilation instead consumes complete checked name/ID history from
    the explicit Application authoring operation. It refuses an unreserved name
    and never advances the saved cursor, including when compilation succeeds.
    Compile failure does not change either registry. A removed or renamed key has
    no active parameter slot; resolution returns absence rather than another knob. The
    caller retains the authoring identity across source edits. Experimental identities are
    not persisted.

    Local scalar knobs use `PhysicalLinearAdditive`, their finite authored range, quantum
    timing and no smoothing. Their display unit does not select a native frequency or gain
    law. Automation and external modulation use the ordinary parameter slot. A signal
    binding declares a graph dependency and must name a mono Control output in the same
    or an outer scope. Missing, cyclic and scope-invalid bindings retain a source span.
    Parameter bindings explicitly select stored `Base`, `Automated` (override or base,
    before controller replacement and modulation), or `PreviousResolved` (the prior
    rendered quantum's final composed target, before later boundary writes). Only the
    signal binding creates a current-quantum execution dependency. Previous-value feedback
    is deliberate; algebraic feedback is refused.

    The stream sample rate and quantum evaluation rate bind `sr` and `cr`. Every other context
    or macro input requires an explicit binding to a constant, parameter layer or signal; no
    unknown source silently reads zero. A Control script declares one Control output and
    refuses programs writing `out2` through `out4`.

    Project seed, node identity, explicit script-state identity and the instance's stable
    voice ordinal seed independent VM registers. Experimental compact-IR programs derive their
    seed from the NodeId. Canonical Control/Audio programs instead carry PID-INV-005's
    complete namespace and positive local node ordinal; the compact IR NodeId is only their
    execution binding and never a seed input. The state identity selects the node's single
    program's random stream; it does not permit multiple Script programs to claim the same
    logical node. Canonical state selectors are positive u64 values, owned and persisted by
    the project. Native lowering compiles saved scripts through the canonical identity only.
    Plan revision, declaration order and buffer placement do not enter either seed law.
    Control state runs even in an idle voice; an explicit voice reset applies at the first
    quantum boundary at or after its sample position. A newly opened renderer starts fresh
    state. No plan replacement carries script state over.

    Bytecode and numeric bindings are charged once per installed program; VM registers,
    local parameter rows and layer snapshots are charged per instance. Input bindings are
    immutable per scheduled step, including native steps, and support the compiler's 32
    source ceiling without widening every operation in the schedule. The program's actual
    bounds replace an authored declaration for the same program identity; Control work is
    instructions times scope instances. Script-host usage is admitted against its own
    per-voice limit. The transitive real-time scan includes the VM, scalar builtins and
    PRNG; allocation counting starts before the first evaluation.

## Exclusive compiled loops

ADR-0065 amends SOUND-INV-018 and the loop scope of ADR-0032, ADR-0046,
ADR-0047, ADR-0050 and ADR-0055. `CompiledLoopStream` exclusively owns the
renderer, control/minter, normalized initial suffix and full repeating pass.
Its immutable entry must lie in the positive half-open interval; entry exactly
at the end starts pass one at the start. It exposes no ordinary activation, live/authored
ingress or mutable owner split.

The owner accepts a stealing plan. Preparation resolves each steal into a fade, a
reset and a note-on bound to the taken identity index, and reserves three events per
source event for them. A voice still fading at a wrap is reset there instead of
released. ADR-0065 was accepted for plans without stealing and no decision record
covers this extension; confirming it is an open decision.

Each fixed 64-sample quantum has one typed position map shared by prepass and
main kernels, one sealed publication and one renderer call. Wraps occur at the
exact end sample, including several wraps within one quantum. They publish
held-note releases before destination catch-up before new compiled events.
Each new note-on mints a fresh three-component identity from the sole minter;
releases advance or retire its generation. A separate checked u64 pass identity
is scoped to the stream epoch. A wrap never replays a stamped activation or
restores a minter copy, and needs no control-thread preparation or collection.

The source-history compiler supplies catch-up and pairing for both templates. Every prepared
target has a restore row. A gate held by a source note immediately before the destination
restores zero, including when later automation wrote it; a crossing release retains its
required physical gate write, on the instances no later note holds, and its missing note
contract is counted. Initial and full-pass omitted release/expression counts are observable
separately and exclude source events at/after loop end.

Each actual held-note release consumes one Session event, beside one boundary
operation and every catch-up row. This replaces the single mass-release charge
only for this loop owner. Compiled events consume their own share. Admission
checks both the full periodic pass and the initial suffix-to-first-wrap junction,
plus existing producer polyphony limits. The arbiter stores one quantum under
the real profile, including when maximum host callbacks are shorter than Q.
Additional retained template, token, held-note and boundary storage has an
explicit conservative byte budget; it does not bound transient compilation.

SOUND-INV-024's activation-seeding exception remains for ordinary activations.
A loop wrap does not seed all slots: quantum-rate restores obey normal next-Q
response and declared smoothing, while sample-rate controls, notes and kernel
positions act on the exact sample. DSP state otherwise continues across a wrap.
Normal Q priming latency and carry remain unchanged.

A snapshot describes the next render step, not delivered audio or hardware time.
Position equal to loop end means a wrap is pending at the next quantum. Borrowed
last-call boundary observations identify epoch, sample, previous/next pass and
interval; consumers must read them before the next successful call replaces them.
They are not a concurrent recording queue. A terminal clock/pass/generation,
publication or prepared-state fault silences the whole outer callback, invalidates
both carries and retains its cause for all later calls. Owners remain retained for
off-thread destruction. Ordinary output-shape refusal preserves state; oversized
callbacks are terminal under the existing renderer contract.

The optional `JournaledLoopStream` exclusively retains a finite sequence of successful render
boundaries under [ADR-0065](../decisions/ADR-0065-exclusive-sample-exact-loop-owner.md). Pass
exhaustion ends observation while playback continues. A failed outer call contributes neither
boundaries nor a new acknowledged render frontier. Retained terminal results and journal reads
cannot renew the admitted pass budget. This observation wrapper supplies no source fence or
raw recording segmentation.

[ADR-0067](../decisions/ADR-0067-ordered-serial-loop-recording.md) enables a separate
[finite ordered recording owner](spec-host-io-lifecycle.md#ordered-serial-loop-recording)
through a crate-private quantum control hook. Its one Play uses the admitted initial
restore; Stop precedes a pending wrap, freezes the loop position and renders idle quanta.
SOUND-INV-024's parameter law is unchanged: idle advances no DSP state and cannot resume.
Stop requests a `Finished` journal endpoint, committed only with a successful whole
callback. Standalone rendering still plays every quantum, and the first journal terminal
remains immutable. No raw mutable renderer/minter split is exposed.

The [finite transfer consumer](spec-host-io-lifecycle.md#finite-loop-recording-transfer) in
ADR-0068 keeps the whole serial renderer, journal and recorder under one exclusive audio
owner. `looping::tests` guards this section: see
`samples_and_pass_boundaries_match_the_oracle_across_host_partitions`,
`held_notes_end_before_each_new_pass_and_fresh_generations_never_alias`,
`session_admission_checks_exact_capacity_one_over_and_initial_suffix_junction`,
`exact_loop_reissues_the_stolen_lane_and_cuts_a_fade_at_wrap` and
`terminal_validation_and_pass_exhaustion_latch_and_silence_the_whole_callback`.

## Types and ownership

A compiled plan is immutable. Each renderer owns its mutable node and stream
state, preallocated arena, carries, and parameter values. The crate
does not own GUI, MCP, filesystem, device or project-load behavior. In normal builds
only `perty-render` and `pertylizer-studio` depend on it.

## Lifecycle and timing

The caller supplies immutable host capabilities and render limits. The compiler
returns either a compiled plan plus resource report or a structured diagnostic
with the report accumulated to the refusal. A renderer binds one plan to its
own preallocated arena, carries, parameter values, and node state.

## Failure and diagnostics

Invalid graph or resource input fails at compilation. A caller span that
violates an admitted render precondition returns `RenderError`; a debug-only
assertion is not release behavior. The last valid output/carry state is handled
according to the relevant accepted render-quantum clause rather than silently
fabricating success.

## Real-time and resource constraints

Compilation and preparation may allocate off the audio thread. Rendering uses
only resources admitted by the immutable plan and performs no allocation,
blocking lock, I/O, logging, graph discovery, or capacity growth. Resource
excess is a preparation refusal rather than runtime truncation.

### SOUND-INV-029 — Audio YAMS

An Audio script is a distinct node kind and evaluates immutable bytecode once per
sample in the ordinary graph schedule. Its output has an explicit mono or stereo
layout. Bare `out` duplicates to both stereo channels; explicit channel outputs
leave unwritten channels silent. A right output in a mono declaration is refused.
Audio source bindings declare the source layout and channel, checked before
admission; numeric buffer indices are the only source addresses at runtime.

An audio source is read at each sample. Control signal bindings hold their first
quantum sample; Base, Automated and PreviousResolved retain SOUND-INV-028's
quantum snapshots. Local knobs read their central parameter ramp per sample.
`sr` is the stream rate and `cr` is the fixed quantum rate; VM time integration and
compiler-folded coefficients use the audio sample rate. `first_sample` is one only
on the first evaluation of newly prepared or explicitly reset state. Voices run
including idle intervals. An explicit voice reset restarts only that voice at the
reset's exact sample, with the same identity-derived seed under SOUND-INV-028's
experimental or PID-INV-005 canonical law. Neither law replaces ADR-0060's
authored Note occurrence seeding.

The compiler reports raw bytecode dispatches multiplied by the actual admitted instances and
Q. Separately, an advisory counts one VM work unit per dispatch plus three candidate
comparisons per ScaleSnap table element. It multiplies this by Q, the instrument's
oversampling factor and the profile's maximum voices per instrument for voice-scope programs,
even if the current graph requests fewer. Shared scopes use one instance. A warning is emitted
above the profile's maximum instructions per program: the workload of one maximum-sized
straight-line Control program per quantum. This threshold is a static authoring advisory, not
a CPU-time model or an admission ceiling; expensive transcendentals are not assigned an
unevidenced nanosecond price.

Falsifiers: a stateful counter must match its per-sample oracle under whole, one-frame and
irregular callbacks; left/right must match distinct input oracles; a reset at a nonzero
quantum offset must restart exactly there and preserve the other voice; the allocation guard
must observe zero allocations on the first and subsequent renders at configured maximum block
and voice count. Removing Q, the oversampling factor or the maximum-voice multiplier, or
ignoring ScaleSnap's bounded inner loop, must change the independently counted advisory. Any
failed assertion blocks acceptance.

### SOUND-INV-030 — Note YAMS and its authored source

ADR-0060 governs this source. A Note script is a stateless one-note transformation with an
Event output. Its ordinary graph step captures numeric Control bindings and local resolved
ramp heads during quantum q for invocations in q+1. This is semantic node state, independent
of arena reuse and observation taps. At preparation, constants and local defaults initialize
their sources; external parameter reads initialize from the target's prepared base; connected
signals initialize to zero. The VM runs once per due input, before the next quantum's shared
publication seals. No event timestamp is delayed to compensate for this explicit Q input
latency. Base, Automated and PreviousResolved bindings select the same named parameter layers
as other scripts, captured during q. Local knobs retain stable parameter identities and use
the central pipeline. Note bindings reject per-sample audio, missing sources, cycles and
invalid scope with source diagnostics.

The source is `AuthoredNoteStream`: one shared Global or InstrumentInstance Note script, one
non-compiled authored producer, one note target and no stealing. It exclusively owns both
fresh stream halves, its tempo map and the only arbiter after preparation. There is no
concurrent control half, runtime offer, activation, seek, live ingress, second Note source or
compiled note stream. It explicitly receives an admitted compiled stream containing only
SetParameter and Controller writes. The ordinary scheduler prepares those writes and drains
them under Compiled into the same window as the authored source. A plain stream refuses a plan
containing a Note script.

The complete immutable raw input list is admitted before playback. Each input
has a stable authored occurrence ID, absolute musical start, separate
pattern-relative ScriptTick, key, velocity, optional finite duration and a
mandatory later cut. ScriptTick and ScriptDuration have the explicit initial
u16 tick domain, exactly representable as f32. `None` becomes the language's -1
until-cut sentinel. A cut is attached to its occurrence, never a list or voice
index. Duplicate IDs, unordered starts, non-forward cuts, invalid target or
unsupported producers refuse the complete source before playback.

For N inputs in total, admission requires N at most the producer's identity range, distinct
destination gate instances and hold entitlement, and 2N at most both destination_occupancy and
retained_future. Pending reservations transfer to materialized obligations: pending inputs
plus actual held releases never exceed N. Same-batch on/off charges both events to
AuthoredRuntime and takes no hold. A later release takes one hold on start and redeems it
under Release. Processing follows event time, with releases before starts at a tie; an index
is never freed at a future time before an earlier start is minted. Every possible finite
output end tick is checked against the tempo map and anchor before playback, including
monotonicity of rounded positions. The map has at most 32 segments. The source owns fixed
occurrence records and records pending, held, future and reservation peaks; publication
records the actual per-class destination peaks. The program's reported maximum evaluations per
quantum is destination_occupancy / 2, which covers N even when all inputs coincide. This
conservative finite-source bound is not an unbounded song-streaming contract.

Each invocation resets registers using project, NodeId, ScriptStateId, shared
instance zero and AuthoredOccurrenceId. No seed includes plan order/revision,
identity-table ID or the voice eventually assigned to its output. Negative
velocity explicitly drops the note; finite pitch rounds/clamps to 0..127,
velocity to 0..1, written duration to the declared maximum, and gate to 0..1.
Non-negative written duration is rounded to an integer tick and clamped first;
that integer is multiplied by gate and rounded again to the effective integer
duration. For example, 2.5 ticks with gate 0.5 becomes 3 then 2 ticks. Negative duration holds
until the mandatory cut; every finite release is also bounded by that cut.
Zero effective duration suppresses a zero-length note. The shared VM retains
its existing finite-store rule (non-finite arithmetic becomes zero at StoreOut).
A non-finite result escaping that VM boundary is a terminal producer defect.

The source stamps exact engine time as `TimeSource::Authored`, which is not
ingress and has no hardware horizon. A late authored event, late compiled write
in this owner's window, over-declaration, identity failure or publication failure
ends the stream: silence the complete host callback, invalidate carries, set
needs_reprepare and retain the named producer/fault. The authored-source counter
counts every source terminal; publication_faults increments only when publication
itself failed. Any renderer refusal after producer state advances is also terminal,
so it cannot retry a partly consumed source. Later calls remain silent
and refuse. Runtime capacity never trims playback or increments a Live drop.

EVD-0020 qualified this source. No product path uses it: only `perty-engine`'s own tests
compile a Note script or open the stream. Saved Note Grids, including their scripts, are
expanded into compiled notes by `perty-project` before playback. Keeping or removing the
source is an open decision.

Falsifiers are bit-identical generated traces and audio under whole, Q-sized,
one-frame and irregular callbacks; exact local/signal capture and release-class
oracles; zero allocator activity on first and subsequent maximum-source renders;
whole-source pre-playback refusal at N+1; and whole-callback terminal silence
for forged late, invalid and overfull producers. A missed cut, changed seed,
callback-dependent invocation or violated sum blocks acceptance.

### SOUND-INV-031 — The mix channel and explicit summing

A **mix channel** is a declared kind with one stereo input, one stereo output and three
controls in the one slot type every parameter composes in (`SOUND-INV-023`): a **fader**, a
linear amplitude under the decibel law, quantum-rate; a **pan**, bipolar under the bipolar
law, quantum-rate; and a **mute**, a thresholded boolean, sample-positioned. Per frame the
kernel forms each side's gain as the pan coefficient times the fader, then multiplies the
sample by it, under a constant-power law: the angle is `(pan + 1) × π/4`, the left gain its
cosine and the right its sine. Unity and centre therefore attenuate each side by `cos(π/4)`;
**neutral is no channel**, never a channel that pretends to be absent. The mute silences every
frame from the one its control lands on and releases from the one its release lands on. The
compiler mints a `ChannelId` per channel node, in ascending node identity and carried with its
plan, and records the three slots under it, so a send, a meter or a sidechain is keyed by the
channel and never by an instrument. Admission counts the plan's channel nodes against
`max_mix_channels` and refuses by name.

A **sum** is a declared kind with one stereo input that **declares fan-in** and
one stereo output, and no control. Every cable into the summed port is added
linearly, in float and unclamped, in ascending source identity — a function of
identity, not of the order the cables were connected (`SOUND-INV-008`) — by
operations the compiler schedules: the node's own step seeds its output with the
first cable and the voice sum's accumulate step adds each further one. A mono
cable into either kind is widened first by `SOUND-INV-014`'s scheduled
conversion. A sum above full scale is preserved; saturation is an explicit
sink policy or node, never a hidden mixing behaviour. The node's own step
passes the summed region through, so the arena may hand it that region and
the pass costs nothing.

The fader's `Smoothing` is `None`: a write steps at the next quantum.

The channel is the gain alone. A soft clipper after it is an explicit node of its own
(`SOUND-INV-032`), so a sum's input is clipped only where a node says so.

Falsifiers: a side that is not the pan coefficient times the fader, bit for bit; a sum that is
not the sum of each cable alone, exactly; a sum clamped at full scale; a mute that takes
effect at a boundary rather than its sample; a summed port whose order follows declaration; a
channel count admitted from anywhere but the plan's nodes; a partition that renders other
bits.

### SOUND-INV-032 — The balance, the trim, and V1's two saturation stages

Four declared stereo kinds that a whole project's mix may pass through.

A **balance** stage is the per-voice track control: one stereo input, one stereo output, and
the mix channel's three controls — a **level**, a linear amplitude under the decibel law,
quantum-rate and unsmoothed; a **pan**, bipolar and quantum-rate; and a **mute**, a
thresholded boolean and sample-positioned. The left gain is `sqrt(1 − pan) × level` and the
right `sqrt(1 + pan) × level`, so unity and centre is the identity where the mix channel's
constant-power law is not; that difference is why it is its own kind and not a parameter of
the channel. A muted frame is written as positive zero. The lowerer places it in the **voice
scope**, before the voice sum.

A **trim** is one declared **level** over one stereo signal — a linear
amplitude under the decibel law, quantum-rate and unsmoothed. It is the
master volume, except where a Mod Grid targets the master volume while playing: that
lowers to a `MasterGain`, under a linear-additive law clamped to `[0, 2]`.

A **soft clipper** is an explicit node with no control: every sample within `±0.8` passes
unchanged, and every sample beyond the knee approaches full scale as `knee + headroom × (1 −
e^(−excess/headroom))` with the sample's sign, where the headroom is what remains to full
scale. A **hard clamp** is an explicit node with no control: every sample held to `[−1, 1]`.
Neither is a hidden mixing behaviour: the lowerer's **parity** policy places one soft clipper
after every channel and one hard clamp before the output, and its **headroom** policy places
neither, so an offline render preserves everything above full scale in float unless the caller
asks for V1's saturation.

Every kind declaring a stereo port other than the channel and the sum may run
in the voice scope, instantiated per voice and summed verbatim by the voice
sum's seed (`SOUND-INV-014`); the channel and the sum stay refused there by
name, because a channel is per instrument and a sum runs once.

Falsifiers: a balance side that is not `sqrt(1 ∓ pan) × level` times the
sample, bit for bit, or a balance at unity and centre that is not the identity;
a muted balance frame carrying a negative zero; a trim sample that is not the
sample times the level, or a level write in force before the boundary that
follows it; a clipped sample that is not the stated function's, bit for bit, or a
sample within the knee changed; a clamped sample outside `[−1, 1]`, or one
within it changed; a stereo stage's two instances summed as anything but twice
one instance; a chain of the four that is not the composition of the four laws
in order; a partition that renders other bits.

### SOUND-INV-033 — Inserts: the declaration's latency, tail and history, and V1's first two effects

A node kind's declaration carries a **latency**, a **tail** and a **history**, each a function
of the kind's authored values and the stream's rate, in frames of plan time and independent of
the host's block. The latency is the lookahead the kind imposes on every path through it,
which `SOUND-INV-035` compensates. `Latency` declares its authored frames, `Limiter` its
look-ahead line, `Convolver` its fixed partition latency, `PhaseVocoder` and `SpectralBlur`
their FFT size minus one, and `FeedbackDelay` one quantum. Every other kind declares zero. The
tail is how long the kind's output outlasts its audio input — the frames after the input falls
silent within which the kind's own rule says its output has decayed below −60 dB of what it
was — and it is `Some(0)` for a kind whose output is a function of its input frame or which
has no audio input, `Some` of the kind's rule where one is stated, and `None` for a kind that
keeps signal without a stated rule, such as the filter, the envelope, the sampler and the
scripts. A stated tail is for the authored values; a write that moves a feedback or a time
moves the true tail, and a reader that needs a bound over every admitted write takes it at the
unit's ceiling. The history is the frames of signal the kind keeps between quanta, which the
renderer allocates once per scheduled step at the kind's output width — one slab beside the
ramp buffers, with a per-record index — and hands the kernel per quantum; it is charged to
`mutable_state_bytes` from the same figure the renderer sizes by. The plan carries each
authored node's timing for the diagnostics reader and reports the longest stated tail, or that
the tail is unknown, in its resource report.

Two insert kinds have their laws stated here. The other insert kinds in `IrNodeKind` have
no invariant yet.

A **distortion** is the soft-clip mode: stereo in and out, three quantum-rate levels
under the normalized law (a **drive**, a **tone** and a **mix**). Per sample it takes
the input times `1 + drive² × 50`, through the rational `tanh`
(`x (27 + x²) / (27 + 9 x²)`, clamped past `±3`), through the side's one-pole tone filter
`y × (1 − p) + s × p` at `p = e^(−2π f / rate)`, `f = 200 + tone² × 15000` Hz, blended
`dry × (1 − mix) + wet × mix`. Its tail is the filter's 60 dB time at the authored tone;
it keeps no history. Hard clip, tube, foldback, bitcrush and variable distortion are
separate kinds.

A **delay** has stereo in and out, five quantum-rate controls and a `DelayMode`. The
controls are two **times** in `[0.001, 2]` s, a **feedback** in `[0, 0.95]`, a **mix**
and a **tone**. These domains are the parameter units' too, so no composed write reaches
a loop at unity or a zero delay. Each side is read from its own line, `2 s` long, at its
own time held to the line's last frame, by a two-tap read: the position `write − delay`
wrapped in `f32`, its floor and the frame after weighted by the fraction. That read is
the side's wet sample. Each read is filtered by the feedback high cut,
`d + (s − d) × p` at `f = 200 + tone × 19800` Hz. The value written into each line is
`f32::tanh` of a dry sample plus the feedback times a filtered read:

- `Mono` averages the two dry samples and the two filtered reads and writes both lines.
- `Stereo` keeps each side's dry sample and filtered read on its own line.
- `PingPong` keeps the dry samples on their sides and crosses the filtered reads.

Each side's output is its dry sample blended with its own unfiltered read. With a
`sync_division` and a transport tempo, both times are the division's length in the tempo
in force, clamped to `[0.001, 2]` s.

The delay's history is one line at stereo width. Its tail is **checked rather than proved
tight**: the loop after its input stops is majorised by the positive linear system with
the same coefficients, whose slowest mode is the real `r` in `(p, 1)` solving
`feedback × (1 − p) / (1 − p / r) × (r^−L + r^−R) / 2 = 1` for the sides' delays `L` and
`R` in frames, found by bisection. The tail is `ln 1000 / −ln r` plus one traversal of
the longer side. `Stereo` and `PingPong` use the longer delay for both sides, and a
synced delay uses the full line.

Both kinds may run in any scope. In the voice scope a delay keeps one line per
instance, and a stolen voice's reset zeroes that instance's lines; in the instrument
scope, where the lowerer places a patch's insert chain, the node is in no instance group
and a steal under it leaves its line and the other voices' repeats intact.

Falsifiers: a distortion or delay frame whose bits differ from the laws above; a delay whose
ring-out is above −60 dB of its post-silence peak past
the declared tail in any case of its test; a written feedback or time the slot lets past its domain; a mutable-bytes figure
that differs from the renderer's slab and index; a stolen voice that erases an
instrument-scope delay's line; a chain whose reversed order renders the same bits; a partition
that renders other bits; a kind outside the list above declaring a latency; a kind that keeps
signal declaring `Some(0)`.

### SOUND-INV-034 — Sends, buses and the bus graph

A **bus** is not a kind but a **scope**: every node of one bus — its **entry** sum, its
inserts, its **strip** and, under the parity policy, its clipper — carries one `Bus(tag)`
scope, where the tag is the builder's grouping key and never an identity. The compiler holds a
bus to one entry, a `Mix`, where sends land, and one strip, a `Channel` with the mix channel's
three controls and law, and refuses a bus with none or two of either by name. A `Channel` node
is likewise in a `Channel(tag)` scope, one strip per tag, or it is a bus's; a strip anywhere
else is refused by name. The compiler mints a `BusId` per strip in ascending strip identity,
as it mints a `ChannelId`, and records each bus's entry, strip and slots, so a send, a meter
or a sidechain keys a bus by that and never by a saved return's identity. Admission counts
buses from the plan's bus strips against `max_buses`, and mix channels from the strips in
channel scopes alone.

A **send** is a node in the tagged scope of the channel or bus it belongs to — that is how it
says whose send it is — reading the tap point for that scope and entering a bus's entry by its
one cable out; the compiler holds every send to that shape and refuses one in another scope,
one that reads elsewhere, or one that goes elsewhere, by name. There are two kinds. A **send**
is one declared **level**, a linear amplitude under the decibel law, quantum-rate and
unsmoothed, and a **mute**, thresholded and sample-positioned; per frame each side is the
tapped sample times the level, or zero while the mute is held. It is the **pre-fader** channel
tap and the **bus** tap, which reads the return's clipped output — the strip where no clipper
is placed, else the clipper the strip feeds. A **post-fader send** carries the channel's
fader, pan and mute again beside its level, and per frame forms each side's gain as the pan
coefficient times the fader, **then** that times the level, and multiplies the signal the
channel reads by it. It is its own kind because `src × (gain × level)` and `(src × gain) ×
level` differ in the last bit. A writer that moves the channel's fader or pan moves every
post-fader send's copy, which the lowerer fans a lane out to. Lowering mutes a pre-fader send
only when it is disabled, so a muted channel still feeds its pre-fader sends; a post-fader
send also follows the channel's mute. Admission counts a channel's sends as the send nodes of
its scope, pre-fader and post-fader together, against `max_sends_per_channel`, refusing by
name.

The bus graph is compiled once. Return-to-return routing is the same cables as everything
else: a bus's send into another bus's entry is an edge the topological order honours, so the
schedule is dependency order and no block sorts anything; a cyclic send is refused at
compilation by the existing rule, naming a cable that closes the cycle — which cable the walk
reaches last is a function of identity, so any of the cycle's is a correct name. Sends into an
entry are summed by its seed and accumulate in ascending source identity, as every sum is
(`SOUND-INV-008`).

Falsifiers: a post-fader frame whose bits are not `src × (gain × level)` per
side, or one that equals `(src × gain) × level` at a sample where the two orders
round apart; a pre-fader frame that is not the tapped sample times the level; a
bus send that reads before the clipper where one is placed; a muted send that
taps anything; a send admitted outside a tagged scope, reading elsewhere than
its scope's tap point, or entering anything but a bus's entry; a bus admitted
with no entry, two entries, no strip or two strips; a bus count or a send count
taken from anywhere but the plan's nodes; a seventeenth send admitted where the
profile says sixteen; a cycle through two buses that compiles; a chain of three
buses whose render is not these laws applied in order, or whose bits move under
a partition; a master that is not exactly the sum of the dry path and the wet
path; two channels on one source whose sends read each other.

### SOUND-INV-035 — Path latency and compensation

`PlanDeclarations::compensation` declares internal graph alignment:
`Compensate` (the default) or `Decline`. One analysis walks the validated dependency
order. At each node it takes the latest incoming signal-path latency, computes each
cable's difference from that maximum and, under `Compensate`, schedules a delay on
each earlier cable before the consuming kernel. Audio, control and gate cables
participate, including the amplifier's envelope input; event routes and modulation
bindings do not. A modulation source's transitive cable dependencies must declare
zero path latency or compilation refuses the node by name. Unpatched inputs retain
their existing silence behavior and do not create a synthetic path to align.

The authored `Latency { frames }` is mono in and out and declares those frames as
latency, tail and history. Its kernel also handles inserted compensation at the
consuming port's width. Zero frames is a pass-through. A line stores exactly its
frame count times its channel count; after preparation or reset it returns zero
until that many new frames have been written. Reset changes only its cursor and
valid-frame count, so its work is independent of line length. Old storage is replaced
by ordinary sample processing, never cleared at reset. Every inserted voice-local
line has its own contiguous instance group and reset destination, charged to reset
scratch. A line consuming a voice sum outside voice scope remains shared and keeps
its history when an individual voice is stolen.

Diagnostics expose each authored node's declared timing through `node_timings`, and
identity-ordered node path bounds and cable skew/compensation through `path_latencies` and the
resource report's latency accounting. Bounds include upstream compensation; under `Decline`
they propagate both earliest and latest arrivals, including a spread inherited through an
earlier merge. A cable's `skew` is the difference between its latest arrival and the latest
arrival at its destination, before that cable's own compensation. It is not a claim that its
source contains only one arrival time. `compensation` is the delay actually scheduled on that
cable. Checked sums refuse overflow by node. A history slab exceeding the platform's
allocation range is refused even under the largest profile budget. A structural or arithmetic
refusal reports path analysis as unavailable rather than as zero. Disconnected nodes have
their own bounds but do not contribute to the output path.

`added_latency` and the resource report's total are `Q + maximum output path` under
both policies. Under `Decline`, this is a maximum rather than a single uniform delay.
The existing tail summary remains the longest individually stated authored-node tail,
or unknown; it neither adds the compensated path nor claims a composed route-tail
bound. Inserted records, history and reset scratch are charged with the scheduled
operations, and path diagnostic tables are charged as immutable plan data.

Graph alignment does not choose host timeline correction. In offline presentation,
`offline_trim()` is `Q`, independently of graph policy, and graph delays remain in the
returned samples. Parameter events and modulation keep processing-time semantics: a gain write
at processing frame `T` after a latency of `L` affects source content from `T - L`. It is not
shifted to keep that source content's authored time. A future offline trim of graph latency or
a live host correction must choose its control-timeline semantics explicitly at its first
consumer.

Falsifiers: unequal impulse paths failing to meet at the latest sample under
`Compensate`; `Decline` hiding an inherited spread; a series of latencies not summing;
a control cable reaching its multiplier before the audio it controls; partitioned
renders with different bits; a stolen instance reading its previous history or
resetting another instance; reset touching unwritten history storage; a memory or
reset-scratch charge below the allocation; overflow accepted as an exact latency;
a zero-latency plan producing different samples.

#### Instrument note allocation

Each producer has its own held keys and its own voice grant. Compiled and
live input can each sound one note on a mono or legato instrument or one
unison stack. Releasing a compiled note must preserve a concurrent live note.

Mono gives the most recently pressed key priority. An overlapping press
retriggers the voice. Releasing the active key retriggers the latest still
held key at its original velocity. Legato uses the same priority and
fallback, with one continuous gate across overlaps. It updates tuned pitch,
key tracking and velocity at the change frame and preserves envelope,
sampler position and per-note bend. Two overlapping notes at the same
pitch and velocity must sound like one long note in Legato.

The keyed compiled and offline inputs resolve physical presses at preparation.
Exact streams carry the resulting phrase edges and reject simultaneous open
notes on an articulated target. Live mono, legato and unison use the
occurrence-based mixed owner. The exclusive simulated ingress API returns
a physical voice identity and refuses these targets before adopting its store.

On live input the current key's channel owns its sustain and bend.
If its pedal is down when the key is released, it stays current until a
new press or that channel's pedal lift. On lift, mono and legato recall
the newest physically held key at its original velocity and its channel's
current bend. A released key can sustain but cannot be recalled.
Panic clears the live phrase's recall candidates.

Unison retriggers all voices granted to that producer together. The newest press supersedes
earlier presses. Releasing the active key ends the stack. The detune field gives the total
span in cents, with the two outer voices at half the span below and above the tuned pitch. A
singleton stays in tune. Even-width stacks straddle the tuned pitch. For stereo spread s and
lane position t evenly spaced from −1 to +1, the equal-power angle is (1 + t × s) × π/4. The
left gain is 1 + s × (cos(angle) − 1) and the right gain uses sin(angle). A singleton uses
unit gains. At zero detune and spread a pair of identical deterministic voices must sum to
twice the single-voice output.

#### Per-note articulation (legato, glide, and vibrato)

Projected note targets may carry an optional engine-validated `NoteArticulation`
resolved off-thread into a compact `Copy` `PreparedVoiceArticulation` carried
on `NoteOn` and `NoteExpression::Legato` events without growing `EventPayload`.

- **Per-note legato**: On compiled projected note streams, a note marked
  `legato` continues an eligible live predecessor on the same target without
  retriggering envelopes or sampler heads. Eligibility is decided in musical
  ticks (`pred.start_tick < succ.start_tick && pred.end_tick >= succ.start_tick`),
  so abutting (`end == start`) and overlapping predecessors qualify while a
  1-tick gap falls back to an ordinary attack. At an abutting boundary,
  suppressing the predecessor's release precedes ordinary releases so the tie
  never drops the gate. In polyphonic allocation, multiple simultaneous legato
  notes pair deterministically 1-to-1 by `(abs_diff(key), Reverse(start_tick),
  logical_rank)`, and an `OpenNotes` capacity/steal simulation ensures a
  predecessor ended by voice stealing falls back to an ordinary attack rather
  than repitching a thief voice. On `Mono`, `Legato`, and `Unison` targets,
  per-note `legato` joins the active phrase with continuous gate (retaining
  `Unison` stack repitch and `Mono` non-legato retrigger).
- **Per-note glide**: `NoteGlideIntent` validates a source (`Relative(Semitones)`
  in `±96 st` or `Key(MidiNote)` resolved through the note's `PreparedTuning`
  after placement and instrument transpose, refusing out-of-MIDI transposed keys
  and unpitched targets), a duration in `0..=60 s`, and `Continuous`
  (linear-in-semitones / exponential-in-frequency) or `Stepped` (whole-semitone
  chromatic glissando) interpolation. When present on a note, per-note glide
  overrides instrument and oscillator `PitchGlideState` for that note while
  syncing `PitchGlideState` lazily so subsequent unarticulated notes glide from
  the arrived pitch without altering `target_hz`. All 15 pitched voice node
  kinds consume the prepared per-sample pitch factor via `QuantumTimeline`
  (indexing at `frame / factor` on oversampled islands), and `MultimodeFilter`
  adds fractional `glide_semitones` to key tracking while excluding vibrato.
- **Per-note vibrato**: `NoteVibratoIntent` validates signed `depth` in
  `±48 st`, `rate` in `0..=100 Hz`, linear `fade_in` in `0..=60 s` (authored
  `delay` semantics), and waveform (`Sine`, `Triangle`, `Square`, `Saw`).
  Vibrato modulates pitch post-glide on all 15 pitched voice node kinds and
  does not modulate `MultimodeFilter` key tracking.
- **Admission and fast path**: Per-voice `VoiceArticulationState`, per-voice
  `VoicePitchSample` quantum buffers, and timed articulation scratch lanes are
  charged in renderer mutable/scratch accounting and refused off-thread if over
  budget. Unarticulated voices bypass per-sample evaluation in O(1) and pass an
  empty pitch slice on `QuantumTimeline`, preserving bit-identical output on
  plain renders.

#### Instrument oversampling

The instrument voice-sum exit implements the contract below (ADR-0106).

- Compile the instrument's factor (1, 2 or 4) into the plan. Voice DSP and its sum run at the
  effective rate. A signal in the island holds factor × Q interleaved frames at its channel
  width for the duration of one base quantum. The sum returns to the base rate before inserts,
  sidechains, channels and buses. Unity bypasses conversion with identical bits and zero
  additional latency, history, tail and scratch. Check the effective rate against 192,000 Hz
  and each kernel's supported domain. Refuse an excessive rate at compilation with the
  instrument identity and requested rate.
- Admit audio downsampling at the island exit. Refuse unsupported rate-crossing
  edges by identity, including audio entry, direct connections between islands of
  different rates, and control or gate cables crossing the boundary. Keep explicit
  feedback at base rate under the existing Decline policy. Refuse cycles crossing a
  rate boundary and modulation sources whose dependencies traverse a converter.
- Base-frame events at offset n take effect at island subframe factor × n with
  their existing ordering. Derive pitch and time-based DSP from the effective
  rate. Keep the existing quantum duration and modulation cadence in wall time.
  Downstream writes retain their processing-time semantics.
- Use deterministic causal linear-phase halfband FIR decimation, in two stages
  for 4×. Compose group delays exactly in base frames, with an integral total and no
  intermediate rounding. Under SOUND-INV-035, Compensate aligns paths at merges
  including a sidechain detector, and Decline reports their spread. Count the
  output carry once. Offline trimming continues to remove only that carry.
- Allocate history per crossing and channel before rendering. Preserve it across
  callbacks and steals. Keep the existing transport reset and plan-swap lifecycle.
  A factor change takes a fresh plan epoch with independent history through the
  crossfade. Check factor × quantum and charge actual converter history, island
  scratch, compensation and reset storage, including both plans during a swap.

**Measured requirements.**

For each supported factor, these hold against the base sample rate, fs.

- A steady unit input has absolute DC error at most 0.00001. From DC through
  0.42 × fs the response stays within ±0.01 dB. Gain over the full input band
  stays at or below +0.01 dB. Tones above base Nyquist that fold into the
  specified passband are attenuated by at least 96 dB relative to their input.
- Measure impulse response at every subframe phase against a phase-aware reference.
  Verify the declared integral group delay and exact silence beyond the declared
  worst-case tail. Confirm that simultaneous mixed-rate paths align under Compensate
  and that Decline reports their actual skew.
- At fixed engine quantum and identical event times, host blocks of 37, 64, 256
  and 512 frames yield bit-identical output. Check unity against the existing
  render, note and envelope timing across factors, continuity of shared history
  on a steal, clean reset and independent histories during a plan swap.
- Exercise unsupported crossings, excessive rates, arithmetic overflow and resource
  budget refusals before rendering.

### SOUND-INV-036 — Sidechains and explicit feedback boundaries

A compressor has stereo main input at port 0 and stereo detector input at port 1. Its authored
settings validate their threshold, ratio, attack, release, makeup, mix and detector-filter
domains; these constants change through recompilation. A parameter event cannot silently
address a setting with no declared control slot. The detector is the larger absolute value of
the two channels, with an optional high pass of that rectified signal when it is external. Its
level in dB drives a one-pole envelope with separate attack and release. The envelope starts,
and restarts on reset, at -120 dB, so quiet audio is not reduced at startup. An unpatched
external detector falls back to the main input; a patched silent input remains silence. The
kernel declares zero latency and zero audio tail: its detector state cannot produce sound
without main input.

Sidechain cables are current-quantum graph dependencies. Their path latency and
compensation follow `SOUND-INV-035`, including alignment with the main input.
Project lowering resolves a saved sidechain tap on a channel or a return bus at its
saved position: PreEffects, PostEffects, PreFader or PostFader. PostEffects and PreFader
both read the last insert. It connects every compressor in the instrument's insert chain
whose sidechain is enabled. A missing source is refused by identity, the master bus is
refused as a source, and a cyclic tap is refused rather than given an inferred delay.

The explicit native `FeedbackDelay` boundary follows
[ADR-0033](../decisions/ADR-0033-graph-feedback-delay-boundary.md). Its node and sole input
source are shared, outside voice scope, and its ports carry stereo; a mono source receives the
normal explicit widening. The compiler validates every cable but cuts incoming boundary cables
from current-quantum ordering. The node reads its previous quantum's history; a deferred
`FeedbackWrite` captures its input only after the graph's reads. That capture is an arena
read, so liveness and the last-read condition prohibit earlier in-place mutation of its
source. History and capture metadata are admitted before rendering. No topology work or
allocation runs in either phase of the boundary.

A modulation route has a cut of its own. Lowering gives a route the
`ModulationTiming::PreviousQuantum` timing when it would close a cycle of current-quantum
routes, so its target reads the source one quantum later.

Every remaining cycle is refused. A boundary in a modulation source's transitive prepass
dependencies is refused. The boundary is exactly `Q` plan frames and requires explicit
`Decline`; automatic compensation is refused rather than changing loop travel. Its node timing
reports `Q`, and `feedback_boundaries()` identifies these boundaries separately. When that
list is nonempty, path bounds describe one traversal of the cut graph, rooted at zero on each
boundary output. They do not claim a finite age bound for recurring signal. `added_latency`
retains the adapter `Q` plus the maximum current-traversal output path; `offline_trim()`
remains adapter `Q`. The tail is unknown. A host must not treat traversal diagnostics as an
overall recurrence or automatic host compensation claim.

Fresh renderers have zero history. Shared boundary history survives voice steals,
releases and same-plan transport relocation; suspending advancement retains it,
and replacing the renderer starts fresh. A future live flush or panic operation
must explicitly define shared-state clearing rather than treating a seek as one.

Falsifiers include a detector reading the previous callback, callback-dependent
recurrence, an implicit cut through an ordinary delay, an overwritten capture source,
a silent cable selecting the unpatched fallback, a charge below allocated history,
or a finite composed-tail claim for a recurrence.

### SOUND-INV-037 — Terminating stages, master inserts and meter taps

1. `VoiceAmplifier` represents the native voice amplifier: authored linear `level`
   (quantum-rate `VOICE_AMPLIFIER_LEVEL` under `Smoothing::Quantum`), unipolar or bipolar CV
   (`cv_bipolar`, unity when unpatched, non-finite sanitized to zero), mono audio input (`in`,
   port 0) or direct stereo audio inputs (`AMPLIFIER_IN_L` / `in_l`, port 2; and
   `AMPLIFIER_IN_R` / `in_r`, port 3), constant-power left/right pan exposed on auxiliary
   `out_l`/`out_r` ports and their arithmetic mean on mono `out`. At the kernel boundary,
   dedicated stereo inputs (`in_l`/`in_r`) take precedence over mono `in` (matching
   `VoiceOutput`), while `perty-render` refuses authored graphs that connect both `in` and
   `in_l`/`in_r` to the same Amplifier (`mixed mono and stereo amplifier inputs`) so no
   authored cable is silently dropped. It is distinct from the native `Amplifier` whose
   unpatched control is silence. Lowering refuses a cable into `pan_cv`. `ControlMixer` is the
   control-domain counterpart of `Mixer`: eight mono control inputs and one mono control
   output sharing the signed-gain and optional `tanh` soft-limiting mixer kernel
   (`stateless_timing`). Lowering promotes an active `Mixer` to `ControlMixer` via a monotone
   fixed-point pass when it has at least one active input and every active input originates
   from a control-domain source (cycles are never promoted; mixed audio+control inputs and
   control-mixer graph outputs remain refused).
2. `VoiceOutput` is the per-voice terminating stereo gain, pan, mute, limiter, and optional
   per-voice deterministic 24-bit first-order error-feedback noise-shaped quantization
   (`dither: bool`, `H(z) = 1 - z^-1` without additive RNG noise; downstream velocity scaling,
   balance, voice sum, and inserts remain float32; `VoiceOutputState` error feedback resets on
   mute, non-finite input, or `ControlIndex::RESET`). Mono input widens by duplication.
   `SoftKnee` applies a fixed -0.3 dB knee; `HardClamp` clamps to [-1, 1]. `Unbounded` is the
   explicit float-headroom policy. These settings are authored constants; no dynamic parameter
   address is claimed. The node declares zero latency, history slab and tail
   (`stateless_timing`) while holding 8 bytes of per-channel `VoiceOutputState`
   (`dither_error: [f32; 2]`).
3. The lowerer retains the saved terminal's identity on `VoiceOutput`, before
   `StereoVelocityScaler`, track balance, voice sum, instrument inserts and strip.
   The stereo scaler applies ADR-0059's law with each velocity change positioned
   in frames on both channels. A bare patch has a separate global output sink.
   The headroom policy bypasses the terminal limiter as well as channel clipping
   and the final master clamp. Parity selects the saved terminal limit switch.
   The lowerer does not follow this yet: under both policies it places the soft knee
   when the limit switch is on and a clamp at full scale when it is off. See
   [Unresolved questions](#unresolved-questions).
4. The master sum feeds its saved insert list in order, then master volume and
   the selected final clamp. Master volume is a `Trim` or a `MasterGain`
   (`SOUND-INV-032`). Master effects use the same bounded insert lowerer
   as instrument and return effects. Identities must parse, match the declared
   type and be unique; unsupported kinds or parameters remain diagnosed.
5. Every `Channel` declares one stereo output tap, including return strips.
   `CompiledPlan::channel_tap` and `bus_tap` resolve compiled identities and refuse
   foreign-plan identities. These meters observe the strip before its optional
   channel clipper. `StereoMonitor` supplies the master tap after master processing;
   `VoiceOutput` also declares a tap per voice instance; `resolve_tap` reads
   instance zero and `resolve_tap_instance` a named one.
6. ADR-0027's host subscription reads these taps: stereo frames, bounded
   oldest-frame eviction with reported loss, and no change to the rendered audio.
   Opening or saturating subscriptions cannot allocate in the render path.
   Mix, bus and observation ceilings remain independent. A plan that fits the
   channel limit but exceeds its declared-tap limit is refused naming that limit.
   No meter is omitted silently.

### SOUND-INV-038 — Explicit terminal mono folding

`StereoToMono` declares one Stereo audio input and one Mono audio output.
For each frame it computes `(f64::from(left) + f64::from(right)) * 0.5` and
rounds once to f32. The finite-input result is bounded by the input extrema;
dual-mono retains even minimum subnormals and maximum finite values. Channel
swaps are symmetric, opposite values cancel, and a single active channel
contributes its rounded half. Float headroom is preserved without clamping.
Sampler, delay and amplifier arithmetic keeps its own law.

The node has no control, latency, history or tail, and does not permit in-place
reuse across its different layouts. It is an ordinary declared scheduled node,
with normal prepared-record and scratch accounting. Validation never inserts
it; an otherwise identical narrowing edge without it still refuses. Project
lowering refuses a host that is not stereo, so it never folds its own output. It uses this
node to downmix a stereo signal that a Mod Grid follows.

## Conformance tests

`render::idle_tests` covers `PreparedRenderer::render_idle`, which a stopped session
uses: whole silent quanta advance the renderer clock without running DSP, and existing
output carry is delivered unchanged. Resuming a musical schedule after idle requires an
explicit activation.

| Invariants | Named checks |
|---|---|
| SOUND-INV-001 | `a_prepared_plan_renders_after_its_profile_is_dropped`, `rendering_a_plan_does_not_change_the_plan`, `the_render_loop_makes_no_topology_or_naming_decision`. No single test covers every preparation step. |
| SOUND-INV-002 | `the_first_render_after_preparation_allocates_nothing`, `repeated_renders_at_varying_block_sizes_allocate_nothing`, `the_render_loop_takes_no_lock_and_performs_no_io_or_logging`, `the_render_loop_contains_no_allocating_construct`, `every_call_the_render_loop_makes_is_inside_the_checked_region`. |
| SOUND-INV-003 | `rendering_a_plan_does_not_change_the_plan`, `one_plan_serves_two_independent_states`. |
| SOUND-INV-004 | `every_limit_a_plan_can_exceed_has_a_refusal_case`, `each_refusal_names_its_field_both_amounts_and_the_responsible_object`, `every_field_is_admitted_by_exactly_one_rule`. |
| SOUND-INV-005 | `varying_caller_block_sizes_produce_the_same_audio`, `a_maximum_block_below_one_quantum_is_admitted_and_renders_the_same_audio`, `the_carry_latency_is_a_constant_quantum`. |
| SOUND-INV-006 | `an_event_from_another_epoch_is_discarded_and_counted`, `a_late_event_is_clamped_forward_and_counted`, `an_event_outside_the_quanta_a_call_renders_is_refused`. |
| SOUND-INV-007 | `a_port_the_node_does_not_declare_is_refused_and_named`, `a_cable_into_an_output_port_is_a_direction_mistake_and_says_so`, `an_edge_that_declares_another_domain_is_refused_naming_all_three`, `several_edges_into_one_input_are_refused_and_the_competing_ones_are_named`, `a_cycle_is_refused_and_the_closing_edge_is_named`, `sources_with_no_output_node_are_refused_and_counted`, `a_stereo_output_into_a_narrower_port_is_refused_as_a_layout_mismatch`. |
| SOUND-INV-008 | `the_schedule_is_a_function_of_identity_not_declaration_order`, `fan_out_order_is_identity_ordered_too`, `every_addressable_parameter_has_a_distinct_slot_into_the_target_table`. |
| SOUND-INV-009 | `every_fixture_matches_its_committed_baseline`, `buffer_slots_are_dense_and_every_operation_indexes_inside_the_arena`, `a_mono_stream_compiles_exactly_one_output_operation`. |
| SOUND-INV-010 | `no_two_overlapping_lives_share_a_slot`, `reuse_renders_bit_identically_to_no_reuse`, `in_place_is_declined_where_the_input_is_read_again`, `the_assignment_is_the_same_every_time_it_is_computed`, `a_tapped_signal_stays_live_to_the_end_of_the_quantum`. The structural check also runs on every compile in a debug build. |
| SOUND-INV-011 | `an_unpatched_input_reads_silence_and_not_the_arena_s_last_tenant`. |
| SOUND-INV-012 | `the_render_loop_dispatches_every_node_through_one_site`, `the_render_loop_makes_no_topology_or_naming_decision`, `the_kernel_registry_is_closed_and_no_scanned_form_forges_a_kernel`, `a_declared_kinds_registry_facts_derive_from_its_declaration`, `a_declared_kind_appears_in_the_registry_only_by_deferring_to_its_declaration`, `discovery_is_derived_from_the_declarations_admission_reads`. |
| SOUND-INV-013 | `the_kernel_registry_is_closed_and_no_scanned_form_forges_a_kernel`, `workspace_lists_all_seven_crates`, `core_reaches_only_thiserror_and_stays_serde_free`, `script_reaches_only_core_thiserror_and_libm`, `engine_depends_only_on_core_script_and_thiserror`, `only_studio_and_render_depend_on_engine_normally`. Gap: the kernel scan is a source scan; see *Unresolved questions*. |
| SOUND-INV-014 | `a_mono_source_into_a_stereo_stream_widens_into_one_wider_region`, `a_widened_signal_holds_the_same_sample_in_both_channels`, `an_inserted_conversion_is_reported_and_not_only_scheduled`, `a_stereo_output_into_a_narrower_port_is_refused_as_a_layout_mismatch`. |
| SOUND-INV-015 | `every_kernel_admits_exactly_one_channel_on_every_port`, `the_widening_writes_every_channel_of_every_frame`. Nothing checks that every stereo kind has a two-channel kernel test. |
| SOUND-INV-016 | `a_note_on_takes_effect_at_its_declared_sample`, `a_note_off_takes_effect_at_its_declared_sample`, `an_edge_mid_ramp_starts_from_the_level_that_frame_would_have_had`, `a_note_edge_survives_any_host_block_partition`, `a_gate_addressed_as_a_parameter_lands_on_the_same_sample_as_a_note`, `a_late_note_edge_takes_effect_at_its_clamped_render_position`, `a_parameter_change_takes_effect_at_the_next_quantum_boundary`. |
| SOUND-INV-017 | `a_reused_index_supersedes_the_identity_that_held_it`, `an_index_whose_generations_run_out_is_retired_and_counted`, `an_eroded_range_is_not_reported_as_over_emission`, `producer_ranges_are_disjoint`, `a_rebuild_is_refused_while_an_obligation_is_outstanding`, `issue_table_id_is_unique_under_concurrent_last_ids_and_refuses_permanently`, `an_orphan_release_is_counted_rather_than_silently_skipped`, `an_occurrence_from_another_plan_is_refused_rather_than_applied`. Gap: the report names the latest orphan only and counts the rest, so the count is not split by producer. |
| SOUND-INV-018 | `the_effective_point_is_the_same_under_every_host_partition`, `an_activation_offered_after_its_time_has_passed_is_late`, `an_offer_is_refused_when_it_supersedes_a_state_no_longer_in_force`, `an_offer_paired_with_another_streams_renderer_counts_nothing`, `a_foreign_same_epoch_candidate_returns_to_its_original_control`, `a_crossing_notes_gate_is_cut_whether_or_not_automation_touched_it`, `exact_crossing_expansion_admits_the_final_share_and_refuses_one_over_without_a_candidate`, `ordinary_activation_refuses_loops_despite_the_separate_exclusive_owner`. |
| SOUND-INV-019 | `a_constant_tempo_maps_a_beat_to_its_exact_frame`, `a_half_frame_position_rounds_away_from_zero_rather_than_truncating`, `the_conversion_uses_only_the_four_operations`, `a_ramp_with_equal_endpoints_is_bit_identical_to_a_step`, `a_ramp_lasts_its_beats_times_the_mean_of_its_two_periods`, `a_position_does_not_move_backwards_in_sampled_windows_of_a_steep_ramp`, `the_tempo_inside_a_ramp_is_the_reciprocal_of_the_interpolated_period`, `a_tempo_whose_period_overflows_is_refused_at_construction`. |
| SOUND-INV-020 | `a_note_and_its_release_at_one_render_position_apply_in_the_order_they_were_offered`, `a_live_value_beats_the_timeline_in_the_same_quantum`, `internal_controls_merge_by_offset_with_external_first_on_equal_offsets`, `release_group_is_atomic_sample_exact_and_preserves_reused_identity_order`. Gap: no test pins the full order of producers, or that the events of one producer stay together, at one sample. |
| SOUND-INV-021 | Binding and tuning: `two_playable_nodes_in_two_islands_of_one_scope_are_bound_apart`, `a_notes_magnitudes_are_in_force_on_the_sample_its_gate_rises`. Laws: `the_envelope_scales_its_level_by_v1s_sensitivity_law`, `a_velocity_scaler_applies_v1s_output_law_after_the_envelope`, `instrument_filter_velocity_matches_an_explicit_cutoff_at_the_same_note_velocity`, `attack_curve_shapes_progress_and_preserves_exact_frame_count`, `mid_segment_release_retrigger_and_partition_invariance_under_curves`. Glide: `all_oscillator_kinds_glide_and_are_partition_invariant`. |
| SOUND-INV-022 | `only_the_monitor_declares_a_tap_and_a_tap_names_an_output_port` (the four kinds), `a_tap_exists_only_through_a_declaration_and_names_the_node_and_port`, `a_monitor_is_passive_and_its_tap_reads_the_signal_that_passed_through`, `a_tapped_signal_stays_live_to_the_end_of_the_quantum`. No test found for lowering a refused plan again without Mod Grid monitors. |
| SOUND-INV-023 | `a_declared_control_pairs_its_law_with_its_unit`, `each_law_resolves_as_adr_0007_states_it`, `an_override_replaces_the_base_and_leaves_the_modulation_in_force`, `an_activations_catch_up_is_an_override_write_and_keeps_the_modulation_in_force`, `controller_replaces_automation_until_cleared_and_changes_at_the_next_boundary`, `a_corner_with_no_usable_filter_holds_the_coefficients_in_force`, `slice3_project_track_and_clip_automation`. `a_kernel_composes_nothing_and_the_law_is_applied_in_one_place`, `the_later_of_two_lanes_on_one_parameter_wins_a_tie`. Gap: no test pins a tie between a project, a track and a placement lane. |
| SOUND-INV-024 | `a_segment_reads_past_its_start_on_its_first_frame_and_exactly_its_target_on_its_last`, `a_retarget_mid_segment_continues_from_the_current_value_not_the_previous_target`, `the_kernel_reads_the_segment_per_frame_and_a_step_policy_renders_as_before`, `an_activation_never_ramps_even_under_a_smoothing_policy`, `the_slots_the_renderer_holds_are_charged_to_the_mutable_state_row`, `p05_r001_voice_amplifier_level_quantum_smoothing_passes_predeclared_falsifier`. |
| SOUND-INV-025 | Instances: `two_overlapping_notes_render_as_the_sum_of_two_single_note_renders`, `prepared_data_is_shared_and_state_is_per_instance`, `grouped_local_voice_expansion_sizes_each_instrument_and_isolates_steals_and_foreign_identities`. Stealing: `a_full_producer_takes_the_oldest_voice_fades_it_and_starts_the_new_note_when_the_fade_ends`, `a_same_note_policy_retriggers_the_held_key_at_once_and_without_a_fade`, `a_note_on_finding_every_voice_waiting_to_start_is_an_over_emission`, `a_live_steal_at_generation_exhaustion_preserves_the_victim_and_its_hold`. |
| SOUND-INV-026 | `a_key_above_the_root_reads_at_v1s_frequency_ratio`, `a_legacy_map_of_two_zones_is_refused_by_name`, `a_sample_at_another_rate_and_loop_mode_without_a_loop_are_refused_by_name`, `equal_samples_share_pcm_and_combined_map_charge_counts_each_address_once`, `explicit_first_match_changes_zone_at_its_own_frame_and_a_miss_cuts_the_old_tail`, `reverse_loop_uses_the_full_half_open_period_and_bounds_large_overshoot`, `b4_sampler_loop_crossfade_eliminates_seam_discontinuity_zero_alloc`, `b4_sampler_stereo_outputs_preserve_lr_separation_and_mono_sum`. |
| SOUND-INV-027 | `an_lfo_on_the_frequency_is_the_sine_driven_by_the_composed_value_at_each_boundary`, `the_pre_pass_holds_the_sources_and_every_composition_ahead_of_the_main_walk`, `a_source_inside_its_targets_scope_is_refused_for_want_of_a_reduction`, `a_random_shape_is_refused_until_a_seed_exists`, `a_steal_resets_the_taken_voices_modulator_and_leaves_the_others`, `stage8_previous_quantum_per_voice_isolation_and_single_voice_reset`, `tempo_sync_locks_to_transport_when_playing_and_transitions_smoothly_to_held`. |
| SOUND-INV-028 | `time_varying_control_and_local_automation_are_partition_invariant`, `local_parameter_identity_survives_reordering_and_never_retargets_renames`, `failed_compile_preserves_the_parameter_namespace`, `binding_failures_name_the_authored_source`, `explicit_base_and_automated_sources_select_distinct_layers`, `random_program_seed_survives_recompile_and_declaration_order`, `a_control_script_defers_a_steal_reset_to_the_next_quantum_for_only_that_voice`, `yams_control_allocates_nothing_at_the_profiles_voice_and_block_maximum`. |
| SOUND-INV-029 | `audio_state_advances_per_sample_under_every_partition`, `stereo_bindings_read_both_channels_at_each_sample`, `bare_stereo_duplicates_but_an_unwritten_channel_is_silent`, `first_sample_and_time_integration_use_the_audio_clock`, `audio_work_uses_actual_cadence_and_the_configured_voice_ceiling`, `an_audio_script_resets_at_the_taken_voices_exact_sample`, `yams_audio_allocates_nothing_at_the_profiles_voice_and_block_maximum`. |
| SOUND-INV-030 | `seeded_notes_and_audio_are_partition_invariant`, `note_context_captures_local_automation_and_signal_on_the_quantum_clock`, `same_batch_charges_both_authored_and_later_release_redeems_a_hold`, `one_past_input_refuses_the_whole_source_before_playback`, `forged_late_and_overfull_sources_are_terminal_not_live_drops`, `first_and_repeated_authored_callbacks_allocate_nothing_at_the_admitted_maximum`. |
| SOUND-INV-031 | `a_channel_scales_each_side_by_the_fader_and_v1s_pan_law_bit_for_bit`, `a_mute_silences_the_channel_from_the_sample_it_lands_on_and_releases_from_its_own`, `a_sum_above_full_scale_is_preserved_in_float`, `a_summed_port_adds_its_cables_in_ascending_source_identity`, `a_channel_count_over_the_profile_is_refused_by_name_and_counted_from_the_plan`, `a_channelled_render_is_the_same_bits_under_every_host_partition`. Gap: no test found that a saved instrument's fader and pan reach the render under this law. |
| SOUND-INV-032 | `a_balance_scales_each_side_by_the_level_and_v1s_balance_law_bit_for_bit`, `a_balance_mute_silences_from_its_sample_writes_positive_zero_and_releases_from_its_own`, `a_trim_scales_every_sample_by_its_level_and_a_write_moves_it_at_the_next_boundary`, `a_soft_clip_passes_the_knee_unchanged_and_shapes_above_it_by_v1s_law_bit_for_bit`, `a_hard_clamp_holds_full_scale_and_passes_bits_within_it`, `mapped_velocity_is_independent_of_sampler_velocity_and_saturation_is_an_explicit_request` (which policy places the stages). |
| SOUND-INV-033 | `only_the_latency_kind_declares_a_latency_and_it_is_its_authored_frames` (every kind's latency and tail), `a_distortion_shapes_each_sample_by_v1s_law_bit_for_bit`, `a_delay_reads_writes_and_blends_by_v1s_law_bit_for_bit` (Mono), `delay_impulses_reach_the_authored_frame_and_channel`, `synced_tap_reads_step_and_linear_period_at_the_mapped_frame`, `a_delay_decays_below_60_db_within_its_declared_tail`, `an_instrument_scope_delays_line_survives_a_stolen_voice`, `a_delays_history_is_charged_as_the_renderer_allocates_it`. |
| SOUND-INV-034 | `a_post_fader_send_forms_v1s_gain_in_v1s_order_bit_for_bit`, `a_pre_fader_send_is_the_signal_times_the_level_and_its_mute_silences_it_from_its_sample`, `a_bus_send_taps_the_clipped_output_and_a_chain_renders_v1s_laws_in_order`, `two_buses_sending_into_each_other_are_refused_naming_a_closing_cable`, `the_mixer_scopes_are_held_to_their_shape_by_name`, `admission_counts_buses_and_the_busiest_channels_sends_from_the_plan`, `slice2_return_buses_sends_and_return_sidechains` (lowering, with a muted channel). |
| SOUND-INV-035 | `unequal_paths_arrive_aligned_and_report_the_scheduled_delay`, `declining_compensation_preserves_and_reports_the_skew`, `serial_latencies_sum_and_an_unconnected_latency_does_not_reach_output`, `path_latency_overflow_is_refused_by_node`, `compensation_charges_its_stereo_history_and_inserted_record`, `a_steal_resets_authored_and_inserted_latency_histories_for_only_the_taken_instance`, `a_latency_reset_invalidates_history_without_clearing_the_line`, `every_decimation_phase_meets_the_delay_tail_dc_and_alias_contract` (oversampling). |
| SOUND-INV-036 | `detector_changes_gain_without_becoming_an_audible_input`, `detector_latency_aligns_main_audio_and_is_independent_of_callback_size`, `a3_10_compressor_has_zero_gain_reduction_on_quiet_audio_after_startup_and_reset`, `muted_source_changes_a_second_channels_detector_between_pre_and_post_fader`, `recurrence_has_exact_quantum_delay_under_every_partition_and_declaration_order`, `automatic_compensation_and_unbroken_cycles_are_refused_by_identity`. `compressor_follows_its_gain_law_with_both_detectors` compares every sample with the written law. |
| SOUND-INV-037 | `voice_amplifier_uses_unity_for_unpatched_cv_and_clamps_negative_cv`, `voice_amplifier_stereo_inlets_preserve_channels_with_unpatched_mono_in`, `control_mixer_sums_control_channels_and_applies_optional_limiter`, `voice_output_24bit_noise_shaped_dither_quantizes_shapes_noise_and_resets`, `channel_return_and_master_taps_are_stereo_lossy_and_audio_invariant`, `b5_per_instance_voice_taps_stream_distinct_voices_across_1x_2x_4x_zero_alloc`. `voice_output_limits_by_its_declared_law` compares the three limiting laws with expected values. |
| SOUND-INV-038 | `literal_frames_pin_half_sum_headroom_subnormals_and_channel_symmetry_without_heap`, `unpatched_input_writes_defined_silence`, `mono_audio_is_identical_under_whole_and_irregular_host_partitions`, `a_stereo_edge_without_the_explicit_fold_still_refuses`. |

## Unresolved questions

**The terminal limiter under the headroom policy (`SOUND-INV-037`).** The rule bypasses
it, and the lowerer applies it. Following the rule makes some projects louder, so the
owner decides whether the rule or the code changes.

**SOUND-INV-013's kernel scan is not exhaustive.** A `Kernel` cannot be
constructed outside `node::kernels`, and every descriptor is in `node.rs`, so every
registered pointer is one of that module's constants. The compiler does not settle
what those constants wrap: an in-module `Kernel(foreign)` is well-typed, and only
the source scan in `render_loop_purity` rejects it. A spelling that the scan does
not recognise would pass. Closing this needs a resolver-level check of the pointers
the registry holds.
