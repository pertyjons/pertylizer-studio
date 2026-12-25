# SPEC: Project Format V3 Envelope and Assets

| Field | Value |
|---|---|
| Status | Current |
| Phase | 0B/10D |
| Created | 2026-10-21 |
| Last reviewed | 2026-11-12 |
| Based on | ADR-0016, ADR-0017, ADR-0014, ADR-0035, ADR-0102 |
| Invariant prefix | FORMAT |
| Supersedes | — |
| Superseded by | — |

## Scope

Native V3 container, strict envelope dispatch, canonical asset bytes, bounded
decoding and separate best-effort V1 project conversion.

## Non-goals

No complete canonical document field schema or production reader/writer implementation. 10A owns the closed
document schema; 10D must implement it before a native V3 file can be accepted.

## Terminology and accepted decisions

A native project is a ZIP archive, including an asset-free project. Native file extension is `.ptz.zip`; its
internal envelope, not the extension, chooses the decoder. V1 archives with that extension remain converter
input with their own original meanings.

The accepted ADRs in Based on own rationale; this specification owns the current
contract. Acceptance of a specification is not implementation qualification.
The approved native V3 publication change (`pertylizer@3363410e:plans/v2/phase-10d-recovery-publication-proposal.md`)
owns the explicit publication-metadata determinism exception and native V2
rejection. Recovery cache qualification remains separate from this envelope.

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
   10A schema. On 2026-11-20 the maintainer approved adding the `tilt_eq` node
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
     duration at the rendering rate, bounded to 64–2048 samples as in V1.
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
   The V1 descriptor ID for the native `sub_oscillator` is `sub_osc`.
   Earlier readers reject unknown variants.
   Existing node encodings keep their meaning. Assets is an array sorted by ID.
   Reject duplicate keys, missing/unknown fields, null where not explicitly
   optional, non-finite/out-of-domain numbers and unknown versions before document
   decode. Optional fields are explicit in their owning schema, never implicit
   defaults for required fields. Before native-only archive member checks, inspect
   bounded `project.json` dispatch fields: the V3 format tag/version selects this
   decoder, a declared V1 envelope selects the separate converter, and ambiguous
   or unknown envelopes refuse. Never feed V1 members through V3's exact-entry
   check first. For non-ZIP input, a bounded UTF-8/JSON dispatch read selects only
   the explicitly declared V1 project, patch, group-template or recovery input
   contract requested by that import/open operation. Unknown or ambiguous JSON
   refuses; it never becomes native V3. An extension is only a picker hint.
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
   PCM rate. These are admission limits, not sample resampling/clamping rules.
   Validate checked size products, entry metadata and remaining decoded budgets
   before allocation; enforce limits while streaming even if archive headers lie.
   Reject trailing PCM bytes/invalid header, nested archive interpretation and
   excessive JSON structure before publishing. User-supplied files cannot raise
   their own limits. Platform address-space/allocation failure is also refusal.
6. **FORMAT-INV-006** — Decode/convert/validate/open are separate phases over
   immutable input. V1 project import is one-way best-effort conversion into
   native V3, under ADR-0102 (`pertylizer@3363410e:plans/v2/decisions/ADR-0102-best-effort-v1-project-import.md`).
   Recognize ProjectFile 1.0 and 1.1 as read by the pinned current V1 loader;
   refuse unknown versions/discriminators, malformed/duplicate input and trusted
   resource-limit violations. Native V3 decoding remains strict.
   Preserve supported authored values and ownership, including both gain stages,
   all sends and valid editing-only content. A missing native execution law is
   diagnosed, never implemented by a V1 runtime compatibility mode.
   Report unknown source fields and unsupported objects before omitting them.
   Preserve native raw-request types; otherwise apply the frozen source
   catalogue's decoder/setter/default/clamp law first and report normalization.
   For any remaining invalid value, use a declared native default, then permitted
   absence, else omit its smallest owner and dependent references with reports.
   Invalid required identity/discriminator/topology structure omits that object.
   Missing/corrupt/mismatched assets omit their dependent source objects; never
   substitute same-named bytes. No invented module approximation is permitted.
   If no valid candidate or complete report fits trusted budgets, fail.
   All reports use typed dispositions, source paths, original lost/replaced
   values, reasons and resulting native identities where applicable. Unqualified
   execution behavior is explicit; an empty loss report proves no audio parity.
   The source-version-qualified catalogue covers defaults, lookup/choice rules,
   setter/range/clamp laws and port names, checked against actual V1 in development
   tests. Product import requires no V1 engine/module shipping dependency.
   Validate one complete native candidate/assets before atomic open. Complete/
   None operation effect is independent of reported conversion loss. Native
   compilation/admission failure permits editing-only open with diagnostics and
   playback disabled. APP-INV-005 still governs previous-runtime retirement,
   new-instance publication and failed transition; old audio never plays under
   a new document. Original source paths are never implicit save destinations.
   Every import is a new untitled unsaved native document; explicit Save As/export
   may select any path, subject to ordinary host overwrite policy. Studio holds
   the imported source as a session-owned input and refuses that destination and its aliases.
   Keep the immutable conversion report and source as session/job data for the
   opened import lifetime, available for inspection/export. Native saves do not
   persist the report and native reopen does not recreate it; the UI states this.
   V1 standalone patch/group-template imports retain their existing strict policy.
   Native salvage remains a separate explicit flow with a validated untitled dirty
   candidate and loss report. Neither native salvage nor V1 import claims parity.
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

