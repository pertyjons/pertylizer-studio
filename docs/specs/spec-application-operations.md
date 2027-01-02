# Edits, undo and saving

Every change to a project, from a view, MCP or a test, is a `ProjectOperation` in one document
owner. The code is `crates/project/src/authoring/` and `crates/files/`.

## Edits

- **APP-INV-001** — `ProjectRevision` is a random 128-bit number for the opened document and a
  counter that goes up with each change. It is never saved. As text it is 32 hex digits, `:` and
  the counter.
- **APP-INV-002** — A request names the revision it was made for. If the document has changed since,
  it is refused. An edit is checked as a whole and then published; a refused edit changes nothing.
- **APP-INV-003** — The result tells the old and the new revision, whether anything changed, the
  problems, and what was created and affected. An edit that changes nothing makes no undo step.
- **APP-INV-004** — A compound edit is one undo step or nothing. Deleting something that is still
  used is refused, and the message names what uses it. An edit that is meant to remove the uses too
  says so in its type.
- **APP-INV-005** — An accepted edit is not a promise that it sounds. Studio compiles it separately
  and shows what cannot play. Another project is read and checked completely before the open one is
  closed. A project that cannot play still opens for editing and saving.
- **APP-INV-007** — No operation does a part of its work and leaves out the rest.

`SetSongName` sets the name of the song, which can be empty. `SetSongTempo` sets the tempo at the
start; later tempo changes stay. `SetTempoPoints` sets all of them, where the first must be at the
start. A playing arrangement goes on from the same beat, and a playing pattern loop stops.
`SetMeterPoints` sets the meters in the same way. Each one begins a bar, and nothing else moves.
`SetLoop` sets the part of the song that playback goes around in, or takes it away. What plays
follows it at once, without a new plan.
`CreateSection`, `SetSection` and `Delete` handle the named
parts of the song, which are kept in the order of their start and change nothing that is heard.
`SetProjectSeed` sets the project seed (fresh projects start with seed 1).
`CreateSlot`, `BindSlot` and `DeleteSlot` handle the node slots of patterns: a slot has a binding,
which can be empty, for each placement of its pattern.

A script source and the names of its parameters are saved in one edit. Compilation reads those
names and never invents new ones.

## Undo

The history keeps the whole document before and after each edit; the audio is shared. Undo and
redo publish such a document as a new revision. They never lower the highest number given out (see
[Identity](spec-project-stable-identity.md)). A new edit removes what could be redone. Studio
keeps at most 32 steps, and fewer when they need too much memory, but always one.

## Saving

- **APP-INV-006** — Save writes the revision it was asked for. The document counts as saved only
  when the file is in place, and later edits are still unsaved. Undo back to the saved state counts
  as saved. A failed save keeps the old file and path. Saves of one document happen in order.
  Export Copy changes neither the path nor what counts as saved, and cannot write over an open
  project.

Autosave writes recovery copies to Studio's own folder, never to the project file, and never marks
the document as saved. A successful save or a clean close removes the copies that are no longer needed. A recovered
document counts as unsaved.
