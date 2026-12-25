# Studio and V2 code structure

**Status:** Completed 2026-12-23. Stage 1 and the parts of stage 2 below are
implemented and approved by the maintainer. The rules still apply to new code.
The splits marked as needing a separate decision are outside this plan and are
not scheduled.

Make the source easier to navigate and review without changing behavior.
The rules follow pert-ui's code structure plan. Approved 2026-12-22, including
the module renames in slice 2 and the order of stage 2. File names may be
adjusted when the code is split.

## Rules for every slice

- Move code only. Widen visibility only as far as a move needs and record other
  findings in the [Studio notes](../crates/pertylizer-studio/NEXT.md).
- Compare the test names before and after each move. None may be lost.
- Use `foo.rs` with `foo/`, never `mod.rs`. A new directory has one
  responsibility and normally at least three files.
- Aim for 100–300 lines in a file and question one above 400. This is guidance
  and not a gate.
- Update test filters, Markdown links and source-reading tests in the same change.
- Raise the package's patch version for each slice.
- Follow the [gates](../docs/workflow/gates.md) and keep slices on their own
  branch. Nothing goes to `main` until the maintainer has confirmed that the
  branch is verified and ready.
- Bring changes from `main` into the branch between slices.

## Stage 1: Studio

1. **Tests.** Move inline tests to their own files, split the largest test
   files by workflow and enable the [placement check](../scripts/check_test_placement.py).
2. **Group `app/`.** Add `shell/`, `files/`, `patch/` and `playback/`. Move
   mounting and the session out of `app.rs`. Rename `audition` to `playback`,
   `cutoff` to `live_edit` and `palette` to `patch/canvas`.
3. **Editors.** Split `roll`, `arrangement` and `patch/canvas` into view, input,
   paint and edit files. Split large inspectors by topic.
4. **Playback.** Split the controller, state, live edits, device and transport.
5. **Remaining modules.** Split `song`, `document`, `mcp` and `views/module`.
   Group `script` and `matrix` in `scripting/` and move command-line handling to `cli.rs`.
