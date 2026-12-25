# Studio UI tooling

Pilot verified locally on 2026-12-16 against the Studio checkout based on
`eda39f9e` with the changes described below. The first target is oscillator
42 in Connection Lab. [MCP planning](../mcp/README.md) owns service
decisions. [Core V2](../v2/README.md) owns project and engine contracts.

## Repository ownership

The pert-ui team independently prioritizes, designs, implements, tests,
reviews and releases framework changes. Shared IDs coordinate requests and verification.
When working from Pertylizer on this plan, the only permitted edit in the
pert-ui repository is an update to its `plans/ui-tooling/README.md` plan.
Leave its code, tests, other documents and local wishlist to pert-ui.
Studio owns application changes, dependency adoption and verification here.

## Existing building blocks

- [Studio tests and capture](../../crates/pertylizer-studio/src/app.rs) already mount
  real views, select parts, inspect state and drive input. The current capture
  path renders the primary window at 1280 × 820 with the CPU renderer.
- [Module tests](../../crates/pertylizer-studio/src/views/module/tests.rs) and
  [parameter round trips](../../crates/pertylizer-studio/src/mcp/tests/parameter_round_trip.rs)
  supply fixtures for comparing multiple views with native values.
- The [integration inventory](../../crates/pertylizer-studio/pert-ui-integration.md)
  owns the exact library pin, local exceptions and pending adoption checks.
  Use the public facade first. A newer sibling checkout is not the build input.

## First vertical test

1. Mount a deterministic fixture at 1280 × 820, zoom 1. Select the oscillator
   by document, node ID and field path. Resolve its card and tree editor separately.
   Fail on ambiguous matches. Reacquire widget IDs after remount.
2. Settle, then record the selected window, visible bounds, clip, semantic value
   and project revision. Inspect the intended click point before any reveal.
   A successful driver click can scroll a target into view and hide a defect.
3. Edit frequency through the card, settle and compare the tree and canonical
   readback using the declared units. Repeat from the tree. Reject invalid input
   without a project change. Undo and redo the valid edit.
4. Repeat on a fresh fixture through the corresponding application operation.
   Compare the resulting project and diagnostics. Record UI focus separately.
5. Intentionally obstruct the target. The test must detect the obstruction
   before input and identify the affected control. A passing edit alone fails
   this check. Save the evidence described below.

## Work index

Each ID names one deliverable. Framework IDs identify investigations until a
public API gap is demonstrated. A shared ID connects a generic probe to the
Studio workflow that verifies it.

| ID | Deliverable | Owner |
|---|---|---|
| UI-001 | Scoped component inspection | Studio |
| UI-002 | Component and window captures | Studio |
| UI-003 | Shared fixture and selection helpers | Studio |
| UI-004 | Interactive input and target checks | Studio |
| UI-005 | Drag, hover, scroll and cancel probes | pert-ui |
| UI-006 | Clipping, obstruction and input recipient diagnostics | pert-ui |
| UI-007 | Text overflow diagnostics | pert-ui |
| UI-008 | Alignment and spacing checks | pert-ui |
| UI-009 | Scoped snapshot comparison | pert-ui |
| UI-010 | Failure bundle | Studio |
| UI-011 | Parameter descriptor coverage inventory | V2 |
| UI-012 | Mapping between project fields and controls | Studio |
| UI-013 | Generated parameter checks | Studio |
| UI-014 | Component gallery | Studio |
| UI-015 | Reproducible project fixtures | Studio and V2 |
| UI-016 | Visual regression checks | Studio and pert-ui |
| UI-017 | Input replay | Studio and pert-ui |

## Delivery and dependencies

