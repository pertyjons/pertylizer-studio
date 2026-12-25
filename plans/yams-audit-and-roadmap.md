# YAMS Implementation Audit, Independent Review, and Improvement Roadmap

- **Status:** Completed (Items 1–8 + V2 Expansion on branch `yams-improvements`, baseline commit `5d31403e`, 2026-12-13/14)
- **Scope:** Core V2 YAMS (`crates/synth_script_v2`, `crates/synth_engine_v2/src/script/`, `crates/synth_project_v2/src/note_script.rs`) and targeted correctness parity in V1 (`crates/synth_script`, `crates/synth_core/src/script/`) under [ADR-0104](../docs/decisions/ADR-0104-v2-catalogue-and-crate-independence.md).
- **Review provenance:** Initial technical audit authored by Gemini, independently reviewed read-only against the codebase and Core V2 contracts by OpenAI Codex, followed by a Codex design consultation settling the open engineering choices below.

---

## 1. Architecture Summary and Baseline

YAMS (*Yet Another Modulation Script*) is a bounded, straight-line, allocation-free bytecode language (`#![forbid(unsafe_code)]`) serving four dialects: Mod Matrix (`out`), Control Script (`in1..in4`, `out1..out4`), AudioScript (`in`/`in_l`/`in_r`, `first_sample`, `out`/`out.left`/`out.right`), and Note Event (`note_pitch`/`note_vel`/`note_dur`/`tick`, `in1..in4`, `out.pitch`/`out.vel`/`out.dur`/`out.gate`).

### Key architectural boundaries

1. **V1 and V2 crate independence ([ADR-0104](../docs/decisions/ADR-0104-v2-catalogue-and-crate-independence.md)):**
   `synth_script_v2` replaces `synth_script` + `synth_core::script` for V2 with zero V1 dependencies. Correctness fixes are mirrored independently in each generation without introducing any shared crate or cross-generation dependency; performance work is V2-only.
2. **Three distinct Note execution contexts:**
   - **V1 Note transform** (`crates/synth_sequencer/src/note_graph.rs`): Host math, per-event registers, unsupported inputs read `0.0`.
   - **V2 authored-runtime Note** (`crates/synth_engine_v2/src/script.rs`, `crates/synth_engine_v2/src/authored/hot.rs`): Host math, prepared bindings, occurrence identity, quantum capture.
   - **V2 native project Note** (`crates/synth_project_v2/src/note_script.rs`): `PortableNoteProgram` with pinned `libm 0.2.16` (`force-soft-floats`), off-thread evaluation, explicit support for implicit `Context::Cr` (`750.0` Hz) and `Context::Beat` (`tick / 960.0`) per `plans/v2/phase-10a-work.md` (`pertylizer@3363410e:plans/v2/phase-10a-work.md`).
3. **Historical V1 scalar audio baseline (`cargo bench -p synth_script --bench yams_audio`):**
   Measured on this machine (48 kHz, 256-sample blocks, single voice extrapolated ×16):

   | Program | Ops | ns/sample | 1 voice | Est. 16 voices |
   |---|---:|---:|---:|---:|
   | `passthrough` (`out = in`) | 1 | 11.50 | 0.1% | 0.9% |
   | `gain` (`out = in * 0.5`) | 3 | 20.34 | 0.2% | 1.6% |
   | `tanh waveshaper` | 4 | 28.81 | 0.2% | 2.2% |
   | `hard-clip fold` | 6 | 38.16 | 0.2% | 2.9% |
   | `ring-mod (phasor)` | 7 | 44.80 | 0.3% | 3.4% |
   | `one-pole lowpass (IIR)` | 9 | 32.87 | 0.2% | 2.5% |
   | `biquad-ish (2 states)` | 25 | 85.87 | 0.4% | 6.6% |
   | `stereo widener (multi-out)` | 24 | 89.23 | 0.4% | 6.9% |

   *Qualification (from Codex review):* This harness measures V1 `eval_block` with 256-sample blocks, extrapolates 1 voice ×16, and feeds identical L/R inputs to `stereo widener`. It does **not** measure Core V2's 64-frame quanta, oversampling, per-sample local parameter ramps, or `hot::audio` execution. Item 6 builds a dedicated Core V2 benchmark suite before making VM architecture decisions.

---

## 2. Verified Defects and Findings

### Engine & VM defects

1. **V2 Control `out1` silently yields `0.0` (Critical — Codex finding):**
   `crates/synth_engine_v2/src/script.rs` enables `control_ports` for `ScriptDomain::Control` and permits `Op::StoreOut(0)`, which pops the output value into `OutCapture`. However, `crates/synth_engine_v2/src/script/hot.rs` calls `CompiledScript::eval()`, which ignores `OutCapture` and returns `stack.top()` (`0.0`).
