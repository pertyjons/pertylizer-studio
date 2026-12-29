# Core V2 Decision Index

This is the compact status index for durable Core V2 decisions. Individual ADRs own rationale and evidence; current
specifications own implementation semantics. Do not copy review history or measurement results into this file.

Next free identifier: `ADR-0114`.

## Status vocabulary

- `Proposed` — not yet authoritative;
- `Accepted` — approved durable choice;
- `Rejected` — considered and not selected;
- `Deferred` — postponed to a named evidence point or gate;
- `Superseded` — replaced by a successor.

Only an accepted ADR can change a current specification. Code follows the current specification rather than
reconstructing a contract from this index.

`Phase` names relevant ownership or consumer phases; it is not automatically an acceptance deadline. In particular,
an entry that includes `0B` does not block Phase 0B merely because of that label. Decision timing follows the readiness
test in `PROCESS.md` (`pertylizer@3363410e:plans/v2/PROCESS.md#decision-timing-and-readiness`).

## Decision classes

New ADRs use the durable-decision test in `PROCESS.md` (`pertylizer@3363410e:plans/v2/PROCESS.md#durable-decision-or-evidence`). Internal experimental
types, layouts, algorithms, and values are ordinary implementation choices unless they cross one of those durable
boundaries.

Existing ADR classifications and records remain historical; this workflow change does not retroactively reclassify or
rewrite them.

### The reversibility test

Historical records link this anchor and cite the numbered tests. Under the
former workflow, an entry was `Reversible` only when all four held:

1. **Value, not shape.** It selected a number, default, or threshold rather
   than a type, field, contract, ownership boundary, or error behavior.
2. **Nothing persisted it.** No serialized field, format, protocol, or public
   API carried or was sized by it.
3. **Reversal was a rebuild.** Changing it required recompilation and
   re-measurement, not a superseding contract, migration, or broad re-review.
4. **A named revisit point existed.** A phase gate or explicit condition kept
   the provisional value from being forgotten.

No entry currently uses the reversible table. New cheap internal choices use
the durable-decision test in `PROCESS.md` and normally do not need an ADR.

## Register

