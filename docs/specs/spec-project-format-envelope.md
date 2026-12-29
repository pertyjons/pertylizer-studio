# SPEC: Project Format V3 Envelope and Assets

| Field | Value |
|---|---|
| Status | Current |
| Created | 2026-10-21 |
| Last reviewed | 2026-12-29 |
| Based on | ADR-0016, ADR-0017, ADR-0014, ADR-0035 |
| Invariant prefix | FORMAT |
| Supersedes | — |
| Superseded by | — |

## Scope

Native V3 container, strict envelope dispatch, canonical asset bytes, bounded
decoding and atomic saving.

## Non-goals

No field-by-field document schema: `crates/project/src/document.rs` owns it. No
V1 conversion: this repository recognises V1 projects only to refuse them.

## Terminology and accepted decisions

A native project is a ZIP archive, including an asset-free project. Native file extension is `.ptz.zip`; its
internal envelope, not the extension, chooses the decoder.

The accepted ADRs in Based on own rationale; this specification owns the current
contract. ADR-0016 chose version 2 without a publication field. The maintainer later
approved native V3, which adds it and refuses version 2
(`pertylizer@3363410e:plans/v2/phase-10d-recovery-publication-proposal.md`).

### Standalone package container

On 2026-12-12 the maintainer approved ZIP storage for standalone presets and
templates. Each archive contains one UTF-8 `package.json` and exactly the
canonical asset entries declared in that envelope. The discriminator is
`pertylizer-preset` or `pertylizer-template`, with integer version 1. The
existing standalone JSON body, version and asset identities retain their
meaning. FORMAT-INV-001's entry, path, compression, size and ordering rules
apply to this container. Readers reject mixed project/package envelopes,
duplicate members, missing assets and undeclared members before insertion.

## Invariants

1. **FORMAT-INV-001** — Every native project is ZIP with DEFLATE method 8 for
   every file entry. It contains exactly one `project.json` plus the referenced
   asset closure, sorted by canonical path on write. No encryption, multipart
   archive, symlinks, directory entries, duplicate names, absolute/backslash paths,
   traversal segments or undeclared files. ZIP64 is allowed within trusted read
   limits; no automatic extraction into arbitrary filesystem paths. Write fixed
   DOS timestamp 1980-01-01 00:00:00 and no comments/platform metadata. Semantic
   determinism covers authored document and canonical asset bytes, excluding
   publication metadata. Each actual manual Save, Save As or Export Copy mints
   a fresh OS-random publication identity before replacement; entropy failure
   refuses without replacing the destination. One attempted publication retains
   its identity across temporary-file retries. Encoding fixed content with a
   fixed supplied identity remains deterministic, but compressed bytes need not
   be identical across DEFLATE-library versions. The semantic project digest
   excludes publication metadata. This is the approved native V3 exception;
   native V2 is refused rather than assigned new meaning.
