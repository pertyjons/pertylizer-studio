# SPEC: Application Operations and Revisions

| Field | Value |
|---|---|
| Status | Current |
| Created | 2026-10-21 |
| Last reviewed | 2026-12-29 |
| Based on | ADR-0035, ADR-0013, ADR-0014, ADR-0015, ADR-0019, ADR-0103, ADR-0112, ADR-0113 |
| Invariant prefix | APP |
| Supersedes | — |
| Superseded by | — |

## Scope

Canonical mutation preconditions, revision identity, atomic publication, truthful results and save/open boundaries.

## Non-goals

No concrete per-tool wire schema, general retry deduplication, durable history encoding or shared streaming-job
implementation. Recording-specific retry custody is defined in TAKE, not inferred for ordinary operations.
Shared jobs are governed by ADR-0028 and the JOB specification.

## Terminology and accepted decisions

OpenInstanceId identifies one admitted application document lifetime. ProjectRevision identifies an immutable
snapshot in that lifetime. OperationId identifies one admitted operation independently of entities or audio
sequence numbers.

The accepted ADRs in Based on own rationale; this specification owns the current
contract. [ADR-0103](../decisions/ADR-0103-recording-commit-custody-and-retries.md)
selects the recording-specific prepared-publication consumer below.

## Invariants

1. **APP-INV-001** — ProjectRevision is (OpenInstanceId, RevisionOrdinal).
   OpenInstanceId is an application-minted random 128-bit token registered without
   collision among admitted and retained lifetimes; use at most eight attempts,
   fail on entropy/collision exhaustion. Reload and concurrent opens always mint
   new instance tokens even for identical project namespaces. RevisionOrdinal is
   a checked unsigned 64-bit counter starting at zero, increasing once per
   canonical commit. Never persist/reuse it as the next open's precondition.
   Equality identifies the same immutable snapshot within the application lifetime;
   stale/foreign tokens never gain allocation authority. External token encoding
   uses 32 lowercase hex instance digits, `:`, canonical decimal ordinal.
2. **APP-INV-002** — Ordinary mutation requests contain an application-admitted
   OperationId, instance-qualified ExpectedRevision, closed operation kind and
   typed payload. OperationId is (OpenInstanceId, checked operation ordinal), a
   separate newtype/counter starting at one. Validate service authority before
   admitting a request; malformed/unauthorized requests are boundary rejections,
   not fabricated document results. For admitted requests serialize expected-base
   comparison, complete validation and publication. Stage content, allocation,
   immutable assets and a history effect together; stale/invalid/exhausted work
   changes none of the published state. Do not infer idempotence or retry safety.
3. **APP-INV-003** — Every admitted mutation result has OperationId, actual base
   and result revisions, effect Complete/Partial/None, ordered diagnostics,
   compile impact None/Controls/Plan, created references and a deterministic unique
   affected-reference list. Lists are explicitly empty when empty. Item results
   exist only for an explicitly non-atomic bulk coordinator. Atomic operations
   yield Complete on actual change or None on failure/no-op, never Partial.
   Diagnostic severity does not erase a committed effect. No-op publishes no
   history or IDs. A nonempty undo/redo history-position change is an actual
   Application change even if floor reconciliation preserves identical document
   bytes: it is Complete at a fresh revision, with empty affected/created lists
   and None compile impact when no authored record changes. Affected references
   and compile impact are derived from the actual restored records, not copied
   from the original receipt; restored identities are affected, not newly minted.
   Plan dominates Controls; editor-only changes have None impact.
4. **APP-INV-004** — A compound document operation validates its complete final
   candidate and commits one revision/history unit or nothing. Every payload
   schema must declare typed targets, expected ownership, validated values,
   reference/asset/ID effects, compile-impact classification and history effect.
   Creation returns committed IDs; ordinary deletion refuses referenced targets;
   explicit typed cascades declare and validate affected content. References
   include editor focus, group membership and exposed ports. A typed deletion
   operation may explicitly clear/update those editor references atomically with
   its history effect; ordinary deletion has no silent editor-reference exception.
   Connection preview/admission share rules for unchanged state. Each concrete
   operation has a typed payload in `ProjectOperation`, and tests of its admission,
   rollback and history before a consumer uses it.
   Session commands, performance events and jobs are separate operation classes.