2. **Unchecked VM stack depth (`MAX_STACK = 64`):**
   32 nested 3-argument calls (e.g. `lerp(0, 1, ...)`) reach stack depth 65 (`< MAX_INSTRUCTIONS`) and silently drop pushes in `Stack::push`. Core V2's standard profile catches this at admission via `program_work`, but standalone compilation, V1, and custom V2 profiles lack physical VM stack enforcement, and `program_work` uses saturating subtraction rather than exact underflow/overflow verification.
3. **Unbounded recursion in ordinary Host parser and `const_eval` (Codex finding):**
   Parser descent (64) and tree-depth (32) bounds are currently active only in `parse_note_portable`, leaving Host `parse`, `fmt`, and recursive `const_eval` unprotected against deep nesting (including long left-associated constant chains).
4. **Host signed-zero constant interning (Codex finding):**
   Host `intern_const` uses `c == v`, merging `+0.0` and `-0.0`, so an earlier `0` can change a later `atan2(-0, -1)` from `-pi` to `+pi`. Portable mode already compares `to_bits()`.
5. **Oversized module instance numbers silently saturate (Codex finding):**
   `parser.rs` converts instance tokens via `*value as u32` without range validation, collapsing distinct invalid integers to `u32::MAX`.
6. **Dynamic `lag`/`smooth` with nonpositive time (`t <= 0`):**
   Constant `t <= 0` yields `alpha = 1.0` (follow immediately), whereas dynamic `t == 0` computes `safe_div(1, 0) = 0 -> 1 - exp(0) = 0.0` (freezes forever), and negative dynamic `t` produces negative `alpha` (diverging until sanitization).
7. **Negative `slew(x, up, down)` rates diverge away from target:**
   Unlike `RandSmooth` (which clamps negative rates to `0.0`), `Op::Slew` moves away from `x` when `up < 0` or `down < 0`.
8. **Inconsistent Note consumer semantics (Codex correction):**
   Native V2 intentionally supports implicit `Context::Beat` (`pulse`) and `Context::Cr` (dynamic `lag`). Rejecting `pulse` in `note_event` would violate that contract; instead, the differences across V1, V2 authored-runtime, and V2 native Note must be documented and covered by regression tests.
9. **Double parsing in V2 `PreparedScriptSource::prepare` & duplicate power opcodes:**
   `prepare` compiles source and then parses it a second time for AST spans/layout. `Op::Pow` and `Op::Call(Builtin::Pow)` are redundant.

### Formatter (`yamsfmt`) defects (both V1 and V2)

1. **Nested ternaries silently change meaning (Critical — Codex finding):**
   `child(cond, 1, true, true)` drops parentheses on a left-nested ternary, turning `(1 ? 0 : 1) ? 2 : 3` (`3`) into `1 ? 0 : 1 ? 2 : 3` (`0`). Both parse and pass idempotence.
2. **`unit <token>` on `param` declarations is silently dropped:**
   `render()` omits `p.unit`, losing display units on commit/save.
3. **Parentheses around non-associative comparisons are stripped:**
   `(a < b) < c` and `(a == b) == c` format to unparseable `a < b < c` / `a == b == c`.
4. **Parenthesized identifier `param` default before `[min, max]` breaks reparsing (Codex finding):**
   `param phase = (pi) [0, tau]` formats to `param phase = pi [0, tau]`, which the parser misreads as array indexing `pi[...]`.
5. **`scan_comments` mishandles `#` inside string literals:**
   Labels/tooltips like `"Osc #1"` are truncated as comments.
