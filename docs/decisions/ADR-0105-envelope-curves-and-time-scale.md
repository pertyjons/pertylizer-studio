# ADR-0105: Envelope Segment Curve Shaping and Time Scale

| Field | Value |
|---|---|
| ID | ADR-0105 |
| Status | Accepted |
| Phase | 10D/11/12 |
| Created | 2026-12-08 |
| Last reviewed | 2026-12-08 |
| Related | ADR-0042, ADR-0059, ADR-0102, ADR-0104, EVD-0013, CORPUS-0001-C2 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

This record exercises [ADR-0042](ADR-0042-envelope-segment-shape.md)'s revisit
condition ("Phase 5's node API adds a curve control for its own reasons") and
amends ADR-0042 clause 1 for Stage 4 of
native-catalogue-completion.md (`pertylizer@3363410e:plans/v2/native-catalogue-completion.md`):

1. **Delivered envelope behavior.** ADR-0042 clause 1 made straight linear
   segments the sole intended envelope segment shape. Native V2 envelope
   documents already carry `/attack_curve`, `/decay_curve`, `/release_curve`
   (`[-1, 1]`, default `0.0`) and `/time_scale` (`> 0`, default `1.0`), which
   the owned-patch compiler refused until Stage 4.
2. **Exact frame-count preservation.** ADR-0042 and `P02-T005` pin exact
   frame-counted segment durations so every envelope landmark lands on the
   exact authored frame and `EVD-0013` / `CORPUS-0001-C2` remain valid when
   curves are zero and `time_scale` is one.
3. **V1-to-V2 import semantics.** V1's envelope curve helper
   (`apply_curve_shaping` in `crates/synth_modules/src/math.rs`) alters a
   one-pole coefficient (changing both curvature and effective segment
   duration), whereas V2 shapes normalized segment progress without altering
   segment duration.

## Decision boundary

The maintainer decided the curve law and `time_scale` semantics on 2026-12-08:

- Keep exact frame-counted segment lengths (`SegmentFrames`).
- Keep `curve == 0.0` bit-for-bit identical to ADR-0042's linear ramp.
- Shape nonzero `curve` in `[-1, 1]` via normalized power curves on segment
  progress `t in [0, 1)`.
- Scale resolved segment durations by `time_scale > 0`.

## Decision

Accepted 2026-12-08 by the maintainer, amending ADR-0042 clause 1:

1. **Exact frame-counted segments stay.** Every attack, decay, and release
   segment runs for an exact `SegmentFrames` count `N`. On frame `0`, output
   equals `start`; on frame `N - 1`, output is the final sample before `target`;
   the following segment begins at `target`.
2. **Linear fast path at `curve == 0.0`.** When a segment's curve parameter is
   `0.0`, evaluation uses the exact ADR-0042 formula
   `target + remaining * step`. At default `time_scale == 1.0` and zero curves,
   rendered audio is bit-for-bit identical to pre-ADR-0105 `Envelope`, leaving
   `EVD-0013`, `CORPUS-0001-P2`, `CORPUS-0001-C2`, and all Phase 2–9 baselines
   unchanged.
3. **Power-curve progress law for `curve != 0.0`.** For a segment of length
   `N > 0` frames from `start` to `target` with curve `c` in `[-1.0, 1.0]`, at
   frame index `elapsed = N - remaining` (`0 <= elapsed < N`) and normalized
   progress `t = elapsed / N` in `[0, 1)`:
   - `c > 0.0`: `p = t^(1 + 4c)` (convex progress: slow start, fast finish —
     convex rise on attack, concave fall on decay/release).
   - `c < 0.0`: `p = 1 - (1 - t)^(1 + 4|c|)` (concave progress: fast start,
     slow finish — concave rise on attack, convex exponential-like fall on
     decay/release).
   - Sample value: `start + (target - start) * p`.
   Mid-segment gate edges (release during attack, retrigger during release)
   read `boundary_level` through this same shaped formula so transitions start
   from the exact curved amplitude with no step discontinuity. Each running
   segment latches its active `curve` in `NodeState::Envelope` at segment start
   so live plan migration (`render/migration.rs`) finishes an in-flight segment
   continuously when a curve is edited mid-note; the new curve applies on the
   next segment transition or gate edge.
