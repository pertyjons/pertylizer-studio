# Studio and pert-ui

Studio uses the facade, extras, the Linux-only `pert-ui-mcp` and test-only Noto Sans from the
checkout in `../pert-ui`, because both are in development (the user's decision, 2027-01-02). See
[Cargo.toml](../../Cargo.toml). Nothing is pinned: a change there reaches Studio at the next build,
and CI builds against what is pushed to pert-ui's `main`. "Pinned" below means the version that was
used when the text was written.

The Linux [read-only MCP host](../../crates/studio/README.md#read-a-v2-archive-over-mcp-on-linux)
uses rustix for pipe handling and starts without mounting pert-ui.

## Upgrade from b067e18a to 56c28d4d (0.4.9) · 2027-01-02

| pert-ui addition | Use in Studio |
|---|---|
| `Icon::Maximize`, `Icon::Restore` | Mapped to `fullscreen` and `fullscreen_exit` in Pertylizer Font. Check `every_role_uses_a_pertylizer_glyph`. |
| `ui_check` reports controls that are cut off | The patch and grid canvases say that they scroll, so cards outside the view are no fault. Check `playback_and_layout_are_reported`. `studio_layout_check` remains until its removal is decided. |
| Controls keep the focus while a proposal is pending | Works without changes. See the [feedback](../ui-tooling/pert-ui-mcp-feedback.md#a-dial-loses-the-focus-after-one-arrow-key). |
| Refresh, hidden files, typed paths and typing to find a row in `FileDialog` | Work without changes, apart from `~`, which needs `set_home`. |

`ToolWindow::maximizable` is on for Script, Piano Roll in Arrangement, Automation, Scope, Spectrum and
Console. Next, each on a branch of its own: a command that hides every panel around an editor, and a
Module Editor panel that shows the graph of the selected card large.

Not used yet: `find_by_typing` on Studio's own lists, and `show_effective` on dials, which needs the
moved values from the engine. `Runtime::paint_attributed` and `PaintPart`
serve 3D hosts.

## Upgrade from 1dab19b2 to b067e18a · 2026-12-29

| pert-ui addition | Use in Studio |
|---|---|
| `InspectValue::decimal` and `From<f32>` | Replace Studio's own conversion. Also used for the positions and sizes that the timeline, the Tracker and the curve editor report, which had every digit. |
| `testing::TestError` is `Send` and `Sync` | Tests pass it on with `?` and no longer turn it into text. |

Two reviews found more to use from the versions before it:

| pert-ui addition | Use in Studio |
|---|---|
| `Component::set_number` (0.3.229) | The numbers on module cards and in the tree take one from a tool in one step, in the unit they show and beyond the travel too. Check `a_number_is_set_in_one_step`. |
| `Runtime::blocking_dialog`, `find_inspected` (0.3.229) | The UI pilot asks for any dialog in the way instead of the command palette, and finds a component once. |
| Names and `expanded` for `Tooltip` (0.3.230) | The tooltip test reads those instead of pert-ui's inner parts. |

## Upgrade from ed577aaa to 1dab19b2 · 2026-12-29

| pert-ui addition | Use in Studio |
|---|---|
| Gestures leave out digits they cannot tell apart | Knobs, faders and number fields get this without changes, so the same gesture sets a slightly other value than before. [`ProgressiveKnob`](../../crates/studio/src/components/progressive.rs) does the same with `ParameterSpec::offset` and `value_at` over its own scale. Check `keys_reach_the_values_of_the_standard_knob` and `a_drag_reaches_the_values_of_the_standard_knob`. |
| A drag that never changed the value is cancelled | Studio's handlers already end the preview then. The progressive dial cancels too. Check `a_drag_against_the_end_is_cancelled`. |
| `ParameterSpec::with_decimals` | Not used. It would round typed numbers, and Studio keeps those exactly. |
| `hidden` instead of `not_in_view` for `set_value`, and names for `Tooltip` | The lab client needs no change. |

## Upgrade from 94853fb3 to ed577aaa · 2026-12-29

Most of this answers Studio's [feedback on pert-ui-mcp](../ui-tooling/pert-ui-mcp-feedback.md).

| pert-ui addition | Use in Studio |
|---|---|
| `ToolHost::attach` without a root | The client has one session from start to end. `Window::follow` is gone, and so is the round trip before each call. Check `the_tools_follow_an_opened_project`. |
| `ApplicationTool::with_work` | [`studio_measure`](../../crates/studio/src/mcp/ui/measure.rs) takes the audio on the UI thread and measures it on the thread of the call. `Taken` is gone. Check `rendered_audio_is_measured_and_saved`. |
| `ToolFailure` | Studio's tools and files tell why they refuse in `reason`. Check `bad_requests_are_refused_with_a_reason` and `a_captured_window_is_a_private_image`. |
| `ToolHost::INSTRUCTIONS`, `MAX_WAIT`, `ToolSession::is_closed` | Replace Studio's own text, number and flag. |
| `Component::set_number` | pert-ui's sliders, knobs and number fields take an exact number without changes here. [`ProgressiveKnob`](../../crates/studio/src/components/progressive.rs) implements it. Check `an_exact_number_is_set_or_refused_whole`. |
| Short decimals in inspection | Studio's own numbers are converted the same way. |
| Items by name, and `key` instead of `path` | The [lab client](../../scripts/ui/studio_lab.py) finds tool windows by name, and needs no function for keys. |
| Text for a focused number | Works without changes. Check `a_number_is_typed_over_and_escape_keeps_it`. |

## Upgrade from 68b0c497 to 94853fb3 · 2026-12-29

| pert-ui addition | Use in Studio |
|---|---|
| `Painter::fitted_text` | Shortens the track names in Arrangement. `components::ellipsis` is gone. Check a long track name: it ends in an ellipsis before **M**. |
| `Element::with_label` names text fields, selects and plots | Replaces `components::panels::named` and its hidden `Field`. Check with `ui_inspect` that the fields in Samples, Analyze **Render** and the grid cards have names. |
| Names of plots | An unlabeled `Plot` no longer calls itself "Interactive plot". The four plots in Samples and Analyze have labels. |
| `Plot::fit_gutters`, `Plot::readout` | The waveform and its overview fill their areas without clipped gutters. |
| `FileDialogRequest::replace_existing` | WAV export refuses a taken name in the dialog. The check before writing stays, since another program can create the file in between. |
| Hidden content takes no room | Module cards are 8 pixels lower while their status is empty. Console keeps its `Column`. |
| Controls shorten one-line captions | At 900 pixels and 125 %, the instrument selector shows "Oscillator and Fil…". It used to paint outside its own box. |
| `ParameterSnapshot::preview_or_base`, `KeyTransition::is_down` | Used where Studio had its own expressions. |

## pert-ui-mcp in the lab window · 2026-12-29

`--mcp-ui` serves pert-ui's tools beside four of Studio's own. What Studio still adds to them:

| Addition | Until pert-ui can |
|---|---|
| [`listed`](../../crates/studio/src/mcp/ui/server.rs) adds to the description of `ui_capture` that the answer has a path | — |
| [`studio_layout_check`](../../crates/studio/src/mcp/ui/layout.rs) | report cut off controls and shortened texts in `ui_check` |

## Console severity icons · 2026-12-26

At b067e18a, `SelectableText` flattens rich content, including inline icons.
[Console](../../crates/studio/src/console/gutter.rs) paints the three theme
icons beside one selectable text block. It uses the same focus inset and
wrap width to locate the first line of each entry. Check after toolkit
updates by narrowing Console until messages wrap, then selecting and copying
across entries. Each marker should stay at the start of its message and the
clipboard should contain only the selected text.

## Upgrade from 3620eddb to 68b0c497 · 2026-12-25

| pert-ui addition | Use in Studio |
|---|---|
| `ToolGroup::shrink_to` | [`Tools::subject`](../../crates/studio/src/components/toolbar.rs) holds the name of the selected object. It takes at least 170 pixels, so ordinary names keep the next buttons still, and a longer name takes free space. Check `a_long_name_takes_free_space_and_shortens_before_a_group_leaves`. |
| `Runtime::press_target` | `ui_input` refused a covered target and named the receiver of a press. pert-ui-mcp does both now. |
| `ComponentInspection::help_owner` | The help tests no longer look for a child called `help`. They still accept a `Tooltip` around a whole row, which `help_owner` leaves out. |
| `ToolWindowLayout::option_icons` | Every row in the panel menus has an icon: Move, the edges, Overlay, Dock, Float and Open in window. |
| `Label::reserve_line` | The status below the Project parameters tree no longer changes the tree's height. Transform keeps its hint in the message row, because the hint is useful there. |
| `DocumentCompletion::icon` | [Script suggestions](../../crates/studio/src/icons/script.rs) show whether a name is a keyword, function, input, parameter or another kind. Check `each_kind_of_script_name_has_its_own_glyph`. |
| Typing on a focused number | Works without changes. Check `typing_replaces_a_focused_number_and_escape_keeps_it`. |
| Help measured at the stretched width | Applies to the inspectors without changes. |

`Property::leading_icon`, `Toast::leading_icon`, `Palette::from_base` and
`Theme` have no use yet. Embedding in another renderer and external textures do not concern Studio.

## Upgrade from 1aa24762 to 3620eddb · 2026-12-24

| pert-ui addition | Use in Studio |
|---|---|
| `PickItem::icon` | Add module shows the same icon as the context menu and the card. |
| `InlineReadout::leading_icon` | [`toolbar::readout`](../../crates/studio/src/components/toolbar.rs) draws tempo, meter, position and the steppers. The separate icon label is gone. The help text is also the accessible name. |
| `Runtime::set_command_icon` | [Commands](../../crates/studio/src/app/shell/commands.rs) for undo, redo, search and the views have icons in the palette, menus and buttons. |
| `NavigationHistory::visit_with_icon` | History shows the icon of each visited view. |
| `InlineToggle::icon`, `glyph` | Switches in the toolbars, and M and S in Mixer, stay lit while they are on. |

Each editor builds its toolbar with [`Tools`](../../crates/studio/src/components/toolbar.rs) and its
message line with [`status::line`](../../crates/studio/src/components/status.rs). A control without
built-in help goes through `toolbar::explained`. The test
`every_control_explains_itself` opens each view and each of its panels, and fails
for a visible control without help. `every_inspector_page_explains_its_controls`
does the same for each inspector page of a module, instrument, pattern, note,
clip and track.
`view_sheet` writes pictures of all views in both themes to `STUDIO_VIEWS`.

A VirtualList keeps its first source when it is described again under the same
key. Samples now updates one `ListSource` signal per list, which
`an_imported_sample_is_listed_with_its_map` checks.

The [window size](../../crates/studio/CLAUDE.md#window-size) that Studio is designed for
has its own rule. The layout checks and references then covered 900 × 600, 1280 × 820 and 1920 × 1080 at 100% and 125% zoom.

## Upgrade from 8e03fd1c to 1aa24762 · 2026-12-22

The native App uses pert-ui's system font discovery. Headless `--capture`
uses the same source explicitly. Tests use a fixed Noto source so that
machine-specific text metrics do not change the visual references.
Both the test runtime and the font picker fixture use the same local
[Noto Sans Mono 2.015](../../crates/studio/tests/fonts/README.md). The pinned pert-ui-noto
still provides Mono 2.014.

[Studio icons](../../crates/studio/src/icons.rs) registers [Pertylizer Font](../../crates/studio/assets/pertylizer-font/README.md)
once with the runtime's commands. The runtime receives all 56 semantic
roles together. A shared mapping supplies module cards, browser rows,
grid and patch menus, editor tabs and transport actions. QuickPick rows
only accept text, so the searchable Add module list keeps plain labels.
InlineReadout uses plain captions. Studio pairs the readout with an icon
label and a tooltip.
`every_role_uses_a_pertylizer_glyph` checks font registration and role coverage.

The global ToolWindowLayout owns the bottom stripe and its selection.
Console and Note history use icon actions with tooltips. The status bar
below the stripe shares zoom settings with Settings → Appearance. Check
`appearance_status_controls_update_runtime_zoom`.

The pinned pert-ui resolves system defaults but cannot enumerate installed
families for a picker (see the pert-ui wishlist).
[Font selection](../../crates/studio/src/app/shell/preferences/fonts.rs) uses fontdb on first search
or when restoring a saved family. A QuickPick for each role sits inside a
Dialog. TextSpan shows a sample in the chosen family.
Registration is cached by face. The runtime keeps registered faces until
shutdown and reports a budget error in the picker if registration fails.
The picker accepts a fixed-pitch flag or the word Mono, since the variable
Noto Sans Mono fixture lacks that flag. Check
`appearance_fonts_apply_at_once_and_restore` and the
`appearance_file_` tests with fixed fonts and temporary configuration.

The Play inspector now uses `RangeSlider::on_change`. Exact entry and undo
update its signal without submitting edits. A changed key step or band
release produces one revision. A refused proposal restores the held pair.
The compact layout still uses EditorSpace to maintain scrollable content.
With a plain RegionLayout, the color row fits when the clear action is an
icon. The full label still overflows. Keep the existing layout and label.

## Upgrade from 1e645441 to 8e03fd1c · 2026-12-21

The 34 commits include gallery examples, typography, icon packaging, renderer
changes and widget fixes. At that revision the runtime supplied Noto Sans and Noto Sans
Mono through pert-ui-noto. Studio registered Material Icons Outlined once with
the runtime's [commands](../../crates/studio/src/app/shell/commands.rs). Replacement documents and grid
editors reuse that handle. Keep all three direct dependencies at one revision.

| Studio workflow | Check and outcome |
|---|---|
| Patterns and Arrangement | `browser_emphasis_keeps_long_names_and_usage_in_place` switches rows at 100% and 125%. Selected labels use bold Noto. Names truncate inside unchanged row and usage bounds. |
| Compact tool stripe | `scrolled_instruments_button_stays_under_pointer_until_release` opens and closes Instruments at 900 × 600 and 125%. The visible button stays in place through pointer press. Keep keyboard coverage in `narrow_browser_keeps_names_and_keyboard_activation`. |
| Module browser | `on_row_press` handles repeated selection. The selection callback handles new selections, including keyboard movement. Enter activates the current module. See the [navigation check](#module-navigation--2026-12-18). |
| Inspector numbers | InlineDecimal and InlineInteger use `on_range_request` with native validation. The temporary replacement includes the full current range. After the response the binding restores the base range extended only for the actual value. `inspector_cutoff_accepts_native_values_outside_dial_travel` checks cancellation, 10 Hz, rejection of −1, 50 kHz, the card and undo. Retain the card's exact editor for its compact formatting and custom stepper. |
| Nested panels | Removing ScrollArea and EditorSpace still produces `EscapesParent` for `clear-color` in `resized_workspace`. Keep both until the compact color row fits without them. |
| Script editor | Keep the existing document completion provider. Check Backspace, selection beyond eight candidates, draft isolation and Apply with `script_editor::`. |

The new read-only monitors, fixed document marks, mounted row counts, file
browser sizing and grid opacity are available for matching workflows. Keep
the host's musical editing rules. The four-channel gallery Tracker illustrates
read-only range selection. Test editing and playback separately in the
[Tracker plan](tracker-plan.md). The 160 CPU gallery images matched the same export at 53218024 byte for byte.
The 12 older window references now include the Console button introduced in
4f84bd69. The CPU checks do not qualify GPU performance
or physical input devices.

## Note Grid controls

Menus, InlineText, InlineToggle and TextArea handle presets, exact entry,
scale membership and source edits. A Fader controls a single parameter.
Step LFO stores an ordered vector, and one drag can cross several steps.
Studio uses the [shared plot frame](../../crates/studio/src/views/module/editor/graph.rs) and
Painter for [the step bank](../../crates/studio/src/views/module/editor/grid/steps.rs).
The component owns hit testing and a local preview. The module commit
path submits the whole vector once on release. Check cancellation, revision
count and exact text entry with `drawing_steps_is_one_edit`.

## UI tooling handoff

The [pilot](../../plans/ui-tooling/README.md) uses scoped queries, exposed
parts, driver input and CPU capture. Keep UI handles local. Resolve project
fields independently of presentation and keep MCP transport in the application.

## Script completion · 2026-12-21

At `1e645441`, Studio enables the `document` feature of pert-ui-extras.
[Script completion](../../crates/studio/src/views/module/script_editor/completion.rs) uses
`Document::edit` with line numbers, caret highlighting and a synchronous
YAMS provider. Studio selects the dialect and offers the graph's bindable
members. The editor owns keyboard navigation, replacement and undo. A
selection observer updates the active argument hint. The popup shows at
most eight rows and retains up to 255 suggestions.

Check `script_editor::` for member filtering, Backspace at a dot, scrolling
to the last candidate, function calls, Apply and Revert. A source rejected
by `TextDocument` stays in `TextArea`. Check unchanged line endings in
`applying_unchanged_plain_text_preserves_crlf`.

## Integration review for e37640b9 · 2026-12-20

The [editor handover](https://github.com/pertyjons/pert-ui/blob/e37640b9/plans/studio-editor-handover.md)
and [settings inventory](https://github.com/pertyjons/pert-ui/blob/e37640b9/plans/settings-panel.md)
distinguish shipped controls from gallery experiments. The crate version
stayed at 0.3.183 across this update.

| Request | Studio use and verification |
|---|---|
| Live drag values | `DragTooltip` follows a note, velocity or clip proposal. The window places it independently of the grid clip. Check movement, dismissal and unchanged revision in `live_readout_moves_with_drag_and_disappears_on_escape`. Envelope and MSEG use a fixed top-left anchor for the same tooltip during capture. Check changing values and cancellation in `curve_drag_updates_a_fixed_tooltip_until_escape`. |
| Reference marks and working range | Standard continuous dials recompute the preferred arc and reset tick when exact input widens the scale. An interval whose normalized endpoints coincide has only a tick. Check the strokes with `extended_dial_adds_a_reset_tick_and_only_a_resolvable_arc`. Test 10 Hz, negative input and 50 kHz with `dragging_a_dial_commits_and_escape_abandons_a_draft`. The arc does not change validation or drag limits. |
| Atomic intervals and shared formatting | The Play page uses `RangeSlider` and `NumberFormat::display_text` for MIDI key limits. [Key range binding](../../crates/studio/src/app/inspector/key_range.rs) submits one validated KeyRange through `on_change`. Exact edits and undo refresh the pair. Check `key_range_follows_exact_edits_and_moves_as_one_history_step`. |
| Effective values, badges and gauges | Standard continuous knobs can show a distinct effective position. Studio has no live modulation or meter feed for it, faders or Gauge. A rendered peak cannot supply a latest reading. Badged reserves a passive margin. Keep the clickable cable link and the simultaneous LFO, envelope and matrix marks in NumberCell. |
| Data sources and sorting | The existing trees and virtual lists use stable keys and project order. Evaluate shared DataSource views and TableSort when the pattern browser or Note List has multiple sort orders. See the later module navigation update for repeated presses. |
| Wheel and editing probes | The wheel experiment needs physical wheel and touchpad trials. Keep default input policy. The gallery's diagonal resize handles, snap guides and edge scrolling do not define Studio gestures. Interval resizing uses horizontal edges. |

The global layout reserves 140 logical pixels for the editor. With a plain
RegionLayout around Tabs in place of ScrollArea and EditorSpace, the tree
clicks in `resized_workspace` passed but validation reported `EscapesParent`
on `clear-color`. Keep the scrollable minimum. Check both browsers and
bottom tools with `resized_workspace` and `compact_actions_and_resize`,
including restoration to 1280 × 820 at 125% zoom.

## Integration review for 0.3.183 · 2026-12-18

The update from `201266c` to `8687861` covers eight upstream commits.
The Keyboard and Note history buttons used `InlineToggle::controlled` inside
`Dynamic` over `ToolWindowController::expanded_binding`. The workspace owns
visibility through restore, reset, header actions and toolbar clicks.
`replacement_switches_commands_only_after_the_original_closes` checks the
indicator before the first click and after reset. The keyboard's change
handler still releases notes when the keyboard closes or changes mode.

Patch titles use `DragTracker` in window coordinates. The anchor stays in
patch coordinates so zoom does not change the drag threshold. Test a click,
slight pointer motion, a drag over another card and reopening with
`dragged_modules_are_saved_undone_and_reopened_in_place`. Use `pan_and_zoom`
for the scaled distance and `interrupted_drag` for cancellation. Canvas and
curve hit tests use Point distances. Arrangement cells and Piano Roll notes
use Rect insets. Keep immediate handle response for fine curve edits.
The freely positioned cards have no snapping, resizing or automatic edge
scrolling. Their cables are routed between sockets and selected through
Routing, with no direct line picking or rectangular selection gesture.

Use Driver pointer actions, clicks and drags for settled tests. Use
`begin_drag` for assertions during a captured gesture. Preserve raw events
for profiling before layout, outside-window releases, replay and races
against queued edits. The upstream example applications now live under
`examples/` as individual packages. Studio does not launch them or cache
font measurements across layout passes.

## Interval editing · 2026-12-18

The upstream interval-editor example at `8687861` demonstrates a host-owned
grid. Its intervals own their notes. Studio keeps PatternId and PlacementId
separate because placements can share a source. The public facade supplies
AxisMapping and pointer capture. The Studio component in
[src/components/interval.rs](../../crates/studio/src/components/interval.rs) shares a ruler,
bounded viewport, hit testing, resize zones and navigation between the
timeline and both piano rolls. The continuous timeline uses bars and the roll uses sixteenths
as axis units. SongTick and ClipTick conversions stay in their respective editors.
Roll owns note selection, snapping and revision-checked edits. The timeline
uses ClickCounter and the arrangement position signal. Each grid has a
[full-range overview](../../crates/studio/src/components/interval/overview.rs) with a separate
AxisMapping for the viewport frame, selections and playback cursor.
The browsers use ActivationState for a single selectable row with a
left-aligned name and optional right-aligned pattern details. Button cannot
lay out these two labels independently. When space runs out, keep the full
details in Tooltip. The selected name uses `FontWeight::BOLD` at
the normal body size. Check alignment and selection in both
editors with `editor_panels`.
Arrangement adds a small drag handle to the left of each name.
The handle starts a pert-ui drag with a typed `DragPayload` and `DragPreview`.
Studio owns the pattern and instrument IDs, revision check, hit testing,
occupancy and undo operation. The list reorder callback has no concept of a
bar or track binding. Check linked and independent placements, rejected
overlaps, reassignment, cancellation and intervening edits with `editor_panels`.

The retained drag tooltip displays the current proposal during capture.
Escape dismisses the surface and cancels the gesture. Release and input
reset clear the readout. The interval tests check the grab offset, Escape,
fit and window placement near the right edge.
InlineSelect supplies snap choices. Toggle controls are local to each editor.
The cold worker reports pattern positions through the existing mailbox.
A separate coalescing mailbox delivers automatic clip selection outside the
update phase. The device callback continues to consume stereo frames only.

Run the `interval_grid` tests for zoomed edits, navigation cancellation
and history. The `components::interval` tests check resized and clipped
coordinates. Keep `piano_roll`, `arrange_two` and `arrangement_transport`
for playback, linked copies and project reopen.

## Automation curves · 2026-12-26

pert-ui has no curve editor for points in time. Its
wishlist (`WISHLIST.md` in the pert-ui repository) already tracks shared
curve editing, so there is no new request. The Studio component in
[src/app/curves/editor.rs](../../crates/studio/src/app/curves/editor.rs) composes what Studio has:

- `IntervalGrid` with one row for the ruler, overview, zoom, seek and pan.
- The line, handles and hit distance of the envelope and MSEG graphs, from
  [editor/graph.rs](../../crates/studio/src/views/module/editor/graph.rs).
- `DragTooltip`, pointer capture and Escape as in the timeline.

The local part is the points: snapping, order between neighbours, the renderer's
curve shapes and one revision-checked operation for each gesture. The toolbar and
status line are stock controls through `components::toolbar` and `components::status`.
`InlineInteger` and `InlineDecimal` hold time and value. A `Dynamic` cannot change
the type of a child under the same key, so the empty readouts have their own keys.

Run the `interval_grid::automation` and `curves::` tests. Look at the
`automation` and `automation-pattern` images from the workspace view sheet.

## Before adding a component

1. Run `cargo tree --locked -p pertylizer-studio --depth 1`. Inspect the matching
   revision's `api/pert-ui/cpu.txt`, `api/pert-ui-extras/default.txt`, public
   re-exports, examples, gallery and interaction tests. A runtime implementation
   detail alone is insufficient. Verify the import against Studio's features.
2. Try a stock component, then composition over the public API. Exercise focus,
   keyboard, pointer cancellation, density, accessibility and detached views.
   Check the source of truth, validation, units and terminal edit delivery.
3. For an unmet need, explain the observable gap and the smallest local
   adapter below. Follow the [Studio instructions](../../crates/studio/CLAUDE.md) for framework
   requests. Revisit exceptions and this inventory when updating the pin.

## Inventory by workflow

The second column lists available candidates. The last column distinguishes
current use from work still to try.

| Need | Public surface | Studio decision |
|---|---|---|
| Shell and chrome | RegionLayout, Toolbar, ToolGroup, MenuBar, MenuItem, InlineReadout, ToolWindowLayout, Tooltip | Compose the transport, menus, tool stripe and separate status bar from these controls. |
| Editors and tools | Tabs, Tab, ToolWindowLayout, ToolWindowController, ToolWindow, StripeGroup | Retain global bottom tools, local panels and whole-editor detachment. Close detached Patch panels through the host even when the owner is hidden. Explicit redock still needs a visible owner. |
| View links | Link, Runtime::reveal, reveal_and_focus, reveal_child, EventContext::defer | Object visits focus the project selector and monitor the activation receipt. The window feedback component follows the diagram editor notification pattern. |
| Visits | NavigationHistory, HistoryNavigator, HistoryButtons, Breadcrumb | Use Back, Forward and the searchable list for editor visits. Evaluate side buttons and breadcrumbs when nested editing lands. |
| Commands | CommandScope, CommandContext, CommandId, KeyChord, MenuItem::command, CommandPalette, CommandReceipt | Edit and editor destinations use runtime commands. File dialogs, global tool toggles and editing a patch still have local actions. |
| Discovery | QuickPick, SearchField, ContentSearch, CollectionFilter, ListFilter | Module creation and connection pickers use QuickPick. Consider search and filters for large browsers. |
| Lists and properties | Tree, TreeSource, TreeController, ListSelection, VirtualList, Table, PropertyGrid | Use Tree for instruments and VirtualList for modules. Use Table for Note List. See the Tracker viewport below. |
| Numeric controls | ParameterSpec, Parameter, RemoteHost, InlineDecimal, InlineInteger, InlineSlider, NumberFormat, Toggle, InlineChoice | Keep revision-checked publication through [binding.rs](../../crates/studio/src/views/module/binding.rs). A remote submission is a proposal. V2 validates the native value. |
| Music controls | pert-ui-extras Knob, ArcOrigin, Fader, FaderOrigin | Standard continuous and stepped dials use Knob. Mixer module inputs and master use Fader with silence and unity markers. Negative inputs invert. Master remains nonnegative. The Mixer workspace remains illustrative. |
| Forms and drafts | TextField, TextArea, DraftEditor, Form, InlineText, Select, Collapsible, Grid | Keep local text undo in focused editors. Evaluate DraftEditor for explicit reload and conflict handling. |
| Canvas and geometry | Painter, Path, Shape, Shadow, ViewTransform, ZoomView, ZoomController, ScrollArea | Keep patch hit testing, socket geometry and typed graph gestures in Studio. The Piano Roll and Arrangement share IntervalGrid and AxisMapping. Studio owns tick snapping, note IDs and edge hit testing because the toolkit has no native note editor. Check move, resize and Escape with `piano_roll`. Arrangement docks Piano Roll below the timeline. Both editors use a local ToolWindowLayout with Patterns and Instruments in separate stripe groups. Check collapse, zoom, source selection and playback with `editor_panels`. Studio shares bar bounds between hit testing and drawing because AxisMapping has no track or clip ownership. Check placement and selection with `arrange_two`. |
| Files and feedback | FileDialog, FileBrowser, AlertDialog, Popover, Banner, ToastHost, ProgressBar | Use FileDialog and the status bar. Consider persistent banners for jobs and error recovery. |
| Live data | LevelMeter, Telemetry, SeriesSource, Mailbox, UiSender, BackgroundTask | Studio uses UI mailboxes. Verify source, rate, capacity and thread ownership before live metering or analysis. No implied audio-thread permission. |
| Layout recovery | Runtime::capture_workspace, restore_workspace, WorkspaceReport, WorkspacePath | Transfer only tool layouts and splits across mounted roots in memory. Report incomplete restoration. Reset from the new root’s defaults. Toolbar indicators observe controller expansion directly. Check the indicator and first click in replacement_switches_commands_only_after_the_original_closes. |
| Verification | testing::Driver, Runtime::inspect, Capture, DebugOverlay | Test visible state, geometry and authoritative values after settling. Test native focus and redock separately. |

## Patch navigation · 2026-12-22

InstrumentViews stacks a fixed Row of Button and Tooltip controls above the
selected canvas. The patch draws its overview in `paint_foreground` and
routes input with `hit_test_foreground` so covered controls stay inactive.
Studio owns the mapping between graph coordinates and the overview.
The patch, arrangement and piano roll share the lower-right bounds.
The graph gesture holds the projection fixed from press to release and
ignores pointer refreshes after layout. Check `patch_overlay_moves_only_the_view_until_arrange_and_undo_restores_the_layout`
and `background_menu_adds_an_effect_at_the_pointer`.

## Patch Editor layout review · 2026-12-17

| Location | Choice and reason |
|---|---|
| Above the patch | RegionLayout keeps the heading with the editor when detached. A three-column Grid reserves both ends for controls and gives the instrument and feedback the flexible middle. The panel button sits above the left stripe. Project context and shortcuts remain in the Tooltip. Breadcrumb would imply clickable destinations. |
| Right end of the heading | Row keeps Add module, Connections and the reset icon in the same QuickPick scope. These actions must stay visible at the tested sizes. Toolbar with collapsible ToolGroups remains appropriate for the global transport where overflow is intentional. |
| Left edge | ToolWindowLayout with Tree and VirtualList shares the theme's control height. Keep the two stripe groups independently accessible. The heading button can release the whole width without narrowing the row labels or changing the split. |
| Center | PatchCanvas owns cable targets, card placement and viewport gestures. Keep the instrument views mounted so switching back preserves the viewport. |
| Right edge | Inspector and Script are separate ToolWindows in one stripe group. Inspector is initially collapsed. Tabs separate edits, routing, metadata and field details. PropertyGrid aligns the same live controls used by the outline. Collapsible exposes technical details on demand. |
| Below the tabs | Keyboard and Note history belong to the shared layout. Their state follows the session across editor changes. |

The Connection Lab layout matrix checks the heading order and whether the
instrument name fits. `compact_actions_and_resize` checks the extra canvas
width and keyboard restoration. `resized_workspace` verifies that the
selected oscillator survives a panel round trip with different bottom tools.

Inspector observes selection from InstrumentViews because a collapsed panel
cannot rely on its own update. A Menu in ToolWindow actions exposes three mutually exclusive modes. Its icon
and Tooltip follow the mode. In automatic mode, delivery requests expansion
through ToolWindowController after selection changes. The expanded binding gates the
content. A pin keeps the instrument and node IDs in the current document.
The selection controller and view use separate signals so the Inspector can
stay pinned during changes to the shared selection. Check
`inspector_follows_pins_and_edits_the_selected_module` for opening from the
canvas, pinning across module selection, editing and undo.

Numeric card and Inspector tooltips bind their help text to the shared
parameter snapshot. The exact value and unit follow a preview or published
edit. Check an external cutoff change with the card tooltip already open
in `a_card_tooltip_is_short_and_the_tree_keeps_the_detail`. It reads the
tooltip's name, which is its text while it shows.

The module Inspector uses Select, InlineDecimal and InlineInteger on the
card's own parameters. NumberFormat translates between display units and
native values. A drag previews through the shared binding and submits once
on release. Check `module_inspector_drags_decimal_and_integer_values` for
a percentage and a voice count. The pinning test above checks alignment
and typed cutoff entry. The card retains NumberValue for
exact entry that can extend the current parameter range.

## Module navigation · 2026-12-18

VirtualList owns focus, selection, scrolling and keyboard navigation. Its
row press arrives after the selection write and before settled notifications.
Handle presses immediately and skip the matching selection notification. ModuleRow owns only the text inset and vertical alignment. Check
`module_list_reveals_the_card_without_moving_it_in_the_project` for both
presses, Inspector visibility and unchanged project revision. The canvas
centers the selected card after layout. The card's cable badge opens
Routing, where Link controls navigate to the other endpoints.

## Instrument settings and saved positions · 2026-12-17

The instrument pages compose stock controls: PropertyGrid, TextField, TextArea,
Select, Toggle, ColorPicker with its popover, InlineInteger and InlineDecimal
with NumberFormat. No custom control was needed.

[Local bindings](../../crates/studio/src/app/inspector/bindings.rs) connect them to the project.
Numbers use a local Parameter so that a drag commits once. Its outcome sink may
not write bindings, so a capacity-one Mailbox makes the edit. Text, switches and
choices save from their control's callback. The document observer brings every
control to the project's values, also after undo. Check
`a_numeric_drag_is_one_history_step` and
`inspector_numbers_keep_units_and_imported_values_outside_their_travel`.

PatchCanvas saves card positions when a drag ends and when a module is added.
Check `dragged_modules_are_saved_undone_and_reopened_in_place`.

## Ownership and exceptions

- The stock tool layout can leave only 64 logical pixels for nested tabs.
  Studio wraps the tabs in a ScrollArea. EditorSpace reports a minimum of
  one tab row and seven control rows, then fills the allocated space. Check
  both browsers at 900 × 600 with 125% zoom.
- `replace_root` preserves focus on invalid candidates. Its transaction
  covers widgets only. Studio retains the staged mount because a native
  close intent can still fail after widget validation. See
  `wishlist_replace_root` and `replacement_switches_commands_only_after_the_original_closes`.

- The [command router](../../crates/studio/src/app/shell/commands.rs) follows the open document. Reopening
  installs a new session and visit history under the existing shortcuts.
  Successful explicit navigation and user tab selections record visits.
  Restoring a visit never appends one. Detached window activation is a host step.
- V2 owns undo and redo. After a successful edit Studio reclaims the oldest
  applied entries above 32 steps or one snapshot budget, keeping at least
  the newest step. Admission allows one extra step and six snapshot budgets
  for two large entries with before and after images and reference lists.
  These are logical storage charges. A refused edit leaves history intact.
  A rollback after a projection failure blocks redo of that operation.
  A successful new edit
  after undo replaces the redo suffix. The history includes external document
  edits. File operations, layout, previews and key presses are separate.
  A new matrix and its first route currently take two transactions. Preserve
  this distinction in tests until V2 supports a single atomic creation and bind.
- The [progressive dial](../../crates/studio/src/components/progressive.rs) retains an extended
  logarithmic scale, an out-of-range indicator and a warning band. Check
  DragControl and DragFace before further custom input work. Waveform, ADSR,
  MSEG, patch canvas and note keyboard compose domain-specific gestures and
  drawing. Keep reusable presentation and input primitives in pert-ui.
- [Workspace checks](workspace-spec.md#verification-and-release-limits) cover
  the integration. For revision updates use the
  [Studio dependency checks](../../docs/workflow/gates.md#gate-selection)
  and recheck open framework findings against the pinned revision.

## Tracker viewport

The 8e03fd1c gallery Tracker uses a read-only Table. A Studio probe with a
frozen time column, cell ranges and 65,536 virtual rows in a 240 × 200
viewport confirmed the 40 logical pixel minimum for a requested 32 pixel
column. Revealing tick 120000 at 120 ticks per row put the 23 pixel row at
y=177. Table exposes nearest-edge reveal without a centered alignment.
pert-ui has since added `RevealAlignment` for centered placement.

Studio retains its focused pattern editor for both presentations. It paints
visible tracker rows, duration trails, playhead and cursor, and handles key
presses and releases for step chords. The index contains note identities and
positions in the current render projection. Ordinary pert-ui controls handle
settings and numeric entry. Check the interval_grid tracker tests for loop
continuity, note identity, cancellation, velocity edits and undo across views.

Tracker uses the pinned ScrollbarMetrics and ScrollbarGeometry for the
vertical lane, thumb, hit testing and drag conversion. The corner map needs
the shared editor's two musical axes and independent playhead. Studio maps
the projected voice index and full pattern time to the viewport rectangle.
The tracker_map_and_scrollbar test clicks and drags the overlay, scrolls
back with the thumb and checks which ticks receive subsequent step input.

Piano Roll uses the same Map switch. The interval grid's existing time
overview handles capture and cancellation for the corner map as well.
The custom overlay projects both musical axes and the visible window from
the same geometry used for note hit testing. Check
`piano_corner_map_navigates_time_and_pitch_without_editing` with All keys
and a pattern longer than one visible window.

## Sample plots

The [waveform](../../crates/studio/src/app/samples/wave/plot.rs) uses
`SplitPane`, `Group`, `Grid` and a two-axis `ScrollArea`. The pinned extras
`Plot` draws a peak band or individual mono samples. With `fit_gutters`
and no readout, its data fills the area. The host owns the time ruler, exclusive frame bounds and simultaneous
selection and loop overlays. Plot dragging pans, and the extras range slider
has its own track, so the host handles edge drags using `ResizeHandle` cursors.
After a UI update, verify that the first and last frames align with the edges,
drag across silence, cross the opposite handle and cancel with Escape.
Studio owns the first-match MIDI key and velocity coordinates in the
[map](../../crates/studio/src/app/samples/chart.rs).
Open Samples, add a test tone, then open Sample Map Editor. Clicking the
map changes the audition fields without editing the document. Applying
a zone redraws its range and marks its root on the keyboard.

The [Drum Pads grid](../../crates/studio/src/app/samples/chart/grid.rs)
shares the map plot and uses standard toolbar selectors. A general Grid or
Plot does not provide bottom-up MIDI banks with per-zone peak thumbnails,
velocity matching and a shared keyboard cursor. Studio owns that geometry
and hit testing. Run `drum_pads_share_the_map_cursor_and_preserve_zone_drafts`
and check the lowest pad in the next bank, an empty key, and a return to
Key Map without losing the audition key.

## Analyze scenes

The pinned controls offer chart series and general painting. Studio maps
native audio VizScene primitives to the pert-ui painter so the scope and
spectrum share the native analysis coordinates and reference data. Play
a key, freeze the signal, pin A and compare another key. Check that the
amplitude and dB labels remain visible and that the zero line crosses the
middle of a signed spectral difference.

## Analyze

At `1aa24762` Studio also enables the `plot` feature of pert-ui-extras.
[Analyze tabs](../../crates/studio/src/app/analyze/detail/tabs.rs) use PlotSeries, PlotAnnotation
and PlotLink for the shared time window and cursor. Studio paints audio-specific
VizScene primitives from perty-render with the facade Painter. The waveform
and spectrogram use PlotMapping for pan and zoom. Studio maps pointer positions
to capture frames for stereo playback, selection and fault markers. Check
`time_tools_select_zoom_pan_and_find_faults_in_capture_coordinates` for gestures
and cursor sharing. The minimap uses the same waveform buckets as the detail
view. PlotLink keeps the visible window and cursor in sync while Studio draws
the selection handles and maps their positions to capture frames. Check
`overview_ruler_and_handles_share_the_inspected_interval` for both tabs.
The feature shares thiserror with document and adds no dependency edge.

## Patch monitor cards

The four audio observers reuse Analyze's immutable VizScene and painter
inside a fixed-size card. Standard Button and InlineToggle controls route
actions to the same analysis worker. No card subscribes to audio itself.
Check `monitor_buttons_drive_the_shared_analyze_frame` for Live, Freeze and
spectrum switching, and `analysis_modules_follow_the_signal_path_and_preserve_audio` for card
reconstruction after adding and undoing observers.

Right-click uses the pinned ContextMenuController on the existing patch
canvas. Studio tests the same orthogonal path that it paints and resolves
the typed output before opening the appropriate menu. Check
`parallel_monitor_is_one_edit_and_listening_is_transient` and `background_menu_adds_an_effect_at_the_pointer`.
