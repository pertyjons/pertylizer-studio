# Local MCP

Studio can serve one local client over its own standard input and output. Three flags start three
hosts. One common interface is proposed and postponed; see
[the proposal](../../plans/mcp/single-interface.md).

| Flag | What it does |
|---|---|
| `--mcp` | Edits the document in the open window, for a trusted development client. It has no grants. A full queue refuses the request |
| `--mcp-read` | Reads one project without a window (Linux) |
| `--mcp-ui` | Lets a client use the window of a lab or of a copy of a project (Linux) |

A client that starts with `initialize` for protocol 2026-07-28 gets 2025-11-25 as the answer. A
client that uses `server/discover` with 2026-07-28 gets that version.

## Rules for `--mcp-read` and `--mcp-ui`

- **MCP-INV-001 — One client.** Only the process that started Studio is served, over the inherited
  pipes. There is no network, and no second client. When the client leaves, its session ends and
  cannot be taken over.
- **MCP-INV-002 — Rights.** With `--mcp-read` the operator chooses at the start what the client may
  read: `--allow-project`, and after it `--allow-analysis`. Without a flag it is nothing. What is
  not granted is not listed either, and nothing can be edited. `--mcp-ui` always gives its client
  the window, pictures and input.
- **MCP-INV-003 — Limits.** A request has at most 64 KiB. `--mcp-read` answers one request
  at a time, with at most 16 KiB, and reads the next when the answer is delivered. A reply that is
  not taken within five seconds ends the session. No service work runs on the audio thread.
- **MCP-INV-004 — When the client leaves.** Waiting work is cancelled. Finished edits stay, and the
  document and the window stay open. Studio never saves, discards or undoes because a client left.
  What was cancelled, finished and not delivered is counted.

## Lab UI host

`--mcp-ui` takes exactly one source: a lab flag, or `--project` with a `.ptz.zip` file. A project is
copied, at most 1 GiB, and the copy is opened, so a save goes there. Studio starts with a memory
clipboard. The client can use everything the window offers, also files, with the ordinary checks.
No tool quits Studio or starts another program. Only start it with a client you trust.

One request runs at a time. A reply has at most 128 KiB. A request without an answer after 75
seconds ends the session. An error is `{"error": {"code", "message"}}`; Studio's own errors have the
code `application` and a `reason`.

pert-ui's tools find controls and send input. Input can be held for at most 60 seconds. When the
client leaves or cancels, held input is aborted, not released, because a release can make an edit.
`ui_info` has the revision of the document.

### Console activity

`studio_activity` gives the messages of the Console, newest first, in pages. An offset of zero takes
a new snapshot.

### Captures

`ui_capture` writes a PNG file and answers with its path. The files are private, in a folder under the
system's temporary folder: at most 16 for each process, 8 MiB and 10 megapixels each. The folder and
the copied project are removed at the end, and those of dead processes at the next start. Studio
removes only files that it made. If something else was saved beside the copied project, the folder
stays.

### Measurements

`studio_measure` measures the audio that Analyze shows, or a control signal: levels, jumps, stereo,
loudness, pitch, bands, spectrum peaks and a curve. Values that do not apply are `null`. With
`compare` it also gives the change from capture A. The change step by step is given only when both
show the same bars at the same tempo, or the same note. It can write the audio as a WAV file, under
the same rules as captures.

### Playback load and layout

`studio_playback` tells how long the blocks of the latest playback took to render, and how many
frames were missing. `studio_layout_check` lists controls that are cut off and texts that are
shortened.
