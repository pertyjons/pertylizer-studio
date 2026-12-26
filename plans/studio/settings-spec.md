# Studio Settings — S1 and S2

Draft · 2026-12-26 · Based on main at `4c67ee2`. Design only, pending review and approval.

## Goal and boundaries

From any editor, open one modeless Settings window, adjust appearance, choose
and test a Linux audio output, then play through it after a restart. Keep the
editor, selection, project revision, dirty flag, history and archive unchanged.
Settings belong to the user across projects. A document replacement must not
reset them or transfer pending audio work to the new document.

S1 delivers the window and Appearance. S2 adds Audio. Ship only working pages.
Defer MIDI, inputs, recording preferences, engine budgets, shortcuts editor,
file management, new backends, latency compensation and live device switching.
No new shipping dependency, project format, MCP command or engine contract.

Follow the [workspace spec](workspace-spec.md), [ADR-0036](../../docs/decisions/ADR-0036-audio-device-and-input-lifecycle.md)
and [Host I/O lifecycle](../../docs/specs/spec-host-io-lifecycle.md), especially
IO-INV-001 through 004 and 006. This draft grants no exception to them.

## S1 — Window and edits

- **Settings → Preferences…** (Ctrl+, or Cmd+, on macOS) opens the last page
  visited this session, initially Appearance. A modified comma never plays a
  keyboard note. **Settings → Audio…** and the transport audio status open
  Audio directly in S2. Reuse and raise the same resizable window.
- Use pert-ui window, navigation and form controls. A left column holds a
  search field and page list. The right pane has a heading, grouped labelled
  controls, explanations and inline errors. Keep the footer reachable at
  900 × 600 and 125% zoom through scrolling and a compact page selector.
  Search matches page and field names case-insensitively across pages.
  Selecting a result opens its page and focuses the field. Clearing the
  query restores navigation. Show an empty result explicitly.
- Keep one draft per page based on the last applied values. Switching pages,
  searching and refocusing preserve edits. Show modified pages. **Restore
  defaults** stages defaults for the visible page only. **Apply** validates
  and applies that page only, leaving the window open. **OK** applies the
  visible page and closes only if all pages are now clean. Otherwise reveal
  the next dirty page and explain why it remains open. Label the scope of
  Apply and OK in the footer. A failed operation retains its draft and shows
  the reason. **Cancel**, window close and Escape discard all unapplied edits
  and return focus to the originating editor when available. Escape dismisses
  an open picker or search results first. Never undo a completed Apply.
- Tab navigation reaches all controls. While Settings has focus, typing and
  shortcuts stay there. Switching back to Studio leaves the window open and
  allows normal editing and playback. Accessible labels include units.
- Appearance edits theme, zoom, density and both font roles. Reuse the
  [preference owner](../../crates/studio/src/app/shell/preferences.rs),
  allowed values, startup defaults, font catalog and preview. Within Settings
  a font selection edits the draft only. Existing Appearance menu, font dialog
  and zoom shortcuts still apply immediately on their existing commit actions.
  An external change refreshes a clean page. A dirty page with a changed
  baseline blocks Apply and OK until **Reload appearance** replaces its draft.
  Check the baseline on every commit, including the standalone font dialog.
- Preserve appearance.json v1, missing-font fallback and warnings. Validate
  the full draft before applying. Restore the prior UI on partial runtime
  failure and surface any restoration failure. Applied appearance that could
  not be saved is explicitly marked session-only, with a Console warning.
  Leave unreadable or invalid preferences untouched.

## S2 — Audio page

Separate **Requested output** (editable draft), **Applied request** (used on
the next open) and **Current output** (runtime observations). At idle say
Stopped and label any retained measurements as previous. During a test label
its results separately. Never present an enumerated capability as active.

| Control | Contract |
|---|---|
| Audio system | Read-only Linux ALSA via existing CPAL. Elsewhere explain why output controls are unavailable. |
| Output device | System default, or an explicit backend endpoint. Show a readable name and disambiguator. Refresh rescans without changing the selection. |
| Sample rate | Auto or a supported stereo float32 rate from the existing negotiator. |
| Buffer size | Auto or a positive frame request within the selected range and Studio limit. Show the unit and distinguish a request from the backend estimate. |
| Actions | Refresh devices, Test sound / Stop test, Restore defaults, Apply, Cancel and OK. |

Defaults are System default, Auto rate and Auto buffer. The playback device
owner supplies both the UI choices and the open policy. Reuse
[negotiation](../../crates/studio/src/app/playback/device/negotiate.rs)
and [device limits](../../crates/studio/src/app/playback/device.rs).
Auto tries 48, 44.1 and 96 kHz in that order where supported. Auto buffer
uses the existing 256-frame preference fitted to the range and backend default
candidate. Display this policy. Filter combinations together. Explicit rate
and fixed buffer requests allow no alternate rate or default period on failure.
A different reported period estimate must be visible and requires Auto or a
matching explicit request before accepting. A range is insufficient proof
that a particular combination opens. Recheck at each open.

