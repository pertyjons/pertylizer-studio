# Studio workspace specification

Studio experiment, 2026-12-13. This document defines acceptance cases for the
workspace prototype and its next consumers. The [plan](workspace-plan.md) tracks
coverage, delivery order and open choices. A case applies when its named feature
is offered. The prototype does not satisfy every case.

## Scope and limits

A musician can move between editing a sound, writing a phrase and inspecting
a result without accidentally changing the object another window edits. The
shell owns navigation and tool presentation. The project, application and host
remain responsible for valid edits, playback and recording. The
[Core V2 specifications](../../docs/specs/README.md) govern those contracts.

This local UI specification defines no file format, protocol, DSP order, new
audio command, production API, migration disposition or product cutover.
Preview data stays separate from editable project data.

## Stage A acceptance

Use the [foundation ownership map](ui-foundation.md). A failed close check
leaves the original command target usable. A successful replacement routes
commands to the new document and starts with fresh visits and pins.
Import makes the conversion report reachable through the shared registry.
When playing the keyboard preview, record the instrument at press and keep
it until release or cancellation. Unpinning follows the latest eligible
choice, including changes made while pinned.

## Shell, workspaces and tools

- **Shell.** One document has a main menu, transport, editor area and persistent
  status toolbar. File, Edit, View, Settings and Help are the menu groups.
  The toolbar keeps global tools reachable when panels are hidden. Give each
  icon a name, help and visible open state. Reserve space for the tool buttons
  ahead of long status messages and provide access to the full diagnostic.
- **Workspace.** A workspace contains an editor, its actions and any local
  panels. Select a different workspace without resetting the previous editor's
  target, draft, zoom, scroll or panel split. A detached editor keeps those
  controls. Start stays in the main window. The order and number of visible
  tabs can change without changing an editor's identity.
- **Global tools.** Put the shared tool layout around the tabs. Keyboard starts
  in the bottom start group and Note history in the end group for this trial.
  At most one docked panel per group occupies the bottom edge. Two share a
  resizable width split and a common height. One uses the available width.
  Collapsing both returns the space to the editor. Opening an alternative in a
  group must update the displaced tool's button too.
- **Local tools.** Give each editor that needs them its own layout. Prefer
  browsers on the left and object details on the right. Keep local panels
  dockable or floating inside their editor. Disable independent native
  detachment for local panels until closing one with the owner tab hidden
  succeeds without changing another tab's selection. Whole editors and global
  tools may detach. Keep a main-window route to dock each global tool again.
- **Integrated controls.** Rulers, pitch gutters, track headers and expression
  lanes move with the corresponding editor coordinates. The Arrangement
  detail editor shares a resizable split with the timeline. Both the detail
  view and Patterns use the same piano roll behavior. Each retains its own
  viewport. Tracker is another representation of the authored pattern.

## Targets, navigation and commands

| State | Owner and rule |
|---|---|
| Document and revision | The mounted document owns the current project. Check the original document and target before applying deferred work. Use the existing revision checks for writes. |
| Editing target | Each editor owns its current selection, except that Patch Editor shows the latest explicit instrument choice from any view. Use typed project references, including the binding owner when a graph is shared. Labels, indices and UI tree keys never identify a project object. |
| Placement and pattern | Retain the source placement for return navigation and distinguish it from the pattern being edited. An unplaced pattern has no implied track. |
| Audition | Follow the last explicit eligible instrument choice while unpinned. Focusing a bus or a text field does not select an instrument. The selector and pin stay visible in the transport. A pin keeps the playing instrument across view changes and choices in editors. While pinned, the selector moves the pin and leaves Patch Editor alone. |
| Analysis | A render request captures its source and settings. Pinning reference A retains the result independently of keyboard pinning or the current editor. |
| Focus and history | Each window routes input through its focused control. Navigation remembers the originating editor and object. History of visits is distinct from document undo. |

**Open and return.** Resolve the destination within the originating document.
Reuse the existing editor, requesting activation if detached. If activation is
refused, identify the window to the user. Never create a duplicate to work
around refusal. A link to an object selects it only in the destination. Back
restores the original context if it still exists. On deletion, report the
missing object and retain a usable destination. A renamed object keeps its
identity. A replacement project invalidates previous navigation and pins.

**Input.** Route commands through the active modal, pending gesture, focused
control, editor and application in that order. A handled command stops there.
Escape cancels the innermost interaction first. Text editing consumes text
and local undo before musical entry or project commands. Delete affects the
focused selection only. Transport commands elsewhere address one transport,
including from detached windows. Keep panic reachable during audition.
A keyboard-only user must be able to reach View and restore hidden tools.

### Commands and restoration

Use the [integration inventory](pert-ui-integration.md) to choose framework
controls. Route the Edit menu, command palette and project shortcuts through
one registration per command. Restore a visited editor without creating a
new visit. Test a new branch after going back. Project visits include typed object selections.
The editor retains its viewport while mounted. History does not snapshot
individual viewport positions.

Keep up to 32 applied V2 transactions within the document budgets. One mixer
drag contributes at most one transaction. Cancellation contributes none.
Undo and redo must reproject changed instruments, including hidden canvases.
A new edit after undo invalidates the former future. A fresh document starts
with its own project history and visit list. A failed reveal restores the
last visible visit. Block redo of an operation rolled back after a failed
projection. Reclaim old entries only after a successful change. A refused edit
must preserve undo history. Keep a draft separate from the
applied document and expose failures when the UI cannot follow a restoration.