Project Core supplies the closed document and typed asset references. Project I/O owns FormatVersion, AssetId,
CanonicalAssetPath, ByteLength and FormatReadLimits validation. Host paths remain service configuration;
provenance is inert authored text. Assets are immutable; jobs/history/recovery hold leases. Exact
recovery-record fields are a 10C/10D consumer obligation.

## Lifecycle and timing

Bounded container dispatch, strict decode and complete authored-reference/asset
validation precede one Application Core open commit. Attempt audio compilation
and admission separately; their failure selects editing-only mode with playback
disabled under APP-INV-005. File identity is distinct from runtime revision.
V1 patch/group-template import remains separate strict content conversion using
the same native owner-qualified identity rules; new standalone export schemas remain gated before use.

## Failure and diagnostics

Native UnknownVersion, UnknownField, DuplicateKey, ArchivePathInvalid,
ReadLimitExceeded, AssetMissing, AssetCorrupt and UnsupportedConversion refuse
publication with typed diagnostics. V1 project source issues instead follow
FORMAT-INV-006's explicit source policy before native validation. Resource or
I/O failure never becomes fabricated samples/default projects. Preserve input
and the prior project until the declared publication step.

## Real-time and resource constraints

All archive/codec/hash/file operations run off audio. Limits apply before and during decode and use checked
arithmetic. No absolute path is extracted from a project. Platform-safe atomic replacement/durability is
tested per supported OS before cutover. Per Jonsson, the repository maintainer, owns the
Windows and macOS qualification before the first supported Studio file workflow on each OS.
Platform qualification (`pertylizer@3363410e:plans/v2/phase-10d-exit-audit.md#december-12-implementation-checkpoint`)
records the Linux x86_64 evidence and current Windows and macOS behavior.

## Conformance tests

| Invariant | Executable controls |
|---|---|
| FORMAT-INV-001 | Asset-free and embedded project ZIP round trips, illegal paths and undeclared members in [archive tests](../../crates/project/src/archive/tests.rs). |
| FORMAT-INV-002 | Discriminator, version and closed-field handling in [envelope tests](../../crates/project/tests/format.rs) and [standalone dispatch](../../crates/project/tests/standalone_format.rs). |
| FORMAT-INV-003 | Missing, excess and mismatched asset entries in [manifest tests](../../crates/project/tests/format.rs). |
| FORMAT-INV-004 | Truncated PCM, invalid shape, digest mismatch and nonfinite samples in [bounded reader tests](../../crates/project/tests/format_read.rs). |
| FORMAT-INV-005 | Compressed tails, archive input limits, CRC errors and ZIP64 metadata in [archive tests](../../crates/project/src/archive/tests.rs). |
| FORMAT-INV-006 | [Editing-only replacement](../../crates/render/src/owned_patch/pcm/runtime/tests/replacement.rs), complete corpus and native reread (`pertylizer@3363410e:crates/pertylizer/tests/support/best_effort_corpus.rs`), and corrupt or aliased sample dependencies (`pertylizer@3363410e:crates/synth_v1_import/tests/support/project_complete_conversion.rs`). |
| FORMAT-INV-007 | [Guarded saves, process exits and path ownership](../../crates/files/src/native_project/tests.rs) and [recovery capture, head ordering and cleanup](../../crates/files/src/io/native_recovery/tests.rs). |

## Unresolved questions

The project, preset and template envelope decisions are recorded above. Windows
and macOS runtime qualification is pending. Changes to V1 export APIs outside
the recorded approvals still require a separate decision.

## Conversion diagnostic export

The version 1 report export contract (`pertylizer@3363410e:plans/v2/phase-10d-report-export.md`) defines the
10D candidate inspection/export shape. It has no native persistence or report
reader authority; ADR-0102 still governs complete conversion and publication.

The additional version 2 report contract (`pertylizer@3363410e:plans/v2/phase-10d-report-export-v2.md`)
provides explicit intermediate native values and typed key-order changes through
an independently selected builder. Report version 1 remains unchanged.
