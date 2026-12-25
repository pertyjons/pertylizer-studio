# ADR-0104: V2 Catalogue Rewrite and V1 Crate Independence

| Field | Value |
|---|---|
| ID | ADR-0104 |
| Status | Accepted |
| Phase | 10D/11/12 |
| Created | 2026-12-07 |
| Last reviewed | 2026-12-13 |
| Related | ADR-0020, ADR-0025, ADR-0040, ADR-0042, ADR-0102, SOUND-INV-013, REV-P10A |
| Supersedes | — |
| Superseded by | — |

## Studio workspace amendment — 2026-12-13

The Studio paths below record the original experiment. Studio now lives in
`crates/pertylizer-studio`. The direct V1 dependency ban applies to its manifest
and its package entry in the root lockfile. V1 import still uses `synth_v1_import`.

## Durable boundary

This decision crosses three durable boundaries and binds Stage 0 through Stage 11 of
native-catalogue-completion.md (`pertylizer@3363410e:plans/v2/native-catalogue-completion.md`), Phase 10D's V1
project import, and later V2 consumers:

1. **Cross-phase crate ownership and dependency surface.** Both V2 crates
   (`synth_engine_v2` and `synth_project_v2`), their standalone consumer probes, and
   the experimental Studio frontend currently link V1's `synth_core` and `synth_script`.
   Separating V2 from V1 changes the crate dependency boundary enforced by
   `crates/synth_engine_v2/tests/crate_boundary.rs`, withdraws
   [ADR-0040](ADR-0040-v2-owns-its-dsp.md) clause 1's dependency allowance, and
   amends `SOUND-INV-013`.
2. **Product choice on catalogue acquisition.** ADR-0040 left open how V2 acquires the
   rest of the module catalogue — adapter, port, or rewrite. Choosing a full V2 rewrite
   binds every stage of native catalogue completion.
3. **Migration and script ownership boundaries.** Isolating best-effort V1 project
   import (ADR-0102 (`pertylizer@3363410e:plans/v2/decisions/ADR-0102-best-effort-v1-project-import.md`)) and replacing
   `synth_script` + `synth_core::script` govern where V1 code may live without
   altering persisted native V2 files or YAMS script source text.

**Readiness.** Stage 0 (`synth_core_v2`) and Stages 2–11 cannot proceed safely
without this record: every new kernel and refactored unit type would otherwise either
continue deepening V2's coupling to `synth_core` or violate the existing
`crate_boundary` allowlist and `SOUND-INV-013` contract.

## Decision boundary

**Closed V1 / non-V2 workspace crate set (twelve crates, from root `Cargo.toml`):**
`synth_core`, `synth_config`, `synth_dsp`, `synth_sequencer`, `synth_modules`,
`synth_script`, `synth_sampler`, `synth_engine`, `synth_mcp`, `synth_osc`,
`synth_osc_protocol`, and `pertylizer`.

**Concrete choices settled by the maintainer on 2026-12-06 and 2026-12-07:**

1. Every native V2 module, effect, modulation route, and instrument behaviour is
   written in V2; nothing is linked, adapted, or copied from V1.
2. `synth_core` and `synth_script` are V1 crates. None of the twelve V1/non-V2
   workspace crates above may appear in normal or build dependencies of V2 library
   crates (`synth_core_v2`, `synth_script_v2`, `synth_engine_v2`, `synth_project_v2`)
   or their native-only standalone probes (`sample_map_editor_probe`,
   `project_serialization_probe`) once Stage 0 completes, and V2 does not extract V1
   code into a shared crate. ADR-0040 clause 1's `synth_dsp` allowance is withdrawn
   immediately; existing `synth_core` and `synth_script` normal dependencies remain
   transitional only until Stage 0 completes.
3. V2 introduces a serialization-free unit crate (`synth_core_v2`) with `thiserror` as
   its only normal dependency; persisted format types, JSON laws, zero-sign laws, and
   catalogue choice spellings stay in `synth_project_v2`, while executable kernel
   variants and DSP live in `synth_engine_v2`.