| Stage | IDs and owner | Acceptance |
|---|---|---|
| 1. Inspect | UI-001 and UI-002, Studio | Query a bounded subtree and capture the card and window after layout. Report truncation, missing geometry and flush errors. Start locally. External exposure follows MCP-03a. |
| 2. Interact | UI-003 and UI-004, Studio | Share fixture, selection and input helpers. Exercise keyboard, pointer cancellation and a detached window. Reject stale targets. External input follows MCP-03b. Investigate UI-005 only for gestures the driver cannot express. |
| 3. Diagnose | UI-010, Studio | Produce a failure bundle for the deliberate obstruction. Use UI-006 through UI-009 when a general gap is reproduced. |
| 4. Verify values | UI-011, V2 inventory, then UI-012 and UI-013, Studio | Inventory bounds, exclusions, units, defaults and dynamic declarations. Expand the pilot to numeric, enum and conditional fields. Report missing metadata and skipped cases explicitly. |
| 5. Review design | UI-015 fixtures before UI-014 gallery, then UI-016 and UI-017, Studio | Compare the same state across viewport sizes and replay a failing gesture. Track framework contributions separately under the same IDs. |

## Pilot results

UI-001 through UI-004 and UI-010 are implemented for the local oscillator
fixture. Run the [Studio tests](../../crates/pertylizer-studio/src/app/tests/ui_pilot.rs)
with the following command. Set `STUDIO_UI_EVIDENCE` to an existing directory
to retain the [diagnostic bundle](../../crates/pertylizer-studio/src/app/tests/ui_pilot/evidence.rs)
in a fresh temporary subdirectory. The test prints its path. Otherwise the
successful check cleans up after itself.

```sh
cargo test --locked -p pertylizer-studio --bin pertylizer-studio ui_pilot:: -- --nocapture
```

- UI-001 and UI-002 query up to 512 components of the oscillator card and
  reject truncation. Repeated CPU captures at the same clock agree for the
  card and the window. An ambiguous value lookup fails. Inspection leaves
  the runtime snapshot unchanged.
- UI-003 and UI-004 use the open document, node 42 and `/frequency`. The
  test checks the original click point, actual press delivery and editor
  focus before typing. It rejects foreign, hidden and stale targets, cancels
  a press and text draft in a detached test window and edits after redocking.
  Card and tree agree with native readback, including after undo and redo.
  A direct write in a fresh document yields the same project and history
  position. Both routes surface application diagnostics as errors.
- The pilot exposed stale tree controls after undo. The document and card
  returned to 512.5 Hz while the tree still showed 375 Hz. Rebuilding the
  inner controls with the canvas revision keeps the tree's workspace address
  stable and replaces the old binding.
- UI-010 opens Studio's modal command palette. The guard refuses the edit
  before sending a press. The JSON report records the affected field,
  revision, expected and actual values, scoped geometry and validation.
  The CPU images include the overlay. Each forced PNG write error
  retains the other PNG and the failure reason. A truncated query still produces a report. This guard recognizes
  the known modal. Other overlays require checking actual delivery.

## Framework handoff

The pert-ui example in `201266c` (0.3.179) made no public API or inspection
schema change. On 2026-12-16 all eight checks passed in an isolated
archive of the current pin and with the example copied into the former
pin `3129aeb` (0.3.176). Both runs used
`cargo run --locked -p pert-ui --features png,svg,desktop-cpu --example layout_checks`.
No sibling checkout is needed to run Studio's own tests.

| IDs | Framework result and Studio responsibility |
|---|---|
| UI-005, UI-006 | Test raw delivery before reveal. Geometry alone cannot prove delivery. Cancel held input explicitly. The pilot exercises a subset. |
| UI-007 | The snapshot can miss vertical clipping of wrapped text. The example measures a plain label independently. A general library change is deferred. |
| UI-008, UI-009 | Compare at compatible scales in one coordinate space. Preserve query and runtime identity and reject incomplete results. Studio checks one dial row. General snapshot comparison remains open. |
| UI-016, UI-017 | CPU captures and synthetic replay passed upstream, including custom drawing checks in the same example. Studio comparison and replay coverage are recorded below. |

## Parameter coverage on 2026-12-16

UI-011 uses the [V2 register](../../crates/synth_project_v2/src/authoring/parameter_domains.rs)
and live descriptors in a [Studio consumer test](../../crates/pertylizer-studio/src/views/module/tests/coverage.rs).
Run both the inventory and the UI checks. For an optional per-field JSON file,
set `STUDIO_UI_EVIDENCE` to an existing directory before the first command.

