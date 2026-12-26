# ADR-0110: Lab UI automation over local MCP

| Field | Value |
|---|---|
| ID | ADR-0110 |
| Status | Accepted |
| Phase | 10E |
| Created | 2026-12-25 |
| Last reviewed | 2026-12-25 |
| Related | ADR-0109, ADR-0108, ADR-0027 |
| Supersedes | — (amends ADR-0109 for the `--mcp-ui` host only) |
| Superseded by | — |

## Durable boundary

UI automation exposes three public tool names and a new payload class, and it
lets a client act through controls whose consequences cannot be listed one
by one. ADR-0109 requires a decision before either.

## Decision

Add one opt-in Linux host, `--mcp-ui`, which serves `ui_inspect`, `ui_input`
and `ui_capture` for a visible Studio window. It starts only with one bundled
lab project. The maintainer approved the tools, the lab restriction and the
file restriction on 2026-12-25.

1. Replace the per-effect grants of MCP-INV-002 with one fixed *lab profile*
   for this host. An effect outside the profile is refused where it would
   happen, whatever control led to it. The restriction covers the whole
   process, including the person at the window.
2. Admit captures as a bounded payload class. Images stay in a private
   directory of the session and never travel in a reply.
3. Allow a truncated inspection reply that says so. The snapshot host keeps
   its refusal of oversized reads.
4. Keep every other rule of ADR-0109: one client, inherited stdio, one
   process per session, and no change to `--mcp` or `--mcp-read`.

The [specification](../specs/spec-mcp-delivery.md#lab-ui-host) holds the limits.

### Amendment, 2026-12-26

The maintainer approved a fourth tool, `ui_measure`. It returns measurements of
the audio that Analyze shows, and can save that audio as a WAV file. The file is
in the same payload class as captures: same private directory, same count, same
size limit, never in a reply. It can compare the audio with the capture pinned as
A. The tool exists only in this host.

### Second amendment, 2026-12-26

The maintainer approved three extensions, so that an agent can verify its own changes
without a person at the window.

1. The lab can start from a copy of a user's project. The process reads the original
   once, before the window opens. Saves go to the copy, which ends with the session.
2. `ui_playback` reports render times and missing audio frames.
3. `ui_check` reports layout faults.

A copy exposes the project's contents to the client.

### File access amendment, 2026-12-26

The maintainer approved removing the lab file restriction for UI automation.
A trusted client may exercise Studio's file controls, including opening and
saving projects, browsing directories, importing samples and exporting audio.
Recovery, preferences and installed fonts follow the normal desktop path.
The explicit lab launch, private clipboard and capture limits remain in force.
This amends the original file restriction and leaves the other MCP hosts alone.

## Options

Classifying each control by its effect was rejected. A menu item, a shortcut
and the command palette reach the same effect, and a new control would be
unclassified by default. Driving a headless Studio in tests stays the way to
prevent regressions, but it cannot show what the native window does.

## Consequences and risks

P10C-R001 covers external writes to project files. A client can change files
with the permissions of the Studio process. Use a trusted client and disposable
project copies for automation.

The host asks pert-ui what a press would reach (`Runtime::press_target`, from
`68b0c497`). It refuses a target that is hidden, behind a dialog or menu, or
covered at the chosen point, and reports which control received a press. The
answer describes the last completed layout. A misdirected press can only have
effects the lab profile allows.

Reject the host if a tool appears in another mode, if the system clipboard
becomes reachable, if saving a copied project changes its original, if an aborted gesture edits the project, or if a disconnected
client's request takes effect. Decide again before admitting another platform
or an effect outside the profile.

## Evidence

A native window probe on 2026-12-25 (GNOME Wayland, pert-ui `3620eddb`)
delivered input, settled it and inspected the result inside one mailbox
request, reported a failed flush, cancelled a held key without a release,
identified a press recipient, replaced the clipboard and captured the window
both shown and hidden.