4. Best-effort V1 project import (ADR-0102) moves into a dedicated bridge crate
   (`synth_v1_import`) that depends on both V1 and V2, taking
   `project_serialization_probe`'s V1 decoding checks with it. Application frontends
   that offer ADR-0102 V1 import — including `experiments/pertylizer-studio` — drop
   direct dependencies on `synth_core` and `synth_script` and reach V1 solely through
   `synth_v1_import`.
5. The YAMS script language's source text stays unchanged, and a clean V2 crate
   (`synth_script_v2`) replaces both `synth_script` and `synth_core::script`, built on
   `synth_core_v2` with zero V1 dependencies.
6. V1 dev-dependencies (`synth_engine`, `synth_modules`, `synth_sequencer`, plus
   `synth_core` solely to drive their trait/parameter interfaces) remain explicitly
   permitted in `synth_project_v2` **only as gated test-only comparison and
   conformance oracles** — never in normal or build dependencies, never in
   `synth_engine_v2` (which drops all V1 dependencies including dev-dependencies),
   never inside owned-patch execution arithmetic, and never as a V2 kernel's sole
   acceptance criterion.

**Verified premises (checked against the repository on 2026-12-07):**

- Root `Cargo.toml` lists 14 workspace members: 2 V2 crates (`synth_engine_v2`,
  `synth_project_v2`) and the 12 non-V2 crates named above.
- `crates/synth_engine_v2/Cargo.toml` declares `synth_core`, `synth_script`, and
  `thiserror` under `[dependencies]` (and neither `synth_dsp` nor `synth_modules`,
  though `crates/synth_engine_v2/tests/crate_boundary.rs` still lists both on its
  Phase 1 allowlist).
- `crates/synth_project_v2/Cargo.toml` declares `synth_core` and `synth_script` under
  `[dependencies]`, and `synth_sequencer`, `synth_modules`, and `synth_engine` under
  `[dev-dependencies]`.
- `synth_core` is named in 207 Rust files under `crates/synth_engine_v2/src` (64) and
  `crates/synth_project_v2/src` (143), 142 Rust files under their `tests/` (17 in
  `synth_engine_v2`, 125 in `synth_project_v2`), and 1 example.
- `crates/synth_project_v2/src/conversion/` contains 132 Rust files in total (60 of
  which name `synth_core`); one file (`conversion/project/fresh.rs`, which uses no V1
  import vocabulary and only the five Group A `synth_core` units `Cents`, `Gain`,
  `Hertz`, `MidiNote`, and `Seconds`) is used by `ProjectFileRoot::create_initial`,
  relocates into native `synth_project_v2::authoring::save`, and migrates to
  `synth_core_v2` in Stage 0 slice 3, while the remaining 131 files (59 naming
  `synth_core`) move to `synth_v1_import`. `crates/synth_project_v2/src/authoring/`
  contains 51 Rust files naming `synth_core` (25 legacy-import files, 25 native
  authoring/test files, and 1 string literal in `parameter_domains/register.rs`); 23
  additional non-`synth_core` legacy files under `src/authoring/` (including
  `authoring/save/root/import.rs` and `authoring/save/root/import/runtime.rs`, which
  split into a native pending-open/staged-admission API on `ProjectFileRoot` plus the
  V1 import coordinator in `synth_v1_import`) depend on those 25 files or `conversion/`
  and move with them (48 legacy `authoring/` files total, plus V1 import tests in
  `authoring/save/tests/file_root.rs`).
- `crates/synth_project_v2/tests/support/legacy_module_oracle.rs` imports
  `AudioEffect`, `ModuleDescriptor`, `ModuleParam`, `PolyModule`, and `params::*`
  from `synth_core` in order to drive `synth_modules` and `synth_engine` test oracles.
- `crates/synth_project_v2/tests/fixtures/serialization_probe/Cargo.toml` and
  `crates/synth_project_v2/tests/fixtures/sample_map_editor_probe/Cargo.toml` both
  depend on `synth_core`.
