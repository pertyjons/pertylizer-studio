# SPEC: Long-Running Jobs

| Field | Value |
|---|---|
| Status | Current |
| Phase | 10B/10E |
| Created | 2026-10-27 |
| Last reviewed | 2026-12-29 |
| Based on | ADR-0028, ADR-0027, ADR-0032, ADR-0035 |
| Invariant prefix | JOB |
| Supersedes | — |
| Superseded by | — |

[ADR-0028](../decisions/ADR-0028-long-running-job-contract.md) accepted this
contract. Its evidence is
EVD-0028 (`pertylizer@3363410e:plans/v2/evidence/phase-10b/EVD-0028-external-mcp-client.md`).

## Scope

Application-owned immutable job capture, admission, worker custody, progress,
cancellation, publication, truthful results, retention and internal adapters.
Every job captures a canonical project snapshot.

## Non-goals

This contract defines no external facade, protocol, serialized receipt or remote
authorization. It promises no durable job recovery, cross-file atomicity or hard
interruption of blocking OS I/O. Completion does not mutate the canonical
document. Project Core gains no normal Sound Core or frontend dependency.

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
   As built, Analyze renders and exports on its own threads, and the one-shot
   `--audition` command writes its own file. Neither uses the registry. Their
   file writers use a temporary file and never replace an existing one. Whether
   they must become jobs is an open decision.
2. **JOB-INV-002** — Admission validates service authority and the input revision,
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
4. **JOB-INV-004** — Retired: it governed input captured from the V1 application,
   which is not in this repository.
5. **JOB-INV-005** — Reserve the entire declared output set before queue admission,
   including each aggregate output.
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
   reserve Publishing for the same worker. If cancellation won, follow
   JOB-INV-007. Otherwise later cancellation is TooLate and cannot select Cancelled,
   even when publication later fails. Perform OS I/O outside the record lock.
   Reservation alone does not prove any publication outcome, including absence
   of publication. No destructor is evidence of
   successful finalize, replacement, durability or cleanup.
9. **JOB-INV-009** — The owner retains a bounded publication journal naming every
   owned temporary and declared destination. Register each temporary path before
   its creation attempt; no worker creates unjournaled custody. Record each observed replacement
   and directory-durability step separately. After replacement, a later error
   yields Failed with the actual known artifact/digest and failed stage, never a
   claim that nothing was written. No cross-file atomicity is asserted.
10. **JOB-INV-010** — A supervised worker panic is caught/joined off audio. If a
    reserved publication step has no observed result, publish Failed and leave
    that step `InFlight`, which `PublicationFact::has_unknown_outcome` reports.
    Known artifacts and possibly published destinations stay separate.
    `CleanupFailed` and `CreationUnknown` temporaries retain paths/custody.
    File existence, a matching old digest or an old receipt does not establish
    that this invocation published. No uncertain result becomes Succeeded.
11. **JOB-INV-011** — Progress is shared bounded lossy telemetry: explicit stage,
    typed work unit, completed work and known/indeterminate total. Known completed
    work never exceeds total or decreases within a stage; a stage change is
    explicit. Separate item/frame/byte counters rather than mixing units. Check
    all aggregate products and sums before work. Progress updates and cancellation
    checks occur between render calls, outside DSP callbacks.
12. **JOB-INV-012** — A terminal typed envelope retains JobId, captured input
    identity, actual terminal state, ordered diagnostics, exact typed options,
    payload and artifact/custody facts. Render payloads name renderer identity,
    output digest/shape and effective mix. Analysis and conversion use domain
    payloads. Completion never changes a canonical revision, history, active
    path or saved marker. Stale results are labelled and remain retrievable.
13. **JOB-INV-013** — Retired: it governed the V1 command-line render receipt.
    Jobs publish WAV only and keep their typed result in memory. A serialized
    companion needs a separately approved versioned closed schema.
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
    pretend it stopped. Whole-process crash/abort loses the in-memory registry; durable
    job recovery is not promised.
    As built, Studio does not use this close. It refuses to quit while the registry holds
    any record, so no worker or custody is left when it quits. It leaves admission open and
    cancels nothing, because the window can stay open for another reason.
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
    separate from job cancellation. Apply authority checks to reads, cancellation, resolution
    and release as well as start; do not use knowledge of JobId as authorization.

## Types and ownership

`JobRegistry` in `perty-project` owns the records. `JobRegistryInstanceId`,
`JobOrdinal` and `JobId` identify them, and `JobLimits` holds the finite budgets.
`ResultToken` names one job's terminal result and its latest `ResolutionOrdinal`,
which starts at zero. Resolution is append-only; it does not replace that
terminal result. `TemporaryFact` and `PublicationFact` form the custody journal.
A `Resolution` records removal, transfer to a named owner or abandonment. The
last two carry the presence as KnownPresent, KnownAbsent or PresenceUnknown.
A historical failure or unknown outcome remains visible after its custody is
resolved for release. `CloseResult` is Ready, or NotReady with the retained
records; neither branch is inferred from a timeout or transport failure.

The host supplies closed option and result families. The registry retains those
types without a normal Sound Core or frontend dependency in Project Core. Worker
access is immutable except for its own prepared renderer, temporary sink and
bounded progress publication. The record retains custody independent of worker
unwind. Do not expose a mutable canonical owner through a handle.

## Lifecycle and timing