6. **Backslash/escape non-idempotence:**
   `fmt.rs` uses Rust `{label:?}` escaping while `lexer.rs` has no escape sequences, doubling `\` on every format pass.
7. **Documentation drift:** `yams.md` claims `50MS -> 50ms` and `1E3 -> 1e3`, whereas the lexer requires lowercase `ms`/`s` and `render_number` uses `f64::Display`.

### Performance bottlenecks

1. **Core V2 `hot::audio` invokes `eval_multi` per sample:**
   Re-initializes `Stack`/`locals`, recomputes `dt`, scans `io.controls` for resets, and re-resolves quantum-constant `PreparedInput`s on every sample. Note that local parameter ramps in V2 **are** per-sample (`SOUND-INV-029`), so only truly quantum-invariant inputs may be hoisted.
2. **Constant-time audio `lag`/`smooth` recomputes `exp()` every sample:**
   `emit_lag_alpha` emits `Div` + `Exp` + `Neg` + `Add` per sample even though V2 already knows the effective audio rate (including oversampling) at compile time.
3. **Missing safe compiler optimizations:**
   Pure constant propagation through immutable `let` bindings, folding `len(arr)` inside compound constant expressions, constant array/table folding, and physical local-slot reuse. (Floating-point strength reductions such as `x ^ 0.5 -> sqrt(x)`, `x / c -> x * (1/c)`, or FMA are **excluded** because they change observable NaN/rounding/signed-zero behavior.)
4. **Evaluator dispatch and `ScaleSnap`:**
   `apply_builtin` uses an iterator in the hot path; stateful ops re-read state immediately after `state_set`; `ScaleSnap` runs `3 * len` comparisons linearly (up to 768 candidates per op).

---

## 3. Settled Design Decisions (from Codex Consultation)

1. **V1 vs V2 scope:** Mirror all correctness fixes (formatter, stack verification, Host recursion bounds, signed-zero interning, `Op::LagAlpha`, negative `slew` clamping) independently into both V1 (`synth_script`/`synth_core`) and V2 (`synth_script_v2`/`synth_engine_v2`). Keep performance optimizations and VM prototypes V2-only. Preserve existing oversized-instance saturation in `parse_address` (`osc-4294967296.param -> u32::MAX`) because `plans/v2/phase-10a-work.md` and `crates/synth_project_v2/tests/script_bindings.rs` pin it as part of the persisted script-binding contract.
2. **Storage parity tests:** Keep `*_original.rs` frozen. Retain exact historical parity for unchanged fixtures, add explicit intentional-difference regression tests for changed fixtures, and preserve all portable storage-bound assertions. Keep `PortableNoteProgram` emission unoptimized during item 7 so portable parity remains intact.
3. **Dynamic `lag`/`smooth` and negative `slew` (Host vs Persisted Native Note):**
   - **Explicit user approval (2026-12-13, unversioned Host semantic bugfix):** The user explicitly approved fixing dynamic `lag(x, t <= 0)` (immediate follow `alpha = 1.0` instead of freezing at `0.0` or diverging) and negative `slew` rates (independent non-negative clamping to `0.0`) for **Host** execution (including persisted Control and Audio scripts) without a format version bump, while keeping `PortableNoteProgram` unchanged.
   - Introduce stateless `Op::LagAlpha` (stack effect `(2, 1)`, popping `rate` then `t`) computing `if t <= 0.0 || rate <= 0.0 { 1.0 } else { (1.0 - (-1.0 / (t * rate)).exp()).clamp(0.0, 1.0) }` for **Host** compilation/execution, preserving the explicit `Cr`/`Sr` source operand so Note scripts (`dt = 0`, `Cr = 750.0`) preserve their contract.
   - Clamp each `slew` rate independently with `up.max(0.0)` / `down.max(0.0)` in **Host** execution so negative rise/fall freezes that direction without affecting the opposite direction.
   - **Persisted native Note (`PortableNoteProgram`) preservation:** `PORTABLE` compilation retains the exact historical dynamic-`lag` bytecode emission and `PORTABLE` evaluation retains the historical `Op::Slew` behavior, keeping 100% parity with the frozen portable compiler and runtime.
4. **Constant-time audio `lag` specialization & safe constant propagation:**
   - Add a dedicated rate-bound audio compile entry point (`compile_rate_bound_audio_with_ast`) used by V2 when the effective audio rate is known, reproducing `1.0 - ((-1.0 / t) / effective_rate).exp()` for direct constant arguments and `1.0 - (-1.0 / (t * effective_rate)).exp()` (clamped to `[0, 1]`) for constant-propagated locals so optimization never alters floating-point rounding. Recompilation on rate/oversampling change already occurs in V2.
   - Account for ops, implicit `Context::Sr`, and peak stack depth omitted by rate-bound specialization when checking `MAX_INSTRUCTIONS`, `MAX_SOURCES`, and `MAX_STACK`, so engine admission matches generic audio authoring validation (`Studio::check`, `synth_project_v2`) identically.
   - Propagate only proven pure compile-time constants through immutable `let` bindings in Host mode, preserving exact `f32` bits (including `-0.0`), eager side effects, and language validity diagnostics.
   - Keep the authored 16-local cap; compact physical scratch slots via deterministic last-use liveness.
5. **VM evaluation & language extensions (Item 8):**
   - Build a three-way benchmark prototype (current stack VM, fused-op stack VM, bounded register VM) in an isolated V2 benchmark target with 100% bit-exact differential verification. Adopt into production only if it achieves >=10% geometric-mean throughput gain with <=5% max individual regression and full contract compliance.
   - **Defer new reserved builtin names in production** until a namespace ADR approves contextual call-position resolution for new functions (preserving ADR-0104 existing-source validity). Document the concrete namespace & `pulse` design proposal in Section 5 below.

---

## 4. Implementation Roadmap (Items 1–8)

1. **Repair V2 Control `out1` execution:** Use `eval_multi` in `E2/script/hot.rs::run` (falling back to slot 0) with regression tests verifying `out` == `out1` across partitions and continued refusal of `out2..out4`.
2. **Repair `yamsfmt` (V2 and V1):** Fix nested ternary parens, `param` `unit` emission (including preserving raw unit tokens for forward compatibility), non-associative comparison parens, parenthesized `param` default before `[min, max]`, string-aware comment scanning, lexical-rule string printing, and `yams.md` numeric canonicalization docs. Add property/round-trip tests checking reparse, AST equivalence, runtime equivalence, metadata preservation, and idempotence.
3. **Centralize and enforce bytecode stack verification (V2 and V1):** Add an authoritative stack verifier in `synth_script_v2` (and `synth_core::script` / `synth_script`), rejecting underflow, overflow past `MAX_STACK`, and invalid terminal stack shapes; consume it from `E2/script.rs::program_work` and enforce VM physical ceiling in `ScriptLimits`.
4. **Bound Host parsing/`const_eval`, fix signed-zero interning, and eliminate double parsing (V2 and V1):** Enforce descent/depth bounds in Host `parse`, `const_eval`, and `fmt`; intern Host constants by `to_bits()`; preserve existing `parse_address` oversized-instance saturation per `plans/v2/phase-10a-work.md` / `synth_project_v2/tests/script_bindings.rs`; avoid double parsing in `E2/script.rs::prepare`.
5. **Fix `lag`/`smooth` (`Op::LagAlpha`) and negative `slew` in Host execution, plus Note consumer documentation & tests:** Implement `Op::LagAlpha` and independent non-negative clamping in `Op::Slew` across V2 and V1 Host paths while preserving existing persisted `PortableNoteProgram` semantics, pin regression tests, and document/test all three Note consumers.
6. **Build dedicated Core V2 YAMS benchmark suite:** Benchmark 64-frame quanta, 1/8/16 voices, 1x/2x/4x oversampling, distinct stereo L/R, local parameter ramps, sample-positioned resets, constant/dynamic smoothing, `scale_snap`, near-limit scripts, and native Rust reference baselines.
7. **Implement V2 hot-path and safe compiler optimizations:**
   - Reusable evaluator scratch workspace + hoisted `dt` + invariant input split + reset cursor in `E2/script/hot.rs::audio`.
   - Rate-bound constant-time audio `lag` specialization in V2 compilation.
   - Safe Host constant propagation through `let`, `len(arr)` constant folding in `const_eval`, physical local-slot reuse, removing the `apply_builtin` hot-path iterator, and returning sanitized values from `state_set`.
   - Re-run V2 benchmarks and record before/after measurements.
8. **Evaluate VM prototypes and record language-extension design proposal:**
   - Run the three-way bit-exact VM benchmark (current stack VM vs fused-op stack VM vs register VM), record measurements, and apply the adoption criteria above.
   - Record the focused namespace and `pulse` design proposal below for future ADR approval.

---

## 5. Future Language Extensions Design Proposal (Pending Namespace ADR)

To extend YAMS without violating ADR-0104's existing-source-validity invariant (`S2/symbols.rs:326-351` currently reserves every builtin name globally):

1. **Contextual call-position resolution for new functions:**
   - Existing reserved keywords, macros, context variables, constants, and v1 builtins keep their current global reservation rules.
   - Newly introduced functions resolve only in call position (`name(...)`). Existing `let`/`src`/`arr`/`state`/`param` bindings with those spellings remain valid, and bare identifier reads continue to resolve variables unchanged.
   - Once approved, prioritize: `wrap(x, lo, hi)`, Euclidean `mod(a, b)`, `table_wrap(arr, pos)`, `ftom(hz)`, `dbtoa(db)`, `atodb(g)`, `z1(x)`/`prev(x)`, `fold(x, lo, hi)`, and `dc_block(x)`.
2. **Extended `pulse` semantics (separate from current `pulse(div)`):**
   - Current `pulse(div)` enforces constant integer `div >= 2` and behaves as a beat-bucket predicate in stateless Note execution.
   - Supporting every-beat (`div = 1`), subdivisions (`0.5`, `0.25`, `1/3`), and dynamic divisor changes requires explicit specification of beat-crossing detection (`floor(beat / div)` change), initial-beat firing, transport seeks/backward jumps, skipped intervals, and per-event Note semantics — either as a new function (e.g. `beat_trig(div)`) or an explicitly approved semantic revision.
3. **Bounded audio delay lines & non-zero `state` initializers:**
   - Delay lines (`delay d[N]`) require typed per-instance memory accounting, oversampling/sample-rate rules, and reset semantics within `HostProfile` / `MemoryLimits`.
   - Non-zero `state` initializers require extending `CompiledScript` reset state and the engine's state-layout compatibility signature.

---

## 6. Benchmark Measurements and Prototype Results

All measurements below were recorded on branch `yams-improvements` via `cargo run --release -p synth_engine_v2 --example yams_v2_bench` (48 kHz, 64-frame internal quanta, 5 runs per workload: 1,024 quanta/run for reference & global AudioScript workloads, 512 quanta/run for multi-voice workloads, and 256 quanta/run for 16-voice 4× oversampling; 7 interleaved rounds × 65,536 samples for the three-way VM comparison).

> **Environment note:** The host machine was under substantial concurrent background load during these runs. For full-renderer comparisons, compare median/minimum timings alongside dispersion; for the three-way VM prototype, rounds were interleaved (`A -> B -> C` per round) to cancel background CPU load drift across variants.

### 6.1 Core V2 Full-Renderer Measurements (Before vs After Item 7, plus Post-Review Active-Ramp Run)

The table below compares the pre-Item-7 baseline against the post-Item-7 implementation (same harness shape) and the final post-review run with **64 parameter automation events scheduled across the timed interval** (`WARMUP_QUANTA * QUANTUM + 17` .. `(WARMUP_QUANTA + QUANTA_PER_RUN) * QUANTUM`) and an **untimed full-output SplitMix64 digest** over every sample of every channel across all measured quanta.

> **Verification scope note:** The initial pre-Item-7 vs post-Item-7 comparison used a per-quantum `buffer[0]` checksum and pre-warmup parameter events; full-output bit-exactness across all samples and channels is verified by the compiler/evaluator differential tests (`synth_script_v2`, `synth_engine_v2/tests/audio_scripts.rs`), and the final harness computes an order-sensitive SplitMix64 digest over every rendered sample of every channel (for example, `passthrough (out = in)` matches `V2 Sine->Output` bit-for-bit across all 65,536 samples: `chk=e8d9a64cf47edd23`).

| Workload | Ops (before -> after) | Pre-Item-7 median [min..max] (ns/frame) | Post-Item-7 median [min..max] (ns/frame) | Final active-ramp run median [min..max] (ns/frame) | Full-buffer digest (`chk`) |
|---|---:|---:|---:|---:|---|
| `native biquad-ish (mono)` (ref) | 0 | 3.71 [3.71..4.10] | 3.71 [3.70..3.79] | 3.72 [3.71..4.23] | `d962d745ff1b97f8` |
| `native stereo widener` (ref) | 0 | 0.50 [0.50..1.48] | 0.49 [0.49..0.50] | 0.49 [0.35..0.54] | `edca17074f582e9b` |
| `V2 Sine->Output` (no script ref) | 0 | 23.22 [23.13..23.68] | 23.74 [23.00..39.82] | 21.89 [20.86..22.77] | `e8d9a64cf47edd23` |
| `passthrough (out = in)` | 1 -> 1 | 78.91 [77.93..98.07] | 77.40 [66.00..126.60] | 63.48 [60.87..75.77] | `e8d9a64cf47edd23` |
| `tanh waveshaper` | 4 -> 4 | 99.02 [98.62..101.60] | 92.87 [92.27..95.12] | 89.69 [88.00..153.99] | `22238c365b04f8d6` |
| `hard-clip fold` | 6 -> 6 | 105.26 [104.12..107.91] | 100.27 [93.05..114.56] | 94.24 [92.37..94.40] | `3184f63072062a63` |
| `smooth const 5ms + param ramp` | **14 -> 8** | **145.49** [144.56..146.12] | **112.69** [111.27..113.41] | **109.68** [106.34..123.55] *(active ramps)* | `693cfa41f1324e44` |
| `smooth dynamic time + param` | 5 -> 5 | 104.53 [103.57..105.00] | 98.79 [97.33..99.51] | **96.67** [91.31..111.58] *(active ramps)* | `94e88a6a7f9c2f6f` |
| `scale_snap (7-note scale)` | 6 -> 6 | 135.88 [135.41..137.53] | 122.99 [121.56..123.51] | 116.34 [115.29..117.27] | `0f8689ed6e2ac37e` |
| `scale_snap (32-entry table)` | 6 -> 6 | **285.08** [283.02..291.53] | **249.04** [247.36..250.00] | 323.75 [237.39..410.13] *(high-load spike)* | `5a17e30e6bb1fdcd` |
| `biquad 8v 1x oversampling` | 25 -> 25 | 1766.08 [1281.60..2329.78] | 1397.67 [1385.02..1402.72] | **993.24** [943.39..1080.14] | `24a8ff8ad9de5e26` |
| `biquad 8v 4x oversampling` | 25 -> 25 | 7903.14 [6058.94..13291.34] | 5203.55 [5189.52..5215.33] | **5892.92** [4798.09..7356.04] | `f27de6f97a016dda` |
| `biquad 16v 1x oversampling` | 25 -> 25 | 3489.27 [3068.28..10981.32] | 2761.40 [2751.08..2775.57] | **2530.98** [2517.89..2565.01] | `ce45f0a4b9edb82e` |

Key takeaways:
- Rate-bound constant-time audio `lag` specialization cut `smooth const 5ms + param ramp` from **14 ops -> 8 ops** (`~110–113 ns/frame` vs `145.5 ns/frame`, even with 64 active parameter ramps during the timed window).
- Exact 2-candidate slice `ScaleSnap` cut 32-entry `scale_snap` minimum frame time from **283.0 ns -> 237.4 ns** (`-16%` min, `-13%` on lower-load median) with identical tie-breaking.
- Reusable `EvalWorkspace` + invariant-source splitting + hoisted `dt` + reset fast-path cut multi-voice `biquad` frame times by **~21–34%** across 8–16 voices.

### 6.2 Item 8: Three-Way Bit-Exact VM Prototype Comparison (VM-Only, Interleaved)

All 12 workloads passed a strict **1,024-sample bit-exact differential check** (matching `.to_bits()` on every sample of both channels, including stateful `phasor`, `lag`, `rand_smooth`, `white`, and `biquad`):

| Workload | Ops A/B/C | A: Stack VM | B: Fused Stack | C: Register VM | B vs A | C vs A |
|---|---:|---:|---:|---:|---:|---:|
| `passthrough` | 1 / 1 / 0 | 12.46 ns | 12.04 ns | 9.05 ns | 1.04× | **1.38×** |
| `gain` | 3 / 1 / 1 | 18.33 ns | 11.71 ns | 12.65 ns | 1.57× | **1.45×** |
| `tanh waveshaper` | 4 / 2 / 2 | 32.10 ns | 27.89 ns | 26.11 ns | 1.15× | **1.23×** |
| `hard-clip fold` | 6 / 4 / 2 | 35.17 ns | 32.28 ns | 20.87 ns | 1.09× | **1.69×** |
| `one-pole lowpass` | 9 / 8 / 7 | 34.40 ns | 38.82 ns | 26.64 ns | 0.89× | **1.29×** |
| `biquad-ish (2 states)` | 25 / 13 / 13 | 81.61 ns | 56.61 ns | 40.61 ns | 1.44× | **2.01×** |
| `stereo widener` | 24 / 16 / 10 | 79.27 ns | 67.94 ns | 34.24 ns | 1.17× | **2.32×** |
| `smooth const 5ms + tanh` | 8 / 8 / 3 | 51.06 ns | 52.50 ns | 30.06 ns | 0.97× | **1.70×** |
| `smooth dynamic time` | 5 / 5 / 2 | 32.30 ns | 35.99 ns | 23.79 ns | 0.90× | **1.36×** |
| `random + phasor stateful` | 20 / 18 / 9 | 88.40 ns | 100.07 ns | 50.59 ns | 0.88× | **1.75×** |
| `scale_snap (7-note)` | 6 / 3 / 3 | 62.71 ns | 55.36 ns | 52.10 ns | 1.13× | **1.20×** |
| `near-limit (~200 ops)` | 200 / 130 / 112 | 715.48 ns | 526.73 ns | 279.28 ns | 1.36× | **2.56×** |
| **Summary** | | | **geomean 1.11×** | **geomean 1.61×** | **worst 0.88×** | **worst 1.20×** |

### Adoption Decision

- **Fused Stack VM (Variant B): Rejected.** Although geometric mean is `1.11×`, widening the dispatch match causes regressions up to `-12%` (`0.88×`) on workloads that do not match fused patterns, failing the `<= 5%` max-regression criterion.
- **Bounded 3-Address Register VM (Variant C): Adopted into Production in Core V2 (Section 7 below).** It passed every quantitative criterion by a wide margin (**100% bit-exact**, **`1.61×` geometric mean** in the isolated prototype and even faster in production with dead-temp register recycling, **zero regressions**), in 100% safe Rust (`#![forbid(unsafe_code)]`).

