# What is saved where

- **STATE-INV-001** — One `ProjectDocument` holds the music, the references to audio and the editor
  layout. Every view, save and recovery reads the same revision of it.
- **STATE-INV-002** — The document also holds positions and groups of modules, the settings of
  analyzers and the focused instrument. Hover, scroll, dialogs and drags in progress are not saved.
- **STATE-INV-003** — Playback position, held notes, connections and recording belong to the
  session. Appearance and audio settings are the user's preferences. Solo is made of ordinary track
  mutes in one undoable edit, so a file saved during solo contains those mutes. The keyboard octave
  is not saved.
- **STATE-INV-004** — An instrument owns its patch, its performance settings and one channel strip
  with effects. Several tracks can play the same instrument and share its voices and effects. Each
  track has its own volume, pan, mute, automation and sends. The sends of a track carry that track
  alone.
- **STATE-INV-005** — Devices, file access and limits are set by the host, never by a project. There
  is no remote access. Damaged settings are reported and not replaced by defaults; a missing file
  gives the defaults.
- **STATE-INV-006** — Meters and scopes never change the document.
