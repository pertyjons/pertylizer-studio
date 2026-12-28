# Studio UI foundation

Stage A establishes a document session, a shared shell, registered editors
and instrument context. The [workspace specification](workspace-spec.md)
describes the workflows these decisions support. The
[pert-ui inventory](pert-ui-integration.md) lists the controls to check
before writing a reusable widget.

## Ownership

| Lifetime | Owner | Responsibility |
|---|---|---|
| Runtime | [Commands](../../crates/studio/src/app/shell/commands.rs) | Register application commands once. Resolve the current session on invocation. |
| Native workspace | [Document service](../../crates/studio/src/document.rs) | Own open projects, saves, recovery and render jobs. Check revisions and close intents. |
| Mounted document | [Session](../../crates/studio/src/app.rs) | Retain the song owner, patch projection, navigation, instrument context and palette controller. The document root retains this session. Commands hold a weak reference. |
| Shell | [Shell composition](../../crates/studio/src/app/shell.rs) | Compose the menu, transport, status, global tools and their restore buttons around the editor area. |
| Editor | [Editor registry](../../crates/studio/src/app/shell/workspace.rs) | Give each editor a stable key, title and tab policy. Use the same destination for visits, links and commands. |
| Patch | [Patch composition](../../crates/studio/src/app/patch.rs) | Own instrument and module trees, canvas selection, Script editing and local panels. |
| Gesture | [Audition controller](../../crates/studio/src/app/playback.rs) | Capture the resolved instrument and pitch at press. Release or cancellation clears both. |

### Open, import and recover

[Mounting](../../crates/studio/src/app.rs) prepares the candidate document and view while the
previous session still handles commands. Only a successful checked retirement
allows the candidate to take over application commands and the Studio MCP
endpoint. A stale close intent removes the candidate view and the file service
cleans up the candidate document. If an already closed view cannot be removed,
report the failure and keep the new session active. Opening starts fresh
navigation and audition state even when local instrument numbers repeat.
Document undo and redo update the existing projection through the native
document service. Editor visits do not change project revisions.

### Adding an editor

Start with the editor's typed destination and its tab content. Register the
command once and check availability against the current session. A conversion
report exists only for a document with an import report. The seven layout
previews share the same registration path. Preview labels and sample graphs
remain illustrative. Keep editor controls inside their tab so detaching the
tab carries its controls along. Add a global tool to the shared layout only
when its lifetime and actions span editors.

### Instrument choice

The [instrument context](../../crates/studio/src/app/context.rs) resolves tree keys
against the mounted inventory. Labels are display data. Patch chooses its initial
example by name when available, otherwise the first instrument. An empty inventory
has no audition target. Choosing a category row keeps the open instrument. The
transport holds the [selector and
pin](../../crates/studio/src/app/context/selector.rs). A choice in an editor, and in
the selector while unpinned, also opens in Patch. Pinning freezes the keyboard
target. Choosing another instrument in an editor while pinned updates the choice
that unpinning will resume. The selector moves the pin instead. A held key retains
its original target. The inventory is fixed for this mount. Names follow the
project. Before enabling instrument creation or removal, update the inventory and
invalidate missing targets during projection.

## Checks and boundaries

Reject Stage A if a stale replacement redirects commands, a valid replacement
keeps commands on the closed view, a report command opens a nonexistent tab,
two equally named instruments share a pin, or navigation moves project undo.
Exercise the Studio tests for replacement, registered editors, audition pins,
keyboard detachment, command history and failed canvas projection.
Use a small viewport as well as a desktop layout.

- **B** uses [project targets](../../crates/studio/src/app/shell/objects.rs) in visit history.
  Placement, pattern, pattern or note processing owner, track and grid
  bindings resolve against the session snapshot. Repeated assignments of
  the same grid to a track share one read-only row with a count. Following
  an object link focuses Next in its editor. Previous and Next retain focus
  while stepping. A failed reveal keeps the forward branch. Window feedback
  and object diagnostics share the footer. Missing targets clear selection
  and leave Previous and Next available. The project rows are read-only.
- **C** uses [session layout](../../crates/studio/src/app/shell/layout.rs) to carry panel preferences
  and split sizing across root keys. The framework restores window-mode
  tools collapsed. View → Layout offers window recovery and a panel reset.
  No layout file is written. Native activation is a request to the host.
  Unsupported activation names the window to select manually.
- **D** connects live audition and transport and coordinates background jobs.
  The existing native WAV export and recovery services keep their owners.
  Analysis needs its own captured source, settings and reference results.

The keyboard renders PCM on a document worker with optional ALSA output. Each gesture owns
independent release and cancellation flags. The footer identifies the preview
target while keyboard selection can follow another instrument.