2. **FORMAT-INV-002** — `project.json` is UTF-8 JSON with exactly required root
   fields `format`, `version`, `publication`, `document`, `assets`. Format is
   `pertylizer-project`; version is integer 3. Publication is exactly 64 lowercase hexadecimal digits
   encoding a 256-bit OS-random file-publication identity. It is required and
   is not an authored entity, timestamp or ordering counter. Native version 2
   explicitly refuses without conversion. Document is the closed canonical
   schema. On 2026-11-20 the maintainer approved adding the `tilt_eq` node
   variant within version 3. Its required fields are `tilt`, `center_freq` (Hz)
   and `mix`. The same day the maintainer approved the `mid_side` variant with required
   normalized `width` and `mix`, bipolar `rotation`, and `mid_gain` and `side_gain` in dB
   (−12 to +12 inclusive, preserving signed zero). The same approval process added five closed stereo insert variants.
   `waveshaper` requires `curve`, `drive`, `bias`, `symmetry` and `mix`. `phaser` requires `rate`, `depth`,
   `feedback`, `center_freq` and `mix`. `univibe` requires `rate`, `depth`, `feedback` and `mix`.
   `flanger` requires `rate`, `depth`, `feedback`, `delay` and `mix`. `ensemble_chorus` requires `rate`, `depth`,
   `base_delay`, `mix`, `tone`, `noise`, `stereo_width` and integer `voices` (2 or 3).
   All bounds are inclusive and apply before binary32 rounding. The native curve names are
   `SoftClip`, `Asymmetric`, `Fold`, `Chebyshev`, `SineFold` and `Quantize`.
   Phaser and Flanger rates span 0.05–5 Hz and their feedback spans −0.95 to +0.95.
   Phaser center frequency spans 100–4000 Hz. Flanger delay spans 0.1–10 ms.
   Univibe rate spans 0.1–10 Hz and feedback spans 0–0.95. These feedback fields preserve signed zero.
   Ensemble rate spans 0.2–1.5 Hz, depth spans 0.2–2.5 ms and base delay spans 5–20 ms.
   Waveshaper bias and symmetry span −1 to +1. All remaining continuous controls span 0–1.
   Nine additional stereo nodes use the following required fields. Unit controls span 0–1.
   * `transient_shaper` stores `attack` and `sustain` (−24 to +24 dB), `sensitivity`, `window` (1–50 ms) and `mix`.
   * `crossover_splitter` stores `frequency` (20–20000 Hz), `low_gain`, `high_gain` and `mix`.
   * `frequency_shifter` stores `shift` (−1000 to +1000 Hz), `mode` (unit control) and `mix`. Values below 0.33 shift
     both channels up, values from 0.33 to below 0.66 shift both down, and values from 0.66 shift
     the left channel up and the right channel down.
     A negative shift reverses these directions.
   * `modal_resonator` stores integer `base_note` (24–96) and `modes` (4–16), `spread`, `decay`, `brightness` and `mix`.
   * `bbd_delay` stores `time` (0.01–1 s), `feedback` (0–0.95), `tone`, `wow_flutter`, `clock_noise` and `mix`.
   * `reverse_gate_reverb` stores `window` (100–2000 ms), `mode` (Reverse/Gate/Stutter), `trigger` (Periodic/Threshold),
     `threshold` (−60 to 0 dB), `gate_time` (20–500 ms) and `mix`.
   * `granular_fx` stores `buffer` (0.5–4 s), `grain_size` (10–120 ms), `density`, `position`, `pos_spread`,
     `pitch_spread`, `pan_spread`, boolean `freeze` and `mix`.
   * `shimmer_reverb` stores `room_size`, `decay`, `damping`, `pre_delay` (0–0.5 s), `pitch` (−12 to +24 semitones),
     `shimmer` and `mix`.
   * `vocoder` stores `order`, `window_size` (5–50 ms) and `mix`. The analysis uses the whole number of samples in that
     duration at the rendering rate, bounded to 64–2048 samples.
   The voice module amendment adds ten closed node variants. Their required fields are listed below.
   * `sub_oscillator` stores `waveform`, `octave`, `level`, `glide_time`.
   * `additive_osc` stores `tilt`, `odd_even`, `brightness`, `stretch`, `randomize`, `level`, `glide_time`.
   * `am_formant` stores `vowel`, `carrier_ratio`, `depth`, `level`.
   * `mechanical_noise` stores `noise_type`, `duration`, `cutoff`, `vel_sens`, `level`.
   * `ring_mod` stores `carrier_freq`, `carrier_wave`, `mix`, `freq_ratio`, `key_track`.
   * `ladder_filter` stores `cutoff`, `resonance`, `drive`.
   * `formant_filter` stores `vowel`, `cutoff`, `resonance`, `mix`.
   * `body_resonance` stores `freq`, `resonance`, `size`, `bright`, `mix`.
   * `envelope_follower` stores `attack`, `release`, `sensitivity`.
   * `drift_generator` stores `rate`, `depth`, `smoothness`.
   Control amounts are unit values (0–1) unless specified below. Bounds are inclusive.
   Sub waveform tokens are Sine, Triangle, Sawtooth, Square, Pulse25 and DsfSaw.
   Sub octave is MinusOne or MinusTwo. Sub level spans 0–1 and preserves signed zero.
   Per-oscillator glide is nonnegative seconds. Mechanical noise types are KeyDown, KeyUp, Pedal and Hammer.
   Mechanical duration is nonnegative milliseconds. Mechanical cutoff and body frequency are nonnegative Hz.
   Mechanical level and ladder drive are finite signed gains. Mechanical duration, cutoff and level, body frequency,
   ladder drive and both glide fields canonicalize zero.
   Ring carrier frequency spans 0.1–20000 Hz.
   Its waveform tokens are Sine, Triangle, Sawtooth, Square, Pulse and DsfSaw.
   Ladder cutoff spans 20–20000 Hz and formant cutoff 200–5000 Hz. Follower attack spans 0.1–100 ms,
   release 1–1000 ms and drift rate 0.01–5 Hz. These bounded domains check decimal limits before binary32 rounding.
   On 2026-11-21 the maintainer approved 23 more closed node variants: `beat_detector`, `chaotic_osc`, `convolver`,
   `euclidean`, `fof`, `fooglers`, `fractal_osc`, `granular_osc`, `keyboard_panner`, `kinetic_modulator`, `la_synth`,
   `math_oscillator`, `pad_synth`, `phase_vocoder`, `pitch_tracker`, `random_gates`, `sid_oscillator`,
   `spatial_panner`, `spectral_blur`, `turing_machine`, `vector_mixer`, `vocal_tract` and `voice_synth`.
   Their required fields and domains are defined in `crates/project/src/native.rs` and its submodules.
   Readers reject unknown variants.
   Existing node encodings keep their meaning. Assets is an array sorted by ID.
   Reject duplicate keys, missing/unknown fields, null where not explicitly
   optional, non-finite/out-of-domain numbers and unknown versions before document
   decode. Optional fields are explicit in their owning schema, never implicit
   defaults for required fields. Before native-only archive member checks, inspect
   bounded `project.json` dispatch fields: the V3 format tag/version selects this
   decoder. A declared V1 project 1.0 or 1.1, in a ZIP or as plain JSON, is
   recognised and refused as requiring import. Every other envelope refuses,
   including native V3 JSON outside a ZIP. An extension is only a picker hint.
   Writers sort unordered keys/maps; authored arrays
   retain order. Native readers do not accept V1 as V3 or guess from extension.