6. **Decisions.** Long functions such as `play` and the cycle between `song` and
   `views` need more than moves. See [slice 6](#slice-6-cycles-and-long-functions).

Four source files remain above 400 lines after slice 5. `inspector/instrument.rs`
and `playback/worker/transport.rs` each hold one long function that belongs to
slice 6. The `envelope` and `mseg` editors are coherent.

### Slice 6: cycles and long functions

This slice changes the shape of the code and keeps its behavior. Approved
2026-12-23 after reviews of the plan by three independent readers. The patch
version rises once for the slice.

All five parts are implemented and approved by the maintainer.

1. **Cycles.** Production code in `document` and `scripting` stops using `song`,
   and `song` stops using `views`. The follower types and Note Script drafts
   move to `song`, and `Song` applies edits and Mod Matrix routes. Tests may
   still use `Song`.
2. **`play`.** Tests of the unchanged function come first in their own commit.
   Then its state is split into replacement, live edits and clock, and
   reconciliation after a plan swap is tested branch by branch.
3. **Instrument settings.** `Settings::new` is split into five groups. One loop
   still follows all 34 controls and then the key range, and returns the first
   error without skipping any control.
4. **Live edits.** Tests of edit order and refusals come first in their own commit.
   Then `collect_node_edits` and `classify` are split. Arrangement scope, the
   master bus and the final comparison of the whole document keep their rules.
5. **Views.** `arrangement/view`, `paint_roll` and `files/menu` become named parts
   with the same order and keys.

These rules bind the split of `play`:

- The order of the loop and the call from `worker.rs` stay the same.
- Candidates, seeks and pending edits are picked up with `try_lock`. The two
  existing blocking locks, for retries and acknowledgements, stay. No lock or
  allocation per block is added.
- The compiler's shutdown guard stays inside `thread::scope`. Displaced candidates
  are dropped outside the lock, and a queue error ends only the compiler thread.
- The device finishes before `Finished` is reported and is released before
  `playback.stop()`. An error from `stop()` is returned only when playback neither
  failed nor was stopped.

Parts 2 and 4 use the core gate and an independent review before each commit. The
maintainer listens to playback on a real device before the merge, because tests
without a device do not cover hardware timing.

`patch::build`, the playback `receive` and `patch/canvas/view::element` waited for
the sample editors and follow as their own slice. Tests of `receive` come first in
their own commit. Production functions under 200 lines stay whole.

## Stage 2: V2 crates

Take one crate at a time, each with its own short plan.

1. `synth_native_render`: group the `owned_patch*` files and split `pattern_loop.rs`.
2. `synth_core_v2` and `synth_native_files`: mainly test moves.
3. `synth_project_v2`: test moves, then the largest authoring files. Serialized
   formats stay unchanged.
4. `synth_script_v2`: test moves, then `compile.rs`.
5. `synth_engine_v2`: test moves only. Splitting `node.rs` and `kernels.rs` needs
   a separate decision with performance measurements before and after.

### `synth_native_render`

Module paths and public names stay the same. The version starts at 0.1.0 and
its patch number rises for each slice.

1. **Layout.** Move the `owned_patch_*` files to `owned_patch/` and its jobs to
   `owned_patch/jobs/`, drop the `#[path]` attributes between them and give the
   unit tests their own files. The test crates that compile this source declare
   it through its directory, so both builds find the same files.
2. **Playback and jobs.** Split pattern loop, arrangement, recording,
   observation, audition and job files by responsibility.
3. **Compiler.** Split limits, faults, routes, sockets, lowering, automation,
   effects, grids, modulation and storage.
4. **Service, visualization and tests.** Split the request, report and view
   files and the largest integration tests.

All four slices are implemented and verified by the maintainer.

The remaining source files above 500 lines hold long functions that need more
than moves: `lower_graph_ir`, the project graph's `prepare`, `collect_events`,
`execute_on_owner` and the effect and node `kind` mappings. They are left for a
separate decision.

### `synth_core_v2` and `synth_native_files`

Module paths and public names stay the same. Both crates go from 0.1.0 to 0.1.1
and join the placement check.

1. **`synth_core_v2`.** Move the unit tests out of `lib.rs` and split them by unit
   family.
2. **`synth_native_files`.** Split the tests by topic. Split the recovery store,
   the file service and the archive adapter by responsibility.

Both slices are implemented and approved for merge by the maintainer.

### `synth_project_v2`

Module paths and public names stay the same, and so do serialized formats. The
version starts at 0.1.0 and its patch number rises for each slice. The backing
quotes stay together in `snapshot_storage/`.

1. **Layout.** Move modules that are declared with `#[path]` to their natural
   place, such as `note_transforms/`, and give the unit tests their own files.
2. **Authoring.** Split operations, jobs, compilation, revisions, factories and
   recording by responsibility.
3. **Domain types.** Split choices, note transforms, documents, sampling, assets,
   native definitions and occurrences.
4. **Tests.** Split the largest unit and integration test files by topic.
   `tests/document.rs` and `tests/operations.rs` become directories with the same
   test target names.

Support files that other crates include by path stay in place. Splitting the long
functions `apply_operation`, `preview_loop_commit` and `run_transforms` needs a
separate decision.

### `synth_script_v2`

Module paths, public names and the YAMS language stay the same. The version
starts at 0.1.0 and its patch number rises for each slice.

1. **Layout.** Give the unit tests their own files and move the compiler, parser
   and lexer companions below their modules.
2. **Compiler.** Split `compile.rs` and its tests by responsibility.
3. **Front end and verifier.** Split the parser, verifier, formatter and
   completion, and the largest remaining test files.

The virtual machine in `eval.rs` and `bytecode.rs` stays in place. The engine's
real-time purity test scans those files, and moving hot code between modules
needs performance measurements first. Splitting the long functions
`lower_to_reg_into` and `verify_reg_code` needs a separate decision. The frozen
`original.rs` comparisons stay whole.

### `synth_engine_v2`

Only tests move, so production code, module paths and public names stay the same.
The version starts at 0.1.0 and its patch number rises for each slice.

1. **Layout.** Give the unit tests their own files at their natural places. The
   source scans recognize `*_tests` directories as test code.
2. **Unit tests.** Split the largest unit test files by topic.
3. **Integration tests.** Split the largest integration test files by topic. They
   become directories with the same test target names.

`crate_boundary.rs` stays whole because CI and other checks name it. Single tests
longer than a thousand lines also stay whole. Splitting production files such as
`node.rs` and `kernels.rs` still needs the separate decision above.

V1 crates, `synth_v1_import`, the engine's frozen `*_original.rs` comparisons and
historical reviews stay as they are.