System default resolves afresh on explicit open. An explicit selection must
resolve uniquely by backend identity. Never persist an ordinal or match by
display name. Disable unsupported identities with a reason. Keep missing
selections visible and require refresh or a deliberate new selection.
A missing bound remains unknown. Neither the period estimate nor observed
callback sizes establish a maximum. Refuse activation without required host
capability evidence even if the existing candidate generator offers a trial.

Report selected and resolved device, rate, requested and estimated period,
actual callback frames, missing frames, connection state and failure reason.
Show estimated period duration in ms (1000 × frames / Hz), separate from
render-ahead and total latency. Expose lifecycle diagnostics per IO-INV-006
through details or Console, marking unavailable readings explicitly.

## Ownership and ordering

1. Studio owns validated application preferences. Use existing DeviceSampleRate
   and FrameCount types, typed endpoint identity, closed Auto/explicit choices
   and independent, non-reused operation and connection generations. Pass an
   immutable applied request to every real output open, including instrument,
   sample, pattern and arrangement playback. Preserve device-free paths and
   offline render settings.
2. Enumerate and prepare off the UI and callback threads. Coalesce refreshes,
   discard stale results and show pending, empty and failed discovery states.
   Reconcile the latest selection without silently replacing invalid fields.
3. Allow inspection and drafting during playback. Serialize Test and changed
   Audio Apply with playback admission under one owner. Require stopped
   transport, no recording, preview, tail or pending start and a retired device
   lease. Recheck on admission. Refuse competing starts visibly without
   stopping another owner. A clean Audio page can close without opening audio.
4. Test uses the draft once. Activate a dedicated short test through the same
   output path with a 440 Hz sine in both channels, peak at most 0.1, 500 ms
   including 10 ms fades. Stop test and Panic mute it. It changes no preference,
   transport position, recording or project. Apply independently validates the
   draft with silence. Require successful start, callback progress and clean
   shutdown before committing. A build alone cannot pass. Time out a stalled
   probe after 2 seconds without callback progress following start. Report
   failure and quiesce off-thread. Never infer that the user heard sound.
5. Freeze the submitted draft during a probe. Closing or cancelling before
   commit invalidates pending work, mutes any test and prevents late success.
   Serialize commit with cancellation. Once saving begins disable dismissal
   until the save outcome is known. Discard stale UI replies while retaining
   responsibility for worker cleanup and fault reporting.
6. Retain the previous request and last valid plan on failure. Do not start
   playback automatically. The next explicit Play prepares afresh. On loss or
   reconfiguration follow IO-INV-002/004 including interrupted recording and
   explicit recovery. Preserve the existing single lease, callback retirement,
   quarantine and restart diagnostics. Never retry through quarantine.
   No device calls, allocation, locks, logging, file work or final resource
   destruction in callbacks. Preserve bounded telemetry and fault signalling.

## Local storage

Use a separate user configuration file beside appearance.json, proposed
`audio.json` v1. Store only version, endpoint selection, rate and period
request. Require every field and explicit variants for defaults. Reject
unknown versions, fields, missing values, nulls and invalid domains. A
well-formed unavailable endpoint remains selected. Use deterministic encoding
and atomic replacement. Publish the applied request only after save success.
A failed write leaves the previous request intact and the draft available.

Missing file means first-run defaults. On unreadable or invalid data, warn
in Settings and Console, preserve the file and block output until an explicit
selection or confirmation of defaults. If storage is unavailable or protected,
offer a clearly labelled **Use for session** after the same validation, with
no disk write. Keep isolated tests and lab sessions away from real preference
files. No change to existing preference formats.

## Acceptance and open evidence

- S1 UI tests cover all entry paths available in that stage, single-window
  reuse, compact layout, keyboard focus, search, dirty-page navigation,
  conflict, cancel, defaults and reopen. Check both direct menu and window
  edits against one preference owner. Compare project and history before/after.
- S2 fake backend tests cover duplicate names, stale discovery, disappearing
  defaults, unsupported combinations, unknown bounds, explicit refusal, Auto
  order, actual period mismatch, silent validation, test waveform, concurrent
  starts, close during preparation, no callback, late errors, device loss and
  quarantine. Assert no second live lease or stale publication.
- Test restart and round-trip in a temporary config directory. Reject malformed
  files and simulate write failure. Compare prior bytes, applied request and
  project state. Assert the next real-output open uses the committed choice
  for each playback source and offline output remains identical.
- On Linux record device identity, requested and reported values and status
  for Test, Apply, keyboard, pattern and arrangement after restart. Listen for
  both channels, verify Stop, try a failed switch and play again. Record
  physical listening separately from virtual-device and automated evidence.
- Before implementation verify which ALSA identities survive enumeration and
  which capability source proves the callback bound under HOST-INV-003.
  Document evidence or report a blocked configuration. If no target can pass,
  return for a host decision before claiming S2. A false output status, silent
  substitution, unintended project change or unconfirmed retirement fails
  acceptance.

## Revision 2 — implementation scope

The [implementation plan](settings-plan.md) amends the original draft above.
It takes precedence for window lifetime, command routing, page changes,
appearance saves, storage recovery, probe timing and output admission. The
original line numbers are retained for the [first review](settings-review.md).