3. **FORMAT-INV-003** — Asset records have exactly required fields `id`, `path`,
   `byte_length`, `encoding`. ID is `sha256:` followed by 64 lowercase hex digits
   of the exact uncompressed canonical bytes. Length is a checked nonnegative
   64-bit byte count at the serialization boundary. Path is
   `assets/<digest>.pcm` for `pcm-f32le-v1` or `assets/<digest>.bin` for
   `source-bytes-v1`. These are the only initial encodings. IDs/paths are unique;
   mismatched length/digest, unsupported encoding or equal digest with unequal
   bytes refuses. Every referenced asset exists, every packaged asset is declared
   and referenced, and canonical bytes never depend on a host path.
4. **FORMAT-INV-004** — Canonical PCM bytes are: eight magic bytes `PTYPCM2\0`,
   little-endian unsigned 32-bit sample rate, unsigned 32-bit channel count,
   unsigned 64-bit frame count, then frame-major interleaved IEEE-754 binary32
   little-endian samples. Header length is 24 bytes; checked total length is
   24 + frames * channels * 4. Rate/channels/frames are positive and satisfy
   the canonical schema plus trusted limits. Reject non-finite samples; preserve
   finite sample bits including signed zero. Header metadata is part of the
   digest. Document sample entities own name, description, root/crop/loop and
   source provenance; shared bytes do not merge those entities. Optional original
   source bytes are inert separately referenced assets, never substitutes for
   missing canonical PCM or automatic relinking/execution authority.
5. **FORMAT-INV-005** — A trusted FormatReadLimits profile is required before
   reading. Initial defaults: 100,000 entries, 64 MiB JSON, 8 GiB per asset,
   32 GiB total decoded bytes, 128 JSON nesting levels, 64 channels and 768,000 Hz
   PCM rate. Archive reading also limits ZIP metadata to 64 MiB and physical
   input to 40 GiB. These are admission limits, not sample resampling/clamping rules.
   Validate checked size products, entry metadata and remaining decoded budgets
   before allocation; enforce limits while streaming even if archive headers lie.
   Reject trailing PCM bytes/invalid header, nested archive interpretation and
   excessive JSON structure before publishing. User-supplied files cannot raise
   their own limits. Platform address-space/allocation failure is also refusal.
6. **FORMAT-INV-006** — Decode, validate and open are separate phases over
   immutable input. This repository has no V1 converter and no native salvage
   flow. A V1 project is refused with `ImportRequired` and changes no open
   document. The former best-effort importer is described by ADR-0102
   (`pertylizer@3363410e:plans/v2/decisions/ADR-0102-best-effort-v1-project-import.md`).
   Validate one complete native candidate/assets before atomic open. Native
   compilation/admission failure permits editing-only open with diagnostics and
   playback disabled. APP-INV-005 governs previous-runtime retirement,
   new-instance publication and failed transition; old audio never plays under
   a new document.
