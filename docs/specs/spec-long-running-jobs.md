# SPEC: Long-Running Jobs

| Field | Value |
|---|---|
| Status | Current |
| Phase | 10B/10E |
| Created | 2026-10-27 |
| Last reviewed | 2026-10-27 |
| Based on | ADR-0028, ADR-0027, ADR-0032, ADR-0035 |
| Invariant prefix | JOB |
| Supersedes | — |
| Superseded by | — |

This is the Current contract accepted by
[ADR-0028](../decisions/ADR-0028-long-running-job-contract.md), supported by
retained EVD-0028 (`pertylizer@3363410e:plans/v2/evidence/phase-10b/EVD-0028-external-mcp-client.md`) and the
independent focused rereview (`pertylizer@3363410e:plans/v2/reviews/phase-10b-job-contract-rereview.txt`).
Acceptance defines implementation obligations, not implementation qualification
or Phase 10B exit.

## Scope

Application-owned immutable job capture, admission, worker custody, progress,
cancellation, publication, truthful results, retention and internal adapters.
The same mechanism serves canonical and explicitly identified legacy inputs.

## Non-goals

No new external facade, protocol or serialized receipt is defined. Remote
authorization and facade exports remain ADR-0029/ADR-0030 topics in the
[ADR register](../decisions/INDEX.md). No durable job recovery, cross-file atomicity,
hard interruption of blocking OS I/O, canonical document mutation on completion,
or normal Sound Core/frontend dependency in Project Core is introduced.

## Terminology

A capture is immutable worker input and its complete asset custody. A result is
a retained terminal account of actual work, artifacts and failures. Publication
reservation is the serialized point after which cancellation is TooLate; it is
neither successful replacement nor durability. Destination leases prevent other
jobs throughout the application from reusing reserved output directories. They do not
exclude external writers or make a publication digest a continuing path promise.

UntilForgotten retains a record until an authorized owner acknowledges its exact
terminal result and latest resolution, then explicitly forgets it. A resolution
records later custody observations/actions without rewriting an uncertain past.

## Accepted decisions

| ADR | Decision it fixes here |
|---|---|
| [ADR-0028](../decisions/ADR-0028-long-running-job-contract.md) | Immutable capture, bounded lifecycle, publication, custody and UntilForgotten retention |
| [ADR-0027](../decisions/ADR-0027-observation-and-analyzer-ownership.md) | Progress is runtime observation, separate from delivered terminal results |
| [ADR-0032](../decisions/ADR-0032-sample-time-and-event-timestamps.md) | Each actual prepared stream has its own engine epoch and zero-based sample time |
| [ADR-0035](../decisions/ADR-0035-atomic-application-operations.md) | Jobs and completion do not impersonate canonical mutation/history |

## Invariants

1. **JOB-INV-001** — One registry owns all jobs and output leases for the whole
   application, across projects and adapters. Independent registries must not
   bypass that writer serialization. JobId is a distinct registry-instance token
   plus checked unsigned 64-bit ordinal beginning at one. The random 128-bit token
   is collision-checked against retained registry identities, with at most eight
   entropy attempts. Exhaustion refuses. Commit the next ordinal only
   on admission; identities are never reused. Neither document ID, collection
   position, output path, stream epoch nor OperationId substitutes for JobId.
2. **JOB-INV-002** — Admission validates service authority and closed input kind,
   captures exactly once, validates typed options and aggregate work bounds,
   then atomically reserves record, queue, capture/assets, result and destination
   capacity. A refused admission starts no worker and creates no output. Dispatch
   separately acquires one bounded worker permit. Worker-spawn failure yields a
   retained Failed result, releases the permit and permits healthy later work.
   No accepted worker can outlive its record or run without retained-result space.
3. **JOB-INV-003** — Canonical input retains ProjectSnapshot and its complete
   immutable asset closure. ExpectedRevision comparison and capture are serialized
   by the canonical owner; stale/foreign preconditions refuse before admission.
   Every status/result names the captured ProjectRevision. Later edits, project
   close, live-bank mutation or requester disconnect cannot alter that capture.