- `experiments/pertylizer-studio/Cargo.toml` (then a separate excluded workspace) depends
  on `synth_core` and `synth_script` directly and also calls `synth_project_v2`'s V1
  conversion APIs (`src/song.rs`, `src/main.rs` `--conversion-report`, plus `#[path]`
  include `project_runtime_conversion_limits.rs`).
- `crates/synth_native_render/src/owned_patch/modulation.rs`,
  `owned_patch_modulation_original.rs`, and `standalone_template_runtime_probe.rs`
  read modulation-depth constants directly from `synth_modules`
  (`CUTOFF_MOD_SEMITONES`, `PITCH_MOD_SEMITONES`, `DETUNE_MOD_SEMITONES`,
  `FREQUENCY_MOD_SEMITONES`).
- `crates/synth_script/Cargo.toml` depends on `synth_core`, and `synth_core::script`
  owns the bytecode and evaluation runtime (`CompiledScript`, `Op`, `RegisterFile`,
  `EvalContext`, `MAX_SOURCE_LEN`, `MAX_NESTING_DEPTH`) that V2 executes today.
- Several `synth_core` newtypes violate repository invariants:
  `NormalizedValue::new` and `BipolarValue::new` clamp silently and deserialize
  through that clamp; `Hertz::new` and its `serde(transparent)` deserialization accept
  `NaN` and infinities; `SampleRate::new` replaces non-positive values (including
  `NaN`) with `1.0` and accepts infinity; `MidiNote::to_frequency` and
  `Hertz::from_midi` hardcode 12-TET outside [ADR-0025](ADR-0025-tuning-representation-and-ownership.md);
  unit types carry DSP helpers (`apply_cv`, `apply_fm`, `to_tan_coeff`,
  `to_exp_coeff`); and `synth_core` pulls `serde`, `schemars`, `strum`, `ringbuf`,
  and `libm` into `synth_engine_v2`'s closure.

**Non-goals:**

- This record does not change any native V2 persisted format, JSON acceptance rule,
  zero-sign canonicalization law, host limit, or wire protocol.
- It does not lift the maintainer's 2026-11-13 Phase 10D pause on native-format
  application integration.
- It does not settle stage-specific DSP choices (Stage 4 envelope curves amending
  ADR-0042, Stage 5 amplifier smoothing under `P05-R001`, Stage 9 granular
  `pan_spread` stereo output, or per-kind audible differences from V1).
- Working crate names (`synth_core_v2`, `synth_script_v2`, `synth_v1_import`) serve
  Stage 0 and catalogue completion; final long-term crate names and boundaries remain
  ADR-0020's scope.

## Evidence

- native-catalogue-completion.md (`pertylizer@3363410e:plans/v2/native-catalogue-completion.md`) — 2026-12-06
  register audit (13 unexecuted types, 14 partial types, 10 accepted-but-inert fields,
  118 fixture-blind fields) and 2026-12-07 `synth_core` scope measurements.
- `Cargo.toml`, `crates/synth_engine_v2/Cargo.toml`,
  `crates/synth_project_v2/Cargo.toml`, `crates/synth_script/Cargo.toml`,
  `experiments/pertylizer-studio/Cargo.toml`, and the two standalone fixture manifests
  under `crates/synth_project_v2/tests/fixtures/`.
- `crates/synth_engine_v2/tests/crate_boundary.rs` — current dependency allowlist and
  Cargo tree assertions.
- [ADR-0040](ADR-0040-v2-owns-its-dsp.md) and
  ADR-0102 (`pertylizer@3363410e:plans/v2/decisions/ADR-0102-best-effort-v1-project-import.md`) — prior DSP-ownership and
  best-effort import decisions.
- **Uncertainty that could change this:** Writing `synth_script_v2` cleanly requires
  preserving YAMS source-text compatibility and ADR-0008 / ADR-0060 deterministic
  seeded execution across Control, Audio, and Note domains; if an unforeseen YAMS
  language ambiguity surfaces during Stage 0 slice 4, that ambiguity is resolved by a
  documented V2 language test rather than by linking `synth_script`.