| Point | Required observation and custody |
|---|---|
| Refused admission | No worker/output/ID committed; existing records and documents unchanged |
| Admitted Queued | Complete immutable capture, result capacity and output leases retained |
| Running | One worker and permit; requested cancellation remains nonterminal |
| Discarding | Explicit cleanup in progress; no claim of Cancelled yet |
| Publishing | Cancellation TooLate; each actual I/O outcome recorded independently |
| Terminal | Exact immutable result retained with capture, leases and unresolved custody |
| Resolution | Worker fenced; remove each temporary or explicitly transfer/abandon its exact acknowledged remaining custody; preserve historical failures |
| Forget | Exact acknowledged resolved result releases resources once; identity never reused |
| Normal close | Return NotReady with retained queryable inventory until workers and acknowledged custody are released |

### Exceptional whole-process abandonment

Not implemented. Ordinary close is the only path. An action that ends the process
despite a stuck worker needs its own approval. It must require the owner's
acknowledgement of an exact current inventory of jobs, worker states, temporaries
and possibly published outputs, and must not claim cleanup, success or a stopped
worker. Under ADR-0028 clause 10 it must also:

- freeze new registry actions and reservations of temporary paths;
- check the generation of the inventory and refuse an acknowledgement of an older one;
- never detach a worker that continues, and keep custody until the process ends.

## Failure and diagnostics

Boundary refusal names authority, precondition, unsupported request or exhausted
resource and creates no job. Admitted work failures retain their captured input,
stage and ordered diagnostics. Spawn failure, worker panic, cancellation,
finalization failure, replacement failure, post-replacement durability failure
and cleanup failure have distinct observable outcomes.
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

## Conformance tests

| Invariant | Tests |
|---|---|
| JOB-INV-001 | `finite_retention_and_nonblocking_close_keep_real_running_worker_custody` checks increasing ordinals. Gaps: identity collision, ordinal exhaustion, and the open decision above. |
| JOB-INV-002 | `failed_spawn_retains_terminal_result_and_releases_worker_permit_for_healthy_retry`, `invalid_start_options_create_no_job_and_real_compile_failure_keeps_stage` |
| JOB-INV-003 | `real_worker_pins_canonical_input_across_service_edit_and_retains_until_exact_release`, `actual_running_render_keeps_its_capture_while_editing_and_cancels_without_pcm`, `queued_native_render_cancels_without_output_and_stale_start_refuses` |
| JOB-INV-004 | Retired. |
| JOB-INV-005 | `worker_uses_admitted_paths_when_requested_output_parent_is_a_symlink`, `actual_publication_barriers_order_cancel_and_hold_destination_lease_through_result_release`. The registry uses the global destination lease. |
| JOB-INV-006, 007 | `queued_native_render_cancels_without_output_and_stale_start_refuses`, `cancellation_at_each_worker_boundary_stays_cancelled_and_cleans_real_temporaries`, `cancellation_after_worker_outcome_is_fixed_is_too_late_before_join`, `only_actual_join_publishes_terminal_including_late_host_destructor_panic` |
| JOB-INV-008 | `actual_publication_barriers_order_cancel_and_hold_destination_lease_through_result_release` |
| JOB-INV-009 | `real_wav_export_keeps_pinned_pcm_and_records_actual_publication_and_sync`, `failed_directory_durability_keeps_known_replaced_artifact_and_failed_result` |
| JOB-INV-010 | `failed_cleanup_and_unobserved_real_rename_require_explicit_exact_resolution` |
| JOB-INV-011 | `result_and_whole_job_work_bounds_fail_truthfully_and_allow_healthy_retry` refuses progress beyond the admitted work. Gap: no test reports decreasing work within a stage. |
| JOB-INV-012 | `actual_render_and_analysis_keep_captured_audio_after_later_edits`, `conversion_and_render_share_the_registry_and_keep_original_assets_after_edits`, `typed_failure_stage_survives_different_last_progress_stage` |
| JOB-INV-013 | Retired. |
| JOB-INV-014 | Gap: no job test asserts the stream epoch or zero-based sample time of a child render. |
| JOB-INV-015 | `finite_retention_and_nonblocking_close_keep_real_running_worker_custody`, `disconnect_preserves_jobs_accounts_uncertain_submission_and_nonblocking_close` |
| JOB-INV-016 | `failed_cleanup_and_unobserved_real_rename_require_explicit_exact_resolution` |
| JOB-INV-017 | `real_worker_pins_canonical_input_across_service_edit_and_retains_until_exact_release` checks AlreadyReleased. Gap: no test presents a foreign registry identity. |
| JOB-INV-018 | `finite_retention_and_nonblocking_close_keep_real_running_worker_custody`. Studio only asks whether it can quit and leaves admission open: `a_finished_export_makes_way_for_the_next_and_for_quitting` |
| JOB-INV-019 | `result_and_whole_job_work_bounds_fail_truthfully_and_allow_healthy_retry`, `exported_capture_options_and_result_keep_their_registry_byte_charges_until_released`, `bound_diagnostic_text_unconditionally_marks_truncation_for_ascii_and_utf8` |
| JOB-INV-020 | `invalid_start_options_create_no_job_and_real_compile_failure_keeps_stage`, `occupied_repeat_passes_match_explicit_requests_and_limit_refuses` |
| JOB-INV-021 | `grants_revocation_operator_isolation_custody_stale_revision_and_lease_refusals`, `disconnect_preserves_jobs_accounts_uncertain_submission_and_nonblocking_close`. Both use the conformance host of the [MCP specification](spec-mcp-delivery.md). |

## Unresolved questions

| Question | Blocking? | Owner |
|---|---|---|
| Whether Analyze's renders and exports and `--audition` must use the registry (JOB-INV-001) | No | Maintainer |
| A serialized companion, a remote facade or a new shipping dependency | Before introducing one | Maintainer |