4. **JOB-INV-004** — Legacy input retains an owned ProjectFile and immutable
   metadata, shape and PCM for every referenced sample. Hold existing sample
   library read custody throughout complete closure capture/validation and byte
   accounting. Missing material or invalid capture conditions refuse. A separate
   checked host-lifetime LegacyCaptureId identifies collected material; it is not
   a ProjectRevision or an assertion of transactional coherence across V1 owners.
   No worker receives mutable SharedSong/SampleLibrary as future input. Preserve
   actual reconstruction diagnostics. A legacy CLI file capture hashes and
   decodes the same retained input bytes; separately hashing and reopening its
   path cannot establish the receipt's input identity under concurrent replacement.
   Conversion returns proposed/output content
   and never invents a canonical source revision.
5. **JOB-INV-005** — Reserve the entire declared output set before queue admission,
   including each aggregate output and any actual legacy CLI companion receipt.
   Use proven canonical parent-directory identity to cover filename case aliases
   and symlinked parent spellings. If the host lacks a proven directory-identity
   key, select one global destination lease that conflicts with every output job.
   Never guess lexical basename equality. Conflicting sets refuse atomically;
   workers never write while waiting for a lease. Retain leases through all I/O
   and terminal retention until JOB-INV-016 permits release.
6. **JOB-INV-006** — Queued, Running, Discarding and Publishing are nonterminal;
   Succeeded, Failed and Cancelled are terminal. Cancellation-requested is separate
   telemetry. Dispatch, cancel, publication reservation and terminal publication
   serialize under one cold record owner. Exactly one terminal publication wins;
   stale/foreign worker reports never overwrite it. No observer infers completion
   from worker disappearance or progress reaching its total.
7. **JOB-INV-007** — A queued cancellation wins against dispatch under that owner
   and prevents worker execution. Running cancellation reports Requested until
   observed between bounded work units. Before publication, cancellation selects
   Discarding, performs explicit cleanup outside the lock, and becomes Cancelled
   only with no newly published destination and complete temporary cleanup.
   Failed or unknown cleanup becomes Failed with paths and retained custody.
   Repeated cancellation does not mint work or change a terminal result.
8. **JOB-INV-008** — Before replacing any destination, finalize, flush, sync and
   hash job-owned temporary outputs, then atomically check cancellation and
   reserve Publishing for the same worker generation. If cancellation won, follow
   JOB-INV-007. Otherwise later cancellation is TooLate and cannot select Cancelled,
   even when publication later fails. Perform OS I/O outside the record lock.
   Reservation alone does not prove any publication outcome, including absence
   of publication. No destructor is evidence of
   successful finalize, replacement, durability or cleanup.
9. **JOB-INV-009** — The owner retains a bounded publication journal naming every
   owned temporary and declared destination. Register each temporary path before
   its creation attempt; no worker creates unjournaled custody. Record each observed replacement,
   directory-durability and companion step separately. Publish WAV before its
   actual legacy CLI receipt companion. After replacement, a later error yields
   Failed with the actual known artifact/digest and failed stage, never a claim
   that nothing was written. Preserve older companions without relabelling them.
   No cross-file atomicity is asserted.
10. **JOB-INV-010** — A supervised worker panic is caught/joined off audio. If a
    reserved publication step has no observed result, publish Failed with
    PublicationOutcomeUnknown, known artifacts and possibly published destinations
    separately. CleanupFailed and CleanupOutcomeUnknown retain paths/custody.
    File existence, a matching old digest or an old receipt does not establish
    that this invocation published. No uncertain result becomes Succeeded.
11. **JOB-INV-011** — Progress is shared bounded lossy telemetry: explicit stage,
    typed work unit, completed work and known/indeterminate total. Known completed
    work never exceeds total or decreases within a stage; a stage change is
    explicit. Separate item/frame/byte counters rather than mixing units. Check
    all aggregate products and sums before work. Progress updates and cancellation
    checks occur between render calls, outside DSP callbacks. Migrate/adapt GUI
    ExportProgress under this mechanism rather than retaining an independent one.
12. **JOB-INV-012** — A terminal typed envelope retains JobId, captured input
    identity, actual terminal state, ordered diagnostics, exact typed options,
    payload and artifact/custody facts. Render payloads name renderer identity,
    output digest/shape and effective mix. Analysis and conversion use domain
    payloads. Completion never changes a canonical revision, history, active
    path or saved marker. Stale results are labelled and remain retrievable.