## Options

1. **Status quo — keep `synth_core` and `synth_script` shared and adapt V1 modules:**
   Avoids creating new crates, but leaves V2 permanently inheriting silent clamping,
   unchecked deserialization, 27,000 lines of V1 catalogue/traits, and `serde` inside
   the audio engine closure; violates the maintainer's decision to rewrite the
   catalogue cleanly in V2.
2. **Clean `synth_core` in place or extract a shared V1/V2 core crate:**
   Splits V1 and V2 imperfectly: every breaking cleanup of `synth_core`'s clamping or
   serialization risks V1 behaviour and digests, while V1 cannot evolve or retire
   independently. Rejected by the maintainer on 2026-12-07.
3. **Full V2 rewrite with clean V2 crates (`synth_core_v2`, `synth_script_v2`),
   isolated `synth_v1_import`, and gated test-only V1 oracles (selected):**
   Gives V2 strict checked newtypes without `serde`, keeps format and engine choices
   under their own contracts, isolates V1 import so neither V2 library crate touches
   V1 in normal or build edges, keeps YAMS source text intact on a V2 runtime, and
   retains test-only V1 comparison oracles without letting them govern V2 acceptance.
   Higher upfront Stage 0 cost, offset by clean boundaries across all eleven
   catalogue stages and V1 retirement.

## Decision

Accepted by the maintainer on 2026-12-07 alongside
native-catalogue-completion.md (`pertylizer@3363410e:plans/v2/native-catalogue-completion.md`):

1. **Full V2 catalogue rewrite.** Every module, effect, modulation path, and
   instrument setting in the native V2 catalogue is implemented in V2. V1 code may be
   read as a description, never linked, adapted, or copied into V2. Each kind
   justifies itself by its own executable criteria; deliberate audible differences
   from V1 are recorded explicitly.
2. **No V1 crates in V2 normal or build closures.** `synth_core` and `synth_script`
   are V1. ADR-0040 clause 1's allowance to depend on `synth_dsp` for a value, table,
   or non-kernel primitive is withdrawn immediately, `SOUND-INV-013` is amended, and
   the Phase 1 work list's `synth_core` allowlist entry in `master-plan.md` and
   `crate_boundary.rs` is superseded. No new dependency on any of the twelve V1/non-V2
   workspace crates (`synth_core`, `synth_config`, `synth_dsp`, `synth_sequencer`,
   `synth_modules`, `synth_script`, `synth_sampler`, `synth_engine`, `synth_mcp`,
   `synth_osc`, `synth_osc_protocol`, `pertylizer`) may be added to V2 normal or build
   dependencies; existing `synth_core` and `synth_script` normal dependencies remain
   transitional only until Stage 0 completes. Upon Stage 0 completion, none of those
   twelve crates may appear in the normal or build closure of `synth_core_v2`,
   `synth_script_v2`, `synth_engine_v2`, `synth_project_v2`,
   `sample_map_editor_probe`, or `project_serialization_probe`. The owned-patch
   compiler's direct use of `synth_modules` modulation-depth constants is removed.
3. **`synth_core_v2` is a pure unit layer without serialization.** It holds only the
   domain units and shared identities both V2 crates need, with `thiserror` as its
   sole normal dependency (remaining inside the EVD-0016 simulator's
   system-library-free closure). Every type enforces checked construction
   (`Result`/`TryFrom`), has no public unchecked constructor, stores its exact
   validated value (including the sign of zero), uses contract-appropriate width, and
   implements only unit-meaningful arithmetic (no DSP, no 12-TET note-to-frequency
   conversion). Persisted format types, JSON parsing, zero-sign canonicalization laws,
   and persisted spellings remain in `synth_project_v2`. Moving to `synth_core_v2`
   changes no accepted JSON and no saved byte of any native V2 file: Stage 0 slice 1
   identifies every persisted native field that currently deserializes directly
   through `synth_core` (including clamping `NormalizedValue`/`BipolarValue` fields,
   if any), and slice 3 preserves each field's exact accepted and rejected JSON domain
   with boundary tests rather than changing accepted JSON silently.
