# Studio Settings implementation plan

> Amended 2027-01-01. Settings has no search, because two tabs hold its few controls.
> Recovery actions appear only when something needs recovery. The devices are read
> when Audio opens, if output is on and nothing plays. MIDI input is a list on Audio.
> Appearance has no draft: each choice applies and is saved at once. Only Audio has
> Apply, OK, Cancel and the question before a change of tab.
> This replaces the requirements below and in the draft that say otherwise.

Implementation on `studio/settings` · 2026-12-26 · [Linux evidence](settings-alsa.md)

This is the proposed sequence after the [design review](settings-review.md).
The [reviewed draft](settings-spec.md) remains the original review target.
Use this plan for scope and sequencing. Where it changes the draft, treat
these decisions as amendments and obtain a focused reread before coding
the affected boundary. The [workspace spec](workspace-spec.md) and
[host lifecycle](../../docs/specs/spec-host-io-lifecycle.md) still govern.

## What the musician gets

Open **Settings** from any editor. Change the UI without
losing a selection or stopping a song. Select **Audio** inside the dialog,
stop playback when ready, try a device and save it for the next Play.
The headphones button always switches output on or off. It never navigates.

Deliver Appearance independently. Investigate Linux output alongside it.
Keep device selection out of the shipping UI until Test, Apply, recovery
and normal playback all use the same verified path. Defer MIDI, engine
budgets, hot switching and additional backends. No project, protocol or
dependency changes are part of this plan.

## S1.1 — Prove the window lifecycle first

Use one centered Settings dialog inside Studio. This supersedes the original
separate-window design. Use the same application modality as Fonts. Keep its identity,
draft and last visited page with the application commands alongside
[Preferences](../../crates/studio/src/app/shell/preferences.rs), outside
the replaceable [document root](../../crates/studio/src/app/mount.rs).
Use in-memory appearance preferences for tests, UI MCP and bundled labs from
S1.1. Verify a sentinel file remains unchanged. Keep open drafts across document
replacement. Discard drafts on confirmed quit only. Font pickers edit the Appearance draft.
Start with a working zoom control. Prove these interactions before adding
the remaining controls.

- **Settings** and Ctrl+, (Cmd+, on macOS) open the same dialog.
  Opening from a detached editor returns focus there on dismissal if it
  still exists. Otherwise focus the current editor. Modified comma must
  never play a note. Preserve unmodified comma for musical entry.
- Settings never creates a native window or participates in panel recovery. Closing Settings never invokes project quit. Prove this
  with another detached editor open and with a project replacement.
- Route text, local undo/redo and Escape to the innermost interaction first.
  Suppress Back, Forward, project undo/redo, palette, note entry, Delete and transport
  start shortcuts while Settings has focus. Keep Stop playback and Panic reachable
  on Audio. Silent calibration has its own Stop test action. Restore normal routing on dismissal.
- If the pinned pert-ui cannot support that lifecycle, document the exact
  failed interaction per [Studio guidance](../../crates/studio/CLAUDE.md).
  Resolve it before building the rest of the window.

## S1.2 — Finish Appearance and reuse its controls

Use one edited page at a time. **Apply** commits and stays open. **OK**
commits and closes on success. **Restore defaults** only edits the draft.
**Cancel**, Escape after dismissing inner controls, and dialog dismissal discard
unapplied changes. Previously applied changes remain. A request to change
pages while dirty offers **Apply**, **Discard** and **Stay**. Failed Apply
keeps the page open. This removes hidden drafts and partial multi-page saves.

Start with theme, zoom, density and the two font roles. Use a single Settings action
in the menu bar. Keep the status bar zoom buttons. Use one validation and save
owner. A nested font picker updates only the draft. Settings checks the
opening revision before committing. Refresh clean
views on external changes. Keep conflicting edits visible and require an
explicit reload before applying. Restore the complete prior appearance on
partial runtime failure. Report rollback errors and reread the actual UI.

Preserve appearance.json v1 and missing-font behavior. Distinguish saved,
applied with a failed save, and unavailable storage. On write failure keep
the live appearance, show **Retry save** and report that normal saves,
including quit, may retry. The draft is clean. Keep OK open until the user
acknowledges the warning. A second OK, Cancel, Escape or dialog dismissal dismisses
the warning and dialog without an immediate retry. With protected invalid preferences, leave the file
untouched and label changes session-only. Never report a failed write as saved.

Add tabs and searchable page and field names when
Audio joins. Selecting a result uses the same dirty-page rule. Verify keyboard
navigation, labels, tooltips, scroll access and UI validation at 900 × 600
and 1280 × 820, each at 100% and 125%. Exercise conflicts, font fallback,
rollback and save errors. Verify unchanged selection, history, project bytes
and revision on the same document. S1 can ship on its own.

## S2.0 — Establish what the existing ALSA path supports

Before changing any output open, compare the current default route against
the proposed admission rules. Record the results by endpoint and combination
of rate and period. Include the default Linux route, a virtual output and
available hardware. Mark absent hardware as unverified.