```sh
cargo test --locked -p pertylizer-studio --bin pertylizer-studio tests::coverage:: -- --nocapture
cargo test --locked -p pertylizer-studio --bin pertylizer-studio ui_pilot::parameters::
```

The register contains 558 fields on 73 variants. The following counts overlap.

| Metadata | Inventory |
|---|---|
| Numeric | 445 fields have native bounds, display travel and units. Twelve exclude the lower native endpoint and one excludes the upper. LFO phase excludes 360 degrees. |
| Choices | 86 fields have 318 options. Six numeric fields also offer choices. Display labels may differ from native tokens. |
| References | 32 Mod Matrix endpoints default to explicit null. The sampler map needs a real referent and has no default. The other 557 fields including the nullable endpoints have defaults. |
| Probe exclusions | Ten descriptors have no refusal sweep result. Keep null distinct from the 548 empty refusal lists. No audio behavior is inferred. |
| Dynamic | Three separate root Script declarations cover positive, signed and fixed travel by reserved ID. Hosted declarations are outside this fixture. |

UI-012 and UI-013 use the [mounted oscillator](../../crates/pertylizer-studio/src/app/tests/ui_pilot/parameters.rs).
The tests resolve node 42 in the fixture document, look up each field by path
and acquire separate card and tree targets. A 1280 × 1700 viewport lets
virtualized rows mount together. Keep the 1280 × 820 obstruction test.
The generator edits all 13 numeric fields at one travel endpoint each and
checks the native result and both displays. It walks all 11 options on three
choice fields, including the custom waveform editor. Advanced groups reject
hidden controls until opened. The [module tests](../../crates/pertylizer-studio/src/views/module/tests.rs)
also check the LFO cycle source against tempo sync while preserving both
rate and division.

The inventory records full-workspace pilot scope. Its 542 other native
fields are included in the separate isolated tests below. A missing descriptor, partial
bounds, ambiguous mounted control or wrong native token fails the checks.
The [MCP-01 workflow](../mcp/oscillator.md) keeps application tests local.
Stop expansion if a wrong control can pass, an edit bypasses Application
Core or a report conflates missing geometry with a hidden target.

## Isolated parameter checks

The [Studio field tests](../../crates/pertylizer-studio/src/views/module/tests/sweep.rs)
exercise the module panel and outline row controls with a synthetic V2
document. Each of the 73 native variants mounts once. The test compares
the set of (variant, field path) pairs against the register. On 2026-12-16
all 558 rows and 557 card controls accepted an edit. The Mod Matrix card
replaces its grid with a route list, leaving grid size in the outline.
A source in every slot exposes all 16 routes. A second allocated sample
map gives the sampler a valid alternate reference.

Every accepted edit must change the intended value, match the expected
native token at its declared precision, update semantic values on the
available surfaces, leave sibling parameter descriptors unchanged and
advance history by one position. Undo, redo and a final undo must restore
the corresponding complete document and presentations. The test uses
Application Core history and explicit node refresh. The oscillator pilot
separately checks shortcut delivery and view rebuilding. The isolated test
does not establish hit testing in the full workspace.