4. **Catalogue choices stay with their owning contract.** Per-module choices live in
   `synth_project_v2` (persisted format spellings) and `synth_engine_v2` (executable
   kernel variants), mapped by the owned-patch compiler — never in `synth_core_v2`.
   Tuning stays with its ADR-0025 owners (`synth_project_v2::tuning` for definitions
   and presets; `synth_engine_v2::tuning` for prepared 128-note tables).
5. **V1 import moves to a dedicated bridge crate (`synth_v1_import`).**
   `conversion/project/fresh.rs` (zero V1 import vocabulary; uses only five Group A
   units `Cents`, `Gain`, `Hertz`, `MidiNote`, and `Seconds` for
   `ProjectFileRoot::create_initial` and Studio) relocates out of `conversion/` into
   native `synth_project_v2::authoring::save` and migrates to `synth_core_v2` in
   Stage 0 slice 3. ADR-0102's best-effort V1 project importer (the remaining 131
   files of `conversion/`, the 46 whole legacy files under `authoring/` — 25 naming
   `synth_core` plus 21 companion non-`synth_core` modules — the V1 import side split
   out of `authoring/save/root/import.rs` and `authoring/save/root/import/runtime.rs`,
   V1 import tests in `authoring/save/tests/file_root.rs`, and
   `project_serialization_probe`'s V1 decoding checks) moves into `synth_v1_import`,
   which depends on both V1 and V2 crates. To decouple `ProjectFileRoot` without
   `synth_project_v2` depending on `synth_v1_import`, `authoring/save/root/import.rs`
   and `import/runtime.rs` split: `ProjectFileRoot` retains a native pending-open and
   staged-document admission API (namespace reservation, staged `LoadedProject`
   admission, commit/cancel) and drops `ProjectFileRoot::import_inspection` /
   `AdmittedNamespace.inspection`, while `synth_v1_import` owns `ImportOpenJob`,
   `ConvertedImportOpen`, `StagedImportApplication`, and session-keyed
   `ImportInspection` keyed by `SaveSessionId`. Neither `synth_project_v2` nor
   `synth_engine_v2` depends on `synth_v1_import` in normal or build dependencies.
   Application frontends that offer ADR-0102 V1 import — including
   `experiments/pertylizer-studio` — drop direct `synth_core` and `synth_script`
   dependencies (moving native authoring onto `synth_core_v2` and `synth_script_v2`)
   and reach V1 solely through `synth_v1_import` for V1 project import.
6. **`synth_script_v2` replaces `synth_script` and `synth_core::script` with
   unchanged YAMS source text.** `synth_script_v2` provides both the off-thread
   front-end (lexer, parser, compiler, formatter, bounded portable storage) and the
   real-time-safe bytecode VM, built on `synth_core_v2` with zero V1 dependencies and
   inside the system-library-free closure. Existing YAMS source text stays valid for
   native V2 documents, Note/Control/Audio scripts (preserving ADR-0008 and ADR-0060),
   and Studio's script editor.
7. **Test-only V1 comparison oracles remain explicitly permitted in
   `synth_project_v2` `[dev-dependencies]`.** `synth_engine_v2` drops all V1
   dependencies (normal, build, and dev). `synth_project_v2` may retain
   `synth_engine`, `synth_modules`, `synth_sequencer`, and `synth_core` (the last
   solely to drive those V1 oracle traits and descriptors) **only in
   `[dev-dependencies]` and only in named V1 comparison-oracle test modules** — never
   in normal or build dependencies, never in `src/`, never in native tests, never
   inside owned-patch execution arithmetic, and never as the sole acceptance criterion
   for a V2 kernel. V1-import-specific test oracles move with `synth_v1_import`;
   remaining comparison oracles stay pinned to their named test files by
   `crate_boundary`.
