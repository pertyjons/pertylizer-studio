# ADR-0098: Native mixed PCM input custody

| Field | Value |
|---|---|
| ID | ADR-0098 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-20 |
| Last reviewed | 2026-10-20 |
| Related | ADR-0022, ADR-0074, ADR-0088, ADR-0096, ADR-0097 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

The experimental mixed application already owns a finite original PCM take and nominal-clock
monitor through independent producers, worker and audio owners. A native callback needs a host
custodian before it can consume that unique producer. This decision binds the cold application
controller, native callback and existing PCM retirement boundary. It adds no dependency, feature,
unsafe implementation, persisted format, wire change or canonical project revision.

## Decision

**Implementation extension — 2026-10-20.** The
signed-24 delivery (`pertylizer@3363410e:plans/v2/reviews/phase-9-native-signed24-input.md`) adds I24 to the
initial I16/F32 default-format set below. It uses the same custody, complete-block
transport, capacity stop and shutdown law; no ownership or physical timing
boundary changes. The current format/conversion contract is in the
[host specification](../specs/spec-host-io-lifecycle.md).

- Initial native support is the existing upstream CPAL Linux ALSA host under `v2-mixed-app`.
  Device handles are process-local selections, not persisted vector indices or display names.
  Input defaults must select signed-16 or f32, a matching Mono/Stereo layout, one of the existing
  four nominal rates and a prepared callback bound at most 4096. Stored backend period is checked
  before play; callback admission independently rechecks complete frame shape and extent.
- A cold native owner retains both PCM ring backings and the matching private source lifetime
  until the native stream has been dropped/joined. It also retains return-ring and diagnostic
  roots. Early application-control destruction cannot make the callback the final V2 deallocator.
  The return ring has capacity one, one unique sender and one terminal send from callback Drop.
  A failed return is an explicit source-destroyed interruption while its backing roots remain
  retained; it cannot become a successful take. A violated native destruction acknowledgement
  retains roots rather than claiming an unobserved fence; pending shutdown is visible through
  status and a notice, and cold polls retry completion.
- The callback borrows native blocks. A shared f32/signed-16 block loop validates before writes,
  reserves whole-block recording/monitor space and preserves first-frame-only backend metadata.
  Signed-16 normalization uses the existing two-sample frame storage, without heap scratch.
  No callback allocation, V2 root reclamation, lock, logging or new native query is added.
- `RealtimeDenied` is a sticky diagnostic, not a source failure or proof of scheduling quality.
  `Xrun` and other reported backend errors stop further source processing and produce SourceFault.
  DeviceNotAvailable produces DeviceLost, with final-cause precedence over SourceFault; earlier
  reported source faults remain sticky diagnostics. Worker unwinding and an unrequested callback exit
  produce SourceFault. The supported ALSA worker serializes data/error callbacks and destroys
  their captures before its join returns. Other native hosts require their own lifecycle decision.
- SongSwitch owns at most one native endpoint. Its cold poll services source-close/fault and
  recording-limit or original-ring-gap conditions, drops/joins the native stream, obtains its stopped producer,
  releases the lease and completes the identity-matching current/retiring/retained capture.
  An unmatched token remains explicit and blocks another native installation. Controller Drop
  requests source closure and shuts native input before disposing its other controls.
- Preparation and native build/play precede switch publication. Synchronous configuration,
  construction, play or command-ring failure leaves the prior route/publication unchanged and
  disposes prepared owners cold. A builder panic is caught before publication with the receiver
  and retention lease outside its unwind boundary. Asynchronous failure after publication is
  a source interruption, not atomic rollback across a device and the command ring.
- Existing take-capacity semantics remain strict: automatic stop after storage reaches its
  limit can report CaptureGap at the first excluded frame. No limit gap is cleared or relabeled.
  A clean explicit input stop before the limit can complete without ending the mixed session;
  session closure instead keeps SessionEnded. Recording service remains bounded cold work.
- Native adapter-owned structures reserve a fixed 16 KiB inside the existing per-owner 16-MiB
  PCM grant. Backend/system resources remain host-owned. Native custody does not spend the note
  supplement, increase the four-owner registry or turn provisional buffers into qualified costs.

## Falsifiers and verification

Acceptance fails on callback allocation or final V2-root freeing; lost/unmatched producer
ownership; incomplete native shutdown after disable; post-reported-Xrun input admitted as a
continuous take; changed block vacancy/stamp behavior; native build/play failure publishing a
new plan; or uncharged adapter-owned allocation. Controls use a native-stream seam with actual
worker threads, error/panic/early-destruction cases, typed-token mismatch, capacity pressure,
existing nominal-rate/monitor controls and original-sample comparisons.

## Qualification boundary

Input frame numbers count delivered callback data; raw backend timestamps remain uncalibrated
metadata. Complete does not attest physical ADC continuity. ALSA soft-resume and partial-read
suspend paths can discard data without a CPAL error callback; that is an upstream residual.
CPAL-owned callback/error allocation and native teardown latency remain host qualification work.
No physical timing, production capacity/endurance, estimator acceptance or Phase 9 exit follows.
Canonical sample assets and project transactions remain Phase 10 work.

## Specification and review

The host lifecycle specification carries the native attachment law. The experimental controller
API selects process-local ALSA handles and constructs an input configuration from the device
default. The GUI delivery (`pertylizer@3363410e:plans/v2/reviews/phase-9-autonomous-completion.md#native-input-gui-frame`)
adds process-local endpoint selection and diagnostics over this custodian. Local diagnostic forks and raw measurement
helpers are outside this repository and are not application dependencies.

Independent read-only Claude design consultation closed the error policy and cold shutdown
ownership questions before implementation. Final acceptance additionally requires the core
repository gate, mixed-feature tests and an independent uncommitted review. A false behavioral
claim, contract hole or unsafe ownership boundary blocks acceptance; optional detail does not.