13. **JOB-INV-013** — Unchanged serialized RenderReceipt v1 may accompany only an
    actual legacy CLI file invocation with its real input-file digest and argv.
    GUI/MCP/canonical jobs invent neither file provenance nor argv; they initially
    publish WAV only and retain their typed result in memory. A new serialized
    companion or changed protocol/persisted meaning requires a separately approved
    versioned closed schema. This contract grants no such approval.
14. **JOB-INV-014** — Each offline child render uses an independently admitted
    prepared stream and the existing StreamEpoch authority. SampleTime starts
    at zero in that epoch; requested plan/musical range remains a separate typed
    offset. Aggregates retain the same input capture across all children. A job
    identity or revision never supplies an epoch or rebases original exact notes.
15. **JOB-INV-015** — UntilForgotten is the sole initial retention policy. Transport
    loss does not cancel, forget or evict a record. Retain its capture/assets,
    terminal result, destination leases and cleanup custody. Authorized enumeration
    recovers jobs after a lost start reply. Repeating start is not implicit retry
    deduplication. Full retention refuses new admission visibly.
16. **JOB-INV-016** — Only terminal exact-result acknowledgement plus explicit
    forgetting releases a record. Nonterminal work, unresolved failed/unknown
    cleanup and unresolved publication refuse release. Fence/join the worker
    before resolution; merely requesting cancellation is not a fence. For every
    remaining known or possible temporary, resolution must either establish its
    removal or record an authorized owner's explicit custody transfer/abandonment.
    That owner acknowledges each exact path and its actual KnownPresent,
    KnownAbsent or PresenceUnknown outcome, the remaining removal failure or
    uncertainty, and responsibility/disposition of that custody. No observation
    or acknowledgement alone is silently treated as removal. Transfer/abandonment
    permits release of that custody without pretending cleanup succeeded.
    Record known/possibly published destinations and explicitly acknowledge any
    unresolved historical publication; later inspection never establishes past
    publication. Append all resolution/disposition facts without rewriting the
    original terminal failure or uncertainty. Acknowledge the exact terminal
    result and latest checked resolution ordinal before forgetting. An older
    acknowledgement cannot release newer facts. Counter exhaustion refuses and
    retains custody. No job may forget a stuck/unfenced worker through this path.
17. **JOB-INV-017** — Forget/acknowledge of an already released same-registry JobId
    returns AlreadyReleased without affecting another record. Never reuse expired
    ordinals or a row generation. Foreign registry identities refuse. Compact
    released-ID knowledge may use the admitted high-water mark because admission
    allocates without ordinal holes; no unbounded tombstone ledger is required.
18. **JOB-INV-018** — Normal shutdown stops admission/dispatch, requests
    cooperative cancellation before publication, and nonblockingly observes
    worker completion. Join only an observed finished worker off audio; never
    block the UI/control caller waiting for a running worker. Publishing work
    reports its real outcome. Enumerate retained results, failed/unknown cleanup,
    possibly published outputs and outstanding workers. Default close returns a
    structured NotReady inventory while any worker, record or custody remains,
    retaining the queryable/resolvable application registry. The authorized owner
    can inspect/acknowledge/dispose results, complete cleanup or explicitly resolve
    remaining custody under JOB-INV-016, forget resolved records, and retry close.
    Ready requires all workers fenced/joined and all records/leases released.
    A blocking OS call may keep shutdown NotReady; do not detach its worker or
    pretend it stopped. The optional exceptional whole-process abandonment below
    is a separate authorized data-loss action, never implicit Quit or graceful
    completion. Whole-process crash/abort loses the in-memory registry; durable
    job recovery is not promised.
19. **JOB-INV-019** — The host declares finite typed limits for retained records,
    queued/running workers, capture/asset/preparation bytes, aggregate items/frames,
    diagnostics, result material and artifact/custody metadata before admission.
    Reserve a bounded failure-result path as well as success payload space.
    Exceeding a worker result bound yields Failed/ResourceLimit with complete
    artifact/custody facts, never silent truncation of those facts. Human-readable
    diagnostic text may be bounded only with explicit truncation indication;
    codes, stages and custody cannot disappear to fit a message budget.
