# SPEC: Sound Core Render Contract

| Field | Value |
|---|---|
| Status | Current |
| Phase | 1–10B |
| Created | 2026-08-19 |
| Last reviewed | 2026-12-10, ADR-0106 instrument oversampling |
| Based on | ADR-0001, ADR-0004, ADR-0005, ADR-0021, ADR-0032, ADR-0037, ADR-0040, ADR-0041, ADR-0043, ADR-0046, ADR-0047, ADR-0049, ADR-0050, ADR-0055, ADR-0065, ADR-0027, ADR-0006, ADR-0007, ADR-0080, ADR-0081, ADR-0104, ADR-0106 |
| Invariant prefix | `SOUND` |
| Supersedes | — |
| Superseded by | — |

Allowed status values are defined in [README.md](README.md). Only a `Current`
specification constrains implementation.

## Scope

This specification is the current executable contract for the experimental
Sound Core renderer, compiler, plan, runtime state, and internal arena through
Phase 7's Control- and Audio-domain scripts, including scheduling, polyphony and modulation,
and Phase 9's explicit terminal mono folding.

## Non-goals

Project lowering has its own specification. This specification does not yet define
Note-domain scripts, the live host, state-preserving reload, or the final
node catalog. Those follow in `ROADMAP.md` (`pertylizer@3363410e:plans/v2/ROADMAP.md`).