1. Trace CPAL endpoint identity through refresh, restart and unplug. Reject
   ambiguous IDs and same-name replacements. Offer explicit selection only
   where stable resolution is demonstrated. Preserve System default as a
   deliberate choice resolved on each open.
2. Check ADR-0063
   against the pinned ALSA worker and Studio's buffered PCM callback.
   Verify the one-period delivery assumption, queried capabilities under
   [HOST-INV-003](../../docs/specs/spec-host-profile-and-render-limits.md),
   callback retirement and loss reporting. A generic buffer estimate or a
   successful listening test cannot establish a callback maximum.
3. For each route record current behavior, capability evidence, proposed
   result and refusal reason. If a working route would disappear or the
   required bound cannot be established, leave current playback unchanged.
   Resolve the affected host decision before integrating S2. No silent
   downgrade, invented maximum or separate permissive Test path.

Proceed with S2 integration only after this comparison and a focused review
of admission, callback lifetime and recovery. Hardware timing qualification
remains separate.

## S2.1 — Serialize playback, tests and shutdown

One application-lifetime coordinator owns the applied output request,
session output switch, pending admission and non-reused connection and
operation IDs. Keep document render workers and their local frame generations.
A local generation alone cannot authorize an application-level completion.
Preserve the device lease and quarantine as the final safety boundary.

Keep the existing startup switch default and retain its state across project
changes for this session. With output off, preserve device-free operation and
disable Test and changed Audio Apply with a reason. Never enable output by
opening Settings. Allow drafting during playback. Admit a test or validation
only after transport, recording, previews, tails, pending starts and previous
lease retirement are clear. Reject competing starts visibly. Turning output
off cancels a probe. Panic always mutes audio.

| State | Close Settings | Replace document | Quit application |
|---|---|---|---|
| Idle or editing | Discard draft | Keep dialog and draft, rebind status | Run normal project quit checks, discard draft only on confirmed exit |
| Discovering | Invalidate result | Retain application discovery | Cancel and retire worker before exit |
| Testing or validating | Cancel, mute, discard draft | Cancel probe, retain draft, defer replacement until retirement | After quit checks, cancel and retire before exit |
| Saving | Defer close until outcome | Defer replacement until outcome | Wait for outcome before exit |
| Retiring | Allow dismissal, retain coordinator | Wait for retirement | Wait for retirement |

If saving fails, cancel deferred actions and reveal the error. A blocked
driver keeps output reserved. Show the pending operation and keep the UI
responsive. Never promise a deadline for backend calls. Quarantine requires
restart and prevents another open. No automatic replay after loss. Preserve
interrupted takes and their interruption reason even without another callback.

## S2.2 — Select, test and remember output

- Derive device, rate and period combinations from the existing negotiator.
  Keep Auto ordering and explicit refusal rules from the draft. Refresh
  off-thread, ignore stale results and show unavailable selections. Distinguish
  draft, applied request, active output and last measurements. Label period
  duration separately from latency. Show missing frames and diagnostics.
- Test the draft through the real output path. Use the draft's 500 ms stereo
  tone with 10 ms fades and peak 0.1 **before** the existing output gain.
  Check the resulting 0.0125 peak at the current gain with sample tolerance.
  Stop test cancels playback. Test never commits. Changed Apply independently
  requires silent start, observed callback progress and clean retirement.
  A clean OK closes without opening a device.
- Retain the existing 500 ms queue stall rule. Remove the proposed competing
  two-second rule. Monitor missing callback progress after start using the
  same stall budget, including when the queue is below its wait threshold.
  Preserve the first failure. Never treat a timeout as proof of retirement.
- Store only the validated request in a separate versioned audio.json using
  the draft's strict schema and atomic replacement. Publish after successful
  save. Preserve the previous request and draft on failure. **Use for session**
  is an explicit validated alternative with no write or automatic retry.
- Missing file means defaults. Invalid or unreadable data blocks real output
  and opens recovery options even when the displayed defaults are unchanged.
  Allow **Use for session** with a confirmed selection or defaults. For a
  readable invalid file, **Replace invalid settings…** requires confirmation,
  successful validation, a separate byte-for-byte backup and verification
  that the original has not changed before replacement. On failure keep the
  original and report why. Never overwrite an unreadable file. Retry reading
  after access is restored. Show the path and recovery status.
- Give automated tests, UI MCP lab sessions and bundled demo lab launches
  isolated preference storage for both files. Ordinary native sessions use
  the user configuration directory. Verify isolation with sentinel files.

## Release evidence

Use fake devices for deterministic races and refusal cases. Exercise every
row in the lifecycle table, stale completions, duplicate identities, sudden
loss, interrupted recording, oversized callbacks, quarantine, malformed
preferences, backup failure, restart and session-only recovery. An oversized
callback must silence the whole buffer and prevent further rendering in the
affected epoch. Keep callback work bounded and all cleanup off-thread.

Verify the next open for instrument keys, samples, map keys, captured audio,
pattern loops and arrangements. Compare device-free and offline output with
the baseline. Record Linux Test, Apply, restart, failed switch and successful
subsequent playback. Keep virtual-device results separate from listening on
hardware. Run targeted tests during development and the applicable
[repository gates](../../docs/workflow/gates.md) before committing.