## Musical editing and observation

**Notes.** Distinguish authored expression and ornaments, a note's graph binding,
a pattern's Note FX binding and resulting events. Show the owner and shared
uses before editing a graph. Making a binding unique must leave other users
unchanged. Confirm the affected material before freezing and report rejected
or incomplete output. Returning from a graph preserves the source selection.
Keep authored notes intact during previews.

**Parameters.** Identify the authored base, automation lane, patch matrix slot,
Mod Grid assignment and observed value separately. Show scope and resolved
target for a track-relative destination. Identify a signal tap and its position
in the chain. On an unresolved reference, retain the authored reference and
explain the failure. A control may only display a measured value if the selected
host actually supplies it. See [module presentation](module-presentation.md).

**Audition.** Distinguish raw sample preview, pattern playback, keyboard audition
and song playback. Show the active target and an unavailable state if missing.
For each accepted press retain its original destination and occurrence through
release or cancellation, even after a selection change. Test pointer release
outside, capture loss, window close, device loss, project replacement and panic.
Expose a refused start or unresolved release. A separate input method or hold
control must allow cutoff editing while a note sounds. A painted key does not
establish an audible result.

**Analysis.** A live meter follows an identified tap. A rendered note is a
snapshot with source, document revision, signal path, note, velocity, duration,
tail and expected pitch. Label stale results and differences in A/B settings.
An earlier job finishing late cannot replace a newer result. Export uses the
chosen result and its metadata. Closing a panel must not cancel an unrelated
recording, export or render. Keep heavy analysis off the UI and audio callbacks.
No UI callback may introduce blocking or allocation into the real-time path.

## Lifecycle, layout and failures

1. Build the session with a valid document or a clear empty state. A missing
   instrument disables targeted playback. Refresh selections after local,
   external and undo edits. Never retarget by matching a name.
2. On resize, preserve access to editor commands, tool recovery and visible
   tree rows. Compact help and optional chrome before sacrificing the editing
   surface. Explicit hiding or temporary maximization must be reversible.
   Transient size constraints do not overwrite the user's preferred split.
3. Hide, detach and redock preserve the same editor instance. Closing a detached
   global tool turns its indicator off. Reopening may reuse window mode.
   Dock from View explicitly returns it to the main window. A refused operation
   must leave a reachable tool and report what happened.
4. Save, recovery and replacement follow the document lifecycle. Resolve
   unsaved work and pending operations before replacement. Reject stale results.
   A failed open must retain one usable incumbent. A successful open must leave
   one active document and no surviving old editor capable of applying edits.
5. Keep UI preferences separate from musical state. Treat display geometry,
   tab order and panel sizes as user preferences. Keep project layout fields
   under their existing project contract. Use root-relative panel paths for in-memory transfer, offer reset and
   window recovery, and report partial restoration. Keep filesystem storage
   outside this trial.

## Verification and release limits

| Case | Check |
|---|---|
| Global tool geometry and feedback | `global_tools_share_the_bottom_and_record_key_presses`, `footer_restores_both_tools_after_their_headers_hide_them` |
| Tab retention and window ownership | `global_keyboard_follows_tabs_and_can_leave_the_main_window`, `module_drag_survives_detach_and_redock` |
| Navigation between examples | `preview_links_keep_global_tools_and_return_to_the_pattern` checks destinations and the comparison toggle. The project row has separate tests. |
| Commands and visits | `command_palette_and_navigation_history_restore_editors` opens Analyze and returns through both arrows. |
| Project edits | `drag_between_free_sockets_creates_a_project_connection` checks undo and redo. `history_rolls_over_and_editing_after_undo_discards_redo` checks the bound and branching. `history_reclaims_applied_entries_under_byte_pressure` checks reclamation before the count limit. `history_refusal_keeps_the_applied_prefix` checks refusal without eviction. |
| Mixer | `a_fader_sets_its_level_and_the_tree_keeps_every_row` and `an_unmoved_fader_writes_nothing` check publication and control ownership. |
| Compact patch | `compact_patch_keeps_both_trees_interactive` checks geometry and validation. Repeat with keyboard navigation, large text and the full size matrix in the plan. |
| Hidden and detached edits | `graph_edits_follow_hidden_and_detached_tabs` exercises document delivery. Also test conflicting drafts, failed replacement and delayed analysis results. |
| Musical targets | `placement_round_trip` covers a real placement, a detached editor, unsupported activation, window recovery, deletion and history branching. |
| Object focus and history | `previous_keeps_keyboard_focus`, `failed_link_keeps_forward_branch` and `graph_links_return_to_the_binding_owner` exercise project links. |
| Window feedback | `detached_activation_keeps_missing_object_notice` and `stale_window_does_not_block_recovery` check both diagnostic delivery and continued recovery. |
| Layout | `resized_workspace` clicks instrument and module rows inside the editor viewport and checks footer access at both zoom levels. `replacement_switches_commands_only_after_the_original_closes` checks remount and reset. |
| Keyboard and panels | `fresh_menu` and `hidden_owner_close` cover both key delivery paths and both hidden owners. |
| Host integration | Test native close with a hidden owner, initial F10 focus, display removal, MIDI loss, audible release and export separately. |

Headless tests cannot establish compositor behavior or audible playback.
Block the affected feature on wrong-target edits, lost drafts, inaccessible
controls, stranded windows or sounding notes, and misleading results. Revisit
this specification before extending a UI choice into a durable Core boundary.
