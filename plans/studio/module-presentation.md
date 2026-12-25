# Studio module presentation

## Purpose and scope

A musician should be able to find a module before creating it, understand its
controls on the card, edit the same values in the tree and trace a connection
back to its source. This specification defines the first in-memory Studio
experiment for LFO and Filter. The acceptance cases below describe work to
implement. The [editing plan](module-editing-plan.md) covers the wider panel
experiment. The [native integration checkpoint](../../plans/v2/NOW.md) still
governs application and file integration.

## Ownership and identity

| Subject | Metadata and owner | Use in Studio |
|---|---|---|
| Module type | The project type supplies stable identity. Its presentation supplies full name, short name, help, category, search tags, parameter order, port order per direction and optional preferred width and control grouping. | The palette can find “Low-frequency oscillator” by “modulation”. A card can display “LFO 1” using the short name and a display ordinal. |
| Parameter | The register owns limits, units and defaults. The tables in [presentation](../../crates/synth_project_v2/src/authoring/presentation.rs) own text and grouping for every type. The authored field owns its stable key, value type and valid domain. Its presentation supplies full and short labels, help, display unit, formatting and reversible editing conversion, widget preference, preferred travel, response curve and any discrete steps. | A card can show “Div” while its tree row shows “Sync division”. A normalized depth can be displayed and entered as a percentage. |
| Choices and conditions | Each choice has a stable value, label and optional help. A field may declare when it affects the authored behavior by referring to sibling field keys. | A waveform selector can show previews. Sync can indicate which of Rate and Div applies while preserving both authored values. Help must distinguish authored intent from demonstrated execution. |
| Creation and reset | Introduce project-side pilot constructors which supply complete typed definitions to the existing node factory. An offered reset identifies its typed value and uses the creation preset when reset means “as created”. | Creation works before an instance exists. Opening or resetting one field preserves other edits. |
| Authored port | A project-side description identifies the port by module type, direction and project port key. It supplies full and short names, help, display order and any explicit relation to a parameter. | Draw declared sockets including unused ones. A relation such as imported Filter cutoff_cv to cutoff lets the card and tree find the same cables. |
| Execution support | The project-to-engine mapping for a named execution path identifies supported endpoints and modulation targets. Engine declarations supply direction, signal domain, channel layout and fan-in where applicable. Describe signal meaning (such as polarity, nominal range and pitch unit) only where established. | Determine compatible targets using the mapping and path constraints. Explain the difference between an audio input, a modulation destination and an imported connection. |
| Module instance | The project node owns its stable node ID, typed field values and optional user text (an empty description is valid). The project edit owner validates and applies writes. | Keep the user's description of this patch alongside the module type's help. Read the editable base from the latest project state. |
| Cable | The project graph owns the edge ID and both node-ID/port-key endpoints. A modulation-matrix route and a Script read retain their own identities. | Derive link counts and traces from the relevant records. Reordering cards, renaming labels or sharing the same port key across instances preserves the target. |
| Canvas | Saved coordinates belong to project editor metadata. Studio owns drag previews, selection, stacking and highlighting during the session. | Opening a patch reads its layout. In-memory UI gestures imply no file write. |

See the [project graph](../../crates/synth_project_v2/src/graph.rs),
[editor metadata](../../crates/synth_project_v2/src/editor.rs),
[authored LFO and Filter fields](../../crates/synth_project_v2/src/native.rs)
and [engine discovery types](../../crates/synth_engine_v2/src/node.rs).

## Lookup, binding and port support

Provide one type lookup for the palette and a separate binding to a particular
node for the card and tree. A suggested implementation keeps shared types in
`synth_project_v2::authoring::presentation` and one presentation file per pilot
type. Keep widget construction in Studio. Keep editor setters and widget hints
out of serialized type definitions. Make coverage explicit so adding a pilot
field forces a decision about its presentation. Other module types may report
that a presentation is unavailable. Rust names and file boundaries are
implementation choices.

Both views submit a field-level proposal to the project edit owner and refresh
from its decision. A stale view must preserve intervening edits to sibling
fields. Cancellation or rejection preserves committed data and both views
report the resulting state. The preferred dial travel is independent of the
valid project domain. A valid rate above the preferred 50 Hz must remain
visible and editable without being clipped on display or on an unrelated edit.

The pilot creation presets are design choices for new nodes. For LFO use Sine,
1 Hz, full depth, zero phase, Sync off, division one beat and Retrigger off.
For Filter use the [creation preset](../../crates/synth_project_v2/src/authoring/presentation/filter.rs) as the initial
preset: the typed default mode and model, cutoff 2400 Hz, resonance 0.24,
key tracking zero, unity drive, envelope amount zero, cutoff modulation zero
and morph zero. Test the constructors against these values. Both creation and
field reset read the resulting typed preset. Existing nodes retain their values.