5. **APP-INV-005** — Runtime activation is a separately observed result tied to
   document instance/revision and runtime session: pending, active, compile-failed,
   admission-refused or session-ended. An enqueue/commit does not claim audible
   activation. Failed compilation keeps authored content plus a visible failure
   and that same document instance's last valid running plan. For opening, first
   validate the complete authored content and assets. Malformed/invalid input
   refuses without replacing the active project. Valid authored content may open
   editing-only when compilation/admission fails: return explicit diagnostics,
   disable playback and allow repair/save. Before publishing the new instance,
   mint/reserve the new instance and all required resources, stage the complete
   document/result and acquire a serialized old-instance/revision commit reservation.
   Capture compilation/admission outcomes during preparation; their failure
   selects the editing-only outcome above rather than aborting valid content open.
   Content/token/storage failure or a stale precondition leaves the old runtime
   untouched. Only then end the previous runtime owner through the host lifecycle; a new document
   never inherits old-project audio. If no new plan is available, its runtime
   has no active plan and produces silence until an admitted plan is activated.
   No fallible allocation, token minting or content publication remains after
   successful retirement; publish the prepared instance with a no-fail state swap.
   Failure of a post-commit notification reports its actual committed effect.
   Failed host transition preserves the old authored document and reports any
   interruption under the I/O contract. Opening is a document-lifecycle operation,
   not an ordinary within-instance mutation; it declares its old-instance
   precondition and its new-instance/result diagnostics.
6. **APP-INV-006** — Save captures a canonical revision and assets. Advance the
   shared saved-revision marker only after successful atomic persistence of that
   captured revision. Later edits stay dirty. Save As rebinds path only on success;
   Export Copy changes neither active path nor saved marker. A failed save keeps
   the previous valid file/path/marker. Serialize active-document save publication
   in request order per document, preventing an older in-flight save from replacing
   a newer successful save. Capture is immutable even while editing continues.
7. **APP-INV-007** — Optional non-atomic bulk jobs declare stop/continue policy
   and return ordered item outcomes, initial/final revisions and all committed IDs.
   Their Partial effect means at least one actual commit and at least one failed
   item; all-no-op is None. They cannot claim reconstruction rollback is atomic.
   No non-atomic bulk operation exists, so no operation produces
   `OperationEffect::Partial`. A bulk consumer must specify its
   concurrency/interleaving and revision policy before introduction.

## Types and ownership

Application Core owns `OpenInstanceId`, `RevisionOrdinal`, `OperationId`, `OperationEffect`, `CompileImpact`,
`AffectedReference` and `OperationDiagnostic`. Canonical content uses Project Core newtypes. Token strings are
boundary serialization, not primitive domain parameters. History records a committed change unit with
base/result, affected identity closure and retained assets.

## Lifecycle and timing

Validate/admit off audio, stage, publish once, then schedule control/compile work. Output diagnostics are
deterministic in validation traversal order. Session identity is checked separately from document identity.
Undo/redo restores declared content/IDs as a new canonical revision without decreasing allocation high-water.
Canonical Script name reservations are also non-decreasing allocation history:
retain committed names, local IDs and cursor across content restoration, including
while a node is absent from current content or its ScriptStateId changes.
Conflicting histories refuse rather than renumber. An explicit Script source
commit stages source text
and ordered typed `reserve_names` authoring intent together before publication;
runtime compilation never allocates saved parameter identities. Source-commit
preparation may derive the explicit names deterministically from the submitted
source text alone, independently of host/graph state. A parser used for that
preparation must not publish partial name discovery on failure; preserve the
text for editing and require explicit name intent or leave it unreserved until a
later source commit. A canonical compiler reads that published history and
refuses an unreserved name,
without writing back a second document revision. Source text may remain valid
editing-only content when syntax, resource limits or bindings prevent compilation.
External adapters observe one revision stream.

## Recording-specific prepared publication