4. **Deliberate difference from V1 envelope curves and import reporting.** This
   factor-4 power law on normalized progress `t` is a deliberate difference
   from V1's `apply_curve_shaping` (`crates/synth_modules/src/math.rs`, factor
   3 on a one-pole coefficient, opposite sign-comment convention) and matches
   V1's MSEG helper `interpolate_with_curve` in the same file. Under
   ADR-0102 (`pertylizer@3363410e:plans/v2/decisions/ADR-0102-best-effort-v1-project-import.md`), `synth_v1_import`
   copies V1's numeric curve parameters verbatim into native `/attack_curve`,
   `/decay_curve`, and `/release_curve` (preserving authored values and
   document digests) and reports any non-zero curve in the conversion report
   via `EnvelopePlaybackDifference::CurveShaping` (`ReportAction::Unqualified`
   with capability `"v1_envelope_curve_shaping"`, and
   `LegacyOpenVoiceNodeReport::envelope_playback_differences`), matching
   `SamplerPlaybackDifference`. The behavioral difference is also recorded in
   the parameter register's `effective_behavior` notes for all three curve
   fields.
5. **`time_scale` domain, scaling, preparation refusal, and runtime
   saturation.**
   - `time_scale` is a strictly positive finite multiplier (`> 0.0`, default
     `1.0`); `EnvelopeTimeScale::new` refuses non-finite or `<= 0.0` values at
     construction with `EnvelopeTimeScaleError`.
   - At preparation (`frames_in_scaled` in `node.rs`), each authored segment
     checks `(f64::from(duration) * f64::from(time_scale) * f64::from(rate)).round()`
     against `[0.0, u32::MAX]`, refusing overflow with
     `PreparationFault::SegmentTooLong` (identical to `frames_in` when
     `time_scale == 1.0`).
   - At runtime (`frames_of_scaled` in `kernels.rs`), `time_scale` multiplies
     the resolved segment duration from the `ENVELOPE_ATTACK`, `ENVELOPE_DECAY`,
     and `ENVELOPE_RELEASE` quantum-rate slots (after base, controller,
     override, expression, and modulation layers):
     `(f64::from(resolved_seconds) * f64::from(time_scale) * rate).round()`,
     saturating non-finite or out-of-range products to `SegmentFrames::new(u32::MAX)`
     (and negative products to `SegmentFrames::NONE`).
   - In Stage 4, `time_scale` and the three curve parameters are immutable
     prepared settings (not yet Mod Matrix / controller slots). Stage 8 may
     promote them to quantum-rate slots without changing clauses 1–5.

## Falsifiers

Implementation of this record is wrong if any of the following holds:

1. At `curve == 0.0` and `time_scale == 1.0`, any rendered sample differs from
   the linear `target + remaining * step` ramp or breaks `EVD-0013` /
   `layout_baseline`.
2. For `curve != 0.0` and `N >= 4`, the segment's frame count differs from `N`,
   frame `0` differs from `start`, the midpoint `t = 0.5` fails
   `p(0.5) < 0.5` for `c > 0` or `p(0.5) > 0.5` for `c < 0`, or a mid-segment
   release introduces a discontinuity larger than one segment step.
3. For `time_scale != 1.0`, the measured segment frame count differs from
   `round(resolved_seconds * time_scale * rate)` (including when the segment
   duration slot is modulated), or an authored `duration * time_scale` product
   exceeding `u32::MAX` frames is accepted at preparation.
4. Any nonzero curve or non-unity `time_scale` in `[0.01, 10.0]` is refused by
   the owned-patch compiler or fails its register audio counterfactual.
5. Editing a curve mid-segment across live plan migration introduces a step
   discontinuity, or importing a V1 envelope with any non-zero curve omits
   `v1_envelope_curve_shaping` from the conversion report.

## Consequences and risks

- **Real-time safety.** Curve evaluation uses `f32::powf` only inside
  `src/voice/envelope.rs` (scanned by `render_loop_purity.rs` `REGION`) and
  only when `curve != 0.0`, keeping `kernels.rs` compliant with `SOUND-INV-023`
  and keeping linear envelopes free of transcendental calls.
- **Per-voice state.** `NodeState::Envelope` adds `start: f32`,
  `total: SegmentFrames`, and `curve: f32` (12 bytes) to evaluate normalized
  progress accurately without accumulating floating-point drift and to keep
  live plan migration click-free across mid-segment curve edits.
- **V1 import fidelity.** Imported V1 patches with nonzero envelope curves
  keep exact numeric values but exhibit V2's exact-duration power curves rather
  than V1's one-pole duration-shifting curves, as documented in clause 4.

## Acceptance

Accepted 2026-12-08 by the maintainer; implemented in ADR-0104 Stage 4 on
branch `stage-4/envelope`.