The ordinary voice-patch editor now admits two authored audio routes by module
type and port key: Oscillator out to Filter in, and Filter out to Amplifier in.
Both require a free target and an acyclic new route in the same voice graph.
A project edit establishes the cable in that patch. Execution evidence covers
the reference configurations below and the chain built with Studio's creation
presets. Rendering an arbitrary enclosing song remains unverified.

For the pilot, keep a small, path-labelled list of verified connections in
Studio. The owned-patch compiler is integration-test support; Studio cannot
call it. Keep shared test data under `crates/synth_project_v2/tests/` so the project
tests can run independently of the Studio experiment. Each case records the endpoint keys, module types,
graph context and expected outcome. A Studio test checks the list against the
cases, and a project integration test compiles the same cases with the
owned-patch compiler and renders the positive case. Exercise the edge on the
active output path. Limit positive execution claims to the tested configuration and account
for direction, domain, fan-in and cycle restrictions in the candidate graph.
The list describes that connection in its tested context; successful playback
of an arbitrary enclosing patch requires separate evidence.
Qualify an authored port key or modulation target against a specific execution
path before advertising support. Engine port IDs are node-local. Engine
parameter units and defaults describe execution and may differ from authored
values, as with Filter resonance. The frozen V1 import catalogue describes
source material. Changes to saved keys, serialized meaning or shipping
dependencies require separate approval.

For each endpoint or proposed connection distinguish these questions:

- **Is it present in the project?** Draw each existing edge by identity, even
  for an unfamiliar key. If support is unknown or the path rejects it, explain
  that on inspection and preserve the original endpoints.
- **Can the project accept the edit?** Use the project connection preview and
  edit operation for user-created cables. A successful structural preview
  alone establishes only that level of acceptance.
- **Does the named path support it?** A positive claim requires a verified
  mapping and an executable graph case on that path. Studio preflights a proposed cable against the verified cases
  and current graph before submitting a project edit. Offer only the supported authored
  audio target pairs for new cables; a rejected or unverified proposal ends
  before mutation. An absent mapping gets an explicit unknown status.
  A known rejection gets its reason. A direct imported LFO-to-Filter
  cutoff_cv cable remains traceable. The owned-patch path rejects direct LFO
  cables, and ordinary Filter has no such executable input. A modulation-matrix
  route to cutoff is a separate operation.

References: [graph edits and preview](../../crates/synth_project_v2/src/authoring/operations/edits.rs),
[owned-patch compiler](../../crates/synth_native_render/src/owned_patch.rs),
[port rejection cases](../../crates/synth_project_v2/tests/support/owned_patch_native_dsp.rs)
and [execution inventory](../../plans/v2/inventories/module-readiness.md).

## Pilot acceptance

1. Search for LFO, inspect its type help, create one in memory and compare its
   values to the typed creation defaults. Change one field, reset it and verify
   the other fields survive. Renaming a label or reordering choices preserves
   the selected value and binding.
2. Present all seven LFO fields and all nine Filter fields through the shared
   binding. Exercise edits from both views, a rejected edit, cancellation and
   consecutive edits to different fields from stale views. Check the project
   values and both surfaces. Changing Sync retains the inactive value. Render
   and reopen zero Hz and a valid rate above 50 Hz faithfully. Help for
   Retrigger must describe the behavior established for the named path.
3. Use an isolated supported Oscillator-to-Filter fixture with ordinary Filter
   on the active output path and its audio input initially free. Show it before any incoming edge exists. Connect a
   compatible Oscillator audio output and disconnect it through project operations.
   Check both endpoint displays, identity while connected and counts after
   removal. Verify the connected fixture with the named compiler and execution
   path before labelling the connection supported. Studio audio can stay offline.
4. Open the Stockholm bass and inspect Filter's imported cutoff connections.
   Selecting an edge highlights that exact source and cable. Its support status
   is visible. Removing one edge updates the count and preserves the other
   edge and any independent Script read. In a separate minimal fixture, attempt
   to connect LFO out directly to ordinary Filter cutoff_cv. Studio preflight
   must report the known unsupported route and leave the original edge set
   and project revision intact. Check an unfamiliar key similarly and report
   unknown support. Neither check requires compiling the Stockholm bass.
5. Before adopting this API beyond the pilot, exercise an instance-dependent
   Script parameter, a read-only observation and a composite editor such as
   MSEG as specified in the editing plan. Record which pieces are shared and
   which require a specialized presentation.

Acceptance stops on a wrong binding, lost value, misleading execution claim
or missing ownership rule that prevents a case from being implemented.

## Decisions to settle during the pilot

- Compare a dedicated zero position with a continuous scale near zero for LFO
  Rate. Record how a user sets zero, a slow nonzero rate and a rate above the
  dial's preferred range through both views.
- Check display precision by editing Filter percentages and reopening them.
  Formatting a value or opening a field without an edit must preserve the exact
  stored value. Specify the rounding of deliberately entered display values.
- Compare a Mixer indexed input or an instance-declared Script field with the
  two fixed field lists before choosing any reusable collection API.