The [TAKE commit consumer](spec-recording-takes-and-commit.md#recording-application-commit-consumer)
uses these same ordinary candidate, result, revision and history rules. It adds
recording-specific custody and replay; ordinary APP requests remain non-idempotent.
Preparation admits one OperationId and stages all canonical effects without
publication. A prepared capability is non-cloneable and bound to its actual owner
and exact expected base. Final reservation rechecks both and holds exclusive
publication authority; dropping it publishes nothing. Stale/foreign preparation
cannot allocate committed IDs, append history or overwrite a later revision.
A refused/no-op prepared outcome remains an actual None result.

All fallible canonical work, complete result/history storage and resource checks
precede the recording source/quality reservation. The held canonical reservation
then publishes solely by infallible ownership movement. Runtime scheduling and
notification follow that publication and retain their separately fallible
outcomes. The recording owner stores the historical result before responding;
losing a response cannot cause another ordinary execution. TAKE owns bounded
attempt/result/quality acknowledgements and lifetime-close refusal, including
the rule that only acknowledged known-no-effect results permit a fresh attempt.
No runtime SampleTime, epoch or retry ledger enters native project content.

## Project seed and node slots

`SetProjectSeed` sets the project seed as one undoable operation. No operation
removes a seed. Undo of the edit that set the first seed restores its absence
([ADR-0112](../decisions/ADR-0112-setting-the-project-seed.md)).

`CreateSlot` adds a node slot to a pattern with its first lane and exactly one
binding for every placement of the pattern. A missing, repeated or unknown
placement refuses. A binding may be explicitly empty. `BindSlot` sets one
placement's binding to a module of the instrument its track plays; unbinding is
always allowed. A module created earlier in the same edit cannot be bound.
`DeleteSlot` removes a slot and its bindings, and refuses if a lane still uses
the slot after the complete edit ([ADR-0113](../decisions/ADR-0113-node-slots-of-patterns.md)).

## Failure and diagnostics

StaleRevision, StalePreparation, ForeignInstance, InvalidOperation, ReferenceMissing,
ReferenceInUse, ResourceLimit, CounterExhausted and InternalFailure return None
after admission with the actual unchanged revision. StalePreparation means the
history or admitted-asset preparation epoch changed, even when the canonical
revision did not.
ReferenceMissing means
the requested typed, role- and owner-qualified target is unavailable, including an ordinal declared under
another kind or an entity lacking the required role or owner. Use the requested typed target as its
diagnostic path. ReferenceInUse identifies a retained dependency that prevents an explicitly requested
ordinary deletion; its path names that target, and the refusal publishes no part of the edit. An editor layout
that spans a deleted instrument is such a dependency; its path names the instrument.
InternalFailure identifies preparation, encoding or capability failures which do not represent invalid
caller intent. Declaration identities and ownership are prepared by the service rather than supplied
by callers, so a declaration census failure is internal; user-supplied reference failures remain
reference diagnostics. Patch replacement that would discard nodes or edges created earlier in
its atomic edit refuses as InvalidOperation before the declaration census.
Pre-admission syntax/auth failures use separate boundary diagnostics.
Compiler/host failures remain explicit runtime observations. No success result may hide ignored I/O or
sends.

## Real-time and resource constraints

Canonical work and history allocate only off audio under explicit application budgets. Prepared activation
uses existing host limits and retirement. A document commit never waits for audio to take a blocking lock.
Bounded operation record retention must precede any future retry deduplication promise.

## Conformance tests

| Invariant | Tests |
|---|---|
| APP-INV-001 | `a_reopened_identical_document_has_foreign_preconditions_and_separate_operation_ids`, `same_namespace_opens_have_distinct_instances_and_parsed_tokens_are_only_preconditions` |
| APP-INV-002 | `invalid_last_item_rolls_back_content_history_and_ids_and_retry_reuses_only_uncommitted_ids`, `stale_and_foreign_preconditions_report_actual_revision_without_publication` |
| APP-INV-003 | `empty_equal_and_net_zero_edits_need_no_history_capacity_or_compile_work`, `editor_history_reports_actual_effects_without_requesting_compilation` |
| APP-INV-004 | `connection_preview_and_real_admission_share_structural_ownership_and_revision_rules`, `instrument_deletion_refuses_editor_focus_until_explicit_clear`, `module_positions_share_one_instrument_layout_and_survive_undo`, `a_slot_its_lane_and_every_binding_are_one_edit`, `a_new_slot_refuses_missing_repeated_unknown_and_foreign_bindings`, `the_seed_is_set_kept_when_equal_and_absent_again_after_undo` |
| APP-INV-005 | `superseded_compilation_is_not_installed_and_failure_preserves_prior_audible_revision`, `managed_replacement_keeps_valid_unrenderable_successor_editable_and_silent`, `managed_replacement_ends_actual_old_family_before_allocation_free_commit_and_new_activation` |
| APP-INV-006 | `saved_marker_tracks_captured_identity_through_edits_undo_redo_branch_and_trim`, `save_as_then_save_resolves_the_new_path_and_failed_saves_keep_path_marker_and_file`, `export_copy_refuses_every_live_active_alias_and_changes_no_marker` |
| APP-INV-007 | None. No non-atomic bulk operation exists. |

## Unresolved questions

A bulk consumer needs its interleaving and revision policy before use (APP-INV-007).

## Transaction history

The Application boundary retains an ordered sequence of committed whole
transactions and an applied-prefix `HistoryPosition`. The suffix is available
for redo. [ADR-0015](../decisions/ADR-0015-history-representation.md) selects bounded
complete-document snapshots: immutable before/after document captures share
asset blobs. It introduces no persisted history representation.

Undo restores the preceding transaction's before capture; redo restores the
next transaction's after capture. Both use expected-revision admission and the
ordinary prepared/reserved publication capability, mint an OperationId and
publish a fresh canonical revision. They preserve allocation and Script-name
floors, retain the original transaction records and derive affected references
and compile impact from the actual restored content. Content restoration therefore need not reproduce old allocator
metadata or old revision labels. Empty undo/redo is None after revision checks.

A successful new edit discards the redo suffix only at publication. Refusal,
no-op, dropped preparation and stale/foreign capabilities preserve both position
and suffix. Undo/redo never append another transaction or consume a history
slot; they remain available at the retained-transaction limit. Restoration must
satisfy the document, logical preparation and retained-asset budgets after floor
reconciliation. `history_bytes` conservatively charges the fixed reserved entry
array, affected-reference capacities and both before/after snapshot storage
quotes per entry, without sharing credit for captures or PCM. Forward edits
charge the retained prefix and new entry; undo/redo charges every retained entry.
`restoration_bytes` separately admits the actual current capture after floor
reconciliation, including its reachable PCM. Both grants are checked during
preparation and reservation. An insufficient grant refuses publication without
changing canonical state, position or redo; reaching the tip's history-byte
grant refuses new edits rather than evicting undo data. These requested-backing
grants are not unique memory, transient preparation peaks, allocator overhead or
RSS limits. All fallible work precedes the final publication capability.

An opaque Application gesture retains its original owner token, expected revision
and preparation epoch. The token retains no document or asset content. Each update
replaces one complete prepared atomic edit under
the ordinary budgets; pointer-event count never accumulates stored edits. A
failed latest update cannot publish an earlier valid value. Finishing yields an
ordinary PreparedOperation, not a committed receipt or audible preview. Final
reservation/publication and runtime scheduling remain the ordinary Application
path. Drop, stale work, a latest no-op or refusal cannot truncate redo.

History-state identity is an open-instance/committed-operation pair, with ordinal
zero naming the initial history root. It is independent of cursor indices and
fresh undo/redo revision labels, and is not by itself opaque owner provenance.
Explicit cold trim removes exactly an applied prefix, preserving canonical data,
revision, identity floors, current state identity, redo and reserved array
capacity. The base state identity survives trimming. Requests past the applied
cursor and epoch exhaustion refuse without changes; zero trim is a no-op.
Every actual trim advances a checked preparation epoch. Outstanding forward,
undo/redo, no-op and gesture preparations from an older epoch are refused even
when the canonical revision is unchanged. Foreign capabilities remain foreign
and are returned unchanged before checking the epoch. This explicit metadata
reclamation is non-undoable; it is not automatic eviction or orphan collection.
A host may apply its own trim policy. After each successful edit Studio trims to
at most 32 applied steps, and to fewer when its history byte target requires it,
always keeping one. It gives no notice of the removed steps. Whether that bound
and silence are right is an open owner decision.

Explicit cold orphan collection uses a sealed dry-run with opaque owner
provenance, expected revision and preparation epoch. Its bounded sorted report
classifies current/history references, pinned orphans and eligible registry
entries without retaining document/asset pins of its own. Entry-count and
requested-backing limits are prechecked, actual reserved capacity is verified
before returning the report, and report allocation is fallible. These per-request
limits do not replace the trusted host's bound on outstanding plans/reports.

Collection consumes the sealed plan, checks private ownership first, then checks
revision and epoch. A foreign plan is returned unchanged; stale plans refuse
without registry changes. Only explicitly reported candidates may be collected.
Final exclusivity is checked again at removal with Arc::get_mut; other strong or
weak handles defer release and asset-budget credit. Dropping a pin cannot enlarge
an old plan's authorized candidates. An actual release advances the checked
preparation epoch, including release of a zero-byte source asset; a no-op keeps
it unchanged. The result reports only actually released IDs and payload bytes,
not allocator overhead or RSS. Current document/revision, history-state identity,
cursor and redo never change. This releases registry ownership, never asset files.
Fully collected entries leave admission; a later reimport is fresh admission,
with normal digest/byte/encoding checks against all still-retained entries.

The save authority below owns saved markers. [ADR-0019](../decisions/ADR-0019-coherent-authored-history.md)
accepts coherent local/external history. OperationOrigin is trusted host
attribution (Local or External), never authorization or principal identity.
The origin-aware prepare/execute, begin-gesture and history-preparation entry
points bind it at admission; local convenience methods explicitly bind Local.
Opaque preparations, receipts and retained original transactions expose readonly
origin. Final reservation/publication accepts no replacement origin. Refused and
no-op receipts preserve their admitted origin without adding history. Undo/redo
receipts use their own admitted origin and never rewrite retained original
transaction attribution. Both origins use the same runtime publication path.

Gesture origin is fixed at begin and survives updates and stale/epoch refusals.
Recording captures origin at accepted arm and carries it through delayed
preparation, explicit successor attempts and immutable historical replay. Its
later commit caller cannot reclassify the request. Current offline job workers
publish no canonical Application mutation; future mutating consumers must capture
origin when accepting work rather than infer it from worker/join context.

## Canonical capture and same-lifetime rollback

Application issues an opaque CanonicalCapture containing one immutable canonical
ProjectSnapshot, its stable history-state identity and visible asset pins. A
capture validates the expected revision and its explicit conservative retained
storage grant without admitting an operation or changing history. Its quote
includes reachable snapshot backing and inline handles without sharing credit;
it is not RSS or a transient-peak guarantee. Trusted hosts bound concurrent
captures and any separately retained snapshot clones. Only Application constructs
the capability; public revision fields do not confer source authority.

Rollback accepts a capture from the same private open lifetime and an expected
current revision. It uses ordinary operation admission, storage validation,
reservation, epoch fencing and runtime publication. A successful restoration
appends one undoable transaction, reconciles current allocation/Script-name floors
and mints a fresh revision. It preserves restored entity identities, reports them
as affected rather than created, and never adopts the source history identity.
Rollback to the current history identity is a no-op after provenance and revision
checks. Other rollbacks also preserve ordinary no-op semantics: identical content
after floor reconciliation publishes no revision or history and preserves redo.
An append checks available history capacity during preparation, before reservation.
Failed/stale/foreign work cannot truncate redo or change canonical state.
The capture survives explicit history trim; an already prepared rollback is
fenced if reclamation advances its preparation epoch.

Capture is the common source for save and recovery. It does not itself persist
anything, update a saved marker or qualify a cross-reload identity rule.

## Ordered save authority

The cold SaveHost owns one bounded registry of private-lifetime sessions, FIFO
request queues and recovery heads. Its exclusive mutable borrow covers protected
saved/recovered loading and the backend's complete atomic write. Request admission
captures the actual expected Application revision and history identity; callers
cannot substitute a payload or complete a write with a different marker. Save
resolves the active destination at its publication turn, after earlier Save As
outcomes. Every admitted request is published, explicitly cancelled or returned
with its failure identity. Closing refuses outstanding writes.

Only successful manual publication updates the path and saved history marker.
Edits after capture remain dirty; undo to saved is clean despite fresh revisions
and raised allocation floors. Export Copy and autosave never mark a document
saved. Export Copy refuses every active destination, including its own; Save As
refuses another live owner. Backend normalization and fresh filesystem alias
checks precede publication. External filesystem mutation outside this authority
is not fenced. The backend must preserve the previous file on write failure.

Recovery offers come only from the trusted backend. Each session owns one
backend-minted recovery line with one tracked head incarnation. New successful
captures supersede old retirement capabilities explicitly, and stale cleanup IDs
cannot authorize deletion. FIFO provides sequence order; a defensive frontier
consistency guard does not replace exact incarnation checks. Successful manual
save may separately report failed/deferred cleanup. Close reports the outcome of
retiring its own recovery head, and a cleanup failure does not reverse close.
Pending cleanup stays under
bounded root custody after close; clean-close cache snapshots release their RAM
pins because successful persistence already transferred durable asset ownership
to the backend. An unanswered offer blocks autosave until it is answered. Recovered sessions
have no saved marker and preserve their original path when supplied by the codec.
Reopen advances the head incarnation and reports any superseded retirement.

The backend owns separate bounded buffers, errors and durable asset storage.
Host grants cover actual retained registry/queue backing, paths and conservative
capture quotes; returned receipts and caller/worker clones have separate grants.
Preflight failures precede file publication. Private-lifetime provenance refuses
foreign or expired sessions independently of public namespace/revision fields.
Opaque close/replacement preflight guards retain exclusive file authority through
host retirement, after queue, factory, storage and cleanup preflight. Commit
requires unchanged canonical state and no incumbent runtime claims. One-call
close/replace refuses active claims. The trusted host retires actual audio and
confirms that retirement on ApplicationService before commit; no mutable root
access is available while the guard exists. Dropping a guard preserves the file
session, never restarting already retired audio.