Sample-rate conversion outside the instrument voice-sum exit and layouts beyond mono and stereo remain out of scope.
ADR-0080 supplies the explicit terminal stereo-to-mono law in `SOUND-INV-038`.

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
| [ADR-0026](../decisions/ADR-0026-minimum-sample-map-and-zone-model.md) | A sample zone selects by key and velocity and carries root, fine tuning, region, loop, gain and a prepared sample held once per plan; a sampler starts on a declared trigger destination rather than as a second playable node; V1's playback law, forward modes only |
| [ADR-0027](../decisions/ADR-0027-observation-and-analyzer-ownership.md) | An observation tap is a compiler artifact a node kind declares, present in the plan whether or not it is read, and passive toward every downstream signal |
| [ADR-0032](../decisions/ADR-0032-sample-time-and-event-timestamps.md) | Engine time, plan position, epoch, and quantum-local offsets remain distinct |
| [ADR-0037](../decisions/ADR-0037-render-quantum-value.md) | `Q` is 64 frames, and ADR-0037 fixes it finally rather than provisionally |
| [ADR-0040](../decisions/ADR-0040-v2-owns-its-dsp.md) | V2 owns the DSP it renders; no kernel is shared with V1 and no kernel carries a two-engine policy (clause 1's V1 dependency allowance is withdrawn by ADR-0104) |
| [ADR-0041](../decisions/ADR-0041-interleaved-internal-channel-layout.md) | At base rate one signal is one interleaved arena region of `Q` frames of `c` channels, at a recorded offset and length |
| [ADR-0080](../decisions/ADR-0080-explicit-terminal-mono-fold.md) | Explicit terminal half-sum with wider intermediates; direct narrowing edges still refuse |
| [ADR-0043](../decisions/ADR-0043-event-deferral-and-late-clamp.md) | A late event is clamped forward without rewriting its stamp; its sample and control effects follow the clamped render position |
| [ADR-0046](../decisions/ADR-0046-destination-quantum-admission.md) | Capacity is admitted before rendering; the renderer never moves an event to make a quantum fit |
| [ADR-0047](../decisions/ADR-0047-note-identity-in-the-event-contract.md) | A note-on names an occurrence as well as its node; a release names the occurrence alone |
| [ADR-0048](../decisions/ADR-0048-note-obligations-across-plan-replacement.md) | Compatible plans retain actual table authority; reset retires the scoped old owner; rebuilding with outstanding obligations stays refused |
| [ADR-0049](../decisions/ADR-0049-tempo-ramp-law.md) | A tempo ramp interpolates the beat's length, not the tempo number, so the conversion stays inside the four operations |
| [ADR-0050](../decisions/ADR-0050-transport-activation.md) | A rendering stream moves to a new mapping through one activation value adopted whole at a quantum boundary |
| [ADR-0055](../decisions/ADR-0055-refuse-unimplemented-loop-playback.md) | A loop-bearing activation is refused at the runtime offer until sample-exact wrapping exists; the interval cannot become active-but-unenforced state |
| [ADR-0104](../decisions/ADR-0104-v2-catalogue-and-crate-independence.md) | Full V2 catalogue rewrite; ADR-0040 clause 1's V1 dependency allowance is withdrawn, and all twelve V1/non-V2 workspace crates plus `synth_v1_import` are excluded from V2 normal/build closures (`synth_core_v2`, `synth_script_v2`, `synth_engine_v2`, `synth_project_v2`) |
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
   inventing one. Since `P08-S001` and `P08-S002` six declared kinds carry
   `Stereo` on every port — the mix channel and the sum (`SOUND-INV-031`), the
   balance, the trim, the soft clipper and the hard clamp (`SOUND-INV-032`) —
   and since `P08-S003` the distortion and the delay (`SOUND-INV-033`) do too,
   as since `P08-S004` do the send and the post-fader send (`SOUND-INV-034`);
   `StereoToMono` reads Stereo and writes Mono (`SOUND-INV-038`); every other
   authored kind carries `Mono`. A layout beyond these two is
   the contract's general rule stated here and no code, until a consumer exists.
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
13. **SOUND-INV-013 — V2 owns its rendered DSP and isolates V1 crates.** Every
    kernel reachable from the render loop lives in this crate. Audio is not
    routed through a function whose behavior V1's corpus digests pin, and no
    kernel takes a parameter that selects between a V1 law and a V2 law. Under
    [ADR-0104](../decisions/ADR-0104-v2-catalogue-and-crate-independence.md),
    ADR-0040 clause 1's allowance to depend on `synth_dsp` or another V1 crate
    for a value, a table, or a non-kernel primitive is withdrawn immediately:
    no new normal or build dependency on any of the twelve V1/non-V2 workspace
    crates (`synth_core`, `synth_config`, `synth_dsp`, `synth_sequencer`,
    `synth_modules`, `synth_script`, `synth_sampler`, `synth_engine`,
    `synth_mcp`, `synth_osc`, `synth_osc_protocol`, `pertylizer`) may be added,
    and `synth_dsp` and `synth_modules` are forbidden immediately. Stage 0 of
    native-catalogue-completion.md (`pertylizer@3363410e:plans/v2/native-catalogue-completion.md`) moved
    V2 onto `synth_core_v2` and `synth_script_v2`, extracted V1 import into
    `synth_v1_import`, and removed `synth_core` and `synth_script` from all V2
    normal and build closures, so none of the twelve V1 crates or
    `synth_v1_import` may appear in normal or build dependencies. Each node kind
    justifies itself by executable checks of its own rather than by likeness to
    V1.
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
    reads a region narrower than its port (`P08-S001`); the widening is
    scheduled per voice instance where the stage is in the voice scope. The
    voice sum's seed copies a source already the output's layout **verbatim**
    and widens only a mono one, decided from the lengths the arena bound
    (`P08-S002`) — before that it read a stereo instance output as twice as many
    mono frames. External boundaries convert at the edge and never reinterpret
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
    for it — as this one was before ADR-0043.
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
    gives it an occurrence instead, and an earlier revision of this clause said
    "a note event" where it meant the on edge, which made the two invariants
    contradict each other. The schedule is still walked exactly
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

    **Pitch and velocity are fixed by SOUND-INV-021**, which
    [ADR-0025](../decisions/ADR-0025-tuning-representation-and-ownership.md) created on
    acceptance. Its **key and velocity** clauses are what gate a saved note's render, and they
    are implemented: a note-on carries both as validated magnitudes and a saved note renders.
    Its bend clause is built by `P06-S003` and its composition clause by `P06-S004`; neither
    gates this. ADR-0047 adds identity and discharges neither magnitude.

18. **SOUND-INV-018 — Transport activation.** Moving a rendering stream to a new
    plan mapping through an ordinary seek or tempo-map replacement happens through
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

    The **catch-up batch** below is part of this invariant and is built.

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
    of those is new. The master plan's sample-exact loop and seek requirement is not
    satisfied by this rule, and no gate may be read as closing it on this rule's
    strength.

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
    stamped compiled schedule with its cursor, the tempo map where one is replaced,
    and the locate catch-up batch. A candidate may also carry a requested loop
    interval, but ADR-0055 refuses it before adoption and active loop state is absent
    from both ordinary transport halves. The stream's arbiter is neither carried
    nor swapped — ADR-0046 clause 2 admits exactly one per stream, so an adopted
    schedule inherits the latched identity of the schedule it replaces. The identity
    table is not swapped either: both schedules mint from the one table, which is
    what makes an occurrence resolvable across an activation.

    **Failure leaves the stream exactly as it was, and refusal happens at the offer
    rather than at adoption.** Most checks run while the candidate is built: admission
    of the stream and of the loop, placement against the new anchor, and stamping.
    **Offering** the candidate can refuse for exactly six further reasons — a schedule
    paired with another stream's renderer, a stream that has already faulted, a stale
    epoch, unsupported loop playback, a superseded sequence, and an occupied exchange
    slot — and each leaves the state in force. **Five of the six increment the refusal
    counter; the pairing does not**, and the exception is the reason it is checked first: the counters belong to
    the stream that was offered to, so attributing this refusal to a renderer that is
    not this schedule's half would put a diagnostic on a stream nobody asked anything.
    The occupied slot is backpressure and not a fault, and it is occupied in two
    distinguishable ways: by a candidate not yet adopted, or by a retired value not yet
    collected. A diagnostic reports which. The faulted stream and the pairing were both
    found by the implementation and are listed here rather than left implicit: after a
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
    replaces — anchor, schedule, tempo map and catch-up batch — moves into the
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
    bound software owner, three obligations remain in ADR-0050 clause 8 as raised
    by ADR-0051, and belong
    to later slices: a non-compiled producer's release holds have no redemption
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
    Those two checks cover both orderings rather than relying on absence, which
    is what changed when live ingress
    arrived — a plan may declare a non-compiled producer, and since Phase 3 one can
    also mint and emit, so the earlier reason, that the compiled producer is the only
    minter, no longer holds on its own. The check is on the adopted **store**: a count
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

    **What is omitted is the note contract, not the gate write.** The suffix keeps a
    bare `SetParameter` of `ZERO` on the release's physical gate target, at the
    release's own position and carrying no note identity, so the authored gate
    timeline survives the locate intact.
    [ADR-0051](../decisions/ADR-0051-locate-catch-up-gate-exception.md) clause 5 owns
    this. Without it a gate raised by automation at or after the destination has
    nothing left in the stream that can lower it, and the seek leaves a note sounding
    that playing through would have ended. The write takes the release's place one for
    one, so the candidate never carries more events at a position than the admitted
    stream it came from and admission needs no change. A note slot whose gate has no
    prepared parameter row is refused when the activation is built, rather than
    silently losing its gate-down.

    **Freshness is a sequence, not a value comparison.** The off-thread half issues a
    strictly increasing activation sequence; a candidate names the sequence it
    supersedes and is adopted only when that equals the sequence in force. An anchor
    value cannot serve: a tempo map replaced so that it differs only after the current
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
    prepared target rather than only the automated ones.** For a target with a value
    established before the new plan position the batch carries the last such value;
    for a target with none it carries the value that target was **prepared** with.
    The second half is not a detail: a control value lives in node state across an
    activation, so seeking back to before a parameter's first automation point would
    otherwise leave the value that automation set — the stale value being the one the
    seek was supposed to leave behind. Covering every target also makes the batch's
    size exactly the plan's prepared-target count, which is the quantity admission
    checks. It is built with the rest of the candidate, charged to the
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
    is still the prepared-target count. Without it an admitted suffix is not a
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

    **The stream has two owners.** The off-thread half owns the tempo map, the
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
    of. Its reciprocal is then bounded by the two tempi the caller declared. What is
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

    **Every session and transport kind the master plan names has a position**,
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
    A position is not an event kind: what each of these *does* belongs to the slice
    that builds it.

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
    address — the sampler — receives both edges through the binding below.
    [ADR-0025](../decisions/ADR-0025-tuning-representation-and-ownership.md) selects the shape
    and this states what implementation must do.

    Under [ADR-0107](../decisions/ADR-0107-instrument-velocity-filter.md), a native instrument's multimode
    filters receive each voice's own note velocity at onset. Before the final cutoff limits, scale the
    resolved cutoff by 2^(−4 × instrument sensitivity × (1 − velocity)). A voice reset restores unity.

    **The key identity is a keyboard position in `0..=127`, validated rather than clamped.**
    `synth_core::MidiNote::new` replaces a value above 127 with 127, which is the silent
    substitution of out-of-domain input that this crate's boundary rule forbids, so the key
    entering a plan is built through a fallible constructor of this crate's own.

    **The key is not a frequency, and no node converts one to the other.** The renderer resolves
    a key through a **prepared tuning**: immutable, derived off the audio thread from the
    authored `TuningDefinition` Phase 10A owns, and **referenced** by each pitch-producing node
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
    holds two playable nodes** (`P08-S002`). An island is the nodes of one execution scope
    connected to one another by the plan's cables and modulation edges; an edge whose ends are
    in two scopes joins nothing, so a global modulator read by two voices leaves them two
    islands. The motivating case is the voice scope: `ExecutionScope::Voice` names a kind and
    not an instance, and a whole project lowers every instrument's voice chain into it — two
    instruments never share a cable inside the scope, so each is its own island, and a note
    for one moves nothing of the other's. Before this the binding reached the whole scope and
    a second instrument was refused there. The refusal is stated over **every** scope's
    islands because the reason is — the binding merges within an island, so two playable
    nodes cabled together would each move the other's velocity, and where the island has an
    oscillator they would contend for one pitch; the ambiguous plan is refused rather than
    resolved by declaration order. The two per-island report figures — the widest note
    expansion and the tuning references — are computed over the same islands, in one pass.

    **A scope with a pitch destination states its own tuning, and one with none is refused.**
    No default is substituted at admission: choosing a scale is the authored model's decision
    and Phase 10A's, and a key with nothing to resolve against has no frequency. That is what
    makes "one prepared value per distinct tuning" a property of the plan rather than of a
    fallback — a plan states a tuning per scope, and admission deduplicates by comparing the
    prepared tables, so two scopes naming one scale share one. The comparison is over the
    tables and not over their digests: a digest is a 64-bit hash, and two scales colliding on
    one would make the second scope resolve every key through the first. Under ADR-0104
    Stage 7, `ScopeTuning` also carries an optional scope-level pitch glide duration (default
    `Seconds::ZERO`, set via `GraphIrBuilder::tuning_with_glide`). All 15 pitched voice
    generators apply per-sample log2-frequency one-pole portamento (`PreparedPitchGlide` /
    `PitchGlideState`, decaying `remaining_log2 *= exp(-1 / (tau * fs))` prepared off-thread so
    long glides settle cleanly to exact `target_hz` at `|remaining_log2| < 1e-11`): the 7
    oscillator kinds use positive per-oscillator `glide_time` when non-zero and otherwise
    inherit `ScopeTuning::glide`, while the other 8 pitched voice nodes inherit
    `ScopeTuning::glide`. The first positive pitched note after construction,
    `ControlIndex::RESET`, or a non-positive (`<= 0 Hz`) pitch snaps immediately; subsequent
    positive pitch changes on the same voice glide per sample on every frame (including while
    idle) inside the quantum for exact partition invariance (`SOUND-INV-001`), while zero
    effective glide takes a bit-identical snap fast path.

    **A prepared tuning is total over the key range**, so a node always has an answer and the
    audio thread never meets a key it cannot resolve. Totality is **structural**: the prepared
    table has an entry for every key in `0..=127`.

    Preparation additionally refuses any entry that is not a **usable** frequency — non-finite,
    zero or negative — because those reach a phase accumulator and are unrecoverable there.
    What preparation **cannot** establish is that every entry was *authored*: an authored
    definition may map only some keys, and the table type this crate consumes carries no record
    of which, extrapolating an entry for the rest. Completing a partial definition therefore
    belongs to the authored model and to Phase 10A, and this invariant does not claim otherwise.
    The gap is asserted by a named test rather than left implicit.

    **The velocity is one validated normalized magnitude on the on edge.** One magnitude, not
    two: V1 consumes a single saved velocity at both its envelope and its voice output, and two
    consumers of one fact do not need two fields. It is not `synth_core::Velocity`, whose
    constructor clamps. How the two consumers each scale it is the composition clause below.

    **It must be audible, and a plan where it is not is refused.** The Phase 4 gate states that
    a fixed-velocity render cannot satisfy it, so a typed velocity that reaches nothing would
    satisfy the letter of this invariant and none of its purpose. The minimum is therefore
    stated here rather than deferred: the played node's scope must declare at least one velocity
    destination that scales the rendered amplitude, and two renders of one plan at different
    velocities must differ in peak amplitude. A plan whose scope declares none is refused at
    admission. **How V1's two sensitivities compose** — the envelope's and the voice output's —
    is Phase 6's law and is not this; what this fixes is that velocity does something.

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

    **The bend clause is built by `P06-S003`.** `Cents` is the quantity, `CompiledPayload::Bend`
    and `EventPayload::Bend` the events, `SlotState::express` the layer, `ModulationLaw::combine`
    the composition of the two layers, and the live boundary's `offer_bend` the second site.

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

    **Velocity composition: a voice has two velocity destinations, each with its own
    sensitivity, and the formulas are V1's bit for bit.**
    [ADR-0059](../decisions/ADR-0059-velocity-composition.md) decides it. The one payload
    velocity `v` reaches every velocity destination in the note's scope, as the binding above
    already says; what each destination *does* with it is that kind's declared law, and there
    are two:

    - The **envelope** scales the level it emits by `1 − s × (1 − v)`, where `s` is its own
      authored `velocity_sensitivity`, a quantum-rate control the kernel reads per frame
      beside the velocity it holds. At `s = 1` the scale is `v`; at `s = 0` the velocity is
      ignored. This is V1's `vel_sens`.
    - A **velocity scaler** is a voice-scope kind — audio in, audio out, in place — that
      scales its input by `(1 − s) + s × v` from its own velocity destination and its authored
      `sensitivity`. At `s = 1` the scale is `v`; at `s = 0` it is unity. This is V1's
      instrument-level `velocity_amp_sensitivity`, applied at voice output.

    A plan authored with both renders a note at the **product** of the two factors, so at V1's
    defaults — both sensitivities one — the level is `v²`, which is V1's. A plan authored
    without a scaler has one destination, the envelope's, as before ADR-0059, and its existing
    renders are unchanged: the evidence digests reproduce. Each factor is computed by its own
    kernel from its own sensitivity and nowhere else; a kernel composes nothing across the
    two, and the product is what the signal path produces by passing through both. Neither
    sensitivity is a per-note magnitude: both are authored bases in the IR, and Phase 7 is
    what may modulate them. `velocity_filter_sensitivity` is V1's own dead field, read by no
    V1 DSP, and has no destination here. The lowerer places a scaler between a voice's
    terminating node and the output, carrying the instrument's sensitivity, which is what
    lets `LOWER-INV-003` drop its velocity clause.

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

    **Built by `P05-S008`.** The `Monitor` kind is the one declaration that carries a tap —
    a pass-through with one `TapSpec` on its output — and the compiled plan's tap table is
    derived from its nodes' declarations, addressed stably by node and port, admitted at
    compilation against `max_observation_taps` by the same count, and present whether or not
    anything subscribes; the authored `PlanDeclarations::taps` list is gone. ADR-0005
    clause 6's reader is real: a tapped region is live to the end of the quantum. The
    subscription over the tap is `HOST-INV-023`'s and waits for its consumer.

    Lowering puts a monitor behind every output of the Mod Grids that run in the plan. If the plan is then refused, it
    is lowered once more without any of them, so that observation never refuses a project.
    The outcome depends on the project and the host, never on a subscriber.

23. **SOUND-INV-023 — One modulation law per parameter, composed in the slot.**
    [ADR-0007](../decisions/ADR-0007-parameter-modulation-laws.md) decides the set and this
    states what implementation must do. A declaration names exactly one law for each
    addressable parameter, from the closed set the record lists with its arithmetic —
    normalized, bipolar, semitone, decibel and physical additive; multiplicative gain;
    thresholded boolean where explicitly supported; not-modulatable. The parameter slot
    composes the layers in the master plan's order — the stored base; an automation override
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

    **Built by `P05-S007a`** for every layer that has a writer: the base, the override and
    the modulation sum, composed in `render::slot`, with the catalog presenting the law
    beside the unit. The modulation sum's producer is `SOUND-INV-027`'s pre-pass since
    `P07-S001`. No declared parameter is not-modulatable; the compiler builds its refusal
    by giving it no slot, but no declaration exercises that branch.

    **`P07-S004` declares controller and per-note sources.** A controller source's `value`
    declares the replacement layer explicitly, in discovery and the compiled target.
    `ControllerKind` identifies mod wheel, channel aftertouch, bipolar pitch bend, or a typed
    MIDI CC number in `0..=127`. The first, second and fourth have the normalized-additive
    law and domain `[0, 1]`; pitch bend has the bipolar-additive law and domain `[-1, 1]`.
    All start at zero. `resolve_controller` resolves only such a declaration to a sealed
    `ControllerSlot`; a `ControllerChange` validates its optional value against that source.
    `Some` masks the stored base and automation override; `None` reveals the latest override,
    or the base if none exists. Modulation stays in force. The source emits the slot's one
    resolved value as control-domain output, and an edge supplies its depth in the destination
    law's units. No controller routing or MIDI adapter is inferred from the source's name;
    Phase 9 binds adapter input to these prepared addresses.

    `NoteSource` declares velocity, note number (`key / 127`, as V1's macro), polyphonic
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
    `ControllerRestore` event. Catch-up therefore still costs one event per addressable
    parameter; clearing a controller after a seek reveals the pre-seek automation value.
    New source parameters use `Smoothing::None`; no amplitude smoothing policy changes.

    **`P07-S002a` declared V1's instrument automation targets as controls.** The low-pass
    filter's corner (hertz, the semitone law) and quality (its own unit, the physical-additive
    law), and the envelope's attack, decay and release (seconds, the physical-additive law)
    and sustain (the normalized law), are quantum-rate parameters with slots, so a lane, a
    modulation
    edge or a caller's write reaches each through the one pipeline. A kernel reads the
    resolved value per frame and composes nothing: the filter re-derives its coefficients
    where the corner or quality moves, by the arithmetic preparation admits the authored
    pair with, and **holds** the coefficients in force where the pair has no usable filter —
    a corner not above zero or at or above Nyquist, a quality not above zero, or
    coefficients preparation would refuse; the envelope converts a duration to frames where
    its segment starts, by preparation's rounding, saturating a duration no counter holds,
    and the slot holds a duration at or above zero. An unmodulated plan therefore reads the
    prepared coefficients throughout and converts each authored duration to exactly the frames
    preparation counted, and the evidence digests reproduce.

    **`P07-S002b` lowered V1's instrument automation onto those controls as the override
    layer.** A placed pattern's lane on one of the six is, in the lowerer, every value V1's
    sequencer would emit for it — read through V1's own `value_at` at V1's own pattern tick,
    thinned by V1's own dedup threshold, denormalized through the module's own descriptor,
    landing on the first module of its type in `ModuleId` order as `apply_normalized_override`
    lands it — each as one `SetParameter` override write at the emission's plan position, in
    the control's unit. The renderer composes each through the slot under clause 2 and a
    quantum-rate control reads it at the boundary that follows, which is the per-quantum
    granularity this phase states. The writes count toward the compiled event share through
    the same peak as the note edges. V1 clears its transient overrides when the transport
    stops, and its offline renderers stop it at the song's end before a tail, so one further
    write per touched slot restores the prepared base there. Two lanes writing one target at
    one sample are refused at lowering by name, the master plan's multiple-writer rule in its
    strict form while ADR-0012 stays `Proposed` — read twice, since disjoint ticks are not
    disjoint samples: two lanes on one target whose active tick ranges intersect, and two
    lanes whose emissions round to one frame at a low rate and a high tempo. A lane on a
    module the patch lacks is V1's no-op and lowers to nothing, and conflicts over nothing;
    `Volume` and `Pan`, track, module-addressed and master-volume lanes are refused by name for
    their owners. The walk is V1's per-tick evaluation, bounded in ticks rather than in
    frames because a tempo is any finite positive number, and refused by name past the
    bound. No amplitude is addressed, so `P05-R001` is not inherited.

24. **SOUND-INV-024 — A parameter ramp is a linear segment in the slot.**
    [ADR-0006](../decisions/ADR-0006-parameter-ramp-representation.md) decides the shape and
    this states what implementation must do. A slot's runtime value is its current value, its
    target and the frames remaining. **The slot advances before the kernel reads**: on frame
    `k` of a segment of `N` frames the kernel reads `current + (target − current) × (k + 1) /
    N`, so the segment's last frame reads exactly the target — V1's own filter convention —
    and every later frame holds it; a segment with no frames remaining is a step read on its
    first frame. Its endpoints
    are `SOUND-INV-023`'s resolved values, and the segment composes nothing. A new write
    retargets from the **current** value — never from the previous target — over the
    duration the declaration's smoothing policy states for that parameter, and that policy is
    `None` for a gate and for every `ControlRate::Sample` destination, whose timing
    `SOUND-INV-016` owns. The representation is one whether automation, modulation or a
    caller retargeted it. A kernel reads one value per sample and never advances a segment;
    advancing is the slot's, in the loop, so the purity scan sees it once. **An activation
    never ramps**: ordinary `SOUND-INV-018` activation catch-up seeds the slot with
    current equal to target and no frames remaining, so the first frame the new mapping governs reads the restored value
    in force, as that invariant requires.

    **Built by `P05-S007b`.** The segment lives in `render::slot` beside the layers, is
    advanced once per quantum before the schedule walk into a per-slot control buffer, and
    a kernel reads its quantum-rate control from that buffer per frame — node state no
    longer carries one. Through Phase 8 every declared policy remained `Smoothing::None`
    (`None` on the oscillator amplitude is V1 parity; `P08-S001` chose `None` on mix
    channel fader). ADR-0104 Stage 5 closed `P05-R001` by declaring `Smoothing::Quantum`
    (`64` frames) on `VoiceAmplifier`'s `VOICE_AMPLIFIER_LEVEL`, qualified by
    `tests/output_stages.rs::p05_r001_voice_amplifier_level_quantum_smoothing_passes_predeclared_falsifier`
    and the same-node in-crate A/B control
    `parameter_slot::p05_r001_same_voice_amplifier_node_ab_measurement`.

25. **SOUND-INV-025 — A voice scope is one prepared shape and `N` instances of state.**
    The compiler instantiates the plan's voice scope once per **identity index** of the
    producers that play it — the sum of their `simultaneous_notes`, and one where no producer
    is declared — so every index SOUND-INV-017 can mint names a voice instance and a note-on
    that finds no free index is refused and counted there rather than stealing (`P06-S002`
    owns stealing, after its decision). **Prepared data is shared and cloned for no
    instance**: every instance of a voice-scope node is a scheduled step over the **one**
    prepared record, with its own node state, its own row of every writable control and its
    own output buffer. A node outside the scope is scheduled once. **Routing is by the
    identity index**: a note's gate and magnitudes land on the row of the instance its
    identity names, and on the one row of a control whose node has one instance — an
    instrument-scope envelope played beside a voice-scope one shares its row across the
    notes, as it did before. **A parameter write addresses the control, not an instance**: a
    `SetParameter` — a caller's, an automation lane's, a catch-up's — fans out over the
    control's rows, so opening a voice-scope gate by parameter opens every instance and a
    plan's addressable-parameter count is unchanged by `N`. **The voice sum is inserted
    work**: wherever a voice-scope output feeds a node outside the scope, and only there, the
    compiler copies instance 0's buffer into a sum region and accumulates each later instance
    into it in instance order, and the consumer reads the sum; a consumer inside the scope
    reads the same instance's buffer. **The output is scheduled once and is never a
    voice-scope node**: an `Output` declared in the voice scope is refused at validation,
    because lowered there it would read one instance and drop the rest without a word. **A
    release names the newest open note on its node with its key**: `CompiledPayload::NoteOff`
    carries the key so that two notes overlapping on one node resolve their releases to the
    notes that opened them; preparation pairs a release with the most recent unreleased
    note-on of that key on that node, and every walk that decides which side of a boundary a
    release's note-on lies on — an activation's history against its suffix, a loop's outside
    against its inside — keeps its depths by node **and key** under the same rule. **The
    report charges what preparation holds**: node state, parameter slots, ramp buffers, taps
    and the timed-control scratch scale with `N` — the scratch on the wider of a note-on's
    expansion and a write fanned out over the rows of the widest `ControlRate::Sample` group,
    which is `N` where the voice scope declares such a control and one where it does not —
    the arena's preflight bound counts every instance's region, and the prepared row does
    not; `max_active_voices` is admitted against the **derived** `N`, and a plan with no voice
    scope requests none. A tap row names its own instance's step.
    A plan with one identity index compiles to today's schedule exactly, which is what keeps
    every existing render bit-identical.

    **Instrument-local physical expansion for grouped plans.** When a validated plan declares
    `voice_groups` and `voice_group_grants`, each `ExecutionScope::InstrumentVoice(instrument)`
    is instantiated **once per admitted identity index granted to that instrument** (and once
    when a declared group carries zero grants), rather than once per global identity index
    across all instruments. The global logical identity pool `0..identity_indices()` remains
    partitioned by `GroupPolicy` and maps in `O(1)` (`voice_identity_map`) from each global
    logical identity index to `(group, local_instance)`. Every per-instance resource —
    scheduled node steps, voice-sum steps, parameter rows, ramp buffers, observation taps,
    delayed modulation captures, timed-control scratch, arena regions, and `CompileReport`
    figures — charges and allocates each instrument's own admitted instance count (`O(Σ V_i)`),
    while `max_active_voices` continues to admit against the total logical identity pool
    `Σ V_i` and `voices_per_instrument` admits each group's declared maximum. A `SetParameter`
    fans out over its control's `V_i` rows; note gates, magnitudes, bends, releases, steal
    fades, and steal resets map each global logical identity to its owning group's local
    instance and ignore foreign identities; deterministic per-instance seeding (noise and
    script voices) and pre-pass reset/assignment marks continue to key on each physical
    instance's mapped global logical identity while script parameter-layer reads index the
    local instance offset. Ungrouped plans (empty `voice_groups` / `voice_group_grants`)
    continue to compile to the dense global-identity schedule unchanged.
    *Falsifier:* any grouped plan whose ungranted instrument voices produce silent zero
    renders bit-identical PCM under instrument-local expansion and dense global expansion,
    while doubling identical instruments scales voice-scoped scheduled steps linearly (`~2×`)
    rather than quadratically (`~4×`).

    **A full producer steals under the plan's declared policy, or refuses**
    ([ADR-0058](../decisions/ADR-0058-voice-allocation-and-stealing.md)). `PlanDeclarations`
    carries one `StealingPolicy` — `None`, the default and the refusal above; `Oldest`; or
    `SameNote` — consulted **only** when every admitted index of the producer is held: a free
    index is taken as SOUND-INV-017 states, and a releasing voice's index is free. Under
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
    against the compiled share at preparation, which refuses a schedule whose steals overrun
    it. A plan whose voice scope declares `None` compiles to the schedule it had, bit for bit.

    **The live boundary steals the same way, and the renderer sees one shape.** A live note-on
    that finds every admitted index held takes a voice under the plan's policy at the offer,
    off the audio thread: the minter carries each live index's node, key and mint order and
    names the victim. If releasing that victim would retire its index at the generation
    ceiling, the offer drops the new note with an identity-shortage count before changing
    the victim, its release hold or its pending state. The victim's own release remains
    deliverable and performs the retirement. The queue drains head-first and requires
    non-decreasing stamps, so the start `fade` frames on cannot be queued ahead of offers
    that follow: the fade is queued at the offer and the start waits outside the queue,
    one slot per identity index, until the drain's window reaches it, when it is
    published as the same reset and note-on the compiled path stamps; a release offered
    while the start is pending waits with it, displaced by the
    same `fade`. The taken note's own later release is counted at the boundary as
    `released_after_steal`, never queued and never an orphan. **A committed voice is not
    taken**, on either path: a voice whose deferred start has not yet happened, or whose
    displaced release is still to land, is ineligible, and a note-on that finds every voice so
    committed is an over-emission — refused at preparation on the compiled path, dropped with
    the identity named at the boundary — never a second note folded onto one instance.
    **Per-note expression follows the occurrence** (`P06-S003`): a bend is the occurrence's
    own layer on its instance's pitch rows, a new occurrence starts with that layer at identity
    whether it took the voice or found it free, a released note keeps its bend through its
    tail, and expression addressed to a note a steal ended is dropped and counted with that
    note's release. A
    note that took a voice keeps its index in the minter until its displaced release lands,
    not until its release is placed, so nothing mints onto a voice whose deferred start is
    still to come. At the boundary a taken voice becomes takeable once the drain has published
    its start, one drain after the fade; the compiled path knows the same fact from the list.
    **A hold goes with the voice**:
    where every hold is outstanding when the note-on arrives — a producer declares no more
    holds than notes, so a full producer holds every reservation — the taken note's hold
    passes to the note that takes it, because the release it reserved room for will not be
    queued; where a hold is free the new note takes its own and the taken note's is
    discharged when its release arrives. What waits outside the queue is charged against the
    queue's room as the entries it will publish.

    **Built by `P06-S001`, `P06-S002` and `P06-S002b`.** Instances are `Lowering::schedule`
    over one `PreparedSlot`, the voice sum is the `copy` and `accumulate` kernels, rows are
    `ParameterTarget::instances`, routing is `voice_row` in `render/hot.rs`, the catch-up is
    one row per address; stealing is `schedule::OpenNotes` and `stamp_all`, the fade is the
    sum kernels' `Fade`, the reset is each stateful kernel's `RESET` arm, and the instance
    groups are the plan's `instance_groups` and `sum_groups`; at the live boundary it is
    `IdentityTable::victim` and `PerformanceIngress::steal`, with the deferred start in the
    store's `pending` slots and `publish_pending` in the drain. The conformance row lists the
    falsifiers.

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

    **Phase 10A explicit policy extension.** ADR-0026's FirstMatch amendment
    permits bounded note-context selection on the same prepared map/player shape
    only under explicit host opt-in and a playable allocator-backed voice island.
    Miss and compiled-only transport cut stop the old player; live rows retain
    their context. NoteContext trigger rows accept scalar zero only. The full
    integration remains under qualification as recorded in the
    integration work (`pertylizer@3363410e:plans/v2/phase-10a-sampler-runtime-integration.md`).
    The legacy policy continues the Phase 6 rule below.

    **Phase 6 plays the one-zone subset and refuses the rest by name.** A map of two or more
    zones is refused at admission as `MapBeyondOneZone`, never played from its first; Phase 10B
    supports forward and reverse traversal. Under ADR-0104 Stage 10, PingPong plays a
    forward intro then reflects between the first and last included loop frames. Each
    endpoint is visited once per traversal. A one-frame loop holds its sole frame.
    OneShot and Sustain use the forward crop in this direction;
    a sample recorded at a rate other than the stream's is refused as `SampleRateMismatch`,
    never played at the stream's rate — V1's speed formula never read a source rate either,
    so the mismatch would play mis-pitched on both engines, and a rate ratio or a resampler
    is a decision with no consumer yet; and `Loop` over a zone declaring no loop is refused
    as `LoopWithoutRegion`, never played as `Sustain`.
    Forward loop advance performs at most one span subtraction, then, if still at
    or beyond the exclusive end, one floating-point remainder of distance from loop
    start plus loop start. If this addition rounds to the end, it becomes loop start.
    This preserves no-wrap/single-wrap rounding and explicitly replaces V1's
    unbounded multiple-subtraction rounding for larger jumps (ADR-0026 clause 7).
    The types admit `N` zones and three directions so that the multi-zone slice extends the
    selection and changes no type. A note whose key or velocity falls outside the one zone's
    ranges plays nothing on the sampler and is counted, not refused.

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
    that row. The persisted asset behind a prepared sample is Phase 10A's and 10D's; the
    prepared key it must meet is source digest plus preparation profile.

    **The ordinary sampler is a voice-scope source that starts on a trigger and is never
    a note's address.** It declares three sample-positioned destinations — trigger, pitch and
    velocity — and no `note_control`, so a scope holding a sampler and an envelope still
    holds one playable node and `SOUND-INV-021`'s refusal of two is untouched; a note
    naming the sampler itself resolves to no note slot. Its level and its velocity
    sensitivity are authored quantum-rate controls read per frame. One player state per
    voice instance — a position, an effective pitch, a derived rate, a velocity, a phase,
    a fade count and the trigger's held state — is sized at preparation. An on edge
    restarts position and fade while preserving effective pitch; RESET also clears
    pitch/rate. The current zone derives rate from the retained effective pitch, never
    from the previous zone's rounded rate. Nothing is allocated on a
    note, and the kernel is in the real-time region the purity scan covers.

    **Phase 10B direct note address.** `IrNodeKind::NoteSampler` shares the ordinary
    sampler's controls, preparation and kernel, but its own trigger is its
    `note_control`. It is the sole playable node in its connected voice island;
    two playable nodes still refuse. The address receives its context-qualified
    trigger magnitude exactly once, without a second scalar gate. A selection
    miss resets the player and cannot be restarted by scalar gate delivery.
    Counting and writing use that same route on release and compiled transport
    cuts, including ordinary singleton sampler companions in that island; live
    rows retain their own context. This extends addressing, without
    qualifying instrument voice-group execution or removing its admission fence.

    **The rate law is V1's, through the tuning.** The rate is the frequency the scope's
    prepared tuning resolves for the note's key, over the frequency the same tuning resolves
    for the zone's root, times `2^(fine_cents / 1200)`: the pitch destination carries the
    first, admission writes the second into the prepared record where the scope is known,
    and the kernel divides two numbers and converts no key. Under twelve-tone equal
    temperament the table's values are V1's `Hertz::from_midi` bit for bit, so the ratio is
    V1's `played / root` exactly.

    **Playback follows V1 inside the bounded policy.** Two-tap linear interpolation with the second tap wrapped into the
    loop's start at the loop's end and clamped at the region's end; a stereo sample summed to
    mono as `(left + right) × 0.5` after each channel's read; the zone's gain and the level
    per frame; the velocity under `(1 − s) + s × v` with the sampler's own sensitivity
    (ADR-0059's rule, a third destination); a start offset seeking to
    `start + (end − start) × offset` when the offset is above V1's `0.001` threshold.
    `OneShot` plays the region out and ignores the off edge; `Sustain` plays once and fades
    linearly over V1's 512 frames from the off edge; `Loop` repeats the loop while the read
    continues, the fade included, as V1's player keeps looping through its release. A
    reset (ADR-0058) silences the sampler; a slot the plan does not resolve renders silence.

    **Phase 10B direction and crop bounds.** Reverse starts at the last crop
    frame below or at the offset threshold; above it both directions use the
    same normalized crop position. Direction negates the signed effective rate;
    zero rate holds position. No read may leave the half-open crop. An initial
    out-of-crop position ends finite playback, or normalizes into the half-open
    loop before reading. Reverse lower crossings wrap by distance from loop
    start modulo the full span, with a rounded exclusive end becoming loop start.
    Forward upper crossings retain the bounded law above. This deliberately
    replaces V1's reverse wrap period and reverse crop-end reads. Native reads
    an initial in-crop head or tail before advancing, including holding it at zero
    rate, where V1 can normalize before its first read; conversion reports
    expose applicable differences without rewriting the authored fields.
    Direction changes cannot silently carry old player state across plans.
    [ADR-0026's amendment](../decisions/ADR-0026-minimum-sample-map-and-zone-model.md#phase-10b-direct-note-sampler-and-reverse-playback-amendment)
    states the bounds and acceptance falsifiers.

    **Built by `P06-S005`.** The types are `sample.rs`; the kind is `node::SAMPLER` and
    `prepare_sampler`, prepared against a `PrepareContext` that carries the plan's resolved
    sample slots; the table is `CompiledPlan::prepared_samples` and `SampleSlot`; the
    trigger is `NoteMagnitude::Trigger`, written on the on edge with the magnitudes and on
    the off edge through `DueEvent::note_of`; the kernel is `kernels::sampler`. The
    conformance row lists the falsifiers.

27. **SOUND-INV-027 — A modulation edge feeds a parameter's modulation layer from a
    control-domain output, composed ahead of the quantum's positioned writes.**
    [ADR-0007](../decisions/ADR-0007-parameter-modulation-laws.md) decides the law the sum
    composes under and this states what implementation must do; it is `SOUND-INV-023`'s
    modulation layer given its producer.

    **The edge.** A plan states a modulation as a source node and output port, a target node
    and parameter, and a depth in the target law's units, so a depth cannot be read in a unit
    it was not stated in. Validation refuses, each by name: a source port the node does not
    declare as an output; a source port that does not carry a control signal; a source whose
    kind or upstream cable dependency needs an audio input or a sample-positioned control,
    since it cannot run ahead of the quantum's positioned writes; a parameter the target does
    not declare; a target whose
    law admits no write but the base; a depth in a unit other than the law's; a source in a
    scope inside its target's, since an outer value broadcasts inward and an inner value
    reaches outward only through a reduction, and none exists; a voice-scope source that a
    cable also carries outside its scope, since the sum that reader needs would sit in the
    pre-pass beyond a steal's fade; and a cycle through modulation edges, which the schedule
    honours as dependencies exactly as it honours cables. A
    modulation edge counts toward `max_edges` and toward its port's fan-out, and each edge into
    a voice-scope parameter is admitted as one Mod Matrix slot per voice against the profile's
    `mod_matrix_slots_per_voice`, which moves that row into the refusal set.

    **The pre-pass.** Each quantum, after the boundary's quantum-rate writes are applied and
    before its sample-positioned writes are placed, the renderer runs the plan's leading
    operations: the modulation sources' steps in dependency order, and one composition step
    per edge and target row. A composition reads the source's **first frame** of the quantum,
    gathers `depth × value` into the row under its law — a sum under the additive laws, a
    product from the identity under the multiplicative one — and on the row's last edge
    composes the gathered sum as the modulation layer; a sum equal to the one in force
    retargets nothing, so a constant modulator under a smoothing policy completes its
    segment. A row a modulation lands on advances its segment then, once, rather than ahead of
    the pre-pass. A quantum-rate target reads the result per frame from its buffer as before.
    A sample-positioned target receives its composed value as one control at the quantum's
    first frame, ahead of the quantum's own writes, so a positioned write later in the quantum
    composes with the same sum and lands after it; the timed-control scratch is charged one
    control per such row per quantum. A source in the voice scope is one instance per voice
    and each instance's rows read their own; a source outside the scope is read by every
    instance. A steal's reset (ADR-0058 clause 4) reaches a source's instance in the pre-pass
    at the frame the steal names, so the taken voice's modulator restarts with its voice.
    A voice LFO lowered with `restart_on_assignment` also starts its authored
    cycle on the sample that starts an occurrence on its voice index. An
    instrument-scoped LFO opting in requires its declared voice group. This
    includes the first assignment, released-index reuse and a deferred start
    after a steal fade. Other sounding voice indices keep their phases. Legacy
    V1 lowering (`pertylizer/src/lowering/modulation.rs`) lowers voice-scope
    LFOs with `restart_on_assignment = true` to reproduce V1's idle-voice
    start (V1 resets a voice when its release finishes or its steal fade
    completes; an early released-index reuse follows the native allocation
    rule, and under `SameNote` a same-key retrigger starts a new occurrence
    where V1 keeps phase on same-key reuse and mono retrigger). The native
    development host qualifies polyphonic idle reuse and, for exclusively owned
    instruments, oldest-voice fades; under ADR-0104 Stage 6 and Stage 8
    (maintainer decisions 2026-12-09), it lowers `lfo.retrigger` onto both
    `restart_on_assignment` and the external `retrigger` gate input (`PortId(0)`),
    and supports direct LFO cables (`retrigger`, `rate_cv` on `PortId(1)`, and
    `out` on `PortId(0)`).
    A global Mod Grid LFO has no voice assignment and keeps its clock, also through
    an edit during arrangement playback (ADR-0111).

    **Stage 8 extensions (`ModulationTiming::PreviousQuantum`, parameter-layer
    sources, `AuxEnvelope`, and fan-in sums).** A modulation edge carries
    `IrModulationSource`: either `Signal { node, port, timing }`
    (`ModulationTiming::CurrentQuantum` for 0Q pre-pass sources, or
    `ModulationTiming::PreviousQuantum` for 1Q = 64-frame delayed sources
    evaluated in the main walk and captured via `PlanOp::CaptureModulation` at
    frame 63, zeroed per voice on `EventPayload::Reset`), or `Parameter { node,
    parameter, read }` reading `ParameterRead::{Base, Automated, PreviousResolved}`
    from the source parameter's layer state (allowing self-modulation without
    cycles). `IrNodeKind::AuxEnvelope` provides secondary voice envelopes driven
    by `NoteMagnitude::Trigger` and `Velocity` without adding a second
    `NoteTarget`; when a native voice patch contains multiple active envelopes,
    the lowest-`NodeId` active `Envelope` wired to an active `Amplifier.cv`
    input becomes the primary voice-lifetime `Envelope` (falling back to the
    lowest-`NodeId` active `Envelope` if none drives `Amplifier.cv`), and all
    remaining active envelopes lower as `AuxEnvelope`. `IrNodeKind::MonoSum` and
    `IrNodeKind::ControlSum` provide stateless mono audio and control fan-in
    summing (`FanIn::Summed`) in any scope. `VoiceAmplifier` exposes
    `VOICE_AMPLIFIER_PAN` (`BipolarAdditive`) and `Oscillator` exposes
    `OSCILLATOR_LEVEL` (`ParameterUnit::LinearGain`,
    `PhysicalLinearAdditive`).

    **The LFO is the first source.** A control-domain output (`out`) plus optional
    control-domain inputs (`retrigger` on `PortId(0)`, rising-edge reset when
    `retrigger_enabled` is true, and `rate_cv` on `PortId(1)`, scaling rate by
    `2^(clamp(cv, -1, 1) * 2)` with a bit-identical fast path when unpatched); a rate in hertz
    under the semitone law (zero holds stationary at `phase_offset`) and a depth under the
    normalized law, both quantum-rate controls, so an LFO is itself a target; V1's sine,
    triangle, sawtooth and square shapes, bipolar or folded to `[0, 1]`, from an authored
    phase offset applied where the shape is read so that a reset restarts the authored cycle.
    Under ADR-0104 Stage 6, `SampleAndHold` and `SmoothRandom` (C1 cosine interpolation
    between per-cycle targets in both forward and reverse phase motion) are enabled when an
    explicit `seed: Some(LfoSeed)` is supplied in the IR (derived from stable node identity
    via `LfoSeed::from_identity` in native V2, decorrelated per voice instance in
    `initialize_noise_instance`, and restored on `ControlIndex::RESET`); omitting `seed`
    still fails closed at validation with `SeedlessRandomWaveform` (`P06-R001`) and renders
    silence in the kernel. Optional `tempo_sync: Option<LfoTempoSync>` (`Bpm` +
    `BeatDivision`) derives `(tempo / 60) / division` Hz (refusing unrepresentable sync
    rates at preparation via `PreparationFault::LfoSyncRateUnrepresentable`): when
    `restart_on_assignment` is `false`, deterministic shapes lock phase strictly to the
    active `QuantumTimeline` while playing and advance smoothly on transition to held, while
    random shapes remain history-based per ADR-0008 clause 4 (seeks/loops draw fresh values
    on cycle-floor changes and held-to-playing resume re-anchors `last_sync_cycle`); when
    `restart_on_assignment` is `true`, voice assignment restarts from `phase = 0` at the
    synced rate.

    **Built by `P07-S001`.** `ir::IrModulation`, `ModulationDepth` and `ModulationUnit`;
    `plan::ModulationStep` under `PlanOp::Modulate` and `CompiledPlan::prepass_ops`; the
    renderer's `render_prepass`; `slot::SlotState::accumulate` and `compose_pending`;
    `node::LFO` and `kernels::lfo`. `P07-S005` adds Control scripts and pulls their
    transitive control-signal dependencies into the same pre-pass. Not built, and refused
    by name: a source with an audio input or a sample-positioned control — the envelope, owed
    to the slice that lowers V1's
    envelope matrix source, which needs the collection split — and a reduction for an
    inner-to-outer edge.

28. **SOUND-INV-028 — A prepared YAMS Control node evaluates once per quantum through
    the ordinary graph schedule.** `P07-S005` compiles the existing language off-thread.
    The immutable interface carries stable local parameter IDs, explicit source bindings,
    source diagnostics, a state layout and measured bytecode resource counts. The renderer
    receives bytecode and numeric bindings only. It resolves no source name and writes no
    stored parameter.

    Experimental `ScriptIdentity` retains removed local names and assigns a new
    checked ID to a new spelling on successful staged compilation. Canonical
    Script compilation instead consumes complete checked name/ID history from
    the explicit Application authoring operation. It refuses an unreserved name
    and never advances the saved cursor, including when compilation succeeds.
    Compile failure does not change either registry. A removed or renamed key has
    no active parameter slot; resolution returns absence rather than another knob. The
    caller retains the authoring identity across source edits. This experimental API does
    not define a persisted identity format or live reload.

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

    The stream sample rate and quantum evaluation rate bind `sr` and `cr`. Every other
    context or macro input requires an explicit binding to a constant, parameter layer or
    signal; no unknown source silently reads zero. This slice declares one Control output
    and refuses programs writing `out2` through `out4`.

    Project seed, node identity, explicit script-state identity and the instance's
    stable voice ordinal seed independent VM registers. Experimental compact-IR
    programs retain their existing NodeId-derived seed law. Canonical Control/Audio
    programs instead carry PID-INV-005's complete namespace and positive local node
    ordinal; the compact IR NodeId is only their execution binding and never a seed
    input. The state identity selects the node's single program's random stream;
    it does not permit multiple Script programs to claim the same logical node.
    Canonical state selectors are positive u64 values. Their Project ownership,
    allocation and persistence must be implemented before a saved canonical Script
    consumer is admitted; the Core input type alone does not qualify that consumer.
    Such a consumer must refuse experimental compact-identity Script inputs.
    Plan revision, declaration order and buffer placement do not enter either seed
    law. Control state runs even in an idle voice; an explicit
    voice reset applies at the first quantum boundary at or after its sample position.
    A newly opened renderer starts fresh state. State-preserving live reload remains
    deferred to Phase 9 under ADR-0008.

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
at the end starts pass one at the start. It requires `StealingPolicy::None`.
It exposes no ordinary activation, live/authored ingress or mutable owner split.

Each fixed 64-sample quantum has one typed position map shared by prepass and
main kernels, one sealed publication and one renderer call. Wraps occur at the
exact end sample, including several wraps within one quantum. They publish
held-note releases before destination catch-up before new compiled events.
Each new note-on mints a fresh three-component identity from the sole minter;
releases advance or retire its generation. A separate checked u64 pass identity
is scoped to the stream epoch. A wrap never replays a stamped activation or
restores a minter copy, and needs no control-thread preparation or collection.

The source-history compiler supplies catch-up and pairing for both templates.
Every prepared target has a restore row. A gate held by a source note immediately
before the destination restores zero, including when later automation wrote it;
a crossing release retains its required physical gate write and its missing
note contract is counted. Initial and full-pass omitted release/expression
counts are observable separately and exclude source events at/after loop end.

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

The optional `JournaledLoopStream` exclusively retains a finite sequence of
successful render boundaries under
[ADR-0065](../decisions/ADR-0065-exclusive-sample-exact-loop-owner.md).
Pass exhaustion ends observation while playback continues. A failed outer call
contributes neither boundaries nor a new acknowledged render frontier. Retained
terminal results and journal reads cannot renew the admitted pass budget. This
observation wrapper supplies no source fence or raw recording segmentation.

[ADR-0067](../decisions/ADR-0067-ordered-serial-loop-recording.md) enables a separate
[finite ordered recording owner](spec-host-io-lifecycle.md#ordered-serial-loop-recording)
through a crate-private quantum control hook. Its one Play uses the admitted initial
restore; Stop precedes a pending wrap, freezes the loop position and renders idle quanta.
SOUND-INV-024's parameter law is unchanged: idle advances no DSP state and cannot resume.
Stop requests a `Finished` journal endpoint, committed only with a successful whole
callback. Standalone rendering still plays every quantum, and the first journal terminal
remains immutable. No raw mutable renderer/minter split is exposed.

`looping::tests`, timeline unit tests and the mapped impulse kernel test hold
partition-equivalent audio and boundary traces, source-history note behavior,
fresh identities, admission and storage ceilings, exhaustion and guarded first
use. This consumer does not qualify physical timing or close Phase 9; concurrent
source merging, restart and mixed live ownership still need integration. The
[finite transfer consumer](spec-host-io-lifecycle.md#finite-loop-recording-transfer) in ADR-0068
keeps the whole serial renderer/journal/recorder under one exclusive audio owner.

## Types and ownership

A compiled plan is immutable. Each renderer owns its mutable node and stream
state, preallocated arena, carries, and parameter values. The experimental
crate does not own GUI, MCP, filesystem, device, project-load, or V1 mutation
behavior. No production crate depends on it while it remains the deletable
migration boundary.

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

The compiler reports raw bytecode dispatches multiplied by the actual admitted
instances and Q. Separately, an advisory counts one VM work unit per dispatch plus
three candidate comparisons per ScaleSnap table element. It multiplies this by Q
and the profile's maximum voices per instrument for voice-scope programs, even if
the current graph requests fewer. Shared scopes use one instance. A warning is
emitted above the profile's maximum instructions per program: the workload of one
maximum-sized straight-line Control program per quantum. This threshold is a
static authoring advisory, not a CPU-time model or an admission ceiling; expensive
transcendentals are not assigned an unevidenced nanosecond price.

Falsifiers: a stateful counter must match its per-sample oracle under whole,
one-frame and irregular callbacks; left/right must match distinct input oracles;
a reset at a nonzero quantum offset must restart exactly there and preserve the
other voice; the allocation guard must observe zero allocations on the first and
subsequent renders at configured maximum block and voice count. Removing Q or the
maximum-voice multiplier, or ignoring ScaleSnap's bounded inner loop, must change
the independently counted advisory. Any failed assertion blocks acceptance.

### SOUND-INV-030 — Note YAMS and its authored source

ADR-0060 governs this source. A Note script is a stateless one-note transformation with an Event output. Its
ordinary graph step captures numeric Control bindings and local resolved ramp
heads during quantum q for invocations in q+1. This is semantic node state,
independent of arena reuse and observation taps. At preparation, constants and
local defaults initialize their sources; external parameter reads initialize
from the target's prepared base; connected signals initialize to zero. The VM
runs once per due input, before the next quantum's shared publication seals.
No event timestamp is delayed to compensate for this explicit Q input latency.
Base, Automated and PreviousResolved bindings select the same named parameter
layers as other scripts, captured during q. Local knobs retain stable parameter
identities and use the central pipeline. Note bindings reject per-sample audio,
missing sources, cycles and invalid scope with source diagnostics.

The initial consumer is `AuthoredNoteStream`: one shared Global or
InstrumentInstance Note script, one non-compiled authored producer, one note
target and no stealing. It exclusively owns both fresh stream halves, its tempo
map and the only arbiter after preparation. There is no concurrent control half,
runtime offer, activation, seek, live ingress, second Note source or compiled
note stream. It explicitly receives an admitted compiled stream containing only
SetParameter and Controller writes. The ordinary scheduler prepares those writes
and drains them under Compiled into the same window as the authored source.
A plain stream refuses a plan containing a Note script.

The complete immutable raw input list is admitted before playback. Each input
has a stable authored occurrence ID, absolute musical start, separate
pattern-relative ScriptTick, key, velocity, optional finite duration and a
mandatory later cut. ScriptTick and ScriptDuration have the explicit initial
u16 tick domain, exactly representable as f32. `None` becomes the language's -1
until-cut sentinel. A cut is attached to its occurrence, never a list or voice
index. Duplicate IDs, unordered starts, non-forward cuts, invalid target or
unsupported producers refuse the complete source before playback.

For N inputs in total, admission requires N at most the producer's identity
range, distinct destination gate instances and hold entitlement, and 2N at most
both destination_occupancy and
retained_future. Pending reservations transfer to materialized obligations:
pending inputs plus actual held releases never exceed N. Same-batch on/off
charges both events to AuthoredRuntime and takes no hold. A later release takes
one hold on start and redeems it under Release. Processing follows event time,
with releases before starts at a tie; an index is never freed at a future time
before an earlier start is minted. Every possible finite output end tick is
checked against the tempo map and anchor before playback, including monotonicity
of rounded positions. The map has at most 32 segments. The source owns fixed
occurrence records and records pending, held, future and reservation peaks;
publication records the actual per-class destination peaks. The program's
reported maximum evaluations per quantum is destination_occupancy / 2, which
covers N even when all inputs coincide. This conservative finite-source bound
is not an unbounded song-streaming contract.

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

The real source remains unavailable to ordinary consumers until EVD-0020 records
its committed subject, retained artifacts and ADR-0054 share selection. Tests may
exercise that exact private implementation while qualification is pending.
Saved Note Grid graphs and note-processor racks remain explicitly refused:
P07-R001 assigns their canonical note-processing model and lowering to Phase 10A.
No V1 saved-rack fidelity or script hot replacement is claimed by this source.

Falsifiers are bit-identical generated traces and audio under whole, Q-sized,
one-frame and irregular callbacks; exact local/signal capture and release-class
oracles; zero allocator activity on first and subsequent maximum-source renders;
whole-source pre-playback refusal at N+1; and whole-callback terminal silence
for forged late, invalid and overfull producers. A missed cut, changed seed,
callback-dependent invocation or violated sum blocks acceptance.

### SOUND-INV-031 — The mix channel and explicit summing

`P08-S001`, the first slice of the master plan's Phase 8. A **mix channel** is
a declared kind with one stereo input, one stereo output and three controls in
the one slot type every parameter composes in (`SOUND-INV-023`): a **fader**, a
linear amplitude under the decibel law, quantum-rate; a **pan**, bipolar under
the bipolar law, quantum-rate; and a **mute**, a thresholded boolean,
sample-positioned. Per frame the kernel forms each side's gain as V1's channel
stage forms it — the pan coefficient times the fader, then the sample times
that — under V1's constant-power law: the angle is `(pan + 1) × π/4`, the left
gain its cosine and the right its sine, computed in this crate rather than
called (`SOUND-INV-013`) and held to V1's own function by a bit-for-bit test.
Unity and centre therefore attenuate each side by `cos(π/4)`; **neutral is no
channel**, never a channel that pretends to be absent. The mute silences every
frame from the one its control lands on and releases from the one its release
lands on. The compiler mints a `ChannelId` per channel node, in ascending node
identity and carried with its plan, and records the three slots under it, so a
later mixer consumer keys a send, a meter or a sidechain by the channel and
never by an instrument. Admission counts the plan's channel nodes against
`max_mix_channels` and refuses by name; the declaration that carried the count
before is gone.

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

The fader is the first dynamic write to a V2 amplitude, which `P05-R001` binds:
its `Smoothing` is `None`, decided by reading V1's channel stage rather than by
a ramp measurement, because V1 applies the instrument fader as **one gain per
block** in `mix_channel_busses` and never ramps it; a step at quantum granularity
is therefore parity, at a finer grain than V1's. The per-block ramp V1 does apply
is the amplifier module's level, which stays refused unless unity, so that half
of the residual still binds the first slice that maps it.

**What the channel's kernel is not** (`P08-S002`): V1's channel stage also
soft-clips each side's product before it is summed into the master
(`mix_stereo_faded`), which the description above omitted. That clipper is an
explicit node of its own (`SOUND-INV-032`), placed after the channel by the
lowerer under its parity policy, so the channel stays the gain alone and a sum's
input is clipped only where a node says so.

Falsifiers: a side that is not V1's coefficient times the fader, bit for bit; a
plan without a channel whose digests move; a sum that is not the sum of each
cable alone, exactly; a sum clamped at full scale; a mute that takes effect at
a boundary rather than its sample; a summed port whose order follows
declaration; a channel count admitted from anywhere but the plan's nodes; a
partition that renders other bits.

### SOUND-INV-032 — The balance, the trim, and V1's two saturation stages

`P08-S002`, the second slice of Phase 8: four more declared stereo kinds, each
one of V1's stages a whole project's mix passes through, each computed in this
crate rather than called (`SOUND-INV-013`) and held to V1's law term for term by
a bit-for-bit test.

A **balance** stage is V1's per-voice track control: one stereo input, one
stereo output, and the mix channel's three controls — a **level**, a linear
amplitude under the decibel law, quantum-rate and unsmoothed because V1
refreshes a track's control once per block and never ramps it; a **pan**,
bipolar and quantum-rate; and a **mute**, a thresholded boolean and
sample-positioned. Its law is V1's `apply_track_control`: the left gain is
`sqrt(1 − pan) × level` and the right `sqrt(1 + pan) × level`, so unity and
centre is the identity where the mix channel's constant-power law is not; that
difference is why it is its own kind and not a parameter of the channel. A
muted frame is written as positive zero, as V1 fills a muted voice. The lowerer
places it in the **voice scope**, where V1 applies it, before the voice sum.

A **trim** is one declared **level** over one stereo signal — a linear
amplitude under the decibel law, quantum-rate and unsmoothed, because V1 applies
its master volume as one gain per callback. It is V1's master volume, and the
shape a send level takes (`SOUND-INV-034`); a bus level is a strip's fader.

A **soft clipper** is V1's channel-stage `soft_clip` as an explicit node with
no control: every sample within `±0.8` passes unchanged, and every sample beyond
the knee approaches full scale as `knee + headroom × (1 − e^(−excess/headroom))`
with the sample's sign, where the headroom is what remains to full scale. A
**hard clamp** is V1's output clamp as an explicit node with no control: every
sample held to `[−1, 1]`. Neither is a hidden mixing behaviour: the lowerer's
**parity** policy places one soft clipper after every channel and one hard
clamp before the output, where V1 has them, and its **headroom** policy places
neither, so an offline render preserves everything above full scale in float
unless the caller asks for V1's saturation.

Every kind declaring a stereo port other than the channel and the sum may run
in the voice scope, instantiated per voice and summed verbatim by the voice
sum's seed (`SOUND-INV-014`); the channel and the sum stay refused there by
name, because a channel is per instrument and a sum runs once.

Falsifiers: a balance side that is not `sqrt(1 ∓ pan) × level` times the
sample, bit for bit, or a balance at unity and centre that is not the identity;
a muted balance frame carrying a negative zero; a trim sample that is not the
sample times the level, or a level write in force before the boundary that
follows it; a clipped sample that is not V1's function's, bit for bit, or a
sample within the knee changed; a clamped sample outside `[−1, 1]`, or one
within it changed; a stereo stage's two instances summed as anything but twice
one instance; a chain of the four that is not the composition of the four laws
in order; a partition that renders other bits.

### SOUND-INV-033 — Inserts: the declaration's latency, tail and history, and V1's first two effects

`P08-S003`, the third slice of Phase 8. A node kind's declaration carries three more
fields, owed by Phase 5 to their first reader: a **latency**, a **tail** and a
**history**, each a function of the kind's authored values and the stream's rate, in
frames of plan time and independent of the host's block. The latency is the lookahead
the kind imposes on every path through it; `SOUND-INV-035` adds the first nonzero
declaration and compiles path compensation. Every other current kind declares zero.
The tail is how long the kind's output outlasts its audio input — the
frames after the input falls silent within which the kind's own rule says its output
has decayed below −60 dB of what it was — and it is `Some(0)` for a kind whose output
is a function of its input frame or which has no audio input, `Some` of the kind's rule
where one is stated, and honestly `None` for a kind that keeps signal without a stated
rule: the filter, the envelope, the sampler and the scripts, whose rules are owed to the
first reader that needs a bound over them. A stated tail is for the authored values; a
write that moves a feedback or a time moves the true tail, and a reader that needs a
bound over every admitted write takes it at the unit's ceiling. The history is the
frames of signal the kind keeps between quanta, which the renderer allocates once per
scheduled step at the kind's output width — one slab beside the ramp buffers, with a
per-record index — and hands the kernel per quantum; it is charged to
`mutable_state_bytes` from the same figure the renderer sizes by. The plan carries each
authored node's timing for the diagnostics reader and reports the longest stated tail,
or that the tail is unknown, in its resource report.

Two insert kinds arrive with the corpus case that demands them (`CORPUS-0005`), each
computed in this crate rather than called (`SOUND-INV-013`) and held to V1's own module
bit for bit. A **distortion** is V1's distortion in its soft-clip mode: stereo in and
out, three quantum-rate levels under the normalized law — a **drive**, a **tone** and a
**mix** — and per sample the input times `1 + drive² × 50`, through V1's rational `tanh`
(`x (27 + x²) / (27 + 9 x²)`, clamped past `±3`), through the side's one-pole tone filter
`y × (1 − p) + s × p` at `p = e^(−2π f / rate)`, `f = 200 + tone² × 15000` Hz, blended
`dry × (1 − mix) + wet × mix`. Its tail is the filter's 60 dB time at the authored tone;
it keeps no history. V1's other modes are not modes of this kernel; each is its own law
when a corpus case needs it. A **delay** is V1's delay in its mono mode: stereo in and
out, five quantum-rate controls — two **times** in V1's own domain `[0.001, 2]` s, a
**feedback** in V1's own domain `[0, 0.95]`, a **mix** and a **tone** — the two domains
being the parameter units' too, so the slot holds every composed write to them and no
write reaches a loop at unity or a zero delay. Per frame each side is read from its own
line, `2 s` long at the rate as V1 keeps it, at its own time held to the line's last
frame, by V1's two-tap read — the position `write − delay` wrapped in `f32`, its floor
and the frame after weighted by the fraction — and that read is the side's wet sample;
each read is filtered by the feedback high cut, `d + (s − d) × p` at
`f = 200 + tone × 19800` Hz; the two dry samples and the two filtered reads are each
averaged to mono, the feedback applied, the sum limited by `f32::tanh` and written into
**both** lines; the index advances; and each side's output is its dry sample blended
with its own unfiltered read. The two one-pole spellings and the two `tanh`s are V1's
two, kept distinct because they round apart. Its history is one line at stereo width.
Its tail is V2's own rule, **checked rather than proved tight**: the loop after its
input stops is majorised by the positive linear system with the same coefficients,
whose slowest mode is the real `r` in `(p, 1)` solving
`feedback × (1 − p) / (1 − p / r) × (r^−L + r^−R) / 2 = 1` for the sides' delays `L` and
`R` in frames, found by bisection — `r` lies above `p`, so the filter's own decay is
inside the mode's; the tail is `ln 1000 / −ln r` plus one traversal of the longer side,
the margin a mutation run showed the named points need. The naive count of repeats,
`⌈ln 1000 / −ln feedback⌉ × delay`, was falsified by an independent read at a short dark
loop — 640 frames declared, −60 dB reached at 937 — before this rule was written; the
rule is held at that point, at the corpus's values from an impulse and from sustained
input, at V1's feedback ceiling and at no feedback.

Both kinds may run in any scope. In the voice scope a delay keeps one line per
instance, and a stolen voice's reset zeroes that instance's lines; in the instrument
scope, where the lowerer places a patch's insert chain, the node is in no instance group
and a steal under it leaves its line and the other voices' repeats intact. Parity with
V1 is stated at fixed parameters: V1 reads an insert's parameters once per host block
and V2 once per quantum, so a moving parameter lands at a finer grain here, as the
channel fader does.

Falsifiers: a distortion or delay frame whose bits differ from V1's module run over the
same widened input; a delay whose ring-out is above −60 dB of its post-silence peak past
the declared tail at any of the five named points; a written feedback or time the slot
lets past V1's domain; a mutable-bytes figure that differs from the renderer's slab and
index; a stolen voice that erases an instrument-scope delay's line; a chain whose
reversed order renders the same bits; a partition that renders other bits; a kind
other than the latency kind declaring a latency; a kind that keeps signal declaring `Some(0)`.

### SOUND-INV-034 — Sends, buses and the bus graph

`P08-S004`, the fourth slice of Phase 8. A **bus** is not a kind but a **scope**:
every node of one bus — its **entry** sum, its inserts, its **strip** and, under
the parity policy, its clipper — carries one `Bus(tag)` scope, where the tag is
the builder's grouping key and never an identity. The compiler holds a bus to
one entry, a `Mix`, where sends land, and one strip, a `Channel` with the mix
channel's three controls under V1's constant-power law, and refuses a bus with
none or two of either by name. A `Channel` node is likewise in a `Channel(tag)`
scope, one strip per tag, or it is a bus's; a strip anywhere else is refused by
name. The compiler mints a `BusId` per strip in ascending strip identity, as it
mints a `ChannelId`, and records each bus's entry, strip and slots, so a send, a
meter or a sidechain keys a bus by that and never by a saved return's identity.
Admission counts buses from the plan's bus strips against `max_buses`, and mix
channels from the strips in channel scopes alone.

A **send** is a node in the tagged scope of the channel or bus it belongs to —
that is how it says whose send it is — reading V1's tap point for that scope and
entering a bus's entry by its one cable out; the compiler holds every send to
that shape and refuses one in another scope, one that reads elsewhere, or one
that goes elsewhere, by name. Two kinds, each V1's own tap spelled term for term
and held bit for bit. A **send** is one declared **level**, a linear amplitude
under the decibel law, quantum-rate and unsmoothed — V1 reads a send's level
once per block — and a **mute**, thresholded and sample-positioned, which is V1
tapping nothing from a channel that is not audible; per frame each side is the
tapped sample times the level, or zero while the mute is held. It is V1's
**pre-fader** channel tap and its **bus** tap, which reads the return's clipped
output — the strip where no clipper is placed, else the clipper the strip feeds.
A **post-fader send** carries the channel's fader, pan and mute again beside its
level, and per frame forms each side's gain as V1's `apply_send_tap` forms it —
the pan coefficient times the fader, **then** that times the level — and
multiplies the signal the channel reads by it. It is its own kind because
`src × (gain × level)` and `(src × gain) × level` differ in the last bit, which
an independent consultation showed on a sample before the kind was built; a
channel followed by a send is not V1's tap. A writer that moves the channel's
fader or pan moves every post-fader send's copy, which the lowerer fans a lane
out to. Admission counts a channel's sends as the send nodes of its scope,
pre-fader and post-fader together as V1's per-channel list holds both
(`LIMIT-0024`), against `max_sends_per_channel`, refusing by name where V1 kept
sixteen and dropped the rest.

The bus graph is compiled once. Return-to-return routing is the same cables as
everything else: a bus's send into another bus's entry is an edge the
topological order honours, so the schedule is dependency order and no block
sorts anything, which is the phase's fifth exit bullet; a cyclic send is refused
at compilation by the existing rule, naming a cable that closes the cycle —
which cable the walk reaches last is a function of identity, so any of the
cycle's is a correct name. Sends into an entry are summed by its seed and
accumulate in ascending source identity, as every sum is (`SOUND-INV-008`).

Falsifiers: a post-fader frame whose bits are not `src × (gain × level)` per
side, or one that equals `(src × gain) × level` at a sample where the two orders
round apart; a pre-fader frame that is not the tapped sample times the level; a
bus send that reads before the clipper where one is placed; a muted send that
taps anything; a send admitted outside a tagged scope, reading elsewhere than
its scope's tap point, or entering anything but a bus's entry; a bus admitted
with no entry, two entries, no strip or two strips; a bus count or a send count
taken from anywhere but the plan's nodes; a seventeenth send admitted where the
profile says sixteen; a cycle through two buses that compiles; a chain of three
buses whose render is not V1's laws applied in order, or whose bits move under
a partition; a master that is not exactly the sum of the dry path and the wet
path; two channels on one source whose sends read each other.

### SOUND-INV-035 — Path latency and compensation

`P08-S005`. `PlanDeclarations::compensation` declares internal graph alignment:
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
identity-ordered node path bounds and cable skew/compensation through `path_latencies`
and the resource report's latency accounting. Bounds include upstream compensation;
under `Decline` they propagate both earliest and latest arrivals, including a spread
inherited through an earlier merge. A cable's `skew` is the difference between its
latest arrival and the latest arrival at its destination, before that cable's own
compensation. It is not a claim that its source contains only one arrival time.
`compensation` is the delay actually scheduled on that cable. Checked sums refuse
overflow by node. A history slab exceeding the platform's allocation range is
refused even under the largest profile budget. A structural or arithmetic refusal
reports path analysis as
unavailable rather than as zero. Disconnected nodes have their own bounds but do not
contribute to the output path.

`added_latency` and the resource report's total are `Q + maximum output path` under
both policies. Under `Decline`, this is a maximum rather than a single uniform delay.
The existing tail summary remains the longest individually stated authored-node tail,
or unknown; it neither adds the compensated path nor claims a composed route-tail
bound. Inserted records, history and reset scratch are charged with the scheduled
operations, and path diagnostic tables are charged as immutable plan data.

Graph alignment does not choose host timeline correction. The provisional offline
presentation remains the existing one: `offline_trim()` is `Q`, independently of
graph policy, and graph delays remain in the returned samples. Parameter events and
modulation keep processing-time semantics: a gain write at processing frame `T`
after a latency of `L` affects source content from `T - L`. It is not shifted to keep
that source content's authored time. A future offline trim of graph latency or a live
host correction must choose its control-timeline semantics explicitly at its first
consumer; this slice does not settle Phase 9's host compensation ownership.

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

Unison retriggers all voices granted to that producer together. The newest
press supersedes earlier presses. Releasing the active key ends the stack.
The detune field gives the total span in cents, with the two outer voices
at half the span below and above the tuned pitch. A singleton stays in tune. Even-width stacks straddle
the tuned pitch.
For stereo spread s and lane position t evenly spaced from −1 to +1,
the equal-power angle is (1 + t × s) × π/4. The left gain is
1 + s × (cos(angle) − 1) and the right gain uses sin(angle). A singleton
uses unit gains. At zero detune and spread a pair of identical deterministic
voices must sum to twice the single-voice output.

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

The instrument voice-sum exit implements the P08-R001 contract below.

- Compile the instrument's factor (1, 2 or 4) into the plan. Voice DSP and its
  sum run at the effective rate. A signal in the island holds factor × Q interleaved frames at its channel
  width for the duration of one base quantum. The sum returns to the base rate before inserts,
  sidechains, channels and buses. Unity bypasses conversion with identical bits
  and zero additional latency, history, tail and scratch. Check the effective
  rate against 192,000 Hz and each kernel's supported domain. Refuse an excessive
  rate at compilation with the instrument identity and requested rate.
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
  for 4×. Fix the decimation phase and coefficient bits during qualification.
  Compose group delays exactly in base frames, with an integral total and no
  intermediate rounding. Under SOUND-INV-035, Compensate aligns paths at merges
  including a sidechain detector, and Decline reports their spread. Count the
  output carry once. Offline trimming continues to remove only that carry.
- Allocate history per crossing and channel before rendering. Preserve it across
  callbacks and steals. Keep the existing transport reset and plan-swap lifecycle.
  A factor change takes a fresh plan epoch with independent history through the
  crossfade. Check factor × quantum and charge actual converter history, island
  scratch, compensation and reset storage, including both plans during a swap.

**Qualification before activation.**

For each supported factor, verify the following against the base sample rate, fs.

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
  budget refusals before rendering. Activation requires passing the measurements.

### SOUND-INV-036 — Sidechains and explicit feedback boundaries

A compressor has stereo main input at port 0 and stereo detector input at port 1.
Its authored settings validate V1's threshold, ratio, attack, release, makeup, mix
and detector-filter domains; these constants change through recompilation. A
parameter event cannot silently address a setting with no declared control slot.
The kernel follows V1's stereo-linked decibel-envelope arithmetic, including the
initial zero-dB envelope and the optional high pass of the rectified detector.
An unpatched external detector falls back to the main input; a patched silent
input remains silence. The kernel declares zero latency and zero audio tail:
its detector state cannot produce sound without main input.

Sidechain cables are current-quantum graph dependencies. Their path latency and
compensation follow `SOUND-INV-035`, including alignment with the main input.
Project lowering resolves a saved sidechain source to the source channel's
pre-fader signal and connects each enabled compressor's detector. Missing sources
are refused by identity. The resulting render carries a `SidechainTiming` mark:
V1's previous-callback detector timing is intentionally not reproduced and a parity
verdict remains refused over the mark. Cyclic saved connections are never given
an inferred delay.

The explicit native `FeedbackDelay` boundary follows
[ADR-0033](../decisions/ADR-0033-graph-feedback-delay-boundary.md). Its node and sole
input source are shared, outside voice scope, and its ports carry stereo; a mono
source receives the normal explicit widening. The compiler validates every cable
but cuts incoming boundary cables from current-quantum ordering. The node reads
its previous quantum's history; a deferred `FeedbackWrite` captures its input only
after the graph's reads. That capture is an arena read, so liveness and the
last-read condition prohibit earlier in-place mutation of its source. History
and capture metadata are admitted before rendering. No topology work or allocation
runs in either phase of the boundary.

Every remaining cycle is refused. A boundary in a modulation source's transitive
prepass dependencies is refused. The boundary is exactly `Q` plan frames and
requires explicit `Decline`; automatic compensation is refused rather than changing
loop travel. Its node timing reports `Q`, and `feedback_boundaries()` identifies
these boundaries separately. When that list is nonempty, path bounds describe
one traversal of the cut graph, rooted at zero on each boundary output. They do
not claim a finite age bound for recurring signal. `added_latency` retains the
adapter `Q` plus the maximum current-traversal output path; `offline_trim()` remains
adapter `Q`. The tail is unknown. Phase 9 must not treat traversal diagnostics as
an overall recurrence or automatic host compensation claim.

Fresh renderers have zero history. Shared boundary history survives voice steals,
releases and same-plan transport relocation; suspending advancement retains it,
and replacing the renderer starts fresh. A future live flush or panic operation
must explicitly define shared-state clearing rather than treating a seek as one.

Falsifiers include a detector reading the previous callback, callback-dependent
recurrence, an implicit cut through an ordinary delay, an overwritten capture source,
a silent cable selecting the unpatched fallback, a charge below allocated history,
or a finite composed-tail claim for a recurrence. The implementation tests compare
V1's actual compressor, not a second transcription of its arithmetic.

### SOUND-INV-037 — Terminating stages, master inserts and meter taps

1. `VoiceAmplifier` represents the native voice amplifier: authored linear
   `level` (quantum-rate `VOICE_AMPLIFIER_LEVEL` under `Smoothing::Quantum`,
   closing `P05-R001` in Stage 5), unipolar or bipolar CV (`cv_bipolar`, unity
   when unpatched, non-finite sanitized to zero), mono audio input (`in`, port 0)
   or direct stereo audio inputs (`AMPLIFIER_IN_L` / `in_l`, port 2; and
   `AMPLIFIER_IN_R` / `in_r`, port 3), constant-power left/right pan exposed on
   auxiliary `out_l`/`out_r` ports and their arithmetic mean on mono `out`. At
   the kernel boundary, dedicated stereo inputs (`in_l`/`in_r`) take precedence
   over mono `in` (matching `VoiceOutput`), while `synth_native_render` refuses
   authored graphs that connect both `in` and `in_l`/`in_r` to the same
   Amplifier (`mixed mono and stereo amplifier inputs`) so no authored cable is
   silently dropped. It is distinct from the native `Amplifier` whose unpatched
   control is silence. Legacy V1 lowering in `pertylizer/src/lowering/graph.rs`
   keeps its neutral-level guard; `pan_cv` remains refused.
   `ControlMixer` is the control-domain counterpart of `Mixer`: eight mono
   control inputs and one mono control output sharing the signed-gain and
   optional `tanh` soft-limiting mixer kernel (`stateless_timing`). Lowering
   promotes an active `Mixer` to `ControlMixer` via a monotone fixed-point pass
   when it has at least one active input and every active input originates from
   a control-domain source (cycles are never promoted; mixed audio+control
   inputs and control-mixer graph outputs remain refused).
2. `VoiceOutput` is the per-voice terminating stereo gain, pan, mute, limiter,
   and optional per-voice deterministic 24-bit first-order error-feedback
   noise-shaped quantization (`dither: bool`, `H(z) = 1 - z^-1` without additive
   RNG noise; downstream velocity scaling, balance, voice sum, and inserts
   remain float32; `VoiceOutputState` error feedback resets on mute, non-finite
   input, or `ControlIndex::RESET`). Mono input widens by duplication. `SoftKnee`
   applies V1's fixed -0.3 dB knee; `HardClamp` applies V1's disabled-limiter
   clamp to [-1, 1]. `Unbounded` is the explicit float-headroom policy. These
   settings are authored constants; no dynamic parameter address is claimed. The
   node declares zero latency, history slab and tail (`stateless_timing`) while
   holding 8 bytes of per-channel `VoiceOutputState` (`dither_error: [f32; 2]`).
3. The lowerer retains the saved terminal's identity on `VoiceOutput`, before
   `StereoVelocityScaler`, track balance, voice sum, instrument inserts and strip.
   The stereo scaler applies ADR-0059's law with each velocity change positioned
   in frames on both channels. A bare patch has a separate global output sink.
   The headroom policy bypasses the terminal limiter as well as channel clipping
   and the final master clamp. Parity selects the saved terminal limit switch.
4. The master sum feeds its saved insert list in order, then master volume and
   the selected final clamp. Master effects use the same bounded insert lowerer
   as instrument and return effects. Identities must parse, match the declared
   type and be unique; unsupported kinds or parameters remain diagnosed.
5. Every `Channel` declares one stereo output tap, including return strips.
   `CompiledPlan::channel_tap` and `bus_tap` resolve compiled identities and refuse
   foreign-plan identities. These meters observe the strip before its optional
   channel clipper. `StereoMonitor` supplies the master tap after master processing;
   `VoiceOutput` also declares a tap per voice instance; the existing address API
   resolves instance zero, without promising a per-instance host selector. These are declared signal
   locations, not a promise to reproduce every V1 GUI meter placement.
6. ADR-0027's existing host subscription reads these taps: stereo frames, bounded
   oldest-frame eviction with reported loss, and no change to the rendered audio.
   Opening or saturating subscriptions cannot allocate in the render path.
   Mix, bus and observation ceilings remain independent. A plan that fits the
   channel limit but exceeds its declared-tap limit is refused naming that limit.
   No silent meter omission and no profile capacity change is permitted here.


### SOUND-INV-038 — Explicit terminal mono folding

`StereoToMono` declares one Stereo audio input and one Mono audio output.
For each frame it computes `(f64::from(left) + f64::from(right)) * 0.5` and
rounds once to f32. The finite-input result is bounded by the input extrema;
dual-mono retains even minimum subnormals and maximum finite values. Channel
swaps are symmetric, opposite values cancel, and a single active channel
contributes its rounded half. Float headroom is preserved without clamping.
Existing sampler, delay and amplifier arithmetic keeps its own law.

The node has no control, latency, history or tail, and does not permit in-place
reuse across its different layouts. It is an ordinary declared scheduled node,
with normal prepared-record and scratch accounting. Validation never inserts
it; an otherwise identical narrowing edge without it still refuses. Project
lowering may explicitly place it after its stereo master tap and before its
mono output; that tap observes pre-fold stereo audio. Such a lowering emits
`MonoOutputFold`, excludes stereo V1 parity and does not enable mono device
admission in the application. Mono capacity and timing need fresh evidence.


## Conformance tests

The `render::idle_tests` unit tests cover the low-level `PreparedRenderer::render_idle`
primitive: whole silent quanta advance the renderer clock without running DSP or
changing the anchor, while existing output carry is delivered unchanged. Tests
cover Mono/Stereo carry continuity, preserved oscillator phase, callback partition
equality, empty callbacks, layout refusal, terminal oversize/clock exhaustion and
zero allocator activity. This primitive is not yet selected by the host's ordered
transport. Resuming a musical schedule after idle requires an explicit activation;
no stopped playhead, scheduler reconciliation or capture coupling is implied.

| Invariants | Named checks |
|---|---|
| SOUND-INV-001, 004 | `admission`, `crate_boundary` |
| SOUND-INV-002 | `render_allocation`, `render_loop_purity` |
| SOUND-INV-003 | `node_representation` |
| SOUND-INV-005, 006 | `render_contract` |
| SOUND-INV-007 | `graph_validation` |
| SOUND-INV-008 | `lowering` |
| SOUND-INV-011 | `arena_reuse` |
| SOUND-INV-012 | Three source scans in `render_loop_purity`, each mutation-verified: `the_render_loop_makes_no_topology_or_naming_decision` forbids `IrNodeKind` anywhere in the real-time region, so the loop cannot branch on a kind; `the_render_loop_dispatches_every_node_through_one_site` holds the hot path to exactly one `Kernel::run` site and no kernel called by name, so a kind cannot be reached by a second path; and `the_kernel_registry_is_closed_and_no_scanned_form_forges_a_kernel` keeps the callee set enumerable. The admission half — that a kind's facts are resolved once, from one place — is `P05-S001`'s `NodeDeclaration`: `a_declared_kinds_registry_facts_derive_from_its_declaration` reads the sawtooth's descriptor, ports and byte attributions back through the registry and finds the declaration's values, and `a_declared_kind_appears_in_the_registry_only_by_deferring_to_its_declaration` holds every arm of a declared kind to a deferring form. Every kind but the output node is declared — the output node has no kernel and is the renderer's boundary rather than a node's work — and the scan takes a stated list of declared kinds so a kind added to `declaration` behind its back fails. Preparation is the declaration's too: each names the function that builds its prepared record from its IR fields, the registry's `prepare` forwards, and a declaration handed another kind's IR is refused rather than rendered as silence. Discovery derives from the same value: `node::catalog()` presents every declared kind's ports and parameters — name, unit, default, rate, note magnitude — and `discovery_is_derived_from_the_declarations_admission_reads` and `discovery_and_validation_describe_the_same_ports` hold it to the declaration and to `ports()` |
| SOUND-INV-016 | `note_events`, over the compiled path, and the envelope kernel's own edge tests in `kernels`. **The clamped branch is covered separately**, because `note_events` runs offline where a late event cannot be presented: `render_contract`'s `a_late_note_edge_takes_effect_at_its_clamped_render_position` drives a late note-on and an on-time note-off through one live render and asserts an exact value per frame for both, so an edge dropped, held to a boundary, or applied at the head of the call fails it — a one-frame error is mutation-verified to fail. The count-only `a_late_event_is_clamped_forward_and_counted` cannot see any of that. `note_events` places each edge at an offset that is **not** a multiple of `Q` and asserts an exact value per frame, so an edge quantized to a boundary fails it; it renders the same edge through three host-block partitions and through both payloads and requires all of them bit-identical; and `an_edge_mid_ramp_starts_from_the_level_that_frame_would_have_had` covers the case the instantaneous-segment fixtures cannot see, where the level a frame starts from and the sample before it differ by one step. `layout_baseline` cannot cover any of this — every edge in its fixtures is on a boundary — so it is a regression control here rather than a placement check |
| SOUND-INV-013 | Two mechanisms enforce kernel ownership today, and `crate_boundary` enforces the V1 crate boundary. **The type system** enforces exactly one thing: a `Kernel` cannot be *constructed outside* `node::kernels`, its field being private — so a descriptor elsewhere naming any function does not compile (`E0423`, mutation-verified). Every descriptor lives in `node.rs`, so every registered pointer is necessarily one of that module's constants; what those constants wrap is not settled by privacy, and an in-module `Kernel(foreign)` is well-typed. **A bounded source scan** carries the rest — `render_loop_purity`'s `the_kernel_registry_is_closed_and_no_scanned_form_forges_a_kernel` requires every construction site it recognises in that one file to be a declared constant, and checks the entries and constants it can parse agree in both directions. Nine forging routes are mutation-checked. What the scan is not is under *Unresolved questions*. **V1 crate independence** under [ADR-0104](../decisions/ADR-0104-v2-catalogue-and-crate-independence.md) is enforced in `crate_boundary` (`all_four_v2_crates_exclude_v1_workspace_crates_under_adr_0104`, `the_experimental_crate_reaches_nothing_the_work_list_forbids`, `synth_core_v2_reaches_only_thiserror_and_stays_v1_and_serde_free`, `synth_script_v2_reaches_only_v2_core_thiserror_and_libm`, `project_legacy_oracle_is_dev_only_and_named_by_conformance_tests`, and both standalone probe checks), refusing all twelve V1/non-V2 workspace crates plus `synth_v1_import` across V2 normal/build closures (and `normal,build,dev` for `synth_core_v2`, `synth_script_v2`, and `synth_engine_v2`) via `cargo tree` |
| SOUND-INV-009, 010, 014 | `layout_baseline` for ADR-0041 clause 16's per-quantum digest comparison over its five fixtures, `arena_reuse` for the structural check over physical sample ranges and for `reuse_renders_bit_identically_to_no_reuse`, and `lowering`'s `a_mono_source_into_a_stereo_stream_widens_into_one_wider_region`, `a_mono_stream_compiles_exactly_one_output_operation` and `an_inserted_conversion_is_reported_and_not_only_scheduled` |
| SOUND-INV-038 | `stereo_to_mono` pins literal arithmetic, subnormal/extreme values, channel symmetry, headroom, zero heap activity, separate arena regions, unchanged direct-edge refusal and host partitions. `lowering::render::evd_0026::mono_saved_lowering_keeps_the_stereo_graph_and_marks_the_explicit_terminal_fold` compares saved mono/stereo graphs and folded audio at all four rates and refuses stereo parity. |
| SOUND-INV-015 | The macro-generated `graph_validation` catalog pins the port layouts in `every_kernel_admits_exactly_one_channel_on_every_port`: Mono kinds, Stereo stages, and the fixed Stereo-input/Mono-output exception `StereoToMono`. `mix_channel` and `mix_stages` exercise stereo processing; `stereo_to_mono` exercises the explicit mixed-layout kernel. `kernels`' `the_widening_writes_every_channel_of_every_frame` covers the inserted widening operation. |
| SOUND-INV-017 | Two files, and the split is the invariant's own. **The minting table** is covered by `identity`: the three orphan branches separately — a free index, a live index at a superseded generation, and a retired one — along with disjoint producer ranges asserted by minting each producer's **whole** range rather than one index, the foreign-table resolution, counted retirement, over-emission distinguished from retirement erosion, a scoped mass release that leaves other producers alone, the refusal to rebuild while an obligation is outstanding, and the index-space relation at its boundary — enforced at `HostProfile` construction, as the invariant requires, not only where a table is built. Three are mutation-verified: resolving without comparing the generation, restarting a generation instead of retiring the index, and overlapping the producer ranges. **The event side** is covered by `note_identity`, over the compiled path. A release carries no node, so the fixture is two gates in series whose releases differ in *shape* — one instantaneous, one a ramp — because two sustain levels would render the same product and hide a release resolved to the wrong note. Sixteen cases: a release resolved through its occurrence; the same list with the other release rendering the other shape; two releases interleaved so the first names the **older** outstanding note; a producer's range bounding its *polyphony* rather than a piece's note count, with a one-note producer playing eight notes in sequence, refusing two at once, and stamping a valid list afterwards — a mint that failed part-way through having left nothing reserved; a reissued index still resolving **both** of the notes that used it, which is why the renderer keeps a registry the events write rather than reading the minter; a refused list leaving the minter as it found it, whose falsifier is the valid retry that follows; a spent release replayed against a node that has since been replayed, moving nothing and counted as an orphan rather than silently skipped, with the report **naming the occurrence** it refused; an occurrence from another plan's table refused and counted with the epoch equal, so the stale-epoch filter cannot be what caught it; a node address from another plan refused at stamping, which the renderer can no longer catch because its foreign filter compares the occurrence's table; the stamp carrying the renderer's own epoch; a compiled release that opens nothing refused at stamping; a plan declaring no producer unable to stamp a note at all; a second compiled producer refused at admission; and the compiled producer looked up rather than assumed to be producer 0, checked by declaring a one-wide runtime producer first so an assumed producer 0 exhausts on its second mint. `admission` adds the identity halves' memory to the scratch budget. Fifteen properties are mutation-verified: pairing by recency, resolving without the generation, dropping the table comparison, dropping the second-compiled-producer refusal, swallowing an unmatched release, assuming producer 0, never freeing a released occurrence, dropping the note-slot provenance check, not freeing an index at the paired release, resolving a release through the minter instead of the registry, minting during validation so a refused list keeps its indices, committing a partial mint instead of discarding it, refusing an orphan without counting it, refusing an orphan without naming it, and leaving the identity halves out of the scratch budget. **The live half is now covered in part**, by `simulated_ingress`: a live producer acquires its queue slot, release hold and identity together, the hold is spent when the release takes the slot it reserved and not a second time at publication, and a note-on is refused when the queue cannot also hold the release it would owe — that reservation arithmetic mutation-verified in both directions. The hold's exhaustion is asserted on its own, with six identities still free; **identity exhaustion is not asserted and cannot be**, because admission refuses a producer owing more releases than it can sound notes, so with `holds <= notes` the hold is always reached first, and the only remaining route is a generation space no test can walk. That conclusion holds only because a store is bound to the plan its renderer renders: a store carrying one plan's eight-hold entitlement while minting into another's two-index range makes the shortage reachable although each plan separately satisfies the relation, and an independent review found the binding missing. And clause 4's orphan attribution is carried by one named identity plus an aggregate count rather than by per-producer counts. **Naming the identity does name the producer**, since the ranges are disjoint by construction, so an index falls in exactly one. **The aggregate count is what cannot be attributed**: the renderer records the most recent orphan's identity and counts the rest, so two producers orphaning in one call are reported as one identity and a total. That is the gap this row records, and it is a property of the report's shape rather than of how many producers emit — two minting paths now exist, `stamp_compiled` and the live boundary's `StreamControl::offer_note_on`. Three earlier revisions justified the gap by the producer count, then by there being a single emitter, then by the disjoint ranges; independent reviews caught all three, the last because ranges identify the named occurrence and not the count beside it. The situation is not reachable here yet, and by a check rather than a convention: a live ingress store refuses a plan that also declares a compiled producer, which is how ADR-0051 clause 6's boundary is enforced while a gate reached by more than one has no ownership law. Plans declaring both exist in this crate's fixtures and are harmless, because none builds a store and without one a non-compiled declaration cannot emit. The generation ceiling remains a construction parameter for the reason this row gave before: walking a `u32` by minting is unreachable, and a rule no test can reach is a rule nobody has checked |
| SOUND-INV-018 | `transport_activation.rs` and `transport.rs`: the effective point invariant to the four host partitions `2048`, `256`, `64` and `37`; a superseded candidate refused and counted; a stale-epoch candidate refused; both exchange occupancies refusing and told apart; an offer paired with another stream's renderer touching no counter; an offer into a faulted stream refused rather than trapping the candidate; a note cut at the boundary, asserted per frame on both sides; a seek between a note's edges buildable with the omission counted; a release with no note-on at all refused; a history note edge needing a producer, and a history holding more notes than that producer admits refused; an activation needing a schedule to replace; the schedule in force releasing its index to the replacement, and a withdrawn candidate's reservations released, both falsified by over-emission at a partition of one; every committed stamping keeping its reservations reclaimable; the minter standing still while a candidate holds a snapshot of it; a stream having one schedule and a second refused; a loop whose periodic extension does not fit refused at the build, and the same pass judged a second time against the compiled producer's admitted simultaneous notes, falsified by a late entry whose history and suffix each hold what the producer admits while the pass they straddle holds one more, by a pass that inherits the depth open where the loop starts, and by a crossing release lowering a count it ends nothing of; the pass that is judged being the one a wrap replays rather than the suffix the candidate carries, falsified by a late entry whose skipped events are the ones that collide at the wrap; and a crossing release counting in that pass, because clause 5 keeps its gate write where the bare omission dropped the event; the release scope being the compiled producer alone, and an empty producer declared before a sounding one not hiding the compaction; an adoption never happening in a call that renders no quantum; the boundary mass release charged as one session operation; a refused call adopting nothing when the boundary is the clock; a block the renderer cannot serve adopting nothing; a fault in **each** half of a split silencing the whole callback; a late activation taking effect at the clock and counted, an off-grid request that snaps forward without being late, and a late one displaced by nothing; a loop-bearing candidate passing off-thread admission but being refused at offer with its interval and counter asserted and active loop state absent from both halves by construction; the retired schedule coming back with the cursor, anchor and displacement it replaced; a retirement from another stream refused rather than promoted; withdrawal refusing a foreign candidate and a retirement and returning both; the catch-up restoring every prepared target with the boundary release charged beside it; a crossing note's gate cut whether or not automation touched it after its note-on, the equality falsifying a last-write restore and the silence falsifying no substitution at all, mutation-verified against both; and an omitted crossing release carrying its gate-down in place of the note contract, counted, with the pair that lies wholly after the destination placed untouched beside it. **Exclusive loop coverage under ADR-0065**: `looping::tests` holds actual audio and pass boundaries across host partitions, fresh identities, crossing source history, repeated Session and initial-junction admission, storage bounds, terminal exhaustion and guarded first-use allocation/deallocation. Live ingress across ordinary activation remains outside ADR-0050 clause 8; ADR-0067 supplies finite serial loop/session/capture integration; concurrent transfer and restart remain open. |
| SOUND-INV-020 | `simulated_ingress.rs`, over the one pair of producers that exists, and the coverage is narrower than the rule. **The decisive case is a note and its release at one render position**: applied in the order they were offered the gate rises and falls at one sample and nothing sounds, while any order derived from ADR-0046's capacity classes applies the release first, refuses it as an orphan, and leaves the note sounding to the end. A mutation letting a release jump ahead of its own note-on fails that test and no other. The equivalence render is a weaker check than it looks and is cited as such: its two edges sit at different samples, so position sorting restores their order however they were presented — an independent review refuted an earlier claim that it proved release ordering. What it does establish is placement, falsified by displacing every ingress stamp one frame. Beside them: an entry whose destination is past the window waits and later lands on its own sample; and the ring wraps across three blocks with one alternating gate write per quantum, so the rendered square wave falsifies a **lost** entry while a **duplicated** one — idempotent in the audio, since one write charged twice into its own quantum wins the same way — is caught by the live share's peak instead. Both mutations were run, and an earlier version of that fixture wrote the same value from every slot and could see neither. **The rest of the declared sequence is not covered.** Authored runtime and renderer-internal producers do not exist, transport stop and panic have no producer, and the declaration-order rule needs two producers **emitting** into one position, which no plan can do until ADR-0051 clause 6 supplies a gate-ownership law — a live store refuses a plan that also declares a compiled producer, so the combination is refused rather than merely absent. Contiguity has no fixture for the same reason. Those cases arrive with the producers they need, and no test notices a producer nobody wrote a case for |
| SOUND-INV-021 | **Built end to end for the key, velocity and bend clauses.** **Since `P08-S002` the binding is per island**: `two_playable_nodes_in_two_islands_of_one_scope_are_bound_apart` puts two uncabled voices in the one voice scope and holds each note's pitch to its own oscillator's slot alone, and the IR's widest expansion to one island's; `two_playable_nodes_in_one_scope_are_refused_and_both_are_named` keeps the refusal where a cable joins the two envelopes. Three fixtures that leaned on the old scope-wide binding — an uncabled envelope beside a sampler fed to the output directly, in `sampler_tests` and `tuning_paths`, and an uncabled gate beside a note source in `controllers` — now cable the played node into its island, with the output still reading the source directly. The boundary types and the prepared tuning are covered by `tuning_tests` — totality over the key range, refusal of an out-of-range key rather than the clamp `synth_core` performs, determinism and a digest that separates two scales, a non-12-tone scale preparing, and the definedness gap recorded as a measurement. **The declarations and the binding** are covered by `note_magnitudes.rs`: a note's key reaching an oscillator the note did not name, asserted by comparing node slots rather than by counting — an expansion writing both magnitudes to the played node has the same length; the same oscillator moved to another scope contributing no magnitude, which is the falsifier for "collect every pitch destination in the plan"; a pitch destination whose scope states no tuning refused by name; two playable nodes in one scope refused with **both** named, beside the same two in two scopes admitted, which is what makes the shared scope rather than the second note target the thing refused; two scopes naming one scale sharing one prepared table and two scales being two; a second scale costing exactly one table in the report's prepared row; a scope given two tunings refused rather than taking the last; and the destination's rate read back from the compiled parameter target, so a caller cannot obtain another timing by choosing another payload. `node.rs`'s `descriptor_destinations_are_sample_positioned` holds the rate and the declaration together for every kind, and `a_playable_kind_declares_no_magnitude_twice` refuses a kind naming one control twice. **The payload reaching the audio** is covered by the same file, and each check is a ratio rather than an inequality, because velocity reaching *something* is not velocity reaching the amplitude: a quarter velocity renders a quarter of the peak; an octave renders twice the zero crossings; and one key under twelve-tone and nineteen-tone renders two pitches, asserted both in the audio and exactly at the plan, since two similar frequencies could cross zero the same number of times. `a_notes_magnitudes_are_in_force_on_the_sample_its_gate_rises` places the note at an offset that is not a multiple of the quantum and reads the ratio over its **own first quantum**, so a magnitude arriving late is caught where the tail would still be right. `a_locate_restores_the_pitch_the_last_note_before_it_carried` covers ADR-0051 clause 1 over the magnitudes: two seeks past two different notes, with automation opening the gate at the destination because ADR-0050 clause 5 cuts every crossing note's own. `admission`'s `admission_stays_linear_in_the_node_count` guards how the two per-scope report figures are *computed*: the obvious form asks each node whether its scope holds a playable node, which is a scan inside a scan and runs twice per compile — and an oversized plan pays it before the `max_nodes` refusal. Measured at 4 096 nodes in release: 479 ms quadratic against 4.5 ms linear, so the test's 400 ms ceiling is two orders of magnitude of headroom rather than a timing comparison. `render_scratch` charges the expansion, over **both** plan shapes — a silent plan writes one control per event and a real voice writes three — and compares the IR figure admission charges against what the plan expands to, so an under-charged scratch fails there rather than by being overrun. Mutations run and caught: a quantum-rate pitch destination; collecting from every node rather than from the scope; sharing one table for two distinct scales; comparing the node instead of the scope in the ambiguity check; dropping the expansion; displacing the magnitudes by one frame; and neutralising the catch-up's magnitude restoration. **The bend clause was built by `P06-S003`**, held by `voice_tests`: `a_bend_moves_one_occurrence_by_its_cents_under_the_semitone_law` (a +100-cent bend on one voice renders exactly what a sample-positioned write of the frequency the law resolves for one semitone renders — the law's own figure, reached by two paths — and differs from the unbent render), `a_bend_reaches_only_the_occurrence_it_names` (two voices, the bent note at half velocity: the render is the bent note alone plus the other alone, so neither the other voice nor the velocity row moved), `a_new_occurrence_on_a_voice_starts_unbent` (the next note on a bent-then-released voice reads its own key's frequency from the oscillator's state), `a_bend_for_a_note_a_steal_ended_is_dropped_and_counted_with_its_release`, `a_bend_naming_no_open_note_is_refused_at_preparation`, `a_bend_of_a_note_that_took_a_voice_is_displaced_with_its_start`; the modulator-in-force case by `a_sample_positioned_write_and_a_notes_pitch_both_reach_the_kernel_composed`, which a single-layer first draft failed; `simulated_ingress`'s `a_live_bend_moves_the_note_it_names_as_the_compiled_one_does` and `a_live_bend_of_a_note_whose_start_is_deferred_waits_with_it` (live and compiled bends render the same samples on a pitched voice, and differ from the unbent render) and `a_live_bend_naming_a_note_the_producer_does_not_hold_is_refused_as_an_orphan`; and `transport_activation`'s `a_bend_of_a_note_opened_before_the_anchor_is_omitted_and_counted`. Five mutations run and caught: a note-on keeping the previous occupant's bend; a bend landing on every row of the note; a bend written as an override rather than the occurrence's layer; a deferred live bend never published; an omitted bend not counted. **One independent read (agy, `gemini-3.8-flash-high`, over the source and over the tests separately; codex out of quota) found one defect and four lesser points, all repaired**: the loop's passes resolved a bend's note from the live registry at pass time, after the same call's releases had been applied, so a bend followed in one call by its note's release moved nothing — the node is resolved once with the target and carried on the due event; a bend waiting with a deferred start took no room and could fail at publication — it is charged as the entry it publishes and refused for want of room; a waiting bend was published without regard to whether its start had been — it waits for the start; a displaced time the clock cannot hold was refused as an orphan — it is refused as past the horizon; and a taken note's bend was counted with its release — it has its own count. The test read found a tautological assertion in the orphan-bend test and a stale heading on this row, both corrected. **Two properties are not covered, and neither is deferred silently.** The order of the two writes *within* one offset is unfalsifiable here — measured, not assumed: moving the magnitudes after the gate fails no test, because a kernel applies every control due at a frame before it writes that frame and the envelope's gate law does not read the velocity. The order is kept because it is the one that stays correct if a kernel ever does. And a digest collision is not constructible, so the content comparison carries that case structurally. **The velocity refusal is unreachable here and says so**: the one playable kind declares a velocity destination, so a scope with a playable node always has one, and `the_velocity_refusal_has_no_constructible_case_in_this_phase` records that rather than leaving an untested branch unexplained. **The lowerer carries a project's own magnitudes**, covered in `pertylizer`'s lowering tests: two songs differing in one field render an octave apart and half a velocity renders half the peak — ratios rather than inequalities, so a lowerer sending a constant would fail them, which is mutation-verified; a placement's transpose is *applied* rather than reported and renders what authoring the transposed pitch renders, also mutation-verified; a transpose that leaves the keyboard falls back to the **authored** pitch, which is what V1's own `sequencer_engine::make_pending_note` does — an earlier revision refused the whole performance on the belief that V1 dropped such a note, and an independent review read the V1 site and refuted it; a persisted transpose that is not a keyboard offset is refused by name **and by value**, before the arithmetic rather than after, because `Semitones` is a transparent `f32` and an infinity overflows `Pitch::transpose` into a panic — mutation-verified against that panic; a saved velocity that is not a number is refused, while an out-of-range one is **not** caught here and the row says so, because `synth_core::Velocity` clamps at deserialization and the substitution happens in the project format's own type; and both pinned corpus cases now render from their own bytes, which is the work list's precondition — "before rendering the first saved pitched note, close P03-R003 with minimum typed pitch and velocity payload semantics" — discharged. What that does **not** close is a parity claim: V1 applies one saved velocity twice, at the envelope's own sensitivity and again at voice output, and V2 applies it as one scale on the envelope, so every arrangement placing a note is marked `UnsupportedScope` and the A/B path refuses to compare it. The composition is Phase 6's, and the work list is explicit that closing `P03-R003` does not decide it; Phase 4 exits carrying it as the named residual `P04-R001`, so Phase 6 inherits it before it builds the law. Four defects an independent review found are covered by their own regressions: a velocity written through the *parameter* path could invert or over-amplify the envelope, so the state is a typed `NoteVelocity` written through its **saturating** constructor — a second constructor beside the refusing one, so the type owns the policy rather than a comment at the assignment — and `2.0`, `-1.0` and `0.25` are asserted to render `1.0`, `0.0` and `0.25`, with the note payload never reaching it because a payload velocity is built through `NoteVelocity::new`; the report's tuning charge counted scopes no note reaches, which the preflight is allowed to **refuse** on, so the charge is computed over the scopes holding a playable node — one function serving both the preflight and the exact report — and `a_plan_is_not_refused_for_a_tuning_no_note_reaches` reproduces the false refusal under a prepared-byte limit between the exact charge and the former bound; the plan's tables are deduplicated by content rather than by digest; and the magnitude range is a typed pair with private fields, so the start-plus-length arithmetic exists once inside `CompiledPlan::note_magnitudes_of` — which takes a `NoteSlot` rather than a bare target, so a slot from another plan is refused instead of yielding an in-bounds slice of unrelated entries. **The composition clause was built by `P06-S004`**, held by `voice_tests`: `the_envelope_scales_its_level_by_v1s_sensitivity_law` (a voice with the envelope's sensitivity at a half and no scaler renders, at half velocity, exactly `1 − 0.5 × (1 − 0.5)` times the full-velocity render, sample for sample, and at a sensitivity of one exactly half) and `a_velocity_scaler_applies_v1s_output_law_after_the_envelope` (the same voice with a scaler at V1's default renders, at half velocity, exactly a quarter of the full-velocity render — the product — and with the scaler's sensitivity at zero the envelope's factor alone). Both are exact comparisons of two renders rather than tolerances, because the formulas are V1's bit for bit and a rounding would be a defect. `node_representation` holds the scaler as the eleventh declared kind with its two controls, and `descriptor_destinations_are_sample_positioned` holds its velocity destination to the sample rate as it holds the envelope's. Bit-identical: EVD-0013's aligned render and the three `quantum_cost` digests reproduce, because every existing fixture authors the envelope's sensitivity at one, where `1 − 1 × (1 − v)` is `v` exactly. **The lowerer's half** is in `pertylizer`'s lowering tests: `v1s_two_sensitivities_compose_to_the_velocity_squared` renders one saved instrument at V1's defaults at full and half velocity and asserts the peak ratio a quarter, which a single scale would fail at a half; `a_single_placed_note_has_no_missing_stages_and_admits_comparison` and `a_saved_instrument_and_song_render_through_v2_and_are_audible` assert no diagnostic names the composition, over one note and over four, while the first now admits comparison after S007 represents the terminating stages; remaining diagnostics on other inputs still exclude a verdict; `the_envelopes_own_sensitivity_lowers_from_vel_sens` authors the envelope's `vel_sens` at zero, with the fixture's amplitude sensitivity also at zero so the scaler is unity, and asserts half the velocity renders the same peak, which a lowerer sending V1's default fails; and `a_saved_notes_own_velocity_reaches_the_render` keeps its half-velocity-half-peak ratio by authoring the fixture's amplitude sensitivity at zero. Four mutations run and caught: the envelope ignoring its sensitivity; the scaler dropping its unity term; the lowerer placing no scaler; and the lowerer sending V1's default in place of the saved `vel_sens`. The earlier residual — Phase 4's `P04-R001`, that V1 applies one saved velocity twice and V2 once — is closed by this. **One tuning through every path is held by `P06-S006`** (`tests/tuning_paths.rs`, with `common::nineteen_tet`): `the_sequenced_offline_and_live_paths_render_one_key_the_same_under_nineteen_tet` (the compiled stream, the offline render over the same events — one quantum of carry apart, as the offline path trims the priming quantum — and the live boundary offering the same edges render key 72 as the same samples under nineteen-tone; the render differs from twelve-tone's; and two keys under nineteen-tone resolve to two frequencies **at the plan**, through `magnitude_value`, and render two pitches over one span — the control a first draft lacked, whose two renders spanned different lengths and crossed zero the same number of times by coincidence, and the one that catches a resolution ignoring the key, since the two tables differ at every key including the reference); `the_observation_tap_reads_the_pitch_the_output_carries_under_nineteen_tet` (the analysis-facing path: a tap on the voice's output, read block by block with nothing dropped, holds exactly the output's samples one quantum of carry earlier, and reads two pitches under the two tunings); `a_locate_restores_the_pitch_through_the_tuning_the_plan_states` (the activation catch-up under the two tunings restores two pitches, and the nineteen-tone one crosses zero at the straight render's rate); `simulated_ingress`' `a_live_note_under_nineteen_tet_reaches_the_same_samples_as_the_compiled_one`; and `sampler_tests`' `the_rate_is_the_scopes_tunings_ratio_under_a_non_twelve_tone_scale` (the sampler's rate is the nineteen-tone table's ratio for key 72 over the root, not an octave). The lowerer states twelve-tone for every saved project, because that is all V1 plays, and per-project selection is Phase 10A's authored model. Mutations run and caught: the catch-up restoring no pitch; the live boundary dropping the offered key; every key resolving to the reference; and the sampler's root resolving through twelve-tone whatever the scope states. **One independent read (agy, `gemini-3.8-flash-high`; codex out of quota) found one real point and four lesser ones, all repaired**: the seek test's name and comments credited the boundary release with lowering the sampler's trigger while `SOUND-INV-026`'s row credits the catch-up's restore — the test is renamed for the behaviour it measures and its comments say which mechanism holds; a helper's doc comment had been split from its function; an assertion message counted twelve steps as nineteen; a doc comment placed a release after the destination it precedes; and two two-tuning comparisons did not first hold the twelve-tone render audible. **One finding is not a defect**: that the tap and the output have equal lengths and the carry assertion must panic — measured, the tap holds one quantum fewer frames than the output, and the test passes as written |
| SOUND-INV-022 | **Built by `P05-S008`; the subscription is `HOST-INV-023`'s and owed to its consumer.** `NodeDeclaration::taps` is the single source: `only_the_monitor_declares_a_tap_and_a_tap_names_an_output_port` holds every kind to no tap but the monitor, the monitor to exactly one on an output port carrying audio, and the catalog's taps to the declaration's. **The plan derives its table from the declarations**: `a_tap_exists_only_through_a_declaration_and_names_the_node_and_port` compiles the same voice with and without a monitor — one tap against none — resolves it by node and port, refuses a node whose kind declares none and a port the monitor declares none on, and reads the tap's region back as the monitor's own scheduled output; its cost is one quantum of the port's layout. **Admitted by count from the same walk**: `admission`'s refusal case for `max_observation_taps` is two monitors against a profile allowing one, refused naming both counts, and the `MaxObservationTaps` row's requested figure is what the table holds (`a_tapped_signal_stays_live_to_the_end_of_the_quantum`). **Passive**: `a_monitor_is_passive_and_its_tap_reads_the_signal_that_passed_through` renders the monitored voice bit-identical to the unmonitored one, and reads the tapped region after a render as exactly the last quantum the caller received, with the following quantum as the control that this is a signal point and not a period; `the_monitor_kernel_passes_its_input_through_in_every_input_state` holds the kernel's patched, in-place and unpatched branches. **ADR-0005 clause 6 has its case**: the arena pins a tapped virtual slot to the end of the schedule, so no later operation writes it and no in-place merge takes it over; the test's control re-runs the assignment unpinned and shows a later gain *would* have reused the region. **The exit gate's fifth bullet** — the same project compiles headless and with observation enabled to the same plan — holds structurally: compilation takes no observation input at all, a tap's presence depends on a declaration alone, and there is no subscription surface to vary. Mutations run and caught: the arena not pinning; the monitor writing silence; the compiler ignoring declared taps; the admitted count not the declarations'; the tap region not remapped through the arena; the catalog presenting no taps; the monitor declaring none; `resolve_tap` ignoring the port. Bit-identical: EVD-0013's aligned render and the three `quantum_cost` digests reproduce. **One independent read found two defects, both repaired**: the exhaustive kind fixture behind the registry test omitted the monitor, so the new kind's preparation, byte accounting, ports and forwarding were never exercised there — it is in the fixture and the declared count is ten; and the tap's byte rate was a raw `u64` on a public row — it is a `QuantumBytes` newtype, a rate its own type so a subscription's admission cannot take it for a byte total. **The subscription over the tap is built by `P05-S009`** (`HOST-INV-023`'s row): the reachable half — admission against the plan's taps, the bounded lossy ring, the per-quantum push after the schedule walk — with the live contract Phase 9's to verify; `PreparedRenderer::tap_block` remains a test-only read of the region itself. The declaration's latency, tail, reset and execution-scope fields are not built: no consumer in this phase reads one, and each is owed to the first that does |
| SOUND-INV-023 | **Built by `P05-S007a`, with the modulation layer's producer owed to Phase 7.** `node::ModulationLaw` is the closed set, one per `ControlSpec`, and `a_declared_control_pairs_its_law_with_its_unit` holds every declared control to the record's pairing — a frequency semitone-additive, a linear amplitude decibel-additive, a level normalized-additive, a gate thresholded because the envelope explicitly supports it — and every note destination to a law that admits a write; `discovery_is_derived_from_the_declarations_admission_reads` holds the catalog's law to the declaration's. **The arithmetic** is `ModulationLaw::resolve` in `render::slot`, and `each_law_resolves_as_adr_0007_states_it` checks every law against the record's figure with a neighbouring law giving a different answer; `every_law_resolves_to_its_base_at_its_identity` is the property the bit-identical renders rest on — `2^0` and `10^0` are exactly one — with the one bit an additive law loses, a negative zero's sign, recorded rather than claimed away. **The composition** is `SlotState`: base, override and modulation, the law, the type's clamp, then `ParameterValue::saturating` for the exponential laws' overflow; `an_override_replaces_the_base_and_leaves_the_modulation_in_force` is clause 2's last sentence on the slot alone. **Every write path reaches a kernel through the slot**, each with its own falsifier in `parameter_slot_tests`: a quantum-rate `apply` (an amplitude override under −20 dB renders a fifth of the unmodulated peak, not one), a sample-positioned `SetParameter` and a note's key through the magnitude expansion (both land exactly doubled under +12 st, read from the oscillator's state), an adopted activation's gate-downs through the same `push_timed_control`, and **the catch-up as an override-layer write** — `an_activations_catch_up_is_an_override_write_and_keeps_the_modulation_in_force` seeks past a note under +12 st and reads the restored A4 doubled, which a catch-up writing the flattened figure into state would fail. The gate's law is checked at the kernel: a caller's 0.3 releases and 0.6 holds, and what the envelope holds is exactly the boolean. **A kernel composes nothing, by scan**: `a_kernel_composes_nothing_and_the_law_is_applied_in_one_place` refuses the law, the slot, the composition call and both exponentials in `node/kernels.rs`, with the slot file as the control that those names exist, and walks the crate for exactly one definition of the law's arithmetic; the slot module is in the purity scan's region, `exp2`, `powf` and `clamp` are on its allowlist with their reasons, and every `clamp` in the region is held to two literal bounds. **Refusal at admission** is the compiler giving a not-modulatable control no slot and no address, and a note destination on such a control refusing the plan by name (`DestinationWithoutSlot`); no declared control is not-modulatable, so that branch is built but unexercised and the declaration test is what keeps it unreachable. Mutations run and caught: `apply` handing state the caller's value; `push_timed_control` bypassing the slot; an override that does not land; a prepared slot starting at zero rather than its identity; the catch-up falling back to zero rather than the row's base; the compiled base being the declared default rather than the prepared value; the semitone law dividing by six; the gate declared not-modulatable; a kernel calling `exp2`; the catalog presenting a fixed law; a note's gate and a magnitude each resolving to the neighbouring slot. Bit-identical after the rewiring: EVD-0013's aligned render and all three `quantum_cost` digests reproduce, which is the identity property above seen end to end. **One independent read found four defects, all repaired**: the slots the renderer allocates were not in `mutable_state_bytes`, so a profile limit between the reported and the actual figure admitted a plan that allocated past it — `slot_payload_bytes` now charges one `SlotState` per writable control into that row, and `the_slots_the_renderer_holds_are_charged_to_the_mutable_state_row` holds the row to one record per scheduled record plus exactly what preparation holds; the note-destination binder resolved each destination by a search over the target table, quadratic in the node count for a scope of many pitch destinations and run before the exact budget refusal — it now indexes the table once, and a node's own note control is found among its own slots; the catch-up share counted every declared control while a not-modulatable one compiles to no target, overstating the batch — the count now applies the same `admits_writes` filter; and the slot held its base, override and sum as raw floats, erasing the parameter value's finite invariant and the sum's unit — they are a `ParameterValue`, an `Option<ParameterValue>` and a `ModulationSum` newtype now, with the raw arithmetic confined to `resolve`. **Owed**: the modulation sum's producer (Phase 7), the controller layer (built by `P07-S004` below), and `SOUND-INV-024`'s segment (`P05-S007b`) **`P07-S002a`'s controls** are held in `tests/modulation.rs` on rendered bits against the node alone written the composed value at every boundary: `an_lfo_on_the_filters_cutoff_is_the_filter_driven_by_the_composed_corner_at_each_boundary` (two octaves of sweep, with the unmodulated control), `an_lfo_on_the_filters_resonance_is_the_filter_driven_by_the_composed_quality`, `an_lfo_on_the_envelopes_attack_and_sustain_is_the_envelope_driven_at_each_boundary` (three notes, the attack read where each gate rises and the sustain where it is held), `a_corner_with_no_usable_filter_holds_the_coefficients_in_force` (two hundred semitones past Nyquist and a quality below zero both render the unmodulated filter, finite), `a_duration_moved_below_zero_is_an_instant_segment`, and `the_filter_and_the_envelope_are_discoverable_with_their_new_controls`. The evidence digests reproduce, since an unmodulated plan reads the prepared coefficients and converts its durations to the frames preparation counted. **`P07-S002b`'s lowering** is held in `pertylizer`'s lowering tests: `a_step_lane_lowers_to_v1s_emissions_and_a_restore_at_the_songs_end` (two emissions in the control's unit through V1's descriptor, the restore of the prepared base at the song's end, and the render bit-identical to the same plan given those writes by hand beside its own note edges, with the unautomated render as the control), `a_linear_lane_emits_v1s_staircase_through_v1s_curve` (960 emissions of a full-pattern ramp, each `value_at`'s value at its tick and each past the sequencer's threshold from the last), `two_writers_on_one_target_at_one_sample_are_refused_by_name` (overlapping placements refused naming both patterns and the target; end-to-end placements, a `Clip` placement whose lane ends with its pattern, two targets at once, and two lanes on one target inside one pattern), `a_lane_runs_where_v1_runs_it_and_another_instruments_lane_is_skipped`, `a_lane_on_a_module_the_patch_lacks_is_v1s_no_op` (bit-identical to the unautomated render, and the peak agreeing from the saved modules alone), `each_instrument_parameter_lane_reaches_its_control`, `the_lane_classes_v2_does_not_carry_are_refused_by_name`, `the_declared_event_peak_counts_the_lane_writes` (three writes in one window, the restore counted beside a release), `a_lane_lands_on_the_lowest_module_of_its_type_as_v1_resolves_it`, `two_writers_landing_on_one_sample_from_disjoint_ticks_are_refused` (8 kHz at 1000 BPM, with the successor one tick later, and one lane emitting twice on one frame, as the controls) and `an_automation_walk_past_the_tick_bound_is_refused_by_name` (one tick past the bound refused, the bound itself lowering). Mutations run and caught: emitting every tick; a move of exactly the threshold emitting; no restore; the restore at the start; conflict on adjacency; conflict ignoring the target; a `Clip` lane running past its pattern; every lane declared; the raw lane value in place of V1's denormalization; the last module of a type; the resonance clamp dropped; the peak omitting the restores, or the writes; a muted track's lanes skipped; another instrument's lane lowered; a write one quantum late; the sample-collision check dropped, or ignoring the writer; the tick bound dropped; inert lanes kept for the conflict check. **One independent read (codex, `gpt-6-astra`) found three defects, all repaired**: the tick walk ran before any bound and a long valid placement could stall preparation — it is bounded in ticks and refused by name first; two overlapping lanes on a module the patch lacks were refused although both are V1's no-op — inert lanes are dropped before the conflict check; and two lanes disjoint in ticks could land on one sample at a low rate and a high tempo, where the second silently won — the collision is refused where the positions are known. **`P07-S003`'s lowering** puts V1's Mod Matrix slots and Mod Grid targets on `SOUND-INV-027`'s edge — the corpus's `CORPUS-0003` lowers to one edge of `0.7 × 48` semitones from a voice-scope LFO into the filter's cutoff, and a global Mod Grid LFO into a module-backed target to a global-scope node and an edge, each edge marked for the timing the corpus calls an intentional correction — held in `pertylizer`'s lowering tests, which the lowering specification's `LOWER-INV-004` row names; nothing in this crate changed **`P07-S004`** is held by `tests/controllers.rs`: replacement and clear over changing automation at off-boundary positions, bipolar and unipolar rejection, own-note source values at two voices, occurrence reuse and release velocity, source-scope refusal, controller catch-up under four partitions, note-source reset on seek, source modulation against a sine driven by the resolved frequency, live/compiled equality across deferred starts without coalescing, and ingress exhaustion with release capacity retained. `parameter_slot` holds replacement over simultaneous modulation and expression. |
| SOUND-INV-024 | **Built by `P05-S007b`; `P05-R001` closed by ADR-0104 Stage 5 (`VoiceAmplifier` `VOICE_AMPLIFIER_LEVEL` declares `Smoothing::Quantum`).** `Smoothing` is the per-parameter policy on `ControlSpec`, `None` or one quantum; `a_declared_control_pairs_its_law_with_its_unit` holds every gate and every `ControlRate::Sample` destination to `None`, and the catalog presents the policy beside the law. **The segment** is `SlotState`'s current value, target, add-per-frame and remaining count: a resolved value is the target, `retarget` fixes the add from the **current** value, and `advance` writes one quantum of values — one add per frame, with the segment's last frame assigned the target exactly — into the slot's buffer before any kernel runs, in the one loop in `render/hot.rs` that moves a segment. **The kernel reads per frame**: `NodeIo::ramps` is the node's quantum-rate control buffers in declaration order, `ramp_of` names one, and the sine, sawtooth, and voice amplifier read their amplitude/level from it on every frame; the `Sine` and `Saw` state variants lost their amplitude field, `NodeState::set_control` is gone, and the stored base a slot starts from is `kernels::authored_value`'s read of the prepared record. `parameter_slot_tests` holds each clause: `a_segment_reads_past_its_start_on_its_first_frame_and_exactly_its_target_on_its_last` (first frame one tenth of the way over ten frames, monotone, last frame `== 1.0` by bits, later frames held, and a `None` policy a step on its first frame); `a_retarget_mid_segment_continues_from_the_current_value_not_the_previous_target` (halfway toward one, a write of zero starts from a half and reaches zero exactly); `the_kernel_reads_the_segment_per_frame_and_a_step_policy_renders_as_before` (through the renderer: under the seam's one-quantum policy every frame of the write's quantum is the stepped render scaled by `(k + 1) / 64`, and from the next quantum on the two renders are identical — the phase untouched by the per-frame read); `a_seeded_slot_takes_its_next_write_as_a_step_whatever_its_policy` and `an_activation_never_ramps_even_under_a_smoothing_policy` (adoption seeds every slot, the catch-up's write lands in force on the first quantum the new mapping governs, and the seed is spent by that one write). A gate and a pitch destination are unsmoothed by declaration and land as timed controls at their render position, which `SOUND-INV-016`'s and `SOUND-INV-021`'s tests already hold. **Charged**: one quantum of `f32` per quantum-rate writable control, in `slot_bytes` beside the slot itself, and `the_slots_the_renderer_holds_are_charged_to_the_mutable_state_row` compares it with what preparation holds. The purity scan covers the advance and the read: `advance`, `retarget` and `seed` are defined in the region, `ramp_of` in the kernel file, and `Option::or` and `slice::last` are on the allowlist with their reason. Mutations run and caught are listed in the slice's commit. Bit-identical: EVD-0013's aligned render and the three `quantum_cost` digests reproduce, which is what a zero-frame segment reproducing every step means. **One independent read found three defects, all repaired**: the two `usize` index tables preparation allocates beside the buffers — a buffer offset per slot and a per-node run table — were not in `mutable_state_bytes`, so a plan admitted at its ceiling allocated past it — they are charged now, the offset with its slot and the run table per scheduled record plus a terminator, and the charge test holds both against what is held; the increment's endpoint subtraction could overflow for two legal finite values of opposite sign, making the first advance saturate to the target instead of ramping — it is computed in `f64` and narrowed once divided; and the EVD-0009/0010 harnesses fed their hand-built sine a unity ramp while the fixture authors `0.8`, so their arm-against-renderer comparisons were of two signals — each harness now seeds its ramp from the prepared record. Running them to confirm that showed both had been panicking at admission since `SOUND-INV-021` — their voice scope named no tuning, and the gate compiles examples without running them — so their fixtures now declare one, and both run to completion with their arm checks passing. **Decided 2026-09-05 / closed in ADR-0104 Stage 5 (`P05-R001`):** `VoiceAmplifier`'s `VOICE_AMPLIFIER_LEVEL` is the first declared `Smoothing::Quantum` parameter, verified against the pre-declared A/B falsifier in `tests/output_stages.rs` (`p05_r001_voice_amplifier_level_quantum_smoothing_passes_predeclared_falsifier`: `Smoothing::None` fails at `-31.43 dB` HF energy and `6.604x` peak delta; `Smoothing::Quantum` passes at `-60.59 dB`, `0.866x`, and bit-for-bit equality across host block sizes `37, 64, 256, 512`), closing `P05-R001`. Oscillator amplitudes and mix channel faders remain `Smoothing::None` (V1 parity). **Owed**: nothing of this invariant to a later slice |
| SOUND-INV-025 | **Built by `P06-S001`.** `voice_tests` (in-crate, to read the state table and the prepared records) holds each clause against a four-voice plan: `two_overlapping_notes_render_as_the_sum_of_two_single_note_renders` (sample for sample, and louder than either alone), `a_release_ends_its_own_voice_and_no_other` (after the second note's release the render **is** the first note alone, bit for bit), `a_release_of_a_key_ends_the_newest_open_note_on_that_key` (two notes on one key, the softer struck second; the one release leaves the first, which ending the oldest would not), `each_note_lands_on_its_own_instance_and_the_rest_stay_at_rest` (two keys' frequencies and two held gates on two instances, the prepared frequency and a released gate on the other two, read from the kernels' state), `a_parameter_write_to_a_voice_scope_control_reaches_every_instance` and `a_quantum_rate_write_to_a_voice_scope_control_reaches_every_instance` (a gate write and an amplitude write on four voices render four times the one-voice render of the same writes, on the sample-positioned and the quantum-rate path), `a_quantum_full_of_fanned_out_writes_has_room_in_the_control_scratch` (the compiled share's worth of gate writes in one quantum on sixteen voices: every instance's run fits, where a scratch sized on a note-on's expansion drops the trailing runs without a word), `the_preflight_arena_bound_covers_a_voiced_plans_exact_arena` (a plan refused on its voice count carries the preflight's scratch row, and that bound is not below what lowering the same plan takes), `prepared_data_is_shared_and_state_is_per_instance` (twelve node steps over three prepared records plus the sum's four, sixteen rows and four addresses, the prepared row grown by the sum's DSP records and every added step's input bindings, the mutable row equal to what preparation holds), `a_plan_with_one_simultaneous_note_has_one_instance_and_no_voice_sum`, and `the_voice_count_is_admitted_as_derived_from_the_producers` (`LimitExceeded` names `MaxActiveVoices`, the derived four and the profile's two). `note_identity`'s `two_voices` fixture — a voice-scope chain feeding an instrument-scope amplifier, sixteen indices — is the cross-scope case: its releases interleaved across the two nodes each end their own note, which is the consumer outside the scope reading the sum rather than instance 0. `admission`'s `an_output_declared_in_the_voice_scope_is_refused` names the refusal and admits the same plan with a global output; `transport_activation`'s `a_release_across_the_anchor_pairs_by_key_and_not_by_node` (key A before the destination, key B after it on the same node, A's release after B's note-on: the release is the omitted crossing one and B's pair is stamped, where a walk keyed by node alone refused the activation as unmatched) and `a_loops_crossing_release_closes_its_own_key_and_not_a_note_open_inside` (a producer admitted two, a loop whose pass holds three: refused on the loop's own rule, where a walk keyed by node alone let the crossing release close another key's note and admitted a loop whose first wrap over-emits); `scratch_tests`' `the_fan_out_width_is_the_voice_count_only_where_a_voice_control_is_sample_positioned` (one for a voice scope with no sample-positioned control at every polyphony, the voice count for the real voice, and the IR's figure equal to the plan's); and `tap_tests` holds each tap row to its own instance's step and that step's region. The purity scan covers `accumulate`, `voice_row` and the fan-out, with `then_some` on the allowlist with its reason. Bit-identical: EVD-0013's aligned render and the three `quantum_cost` digests reproduce, after the repairs as before them. **Seventeen mutations run and caught**: every note routed to instance 0; a quantum-rate write reaching the first row only; a sample-positioned write likewise; the accumulate adding nothing; the sum skipping instance 0; rows claiming one instance; the instance count not floored at one; state records not per instance; a release ignoring the key; a release ending the oldest of one key; the derived count not admitted; the fanned-out write not charged; a tap row naming instance 0's step; the fan-out width always the voice count; the depth table ignoring the key; the arena bound counting each node once; an output in the voice scope admitted. **One independent read found eight defects, all repaired**: the activation walk's history and suffix depths, and the loop's before and inside depths, were kept per node while the release rule had become per node and key — a release of a key opened before the anchor could be absorbed by a key opened after it and the activation refused as unmatched, and a loop's crossing release could close another key's note and undercount the pass — they are one `NoteDepths` table per `(slot, key)` now; an `Output` in the voice scope was accepted and read one instance, silently dropping the others — refused at validation as `OutputInVoiceScope`; the preflight arena bound counted each authored node's region once where every instance writes one — it counts scheduled records now; the timed-control scratch was charged `N` writes per event for every plan, refusing or over-allocating a plan whose voice scope has no sample-positioned control — the width is the widest `ControlRate::Sample` group's instance count, derived on both sides and held equal; every tap row named instance 0's step; the sum-source membership test was a linear scan per voice node over a sorted list — a binary search now; and the target's instance count was a bare `u32` — it is a `VoiceCount`. **`P06-S002` built the compiled path's stealing**, held by `voice_tests` against sample-exact oracles built from single-note renders: `a_full_producer_takes_the_oldest_voice_fades_it_and_starts_the_new_note_when_the_fade_ends` (two voices held, a third note: the oldest fades over 128 frames by the sum kernel's own gain, the other plays on, and the new note is the note rendered from time zero on a fresh stream shifted to where the fade completes — the reset voice's oscillator restarts at phase zero, which a note rendered alone at that position would not; the taken note's release counted once), `the_taken_voice_is_reset_so_the_new_note_attacks_from_silence` (the same under a 10 ms attack, where an un-reset envelope would hold full level), `a_same_note_policy_retriggers_the_held_key_at_once_and_without_a_fade` (the held key's voice carries the new velocity from the new note's own position), `a_same_note_policy_takes_the_newest_held_note_of_the_key` (two held notes on one key: the newer is taken), `a_one_voice_stealing_plan_sums_its_single_voice_so_the_fade_has_a_step`, `a_plan_declaring_no_stealing_refuses_a_full_producer_as_before` (the minter's over-emission, at the third note), `a_steal_whose_expansion_overruns_the_compiled_share_is_refused_at_preparation` (the share's worth of writes where the reset and the new note land: the source admits, preparation refuses by name), `the_steal_expansion_is_derived_alike_from_the_ir_and_the_plan`; `node`'s `every_declared_control_is_below_the_reserved_floor`; and `transport_activation`'s `a_history_that_steals_builds_and_counts_the_taken_notes_release` (a stealing history is not an over-emission; the taken note's release is counted, the crossing ones omitted). Bit-identical under `None`: EVD-0013's aligned render and the three `quantum_cost` digests reproduce, and the sum kernels take their old loop when no fade is in force. `a_note_shorter_than_the_fade_still_starts_and_ends_on_the_voice_it_took` and `an_oldest_policy_fades_a_taken_voice_even_when_the_keys_match` hold the displaced release and the policy's shape; `transport_activation`'s `a_loops_repeating_pass_charges_a_steals_expansion_where_it_lands` holds the loop's density rule to the expansion. **`P06-S002b` built the live boundary's steal**, held by `simulated_ingress` to the compiled path bit for bit: `a_live_note_on_into_a_full_producer_steals_as_the_compiled_one_does` (the same three notes offered live and stated compiled render the same samples; the taken note's release is counted once at the boundary and no orphan is reported), `a_live_release_offered_while_the_start_is_pending_is_displaced_with_it` (a note shorter than the fade keeps its length on both paths and is silent after its displaced release), `a_live_same_note_retrigger_matches_the_compiled_one`, and `a_live_producer_declaring_no_stealing_still_drops_the_note_on_by_name` (under `None` the hold runs out with the voices and the drop names it, as before). The simulated source is still written at one site, `envelope_for`, which the scan holds. `a_voice_taken_twice_before_its_first_victims_release_counts_every_release_and_leaks_no_hold` (five notes on two voices, every release counted, the next note-on finding a hold), `a_live_note_arriving_while_a_taken_voice_waits_to_start_takes_the_other_voice`, `a_live_note_on_finding_every_voice_waiting_to_start_is_dropped_by_name`; and on the compiled path `voice_tests`' `a_voice_waiting_to_start_is_not_taken_and_a_released_one_stays_committed_to_its_tail` (read from the stamped events: the second fade names the started voice, and no start lands on the committed index) and `a_note_on_finding_every_voice_waiting_to_start_is_an_over_emission`. **Nine mutations run and caught** at the boundary and in the book: the newest voice taken; a pending note's release not displaced; a taken note's release treated as an orphan; the deferred start never published; a waiting or ending voice eligible in the book; a released index freed at its authored position; the boundary freeing a deferred note's index at the offer; the boundary taking a waiting voice; a second victim on one voice overwriting the first. **One independent read (agy, `gemini-3.8-flash-high`; codex out of quota) found three defects, all repaired, and made two observations that were not defects**: a voice whose start was pending was refused as a victim only while the record lived, and the record lived forever once the note had started with no release yet — the record now lives until the release is published and says whether the voice has started; a note released while its start was pending had its index freed at the offer, so a later note could mint onto a voice whose deferred start then clobbered it — the index is freed when the displaced release lands, by a sweep at the next offer, and the compiled path had the same hole in the minter, closed by deferring its releases likewise; a voice taken twice before its first occupant's release lost that occupant's record, so the release became an orphan and its hold leaked — taken notes are recorded per reservation, with an evicting list for those whose hold went with the voice. Not defects: the deferred records are indexed by the identity's index into a table sized by the whole partition, which the disjoint ranges make exact; and the ring's room is charged for what waits outside it by design, now as the two live-class entries a start publishes. **Ten more mutations run and caught**: the steal taking the newest voice; `SameNote` taking the oldest of the key; the fade never decaying; the envelope ignoring the reset; a release after a steal not counted; the expansion not charged to the share; the history refusing instead of stealing; the taken-in note's release left at its authored position; the repeating pass charging the authored position alone; `Oldest` retriggering a shared key. **One independent read (agy, `gemini-3.8-flash-high`, over the source and over the tests and specifications separately; codex was out of quota) found five defects, all repaired**: a note taking a voice by fade-then-start had its release left at its authored position, so a note shorter than the fade was released before it started and never ended — its release is displaced with its start; the loop's repeating pass charged a stealing note-on at its authored position only — it charges the reset and the delayed start where they land, and the displaced release; a fade or reset's instance index was taken from the identity unchecked — it is bounded as `voice_row` bounds a note's; a fade naming no live note was released silently — it is counted as an orphan; and two doc comments had been attached to the wrong functions. Two of its findings were not defects and are recorded as such: the scheduler's per-quantum figure is the plan's compiled share rather than a measure of the input stream, so the expansion cannot outgrow it once the stamped positions pass the share check; and the `SameNote` test's ending — the taken note's release ending the taking note — is the compiled stream's key-pairing rule, now stated in the invariant above, not the identity clause's violation, though the test's own comment had explained it wrongly and is corrected. **Owed**: `P04-R001`'s velocity composition, which lands on the per-instance velocity row this slice made **Determinism under pressure is held by `P06-S007`** (`tests/determinism.rs`), the phase's exit evidence: five overlapping notes on a two-voice plan under the oldest-voice policy, where the third, fourth and fifth note-ons each take a voice while the previous victim's fade still runs, then every release, then a sixth note once every voice is free. `a_polyphonic_render_under_stealing_pressure_is_bit_identical_run_to_run_and_across_partitions` renders it twice — the second time from a freshly compiled plan, so preparation is inside the claim — and under four host partitions — one call, the harness's block, the quantum, and an uneven one — and holds every render to the first by bits, with the scheduler's count of releases after a steal (three) equal in each; `the_offline_render_under_stealing_pressure_is_the_compiled_streams_render` holds the offline render to the compiled stream one priming quantum apart, and to itself; `the_live_boundary_under_stealing_pressure_is_bit_identical_run_to_run_and_to_the_compiled_stream` holds the same edges offered live to the compiled render by bits, with the boundary's count of releases after a steal equal to the scheduler's, and a second live run to the first. Every comparison is of bit patterns, not values, so a `-0.0` against a `0.0` fails. Three mutations run and caught: the offline render keeping its priming quantum; a sine's initial phase taken from a process-wide counter where the renderer initialises its states — which every render performs, so it fails all three; the offline and live tests also hold the stream audible and its steal count at three, so neither passes on silence or on a render that ignored the pressure; and the live boundary counting no release after a steal. **The gate's "fixed project seed" is not held**: nothing in V2 consumes randomness, no node kind carries a seed, and what a seed is belongs to Phase 7's ADR-0008 — the exit review carries the clause as a named residual rather than claiming it, as Phase 5 carried the digest clause as `P05-R002` |
| SOUND-INV-026 | **Built by `P06-S005`.** `sampler_tests` (in-crate) holds every playback clause as an **exact** comparison of a render against an oracle written from V1's law in the test: `a_note_at_the_root_plays_the_sample_at_its_recorded_rate_and_fades_on_release` (rate one at the root, then V1's 512-frame linear fade from the off edge, then silence); `a_key_above_the_root_reads_at_v1s_frequency_ratio` (a fifth above, a non-dyadic ratio computed as V1's `f64::from(played_f32) / f64::from(root_f32)`, every fractional position read by V1's two taps); `a_fine_tune_scales_the_rate_by_v1s_factor` (`2^(50 / 1200)` at the root); `a_stereo_sample_is_summed_to_mono_as_v1_sums_it` (per-channel reads halved); `one_shot_ignores_the_off_edge_and_plays_the_region_out`; `loop_mode_repeats_the_loop_while_held_and_fades_on_release_still_looping` (a whole tone above the root so every position is fractional and the second tap's wrap into the loop's start carries weight — at integer positions a clamp there is invisible, which a first draft of the test could not see); `a_start_offset_seeks_into_the_region_as_v1_does` (a quarter in, and `0.0005` under V1's threshold seeking nowhere); `velocity_scales_the_output_under_v1s_law` (three sensitivity–velocity pairs, the envelope's own sensitivity at zero so the sampler's factor is isolated); `the_second_note_on_the_voice_restarts_the_read`; `the_kernel_alone_plays_from_the_on_edge` (the kernel against hand-built controls, apart from the renderer, its whole quantum at half velocity); `a_regions_start_is_where_the_read_and_the_offset_begin` (a region from frame 1000, with and without an offset); `a_sample_at_another_rate_and_loop_mode_without_a_loop_are_refused_by_name`; `a_sample_no_sampler_reaches_is_not_prepared_into_the_plan`. The three tail tests feed the sampler to the output past the envelope-driven amplifier, because a transparent envelope with a zero release silences exactly the tail under test — an envelope shaping the sampler's fade is the ordinary voice and is not what those tests measure. The model and its refusals: `a_note_outside_the_zone_plays_nothing_and_is_counted` (a key above the range and a velocity below it, each silent and each counted once in `notes_outside_zone`, beside a note inside that sounds and counts nothing); `a_map_of_two_zones_and_a_direction_not_built_are_refused_by_name` (both variants, by name); `a_region_past_the_sample_and_a_dangling_reference_are_refused_at_construction` (a region one frame past the sample, a zone naming no sample, a sampler naming no map, a loop leaving its region, an empty region, an inverted key range, a non-finite sample and a ragged stereo buffer); `equal_samples_are_held_once_and_the_charge_is_what_the_plan_holds` (two IR references with equal content are one plan entry, the second reference plays, and `GraphIr::sample_bytes` equals the entry's bytes plus one slot); `a_note_sent_to_the_sampler_itself_is_refused` (no note slot resolves for it while the envelope's does). `tuning_tests`' `the_twelve_tone_table_is_v1s_formula_bit_for_bit` holds every key of the prepared table equal to V1's `Hertz::from_midi` by bits, which is what makes the rate V1's ratio exactly rather than within a rounding. `node.rs`'s registry tests hold the sampler as the twelfth declared kind, its five controls paired with their laws, its three destinations sample-positioned by `descriptor_destinations_are_sample_positioned`, and its record prepared against a one-sample fixture; `node_representation` and `graph_validation` carry it in their catalogs. `render_loop_purity` covers the kernel and the four names the loop now reaches — the plan's sample table, a region's start, a frame's index and the outside-zone counter — each justified on the allowlist. Bit-identical: EVD-0013's aligned render and the three `quantum_cost` digests reproduce; no existing fixture holds a sampler or a trigger, and the adoption queue's wider allocation changes no sample. Sixteen mutations run and caught: the rate dropping the fine-tune factor; the second tap clamping at the loop's end instead of wrapping; a stereo sample summed rather than halved; the off edge starting no fade; the start offset ignoring V1's threshold; a release writing no off edge to the trigger; the trigger ignoring the zone's ranges; the sample table not deduplicated; the sample charge omitting the slots; the root frequency never filled; one-shot honouring the off edge; the loop stopping once the fade starts; a map of several zones playing its first; a direction not built playing forwards; the velocity law dropping its unity term; and an unmatched note not counted — and three after the read: a sample at another rate admitted, `Loop` without a loop played as `Sustain`, and every IR sample prepared whether reached or not. **A sampler under a seek is held by `P06-S006`** (`tuning_paths`' `a_seek_past_a_sounding_sampler_note_silences_it_from_the_boundary`, named for the behaviour it measures rather than for a mechanism: the sampler feeds the output directly, sounds before the seek and still sounds late in a render with no seek, and is silent from the boundary quantum plus the carry plus V1's fade). Four combined mutations establish the mechanism rather than assume it: on the compiled path the trigger of a crossing note is lowered by the **catch-up's restore of every target** — the value table carries no on edge for a trigger, because `write_magnitudes` skips it, so the restore writes the trigger's authored zero — and removing both explicit sites changes nothing; if the catch-up is made to carry the on edge, the `gate_rows` extension is what cuts it (removing that site then fails the test) while the adoption's trigger gate-downs do not fire for a compiled crossing note at all — they serve **live** notes, which ADR-0050 clause 8 keeps out of an activation's scope, so that site is read against the gate's own adoption path and not measured. The outside-zone count is taken where the renderer expands the note-on into its writes — the pass that holds the key, the velocity and the prepared record, and decides through the zone's two ranges without any frequency — rather than in the resolve step, which holds the identity alone; the kernel, which sees only controls, decides nothing about the zone. **One independent read (agy, `gemini-3.8-flash-high`, over the source and over the tests and records separately; codex out of quota) found two defects in the code and two contract holes in the records, all repaired**: every IR sample was prepared into the plan whether a sampler reached it or not, while the charge counted only the reached ones — the table is built over the reached set now, and `a_sample_no_sampler_reaches_is_not_prepared_into_the_plan` holds the two together; the sampler's state record was charged a field the state does not hold — removed; a sample recorded at another rate was carried and never compared — refused by name; and `Loop` over a zone with no loop fell back to `Sustain` — refused by name. The read also asked for the kernel-alone test to decode the velocity control and check its whole quantum, and for a region whose start is not zero, which `a_regions_start_is_where_the_read_and_the_offset_begin` supplies. **Three of its findings are not defects and are recorded as such**: that a release's trigger rows are addressed by the identity's index rather than by a voice index — since `P06-S001` the identity index *is* the voice instance, and every magnitude write in the loop addresses rows the same way; that the widened adoption queue's charge has no test — `render_scratch`'s `check_one` compares `timed_control_scratch_bytes` against `PreparedRenderer::control_scratch_bytes`, which sums the adoption queue with the scratch, and both changed together; and that the outside-zone count would need a frequency converted back to a key — it is decided where the key is, as the sentence before this one now says |
| SOUND-INV-027 | **Built by `P07-S001`.** `tests/modulation.rs` holds the edge on rendered bits against an oracle of two renders without an edge — the LFO's own frames read through an amplifier over a constant, and the sine alone driven by a positioned write at every boundary carrying the value the slot composes from that frame: `an_lfo_on_the_frequency_is_the_sine_driven_by_the_composed_value_at_each_boundary` (with its zero-depth and no-edge controls), `two_edges_into_one_parameter_sum_in_the_laws_units`, `an_override_written_under_an_edge_keeps_the_modulation_in_force`, `an_edge_into_a_quantum_rate_parameter_retargets_its_segment_at_the_boundary`, `a_modulated_render_is_the_same_bits_under_every_host_partition` (four partitions), `a_source_modulating_another_sources_rate_is_composed_before_that_source_runs` (the pre-pass order, and +12 semitones on a source's rate held to that source at twice its rate), `a_voice_scope_source_is_instantiated_per_voice_and_an_outer_one_is_shared` (two source steps reading two buffers against one step read twice, and two voices held to twice one), `the_pre_pass_holds_the_sources_and_every_composition_ahead_of_the_main_walk`, `a_plan_without_an_edge_has_no_pre_pass`, `the_charges_derive_alike_from_the_ir_and_the_plan_and_cover_what_is_held`, `edges_into_a_voice_parameter_are_admitted_as_slots_per_voice`, and one refusal test per rule: the unit, the unknown parameter, the audio source, the envelope as a source, the unknown port, the scope crossing both ways, the two random shapes, the cycle, and the two IR-construction refusals; `admission`'s refusal case for `ModMatrixSlotsPerVoice`. Since `P07-S003` the lowering specification puts V1's Mod Matrix slots and Mod Grid targets on this edge, at V1's per-target scale as the depth. In-crate, `modulation_tests` holds the kernel's four shapes at the quarter points of one period against V1's arithmetic, the unipolar fold and the depth, the phase offset surviving a reset, the rate read per frame, the random arms writing silence, `a_modulated_row_advances_once_per_quantum_after_its_composition` (a two-quantum segment on a modulated depth, read through an amplifier, climbing by halves rather than reaching its target in one quantum), `a_steal_resets_the_taken_voices_modulator_and_leaves_the_others` (against a no-steal control whose two instances agree), and the offline render held to the scheduler's one priming quantum apart. Bit-identical: EVD-0013's aligned render and the three `quantum_cost` digests reproduce, since a plan with no edge has no pre-pass. The two-voice test found a pre-existing defect: the renderer laid a node's ramp buffers out in target-table order, which since `P06-S001` interleaves instances, so an instance with two quantum-rate controls read another instance's buffer — the layout is per node now, and the steal test's no-steal control holds the two instances equal |
| SOUND-INV-019 | `tempo.rs`: a beat's exact frame at a constant tempo; a step holding the old tempo up to its change; a half-frame position rounding away from zero rather than truncating; a position being the stored prefix plus its own offset, and independent of what was asked before it; a tick past exact integer range refused rather than answered; and the ramp's own nine — an equal-endpoint ramp equal to a step bit for bit, falsified by the ramp recomputing the shared linear term; a ramp lasting its beats times the mean of its two periods, asserted as the corpus fixture's exact 48 000 frames and explicitly not V1's 44 361, falsified by the quadratic term's sign and by treating every change as a ramp; positions non-decreasing across steep ramps in both directions over adjacent ticks in four sampled windows, falsified by that same sign; a tempo whose period overflows refused at construction, and a 6000-to-`1e100` BPM ramp reporting a real tempo one tick before its end, falsified separately by dropping the period check and by either rejected interpolation form; chained ramps each reaching the next declared tempo with a continuous junction, falsified by pointing a ramp at the last one; a trailing ramp behaving as a step, falsified by giving it a degenerate destination; and the reported tempo being the reciprocal of the interpolated period rather than a straight line between two tempo numbers, falsified by reporting the declared tempo. The standing source scan covers the five functions the law reaches **and is closed under calls**: every call those bodies make must be to one of the five or to a named arithmetic or accessor method, and no allowlisted name may itself be a function this module defines — so a transcendental can hide neither in an unfollowed helper nor behind an allowlisted name, both mutation-verified. It strips comments and attributes but not a line holding a quote, and that exemption is checked directly, since the module's own source cannot exercise it |
| Node arithmetic and preparation | `voice_nodes`, internal kernel tests |
| SOUND-INV-031 | **Built by `P08-S001`.** `tests/mix_channel.rs`: `a_channel_scales_each_side_by_the_fader_and_v1s_pan_law_bit_for_bit` and `a_channel_at_unity_and_centre_is_v1s_centre_coefficient_and_not_neutral` compare every rendered frame's bits against an oracle formed from `synth_core::Gain::from_pan` as `mix_channel_busses` forms it; `a_plan_with_no_channel_widens_a_mono_source_as_before` holds the no-channel shape and `layout_baseline` its digests; `two_sources_through_one_sum_render_the_sum_of_each_alone_exactly`, `a_sum_above_full_scale_is_preserved_in_float` and `a_summed_port_adds_its_cables_in_ascending_source_identity` hold the sum exact, unclamped and identity-ordered (three cables whose float sum depends on the order, connected both ways); `a_mute_silences_the_channel_from_the_sample_it_lands_on_and_releases_from_its_own` places the mute and its release mid-quantum; `a_fader_write_an_edge_and_a_script_compose_in_the_one_slot_under_the_decibel_law` holds an override, a held LFO edge and a script edge to `SOUND-INV-023`'s order with the write-alone render as its control; `a_channel_count_over_the_profile_is_refused_by_name_and_counted_from_the_plan` reads the report's row and the minted identities, and `admission`'s table case refuses two channels under a profile of one; `fan_in_into_a_port_that_does_not_declare_it_is_still_refused`; `a_channelled_render_is_the_same_bits_under_every_host_partition` over whole, 256, 64 and irregular blocks; `graph_validation`'s `a_stereo_output_into_a_narrower_port_is_refused_as_a_layout_mismatch` is the refusal `SOUND-INV-014` could not construct before. The lowerer's half is in `pertylizer`'s lowering tests: `the_instruments_strip_lowers_onto_its_mix_channel`, `the_instruments_fader_and_pan_reach_the_render_under_v1s_laws` (half the fader is half the peak; hard left renders exactly nothing on the right and V1's coefficient ratio on the left), `a_muted_instrument_lowers_to_a_muted_channel_and_renders_silence` and `a_saved_volume_outside_v1s_mixer_range_is_refused_and_one_inside_it_lowers`, which reads `Gain::MIXER_RANGE`. Mutations run and caught are listed in the slice's commit |
| SOUND-INV-032 | **Built by `P08-S002`.** `tests/mix_stages.rs`: `a_balance_scales_each_side_by_the_level_and_v1s_balance_law_bit_for_bit` on a triple searched for so that the two multiplication orders round apart, `a_balance_at_unity_and_centre_is_neutral_where_the_channel_is_not` with the channel as its control, `a_balance_mute_silences_from_its_sample_writes_positive_zero_and_releases_from_its_own` on a negative source so a multiplicative mute's negative zero fails by bits, `a_trim_scales_every_sample_by_its_level_and_a_write_moves_it_at_the_next_boundary`, `a_soft_clip_passes_the_knee_unchanged_and_shapes_above_it_by_v1s_law_bit_for_bit` over twelve inputs either side of the knee against V1's function spelled term for term, `a_hard_clamp_holds_full_scale_and_passes_bits_within_it`, `a_stereo_stage_in_the_voice_scope_is_summed_per_voice_verbatim` (two instances of a balance sum to exactly twice one, the sides distinct), and `a_staged_render_composes_v1s_laws_in_order_and_is_the_same_bits_under_every_partition` (a sine past both knees through balance, clipper, trim and clamp equals the four laws applied in order to the sine alone, bit for bit, under whole, 256, 64 and irregular blocks). `mix_channel`'s `a_channel_and_a_sum_admit_exactly_two_channels_on_every_port` holds all six stages to two channels, and `a_channel_in_the_voice_scope_is_refused_by_name` keeps the two kinds that run once out of the voice scope. The lowerer's half is in `pertylizer`'s `lowering::tests::phase8`. Mutations run and caught are listed in the slice's commit |
| SOUND-INV-033 | **Built by `P08-S003`.** `tests/inserts.rs`: `a_distortion_shapes_each_sample_by_v1s_law_bit_for_bit` and `a_delay_reads_writes_and_blends_by_v1s_law_bit_for_bit` against V1's laws spelled term for term (three parameter sets each, one with a fractional delay), and in `pertylizer`'s `lowering::tests::phase8` `v2s_delay_and_distortion_are_v1s_modules_bit_for_bit` against `synth_modules`' own `Delay` and `Distortion` run over the same widened input; `a_delay_decays_below_60_db_within_its_declared_tail` at the five named points; `a_written_feedback_and_time_are_held_to_v1s_own_domain`; `an_instrument_scope_delays_line_survives_a_stolen_voice`; `an_insert_chain_is_the_same_bits_under_every_partition_and_its_order_is_audible`; `declared_timing_is_visible_per_node_and_the_plans_tail_is_the_longest_stated_one` (a filter makes the plan's tail `None`). In-crate: `insert_tests::a_delays_history_is_charged_as_the_renderer_allocates_it` and `a_voice_scope_delay_keeps_one_line_per_instance` hold the report to the slab and index; `node` tests hold every kind except `Latency` and `FeedbackDelay` to zero latency and each tail to stated or `None`; `render_loop_purity` scans both kernels and `rem_euclid` is justified there. The lowerer's half is held by eight tests over `CORPUS-0005` in `phase8.rs`. |
| SOUND-INV-034 | **Built by `P08-S004`.** `tests/sends.rs`: `a_post_fader_send_forms_v1s_gain_in_v1s_order_bit_for_bit` on the sample an independent consultation named, where the two product orders round apart, with the other order asserted to differ; `a_pre_fader_send_is_the_signal_times_the_level_and_its_mute_silences_it_from_its_sample`; `the_master_holds_dry_plus_wet_exactly_and_each_alone_changes_the_render` (the master is the float sum of the two renders alone, bit for bit; a muted return and a send at zero are the same absence); `a_bus_send_taps_the_clipped_output_and_a_chain_renders_v1s_laws_in_order` (three buses, V1's laws applied in order to the source alone, the clipper past its knee, and the same bits under whole, 256, 64 and irregular partitions); `two_buses_sending_into_each_other_are_refused_naming_a_closing_cable`; `the_mixer_scopes_are_held_to_their_shape_by_name` (ten refusals, each by its variant); `admission_counts_buses_and_the_busiest_channels_sends_from_the_plan` (the rows, the records and the identities); `seventeen_sends_on_one_channel_are_refused_by_name_where_v1_dropped_the_seventeenth`; `two_channels_on_one_source_keep_independent_sends` (the first exit bullet's send clause, with the intervention shown to move the other route). `admission`'s table refuses two buses under a profile of one and two sends under a profile of one, from a real mixer graph. The lowerer's half is `pertylizer`'s `lowering::tests::buses`, named in the lowering specification's `LOWER-INV-004` row. Mutations run and caught are listed in the slice's commit |
| SOUND-INV-036 | `tests/sidechains.rs`, `feedback_tests`, `lowering::tests::phase8::v2_compressor_matches_v1_with_internal_external_and_unpatched_detectors`, `project_sidechain_resolves_the_source_channel_and_marks_current_quantum_timing`, `render_loop_purity` |
| SOUND-INV-037 | `lowering::tests::phase8::voice_amplifier_and_terminating_output_match_actual_v1_modules`, `observe::tests::channel_return_and_master_taps_are_stereo_lossy_and_audio_invariant`, `render_loop_purity` |
| SOUND-INV-035 | **Built by `P08-S005`.** `tests/path_latency.rs` holds aligned and declined impulses, serial and disconnected paths, host partitions, zero-latency audio, history accounting and overflow/refusal. `voice_tests::a_delayed_voice_aligns_its_envelope_and_keeps_other_instances_independent`, `a_steal_resets_authored_and_inserted_latency_histories_for_only_the_taken_instance` and `inserted_latency_state_and_reset_scratch_are_charged_as_allocated` cover voice ownership and admission. `kernel_tests::a_latency_reset_invalidates_history_without_clearing_the_line` and `a_latency_keeps_stereo_order_in_place_and_resets_at_the_positioned_sample` cover logical reset and channel order; `render_loop_purity` covers the kernel. |
| SOUND-INV-030 | `authored::tests` holds seeded traces, capture and local automation, release accounting, whole-source refusal, terminal silence and first/subsequent allocation bounds. EVD-0020 owns qualification and capacity selection. |
| SOUND-INV-029 | `tests/audio_scripts.rs` holds sample cadence across callbacks, stereo routing and unwritten-channel silence, the audio evaluation clock and first-sample marker, local automation, source-level cycle/scope refusals, and the independently counted maximum-polyphony work warning. `modulation_tests::an_audio_script_resets_at_the_taken_voices_exact_sample` holds an off-boundary reset against exact evaluation counts in both voices. `render_allocation::yams_audio_allocates_nothing_at_the_profiles_voice_and_block_maximum` arms before the first render of a stereo program at both configured maxima. |
| SOUND-INV-028 | `tests/scripts.rs` holds stateful cadence, local automation and previous-value feedback under one-frame and irregular partitions; stable keys under reorder/remove/rename; source-level missing, cycle and scope refusals; graph dependencies ahead of native modulation; explicit base and automated layers; seed repeatability across recompile and declaration order. `modulation_tests` checks per-voice reset timing, state isolation and allocated bytes against the admission charge. `render_allocation` checks first and subsequent Control renders at the configured block and voice maximum. `admission` includes actual script-host usage in the refusal set; `render_loop_purity` includes the transitive VM sources. |

## Unresolved questions

**SOUND-INV-013's in-module residual is bounded and named.** The recorded gap
was that a descriptor's function pointer might resolve outside the region. The
compiler now settles where a descriptor may *point*: a `Kernel` cannot be
constructed outside `node::kernels`, every descriptor is in `node.rs`, so every
registered pointer is one of that module's constants. It does **not** settle what
those constants wrap — an in-module `Kernel(foreign)` is well-typed, and what
rejects it is the source scan rather than the type system. So the part of the
original gap that no mechanism closes is a constant declared *inside*
`node::kernels` around a function that module names by path, in a spelling the
scan does not recognise. `render_loop_purity` scans that
file's construction sites, and nine spellings are mutation-checked — a free
function returning `Kernel`, a method returning `Option<Self>`, an associated
constant, functional-record syntax, a type alias, a widened field, an
unregistered kernel, an unused constant, and a descriptor naming a foreign
function — but it is a scan for source forms, and a scan for a grammar cannot be
exhaustive. Closing it would need a resolver-level check of the pointers the
registry actually holds, which pointer identity across codegen units makes
delicate. The residual is a deliberate edit inside the file whose purpose is to
hold the kernels, which is a narrower thing than the gap this replaced.

**Four pre-existing conformance rows name a check that does not carry the
invariant.** An independent read of the rows this phase inherited found
SOUND-INV-001/004, 003/012, 007 and 008 each paired with a check narrower than
the invariant it is listed against. The finding predates this phase's work and is
not a defect in the code; closing it is open work tracked in `NOW.md`.