7. **FORMAT-INV-007** — Save captures one immutable revision and asset closure,
   writes a temporary sibling file, verifies completion and atomically replaces
   the destination before updating the saved marker. Surface I/O, sync and rename
   failures; preserve the previous valid file on pre-replacement failure. If a
   post-replacement durability step fails, report the replacement/durability
   outcome explicitly and keep the saved marker unchanged; never claim the old
   bytes survived a completed replacement. The unchanged marker is historical:
   if replacement affected the active destination (including an alias), invalidate
   its authority for dirty state and clean close. Undo/redo and history trimming
   cannot restore that authority; a later successful manual Save/Save As establishes
   a current marker for its resulting active destination, as does an explicit
   validated load. Export Copy and autosave do not restore marker authority.
   Failure at a distinct Save As/Export Copy
   destination does not invalidate the untouched active file's marker.
   Recovery uses the same canonical
   container/assets with a separate versioned recovery association sidecar outside
   the native archive, never an undeclared ZIP member.
   GC cannot release assets retained by current/history/recovery/job snapshots.

## Types and ownership

Project Core supplies the closed document, typed asset references and validation of the version, `AssetId`,
`CanonicalAssetPath`, `ByteLength` and `FormatReadLimits`. Host paths remain service configuration;
provenance is inert authored text. Assets are immutable; jobs/history/recovery hold leases.

## Lifecycle and timing

Bounded container dispatch, strict decode and complete authored-reference/asset
validation precede one Application Core open commit. Attempt audio compilation
and admission separately; their failure selects editing-only mode with playback
disabled under APP-INV-005. File identity is distinct from runtime revision.

## Failure and diagnostics

Unknown versions and fields, duplicate keys, invalid archive paths, exceeded read limits, and missing or corrupt
assets refuse publication through `FormatError`, `FormatReadError` and `ArchiveError`. Resource or
I/O failure never becomes fabricated samples/default projects. Preserve input
and the prior project until the declared publication step.

## Real-time and resource constraints

All archive/codec/hash/file operations run off audio. Limits apply before and during decode and use checked
arithmetic. No absolute path is extracted from a project. Atomic replacement and durability need
qualification on each supported OS. Linux x86_64 is qualified
(`pertylizer@3363410e:plans/v2/phase-10d-exit-audit.md#december-12-implementation-checkpoint`);
Windows and macOS are not. Per Jonsson, the repository maintainer, owns that qualification
before the first supported Studio file workflow on each system.

## Conformance tests

| Invariant | Tests |
|---|---|
| FORMAT-INV-001 | `native_asset_free_and_sample_packages_round_trip_canonical_source_and_digest`, `native_unsafe_paths_symlinks_directories_and_encryption_refuse`, `duplicate_directory_names_and_undeclared_local_files_refuse`, `entropy_refusal_preserves_every_destination_and_existing_witness`, `repeated_manual_writes_mint_witnesses_without_changing_authored_content` |
| FORMAT-INV-002 | `strict_envelope_rejects_missing_unknown_null_and_wrong_version_types`, `duplicate_keys_are_rejected_before_raw_values_can_erase_them`, `every_shape_round_trips_and_refuses_each_missing_or_unknown_field`, `every_populated_root_object_rejects_unknown_and_missing_fields`, `native_v2_archive_is_explicitly_refused_without_changing_an_open_document` |
| FORMAT-INV-003 | `pcm_manifest_round_trip_rejects_missing_length_encoding_and_duplicate_changes`, `undeclared_unreferenced_or_noncanonical_assets_refuse`, `missing_payloads_name_the_referenced_asset_before_unexpected_payloads` |
| FORMAT-INV-004 | `corrupt_digest_nonfinite_pcm_and_trailing_asset_bytes_refuse`, `short_pcm_headers_and_payloads_are_named_length_refusals`, `invalid_pcm_shape_is_rejected_after_header_without_reading_payload` |
| FORMAT-INV-005 | `default_profile_matches_format_admission_contract`, `false_member_lengths_short_streams_and_trailing_bytes_poison_the_operation`, `native_depth_profile_accepts_128_and_rejects_129_before_dispatch`, `metadata_limits_refuse_without_reading_a_single_source_byte` |
| FORMAT-INV-006 | `legacy_input_is_never_admitted_as_a_saved_native_document`, `dispatch_precedes_version_specific_schema_and_distinguishes_v1`, `managed_replacement_keeps_valid_unrenderable_successor_editable_and_silent` |
| FORMAT-INV-007 | `replaced_active_file_cannot_become_clean_by_undo_or_clean_close`, `replaced_without_durability_reports_new_bytes_without_advancing_markers_or_cleanup`, `uncertain_distinct_destination_never_invalidates_the_incumbent_source_witness`, `guarded_manual_publication_survives_process_exit_before_and_after_replace` |
| Standalone packages | `unknown_kind_or_version_refuses_before_body_and_manifest_decode`, `envelope_is_closed_required_object_and_never_cross_decodes_content_kinds`, `standalone_archive_refuses_missing_duplicate_foreign_and_undeclared_members` |

## Unresolved questions

Windows and macOS runtime qualification is pending.