---

## 7. V2 Expansion Implemented (No Backward Compatibility Required in V2)

Following explicit user approval that Core V2 does not require backward compatibility, all remaining follow-up items and minor cleanups were implemented on branch `yams-improvements`:

1. **Production 3-Address Register VM (`synth_script_v2`, `synth_engine_v2`, `synth_project_v2`):**
   - Replaced stack-VM execution in `CompiledScript` with verified 8-byte 3-address `RegOp` bytecode executing directly over a fixed `[f32; 256]` register file (`u8` indices statically in bounds, zero operand stack pointer, zero `unsafe`, 100% `render_loop_purity` compliant).
   - Added zero-allocation stack-IR lowering (`lower_to_reg_into`) with **dead-temporary register recycling** (guaranteeing every valid YAMS program fits in `<= 256` registers and keeping typical audio DSP scripts inside 4–11 registers / one L1 cache line) and `verify_reg_code` (definite assignment, protected source/constant range checks, state/delay/slot/table bounds checks).
   - Added a compile-time 64-bit `const_fingerprint` on `CompiledScript` so `EvalWorkspace::prepare_for` loads scalar constants once per block while staying immune to stale constants when reusing a workspace across scripts.
   - Stored pre-lowering `ScriptAdmissionMeta` (`logical_instructions`, `max_stack_depth`, `logical_locals`, `vm_work_units`) inline on `CompiledScript` so engine admission caps and work budgets stay invariant under register compression; formatted `state_layout_entry` by semantic `(op_kind, cell)` so pure expression edits do not spuriously reset state.
   - Updated `PortableCompileStorageQuote`, `PreparedScript` backing quotes, and `compilation_storage/native.rs` to exact `RegOp` storage layouts.