8. **Approved test-only FTZ/DAZ guard for IEEE-754 environment tests.** On 2026-12-07
   the maintainer explicitly approved replacing `synth_core::DenormalGuard` with a
   narrowly scoped, test-only `unsafe` FTZ/DAZ guard helper in V2's IEEE-754
   floating-point environment tests (`tempo_projection.rs`, `document.rs`,
   `owned_patch_cases.rs`, plus any portable-note environment test ported from
   `crates/synth_script/tests/portable_note.rs:275` into `synth_script_v2` in slice 4)
   so those environment checks remain falsifiable after `synth_core` leaves V2 in
   Stage 0 slice 5. No production V2 code gains `unsafe`.

## Consequences and risks

- **Accepted cost:** Stage 0 builds two clean V2 crates (`synth_core_v2`,
  `synth_script_v2`), extracts `synth_v1_import` (131 files in `conversion/` plus
  48 legacy `authoring/` files and `ProjectFileRoot` import decoupling), moves or
  migrates all 207 V2 source files naming `synth_core`, 1 example, all 17
  `synth_engine_v2` test files (including retargeting `render_loop_purity.rs`'s source
  scans onto `synth_script_v2` and migrated kernel helpers), all non-oracle
  `synth_project_v2` test files (leaving only named V1 comparison-oracle modules on
  dev-only `synth_core`), the two standalone probes, and Studio's direct
  `synth_core`/`synth_script` usage before Stage 2 begins. Catalogue stages 2–11
  rewrite every remaining module and effect in V2 rather than adapting V1
  implementations.
