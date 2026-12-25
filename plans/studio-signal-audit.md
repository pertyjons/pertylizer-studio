# Studio signal and editing rules

**Status:** C1 through C3 follow-up to the 2026-12-23 investigation at
`6db3aece`. The original findings below describe that baseline. This investigation
precedes [Analyze A5](studio-analyze.md#a5--cable-probe-feasibility).

## A patch that exposes the mismatch

In the native example **Oxygene Dreams (80s Techno)**, instrument **Hybrid
Resonator**, follow the two mixers into the same filter.

| Edge | Source | Destination | Native signal |
|---|---|---|---|
| 580 | Mixer 562, fed by audio sources | Filter 557, in | Audio |
| 581 | Mixer 563, fed by envelope 559 and LFO 560 | Filter 557, cutoff_cv | Control |

The [port catalog](../crates/synth_project_v2/src/authoring/presentation/ports.rs)
declares both outputs as audio. [Studio](../crates/pertylizer-studio/src/views/patch/stockholm.rs)
uses the declared source for the cable. [Native graph compilation](../crates/synth_native_render/src/owned_patch/lower.rs)
resolves a mixer with at least one active input and exclusively control
sources as a control mixer, including chains. Mixed audio and control inputs
are refused. This rule depends on graph connectivity, not cable insertion
order or current sample values.

## What can be reconnected?

A temporary Studio test opened all 18 native example archives using
`Song::open_native`. For each of 844 saved instrument voice edges in 139
graphs it cloned the original graph, removed just that edge by ID and
offered its original endpoints to [check_cable](../crates/pertylizer-studio/src/song/connections.rs).
On refusal it checked [matrix::plan](../crates/pertylizer-studio/src/scripting/matrix.rs)
on the same clone, as the canvas does. Counts describe preflight only.
They do not measure render success, project errors or distinct bugs.

| Result | Edges |
|---|---:|
| Direct cable accepted by Studio preflight | 326 |
| Matrix alternative offered after direct refusal | 12 |
| Unverified route without a matrix alternative | 495 |
| Audio input already occupied without a matrix alternative | 11 |

Both example mixer outputs fall in the 495. A parameter route can have
different depth or timing from a direct cable. The Connections picker
enumerates only two audio module pairs. The drag path also recognizes a
small set of control cables. Project [preview and commit](../crates/synth_project_v2/src/authoring/operations/edits.rs)
share a structural endpoint membership check. It cannot certify rendering.

## Catalog cross-check

A temporary reverse check reused the pattern reader in
[module_port_presentation](../crates/synth_project_v2/tests/module_port_presentation.rs).
Of 53 static tables, 10 effect tables were excluded from the voice comparison.
The remaining 96 inputs and 68 outputs were inspected against the direct
input match and [socket helpers](../crates/synth_native_render/src/owned_patch/sockets.rs).
This checks names and visible mappings. It cannot prove executable behavior
for every combination, especially scripts, inactive graphs and generic out ports.

- Oscillator fm, pm, pwm and cross_mod accept audio and control through
  different engine ports. Their cards advertise control only. Unlike a mixer,
  each inlet can be resolved independently.
- Amplifier pan_cv, Envelope gate and velocity, and Sampler pitch_cv have
  catalog entries without a matching direct voice input. Separate parameter
  routes and note-driven values are different ways to control a module.
- Stereo Output terminates the voice. Its three listed outlets are unsuitable
  as ordinary cable sources. Its actual voice observation is stereo although
  the catalog labels out as mono.
- Gate semantics can travel over a control stream. Preserve both the meaning
  and the transport type when choosing a plot. For scripts, derive sockets
  from the declaration and distinguish unknown sockets from audio.
- Signal Monitor fits the voice graph. Scope, spectrum and level observers
  belong to ordered effect chains. The [creation path](../crates/pertylizer-studio/src/app/patch/canvas/edit.rs)
  chooses inserts only for the Effect category, while these modules are
  categorized as Analysis. Verify placement and ordering before offering them.
- [Mod Grid authoring](../crates/synth_project_v2/src/authoring/operations/grids/cables.rs)
  uses broad type compatibility. [Rendering](../crates/synth_native_render/src/owned_patch/mod_grids/modules.rs)
  has a smaller set of modules and exact signal requirements. In particular
  Envelope Follower expects audio while the implemented grid outlets return
  control. Check this separately from instrument routing.

## Suggested ownership and checks

One graph-aware resolver in synth_project_v2 could own supported endpoints,
placements, compatible signal sets and the actual signal of a candidate graph.
Studio, native rendering and Analyze already consume that crate. Move existing
rules into the resolver and remove redundant decisions as each path migrates.
Keep concrete engine port IDs, resource limits and final compilation in
synth_native_render and Sound Core. Derive editor choices, hover, commit
preflight, cable styling and monitor eligibility from the same result.
Return distinct incomplete, unsupported and conflicting states. Keep imported
unknown cables readable. Preserve the ability to edit disconnected patches.
Avoid changing the generic can_drive table globally.

First compare the two example edges, reordered and chained mixers, a mixed
input refusal and an incomplete graph. Check disconnect, undo, redo, saved
identity and unchanged PCM. Expand to oscillator inputs, scripts, gate
semantics, terminal outputs and monitor placement. Test both directions
between catalog and renderer, including expected refusals. Keep direct edits
and matrix routes explicit.

## Other candidates for shared rules

- C4a consolidated live fields in [native bindings](../crates/synth_native_render/src/owned_patch/jobs/live_parameters/nodes.rs),
  used by [Studio edit detection](../crates/pertylizer-studio/src/app/playback/live_edit/nodes.rs)
  and [value readback](../crates/pertylizer-studio/src/app/playback/live_edit/values.rs).
  Plan-specific availability and safety checks remain at binding time.
- [Sample preview](../crates/pertylizer-studio/src/app/samples/audio.rs) and
  Analyze Zone share a preview path with equal-tempered pitch ratios and no
  crossfaded loops. Sampler playback uses prepared tuning and loop data.
  Compare supported cases with the same zone and key. Keep raw PCM analysis
  independent of playback processing.
- Share bar, beat and tick conversions and note naming primitives. Preserve
  local display choices such as tracker padding and keyboard sharp symbols.
  Check fixed 4/4 assumptions before supporting meter changes. Distinguish
  a 440 Hz reference from project tuning in pitch readouts.

## Repeatable checks

The following existing tests cover parts of the investigation. The two
temporary inventory tests described above were removed after use.

```bash
cargo test -p synth_project_v2 --test module_port_presentation
cargo test -p synth_v1_import --test v1_owned_patch_bridge v1_cases::native_dsp::
cargo test -p pertylizer-studio --bin pertylizer-studio connection_preflight_preserves_revision_and_edges_on_failure
cargo test -p pertylizer-studio --bin pertylizer-studio app::playback::live_edit::tests::
```

## Independent follow-up · 2026-12-23

The [root instructions](../CLAUDE.md#shared-contract-ownership) link the
existing owners. The [static field source](../crates/synth_project_v2/src/authoring/parameter_domains/v2-parameter-domains.csv)
has 558 distinct variant/path pairs across 73 variants at this baseline.
The generator's `--check` is part of the V2 documentation check. Studio
and MCP already share native discovery and edits through `ParameterOwner`.
The [field tests](../crates/synth_project_v2/tests/module_parameter_fields.rs)
cover native codec values, defaults and classification. A field classified
as played need not be a valid live edit, automation target or Script input.

### High-priority reproduction cases

The source comparisons below describe the initial audit. Follow-up sections
record the verified changes.

1. C4b reproduced and fixed the mismatch between normalized Studio proposals
   and physical native Script inputs. See the active Script test below.
2. Try LFO out to Sub oscillator level_cv. Studio's matrix fallback considers
   a catalog field link sufficient. The [native target list](../crates/synth_native_render/src/owned_patch/modulation/targets.rs)
   omits Sub oscillator level, while the direct control inlet is supported.
   Test the proposed enabled route even at zero depth, compare the direct
   cable and verify that refusing an unsupported edit leaves no matrix behind.
3. Compare [Script output validation](../crates/synth_project_v2/src/authoring/operations/factories/scripts.rs)
   for out1 through out4 and out_l/out_r with native outlet resolution.
   Exercise references between two active Scripts. Distinguish an accepted
   document reference from a supported runtime binding.
4. Check [matrix choices](../crates/pertylizer-studio/src/views/module/routes/choices.rs)
   against virtual Kinetic Modulator vel/acc outlets, hosted Script targets
   and side branches. Compare saved-route status with native compilation.

Keep separate the Sound Core unit domain, a native field's narrower limits
and context checks such as the active sample rate. For example, Sound Core
[allows signed frequency and gain](../crates/synth_engine_v2/src/node.rs),
while the native live adapter can impose stricter limits. A shared definition
should make those restrictions explicit. Changing a normalized automation
mapping can change the sound of existing projects.

### Additional boundaries to test

- [Field preflight](../crates/pertylizer-studio/src/song/fields.rs) can check
  a local node without proving that a referenced sample map exists. Test
  an absent map separately from malformed input and a valid reference.
- Compare Delay feedback automation at 0.95 and 1.0 with live admission
  and the final slot value. Verify LFO automation endpoints independently
  of knob travel. Check whether Delay tone and high_cut_position are
  intentional aliases. Different ranges alone do not prove a defect.

### Sequencing

Prioritize shared signal resolution, cable and route checks, placement
eligibility and patch parameter capabilities before resuming A5. Keep
sampling and musical time as separate follow-ups. A Mod Matrix assignment
has its own source, target and amount. Per chose direct cables only for
drag and the Connections picker. Matrix layout remains open.

### C1 and C2 follow-up

[Voice signal resolution](../crates/synth_project_v2/src/voice_signals.rs)
now supplies the native lowerer and Studio. The canvas and Inspector share
the resolved mixer ports. [Cable preflight](../crates/pertylizer-studio/src/song/connections.rs)
uses [native socket mappings](../crates/synth_native_render/src/owned_patch/cables.rs)
for both drag and keyboard selection. The document still permits structural
edits to incomplete graphs. Full compilation remains the final authority.

The [reconnection test](../crates/pertylizer-studio/src/song/connections/tests.rs)
replays the baseline examples without a matrix fallback. Studio retains
its one-audio-cable policy per input, including a separate audio side on
dual-domain oscillator inputs. Saved audio sums remain readable. Script
sockets without static catalog entries remain outside the picker pending
agreement between declarations and runtime bindings.

### C3 instrument placement

The [module catalogue](../crates/synth_project_v2/src/authoring/presentation.rs)
declares an instrument destination independently of the display category.
Both Studio creation paths use it. Signal monitor takes a voice cable.
Level meter, oscilloscope and spectrum analyzer append to the channel chain.
Grid entries have no instrument destination. This policy applies to new
instrument edits only. It leaves saved placements and explicit graph edits
alone. Native lowering still checks executable support and parameter values.

The [native test](../crates/synth_native_render/src/owned_patch/tests.rs)
compares catalogue destinations with insert lowering. The
[Studio test](../crates/pertylizer-studio/src/app/tests/canvas.rs) checks
creation, order, history and identical non-silent audio with the four
observers on the signal path. Live cable plots remain part of A5.

### C4a live patch fields

The [native live field table](../crates/synth_native_render/src/owned_patch/jobs/live_parameters/nodes.rs)
owns static field paths, Core parameter IDs, physical reads and the exact
fields copied during revision comparison. Studio uses the same candidates
for dial and switch previews. A silent gesture still checks its base before
commit. Script parameters retain their dynamic IDs and defaults. The compiled
plan still decides actual availability, slot capacity, units and Nyquist
checks. A live candidate alone grants no automation or modulation capability.

The typed Filter cutoff target owns the frequency check. The
[gesture tests](../crates/pertylizer-studio/src/views/module/tests/values.rs)
cover zero Hz rejection for Filter, zero Hz acceptance without preview for
Mechanical Noise and stale drag rejection for both.

### C4b native Script parameter references

The [native field resolver](../crates/synth_native_render/src/owned_patch/modulation/targets.rs)
distinguishes physical base fields from pitch modulation aliases. The
[Script binding constructor](../crates/synth_native_render/src/owned_patch/scripts.rs)
uses that resolver for new references. Studio takes menu choices, name matches
and completions from [one list](../crates/pertylizer-studio/src/views/module/script_editor/references.rs).
Compilation still checks activation and slot availability. Signal outlets and
stored references keep their existing behavior.

The [active Script test](../crates/pertylizer-studio/src/views/module/script_editor/tests.rs)
uses the actual proposal for `flt-1.cutoff`. Its audio matches a constant
of 1200 Hz bit for bit and differs from zero. The same address with
`NormalizedDescriptor` still fails explicitly during preparation.
