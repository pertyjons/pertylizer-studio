# Project file

The format of `.ptz.zip`. The document itself is described by the types in
`crates/project/src/document.rs` and `crates/project/src/native.rs`. During `0.0.0` development,
breaking format changes are allowed without backwards compatibility (ADR-0121): confirm the format
change at plan level, bump the archive version so older files are refused cleanly, and update
bundled example songs and test fixtures in the same change. A file that is too old or unclear is
refused, never read in another way.

- **FORMAT-INV-001 — Archive.** A project is a ZIP archive with one `project.json` and the audio
  that it refers to, written with DEFLATE in the order of the paths and with the fixed date
  1980-01-01. A reader also takes stored members. Encrypted, repeated, overlapping and undeclared
  members are refused. Nothing is unpacked to disk. Each manual save gets a new random publication
  identity, which is not part of the digest of the music.
- **FORMAT-INV-002 — `project.json`.** The root has exactly `format` (`pertylizer-project`),
  `version` (3), `publication` (64 lowercase hex digits), `document` and `assets`. Unknown, missing
  and repeated fields, unknown module kinds, `null` where it is not allowed, and numbers outside
  their domain are refused. The version is read before anything else. Version 2 is refused. A
  Pertylizer 1 project is recognised and refused with a message of its own. New module kinds have
  been added within version 3; the meaning of existing ones has not changed.
- **FORMAT-INV-003 — Assets.** An asset has `id`, `path`, `byte_length` and `encoding`. The id is
  `sha256:` and the digest of its bytes. The path is `assets/<digest>.pcm` for `pcm-f32le-v1` and
  `assets/<digest>.bin` for `source-bytes-v1`, the imported file as it was. Each asset is declared,
  used and present, and its length and digest match.
- **FORMAT-INV-004 — Audio.** The bytes are `PTYPCM2\0`, then the rate and the number of channels as
  `u32`, the number of frames as `u64`, and the interleaved `f32` samples, all little-endian. The
  header has 24 bytes. Samples that are not finite are refused.
- **FORMAT-INV-005 — Limits.** Reading is limited to 100,000 entries, 64 MiB of JSON with 128 levels,
  8 GiB per asset, 32 GiB in all and a file of 40 GiB, and audio to 64 channels and 768,000 Hz. The
  limits hold while reading, whatever the headers say.
- **FORMAT-INV-006 — Opening.** The whole file is read and checked before the open project is
  closed. A valid project that cannot play opens for editing.
- **FORMAT-INV-007 — Saving.** Save writes a temporary file beside the target and then replaces it.
  If this fails before the replacement, the old file is intact. If the file was replaced but it is
  not certain that it reached the disk, Studio says so, and the document still counts as unsaved.
- **FORMAT-INV-008 — Mod Matrix.** A Mod Matrix has up to 64 rows, in `slots`, and the number of
  the next row, in `next_slot`. A row keeps its `position`, and no later row gets it. Only rows in use
  are saved. A matrix with `grid_size` and no `next_slot` is from before rows could be added; its
  empty rows are left out. A program from that time refuses a matrix that is saved now.
- **FORMAT-INV-009 — Names of settings.** A lane, a route or a script names a setting by its `key`
  in the [parameter table](../../crates/project/src/authoring/parameter_domains/v2-parameter-domains.csv).
  In a list it has the number of the entry, from 1: `input_1`, `segment_1_level`, `step_1_frequency`.

Saving is tested on Linux. Windows and macOS are not tested.