- **Safety/correctness control:** `crates/synth_engine_v2/tests/crate_boundary.rs`
  enforces the workspace closure via `cargo tree --edges normal,build` once Stage 0's
  boundary slice lands (refusing all twelve V1/non-V2 workspace crates in normal and
  build edges of `synth_core_v2`, `synth_script_v2`, `synth_engine_v2`, and
  `synth_project_v2`, pinning `synth_project_v2`'s dev-only V1 oracles to their named
  test modules, and checking both standalone probes' manifests); Studio's
  manifest at `crates/pertylizer-studio` and its root lockfile entry exclude
  direct V1 dependencies;
  `synth_core_v2` unit tests enforce checked construction and exact value
  preservation; native round-trip and boundary deserialization tests prove unchanged
  accepted JSON and byte-for-byte saved output (including signed zeros); and Stage 0's
  falsifiers in native-catalogue-completion.md (`pertylizer@3363410e:plans/v2/native-catalogue-completion.md#stage-0-is-wrong-if`)
  block silent clamp changes or undocumented render differences.
- **Revisit condition:** Revisit only if V1 retires completely (at which point
  `synth_v1_import` and V1 dev-oracles become optional or removable), or if ADR-0020
  renames the V2 crates after vertical slices close.

## Specification update

On acceptance:

- [SPEC: Sound Core Render Contract](../specs/spec-sound-core-render-contract.md):
  add ADR-0104 to `Based on` and `Accepted decisions`, amend `SOUND-INV-013` to
  withdraw ADR-0040 clause 1's V1 dependency allowance immediately and state the
  transitional rule until Stage 0 completes alongside the Stage 0 V1-free closure rule,
  and update the verification table to match.
- [SPEC: Host Profile and Render Limits](../specs/spec-host-profile-and-render-limits.md):
  add ADR-0104 to `Based on` and update the `SampleRate` conversion note so it
  accurately describes the current transitional `V2 -> synth_core::SampleRate` bridge
  (no longer justified by `synth_dsp`) and its retirement in Stage 0.
- [ADR.md](INDEX.md): register ADR-0104 as `Accepted`, advance the next free ID to
  `ADR-0105`, and record on ADR-0040's row that ADR-0104 withdraws its clause 1
  dependency allowance and answers its open catalogue follow-up.
- NOW.md (`pertylizer@3363410e:plans/v2/NOW.md`): record ADR-0104 acceptance and active Stage 0 / Stage 1 next
  work while keeping the Phase 10D native-format app integration stop intact.
- native-catalogue-completion.md (`pertylizer@3363410e:plans/v2/native-catalogue-completion.md`): mark the plan
  accepted under ADR-0104 and record the settled choices.

Historical ADR prose (ADR-0040) and accepted phase reviews remain unchanged.

## Review

Reviewer: fresh Claude Code reader (independent of the Gemini author family), invoked
with read-only tools (`Read,Grep,Glob`), `--disable-slash-commands`, and empty MCP
configuration; exited zero.

Stopping rule: false conclusion-affecting fact, contradiction, unfillable
contract, safety/correctness defect, or evidence incapable of supporting the
claim. Editorial detail does not block.

The first review returned four blocking findings and four non-blocking findings, all
repaired in this revision:

1. **Contract hole (`synth_core` in V2 dev-oracles):** resolved in clause 7 and plan
   falsifier 5 / slice 5 (`synth_engine_v2` drops all V1 deps; `synth_project_v2`
   retains `synth_core` solely as a pinned dev-dependency companion for named V1
   comparison-oracle modules).
2. **Studio V1-import contradiction:** resolved in clauses 2 and 5 (strict V1-free
   closure applies to V2 library crates and native probes; Studio drops direct
   `synth_core`/`synth_script` edges and reaches V1 solely through `synth_v1_import`).
3. **Present-tense spec contradiction:** resolved in `SOUND-INV-013` and
   `spec-host-profile-and-render-limits.md` (both now accurately distinguish immediate
   withdrawal of `synth_dsp`/`synth_modules` from transitional `synth_core`/
   `synth_script` edges retiring in Stage 0).
4. **False `conversion/` file count:** corrected to 132 Rust files total (60 naming
   `synth_core`) and 51 Rust files under `authoring/` naming `synth_core`.
5. **Non-blocking findings 5–8:** added boundary deserialization control for accepted
   JSON preservation, standardized the exact 12-crate V1 set and `normal,build` edges
   across ADR/spec/plan, updated `NOW.md`, and removed the stale `CLAUDE.md` newtype
   table reference in plan slice 2.

Focused independent reread: a fresh Claude Code reader verified all eight repairs
with the same read-only, slash-command-disabled, empty-MCP invocation (exit 0) and
returned **ACCEPT** with no blocking defect and no further reread required. Two
non-blocking observations are noted for Stage 0 execution: `src/authoring/saved_parameters/matrix.rs`
(which includes `owned_patch_matrix_contract.rs` under `#[cfg(test)]`) moves with the
saved-V1 readers into `synth_v1_import`, and `tests/native_parameter_values.rs`
(which includes `legacy_module_oracle.rs`) is either split or listed among the named
oracle modules in slice 5. The editorial overcount in *Accepted cost* was clarified
under author self-audit without changing any contract clause.

A subsequent fresh `agy` review (2026-12-07) over `903ab006` and Stage 0 slice 1
(`3805f1c1`) identified a `ProjectFileRoot` / `conversion/project/fresh.rs` boundary
hole in clause 5, a `Phase` contradiction between `native-catalogue-completion.md` and
the inventory, and factual omissions in the inventory (including `render_loop_purity.rs`
and `standalone_template_runtime_probe.rs`). Clause 5, verified premises, clause 8
(recording the maintainer's 2026-12-07 approval of the test-only FTZ/DAZ
`DenormalGuard` helper), `native-catalogue-completion.md`, and the slice 1 inventory
were repaired together. A focused independent Claude Code reread verified all of those
repairs and flagged two factual/arithmetic defects introduced by the repair
(`conversion/project/fresh.rs` imports five Group A `synth_core` units and migrates
to `synth_core_v2` in slice 3 rather than having zero V1 dependencies; `copy/legacy_modules`
is 21 files — `legacy_modules.rs` plus 20 submodules — not 22), stating that author
self-audit suffices after fixing both and no further reread is required. Both defects
and the accompanying non-blocking notes (`ImportInspection` retention split,
`Decibels::to_linear` sites, `MidiNote::new` sites, and `portable_note.rs:275`) were
repaired under author self-audit.
