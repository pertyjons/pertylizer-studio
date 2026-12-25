# ADR-0103: Recording commit custody and bounded retries

| Field | Value |
|---|---|
| ID | ADR-0103 |
| Status | Accepted |
| Phase | 10B |
| Created | 2026-10-27 |
| Last reviewed | 2026-10-27 |
| Related | ADR-0024, ADR-0035, APP-INV-002, TAKE-INV-005 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

The immediately next recording consumer needs a final quality/publication cut,
exclusive raw-data custody and bounded retry acknowledgements that survive lost
responses. These are cross-component ownership and correctness boundaries.
ADR-0024 already requires retained takes, atomic commit and exactly-once retry;
this decision supplies its previously unspecified in-memory consumer protocol.
It does not replace the capture, projection or ordinary transaction contracts.

## Decision boundary

Choose a serial cold recording/application owner, one reserved ledger row per
capture, caller-known attempt identities, immutable exact results and explicit
quality acknowledgement/disposal. No persisted format, existing wire meaning,
shipping dependency or general retry API is changed. A future external adapter
must specify its own approved protocol before exposing this service.

## Evidence

The recording design (`pertylizer@3363410e:plans/v2/phase-10b-recording-design.md`) states the concrete
source, mapping, publication, accounting and failure falsifiers. The retained checkpoint review (`pertylizer@3363410e:plans/v2/reviews/phase-10b-checkpoint-review.md`)
identified two recording defects and confirmed their repairs before commit
`1c885473`: final armed-state recheck and first-attempt mapping/tempo validation.
That report does not separately enumerate an acknowledgement/close/capacity
conclusion. The consumer review (`pertylizer@3363410e:plans/v2/reviews/phase-10b-recording-contract-review.txt`)
inspected acknowledgement, close and capacity as well as publication. Its
focused reread (`pertylizer@3363410e:plans/v2/reviews/phase-10b-recording-contract-rereview.txt`) and
final bounded reread (`pertylizer@3363410e:plans/v2/reviews/phase-10b-recording-contract-final-review.txt`)
confirmed the first-attempt, Arm-loss and evidence-scope repairs. Design
acceptance is not implementation qualification.

At baseline `1c885473`, `DocumentRevisionOwner::prepare` retains immutable
validated candidates; `ApplicationCore::execute` combines application-level
preparation and publication. The next code slice must split those steps without bypassing the
same ordinary validation/result/history machinery. Existing exact-input note
projection exclusively borrows its recorder and therefore cannot itself be held
through an unrelated fallible application preparation.

## Options

1. Replay ordinary operations without a ledger: simplest, but a lost success
   response permits duplicate insertion and cannot satisfy TAKE.
2. Keep an unlimited result cache: avoids some retry ambiguity but violates
   bounded capture/result custody and cannot safely release late-fault state.
3. Reserve one bounded row before arming, with one exact live attempt/result,
   explicit successor acknowledgement and serial publication: selected. It
   retains raw data and makes full capacity an admission refusal.

## Decision

The [TAKE consumer contract](../specs/spec-recording-takes-and-commit.md#recording-application-commit-consumer)
and [APP exception](../specs/spec-application-operations.md#recording-specific-prepared-publication)
are the current implementable rules accepted with this decision.

Use one serial owner for recorder, canonical application, reservations and
ledger. For the initial exact-software implementation, any armed/active capture
refuses preparation and final reservation; a new Arm cannot bypass the second
check. All fallible canonical preparation precedes a source-fenced final quality
reservation. An exclusive borrowed canonical reservation then publishes only
preallocated state. Compilation and notification follow the actual commit.

A successful historical result is immutable even if later input faults the
retained take. Replay returns that same result plus separately current quality.
Only acknowledged known-no-effect outcomes permit a checked successor attempt;
a successful capture cannot be inserted a second time as a retry. A caller knows
attempt and acknowledgement identities before a lossy call. No stale response
or acknowledgement can release a successor's result or newer quality.

The first attempt must retain its exact armed base, target, source interval,
destination mapping, mode and quantization. A conflict first returns known-no-effect; only its
acknowledged successor can select a new same-instance base/target/mapping.
Retries still retain the armed source interval, mode and quantization. Changing
those, or intentionally reusing a successful capture, requires a separate
explicit transformation/copy workflow, not retry. This is a deliberate initial
consumer restriction on ADR-0024's retained-data reuse rationale. An interrupted
replace arm additionally requires explicit selection/preview of its full armed
interval, including any unrecorded remainder, or refusal/disposal; the consumer
never infers a shorter replace interval from the captured prefix. Every attempt
validates its complete mapping and observed recovery-quality version. Authorized
enumeration recovers an admitted Arm and its actual attempt capability after a
lost response; repeating Arm is never an implicit retry. Original capture timing and tempo remain unchanged. Close,
new/open and supported owner shutdown refuse until every retained capture row
is explicitly resolved, sources quiescent and current quality acknowledged.
Whole-process crash recovery and cross-instance transfer are not promised.

## Consequences and risks

- Accepted cost: serial capture/commit exclusion, conservative capacity charging,
  explicit result/quality acknowledgement and explicit disposal before close.
- Safety control: exact base/owner capabilities, final source/quality cut, no
  fallible canonical publication, non-reused identities and no implicit eviction.
- Revisit: a concurrent/hardware consumer needs a proven producer fence or source
  quiescence protocol before crossing this cut. It cannot inherit the serial
  proof by reading a quality version once.
- Required work remains: real mapped PCM production, note/audio operations,
  audio replace semantics and execution, lost-response/late-fault tests, runtime
  host integration and complete Phase 10B qualification. An overdub-only audio
  insertion that refuses replace cannot close that requirement.

## Specification update

The TAKE-INV-005 consumer subsection and APP prepared-publication exception
are current requirements. Their selected retry policy is specific
to recording and leaves ordinary APP operations without deduplication.

## Review

Fresh Claude Code readers, independent of the Codex author family, performed
the retained semantic review and focused rereads themselves with read-only tools,
slash commands disabled and empty MCP configuration; all commands exited zero.
The first review verified the publication cut, serialized owner, replay/quality
acknowledgements, close and storage rules, and identified first-intent/Arm-loss
and record-consistency defects. The rereads confirmed those repairs.

The final read found one contradictory test-list sentence. Its requested minimal
repair now says a moved-placement/tempo edit makes the first attempt conflict
against its armed base; only an acknowledged successor supplies new validated
mapping. Author self-audit checked that wording against the unchanged accepted
first-attempt rule in TAKE/APP and this decision; it introduces no new boundary.
The previously noted destination-mapping and interrupted-replace restrictions
are explicit in all three current artifacts. No blocking finding remains.

Implementation still needs independent boundary-code review and executable
qualification. No phase exit, hardware mapping or audio-replace implementation
is accepted by this contract. False facts, contradictions, unfillable contracts,
unsafe publication or unaccounted custody block its consumers; optional detail
does not.