Depth and Offset are edited by reserved field address in the root Script
fixture. The fixed declaration must reject the change on each surface with
feedback and an unchanged revision. The [report](../../crates/pertylizer-studio/README.md#parameter-coverage)
uses the interaction results for pass counts. Missing checks, duplicate
addresses and skipped fields after a failure prevent a clean run. The same
command exercises advanced groups, tables, envelope and MSEG handles,
faders, waveform buttons, route visibility and Script declaration reorder.
The results describe a change per editable control, without claiming
every value, combination or hosted Script declaration.

## Project fixtures and gallery

UI-015 and UI-014 were exercised on 2026-12-16. The
[Studio fixture builder](../../crates/pertylizer-studio/src/views/module/tests/gallery.rs)
reuses V2 test data. Each rebuild has a distinct open instance. Tests compare
the documents, addressed nodes and parameter descriptors. The 73 native
variants include the one-zone sampler and a routed modulation matrix.
A separate YAMS fixture contributes two dynamic fields. The 560 rows in the
gallery differ from the inventory's 558 plus three because the inventory
also tests a fixed Script declaration.

The [offline gallery](../../crates/pertylizer-studio/README.md#component-gallery)
exports 74 isolated cards in two themes and twelve Connection Lab window
captures. The same project is mounted afresh at 1280 × 820, 900 × 600 and
640 × 480 with zoom 1 and 1.25 in each theme. The gallery uses the CPU
renderer and bundled fonts. It does not claim that socket indicators show
actual connections or that every available parameter is currently visible.

The regular Studio suite compares fresh CPU captures for four representative
cards and a small workspace. The full gallery is an explicit export. These
checks establish repeatability on the tested host. UI-016 adds a local
[visual check](../../crates/pertylizer-studio/README.md#visual-regression-check)
with 20 reviewed reference images covering those four cards and the full
window matrix. On 2026-12-16 a fresh export matched all 20. The scroll
control checks editor content clipping at 640 × 480 and its absence at
1280 × 820, both at 100% in dark mode. The enclosing scroll area must
remain unclipped in both cases. The comparator rejects even a one-unit
change to one channel and reports size changes before pixel differences.

These comparisons detect changes relative to the references. They do
not certify usability or cover every card. The 12 window references now include
the Studio compact layout and the updated pert-ui tabs and tool panels.

## Local Studio review

The [review command](../../crates/pertylizer-studio/README.md#ui-review)
combines the Studio pilot, inventory, gallery, comparisons and failure
evidence in an offline page. UI-017 uses fixed, primary-window sequences.
It replays hover, wheel motion on and off the canvas, cancellation and a
committed drag in two fresh fixtures. Leaving the window during a drag
and attempting a blocked edit stop at the same step on both runs. The
next edit must succeed. A detached target is outside this replay scope.
No user sessions are recorded or exposed over MCP.

The Studio layout checks use the pinned inspection API. In the first
oscillator row, four peer cells must have equal dimensions, align at the
top and meet edge to edge within half a local pixel. Missing geometry,
incompatible scales, unexpected peer overlaps and incomplete inspection
fail the check. The matrix covers 12 settled views. All views require
at least 64 logical pixels of visible canvas height. At 640 × 480 and
125% zoom the default layout shows 68, up from three. The check rejects
clipping of BPM, overflow when present, the patch commands, keyboard
actions, keys and Clear. A separate resize test clicks overflow, checks
the revealed controls, toggles Hold and Pin, compares restored geometry
and requests keyboard detachment. It does not open a native window.
The matrix also compares the vertical centers of the title and footer
labels to adjacent controls. Reported shortening is advisory.
The checks distinguish clipping of the status label from intentional
ellipsis. Wrapped text and alternate menu access still need separate
review. Framework development stays with pert-ui.

The Studio keyboard exposes the white keys in left-to-right MIDI order
through `white_keys_midi`. Audition tests locate A4 in that list, press
the lower part of the corresponding key and check that the session holds
MIDI note 69. Keep the note check independent of the layout observation.

## Evidence and handoff

For a failed check retain the fixture, exact revisions, viewport, zoom, renderer,
action sequence, expected and actual state, scoped query, validation findings
and PNGs where available. Report capture failures. Exclude unrelated project
content and private text. Compare geometry before pixels. Pin fonts and renderer
for image baselines and review intended visual changes explicitly. Check native
focus and redocking separately from headless rendering.

Use 1280 × 820, 900 × 600 and 640 × 480 at zoom 1 and 1.25 for the first
resize pass. Include intentional clipping in a scroll view as a negative control.
Treat spacing and alignment as Studio rules. Never fail every overlap by default.

For framework work use the matching ID in pert-ui's `plans/ui-tooling/README.md`.
Describe the reproduction and expected result in the plan. Once pert-ui
delivers a change, record its commit here, update both pins and the lockfile
together in a separately approved integration, then rerun the original Studio
case. Mark verified only with a passing result, date and revision. Otherwise
record the failing case and reopen it. Each repository stays independently testable.
