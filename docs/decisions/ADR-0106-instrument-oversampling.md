# ADR-0106: Instrument oversampling in Sound Core

| Field | Value |
|---|---|
| ID | ADR-0106 |
| Status | Accepted |
| Phase | 10D/11/12 |
| Created | 2026-12-10 |
| Last reviewed | 2026-12-10 |
| Related | ADR-0009, ADR-0033, ADR-0041, ADR-0104, P08-R001 |
| Supersedes | — |
| Superseded by | — |

## Decision

The maintainer approved this design for Stage 11 on 2026-12-10 after consultation
between Codex and agy. The per-instrument setting already exists in the [native document](../../../crates/synth_project_v2/src/document.rs). Voices on one instrument can benefit from oversampling while its
inserts and the rest of the mix run at the project rate. Keeping the boundary
at the voice sum gives all voices one shared output converter per channel.
Stage 11 implements and qualifies this instrument boundary under P08-R001.

## Consequences and unresolved risk

The [render specification](../specs/spec-sound-core-render-contract.md#instrument-oversampling)
owns execution and qualification. This extends ADR-0041's interleaved region rule:
an island region holds factor × Q frames over one base quantum. The first
consumer supports audio leaving the voice sum. A shared control or gate cable
entering an oversampled voice graph therefore causes a named compilation refusal.
Host audio input in the island and Script signal bindings crossing its boundary
also refuse. An Audio Script in the island evaluates at the effective sample
rate. Control and Note Scripts retain the base quantum clock.
Coverage of saved patches at non-unity factors remains to be measured.

The first candidate used 79 taps at 2× and an additional 27 taps for the 4×
cascade, with estimated group delays of 19 and 22 base frames respectively.
The measurements below replace those estimates.

For this estimate, a symmetric L-tap stage has high-rate delay (L − 1)/2.
Selecting the last subframe of each pair yields (39 − 1)/2 = 19 base frames
at 2× and adds (13 − 1)/4 = 3 base frames for the outer stage at 4×.

## Implemented converter

The 79-tap candidate missed the stopband requirement. The implemented inner
stage uses 95 taps. Both stages retain the second input subframe of each pair.
The symmetric coefficients and their binary32 encodings live in
[the converter](../../../crates/synth_engine_v2/src/oversampling/hot.rs).
The 2× delay is (47 − 1)/2 = 23 base frames. At 4× the 27-tap stage adds
(13 − 1)/4 = 3 base frames, for 26 in total. The worst-case nonzero tails
are 47 and 53 base frames. Each output channel retains 95 or 122 samples.

[The qualification tests](../../../crates/synth_engine_v2/src/oversampling.rs)
measure the response at every subframe phase, the DC gain, passband and
folded stopband. A shared merge with a dry impulse checks output placement
under both compensation policies. The native oscillator, envelope and filter
fixture compares interleaved output at host blocks of 37, 64, 256 and 512.

The [live plan-swap test](../../../crates/synth_engine_v2/src/tests/live_allocation.rs)
changes between 2× and 4× in both directions. It checks retirement through a
fade, a silent replacement, zero callback allocations and refusal one byte
below the combined plan budget.
