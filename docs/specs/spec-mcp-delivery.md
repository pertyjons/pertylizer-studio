# SPEC: Local MCP delivery

| Field | Value |
|---|---|
| Status | Current |
| Phase | 10E |
| Created | 2026-12-16 |
| Last reviewed | 2026-12-29 |
| Based on | ADR-0109, ADR-0110, ADR-0101, ADR-0038, ADR-0108, ADR-0112, ADR-0113 |
| Invariant prefix | MCP |
| Supersedes | — |
| Superseded by | — |

## Scope and non-goals

[ADR-0109](../decisions/ADR-0109-local-mcp-delivery.md) fixes the new
V2 service's local client boundary. ADR-0101 preserves the capability
dispositions and ADR-0038 governs off-render delivery. This specification
authorizes no new tool, protocol, shipping dependency, remote access or
external write. It describes what each implementation must demonstrate. The
separate [MCP-06 approval and limits](../../plans/mcp/delivery.md#linux-read-only-host) cover only the
Linux read-only snapshot host, `--mcp-read`. [Lab UI host](#lab-ui-host)
covers `--mcp-ui`.

As built, `--mcp` does not follow this contract. It edits the open document for
a trusted development client, without grants or bounded frames, and refuses a
request when its queue is full. `LocalServiceHost` in `perty-render` implements
the grants, batches and slots, but only tests use it. Whether `--mcp` must
follow this contract is an open decision.

## Startup negotiation

When a client sends `initialize` for protocol 2026-07-28, answer with 2025-11-25
and leave the cache hints out of the tool catalog. A client that uses
`server/discover` with 2026-07-28 request metadata gets the hints
([ADR-0108](../decisions/ADR-0108-mcp-startup.md)).

## Invariants

### MCP-INV-001 — Host, authority lifetime and ownership

Accept only an explicitly enabled, inherited local stdio connection. No TCP,
HTTP, remote bridge, background listener,
public broadcast API or second client. A second attachment is refused
without disturbing the incumbent. A GUI user is a concurrent author,
not an MCP registration. A headless process constructs no window or UI
mailbox. A combined session uses one document owner and one history.

Bind authority to a fresh, opaque host-owned session lifetime. Never
serialize it as credentials, persist a V1 ClientId, auto-replace a
primary or recycle a live handle. Fail closed on identity exhaustion.
Disconnect permanently invalidates the session, its handles, grants and
queued work. One stdio lifetime per process. Never attach a replacement
stream to that process.

One client means one inherited stream pair from a trusted local launcher.
The launcher must give the peer exclusive custody. The host cannot detect
a peer proxying its own traffic. Such sharing is unsupported. The host owns the
connection, grants and delivery budget. No primary replacement or second
registration is permitted, including while the first writer is stalled.
The public facade must not expose a broadcast hub or transferable client
identity. Use distinct typed handles for session, request and document.
The [Application owner](spec-application-operations.md) alone commits
project changes. Only Studio resolves live UI handles on its UI thread.

### MCP-INV-002 — Authorization and atomicity

A headless host initially admits only read-only work on preexisting
sources. Before enabling headless changes, qualify independent custody
of unsaved edits and an operator reconciliation path. Exercise headless edits
only in local conformance tests until then.

The operator selects grants at startup and can revoke them. Default to
none. Distinguish project discovery, project reads, direct edit access,
batch submission, inspection, capture and input. Separately grant the
permitted effects (specific edits, save, export, audition, job submission
and result access). Filter listing and direct lookup alike. Check the
route and every consequence. A UI frequency edit requires input and the
frequency effect. A direct edit requires direct edit access and that
effect. A batch additionally requires batch submission, even for one
member. No effect grant implies a route. Refuse unclassified effects
and unknown actions. UI grants are unavailable on a music-only host.

Creating or deleting a node slot needs the arrangement effect and either
patterns or notes. Binding a slot needs arrangement. Setting the project seed
needs notes, grids and instruments.

Undo and redo act on the shared history in order. A session may undo or redo
only an entry whose origin is External, and only when its grants cover every
affected entity. It never skips a local entry.

Authorize at admission, dispatch and immediately before effects on the
owner. Recheck session, document lifetime, required revision, grants
and any UI incarnation. A GUI edit ahead of a queued write makes the
old revision stale. Authorize the batch envelope and all members before
any effect. Only 1 to 32 compatible project edits share an atomic batch and a
single Application transaction. One stale or forbidden member refuses
the whole request. No UI, jobs, playback or external side effects inside
that transaction. A grant cannot enable an unsupported operation.

### MCP-INV-003 — Ordered admission, timing and resource bounds

A slot is a request reservation held through complete handoff of the
reply to the OS or through teardown. This is the closed inventory.
Custodial payloads must be completed or explicitly accounted for on
failure. Observational payloads can be sampled only under a separately
qualified loss policy. No observational stream is enabled initially.
Reject unknown classes. Limits below count encoded bytes including framing.
They are initial service ceilings and do not limit editable project size.

| Payload | Classification | Custody and bounds |
|---|---|---|
| Framing, startup, discovery, cancellation and other control | Custodial | One reader with one staging frame of at most 64 KiB. Close on malformed framing, oversize or unrepresentable errors. Handle one-way control locally in bounded space. Reply-bearing control uses the same slots as commands. |
| Commands, reads and UI actions | Custodial | One owner FIFO, at most 32 slots including execution and unsent replies. One 64 KiB request per slot (2 MiB total). A batch occupies one slot. Finish or refuse each action before advancing ordered work. No coalescing. |
| Replies including denials | Custodial | Reserve 16 KiB per slot through complete write (512 KiB total). One outcome per admitted request. Bound output before effects. Refuse an operation whose receipt cannot fit. Never evict a committed outcome. |
| Jobs, terminal receipts, assets, captures and retained results | Custodial, disabled | Zero slots and bytes. No worker, retained handle or binary transfer until separately qualified under [JOB](spec-long-running-jobs.md) and asset limits. |
| Replaceable progress and sampled telemetry | Observational, disabled | Zero slots and bytes. Any later coalescing requires explicit attribution and gap reporting under ADR-0027 and ADR-0038. |

Reserve the request and its reply together before admitting a frame,
including one that will receive a denial. No waiting SDK queue, unbounded
prefetch or task per waiting request. At 32 occupied slots or while
output is stalled, pause reads and admission. Keep any already-read
frame in the single staging buffer, unadmitted and without effects.
Resume that frame before reading more when both constraints clear.
Saturation alone neither refuses the 33rd wire request nor disconnects.
A failed internal slot acquisition leaves custody with the reader.
On teardown abandon the unadmitted frame and account for it separately.
For an oversized read return a bounded refusal. Each page must name the
same document and revision. If stale, refuse and restart at page one.
Pagination must not retain a snapshot between pages. The immutable
read-only host keeps one source snapshot for its open lifetime, even
without a page request. Its cursors retain only a revision and pattern ID.
A mutable owner must never pin an old revision for a cursor.

While full or output-stalled the reader cannot consume an in-band
cancellation behind queued bytes. Queued work can commit before that
cancellation becomes observable. Do not promise preemption or report
cancellation until the owner confirms it. Independently monitor pipe
hangup even with reads paused. Check hangup again before dispatch and
commit, invalidate the session on observation and abandon unread frames.
Reject a host transport that cannot detect closure under saturation.
Test a full queue with a queued cancel and with a closed peer separately.

The nonblocking writer runs outside the owner and audio callback. Write
in owner order. On the first incomplete write, including a short write,
stop admission until that reply drains. Disconnect on pipe failure or
after five seconds from that first incomplete write, even if a trickle
continues. Use monotonic time and an independent wake for expiry. No
resets for partial progress. Bound decoded values, scratch space, OS and
transport buffering independently before implementation can ship.

No service operation runs on the audio thread. Do not block owner
dispatch on the writer. Host service quotas are independent of render
HostProfile limits. UI input, like a direct call, must finish or fail
through its normal owner before the next ordered action.

### MCP-INV-004 — Disconnect, diagnostics and reconciliation

Cancel pending work on disconnect. An explicit cancellation observed
before dispatch or before commit prevents effects. Already committed
edits remain even when a reply is undeliverable. Follow the operator
reconciliation procedure below. Attribute operations to the immutable
session origin. Keep separate bounded counters for refusal, denied
execution, stale work, cancellation, committed work and undelivered
outcomes. Never log private payloads. Classify admitted but unstarted work as
cancelled. Count abandoned staging frames separately. Count unsent queued
replies as undelivered on teardown. Serialize
disconnect, revocation and cancellation with the last authorization
check and commit so no session effect can slip between them. An effect
that already crossed this point cannot be revoked retroactively. Successful
write only means handoff to the OS.

Studio keeps its document, history and dirty state open for the local
operator on disconnect. Never save, discard or undo as disconnect cleanup.
After an uncertain reply, stop automation. The operator must
inspect the live document if available and resolve any uncertain external
effects. Use normal close and save policy. If the original process has
exited, the operator may explicitly select a saved document or use
[Studio recovery](../../crates/studio/src/app/files/recovery.rs)
on a qualified platform (`pertylizer@3363410e:plans/v2/NOW.md#phase-10c-residual-obligations`).
A checkpoint might include the edit or predate it. Compare content
and any external results, never infer success or failure from a missing
reply, checkpoint or old token. Leave ambiguous work unresolved for
the operator. Never automatically retry. A fresh client has no access to the
old live state. It must read the operator-selected document
under fresh authority and use its current identity and revision before
planning any new action.

## Lab UI host

[ADR-0110](../decisions/ADR-0110-lab-ui-automation.md) admits `--mcp-ui` on
Linux. The invariants above apply except where this section says otherwise.

### Startup

Accept exactly `--mcp-ui` and one project source, in either order: a lab flag, or
`--project` with a `.ptz.zip` file. Refuse every other flag, a missing source and
another platform. Claim the inherited pipes before
creating a project, a workspace or a window. Only launch with a trusted client.

With `--project`, write a copy of at most 1 GiB to the session's project folder. Open
the copy, so that a save goes there. The startup never writes to the original or locks
it, and does not tell the window or the client where it is. Ordinary recovery can still
read it, and a client can find and open it through the file controls. Refuse an
original in a folder that Studio cleans up: that of an earlier session, or the
recovery folder. Compare the file itself, because a second mount gives it another path.

### Lab profile

| Effect | Rule |
|---|---|
| Edit the lab, undo, redo, navigate, change appearance | Allowed. Normal Studio persistence applies. |
| Audition and playback on the audio device | Allowed. Stopped on disconnect. |
| Open, save, recover, autosave, export, render to a file, import a sample, list a directory, offer installed fonts, read or write preferences | Allowed through the ordinary Studio UI with the same validation, permissions and overwrite checks. |
| System clipboard | Replaced by a clipboard in memory. |
| Quit Studio, start or contact another program, anything unlisted | No tool provides it. |

The client can read and write files accessible to Studio through its controls.
The dedicated `ui_capture` and `ui_measure` tools still write their bounded
outputs to the private session directory.

### Session

One slot of the 32 permitted reservations. The next frame is read after
the previous reply reached the OS, so an in-band cancellation has no pending
work to cancel. Hangup is watched while a request runs. The owner checks the
connection again on the UI thread before any effect. After a hangup, a timeout
or a protocol error the session is revoked: a queued request has no effect,
held input is aborted and playback stops. The document, its history and the
window stay open, and the client reads the end of the stream. A request unanswered after 15 seconds ends the session.

Input frames are limited to 64 KiB and complete replies to 16 KiB, as in the
snapshot host. A reply the host shortens says `truncated`. Tool errors carry
one of the codes `invalid_request`, `stale_target`, `target_unavailable`,
`blocked_by_dialog`, `stale_revision`, `input_failed`, `not_settled`,
`capture_failed`, `capture_limit` and `unavailable`.

### Console activity

`ui_activity` reads the live, bounded Console history across the lab session.
It does not change focus, filters, pause state, playback or the document.
An omitted or zero `offset` replaces the client's previous snapshot. Entries
are newest first. Each reports `elapsed_ms` since session start, `source`,
`level`, `message` and `continued`. A true `continued` joins this message
to the next part, including across pages. A truncated page returns
`next_offset` for the same snapshot. A nonzero offset outside that snapshot
is an `invalid_request`. Each page requires an active connection.
ADR-0110 does not list this tool. Its recorded approval is an open decision.

### Targets and input

`ui_inspect` issues opaque handles. A handle names one mounted component in one
window of one session. A remounted control needs a new handle. Input states the
document revision it expects, and a pointer target must still have the bounds
last inspected. A later inspection page needs the revision of the first.
Keys, text and releases of keys held since an earlier request require focus on or inside the named
target. Check every
precondition before the first event. A dialog can be operated; controls behind
it cannot. Refuse a pointer step where the toolkit reports that a press would
not reach the target: `blocked_by_dialog` when a dialog or another open surface,
such as a menu, takes it, and `target_unavailable` when another control covers the point.

One request carries at most 64 steps. Keys follow native routing: physical key,
base and shifted characters, and text only when no command took the key. Input
methods are unsupported. A reply describes the state after a completed flush, or
reports `not_settled`. It names the component that received a press, or null.

Input held at the end of a request stays held for at most 60 seconds. A failed
or refused input request, disconnect or expiry aborts it as a cancellation. Never
synthesize a release for an abort: a release can commit an edit. An abort also
ends input the person at the window holds.

### Captures

Request a capture on the UI thread and encode it elsewhere. Write PNG files with
mode 0600 in a new directory with mode 0700 under the system temporary
directory. Limits are 16 files per process, shared with
measured audio, 8 MiB per file, 16 megapixels per
image and 5 seconds from request to reply. The reply holds the path, size and document
revision before and after. If these differ, the image can show either.
Remove the directory when the process exits normally. Remove directories left by
dead processes of the same user at the next start. A mark in the directory names the
directory itself. Without it, whatever its name and files are, a directory stays.
The mark also lists each file the session made. Remove no other file. Know an image or
a sound by its identity, not only by its name. Clear the list before removing the
files, so that a removal cut short can leave a file over but never take a later one.
The copy of a project ends with the session, also with edits saved to it. If anything
else was saved beside it, keep the whole project folder.

### Measurements

`ui_measure` reads the audio that Analyze shows: the inspected interval, or the
latest capture while it is live. It changes neither the source nor the freeze.
Without audio it answers `target_unavailable`. The source can be a Mod Grid signal.
Its reply has the lowest, highest, mean, first and last value, the repetition rate
when it is regular, and a curve of values. It has no levels, loudness or pitch,
which say nothing about a control signal. Take the interval on the UI
thread and compute elsewhere.

The reply has levels for left and right, clipped samples, jumps, offset, stereo
values, loudness, onsets, pitch, octave bands, the highest spectrum peaks and an
RMS curve of 1 to 200 steps, 100 by default. Lists hold at most 48 entries beside
their full count. The reply names the source and rate and reports lost frames and
dropped earlier audio. A value that does not apply is null: loudness until its
window is full, stereo for a mono source or silence, and pitch when it is unclear.

With `compare` the reply also has the levels of pinned capture A and the change
from A to the shown audio. Without A it answers `target_unavailable`. Compare
sample by sample, and step by step, only when both show the same bars of the
arrangement at the same tempo, or the same rendered note. Otherwise `same_place`
is null and the curve of changes is left out. Between a control signal and audio
there is no change to report, and A is described as what it is.

A client can also request the audio. Write it as a 32-bit float stereo WAV under
the rules and limits for captures. The five seconds start when the measurement
is ready. Samples never travel in a reply. Refuse audio
that has a non-finite sample.

### Playback load

`ui_playback` reports the latest rendered playback, during it and after its end. That
leaves out previews of samples and captures. It tells how long blocks took to render
against the time they play, how many took longer, and how many frames the device
lacked. A playback without a rendered block has no times. The thread that renders
counts the blocks, and the device callback does no extra work. Missing frames are null
without a device. Before the first playback it answers `target_unavailable`.

### Layout check

`ui_check` lists what the toolkit's development checks report for all mounted
windows, plus controls that are partly cut off where no scrolling can show the rest.
What is wholly out of sight inside something that scrolls is not judged. Advisories,
such as small targets and shortened texts, are counted and listed on request. A
release build has no checks and says so with `available`. The check covers only what
is mounted. It does not judge what a control paints inside itself.

## Conformance tests

ADR-0109 requires one combined test of a stalled writer, a refused second client and an
operator's edit on each host before that host is exposed. No such test exists for the
`--mcp` process with edits; the rows below cover the parts separately.

Rows that name `mcp_inv_*` tests or grants for undo, slots and the seed use
`LocalServiceHost`. The snapshot host has no shared GUI owner, edits or recovery
effects.

| Invariant | Tests |
|---|---|
| MCP-INV-001 | `mcp_inv_001_single_client_refuses_second_attachment_allows_local_edits_and_rejects_foreign_handles`, `inline_catalog_is_private_and_session_cannot_be_replaced`. Gap: identity exhaustion. |
| MCP-INV-002 | `mcp_inv_002_route_effect_separation_nested_classification_asset_refusal_revocation_and_batches`, `the_project_seed_needs_the_same_grants_in_history_as_in_an_edit`, `a_node_slot_needs_the_same_grants_in_history_as_in_an_edit`, `discovery_and_calls_obey_launch_grants` |
| MCP-INV-003 | `mcp_inv_003_hard_ceilings_heap_budget_two_phase_reply_custody_staging_denial_and_stall_expiry`, `stalled_pipeline_resumes_in_order_or_terminates_on_hangup`, `stalled_output_expires_even_with_a_slow_reader`, `unterminated_oversized_input_closes_without_a_reply`, `stale_and_malformed_selections_cannot_read_notes` |
| MCP-INV-004 | `mcp_inv_004_short_write_disconnect_after_peek_preserves_commit_and_reconciliation_state`, `abandoned_partial_request_is_reported_separately`. Gap: reconciliation with older and newer recovery copies. |
| Startup negotiation | `initialize_with_a_newer_version_is_answered_with_the_session_version` |
| Lab startup and profile | `every_other_flag_combination_is_refused_before_a_window`, `a_project_is_opened_as_a_copy`, `a_project_that_a_start_would_remove_is_recognized`, `copied_text_returns_from_the_clipboard_in_memory`, `the_lab_can_import_a_wav_outside_its_working_directory` |
| Lab session and activity | `a_revoked_session_changes_nothing`, `a_disconnected_client_leaves_the_window_open`, `a_broken_frame_ends_the_stream_but_not_the_window`, `activity_paging_preserves_escaped_messages_and_rejects_bad_offsets` |
| Lab targets and input | `stale_targets_and_revisions_send_nothing`, `keys_need_focus_and_points_need_a_visible_place`, `an_open_menu_covers_what_a_press_would_not_reach`, `every_abort_cancels_a_chord_without_writing_it`, `a_drag_cut_anywhere_is_whole_or_absent` |
| Lab captures and measurements | `images_are_private_counted_and_removed`, `a_removal_cut_short_never_takes_a_later_file`, `only_the_copy_of_a_project_ends_with_the_session`, `a_measurement_needs_audio_and_valid_steps` |
| Lab playback load and layout check | `playback_and_layout_are_reported`, `deliberate_mistakes_are_found`, `what_no_scrolling_can_show_is_cut_off` |

## Unresolved questions

| Question | Blocking? | Owner |
|---|---|---|
| Whether `--mcp` must follow this contract | Before offering it to untrusted clients | Maintainer |
| Recorded approval of `ui_activity` | No | Maintainer |
| Mapping UI controls to authorized effects and headless document custody | Before those effects | Maintainer |
| Enabling jobs, retained results or asset transfer in a shipped host | Before submission or transfer | Maintainer |
