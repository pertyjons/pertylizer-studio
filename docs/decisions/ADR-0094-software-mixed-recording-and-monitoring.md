# ADR-0094: Software mixed note recording and monitoring

| Field | Value |
|---|---|
| ID | ADR-0094 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-19 |
| Last reviewed | 2026-10-19 |
| Related | ADR-0024, ADR-0027, ADR-0079, ADR-0081, ADR-0084, ADR-0088, ADR-0089, ADR-0090, ADR-0092 |
| Amends | ADR-0024's destination-bearing arm solely for unprojected software session takes; ADR-0079 and ADR-0081's simulated routing entry for this separately selected software consumer; ADR-0092's recording and tap refusal |
| Supersedes | — |
| Superseded by | — |

## Scope and decision

The maintainer selected live-note recording and existing plan taps in the actual
`v2-mixed-app` application. External PCM capture/monitoring, native MIDI,
production capacity, physical timing, project insertion and canonical project
revision are outside this slice. No shipping dependency, feature, persisted
format, wire field or unsafe operation changes.

### Logical source boundary and raw time

ADR-0092's two software keyboards retain their existing normalization: each has
16 physical-key entries, repeat key-down is ignored, an unmatched key-up is
ignored, and a new key beyond that declared physical table is refused before
logical performance admission. These are not unrestricted MIDI source streams.
Normalization neither consumes a bridge packet serial nor creates a raw onset.
The bridge's source serial remains gap-free. Raw held-note tracking never sizes
itself from the renderer's four live voices.

Every admitted logical performance event receives a source packet identity.
The common application owner publishes it to the raw recorder before sound
staging or voice admission. Sound refusal or a reset tombstone does not erase
that raw publication. Generated focus-loss key/pedal closures carry an explicit
`SoftwareClosure` origin; they are not new performed physical input. Quiescent
teardown preserves held state through explicit terminal closure metadata rather
than manufacturing key-ups.

The original raw stamp is `Arrival` at the last successfully completed outer
callback's engine-clock observation, sampled by the software source thread.
Its error is unmeasured. ADR-0092's two-quantum lead and source-frontier maximum
remain a separate sound scheduling estimate; actual sound reports retain that
estimate and execution/refusal beside the original raw time. Neither the lead
nor GUI delay becomes a physical clock mapping. Simulated fixture constructors
cannot stamp these software publications or replace their source identities.
The existing simulated `route_raw_first` and `MixedRawPolicy` retain their
meaning. This consumer shares their raw-first and fault-scope law through its
own software recorder entry, without inventing a simulated source clock.

### Raw session representation and ownership

A take is a finite, unprojected session performance. Its context names the bound
instrument, actual prepared sample rate and capture window, with no fixture or canonical project target,
revision, musical interval or tempo map. It cannot enter ordinary or loop note
projection. Paused and looping input therefore retain original engine times
without asserted song positions, fabricated loop passes or a parallel silent
renderer. Canonical destination selection, pass-aware musical projection and
atomic project insertion remain Phase 0B/10A/10B work.

The existing bounded note recorder supplies FIFO occurrence pairing, controller
snapshots, initial held state, selected intervals, terminal closures, quality,
source fences and retained result slots. It gains an explicit software source
constructor and a session context. Its experimental Rust context getters expose
absent project fields as `Option`; every existing fixture consumer is updated.
No serialized representation changes.

Recording is owned exclusively by the same thread that admits the two logical
software sources. Arming reserves its result and a start one frame beyond the
current dispatch observation. Existing same-frame publications precede that
arm. The owner supplies the exact start fences and starts capture only when a
later actual callback observation reaches that boundary. A normal cancellation
before start selects an empty interval. Each arm has a 60-second finite window
at the actual prepared rate; an explicit stop may narrow it.

Raw payload and audition metadata have separate outcomes. A recorded packet's
sound report resolves before its take seals. Full sound outcomes occupy a
separately preallocated sidecar charged to the recording grant; shared source
packets carry only the small correlation identity. A staged split is retained as a
split. Before raw closure, the owner collects available actual sound reports.
A normally stopped and fenced raw take remains complete even when its sound
metadata is unresolved. Metadata
with no recovered report becomes `UnresolvedAtShutdown`: it may have sounded,
including a result stranded in an unpublished audio slot. This asserts neither
cancellation nor execution. An unfinished capture is interrupted. Playback
admission does not decide whether input was performed or retained.

Compiled transport, seek, loops, fixed continuation and whole-owner reset retain
their existing sound admission. A raw performance continues independently on its
monotone capture sample axis. A sound reset never relabels its original stamps
with the successor epoch. The raw owner retires with its application owner;
a new application owner starts a new recorder, capture epoch and source pair.
Retired recordings are read-only or moved whole to a consumer, never reused for
publication after the new sound clock restarts at zero.

Retained payload does not depend on GUI preview/result drain. Continued source
service, OS input completeness and a GUI latency bound are not promised during
a GUI stall. Fences cover only this owning thread's admitted logical sources;
they do not acknowledge an OS device queue or native callback fence.

### Fault scope and retained results