20. **JOB-INV-020** — Validate requested sample rate at job admission before
    HostProfile construction. LIMIT-0004 failure names the requested rate and
    supported range; profile-construction refusal alone does not discharge this
    job-facing error. Check requested duration, tail, frames and all child-work
    products without overflow before rendering. Keep requested and effective
    supported options distinct; never silently clamp invalid external input.
21. **JOB-INV-021** — GUI polling, blocking CLI orchestration and short MCP job
    actions observe the same retained lifecycle/result. Adapter disconnection is
    separate from job cancellation. Internal adapter conformance precedes any
    new external facade. Apply authority checks to reads, cancellation, resolution
    and release as well as start; do not use knowledge of JobId as authorization.

## Types and ownership

The application owns JobRegistryInstanceId, JobOrdinal, JobId, LegacyCaptureId,
TerminalResultId, ResolutionOrdinal, worker generations, typed budgets and
destination leases. The terminal ID identifies one immutable terminal result;
the current acknowledgement also names its latest resolution ordinal (initially
zero). Resolution is append-only; it does not replace that terminal result.
A resolution inventory distinguishes KnownPresent, KnownAbsent and PresenceUnknown
for each owned/possibly remaining temporary, and records any explicit custody
recipient or owner-authorized abandonment. Historical Failed/Unknown remains
visible even after that custody is resolved for release.
CloseResult is Ready or NotReady with exact retained-record/worker/custody
inventory; neither branch is inferred from a timeout or transport failure.

The host owns a closed canonical-or-legacy capture enum and closed worker/result
families. A generic cold registry may retain those host types without adding a
normal V1, Sound Core or frontend dependency to Project Core. Worker access is
immutable except for its own prepared renderer, temporary sink and bounded
progress publication. The record retains custody independent of worker unwind.
Do not expose a mutable canonical owner or mutable sample bank through a handle.

## Lifecycle and timing

| Point | Required observation and custody |
|---|---|
| Refused admission | No worker/output/ID committed; existing records and documents unchanged |
| Admitted Queued | Complete immutable capture, result capacity and output leases retained |
| Running | One exact worker generation and permit; requested cancellation remains nonterminal |
| Discarding | Explicit cleanup in progress; no claim of Cancelled yet |
| Publishing | Cancellation TooLate; each actual I/O outcome recorded independently |
| Terminal | Exact immutable result retained with capture, leases and unresolved custody |
| Resolution | Worker fenced; remove each temporary or explicitly transfer/abandon its exact acknowledged remaining custody; preserve historical failures |
| Forget | Exact acknowledged resolved result releases resources once; identity never reused |
| Normal close | Return NotReady with retained queryable inventory until workers and acknowledged custody are released |

### Exceptional whole-process abandonment

The internal contract permits a distinct exceptional action for an authorized
owner who chooses to lose the in-memory runtime despite a stuck worker. Ordinary
close never selects it, and no new GUI or wire action is introduced by this
specification. It cannot masquerade as forgetting one unfenced job.

First stop admission/dispatch and freeze new ordinary registry actions and new
worker temporary-path reservations under the same cold owner. Already reserved
I/O may still finish; its paths and declared destinations are already journalled.
Retain worker observations and take a versioned inventory naming every retained JobId,
input/result identity, worker join state, temporary path with known/unknown
presence, known artifact, possibly published destination, and unresolved cleanup
or publication stage. The owner's explicit acknowledgement must name this exact
inventory generation and state that results/custody will be lost and pending
outputs may have been or may still be published before process termination.
Compare that inventory generation and authorize abandonment atomically under
that owner. If custody/result/worker facts changed before authorization, refuse
its stale acknowledgement and require a new one. Lossy progress alone need not
change this generation. After authorization, later observations remain journalled;
only already inventoried I/O can finish, and its possible outcomes are covered
by the explicit pending-output acknowledgement. No new custody is admitted.
The bounded owner must pre-reserve inventory/failure capacity; inability to form
that complete inventory refuses exceptional authorization, not its contents.