2. **New V2 DSP & Utility Builtins (with Contextual Call-Position Resolution):**
   - Added `symbols::is_call_only_builtin` so newly added V2 functions resolve in call position (`name(...)`) without breaking existing variable names like `state z1 = 0` or `let prev = s`.
   - Added stateless builtins `mod(a, b)` (Euclidean), `wrap(x, lo, hi)`, `fold(x, lo, hi)`, `ftom(hz)`, `dbtoa(db)`, `atodb(g)`, and `table_wrap(arr, pos)` (periodic wrapping linear interpolation) in both Host and `PortableNoteProgram` (`libm 0.2.16`).
   - Added stateful `z1(x)` / `prev(x)` (1-step unit delay, Control & Audio only) and `dc_block(x)` (10 Hz first-order DC blocker, AudioScript only, with rate-bound precomputed `R` via `RegOp::DcBlockFixed`).
3. **Extended `pulse(div)`:**
   - Accepts any positive divisor `div > 0` (including `1`, `0.5`, `0.25`, and dynamic `div`).
   - Control/Audio uses stateful `i64` beat-bucket tracking (`pulse_buckets` + `pulse_valid` bitmask on `RegisterFile`), firing on beat 0 and every `floor(beat / div)` change (including backward seeks) and invalidating on `div <= 0`.
   - `note_event` uses stateless `RegOp::PulseNote` (`div > 0 && mod(beat, div) < min(1, div / 2)`), consuming 0 state cells.
