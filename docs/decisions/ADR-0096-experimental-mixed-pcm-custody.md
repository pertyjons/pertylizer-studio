# ADR-0096: Experimental mixed PCM custody

| Field | Value |
|---|---|
| ID | ADR-0096 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-19 |
| Last reviewed | 2026-10-19 |
| Related | ADR-0022, ADR-0024, ADR-0074, ADR-0088, ADR-0094, ADR-0095 |
| Supersedes | — |
| Superseded by | [ADR-0097](ADR-0097-mixed-pcm-nominal-rate-pairs.md) extends nominal rate admission; [ADR-0098](ADR-0098-native-mixed-pcm-input-custody.md) adds native ALSA custody |

## Extension

[ADR-0098](ADR-0098-native-mixed-pcm-input-custody.md) adds Linux ALSA native custody
and a third retained lifetime holder until the native callback is fenced.

[ADR-0097](ADR-0097-mixed-pcm-nominal-rate-pairs.md) extends this decision's nominal rate
admission and monitor extents. The monitor buffer policy for equal nominal pairs and original
capture custody below remain in force; read the historical unequal-rate refusal against that extension and the current specs.

## Durable boundary and verified premises

The mixed application needs an input/worker/audio ownership contract before original external PCM
can share its playback lifetime. ADR-0074 already provides a concurrent rehearsal transport:
separate original-recording and lossy monitor rings, a cold take worker and the existing
nominal-rate monitor resampler. Reusing its source avoids a second implementation with different
loss behavior. The physical example retains its original backend timestamp metadata and API.

This slice adds opt-in software attachment under `v2-mixed-app`, not physical backend selection,
native stream fencing, project assets or calibrated timing. It adds no dependency, feature,
persisted contract or unsafe code. A mutex around the serial simulator would violate the callback
boundary. Independent preallocated owners preserve that boundary and expose original PCM separately
from monitor resampling.

## Decision frame

- A selected mixed owner may additionally prepare one finite PCM capture with matching Mono/Stereo
  input/output layouts and equal nominal rates in 44.1/48/96/192 kHz. Other nominal rate pairs
  explicitly refuse. Independent oscillator drift remains a separate clock concern, including at
  equal rates. Callbacks admit at most 4096 frames. Original recording and monitor rings each
  reserve 8192 frames. A take reserves at most one nominal input second. The monitor targets 4096
  source frames and retains the existing bounded nominal-clock resampler. This does not calibrate
  clocks.
- All PCM allocations must fit a separate 16 MiB reservation per owner. The existing 37 MiB
  note/observer supplement remains separate. The application retains its four-owner limit across
  active, retiring and retained results; a PCM-only result occupies a place until explicit disposal
  or transfer. Each owner has exactly one PCM session; rearming requires a fresh mixed owner. This
  bounds switch-owned storage only. A transferred result's consumer owns its memory budget and must
  retain it until its own explicit disposal.
- Input owns two producers, audio owns the monitor consumer and preallocated mix scratch, and
  control owns the recording consumer and immutable take. Original finite samples, source frame
  positions and optional raw backend timestamps survive unchanged. No engine timestamp or
  compensation is inferred for those original samples. The internal monitor clock is a nominal
  synthetic interpolation aid, never physical capture provenance.
- All fallible monitor preparation happens before plan rendering, taps, clock advancement or edit
  receipts. After a successful plan render, the host adds its prepared monitor scratch at fixed Gain
  0.1. The total finite-input law is f64 addition, saturated at finite f32 range and with one f32
  conversion; zero wet samples preserve dry bits. The infallible mix adds no post-render failure
  boundary. The synth tap remains before this host mix. Compiled pause, seek and loops do not
  rewrite PCM positions. Compatible edits and whole-plan resets keep the PCM owner and original
  bytes. Whole-callback acknowledgement and clock publication require both sound paths to succeed.
  An empty input block or correctly shaped zero-frame output callback does not consume PCM or close
  the source.
  A whole-callback processing failure silences complete output and requests input closure. This
  terminal interruption can shorten future recording admission; the separation guarantee covers
  original accepted bytes, monitor loss and resampling, not continued recording after a terminal
  host failure.
- A normal stop consumes the unique input owner into an opaque owner-bound token. Control destroys
  the token's producer endpoints while worker backing roots remain owned, publishes its report and
  stops the source monitor. Control must reject and return a foreign token. The token proves Rust
  source quiescence only; a physical adapter must separately join its native input callback before
  extracting that owner. Dropping a token instead follows the explicit source-destroyed interruption
  path; it cannot strand an uncollectable place or accidentally become a complete take. Stop
  snapshots whether the host had already interrupted the source; later session closure cannot
  relabel an earlier clean explicit stop.