Only after that separate exact acknowledgement may the host authorize actual
whole-process termination. It never detaches a continuing worker or destroys a
live registry while the process continues. Until termination, keep the registry
and worker custody and report AbandonmentAuthorized/termination pending. No
cleanup, terminal job success, stopped worker or graceful Ready is claimed.
Process termination and OS side effects can still leave unknown output state;
there is no durable recovery or atomic rollback promise. This exceptional loss
is distinct from fenced terminal temporary-custody disposition in JOB-INV-016.

## Failure and diagnostics

Boundary refusal names authority, precondition, unsupported request or exhausted
resource and creates no job. Admitted work failures retain their captured input,
stage and ordered diagnostics. Spawn failure, worker panic, cancellation,
finalization failure, replacement failure, post-replacement durability failure,
companion failure and cleanup failure have distinct observable outcomes.
Disposing/forgetting a result releases its in-memory capture/result custody; it
never implicitly deletes a published user output. Job cleanup removes only its
owned temporary files. Transferring/abandoning failed temporary custody records
that actual disposition and never changes historical failure into clean removal.
Never let a generic I/O error erase known publication or surviving temporary
custody. Cancellation after publication reservation cannot erase an artifact.

## Real-time and resource constraints

Registry locks, capture/asset reads, sink I/O, hashing, spawn/join, retention and
result disposal run off audio. Existing HostProfile admission governs each
prepared renderer; the job adds whole-aggregate and retained-service budgets.
The callback receives prepared bounded engine data, not a registry or sink.
No shipping dependency, manifest, wire or persisted-format change is authorized.

## Conformance tests

These are required falsifiers, not claims that a job implementation exists.

| Invariants | Required executable witness |
|---|---|
| JOB-INV-001–004 | Refuse stale/foreign captures; pin a real render while authoring changes audible material; mutate/drop live legacy sample bank after admission |
| JOB-INV-002,019–020 | Queue/record/worker/result/capture/aggregate/rate exhaustion and worker-spawn failure preserve state, name limits and permit healthy retry |
| JOB-INV-005,015–017 | Case/symlink directory aliases conflict; a retained completed result blocks reuse; conflicting aggregate set leaves no partial lease |
| JOB-INV-006–010 | Barrier before reservation lets cancellation win; barrier after reservation returns TooLate; no interleaving produces Cancelled with new output |
| JOB-INV-008–010,016 | Real finalize/replace/durability/companion failures and injected removal failure retain exact artifacts; panic between I/O and journal acknowledgement remains unknown |
| JOB-INV-011–014 | Aggregate progress is bounded; real typed render result has exact input/options/digest; genuine CLI receipt keeps v1 meaning; stream epochs remain engine-owned |
| JOB-INV-015–018,021 | Lost start reply/disconnected-client retrieval; unresolved cleanup/publication blocks forget; exact owner transfer/abandonment resolves remaining custody without claiming cleanup; stale acknowledgement cannot release newer facts |
| JOB-INV-018–019 | Normal close returns NotReady, keeps custody queryable and never blocks on a running worker; exact exceptional-loss inventory acknowledgements refuse stale generations; callback allocation/deallocation/lock witnesses remain clean |

Named-client transport observations belong to
EVD-0028 (`pertylizer@3363410e:plans/v2/evidence/phase-10b/EVD-0028-external-mcp-client.md`). They cannot prove
the worker retention/cancellation contract by themselves. Existing bounded export
safety tests are a sink control, not qualification of a job-service implementation.

## Unresolved questions

| Question | Blocking? | ADR or task |
|---|---|---|
| Executable qualification of the accepted lifecycle and actual host adapters | Yes before claiming those implementations or Phase 10B complete | ADR-0028 / JOB conformance witnesses |
| Concrete finite host limit values and per-family output/diagnostic sizing | Yes before admitting that family; policy and failure behavior are decided above | First accepted job implementation witnesses |
| New serialized companion, remote facade/authentication or shipping dependency edge | Not needed for the accepted internal contract; requires specific approval before introduction | ADR-0029/ADR-0030 and maintainer |

There is no deferred choice of retention, cancellation winner, directory-lock
fallback, cleanup custody, publication uncertainty or resolution acknowledgement:
the invariants select those coupled policies together. A future repair that
changes those boundaries requires the applicable focused independent review.
