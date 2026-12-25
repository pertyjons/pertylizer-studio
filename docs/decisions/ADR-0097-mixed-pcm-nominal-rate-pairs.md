# ADR-0097: Mixed PCM nominal rate pairs

| Field | Value |
|---|---|
| ID | ADR-0097 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-19 |
| Last reviewed | 2026-10-19 |
| Related | ADR-0074, ADR-0096 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

Before this extension the software PCM attachment refused different nominal input and output rates.
Supporting those pairs requires a different bounded monitor transfer and storage policy before
an independent input host can use it safely. This extends ADR-0096's rate admission and monitor
extents only; its original-take, lifecycle, closure, mix and ownership laws remain in force.
There is no new native adapter, dependency, feature, persisted format or unsafe code.

## Decision and verified premises

Both rates must independently be 44.1/48/96/192 kHz and layouts must match Mono or Stereo.
All sixteen nominal pairs are admitted. The existing nominal monitor resampler already accepts
these ratios; no DSP algorithm changes. Original samples, input rate, source positions and raw
backend stamps do not pass through resampling. Input and output callback maxima remain 4096
frames, and the original recording ring remains 8192 frames. The take remains at most one input
second within the unchanged 16-MiB PCM reservation and four-owner switch custody.

Let `M = 4096`. The transfer window `W` in source frames is `M` when input rate is no greater
than output rate; otherwise it is `ceil(M * input_hz * 1001 / (output_hz * 1000)) + 16`.
Checked cold integer arithmetic includes the existing feedback's maximum 0.1% consumption
correction and interpolation history. The synthetic resampler's chunk and transfer scratch use
`W`, independently of the native source callback limit `M`.

Equal nominal pairs retain ADR-0096's exact monitor policy. For unequal pairs the monitor ring
holds `max(8192, 2 * W)` frames and keeps its full queue rather than shedding to one window.
Each output callback transfers at most `W` contiguous original frames. The target is `2 * W`
for downsampling and `M` for upsampling. Resampler capacity is
`max(32768, target + 2 * W + M + 16)`. This reserves a priming overshoot, a further transfer and
one independently phased input block. At 192/44.1 kHz, `W = 17867`, target is 35734, the monitor
ring holds 35734 and the resampler holds 75580 source frames. These are chosen functional
buffers, not a latency or CPU qualification. The existing physical example's legacy entry
point keeps its previous caller-selected extents and shedding policy.

Input ring overflow and resampler drops remain explicit lossy-monitor behavior. Recording
service is independent: even one maximum downsampling output period may encompass more than
8192 input frames, so the cold worker must be serviced between source blocks to avoid a raw
recording gap. No guaranteed control-stall duration or arbitrary-jitter no-drop claim is made.
Retaining queued source frames after an output stall can keep monitor occupancy above target for
many callbacks; neither recovery time nor post-stall monitoring latency is qualified here.

## Falsifiers and controls

Acceptance fails on changed original sample bits/format/source metadata, unexpected admission,
callback allocation or reclamation, observed allocation above charge or charge above 16 MiB,
or mismatching dry-plus-monitor output under the declared reference schedule.

The application reference schedule covers all sixteen pairs and both layouts with nonconstant
asymmetric samples. Output partitions repeat 4096/1/63/64/511/1024/255/2048 for 24 callbacks.
A rational remainder determines the nominal source count per output callback. Source calls
split that count at 4096 and service the recording worker between calls; the standalone
resampler receives the same contiguous batch before each output with the declared extents.
This checks rate-pair and host-mix wiring, not an independent proof of the resampler algorithm.
A wrong-rate negative mutation must fail the audible comparison.

Separate fixed-block controls cover 3000/4096-frame input blocks at phase 0/block-minus-one
for 192/44.1, 192/48, 44.1/192 and 44.1/48 kHz, with irregular output partitions. Over 2048
callbacks both producer and consumer monitor drop counts must remain zero, and silence must
not increase after callback 1024. Extreme pairs also run on independently owned threads with
barriers outside callbacks; this steps nominal-rate delivery and makes no new oscillator-drift
claim. ADR-0096's longer equal-nominal drift control remains separate. A deliberately stalled
output must report monitor loss while retaining every original sample when the worker is
serviced. Maximum-input-rate Stereo allocation controls cover all four output rates.

False factual claims, an ownership/safety hole or evidence incapable of supporting the stated
functional scope blocks acceptance. Optional implementation detail does not.

## Specification and review

The host lifecycle, recording and profile specifications carry the current rate-pair and
storage law. Native endpoint selection, anti-aliasing quality, physical clock mapping,
production workload/CPU calibration and Phase 10 canonical assets remain open.

The complete 24-command repository gate passed without warnings, including 41 documentation
checker controls and 305 mixed application lowering tests. The latter include 27 PCM controls
across the shared transport, lifetime checks and application tests. The
rate-pair controls (`pertylizer@3363410e:crates/pertylizer/src/lowering/tests/mixed_pcm_rates.rs`) and
allocation/admission controls (`pertylizer@3363410e:crates/pertylizer/src/lowering/mixed/pcm/tests.rs`)
retain the executable checks.

The retained wrong-rate negative control (`pertylizer@3363410e:plans/v2/reviews/phase-9-mixed-pcm-rate-negative-control.txt`)
records the exact mutation, command, expected exit, audible mismatch and restored source hash.
It fails at 44.1/48 kHz Mono callback 4 with unequal sample bits, then the source is restored byte
for byte and the same exact test passes. This checks the wiring falsifier, not the DSP algorithm or physical timing.

Independent read-only Claude design and uncommitted reviews covered the rate-pair and backlog
law, legacy consumer, callback bounds, charge and original take. The final code review found
no blocking code defect. A focused Claude reread confirmed the documentation/evidence
corrections and actual retained negative result without a blocking defect. Author verification
confirmed the restored source SHA-256 against the retained artifact.