- Session closure requests input stop and retains the worker until source quiescence. An in-flight
  input callback may finish its current bounded block; later calls refuse. Explicit input
  destruction first drops the inner producer endpoints, then publishes its report and a Release
  marker. The Acquire marker authorizes reading, not reclamation: control must also win
  `Arc::try_unwrap` over a private source lifetime owner, including any native retention lease,
  before releasing recording roots. It then preserves the prefix as source-destroyed, never inventing
  a native fence or complete take. A lingering input reference keeps every root alive.
  Backend destruction can retain the PCM worker
  without a final audio callback.
- Control drains a bounded queue prefix. Input/output callbacks never allocate, reclaim final
  backing storage, block or log. Every shared mixed-host fault stops subsequent PCM admission even
  without another control or audio poll. Monitor drops, shedding and resampling cannot alter
  recorded PCM. Ring/take exhaustion retains the exact valid prefix and first missing source frame.
  Cancellation and source destruction are explicit interruption causes. Pending-source owners cannot
  be discarded or transferred by ordinary retained-recording controls. Control stalls may exhaust
  the record ring, including at 192 kHz; overflow must report the exact prefix and gap rather than
  promise uninterrupted recording.

## Falsifiers and stopping rule

Acceptance fails on changed original samples/positions, unreported terminal coupling or monitor
loss/resampling altering accepted original bytes, wrong layout/rate admission, callback allocation
or reclamation, output differing from a paired dry-plus-monitor reference, missing prior takes after
edits/loss/reopening, unbounded backlog, accepted foreign source closure, disposal before source
quiescence, more than four switch-owned owners or PCM charge above 16 MiB. Controls must exercise
independently owned threads, deterministic equal-nominal-rate clock drift/drop schedules, asymmetric
Stereo and Mono, overflow and missing final callbacks. The drift replay uses 65,536 callbacks of 256
frames with one source frame added/removed every eighth callback: its 8192-frame accumulated drift
exceeds the initial 4096-frame target. A real PCM-only preflight fault must leave the queued owning
edit untouched; a plan layout refusal cannot stand in for it. Extreme arithmetic remains separately
bounded by the mixer law.

False claims, an ownership or timing-provenance hole and incapable evidence block acceptance.
Optional implementation detail does not. Production capacity, anti-aliasing quality, native endpoint
UI, calibrated latency and Phase 10 asset transactions remain outside this slice.

## Review and specification

The current host lifecycle, recording and profile specifications record this bounded consumer
contract. Independent read-only Claude design and final uncommitted reviews covered the source
lifetime, closure, mix, overload, timing provenance and dependency controls. Focused rereads
confirmed the boundary and evidence repairs. No blocking or outstanding defect remains.

The complete 24-command repository gate passed, including 41 documentation-checker controls,
12 dependency-boundary controls and 299 mixed application lowering tests. The latter include
21 PCM controls over shared transport, original samples, owner lifetime and application wiring.
The application controls (`pertylizer@3363410e:crates/pertylizer/src/lowering/tests/mixed_pcm.rs`),
threaded drift replay (`pertylizer@3363410e:crates/pertylizer/src/lowering/tests/mixed_pcm_threads.rs`) and
private lifetime controls (`pertylizer@3363410e:crates/pertylizer/src/lowering/mixed/pcm/tests.rs`) retain
reproducible checks. The feedback-negative check below was restored before positive verification.
This accepts the software attachment only, not Phase 9 exit, native input UI, unequal nominal
rates, production capacity, physical timing or Phase 10 asset transactions.

## Feedback falsifier check

The retained negative control (`pertylizer@3363410e:plans/v2/reviews/phase-9-mixed-pcm-feedback-negative-control.txt`)
sets only the existing monitor feedback gain from 0.001 to zero for one isolated
run of the exact threaded drift test. It fails on late starvation rather than
compilation: the negative-drift case accumulates 12,035 silent frames versus
8,193 at the halfway checkpoint. The source file is restored byte for byte
before positive verification; its SHA-256 is
`f8c793ca7dbe12a829eda6af5803cf4bcb99d2087a34fe28fec946b0d3592737`.
Trailing whitespace in the retained output is normalized. This is a functional
falsifier check, not a physical latency or CPU measurement.