ADR-0079's terminal policy remains: unclassified raw admission, tracker/pairing
or storage failure latches the whole software host silent. An ordinary sound
stage/voice refusal remains independent. A disarmed or normally finished take
is not a raw error. Only an actual classified late raw outcome can interrupt raw
alone; a later terminal error still dominates it. No extra raw-only capacity or
diagnostic failure class is introduced.

Each application owner reserves two retained take results. Exhausting those
result entitlements refuses a new arm before publication, preserving old takes
and current sound. The switch reserves at most four active/retiring/retained
mixed result-owner places before enabling another owner. Closed results retain
accepted raw payload on successful or failed sound teardown. Reading never
releases a result; a consumer explicitly moves or discards the closed owner.

A classified late interruption closes only capture publication; its pending
sound metadata remains reconcilable until actual reports or final shutdown.
Repeated shutdown still seals after reconciliation. Stop/fence failure uses the
terminal host policy.

Raw publication closes against its last actual source fences before cold fade
recovery. No discarded recovery render advances recording time, supplies tap
frames or establishes audible-output evidence. A terminal callback never
publishes its partially advanced clock as a successful raw dispatch observation.
Joined software source closure is not physical or native-device quiescence.
If the backend destroys audio fields instead of returning them, the switch
closes raw publication and retains the interrupted recording with explicit
sound/observation destruction errors. It does not fabricate owning returns or
successful joined settlement; a destroyed processor cannot admit a new owner.
After observing the processor destruction marker, the switch drains owning
returns again before declaring remaining audio destroyed. Thus a return that
races an earlier GUI drain still receives joined retirement.

### Actual tap service

The master monitor uses the existing master tap and bounded observation
request/return lane, with one preallocated stereo read buffer. Users may disable
and reopen monitoring. Tap samples remain lossy with explicit dropped-frame
counts. Accepted owning requests, returned buffers and store owners are retained
or explicitly cancelled; lossless recording does not imply lossless telemetry.
Reads retain the actual plan and handoff generation. They assert neither a
sample-time alignment with the take nor the final device output after fade gain.

A fixed continuation carries a separately prepared stable-address handoff in its
actual sound packet. It applies only after sound installation at that boundary.
A refused sound transition leaves the old store untouched. Failed observation
preparation ends observation at the successful sound boundary rather than
refusing the sound edit. A pending observation install cannot park sound edits:
that edit carries an explicit observation refusal when no stable mirror exists.
New subscription changes wait while an owning sound operation is pending.

On a whole-owner reset the old store ends only when the actual active plan
changes. Old queued frames retain their old ended label. No outgoing fade or
discard scratch owner receives the store. The control consumer installs a fresh
master subscription after observing the ending and collecting the sound edit;
that reset interval is an explicit monitoring gap, not successor fade coverage.

### Supplemental admission and qualification boundary

One cold supplemental admission covers recording and monitoring before the
mixed owner is published. The raw tracker admits 256 occurrences, including the
two 16-key logical sources plus a 64-held-note take reserve. Each take has 4096
ordinary event places; two take slots and all source/snapshot/closure storage
fit the checked eight-MiB recording grant. The same store accounts each payload
cell's actual Rust layout rather than an arbitrary byte estimate.

Observation owners/read payloads retain a four-MiB per-owner grant and two
owning transport credits. The supplement conservatively reserves the active
store plus both credited owners, three independent configuration/handoff grants,
one extra read-buffer grant, the raw grant and one MiB for fixed descriptors
and envelope rings. Its 37-MiB reservation must fit a 40-MiB ceiling. Allocator
bookkeeping and already admitted sound plans/renderers remain outside this
supplement. The sound owner's existing plan/renderer/transition limits still
apply; neither this figure nor a separate grant is a whole-process heap bound.

Temporary subscription mirrors do not coexist with sound handoff preparation;
when a subscription is unsettled, sound takes the explicit observation-refusal
path. A reset never creates a second raw recorder or monitor lane. Completed
requests/retired stores remain charged until the cold consumer collects them.
A stalled consumer cannot allocate another callback owner or expand its rings.

These are declared software grants, not selected production capacities or CPU
coefficients. Representative combined workloads, cost evidence, external audio
integration, physical timing and the complete production partition remain open.

## Falsifiers and stopping rule

Acceptance fails on a raw-admitted event lost to a sound refusal, simulated
provenance on real software input, a fabricated project/loop mapping, stale
plan-labelled tap samples, an old tap ended by a refused sound transition,
monitoring that parks a sound edit, an unretained accepted owner/record, a
non-late raw capacity fault that continues sound, an over-budget supplemental
owner, or callback allocation/deallocation, blocking, I/O or panic.

Actual application controls must exercise both keyboards, real voice refusal,
normalization and generated closures, all four supported rates, irregular
callbacks, pause/seek/loop, fixed continuation and whole-owner reset, real
threads and stalled readers, result/storage exhaustion, and joined removal with
pending sound and no final mixed callback. Observed/recorded sound must match
an unobserved/unrecorded reference bit for bit. Existing source-custody,
transport, evidence and configuration gates remain required.

False behavioral/resource claims and unresolved ownership or timing holes block
acceptance. Optional native adapters or project editing do not expand this scope.
