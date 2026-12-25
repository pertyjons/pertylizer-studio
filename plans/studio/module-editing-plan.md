# Studio module editing experiment

The first prototype should answer whether one Studio panel can combine ordinary
parameter controls, graph connections, Script bindings and observations while
preserving each item's project identity. Keep the prototype in the experimental
workspace. The [Phase 10D checkpoint](../../plans/v2/NOW.md) governs native
file integration. The [module presentation specification](module-presentation.md)
defines the LFO and Filter pilot and its acceptance cases.

## Start with Filter and a control-rate DSP Script

1. Trace each [authored Filter field](../../crates/synth_project_v2/src/native.rs)
   from its domain type to the available edit operation. Record its unit,
   validation, display mapping and any matching [engine control](../../crates/synth_engine_v2/src/node.rs).
   Record gaps explicitly. For example, cutoff and resonance have engine
   declarations, while the authored filter also has mode, model and drive.
2. Repeat for a Script with two declared knobs and a binding that reads Filter
   cutoff. Obtain the current declarations from the V2 Script path. Resolve a
   knob through its owning Script and retained [parameter selector](../../crates/synth_project_v2/src/parameter_reference.rs).
   Trace the source binding through its [typed target](../../crates/synth_project_v2/src/script_bindings.rs).
   Track source diagnostics separately from knob edits.
3. Exercise the smallest panel that covers both cases. Translate supported
   domains into pert-ui's continuous, stepped, boolean and choice specs as
   applicable. Keep units, labels, grouping and preferred widgets in the
   presentation. Bind the cutoff knob and numeric field to one parameter.
   Route proposals through the project edit owner and refresh both controls
   from its decision. Identify any missing operation before claiming a working
   edit path.
4. Render a cable using its graph endpoints and a Script-read marker using its
   binding. Exercise a read-only observation and a composite editor such as MSEG
   as follow-up cases before generalizing the panel API.

## Checks that can disprove the design

- Moving or renaming a displayed control preserves its target. Reordering two
  Script declarations preserves an existing automation target. Two Scripts
  with the same local knob ID address different values.
- A committed cutoff change appears in both views. Cancelling or rejecting an
  edit preserves the committed project value. A modulation update changes the
  effective readout while preserving the editable base.
- Removing a cable removes that cable's indication. The independent Script
  read remains visible until its own binding changes.
- Every displayed editable field has an identified write path. Any claim of
  audible support has an identified executable control or preparation path.

Use the results to decide which presentation metadata is shared, which belongs
to a specific editor and whether a durable specification is warranted.