| ID       | Topic                                       | Status   | Phase                 | Record                                                             | Note                                     |
|----------|---------------------------------------------|----------|-----------------------|--------------------------------------------------------------------|------------------------------------------|
| ADR-0001 | Render quantum semantics and splitting | Accepted | 0A/1 | [ADR](ADR-0001-internal-render-quantum.md) | Clauses 12, 14 and 16 superseded by ADR-0043; clause 12's second sentence and the rest stand |
| ADR-0002 | Internal channel layout | Superseded | 2 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0002-internal-channel-layout.md`) | Superseded in full by ADR-0041, 2026-08-19 |
| ADR-0003 | Event segmentation API | Proposed | 3 | — | No record; ADR-0001 and ADR-0032 clause 24 assign it the `Q - 1` control-response delay |
| ADR-0004 | Native node representation | Accepted | 2/5 | [ADR](ADR-0004-native-node-representation.md) | Acceptance rule B failed, and the record was redrafted under rule C; admission prepares one dispatch entry per node |
| ADR-0005 | Buffer liveness strategy | Accepted | 2 | [ADR](ADR-0005-buffer-liveness-strategy.md) | Clauses 1, 2, 4, 5, 7 and 8 superseded or refined by ADR-0041; 3, 6 and 9 stand |
| ADR-0006 | Parameter ramp representation | Accepted | 5/7 | [ADR](ADR-0006-parameter-ramp-representation.md) | A parameter slot holds one linear segment; `SOUND-INV-024` |
| ADR-0007 | Parameter modulation laws | Accepted | 5/7 | [ADR](ADR-0007-parameter-modulation-laws.md) | One modulation law per parameter from a closed set, composed in the slot; `SOUND-INV-023` |
| ADR-0008 | YAMS state identity and seeds | Accepted | 7 | [ADR](ADR-0008-yams-state-identity-and-seeds.md) | Script state identity and seeds; live reload remains deferred to Phase 9; ADR-0060 extends note invocation identity |
| ADR-0009 | Plan-swap crossfade and latency | Accepted | 9 | [ADR](ADR-0009-plan-swap-crossfade-and-latency.md) | Reset, one-quantum fade and bounded retirement; ADR-0074 extends concurrent transport, ADR-0082 adds the compiled-only running reset and ADR-0111 amends global LFO state; native continuation is separate, in ADR-0083 |
| ADR-0010 | Compatible node-state migration surface | Proposed | 9 | — | Accepted native subsets are ADR-0083/0085/0087/0091/0099; changed voice meaning resets, and broader unproved migration remains gated |
| ADR-0011 | Shared V1 instrument conversion | Superseded | 0B/10D | — | Registered question settled by accepted [ADR-0034](ADR-0034-track-source-channel-ownership.md)/STATE; no separate ADR-0011 record was authored |
| ADR-0012 | Automation conflict policy | Proposed | 10 | — | No record |
| ADR-0013 | Project/session/settings boundary cases | Accepted | 0B/10A | [ADR](ADR-0013-project-session-settings-boundaries.md) | Canonical ownership; STATE contract |
| ADR-0014 | Persistent ID generation and encoding | Accepted | 0B/10A | [ADR](ADR-0014-persistent-id-generation-and-encoding.md) | Project-local counter model; PID contract |
| ADR-0015 | History representation | Accepted | 10C | [ADR](ADR-0015-history-representation.md) | Bounded complete-document snapshots; conservative grants for retained history and the current capture; the committed evidence qualifies storage only |
| ADR-0016 | Known-version unknown-field policy | Accepted | 0B/10D | [ADR](ADR-0016-strict-versioned-project-envelope.md) | One strict versioned ZIP format; the current version is 3, with its fields in FORMAT-INV-002 |
| ADR-0017 | Asset identity and external references | Accepted | 0B/10D | [ADR](ADR-0017-canonical-embedded-assets.md) | SHA-256 canonical embedded assets; FORMAT contract |
| ADR-0018 | Editor metadata persistence scope | Accepted | 0B/10A | [ADR](ADR-0018-editor-metadata-persistence.md) | Editor metadata scope and canvas-size disposition; STATE contract |
| ADR-0019 | Remote mutation history semantics | Accepted | 10C | [ADR](ADR-0019-coherent-authored-history.md) | One shared history for local and external edits; origin is fixed at admission and kept through replay; attribution is not authorization; each external consumer still needs its own gate |
| ADR-0020 | Final crate boundaries and names | Proposed | After vertical slices | — | No record |
| ADR-0021 | Host profile and admission policy | Accepted | 0A/1 | [ADR](ADR-0021-host-profile-and-admission-policy.md) | Limits are preparation inputs, and excess is refused before render; ADR-0038 replaces three clauses |
| ADR-0022 | Hardware time mapping and latency ownership | Deferred | 0A/9 | [ADR](ADR-0022-hardware-time-mapping.md) | Until this is accepted, only already mapped `SampleTime` is consumed; physical mapping and latency ownership gate Phase 9 exit |
| ADR-0023 | Same-sample event ordering | Accepted | 3 | [ADR](ADR-0023-same-sample-event-ordering.md) | Same-sample order is the declared drain order of producers in one publication pass, and a renderer-internal emission applies after every external event at that position; ranking by capacity class is refuted; the gate-ownership law missing from ADR-0051 bounds what may be built on this; `SOUND-INV-020` |
| ADR-0024 | Recording take and commit semantics | Accepted | 0B/9/10B | [ADR](ADR-0024-recording-take-and-commit-semantics.md) | Capture, take and commit semantics; TAKE owns capture and commit, HOST owns budgets; runtime loop, hardware and project consumers retain later gates; ADR-0094 amends arming for software session takes |
| ADR-0025 | Tuning representation and ownership | Accepted | 0B/4/6/10A | [ADR](ADR-0025-tuning-representation-and-ownership.md) | Events name a key before tuning, and each pitched node resolves it through the prepared tuning of the plan; a per-note bend is an offset in cents applied after resolution; ADR-0059 completes velocity |
| ADR-0026 | Minimum SampleMap and SampleZone model | Accepted | 6/10A/10D | [ADR](ADR-0026-minimum-sample-map-and-zone-model.md) | Zone and sample-map model with a declared sampler trigger; later amendments add first-match selection, reverse and PingPong; `SOUND-INV-026` |
| ADR-0027 | Observation and analyzer ownership | Accepted | 0B/5/9/10E | [ADR](ADR-0027-observation-and-analyzer-ownership.md) | Analyzer nodes store authored intent only, and observation uses declared taps with bounded lossy subscriptions; Phase 9 verifies the live subscription contract, and any OSC consumer works under it; `SOUND-INV-022`, `HOST-INV-023` |
| ADR-0028 | Long-running job contract | Accepted | 0A/4/10B/10E | [ADR](ADR-0028-long-running-job-contract.md) | Revision-pinned captures, one shared job lifecycle, explicit custody resolution and close |
| ADR-0029 | Host configuration and remote authorization | Deferred | 0B/10E | — | First consumer 10E; Local defaults/strict config fixed by ADR-0101; exact remote authorization before remote binding |
| ADR-0030 | Public facade and compatibility surface | Deferred | Before 10E | — | First consumer 10E; Approved audited removals in ADR-0101; exact facade exports before accepting adapter |
| ADR-0031 | Supported build and release matrix | Deferred | 0B/12 | — | First consumer 12; Existing matrix retained; Linux priority; ratify cutover packaging and physical qualification before Phase 12 |
| ADR-0032 | Sample-time and event-timestamp model | Accepted | 0A/3 | [ADR](ADR-0032-sample-time-and-event-timestamps.md) | Engine time, plan position, epoch and provenance; amended by ADR-0043, ADR-0053, ADR-0060 and ADR-0065 |
| ADR-0033 | Graph feedback and delay-boundary rule | Accepted | 8/9 | [Record](ADR-0033-graph-feedback-delay-boundary.md) | A cycle needs an explicit one-quantum feedback node; `SOUND-INV-036` |
| ADR-0034 | Track, source, and channel ownership | Accepted | 0B/10A | [ADR](ADR-0034-track-source-channel-ownership.md) | Explicit typed bindings; STATE contract |
| ADR-0035 | Transaction and concurrency semantics | Accepted | 0B/10B | [ADR](ADR-0035-atomic-application-operations.md) | Atomic mutation and instance-qualified revision/result contract; APP contract |
| ADR-0036 | Audio device and input lifecycle | Accepted | 0B/9 | [ADR](ADR-0036-audio-device-and-input-lifecycle.md) | Device lifecycle per connection generation, stopped-only reconfiguration and explicit recovery; IO contract; production timing remains gated |
| ADR-0037 | Render quantum frame count | Accepted | 0A/1 | [ADR](ADR-0037-render-quantum-value.md) | `Q` = 64, final after EVD-0012's escalation |
| ADR-0038 | Engine-egress queue classification | Accepted | 0A/1 | [ADR](ADR-0038-engine-egress-queue-classification.md) | Classifies engine-egress queues by payload; ADR-0039 replaces the multi-client hub parts |
| ADR-0039 | Initial multi-client hub omission | Accepted | 0A/10E | [ADR](ADR-0039-multi-client-hub-delivery-contract.md) | No multi-client hub; ADR-0109 resolves the deferral and ADR-0101 owns the scope |
| ADR-0040 | V2 owns its DSP | Accepted | 2 | [ADR](ADR-0040-v2-owns-its-dsp.md) | V2 owns the DSP that it renders; ADR-0104 withdraws the V1 dependency allowance of clause 1 |
| ADR-0041 | Interleaved internal channel layout | Accepted | 2 | [ADR](ADR-0041-interleaved-internal-channel-layout.md) | One interleaved arena region per signal; ADR-0106 extends it with the oversampling factor |
| ADR-0042 | Envelope segment shape | Accepted | 2 | [ADR](ADR-0042-envelope-segment-shape.md) | Envelope segments with exact frame counts; ADR-0105 amends clause 1 with curves and `time_scale` |
| ADR-0043 | Event deferral and the late clamp | Accepted | 3 | [ADR](ADR-0043-event-deferral-and-late-clamp.md) | Preserving late clamp, immutable stamp and control-response rule remain accepted; ADR-0046 supersedes the capacity deferral |
| ADR-0044 | Deferral-induced causal order | Superseded | 3 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0044-deferral-causal-order.md`) | Dissolved by ADR-0046 rather than answered: the selective `+Q` capacity movement that created the same-control hazard no longer exists |
| ADR-0045 | Cross-control causal order under deferral | Superseded | 3 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0045-cross-control-causal-order.md`) | Dissolved by ADR-0046 rather than answered: the selective `+Q` capacity movement that created the cross-control hazard no longer exists |
| ADR-0046 | Destination-quantum admission | Accepted | 3 | [ADR](ADR-0046-destination-quantum-admission.md) | Fixed producer shares, plan-time envelopes, one publication arbiter and no renderer movement for capacity; ADR-0054 supersedes only the Phase 3 numeric-selection deadline, ADR-0055 supersedes runtime loop adoption while playback is unsupported; ADR-0065, ADR-0072 and ADR-0078 amend it for their own consumers |
| ADR-0047 | Note identity in the event contract | Accepted | 3 | [ADR](ADR-0047-note-identity-in-the-event-contract.md) | A note-on names an occurrence and a release names it alone; identity only; `SOUND-INV-017`; clause 7 amended by ADR-0050, ADR-0072 and ADR-0078, clause 8 by ADR-0064 solely for explicit stopped isolated compiled-note retirement and settled by ADR-0048 for the owners it names; ADR-0065 amends the loop scope |
| ADR-0048 | Note obligations across plan replacement | Accepted | 9 | [ADR](ADR-0048-note-obligations-across-plan-replacement.md) | Actual-table retention or scoped outgoing-owner retirement; rebuild with outstanding obligations stays refused; production qualification remains separate |
| ADR-0049 | Tempo-ramp law under clause 15 | Accepted | 3 | [ADR](ADR-0049-tempo-ramp-law.md) | A tempo ramp interpolates the length of the beat, so elapsed time stays inside the four operations; timing intentionally differs from V1; the inverse conversion is deliberately not defined; `SOUND-INV-019` |
| ADR-0050 | Transport activation | Accepted | 3 | [ADR](ADR-0050-transport-activation.md) | One activation value adopted whole at a quantum boundary, scoped to compiled note producers; sample-exact seek and loop are not claimed; `SOUND-INV-018`, `HOST-INV-022`; amended by ADR-0051, ADR-0055, ADR-0065, ADR-0072, ADR-0078 and ADR-0081; ADR-0060 adds exclusive ownership for the finite Note source |
| ADR-0051 | What a locate owes a gate | Accepted | 3 | [ADR](ADR-0051-locate-catch-up-gate-exception.md) | A locate restores each parameter but writes `ZERO` to a gate held at the destination; amends ADR-0050 clauses 5, 7 and 8; one scalar gate reached by two producers has no ownership law, and ADR-0081 refuses target sharing for its combined host |
| ADR-0052 | Where a loop wrap's note identity comes from | Superseded | 3 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0052-loop-wrap-note-identity.md`) | Historical constraints; ADR-0065 supplies the exclusive sample-exact consumer |
| ADR-0053 | What a simulated ingress producer stamps | Accepted | 3 | [ADR](ADR-0053-simulated-ingress-provenance.md) | Adds the `Simulated` provenance and binds the forward horizon to it; amends ADR-0032 clauses 18 and 21 |
| ADR-0054 | Staged producer-capacity calibration | Accepted | 3/5/7/9 | [ADR](ADR-0054-staged-producer-capacity-calibration.md) | Provisional shares may exercise compiled, session and simulated ingress; each real authored or internal producer is measured before use, and the whole partition is reselected before a production live adapter can be enabled; ADR-0060 registers non-dropping authored storage separately |
| ADR-0055 | Refuse unimplemented loop playback | Accepted | 3/9 | [ADR](ADR-0055-refuse-unimplemented-loop-playback.md) | Ordinary schedulers refuse a loop-bearing activation; ADR-0065 adds a separate loop owner and keeps this guard |
| ADR-0056 | V1-to-V2 consumer boundary | Accepted | 4 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0056-v1-to-v2-consumer-boundary.md`) | Phase 4's lowerer is the first non-harness consumer, so the Phase 1 gate's deletability claim needs a boundary rather than a deletion. A non-default `v2-lowering` feature carries the one optional edge; `crate_boundary` gains a check that enabling it adds exactly one dependent. The V1 lowerer is not in this repository |
| ADR-0057 | Refuse a parity verdict over a placed note | Accepted | 4/6 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0057-refuse-parity-verdict-over-a-placed-note.md`) | V1 applies one saved velocity twice and V2 applies it once, so every lowering that places a note is `UnsupportedScope` and no parity verdict may read it. The obligation is `P04-R001`, owned by Phase 6 with the composition law. Phase 4's exit gate and `ROADMAP.md`'s Phase 4 outcome are amended not to claim the deferred behaviour, and the gate's project count becomes the measured eligible set. ADR-0059 discharges the marker; the V1 lowerer is not in this repository |
| ADR-0058 | Voice allocation and stealing | Accepted | 6 | [ADR](ADR-0058-voice-allocation-and-stealing.md) | Declared stealing policy `None`, `Oldest` or `SameNote`, with a fade before the new note starts |
| ADR-0059 | Velocity composition | Accepted | 6 | [ADR](ADR-0059-velocity-composition.md) | Two amplitude destinations for velocity, each with its own sensitivity; ADR-0107 adds filter cutoff |
| ADR-0060 | Bounded Note YAMS ownership and publication | Accepted | 7/9/10A | [ADR](ADR-0060-bounded-note-yams-source.md) | One exclusive finite source of authored notes, with exact provenance, a stable seed, bounded reservations and separate non-dropping registration; EVD-0020 must qualify its capacity before an ordinary consumer is enabled; `SOUND-INV-030` |
| ADR-0061 | Ordered compiled-session ownership | Accepted | 9 | [ADR](ADR-0061-ordered-compiled-session-ownership.md) | Frozen stopped playhead, exact pre-offer boundary and retained command ownership |
| ADR-0062 | Coupled transport and note capture | Accepted | 9 | [ADR](ADR-0062-coupled-transport-and-note-capture.md) | Total source ordering and separate retained capture outcomes |
| ADR-0063 | Linux CPAL callback custody | Accepted | 9 | [ADR](ADR-0063-linux-cpal-callback-custody.md) | Retained state outlives the joined ALSA callback worker |
| ADR-0064 | Concurrent compiled-session handoff | Accepted | 9 | [ADR](ADR-0064-concurrent-compiled-session-handoff.md) | Disjoint control/audio ownership and retained command credits; amends ADR-0047 clause 8 for explicit stopped isolated compiled-note retirement, resolving only that ADR-0048 case; ADR-0082 extends the envelope to running compiled reset |
| ADR-0065 | Exclusive sample-exact loop owner | Accepted | 9 | [ADR](ADR-0065-exclusive-sample-exact-loop-owner.md) | Exclusive loop owner with a per-sample timeline, fresh note identities and repeated boundary admission |
| ADR-0066 | Serial loop capture segmentation | Accepted | 9 | [ADR](ADR-0066-serial-loop-capture-segmentation.md) | Actual render authority, continuous raw pairing and bounded nominal carry |
| ADR-0067 | Ordered serial loop recording | Accepted | 9 | [ADR](ADR-0067-ordered-serial-loop-recording.md) | One finite Play/Stop owner, retained outcomes and whole-callback capture authority; ADR-0071 amends the Play restriction |
| ADR-0068 | Finite loop recording transfer | Accepted | 9 | [ADR](ADR-0068-finite-loop-recording-transfer.md) | Bounded command/source custody across threads and joined result recovery |
| ADR-0069 | Simulated input clock and capture | Accepted | 9 | [ADR](ADR-0069-simulated-input-clock-and-capture.md) | Independent synthetic clocks, explicit source prefixes and retained input lifecycle |
| ADR-0070 | Threaded simulated input capture | Accepted | 9 | [ADR](ADR-0070-threaded-simulated-input-capture.md) | Merger/audio ownership, independent terminal halt and joined quality reconciliation |
| ADR-0071 | Reusable simulated live host | Accepted | 9 | [ADR](ADR-0071-reusable-simulated-live-host.md) | Reserved delayed start, concrete queue custody and retained fresh attempts |
| ADR-0072 | Finite live audition and count-in | Accepted | 9 | [ADR](ADR-0072-finite-live-audition-and-count-in.md) | Exclusive real ingress, sustain, ordered panic and prepared metronome; amended by ADR-0073, ADR-0009 and ADR-0078 |
| ADR-0073 | Continuous simulated live input and audio capture | Accepted | 9 | [ADR](ADR-0073-continuous-simulated-live-input.md) | Reusable live custody, bend, parameter lane, original PCM and independent monitoring; ADR-0074 extends it to concurrent transport |
| ADR-0074 | Concurrent live host and duplex capture | Accepted | 9 | [ADR](ADR-0074-concurrent-live-host-and-duplex-capture.md) | Latest-wins reset, capture across swaps and independent PCM owners. No production consumer in this repository |
| ADR-0075 | Mixed producer activation ownership | Deferred | 9 | [ADR](ADR-0075-mixed-producer-activation-ownership.md) | Audio-owned live obligations, split compiled identity custody and scoped gate restoration; deferred to the Phase 9 exit by ADR-0076; ADR-0081 accepts the default-off software law and ADR-0093 amends it for two named mixed consumers |
| ADR-0076 | Phase 9A engine gate and mixed-producer deferral | Accepted | 9 | [ADR](ADR-0076-phase-9a-engine-gate-and-mixed-producer-deferral.md) | Simulated live-engine gate for Phase 11; mixed producers and physical qualification stay in the Phase 9 exit; ADR-0078 permits only a default-off rehearsal |
| ADR-0077 | Experimental V2 song playback in the application | Accepted | 9 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0077-experimental-v2-song-playback-in-the-application.md`) | Behind v2-lowering; song playback only, MIDI inactive, visible refusals, capacity-gated start; running edits extended by ADR-0082 and ADR-0083. The former application is not in this repository |
| ADR-0078 | Host-owned mixed transfer rehearsal | Accepted | 9 | [ADR](ADR-0078-host-owned-mixed-transfer-rehearsal.md) | Default-off feature for one-shot mixed packets through host-owned queues; ordinary production mixed refusal remains; ADR-0081 extends it and ADR-0092 amends the application refusal in its default-off route |
| ADR-0079 | Raw capture interruption in a mixed host | Accepted | 9 | [ADR](ADR-0079-mixed-host-raw-capture-interruption.md) | Library raw-first routing and monotone late/terminal classification; production mixed refusal remains; ADR-0094 amends the routing entry for its software consumer |
| ADR-0080 | Explicit terminal mono folding | Accepted | 9 | [ADR](ADR-0080-explicit-terminal-mono-fold.md) | Wider half-sum in an explicit node; lowering marks stereo parity ineligible; application mono admission and fresh mono evidence remain gated; `SOUND-INV-038` |
| ADR-0081 | Combined-host software boundary | Accepted | 9 | [ADR](ADR-0081-combined-host-software-boundary.md) | Default-off common route, audio-owned identities, strict source publication and explicit stopped/running reset; production capacity and physical qualification remain gated; amended by ADR-0092, ADR-0093, ADR-0094 and ADR-0100 for their default-off routes |
| ADR-0082 | Running compiled-plan reset | Accepted | 9 | [ADR](ADR-0082-running-compiled-plan-reset.md) | Fresh compiled owner, Q-frame fade, identified refusal and terminal owning retirement; compatible selection extended by ADR-0083; no production qualification; ADR-0111 amends it for global LFO state |
| ADR-0083 | Native compiled voice continuation | Accepted | 9 | [ADR](ADR-0083-native-compiled-voice-continuation.md) | Exact native program/layout, retained actual minter and DSP; non-voice Trim changes only; expanded by ADR-0085 for global structural edits |
| ADR-0084 | Observation tap handoff | Accepted | 9 | [ADR](ADR-0084-observation-tap-handoff.md) | Stable node/port mapping, labelled generations and loss accounting; stopped/running session coordination; running-reset taps precede fade gain; cross-thread lifecycle remains separate |
| ADR-0085 | Stable-voice global structural continuation | Accepted | 9 | [ADR](ADR-0085-stable-voice-global-structural-continuation.md) | Global geometry edits with fixed physical voice program and actual identity custody; expanded by ADR-0087 for unchanged logical voice programs; fixed-native mixed subset in ADR-0090; ADR-0091 amends the global note-driven refusal |
| ADR-0086 | Observed V2 plan publication | Accepted | 9 | [ADR](ADR-0086-observed-v2-plan-publication.md) | One GUI/MCP observation of confirmed plan and omissions; session identities and lowering-input equality token, canonical project revision remains gated. The former application is not in this repository |
| ADR-0087 | Native voice storage relocation | Accepted | 9 | [ADR](ADR-0087-native-voice-storage-relocation.md) | Stable authored voice program with relocated state/history/parameters; actual identity authority retained; logical note reindexing expanded by ADR-0091; fixed-native mixed subset in ADR-0090 |
| ADR-0088 | Experimental mixed application boundary | Accepted | 9 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0088-experimental-mixed-application-boundary.md`) | Exact non-default application feature and dependency-test exception; explicitly approved on 2026-10-18. The former application is not in this repository |
| ADR-0089 | Threaded application observers and backend retirement | Accepted | 9 | [ADR](ADR-0089-threaded-application-observers.md) | Bounded owning observation lane and cold CPAL processor retirement; physical quiescence remains unqualified. The former application is not in this repository |
| ADR-0090 | Fixed native mixed continuation | Accepted | 9 | [ADR](ADR-0090-fixed-native-mixed-continuation.md) | Fixed native source/authority preservation; ADR-0099 adds lineage-gated structural native continuation; ADR-0093 excludes programmed Trim base changes |
| ADR-0091 | Authored note reindexing | Accepted | 9 | [ADR](ADR-0091-authored-note-reindexing.md) | Actual isolated identity table and registry follow stable authored targets across logical reindexing; mixed structure remains separate |
| ADR-0092 | Software mixed application owner | Accepted | 9 | [ADR](ADR-0092-software-mixed-application-owner.md) | Default-off saved-project and Arrival software-input ownership; provisional profile, transport, replacements and cold teardown; amended by ADR-0094 and ADR-0099. No production consumer in this repository |
| ADR-0093 | Real mixed producer load consumers | Accepted | 9 | [ADR](ADR-0093-real-mixed-producer-load-consumers.md) | Parameter-only runtime Trim programs and node-linked internal Delay clears; actual occupancy without production qualification. No production consumer in this repository |
| ADR-0094 | Software mixed note recording and monitoring | Accepted | 9 | [ADR](ADR-0094-software-mixed-recording-and-monitoring.md) | Common raw session-note and master-tap ownership; external audio, project projection and production qualification remain separate. No production consumer in this repository |
| ADR-0095 | Experimental mono mixed application output | Accepted | 9 | [ADR](ADR-0095-experimental-mono-mixed-application-output.md) | Explicit terminal fold and layout-correct ownership in the software mixed route; compiled selection and production qualification stay separate. No production consumer in this repository |
| ADR-0096 | Experimental mixed PCM custody | Accepted | 9 | [ADR](ADR-0096-experimental-mixed-pcm-custody.md) | Separate original PCM, monitor and worker custody; ADR-0097 extends rate admission; ADR-0098 adds native ALSA custody; physical mapping and assets remain gated. No production consumer in this repository |
| ADR-0097 | Mixed PCM nominal rate pairs | Accepted | 9 | [ADR](ADR-0097-mixed-pcm-nominal-rate-pairs.md) | Bounded unequal-rate monitoring; original capture custody and production qualification remain separate. No production consumer in this repository |
| ADR-0098 | Native mixed PCM input custody | Accepted | 9 | [ADR](ADR-0098-native-mixed-pcm-input-custody.md) | Cold ALSA owner, retained PCM roots and explicit source interruption; qualification remains open. No production consumer in this repository |
| ADR-0099 | Structural native mixed continuation | Accepted | 9 | [ADR](ADR-0099-structural-mixed-continuation.md) | Authored prospective bindings, pre-owned recovery metadata and lineage-gated mixed application inheritance; qualification remains separate. No production consumer in this repository |
| ADR-0100 | Software MIDI CC in the mixed owner | Accepted | 9 | [ADR](ADR-0100-software-midi-cc-mixed-owner.md) | Bounded controller packet custody, causal coalescing, credit feasibility and whole-owner reset seeding; amends ADR-0081; a hardware MIDI adapter and physical latency are not accepted. No production consumer in this repository |
| ADR-0101 | Phase 0B migration scope and consumer gates | Accepted | 0B/10A/10D/10E/11/12 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0101-phase-00b-migration-scope.md`) | Approved 22/4/49 catalog, named simplifications, retained OSC/contracts and Linux priority |
| ADR-0102 | Best-effort V1 project import | Accepted | 10A/10D/12 | ADR (`pertylizer@3363410e:plans/v2/decisions/ADR-0102-best-effort-v1-project-import.md`) | User-selected one-way conversion with explicit losses; native V2 semantics and safety remain authoritative |
| ADR-0103 | Recording commit custody and bounded retries | Accepted | 10B | [ADR](ADR-0103-recording-commit-custody-and-retries.md) | Exact attempt/result acknowledgements, final publication cut, Arm-loss enumeration and explicit close/disposal |
| ADR-0104 | V2 catalogue rewrite and V1 crate independence | Accepted | 10D/11/12 | [ADR](ADR-0104-v2-catalogue-and-crate-independence.md) | Full V2 rewrite; no V1 crates in V2 normal or build closures, with V1 oracles allowed in tests only; serialization-free core, with YAMS text kept in the script crate; amends `SOUND-INV-013` and ADR-0040 |
| ADR-0105 | Envelope segment curve shaping and time scale | Accepted | 10D/11/12 | [ADR](ADR-0105-envelope-curves-and-time-scale.md) | Curve shaping and `time_scale` for envelope segments; amends ADR-0042 clause 1 |
| ADR-0106 | Instrument oversampling in Sound Core | Accepted | 10D/11/12 | [ADR](ADR-0106-instrument-oversampling.md) | Per-instrument rate boundary and conversion filters, with qualification under P08-R001; extends ADR-0041 |
| ADR-0107 | Instrument velocity sensitivity for filter cutoff | Accepted | 10D/11/12 | [ADR](ADR-0107-instrument-velocity-filter.md) | Velocity lowers filter cutoff over a range of four octaves |
| ADR-0108 | MCP startup negotiation and output schemas | Accepted | 10E | [ADR](ADR-0108-mcp-startup.md) | Discovery for 2026-07-28, negotiation of older handshakes, and output schemas |
| ADR-0109 | Local MCP delivery and client lifetime | Accepted | 10E | [ADR](ADR-0109-local-mcp-delivery.md) | One opt-in local client per process; MCP contract; amended by ADR-0110 for the lab host |
| ADR-0110 | Lab UI automation over local MCP | Accepted | 10E | [ADR](ADR-0110-lab-ui-automation.md) | Amends ADR-0109 for the lab-only `--mcp-ui` host: fixed lab profile, bounded captures, declared truncation |
| ADR-0111 | Global LFOs through running resets | Accepted | 10D | [ADR](ADR-0111-global-lfos-through-running-resets.md) | Amends ADR-0009 and ADR-0082: global LFO state crosses a running reset between pairs the caller names |
| ADR-0112 | Setting the project seed | Accepted | 10D | [ADR](ADR-0112-setting-the-project-seed.md) | One undoable edit sets the seed; Studio adds it with the first use that needs one; a loop takes it as a change of notes |
| ADR-0113 | Node slots of patterns | Accepted | 10D | [ADR](ADR-0113-node-slots-of-patterns.md) | A slot is made with its first lane and a binding for every placement, bound per placement, and removed when no lane uses it |

### Reversible decisions

| ID | Topic | Value | Status | Revisit at |
|----|-------|-------|--------|------------|
| —  | —     | —     | —      | *(none)*   |

## Maintenance

For a durable decision:

1. allocate the next ID and create the ADR from the lean template;
2. link the evidence or current code that verifies its factual premises;
3. obtain one independent semantic review;
4. on acceptance, update this row and the affected current specification;
5. update `NOW.md` only when active work changes.

Historical phase records, measurements, reviews, and superseded ADR prose are not status consumers and are not rewritten
to agree with the present.