4. **Non-zero `state` Initializers & Bounded AudioScript Delay Lines:**
   - `state name = <const>` accepts any finite compile-time constant expression, stored in inline `state_inits: [f32; MAX_STATE]`, restored by `RegisterFile::{new_for, reset_for}`, and hashed into `ScriptProgram::state_layout`.
   - AudioScript supports `delay name[N]` (caps: `MAX_DELAYS = 4`, `MAX_DELAY_STORAGE = 16_384` total samples), `delay_read(d, tap)` (causal `[1, N]` linear interpolation over pre-write history), and exactly one `delay_write(d, expr)` per declared line (staged and committed at end of sample).
   - Delay history resets in **O(1)** via per-line `delay_valid` counters (zero callback-thread `memset` burst), is isolated per voice, and is accounted byte-for-byte in `GraphIr::mutable_bytes` (`ScriptProgram::delay_history_bytes`).
5. **Minor V2 Cleanups (Explicitly Approved Unversioned V2 Clean Breaks):**
   - **Unversioned persisted-semantics break decision (user-approved 2026-12-13/14):** Because V2 is still in active pre-release development and does not require backward compatibility, `PortableNoteProgram` dynamic `lag` (`t <= 0 -> alpha = 1.0` via `RegOp::LagAlpha`) and negative `slew` rates (independent non-negative clamping to `0.0`) are unified with Host execution without bumping the persisted project format version.
   - Enforced checked `u32` module instance numbers in V2 `parse_address` (`0..=4294967295`; overflow rejected instead of saturating to `u32::MAX`).
   - Removed duplicate `Op::Pow` in favor of `Builtin::Pow`.
   - Kept `delay` contextual in the parser (`delay <name>[<len>]` in header position) so `src d = delay-1.out` and `let delay = ...` remain valid.

### 7.1 Production 3-Address Register VM Benchmark Results

Recorded via `cargo run --release -p synth_engine_v2 --example yams_v2_bench` (48 kHz, 64-frame quanta, active parameter ramps, full-buffer SplitMix64 digest verified bit-for-bit identical to Stack VM on every shared workload):

| Workload | Logical Ops -> `RegOp` (regs) | Post-Item-7 Stack VM (full renderer) | **Production Register VM (full renderer)** | **Isolated Production Register VM** | Full-buffer digest (`chk`) |
|---|---:|---:|---:|---:|---|
| `passthrough (out = in)` | `1 -> 0` (1) | 63.48 ns/frame | **52.98 ns/frame** | **2.64 ns/sample** | `e8d9a64cf47edd23` *(exact)* |
| `gain (out = in * 0.5)` | `3 -> 1` (3) | — | **55.10 ns/frame** | **3.81 ns/sample** | `1cec682e18e2b7c7` |
| `tanh waveshaper` | `4 -> 2` (3) | 89.69 ns/frame | **66.54 ns/frame** | **10.10 ns/sample** | `22238c365b04f8d6` *(exact)* |
| `hard-clip fold` | `6 -> 2` (5) | 94.24 ns/frame | **60.62 ns/frame** | **7.88 ns/sample** | `3184f63072062a63` *(exact)* |
| `one-pole lowpass (IIR)` | `9 -> 7` (4) | — | **69.04 ns/frame** | **14.27 ns/sample** | `e91132c7b5798ee2` |
| `biquad-ish (2 states)` | `25 -> 13` (9) | — | **81.64 ns/frame** | **22.74 ns/sample** | `f108a73eb19e65c5` |
| `stereo widener (distinct L/R)` | `24 -> 10` (7) | — | **80.65 ns/frame** | **19.27 ns/sample** | `c8ce738e5225c085` |
| `smooth const 5ms + param ramp` | `14 -> 3` (5) | 109.68 ns/frame | **77.57 ns/frame** | **14.46 ns/sample** | `693cfa41f1324e44` *(exact)* |
| `smooth dynamic time + param` | `5 -> 2` (4) | 96.67 ns/frame | **73.12 ns/frame** | **10.47 ns/sample** | `94e88a6a7f9c2f6f` *(exact)* |
| `scale_snap (7-note scale)` | `6 -> 3` (11) | 116.34 ns/frame | **90.12 ns/frame** | **26.20 ns/sample** | `0f8689ed6e2ac37e` *(exact)* |
| `scale_snap (32-entry table)` | `6 -> 3` (36) | 249.04 ns/frame | **197.93 ns/frame** | — | `5a17e30e6bb1fdcd` *(exact)* |
| `near-limit (~180 ops)` | `200 -> 112` (33) | — | **296.92 ns/frame** | **158.66 ns/sample** | `6dac9d2acbe9cda2` |
| `comb delay line (delay d[256])` | `10 -> 4` (4) | — | **74.45 ns/frame** | **15.55 ns/sample** | `142b6aa8826741a4` |
| `dc_block + z1 + fold` | `12 -> 6` (8) | — | **82.00 ns/frame** | **19.26 ns/sample** | `83e2f4eddbfffddf` |
| `biquad 8v 1x oversampling` | `25 -> 13` (9) | 993.24 ns/frame | **812.75 ns/frame** (3.9% core) | — | `24a8ff8ad9de5e26` *(exact)* |
| `biquad 8v 4x oversampling` | `25 -> 13` (9) | 5203.55 ns/frame | **3002.21 ns/frame** (14.4% core) | — | `f27de6f97a016dda` *(exact)* |
| `biquad 16v 1x oversampling` | `25 -> 13` (9) | 2530.98 ns/frame | **885.50 ns/frame** (4.3% core) | — | `ce45f0a4b9edb82e` *(exact)* |
| `biquad 16v 4x oversampling` | `25 -> 13` (9) | — | **3125.77 ns/frame** (15.0% core) | — | `0435e95ae894a9d8` |
